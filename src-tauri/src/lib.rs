pub mod android_bridge;
pub mod browser_bridge;
mod commands;

#[cfg(not(target_os = "android"))]
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
#[cfg(not(any(target_os = "android", target_os = "ios")))]
use std::sync::atomic::Ordering;
use std::sync::{Mutex, OnceLock};

use base64::Engine as _;
use debrid_core::AppEngine;
use serde::{Deserialize, Serialize};
use tauri::{Emitter, Manager, WebviewUrl, WebviewWindowBuilder};
#[cfg(not(target_os = "android"))]
use tauri_plugin_notification::NotificationExt;
use tracing_subscriber::EnvFilter;

pub struct ExitGuard(pub AtomicBool);

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExternalIntake {
    pub kind: String,
    pub value: String,
    pub file_name: Option<String>,
    pub data_base64: Option<String>,
}

pub struct PendingIntake(pub Mutex<Vec<ExternalIntake>>);

static CRASH_LOG_PATH: OnceLock<PathBuf> = OnceLock::new();

fn extract_intake_from_args(args: &[String]) -> Vec<ExternalIntake> {
    let mut out = Vec::new();
    for raw in args {
        let trimmed = raw.trim().trim_matches('"');
        if trimmed.is_empty() || trimmed.starts_with('-') {
            continue;
        }
        if trimmed.to_ascii_lowercase().starts_with("magnet:?") {
            out.push(ExternalIntake {
                kind: "magnet".into(),
                value: trimmed.to_string(),
                file_name: None,
                data_base64: None,
            });
        } else if trimmed.to_ascii_lowercase().ends_with(".torrent") {
            let p = Path::new(trimmed);
            if p.is_file() {
                if let Ok(bytes) = std::fs::read(p) {
                    if bytes.len() <= 20 * 1024 * 1024 {
                        let name = p
                            .file_name()
                            .and_then(|n| n.to_str())
                            .unwrap_or("file.torrent")
                            .to_string();
                        out.push(ExternalIntake {
                            kind: "torrent".into(),
                            value: trimmed.to_string(),
                            file_name: Some(name),
                            data_base64: Some(
                                base64::engine::general_purpose::STANDARD.encode(bytes),
                            ),
                        });
                    }
                }
            }
        }
    }
    out
}

fn log_line(path: &Path, msg: &str) {
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let line = format!("[{ts}] {msg}");
    eprintln!("{line}");
    #[cfg(not(target_os = "android"))]
    {
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Ok(mut f) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
        {
            let _ = writeln!(f, "{line}");
        }
    }
    #[cfg(target_os = "android")]
    let _ = path;
}

fn default_log_path() -> PathBuf {
    std::env::temp_dir().join("debridrelay_startup.log")
}

#[cfg(target_os = "windows")]
fn show_windows_error_box(title: &str, message: &str) {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;

    #[link(name = "user32")]
    extern "system" {
        fn MessageBoxW(
            hwnd: isize,
            text: *const u16,
            caption: *const u16,
            utype: u32,
        ) -> i32;
    }

    let wide_text: Vec<u16> = OsStr::new(message).encode_wide().chain(Some(0)).collect();
    let wide_title: Vec<u16> = OsStr::new(title).encode_wide().chain(Some(0)).collect();
    unsafe {
        MessageBoxW(0, wide_text.as_ptr(), wide_title.as_ptr(), 0x0000_0010);
    }
}

#[cfg(not(target_os = "windows"))]
fn show_windows_error_box(_title: &str, _message: &str) {}

fn format_speed_tooltip(bytes_per_sec: u64, unit: &str) -> String {
    if bytes_per_sec == 0 {
        return if unit == "mbs" {
            "0 B/s".into()
        } else {
            "0 Mbps".into()
        };
    }
    if unit == "mbs" {
        let mb = bytes_per_sec as f64 / (1024.0 * 1024.0);
        if mb >= 1.0 {
            return format!("{mb:.1} MB/s");
        }
        let kb = bytes_per_sec as f64 / 1024.0;
        return format!("{kb:.0} KB/s");
    }
    let mbps = (bytes_per_sec as f64 * 8.0) / 1_000_000.0;
    if mbps >= 1.0 {
        format!("{mbps:.1} Mbps")
    } else {
        format!("{:.0} Kbps", (bytes_per_sec as f64 * 8.0) / 1_000.0)
    }
}

