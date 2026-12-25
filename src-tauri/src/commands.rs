use std::collections::HashMap;
#[cfg(not(target_os = "android"))]
use std::path::Path;

use base64::Engine as _;
use debrid_core::models::{
    AccountView, AddTorrentResult, AppSettings, ChecksumResult, CloudItem, CloudItemKind,
    CustomIndexer, DebridProviderKind, DiskSpaceInfo, DownloadEvent, DownloadPriority,
    DownloadTask, DownloadsSnapshot, ExistingSubtitleInfo, HatchZipStatus, IndexerHealthStatus,
    LocalTorznabCandidate, PluginUpdateReport, PythonRuntimeStatus, QbitImportCandidate,
    RemoteZipEntry, RemoteZipListing, SearchCategory, SearchEngineDescriptor, SearchPluginInfo,
    SearchResponse, SettingsImportSummary, SubtitleFetchReport, TorrentAction, UpdateCheckResult,
    UserAccountInfo, WatchCheckSummary, WatchItem,
};
use debrid_core::{AppEngine, QuickActionOutcome};
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, State};

type CmdResult<T> = std::result::Result<T, String>;

fn err_str<E: std::fmt::Display>(e: E) -> String {
    e.to_string()
}

#[derive(Serialize)]
pub struct AccountWithInfo {
    pub account: AccountView,
    pub user_info: UserAccountInfo,
}

// ---- Settings ----

#[tauri::command]
pub fn get_settings(engine: State<'_, AppEngine>) -> CmdResult<AppSettings> {
    engine.get_settings().map_err(err_str)
}

#[tauri::command]
pub async fn update_settings(
    engine: State<'_, AppEngine>,
    bridge: State<'_, crate::browser_bridge::BrowserBridgeState>,
    mut settings: AppSettings,
) -> CmdResult<AppSettings> {
    // Preserve auto-generated browser bridge token if UI omitted or blanked it
    if settings.browser_bridge_token.trim().is_empty() {
        if let Ok(cur) = engine.get_settings() {
            if !cur.browser_bridge_token.trim().is_empty() {
                settings.browser_bridge_token = cur.browser_bridge_token;
            }
        }
    }
    let saved = engine.update_settings(settings).await.map_err(err_str)?;
    let (ext_dir, _) = bridge.extension_dirs().await;
    let _ = crate::browser_bridge::sync_extension_files(
        &ext_dir,
        saved.browser_bridge_port,
        &saved.browser_bridge_token,
    );
    #[cfg(target_os = "android")]
    crate::android_bridge::set_oled_theme(saved.theme == "oled");
    Ok(saved)
}

#[tauri::command]
pub async fn remember_save_dir(
    engine: State<'_, AppEngine>,
    dir: String,
) -> CmdResult<AppSettings> {
    engine.remember_save_dir(&dir).await.map_err(err_str)
}

#[tauri::command]
pub async fn remove_recent_save_dir(
    engine: State<'_, AppEngine>,
    dir: String,
) -> CmdResult<AppSettings> {
    engine.remove_recent_save_dir(&dir).await.map_err(err_str)
}

#[tauri::command]
pub async fn remember_search_query(
    engine: State<'_, AppEngine>,
    query: String,
) -> CmdResult<AppSettings> {
    engine.remember_search_query(&query).await.map_err(err_str)
}

#[tauri::command]
pub async fn remove_recent_search(
    engine: State<'_, AppEngine>,
    query: String,
) -> CmdResult<AppSettings> {
    engine.remove_recent_search(&query).await.map_err(err_str)
}

#[tauri::command]
pub async fn clear_recent_searches(engine: State<'_, AppEngine>) -> CmdResult<AppSettings> {
    engine.clear_recent_searches().await.map_err(err_str)
}

#[tauri::command]
pub async fn check_for_updates(
    engine: State<'_, AppEngine>,
    feed_url: Option<String>,
) -> CmdResult<UpdateCheckResult> {
    engine.check_for_updates(feed_url).await.map_err(err_str)
}

// ---- Accounts ----

#[tauri::command]
pub fn list_accounts(engine: State<'_, AppEngine>) -> CmdResult<Vec<AccountView>> {
    engine.list_accounts().map_err(err_str)
}

#[tauri::command]
pub async fn add_account(
    engine: State<'_, AppEngine>,
    provider: DebridProviderKind,
    label: String,
    api_key: String,
    set_active: bool,
) -> CmdResult<AccountWithInfo> {
    let (account, user_info) = engine
        .add_account(provider, label, api_key, set_active)
        .await
        .map_err(err_str)?;
    Ok(AccountWithInfo { account, user_info })
}

#[tauri::command]
pub async fn test_api_key(
    engine: State<'_, AppEngine>,
    provider: DebridProviderKind,
    api_key: String,
) -> CmdResult<UserAccountInfo> {
    engine.test_api_key(provider, api_key).await.map_err(err_str)
}

#[tauri::command]
pub fn set_active_account(
    engine: State<'_, AppEngine>,
    account_id: String,
) -> CmdResult<Vec<AccountView>> {
    engine.set_active_account(&account_id).map_err(err_str)
}

#[tauri::command]
pub fn delete_account(
    engine: State<'_, AppEngine>,
    account_id: String,
) -> CmdResult<Vec<AccountView>> {
    engine.delete_account(&account_id).map_err(err_str)
}

#[tauri::command]
pub async fn get_active_user_info(
    engine: State<'_, AppEngine>,
) -> CmdResult<Option<AccountWithInfo>> {
    let res = engine.get_active_user_info().await.map_err(err_str)?;
    Ok(res.map(|(account, user_info)| AccountWithInfo { account, user_info }))
}

// ---- Search ----

#[tauri::command]
pub fn list_search_engines(engine: State<'_, AppEngine>) -> CmdResult<Vec<SearchEngineDescriptor>> {
    engine.list_search_engines().map_err(err_str)
}

#[tauri::command]
pub fn list_custom_indexers(engine: State<'_, AppEngine>) -> CmdResult<Vec<CustomIndexer>> {
    engine.list_custom_indexers().map_err(err_str)
}

#[tauri::command]
pub fn save_custom_indexer(
    engine: State<'_, AppEngine>,
    id: Option<String>,
    name: String,
    url: String,
    api_key: String,
    enabled: bool,
) -> CmdResult<CustomIndexer> {
    engine
        .save_custom_indexer(id, name, url, api_key, enabled)
        .map_err(err_str)
}

#[tauri::command]
pub fn delete_custom_indexer(engine: State<'_, AppEngine>, id: String) -> CmdResult<()> {
    engine.delete_custom_indexer(&id).map_err(err_str)
}

#[tauri::command]
pub fn get_python_runtime_status(engine: State<'_, AppEngine>) -> PythonRuntimeStatus {
    engine.get_python_runtime_status()
}

#[tauri::command]
pub fn list_search_plugins(engine: State<'_, AppEngine>) -> Vec<SearchPluginInfo> {
    engine.list_search_plugins()
}

#[tauri::command]
pub async fn install_search_plugin_from_url(
    engine: State<'_, AppEngine>,
    url: String,
) -> CmdResult<SearchPluginInfo> {
    engine
        .install_search_plugin_from_url(url)
        .await
        .map_err(err_str)
}

#[tauri::command]
pub async fn install_search_plugin_from_file(
    engine: State<'_, AppEngine>,
    path: String,
) -> CmdResult<SearchPluginInfo> {
    engine
        .install_search_plugin_from_file(path)
        .await
        .map_err(err_str)
}

#[tauri::command]
pub fn toggle_search_plugin(
    engine: State<'_, AppEngine>,
    id: String,
    enabled: bool,
) -> CmdResult<Vec<SearchPluginInfo>> {
    engine.toggle_search_plugin(&id, enabled).map_err(err_str)
}

#[tauri::command]
pub fn remove_search_plugin(
    engine: State<'_, AppEngine>,
    id: String,
) -> CmdResult<Vec<SearchPluginInfo>> {
    engine.remove_search_plugin(&id).map_err(err_str)
}

#[tauri::command]
pub fn scan_qbittorrent_plugins(engine: State<'_, AppEngine>) -> Vec<QbitImportCandidate> {
    engine.scan_qbittorrent_plugins()
}

#[tauri::command]
pub async fn import_qbittorrent_plugins(
    engine: State<'_, AppEngine>,
    file_paths: Vec<String>,
) -> CmdResult<Vec<SearchPluginInfo>> {
    engine
        .import_qbittorrent_plugins(file_paths)
        .await
        .map_err(err_str)
}

#[tauri::command]
pub async fn check_search_plugin_updates(
    engine: State<'_, AppEngine>,
) -> CmdResult<PluginUpdateReport> {
    engine
        .check_search_plugin_updates()
        .await
        .map_err(err_str)
}

