export type DebridProviderKind = "tor_box" | "real_debrid" | "all_debrid" | "premiumize";

export interface AccountView {
  id: string;
  provider: DebridProviderKind;
  provider_name: string;
  label: string;
  masked_api_key: string;
  is_active: boolean;
  supports_cache_check: boolean;
  created_at: string;
}

export interface UserAccountInfo {
  provider: DebridProviderKind;
  username: string | null;
  email: string | null;
  plan_name: string;
  is_premium: boolean;
  expires_at: string | null;
  total_downloaded_bytes: number | null;
}

export interface AccountWithInfo {
  account: AccountView;
  user_info: UserAccountInfo;
}

export type CloudItemKind = "torrent" | "web_download" | "usenet";

export type CloudItemStatus =
  | "cached"
  | "ready"
  | "downloading"
  | "queued"
  | "uploading"
  | "paused"
  | "waiting_selection"
  | "error"
  | "unknown";

export interface CloudFile {
  id: string;
  name: string;
  short_name: string;
  size: number;
  direct_link: string | null;
  md5?: string | null;
}

export interface CloudItem {
  id: string;
  provider: DebridProviderKind;
  account_id: string;
  kind: CloudItemKind;
  name: string;
  hash: string | null;
  size: number;
  progress: number;
  status: CloudItemStatus;
  raw_status: string;
  download_speed: number;
  upload_speed: number;
  seeds: number;
  peers: number;
  cached: boolean;
  download_ready: boolean;
  created_at: string | null;
  files: CloudFile[];
}

export interface AddTorrentResult {
  item_id: string;
  name: string | null;
  hash: string | null;
  cached: boolean;
  message: string;
}

export type TorrentAction = "pause" | "resume" | "delete" | "reannounce";

export type SearchCategory =
  | "all"
  | "movies"
  | "tv"
  | "anime"
  | "games"
  | "software"
  | "music"
  | "books";

export interface SearchResult {
  id: string;
  title: string;
  info_hash: string;
  magnet: string;
  torrent_url: string | null;
  size: number;
  seeders: number;
  leechers: number;
  source: string;
  source_id: string;
  source_ids?: string[];
  category: string;
  languages: string[];
  media_tags?: string[];
  published_at: string | null;
  details_url: string | null;
  cached: boolean | null;
  cached_provider: DebridProviderKind | null;
}

export interface SearchProviderStatus {
  id: string;
  name: string;
  count: number;
  elapsed_ms: number;
  error: string | null;
}

export interface SearchResponse {
  query: string;
  results: SearchResult[];
  provider_statuses: SearchProviderStatus[];
  cache_checked: boolean;
  cache_provider: DebridProviderKind | null;
  elapsed_ms: number;
}

export interface SearchEngineDescriptor {
  id: string;
  name: string;
  description: string;
  categories: string[];
  built_in: boolean;
  enabled: boolean;
}

export interface CustomIndexer {
  id: string;
  name: string;
  url: string;
  api_key: string;
  enabled: boolean;
}

export type DownloadStatus =
  | "queued"
  | "starting"
  | "downloading"
  | "paused"
  | "completed"
  | "failed"
  | "cancelled";

export type DownloadPriority = "high" | "normal" | "low";

export interface SegmentProgress {
  index: number;
  start: number;
  end: number;
  downloaded: number;
  done: boolean;
}

export interface CloudDownloadSource {
  account_id: string;
  item_id: string;
  file_id?: string | null;
  kind: CloudItemKind;
  zip: boolean;
  selected_file_ids?: string[] | null;
  expected_md5?: string | null;
}