fn format_bytes_short(bytes: u64) -> String {
    let gb = bytes as f64 / (1024.0 * 1024.0 * 1024.0);
    if gb >= 1.0 {
        return format!("{gb:.2} GB");
    }
    let mb = bytes as f64 / (1024.0 * 1024.0);
    if mb >= 1.0 {
        return format!("{mb:.1} MB");
    }
    format!("{:.0} KB", bytes as f64 / 1024.0)
}

#[cfg(any(target_os = "android", target_os = "ios"))]
fn create_main_window(
    app: &tauri::App,
    log_path: &Path,
    _start_minimized: bool,
) -> tauri::Result<tauri::WebviewWindow> {
    log_line(log_path, "Creating mobile main webview window");
    let win = WebviewWindowBuilder::new(app, "main", WebviewUrl::App("index.html".into())).build()?;
    log_line(log_path, "Mobile main webview window built successfully!");
    Ok(win)
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
fn create_main_window(
    app: &tauri::App,
    log_path: &Path,
    start_minimized: bool,
) -> tauri::Result<tauri::WebviewWindow> {
    let local_data = app
        .path()
        .app_local_data_dir()
        .unwrap_or_else(|_| std::env::temp_dir().join("debridrelay"));

    let primary_wv = local_data.join("webview_profile");
    let fallback_wv = std::env::temp_dir().join(format!("debridrelay_wv_{}", std::process::id()));

    let candidates = [primary_wv, fallback_wv];
    let mut last_err = None;

    for (idx, data_dir) in candidates.iter().enumerate() {
        let _ = std::fs::create_dir_all(data_dir);
        log_line(
            log_path,
            &format!(
                "Creating main window (attempt {}, data_dir={:?})",
                idx + 1,
                data_dir
            ),
        );

        let log_load = log_path.to_path_buf();
        let builder = WebviewWindowBuilder::new(app, "main", WebviewUrl::App("index.html".into()))
            .title("DebridRelay - Debrid Search & Download Manager")
            .inner_size(1280.0, 820.0)
            .min_inner_size(900.0, 600.0)
            .center()
            .resizable(true)
            .decorations(true)
            .background_color(tauri::window::Color(27, 27, 30, 255))
            .visible(false)
            .focused(!start_minimized)
            .data_directory(data_dir.clone())
            .on_page_load(move |window, payload| {
                log_line(
                    &log_load,
                    &format!("Page load {:?}: {}", payload.event(), payload.url()),
                );
                if !start_minimized
                    && matches!(payload.event(), tauri::webview::PageLoadEvent::Finished)
                {
                    let _ = window.show();
                    let _ = window.unminimize();
                    let _ = window.set_focus();
                }
            });

        match builder.build() {
            Ok(win) => {
                log_line(
                    log_path,
                    if start_minimized {
                        "Main window built hidden in tray (--minimized)."
                    } else {
                        "Main window built successfully (revealing once splash paints)!"
                    },
                );
                // Safety net: ensure window is always shown within 650ms even on slow machines
                if !start_minimized {
                    let fallback_win = win.clone();
                    tauri::async_runtime::spawn(async move {
                        tokio::time::sleep(std::time::Duration::from_millis(650)).await;
                        if !fallback_win.is_visible().unwrap_or(true) {
                            let _ = fallback_win.show();
                            let _ = fallback_win.unminimize();
                            let _ = fallback_win.set_focus();
                        }
                    });
                }

                let log_evt = log_path.to_path_buf();
                let win_handle = win.clone();
                let app_handle = app.handle().clone();
                win.on_window_event(move |evt| match evt {
                    tauri::WindowEvent::CloseRequested { api, .. } => {
                        let allow_exit = app_handle
                            .try_state::<ExitGuard>()
                            .map(|g| g.0.load(Ordering::SeqCst))
                            .unwrap_or(false);
                        let min_to_tray = app_handle
                            .try_state::<AppEngine>()
                            .and_then(|e| e.get_settings().ok())
                            .map(|s| s.minimize_to_tray)
                            .unwrap_or(true);

                        #[cfg(not(any(target_os = "android", target_os = "ios")))]
                        if !allow_exit && min_to_tray {
                            log_line(&log_evt, "Minimizing DebridRelay to system tray.");
                            api.prevent_close();
                            let _ = win_handle.hide();
                            return;
                        }
                        log_line(&log_evt, "WindowEvent::CloseRequested (exiting)");
                    }
                    tauri::WindowEvent::Destroyed => {
                        log_line(&log_evt, "WindowEvent::Destroyed");
                    }
                    _ => {}
                });

                return Ok(win);
            }
            Err(e) => {
                log_line(
                    log_path,
                    &format!("Window creation attempt {} failed: {e:?}", idx + 1),
                );
                last_err = Some(e);
            }
        }
    }

    Err(last_err.unwrap_or_else(|| tauri::Error::WebviewNotFound))
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
fn setup_system_tray(app: &tauri::App) -> tauri::Result<()> {
    use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
    use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};

    let show_item = MenuItem::with_id(app, "show", "Show DebridRelay", true, None::<&str>)?;
    let start_item = MenuItem::with_id(app, "start_all", "Start All Downloads", true, None::<&str>)?;
    let stop_item = MenuItem::with_id(app, "stop_all", "Stop All Downloads", true, None::<&str>)?;
    let sep = PredefinedMenuItem::separator(app)?;
    let quit_item = MenuItem::with_id(app, "quit", "Quit DebridRelay", true, None::<&str>)?;

    let menu = Menu::with_items(app, &[&show_item, &sep, &start_item, &stop_item, &sep, &quit_item])?;

    let mut tray_builder = TrayIconBuilder::with_id("main_tray")
        .menu(&menu)
        .tooltip("DebridRelay — Ready")
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id.as_ref() {
            "show" => {
                if let Some(win) = app.get_webview_window("main") {
                    let _ = win.unminimize();
                    let _ = win.show();
                    let _ = win.set_focus();
                }
            }
            "start_all" => {
                let handle = app.clone();
                tauri::async_runtime::spawn(async move {
                    if let Some(engine) = handle.try_state::<AppEngine>() {
                        let _ = engine.resume_all_downloads().await;
                    }
                });
            }
            "stop_all" => {
                let handle = app.clone();
                tauri::async_runtime::spawn(async move {
                    if let Some(engine) = handle.try_state::<AppEngine>() {
                        let _ = engine.pause_all_downloads().await;
                    }
                });
            }
            "quit" => {
                if let Some(guard) = app.try_state::<ExitGuard>() {
                    guard.0.store(true, Ordering::SeqCst);
                }
                let handle = app.clone();
                tauri::async_runtime::spawn(async move {
                    // Flush active downloads cleanly before quitting so resume is 100% byte-exact!
                    if let Some(engine) = handle.try_state::<AppEngine>() {
                        let _ = tokio::time::timeout(
                            std::time::Duration::from_secs(4),
                            engine.pause_all_downloads(),
                        )
                        .await;
                    }
                    handle.exit(0);
                });
            }
            _ => {}
        })
        .on_tray_icon_event(|tray, event| match event {
            TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            }
            | TrayIconEvent::DoubleClick {
                button: MouseButton::Left,
                ..
            } => {
                let app = tray.app_handle();
                if let Some(win) = app.get_webview_window("main") {
                    let _ = win.unminimize();
                    let _ = win.show();
                    let _ = win.set_focus();
                }
            }
            _ => {}
        });

    if let Some(icon) = app.default_window_icon() {
        tray_builder = tray_builder.icon(icon.clone());
    }

    tray_builder.build(app)?;
    Ok(())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let boot_log = default_log_path();
    #[cfg(not(target_os = "android"))]
    let _ = std::fs::write(&boot_log, "");
    log_line(
        &boot_log,
        &format!("=== DebridRelay starting (pid={}) ===", std::process::id()),
    );

    let panic_log = boot_log.clone();
    std::panic::set_hook(Box::new(move |info| {
        let msg = format!("PANIC: {info}");
        log_line(&panic_log, &msg);
        let bt = std::backtrace::Backtrace::force_capture();
        if let Some(crash_path) = CRASH_LOG_PATH.get() {
            debrid_core::diagnostics::write_crash_record(crash_path, &msg, &format!("{bt}"));
        }
        show_windows_error_box(
            "DebridRelay Startup Error",
            &format!(
                "DebridRelay encountered a startup error:\n\n{info}\n\nLog file:\n{}",
                panic_log.display()
            ),
        );
    }));

    let _ = tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .try_init();

    #[allow(unused_mut)]
    let mut builder = tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_opener::init());

    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    {
        builder = builder.plugin(tauri_plugin_single_instance::init(|app, args, _cwd| {
            let intakes = extract_intake_from_args(&args.iter().skip(1).cloned().collect::<Vec<_>>());
            if !intakes.is_empty() {
                if let Some(pending) = app.try_state::<PendingIntake>() {
                    if let Ok(mut g) = pending.0.lock() {
                        g.extend(intakes.clone());
                    }
                }
                let _ = app.emit("app:external-intake", &intakes);
            }
            if let Some(win) = app.get_webview_window("main") {
                let _ = win.unminimize();
                let _ = win.show();
                let _ = win.set_focus();
            }
        }));
    }

    let setup_log = boot_log.clone();
    let run_result = builder
        .setup(move |app| {
            app.manage(ExitGuard(AtomicBool::new(false)));
            let cold_args: Vec<String> = std::env::args().skip(1).collect();
            let start_minimized = cold_args
                .iter()
                .any(|a| a.eq_ignore_ascii_case("--minimized"));
            let initial_intakes = extract_intake_from_args(&cold_args);
            app.manage(PendingIntake(Mutex::new(initial_intakes)));
            android_bridge::init();

fn copy_dir_recursive_missing(src: &Path, dst: &Path) {
    let Ok(entries) = std::fs::read_dir(src) else {
        return;
    };
    let _ = std::fs::create_dir_all(dst);
    for entry in entries.flatten() {
        let from = entry.path();
        let to = dst.join(entry.file_name());
        if from.is_dir() {
            copy_dir_recursive_missing(&from, &to);
        } else if !to.exists() {
            let _ = std::fs::copy(&from, &to);
        }
    }
}

/// Non-destructively migrates legacy `app.debridbox.desktop` database, download states,
/// and installed search plugins into `app.debridrelay.desktop` on first launch after rename.
fn migrate_legacy_data_dir(app_data: &Path, log_path: &Path) {
    let target_db = app_data.join("debridrelay.db");
    if target_db.exists() {
        return;
    }

    // 1. Same-directory legacy DB name (if any)
    let same_dir_legacy = app_data.join("debridbox.db");
    if same_dir_legacy.exists() {
        let _ = std::fs::create_dir_all(app_data);
        for suffix in ["", "-wal", "-shm"] {
            let src = app_data.join(format!("debridbox.db{suffix}"));
            let dst = app_data.join(format!("debridrelay.db{suffix}"));
            if src.exists() && !dst.exists() {
                let _ = std::fs::copy(&src, &dst);
            }
        }
        log_line(log_path, "Migrated same-dir debridbox.db -> debridrelay.db");
        return;
    }

    // 2. Sibling legacy app data directory (`app.debridbox.desktop`)
    let Some(parent) = app_data.parent() else {
        return;
    };
    let legacy_dir = parent.join("app.debridbox.desktop");
    let legacy_db = legacy_dir.join("debridbox.db");
    if !legacy_db.exists() {
        return;
    }

    let _ = std::fs::create_dir_all(app_data);
    for suffix in ["", "-wal", "-shm"] {
        let src = legacy_dir.join(format!("debridbox.db{suffix}"));
        let dst = app_data.join(format!("debridrelay.db{suffix}"));
        if src.exists() && !dst.exists() {
            let _ = std::fs::copy(&src, &dst);
        }
    }
    for sub in ["search_plugins", "states"] {
        let src_sub = legacy_dir.join(sub);
        if src_sub.is_dir() {
            copy_dir_recursive_missing(&src_sub, &app_data.join(sub));
        }
    }
    // Rewrite persisted plugin file paths inside search_plugins/plugins.json
    let manifest = app_data.join("search_plugins").join("plugins.json");
    if let Ok(raw) = std::fs::read_to_string(&manifest) {
        if raw.contains("app.debridbox.desktop") {
            let rewritten = raw.replace("app.debridbox.desktop", "app.debridrelay.desktop");
            let _ = std::fs::write(&manifest, rewritten);
        }
    }
    log_line(
        log_path,
        &format!("Migrated legacy DebridBox data from {legacy_dir:?} -> {app_data:?}"),
    );
}

            let app_data = app
                .path()
                .app_data_dir()
                .unwrap_or_else(|_| std::env::current_dir().unwrap_or_default());
            migrate_legacy_data_dir(&app_data, &setup_log);
            let _ = CRASH_LOG_PATH.set(app_data.join("crash.log"));
            let db_path = app_data.join("debridrelay.db");
            log_line(&setup_log, &format!("Initializing AppEngine at {db_path:?}"));

            #[cfg(target_os = "android")]
            let engine = {
                let state_dir = app_data.join("states");
                let default_dl = android_bridge::get_default_download_dir();
                log_line(
                    &setup_log,
                    &format!("Android state_dir={state_dir:?}, default_dl={default_dl}"),
                );
                AppEngine::initialize_with_options(&db_path, Some(state_dir), Some(default_dl))
            }
            .map_err(|e| {
                log_line(&setup_log, &format!("AppEngine::initialize failed: {e}"));
                Box::new(e) as Box<dyn std::error::Error>
            })?;

            #[cfg(not(target_os = "android"))]
            let engine = AppEngine::initialize(&db_path).map_err(|e| {
                log_line(&setup_log, &format!("AppEngine::initialize failed: {e}"));
                Box::new(e) as Box<dyn std::error::Error>
            })?;
            log_line(&setup_log, "AppEngine initialized.");

            #[cfg(target_os = "android")]
            if let Ok(s) = engine.get_settings() {
                android_bridge::set_oled_theme(s.theme == "oled");
            }

            // Forward real-time download snapshots to the UI + update desktop Tray / Android Foreground Service
            let mut rx = engine.subscribe_downloads();
            let handle = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                let mut last_status_update = std::time::Instant::now()
                    .checked_sub(std::time::Duration::from_secs(2))
                    .unwrap_or_else(std::time::Instant::now);
                let mut cached_unit = String::from("mbps");
                let mut last_unit_refresh = last_status_update;
                #[cfg(target_os = "android")]
                let mut prev_active_count: usize = 0;
                #[cfg(target_os = "android")]
                let mut last_notif_key: (usize, String, String, i32) =
                    (0, String::new(), String::new(), -2);

                loop {
                    match rx.recv().await {
                        Ok(snapshot) => {
                            #[cfg(target_os = "android")]
                            {
                                // Skip redundant WebView JS serialization while backgrounded/screen-off
                                // unless transfers just started or finished!
                                if android_bridge::is_app_in_foreground()
                                    || snapshot.active_count != prev_active_count
                                {
                                    let _ = handle.emit("downloads:update", &snapshot);
                                }

                                let count_changed = snapshot.active_count != prev_active_count;
                                if count_changed
                                    || (snapshot.active_count > 0
                                        && last_status_update.elapsed()
                                            >= std::time::Duration::from_secs(1))
                                {
                                    last_status_update = std::time::Instant::now();
                                    prev_active_count = snapshot.active_count;

                                    if last_unit_refresh.elapsed()
                                        >= std::time::Duration::from_secs(10)
                                    {
                                        last_unit_refresh = last_status_update;
                                        if let Some(u) = handle
                                            .try_state::<AppEngine>()
                                            .and_then(|e| e.get_settings().ok())
                                            .map(|s| s.speed_unit)
                                        {
                                            cached_unit = u;
                                        }
                                    }

                                    let next_key = if snapshot.active_count > 0 {
                                        let running: Vec<_> = snapshot
                                            .tasks
                                            .iter()
                                            .filter(|t| {
                                                matches!(
                                                    t.status,
                                                    debrid_core::models::DownloadStatus::Downloading
                                                        | debrid_core::models::DownloadStatus::Starting
                                                )
                                            })
                                            .collect();
                                        let total_b: u64 =
                                            running.iter().map(|t| t.total_bytes).sum();
                                        let done_b: u64 =
                                            running.iter().map(|t| t.downloaded_bytes).sum();
                                        let pct: i32 = if total_b > 0 {
                                            ((done_b.saturating_mul(100) / total_b).min(100)) as i32
                                        } else {
                                            -1
                                        };
                                        let speed_str = format_speed_tooltip(
                                            snapshot.total_speed_bytes_per_sec,
                                            &cached_unit,
                                        );
                                        let title = if running.len() == 1 {
                                            format!(
                                                "{} • {speed_str}",
                                                if pct >= 0 {
                                                    format!("{pct}%")
                                                } else {
                                                    "Downloading".into()
                                                }
                                            )
                                        } else {
                                            format!(
                                                "Downloading {} files • {speed_str}",
                                                snapshot.active_count
                                            )
                                        };
                                        let subtitle = running
                                            .first()
                                            .map(|t| {
                                                if total_b > 0 {
                                                    format!(
                                                        "{} ({} / {})",
                                                        t.name,
                                                        format_bytes_short(done_b),
                                                        format_bytes_short(total_b)
                                                    )
                                                } else {
                                                    t.name.clone()
                                                }
                                            })
                                            .unwrap_or_else(|| "Active download".into());
                                        (snapshot.active_count, title, subtitle, pct)
                                    } else {
                                        (0, String::new(), String::new(), 0)
                                    };

                                    // Skip duplicate NotificationManager IPC when values didn't change
                                    if next_key != last_notif_key {
                                        android_bridge::update_download_service(
                                            next_key.0,
                                            &next_key.1,
                                            &next_key.2,
                                            next_key.3,
                                        );
                                        last_notif_key = next_key;
                                    }
                                }
                            }

                            #[cfg(not(target_os = "android"))]
                            {
                                let _ = handle.emit("downloads:update", &snapshot);

                                #[cfg(not(target_os = "ios"))]
                                if last_status_update.elapsed() >= std::time::Duration::from_secs(1)
                                {
                                    last_status_update = std::time::Instant::now();
                                    if last_unit_refresh.elapsed()
                                        >= std::time::Duration::from_secs(10)
                                    {
                                        last_unit_refresh = last_status_update;
                                        if let Some(u) = handle
                                            .try_state::<AppEngine>()
                                            .and_then(|e| e.get_settings().ok())
                                            .map(|s| s.speed_unit)
                                        {
                                            cached_unit = u;
                                        }
                                    }
                                    if let Some(tray) = handle.tray_by_id("main_tray") {
                                        let tip = if snapshot.active_count > 0 {
                                            format!(
                                                "DebridRelay — {} downloading ({})",
                                                snapshot.active_count,
                                                format_speed_tooltip(
                                                    snapshot.total_speed_bytes_per_sec,
                                                    &cached_unit
                                                )
                                            )
                                        } else {
                                            "DebridRelay — Ready".to_string()
                                        };
                                        let _ = tray.set_tooltip(Some(&tip));
                                    }
                                }
                            }
                        }
                        Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                        Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                    }
                }
            });

            // Android MediaStore scanner subscriber for newly downloaded videos & auto-fetched .srt files
            #[cfg(target_os = "android")]
            {
                let mut saved_rx = engine.subscribe_saved_files();
                tauri::async_runtime::spawn(async move {
                    loop {
                        match saved_rx.recv().await {
                            Ok(path) => android_bridge::scan_media_file(&path),
                            Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                            Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                        }
                    }
                });
            }

            // Forward download completion events + trigger native OS completion notifications
            let mut comp_rx = engine.subscribe_completions();
            let comp_handle = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                loop {
                    match comp_rx.recv().await {
                        Ok(evt) => {
                            let _ = comp_handle.emit("downloads:completed", &evt);
                            let should_notify = comp_handle
                                .try_state::<AppEngine>()
                                .and_then(|e| e.get_settings().ok())
                                .map(|s| s.notify_on_complete)
                                .unwrap_or(true);
                            if should_notify {
                                let body = format!(
                                    "{} ({})",
                                    evt.name,
                                    format_bytes_short(evt.total_bytes)
                                );
                                #[cfg(target_os = "android")]
                                android_bridge::show_completed_notification(
                                    "DebridRelay — Download Complete",
                                    &body,
                                    &evt.file_path,
                                );
                                #[cfg(not(target_os = "android"))]
                                {
                                    let _ = comp_handle
                                        .notification()
                                        .builder()
                                        .title("DebridRelay — Download Complete")
                                        .body(&body)
                                        .show();
                                }
                            }
                        }
                        Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                        Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                    }
                }
            });

            // Background Watch List auto-checker (skips when disabled, empty, or Android backgrounded)
            let watch_handle = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                loop {
                    let interval_mins = watch_handle
                        .try_state::<AppEngine>()
                        .and_then(|e| e.get_settings().ok())
                        .map(|s| s.watch_list_interval_mins.clamp(10, 720))
                        .unwrap_or(30);
                    tokio::time::sleep(std::time::Duration::from_secs(interval_mins * 60)).await;

                    #[cfg(target_os = "android")]
                    if !android_bridge::is_app_in_foreground() {
                        continue;
                    }

                    let Some(eng) = watch_handle.try_state::<AppEngine>() else {
                        continue;
                    };
                    let enabled = eng
                        .get_settings()
                        .map(|s| s.watch_list_enabled)
                        .unwrap_or(true);
                    if !enabled {
                        continue;
                    }
                    let has_items = eng
                        .list_watch_items()
                        .map(|v| v.iter().any(|w| w.enabled))
                        .unwrap_or(false);
                    if !has_items {
                        continue;
                    }
                    if let Ok(summary) = eng.check_all_watch_items().await {
                        if !summary.new_matches.is_empty() {
                            let _ = watch_handle.emit("watchlist:matches", &summary);
                            #[cfg(not(target_os = "android"))]
                            {
                                let count = summary.new_matches.len();
                                let first_title = summary
                                    .new_matches
                                    .first()
                                    .map(|m| m.result.title.as_str())
                                    .unwrap_or("New release");
                                let body = if count == 1 {
                                    first_title.to_string()
                                } else {
                                    format!("{first_title} (+{} more)", count - 1)
                                };
                                let _ = watch_handle
                                    .notification()
                                    .builder()
                                    .title(format!("DebridRelay — {count} Watch List match{}", if count == 1 { "" } else { "es" }))
                                    .body(&body)
                                    .show();
                            }
                        }
                    }
                }
            });

            let initial_bridge_port = engine
                .get_settings()
                .map(|s| s.browser_bridge_port)
                .unwrap_or(debrid_core::models::DEFAULT_BROWSER_BRIDGE_PORT);
            let extension_dir = browser_bridge::resolve_extension_dir(&app_data);
            let bridge_state =
                browser_bridge::BrowserBridgeState::new(extension_dir, initial_bridge_port);

            app.manage(engine);
            app.manage(bridge_state.clone());
            browser_bridge::spawn_bridge(app.handle().clone(), bridge_state);

            #[cfg(not(any(target_os = "android", target_os = "ios")))]
            if let Err(e) = setup_system_tray(app) {
                log_line(&setup_log, &format!("System tray init warning: {e}"));
            }

            if let Err(e) = create_main_window(app, &setup_log, start_minimized) {
                let msg = format!(
                    "Failed to initialize the DebridRelay window (WebView2):\n\n{e}\n\nTry closing any existing DebridRelay process or running without Administrator elevation.\n\nLog: {}",
                    setup_log.display()
                );
                log_line(&setup_log, &msg);
                show_windows_error_box("DebridRelay Window Error", &msg);
                return Err(Box::new(e) as Box<dyn std::error::Error>);
            }

            log_line(&setup_log, "Setup complete.");
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::get_settings,
            commands::update_settings,
            commands::remember_save_dir,
            commands::remove_recent_save_dir,
            commands::remember_search_query,
            commands::remove_recent_search,
            commands::clear_recent_searches,
            commands::check_for_updates,
            commands::download_and_install_update,
            commands::get_debug_report,
            commands::clear_diagnostic_logs,
            commands::check_disk_space,
            commands::get_download_events,
            commands::check_indexers_health,
            commands::get_hatchzip_status,
            commands::extract_download_archive,
            commands::verify_file_checksum,
            commands::verify_download_integrity,
            commands::export_settings_bundle,
            commands::import_settings_bundle,
            commands::prepare_stream_subtitles,
            commands::get_protocol_associations,
            commands::set_protocol_associations,
            commands::take_pending_intake,
            commands::write_text_file,
            commands::read_text_file,
            commands::copy_to_clipboard,
            commands::share_text,
            commands::list_accounts,
            commands::add_account,
            commands::test_api_key,
            commands::set_active_account,
            commands::delete_account,
            commands::get_active_user_info,
            commands::list_search_engines,
            commands::list_custom_indexers,
            commands::save_custom_indexer,
            commands::delete_custom_indexer,
            commands::get_python_runtime_status,
            commands::list_search_plugins,
            commands::install_search_plugin_from_url,
            commands::install_search_plugin_from_file,
            commands::toggle_search_plugin,
            commands::remove_search_plugin,
            commands::scan_qbittorrent_plugins,
            commands::import_qbittorrent_plugins,
            commands::check_search_plugin_updates,
            commands::detect_local_torznab_servers,
            commands::search_torrents,
            commands::check_hashes_cached,
            commands::list_cloud_items,
            commands::get_cloud_item_details,
            commands::add_magnet,
            commands::add_torrent_file_base64,
            commands::add_web_link,
            commands::control_cloud_item,
            commands::get_cloud_download_link,
            commands::send_and_download,
            commands::download_cloud_file,
            commands::enqueue_direct_download,
            commands::get_downloads_snapshot,
            commands::pause_download,
            commands::resume_download,
            commands::pause_all_downloads,
            commands::resume_all_downloads,
            commands::move_download_to_top,
            commands::set_download_priority,
            commands::reorder_downloads,
            commands::cancel_download,
            commands::remove_download,
            commands::clear_completed_downloads,
            commands::fetch_subtitles_for_file,
            commands::list_video_subtitles,
            commands::resync_video_subtitles,
            commands::nudge_subtitle_file,
            commands::sync_subtitles_to_reference,
            commands::restore_subtitle_backup,
            commands::check_ffmpeg_available,
            commands::reveal_in_folder,
            commands::open_file_path,
            commands::stream_url,
            commands::read_clipboard_text,
            commands::get_platform_info,
            commands::request_android_storage_permission,
            commands::request_android_notification_permission,
            commands::set_android_theme_oled,
            commands::trigger_power_action,
            commands::quit_app,
            commands::show_main_window,
            commands::is_keychain_active,
            commands::list_remote_zip,
            commands::list_cloud_remote_zip,
            commands::download_remote_zip_entry,
            commands::list_watch_items,
            commands::save_watch_item,
            commands::delete_watch_item,
            commands::check_watch_item,
            commands::check_all_watch_items,
            commands::test_media_server_rescan,
            commands::get_browser_bridge_status,
            commands::open_browser_extension_folder,
            commands::regenerate_browser_bridge_token,
            commands::respond_browser_pair_request,
            commands::get_autostart_enabled,
            commands::set_autostart_enabled,
        ])
        .run(tauri::generate_context!());

    if let Err(e) = run_result {
        let msg = format!("Tauri runtime failed: {e}");
        log_line(&boot_log, &msg);
        show_windows_error_box("DebridRelay Runtime Error", &msg);
    }
}
