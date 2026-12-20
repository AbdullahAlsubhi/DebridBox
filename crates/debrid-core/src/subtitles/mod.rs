pub mod parser;
pub mod providers;
pub mod sync;

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

static BACKUP_BASE_DIR: OnceLock<PathBuf> = OnceLock::new();

/// Sets an explicit writable directory for subtitle Undo backups (used on Android where
/// `dirs::data_local_dir()` is `None` and `/data/local/tmp` is not writable).
pub fn set_backup_base_dir(dir: PathBuf) {
    let _ = BACKUP_BASE_DIR.set(dir);
}

use regex::Regex;
use reqwest::Client;

use crate::error::{DebridError, Result};
use crate::models::{
    AppSettings, ExistingSubtitleInfo, SubtitleFetchReport, SubtitleFileResult,
};
use crate::subtitles::parser::{
    compute_opensubtitles_hash, is_video_file, parse_video_filename, resolve_imdb_id,
};
use crate::subtitles::providers::{
    decode_subtitle_bytes, download_and_extract_subtitle, lookup_lang, search_opensubtitles_v3,
    search_subdl, search_subf2m, search_wyzie, search_yify_subtitles, LangSpec, SubtitleCandidate,
};
use crate::subtitles::sync::{
    apply_time_transform, compute_best_alignment, compute_best_alignment_vad,
    extract_ffmpeg_embedded_sub_cues, extract_mkv_reference_cues, extract_neural_audio_vad,
    find_consensus_reference, parse_subtitle_cues, AudioVadReference, CueSpan, SyncOutcome,
};

enum TimingReference {
    Cues {
        cues: Vec<CueSpan>,
        source_label: String,
        /// True when derived directly from the local video file's own embedded track
        is_container_track: bool,
    },
    NeuralAudioVad {
        vad: AudioVadReference,
        source_label: String,
    },
}

impl TimingReference {
    fn source_label(&self) -> &str {
        match self {
            Self::Cues { source_label, .. } => source_label,
            Self::NeuralAudioVad { source_label, .. } => source_label,
        }
    }

    /// True if the timing reference comes directly from the video file itself (embedded track or spoken audio),
    /// meaning it should verify and align even OpenSubtitles `hash_matched` subtitles (which can occasionally
    /// have wrong release timing on re-encoded YTS/WEBRip MP4 files).
    fn overrides_hash_match(&self) -> bool {
        match self {
            Self::Cues {
                is_container_track, ..
            } => *is_container_track,
            Self::NeuralAudioVad { .. } => true,
        }
    }

    fn align(&self, candidate_cues: &[CueSpan]) -> SyncOutcome {
        match self {
            Self::Cues { cues, .. } => compute_best_alignment(cues, candidate_cues),
            Self::NeuralAudioVad { vad, .. } => compute_best_alignment_vad(vad, candidate_cues),
        }
    }
}

