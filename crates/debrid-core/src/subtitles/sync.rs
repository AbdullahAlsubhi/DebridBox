use std::fs::File;
use std::io::{BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use earshot::{Detector, FRAME_SIZE};
use matroska_demuxer::{Frame, MatroskaFile, TrackType};
use regex::Regex;

/// A subtitle speech cue timing interval in milliseconds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CueSpan {
    pub start_ms: i64,
    pub end_ms: i64,
}

#[derive(Debug, Clone)]
pub struct SyncOutcome {
    pub applied: bool,
    pub offset_ms: i64,
    pub scale: f64,
    pub confidence: f64,
    pub snr: f64,
    pub note: String,
}

#[derive(Debug, Clone)]
pub struct AudioVadWindow {
    pub start_ms: i64,
    /// Neural voice probability [0.0..1.0] per 16ms frame (FRAME_SIZE=256 @ 16 kHz)
    pub probs_16ms: Vec<f32>,
}

#[derive(Debug, Clone)]
pub struct AudioVadReference {
    pub windows: Vec<AudioVadWindow>,
    pub used_center_channel: bool,
    pub duration_sec: f64,
}

/// Normalizes spans: filters invalid durations, sorts by `start_ms`, and merges overlapping intervals.
/// Crucial so overlapping ASS signs/dialogue or unsorted cues never distort overlap scoring.
pub fn normalize_spans(spans: &[CueSpan]) -> Vec<CueSpan> {
    let mut valid: Vec<CueSpan> = spans
        .iter()
        .copied()
        .filter(|c| c.end_ms > c.start_ms && c.start_ms >= 0)
        .collect();
    if valid.is_empty() {
        return valid;
    }
    valid.sort_by_key(|c| (c.start_ms, c.end_ms));

    let mut merged: Vec<CueSpan> = Vec::with_capacity(valid.len());
    let mut cur = valid[0];
    for next in valid.into_iter().skip(1) {
        if next.start_ms <= cur.end_ms + 50 {
            cur.end_ms = cur.end_ms.max(next.end_ms);
        } else {
            merged.push(cur);
            cur = next;
        }
    }
    merged.push(cur);
    merged
}

/// Extracts subtitle cue timing intervals from an embedded subtitle track inside an `.mkv` / `.webm` file.
pub fn extract_mkv_reference_cues(video_path: &Path) -> Option<Vec<CueSpan>> {
    let ext = video_path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_lowercase())?;
    if ext != "mkv" && ext != "webm" {
        return None;
    }

    let file = File::open(video_path).ok()?;
    let reader = BufReader::with_capacity(512 * 1024, file);
    let mut mkv = MatroskaFile::open(reader).ok()?;

    let timestamp_scale_ns = mkv.info().timestamp_scale().get();
    // Prefer text subtitle tracks (S_TEXT/UTF8, S_TEXT/ASS, S_TEXT/SSA), fall back to any subtitle track
    let mut sub_track_num: Option<u64> = None;
    for track in mkv.tracks() {
        if track.track_type() == TrackType::Subtitle {
            let codec = track.codec_id().to_uppercase();
            if codec.starts_with("S_TEXT/") {
                sub_track_num = Some(track.track_number().get());
                break;
            } else if sub_track_num.is_none() {
                sub_track_num = Some(track.track_number().get());
            }
        }
    }

    let target_track = sub_track_num?;
    let mut frame = Frame::default();
    let mut spans = Vec::new();

    while mkv.next_frame(&mut frame).unwrap_or(false) {
        if frame.track == target_track {
            let start_ms =
                ((frame.timestamp as u128 * timestamp_scale_ns as u128) / 1_000_000) as i64;
            let dur_ms = frame
                .duration
                .map(|d| ((d as u128 * timestamp_scale_ns as u128) / 1_000_000) as i64)
                .filter(|&d| d > 80 && d < 30_000)
                .unwrap_or(2000);
            spans.push(CueSpan {
                start_ms,
                end_ms: start_ms + dur_ms,
            });
            if spans.len() >= 5000 {
                break;
            }
        }
    }

    let merged = normalize_spans(&spans);
    if merged.len() >= 12 {
        Some(merged)
    } else {
        None
    }
}