#[tauri::command]
pub async fn detect_local_torznab_servers(
    engine: State<'_, AppEngine>,
) -> CmdResult<Vec<LocalTorznabCandidate>> {
    Ok(engine.detect_local_torznab_servers().await)
}

#[tauri::command]
pub async fn search_torrents(
    engine: State<'_, AppEngine>,
    query: String,
    category: SearchCategory,
    engines: Option<Vec<String>>,
    check_cache: Option<bool>,
) -> CmdResult<SearchResponse> {
    engine
        .search_torrents(query, category, engines, check_cache)
        .await
        .map_err(err_str)
}

#[tauri::command]
pub async fn check_hashes_cached(
    engine: State<'_, AppEngine>,
    hashes: Vec<String>,
) -> CmdResult<HashMap<String, bool>> {
    engine.check_hashes_cached(hashes).await.map_err(err_str)
}

// ---- Cloud Debrid ----

#[tauri::command]
pub async fn list_cloud_items(
    engine: State<'_, AppEngine>,
    account_id: Option<String>,
) -> CmdResult<Vec<CloudItem>> {
    engine
        .list_cloud_items(account_id.as_deref())
        .await
        .map_err(err_str)
}

#[tauri::command]
pub async fn get_cloud_item_details(
    engine: State<'_, AppEngine>,
    item_id: String,
    kind: CloudItemKind,
    account_id: Option<String>,
) -> CmdResult<CloudItem> {
    engine
        .get_cloud_item_details(&item_id, kind, account_id.as_deref())
        .await
        .map_err(err_str)
}

#[tauri::command]
pub async fn add_magnet(
    engine: State<'_, AppEngine>,
    magnet: String,
    add_only_if_cached: bool,
    custom_name: Option<String>,
) -> CmdResult<AddTorrentResult> {
    engine
        .add_magnet(magnet, add_only_if_cached, custom_name)
        .await
        .map_err(err_str)
}

#[tauri::command]
pub async fn add_torrent_file_base64(
    engine: State<'_, AppEngine>,
    file_name: String,
    content_base64: String,
    add_only_if_cached: bool,
) -> CmdResult<AddTorrentResult> {
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(content_base64.trim())
        .map_err(|e| format!("Invalid torrent file encoding: {e}"))?;
    engine
        .add_torrent_file(file_name, bytes, add_only_if_cached)
        .await
        .map_err(err_str)
}

#[tauri::command]
pub async fn add_web_link(
    engine: State<'_, AppEngine>,
    url: String,
    auto_download: bool,
    save_dir: Option<String>,
    fetch_subtitles: Option<bool>,
) -> CmdResult<QuickActionOutcome> {
    engine
        .add_web_link_with_subs(url, auto_download, save_dir, fetch_subtitles)
        .await
        .map_err(err_str)
}

#[tauri::command]
pub async fn control_cloud_item(
    engine: State<'_, AppEngine>,
    item_id: String,
    kind: CloudItemKind,
    action: TorrentAction,
    account_id: Option<String>,
) -> CmdResult<String> {
    engine
        .control_cloud_item(&item_id, kind, action, account_id.as_deref())
        .await
        .map_err(err_str)
}

#[tauri::command]
pub async fn get_cloud_download_link(
    engine: State<'_, AppEngine>,
    item_id: String,
    file_id: Option<String>,
    kind: CloudItemKind,
    zip: bool,
    account_id: Option<String>,
) -> CmdResult<String> {
    engine
        .get_cloud_download_link(
            &item_id,
            file_id.as_deref(),
            kind,
            zip,
            account_id.as_deref(),
        )
        .await
        .map_err(err_str)
}

#[tauri::command]
pub async fn send_and_download(
    engine: State<'_, AppEngine>,
    magnet: String,
    title: Option<String>,
    auto_download: bool,
    save_dir: Option<String>,
    fetch_subtitles: Option<bool>,
) -> CmdResult<QuickActionOutcome> {
    engine
        .send_and_download_with_subs(magnet, title, auto_download, save_dir, fetch_subtitles)
        .await
        .map_err(err_str)
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn download_cloud_file(
    engine: State<'_, AppEngine>,
    item_id: String,
    file_id: Option<String>,
    file_name: Option<String>,
    kind: CloudItemKind,
    zip: bool,
    account_id: Option<String>,
    save_dir: Option<String>,
    fetch_subtitles: Option<bool>,
    selected_file_ids: Option<Vec<String>>,
    relative_path: Option<String>,
    root_folder: Option<String>,
    expected_md5: Option<String>,
) -> CmdResult<DownloadTask> {
    engine
        .download_cloud_file_full(
            &item_id,
            file_id.as_deref(),
            file_name,
            kind,
            zip,
            account_id.as_deref(),
            save_dir,
            fetch_subtitles,
            selected_file_ids,
            relative_path,
            root_folder,
            expected_md5,
        )
        .await
        .map_err(err_str)
}

// ---- Local Multi-Connection Downloader ----

#[tauri::command]
pub async fn enqueue_direct_download(
    engine: State<'_, AppEngine>,
    url: String,
    name: Option<String>,
    save_dir: Option<String>,
    connections: Option<usize>,
    fetch_subtitles: Option<bool>,
) -> CmdResult<DownloadTask> {
    engine
        .enqueue_direct_download_with_subs(url, name, save_dir, connections, fetch_subtitles)
        .await
        .map_err(err_str)
}

#[tauri::command]
pub async fn get_downloads_snapshot(engine: State<'_, AppEngine>) -> CmdResult<DownloadsSnapshot> {
    Ok(engine.get_downloads_snapshot().await)
}

#[tauri::command]
pub async fn pause_download(engine: State<'_, AppEngine>, id: String) -> CmdResult<()> {
    engine.pause_download(&id).await.map_err(err_str)
}

#[tauri::command]
pub async fn resume_download(engine: State<'_, AppEngine>, id: String) -> CmdResult<()> {
    engine.resume_download(&id).await.map_err(err_str)
}

#[tauri::command]
pub async fn pause_all_downloads(engine: State<'_, AppEngine>) -> CmdResult<usize> {
    engine.pause_all_downloads().await.map_err(err_str)
}

#[tauri::command]
pub async fn resume_all_downloads(engine: State<'_, AppEngine>) -> CmdResult<usize> {
    engine.resume_all_downloads().await.map_err(err_str)
}

#[tauri::command]
pub async fn move_download_to_top(engine: State<'_, AppEngine>, id: String) -> CmdResult<()> {
    engine.move_download_to_top(&id).await.map_err(err_str)
}

#[tauri::command]
pub async fn set_download_priority(
    engine: State<'_, AppEngine>,
    id: String,
    priority: DownloadPriority,
) -> CmdResult<()> {
    engine
        .set_download_priority(&id, priority)
        .await
        .map_err(err_str)
}

#[tauri::command]
pub async fn reorder_downloads(
    engine: State<'_, AppEngine>,
    ordered_ids: Vec<String>,
    activate_ids: Option<Vec<String>>,
) -> CmdResult<()> {
    engine
        .reorder_downloads(ordered_ids, activate_ids.unwrap_or_default())
        .await
        .map_err(err_str)
}

#[tauri::command]
pub async fn cancel_download(engine: State<'_, AppEngine>, id: String) -> CmdResult<()> {
    engine.cancel_download(&id).await.map_err(err_str)
}

#[tauri::command]
pub async fn remove_download(
    engine: State<'_, AppEngine>,
    id: String,
    delete_file: bool,
) -> CmdResult<()> {
    engine.remove_download(&id, delete_file).await.map_err(err_str)
}

#[tauri::command]
pub async fn clear_completed_downloads(engine: State<'_, AppEngine>) -> CmdResult<usize> {
    engine.clear_completed_downloads().await.map_err(err_str)
}

// ---- Subtitles & AutoSync ----

#[tauri::command]
pub async fn fetch_subtitles_for_file(
    engine: State<'_, AppEngine>,
    video_path: String,
    task_id: Option<String>,
) -> CmdResult<SubtitleFetchReport> {
    let report = engine
        .fetch_subtitles_for_file(video_path, task_id)
        .await
        .map_err(err_str)?;
    #[cfg(target_os = "android")]
    for sub in &report.downloaded {
        crate::android_bridge::scan_media_file(&sub.saved_path);
    }
    Ok(report)
}

#[tauri::command]
pub fn list_video_subtitles(
    engine: State<'_, AppEngine>,
    video_path: String,
) -> CmdResult<Vec<ExistingSubtitleInfo>> {
    engine.list_video_subtitles(video_path).map_err(err_str)
}

#[tauri::command]
pub async fn resync_video_subtitles(
    engine: State<'_, AppEngine>,
    video_path: String,
    task_id: Option<String>,
) -> CmdResult<SubtitleFetchReport> {
    let report = engine
        .resync_video_subtitles(video_path, task_id)
        .await
        .map_err(err_str)?;
    #[cfg(target_os = "android")]
    for sub in &report.downloaded {
        crate::android_bridge::scan_media_file(&sub.saved_path);
    }
    Ok(report)
}

#[tauri::command]
pub fn nudge_subtitle_file(
    engine: State<'_, AppEngine>,
    sub_path: String,
    offset_ms: i64,
) -> CmdResult<String> {
    let msg = engine
        .nudge_subtitle_file(sub_path.clone(), offset_ms)
        .map_err(err_str)?;
    #[cfg(target_os = "android")]
    crate::android_bridge::scan_media_file(&sub_path);
    Ok(msg)
}

#[tauri::command]
pub async fn sync_subtitles_to_reference(
    engine: State<'_, AppEngine>,
    video_path: String,
    reference_sub_path: String,
    task_id: Option<String>,
) -> CmdResult<SubtitleFetchReport> {
    let report = engine
        .sync_subtitles_to_reference(video_path, reference_sub_path, task_id)
        .await
        .map_err(err_str)?;
    #[cfg(target_os = "android")]
    for sub in &report.downloaded {
        crate::android_bridge::scan_media_file(&sub.saved_path);
    }
    Ok(report)
}

#[tauri::command]
pub fn restore_subtitle_backup(
    engine: State<'_, AppEngine>,
    sub_path: String,
) -> CmdResult<String> {
    let msg = engine
        .restore_subtitle_backup(sub_path.clone())
        .map_err(err_str)?;
    #[cfg(target_os = "android")]
    crate::android_bridge::scan_media_file(&sub_path);
    Ok(msg)
}

#[tauri::command]
pub fn check_ffmpeg_available(engine: State<'_, AppEngine>) -> bool {
    engine.check_ffmpeg_available()
}

// ---- Platform & Android Helpers ----

#[tauri::command]
pub fn get_platform_info() -> crate::android_bridge::PlatformInfo {
    crate::android_bridge::PlatformInfo {
        os: std::env::consts::OS.to_string(),
        is_mobile: cfg!(any(target_os = "android", target_os = "ios")),
        default_download_dir: crate::android_bridge::get_default_download_dir(),
        storage_permission_granted: crate::android_bridge::has_storage_permission(),
        notification_permission_granted: crate::android_bridge::has_notification_permission(),
    }
}

#[tauri::command]
pub fn request_android_storage_permission() -> CmdResult<()> {
    crate::android_bridge::request_storage_permission()
}

#[tauri::command]
pub fn request_android_notification_permission() -> CmdResult<()> {
    crate::android_bridge::request_notification_permission()
}

#[tauri::command]
pub fn set_android_theme_oled(is_oled: bool) {
    crate::android_bridge::set_oled_theme(is_oled);
}

// ---- OS Helpers ----

#[tauri::command]
pub fn reveal_in_folder(path: String) -> CmdResult<()> {
    #[cfg(target_os = "android")]
    {
        return crate::android_bridge::reveal_folder(&path);
    }
    #[cfg(not(target_os = "android"))]
    {
        let p = Path::new(&path);
        #[cfg(target_os = "windows")]
        {
            if p.exists() && p.is_file() {
                std::process::Command::new("explorer")
                    .args(["/select,", &path])
                    .spawn()
                    .map_err(err_str)?;
            } else {
                let dir = if p.is_dir() {
                    p
                } else {
                    p.parent().unwrap_or(p)
                };
                std::process::Command::new("explorer")
                    .arg(dir)
                    .spawn()
                    .map_err(err_str)?;
            }
            return Ok(());
        }
        #[cfg(target_os = "macos")]
        {
            std::process::Command::new("open")
                .args(["-R", &path])
                .spawn()
                .map_err(err_str)?;
            return Ok(());
        }
        #[cfg(all(unix, not(target_os = "macos")))]
        {
            let dir = if p.is_dir() {
                p
            } else {
                p.parent().unwrap_or(p)
            };
            std::process::Command::new("xdg-open")
                .arg(dir)
                .spawn()
                .map_err(err_str)?;
            return Ok(());
        }
    }
}

#[tauri::command]
pub fn open_file_path(path: String) -> CmdResult<()> {
    #[cfg(target_os = "android")]
    {
        return crate::android_bridge::open_file(&path);
    }
    #[cfg(target_os = "windows")]
    {
        std::process::Command::new("cmd")
            .args(["/C", "start", "", &path])
            .spawn()
            .map_err(err_str)?;
        return Ok(());
    }
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open")
            .arg(&path)
            .spawn()
            .map_err(err_str)?;
        return Ok(());
    }
    #[cfg(all(unix, not(target_os = "macos"), not(target_os = "android")))]
    {
        std::process::Command::new("xdg-open")
            .arg(&path)
            .spawn()
            .map_err(err_str)?;
        return Ok(());
    }
}

