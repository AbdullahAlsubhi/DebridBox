pub mod debrid;
pub mod diagnostics;
pub mod downloader;
pub mod error;
pub mod extract;
pub mod keystore;
pub mod models;
pub mod remote_zip;
pub mod search;
pub mod storage;
pub mod subtitles;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use reqwest::Client;
use serde::{Deserialize, Serialize};
use tokio::sync::{broadcast, RwLock};
use uuid::Uuid;

use crate::debrid::{create_provider, DebridProvider};
use crate::downloader::{CloudItemFetcher, DownloadManager, LinkRefresher};
use crate::error::{DebridError, Result};
use crate::models::{
    AccountView, AddTorrentOptions, AddTorrentResult, AppSettings, ChecksumResult,
    CloudDownloadSource, CloudFile, CloudItem, CloudItemKind, CustomIndexer, DebridAccount,
    DebridProviderKind, DiskSpaceInfo, DownloadCompletedEvent, DownloadEvent, DownloadPriority,
    DownloadTask, DownloadsSnapshot, ExistingSubtitleInfo, HatchZipStatus, IndexerHealthStatus,
    LocalTorznabCandidate, PluginUpdateReport, PythonRuntimeStatus, QbitImportCandidate,
    RemoteZipEntry, RemoteZipListing, SearchCategory, SearchEngineDescriptor, SearchPluginInfo,
    SearchResponse, SettingsBackupBundle, SettingsImportSummary, SubtitleFetchReport,
    TorrentAction, UpdateCheckResult, UserAccountInfo, WatchCheckMatch, WatchCheckSummary,
    WatchItem,
};
use crate::storage::Storage;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct QuickActionOutcome {
    pub added: AddTorrentResult,
    pub item: Option<CloudItem>,
    pub started_downloads: Vec<DownloadTask>,
    pub needs_file_selection: bool,
}

type CloudItemCacheKey = (String, String, CloudItemKind);

#[derive(Clone)]
pub struct AppEngine {
    storage: Arc<Storage>,
    client: Client,
    downloads: DownloadManager,
    app_data_dir: PathBuf,
    cloud_item_cache: Arc<RwLock<HashMap<CloudItemCacheKey, (Instant, CloudItem)>>>,
}

impl AppEngine {
    pub fn initialize(db_path: &Path) -> Result<Self> {
        Self::initialize_with_options(db_path, None, None)
    }

    pub fn initialize_with_options(
        db_path: &Path,
        state_dir: Option<std::path::PathBuf>,
        default_download_dir_override: Option<String>,
    ) -> Result<Self> {
        let app_data_dir = db_path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .map(Path::to_path_buf)
            .unwrap_or_else(|| std::env::temp_dir().join("debridrelay"));

        #[cfg(target_os = "android")]
        if let Some(parent) = db_path.parent() {
            crate::subtitles::set_backup_base_dir(parent.join("sub_backups"));
        }

        let storage = Arc::new(Storage::open(db_path)?);
        let mut settings = storage.get_settings()?;
        diagnostics::init(app_data_dir.clone(), settings.diagnostics_enabled);

        if let Some(ref override_dir) = default_download_dir_override {
            let trimmed = override_dir.trim();
            if !trimmed.is_empty()
                && (settings.download_dir.trim().is_empty()
                    || settings.download_dir == "/DebridRelay"
                    || settings.download_dir == "DebridRelay")
            {
                settings.download_dir = trimmed.to_string();
                if !settings
                    .recent_download_dirs
                    .iter()
                    .any(|d| d.eq_ignore_ascii_case(trimmed))
                {
                    settings.recent_download_dirs.insert(0, trimmed.to_string());
                    settings.recent_download_dirs.truncate(8);
                }
                let _ = storage.save_settings(&settings);
            }
        }

        let max_idle = if cfg!(target_os = "android") { 8 } else { 32 };
        let client = Client::builder()
            .user_agent(format!(
                "DebridRelay/{} (+https://github.com/AbdullahAlsubhi/DebridRelay)",
                env!("CARGO_PKG_VERSION")
            ))
            .connect_timeout(Duration::from_secs(12))
            .pool_max_idle_per_host(max_idle)
            .build()?;

        let refresher_storage = storage.clone();
        let refresher_client = client.clone();
        let link_refresher: LinkRefresher = Arc::new(move |src: CloudDownloadSource| {
            let st = refresher_storage.clone();
            let cl = refresher_client.clone();
            Box::pin(async move {
                let acc = st
                    .get_account(&src.account_id)?
                    .or(st.get_active_account()?)
                    .ok_or_else(|| DebridError::NotFound("No Debrid account for link refresh".into()))?;
                let provider = create_provider(cl, &acc);
                provider
                    .get_download_link(&src.item_id, src.file_id.as_deref(), src.kind, src.zip)
                    .await
            })
        });

        let cloud_item_cache: Arc<RwLock<HashMap<CloudItemCacheKey, (Instant, CloudItem)>>> =
            Arc::new(RwLock::new(HashMap::new()));

        let fetcher_storage = storage.clone();
        let fetcher_client = client.clone();
        let fetcher_cache = cloud_item_cache.clone();
        let cloud_item_fetcher: CloudItemFetcher = Arc::new(
            move |account_id: String, item_id: String, kind: CloudItemKind| {
                let st = fetcher_storage.clone();
                let cl = fetcher_client.clone();
                let cache_arc = fetcher_cache.clone();
                Box::pin(async move {
                    let acc = st
                        .get_account(&account_id)?
                        .or(st.get_active_account()?)
                        .ok_or_else(|| {
                            DebridError::NotFound("No Debrid account for cloud item fetch".into())
                        })?;
                    let key = (acc.id.clone(), item_id.clone(), kind);
                    {
                        let cache = cache_arc.read().await;
                        if let Some((ts, cached)) = cache.get(&key) {
                            if ts.elapsed() < Duration::from_secs(60) && !cached.files.is_empty() {
                                return Ok(cached.clone());
                            }
                        }
                    }
                    let provider = create_provider(cl, &acc);
                    let fetched = provider.get_item_details(&acc.id, &item_id, kind).await?;
                    if !fetched.files.is_empty() {
                        let now = Instant::now();
                        let mut cache = cache_arc.write().await;
                        cache.retain(|_, (ts, _)| now.duration_since(*ts) < Duration::from_secs(120));
                        cache.insert(key, (now, fetched.clone()));
                    }
                    Ok(fetched)
                })
            },
        );

        let downloads = DownloadManager::new_with_state_dir(
            storage.clone(),
            settings,
            client.clone(),
            Some(link_refresher),
            state_dir,
        )?;
        downloads.set_cloud_item_fetcher(cloud_item_fetcher);
        downloads.set_runs_dir(app_data_dir.join("hatchzip-runs"));

        Ok(Self {
            storage,
            client,
            downloads,
            app_data_dir,
            cloud_item_cache,
        })
    }

    pub fn http_client(&self) -> &Client {
        &self.client
    }

    pub fn app_data_dir(&self) -> &Path {
        &self.app_data_dir
    }

    pub fn subscribe_downloads(&self) -> broadcast::Receiver<DownloadsSnapshot> {
        self.downloads.subscribe()
    }

    pub fn subscribe_completions(&self) -> broadcast::Receiver<DownloadCompletedEvent> {
        self.downloads.subscribe_completions()
    }

    pub fn subscribe_saved_files(&self) -> broadcast::Receiver<String> {
        self.downloads.subscribe_saved_files()
    }

    pub fn notify_saved_file(&self, path: String) {
        self.downloads.notify_saved_file(path);
    }

    // ---- Settings ----

    pub fn get_settings(&self) -> Result<AppSettings> {
        self.storage.get_settings()
    }

    pub async fn update_settings(&self, mut settings: AppSettings) -> Result<AppSettings> {
        settings.connections_per_download = settings.connections_per_download.clamp(1, 32);
        settings.max_concurrent_downloads = settings.max_concurrent_downloads.clamp(1, 10);
        settings.torbox_seed_preference = settings.torbox_seed_preference.clamp(1, 3);
        settings.subtitles_per_language = settings.subtitles_per_language.clamp(1, 5);
        settings.watch_list_interval_mins = settings.watch_list_interval_mins.clamp(10, 720);
        if !settings.download_dir.trim().is_empty()
            && !settings
                .recent_download_dirs
                .iter()
                .any(|d| d.eq_ignore_ascii_case(&settings.download_dir))
        {
            settings
                .recent_download_dirs
                .insert(0, settings.download_dir.clone());
            settings.recent_download_dirs.truncate(8);
        }
        self.storage.save_settings(&settings)?;
        diagnostics::set_enabled(settings.diagnostics_enabled);
        self.downloads.update_settings(settings.clone()).await;
        Ok(settings)
    }

    pub async fn remember_save_dir(&self, dir: &str) -> Result<AppSettings> {
        let trimmed = dir.trim();
        let mut settings = self.storage.get_settings()?;
        if !trimmed.is_empty() {
            settings
                .recent_download_dirs
                .retain(|d| !d.eq_ignore_ascii_case(trimmed));
            settings.recent_download_dirs.insert(0, trimmed.to_string());
            settings.recent_download_dirs.truncate(8);
            self.storage.save_settings(&settings)?;
            self.downloads.update_settings(settings.clone()).await;
        }
        Ok(settings)
    }

    pub async fn remove_recent_save_dir(&self, dir: &str) -> Result<AppSettings> {
        let mut settings = self.storage.get_settings()?;
        settings
            .recent_download_dirs
            .retain(|d| !d.eq_ignore_ascii_case(dir.trim()));
        self.storage.save_settings(&settings)?;
        diagnostics::set_enabled(settings.diagnostics_enabled);
        self.downloads.update_settings(settings.clone()).await;
        Ok(settings)
    }

    pub async fn remember_search_query(&self, query: &str) -> Result<AppSettings> {
        let trimmed = query.trim();
        let mut settings = self.storage.get_settings()?;
        if !trimmed.is_empty() {
            settings
                .recent_searches
                .retain(|q| !q.eq_ignore_ascii_case(trimmed));
            settings.recent_searches.insert(0, trimmed.to_string());
            settings.recent_searches.truncate(12);
            self.storage.save_settings(&settings)?;
            self.downloads.update_settings(settings.clone()).await;
        }
        Ok(settings)
    }

    pub async fn remove_recent_search(&self, query: &str) -> Result<AppSettings> {
        let mut settings = self.storage.get_settings()?;
        settings
            .recent_searches
            .retain(|q| !q.eq_ignore_ascii_case(query.trim()));
        self.storage.save_settings(&settings)?;
        diagnostics::set_enabled(settings.diagnostics_enabled);
        self.downloads.update_settings(settings.clone()).await;
        Ok(settings)
    }

    pub async fn clear_recent_searches(&self) -> Result<AppSettings> {
        let mut settings = self.storage.get_settings()?;
        settings.recent_searches.clear();
        self.storage.save_settings(&settings)?;
        diagnostics::set_enabled(settings.diagnostics_enabled);
        self.downloads.update_settings(settings.clone()).await;
        Ok(settings)
    }

