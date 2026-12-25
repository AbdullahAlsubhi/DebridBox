//! Privacy-first, 100% local diagnostics & sanitized crash-report builder.
//!
//! Zero background telemetry or automatic uploads. Everything stays in memory + a tiny rotating
//! `app.log` (and `crash.log` on panic) inside the app data directory. When the user clicks
//! Copy/Export Debug Report, every known API key, auth token, signed CDN path, and user profile
//! directory is automatically scrubbed; media/torrent filenames are also replaced with `<MEDIA>`
//! unless the user explicitly checks "Include filenames".

use std::collections::VecDeque;
use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};

use chrono::Utc;
use regex::Regex;

use crate::models::{AppSettings, DebridAccount, DownloadTask};

const MAX_RING_ENTRIES: usize = 500;
const MAX_LOG_FILE_BYTES: u64 = 256 * 1024;
const MAX_CRASH_BYTES: usize = 32 * 1024;

struct DiagState {
    log_dir: Option<PathBuf>,
    ring: VecDeque<String>,
}

static STATE: OnceLock<Mutex<DiagState>> = OnceLock::new();
static ENABLED: AtomicBool = AtomicBool::new(true);

fn state() -> &'static Mutex<DiagState> {
    STATE.get_or_init(|| {
        Mutex::new(DiagState {
            log_dir: None,
            ring: VecDeque::with_capacity(MAX_RING_ENTRIES),
        })
    })
}

/// Configures the directory where rotating `app.log` and `crash.log` are stored.
pub fn init(log_dir: PathBuf, enabled: bool) {
    ENABLED.store(enabled, Ordering::Relaxed);
    let _ = std::fs::create_dir_all(&log_dir);
    if let Ok(mut guard) = state().lock() {
        guard.log_dir = Some(log_dir);
    }
}

/// Enables or disables local diagnostic logging at runtime.
pub fn set_enabled(enabled: bool) {
    ENABLED.store(enabled, Ordering::Relaxed);
}

/// Appends a single timestamped line to the in-memory ring buffer and (when enabled) `app.log`.
/// Never call this with raw API keys or passwords; `url_host_only` should be used for URLs.
pub fn record_log(level: &str, category: &str, message: &str) {
    if !ENABLED.load(Ordering::Relaxed) && level != "ERROR" {
        return;
    }
    let clean_msg = message.replace(['\r', '\n'], " ");
    let ts = Utc::now().format("%Y-%m-%d %H:%M:%S%.3f");
    let line = format!("[{ts}] [{level}] [{category}] {clean_msg}");

    let log_path = if let Ok(mut guard) = state().lock() {
        if guard.ring.len() >= MAX_RING_ENTRIES {
            guard.ring.pop_front();
        }
        guard.ring.push_back(line.clone());
        guard.log_dir.as_ref().map(|d| d.join("app.log"))
    } else {
        None
    };

    if ENABLED.load(Ordering::Relaxed) {
        if let Some(path) = log_path {
            append_rotating(&path, &line);
        }
    }
}

fn append_rotating(path: &Path, line: &str) {
    if let Ok(meta) = std::fs::metadata(path) {
        if meta.len() >= MAX_LOG_FILE_BYTES {
            let backup = path.with_extension("log.prev");
            let _ = std::fs::remove_file(&backup);
            let _ = std::fs::rename(path, &backup);
        }
    }
    if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(f, "{line}");
    }
}

/// Writes a panic entry to `crash.log` (called from the application panic hook).
pub fn write_crash_record(crash_log_path: &Path, summary: &str, backtrace: &str) {
    if let Some(parent) = crash_log_path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let ts = Utc::now().to_rfc3339();
    let payload = format!(
        "=== DebridRelay Crash Report ({ts}) ===\nVersion: {}\nOS: {} ({})\n{summary}\n\nBacktrace:\n{backtrace}\n",
        env!("CARGO_PKG_VERSION"),
        std::env::consts::OS,
        std::env::consts::ARCH
    );
    let truncated = if payload.len() > MAX_CRASH_BYTES {
        &payload[..MAX_CRASH_BYTES]
    } else {
        &payload
    };
    if let Ok(mut f) = File::create(crash_log_path) {
        let _ = f.write_all(truncated.as_bytes());
    }
}