#[cfg(target_os = "windows")]
fn detect_default_windows_player() -> Option<String> {
    let mut candidates = vec![
        r"C:\Program Files\mpv\mpv.exe".to_string(),
        r"C:\Program Files\mpv.net\mpvnet.exe".to_string(),
        r"C:\Program Files\VideoLAN\VLC\vlc.exe".to_string(),
        r"C:\Program Files (x86)\VideoLAN\VLC\vlc.exe".to_string(),
        r"C:\Program Files\DAUM\PotPlayer\PotPlayerMini64.exe".to_string(),
        r"C:\Program Files (x86)\DAUM\PotPlayer\PotPlayerMini.exe".to_string(),
    ];
    if let Ok(local) = std::env::var("LOCALAPPDATA") {
        candidates.insert(0, format!(r"{local}\Programs\mpv.net\mpvnet.exe"));
        candidates.insert(0, format!(r"{local}\mpv\mpv.exe"));
    }
    if let Ok(profile) = std::env::var("USERPROFILE") {
        candidates.insert(0, format!(r"{profile}\scoop\shims\mpv.exe"));
    }
    if let Some(path_var) = std::env::var_os("PATH") {
        for bin in ["mpv.exe", "mpvnet.exe", "vlc.exe"] {
            for dir in std::env::split_paths(&path_var) {
                let p = dir.join(bin);
                if p.is_file() {
                    return Some(p.to_string_lossy().to_string());
                }
            }
        }
    }
    candidates
        .into_iter()
        .find(|p| std::path::Path::new(p).is_file())
}

#[cfg(target_os = "linux")]
fn detect_default_linux_player() -> Option<String> {
    let bins = ["mpv", "vlc", "celluloid", "haruna", "smplayer"];
    if let Some(path_var) = std::env::var_os("PATH") {
        for bin in bins {
            for dir in std::env::split_paths(&path_var) {
                let p = dir.join(bin);
                if p.is_file() {
                    return Some(p.to_string_lossy().to_string());
                }
            }
        }
    }
    for bin in bins {
        let p = std::path::Path::new("/usr/bin").join(bin);
        if p.is_file() {
            return Some(p.to_string_lossy().to_string());
        }
    }
    None
}

#[tauri::command]
pub fn stream_url(
    engine: State<'_, AppEngine>,
    url: String,
    subtitle_paths: Option<Vec<String>>,
    title: Option<String>,
) -> CmdResult<String> {
    #[cfg(target_os = "android")]
    {
        let _ = (engine, subtitle_paths);
        crate::android_bridge::stream_url_with_title(&url, title.as_deref().unwrap_or(""))?;
        return Ok("Android player".into());
    }
    #[cfg(not(target_os = "android"))]
    {
        let settings = engine.get_settings().map_err(err_str)?;
        let subs: Vec<String> = subtitle_paths
            .unwrap_or_default()
            .into_iter()
            .filter(|p| !p.trim().is_empty())
            .collect();
        let custom_player = settings.media_player_path.trim().to_string();

        #[cfg(target_os = "windows")]
        let chosen_player = if !custom_player.is_empty() {
            Some(custom_player)
        } else {
            detect_default_windows_player()
        };
        #[cfg(target_os = "linux")]
        let chosen_player = if !custom_player.is_empty() {
            Some(custom_player)
        } else {
            detect_default_linux_player()
        };
        #[cfg(not(any(target_os = "windows", target_os = "linux")))]
        let chosen_player = if !custom_player.is_empty() {
            Some(custom_player)
        } else {
            None
        };

        if let Some(player) = chosen_player {
            let lower = player.to_ascii_lowercase();
            let mut cmd = std::process::Command::new(&player);
            if lower.contains("mpv") {
                if let Some(ref t) = title.as_deref().filter(|s| !s.trim().is_empty()) {
                    cmd.arg(format!("--force-media-title={t}"));
                }
                for sub in &subs {
                    cmd.arg(format!("--sub-file={sub}"));
                }
                cmd.arg(&url);
            } else if lower.contains("vlc") {
                cmd.arg(&url);
                if let Some(ref t) = title.as_deref().filter(|s| !s.trim().is_empty()) {
                    cmd.arg(format!("--meta-title={t}"));
                }
                if let Some(first) = subs.first() {
                    cmd.arg(format!("--sub-file={first}"));
                }
            } else if lower.contains("potplayer") {
                cmd.arg(&url);
                if let Some(first) = subs.first() {
                    cmd.arg(format!("/sub={first}"));
                }
            } else {
                cmd.arg(&url);
            }
            cmd.spawn()
                .map_err(|e| format!("Failed to launch player '{player}': {e}"))?;
            let player_name = Path::new(&player)
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("media player")
                .to_string();
            return Ok(player_name);
        }

        #[cfg(target_os = "windows")]
        {
            std::process::Command::new("cmd")
                .args(["/C", "start", "", &url])
                .spawn()
                .map_err(err_str)?;
            return Ok("default app".into());
        }
        #[cfg(target_os = "macos")]
        {
            std::process::Command::new("open")
                .arg(&url)
                .spawn()
                .map_err(err_str)?;
            return Ok("default app".into());
        }
        #[cfg(all(unix, not(target_os = "macos")))]
        {
            std::process::Command::new("xdg-open")
                .arg(&url)
                .spawn()
                .map_err(err_str)?;
            return Ok("default app".into());
        }
    }
}