async fn acquire_direct_timing_reference(
    client: &Client,
    video_path: &Path,
    os_hash_ref_url: Option<&str>,
    media: &parser::ParsedMedia,
) -> Option<TimingReference> {
    // Tier 1: Native pure-Rust embedded MKV/WebM subtitle track (< 0.4s, exact text-to-text)
    let p1 = video_path.to_path_buf();
    let mkv_cues = tokio::task::spawn_blocking(move || extract_mkv_reference_cues(&p1))
        .await
        .ok()
        .flatten();
    if let Some(cues) = mkv_cues {
        return Some(TimingReference::Cues {
            source_label: format!("MKV embedded track ({} cues)", cues.len()),
            cues,
            is_container_track: true,
        });
    }

    // Tier 2: Fast FFmpeg embedded subtitle stream extraction (< 0.3s, MP4 mov_text/tx3g & MKV — zero audio decoding)
    let p2 = video_path.to_path_buf();
    let ff_cues = tokio::task::spawn_blocking(move || extract_ffmpeg_embedded_sub_cues(&p2))
        .await
        .ok()
        .flatten();
    if let Some(cues) = ff_cues {
        return Some(TimingReference::Cues {
            source_label: format!("Embedded video subtitle track ({} cues)", cues.len()),
            cues,
            is_container_track: true,
        });
    }

    // Tier 3: Fast (~1.1s) Parallel Multi-Window Earshot Neural Speech VAD directly on the video's
    // actual spoken audio! Isolates Front-Center dialogue channel on 5.1/7.1 audio so it fixes
    // even re-encoded YTS MP4s where ALL external subtitles & OpenSubtitles hashes are off by 1-2s!
    let p3 = video_path.to_path_buf();
    let vad_ref = tokio::task::spawn_blocking(move || extract_neural_audio_vad(&p3))
        .await
        .ok()
        .flatten();
    if let Some(vad) = vad_ref {
        let ch = if vad.used_center_channel {
            "5.1 Center Dialogue"
        } else {
            "Mono Speech"
        };
        let label = format!(
            "Neural Speech VAD ({ch}, {} windows)",
            vad.windows.len()
        );
        return Some(TimingReference::NeuralAudioVad {
            vad,
            source_label: label,
        });
    }

    // Tier 4 (fallback when FFmpeg is unavailable): Exact file-hash matched OpenSubtitles track
    if let Some(ref_url) = os_hash_ref_url {
        if let Some((text, ext)) = download_and_extract_subtitle(client, ref_url, "en", media).await
        {
            let cues = parse_subtitle_cues(&text, &ext);
            if cues.len() >= 12 {
                return Some(TimingReference::Cues {
                    source_label: format!("Hash-matched OpenSubtitles ({} cues)", cues.len()),
                    cues,
                    is_container_track: false,
                });
            }
        }
    }

    None
}

struct StagedSubtitle {
    lang_iso1: String,
    source: String,
    release_name: String,
    hash_matched: bool,
    ext: String,
    file_name: String,
    dest_path: PathBuf,
    text: String,
    cues: Vec<CueSpan>,
}

/// Downloads up to `max_per_lang` top-ranked subtitles for a remote stream title/filename into
/// `dest_dir` (no local video file required). Used by 1-click "Play in MPV/VLC with subtitles".
pub async fn fetch_subtitles_for_stream(
    client: &Client,
    title_or_filename: &str,
    dest_dir: &Path,
    settings: &AppSettings,
    max_per_lang: usize,
) -> Result<Vec<String>> {
    let media = parse_video_filename(title_or_filename);
    let imdb_id = resolve_imdb_id(client, &media).await;
    let mut lang_specs: Vec<&'static LangSpec> = settings
        .subtitle_languages
        .iter()
        .filter_map(|c| lookup_lang(c))
        .collect();
    if lang_specs.is_empty() {
        if let Some(ar) = lookup_lang("ar") {
            lang_specs.push(ar);
        }
    }

    let os_fut = async {
        if let Some(ref imdb) = imdb_id {
            search_opensubtitles_v3(client, &media, imdb, None, &lang_specs).await
        } else {
            (Vec::new(), None)
        }
    };
    let subf2m_fut = search_subf2m(client, &media, &lang_specs);
    let yify_fut = async {
        if let Some(ref imdb) = imdb_id {
            search_yify_subtitles(client, &media, imdb, &lang_specs).await
        } else {
            Vec::new()
        }
    };
    let subdl_fut = search_subdl(
        client,
        &media,
        imdb_id.as_deref(),
        &settings.subdl_api_key,
        &lang_specs,
    );
    let wyzie_fut = async {
        if let Some(ref imdb) = imdb_id {
            search_wyzie(client, &media, imdb, &settings.wyzie_api_key, &lang_specs).await
        } else {
            Vec::new()
        }
    };

    let ((os_cands, _), subf2m_cands, yify_cands, subdl_cands, wyzie_cands) =
        tokio::join!(os_fut, subf2m_fut, yify_fut, subdl_fut, wyzie_fut);

    let mut by_lang: HashMap<String, Vec<SubtitleCandidate>> = HashMap::new();
    for cand in os_cands
        .into_iter()
        .chain(subdl_cands)
        .chain(subf2m_cands)
        .chain(yify_cands)
        .chain(wyzie_cands)
    {
        by_lang.entry(cand.language.clone()).or_default().push(cand);
    }

    std::fs::create_dir_all(dest_dir)?;
    let stem: String = title_or_filename
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '.' || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .take(64)
        .collect();
    let stem = if stem.is_empty() { "stream" } else { &stem };
    let cap = max_per_lang.clamp(1, 3);
    let mut saved_paths = Vec::new();

    for spec in &lang_specs {
        let Some(mut candidates) = by_lang.remove(spec.iso1) else {
            continue;
        };
        candidates.sort_by(|a, b| b.score.cmp(&a.score));
        let ordered = interleave_sources(candidates);
        let mut count = 0usize;
        let mut seen = HashSet::new();
        for cand in ordered {
            if count >= cap {
                break;
            }
            let Some((text, ext)) =
                download_and_extract_subtitle(client, &cand.download_url, spec.iso1, &media).await
            else {
                continue;
            };
            if parse_subtitle_cues(&text, &ext).len() < 5 {
                continue;
            }
            if !seen.insert(simple_content_fingerprint(&text)) {
                continue;
            }
            count += 1;
            let name = if count == 1 {
                format!("{stem}.{}.{ext}", spec.iso1)
            } else {
                format!("{stem}.{}.{count}.{ext}", spec.iso1)
            };
            let out = dest_dir.join(name);
            if std::fs::write(&out, text.as_bytes()).is_ok() {
                saved_paths.push(out.to_string_lossy().to_string());
            }
        }
    }

    Ok(saved_paths)
}