export interface DownloadTask {
  id: string;
  name: string;
  url: string;
  save_dir: string;
  file_path: string;
  total_bytes: number;
  downloaded_bytes: number;
  speed_bytes_per_sec: number;
  eta_seconds: number | null;
  status: DownloadStatus;
  priority?: DownloadPriority;
  queue_order?: number;
  error: string | null;
  connections: number;
  supports_range: boolean;
  segments: SegmentProgress[];
  source_provider: DebridProviderKind | null;
  cloud_source?: CloudDownloadSource | null;
  subtitle_summary: string | null;
  waiting_for_network?: boolean;
  auto_subtitles_override?: boolean | null;
  extract_summary?: string | null;
  remote_host?: string | null;
  is_sparse?: boolean;
  expected_md5?: string | null;
  integrity_status?: "verifying" | "verified" | "mismatch" | "computed" | "error" | string | null;
  integrity_digest?: string | null;
  integrity_error?: string | null;
  created_at: string;
  completed_at: string | null;
}

export interface DownloadEvent {
  timestamp: string;
  level: string;
  message: string;
}

export interface IndexerHealthStatus {
  id: string;
  name: string;
  built_in: boolean;
  online: boolean;
  latency_ms: number;
  result_count: number;
  error: string | null;
}

export interface HatchZipStatus {
  available: boolean;
  path: string | null;
}

export interface DiskSpaceInfo {
  free_bytes: number;
  total_bytes: number;
  file_system: string | null;
  warning: string | null;
}

export interface ChecksumResult {
  algorithm: string;
  digest: string;
  expected_match: boolean | null;
}

export interface SettingsImportSummary {
  imported_settings: boolean;
  imported_indexers: number;
  imported_accounts: number;
  skipped_cross_os_paths: boolean;
}

export interface ProtocolAssociationStatus {
  supported: boolean;
  magnet_registered: boolean;
  torrent_registered: boolean;
}

export interface ExternalIntake {
  kind: "magnet" | "torrent";
  value: string;
  file_name: string | null;
  data_base64: string | null;
}

export interface UpdateProgressEvent {
  downloaded: number;
  total: number;
  stage: "downloading" | "installing" | string;
}

export interface SaveChoice {
  dir: string;
  fetchSubtitles?: boolean;
}

export interface RemoteZipEntry {
  name: string;
  short_name: string;
  compressed_size: number;
  uncompressed_size: number;
  compression_method: number;
  local_header_offset: number;
  crc32: number;
  is_encrypted: boolean;
  supported: boolean;
}

export interface RemoteZipListing {
  url: string;
  archive_size: number;
  total_uncompressed: number;
  entries: RemoteZipEntry[];
}

export interface RemoteZipProgressEvent {
  name: string;
  downloaded: number;
  total: number;
}

export interface WatchItem {
  id: string;
  query: string;
  category: SearchCategory;
  quality_filter: string;
  min_seeders: number;
  auto_add_cached: boolean;
  enabled: boolean;
  last_checked_at: string | null;
  seen_hashes: string[];
  last_match_title: string | null;
  last_new_count: number;
  created_at: string;
}

export interface WatchCheckMatch {
  watch_id: string;
  watch_query: string;
  result: SearchResult;
  auto_added: boolean;
}

export interface WatchCheckSummary {
  checked_count: number;
  new_matches: WatchCheckMatch[];
  auto_added_count: number;
}

export interface SubtitleFileResult {
  language: string;
  source: string;
  release_name: string;
  saved_path: string;
  file_name: string;
  hash_matched: boolean;
  synced: boolean;
  sync_offset_ms: number;
  sync_scale: number;
  sync_note: string;
}

export interface ExistingSubtitleInfo {
  file_name: string;
  file_path: string;
  size_bytes: number;
  cue_count: number;
  has_backup?: boolean;
}

export interface SubtitleFetchReport {
  video_path: string;
  parsed_title: string;
  imdb_id: string | null;
  reference_source: string | null;
  downloaded: SubtitleFileResult[];
  errors: string[];
}

export interface DownloadsSnapshot {
  tasks: DownloadTask[];
  total_speed_bytes_per_sec: number;
  active_count: number;
}

export interface DownloadCompletedEvent {
  id: string;
  name: string;
  file_path: string;
  total_bytes: number;
}

export interface UpdateCheckResult {
  current_version: string;
  latest_version: string | null;
  update_available: boolean;
  release_url: string | null;
  download_url: string | null;
  notes: string | null;
  status_message: string;
}

export type PowerAction = "none" | "sleep" | "shutdown";