#[tauri::command]
pub async fn prepare_stream_subtitles(
    engine: State<'_, AppEngine>,
    title: String,
) -> CmdResult<Vec<String>> {
    engine.prepare_stream_subtitles(&title).await.map_err(err_str)
}

/// Non-intrusive clipboard text reader (Win32 `CF_UNICODETEXT` on Windows, timestamp-gated
/// `ClipboardManager` on Android) for Magnet / Link Watcher & 1-tap Paste.
#[tauri::command]
pub fn read_clipboard_text(manual: Option<bool>) -> CmdResult<Option<String>> {
    #[cfg(target_os = "android")]
    {
        let only_if_changed = !manual.unwrap_or(false);
        return crate::android_bridge::read_clipboard_text(only_if_changed);
    }
    #[cfg(target_os = "windows")]
    {
        let _ = manual;
        const CF_UNICODETEXT: u32 = 13;

        #[link(name = "user32")]
        extern "system" {
            fn OpenClipboard(hwnd: isize) -> i32;
            fn CloseClipboard() -> i32;
            fn IsClipboardFormatAvailable(format: u32) -> i32;
            fn GetClipboardData(format: u32) -> *mut std::ffi::c_void;
        }
        #[link(name = "kernel32")]
        extern "system" {
            fn GlobalLock(hmem: *mut std::ffi::c_void) -> *const u16;
            fn GlobalUnlock(hmem: *mut std::ffi::c_void) -> i32;
        }

        unsafe {
            if IsClipboardFormatAvailable(CF_UNICODETEXT) == 0 {
                return Ok(None);
            }
            if OpenClipboard(0) == 0 {
                return Ok(None);
            }
            let handle = GetClipboardData(CF_UNICODETEXT);
            let mut result = None;
            if !handle.is_null() {
                let ptr = GlobalLock(handle);
                if !ptr.is_null() {
                    let mut len = 0usize;
                    while len < 4096 && *ptr.add(len) != 0 {
                        len += 1;
                    }
                    let slice = std::slice::from_raw_parts(ptr, len);
                    let text = String::from_utf16_lossy(slice);
                    if !text.trim().is_empty() {
                        result = Some(text);
                    }
                    GlobalUnlock(handle);
                }
            }
            CloseClipboard();
            return Ok(result);
        }
    }
    #[cfg(target_os = "linux")]
    {
        let _ = manual;
        let candidates: [(&str, &[&str]); 3] = [
            ("wl-paste", &["--no-newline", "--type", "text/plain"]),
            ("xclip", &["-o", "-selection", "clipboard"]),
            ("xsel", &["--clipboard", "--output"]),
        ];
        for (cmd, args) in candidates {
            if let Ok(out) = std::process::Command::new(cmd).args(args).output() {
                if out.status.success() {
                    let text = String::from_utf8_lossy(&out.stdout);
                    let trimmed = text.trim();
                    if !trimmed.is_empty() && trimmed.len() <= 4096 {
                        return Ok(Some(trimmed.to_string()));
                    }
                    return Ok(None);
                }
            }
        }
        return Ok(None);
    }
    #[cfg(not(any(target_os = "windows", target_os = "android", target_os = "linux")))]
    {
        let _ = manual;
        Ok(None)
    }
}

/// Triggers an optional post-download OS power action (`sleep`, `shutdown`, or `cancel_shutdown`).
#[tauri::command]
pub fn trigger_power_action(action: String) -> CmdResult<String> {
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;

        match action.as_str() {
            "sleep" => {
                std::process::Command::new("rundll32.exe")
                    .args(["powrprof.dll,SetSuspendState", "0,1,0"])
                    .creation_flags(CREATE_NO_WINDOW)
                    .spawn()
                    .map_err(err_str)?;
                return Ok("Putting PC to sleep...".into());
            }
            "shutdown" => {
                std::process::Command::new("shutdown.exe")
                    .args(["/s", "/t", "10", "/c", "DebridRelay: All downloads completed."])
                    .creation_flags(CREATE_NO_WINDOW)
                    .spawn()
                    .map_err(err_str)?;
                return Ok("Shutting down PC in 10 seconds...".into());
            }
            "cancel_shutdown" => {
                let _ = std::process::Command::new("shutdown.exe")
                    .args(["/a"])
                    .creation_flags(CREATE_NO_WINDOW)
                    .spawn();
                return Ok("Shutdown cancelled.".into());
            }
            _ => return Err(format!("Unknown power action: {action}")),
        }
    }
    #[cfg(target_os = "linux")]
    {
        match action.as_str() {
            "sleep" => {
                std::process::Command::new("systemctl")
                    .arg("suspend")
                    .spawn()
                    .map_err(err_str)?;
                return Ok("Putting system to sleep...".into());
            }
            "shutdown" => {
                std::process::Command::new("systemctl")
                    .arg("poweroff")
                    .spawn()
                    .or_else(|_| std::process::Command::new("shutdown").args(["-h", "now"]).spawn())
                    .map_err(err_str)?;
                return Ok("Shutting down system...".into());
            }
            "cancel_shutdown" => {
                let _ = std::process::Command::new("shutdown").arg("-c").spawn();
                return Ok("Shutdown cancelled.".into());
            }
            _ => return Err(format!("Unknown power action: {action}")),
        }
    }
    #[cfg(not(any(target_os = "windows", target_os = "linux")))]
    {
        Err(format!("Power action '{action}' is not supported on this OS."))
    }
}

/// Cleanly exits the application (bypasses Minimize-to-Tray).
#[tauri::command]
pub fn quit_app(app: AppHandle) {
    if let Some(guard) = app.try_state::<crate::ExitGuard>() {
        guard.0.store(true, std::sync::atomic::Ordering::SeqCst);
    }
    app.exit(0);
}

// ---- Diagnostics, Disk Preflight, Events, Indexer Health, HatchZip, Backup & In-App Updates ----

#[tauri::command]
pub async fn get_debug_report(
    engine: State<'_, AppEngine>,
    include_filenames: bool,
) -> CmdResult<String> {
    engine.get_debug_report(include_filenames).await.map_err(err_str)
}

#[tauri::command]
pub fn clear_diagnostic_logs(engine: State<'_, AppEngine>) -> CmdResult<()> {
    engine.clear_diagnostic_logs();
    Ok(())
}

#[tauri::command]
pub fn check_disk_space(
    engine: State<'_, AppEngine>,
    dir: String,
    needed_bytes: Option<u64>,
) -> CmdResult<Option<DiskSpaceInfo>> {
    Ok(engine.check_disk_space(&dir, needed_bytes.unwrap_or(0)))
}

#[tauri::command]
pub fn get_download_events(
    engine: State<'_, AppEngine>,
    id: String,
) -> CmdResult<Vec<DownloadEvent>> {
    Ok(engine.get_download_events(&id))
}

#[tauri::command]
pub async fn check_indexers_health(
    engine: State<'_, AppEngine>,
) -> CmdResult<Vec<IndexerHealthStatus>> {
    engine.check_indexers_health().await.map_err(err_str)
}

#[tauri::command]
pub fn get_hatchzip_status(engine: State<'_, AppEngine>) -> CmdResult<HatchZipStatus> {
    Ok(engine.get_hatchzip_status())
}