/// Fetches up to `settings.subtitles_per_language` (default 3) top-ranked distinct subtitles per configured
/// language from OpenSubtitles v3, Subf2m (Subscene archive), YIFY Subtitles, SubDL, and Wyzie,
/// renames them to match the video file stem in the exact same folder (`Movie.ar.srt`, `Movie.ar.2.srt`,
/// `Movie.ar.3.srt`), and runs fast high-precision AutoSync
/// (MKV/MP4 embedded track -> Earshot Neural Speech VAD -> OpenSubtitles hash -> Release Consensus).
pub async fn fetch_and_sync_subtitles(
    client: &Client,
    video_path: &Path,
    settings: &AppSettings,
) -> Result<SubtitleFetchReport> {
    if !video_path.exists() {
        return Err(DebridError::NotFound(format!(
            "Video file not found: {}",
            video_path.display()
        )));
    }
    if !is_video_file(video_path) {
        return Err(DebridError::InvalidInput(
            "Selected file is not a recognized video format (.mkv, .mp4, .avi, etc.)".into(),
        ));
    }

    let file_name = video_path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("video.mkv");
    let video_stem = video_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("video");
    let parent_dir = video_path
        .parent()
        .ok_or_else(|| DebridError::Other("Invalid video folder".into()))?;

    let media = parse_video_filename(file_name);
    let hash_info = compute_opensubtitles_hash(video_path);
    let imdb_id = resolve_imdb_id(client, &media).await;

    let mut lang_specs: Vec<&'static LangSpec> = settings
        .subtitle_languages
        .iter()
        .filter_map(|c| lookup_lang(c))
        .collect();
    if lang_specs.is_empty() {
        if let Some(ar) = lookup_lang("ar") {
            lang_specs.push(ar);
        }
    }

    let per_lang = settings.subtitles_per_language.clamp(1, 5);
    let mut errors = Vec::new();
    let hash_ref = hash_info.as_ref().map(|(h, sz)| (h.as_str(), *sz));

    let os_fut = async {
        if let Some(ref imdb) = imdb_id {
            search_opensubtitles_v3(client, &media, imdb, hash_ref, &lang_specs).await
        } else {
            (Vec::new(), None)
        }
    };
    let subf2m_fut = search_subf2m(client, &media, &lang_specs);
    let yify_fut = async {
        if let Some(ref imdb) = imdb_id {
            search_yify_subtitles(client, &media, imdb, &lang_specs).await
        } else {
            Vec::new()
        }
    };
    let subdl_fut = search_subdl(
        client,
        &media,
        imdb_id.as_deref(),
        &settings.subdl_api_key,
        &lang_specs,
    );
    let wyzie_fut = async {
        if let Some(ref imdb) = imdb_id {
            search_wyzie(client, &media, imdb, &settings.wyzie_api_key, &lang_specs).await
        } else {
            Vec::new()
        }
    };

    let ((os_cands, os_hash_ref_url), subf2m_cands, yify_cands, subdl_cands, wyzie_cands) =
        tokio::join!(os_fut, subf2m_fut, yify_fut, subdl_fut, wyzie_fut);

    let mut by_lang: HashMap<String, Vec<SubtitleCandidate>> = HashMap::new();
    for cand in os_cands
        .into_iter()
        .chain(subdl_cands)
        .chain(subf2m_cands)
        .chain(yify_cands)
        .chain(wyzie_cands)
    {
        by_lang.entry(cand.language.clone()).or_default().push(cand);
    }

    // Stage 1: Download top unique (tag-stripped deduplicated!) subtitles per language into memory first
    let mut staged: Vec<StagedSubtitle> = Vec::new();

    for spec in &lang_specs {
        let Some(mut candidates) = by_lang.remove(spec.iso1) else {
            errors.push(format!("No {} subtitles found across providers", spec.display));
            continue;
        };

        candidates.sort_by(|a, b| b.score.cmp(&a.score));
        let ordered = interleave_sources(candidates);

        let mut saved_for_lang = 0usize;
        let mut seen_hashes: HashSet<u64> = HashSet::new();

        for cand in ordered {
            if saved_for_lang >= per_lang {
                break;
            }

            let Some((text, ext)) =
                download_and_extract_subtitle(client, &cand.download_url, spec.iso1, &media).await
            else {
                continue;
            };

            let cues = parse_subtitle_cues(&text, &ext);
            if cues.len() < 5 {
                continue;
            }

            let fingerprint = simple_content_fingerprint(&text);
            if !seen_hashes.insert(fingerprint) {
                continue;
            }

            saved_for_lang += 1;
            let sub_filename = if saved_for_lang == 1 {
                format!("{video_stem}.{}.{ext}", spec.iso1)
            } else {
                format!("{video_stem}.{}.{saved_for_lang}.{ext}", spec.iso1)
            };
            let dest_path = parent_dir.join(&sub_filename);

            staged.push(StagedSubtitle {
                lang_iso1: spec.iso1.to_string(),
                source: cand.source,
                release_name: cand.release_name,
                hash_matched: cand.hash_matched,
                ext,
                file_name: sub_filename,
                dest_path,
                text,
                cues,
            });
        }
    }

    // Stage 2: Acquire fast high-precision timing reference (MKV/MP4 track -> Neural Speech VAD -> Hash -> Consensus)
    let auto_sync = settings.auto_sync_subtitles;
    let timing_ref = if auto_sync && !staged.is_empty() {
        let direct = acquire_direct_timing_reference(
            client,
            video_path,
            os_hash_ref_url.as_deref(),
            &media,
        )
        .await;
        if direct.is_some() {
            direct
        } else {
            let cue_sets: Vec<(String, Vec<CueSpan>)> = staged
                .iter()
                .map(|s| (s.file_name.clone(), s.cues.clone()))
                .collect();
            find_consensus_reference(&cue_sets).map(|(winner_name, cues)| TimingReference::Cues {
                source_label: format!("Release consensus ({winner_name}, {} cues)", cues.len()),
                cues,
                is_container_track: false,
            })
        }
    } else {
        None
    };

    let reference_source = timing_ref.as_ref().map(|r| r.source_label().to_string());

    // Stage 3: Align (with strict safety guards) & write UTF-8 BOM files + Undo backups
    let mut downloaded_results = Vec::new();
    for mut item in staged {
        let original_text = item.text.clone();
        let mut synced = false;
        let mut sync_offset_ms = 0i64;
        let mut sync_scale = 1.0f64;
        let mut sync_note = if item.hash_matched {
            "Exact file-hash match".to_string()
        } else if auto_sync && timing_ref.is_none() {
            "Original timing (no embedded/audio ref)".to_string()
        } else {
            "Original timing".to_string()
        };

        if auto_sync {
            if let Some(ref tref) = timing_ref {
                if !item.hash_matched || tref.overrides_hash_match() {
                    let outcome = tref.align(&item.cues);
                    sync_note = outcome.note.clone();
                    if outcome.applied {
                        item.text = apply_time_transform(
                            &item.text,
                            &item.ext,
                            outcome.scale,
                            outcome.offset_ms,
                        );
                        synced = true;
                        sync_offset_ms = outcome.offset_ms;
                        sync_scale = outcome.scale;
                    }
                }
            }
        }

        clear_subtitle_backup(&item.dest_path);
        if synced {
            let _ = write_subtitle_backup(&item.dest_path, &original_text);
        }

        if let Err(e) = write_utf8_bom(&item.dest_path, &item.text) {
            errors.push(format!("Failed writing {}: {e}", item.file_name));
            continue;
        }

        downloaded_results.push(SubtitleFileResult {
            language: item.lang_iso1,
            source: item.source,
            release_name: item.release_name,
            saved_path: item.dest_path.to_string_lossy().to_string(),
            file_name: item.file_name,
            hash_matched: item.hash_matched,
            synced,
            sync_offset_ms,
            sync_scale,
            sync_note,
        });
    }

    Ok(SubtitleFetchReport {
        video_path: video_path.to_string_lossy().to_string(),
        parsed_title: media.clean_title,
        imdb_id,
        reference_source,
        downloaded: downloaded_results,
        errors,
    })
}