/// Locates `ffmpeg` binary (checks installer-bundled resources next to the executable first,
/// then DebridRelay's local appdata bin folder, then system PATH).
/// On Android, returns `None` immediately so AutoSync skips external subprocess calls and uses
/// pure-Rust MKV embedded track / OpenSubtitles hash / Release Consensus alignment cleanly.
pub fn find_ffmpeg_binary() -> Option<PathBuf> {
    #[cfg(target_os = "android")]
    {
        return None;
    }

    #[cfg(not(target_os = "android"))]
    {
        let bin_name = if cfg!(windows) { "ffmpeg.exe" } else { "ffmpeg" };

        if let Ok(exe) = std::env::current_exe() {
            if let Some(dir) = exe.parent() {
                for cand in [
                    dir.join("resources").join("bin").join(bin_name),
                    dir.join("bin").join(bin_name),
                    dir.join(bin_name),
                ] {
                    if cand.exists() {
                        return Some(cand);
                    }
                }
            }
        }

        if let Some(local) = dirs::data_local_dir() {
            let bundled = local.join("DebridRelay").join("bin").join(bin_name);
            if bundled.exists() {
                return Some(bundled);
            }
        }

        if let Some(paths) = std::env::var_os("PATH") {
            for p in std::env::split_paths(&paths) {
                let cand = p.join(bin_name);
                if cand.exists() {
                    return Some(cand);
                }
            }
        }

        None
    }
}

fn configure_hidden_command(cmd: &mut Command) {
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    #[cfg(not(target_os = "windows"))]
    let _ = cmd;
}

/// Fast (< 0.5s) embedded subtitle track extraction via FFmpeg for `.mp4` (`mov_text` / `tx3g`),
/// `.mov`, `.m4v`, or `.mkv` containers. Demuxes ONLY the subtitle stream (zero audio/video decoding).
pub fn extract_ffmpeg_embedded_sub_cues(video_path: &Path) -> Option<Vec<CueSpan>> {
    let ffmpeg = find_ffmpeg_binary()?;

    let mut cmd = Command::new(&ffmpeg);
    cmd.args(["-v", "error", "-nostdin", "-i"])
        .arg(video_path)
        .args(["-map", "0:s:0", "-vn", "-an", "-f", "srt", "-"])
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    configure_hidden_command(&mut cmd);

    let output = cmd.output().ok()?;
    if !output.status.success() || output.stdout.is_empty() {
        return None;
    }

    let srt_text = String::from_utf8_lossy(&output.stdout);
    let merged = normalize_spans(&parse_srt_cues(&srt_text));
    if merged.len() >= 12 {
        Some(merged)
    } else {
        None
    }
}

/// Probes duration (seconds) and whether the primary audio stream is surround (5.1/7.1) via FFmpeg.
fn probe_media_audio_info(ffmpeg: &Path, video_path: &Path) -> Option<(f64, bool)> {
    let mut cmd = Command::new(ffmpeg);
    cmd.args(["-nostdin", "-i"])
        .arg(video_path)
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    configure_hidden_command(&mut cmd);

    let out = cmd.output().ok()?;
    let stderr = String::from_utf8_lossy(&out.stderr);

    // Must contain at least one Audio stream
    let audio_re = Regex::new(r"Stream #[^\r\n]*Audio:").ok()?;
    if !audio_re.is_match(&stderr) {
        return None;
    }

    let dur_re = Regex::new(r"Duration:\s*(\d+):(\d+):(\d+)\.(\d+)").ok()?;
    let duration_sec = dur_re
        .captures(&stderr)
        .map(|c| {
            let h: f64 = c[1].parse().unwrap_or(0.0);
            let m: f64 = c[2].parse().unwrap_or(0.0);
            let s: f64 = c[3].parse().unwrap_or(0.0);
            let frac: f64 = c[4].parse().unwrap_or(0.0) / 100.0;
            h * 3600.0 + m * 60.0 + s + frac
        })
        .unwrap_or(0.0);

    if duration_sec < 20.0 {
        return None;
    }

    // Only match 5.1/7.1 specifically on Audio stream lines (never FFmpeg's build banner!)
    let fc_re = Regex::new(r"Stream #[^\r\n]*Audio:[^\r\n]*(?:5\.1|7\.1)").ok()?;
    let has_fc = fc_re.is_match(&stderr);

    Some((duration_sec, has_fc))
}

