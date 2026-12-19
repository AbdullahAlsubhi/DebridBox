use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use regex::Regex;
use reqwest::Client;
use serde::Deserialize;

const VIDEO_EXTS: &[&str] = &[
    "mkv", "mp4", "avi", "mov", "m4v", "webm", "ts", "m2ts", "wmv", "flv",
];

pub fn is_video_file(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|ext| VIDEO_EXTS.contains(&ext.to_lowercase().as_str()))
        .unwrap_or(false)
}

#[derive(Debug, Clone)]
pub struct ParsedMedia {
    pub raw_filename: String,
    pub clean_title: String,
    pub year: Option<u32>,
    pub season: Option<u32>,
    pub episode: Option<u32>,
    pub is_series: bool,
    pub is_anime: bool,
    pub release_tokens: Vec<String>,
}

pub fn parse_video_filename(filename: &str) -> ParsedMedia {
    let stem = Path::new(filename)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or(filename);

    let lower = stem.to_lowercase();
    let is_anime = lower.contains("subsplease")
        || lower.contains("erai-raws")
        || lower.contains("judas")
        || lower.contains("ember")
        || lower.contains("horriblesubs")
        || lower.contains("toonshub")
        || lower.contains("b-global")
        || lower.contains("varyg")
        || stem.starts_with('[');

    // Strip leading [ReleaseGroup] tags common in anime
    let lead_bracket_re = Regex::new(r"^(\s*\[[^\]]+\]\s*)+").unwrap();
    let without_lead = lead_bracket_re.replace(stem, "").to_string();

    // Detect SxxExx or NxNN
    let sxe_re = Regex::new(r"(?i)\bS(\d{1,2})\s*E(\d{1,3})\b").unwrap();
    let nxn_re = Regex::new(r"(?i)\b(\d{1,2})x(\d{1,3})\b").unwrap();
    let anime_ep_re = Regex::new(r"(?i)(?:\s-\s|\bE|\bEP\.?\s*|\bEpisode\s*)(\d{1,3})\b").unwrap();
    let year_re = Regex::new(r"\b(19[5-9]\d|20[0-3]\d)\b").unwrap();

    let mut season: Option<u32> = None;
    let mut episode: Option<u32> = None;
    let mut cut_pos: Option<usize> = None;

    if let Some(cap) = sxe_re.captures(&without_lead) {
        season = cap.get(1).and_then(|m| m.as_str().parse().ok());
        episode = cap.get(2).and_then(|m| m.as_str().parse().ok());
        cut_pos = cap.get(0).map(|m| m.start());
    } else if let Some(cap) = nxn_re.captures(&without_lead) {
        season = cap.get(1).and_then(|m| m.as_str().parse().ok());
        episode = cap.get(2).and_then(|m| m.as_str().parse().ok());
        cut_pos = cap.get(0).map(|m| m.start());
    } else if is_anime {
        if let Some(cap) = anime_ep_re.captures(&without_lead) {
            season = Some(1);
            episode = cap.get(1).and_then(|m| m.as_str().parse().ok());
            cut_pos = cap.get(0).map(|m| m.start());
        }
    }

    let mut year: Option<u32> = None;
    // Prefer the last plausible year that isn't 1080/2160
    for cap in year_re.captures_iter(&without_lead) {
        if let Some(m) = cap.get(1) {
            let y: u32 = m.as_str().parse().unwrap_or(0);
            if (1950..=2030).contains(&y) && m.start() > 0 {
                year = Some(y);
                if cut_pos.is_none() || m.start() < cut_pos.unwrap() {
                    cut_pos = Some(m.start());
                }
                break;
            }
        }
    }

    // Cut at common quality/source markers if we haven't cut earlier
    let marker_re = Regex::new(
        r"(?i)\b(2160p|1080p|720p|480p|4k|uhd|bluray|blu-ray|bdrip|brrip|web-?dl|webrip|web|hdrip|dvdrip|remux|x264|x265|h\.?264|h\.?265|hevc|av1|10bit|hdr|dv|dovi|proper|repack|extended|unrated|directors\.?cut|dual|multi|msubs)\b",
    )
    .unwrap();
    if let Some(m) = marker_re.find(&without_lead) {
        if m.start() > 0 && (cut_pos.is_none() || m.start() < cut_pos.unwrap()) {
            cut_pos = Some(m.start());
        }
    }

    let title_slice = match cut_pos {
        Some(pos) if pos > 0 => &without_lead[..pos],
        _ => &without_lead,
    };

    // Strip brackets/parens and turn dots/underscores into spaces
    let paren_re = Regex::new(r"[\[\(][^\]\)]*[\]\)]").unwrap();
    let stripped = paren_re.replace_all(title_slice, " ");
    let clean_title = stripped
        .replace(['.', '_'], " ")
        .trim_matches(|c: char| !c.is_alphanumeric())
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");

    let token_re = Regex::new(r"[a-zA-Z0-9]+").unwrap();
    let release_tokens: Vec<String> = token_re
        .find_iter(stem)
        .map(|m| m.as_str().to_lowercase())
        .filter(|t| t.len() >= 2)
        .collect();

    let is_series = season.is_some() || episode.is_some();

    ParsedMedia {
        raw_filename: filename.to_string(),
        clean_title: if clean_title.is_empty() {
            stem.replace(['.', '_'], " ")
        } else {
            clean_title
        },
        year,
        season,
        episode,
        is_series,
        is_anime,
        release_tokens,
    }
}