/// Lists existing `.srt`/`.ass`/`.ssa`/`.vtt` subtitle files sitting next to a video file.
pub fn list_existing_subtitles(video_path: &Path) -> Result<Vec<ExistingSubtitleInfo>> {
    let parent = video_path
        .parent()
        .ok_or_else(|| DebridError::NotFound("Video directory not found".into()))?;
    let stem = video_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_lowercase();

    let mut out = Vec::new();
    let Ok(entries) = std::fs::read_dir(parent) else {
        return Ok(out);
    };

    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .map(|s| s.to_lowercase())
            .unwrap_or_default();
        if !matches!(ext.as_str(), "srt" | "ass" | "ssa" | "vtt") {
            continue;
        }
        let name = path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_string();
        if !name.to_lowercase().starts_with(&stem) {
            continue;
        }

        let bytes = std::fs::read(&path).unwrap_or_default();
        let text = decode_subtitle_bytes(&bytes, "ar");
        let cues = parse_subtitle_cues(&text, &ext);
        let has_backup = backup_path_for(&path).map(|b| b.exists()).unwrap_or(false);
        out.push(ExistingSubtitleInfo {
            file_name: name,
            file_path: path.to_string_lossy().to_string(),
            size_bytes: bytes.len() as u64,
            cue_count: cues.len(),
            has_backup,
        });
    }

    out.sort_by(|a, b| a.file_name.cmp(&b.file_name));
    Ok(out)
}