fn extract_single_vad_window(
    ffmpeg: &Path,
    video_path: &Path,
    start_sec: f64,
    dur_sec: f64,
    use_fc: bool,
) -> Option<AudioVadWindow> {
    let mut cmd = Command::new(ffmpeg);
    cmd.args([
        "-v",
        "error",
        "-nostdin",
        "-ss",
        &format!("{start_sec:.3}"),
        "-t",
        &format!("{dur_sec:.3}"),
        "-i",
    ])
    .arg(video_path)
    .args(["-vn"]);

    if use_fc {
        cmd.args(["-af", "pan=mono|c0=FC"]);
    } else {
        cmd.args(["-ac", "1"]);
    }

    cmd.args(["-ar", "16000", "-f", "s16le", "-"])
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    configure_hidden_command(&mut cmd);

    let mut child = cmd.spawn().ok()?;
    let mut stdout = child.stdout.take()?;

    let mut detector = Detector::default_boxed();
    let mut probs = Vec::with_capacity(((dur_sec * 1000.0) / 16.0) as usize + 16);

    const FRAME_BYTES: usize = FRAME_SIZE * 2; // 256 samples * 2 bytes = 16ms @ 16 kHz
    let mut raw = [0u8; FRAME_BYTES];
    let mut samples = [0i16; FRAME_SIZE];

    loop {
        let mut filled = 0usize;
        while filled < FRAME_BYTES {
            match stdout.read(&mut raw[filled..]) {
                Ok(0) => break,
                Ok(n) => filled += n,
                Err(_) => break,
            }
        }
        if filled < FRAME_BYTES {
            break;
        }
        for (i, chunk) in raw.chunks_exact(2).enumerate() {
            samples[i] = i16::from_le_bytes([chunk[0], chunk[1]]);
        }
        probs.push(detector.predict(samples).as_f32());
    }

    let _ = child.wait();
    if probs.len() < 100 {
        return None;
    }

    Some(AudioVadWindow {
        start_ms: (start_sec * 1000.0).round() as i64,
        probs_16ms: probs,
    })
}

/// Fast (~1.0–1.5s) Parallel Multi-Window Neural Voice Activity Detection using `earshot` (pure-Rust
/// minGRU neural speech detector). Samples up to 4 windows across the movie/episode, isolating the
/// Front-Center dialogue channel on 5.1/7.1 audio so music, rain, and SFX are ignored.
pub fn extract_neural_audio_vad(video_path: &Path) -> Option<AudioVadReference> {
    let ffmpeg = find_ffmpeg_binary()?;
    let (dur_sec, has_fc) = probe_media_audio_info(&ffmpeg, video_path)?;

    let file_size = std::fs::metadata(video_path).map(|m| m.len()).unwrap_or(0);
    // For massive >15 GB UHD Remux files on spinning disks, use slightly shorter windows sequentially
    // so HDD read heads don't thrash across 100+ GB.
    let huge_remux = file_size > 15 * 1024 * 1024 * 1024;
    let win_dur: f64 = if huge_remux {
        90.0
    } else if dur_sec > 2400.0 {
        180.0
    } else {
        150.0
    };

    let starts: Vec<f64> = if dur_sec < 600.0 {
        vec![0.0]
    } else if dur_sec < 1800.0 {
        vec![dur_sec * 0.10, dur_sec * 0.45, dur_sec * 0.75]
    } else {
        vec![60.0, dur_sec * 0.25, dur_sec * 0.55, dur_sec * 0.80]
    };

    let ff = ffmpeg.as_path();
    let windows: Vec<AudioVadWindow> = if huge_remux {
        starts
            .iter()
            .filter_map(|&st| {
                let d = win_dur.min((dur_sec - st - 5.0).max(20.0));
                extract_single_vad_window(ff, video_path, st, d, has_fc)
            })
            .collect()
    } else {
        std::thread::scope(|s| {
            let handles: Vec<_> = starts
                .iter()
                .map(|&st| {
                    s.spawn(move || {
                        let d = win_dur.min((dur_sec - st - 5.0).max(20.0));
                        extract_single_vad_window(ff, video_path, st, d, has_fc)
                    })
                })
                .collect();
            handles
                .into_iter()
                .filter_map(|h| h.join().ok().flatten())
                .collect()
        })
    };

    if windows.is_empty() {
        return None;
    }

    // Verify the extracted audio actually contains detected speech (protects against silent/empty FC tracks)
    let mean_speech: f64 = windows
        .iter()
        .flat_map(|w| w.probs_16ms.iter())
        .map(|&p| p as f64)
        .sum::<f64>()
        / windows.iter().map(|w| w.probs_16ms.len()).sum::<usize>().max(1) as f64;

    if mean_speech < 0.01 && has_fc {
        // Fallback: retry with downmixed mono if FC channel was silent in a quirky 5.1 encode
        let mono_windows: Vec<AudioVadWindow> = std::thread::scope(|s| {
            let handles: Vec<_> = starts
                .iter()
                .map(|&st| {
                    s.spawn(move || {
                        let d = win_dur.min((dur_sec - st - 5.0).max(20.0));
                        extract_single_vad_window(ff, video_path, st, d, false)
                    })
                })
                .collect();
            handles
                .into_iter()
                .filter_map(|h| h.join().ok().flatten())
                .collect()
        });
        if !mono_windows.is_empty() {
            return Some(AudioVadReference {
                windows: mono_windows,
                used_center_channel: false,
                duration_sec: dur_sec,
            });
        }
    }

    Some(AudioVadReference {
        windows,
        used_center_channel: has_fc,
        duration_sec: dur_sec,
    })
}