/// Computes the standard OpenSubtitles 64-bit video file hash (first 64 KiB + last 64 KiB + size).
pub fn compute_opensubtitles_hash(path: &Path) -> Option<(String, u64)> {
    const CHUNK: usize = 65_536;
    let mut file = File::open(path).ok()?;
    let file_size = file.metadata().ok()?.len();
    if file_size < CHUNK as u64 {
        return None;
    }

    let mut hash: u64 = file_size;
    let mut buf = vec![0u8; CHUNK];

    file.seek(SeekFrom::Start(0)).ok()?;
    file.read_exact(&mut buf).ok()?;
    for chunk in buf.chunks_exact(8) {
        let word = u64::from_le_bytes(chunk.try_into().unwrap());
        hash = hash.wrapping_add(word);
    }

    file.seek(SeekFrom::Start(file_size - CHUNK as u64)).ok()?;
    file.read_exact(&mut buf).ok()?;
    for chunk in buf.chunks_exact(8) {
        let word = u64::from_le_bytes(chunk.try_into().unwrap());
        hash = hash.wrapping_add(word);
    }

    Some((format!("{hash:016x}"), file_size))
}

/// Resolves a parsed movie/TV/anime title to an IMDb ID (`tt...`) with zero API key.
pub async fn resolve_imdb_id(client: &Client, media: &ParsedMedia) -> Option<String> {
    let query = media.clean_title.trim();
    if query.is_empty() {
        return None;
    }

    // For series/anime try TVMaze first (fast and exact for TV/anime shows)
    if media.is_series {
        if let Some(id) = resolve_via_tvmaze(client, query).await {
            return Some(id);
        }
    }

    // IMDb public suggestion endpoint
    if let Some(id) = resolve_via_imdb_suggest(client, media).await {
        return Some(id);
    }

    // Fallback to TVMaze even if filename lacked explicit SxxExx
    if !media.is_series {
        if let Some(id) = resolve_via_tvmaze(client, query).await {
            return Some(id);
        }
    }

    None
}

async fn resolve_via_tvmaze(client: &Client, query: &str) -> Option<String> {
    let url = format!(
        "https://api.tvmaze.com/search/shows?q={}",
        urlencoding::encode(query)
    );
    let resp = client.get(url).send().await.ok()?.error_for_status().ok()?;
    let items: Vec<TvMazeHit> = resp.json().await.ok()?;
    for hit in items {
        if let Some(imdb) = hit.show.externals.and_then(|e| e.imdb) {
            if imdb.starts_with("tt") {
                return Some(imdb);
            }
        }
    }
    None
}

async fn resolve_via_imdb_suggest(client: &Client, media: &ParsedMedia) -> Option<String> {
    let q = match media.year {
        Some(y) if !media.is_series => format!("{} {y}", media.clean_title),
        _ => media.clean_title.clone(),
    };
    let first_char = q
        .chars()
        .find(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_lowercase())
        .unwrap_or('a');
    let encoded = urlencoding::encode(&q);
    let url = format!("https://v3.sg.media-imdb.com/suggestion/{first_char}/{encoded}.json");

    let resp = client.get(url).send().await.ok()?.error_for_status().ok()?;
    let body: ImdbSuggestResp = resp.json().await.ok()?;

    let mut best: Option<(i32, String)> = None;
    let target_lower = media.clean_title.to_lowercase();

    for entry in body.d.unwrap_or_default() {
        if !entry.id.starts_with("tt") {
            continue;
        }
        let mut score = 0i32;
        let qid = entry.qid.as_deref().unwrap_or("").to_lowercase();
        if media.is_series {
            if qid.contains("tv") {
                score += 40;
            }
        } else if qid == "movie" || qid == "feature" {
            score += 40;
        }

        if let (Some(want_y), Some(got_y)) = (media.year, entry.y) {
            let diff = (want_y as i32 - got_y as i32).abs();
            if diff == 0 {
                score += 60;
            } else if diff == 1 {
                score += 25;
            } else {
                score -= 20;
            }
        }

        let label = entry.l.as_deref().unwrap_or("").to_lowercase();
        if label == target_lower {
            score += 50;
        } else if label.contains(&target_lower) || target_lower.contains(&label) {
            score += 20;
        }

        if best.as_ref().map(|(s, _)| score > *s).unwrap_or(true) {
            best = Some((score, entry.id));
        }
    }

    best.map(|(_, id)| id)
}

#[derive(Debug, Deserialize)]
struct TvMazeHit {
    show: TvMazeShow,
}

#[derive(Debug, Deserialize)]
struct TvMazeShow {
    externals: Option<TvMazeExt>,
}

#[derive(Debug, Deserialize)]
struct TvMazeExt {
    imdb: Option<String>,
}

#[derive(Debug, Deserialize)]
struct ImdbSuggestResp {
    d: Option<Vec<ImdbSuggestEntry>>,
}

#[derive(Debug, Deserialize)]
struct ImdbSuggestEntry {
    id: String,
    l: Option<String>,
    qid: Option<String>,
    y: Option<u32>,
}