#[tauri::command]
pub async fn extract_download_archive(
    engine: State<'_, AppEngine>,
    id: String,
    password: Option<String>,
) -> CmdResult<String> {
    let out_dir = engine
        .extract_download_archive(&id, password)
        .await
        .map_err(err_str)?;
    #[cfg(target_os = "android")]
    if let Ok(entries) = std::fs::read_dir(&out_dir) {
        for entry in entries.flatten().take(200) {
            let p = entry.path();
            if p.is_file() {
                crate::android_bridge::scan_media_file(&p.to_string_lossy());
            }
        }
    }
    Ok(out_dir)
}

#[tauri::command]
pub async fn verify_file_checksum(
    engine: State<'_, AppEngine>,
    path: String,
    algorithm: String,
    expected: Option<String>,
) -> CmdResult<ChecksumResult> {
    engine
        .verify_file_checksum(path, algorithm, expected)
        .await
        .map_err(err_str)
}

#[tauri::command]
pub async fn verify_download_integrity(
    engine: State<'_, AppEngine>,
    id: String,
) -> CmdResult<ChecksumResult> {
    engine
        .verify_download_integrity(&id)
        .await
        .map_err(err_str)
}

#[tauri::command]
pub fn export_settings_bundle(
    engine: State<'_, AppEngine>,
    include_api_keys: bool,
) -> CmdResult<String> {
    engine.export_settings_bundle(include_api_keys).map_err(err_str)
}

#[tauri::command]
pub async fn import_settings_bundle(
    engine: State<'_, AppEngine>,
    json: String,
) -> CmdResult<SettingsImportSummary> {
    engine.import_settings_bundle(&json).await.map_err(err_str)
}

#[tauri::command]
pub fn write_text_file(path: String, content: String) -> CmdResult<()> {
    let p = std::path::Path::new(&path);
    if let Some(parent) = p.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    std::fs::write(p, content.as_bytes()).map_err(err_str)
}

#[tauri::command]
pub fn read_text_file(path: String) -> CmdResult<String> {
    std::fs::read_to_string(&path).map_err(err_str)
}

#[tauri::command]
pub fn copy_to_clipboard(text: String) -> CmdResult<()> {
    #[cfg(target_os = "android")]
    {
        return crate::android_bridge::copy_to_clipboard(&text);
    }
    #[cfg(not(target_os = "android"))]
    {
        let _ = text;
        Err("Use navigator.clipboard on desktop".into())
    }
}

#[tauri::command]
pub fn share_text(title: String, text: String) -> CmdResult<()> {
    #[cfg(target_os = "android")]
    {
        return crate::android_bridge::share_text(&title, &text);
    }
    #[cfg(not(target_os = "android"))]
    {
        let _ = (title, text);
        Err("Native share sheet is only supported on Android".into())
    }
}

#[derive(Serialize)]
pub struct ProtocolAssociationStatus {
    pub supported: bool,
    pub magnet_registered: bool,
    pub torrent_registered: bool,
}

#[cfg(target_os = "windows")]
fn run_reg(args: &[&str]) -> CmdResult<String> {
    use std::os::windows::process::CommandExt;
    let out = std::process::Command::new("reg.exe")
        .args(args)
        .creation_flags(0x0800_0000)
        .output()
        .map_err(err_str)?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).to_string())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
    }
}

#[tauri::command]
pub fn get_protocol_associations() -> CmdResult<ProtocolAssociationStatus> {
    #[cfg(target_os = "windows")]
    {
        let exe = std::env::current_exe()
            .ok()
            .map(|p| p.to_string_lossy().to_ascii_lowercase())
            .unwrap_or_default();
        let magnet_ok = run_reg(&["query", r"HKCU\Software\Classes\magnet\shell\open\command", "/ve"])
            .map(|s| s.to_ascii_lowercase().contains(&exe) && !exe.is_empty())
            .unwrap_or(false);
        let torrent_ok = run_reg(&[
            "query",
            r"HKCU\Software\Classes\DebridRelay.Torrent\shell\open\command",
            "/ve",
        ])
        .map(|s| s.to_ascii_lowercase().contains(&exe) && !exe.is_empty())
        .unwrap_or(false);
        return Ok(ProtocolAssociationStatus {
            supported: true,
            magnet_registered: magnet_ok,
            torrent_registered: torrent_ok,
        });
    }
    #[cfg(target_os = "linux")]
    {
        let query = |mime: &str| {
            std::process::Command::new("xdg-mime")
                .args(["query", "default", mime])
                .output()
                .ok()
                .filter(|o| o.status.success())
                .map(|o| {
                    String::from_utf8_lossy(&o.stdout)
                        .to_ascii_lowercase()
                        .contains("debridrelay")
                })
                .unwrap_or(false)
        };
        return Ok(ProtocolAssociationStatus {
            supported: true,
            magnet_registered: query("x-scheme-handler/magnet"),
            torrent_registered: query("application/x-bittorrent"),
        });
    }
    #[cfg(not(any(target_os = "windows", target_os = "linux")))]
    {
        Ok(ProtocolAssociationStatus {
            supported: false,
            magnet_registered: false,
            torrent_registered: false,
        })
    }
}

#[tauri::command]
pub fn set_protocol_associations(enabled: bool) -> CmdResult<ProtocolAssociationStatus> {
    #[cfg(target_os = "windows")]
    {
        if enabled {
            let exe = std::env::current_exe().map_err(err_str)?;
            let exe_str = exe.to_string_lossy().to_string();
            let cmd_val = format!("\"{exe_str}\" \"%1\"");
            let icon_val = format!("\"{exe_str}\",0");

            run_reg(&["add", r"HKCU\Software\Classes\magnet", "/ve", "/d", "URL:Magnet Protocol", "/f"])?;
            run_reg(&["add", r"HKCU\Software\Classes\magnet", "/v", "URL Protocol", "/t", "REG_SZ", "/d", "", "/f"])?;
            run_reg(&["add", r"HKCU\Software\Classes\magnet\DefaultIcon", "/ve", "/d", &icon_val, "/f"])?;
            run_reg(&["add", r"HKCU\Software\Classes\magnet\shell\open\command", "/ve", "/d", &cmd_val, "/f"])?;

            run_reg(&["add", r"HKCU\Software\Classes\.torrent", "/ve", "/d", "DebridRelay.Torrent", "/f"])?;
            run_reg(&["add", r"HKCU\Software\Classes\DebridRelay.Torrent", "/ve", "/d", "BitTorrent File (DebridRelay)", "/f"])?;
            run_reg(&["add", r"HKCU\Software\Classes\DebridRelay.Torrent\DefaultIcon", "/ve", "/d", &icon_val, "/f"])?;
            run_reg(&["add", r"HKCU\Software\Classes\DebridRelay.Torrent\shell\open\command", "/ve", "/d", &cmd_val, "/f"])?;
        } else {
            let _ = run_reg(&["delete", r"HKCU\Software\Classes\magnet", "/f"]);
            let _ = run_reg(&["delete", r"HKCU\Software\Classes\DebridRelay.Torrent", "/f"]);
            let _ = run_reg(&["delete", r"HKCU\Software\Classes\.torrent", "/ve", "/f"]);
        }
        return get_protocol_associations();
    }
    #[cfg(target_os = "linux")]
    {
        let data_home = std::env::var("XDG_DATA_HOME")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .map(std::path::PathBuf::from)
            .or_else(|| {
                std::env::var("HOME")
                    .ok()
                    .filter(|s| !s.trim().is_empty())
                    .map(|h| std::path::PathBuf::from(h).join(".local").join("share"))
            })
            .ok_or_else(|| "Could not locate XDG data directory".to_string())?;
        let apps_dir = data_home.join("applications");
        let desktop_file = apps_dir.join("debridrelay.desktop");
        if enabled {
            std::fs::create_dir_all(&apps_dir).map_err(err_str)?;
            let exe = std::env::var("APPIMAGE")
                .ok()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| {
                    std::env::current_exe()
                        .map(|p| p.to_string_lossy().to_string())
                        .unwrap_or_else(|_| "debridrelay".to_string())
                });
            let content = format!(
                "[Desktop Entry]\nType=Application\nName=DebridRelay\nComment=Debrid Search & Download Manager\nExec=\"{exe}\" %u\nIcon=debridrelay\nTerminal=false\nCategories=Network;FileTransfer;\nMimeType=x-scheme-handler/magnet;application/x-bittorrent;\n"
            );
            std::fs::write(&desktop_file, content).map_err(err_str)?;
            let _ = std::process::Command::new("xdg-mime")
                .args([
                    "default",
                    "debridrelay.desktop",
                    "x-scheme-handler/magnet",
                    "application/x-bittorrent",
                ])
                .status();
            let _ = std::process::Command::new("update-desktop-database")
                .arg(&apps_dir)
                .status();
        } else {
            let _ = std::fs::remove_file(&desktop_file);
            let _ = std::process::Command::new("update-desktop-database")
                .arg(&apps_dir)
                .status();
        }
        return get_protocol_associations();
    }
    #[cfg(not(any(target_os = "windows", target_os = "linux")))]
    {
        let _ = enabled;
        Err("Default magnet/.torrent registration is only supported on Windows and Linux.".into())
    }
}