export interface ClipboardMatch {
  kind: "magnet" | "hoster" | "direct";
  url: string;
  label: string;
}

export interface QuickActionOutcome {
  added: AddTorrentResult;
  item: CloudItem | null;
  started_downloads: DownloadTask[];
  needs_file_selection: boolean;
}

export type SpeedUnit = "mbps" | "mbs";

export type AppLanguage = "en" | "ar" | "es" | "ru" | "fr" | "de" | "pt" | "tr";

export type AppTheme =
  | "dark"
  | "oled"
  | "catppuccin"
  | "dracula"
  | "everforest"
  | "gruvbox"
  | "monokai"
  | "nord"
  | "onedark"
  | "tokyonight"
  | "solarized"
  | "vesper"
  | "custom";

export interface CustomThemeColors {
  bg: string;
  surface: string;
  fg: string;
  accent: string;
}

export interface AppSettings {
  download_dir: string;
  connections_per_download: number;
  max_concurrent_downloads: number;
  speed_limit_kbps: number;
  auto_check_cache: boolean;
  auto_download_cached: boolean;
  enabled_search_engines: string[];
  torbox_seed_preference: number;
  media_player_path: string;
  theme: AppTheme;
  language?: AppLanguage;
  speed_unit: SpeedUnit;
  auto_fetch_subtitles: boolean;
  subtitle_languages: string[];
  subtitles_per_language: number;
  auto_sync_subtitles: boolean;
  subdl_api_key: string;
  wyzie_api_key: string;
  ask_save_location: boolean;
  recent_download_dirs: string[];
  create_pack_subfolder: boolean;
  minimize_to_tray: boolean;
  notify_on_complete: boolean;
  play_completion_sound: boolean;
  watch_clipboard: boolean;
  recent_searches: string[];
  update_feed_url: string;
  diagnostics_enabled?: boolean;
  ask_subtitles_on_video?: boolean;
  auto_resume_on_reconnect?: boolean;
  auto_verify_integrity?: boolean;
  auto_extract_archives?: boolean;
  extract_use_hatchzip?: boolean;
  hatchzip_path?: string;
  organize_media_folders?: boolean;
  media_server_kind?: string;
  media_server_url?: string;
  media_server_token?: string;
  watch_list_enabled?: boolean;
  watch_list_interval_mins?: number;
  browser_integration_enabled?: boolean;
  browser_bridge_port?: number;
  browser_bridge_token?: string;
  browser_bring_to_front?: boolean;
  schema_version?: number;
}

export interface BrowserBridgeStatus {
  running: boolean;
  enabled: boolean;
  port: number;
  token: string;
  extension_dir: string;
  firefox_extension_dir: string;
  error: string | null;
}

export interface BrowserCapturedEvent {
  id: string;
  name: string;
  host: string | null;
}

export interface BrowserPairRequestEvent {
  request_id: string;
  browser: string;
  origin: string;
}

export type NavTab = "home" | "search" | "cloud" | "downloads" | "watchlist" | "settings";

export interface ToastItem {
  id: string;
  type: "success" | "error" | "info";
  title: string;
  detail?: string;
}

export interface PlatformInfo {
  os: string;
  is_mobile: boolean;
  default_download_dir: string;
  storage_permission_granted: boolean;
  notification_permission_granted: boolean;
}

export interface SearchPluginInfo {
  id: string;
  name: string;
  version: string;
  url: string;
  source_url: string | null;
  enabled: boolean;
  categories: string[];
  file_path: string;
}

export interface PythonRuntimeStatus {
  available: boolean;
  command: string | null;
  version: string | null;
  supported_platform: boolean;
}

export interface QbitImportCandidate {
  id: string;
  name: string;
  version: string;
  url: string;
  file_path: string;
  already_installed: boolean;
}

export interface PluginUpdateReport {
  checked: number;
  installed: string[];
  updated: string[];
  up_to_date: number;
  skipped: string[];
  errors: string[];
}

export interface LocalTorznabCandidate {
  kind: string;
  url: string;
  suggested_torznab_url: string;
  reachable: boolean;
}
