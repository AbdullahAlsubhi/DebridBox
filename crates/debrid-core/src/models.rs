use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DebridProviderKind {
    TorBox,
    RealDebrid,
    AllDebrid,
    Premiumize,
}

impl DebridProviderKind {
    pub fn display_name(&self) -> &'static str {
        match self {
            Self::TorBox => "TorBox",
            Self::RealDebrid => "Real-Debrid",
            Self::AllDebrid => "AllDebrid",
            Self::Premiumize => "Premiumize",
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::TorBox => "tor_box",
            Self::RealDebrid => "real_debrid",
            Self::AllDebrid => "all_debrid",
            Self::Premiumize => "premiumize",
        }
    }

    pub fn from_db_str(s: &str) -> Option<Self> {
        match s {
            "tor_box" | "torbox" => Some(Self::TorBox),
            "real_debrid" | "realdebrid" => Some(Self::RealDebrid),
            "all_debrid" | "alldebrid" => Some(Self::AllDebrid),
            "premiumize" => Some(Self::Premiumize),
            _ => None,
        }
    }

    pub fn supports_cache_check(&self) -> bool {
        matches!(self, Self::TorBox | Self::Premiumize)
    }

    pub fn supports_web_downloads(&self) -> bool {
        true
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DebridAccount {
    pub id: String,
    pub provider: DebridProviderKind,
    pub label: String,
    pub api_key: String,
    pub is_active: bool,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AccountView {
    pub id: String,
    pub provider: DebridProviderKind,
    pub provider_name: String,
    pub label: String,
    pub masked_api_key: String,
    pub is_active: bool,
    pub supports_cache_check: bool,
    pub created_at: String,
}

impl From<&DebridAccount> for AccountView {
    fn from(acc: &DebridAccount) -> Self {
        Self {
            id: acc.id.clone(),
            provider: acc.provider,
            provider_name: acc.provider.display_name().to_string(),
            label: acc.label.clone(),
            masked_api_key: mask_api_key(&acc.api_key),
            is_active: acc.is_active,
            supports_cache_check: acc.provider.supports_cache_check(),
            created_at: acc.created_at.clone(),
        }
    }
}

pub fn mask_api_key(key: &str) -> String {
    let trimmed = key.trim();
    let len = trimmed.chars().count();
    if len <= 8 {
        return "••••••••".to_string();
    }
    let start: String = trimmed.chars().take(4).collect();
    let end: String = trimmed.chars().skip(len - 4).collect();
    format!("{start}••••••{end}")
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UserAccountInfo {
    pub provider: DebridProviderKind,
    pub username: Option<String>,
    pub email: Option<String>,
    pub plan_name: String,
    pub is_premium: bool,
    pub expires_at: Option<String>,
    pub total_downloaded_bytes: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CloudItemKind {
    Torrent,
    WebDownload,
    Usenet,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CloudItemStatus {
    Cached,
    Ready,
    Downloading,
    Queued,
    Uploading,
    Paused,
    WaitingSelection,
    Error,
    Unknown,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CloudFile {
    pub id: String,
    pub name: String,
    pub short_name: String,
    pub size: u64,
    pub direct_link: Option<String>,
    #[serde(default)]
    pub md5: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CloudItem {
    pub id: String,
    pub provider: DebridProviderKind,
    pub account_id: String,
    pub kind: CloudItemKind,
    pub name: String,
    pub hash: Option<String>,
    pub size: u64,
    pub progress: f64,
    pub status: CloudItemStatus,
    pub raw_status: String,
    pub download_speed: u64,
    pub upload_speed: u64,
    pub seeds: u32,
    pub peers: u32,
    pub cached: bool,
    pub download_ready: bool,
    pub created_at: Option<String>,
    pub files: Vec<CloudFile>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AddTorrentOptions {
    pub seed_preference: u8,
    pub add_only_if_cached: bool,
    pub as_queued: bool,
    pub custom_name: Option<String>,
}

impl Default for AddTorrentOptions {
    fn default() -> Self {
        Self {
            seed_preference: 1,
            add_only_if_cached: false,
            as_queued: false,
            custom_name: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AddTorrentResult {
    pub item_id: String,
    pub name: Option<String>,
    pub hash: Option<String>,
    pub cached: bool,
    pub message: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TorrentAction {
    Pause,
    Resume,
    Delete,
    Reannounce,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SearchCategory {
    All,
    Movies,
    Tv,
    Anime,
    Games,
    Software,
    Music,
    Books,
}

impl Default for SearchCategory {
    fn default() -> Self {
        Self::All
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SearchResult {
    pub id: String,
    pub title: String,
    pub info_hash: String,
    pub magnet: String,
    pub torrent_url: Option<String>,
    pub size: u64,
    pub seeders: u32,
    pub leechers: u32,
    pub source: String,
    pub source_id: String,
    #[serde(default)]
    pub source_ids: Vec<String>,
    pub category: String,
    #[serde(default)]
    pub languages: Vec<String>,
    #[serde(default)]
    pub media_tags: Vec<String>,
    pub published_at: Option<String>,
    pub details_url: Option<String>,
    pub cached: Option<bool>,
    pub cached_provider: Option<DebridProviderKind>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SearchProviderStatus {
    pub id: String,
    pub name: String,
    pub count: usize,
    pub elapsed_ms: u64,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SearchResponse {
    pub query: String,
    pub results: Vec<SearchResult>,
    pub provider_statuses: Vec<SearchProviderStatus>,
    pub cache_checked: bool,
    pub cache_provider: Option<DebridProviderKind>,
    pub elapsed_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SearchEngineDescriptor {
    pub id: String,
    pub name: String,
    pub description: String,
    pub categories: Vec<String>,
    pub built_in: bool,
    pub enabled: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CustomIndexer {
    pub id: String,
    pub name: String,
    pub url: String,
    pub api_key: String,
    pub enabled: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DownloadStatus {
    Queued,
    Starting,
    Downloading,
    Paused,
    Completed,
    Failed,
    Cancelled,
}

impl DownloadStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Queued => "queued",
            Self::Starting => "starting",
            Self::Downloading => "downloading",
            Self::Paused => "paused",
            Self::Completed => "completed",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
        }
    }

    pub fn from_db_str(s: &str) -> Self {
        match s {
            "queued" => Self::Queued,
            "starting" => Self::Starting,
            "downloading" => Self::Downloading,
            "paused" => Self::Paused,
            "completed" => Self::Completed,
            "failed" => Self::Failed,
            "cancelled" => Self::Cancelled,
            _ => Self::Paused,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SegmentProgress {
    pub index: usize,
    pub start: u64,
    pub end: u64,
    pub downloaded: u64,
    pub done: bool,
}

impl SegmentProgress {
    pub fn total_bytes(&self) -> u64 {
        if self.end >= self.start {
            self.end - self.start + 1
        } else {
            0
        }
    }

    pub fn current_offset(&self) -> u64 {
        self.start.saturating_add(self.downloaded)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CloudDownloadSource {
    pub account_id: String,
    pub item_id: String,
    pub file_id: Option<String>,
    pub kind: CloudItemKind,
    pub zip: bool,
    #[serde(default)]
    pub selected_file_ids: Option<Vec<String>>,
    #[serde(default)]
    pub expected_md5: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum DownloadPriority {
    High,
    #[default]
    Normal,
    Low,
}

impl DownloadPriority {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::High => "high",
            Self::Normal => "normal",
            Self::Low => "low",
        }
    }

    pub fn from_db_str(s: &str) -> Self {
        match s {
            "high" => Self::High,
            "low" => Self::Low,
            _ => Self::Normal,
        }
    }

    /// Lower rank = scheduled earlier.
    pub fn rank(&self) -> u8 {
        match self {
            Self::High => 0,
            Self::Normal => 1,
            Self::Low => 2,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DownloadTask {
    pub id: String,
    pub name: String,
    pub url: String,
    pub save_dir: String,
    pub file_path: String,
    pub total_bytes: u64,
    pub downloaded_bytes: u64,
    pub speed_bytes_per_sec: u64,
    pub eta_seconds: Option<u64>,
    pub status: DownloadStatus,
    #[serde(default)]
    pub priority: DownloadPriority,
    #[serde(default)]
    pub queue_order: i64,
    pub error: Option<String>,
    pub connections: usize,
    pub supports_range: bool,
    pub segments: Vec<SegmentProgress>,
    pub source_provider: Option<DebridProviderKind>,
    #[serde(default)]
    pub cloud_source: Option<CloudDownloadSource>,
    #[serde(default)]
    pub subtitle_summary: Option<String>,
    #[serde(default)]
    pub waiting_for_network: bool,
    #[serde(default)]
    pub auto_subtitles_override: Option<bool>,
    #[serde(default)]
    pub extract_summary: Option<String>,
    #[serde(default)]
    pub remote_host: Option<String>,
    #[serde(default)]
    pub is_sparse: bool,
    /// Optional provider-supplied expected MD5 hex digest (e.g. TorBox per-file `md5`).
    #[serde(default)]
    pub expected_md5: Option<String>,
    /// File integrity verification state: `"verifying"`, `"verified"`, `"mismatch"`, `"computed"`, `"error"`.
    #[serde(default)]
    pub integrity_status: Option<String>,
    /// Computed hex digest from the latest integrity verification run.
    #[serde(default)]
    pub integrity_digest: Option<String>,
    /// Human-readable error or mismatch details from integrity verification.
    #[serde(default)]
    pub integrity_error: Option<String>,
    /// Optional per-download HTTP headers captured from browser integration
    /// (`Cookie`, `Referer`, `User-Agent`, `Authorization`). Stored in SQLite for
    /// authenticated resume, but skipped during UI/diagnostic serialization.
    #[serde(default, skip_serializing)]
    pub request_headers: Option<std::collections::HashMap<String, String>>,
    pub created_at: String,
    pub completed_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DownloadEvent {
    pub timestamp: String,
    pub level: String,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IndexerHealthStatus {
    pub id: String,
    pub name: String,
    pub built_in: bool,
    pub online: bool,
    pub latency_ms: u64,
    pub result_count: usize,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SearchPluginInfo {
    pub id: String,
    pub name: String,
    pub version: String,
    pub url: String,
    #[serde(default)]
    pub source_url: Option<String>,
    pub enabled: bool,
    #[serde(default)]
    pub categories: Vec<String>,
    pub file_path: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PythonRuntimeStatus {
    pub available: bool,
    pub command: Option<String>,
    pub version: Option<String>,
    pub supported_platform: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct QbitImportCandidate {
    pub id: String,
    pub name: String,
    pub version: String,
    pub url: String,
    pub file_path: String,
    pub already_installed: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PluginUpdateReport {
    pub checked: usize,
    pub installed: Vec<String>,
    pub updated: Vec<String>,
    pub up_to_date: usize,
    pub skipped: Vec<String>,
    pub errors: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LocalTorznabCandidate {
    pub kind: String,
    pub url: String,
    pub suggested_torznab_url: String,
    pub reachable: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HatchZipStatus {
    pub available: bool,
    pub path: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiskSpaceInfo {
    pub free_bytes: u64,
    pub total_bytes: u64,
    pub file_system: Option<String>,
    pub warning: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChecksumResult {
    pub algorithm: String,
    pub digest: String,
    pub expected_match: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SettingsBackupBundle {
    pub format_version: u32,
    pub app_version: String,
    pub exported_at: String,
    pub source_os: String,
    pub includes_api_keys: bool,
    pub settings: AppSettings,
    #[serde(default)]
    pub custom_indexers: Vec<CustomIndexer>,
    #[serde(default)]
    pub accounts: Vec<DebridAccount>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SettingsImportSummary {
    pub imported_settings: bool,
    pub imported_indexers: usize,
    pub imported_accounts: usize,
    pub skipped_cross_os_paths: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RemoteZipEntry {
    pub name: String,
    pub short_name: String,
    pub compressed_size: u64,
    pub uncompressed_size: u64,
    pub compression_method: u16,
    pub local_header_offset: u64,
    pub crc32: u32,
    pub is_encrypted: bool,
    pub supported: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RemoteZipListing {
    pub url: String,
    pub archive_size: u64,
    pub total_uncompressed: u64,
    pub entries: Vec<RemoteZipEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WatchItem {
    pub id: String,
    pub query: String,
    pub category: SearchCategory,
    /// Optional token filter such as "1080p", "2160p", "720p", "remux", or "" for any.
    #[serde(default)]
    pub quality_filter: String,
    #[serde(default)]
    pub min_seeders: u32,
    #[serde(default)]
    pub auto_add_cached: bool,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub last_checked_at: Option<String>,
    #[serde(default)]
    pub seen_hashes: Vec<String>,
    #[serde(default)]
    pub last_match_title: Option<String>,
    #[serde(default)]
    pub last_new_count: usize,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WatchCheckMatch {
    pub watch_id: String,
    pub watch_query: String,
    pub result: SearchResult,
    pub auto_added: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WatchCheckSummary {
    pub checked_count: usize,
    pub new_matches: Vec<WatchCheckMatch>,
    pub auto_added_count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SubtitleFileResult {
    pub language: String,
    pub source: String,
    pub release_name: String,
    pub saved_path: String,
    pub file_name: String,
    pub hash_matched: bool,
    pub synced: bool,
    pub sync_offset_ms: i64,
    pub sync_scale: f64,
    pub sync_note: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExistingSubtitleInfo {
    pub file_name: String,
    pub file_path: String,
    pub size_bytes: u64,
    pub cue_count: usize,
    #[serde(default)]
    pub has_backup: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SubtitleFetchReport {
    pub video_path: String,
    pub parsed_title: String,
    pub imdb_id: Option<String>,
    pub reference_source: Option<String>,
    pub downloaded: Vec<SubtitleFileResult>,
    pub errors: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DownloadsSnapshot {
    pub tasks: Vec<DownloadTask>,
    pub total_speed_bytes_per_sec: u64,
    pub active_count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DownloadCompletedEvent {
    pub id: String,
    pub name: String,
    pub file_path: String,
    pub total_bytes: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdateCheckResult {
    pub current_version: String,
    pub latest_version: Option<String>,
    pub update_available: bool,
    pub release_url: Option<String>,
    pub download_url: Option<String>,
    pub notes: Option<String>,
    pub status_message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppSettings {
    pub download_dir: String,
    pub connections_per_download: usize,
    pub max_concurrent_downloads: usize,
    pub speed_limit_kbps: u64,
    pub auto_check_cache: bool,
    pub auto_download_cached: bool,
    pub enabled_search_engines: Vec<String>,
    pub torbox_seed_preference: u8,
    pub media_player_path: String,
    #[serde(default = "default_theme")]
    pub theme: String,
    #[serde(default = "default_language")]
    pub language: String,
    #[serde(default = "default_speed_unit")]
    pub speed_unit: String,
    #[serde(default = "default_true")]
    pub auto_fetch_subtitles: bool,
    #[serde(default = "default_subtitle_languages")]
    pub subtitle_languages: Vec<String>,
    #[serde(default = "default_subtitles_per_language")]
    pub subtitles_per_language: usize,
    #[serde(default = "default_true")]
    pub auto_sync_subtitles: bool,
    #[serde(default)]
    pub subdl_api_key: String,
    #[serde(default)]
    pub wyzie_api_key: String,
    #[serde(default = "default_true")]
    pub ask_save_location: bool,
    #[serde(default)]
    pub recent_download_dirs: Vec<String>,
    #[serde(default = "default_true")]
    pub create_pack_subfolder: bool,
    #[serde(default = "default_true")]
    pub minimize_to_tray: bool,
    #[serde(default = "default_true")]
    pub notify_on_complete: bool,
    #[serde(default)]
    pub play_completion_sound: bool,
    #[serde(default = "default_true")]
    pub watch_clipboard: bool,
    #[serde(default)]
    pub recent_searches: Vec<String>,
    #[serde(default)]
    pub update_feed_url: String,
    #[serde(default = "default_true")]
    pub diagnostics_enabled: bool,
    /// Fresh installs default to `true` (set in `AppSettings::default()`), while existing saved
    /// settings JSON omits this key and deserializes to `false` so existing users aren't disrupted.
    #[serde(default)]
    pub ask_subtitles_on_video: bool,
    #[serde(default = "default_true")]
    pub auto_resume_on_reconnect: bool,
    /// Automatically verify completed downloads against provider-supplied checksums (e.g. TorBox MD5).
    #[serde(default = "default_true")]
    pub auto_verify_integrity: bool,
    /// Strictly OFF by default. When enabled, extracts completed archives via HatchZip in place.
    #[serde(default)]
    pub auto_extract_archives: bool,
    #[serde(default = "default_true")]
    pub extract_use_hatchzip: bool,
    #[serde(default)]
    pub hatchzip_path: String,
    /// Optional auto-sorting into `Movies/Title (Year)/` or `TV/Show/Season XX/` (OFF by default).
    #[serde(default)]
    pub organize_media_folders: bool,
    /// Optional media server rescan on video finish: "", "plex", "jellyfin", or "emby".
    #[serde(default)]
    pub media_server_kind: String,
    #[serde(default)]
    pub media_server_url: String,
    #[serde(default)]
    pub media_server_token: String,
    #[serde(default = "default_true")]
    pub watch_list_enabled: bool,
    #[serde(default = "default_watch_interval")]
    pub watch_list_interval_mins: u64,
    #[serde(default = "default_browser_integration_enabled")]
    pub browser_integration_enabled: bool,
    #[serde(default = "default_browser_bridge_port")]
    pub browser_bridge_port: u16,
    #[serde(default)]
    pub browser_bridge_token: String,
    #[serde(default)]
    pub browser_bring_to_front: bool,
    #[serde(default)]
    pub schema_version: u32,
}

fn default_theme() -> String {
    "dark".to_string()
}

fn default_language() -> String {
    "en".to_string()
}

fn default_speed_unit() -> String {
    "mbps".to_string()
}

fn default_true() -> bool {
    true
}

fn default_subtitle_languages() -> Vec<String> {
    vec!["ar".to_string(), "en".to_string()]
}

fn default_subtitles_per_language() -> usize {
    3
}

fn default_watch_interval() -> u64 {
    30
}

fn default_browser_integration_enabled() -> bool {
    !cfg!(any(target_os = "android", target_os = "ios"))
}

pub const DEFAULT_BROWSER_BRIDGE_PORT: u16 = 45821;

fn default_browser_bridge_port() -> u16 {
    DEFAULT_BROWSER_BRIDGE_PORT
}

pub fn generate_bridge_token() -> String {
    format!(
        "{}{}",
        uuid::Uuid::new_v4().simple(),
        uuid::Uuid::new_v4().simple()
    )
}

pub const CURRENT_SETTINGS_SCHEMA: u32 = 2;

pub fn default_built_in_engine_ids() -> Vec<String> {
    vec!["linuxtracker".to_string()]
}

impl Default for AppSettings {
    fn default() -> Self {
        #[cfg(target_os = "android")]
        let default_download_dir = "/storage/emulated/0/Download/DebridRelay".to_string();

        #[cfg(not(target_os = "android"))]
        let default_download_dir = dirs::download_dir()
            .unwrap_or_else(|| std::env::current_dir().unwrap_or_default())
            .join("DebridRelay")
            .to_string_lossy()
            .to_string();

        Self {
            download_dir: default_download_dir.clone(),
            connections_per_download: if cfg!(target_os = "android") { 4 } else { 8 },
            max_concurrent_downloads: if cfg!(target_os = "android") { 2 } else { 3 },
            speed_limit_kbps: 0,
            auto_check_cache: true,
            auto_download_cached: true,
            enabled_search_engines: default_built_in_engine_ids(),
            torbox_seed_preference: 1,
            media_player_path: String::new(),
            theme: default_theme(),
            language: default_language(),
            speed_unit: default_speed_unit(),
            auto_fetch_subtitles: true,
            subtitle_languages: default_subtitle_languages(),
            subtitles_per_language: default_subtitles_per_language(),
            auto_sync_subtitles: true,
            subdl_api_key: String::new(),
            wyzie_api_key: String::new(),
            ask_save_location: !cfg!(target_os = "android"),
            recent_download_dirs: vec![default_download_dir],
            create_pack_subfolder: true,
            minimize_to_tray: !cfg!(target_os = "android"),
            notify_on_complete: true,
            play_completion_sound: false,
            watch_clipboard: true,
            recent_searches: Vec::new(),
            update_feed_url: String::new(),
            diagnostics_enabled: true,
            ask_subtitles_on_video: true,
            auto_resume_on_reconnect: true,
            auto_verify_integrity: true,
            auto_extract_archives: false,
            extract_use_hatchzip: !cfg!(target_os = "android"),
            hatchzip_path: String::new(),
            organize_media_folders: false,
            media_server_kind: String::new(),
            media_server_url: String::new(),
            media_server_token: String::new(),
            watch_list_enabled: true,
            watch_list_interval_mins: 30,
            browser_integration_enabled: default_browser_integration_enabled(),
            browser_bridge_port: DEFAULT_BROWSER_BRIDGE_PORT,
            browser_bridge_token: String::new(),
            browser_bring_to_front: false,
            schema_version: CURRENT_SETTINGS_SCHEMA,
        }
    }
}

pub fn build_magnet_uri(info_hash: &str, name: &str) -> String {
    let hash = info_hash.trim().to_lowercase();
    let dn = urlencoding::encode(name);
    let trackers = [
        "udp://tracker.opentrackr.org:1337/announce",
        "udp://open.stealth.si:80/announce",
        "udp://tracker.torrent.eu.org:451/announce",
        "udp://exodus.desync.com:6969/announce",
        "udp://tracker.openbittorrent.com:6969/announce",
    ];
    let mut uri = format!("magnet:?xt=urn:btih:{hash}&dn={dn}");
    for tr in trackers {
        uri.push_str("&tr=");
        uri.push_str(&urlencoding::encode(tr));
    }
    uri
}

pub fn extract_info_hash(magnet_or_hash: &str) -> Option<String> {
    let s = magnet_or_hash.trim();
    if s.len() == 40 && s.chars().all(|c| c.is_ascii_hexdigit()) {
        return Some(s.to_lowercase());
    }
    let lower = s.to_lowercase();
    if let Some(pos) = lower.find("btih:") {
        let rest = &s[pos + 5..];
        let token = rest.split('&').next().unwrap_or(rest).trim();
        if token.len() == 40 && token.chars().all(|c| c.is_ascii_hexdigit()) {
            return Some(token.to_lowercase());
        }
    }
    None
}