/// Clears the in-memory ring buffer and deletes `app.log`, `app.log.prev`, and `crash.log`.
pub fn clear_logs(app_data_dir: Option<&Path>) {
    let dir = if let Ok(mut guard) = state().lock() {
        guard.ring.clear();
        guard
            .log_dir
            .clone()
            .or_else(|| app_data_dir.map(Path::to_path_buf))
    } else {
        app_data_dir.map(Path::to_path_buf)
    };
    if let Some(d) = dir {
        for name in ["app.log", "app.log.prev", "crash.log"] {
            let _ = std::fs::remove_file(d.join(name));
        }
    }
}

/// Extracts just the host (plus port if non-standard) from a URL, hiding signed paths & tokens.
pub fn url_host_only(raw: &str) -> Option<String> {
    let parsed = url::Url::parse(raw.trim()).ok()?;
    let host = parsed.host_str()?;
    match parsed.port() {
        Some(p) => Some(format!("{host}:{p}")),
        None => Some(host.to_string()),
    }
}

/// Scrubs secrets, bearer tokens, query tokens, signed URL paths, Windows/Unix usernames, and
/// optionally media filenames from arbitrary diagnostic text.
pub fn redact_text(input: &str, secrets: &[String], include_filenames: bool) -> String {
    let mut out = input.to_string();

    // 1. Exact API keys / secrets (longest first so substrings don't leave fragments)
    let mut sorted_secrets: Vec<&str> = secrets
        .iter()
        .map(|s| s.trim())
        .filter(|s| s.len() >= 6)
        .collect();
    sorted_secrets.sort_by_key(|s| std::cmp::Reverse(s.len()));
    for sec in sorted_secrets {
        out = out.replace(sec, "<REDACTED_KEY>");
    }

    // 2. Authorization / Bearer headers
    static BEARER_RE: OnceLock<Regex> = OnceLock::new();
    let bearer_re = BEARER_RE.get_or_init(|| {
        Regex::new(r"(?i)\b(Bearer|Basic|Token)\s+[A-Za-z0-9\-._~+/=]{6,}").unwrap()
    });
    out = bearer_re.replace_all(&out, "$1 <REDACTED>").into_owned();

    // 3. Query-string secret params
    static PARAM_RE: OnceLock<Regex> = OnceLock::new();
    let param_re = PARAM_RE.get_or_init(|| {
        Regex::new(r"(?i)([?&](?:api_?key|token|access_token|passkey|password|secret|sig|signature|auth|key)=)[^&\s\x22\x27>)]+").unwrap()
    });
    out = param_re.replace_all(&out, "${1}<REDACTED>").into_owned();

    // 4. Signed URLs: keep scheme + host, redact path/query
    static URL_RE: OnceLock<Regex> = OnceLock::new();
    let url_re = URL_RE.get_or_init(|| {
        Regex::new(r"(?i)(https?://[^/\s\x22\x27>)]+)/[^\s\x22\x27>)]+").unwrap()
    });
    out = url_re
        .replace_all(&out, "${1}/<REDACTED_PATH>")
        .into_owned();

    // 5. User profile paths (Windows, Linux, macOS)
    static WIN_USER_RE: OnceLock<Regex> = OnceLock::new();
    let win_user_re = WIN_USER_RE
        .get_or_init(|| Regex::new(r"(?i)([A-Z]:\\+Users\\+)[^\\\s\x22\x27>)]+").unwrap());
    out = win_user_re.replace_all(&out, "${1}<USER>").into_owned();

    static UNIX_USER_RE: OnceLock<Regex> = OnceLock::new();
    let unix_user_re = UNIX_USER_RE
        .get_or_init(|| Regex::new(r"(/(?:home|Users)/)[^/\s\x22\x27>)]+").unwrap());
    out = unix_user_re.replace_all(&out, "${1}<USER>").into_owned();

    // 6. Optional filename redaction (off by default when `include_filenames == false`)
    if !include_filenames {
        static MEDIA_RE: OnceLock<Regex> = OnceLock::new();
        let media_re = MEDIA_RE.get_or_init(|| {
            Regex::new(r"(?i)[^\s\\/\x22\x27:|<>]+\.(?:mkv|mp4|avi|mov|m4v|webm|ts|m2ts|wmv|flv|srt|ass|ssa|vtt|zip|rar|7z|tar|gz|iso|torrent|mp3|flac|debridpart|debridmeta\.json)\b").unwrap()
        });
        out = media_re.replace_all(&out, "<MEDIA>").into_owned();
    }

    out
}