#[tauri::command]
pub fn take_pending_intake(
    state: State<'_, crate::PendingIntake>,
) -> CmdResult<Vec<crate::ExternalIntake>> {
    let mut guard = state.0.lock().map_err(err_str)?;
    #[allow(unused_mut)]
    let mut items = std::mem::take(&mut *guard);
    #[cfg(target_os = "android")]
    {
        let raw = crate::android_bridge::take_pending_intakes_json();
        if let Ok(mut android_items) = serde_json::from_str::<Vec<crate::ExternalIntake>>(&raw) {
            items.append(&mut android_items);
        }
    }
    Ok(items)
}

#[derive(Clone, Serialize)]
struct UpdateProgressPayload {
    downloaded: u64,
    total: u64,
    stage: String,
}

#[tauri::command]
pub fn show_main_window(app: AppHandle) {
    #[cfg(desktop)]
    if let Some(win) = app.get_webview_window("main") {
        let _ = win.show();
        let _ = win.unminimize();
        let _ = win.set_focus();
    }
    #[cfg(not(desktop))]
    let _ = app;
}

#[tauri::command]
pub async fn download_and_install_update(
    app: AppHandle,
    engine: State<'_, AppEngine>,
    download_url: String,
    version: String,
) -> CmdResult<String> {
    let url = download_url.trim().to_string();
    if !url.starts_with("https://") && !url.starts_with("http://") {
        return Err("Update URL must start with https:// or http://".into());
    }
    let clean_ver: String = version
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '.' || *c == '-')
        .collect();
    let clean_ver = if clean_ver.is_empty() {
        "latest".to_string()
    } else {
        clean_ver
    };

    let lower_url = url.to_ascii_lowercase();
    let ext = if lower_url.ends_with(".apk") {
        "apk"
    } else if lower_url.ends_with(".msi") {
        "msi"
    } else if lower_url.ends_with(".appimage") {
        "AppImage"
    } else if lower_url.ends_with(".deb") {
        "deb"
    } else {
        "exe"
    };

    let update_dir = if cfg!(target_os = "android") {
        engine.app_data_dir().join("files").join("updates")
    } else {
        std::env::temp_dir().join("DebridRelay-update")
    };
    let dest = update_dir.join(format!("DebridRelay_{clean_ver}_update.{ext}"));

    // Clean up stale installers from older versions so updates don't waste phone storage
    if let Ok(entries) = std::fs::read_dir(&update_dir) {
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_file() && p != dest {
                let _ = std::fs::remove_file(p);
            }
        }
    }

    // If the exact version installer was already downloaded (e.g. user just enabled Android
    // "Install unknown apps" and tapped Install again), skip re-downloading it!
    let cached_size = if cfg!(target_os = "android") && ext == "apk" {
        std::fs::metadata(&dest)
            .ok()
            .filter(|m| m.len() >= 1024 * 1024)
            .map(|m| m.len())
    } else {
        None
    };

    let size = if let Some(existing_len) = cached_size {
        existing_len
    } else {
        let emit_app = app.clone();
        let _ = emit_app.emit(
            "update:progress",
            UpdateProgressPayload {
                downloaded: 0,
                total: 0,
                stage: "downloading".into(),
            },
        );

        engine
            .download_file_with_progress(&url, &dest, move |downloaded, total| {
                let _ = emit_app.emit(
                    "update:progress",
                    UpdateProgressPayload {
                        downloaded,
                        total,
                        stage: "downloading".into(),
                    },
                );
            })
            .await
            .map_err(err_str)?
    };

    if size < 1024 {
        let _ = std::fs::remove_file(&dest);
        return Err("Downloaded update file is unexpectedly small; aborting install.".into());
    }

    let _ = app.emit(
        "update:progress",
        UpdateProgressPayload {
            downloaded: size,
            total: size,
            stage: "installing".into(),
        },
    );

    // Flush active downloads cleanly before exiting/installing so resume stays byte-exact
    let _ = tokio::time::timeout(
        std::time::Duration::from_secs(4),
        engine.pause_all_downloads(),
    )
    .await;

    let dest_str = dest.to_string_lossy().to_string();

    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        // NOTE: CREATE_NO_WINDOW and DETACHED_PROCESS are mutually exclusive in CreateProcessW;
        // use CREATE_NO_WINDOW alone so powershell.exe always launches reliably without a console flash.
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;

        let current_pid = std::process::id();
        let current_exe = std::env::current_exe()
            .map(|p| p.to_string_lossy().to_string())
            .unwrap_or_else(|_| {
                std::env::var("LOCALAPPDATA")
                    .map(|d| format!("{d}\\DebridRelay\\debridrelay.exe"))
                    .unwrap_or_default()
            });

        // Escape single quotes for PowerShell single-quoted literals
        let ps_dest = dest_str.replace('\'', "''");
        let ps_exe = current_exe.replace('\'', "''");
        let ps_ver = clean_ver.trim_start_matches(['v', 'V']).replace('\'', "''");
        let ps_ext = ext.replace('\'', "''");
        let helper_path = update_dir.join("apply_update.ps1");

        let helper_script = format!(
            r#"$ErrorActionPreference = 'Continue'
$logPath = Join-Path $env:TEMP 'debridrelay_update.log'
function Write-UpdLog([string]$msg) {{
    try {{
        Add-Content -LiteralPath $logPath -Value ("[" + (Get-Date -Format 'yyyy-MM-dd HH:mm:ss') + "] " + $msg) -ErrorAction SilentlyContinue
    }} catch {{}}
}}

$targetPid = {current_pid}
$installer = '{ps_dest}'
$currentExe = '{ps_exe}'
$expectedVer = '{ps_ver}'
$ext = '{ps_ext}'

Write-UpdLog "=== Starting DebridRelay update to $expectedVer (pid=$targetPid, exe=$currentExe, installer=$installer) ==="

# 1. Wait for current process + any other DebridRelay instances to exit cleanly
for ($i = 0; $i -lt 45; $i++) {{
    $procs = Get-Process -Name 'debridrelay' -ErrorAction SilentlyContinue
    if (-not $procs) {{ break }}
    Start-Sleep -Milliseconds 150
}}
$stillRunning = Get-Process -Name 'debridrelay' -ErrorAction SilentlyContinue
if ($stillRunning) {{
    Write-UpdLog "Force-stopping remaining debridrelay processes..."
    $stillRunning | Stop-Process -Force -ErrorAction SilentlyContinue
    Start-Sleep -Milliseconds 600
}}

# 2. Decide writable install directory so NSIS installs to the exact folder we relaunch from
$currentDir = if ($currentExe) {{ Split-Path -Parent $currentExe }} else {{ Join-Path $env:LOCALAPPDATA 'DebridRelay' }}
$dirWritable = $false
try {{
    if (Test-Path -LiteralPath $currentDir) {{
        $probe = Join-Path $currentDir ".debridrelay_upd_probe_$PID"
        [System.IO.File]::WriteAllText($probe, 'ok')
        Remove-Item -LiteralPath $probe -Force -ErrorAction SilentlyContinue
        $dirWritable = $true
    }}
}} catch {{
    $dirWritable = $false
}}

$installDir = if ($dirWritable) {{ $currentDir }} else {{ Join-Path $env:LOCALAPPDATA 'DebridRelay' }}
$targetExe = Join-Path $installDir 'debridrelay.exe'
Write-UpdLog "Target installDir=$installDir (currentDirWritable=$dirWritable)"

# 3. Wait until targetExe is no longer locked by OS/WebView2/Defender AND installer is readable
function Wait-FileUnlocked([string]$path, [bool]$forWrite) {{
    if (-not (Test-Path -LiteralPath $path)) {{ return $true }}
    for ($w = 0; $w -lt 50; $w++) {{
        try {{
            $access = if ($forWrite) {{ [System.IO.FileAccess]::ReadWrite }} else {{ [System.IO.FileAccess]::Read }}
            $share = if ($forWrite) {{ [System.IO.FileShare]::None }} else {{ [System.IO.FileShare]::Read }}
            $fs = [System.IO.File]::Open($path, [System.IO.FileMode]::Open, $access, $share)
            $fs.Close()
            $fs.Dispose()
            return $true
        }} catch {{
            Start-Sleep -Milliseconds 200
        }}
    }}
    return $false
}}

$exeUnlocked = Wait-FileUnlocked $targetExe $true
$instReady = Wait-FileUnlocked $installer $false
Write-UpdLog "Lock check: targetExeUnlocked=$exeUnlocked installerReady=$instReady"

function Get-ExeVersion([string]$path) {{
    try {{
        if (Test-Path -LiteralPath $path) {{
            return ((Get-Item -LiteralPath $path).VersionInfo.ProductVersion).Trim()
        }}
    }} catch {{}}
    return ''
}}

$beforeVer = Get-ExeVersion $targetExe
$beforeMtime = if (Test-Path -LiteralPath $targetExe) {{ (Get-Item -LiteralPath $targetExe).LastWriteTimeUtc.Ticks }} else {{ 0 }}

# 4. Run installer with explicit /D= (NSIS requires /D= to be the VERY LAST unquoted argument!)
function Invoke-SilentInstall() {{
    try {{
        if ($ext -eq 'msi') {{
            $p = Start-Process -FilePath 'msiexec.exe' -ArgumentList "/i `"$installer`" /passive" -PassThru -Wait -ErrorAction Stop
            return $p.ExitCode
        }} else {{
            # Pass single raw string so NSIS sees exact `/S /UPDATE /D=<path>` even when username contains spaces
            $rawArgs = "/S /UPDATE /D=$installDir"
            Write-UpdLog "Running: $installer $rawArgs"
            $p = Start-Process -FilePath $installer -ArgumentList $rawArgs -PassThru -Wait -ErrorAction Stop
            return $p.ExitCode
        }}
    }} catch {{
        Write-UpdLog "Start-Process failed: $($_.Exception.Message)"
        return -1
    }}
}}

$updated = $false
for ($attempt = 1; $attempt -le 2; $attempt++) {{
    $code = Invoke-SilentInstall
    Start-Sleep -Milliseconds 400
    $afterVer = Get-ExeVersion $targetExe
    $afterMtime = if (Test-Path -LiteralPath $targetExe) {{ (Get-Item -LiteralPath $targetExe).LastWriteTimeUtc.Ticks }} else {{ 0 }}
    Write-UpdLog "Attempt $attempt exitCode=$code beforeVer=$beforeVer afterVer=$afterVer expected=$expectedVer mtimeChanged=$($afterMtime -ne $beforeMtime)"

    if ($code -eq 0 -and (Test-Path -LiteralPath $targetExe)) {{
        $verMatched = $false
        if ($expectedVer -and $expectedVer -ne 'latest' -and $afterVer) {{
            $verMatched = ($afterVer -eq $expectedVer) -or ($afterVer.StartsWith("$expectedVer.")) -or ($afterVer.StartsWith("$expectedVer-"))
        }} else {{
            $verMatched = ($afterMtime -ne $beforeMtime) -or (-not $beforeVer)
        }}
        if ($verMatched) {{
            $updated = $true
            break
        }}
    }}
    Write-UpdLog "Attempt $attempt did not verify updated binary; waiting before retry..."
    Get-Process -Name 'debridrelay' -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue
    Start-Sleep -Milliseconds 1200
    $null = Wait-FileUnlocked $targetExe $true
}}

if (-not $updated) {{
    # Fallback: launch interactive installer UI so the update still succeeds instead of silently relaunching the old app!
    Write-UpdLog "Silent update could not verify new version; launching interactive installer UI."
    try {{
        if ($ext -eq 'msi') {{
            Start-Process -FilePath 'msiexec.exe' -ArgumentList "/i `"$installer`""
        }} else {{
            Start-Process -FilePath $installer -ArgumentList '/UPDATE'
        }}
    }} catch {{
        Write-UpdLog "Interactive fallback failed: $($_.Exception.Message)"
        if (Test-Path -LiteralPath $targetExe) {{ Start-Process -FilePath $targetExe }}
    }}
    Remove-Item -LiteralPath $PSCommandPath -Force -ErrorAction SilentlyContinue
    exit 1
}}

# 5. Refresh Start Menu shortcut & Windows icon cache, then relaunch the updated binary
$relaunch = $targetExe
try {{
    $programsDir = [Environment]::GetFolderPath('Programs')
    if ([string]::IsNullOrWhiteSpace($programsDir)) {{
        $programsDir = Join-Path $env:APPDATA 'Microsoft\Windows\Start Menu\Programs'
    }}
    $lnkPath = Join-Path $programsDir 'DebridRelay.lnk'
    if (Test-Path -LiteralPath $relaunch) {{
        $wsh = New-Object -ComObject WScript.Shell
        $sc = $wsh.CreateShortcut($lnkPath)
        $sc.TargetPath = $relaunch
        $sc.WorkingDirectory = Split-Path -Parent $relaunch
        $sc.IconLocation = "$relaunch,0"
        $sc.Description = 'DebridRelay - Debrid Search & Download Manager'
        $sc.Save()
    }}
}} catch {{}}
try {{
    Add-Type -TypeDefinition 'using System; using System.Runtime.InteropServices; public static class DbxUpdIcon {{ [DllImport("shell32.dll")] public static extern void SHChangeNotify(uint wEventId, uint uFlags, IntPtr dwItem1, IntPtr dwItem2); }}'
    [DbxUpdIcon]::SHChangeNotify(0x08000000, 0x0000, [IntPtr]::Zero, [IntPtr]::Zero)
}} catch {{}}

Write-UpdLog "Update verified! Relaunching $relaunch"
if (Test-Path -LiteralPath $relaunch) {{
    Start-Process -FilePath $relaunch
}}
Remove-Item -LiteralPath $installer -Force -ErrorAction SilentlyContinue
Remove-Item -LiteralPath $PSCommandPath -Force -ErrorAction SilentlyContinue
"#
        );

        std::fs::write(&helper_path, helper_script.as_bytes()).map_err(err_str)?;

        std::process::Command::new("powershell.exe")
            .args([
                "-NoProfile",
                "-WindowStyle",
                "Hidden",
                "-ExecutionPolicy",
                "Bypass",
                "-File",
                &helper_path.to_string_lossy(),
            ])
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .map_err(err_str)?;

        if let Some(guard) = app.try_state::<crate::ExitGuard>() {
            guard.0.store(true, std::sync::atomic::Ordering::SeqCst);
        }
        let exit_app = app.clone();
        tauri::async_runtime::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_millis(250)).await;
            exit_app.exit(0);
        });
        return Ok("Updating DebridRelay in place — it will reopen automatically in a few seconds.".into());
    }

    #[cfg(target_os = "android")]
    {
        if let Some(hint) = crate::android_bridge::install_apk(&dest_str)? {
            return Ok(hint);
        }
        return Ok("Update APK ready — tap Install on Android's prompt.".into());
    }

    #[cfg(target_os = "linux")]
    {
        if ext == "AppImage" {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&dest, std::fs::Permissions::from_mode(0o755));
            if let Ok(appimage_path) = std::env::var("APPIMAGE") {
                let target = std::path::PathBuf::from(&appimage_path);
                if let Some(parent) = target.parent() {
                    let staged = parent.join(".debridrelay_update.AppImage.tmp");
                    if std::fs::copy(&dest, &staged).is_ok() {
                        let _ = std::fs::set_permissions(&staged, std::fs::Permissions::from_mode(0o755));
                        if std::fs::rename(&staged, &target).is_ok() {
                            let _ = std::fs::remove_file(&dest);
                            let _ = std::process::Command::new(&target).spawn();
                            if let Some(guard) = app.try_state::<crate::ExitGuard>() {
                                guard.0.store(true, std::sync::atomic::Ordering::SeqCst);
                            }
                            let exit_app = app.clone();
                            tauri::async_runtime::spawn(async move {
                                tokio::time::sleep(std::time::Duration::from_millis(250)).await;
                                exit_app.exit(0);
                            });
                            return Ok("DebridRelay AppImage updated in place — restarting now.".into());
                        }
                        let _ = std::fs::remove_file(&staged);
                    }
                }
            }
        }
        let _ = reveal_in_folder(dest_str.clone());
        Ok(format!("Update downloaded to {dest_str}"))
    }

    #[cfg(not(any(target_os = "windows", target_os = "android", target_os = "linux")))]
    {
        let _ = open_file_path(dest_str.clone());
        Ok(format!("Update downloaded to {dest_str}"))
    }
}

