use std::collections::HashMap;
use std::path::{Path, PathBuf};

use url::Url;

pub fn is_hls_url(url: &str) -> bool {
    let without_hash = url.split('#').next().unwrap_or(url);
    let path_only = without_hash.split('?').next().unwrap_or(without_hash);
    let lower = path_only.trim().to_ascii_lowercase();
    lower.ends_with(".m3u8") || lower.ends_with(".m3u")
}

pub fn normalize_hls_filename(name: &str) -> String {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return "video.mp4".to_string();
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.ends_with(".m3u8") {
        let stem = &trimmed[..trimmed.len() - 5];
        return format!("{}.mp4", if stem.is_empty() { "video" } else { stem });
    }
    if lower.ends_with(".m3u") {
        let stem = &trimmed[..trimmed.len() - 4];
        return format!("{}.mp4", if stem.is_empty() { "video" } else { stem });
    }
    if lower.ends_with(".mp4")
        || lower.ends_with(".mkv")
        || lower.ends_with(".webm")
        || lower.ends_with(".ts")
    {
        return trimmed.to_string();
    }
    format!("{trimmed}.mp4")
}

pub fn hls_stage_dir(file_path: &str) -> PathBuf {
    PathBuf::from(format!("{file_path}.debridhls_stage"))
}

#[derive(Debug, Clone)]
pub struct HlsVariant {
    pub bandwidth: u64,
    pub url: String,
}

#[derive(Debug, Clone)]
pub enum ParsedM3u8 {
    Master {
        variants: Vec<HlsVariant>,
        has_separate_audio: bool,
    },
    Media {
        init_url: Option<String>,
        segments: Vec<String>,
        encrypted: bool,
        total_duration_secs: f64,
    },
}

fn resolve_uri(base: &Url, raw: &str) -> Option<String> {
    let cleaned = raw.trim().trim_matches('"').trim_matches('\'');
    if cleaned.is_empty() {
        return None;
    }
    if cleaned.starts_with("http://") || cleaned.starts_with("https://") {
        return Some(cleaned.to_string());
    }
    base.join(cleaned).ok().map(|u| u.to_string())
}

fn extract_attr(line: &str, key: &str) -> Option<String> {
    let needle = format!("{key}=");
    let idx = line.find(&needle)?;
    let rest = &line[idx + needle.len()..];
    if let Some(stripped) = rest.strip_prefix('"') {
        let end = stripped.find('"')?;
        Some(stripped[..end].to_string())
    } else {
        let end = rest.find(',').unwrap_or(rest.len());
        Some(rest[..end].trim().to_string())
    }
}

pub fn parse_m3u8(base_url: &str, content: &str) -> Option<ParsedM3u8> {
    let base = Url::parse(base_url).ok()?;
    let lines: Vec<&str> = content.lines().map(|l| l.trim()).collect();
    if !lines.iter().any(|l| l.starts_with("#EXTM3U")) {
        return None;
    }

    let is_master = lines.iter().any(|l| l.starts_with("#EXT-X-STREAM-INF"));
    if is_master {
        let mut variants = Vec::new();
        let mut has_separate_audio = false;
        let mut pending_bw: Option<u64> = None;

        for line in &lines {
            if line.starts_with("#EXT-X-MEDIA:") {
                let upper = line.to_ascii_uppercase();
                if upper.contains("TYPE=AUDIO") && upper.contains("URI=") {
                    has_separate_audio = true;
                }
            } else if line.starts_with("#EXT-X-STREAM-INF:") {
                pending_bw = extract_attr(line, "BANDWIDTH")
                    .and_then(|v| v.parse::<u64>().ok())
                    .or(Some(0));
            } else if !line.is_empty() && !line.starts_with('#') {
                if let Some(bw) = pending_bw.take() {
                    if let Some(url) = resolve_uri(&base, line) {
                        variants.push(HlsVariant { bandwidth: bw, url });
                    }
                }
            }
        }
        variants.sort_by(|a, b| b.bandwidth.cmp(&a.bandwidth));
        return Some(ParsedM3u8::Master {
            variants,
            has_separate_audio,
        });
    }

    let mut init_url: Option<String> = None;
    let mut segments = Vec::new();
    let mut encrypted = false;
    let mut total_duration_secs = 0.0f64;

    for line in &lines {
        if line.is_empty() {
            continue;
        }
        if line.starts_with("#EXT-X-KEY:") {
            if let Some(method) = extract_attr(line, "METHOD") {
                if !method.eq_ignore_ascii_case("NONE") {
                    encrypted = true;
                }
            }
        } else if line.starts_with("#EXT-X-MAP:") {
            if let Some(uri) = extract_attr(line, "URI") {
                init_url = resolve_uri(&base, &uri);
            }
        } else if let Some(rest) = line.strip_prefix("#EXTINF:") {
            if let Some(dur) = rest.split(',').next().and_then(|s| s.trim().parse::<f64>().ok()) {
                if dur.is_finite() && dur > 0.0 {
                    total_duration_secs += dur;
                }
            }
        } else if !line.starts_with('#') {
            if let Some(url) = resolve_uri(&base, line) {
                segments.push(url);
            }
        }
    }

    Some(ParsedM3u8::Media {
        init_url,
        segments,
        encrypted,
        total_duration_secs,
    })
}

/// Formats `Cookie`, `Referer`, `User-Agent`, `Authorization` into FFmpeg's `-headers` CRLF string.
pub fn format_ffmpeg_headers(headers: Option<&HashMap<String, String>>) -> Option<String> {
    let map = headers?;
    let mut out = String::new();
    for (k, v) in map {
        let lower = k.trim().to_ascii_lowercase();
        let header_name = match lower.as_str() {
            "cookie" => "Cookie",
            "referer" => "Referer",
            "user-agent" => "User-Agent",
            "authorization" => "Authorization",
            "origin" => "Origin",
            _ => continue,
        };
        let val = v.trim();
        if !val.is_empty() && !val.contains('\r') && !val.contains('\n') {
            out.push_str(header_name);
            out.push_str(": ");
            out.push_str(val);
            out.push_str("\r\n");
        }
    }
    if out.is_empty() {
        None
    } else {
        Some(out)
    }
}

/// Remuxes a concatenated MPEG-TS / fMP4 stream into a lossless fast-start `.mp4` using FFmpeg.
/// Returns `Ok(true)` if remux succeeded, `Ok(false)` if FFmpeg is unavailable or failed.
pub fn remux_stream_to_mp4(ffmpeg: &Path, input_raw: &Path, output_mp4: &Path) -> bool {
    let run_cmd = |with_aac_bsf: bool| -> bool {
        let mut cmd = std::process::Command::new(ffmpeg);
        cmd.args(["-v", "error", "-y", "-i"])
            .arg(input_raw)
            .args(["-c", "copy"]);
        if with_aac_bsf {
            cmd.args(["-bsf:a", "aac_adtstoasc"]);
        }
        cmd.args(["-movflags", "+faststart", "-f", "mp4"])
            .arg(output_mp4);
        #[cfg(target_os = "windows")]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x0800_0000);
        }
        cmd.status().map(|s| s.success()).unwrap_or(false)
            && std::fs::metadata(output_mp4)
                .map(|m| m.len() > 0)
                .unwrap_or(false)
    };

    if run_cmd(true) {
        return true;
    }
    let _ = std::fs::remove_file(output_mp4);
    run_cmd(false)
}