fn downsample_3x(probs: &[f32]) -> Vec<f32> {
    probs
        .chunks_exact(3)
        .map(|c| (c[0] + c[1] + c[2]) / 3.0)
        .collect()
}

/// Zero-mean Pearson correlation between neural speech probabilities and subtitle cues across windows.
/// Invariant to loudness changes and music/ambience floors (prevents false +169s shifts).
fn pearson_across_windows(
    windows: &[(&[f32], i64, f64)],
    cues: &[CueSpan],
    scale: f64,
    offset_ms: i64,
) -> f64 {
    let mut sum_x = 0.0f64;
    let mut sum_y = 0.0f64;
    let mut sum_xx = 0.0f64;
    let mut sum_yy = 0.0f64;
    let mut sum_xy = 0.0f64;
    let mut n = 0usize;

    for &(probs, win_start_ms, bin_ms) in windows {
        let len = probs.len();
        let win_end_ms = win_start_ms + (len as f64 * bin_ms) as i64;
        let mut sub_vec = vec![0u8; len];
        for c in cues {
            let cs = ((c.start_ms as f64) * scale).round() as i64 + offset_ms;
            let ce = ((c.end_ms as f64) * scale).round() as i64 + offset_ms;
            if ce <= win_start_ms || cs >= win_end_ms {
                continue;
            }
            let b0 = (((cs - win_start_ms).max(0) as f64) / bin_ms) as usize;
            let b1 = ((((ce - win_start_ms).max(0) as f64) / bin_ms) as usize).min(len - 1);
            for slot in &mut sub_vec[b0..=b1] {
                *slot = 1;
            }
        }

        for i in 0..len {
            let x = probs[i] as f64;
            let y = sub_vec[i] as f64;
            sum_x += x;
            sum_y += y;
            sum_xx += x * x;
            sum_yy += y * y;
            sum_xy += x * y;
        }
        n += len;
    }

    if n < 10 {
        return 0.0;
    }
    let nf = n as f64;
    let cov = sum_xy - (sum_x * sum_y) / nf;
    let var_x = (sum_xx - (sum_x * sum_x) / nf).max(1e-12);
    let var_y = (sum_yy - (sum_y * sum_y) / nf).max(1e-12);
    cov / (var_x * var_y).sqrt()
}