// ---- Keychain, Remote ZIP, Watch List & Media Server (v0.7.0) ----

#[tauri::command]
pub fn is_keychain_active(engine: State<'_, AppEngine>) -> bool {
    engine.is_keychain_active()
}

#[tauri::command]
pub async fn list_remote_zip(
    engine: State<'_, AppEngine>,
    url: String,
) -> CmdResult<RemoteZipListing> {
    engine.list_remote_zip(&url).await.map_err(err_str)
}

#[tauri::command]
pub async fn list_cloud_remote_zip(
    engine: State<'_, AppEngine>,
    item_id: String,
    file_id: Option<String>,
    kind: CloudItemKind,
    zip: bool,
    account_id: Option<String>,
) -> CmdResult<RemoteZipListing> {
    let direct_url = engine
        .get_cloud_download_link(&item_id, file_id.as_deref(), kind, zip, account_id.as_deref())
        .await
        .map_err(err_str)?;
    engine.list_remote_zip(&direct_url).await.map_err(err_str)
}

#[derive(Clone, Serialize)]
struct RemoteZipProgressPayload {
    name: String,
    downloaded: u64,
    total: u64,
}

#[tauri::command]
pub async fn download_remote_zip_entry(
    app: AppHandle,
    engine: State<'_, AppEngine>,
    url: String,
    entry: RemoteZipEntry,
    save_dir: Option<String>,
    preserve_subdirs: Option<bool>,
) -> CmdResult<String> {
    let entry_name = entry.short_name.clone();
    let emit_app = app.clone();
    engine
        .download_remote_zip_entry(
            &url,
            &entry,
            save_dir,
            preserve_subdirs.unwrap_or(false),
            move |downloaded, total| {
                let _ = emit_app.emit(
                    "remotezip:progress",
                    RemoteZipProgressPayload {
                        name: entry_name.clone(),
                        downloaded,
                        total,
                    },
                );
            },
        )
        .await
        .map_err(err_str)
}