    /// Checks a GitHub Releases API URL or Tauri `latest.json` feed for a newer DebridRelay version.
    /// Defaults to the official `AbdullahAlsubhi/DebridRelay` GitHub Releases feed when none is configured.
    pub async fn check_for_updates(&self, feed_url_override: Option<String>) -> Result<UpdateCheckResult> {
        const DEFAULT_UPDATE_FEED_URL: &str =
            "https://api.github.com/repos/AbdullahAlsubhi/DebridRelay/releases/latest";

        let current = env!("CARGO_PKG_VERSION").to_string();
        let settings = self.storage.get_settings()?;
        let raw_url = feed_url_override
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(settings.update_feed_url);
        let trimmed = raw_url.trim();
        let url = if trimmed.is_empty() {
            DEFAULT_UPDATE_FEED_URL.to_string()
        } else {
            trimmed.to_string()
        };

        let resp = self
            .client
            .get(&url)
            .header("Accept", "application/vnd.github+json")
            .send()
            .await?;

        if !resp.status().is_success() {
            return Err(DebridError::Other(format!(
                "Update server returned HTTP {}",
                resp.status()
            )));
        }

        let json: serde_json::Value = resp.json().await?;
        // Support both GitHub Releases API (`tag_name`, `html_url`, `body`, `assets`) and Tauri `latest.json` (`version`, `notes`, `platforms`)
        let raw_ver = json
            .get("tag_name")
            .or_else(|| json.get("version"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .trim_start_matches(['v', 'V'])
            .to_string();

        if raw_ver.is_empty() {
            return Err(DebridError::Other(
                "Update feed did not contain a recognizable version field.".into(),
            ));
        }

        let update_available = is_newer_semver(&current, &raw_ver);
        let release_url = json
            .get("html_url")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string());
        let notes = json
            .get("body")
            .or_else(|| json.get("notes"))
            .and_then(|v| v.as_str())
            .map(|s| s.to_string());

        let mut download_url: Option<String> = None;
        if let Some(assets) = json.get("assets").and_then(|a| a.as_array()) {
            for a in assets {
                let name = a
                    .get("name")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_lowercase();
                if cfg!(windows) && (name.ends_with("-setup.exe") || name.ends_with(".msi")) {
                    download_url = a
                        .get("browser_download_url")
                        .and_then(|v| v.as_str())
                        .map(|s| s.to_string());
                    if name.ends_with("-setup.exe") {
                        break;
                    }
                } else if cfg!(target_os = "android") && name.ends_with(".apk") {
                    download_url = a
                        .get("browser_download_url")
                        .and_then(|v| v.as_str())
                        .map(|s| s.to_string());
                    break;
                } else if cfg!(target_os = "linux")
                    && (name.ends_with(".appimage") || name.ends_with(".deb"))
                {
                    download_url = a
                        .get("browser_download_url")
                        .and_then(|v| v.as_str())
                        .map(|s| s.to_string());
                    if name.ends_with(".appimage") {
                        break;
                    }
                }
            }
        }
        if download_url.is_none() {
            let platform_key = if cfg!(windows) {
                "windows-x86_64"
            } else if cfg!(target_os = "android") {
                "android-aarch64"
            } else {
                "linux-x86_64"
            };
            download_url = json
                .get("platforms")
                .and_then(|p| p.get(platform_key))
                .and_then(|p| p.get("url"))
                .and_then(|v| v.as_str())
                .map(|s| s.to_string());
        }

        let status_message = if update_available {
            format!("New version v{raw_ver} is available! (Current: v{current})")
        } else {
            format!("DebridRelay v{current} is up to date.")
        };

        Ok(UpdateCheckResult {
            current_version: current,
            latest_version: Some(raw_ver),
            update_available,
            release_url,
            download_url,
            notes,
            status_message,
        })
    }

    // ---- Accounts ----

    pub fn list_accounts(&self) -> Result<Vec<AccountView>> {
        Ok(self
            .storage
            .list_accounts()?
            .iter()
            .map(AccountView::from)
            .collect())
    }

    pub async fn add_account(
        &self,
        provider: DebridProviderKind,
        label: String,
        api_key: String,
        set_active: bool,
    ) -> Result<(AccountView, UserAccountInfo)> {
        let key = api_key.trim().to_string();
        if key.is_empty() {
            return Err(DebridError::InvalidInput("API key cannot be empty".into()));
        }

        let clean_label = if label.trim().is_empty() {
            format!("{} Account", provider.display_name())
        } else {
            label.trim().to_string()
        };

        let account = DebridAccount {
            id: Uuid::new_v4().to_string(),
            provider,
            label: clean_label,
            api_key: key,
            is_active: set_active || self.storage.list_accounts()?.is_empty(),
            created_at: Storage::now_iso(),
        };

        // Verify key live before saving
        let client_provider = create_provider(self.client.clone(), &account);
        let user_info = client_provider.get_user_info().await?;

        self.storage.upsert_account(&account)?;
        Ok((AccountView::from(&account), user_info))
    }

    pub async fn test_api_key(
        &self,
        provider: DebridProviderKind,
        api_key: String,
    ) -> Result<UserAccountInfo> {
        let dummy = DebridAccount {
            id: "test".into(),
            provider,
            label: "Test".into(),
            api_key: api_key.trim().to_string(),
            is_active: false,
            created_at: String::new(),
        };
        let p = create_provider(self.client.clone(), &dummy);
        p.get_user_info().await
    }

    pub fn set_active_account(&self, account_id: &str) -> Result<Vec<AccountView>> {
        self.storage.set_active_account(account_id)?;
        self.list_accounts()
    }

    pub fn delete_account(&self, account_id: &str) -> Result<Vec<AccountView>> {
        self.storage.delete_account(account_id)?;
        self.list_accounts()
    }

    fn resolve_provider(&self, account_id: Option<&str>) -> Result<(DebridAccount, Arc<dyn DebridProvider>)> {
        let account = match account_id {
            Some(id) => self
                .storage
                .get_account(id)?
                .ok_or_else(|| DebridError::NotFound(format!("Account {id}")))?,
            None => self
                .storage
                .get_active_account()?
                .ok_or(DebridError::NoActiveAccount)?,
        };
        let provider = create_provider(self.client.clone(), &account);
        Ok((account, provider))
    }

    pub async fn get_active_user_info(&self) -> Result<Option<(AccountView, UserAccountInfo)>> {
        let Some(account) = self.storage.get_active_account()? else {
            return Ok(None);
        };
        let provider = create_provider(self.client.clone(), &account);
        let info = provider.get_user_info().await?;
        Ok(Some((AccountView::from(&account), info)))
    }

    // ---- Search ----

    pub fn list_search_engines(&self) -> Result<Vec<SearchEngineDescriptor>> {
        let settings = self.storage.get_settings()?;
        let custom = self.storage.list_custom_indexers()?;
        let plugins = search::qbit_plugin::list_plugins(&self.app_data_dir);
        Ok(search::list_engine_descriptors(
            &self.client,
            &settings.enabled_search_engines,
            &custom,
            &plugins,
        ))
    }

    // ---- qBittorrent Search Plugins & Local Torznab Discovery ----

    pub fn get_python_runtime_status(&self) -> PythonRuntimeStatus {
        search::qbit_plugin::detect_python_runtime()
    }

    pub fn list_search_plugins(&self) -> Vec<SearchPluginInfo> {
        search::qbit_plugin::list_plugins(&self.app_data_dir)
    }

    pub async fn install_search_plugin_from_url(&self, url: String) -> Result<SearchPluginInfo> {
        search::qbit_plugin::install_plugin_from_url(&self.app_data_dir, &self.client, &url).await
    }

    pub async fn install_search_plugin_from_file(&self, path: String) -> Result<SearchPluginInfo> {
        search::qbit_plugin::install_plugin_from_file(&self.app_data_dir, Path::new(&path)).await
    }

    pub fn toggle_search_plugin(&self, id: &str, enabled: bool) -> Result<Vec<SearchPluginInfo>> {
        search::qbit_plugin::toggle_plugin(&self.app_data_dir, id, enabled)
    }

    pub fn remove_search_plugin(&self, id: &str) -> Result<Vec<SearchPluginInfo>> {
        search::qbit_plugin::remove_plugin(&self.app_data_dir, id)
    }

    pub fn scan_qbittorrent_plugins(&self) -> Vec<QbitImportCandidate> {
        search::qbit_plugin::scan_qbittorrent_plugins(&self.app_data_dir)
    }

    pub async fn import_qbittorrent_plugins(
        &self,
        file_paths: Vec<String>,
    ) -> Result<Vec<SearchPluginInfo>> {
        search::qbit_plugin::import_qbittorrent_plugins(&self.app_data_dir, &file_paths).await
    }

    pub async fn check_search_plugin_updates(&self) -> Result<PluginUpdateReport> {
        search::qbit_plugin::check_for_plugin_updates(&self.app_data_dir, &self.client).await
    }

    pub async fn detect_local_torznab_servers(&self) -> Vec<LocalTorznabCandidate> {
        search::qbit_plugin::detect_local_torznab_servers(&self.client).await
    }

    pub fn list_custom_indexers(&self) -> Result<Vec<CustomIndexer>> {
        self.storage.list_custom_indexers()
    }

    pub fn save_custom_indexer(
        &self,
        id: Option<String>,
        name: String,
        url: String,
        api_key: String,
        enabled: bool,
    ) -> Result<CustomIndexer> {
        if name.trim().is_empty() || url.trim().is_empty() {
            return Err(DebridError::InvalidInput(
                "Indexer name and URL are required".into(),
            ));
        }
        let idx = CustomIndexer {
            id: id.filter(|s| !s.is_empty()).unwrap_or_else(|| Uuid::new_v4().to_string()),
            name: name.trim().to_string(),
            url: url.trim().to_string(),
            api_key: api_key.trim().to_string(),
            enabled,
        };
        self.storage.upsert_custom_indexer(&idx)?;
        Ok(idx)
    }

    pub fn delete_custom_indexer(&self, id: &str) -> Result<()> {
        self.storage.delete_custom_indexer(id)
    }

    pub async fn search_torrents(
        &self,
        query: String,
        category: SearchCategory,
        engines: Option<Vec<String>>,
        check_cache: Option<bool>,
    ) -> Result<SearchResponse> {
        let settings = self.storage.get_settings()?;
        let custom = self.storage.list_custom_indexers()?;
        let plugins = search::qbit_plugin::list_plugins(&self.app_data_dir);
        let should_check_cache = check_cache.unwrap_or(settings.auto_check_cache);

        let active_provider = self
            .storage
            .get_active_account()?
            .map(|acc| create_provider(self.client.clone(), &acc));

        Ok(search::aggregate_search(
            &self.client,
            &query,
            category,
            engines.as_deref(),
            &settings.enabled_search_engines,
            &custom,
            &plugins,
            &self.app_data_dir,
            active_provider,
            should_check_cache,
        )
        .await)
    }

    pub async fn check_indexers_health(&self) -> Result<Vec<IndexerHealthStatus>> {
        let custom = self.storage.list_custom_indexers()?;
        let plugins = search::qbit_plugin::list_plugins(&self.app_data_dir);
        Ok(search::check_indexers_health(&self.client, &custom, &plugins, &self.app_data_dir).await)
    }

    pub async fn check_hashes_cached(&self, hashes: Vec<String>) -> Result<HashMap<String, bool>> {
        let (_, provider) = self.resolve_provider(None)?;
        provider.check_cached(&hashes).await
    }

    // ---- Cloud Debrid Operations ----

    async fn cache_cloud_items(&self, items: &[CloudItem]) {
        if items.is_empty() {
            return;
        }
        let now = Instant::now();
        let mut cache = self.cloud_item_cache.write().await;
        cache.retain(|_, (ts, _)| now.duration_since(*ts) < Duration::from_secs(120));
        for item in items {
            if !item.files.is_empty() {
                cache.insert(
                    (item.account_id.clone(), item.id.clone(), item.kind),
                    (now, item.clone()),
                );
            }
        }
    }

    async fn get_cached_or_fetch_cloud_item(
        &self,
        account: &DebridAccount,
        provider: &dyn DebridProvider,
        item_id: &str,
        kind: CloudItemKind,
    ) -> Option<CloudItem> {
        let key = (account.id.clone(), item_id.to_string(), kind);
        {
            let cache = self.cloud_item_cache.read().await;
            if let Some((ts, item)) = cache.get(&key) {
                if ts.elapsed() < Duration::from_secs(60) && !item.files.is_empty() {
                    return Some(item.clone());
                }
            }
        }
        let fetched = provider.get_item_details(&account.id, item_id, kind).await.ok()?;
        if !fetched.files.is_empty() {
            self.cache_cloud_items(std::slice::from_ref(&fetched)).await;
        }
        Some(fetched)
    }

    pub async fn list_cloud_items(&self, account_id: Option<&str>) -> Result<Vec<CloudItem>> {
        let (account, provider) = self.resolve_provider(account_id)?;
        let items = provider.list_items(&account.id).await?;
        self.cache_cloud_items(&items).await;
        Ok(items)
    }

    pub async fn get_cloud_item_details(
        &self,
        item_id: &str,
        kind: CloudItemKind,
        account_id: Option<&str>,
    ) -> Result<CloudItem> {
        let (account, provider) = self.resolve_provider(account_id)?;
        let item = provider.get_item_details(&account.id, item_id, kind).await?;
        self.cache_cloud_items(std::slice::from_ref(&item)).await;
        Ok(item)
    }

    async fn add_magnet_or_torrent_url(
        &self,
        provider: &dyn DebridProvider,
        magnet_or_url: &str,
        opts: &AddTorrentOptions,
    ) -> Result<AddTorrentResult> {
        let trimmed = magnet_or_url.trim();
        if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
            let no_redirect_client = Client::builder()
                .redirect(reqwest::redirect::Policy::none())
                .connect_timeout(Duration::from_secs(12))
                .user_agent(format!(
                    "DebridRelay/{} (+https://github.com/AbdullahAlsubhi/DebridRelay)",
                    env!("CARGO_PKG_VERSION")
                ))
                .build()?;

            let mut current_url = trimmed.to_string();
            for _ in 0..5 {
                let resp = no_redirect_client.get(&current_url).send().await?;
                if resp.status().is_redirection() {
                    if let Some(loc) = resp
                        .headers()
                        .get(reqwest::header::LOCATION)
                        .and_then(|v| v.to_str().ok())
                    {
                        if loc.starts_with("magnet:") {
                            return provider.add_magnet(loc, opts).await;
                        }
                        if let Ok(base) = reqwest::Url::parse(&current_url) {
                            if let Ok(next) = base.join(loc) {
                                current_url = next.to_string();
                                continue;
                            }
                        }
                    }
                }
                if !resp.status().is_success() {
                    return Err(DebridError::Other(format!(
                        "Failed to download .torrent link (HTTP {})",
                        resp.status()
                    )));
                }
                let bytes = resp.bytes().await?.to_vec();
                let fname = current_url
                    .split('?')
                    .next()
                    .and_then(|s| s.rsplit('/').next())
                    .filter(|s| s.ends_with(".torrent"))
                    .unwrap_or("release.torrent")
                    .to_string();
                return provider.add_torrent_bytes(&fname, bytes, opts).await;
            }
            return Err(DebridError::Other("Too many redirects resolving .torrent link".into()));
        }
        provider.add_magnet(trimmed, opts).await
    }

    pub async fn add_magnet(
        &self,
        magnet: String,
        add_only_if_cached: bool,
        custom_name: Option<String>,
    ) -> Result<AddTorrentResult> {
        let (_, provider) = self.resolve_provider(None)?;
        let settings = self.storage.get_settings()?;
        let opts = AddTorrentOptions {
            seed_preference: settings.torbox_seed_preference,
            add_only_if_cached,
            as_queued: false,
            custom_name,
        };
        self.add_magnet_or_torrent_url(provider.as_ref(), &magnet, &opts)
            .await
    }

    pub async fn add_torrent_file(
        &self,
        file_name: String,
        bytes: Vec<u8>,
        add_only_if_cached: bool,
    ) -> Result<AddTorrentResult> {
        let (_, provider) = self.resolve_provider(None)?;
        let settings = self.storage.get_settings()?;
        let opts = AddTorrentOptions {
            seed_preference: settings.torbox_seed_preference,
            add_only_if_cached,
            as_queued: false,
            custom_name: None,
        };
        provider.add_torrent_bytes(&file_name, bytes, &opts).await
    }

    pub async fn add_web_link(
        &self,
        url: String,
        auto_download: bool,
        save_dir: Option<String>,
    ) -> Result<QuickActionOutcome> {
        self.add_web_link_with_subs(url, auto_download, save_dir, None)
            .await
    }

    pub async fn add_web_link_with_subs(
        &self,
        url: String,
        auto_download: bool,
        save_dir: Option<String>,
        fetch_subtitles: Option<bool>,
    ) -> Result<QuickActionOutcome> {
        let (account, provider) = self.resolve_provider(None)?;
        if let Some(ref d) = save_dir {
            let _ = self.remember_save_dir(d).await;
        }
        let added = provider.add_web_link(&url).await?;
        let mut started_downloads = Vec::new();

        // Real-Debrid & AllDebrid return unrestricted direct link right away in item_id
        if auto_download
            && (added.item_id.starts_with("http://") || added.item_id.starts_with("https://"))
        {
            let task = self
                .downloads
                .enqueue_with_options(
                    added.item_id.clone(),
                    added.name.clone(),
                    save_dir,
                    Some(account.provider),
                    None,
                    None,
                    fetch_subtitles,
                )
                .await?;
            started_downloads.push(task);
        }

        Ok(QuickActionOutcome {
            added,
            item: None,
            started_downloads,
            needs_file_selection: false,
        })
    }

    pub async fn control_cloud_item(
        &self,
        item_id: &str,
        kind: CloudItemKind,
        action: TorrentAction,
        account_id: Option<&str>,
    ) -> Result<String> {
        let (_, provider) = self.resolve_provider(account_id)?;
        provider.control_item(item_id, kind, action).await
    }

    pub async fn get_cloud_download_link(
        &self,
        item_id: &str,
        file_id: Option<&str>,
        kind: CloudItemKind,
        zip: bool,
        account_id: Option<&str>,
    ) -> Result<String> {
        let (_, provider) = self.resolve_provider(account_id)?;
        provider.get_download_link(item_id, file_id, kind, zip).await
    }

    /// 1-click workflow from Search: sends magnet to active Debrid provider, checks if ready,
    /// and if single-file immediately starts a high-speed multi-connection local download!
    pub async fn send_and_download(
        &self,
        magnet: String,
        title: Option<String>,
        auto_download: bool,
        save_dir: Option<String>,
    ) -> Result<QuickActionOutcome> {
        self.send_and_download_with_subs(magnet, title, auto_download, save_dir, None)
            .await
    }