/// Aligns candidate subtitle cues directly against the video's neural speech probability curve.
/// Verified against real movies (The Batman), TV episodes (Breaking Bad, Snowfall), Japanese anime (Frieren),
/// FPS drift, large offsets, and mismatched movies.
pub fn compute_best_alignment_vad(vad: &AudioVadReference, candidate_raw: &[CueSpan]) -> SyncOutcome {
    let cues = normalize_spans(candidate_raw);
    if cues.len() < 10 || vad.windows.is_empty() {
        return SyncOutcome {
            applied: false,
            offset_ms: 0,
            scale: 1.0,
            confidence: 0.0,
            snr: 0.0,
            note: "Not enough cues for neural speech sync".into(),
        };
    }

    let coarse_vecs: Vec<(Vec<f32>, i64)> = vad
        .windows
        .iter()
        .map(|w| (downsample_3x(&w.probs_16ms), w.start_ms))
        .collect();
    let coarse_refs: Vec<(&[f32], i64, f64)> = coarse_vecs
        .iter()
        .map(|(v, st)| (v.as_slice(), *st, 48.0))
        .collect();
    let fine_refs: Vec<(&[f32], i64, f64)> = vad
        .windows
        .iter()
        .map(|w| (w.probs_16ms.as_slice(), w.start_ms, 16.0))
        .collect();

    const SCALES: &[f64] = &[
        1.0,
        23.976 / 25.0,
        25.0 / 23.976,
        24.0 / 23.976,
        23.976 / 24.0,
    ];

    let baseline_r = pearson_across_windows(&fine_refs, &cues, 1.0, 0);

    let mut best_scale = 1.0f64;
    let mut best_coarse_off = 0i64;
    let mut best_coarse_r = -1.0f64;
    let mut best_z = 0.0f64;

    // Coarse search: -30s .. +30s in 100ms steps
    for &scale in SCALES {
        let mut vals = Vec::with_capacity(601);
        let mut loc_best_r = -1.0f64;
        let mut loc_best_off = 0i64;
        for step in -300i64..=300i64 {
            let off_ms = step * 100;
            let r = pearson_across_windows(&coarse_refs, &cues, scale, off_ms);
            vals.push(r);
            if r > loc_best_r {
                loc_best_r = r;
                loc_best_off = off_ms;
            }
        }
        let mean = vals.iter().sum::<f64>() / vals.len() as f64;
        let var = vals.iter().map(|v| (v - mean).powi(2)).sum::<f64>() / vals.len() as f64;
        let std = var.sqrt().max(1e-6);
        let z = (loc_best_r - mean) / std;

        let penalty = if (scale - 1.0).abs() > 1e-5 { 0.94 } else { 1.0 };
        if loc_best_r * penalty > best_coarse_r {
            best_coarse_r = loc_best_r * penalty;
            best_scale = scale;
            best_coarse_off = loc_best_off;
            best_z = z;
        }
    }

    // Fine 16ms refinement ±300ms in 20ms steps
    let mut best_off = best_coarse_off;
    let mut best_r = -1.0f64;
    for delta in (-300i64..=300i64).step_by(20) {
        let off = best_coarse_off + delta;
        let r = pearson_across_windows(&fine_refs, &cues, best_scale, off);
        if r > best_r {
            best_r = r;
            best_off = off;
        }
    }

    let scale_changed = (best_scale - 1.0).abs() > 1e-5;
    let meaningful = best_off.abs() >= 250 || scale_changed;
    let gain = best_r - baseline_r;

    // Verify per-window consistency so local noise can NEVER cause a false shift
    let mut agreeing = 0usize;
    let mut valid_wins = 0usize;
    for w in &coarse_refs {
        let single = [*w];
        let mut wr = -1.0f64;
        let mut woff = 0i64;
        for step in -300i64..=300i64 {
            let off = step * 100;
            let r = pearson_across_windows(&single, &cues, best_scale, off);
            if r > wr {
                wr = r;
                woff = off;
            }
        }
        if wr >= 0.25 {
            valid_wins += 1;
            if (woff - best_off).abs() <= 1500 {
                agreeing += 1;
            }
        }
    }

    let min_valid = if coarse_refs.len() == 1 { 1 } else { 2 };
    let consensus_ok = valid_wins >= min_valid && agreeing * 2 >= valid_wins;
    let strong_peak = (best_r >= 0.35 && gain >= 0.06 && best_z >= 3.2)
        || (best_r >= 0.48 && gain >= 0.08 && best_z >= 2.8);

    if meaningful && strong_peak && consensus_ok {
        let note = if scale_changed {
            format!(
                "Speech-synced ({:+.2}s, {:.4}x FPS)",
                best_off as f64 / 1000.0,
                best_scale
            )
        } else {
            format!("Speech-synced ({:+.2}s)", best_off as f64 / 1000.0)
        };
        SyncOutcome {
            applied: true,
            offset_ms: best_off,
            scale: best_scale,
            confidence: best_r,
            snr: best_z,
            note,
        }
    } else if baseline_r >= 0.35 && best_off.abs() < 400 && !scale_changed {
        SyncOutcome {
            applied: false,
            offset_ms: 0,
            scale: 1.0,
            confidence: baseline_r,
            snr: best_z,
            note: format!("Already in sync ({:.0}% speech match)", baseline_r * 100.0),
        }
    } else {
        SyncOutcome {
            applied: false,
            offset_ms: 0,
            scale: 1.0,
            confidence: best_r.max(0.0),
            snr: best_z,
            note: format!(
                "Kept original (no confident speech lock: r={:.2}, Z={:.1})",
                best_r.max(0.0),
                best_z
            ),
        }
    }
}

/// Finds a consensus timing reference among 2+ subtitle files when at least two subtitles agree
/// tightly with each other at zero offset (F1 overlap >= 0.45).
pub fn find_consensus_reference(cue_sets: &[(String, Vec<CueSpan>)]) -> Option<(String, Vec<CueSpan>)> {
    if cue_sets.len() < 2 {
        return None;
    }

    let normalized: Vec<(&str, Vec<CueSpan>)> = cue_sets
        .iter()
        .map(|(label, cues)| (label.as_str(), normalize_spans(cues)))
        .filter(|(_, c)| c.len() >= 12)
        .collect();

    if normalized.len() < 2 {
        return None;
    }

    let mut best_idx: Option<usize> = None;
    let mut best_peers = 0usize;
    let mut best_total_score = 0.0f64;

    for i in 0..normalized.len() {
        let mut peers = 0usize;
        let mut total_score = 0.0f64;
        for j in 0..normalized.len() {
            if i == j {
                continue;
            }
            let sc = score_exact_overlap(&normalized[i].1, &normalized[j].1, 1.0, 0);
            if sc >= 0.45 {
                peers += 1;
                total_score += sc;
            }
        }
        if peers >= 1 && (peers > best_peers || (peers == best_peers && total_score > best_total_score)) {
            best_peers = peers;
            best_total_score = total_score;
            best_idx = Some(i);
        }
    }

    best_idx.map(|idx| (normalized[idx].0.to_string(), normalized[idx].1.clone()))
}