/// Re-runs fast high-precision AutoSync (MKV/MP4 embedded track -> Earshot Neural Speech VAD ->
/// OpenSubtitles hash -> Release Consensus) on ALL subtitle files already sitting next to a video!
pub async fn resync_existing_subtitles(
    client: &Client,
    video_path: &Path,
) -> Result<SubtitleFetchReport> {
    if !video_path.exists() {
        return Err(DebridError::NotFound(format!(
            "Video file not found: {}",
            video_path.display()
        )));
    }
    let existing = list_existing_subtitles(video_path)?;
    if existing.is_empty() {
        return Err(DebridError::NotFound(
            "No existing subtitle files found next to this video. Fetch subtitles first.".into(),
        ));
    }

    let file_name = video_path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("video.mkv");
    let media = parse_video_filename(file_name);

    // Load all existing subtitles once
    let mut loaded: Vec<(ExistingSubtitleInfo, String, String, String, Vec<CueSpan>)> = Vec::new();
    let mut errors = Vec::new();
    for sub in existing {
        let p = Path::new(&sub.file_path);
        let ext = p
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("srt")
            .to_lowercase();
        let Ok(raw_bytes) = std::fs::read(p) else {
            errors.push(format!("Could not read {}", sub.file_name));
            continue;
        };
        let lang_hint = extract_lang_hint(&sub.file_name);
        let text = decode_subtitle_bytes(&raw_bytes, &lang_hint);
        let cues = parse_subtitle_cues(&text, &ext);
        loaded.push((sub, ext, lang_hint, text, cues));
    }

    // Try fast local container / Neural Speech VAD first (no network roundtrip needed when available!)
    let mut tref = acquire_direct_timing_reference(client, video_path, None, &media).await;
    let mut imdb_id = None;

    if tref.is_none() {
        // Fallback: check OpenSubtitles exact file-hash match over network
        let hash_info = compute_opensubtitles_hash(video_path);
        imdb_id = resolve_imdb_id(client, &media).await;
        if let (Some(ref imdb), Some((ref h, sz))) = (&imdb_id, &hash_info) {
            let mut specs = Vec::new();
            if let Some(en) = lookup_lang("en") {
                specs.push(en);
            }
            let (_, ref_url) =
                search_opensubtitles_v3(client, &media, imdb, Some((h.as_str(), *sz)), &specs)
                    .await;
            if let Some(ref_url) = ref_url {
                if let Some((text, ext)) =
                    download_and_extract_subtitle(client, &ref_url, "en", &media).await
                {
                    let cues = parse_subtitle_cues(&text, &ext);
                    if cues.len() >= 12 {
                        tref = Some(TimingReference::Cues {
                            source_label: format!(
                                "Hash-matched OpenSubtitles ({} cues)",
                                cues.len()
                            ),
                            cues,
                            is_container_track: false,
                        });
                    }
                }
            }
        }
    }

    if tref.is_none() {
        // Final fallback: Consensus across existing subtitles on disk
        let cue_sets: Vec<(String, Vec<CueSpan>)> = loaded
            .iter()
            .map(|(sub, _, _, _, cues)| (sub.file_name.clone(), cues.clone()))
            .collect();
        tref = find_consensus_reference(&cue_sets).map(|(winner_name, cues)| {
            TimingReference::Cues {
                source_label: format!("Release consensus ({winner_name}, {} cues)", cues.len()),
                cues,
                is_container_track: false,
            }
        });
    }

    let Some(tref) = tref else {
        return Err(DebridError::Other(
            "No reliable timing reference found. Use 'Sync others to this' on a known-good subtitle or shift manually."
                .into(),
        ));
    };

    let mut results = Vec::new();
    for (sub, ext, lang_hint, mut text, cues) in loaded {
        let p = Path::new(&sub.file_path);
        let outcome = tref.align(&cues);

        if outcome.applied {
            ensure_subtitle_backup(p, &text);
            text = apply_time_transform(&text, &ext, outcome.scale, outcome.offset_ms);
            if let Err(e) = write_utf8_bom(p, &text) {
                errors.push(format!("Failed saving {}: {e}", sub.file_name));
                continue;
            }
        }

        results.push(SubtitleFileResult {
            language: lang_hint,
            source: "Local File".into(),
            release_name: sub.file_name.clone(),
            saved_path: sub.file_path,
            file_name: sub.file_name,
            hash_matched: false,
            synced: outcome.applied,
            sync_offset_ms: outcome.offset_ms,
            sync_scale: outcome.scale,
            sync_note: outcome.note,
        });
    }

    Ok(SubtitleFetchReport {
        video_path: video_path.to_string_lossy().to_string(),
        parsed_title: media.clean_title,
        imdb_id,
        reference_source: Some(tref.source_label().to_string()),
        downloaded: results,
        errors,
    })
}