    pub async fn send_and_download_with_subs(
        &self,
        magnet: String,
        title: Option<String>,
        auto_download: bool,
        save_dir: Option<String>,
        fetch_subtitles: Option<bool>,
    ) -> Result<QuickActionOutcome> {
        let (account, provider) = self.resolve_provider(None)?;
        if let Some(ref d) = save_dir {
            let _ = self.remember_save_dir(d).await;
        }
        let settings = self.storage.get_settings()?;
        let opts = AddTorrentOptions {
            seed_preference: settings.torbox_seed_preference,
            add_only_if_cached: false,
            as_queued: false,
            custom_name: title.clone(),
        };

        let added = self
            .add_magnet_or_torrent_url(provider.as_ref(), &magnet, &opts)
            .await?;
        if !auto_download || added.item_id.is_empty() {
            return Ok(QuickActionOutcome {
                added,
                item: None,
                started_downloads: Vec::new(),
                needs_file_selection: false,
            });
        }

        // Wait briefly for instant-cache metadata population
        tokio::time::sleep(Duration::from_millis(600)).await;
        let details = provider
            .get_item_details(&account.id, &added.item_id, CloudItemKind::Torrent)
            .await
            .ok();

        if let Some(item) = details {
            self.cache_cloud_items(std::slice::from_ref(&item)).await;
            if item.download_ready && !item.files.is_empty() {
                let real_files = filter_real_torrent_files(&item.files);
                if real_files.len() == 1 {
                    let file = real_files[0];
                    let direct_url = provider
                        .get_download_link(&item.id, Some(&file.id), item.kind, false)
                        .await?;
                    let task = self
                        .downloads
                        .enqueue_full(
                            direct_url,
                            Some(file.short_name.clone()),
                            save_dir,
                            Some(account.provider),
                            None,
                            Some(CloudDownloadSource {
                                account_id: account.id.clone(),
                                item_id: item.id.clone(),
                                file_id: Some(file.id.clone()),
                                kind: item.kind,
                                zip: false,
                                selected_file_ids: None,
                                expected_md5: file.md5.clone(),
                            }),
                            fetch_subtitles,
                            None,
                            Some(file.name.clone()),
                            Some(item.name.clone()),
                            file.md5.clone(),
                        )
                        .await?;
                    return Ok(QuickActionOutcome {
                        added,
                        item: Some(item),
                        started_downloads: vec![task],
                        needs_file_selection: false,
                    });
                } else {
                    return Ok(QuickActionOutcome {
                        added,
                        item: Some(item),
                        started_downloads: Vec::new(),
                        needs_file_selection: true,
                    });
                }
            }
            return Ok(QuickActionOutcome {
                added,
                item: Some(item),
                started_downloads: Vec::new(),
                needs_file_selection: false,
            });
        }

        Ok(QuickActionOutcome {
            added,
            item: None,
            started_downloads: Vec::new(),
            needs_file_selection: false,
        })
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn download_cloud_file(
        &self,
        item_id: &str,
        file_id: Option<&str>,
        file_name: Option<String>,
        kind: CloudItemKind,
        zip: bool,
        account_id: Option<&str>,
        save_dir: Option<String>,
    ) -> Result<DownloadTask> {
        self.download_cloud_file_with_options(
            item_id, file_id, file_name, kind, zip, account_id, save_dir, None, None,
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn download_cloud_file_with_subs(
        &self,
        item_id: &str,
        file_id: Option<&str>,
        file_name: Option<String>,
        kind: CloudItemKind,
        zip: bool,
        account_id: Option<&str>,
        save_dir: Option<String>,
        fetch_subtitles: Option<bool>,
    ) -> Result<DownloadTask> {
        self.download_cloud_file_with_options(
            item_id,
            file_id,
            file_name,
            kind,
            zip,
            account_id,
            save_dir,
            fetch_subtitles,
            None,
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn download_cloud_file_with_options(
        &self,
        item_id: &str,
        file_id: Option<&str>,
        file_name: Option<String>,
        kind: CloudItemKind,
        zip: bool,
        account_id: Option<&str>,
        save_dir: Option<String>,
        fetch_subtitles: Option<bool>,
        selected_file_ids: Option<Vec<String>>,
    ) -> Result<DownloadTask> {
        self.download_cloud_file_full(
            item_id,
            file_id,
            file_name,
            kind,
            zip,
            account_id,
            save_dir,
            fetch_subtitles,
            selected_file_ids,
            None,
            None,
            None,
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn download_cloud_file_full(
        &self,
        item_id: &str,
        file_id: Option<&str>,
        file_name: Option<String>,
        kind: CloudItemKind,
        zip: bool,
        account_id: Option<&str>,
        save_dir: Option<String>,
        fetch_subtitles: Option<bool>,
        selected_file_ids: Option<Vec<String>>,
        relative_path: Option<String>,
        root_folder: Option<String>,
        expected_md5: Option<String>,
    ) -> Result<DownloadTask> {
        let (account, provider) = self.resolve_provider(account_id)?;
        if let Some(ref d) = save_dir {
            let _ = self.remember_save_dir(d).await;
        }
        let mut effective_file_id = file_id.map(|s| s.to_string());
        let mut effective_zip = zip;
        let mut effective_name = file_name;
        let mut effective_selected_ids = selected_file_ids.filter(|v| !v.is_empty());
        let mut effective_rel_path = relative_path.filter(|s| !s.trim().is_empty());
        let mut effective_root_folder = root_folder.filter(|s| !s.trim().is_empty());
        let mut effective_md5 = expected_md5
            .map(|s| s.trim().to_ascii_lowercase())
            .filter(|s| !s.is_empty());
        let mut can_local_zip_stage = false;

        // Inspect cloud item files when downloading whole item / ZIP so single-file items
        // download directly and multi-file ZIPs use our provider-agnostic resumable ZIP64 engine.
        if effective_file_id.is_none() {
            if let Some(details) = self
                .get_cached_or_fetch_cloud_item(&account, provider.as_ref(), item_id, kind)
                .await
            {
                if effective_root_folder.is_none() && !details.name.trim().is_empty() {
                    effective_root_folder = Some(details.name.clone());
                }
                if effective_selected_ids.is_none() && details.files.len() == 1 {
                    let only = &details.files[0];
                    if !effective_zip || only.short_name.to_ascii_lowercase().ends_with(".zip") {
                        effective_file_id = Some(only.id.clone());
                        effective_zip = false;
                        if effective_name.is_none() {
                            effective_name = Some(only.short_name.clone());
                        }
                        if effective_rel_path.is_none() {
                            effective_rel_path = Some(only.name.clone());
                        }
                        if effective_md5.is_none() {
                            effective_md5 = only.md5.clone();
                        }
                    }
                }
                if effective_zip && !details.files.is_empty() {
                    if let Some(ref ids) = effective_selected_ids {
                        if ids.len() == 1 {
                            if let Some(only) = details.files.iter().find(|f| f.id == ids[0]) {
                                effective_file_id = Some(only.id.clone());
                                effective_zip = false;
                                effective_selected_ids = None;
                                if effective_name.is_none() {
                                    effective_name = Some(only.short_name.clone());
                                }
                                if effective_rel_path.is_none() {
                                    effective_rel_path = Some(only.name.clone());
                                }
                                if effective_md5.is_none() {
                                    effective_md5 = only.md5.clone();
                                }
                            }
                        }
                    }
                    if effective_zip {
                        can_local_zip_stage = true;
                        if effective_name.is_none() {
                            let base = details.name.trim();
                            let zip_name = if base.to_ascii_lowercase().ends_with(".zip") {
                                base.to_string()
                            } else {
                                format!("{base}.zip")
                            };
                            effective_name = Some(zip_name);
                        }
                    }
                }
            }
        } else if !effective_zip
            && (effective_rel_path.is_none()
                || effective_root_folder.is_none()
                || effective_md5.is_none())
        {
            // Backfill relative subfolder path + provider MD5 from cached item metadata
            // (fetched at most once per torrent per 60s across multi-file batches!).
            if let Some(details) = self
                .get_cached_or_fetch_cloud_item(&account, provider.as_ref(), item_id, kind)
                .await
            {
                if effective_root_folder.is_none() && !details.name.trim().is_empty() {
                    effective_root_folder = Some(details.name.clone());
                }
                if let Some(ref fid) = effective_file_id {
                    if let Some(matched) = details.files.iter().find(|f| &f.id == fid) {
                        if effective_rel_path.is_none() && !matched.name.trim().is_empty() {
                            effective_rel_path = Some(matched.name.clone());
                        }
                        if effective_md5.is_none() {
                            effective_md5 = matched.md5.clone();
                        }
                    }
                }
            }
        }

        let direct_url = if effective_zip && can_local_zip_stage {
            // Skip non-resumable or unsupported server-side `zip_link` calls: STEP 0 in
            // DownloadManager fetches each member file's HTTP-Range direct link and packs
            // them locally into a ZIP64 archive with byte-exact pause/resume.
            format!("cloud-zip://{}/{}", account.id, item_id)
        } else {
            provider
                .get_download_link(item_id, effective_file_id.as_deref(), kind, effective_zip)
                .await?
        };
        self.downloads
            .enqueue_full(
                direct_url,
                effective_name,
                save_dir,
                Some(account.provider),
                None,
                Some(CloudDownloadSource {
                    account_id: account.id,
                    item_id: item_id.to_string(),
                    file_id: effective_file_id,
                    kind,
                    zip: effective_zip,
                    selected_file_ids: effective_selected_ids,
                    expected_md5: effective_md5.clone(),
                }),
                fetch_subtitles,
                None,
                if effective_zip { None } else { effective_rel_path },
                effective_root_folder,
                if effective_zip { None } else { effective_md5 },
            )
            .await
    }

    // ---- Local Multi-Connection Downloader ----

    pub async fn enqueue_direct_download(
        &self,
        url: String,
        name: Option<String>,
        save_dir: Option<String>,
        connections: Option<usize>,
    ) -> Result<DownloadTask> {
        self.enqueue_direct_download_with_subs(url, name, save_dir, connections, None)
            .await
    }

    pub async fn enqueue_direct_download_with_subs(
        &self,
        url: String,
        name: Option<String>,
        save_dir: Option<String>,
        connections: Option<usize>,
        fetch_subtitles: Option<bool>,
    ) -> Result<DownloadTask> {
        self.enqueue_direct_download_with_headers(url, name, save_dir, connections, fetch_subtitles, None)
            .await
    }

    pub async fn enqueue_direct_download_with_headers(
        &self,
        url: String,
        name: Option<String>,
        save_dir: Option<String>,
        connections: Option<usize>,
        fetch_subtitles: Option<bool>,
        request_headers: Option<std::collections::HashMap<String, String>>,
    ) -> Result<DownloadTask> {
        if let Some(ref d) = save_dir {
            let _ = self.remember_save_dir(d).await;
        }
        self.downloads
            .enqueue_with_headers(
                url,
                name,
                save_dir,
                None,
                connections,
                None,
                fetch_subtitles,
                request_headers,
            )
            .await
    }

    /// Ensures a non-empty per-install random bridge token exists in settings and returns `(port, token)`.
    pub async fn ensure_browser_bridge_credentials(&self) -> Result<(u16, String)> {
        let mut settings = self.storage.get_settings()?;
        let mut changed = false;
        if settings.browser_bridge_port < 1024 {
            settings.browser_bridge_port = crate::models::DEFAULT_BROWSER_BRIDGE_PORT;
            changed = true;
        }
        if settings.browser_bridge_token.trim().len() < 16 {
            settings.browser_bridge_token = crate::models::generate_bridge_token();
            changed = true;
        }
        if changed {
            self.storage.save_settings(&settings)?;
            self.downloads.update_settings(settings.clone()).await;
        }
        Ok((settings.browser_bridge_port, settings.browser_bridge_token))
    }

    /// Generates a brand-new random browser bridge token and persists it.
    pub async fn regenerate_browser_bridge_token(&self) -> Result<String> {
        let mut settings = self.storage.get_settings()?;
        settings.browser_bridge_token = crate::models::generate_bridge_token();
        self.storage.save_settings(&settings)?;
        self.downloads.update_settings(settings.clone()).await;
        Ok(settings.browser_bridge_token)
    }

    pub async fn get_downloads_snapshot(&self) -> DownloadsSnapshot {
        self.downloads.snapshot().await
    }

    pub async fn pause_download(&self, id: &str) -> Result<()> {
        self.downloads.pause(id).await
    }

    pub async fn resume_download(&self, id: &str) -> Result<()> {
        self.downloads.resume(id).await
    }

    pub async fn pause_all_downloads(&self) -> Result<usize> {
        self.downloads.pause_all().await
    }

    pub async fn resume_all_downloads(&self) -> Result<usize> {
        self.downloads.resume_all().await
    }

    pub async fn move_download_to_top(&self, id: &str) -> Result<()> {
        self.downloads.move_to_top(id).await
    }

    pub async fn set_download_priority(&self, id: &str, priority: DownloadPriority) -> Result<()> {
        self.downloads.set_priority(id, priority).await
    }

    pub async fn reorder_downloads(
        &self,
        ordered_ids: Vec<String>,
        activate_ids: Vec<String>,
    ) -> Result<()> {
        self.downloads.reorder(ordered_ids, activate_ids).await
    }

    pub async fn cancel_download(&self, id: &str) -> Result<()> {
        self.downloads.cancel(id).await
    }

    pub async fn remove_download(&self, id: &str, delete_file: bool) -> Result<()> {
        self.downloads.remove(id, delete_file).await
    }

    pub async fn clear_completed_downloads(&self) -> Result<usize> {
        self.downloads.clear_completed().await
    }

    pub fn get_download_events(&self, id: &str) -> Vec<DownloadEvent> {
        self.downloads.get_events(id)
    }

    pub fn check_disk_space(&self, dir: &str, needed_bytes: u64) -> Option<DiskSpaceInfo> {
        let vol = downloader::disk::volume_info(Path::new(dir))?;
        let warning = downloader::disk::validate_volume(&vol, needed_bytes, 0).err();
        Some(DiskSpaceInfo {
            free_bytes: vol.free_bytes,
            total_bytes: vol.total_bytes,
            file_system: vol.file_system,
            warning,
        })
    }

    // ---- Diagnostics & Crash Reports (100% local, zero telemetry) ----

    pub async fn get_debug_report(&self, include_filenames: bool) -> Result<String> {
        let settings = self.storage.get_settings()?;
        let accounts = self.storage.list_accounts()?;
        let snap = self.downloads.snapshot().await;
        Ok(diagnostics::build_debug_report(
            Some(&self.app_data_dir),
            &settings,
            &accounts,
            &snap.tasks,
            include_filenames,
        ))
    }

    pub fn clear_diagnostic_logs(&self) {
        diagnostics::clear_logs(Some(&self.app_data_dir));
    }

    // ---- HatchZip Archive Extraction & Checksums ----

    pub fn get_hatchzip_status(&self) -> HatchZipStatus {
        let custom = self
            .storage
            .get_settings()
            .ok()
            .map(|s| s.hatchzip_path)
            .unwrap_or_default();
        extract::status(Some(&custom))
    }

    pub async fn extract_download_archive(
        &self,
        id: &str,
        password: Option<String>,
    ) -> Result<String> {
        self.downloads.extract_archive(id, password).await
    }

    pub async fn verify_file_checksum(
        &self,
        path: String,
        algorithm: String,
        expected: Option<String>,
    ) -> Result<ChecksumResult> {
        tokio::task::spawn_blocking(move || {
            extract::compute_file_checksum(Path::new(&path), &algorithm, expected.as_deref())
        })
        .await
        .map_err(|e| DebridError::Other(format!("Checksum task panicked: {e}")))?
    }

    pub async fn verify_download_integrity(&self, id: &str) -> Result<ChecksumResult> {
        self.downloads.verify_download_integrity(id).await
    }

    // ---- Settings Backup / Export & Import (PC <-> Android) ----

    pub fn export_settings_bundle(&self, include_api_keys: bool) -> Result<String> {
        let mut settings = self.storage.get_settings()?;
        // Browser bridge token is strictly machine-local and never exported in backups
        settings.browser_bridge_token.clear();
        let mut custom_indexers = self.storage.list_custom_indexers()?;
        let accounts = if include_api_keys {
            self.storage.list_accounts()?
        } else {
            settings.subdl_api_key.clear();
            settings.wyzie_api_key.clear();
            settings.media_server_token.clear();
            for idx in &mut custom_indexers {
                idx.api_key.clear();
            }
            Vec::new()
        };

        let bundle = SettingsBackupBundle {
            format_version: 1,
            app_version: env!("CARGO_PKG_VERSION").to_string(),
            exported_at: Storage::now_iso(),
            source_os: std::env::consts::OS.to_string(),
            includes_api_keys: include_api_keys,
            settings,
            custom_indexers,
            accounts,
        };
        Ok(serde_json::to_string_pretty(&bundle)?)
    }

    pub async fn import_settings_bundle(&self, json: &str) -> Result<SettingsImportSummary> {
        let bundle: SettingsBackupBundle = serde_json::from_str(json.trim())
            .map_err(|e| DebridError::InvalidInput(format!("Invalid backup JSON: {e}")))?;

        let current = self.storage.get_settings()?;
        let mut next = bundle.settings;

        // Preserve machine-local browser bridge token across backup imports
        if next.browser_bridge_token.trim().is_empty() {
            next.browser_bridge_token = current.browser_bridge_token;
        }

        // Preserve existing subtitle API keys when importing a redacted (no-keys) backup
        if !bundle.includes_api_keys {
            if next.subdl_api_key.is_empty() {
                next.subdl_api_key = current.subdl_api_key;
            }
            if next.wyzie_api_key.is_empty() {
                next.wyzie_api_key = current.wyzie_api_key;
            }
            if next.media_server_token.is_empty() {
                next.media_server_token = current.media_server_token;
            }
        }

        // Cross-OS path guard: ignore Windows drive paths when importing on Unix/Android & vice versa
        let is_windows_now = cfg!(windows);
        let looks_windows_path = |p: &str| {
            let b = p.trim().as_bytes();
            (b.len() >= 2 && b[1] == b':') || p.trim().starts_with("\\\\")
        };
        let path_matches_os = |p: &str| {
            let t = p.trim();
            if t.is_empty() {
                return false;
            }
            if is_windows_now {
                looks_windows_path(t)
            } else {
                !looks_windows_path(t)
            }
        };

        let mut skipped_cross_os_paths = false;
        if !path_matches_os(&next.download_dir) {
            next.download_dir = current.download_dir.clone();
            skipped_cross_os_paths = true;
        }
        next.recent_download_dirs.retain(|d| {
            if path_matches_os(d) {
                true
            } else {
                skipped_cross_os_paths = true;
                false
            }
        });
        if !next.media_player_path.is_empty() && !path_matches_os(&next.media_player_path) {
            next.media_player_path = current.media_player_path.clone();
            skipped_cross_os_paths = true;
        }
        if !next.hatchzip_path.is_empty() && !path_matches_os(&next.hatchzip_path) {
            next.hatchzip_path = current.hatchzip_path.clone();
            skipped_cross_os_paths = true;
        }

        self.update_settings(next).await?;

        let existing_indexers = self.storage.list_custom_indexers()?;
        let mut imported_indexers = 0usize;
        for mut idx in bundle.custom_indexers {
            if idx.name.trim().is_empty() || idx.url.trim().is_empty() {
                continue;
            }
            if !bundle.includes_api_keys && idx.api_key.is_empty() {
                if let Some(prev) = existing_indexers
                    .iter()
                    .find(|e| e.id == idx.id || e.url.eq_ignore_ascii_case(&idx.url))
                {
                    idx.api_key = prev.api_key.clone();
                }
            }
            self.storage.upsert_custom_indexer(&idx)?;
            imported_indexers += 1;
        }

        let mut imported_accounts = 0usize;
        if bundle.includes_api_keys {
            for acc in bundle.accounts {
                if acc.api_key.trim().is_empty() {
                    continue;
                }
                self.storage.upsert_account(&acc)?;
                imported_accounts += 1;
            }
        }

        Ok(SettingsImportSummary {
            imported_settings: true,
            imported_indexers,
            imported_accounts,
            skipped_cross_os_paths,
        })
    }

    pub async fn prepare_stream_subtitles(&self, title_or_filename: &str) -> Result<Vec<String>> {
        let settings = self.storage.get_settings()?;
        let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
        for b in title_or_filename.as_bytes() {
            hash = (hash ^ u64::from(*b)).wrapping_mul(0x0000_0100_0000_01b3);
        }
        let dest = std::env::temp_dir()
            .join("DebridRelay-stream-subs")
            .join(format!("{hash:016x}"));
        subtitles::fetch_subtitles_for_stream(&self.client, title_or_filename, &dest, &settings, 2)
            .await
    }

    /// Streams a file (e.g. an in-app update installer) directly to `dest`, reporting byte progress.
    pub async fn download_file_with_progress<F>(
        &self,
        url: &str,
        dest: &Path,
        on_progress: F,
    ) -> Result<u64>
    where
        F: Fn(u64, u64) + Send + Sync,
    {
        use futures_util::StreamExt;
        use std::io::Write;

        let resp = self.client.get(url).send().await?.error_for_status()?;
        let total = resp.content_length().unwrap_or(0);
        if let Some(parent) = dest.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let mut file = std::fs::File::create(dest)?;
        let mut stream = resp.bytes_stream();
        let mut downloaded = 0u64;
        let mut last_emit = std::time::Instant::now()
            .checked_sub(Duration::from_secs(1))
            .unwrap_or_else(std::time::Instant::now);

        while let Some(chunk) = stream.next().await {
            let bytes = chunk?;
            file.write_all(&bytes)?;
            downloaded = downloaded.saturating_add(bytes.len() as u64);
            if last_emit.elapsed() >= Duration::from_millis(120) {
                last_emit = std::time::Instant::now();
                on_progress(downloaded, total);
            }
        }
        file.sync_all()?;
        on_progress(downloaded, total.max(downloaded));
        Ok(downloaded)
    }

    // ---- Subtitles & Nuvio-Style AutoSync ----

    pub async fn fetch_subtitles_for_file(
        &self,
        video_path: String,
        task_id: Option<String>,
    ) -> Result<SubtitleFetchReport> {
        let settings = self.storage.get_settings()?;
        if let Some(ref tid) = task_id {
            self.downloads
                .set_subtitle_summary(tid, "Fetching & syncing subtitles...".to_string())
                .await;
        }
        let report =
            subtitles::fetch_and_sync_subtitles(&self.client, Path::new(&video_path), &settings)
                .await?;
        if let Some(ref tid) = task_id {
            let summary = downloader::format_subtitle_report_summary(&report);
            self.downloads.set_subtitle_summary(tid, summary).await;
        }
        Ok(report)
    }

    pub fn list_video_subtitles(&self, video_path: String) -> Result<Vec<ExistingSubtitleInfo>> {
        subtitles::list_existing_subtitles(Path::new(&video_path))
    }

    pub async fn resync_video_subtitles(
        &self,
        video_path: String,
        task_id: Option<String>,
    ) -> Result<SubtitleFetchReport> {
        if let Some(ref tid) = task_id {
            self.downloads
                .set_subtitle_summary(tid, "Auto-syncing subtitles...".to_string())
                .await;
        }
        let report =
            subtitles::resync_existing_subtitles(&self.client, Path::new(&video_path)).await?;
        if let Some(ref tid) = task_id {
            let summary = downloader::format_subtitle_report_summary(&report);
            self.downloads.set_subtitle_summary(tid, summary).await;
        }
        Ok(report)
    }

    pub fn nudge_subtitle_file(&self, sub_path: String, offset_ms: i64) -> Result<String> {
        subtitles::nudge_subtitle_file(Path::new(&sub_path), offset_ms)
    }

    pub async fn sync_subtitles_to_reference(
        &self,
        video_path: String,
        reference_sub_path: String,
        task_id: Option<String>,
    ) -> Result<SubtitleFetchReport> {
        let report = subtitles::sync_subtitles_to_reference(
            Path::new(&video_path),
            Path::new(&reference_sub_path),
        )?;
        if let Some(ref tid) = task_id {
            let summary = downloader::format_subtitle_report_summary(&report);
            self.downloads.set_subtitle_summary(tid, summary).await;
        }
        Ok(report)
    }

    pub fn restore_subtitle_backup(&self, sub_path: String) -> Result<String> {
        subtitles::restore_subtitle_backup(Path::new(&sub_path))
    }

    pub fn check_ffmpeg_available(&self) -> bool {
        subtitles::sync::find_ffmpeg_binary().is_some()
    }

    // ---- Keychain, Remote ZIP, Watch List & Media Server (v0.7.0) ----

    pub fn is_keychain_active(&self) -> bool {
        keystore::is_supported()
    }

    pub async fn list_remote_zip(&self, url: &str) -> Result<RemoteZipListing> {
        let trimmed = url.trim();
        if !trimmed.starts_with("http://") && !trimmed.starts_with("https://") {
            return Err(DebridError::InvalidInput(
                "Remote ZIP URL must start with http:// or https://".into(),
            ));
        }
        remote_zip::list_entries(&self.client, trimmed).await
    }

    pub async fn download_remote_zip_entry<F>(
        &self,
        url: &str,
        entry: &RemoteZipEntry,
        save_dir: Option<String>,
        preserve_subdirs: bool,
        on_progress: F,
    ) -> Result<String>
    where
        F: Fn(u64, u64) + Send + Sync,
    {
        let settings = self.storage.get_settings()?;
        let dest_dir_str = save_dir
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(&settings.download_dir)
            .to_string();
        if let Some(ref d) = save_dir {
            let _ = self.remember_save_dir(d).await;
        }
        let saved = remote_zip::download_entry(
            &self.client,
            url.trim(),
            entry,
            Path::new(&dest_dir_str),
            preserve_subdirs,
            on_progress,
        )
        .await?;
        let saved_str = saved.to_string_lossy().to_string();
        self.notify_saved_file(saved_str.clone());
        Ok(saved_str)
    }

    pub fn list_watch_items(&self) -> Result<Vec<WatchItem>> {
        self.storage.list_watch_items()
    }

    #[allow(clippy::too_many_arguments)]
    pub fn save_watch_item(
        &self,
        id: Option<String>,
        query: String,
        category: SearchCategory,
        quality_filter: String,
        min_seeders: u32,
        auto_add_cached: bool,
        enabled: bool,
    ) -> Result<WatchItem> {
        let q = query.trim().to_string();
        if q.is_empty() {
            return Err(DebridError::InvalidInput(
                "Watch query cannot be empty".into(),
            ));
        }
        let existing = id
            .as_deref()
            .filter(|s| !s.is_empty())
            .and_then(|wid| {
                self.storage
                    .list_watch_items()
                    .ok()
                    .and_then(|all| all.into_iter().find(|w| w.id == wid))
            });
        let item = if let Some(mut prev) = existing {
            prev.query = q;
            prev.category = category;
            prev.quality_filter = quality_filter.trim().to_string();
            prev.min_seeders = min_seeders;
            prev.auto_add_cached = auto_add_cached;
            prev.enabled = enabled;
            prev
        } else {
            WatchItem {
                id: Uuid::new_v4().to_string(),
                query: q,
                category,
                quality_filter: quality_filter.trim().to_string(),
                min_seeders,
                auto_add_cached,
                enabled,
                last_checked_at: None,
                seen_hashes: Vec::new(),
                last_match_title: None,
                last_new_count: 0,
                created_at: Storage::now_iso(),
            }
        };
        self.storage.upsert_watch_item(&item)?;
        Ok(item)
    }

    pub fn delete_watch_item(&self, id: &str) -> Result<()> {
        self.storage.delete_watch_item(id)
    }

    async fn evaluate_watch_item(&self, item: &mut WatchItem) -> Result<Vec<WatchCheckMatch>> {
        let resp = self
            .search_torrents(
                item.query.clone(),
                item.category,
                None,
                Some(true),
            )
            .await?;

        let qf = item.quality_filter.trim().to_ascii_lowercase();
        let mut matches = Vec::new();

        for res in resp.results {
            if res.seeders < item.min_seeders {
                continue;
            }
            if !qf.is_empty() && !res.title.to_ascii_lowercase().contains(&qf) {
                continue;
            }
            let key = if !res.info_hash.trim().is_empty() {
                res.info_hash.trim().to_ascii_lowercase()
            } else {
                res.title.trim().to_ascii_lowercase()
            };
            if key.is_empty() || item.seen_hashes.iter().any(|h| h == &key) {
                continue;
            }
            item.seen_hashes.push(key);
            if item.seen_hashes.len() > 100 {
                let overflow = item.seen_hashes.len() - 100;
                item.seen_hashes.drain(0..overflow);
            }

            let mut auto_added = false;
            if item.auto_add_cached && res.cached == Some(true) && !res.magnet.is_empty() {
                if self
                    .add_magnet(res.magnet.clone(), true, Some(res.title.clone()))
                    .await
                    .is_ok()
                {
                    auto_added = true;
                }
            }

            matches.push(WatchCheckMatch {
                watch_id: item.id.clone(),
                watch_query: item.query.clone(),
                result: res,
                auto_added,
            });
            if matches.len() >= 25 {
                break;
            }
        }

        item.last_checked_at = Some(Storage::now_iso());
        item.last_new_count = matches.len();
        if let Some(first) = matches.first() {
            item.last_match_title = Some(first.result.title.clone());
        }
        self.storage.upsert_watch_item(item)?;
        Ok(matches)
    }

    pub async fn check_watch_item(&self, id: &str) -> Result<WatchCheckSummary> {
        let mut item = self
            .storage
            .list_watch_items()?
            .into_iter()
            .find(|w| w.id == id)
            .ok_or_else(|| DebridError::NotFound(format!("Watch item {id}")))?;
        let new_matches = self.evaluate_watch_item(&mut item).await?;
        let auto_added_count = new_matches.iter().filter(|m| m.auto_added).count();
        Ok(WatchCheckSummary {
            checked_count: 1,
            new_matches,
            auto_added_count,
        })
    }

    pub async fn check_all_watch_items(&self) -> Result<WatchCheckSummary> {
        let items = self.storage.list_watch_items()?;
        let mut checked_count = 0usize;
        let mut all_matches = Vec::new();
        for mut item in items {
            if !item.enabled {
                continue;
            }
            checked_count += 1;
            if let Ok(mut found) = self.evaluate_watch_item(&mut item).await {
                all_matches.append(&mut found);
            }
        }
        let auto_added_count = all_matches.iter().filter(|m| m.auto_added).count();
        Ok(WatchCheckSummary {
            checked_count,
            new_matches: all_matches,
            auto_added_count,
        })
    }

    pub async fn test_media_server_rescan(
        &self,
        kind: &str,
        url: &str,
        token: &str,
    ) -> Result<String> {
        trigger_media_server_rescan(&self.client, kind, url, token).await
    }
}

/// Triggers a library refresh on Plex, Jellyfin, or Emby.
pub async fn trigger_media_server_rescan(
    client: &Client,
    kind: &str,
    url: &str,
    token: &str,
) -> Result<String> {
    let server_kind = kind.trim().to_ascii_lowercase();
    let base = url.trim().trim_end_matches('/');
    if server_kind.is_empty() || base.is_empty() {
        return Err(DebridError::InvalidInput(
            "Select a media server and enter its URL first.".into(),
        ));
    }
    if !base.starts_with("http://") && !base.starts_with("https://") {
        return Err(DebridError::InvalidInput(
            "Media server URL must start with http:// or https://".into(),
        ));
    }
    let tok = token.trim();

    let (label, resp) = match server_kind.as_str() {
        "plex" => {
            let endpoint = if tok.is_empty() {
                format!("{base}/library/sections/all/refresh")
            } else {
                format!(
                    "{base}/library/sections/all/refresh?X-Plex-Token={}",
                    urlencoding::encode(tok)
                )
            };
            ("Plex", client.get(endpoint).timeout(Duration::from_secs(10)).send().await?)
        }
        "jellyfin" | "emby" => {
            let label = if server_kind == "jellyfin" { "Jellyfin" } else { "Emby" };
            let mut req = client
                .post(format!("{base}/Library/Refresh"))
                .timeout(Duration::from_secs(10));
            if !tok.is_empty() {
                req = req.header("X-Emby-Token", tok);
            }
            (label, req.send().await?)
        }
        other => {
            return Err(DebridError::InvalidInput(format!(
                "Unsupported media server type: {other}"
            )));
        }
    };

    let status = resp.status();
    if status.is_success() {
        Ok(format!("{label} library rescan triggered"))
    } else if status.as_u16() == 401 || status.as_u16() == 403 {
        Err(DebridError::Auth {
            provider: label.into(),
            message: "Invalid or missing API token (HTTP 401/403)".into(),
        })
    } else {
        Err(DebridError::Other(format!(
            "{label} returned HTTP {}",
            status.as_u16()
        )))
    }
}

fn sanitize_folder_segment(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .map(|c| match c {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => ' ',
            _ if c.is_control() => ' ',
            _ => c,
        })
        .collect();
    cleaned
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .trim_end_matches('.')
        .trim()
        .to_string()
}

/// Computes `Movies/<Title> (<Year>)/<file>` or `TV/<Title>/Season <XX>/<file>` under `base_dir`
/// using the local filename parser. Returns `None` if already inside a matching folder or unparseable.
pub fn organize_video_destination(base_dir: &Path, file_path: &Path) -> Option<PathBuf> {
    let file_name = file_path.file_name()?.to_str()?;
    let parsed = subtitles::parser::parse_video_filename(file_name);
    let title = sanitize_folder_segment(&parsed.clean_title);
    if title.len() < 2 {
        return None;
    }

    let parent_name = file_path
        .parent()
        .and_then(|p| p.file_name())
        .and_then(|n| n.to_str())
        .unwrap_or("");
    let grandparent_name = file_path
        .parent()
        .and_then(|p| p.parent())
        .and_then(|p| p.file_name())
        .and_then(|n| n.to_str())
        .unwrap_or("");

    let target_dir = if parsed.is_series || parsed.season.is_some() || parsed.episode.is_some() {
        let season_num = parsed.season.unwrap_or(1);
        let season_folder = format!("Season {season_num:02}");
        if parent_name.eq_ignore_ascii_case(&season_folder)
            && grandparent_name.eq_ignore_ascii_case(&title)
        {
            return None;
        }
        base_dir.join("TV").join(&title).join(season_folder)
    } else {
        let movie_folder = match parsed.year {
            Some(y) => format!("{title} ({y})"),
            None => title.clone(),
        };
        if parent_name.eq_ignore_ascii_case(&movie_folder)
            || parent_name.eq_ignore_ascii_case(&title)
        {
            return None;
        }
        base_dir.join("Movies").join(movie_folder)
    };

    let dest = target_dir.join(file_name);
    if dest == file_path {
        None
    } else {
        Some(dest)
    }
}

fn is_newer_semver(current: &str, latest: &str) -> bool {
    let parse = |s: &str| -> Vec<u64> {
        s.split(['.', '-', '+'])
            .take(3)
            .map(|p| p.parse::<u64>().unwrap_or(0))
            .collect()
    };
    let c = parse(current);
    let l = parse(latest);
    for i in 0..3 {
        let cv = *c.get(i).unwrap_or(&0);
        let lv = *l.get(i).unwrap_or(&0);
        if lv > cv {
            return true;
        }
        if lv < cv {
            return false;
        }
    }
    false
}

/// Identifies tracker promotional/junk files bundled in torrents (e.g. `YIFYStatus.com.txt`,
/// `www.YTS.MX.jpg`, `RARBG.txt`, `RARBG_DO_NOT_MIRROR.exe`, `.nfo`, `.url`, tiny promo banners,
/// and short `sample` video clips). Never flags actual movie/TV/anime/game files or integrity
/// verification/checksum files (`.md5`, `.sfv`, `.sha1`, `.sha256`, `.sha512`, `.par2`, `.crc`,
/// `SHA256SUMS.txt`, etc.).
pub fn is_torrent_junk_file(name: &str, size: u64) -> bool {
    let lower = name.trim().to_lowercase();
    let base = lower.rsplit(['/', '\\']).next().unwrap_or(&lower);
    let ext = base
        .rsplit_once('.')
        .map(|(_, e)| e)
        .unwrap_or("");

    // Never skip verification / checksum / hash / parity files!
    if matches!(
        ext,
        "md5"
            | "sfv"
            | "sha1"
            | "sha256"
            | "sha512"
            | "sha3"
            | "b2sum"
            | "blake2"
            | "blake3"
            | "crc"
            | "crc32"
            | "par"
            | "par2"
            | "sig"
            | "asc"
            | "cksum"
    ) {
        return false;
    }

    // Protect checksum manifests even when named *.txt or placed under an MD5/checksums folder
    if base.contains("checksum")
        || base.contains("md5sum")
        || base.contains("sha1sum")
        || base.contains("sha256sum")
        || base.contains("sha512sum")
        || base.contains("b2sum")
        || lower.contains("/md5/")
        || lower.contains("\\md5\\")
        || lower.starts_with("md5/")
        || lower.starts_with("md5\\")
        || lower.contains("/checksums/")
        || lower.contains("\\checksums\\")
    {
        return false;
    }

    // Explicit tracker decoy executables / info files
    if base.contains("rarbg_do_not_mirror")
        || base.starts_with("yifystatus")
        || base.starts_with("www.yts.")
        || base == "readme.txt"
    {
        return true;
    }

    // Tracker promotional text / web shortcuts bundled next to media or games
    if matches!(
        ext,
        "txt" | "nfo" | "url" | "lnk" | "website" | "html" | "htm" | "torrent"
    ) {
        return true;
    }

    // Small promo cover banners / thumbnails (< 5 MB)
    if matches!(ext, "jpg" | "jpeg" | "png" | "gif" | "bmp" | "webp") && size < 5 * 1024 * 1024 {
        return true;
    }

    // Short video sample clips (< 150 MB)
    if matches!(ext, "mkv" | "mp4" | "avi" | "mov" | "m4v" | "wmv" | "ts")
        && (base.contains("sample.")
            || base.starts_with("sample")
            || lower.contains("/sample/")
            || lower.contains("\\sample\\"))
        && size < 150 * 1024 * 1024
    {
        return true;
    }

    false
}

/// Returns non-junk content files from a torrent; falls back to all files if every file matched junk
/// (e.g. an intentional `.txt` ebook or image-only archive).
pub fn filter_real_torrent_files(files: &[CloudFile]) -> Vec<&CloudFile> {
    let real: Vec<&CloudFile> = files
        .iter()
        .filter(|f| !is_torrent_junk_file(&f.short_name, f.size) && !is_torrent_junk_file(&f.name, f.size))
        .collect();
    if real.is_empty() {
        files.iter().collect()
    } else {
        real
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{build_magnet_uri, extract_info_hash, DownloadStatus};
    use crate::search::{parse_human_size, torznab::parse_torznab_xml};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    #[test]
    fn test_filter_real_torrent_files_keeps_verification_files_and_filters_promo_junk() {
        let mk = |id: &str, name: &str, size: u64| CloudFile {
            id: id.into(),
            name: name.into(),
            short_name: name.rsplit('/').next().unwrap_or(name).into(),
            size,
            direct_link: None,
            md5: None,
        };
        let archive_pack = vec![
            mk("0", "OpenArchive-Pack/part-01.bin", 72_000_000_000),
            mk("1", "OpenArchive-Pack/part-02.bin", 47_000_000_000),
            mk("2", "OpenArchive-Pack/part-03.bin", 20_000_000_000),
            mk("3", "OpenArchive-Pack/part-04.bin", 7_000_000_000),
            mk("4", "OpenArchive-Pack/part-05.bin", 412_000_000),
            mk("5", "OpenArchive-Pack/part-06.bin", 2_200_000),
            mk("6", "OpenArchive-Pack/setup.exe", 7_020_000),
            mk("7", "OpenArchive-Pack/Verify BIN files before installation.bat", 69),
            mk("8", "OpenArchive-Pack/MD5/pack-bins.md5", 390),
            mk("9", "OpenArchive-Pack/MD5/QuickSFV.EXE", 101_000),
            mk("10", "OpenArchive-Pack/MD5/QuickSFV.ini", 155),
        ];
        let kept = filter_real_torrent_files(&archive_pack);
        assert_eq!(kept.len(), 11, "ALL 11 archive pack files including MD5/pack-bins.md5 must be kept!");
        assert!(kept.iter().any(|f| f.id == "8" && f.short_name == "pack-bins.md5"));

        // Additional checksum/verification formats must NEVER be flagged as junk
        for safe_name in [
            "release.sfv",
            "SHA256SUMS",
            "SHA256SUMS.txt",
            "checksums.txt",
            "game.sha256",
            "game.sha1",
            "game.sha512",
            "archive.par2",
            "MD5/notes.txt",
        ] {
            assert!(
                !is_torrent_junk_file(safe_name, 512),
                "Verification file '{safe_name}' must NOT be classified as junk!"
            );
        }

        // Real tracker promotional decoys are still filtered
        for junk_name in [
            "RARBG_DO_NOT_MIRROR.exe",
            "YIFYStatus.com.txt",
            "www.YTS.MX.jpg",
            "Torrent Downloaded From ExtraTorrent.txt",
            "release.nfo",
            "Sample/movie.sample.mkv",
        ] {
            assert!(
                is_torrent_junk_file(junk_name, 50_000),
                "Expected tracker promo file '{junk_name}' to be classified as junk"
            );
        }
    }

    #[test]
    fn test_hash_and_human_size_parsing() {
        let hash = "2c6b6858d61da9543d4231a71db4b1c9264b0685";
        let magnet = build_magnet_uri(hash, "Ubuntu ISO");
        assert_eq!(extract_info_hash(&magnet).as_deref(), Some(hash));
        assert!(parse_human_size("1.5 GiB") > 1_500_000_000);
        assert_eq!(parse_human_size("512 KiB"), 512 * 1024);
    }

    #[test]
    fn test_torznab_xml_parsing() {
        let tz_xml = r#"<rss xmlns:torznab="http://torznab.com/schemas/2015/feed"><channel><item>
            <title>Ubuntu 26.04 LTS</title>
            <size>2097152</size>
            <torznab:attr name="infohash" value="DAFC8C076CA2F3ED376EEAE7C76A0D6BE2415C45" />
            <torznab:attr name="seeders" value="99" />
            <torznab:attr name="peers" value="120" />
        </item></channel></rss>"#;

        let tz_items = parse_torznab_xml(tz_xml, "Prowlarr", "torznab:1");
        assert_eq!(tz_items.len(), 1);
        assert_eq!(tz_items[0].seeders, 99);
        assert_eq!(tz_items[0].leechers, 21);
        assert_eq!(tz_items[0].size, 2097152);
    }

    #[tokio::test]
    async fn test_multi_connection_segmented_download_integrity() {
        // Prepare 2.5 MiB deterministic payload so 4 parallel range segments run!
        let payload: Vec<u8> = (0..(2_500_000usize))
            .map(|i| ((i * 31 + 17) % 251) as u8)
            .collect();
        let payload_arc = Arc::new(payload.clone());

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        tokio::spawn(async move {
            loop {
                let Ok((mut socket, _)) = listener.accept().await else {
                    break;
                };
                let data = payload_arc.clone();
                tokio::spawn(async move {
                    let mut buf = vec![0u8; 4096];
                    let n = socket.read(&mut buf).await.unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..n]);
                    let first_line = req.lines().next().unwrap_or("");
                    let is_head = first_line.starts_with("HEAD ");

                    let mut range_bounds: Option<(usize, usize)> = None;
                    for line in req.lines() {
                        if let Some(val) = line.to_lowercase().strip_prefix("range: bytes=") {
                            let parts: Vec<&str> = val.trim().split('-').collect();
                            if parts.len() == 2 {
                                let start: usize = parts[0].parse().unwrap_or(0);
                                let end: usize = parts[1]
                                    .parse()
                                    .unwrap_or(data.len() - 1)
                                    .min(data.len() - 1);
                                range_bounds = Some((start, end));
                            }
                        }
                    }

                    if is_head {
                        let resp = format!(
                            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nAccept-Ranges: bytes\r\nConnection: close\r\n\r\n",
                            data.len()
                        );
                        let _ = socket.write_all(resp.as_bytes()).await;
                    } else if let Some((s, e)) = range_bounds {
                        let slice = &data[s..=e];
                        let header = format!(
                            "HTTP/1.1 206 Partial Content\r\nContent-Length: {}\r\nContent-Range: bytes {}-{}/{}\r\nAccept-Ranges: bytes\r\nConnection: close\r\n\r\n",
                            slice.len(),
                            s,
                            e,
                            data.len()
                        );
                        let _ = socket.write_all(header.as_bytes()).await;
                        let _ = socket.write_all(slice).await;
                    } else {
                        let header = format!(
                            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nAccept-Ranges: bytes\r\nConnection: close\r\n\r\n",
                            data.len()
                        );
                        let _ = socket.write_all(header.as_bytes()).await;
                        let _ = socket.write_all(&data).await;
                    }
                });
            }
        });

        let tmp = tempfile::tempdir().unwrap();
        let db_path = tmp.path().join("test.db");
        let engine = AppEngine::initialize(&db_path).unwrap();

        let task = engine
            .enqueue_direct_download(
                format!("http://{addr}/test-movie.mkv"),
                Some("test-movie.mkv".into()),
                Some(tmp.path().to_string_lossy().to_string()),
                Some(4),
            )
            .await
            .unwrap();

        // Wait up to 10s for completion
        for _ in 0..100 {
            let snap = engine.get_downloads_snapshot().await;
            if let Some(t) = snap.tasks.iter().find(|t| t.id == task.id) {
                if t.status == DownloadStatus::Completed {
                    assert!(t.segments.len() >= 4);
                    let disk_bytes = std::fs::read(&t.file_path).unwrap();
                    assert_eq!(disk_bytes.len(), payload.len());
                    assert_eq!(disk_bytes, payload);
                    // Verify Delete from Device removes BOTH the download entry AND the file on disk
                    let file_path = t.file_path.clone();
                    engine.remove_download(&t.id, true).await.unwrap();
                    assert!(!Path::new(&file_path).exists(), "Expected file deleted from disk");
                    assert!(engine.get_downloads_snapshot().await.tasks.is_empty());
                    return;
                }
                if t.status == DownloadStatus::Failed {
                    panic!("Download failed: {:?}", t.error);
                }
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }

        panic!("Multi-connection download timed out");
    }

    #[tokio::test]
    async fn test_storage_settings_and_custom_indexers_roundtrip() {
        let tmp = tempfile::tempdir().unwrap();
        let db_path = tmp.path().join("state.db");
        let engine = AppEngine::initialize(&db_path).unwrap();

        let mut s = engine.get_settings().unwrap();
        s.connections_per_download = 16;
        s.max_concurrent_downloads = 4;
        s.speed_limit_kbps = 25_000;
        engine.update_settings(s).await.unwrap();

        let idx = engine
            .save_custom_indexer(
                None,
                "Local Prowlarr".into(),
                "http://localhost:9696/1/api".into(),
                "secret-key".into(),
                true,
            )
            .unwrap();

        // Re-open DB from disk to verify true persistence across restarts
        let engine2 = AppEngine::initialize(&db_path).unwrap();
        let loaded = engine2.get_settings().unwrap();
        assert_eq!(loaded.connections_per_download, 16);
        assert_eq!(loaded.max_concurrent_downloads, 4);
        assert_eq!(loaded.speed_limit_kbps, 25_000);

        let engines = engine2.list_search_engines().unwrap();
        assert!(engines.iter().any(|e| e.id == format!("torznab:{}", idx.id)));

        // Verify search history persistence + dedup + remove + clear
        let s1 = engine2.remember_search_query("The Batman").await.unwrap();
        assert_eq!(s1.recent_searches, vec!["The Batman"]);
        let s2 = engine2.remember_search_query("Frieren").await.unwrap();
        assert_eq!(s2.recent_searches, vec!["Frieren", "The Batman"]);
        let s3 = engine2.remember_search_query("the batman").await.unwrap();
        assert_eq!(s3.recent_searches, vec!["the batman", "Frieren"]);
        let s4 = engine2.remove_recent_search("Frieren").await.unwrap();
        assert_eq!(s4.recent_searches, vec!["the batman"]);
        let s5 = engine2.clear_recent_searches().await.unwrap();
        assert!(s5.recent_searches.is_empty());

        // Verify semver comparison helper
        assert!(is_newer_semver("0.4.4", "0.5.0"));
        assert!(is_newer_semver("0.5.0", "1.0.0"));
        assert!(!is_newer_semver("0.5.0", "0.5.0"));
        assert!(!is_newer_semver("0.5.0", "0.4.9"));
    }

    #[tokio::test]
    async fn test_live_multi_engine_torrent_search() {
        let tmp = tempfile::tempdir().unwrap();
        let engine = AppEngine::initialize(&tmp.path().join("search.db")).unwrap();
        let res = engine
            .search_torrents("ubuntu".into(), SearchCategory::All, None, Some(false))
            .await
            .unwrap();
        assert!(
            !res.results.is_empty(),
            "Expected live search results from built-in public indexers; statuses: {:?}",
            res.provider_statuses
        );
        // Ensure deduplication kept unique hashes
        let mut hashes = std::collections::HashSet::new();
        for item in &res.results {
            if item.info_hash.len() == 40 {
                assert!(hashes.insert(item.info_hash.clone()));
            }
            assert!(item.magnet.starts_with("magnet:?xt=urn:btih:"));
        }
    }

    #[test]
    fn test_category_normalization_and_language_detection() {
        use crate::search::{detect_languages, normalize_category};

        // Games must NEVER show Anime; TV must NEVER show Books
        assert_eq!(
            normalize_category("Anime", "OpenArena Indie Game GOG", "torznab:1"),
            "Games"
        );
        assert_eq!(
            normalize_category(
                "Books",
                "Documentary Series (2024) Season 1-2 S01-S02 (1080p BluRay x265)",
                "torznab:1"
            ),
            "TV"
        );
        assert_eq!(
            normalize_category("Other", "Public Domain Classics ePUB", "torznab:1"),
            "Books"
        );
        assert_eq!(
            normalize_category("General", "Anime Short Collection (1080p) MSubs", "torznab:1"),
            "Anime"
        );
        assert_eq!(
            normalize_category("Other", "Ubuntu-26.04-desktop-amd64.iso", "linuxtracker"),
            "Software"
        );

        // Language detection with strict word boundaries
        let l1 = detect_languages("Dune.Part.Two.2024.1080p.WEB-DL.ENG.ARA.Subs-GRP");
        assert!(l1.contains(&"ENG".to_string()));
        assert!(l1.contains(&"ARA".to_string()));

        let l2 = detect_languages("Frieren 1080p [Japanese] MSubs DUAL-AUDIO");
        assert!(l2.contains(&"JPN".to_string()));
        assert!(l2.contains(&"MULTI".to_string()));
        assert!(l2.contains(&"DUAL".to_string()));

        // Must NOT falsely match "ara" inside "Avatar" or "Character"
        let l3 = detect_languages("Avatar.2009.Character.Featurette.1080p.BluRay");
        assert!(!l3.contains(&"ARA".to_string()));
    }

    #[test]
    fn test_linuxtracker_parser() {
        use crate::search::linuxtracker::parse_linuxtracker_html;

        let lx_html = r#"<tr>
            <td class="torrent-name-cell">
              <a class="torrent-name" href="/torrents/e8cbdb334ffaa758d79ec634797b8c8b160a19d6/">Ubuntu-26.04-x86_64</a>
            </td>
            <td class="numeric muted-cell">516.5 MB</td>
            <td class="numeric seeds stat-stack"><strong>4</strong><small>+149 ext</small></td>
            <td class="numeric leeches stat-stack"><strong>0</strong><small>+2 ext</small></td>
        </tr>"#;
        let lx_items = parse_linuxtracker_html(lx_html);
        assert_eq!(lx_items.len(), 1);
        assert_eq!(lx_items[0].seeders, 153);
        assert_eq!(lx_items[0].leechers, 2);
        assert!(lx_items[0].size > 500_000_000);
    }

    #[test]
    fn test_subtitle_parser_encoding_and_autosync() {
        use crate::subtitles::parser::parse_video_filename;
        use crate::subtitles::providers::decode_subtitle_bytes;
        use crate::subtitles::sync::{
            apply_time_transform, compute_best_alignment, parse_srt_cues, CueSpan,
        };

        let m1 = parse_video_filename("Dune.Part.Two.2024.2160p.WEB-DL.x265.mkv");
        assert_eq!(m1.clean_title, "Dune Part Two");
        assert_eq!(m1.year, Some(2024));
        assert!(!m1.is_series);

        let m2 = parse_video_filename("[SubsPlease] Frieren - 05 (1080p) [ABC123].mkv");
        assert_eq!(m2.clean_title, "Frieren");
        assert_eq!(m2.episode, Some(5));
        assert!(m2.is_anime);
        assert!(m2.is_series);

        let m3 = parse_video_filename("Breaking.Bad.S02E03.1080p.BluRay.x264-ROVERS.mkv");
        assert_eq!(m3.clean_title, "Breaking Bad");
        assert_eq!(m3.season, Some(2));
        assert_eq!(m3.episode, Some(3));

        // Windows-1256 Arabic decoding -> clean UTF-8
        let (cp1256_bytes, _, _) = encoding_rs::WINDOWS_1256.encode("مرحبا بالعالم");
        assert_eq!(decode_subtitle_bytes(&cp1256_bytes, "ar"), "مرحبا بالعالم");

        // Pure-Rust Nuvio-style AutoSync test: shift candidate by -3.75s, verify solver recovers +3.75s!
        let mut ref_cues = Vec::new();
        let mut shifted_srt = String::new();
        for i in 0..40 {
            let start = 10_000 + i * 7_500;
            let end = start + 2_400;
            ref_cues.push(CueSpan {
                start_ms: start,
                end_ms: end,
            });
            // Shifted candidate is 3750ms early (needs +3750ms shift to match reference)
            let cs = start - 3750;
            let ce = end - 3750;
            let fmt = |ms: i64| {
                format!(
                    "{:02}:{:02}:{:02},{:03}",
                    ms / 3_600_000,
                    (ms % 3_600_000) / 60_000,
                    (ms % 60_000) / 1000,
                    ms % 1000
                )
            };
            shifted_srt.push_str(&format!(
                "{}\n{} --> {}\nمرحبا سطر {}\n\n",
                i + 1,
                fmt(cs),
                fmt(ce),
                i + 1
            ));
        }

        let cand_cues = parse_srt_cues(&shifted_srt);
        let outcome = compute_best_alignment(&ref_cues, &cand_cues);
        assert!(outcome.applied, "Expected AutoSync to trigger: {outcome:?}");
        assert!(
            (outcome.offset_ms - 3750).abs() <= 40,
            "Expected ~+3750ms shift, got {}ms",
            outcome.offset_ms
        );

        let fixed_srt = apply_time_transform(&shifted_srt, "srt", outcome.scale, outcome.offset_ms);
        let fixed_cues = parse_srt_cues(&fixed_srt);
        assert!((fixed_cues[0].start_ms - ref_cues[0].start_ms).abs() <= 40);
        assert!(fixed_srt.contains("مرحبا سطر 1"));

        // Safety guard: already-synced subtitle must NEVER be shifted!
        let already_ok = compute_best_alignment(&ref_cues, &ref_cues);
        assert!(
            !already_ok.applied,
            "Already-synced subtitle must NEVER be modified: {already_ok:?}"
        );

        // Safety guard: completely unrelated timing must NEVER produce a crazy shift!
        let unrelated_cues: Vec<CueSpan> = (0..40)
            .map(|i| CueSpan {
                start_ms: 500_000 + i * 11_300,
                end_ms: 500_000 + i * 11_300 + 1_100,
            })
            .collect();
        let rejected = compute_best_alignment(&ref_cues, &unrelated_cues);
        assert!(
            !rejected.applied,
            "Unrelated timing must be rejected, not shifted wildly: {rejected:?}"
        );
    }

    #[tokio::test]
    async fn test_live_fetch_3_arabic_subtitles_for_movie() {
        let tmp = tempfile::tempdir().unwrap();
        let video_path = tmp
            .path()
            .join("Dune.Part.Two.2024.1080p.WEB-DL.x265.mkv");
        // Write 256 KiB placeholder video so OS hash computation also runs cleanly
        std::fs::write(&video_path, vec![0x42u8; 256 * 1024]).unwrap();

        let engine = AppEngine::initialize(&tmp.path().join("sub_test.db")).unwrap();
        let mut settings = engine.get_settings().unwrap();
        settings.subtitle_languages = vec!["ar".to_string()];
        settings.subtitles_per_language = 3;
        settings.auto_sync_subtitles = true;
        engine.update_settings(settings).await.unwrap();

        let report = engine
            .fetch_subtitles_for_file(video_path.to_string_lossy().to_string(), None)
            .await
            .unwrap();

        assert_eq!(report.imdb_id.as_deref(), Some("tt15239678"));
        assert!(
            report.downloaded.len() >= 3,
            "Expected at least 3 Arabic subtitles saved, got {}: {:?}",
            report.downloaded.len(),
            report
        );
        // Verify exact instant-load filenames in the exact same folder as the video
        assert!(tmp
            .path()
            .join("Dune.Part.Two.2024.1080p.WEB-DL.x265.ar.srt")
            .exists());
        assert!(tmp
            .path()
            .join("Dune.Part.Two.2024.1080p.WEB-DL.x265.ar.2.srt")
            .exists());
        assert!(tmp
            .path()
            .join("Dune.Part.Two.2024.1080p.WEB-DL.x265.ar.3.srt")
            .exists());
    }

    #[tokio::test]
    async fn test_consensus_autosync_backup_restore_and_junk_filter() {
        use crate::subtitles::sync::parse_srt_cues;

        let tmp = tempfile::tempdir().unwrap();
        let engine = AppEngine::initialize(&tmp.path().join("sync_test.db")).unwrap();

        // 1. Test remembered save directories persistence + dedup + removal
        let initial_len = engine.get_settings().unwrap().recent_download_dirs.len();
        let s1 = engine.remember_save_dir("D:\\Movies").await.unwrap();
        assert_eq!(s1.recent_download_dirs.first().map(|s| s.as_str()), Some("D:\\Movies"));
        let s2 = engine.remember_save_dir("E:\\Anime").await.unwrap();
        assert_eq!(s2.recent_download_dirs[0], "E:\\Anime");
        assert_eq!(s2.recent_download_dirs[1], "D:\\Movies");
        let s3 = engine.remember_save_dir("d:\\movies").await.unwrap();
        assert_eq!(s3.recent_download_dirs[0], "d:\\movies");
        assert_eq!(s3.recent_download_dirs.len(), initial_len + 2);
        let s4 = engine.remove_recent_save_dir("E:\\Anime").await.unwrap();
        assert_eq!(s4.recent_download_dirs.len(), initial_len + 1);

        // 2. Test YTS / tracker junk file filtering
        let yts_files = vec![
            CloudFile {
                id: "1".into(),
                name: "The.Batman.2022/The.Batman.2022.1080p.WEBRip-[YTS.MX].mp4".into(),
                short_name: "The.Batman.2022.1080p.WEBRip-[YTS.MX].mp4".into(),
                size: 3_500_000_000,
                direct_link: None,
                md5: None,
            },
            CloudFile {
                id: "2".into(),
                name: "The.Batman.2022/www.YTS.MX.jpg".into(),
                short_name: "www.YTS.MX.jpg".into(),
                size: 52_000,
                direct_link: None,
                md5: None,
            },
            CloudFile {
                id: "3".into(),
                name: "The.Batman.2022/YIFYStatus.com.txt".into(),
                short_name: "YIFYStatus.com.txt".into(),
                size: 358,
                direct_link: None,
                md5: None,
            },
        ];
        let real = filter_real_torrent_files(&yts_files);
        assert_eq!(real.len(), 1);
        assert_eq!(real[0].id, "1");

        // 3. Test Consensus AutoSync: 2 good subs + 1 bad sub (-4.2s early)
        // Must leave BOTH good subs untouched AND fix ONLY the bad sub!
        let video_path = tmp.path().join("The.Batman.2022.1080p.WEBRip.mp4");
        std::fs::write(&video_path, b"mp4-placeholder").unwrap();

        let fmt = |ms: i64| {
            format!(
                "{:02}:{:02}:{:02},{:03}",
                ms / 3_600_000,
                (ms % 3_600_000) / 60_000,
                (ms % 60_000) / 1000,
                ms % 1000
            )
        };
        let make_srt = |shift_ms: i64, jitter_ms: i64| {
            let mut s = String::new();
            for i in 0..35i64 {
                let base = 15_000 + i * 8_300 + ((i * 7) % 3) * 1_100;
                let st = (base + shift_ms + if i % 2 == 0 { jitter_ms } else { 0 }).max(0);
                let en = st + 2_200;
                s.push_str(&format!(
                    "{}\n{} --> {}\nترجمة اختبار {}\n\n",
                    i + 1,
                    fmt(st),
                    fmt(en),
                    i + 1
                ));
            }
            s
        };

        let sub1 = tmp.path().join("The.Batman.2022.1080p.WEBRip.ar.srt");
        let sub2 = tmp.path().join("The.Batman.2022.1080p.WEBRip.ar.2.srt");
        let sub3 = tmp.path().join("The.Batman.2022.1080p.WEBRip.ar.3.srt");
        std::fs::write(&sub1, make_srt(0, 0)).unwrap();
        std::fs::write(&sub2, make_srt(0, 40)).unwrap();
        std::fs::write(&sub3, make_srt(-4200, 0)).unwrap();

        let report = engine
            .resync_video_subtitles(video_path.to_string_lossy().to_string(), None)
            .await
            .unwrap();
        assert!(
            report
                .reference_source
                .as_deref()
                .unwrap_or("")
                .contains("Release consensus"),
            "Expected consensus ref, got: {:?}",
            report
        );

        let r1 = report.downloaded.iter().find(|r| r.file_name.ends_with(".ar.srt")).unwrap();
        let r2 = report.downloaded.iter().find(|r| r.file_name.ends_with(".ar.2.srt")).unwrap();
        let r3 = report.downloaded.iter().find(|r| r.file_name.ends_with(".ar.3.srt")).unwrap();
        assert!(!r1.synced, "Good sub 1 must NOT be broken: {r1:?}");
        assert!(!r2.synced, "Good sub 2 must NOT be broken: {r2:?}");
        assert!(r3.synced, "Out-of-sync sub 3 MUST be fixed: {r3:?}");
        assert!(
            (r3.sync_offset_ms - 4200).abs() <= 60,
            "Expected ~+4200ms fix on sub 3, got {}ms",
            r3.sync_offset_ms
        );

        // 4. Verify backup exists for shifted sub 3 and Restore Original restores -4200ms original
        let listed = engine
            .list_video_subtitles(video_path.to_string_lossy().to_string())
            .unwrap();
        let info3 = listed.iter().find(|i| i.file_name.ends_with(".ar.3.srt")).unwrap();
        assert!(info3.has_backup, "Expected automatic backup for shifted sub 3");

        engine
            .restore_subtitle_backup(sub3.to_string_lossy().to_string())
            .unwrap();
        let restored_cues = parse_srt_cues(&std::fs::read_to_string(&sub3).unwrap());
        assert_eq!(restored_cues[0].start_ms, 15_000 - 4200);

        // 5. Verify manual "Sync others to this" (sync_subtitles_to_reference) fixes sub 3 cleanly
        let manual_report = engine
            .sync_subtitles_to_reference(
                video_path.to_string_lossy().to_string(),
                sub1.to_string_lossy().to_string(),
                None,
            )
            .await
            .unwrap();
        let m3 = manual_report
            .downloaded
            .iter()
            .find(|r| r.file_name.ends_with(".ar.3.srt"))
            .unwrap();
        assert!(m3.synced);
        assert!((m3.sync_offset_ms - 4200).abs() <= 60);

        // 6. Verify manual nudge (+500ms)
        let before_nudge = parse_srt_cues(&std::fs::read_to_string(&sub3).unwrap())[0].start_ms;
        engine
            .nudge_subtitle_file(sub3.to_string_lossy().to_string(), 500)
            .unwrap();
        let after_nudge = parse_srt_cues(&std::fs::read_to_string(&sub3).unwrap())[0].start_ms;
        assert_eq!(after_nudge, before_nudge + 500);

        // 7. Verify tag-stripped subtitle deduplication catches re-uploads with different ASS/HTML styling
        let dup_a = "1\n00:00:01,000 --> 00:00:05,000\n|| ترجمة علي ||\n\n2\n00:01:00,000 --> 00:01:03,000\nمرحبا بكم في مدينة جوثام الليلة المظلمة جدا جدا جدا جدا جدا جدا جدا جدا جدا جدا جدا جدا جدا جدا جدا جدا جدا جدا جدا جدا\n";
        let dup_b = "1\n00:00:02,000 --> 00:00:06,000\n{\\3c&H00C5D2&}ترجمة علي\n\n2\n00:01:01,000 --> 00:01:04,000\n<i>مرحبا بكم في مدينة جوثام الليلة المظلمة جدا جدا جدا جدا جدا جدا جدا جدا جدا جدا جدا جدا جدا جدا جدا جدا جدا جدا جدا جدا</i>\n";
        assert_eq!(
            crate::subtitles::simple_content_fingerprint(dup_a),
            crate::subtitles::simple_content_fingerprint(dup_b),
            "Re-uploads differing only in ASS/HTML tags & timestamps must deduplicate"
        );
    }

    #[test]
    fn test_hdr_and_dolby_media_tag_detection() {
        use crate::search::detect_media_tags;

        let t1 = detect_media_tags(
            "Sample.Film.2024.2160p.UHD.BluRay.REMUX.DV.HDR10+.TrueHD.7.1.Atmos",
            "Movies",
        );
        assert!(t1.contains(&"Dolby Vision".to_string()), "got {t1:?}");
        assert!(t1.contains(&"HDR10+".to_string()), "got {t1:?}");
        assert!(t1.contains(&"Dolby Atmos".to_string()), "got {t1:?}");
        assert!(t1.contains(&"4K".to_string()), "got {t1:?}");
        assert!(t1.contains(&"REMUX".to_string()), "got {t1:?}");
        assert!(!t1.contains(&"HDR".to_string()), "HDR10+ must not duplicate HDR: {t1:?}");

        let t2 = detect_media_tags(
            "The.Batman.2022.2160p.IMAX.WEB-DL.DDP5.1.Atmos.DoVi.HDR10.H.265",
            "Movies",
        );
        assert!(t2.contains(&"Dolby Vision".to_string()), "got {t2:?}");
        assert!(t2.contains(&"HDR10".to_string()), "got {t2:?}");
        assert!(t2.contains(&"Dolby Atmos".to_string()), "got {t2:?}");
        assert!(t2.contains(&"IMAX".to_string()), "got {t2:?}");

        let t3 = detect_media_tags(
            "[Judas] Sousou no Frieren - S01 (1080p) [10bit] [HDR]",
            "Anime",
        );
        assert!(t3.contains(&"HDR".to_string()), "got {t3:?}");
        assert!(t3.contains(&"10-bit".to_string()), "got {t3:?}");

        let t4 = detect_media_tags("Breaking.Bad.S01E01.1080p.WEB-DL.DDP5.1.x265", "TV");
        assert!(t4.contains(&"Dolby DD+".to_string()), "got {t4:?}");

        // Must NEVER falsely match DVDRip / DVD as Dolby Vision!
        let dvd = detect_media_tags("Classic.Movie.1999.DVDRip.XviD-GRP", "Movies");
        assert!(
            !dvd.contains(&"Dolby Vision".to_string()) && !dvd.contains(&"HDR".to_string()),
            "DVDRip must NOT trigger Dolby Vision/HDR: {dvd:?}"
        );

        // Games must NOT receive movie HDR/Dolby badges
        let game = detect_media_tags("OpenArena HDR Edition PC Game", "Games");
        assert!(game.is_empty(), "Games must not get video badges: {game:?}");

        // 2160p HEVC UHD Blu-ray Remux implies HDR unless explicitly tagged SDR
        let fgt = detect_media_tags(
            "The.Batman.2022.2160p.BluRay.REMUX.HEVC.DTS-HD.MA.TrueHD.7.1.Atmos-FGT",
            "Movies",
        );
        assert!(fgt.contains(&"HDR".to_string()), "2160p UHD Remux should tag HDR: {fgt:?}");
        assert!(fgt.contains(&"4K".to_string()), "got {fgt:?}");
        assert!(fgt.contains(&"REMUX".to_string()), "got {fgt:?}");

        let sdr = detect_media_tags(
            "Classic.2022.2160p.BluRay.REMUX.HEVC.SDR-GRP",
            "Movies",
        );
        assert!(!sdr.contains(&"HDR".to_string()), "Explicit SDR must not tag HDR: {sdr:?}");
    }

    #[tokio::test]
    async fn test_mdm_style_pause_resume_stop_all_and_app_restart_never_restarts_from_zero() {
        use crate::downloader::state::{meta_file_path, part_file_path, ResumeState};
        use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

        // 4 MiB deterministic payload served in throttled chunks by a local server that
        // INTENTIONALLY OMITS `Accept-Ranges` on HEAD (the exact CDN quirk that broke old resume!)
        let payload: Vec<u8> = (0..(4 * 1024 * 1024usize))
            .map(|i| ((i * 53 + 19) % 251) as u8)
            .collect();
        let payload_arc = Arc::new(std::sync::RwLock::new(payload.clone()));
        let bytes_served = Arc::new(AtomicU64::new(0));
        let corrupt_mode = Arc::new(AtomicBool::new(false));

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let srv_data = payload_arc.clone();
        let srv_counter = bytes_served.clone();
        let srv_corrupt = corrupt_mode.clone();
        tokio::spawn(async move {
            loop {
                let Ok((mut socket, _)) = listener.accept().await else {
                    break;
                };
                let data_lock = srv_data.clone();
                let counter = srv_counter.clone();
                let corrupt = srv_corrupt.clone();
                tokio::spawn(async move {
                    let mut buf = vec![0u8; 4096];
                    let n = socket.read(&mut buf).await.unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..n]);
                    let first_line = req.lines().next().unwrap_or("");
                    let is_head = first_line.starts_with("HEAD ");

                    let data = data_lock.read().unwrap().clone();
                    let mut range_bounds: Option<(usize, usize)> = None;
                    for line in req.lines() {
                        if let Some(val) = line.to_lowercase().strip_prefix("range: bytes=") {
                            let parts: Vec<&str> = val.trim().split('-').collect();
                            if parts.len() == 2 {
                                let start: usize = parts[0].parse().unwrap_or(0);
                                let end: usize = parts[1]
                                    .parse()
                                    .unwrap_or(data.len() - 1)
                                    .min(data.len() - 1);
                                range_bounds = Some((start, end));
                            }
                        }
                    }

                    if is_head {
                        // Deliberately omit `Accept-Ranges` to verify Range-first probe works!
                        let resp = format!(
                            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            data.len()
                        );
                        let _ = socket.write_all(resp.as_bytes()).await;
                    } else if let Some((s, e)) = range_bounds {
                        let mut slice = data[s..=e].to_vec();
                        if corrupt.load(Ordering::Relaxed) && !slice.is_empty() {
                            // Flip first byte of overlap to test MDM 64-byte overlap protection!
                            slice[0] ^= 0xFF;
                        }
                        let header = format!(
                            "HTTP/1.1 206 Partial Content\r\nContent-Length: {}\r\nContent-Range: bytes {}-{}/{}\r\nETag: \"mdm-test-v1\"\r\nConnection: close\r\n\r\n",
                            slice.len(),
                            s,
                            e,
                            data.len()
                        );
                        if socket.write_all(header.as_bytes()).await.is_err() {
                            return;
                        }
                        // Stream in 16 KiB chunks with 25ms delay (~2.5 MiB/s across 4 workers)
                        // so pause/resume tests reliably catch mid-transfer checkpoints
                        for chunk in slice.chunks(16 * 1024) {
                            if socket.write_all(chunk).await.is_err() {
                                break;
                            }
                            counter.fetch_add(chunk.len() as u64, Ordering::Relaxed);
                            tokio::time::sleep(Duration::from_millis(25)).await;
                        }
                    } else {
                        let header = format!(
                            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            data.len()
                        );
                        let _ = socket.write_all(header.as_bytes()).await;
                        let _ = socket.write_all(&data).await;
                        counter.fetch_add(data.len() as u64, Ordering::Relaxed);
                    }
                });
            }
        });

        let tmp = tempfile::tempdir().unwrap();
        let db_path = tmp.path().join("resume_test.db");
        let engine = AppEngine::initialize(&db_path).unwrap();
        let mut settings = engine.get_settings().unwrap();
        settings.auto_fetch_subtitles = false;
        engine.update_settings(settings).await.unwrap();

        let task = engine
            .enqueue_direct_download(
                format!("http://{addr}/big-movie.mkv"),
                Some("big-movie.mkv".into()),
                Some(tmp.path().to_string_lossy().to_string()),
                Some(4),
            )
            .await
            .unwrap();

        // 1. Wait until >= 512 KiB downloaded, then PAUSE!
        let mut mid1 = 0u64;
        for _ in 0..80 {
            let snap = engine.get_downloads_snapshot().await;
            if let Some(t) = snap.tasks.iter().find(|t| t.id == task.id) {
                if t.downloaded_bytes >= 512 * 1024 {
                    mid1 = t.downloaded_bytes;
                    break;
                }
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert!(mid1 >= 512 * 1024, "Expected progress before first pause, got {mid1}");

        engine.pause_download(&task.id).await.unwrap();
        let after_pause1 = engine
            .get_downloads_snapshot()
            .await
            .tasks
            .into_iter()
            .find(|t| t.id == task.id)
            .unwrap();
        assert_eq!(after_pause1.status, DownloadStatus::Paused);
        assert!(after_pause1.downloaded_bytes >= mid1);
        assert!(part_file_path(&after_pause1.file_path).exists());
        let saved1 = ResumeState::load(&meta_file_path(&after_pause1.file_path))
            .expect("Expected atomic .debridmeta.json sidecar after pause");
        assert_eq!(saved1.downloaded(), after_pause1.downloaded_bytes);

        // 2. Rapidly RESUME immediately after Pause (tests MDM #1328 settling guarantee!)
        engine.resume_download(&task.id).await.unwrap();

        // Wait until progress advances beyond `after_pause1 + 512 KiB`, then STOP ALL!
        let target_mid2 = (after_pause1.downloaded_bytes + 512 * 1024).min(3_500_000);
        for _ in 0..80 {
            let snap = engine.get_downloads_snapshot().await;
            if let Some(t) = snap.tasks.iter().find(|t| t.id == task.id) {
                assert!(
                    t.downloaded_bytes >= after_pause1.downloaded_bytes,
                    "Progress MUST NEVER drop back toward 0 on resume! was {}, now {}",
                    after_pause1.downloaded_bytes,
                    t.downloaded_bytes
                );
                if t.downloaded_bytes >= target_mid2 {
                    break;
                }
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }

        let stopped_n = engine.pause_all_downloads().await.unwrap();
        assert_eq!(stopped_n, 1);
        let after_pause2 = engine
            .get_downloads_snapshot()
            .await
            .tasks
            .into_iter()
            .find(|t| t.id == task.id)
            .unwrap();
        assert_eq!(after_pause2.status, DownloadStatus::Paused);
        assert!(
            after_pause2.downloaded_bytes > after_pause1.downloaded_bytes
                && after_pause2.downloaded_bytes < payload.len() as u64,
            "Expected mid-file pause 2 between {} and {}, got {}",
            after_pause1.downloaded_bytes,
            payload.len(),
            after_pause2.downloaded_bytes
        );

        // 3. Test MDM 64-byte overlap verification: corrupt remote byte -> resume MUST refuse & preserve `.debridpart`!
        corrupt_mode.store(true, Ordering::Relaxed);
        engine.resume_download(&task.id).await.unwrap();
        let mut saw_overlap_failure = false;
        for _ in 0..80 {
            let snap = engine.get_downloads_snapshot().await;
            if let Some(t) = snap.tasks.iter().find(|t| t.id == task.id) {
                if t.status == DownloadStatus::Failed {
                    let err = t.error.as_deref().unwrap_or("");
                    assert!(
                        err.contains("overlap check failed"),
                        "Expected overlap check failure, got: {err}"
                    );
                    assert!(
                        part_file_path(&t.file_path).exists(),
                        "Overlap failure must preserve .debridpart without deleting it"
                    );
                    saw_overlap_failure = true;
                    break;
                }
                if t.status == DownloadStatus::Completed {
                    panic!("Overlap mismatch should have failed safely, not completed!");
                }
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert!(saw_overlap_failure, "Expected overlap mismatch to fail safely");
        corrupt_mode.store(false, Ordering::Relaxed);

        // 4. Simulate FULL APP RESTART (drop engine, re-initialize from SQLite + disk sidecar!)
        drop(engine);
        let engine2 = AppEngine::initialize(&db_path).unwrap();
        let reloaded = engine2
            .get_downloads_snapshot()
            .await
            .tasks
            .into_iter()
            .find(|t| t.id == task.id)
            .unwrap();
        assert!(
            reloaded.downloaded_bytes >= after_pause2.downloaded_bytes,
            "Reloaded app must preserve exact on-disk progress"
        );

        // 5. Start All after restart and verify exact byte-for-byte completion WITHOUT re-downloading!
        let started_n = engine2.resume_all_downloads().await.unwrap();
        assert_eq!(started_n, 1);

        let mut completed_path = None;
        for _ in 0..150 {
            let snap = engine2.get_downloads_snapshot().await;
            if let Some(t) = snap.tasks.iter().find(|t| t.id == task.id) {
                if t.status == DownloadStatus::Completed {
                    completed_path = Some(t.file_path.clone());
                    break;
                }
                if t.status == DownloadStatus::Failed {
                    panic!("Resumed download failed unexpectedly: {:?}", t.error);
                }
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        let final_path = completed_path.expect("Resumed download should complete");
        let disk_bytes = std::fs::read(&final_path).unwrap();
        assert_eq!(disk_bytes.len(), payload.len());
        assert_eq!(disk_bytes, payload, "Resumed file must match original byte-for-byte!");
        assert!(!part_file_path(&final_path).exists(), ".debridpart must be cleaned up");
        assert!(!meta_file_path(&final_path).exists(), ".debridmeta.json must be cleaned up");

        // Mathematical proof: total bytes served across ALL 3 sessions (initial + resume1 + restart+resume2)
        // must be well under 1.25x of file size (never restarted from 0%!).
        let total_served = bytes_served.load(Ordering::Relaxed);
        let max_allowed = payload.len() as u64 + 768 * 1024;
        assert!(
            total_served <= max_allowed,
            "Download re-fetched too many bytes! served={total_served}, payload={}, max_allowed={max_allowed}",
            payload.len()
        );
    }

    #[tokio::test]
    async fn test_high_speed_100mb_transfer_has_zero_periodic_stalls() {
        // 80 MiB file across 8 parallel connections (crosses the old 64 MiB FlushFileBuffers wall!)
        // Served in paced chunks (~30 MiB/s total -> ~2.7s) while monitoring every 250ms snapshot gap.
        let total_size: usize = 80 * 1024 * 1024;
        let pattern: Vec<u8> = (0..(1024 * 1024))
            .map(|i| ((i * 73 + 11) % 251) as u8)
            .collect();
        let pattern_arc = Arc::new(pattern);

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let srv_pat = pattern_arc.clone();
        tokio::spawn(async move {
            loop {
                let Ok((mut socket, _)) = listener.accept().await else {
                    break;
                };
                let pat = srv_pat.clone();
                tokio::spawn(async move {
                    let mut buf = vec![0u8; 4096];
                    let n = socket.read(&mut buf).await.unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..n]);

                    let mut range_bounds: Option<(usize, usize)> = None;
                    for line in req.lines() {
                        if let Some(val) = line.to_lowercase().strip_prefix("range: bytes=") {
                            let parts: Vec<&str> = val.trim().split('-').collect();
                            if parts.len() == 2 {
                                let start: usize = parts[0].parse().unwrap_or(0);
                                let end: usize = parts[1]
                                    .parse()
                                    .unwrap_or(total_size - 1)
                                    .min(total_size - 1);
                                range_bounds = Some((start, end));
                            }
                        }
                    }

                    if let Some((s, e)) = range_bounds {
                        let len = e - s + 1;
                        let header = format!(
                            "HTTP/1.1 206 Partial Content\r\nContent-Length: {len}\r\nContent-Range: bytes {s}-{e}/{total_size}\r\nAccept-Ranges: bytes\r\nConnection: close\r\n\r\n"
                        );
                        if socket.write_all(header.as_bytes()).await.is_err() {
                            return;
                        }
                        let mut cur = s;
                        let mut rem = len;
                        while rem > 0 {
                            let step = rem.min(64 * 1024);
                            let p_off = cur % pat.len();
                            let first = step.min(pat.len() - p_off);
                            if socket.write_all(&pat[p_off..p_off + first]).await.is_err() {
                                return;
                            }
                            if first < step {
                                if socket.write_all(&pat[..step - first]).await.is_err() {
                                    return;
                                }
                            }
                            cur += step;
                            rem -= step;
                            // ~4 MiB/s per connection -> ~32 MiB/s across 8 connections
                            if len > 1 {
                                tokio::time::sleep(Duration::from_millis(15)).await;
                            }
                        }
                    }
                });
            }
        });

        let tmp = tempfile::tempdir().unwrap();
        let db_path = tmp.path().join("smooth_test.db");
        let engine = AppEngine::initialize(&db_path).unwrap();
        let mut settings = engine.get_settings().unwrap();
        settings.auto_fetch_subtitles = false;
        engine.update_settings(settings).await.unwrap();

        let mut rx = engine.subscribe_downloads();
        let task = engine
            .enqueue_direct_download(
                format!("http://{addr}/smooth-80mb.mkv"),
                Some("smooth-80mb.mkv".into()),
                Some(tmp.path().to_string_lossy().to_string()),
                Some(8),
            )
            .await
            .unwrap();

        let mut last_progress_at: Option<std::time::Instant> = None;
        let mut last_bytes = 0u64;
        let mut max_stall_ms = 0u128;
        let mut completed_path = None;
        let started = std::time::Instant::now();

        while started.elapsed() < Duration::from_secs(20) {
            if let Ok(Ok(snap)) = tokio::time::timeout(Duration::from_millis(400), rx.recv()).await
            {
                if let Some(t) = snap.tasks.iter().find(|t| t.id == task.id) {
                    if t.status == DownloadStatus::Downloading && t.downloaded_bytes > last_bytes {
                        let now = std::time::Instant::now();
                        if let Some(prev) = last_progress_at {
                            max_stall_ms = max_stall_ms.max(now.duration_since(prev).as_millis());
                        }
                        last_progress_at = Some(now);
                        last_bytes = t.downloaded_bytes;
                    } else if t.status == DownloadStatus::Completed {
                        completed_path = Some(t.file_path.clone());
                        break;
                    } else if t.status == DownloadStatus::Failed {
                        panic!("80 MiB download failed: {:?}", t.error);
                    }
                }
            }
        }

        let final_path = completed_path.expect("80 MiB download should complete");
        let meta = std::fs::metadata(&final_path).unwrap();
        assert_eq!(meta.len(), total_size as u64);
        // Spot-check first, middle, and final 64 KiB against deterministic pattern
        let file_bytes = std::fs::read(&final_path).unwrap();
        for check_off in [0usize, total_size / 2, total_size - 65536] {
            let p_off = check_off % pattern_arc.len();
            assert_eq!(
                &file_bytes[check_off..check_off + 4096],
                &pattern_arc[p_off..p_off + 4096],
                "Mismatch at offset {check_off}"
            );
        }
        println!(
            "80 MiB 8-conn smooth benchmark: elapsed={:?}, max_gap_between_progress={max_stall_ms}ms",
            started.elapsed()
        );
        assert!(
            max_stall_ms < 1000,
            "Detected unacceptable stall during 80 MiB transfer: max gap was {max_stall_ms}ms"
        );
    }

    #[tokio::test]
    async fn settings_backup_redacts_keys_and_guards_cross_os_paths() {
        let tmp = tempfile::tempdir().unwrap();
        let engine = AppEngine::initialize(&tmp.path().join("db.sqlite")).unwrap();

        let mut s = engine.get_settings().unwrap();
        assert!(!s.auto_extract_archives, "HatchZip auto-extract MUST default to OFF");
        assert!(s.extract_use_hatchzip);
        assert!(s.ask_subtitles_on_video);
        s.subdl_api_key = "SUPER_SECRET_SUBDL_KEY".into();
        s.theme = "oled".into();
        s.connections_per_download = 12;
        engine.update_settings(s).await.unwrap();

        engine
            .save_custom_indexer(
                None,
                "My Jackett".into(),
                "http://127.0.0.1:9117/api".into(),
                "IDX_SECRET_999".into(),
                true,
            )
            .unwrap();

        let exported_no_keys = engine.export_settings_bundle(false).unwrap();
        assert!(!exported_no_keys.contains("SUPER_SECRET_SUBDL_KEY"));
        assert!(!exported_no_keys.contains("IDX_SECRET_999"));

        let exported_with_keys = engine.export_settings_bundle(true).unwrap();
        assert!(exported_with_keys.contains("SUPER_SECRET_SUBDL_KEY"));
        assert!(exported_with_keys.contains("IDX_SECRET_999"));

        // Inject a foreign-OS download_dir into the bundle and import it into a fresh engine
        let mut parsed: SettingsBackupBundle = serde_json::from_str(&exported_no_keys).unwrap();
        parsed.settings.download_dir = if cfg!(windows) {
            "/storage/emulated/0/Download/DebridRelay".into()
        } else {
            "C:\\Users\\Alice\\Downloads\\DebridRelay".into()
        };
        let modified_json = serde_json::to_string(&parsed).unwrap();

        let summary = engine
            .import_settings_bundle(&modified_json)
            .await
            .unwrap_or_else(|e| panic!("{e}"));
        assert!(summary.imported_settings);
        assert_eq!(summary.imported_indexers, 1);
        assert!(summary.skipped_cross_os_paths);

        let after = engine.get_settings().unwrap();
        assert_eq!(after.theme, "oled");
        assert_eq!(after.connections_per_download, 12);
        // Existing local secret preserved when importing a redacted backup
        assert_eq!(after.subdl_api_key, "SUPER_SECRET_SUBDL_KEY");
    }

    #[test]
    fn transient_network_error_classification() {
        use crate::downloader::is_transient_network_error;
        assert!(is_transient_network_error(&DebridError::Other(
            "Worker 0 timed out waiting for HTTP response headers".into()
        )));
        assert!(is_transient_network_error(&DebridError::Other(
            "connection reset by peer".into()
        )));
        assert!(!is_transient_network_error(&DebridError::Other(
            "Server returned HTTP 403 (link may have expired)".into()
        )));
        assert!(!is_transient_network_error(&DebridError::Other(
            "Remote file contents changed since pause (overlap check failed)".into()
        )));
        assert!(!is_transient_network_error(&DebridError::Other(
            "Not enough free disk space: need 40.00 GB".into()
        )));
    }

    #[test]
    fn friendly_provider_errors_translate_codes() {
        use crate::debrid::friendly_provider_error;
        let bad = friendly_provider_error("TorBox", "BAD_TOKEN: unauthorized");
        assert!(bad.to_lowercase().contains("api key"), "{bad}");
        let lim = friendly_provider_error("TorBox", "ACTIVE_LIMIT reached");
        assert!(lim.to_lowercase().contains("slot limit"), "{lim}");
        let prem = friendly_provider_error("Real-Debrid", "{\"error_code\": 9}");
        assert!(prem.to_lowercase().contains("premium") || prem.to_lowercase().contains("expired"), "{prem}");
    }

    #[test]
    fn organize_video_destination_sorts_without_double_nesting() {
        let base = Path::new("/downloads");
        let movie = Path::new("/downloads/The.Batman.2022.1080p.BluRay.mkv");
        let movie_dst = organize_video_destination(base, movie).unwrap();
        assert_eq!(
            movie_dst,
            PathBuf::from("/downloads/Movies/The Batman (2022)/The.Batman.2022.1080p.BluRay.mkv")
        );
        assert!(organize_video_destination(base, &movie_dst).is_none());

        let ep = Path::new("/downloads/Breaking.Bad.S02E05.1080p.mkv");
        let ep_dst = organize_video_destination(base, ep).unwrap();
        assert_eq!(
            ep_dst,
            PathBuf::from("/downloads/TV/Breaking Bad/Season 02/Breaking.Bad.S02E05.1080p.mkv")
        );
        assert!(organize_video_destination(base, &ep_dst).is_none());
    }

    #[test]
    fn watch_list_storage_crud_roundtrip() {
        let tmp = tempfile::tempdir().unwrap();
        let engine = AppEngine::initialize(&tmp.path().join("watch.db")).unwrap();
        assert!(engine.list_watch_items().unwrap().is_empty());

        let created = engine
            .save_watch_item(
                None,
                "Frieren".into(),
                SearchCategory::Anime,
                "1080p".into(),
                5,
                false,
                true,
            )
            .unwrap();
        assert_eq!(created.query, "Frieren");
        assert_eq!(created.category, SearchCategory::Anime);

        let updated = engine
            .save_watch_item(
                Some(created.id.clone()),
                "Frieren S2".into(),
                SearchCategory::Anime,
                "2160p".into(),
                10,
                true,
                false,
            )
            .unwrap();
        assert_eq!(updated.id, created.id);
        assert_eq!(updated.query, "Frieren S2");
        assert!(!updated.enabled);
        assert!(updated.auto_add_cached);

        let list = engine.list_watch_items().unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].quality_filter, "2160p");

        engine.delete_watch_item(&created.id).unwrap();
        assert!(engine.list_watch_items().unwrap().is_empty());
    }
}