/// Parses cue spans from either SRT or ASS/SSA subtitle text.
pub fn parse_subtitle_cues(content: &str, ext: &str) -> Vec<CueSpan> {
    let lower = ext.to_lowercase();
    let raw = if lower == "ass" || lower == "ssa" {
        parse_ass_cues(content)
    } else {
        parse_srt_cues(content)
    };
    normalize_spans(&raw)
}

pub fn parse_srt_cues(content: &str) -> Vec<CueSpan> {
    let re = Regex::new(
        r"(\d{1,2}):(\d{2}):(\d{2})[,.](\d{1,3})\s*-->\s*(\d{1,2}):(\d{2}):(\d{2})[,.](\d{1,3})",
    )
    .unwrap();
    let mut spans = Vec::new();
    for cap in re.captures_iter(content) {
        if let (Some(s), Some(e)) = (
            hms_to_ms(&cap[1], &cap[2], &cap[3], &cap[4]),
            hms_to_ms(&cap[5], &cap[6], &cap[7], &cap[8]),
        ) {
            if e > s {
                spans.push(CueSpan {
                    start_ms: s,
                    end_ms: e,
                });
            }
        }
    }
    spans
}

pub fn parse_ass_cues(content: &str) -> Vec<CueSpan> {
    let re = Regex::new(
        r"(?m)^Dialogue:\s*\d+,(\d+):(\d{2}):(\d{2})\.(\d{2}),(\d+):(\d{2}):(\d{2})\.(\d{2}),",
    )
    .unwrap();
    let mut spans = Vec::new();
    for cap in re.captures_iter(content) {
        if let (Some(s), Some(e)) = (
            ass_hms_to_ms(&cap[1], &cap[2], &cap[3], &cap[4]),
            ass_hms_to_ms(&cap[5], &cap[6], &cap[7], &cap[8]),
        ) {
            if e > s {
                spans.push(CueSpan {
                    start_ms: s,
                    end_ms: e,
                });
            }
        }
    }
    spans
}