/// Aligns all other subtitle files for a video to match a user-chosen known-good subtitle file!
pub fn sync_subtitles_to_reference(
    video_path: &Path,
    reference_sub_path: &Path,
) -> Result<SubtitleFetchReport> {
    if !reference_sub_path.exists() {
        return Err(DebridError::NotFound(format!(
            "Reference subtitle not found: {}",
            reference_sub_path.display()
        )));
    }
    let existing = list_existing_subtitles(video_path)?;
    let ref_name = reference_sub_path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("reference.srt")
        .to_string();
    let ref_ext = reference_sub_path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("srt")
        .to_lowercase();
    let ref_bytes = std::fs::read(reference_sub_path)?;
    let ref_lang = extract_lang_hint(&ref_name);
    let ref_text = decode_subtitle_bytes(&ref_bytes, &ref_lang);
    let ref_cues = parse_subtitle_cues(&ref_text, &ref_ext);
    if ref_cues.len() < 10 {
        return Err(DebridError::InvalidInput(
            "Reference subtitle has too few timing cues to sync against.".into(),
        ));
    }

    let file_name = video_path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("video.mkv");
    let media = parse_video_filename(file_name);

    let mut results = Vec::new();
    let mut errors = Vec::new();

    for sub in existing {
        let p = Path::new(&sub.file_path);
        let is_self = p
            .to_string_lossy()
            .eq_ignore_ascii_case(&reference_sub_path.to_string_lossy());
        let lang_hint = extract_lang_hint(&sub.file_name);

        if is_self {
            results.push(SubtitleFileResult {
                language: lang_hint,
                source: "Reference".into(),
                release_name: sub.file_name.clone(),
                saved_path: sub.file_path,
                file_name: sub.file_name,
                hash_matched: false,
                synced: false,
                sync_offset_ms: 0,
                sync_scale: 1.0,
                sync_note: "Selected reference (untouched)".into(),
            });
            continue;
        }

        let ext = p
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("srt")
            .to_lowercase();
        let Ok(raw_bytes) = std::fs::read(p) else {
            errors.push(format!("Could not read {}", sub.file_name));
            continue;
        };
        let mut text = decode_subtitle_bytes(&raw_bytes, &lang_hint);
        let cues = parse_subtitle_cues(&text, &ext);
        let outcome = compute_best_alignment(&ref_cues, &cues);

        if outcome.applied {
            ensure_subtitle_backup(p, &text);
            text = apply_time_transform(&text, &ext, outcome.scale, outcome.offset_ms);
            if let Err(e) = write_utf8_bom(p, &text) {
                errors.push(format!("Failed saving {}: {e}", sub.file_name));
                continue;
            }
        }

        results.push(SubtitleFileResult {
            language: lang_hint,
            source: "Local File".into(),
            release_name: sub.file_name.clone(),
            saved_path: sub.file_path,
            file_name: sub.file_name,
            hash_matched: false,
            synced: outcome.applied,
            sync_offset_ms: outcome.offset_ms,
            sync_scale: outcome.scale,
            sync_note: outcome.note,
        });
    }

    Ok(SubtitleFetchReport {
        video_path: video_path.to_string_lossy().to_string(),
        parsed_title: media.clean_title,
        imdb_id: None,
        reference_source: Some(format!("Manual reference: {ref_name} ({} cues)", ref_cues.len())),
        downloaded: results,
        errors,
    })
}