/// Formats a human-readable, privacy-sanitized debug report ready to copy or save as `.txt`.
pub fn build_debug_report(
    app_data_dir: Option<&Path>,
    settings: &AppSettings,
    accounts: &[DebridAccount],
    tasks: &[DownloadTask],
    include_filenames: bool,
) -> String {
    let mut secrets: Vec<String> = accounts.iter().map(|a| a.api_key.clone()).collect();
    if !settings.subdl_api_key.is_empty() {
        secrets.push(settings.subdl_api_key.clone());
    }
    if !settings.wyzie_api_key.is_empty() {
        secrets.push(settings.wyzie_api_key.clone());
    }
    if !settings.media_server_token.is_empty() {
        secrets.push(settings.media_server_token.clone());
    }
    if !settings.browser_bridge_token.is_empty() {
        secrets.push(settings.browser_bridge_token.clone());
    }
    if let Ok(user) = std::env::var("USERNAME").or_else(|_| std::env::var("USER")) {
        if user.len() >= 3 {
            secrets.push(user);
        }
    }

    let mut raw = String::with_capacity(4096);
    raw.push_str(&format!(
        "DebridRelay Diagnostic Report\nGenerated: {}\nVersion: v{}\nOS: {} ({})\n\n",
        Utc::now().to_rfc3339(),
        env!("CARGO_PKG_VERSION"),
        std::env::consts::OS,
        std::env::consts::ARCH
    ));

    // Disk space snapshot for default download directory
    raw.push_str("## Storage\n");
    raw.push_str(&format!("Download dir: {}\n", settings.download_dir));
    if let Some(vol) = crate::downloader::disk::volume_info(Path::new(&settings.download_dir)) {
        raw.push_str(&format!(
            "Volume: {} | Free: {:.2} GiB / Total: {:.2} GiB\n",
            vol.file_system.as_deref().unwrap_or("unknown"),
            vol.free_bytes as f64 / (1024.0 * 1024.0 * 1024.0),
            vol.total_bytes as f64 / (1024.0 * 1024.0 * 1024.0),
        ));
    } else {
        raw.push_str("Volume: unavailable\n");
    }
    raw.push('\n');

    // Sanitized settings
    raw.push_str("## Settings (Sanitized)\n");
    raw.push_str(&format!(
        "connections_per_download: {}\nmax_concurrent_downloads: {}\nspeed_limit_kbps: {}\nauto_check_cache: {}\nauto_download_cached: {}\nauto_fetch_subtitles: {}\nauto_sync_subtitles: {}\nask_save_location: {}\nask_subtitles_on_video: {}\nauto_resume_on_reconnect: {}\nauto_extract_archives: {}\nextract_use_hatchzip: {}\ndiagnostics_enabled: {}\ntheme: {}\nspeed_unit: {}\naccounts_configured: {} (providers: {})\nsubdl_key_set: {}\nwyzie_key_set: {}\nenabled_engines: {}\nffmpeg_available: {}\nhatchzip_available: {}\n\n",
        settings.connections_per_download,
        settings.max_concurrent_downloads,
        settings.speed_limit_kbps,
        settings.auto_check_cache,
        settings.auto_download_cached,
        settings.auto_fetch_subtitles,
        settings.auto_sync_subtitles,
        settings.ask_save_location,
        settings.ask_subtitles_on_video,
        settings.auto_resume_on_reconnect,
        settings.auto_extract_archives,
        settings.extract_use_hatchzip,
        settings.diagnostics_enabled,
        settings.theme,
        settings.speed_unit,
        accounts.len(),
        accounts
            .iter()
            .map(|a| format!("{}{}", a.provider.as_str(), if a.is_active { "*" } else { "" }))
            .collect::<Vec<_>>()
            .join(", "),
        !settings.subdl_api_key.trim().is_empty(),
        !settings.wyzie_api_key.trim().is_empty(),
        settings.enabled_search_engines.len(),
        crate::subtitles::sync::find_ffmpeg_binary().is_some(),
        crate::extract::find_hatchzip(Some(&settings.hatchzip_path)).is_some(),
    ));

    // Recent tasks summary (last 25)
    raw.push_str(&format!(
        "## Downloads ({} total, showing up to 25)\n",
        tasks.len()
    ));
    for (idx, t) in tasks.iter().take(25).enumerate() {
        let label = if include_filenames {
            t.name.clone()
        } else {
            format!("item-{}", idx + 1)
        };
        let host = t
            .remote_host
            .clone()
            .or_else(|| url_host_only(&t.url))
            .unwrap_or_else(|| "unknown-host".into());
        let pct = if t.total_bytes > 0 {
            (t.downloaded_bytes as f64 / t.total_bytes as f64) * 100.0
        } else {
            0.0
        };
        raw.push_str(&format!(
            "- [{}] {} | {:.1}% ({} / {} B) | host={} | range={} | sparse={} | conns={} | segs={} | wait_net={}",
            t.status.as_str(),
            label,
            pct,
            t.downloaded_bytes,
            t.total_bytes,
            host,
            t.supports_range,
            t.is_sparse,
            t.connections,
            t.segments.len(),
            t.waiting_for_network,
        ));
        if let Some(ref err) = t.error {
            raw.push_str(&format!(" | err={err}"));
        }
        raw.push('\n');
    }
    raw.push('\n');

    // Crash log if present
    let dir = state()
        .lock()
        .ok()
        .and_then(|g| g.log_dir.clone())
        .or_else(|| app_data_dir.map(Path::to_path_buf));

    if let Some(ref d) = dir {
        let crash_path = d.join("crash.log");
        if let Ok(crash) = std::fs::read_to_string(&crash_path) {
            raw.push_str("## Last Crash Log\n");
            raw.push_str(crash.trim());
            raw.push_str("\n\n");
        }
    }

    // Recent diagnostic log lines
    raw.push_str("## Recent Logs\n");
    let mut lines: Vec<String> = state()
        .lock()
        .map(|g| g.ring.iter().cloned().collect())
        .unwrap_or_default();
    if lines.is_empty() {
        if let Some(ref d) = dir {
            if let Ok(file_text) = std::fs::read_to_string(d.join("app.log")) {
                lines = file_text.lines().rev().take(200).map(String::from).collect();
                lines.reverse();
            }
        }
    }
    if lines.is_empty() {
        raw.push_str("(no diagnostic log entries recorded yet)\n");
    } else {
        for line in lines
            .iter()
            .rev()
            .take(200)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
        {
            raw.push_str(line);
            raw.push('\n');
        }
    }

    redact_text(&raw, &secrets, include_filenames)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redacts_keys_tokens_urls_users_and_optional_filenames() {
        let sample = concat!(
            "GET https://store-012.tb-cdn.st/dltok/secret-path-123/file.mkv?token=abc999&apikey=MYSECRETKEY12345 ",
            "Authorization: Bearer eyJhbGciOiJIUzI1NiJ9.payload.sig ",
            "Path: C:\\Users\\Abood\\Downloads\\The.Batman.2022.1080p.REMUX.mkv ",
            "Linux: /home/abood/videos/episode.srt"
        );
        let secrets = vec![
            "MYSECRETKEY12345".to_string(),
            "eyJhbGciOiJIUzI1NiJ9.payload.sig".to_string(),
        ];

        let hidden = redact_text(sample, &secrets, false);
        assert!(!hidden.contains("MYSECRETKEY12345"));
        assert!(!hidden.contains("abc999"));
        assert!(!hidden.contains("secret-path-123"));
        assert!(!hidden.contains("Abood"));
        assert!(!hidden.contains("abood"));
        assert!(!hidden.contains("The.Batman"));
        assert!(!hidden.contains("episode.srt"));
        assert!(hidden.contains("https://store-012.tb-cdn.st/<REDACTED_PATH>"));
        assert!(hidden.contains("<USER>"));
        assert!(hidden.contains("<MEDIA>"));

        let shown = redact_text(sample, &secrets, true);
        assert!(!shown.contains("MYSECRETKEY12345"));
        assert!(!shown.contains("Abood"));
        assert!(shown.contains("The.Batman.2022.1080p.REMUX.mkv"));
    }
}