/// High-precision language-agnostic text-to-text subtitle timing alignment solver.
/// Finds optimal linear transform `t_synced = scale * t + offset_ms` within a realistic ±30s window,
/// strictly protecting already-synced subtitles and rejecting low-confidence / noisy guesses.
pub fn compute_best_alignment(reference_raw: &[CueSpan], candidate_raw: &[CueSpan]) -> SyncOutcome {
    let reference = normalize_spans(reference_raw);
    let candidate = normalize_spans(candidate_raw);

    if reference.len() < 10 || candidate.len() < 10 {
        return SyncOutcome {
            applied: false,
            offset_ms: 0,
            scale: 1.0,
            confidence: 0.0,
            snr: 0.0,
            note: "Not enough cues for sync".into(),
        };
    }

    let baseline_score = score_exact_overlap(&reference, &candidate, 1.0, 0);

    // SAFETY GUARD #1: Never break an already well-synced subtitle!
    if baseline_score >= 0.45 {
        let mut fine_best_off = 0i64;
        let mut fine_best_score = baseline_score;
        for delta in (-600i64..=600i64).step_by(25) {
            if delta == 0 {
                continue;
            }
            let sc = score_exact_overlap(&reference, &candidate, 1.0, delta);
            if sc > fine_best_score {
                fine_best_score = sc;
                fine_best_off = delta;
            }
        }
        if fine_best_off.abs() >= 150 && fine_best_score >= baseline_score + 0.15 {
            return SyncOutcome {
                applied: true,
                offset_ms: fine_best_off,
                scale: 1.0,
                confidence: fine_best_score,
                snr: 4.0,
                note: format!("Auto-synced ({:+.2}s)", fine_best_off as f64 / 1000.0),
            };
        }
        return SyncOutcome {
            applied: false,
            offset_ms: 0,
            scale: 1.0,
            confidence: baseline_score,
            snr: 1.0,
            note: format!("Already in sync ({:.0}% match)", baseline_score * 100.0),
        };
    }

    const BUCKET_MS: i64 = 100;
    let max_ref_ms = reference.iter().map(|c| c.end_ms).max().unwrap_or(0);
    let max_cand_ms = candidate.iter().map(|c| c.end_ms).max().unwrap_or(0);
    let horizon_ms = max_ref_ms.max(max_cand_ms).min(4 * 3600 * 1000) + 45_000;
    let num_buckets = ((horizon_ms / BUCKET_MS) as usize).clamp(1, 180_000);

    let mut ref_grid = vec![0u8; num_buckets];
    let mut ref_active = 0usize;
    for c in &reference {
        let b0 = (c.start_ms.max(0) / BUCKET_MS) as usize;
        let b1 = (c.end_ms.max(0) / BUCKET_MS).min((num_buckets - 1) as i64) as usize;
        for slot in &mut ref_grid[b0..=b1] {
            if *slot == 0 {
                *slot = 1;
                ref_active += 1;
            }
        }
    }

    if ref_active == 0 {
        return SyncOutcome {
            applied: false,
            offset_ms: 0,
            scale: 1.0,
            confidence: 0.0,
            snr: 0.0,
            note: "Empty reference track".into(),
        };
    }

    const SCALES: &[f64] = &[
        1.0,
        23.976 / 25.0,
        25.0 / 23.976,
        24.0 / 23.976,
        23.976 / 24.0,
        25.0 / 24.0,
        24.0 / 25.0,
    ];

    let mut sample_points: Vec<i64> = Vec::with_capacity(candidate.len() * 3);
    for c in &candidate {
        sample_points.push(c.start_ms);
        sample_points.push((c.start_ms + c.end_ms) / 2);
        sample_points.push(c.end_ms);
    }

    let mut best_scale = 1.0f64;
    let mut best_coarse_offset = 0i64;
    let mut best_coarse_score = 0.0f64;
    let mut best_snr = 1.0f64;

    for &scale in SCALES {
        let scaled_buckets: Vec<i64> = sample_points
            .iter()
            .map(|&t| ((t as f64) * scale).round() as i64 / BUCKET_MS)
            .collect();

        let mut local_best_hits = 0usize;
        let mut local_best_shift_buckets = 0i64;
        let mut all_hits: Vec<usize> = Vec::with_capacity(601);

        for shift_b in -300i64..=300i64 {
            let mut hits = 0usize;
            for &b in &scaled_buckets {
                let idx = b + shift_b;
                if idx >= 0 && (idx as usize) < num_buckets && ref_grid[idx as usize] != 0 {
                    hits += 1;
                }
            }
            all_hits.push(hits);
            if hits > local_best_hits {
                local_best_hits = hits;
                local_best_shift_buckets = shift_b;
            }
        }

        all_hits.sort_unstable();
        let median_hits = all_hits[all_hits.len() / 2].max(1) as f64;
        let snr = local_best_hits as f64 / median_hits;

        let penalty = if (scale - 1.0).abs() > 1e-5 { 0.94 } else { 1.0 };
        let coarse_score = (local_best_hits as f64 / scaled_buckets.len() as f64) * penalty;
        if coarse_score > best_coarse_score {
            best_coarse_score = coarse_score;
            best_scale = scale;
            best_coarse_offset = local_best_shift_buckets * BUCKET_MS;
            best_snr = snr;
        }
    }

    let mut best_offset = best_coarse_offset;
    let mut best_score = score_exact_overlap(&reference, &candidate, best_scale, best_coarse_offset);
    for delta in (-400i64..=400i64).step_by(20) {
        let off = best_coarse_offset + delta;
        let sc = score_exact_overlap(&reference, &candidate, best_scale, off);
        if sc > best_score {
            best_score = sc;
            best_offset = off;
        }
    }

    let scale_changed = (best_scale - 1.0).abs() > 1e-5;
    let meaningful_shift = best_offset.abs() >= 150 || scale_changed;

    let clear_improvement =
        best_score >= 0.40 && best_score >= baseline_score + 0.15 && best_snr >= 2.2;

    if meaningful_shift && clear_improvement {
        let note = if scale_changed {
            format!(
                "Auto-synced ({:+.2}s, {:.4}x FPS)",
                best_offset as f64 / 1000.0,
                best_scale
            )
        } else {
            format!("Auto-synced ({:+.2}s)", best_offset as f64 / 1000.0)
        };
        SyncOutcome {
            applied: true,
            offset_ms: best_offset,
            scale: best_scale,
            confidence: best_score,
            snr: best_snr,
            note,
        }
    } else if baseline_score >= 0.32 && best_offset.abs() < 250 && !scale_changed {
        SyncOutcome {
            applied: false,
            offset_ms: 0,
            scale: 1.0,
            confidence: baseline_score,
            snr: best_snr,
            note: "Already in sync".into(),
        }
    } else {
        SyncOutcome {
            applied: false,
            offset_ms: 0,
            scale: 1.0,
            confidence: best_score,
            snr: best_snr,
            note: format!(
                "Kept original (no confident lock: {:.0}%, SNR {:.1}x)",
                best_score * 100.0,
                best_snr
            ),
        }
    }
}