/// Manually nudges a single subtitle file forward or backward by `offset_ms` milliseconds.
/// Automatically backs up the untouched original before the first shift so Undo always works.
pub fn nudge_subtitle_file(sub_path: &Path, offset_ms: i64) -> Result<String> {
    if !sub_path.exists() {
        return Err(DebridError::NotFound(format!(
            "Subtitle not found: {}",
            sub_path.display()
        )));
    }
    let ext = sub_path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("srt")
        .to_lowercase();
    let name = sub_path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("subtitle.srt");
    let raw = std::fs::read(sub_path)?;
    let lang = extract_lang_hint(name);
    let text = decode_subtitle_bytes(&raw, &lang);
    ensure_subtitle_backup(sub_path, &text);
    let shifted = apply_time_transform(&text, &ext, 1.0, offset_ms);
    write_utf8_bom(sub_path, &shifted)?;
    Ok(format!(
        "Shifted {name} by {:+.2}s",
        offset_ms as f64 / 1000.0
    ))
}

/// Restores a subtitle file back to its untouched pre-sync / pre-nudge original backup.
pub fn restore_subtitle_backup(sub_path: &Path) -> Result<String> {
    let bak = backup_path_for(sub_path)
        .ok_or_else(|| DebridError::NotFound("Backup directory unavailable".into()))?;
    if !bak.exists() {
        return Err(DebridError::NotFound(
            "No original backup found for this subtitle. Click 'Fetch Fresh Subs' to re-download clean originals."
                .into(),
        ));
    }
    let orig_text = std::fs::read_to_string(&bak)?;
    write_utf8_bom(sub_path, &orig_text)?;
    let _ = std::fs::remove_file(&bak);
    let name = sub_path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("subtitle.srt");
    Ok(format!("Restored original timing for {name}"))
}