#[tauri::command]
pub fn list_watch_items(engine: State<'_, AppEngine>) -> CmdResult<Vec<WatchItem>> {
    engine.list_watch_items().map_err(err_str)
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub fn save_watch_item(
    engine: State<'_, AppEngine>,
    id: Option<String>,
    query: String,
    category: SearchCategory,
    quality_filter: Option<String>,
    min_seeders: Option<u32>,
    auto_add_cached: Option<bool>,
    enabled: Option<bool>,
) -> CmdResult<WatchItem> {
    engine
        .save_watch_item(
            id,
            query,
            category,
            quality_filter.unwrap_or_default(),
            min_seeders.unwrap_or(0),
            auto_add_cached.unwrap_or(false),
            enabled.unwrap_or(true),
        )
        .map_err(err_str)
}

#[tauri::command]
pub fn delete_watch_item(engine: State<'_, AppEngine>, id: String) -> CmdResult<()> {
    engine.delete_watch_item(&id).map_err(err_str)
}

#[tauri::command]
pub async fn check_watch_item(
    engine: State<'_, AppEngine>,
    id: String,
) -> CmdResult<WatchCheckSummary> {
    engine.check_watch_item(&id).await.map_err(err_str)
}

#[tauri::command]
pub async fn check_all_watch_items(
    engine: State<'_, AppEngine>,
) -> CmdResult<WatchCheckSummary> {
    engine.check_all_watch_items().await.map_err(err_str)
}

#[tauri::command]
pub async fn test_media_server_rescan(
    engine: State<'_, AppEngine>,
    kind: String,
    url: String,
    token: String,
) -> CmdResult<String> {
    engine
        .test_media_server_rescan(&kind, &url, &token)
        .await
        .map_err(err_str)
}

// ---- Browser Extension Bridge & Desktop Autostart ----

#[tauri::command]
pub async fn get_browser_bridge_status(
    engine: State<'_, AppEngine>,
    bridge: State<'_, crate::browser_bridge::BrowserBridgeState>,
) -> CmdResult<crate::browser_bridge::BrowserBridgeStatus> {
    let _ = engine.ensure_browser_bridge_credentials().await;
    Ok(bridge.status(&engine).await)
}

#[tauri::command]
pub async fn open_browser_extension_folder(
    engine: State<'_, AppEngine>,
    bridge: State<'_, crate::browser_bridge::BrowserBridgeState>,
    firefox: Option<bool>,
) -> CmdResult<String> {
    let (port, token) = engine
        .ensure_browser_bridge_credentials()
        .await
        .map_err(err_str)?;
    let (ext_dir, ff_dir) = bridge.extension_dirs().await;
    crate::browser_bridge::sync_extension_files(&ext_dir, port, &token).map_err(err_str)?;

    let target = if firefox.unwrap_or(false) {
        ff_dir
    } else {
        ext_dir
    };
    let target_str = target.to_string_lossy().to_string();

    #[cfg(target_os = "windows")]
    {
        std::process::Command::new("explorer")
            .arg(&target)
            .spawn()
            .map_err(err_str)?;
    }
    #[cfg(target_os = "linux")]
    {
        let _ = std::process::Command::new("xdg-open").arg(&target).spawn();
    }
    #[cfg(target_os = "macos")]
    {
        let _ = std::process::Command::new("open").arg(&target).spawn();
    }

    Ok(target_str)
}

#[tauri::command]
pub async fn regenerate_browser_bridge_token(
    engine: State<'_, AppEngine>,
    bridge: State<'_, crate::browser_bridge::BrowserBridgeState>,
) -> CmdResult<crate::browser_bridge::BrowserBridgeStatus> {
    let token = engine
        .regenerate_browser_bridge_token()
        .await
        .map_err(err_str)?;
    let settings = engine.get_settings().map_err(err_str)?;
    let (ext_dir, _) = bridge.extension_dirs().await;
    crate::browser_bridge::sync_extension_files(&ext_dir, settings.browser_bridge_port, &token)
        .map_err(err_str)?;
    Ok(bridge.status(&engine).await)
}

#[tauri::command]
pub async fn respond_browser_pair_request(
    bridge: State<'_, crate::browser_bridge::BrowserBridgeState>,
    request_id: String,
    approve: bool,
) -> CmdResult<bool> {
    Ok(bridge.respond_pair_request(&request_id, approve).await)
}

#[tauri::command]
pub fn get_autostart_enabled() -> CmdResult<bool> {
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let out = std::process::Command::new("reg.exe")
            .args([
                "query",
                r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run",
                "/v",
                "DebridRelay",
            ])
            .creation_flags(CREATE_NO_WINDOW)
            .output()
            .map_err(err_str)?;
        return Ok(out.status.success());
    }
    #[cfg(target_os = "linux")]
    {
        let cfg = std::env::var_os("XDG_CONFIG_HOME")
            .filter(|v| !v.is_empty())
            .map(std::path::PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| std::path::PathBuf::from(h).join(".config")));
        if let Some(cfg) = cfg {
            return Ok(cfg.join("autostart").join("debridrelay.desktop").exists());
        }
        return Ok(false);
    }
    #[cfg(not(any(target_os = "windows", target_os = "linux")))]
    {
        Ok(false)
    }
}

#[tauri::command]
pub fn set_autostart_enabled(enabled: bool) -> CmdResult<bool> {
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        if enabled {
            let exe = std::env::current_exe()
                .map_err(err_str)?
                .to_string_lossy()
                .to_string();
            let cmd_val = format!("\"{exe}\" --minimized");
            let out = std::process::Command::new("reg.exe")
                .args([
                    "add",
                    r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run",
                    "/v",
                    "DebridRelay",
                    "/t",
                    "REG_SZ",
                    "/d",
                    &cmd_val,
                    "/f",
                ])
                .creation_flags(CREATE_NO_WINDOW)
                .output()
                .map_err(err_str)?;
            if !out.status.success() {
                return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
            }
            return Ok(true);
        } else {
            let _ = std::process::Command::new("reg.exe")
                .args([
                    "delete",
                    r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run",
                    "/v",
                    "DebridRelay",
                    "/f",
                ])
                .creation_flags(CREATE_NO_WINDOW)
                .output();
            return Ok(false);
        }
    }
    #[cfg(target_os = "linux")]
    {
        let cfg = std::env::var_os("XDG_CONFIG_HOME")
            .filter(|v| !v.is_empty())
            .map(std::path::PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| std::path::PathBuf::from(h).join(".config")));
        let Some(cfg) = cfg else {
            return Err("Could not locate ~/.config directory".into());
        };
        let dir = cfg.join("autostart");
        let file = dir.join("debridrelay.desktop");
        if enabled {
            let exe = std::env::current_exe()
                .map_err(err_str)?
                .to_string_lossy()
                .to_string();
            std::fs::create_dir_all(&dir).map_err(err_str)?;
            let content = format!(
                "[Desktop Entry]\nType=Application\nName=DebridRelay\nExec=\"{exe}\" --minimized\nX-GNOME-Autostart-enabled=true\n"
            );
            std::fs::write(&file, content).map_err(err_str)?;
            return Ok(true);
        } else {
            let _ = std::fs::remove_file(&file);
            return Ok(false);
        }
    }
    #[cfg(not(any(target_os = "windows", target_os = "linux")))]
    {
        let _ = enabled;
        Ok(false)
    }
}