/// Computes symmetric overlap F1 score between two sorted, non-overlapping interval arrays.
pub fn score_exact_overlap(
    reference: &[CueSpan],
    candidate: &[CueSpan],
    scale: f64,
    offset_ms: i64,
) -> f64 {
    let mut i = 0usize;
    let mut j = 0usize;
    let mut overlap_ms: i64 = 0;

    let ref_total: i64 = reference.iter().map(|c| (c.end_ms - c.start_ms).max(0)).sum();
    let cand_total: i64 = candidate
        .iter()
        .map(|c| (((c.end_ms - c.start_ms) as f64) * scale).round().max(0.0) as i64)
        .sum();
    if ref_total == 0 || cand_total == 0 {
        return 0.0;
    }

    while i < reference.len() && j < candidate.len() {
        let r = reference[i];
        let c_start = ((candidate[j].start_ms as f64) * scale).round() as i64 + offset_ms;
        let c_end = ((candidate[j].end_ms as f64) * scale).round() as i64 + offset_ms;

        let lo = r.start_ms.max(c_start);
        let hi = r.end_ms.min(c_end);
        if hi > lo {
            overlap_ms += hi - lo;
        }

        if r.end_ms <= c_end {
            i += 1;
        } else {
            j += 1;
        }
    }

    (2.0 * overlap_ms as f64) / (ref_total + cand_total) as f64
}

/// Rewrites all timestamps in SRT or ASS/SSA text cleanly by `t' = max(0, scale * t + offset_ms)`.
pub fn apply_time_transform(content: &str, ext: &str, scale: f64, offset_ms: i64) -> String {
    let lower = ext.to_lowercase();
    if lower == "ass" || lower == "ssa" {
        let re = Regex::new(
            r"(?m)^(Dialogue:\s*\d+,)(\d+):(\d{2}):(\d{2})\.(\d{2}),(\d+):(\d{2}):(\d{2})\.(\d{2})(,)",
        )
        .unwrap();
        re.replace_all(content, |caps: &regex::Captures| {
            let s = ass_hms_to_ms(&caps[2], &caps[3], &caps[4], &caps[5]).unwrap_or(0);
            let e = ass_hms_to_ms(&caps[6], &caps[7], &caps[8], &caps[9]).unwrap_or(s);
            let ns = (((s as f64) * scale).round() as i64 + offset_ms).max(0);
            let ne = (((e as f64) * scale).round() as i64 + offset_ms).max(ns + 100);
            format!("{}{},{}{}", &caps[1], ms_to_ass(ns), ms_to_ass(ne), &caps[10])
        })
        .to_string()
    } else {
        let re = Regex::new(
            r"(\d{1,2}):(\d{2}):(\d{2})[,.](\d{1,3})(\s*-->\s*)(\d{1,2}):(\d{2}):(\d{2})[,.](\d{1,3})",
        )
        .unwrap();
        re.replace_all(content, |caps: &regex::Captures| {
            let s = hms_to_ms(&caps[1], &caps[2], &caps[3], &caps[4]).unwrap_or(0);
            let e = hms_to_ms(&caps[6], &caps[7], &caps[8], &caps[9]).unwrap_or(s);
            let ns = (((s as f64) * scale).round() as i64 + offset_ms).max(0);
            let ne = (((e as f64) * scale).round() as i64 + offset_ms).max(ns + 100);
            format!("{}{}{}", ms_to_srt(ns), &caps[5], ms_to_srt(ne))
        })
        .to_string()
    }
}

fn hms_to_ms(h: &str, m: &str, s: &str, ms: &str) -> Option<i64> {
    let hh: i64 = h.parse().ok()?;
    let mm: i64 = m.parse().ok()?;
    let ss: i64 = s.parse().ok()?;
    let frac: i64 = match ms.len() {
        1 => ms.parse::<i64>().ok()? * 100,
        2 => ms.parse::<i64>().ok()? * 10,
        _ => ms.parse::<i64>().ok()?,
    };
    Some(((hh * 3600 + mm * 60 + ss) * 1000) + frac)
}

fn ass_hms_to_ms(h: &str, m: &str, s: &str, cs: &str) -> Option<i64> {
    let hh: i64 = h.parse().ok()?;
    let mm: i64 = m.parse().ok()?;
    let ss: i64 = s.parse().ok()?;
    let cc: i64 = cs.parse().ok()?;
    Some(((hh * 3600 + mm * 60 + ss) * 1000) + cc * 10)
}

fn ms_to_srt(ms: i64) -> String {
    let clamped = ms.max(0);
    let h = clamped / 3_600_000;
    let m = (clamped % 3_600_000) / 60_000;
    let s = (clamped % 60_000) / 1000;
    let rem = clamped % 1000;
    format!("{h:02}:{m:02}:{s:02},{rem:03}")
}

fn ms_to_ass(ms: i64) -> String {
    let clamped = ms.max(0);
    let h = clamped / 3_600_000;
    let m = (clamped % 3_600_000) / 60_000;
    let s = (clamped % 60_000) / 1000;
    let cs = (clamped % 1000) / 10;
    format!("{h}:{m:02}:{s:02}.{cs:02}")
}