fn backup_path_for(sub_path: &Path) -> Option<PathBuf> {
    use std::hash::{Hash, Hasher};
    let base = if let Some(custom) = BACKUP_BASE_DIR.get() {
        custom.clone()
    } else {
        dirs::data_local_dir()
            .unwrap_or_else(std::env::temp_dir)
            .join("DebridRelay")
            .join("sub_backups")
    };
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    sub_path
        .to_string_lossy()
        .to_lowercase()
        .hash(&mut hasher);
    Some(base.join(format!("{:016x}.bak", hasher.finish())))
}

fn ensure_subtitle_backup(sub_path: &Path, original_text: &str) {
    if let Some(bak) = backup_path_for(sub_path) {
        if !bak.exists() {
            let _ = write_subtitle_backup(sub_path, original_text);
        }
    }
}

fn write_subtitle_backup(sub_path: &Path, original_text: &str) -> std::io::Result<()> {
    if let Some(bak) = backup_path_for(sub_path) {
        if let Some(parent) = bak.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&bak, original_text.as_bytes())?;
    }
    Ok(())
}

fn clear_subtitle_backup(sub_path: &Path) {
    if let Some(bak) = backup_path_for(sub_path) {
        let _ = std::fs::remove_file(bak);
    }
}

fn write_utf8_bom(path: &Path, text: &str) -> std::io::Result<()> {
    let mut bytes_out = Vec::with_capacity(text.len() + 3);
    bytes_out.extend_from_slice(&[0xEF, 0xBB, 0xBF]);
    bytes_out.extend_from_slice(text.as_bytes());
    std::fs::write(path, &bytes_out)
}

fn extract_lang_hint(filename: &str) -> String {
    let parts: Vec<&str> = filename.split('.').collect();
    for p in parts.iter().rev().skip(1) {
        if lookup_lang(p).is_some() {
            return p.to_lowercase();
        }
    }
    "ar".to_string()
}

fn interleave_sources(mut sorted: Vec<SubtitleCandidate>) -> Vec<SubtitleCandidate> {
    if sorted.len() <= 2 {
        return sorted;
    }
    let mut out = Vec::with_capacity(sorted.len());
    out.push(sorted.remove(0));

    let mut buckets: Vec<Vec<SubtitleCandidate>> = Vec::new();
    let mut source_idx: HashMap<String, usize> = HashMap::new();
    for c in sorted {
        if let Some(&idx) = source_idx.get(&c.source) {
            buckets[idx].push(c);
        } else {
            source_idx.insert(c.source.clone(), buckets.len());
            buckets.push(vec![c]);
        }
    }

    let mut depth = 0usize;
    loop {
        let mut added_any = false;
        for b in &buckets {
            if depth < b.len() {
                out.push(b[depth].clone());
                added_any = true;
            }
        }
        if !added_any {
            break;
        }
        depth += 1;
    }

    out
}

/// Computes a dialogue-content fingerprint ignoring SRT sequence numbers, timestamps, `{...}` ASS tags,
/// `<...>` HTML tags, punctuation, and translator-credit headers so re-uploads of the exact same
/// translation with minor tag tweaks are properly deduplicated!
pub fn simple_content_fingerprint(text: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let ass_re = Regex::new(r"\{[^}]*\}").unwrap();
    let html_re = Regex::new(r"<[^>]*>").unwrap();
    let ts_re = Regex::new(r"\d{1,2}:\d{2}:\d{2}[,.]\d{1,3}\s*-->\s*\d{1,2}:\d{2}:\d{2}[,.]\d{1,3}").unwrap();

    // Skip the first ~400 chars (translator credit intros often differ while the dialogue is identical)
    let stripped = ts_re.replace_all(text, " ");
    let stripped = ass_re.replace_all(&stripped, "");
    let stripped = html_re.replace_all(&stripped, "");

    let letters: String = stripped
        .chars()
        .filter(|c| c.is_alphabetic())
        .skip(60)
        .take(2500)
        .collect();

    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    letters.hash(&mut hasher);
    hasher.finish()
}
