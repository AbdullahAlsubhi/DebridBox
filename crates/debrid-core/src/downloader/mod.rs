pub mod checksum;
pub mod disk;
pub mod hls;
pub mod planner;
pub mod sparse;
pub mod state;

use std::collections::{HashMap, HashSet, VecDeque};
use std::fs::{File, OpenOptions};
use std::future::Future;
use std::io::{BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use chrono::Utc;
use futures_util::future::join_all;
use futures_util::StreamExt;
use reqwest::header::{
    HeaderName, HeaderValue, ACCEPT_ENCODING, ACCEPT_RANGES, CONTENT_DISPOSITION, CONTENT_LENGTH,
    CONTENT_RANGE, ETAG, LAST_MODIFIED, RANGE,
};
use reqwest::{Client, StatusCode};
use serde::{Deserialize, Serialize};
use tokio::sync::{broadcast, watch, Mutex, RwLock};
use uuid::Uuid;

use crate::downloader::planner::{Claim, Planner, SavedSegment, WorkerId};
use crate::downloader::state::{
    meta_file_path, meta_file_path_in, part_file_path, read_exact_at, retry_rename, write_all_at,
    ResumeState,
};
use crate::error::{DebridError, Result};
use crate::models::{
    AppSettings, CloudDownloadSource, CloudItem, CloudItemKind, DebridProviderKind,
    DownloadCompletedEvent, DownloadEvent, DownloadPriority, DownloadStatus, DownloadTask,
    DownloadsSnapshot, SegmentProgress,
};
use crate::storage::Storage;

/// Smallest half a dynamic work-stealing split may leave (512 KiB).
const MIN_SEGMENT_SIZE: u64 = 512 * 1024;
/// Bytes before each resumed segment cursor re-fetched and compared byte-for-byte with disk
/// (Mister Download Manager / IDM resume overlap verification).
const VERIFY_OVERLAP: u64 = 64;
/// Per-worker double-buffered write batch size so network reads & disk writes overlap 100%.
/// Tuned smaller on Android (256 KiB vs 512 KiB) to keep RAM bounded on older phones.
#[cfg(target_os = "android")]
const WRITE_BATCH_BYTES: usize = 256 * 1024;
#[cfg(not(target_os = "android"))]
const WRITE_BATCH_BYTES: usize = 512 * 1024;

/// UI progress snapshot cadence: 500ms on Android to cut WebView IPC & battery draw,
/// 250ms on desktop for ultra-snappy graphs.
#[cfg(target_os = "android")]
const PROGRESS_REPORT_INTERVAL_MS: u64 = 500;
#[cfg(not(target_os = "android"))]
const PROGRESS_REPORT_INTERVAL_MS: u64 = 250;
/// Initial periodic background checkpoint interval during active transfers (time-based only —
/// NEVER triggered every 64 MiB / 2s! Adaptive backoff pauses periodic sync on slow disks, while
/// Pause / Stop All / Exit / Error / Complete ALWAYS force an immediate `sync_data()`).
const PERIODIC_SYNC_INITIAL_SECS: u64 = 30;
const PERIODIC_SYNC_MAX_SECS: u64 = 300;
const PERIODIC_SYNC_MIN_NEW_BYTES: u64 = 4 * 1024 * 1024;
/// Per-chunk network read stall timeout before reconnecting a silent worker.
const WORKER_READ_TIMEOUT_SECS: u64 = 30;
/// Timeout waiting for HTTP response headers after TCP connect (guards against tarpitted servers).
const WORKER_HEADER_TIMEOUT_SECS: u64 = 20;
const MAX_RETRIES: usize = 6;

/// Async callback used to request a fresh direct Debrid CDN link if a paused download's
/// time-limited signed URL (e.g. TorBox 3-hour `requestdl` link) expired while paused.
pub type LinkRefresher = Arc<
    dyn Fn(CloudDownloadSource) -> Pin<Box<dyn Future<Output = Result<String>> + Send>>
        + Send
        + Sync,
>;

/// Async callback used to fetch full cloud item metadata (including individual files) so
/// non-resumable cloud ZIP streams (e.g. TorBox `zip_link=true`) can be downloaded via
/// multi-connection resumable individual files and packed into the requested `.zip` locally.
pub type CloudItemFetcher = Arc<
    dyn Fn(String, String, CloudItemKind) -> Pin<Box<dyn Future<Output = Result<CloudItem>> + Send>>
        + Send
        + Sync,
>;

#[derive(Clone, Debug, Serialize, Deserialize)]
struct ZipStageEntry {
    index: usize,
    file_id: String,
    archive_path: String,
    stage_name: String,
    size: u64,
    completed: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct ZipStageManifest {
    version: u32,
    entries: Vec<ZipStageEntry>,
}

fn zip_stage_dir(file_path: &str) -> PathBuf {
    PathBuf::from(format!("{file_path}.debridzip_stage"))
}

fn zip_stage_manifest_path(stage_dir: &Path) -> PathBuf {
    stage_dir.join("manifest.json")
}

fn load_zip_stage_manifest(stage_dir: &Path) -> Option<ZipStageManifest> {
    let bytes = std::fs::read(zip_stage_manifest_path(stage_dir)).ok()?;
    let m: ZipStageManifest = serde_json::from_slice(&bytes).ok()?;
    if m.version == 1 && !m.entries.is_empty() {
        Some(m)
    } else {
        None
    }
}

fn save_zip_stage_manifest(stage_dir: &Path, manifest: &ZipStageManifest) -> std::io::Result<()> {
    std::fs::create_dir_all(stage_dir)?;
    let path = zip_stage_manifest_path(stage_dir);
    let tmp = stage_dir.join("manifest.json.tmp");
    let json = serde_json::to_vec_pretty(manifest).map_err(std::io::Error::other)?;
    {
        let mut f = OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .open(&tmp)?;
        f.write_all(&json)?;
        f.sync_all()?;
    }
    if let Err(e) = retry_rename(&tmp, &path) {
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }
    Ok(())
}

async fn remove_dir_with_retry(path: &Path) {
    if !path.exists() {
        return;
    }
    for _ in 0..4 {
        if std::fs::remove_dir_all(path).is_ok() || !path.exists() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(80)).await;
    }
}

/// Applies safe user/browser-captured request headers (`Cookie`, `Referer`, `User-Agent`,
/// `Authorization`, `Accept`, `Accept-Language`, `Origin`) while ignoring hop-by-hop or framing
/// headers that the segmented download engine controls directly (`Range`, `Host`, `Accept-Encoding`).
fn apply_custom_headers(
    mut req: reqwest::RequestBuilder,
    headers: Option<&HashMap<String, String>>,
) -> reqwest::RequestBuilder {
    let Some(map) = headers else {
        return req;
    };
    for (raw_name, raw_val) in map {
        let lower = raw_name.trim().to_ascii_lowercase();
        let allowed = matches!(
            lower.as_str(),
            "cookie"
                | "referer"
                | "user-agent"
                | "authorization"
                | "accept"
                | "accept-language"
                | "origin"
        );
        if !allowed {
            continue;
        }
        let val = raw_val.trim();
        if val.is_empty() || val.contains('\r') || val.contains('\n') {
            continue;
        }
        if let (Ok(hn), Ok(hv)) = (
            HeaderName::from_bytes(lower.as_bytes()),
            HeaderValue::from_str(val),
        ) {
            req = req.header(hn, hv);
        }
    }
    req
}

fn sanitize_request_headers(
    headers: Option<HashMap<String, String>>,
) -> Option<HashMap<String, String>> {
    let map = headers?;
    let mut clean = HashMap::new();
    for (k, v) in map {
        let lower = k.trim().to_ascii_lowercase();
        if !matches!(
            lower.as_str(),
            "cookie"
                | "referer"
                | "user-agent"
                | "authorization"
                | "accept"
                | "accept-language"
                | "origin"
        ) {
            continue;
        }
        let val = v.trim();
        if !val.is_empty() && !val.contains('\r') && !val.contains('\n') && val.len() <= 32_768 {
            clean.insert(lower, val.to_string());
        }
    }
    if clean.is_empty() {
        None
    } else {
        Some(clean)
    }
}

fn concise_cloud_sidecar_label(file: &crate::models::CloudFile, item_name: &str) -> String {
    let norm_name = file.name.trim().replace('\\', "/");
    let norm_root = item_name.trim().trim_matches(['/', '\\']).replace('\\', "/");
    if !norm_root.is_empty() && norm_name.len() > norm_root.len() + 1 {
        let prefix = format!("{norm_root}/");
        if norm_name
            .get(..prefix.len())
            .is_some_and(|p| p.eq_ignore_ascii_case(&prefix))
        {
            let rest = norm_name[prefix.len()..].trim_start_matches('/');
            if !rest.is_empty() {
                return rest.to_string();
            }
        }
    }
    if !file.short_name.trim().is_empty() {
        return file.short_name.trim().to_string();
    }
    norm_name
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum StopSignal {
    Running,
    Paused,
    Yielded,
    Cancelled,
}

struct ActiveControl {
    run_id: u64,
    stop_tx: watch::Sender<StopSignal>,
    done_rx: watch::Receiver<bool>,
}

type VerifyOutcome = std::result::Result<crate::models::ChecksumResult, String>;

struct DownloadInner {
    tasks: RwLock<HashMap<String, DownloadTask>>,
    controls: Mutex<HashMap<String, ActiveControl>>,
    /// Per-task lifecycle lock serializing pause/resume/cancel/remove so rapid or concurrent
    /// state transitions for the same download ID never interleave or double-start.
    task_op_locks: std::sync::Mutex<HashMap<String, Arc<Mutex<()>>>>,
    /// Single-flight tracker for in-flight integrity verification jobs so triggering verification
    /// twice on a large file (e.g. 72 GB) joins the running hash instead of duplicating disk I/O
    /// or leaving the task stuck in `"verifying"`.
    verifying_tasks: Mutex<HashMap<String, watch::Receiver<Option<VerifyOutcome>>>>,
    /// Short-lived cache of fetched cloud sidecar checksum manifests (`(account_id, item_id, file_id)`),
    /// so verifying multiple files in a torrent pack only downloads e.g. `MD5/pack-bins.md5` once.
    sidecar_cache: Mutex<HashMap<(String, String, String), (Instant, String)>>,
    next_run_id: AtomicU64,
    storage: Arc<Storage>,
    settings: RwLock<AppSettings>,
    client: Client,
    link_refresher: Option<LinkRefresher>,
    cloud_item_fetcher: std::sync::RwLock<Option<CloudItemFetcher>>,
    /// Optional private directory for `.debridmeta.json` sidecar files (used on Android to
    /// isolate atomic renames from MediaProvider FUSE while `.debridpart` & final files stay
    /// in user-accessible `Download/DebridRelay`).
    state_dir: Option<PathBuf>,
    events_tx: broadcast::Sender<DownloadsSnapshot>,
    completed_tx: broadcast::Sender<DownloadCompletedEvent>,
    saved_file_tx: broadcast::Sender<String>,
    speed_limit_kbps: AtomicU64,
    speed_limit_tx: watch::Sender<u64>,
    pacer_next_slot: std::sync::Mutex<Instant>,
    /// Per-task bounded event log timeline (kept separate from `DownloadsSnapshot` so IPC stays tiny on Android).
    task_events: std::sync::Mutex<HashMap<String, VecDeque<DownloadEvent>>>,
    network_watcher_active: AtomicBool,
    runs_dir: std::sync::RwLock<PathBuf>,
}

#[derive(Clone)]
pub struct DownloadManager {
    inner: Arc<DownloadInner>,
}

impl DownloadManager {
    pub fn new(
        storage: Arc<Storage>,
        settings: AppSettings,
        client: Client,
        link_refresher: Option<LinkRefresher>,
    ) -> Result<Self> {
        Self::new_with_state_dir(storage, settings, client, link_refresher, None)
    }

    pub fn new_with_state_dir(
        storage: Arc<Storage>,
        settings: AppSettings,
        client: Client,
        link_refresher: Option<LinkRefresher>,
        state_dir: Option<PathBuf>,
    ) -> Result<Self> {
        if let Some(ref dir) = state_dir {
            let _ = std::fs::create_dir_all(dir);
        }
        storage.normalize_interrupted_downloads()?;
        let mut existing = storage.list_downloads()?;
        // Ensure legacy rows with queue_order == 0 get stable sequential queue_order values
        if existing.iter().filter(|t| t.queue_order == 0).count() > 1 {
            existing.sort_by(|a, b| a.created_at.cmp(&b.created_at));
            for (idx, t) in existing.iter_mut().enumerate() {
                t.queue_order = (idx as i64) + 1;
                let _ = storage.upsert_download(t);
            }
        }
        let mut map = HashMap::new();

        for mut task in existing {
            // MDM-style startup reconciliation: if a crash-safe `.debridmeta.json` sidecar exists
            // on disk alongside `.debridpart` (or in private `state_dir`), synchronize exact flushed
            // byte progress from it.
            if !matches!(
                task.status,
                DownloadStatus::Completed | DownloadStatus::Cancelled
            ) {
                let meta_path = meta_file_path_in(state_dir.as_deref(), &task.file_path);
                let legacy_meta_path = meta_file_path(&task.file_path);
                let part_path = part_file_path(&task.file_path);
                let final_path = PathBuf::from(&task.file_path);

                let loaded_saved = ResumeState::load(&meta_path).or_else(|| {
                    (meta_path != legacy_meta_path)
                        .then(|| ResumeState::load(&legacy_meta_path))
                        .flatten()
                });

                if let Some(saved) = loaded_saved {
                    if !part_path.exists()
                        && final_path.exists()
                        && std::fs::metadata(&final_path)
                            .map(|m| m.len() == saved.size)
                            .unwrap_or(false)
                        && saved.downloaded() == saved.size
                    {
                        // Crashed right after final rename before deleting meta sidecar.
                        let _ = std::fs::remove_file(&meta_path);
                        if meta_path != legacy_meta_path {
                            let _ = std::fs::remove_file(&legacy_meta_path);
                        }
                        task.status = DownloadStatus::Completed;
                        task.total_bytes = saved.size;
                        task.downloaded_bytes = saved.size;
                        task.supports_range = true;
                        if let Ok(p) = Planner::resume(saved.size, MIN_SEGMENT_SIZE, &saved.segments)
                        {
                            task.segments = p.to_segment_progress();
                        }
                        if task.completed_at.is_none() {
                            task.completed_at = Some(Utc::now().to_rfc3339());
                        }
                        let _ = storage.upsert_download(&task);
                    } else if part_path.exists()
                        && std::fs::metadata(&part_path)
                            .map(|m| m.len() == saved.size)
                            .unwrap_or(false)
                    {
                        if let Ok(p) = Planner::resume(saved.size, MIN_SEGMENT_SIZE, &saved.segments)
                        {
                            task.total_bytes = saved.size;
                            task.downloaded_bytes = p.downloaded();
                            task.supports_range = true;
                            task.segments = p.to_segment_progress();
                            let _ = storage.upsert_download(&task);
                        }
                    }
                } else {
                    // Reconcile resumable Cloud ZIP assembly staging progress on startup
                    let stage_dir = zip_stage_dir(&task.file_path);
                    if let Some(manifest) = load_zip_stage_manifest(&stage_dir) {
                        let total_sz: u64 = manifest.entries.iter().map(|e| e.size).sum();
                        let mut done_sz = 0u64;
                        for entry in &manifest.entries {
                            let ef = stage_dir.join(&entry.stage_name);
                            if entry.completed
                                && std::fs::metadata(&ef)
                                    .map(|m| m.len() == entry.size)
                                    .unwrap_or(false)
                            {
                                done_sz = done_sz.saturating_add(entry.size);
                            } else {
                                let ef_str = ef.to_string_lossy().to_string();
                                let em = meta_file_path_in(state_dir.as_deref(), &ef_str);
                                let ep = part_file_path(&ef_str);
                                if let Some(st) = ResumeState::load(&em)
                                    .or_else(|| ResumeState::load(&meta_file_path(&ef_str)))
                                {
                                    if ep.exists()
                                        && std::fs::metadata(&ep)
                                            .map(|m| m.len() == st.size)
                                            .unwrap_or(false)
                                    {
                                        done_sz = done_sz.saturating_add(st.downloaded());
                                    }
                                }
                            }
                        }
                        if total_sz > 0 {
                            task.total_bytes = total_sz;
                            task.downloaded_bytes = done_sz.min(total_sz);
                            task.supports_range = true;
                            let _ = storage.upsert_download(&task);
                        }
                    }
                }
            }
            map.insert(task.id.clone(), task);
        }

        let (events_tx, _) = broadcast::channel(64);
        let (completed_tx, _) = broadcast::channel(64);
        let (saved_file_tx, _) = broadcast::channel(64);
        let initial_limit = settings.speed_limit_kbps;
        let (speed_limit_tx, _) = watch::channel(initial_limit);
        let runs_dir = state_dir
            .as_ref()
            .and_then(|d| d.parent().map(|p| p.join("hatchzip-runs")))
            .unwrap_or_else(|| std::env::temp_dir().join("debridrelay-hatchzip-runs"));
        let inner = Arc::new(DownloadInner {
            tasks: RwLock::new(map),
            controls: Mutex::new(HashMap::new()),
            task_op_locks: std::sync::Mutex::new(HashMap::new()),
            verifying_tasks: Mutex::new(HashMap::new()),
            sidecar_cache: Mutex::new(HashMap::new()),
            next_run_id: AtomicU64::new(1),
            storage,
            settings: RwLock::new(settings),
            client,
            link_refresher,
            cloud_item_fetcher: std::sync::RwLock::new(None),
            state_dir,
            events_tx,
            completed_tx,
            saved_file_tx,
            speed_limit_kbps: AtomicU64::new(initial_limit),
            speed_limit_tx,
            pacer_next_slot: std::sync::Mutex::new(Instant::now()),
            task_events: std::sync::Mutex::new(HashMap::new()),
            network_watcher_active: AtomicBool::new(false),
            runs_dir: std::sync::RwLock::new(runs_dir),
        });

        Ok(Self { inner })
    }

    fn task_op_lock(&self, id: &str) -> Arc<Mutex<()>> {
        let mut guard = self.inner.task_op_locks.lock().unwrap();
        guard
            .entry(id.to_string())
            .or_insert_with(|| Arc::new(Mutex::new(())))
            .clone()
    }

    pub fn subscribe(&self) -> broadcast::Receiver<DownloadsSnapshot> {
        self.inner.events_tx.subscribe()
    }

    pub fn subscribe_completions(&self) -> broadcast::Receiver<DownloadCompletedEvent> {
        self.inner.completed_tx.subscribe()
    }

    /// Broadcasts paths of newly saved media & subtitle files (for Android MediaStore refresh).
    pub fn subscribe_saved_files(&self) -> broadcast::Receiver<String> {
        self.inner.saved_file_tx.subscribe()
    }

    pub fn notify_saved_file(&self, path: String) {
        let _ = self.inner.saved_file_tx.send(path);
    }

    pub fn set_runs_dir(&self, dir: PathBuf) {
        if let Ok(mut g) = self.inner.runs_dir.write() {
            *g = dir;
        }
    }

    pub fn set_cloud_item_fetcher(&self, fetcher: CloudItemFetcher) {
        if let Ok(mut g) = self.inner.cloud_item_fetcher.write() {
            *g = Some(fetcher);
        }
    }

    fn get_cloud_item_fetcher(&self) -> Option<CloudItemFetcher> {
        self.inner
            .cloud_item_fetcher
            .read()
            .ok()
            .and_then(|g| g.clone())
    }

    pub fn record_event(&self, task_id: &str, level: &str, message: impl Into<String>) {
        let msg = message.into();
        let short_id = &task_id[..task_id.len().min(8)];
        crate::diagnostics::record_log(level, &format!("dl:{short_id}"), &msg);
        if let Ok(mut guard) = self.inner.task_events.lock() {
            let entry = guard
                .entry(task_id.to_string())
                .or_insert_with(|| VecDeque::with_capacity(35));
            if entry.len() >= 35 {
                entry.pop_front();
            }
            entry.push_back(DownloadEvent {
                timestamp: Utc::now().format("%H:%M:%S").to_string(),
                level: level.to_ascii_lowercase(),
                message: msg,
            });
        }
    }

    pub fn get_events(&self, task_id: &str) -> Vec<DownloadEvent> {
        self.inner
            .task_events
            .lock()
            .ok()
            .and_then(|g| g.get(task_id).map(|q| q.iter().cloned().collect()))
            .unwrap_or_default()
    }

    fn meta_path_for(&self, file_path: &str) -> PathBuf {
        meta_file_path_in(self.inner.state_dir.as_deref(), file_path)
    }

    pub async fn update_settings(&self, settings: AppSettings) {
        let new_limit = settings.speed_limit_kbps;
        let prev_limit = self
            .inner
            .speed_limit_kbps
            .swap(new_limit, Ordering::Relaxed);
        if prev_limit != new_limit {
            if let Ok(mut slot) = self.inner.pacer_next_slot.lock() {
                *slot = Instant::now();
            }
            let _ = self.inner.speed_limit_tx.send(new_limit);
        }
        *self.inner.settings.write().await = settings;
        self.enforce_concurrency_and_order().await;
    }

    pub async fn snapshot(&self) -> DownloadsSnapshot {
        let tasks_map = self.inner.tasks.read().await;
        let mut tasks: Vec<DownloadTask> = tasks_map.values().cloned().collect();
        fn status_rank(s: DownloadStatus) -> u8 {
            match s {
                DownloadStatus::Downloading => 0,
                DownloadStatus::Starting => 1,
                DownloadStatus::Queued => 2,
                DownloadStatus::Paused => 3,
                DownloadStatus::Failed | DownloadStatus::Cancelled => 4,
                DownloadStatus::Completed => 5,
            }
        }
        tasks.sort_by(|a, b| {
            let ra = status_rank(a.status);
            let rb = status_rank(b.status);
            if ra != rb {
                return ra.cmp(&rb);
            }
            match a.status {
                DownloadStatus::Downloading
                | DownloadStatus::Starting
                | DownloadStatus::Queued
                | DownloadStatus::Paused => a
                    .queue_order
                    .cmp(&b.queue_order)
                    .then_with(|| a.created_at.cmp(&b.created_at)),
                DownloadStatus::Completed => {
                    let ca = a.completed_at.as_deref().unwrap_or(&a.created_at);
                    let cb = b.completed_at.as_deref().unwrap_or(&b.created_at);
                    cb.cmp(ca)
                }
                _ => a
                    .queue_order
                    .cmp(&b.queue_order)
                    .then_with(|| b.created_at.cmp(&a.created_at)),
            }
        });

        let mut total_speed = 0u64;
        let mut active_count = 0usize;
        for t in &tasks {
            if matches!(
                t.status,
                DownloadStatus::Downloading | DownloadStatus::Starting
            ) {
                total_speed = total_speed.saturating_add(t.speed_bytes_per_sec);
                active_count += 1;
            }
        }

        DownloadsSnapshot {
            tasks,
            total_speed_bytes_per_sec: total_speed,
            active_count,
        }
    }

    async fn emit_snapshot(&self) {
        let snap = self.snapshot().await;
        let _ = self.inner.events_tx.send(snap);
    }

    pub async fn enqueue(
        &self,
        url: String,
        suggested_name: Option<String>,
        save_dir: Option<String>,
        source_provider: Option<DebridProviderKind>,
        connections_override: Option<usize>,
        cloud_source: Option<CloudDownloadSource>,
    ) -> Result<DownloadTask> {
        self.enqueue_with_options(
            url,
            suggested_name,
            save_dir,
            source_provider,
            connections_override,
            cloud_source,
            None,
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn enqueue_with_options(
        &self,
        url: String,
        suggested_name: Option<String>,
        save_dir: Option<String>,
        source_provider: Option<DebridProviderKind>,
        connections_override: Option<usize>,
        cloud_source: Option<CloudDownloadSource>,
        auto_subtitles_override: Option<bool>,
    ) -> Result<DownloadTask> {
        self.enqueue_with_headers(
            url,
            suggested_name,
            save_dir,
            source_provider,
            connections_override,
            cloud_source,
            auto_subtitles_override,
            None,
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn enqueue_with_headers(
        &self,
        url: String,
        suggested_name: Option<String>,
        save_dir: Option<String>,
        source_provider: Option<DebridProviderKind>,
        connections_override: Option<usize>,
        cloud_source: Option<CloudDownloadSource>,
        auto_subtitles_override: Option<bool>,
        request_headers: Option<HashMap<String, String>>,
    ) -> Result<DownloadTask> {
        self.enqueue_full(
            url,
            suggested_name,
            save_dir,
            source_provider,
            connections_override,
            cloud_source,
            auto_subtitles_override,
            request_headers,
            None,
            None,
            None,
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn enqueue_full(
        &self,
        url: String,
        suggested_name: Option<String>,
        save_dir: Option<String>,
        source_provider: Option<DebridProviderKind>,
        connections_override: Option<usize>,
        mut cloud_source: Option<CloudDownloadSource>,
        auto_subtitles_override: Option<bool>,
        request_headers: Option<HashMap<String, String>>,
        relative_path: Option<String>,
        root_folder_hint: Option<String>,
        expected_md5: Option<String>,
    ) -> Result<DownloadTask> {
        let trimmed_url = url.trim().to_string();
        let is_cloud_zip =
            trimmed_url.starts_with("cloud-zip://") && cloud_source.as_ref().is_some_and(|s| s.zip);
        if !is_cloud_zip
            && !trimmed_url.starts_with("http://")
            && !trimmed_url.starts_with("https://")
        {
            return Err(DebridError::InvalidInput(
                "Download URL must start with http:// or https://".into(),
            ));
        }

        let settings = self.inner.settings.read().await.clone();
        let target_dir = save_dir
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| settings.download_dir.clone());
        std::fs::create_dir_all(&target_dir)?;

        let is_hls = hls::is_hls_url(&trimmed_url);
        let rel_candidate = relative_path
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());

        let (dest_dir, clean_name) = if !is_cloud_zip && !is_hls {
            if let Some(rel) = rel_candidate {
                resolve_member_destination(
                    Path::new(&target_dir),
                    rel,
                    root_folder_hint.as_deref(),
                )
            } else {
                let raw_name = suggested_name
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or_else(|| guess_filename_from_url(&trimmed_url));
                (PathBuf::from(&target_dir), sanitize_filename(&raw_name))
            }
        } else {
            let raw_name = suggested_name
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| guess_filename_from_url(&trimmed_url));
            let normalized_raw = if is_hls {
                hls::normalize_hls_filename(&raw_name)
            } else {
                raw_name
            };
            (PathBuf::from(&target_dir), sanitize_filename(&normalized_raw))
        };

        std::fs::create_dir_all(&dest_dir)?;
        let file_path = unique_file_path(&dest_dir, &clean_name);
        let final_name = file_path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or(&clean_name)
            .to_string();

        let normalized_md5 = expected_md5
            .or_else(|| cloud_source.as_ref().and_then(|cs| cs.expected_md5.clone()))
            .map(|m| m.trim().to_ascii_lowercase())
            .filter(|m| !m.is_empty());
        if let (Some(ref mut cs), Some(ref md5_val)) = (&mut cloud_source, &normalized_md5) {
            if cs.expected_md5.is_none() {
                cs.expected_md5 = Some(md5_val.clone());
            }
        }

        let connections = connections_override
            .unwrap_or(settings.connections_per_download)
            .clamp(1, 32);

        let next_order = {
            let tasks = self.inner.tasks.read().await;
            tasks
                .values()
                .map(|t| t.queue_order)
                .max()
                .unwrap_or(0)
                .saturating_add(1)
        };

        let remote_host = if is_cloud_zip {
            None
        } else {
            crate::diagnostics::url_host_only(&trimmed_url)
        };
        let task = DownloadTask {
            id: Uuid::new_v4().to_string(),
            name: final_name,
            url: trimmed_url,
            save_dir: target_dir,
            file_path: file_path.to_string_lossy().to_string(),
            total_bytes: 0,
            downloaded_bytes: 0,
            speed_bytes_per_sec: 0,
            eta_seconds: None,
            status: DownloadStatus::Queued,
            priority: DownloadPriority::Normal,
            queue_order: next_order,
            error: None,
            connections,
            supports_range: false,
            segments: Vec::new(),
            source_provider,
            cloud_source,
            subtitle_summary: None,
            waiting_for_network: false,
            auto_subtitles_override,
            extract_summary: None,
            remote_host,
            is_sparse: false,
            expected_md5: normalized_md5,
            integrity_status: None,
            integrity_digest: None,
            integrity_error: None,
            request_headers: sanitize_request_headers(request_headers),
            created_at: Utc::now().to_rfc3339(),
            completed_at: None,
        };

        self.inner.storage.upsert_download(&task)?;
        self.record_event(
            &task.id,
            "INFO",
            format!(
                "Queued ({} conn{}, host: {})",
                task.connections,
                if task.connections == 1 { "" } else { "s" },
                task.remote_host.as_deref().unwrap_or("unknown")
            ),
        );
        self.inner
            .tasks
            .write()
            .await
            .insert(task.id.clone(), task.clone());

        self.emit_snapshot().await;
        self.schedule_queued().await;

        Ok(self
            .inner
            .tasks
            .read()
            .await
            .get(&task.id)
            .cloned()
            .unwrap_or(task))
    }

    /// Stops (pauses) a download cleanly:
    /// 1. Acquires the per-task lifecycle lock so concurrent pause/resume calls never race.
    /// 2. Signals `StopSignal::Paused` and marks task `Paused` immediately (canonical lock order:
    ///    `controls` before `tasks`).
    /// 3. Awaits full worker cancellation, checkpoint task completion, and final `part.sync_data()`
    ///    + atomic `.debridmeta.json` + SQLite flush BEFORE logging `"Paused cleanly"` and returning,
    ///    so a subsequent Resume is 100% race-free and NEVER overlaps or loses bytes!
    pub async fn pause(&self, id: &str) -> Result<()> {
        let op_lock = self.task_op_lock(id);
        let _op_guard = op_lock.lock().await;

        let mut paused_without_range = false;
        let mut transitioned = false;
        let done_rx = {
            let controls = self.inner.controls.lock().await;
            let mut tasks = self.inner.tasks.write().await;
            let Some(t) = tasks.get_mut(id) else {
                return Err(DebridError::NotFound(format!("Download {id}")));
            };
            t.waiting_for_network = false;
            if matches!(
                t.status,
                DownloadStatus::Queued | DownloadStatus::Starting | DownloadStatus::Downloading
            ) {
                paused_without_range = !t.supports_range && t.downloaded_bytes > 0;
                t.status = DownloadStatus::Paused;
                t.speed_bytes_per_sec = 0;
                t.eta_seconds = None;
                let _ = self.inner.storage.upsert_download(t);
                transitioned = true;
            }
            controls.get(id).map(|ctrl| {
                let _ = ctrl.stop_tx.send(StopSignal::Paused);
                ctrl.done_rx.clone()
            })
        };

        // Immediately reflect Paused state in UI while workers flush cleanly to disk.
        self.emit_snapshot().await;

        // Wait for ALL active workers, periodic checkpoint task, and authoritative final
        // `sync_data()` + `.debridmeta.json` + SQLite flush to complete BEFORE claiming paused!
        let mut settled = true;
        if let Some(rx) = done_rx {
            settled = wait_settled(rx, Duration::from_secs(120)).await;
        }

        if transitioned {
            if !settled {
                self.record_event(
                    id,
                    "WARN",
                    "Pause flush timed out waiting for disk I/O to settle",
                );
            } else if paused_without_range {
                self.record_event(
                    id,
                    "WARN",
                    "Paused (server does not support Range — resuming will restart from 0%)",
                );
            } else {
                self.record_event(id, "INFO", "Paused cleanly (progress saved)");
            }
        }

        drop(_op_guard);
        self.emit_snapshot().await;
        self.schedule_queued().await;
        Ok(())
    }

    /// Resumes a paused, failed, or cancelled download from its exact saved byte offsets.
    /// Serialized per task ID and strictly single-flight:
    /// - If already actively running, returns `Ok(())` immediately without blocking or restarting.
    /// - If a prior pause/yield is still flushing, awaits full settlement until `ActiveControl`
    ///   exits before transitioning back to `Queued`.
    pub async fn resume(&self, id: &str) -> Result<()> {
        let op_lock = self.task_op_lock(id);
        let _op_guard = op_lock.lock().await;

        let settling_rx = {
            let controls = self.inner.controls.lock().await;
            match controls.get(id) {
                Some(ctrl) if *ctrl.stop_tx.borrow() == StopSignal::Running => {
                    // Already actively running: strict single-flight no-op!
                    return Ok(());
                }
                Some(ctrl) => Some(ctrl.done_rx.clone()),
                None => None,
            }
        };
        if let Some(rx) = settling_rx {
            let settled = wait_settled(rx, Duration::from_secs(120)).await;
            if !settled {
                let still_active = self.inner.controls.lock().await.contains_key(id);
                if still_active {
                    return Err(DebridError::Other(
                        "Previous download session is still flushing to disk; try resuming again in a moment".into(),
                    ));
                }
            }
        }

        {
            let controls = self.inner.controls.lock().await;
            if controls.contains_key(id) {
                // Another path already owns an active run for this task.
                return Ok(());
            }
            let mut tasks = self.inner.tasks.write().await;
            if let Some(t) = tasks.get_mut(id) {
                if matches!(
                    t.status,
                    DownloadStatus::Paused | DownloadStatus::Failed | DownloadStatus::Cancelled
                ) {
                    t.status = DownloadStatus::Queued;
                    t.waiting_for_network = false;
                    t.error = None;
                    t.speed_bytes_per_sec = 0;
                    t.eta_seconds = None;
                    let _ = self.inner.storage.upsert_download(t);
                }
            } else {
                return Err(DebridError::NotFound(format!("Download {id}")));
            }
        }
        drop(_op_guard);
        self.emit_snapshot().await;
        self.schedule_queued().await;
        Ok(())
    }

    /// Stops (pauses) ALL downloading, starting, and queued tasks cleanly, awaiting full
    /// `sync_data()` + `.debridmeta.json` + SQLite flush for every active worker!
    pub async fn pause_all(&self) -> Result<usize> {
        let mut count = 0usize;
        // Canonical lock order: `controls` before `tasks`. Mark all active/queued tasks Paused
        // and signal every active control atomically so exiting workers cannot pull queued items.
        let wait_list: Vec<(String, watch::Receiver<bool>, bool)> = {
            let controls = self.inner.controls.lock().await;
            let mut tasks = self.inner.tasks.write().await;
            let mut no_range_map: HashMap<String, bool> = HashMap::new();
            for t in tasks.values_mut() {
                t.waiting_for_network = false;
                if matches!(
                    t.status,
                    DownloadStatus::Queued
                        | DownloadStatus::Starting
                        | DownloadStatus::Downloading
                ) {
                    no_range_map.insert(t.id.clone(), !t.supports_range && t.downloaded_bytes > 0);
                    t.status = DownloadStatus::Paused;
                    t.speed_bytes_per_sec = 0;
                    t.eta_seconds = None;
                    let _ = self.inner.storage.upsert_download(t);
                    count += 1;
                }
            }
            controls
                .iter()
                .map(|(tid, ctrl)| {
                    let _ = ctrl.stop_tx.send(StopSignal::Paused);
                    let no_range = no_range_map.get(tid).copied().unwrap_or(false);
                    (tid.clone(), ctrl.done_rx.clone(), no_range)
                })
                .collect()
        };

        self.emit_snapshot().await;

        // Wait in parallel for every active download to flush its sidecar + SQLite state
        if !wait_list.is_empty() {
            let results = join_all(wait_list.into_iter().map(|(tid, rx, no_range)| async move {
                let settled = wait_settled(rx, Duration::from_secs(120)).await;
                (tid, settled, no_range)
            }))
            .await;
            for (tid, settled, no_range) in results {
                if !settled {
                    self.record_event(
                        &tid,
                        "WARN",
                        "Pause All flush timed out waiting for disk I/O to settle",
                    );
                } else if no_range {
                    self.record_event(
                        &tid,
                        "WARN",
                        "Paused (server does not support Range — resuming will restart from 0%)",
                    );
                } else {
                    self.record_event(&tid, "INFO", "Paused cleanly (progress saved)");
                }
            }
        }

        self.emit_snapshot().await;
        Ok(count)
    }

    /// Starts (resumes) ALL paused, failed, or cancelled tasks back into the queue cleanly.
    pub async fn resume_all(&self) -> Result<usize> {
        // Ensure any in-flight stops have settled before launching resumed workers
        let wait_list: Vec<watch::Receiver<bool>> = {
            let controls = self.inner.controls.lock().await;
            controls
                .values()
                .filter(|c| *c.stop_tx.borrow() != StopSignal::Running)
                .map(|c| c.done_rx.clone())
                .collect()
        };
        if !wait_list.is_empty() {
            join_all(
                wait_list
                    .into_iter()
                    .map(|rx| wait_settled(rx, Duration::from_secs(120))),
            )
            .await;
        }

        let mut count = 0usize;
        {
            let controls = self.inner.controls.lock().await;
            let mut tasks = self.inner.tasks.write().await;
            for t in tasks.values_mut() {
                if controls.contains_key(&t.id) {
                    continue;
                }
                if matches!(
                    t.status,
                    DownloadStatus::Paused | DownloadStatus::Failed | DownloadStatus::Cancelled
                ) {
                    t.status = DownloadStatus::Queued;
                    t.waiting_for_network = false;
                    t.error = None;
                    t.speed_bytes_per_sec = 0;
                    t.eta_seconds = None;
                    let _ = self.inner.storage.upsert_download(t);
                    count += 1;
                }
            }
        }
        self.emit_snapshot().await;
        self.schedule_queued().await;
        Ok(count)
    }

    /// Steam-style queue reorder: persists the exact drag-and-drop order of download tasks,
    /// optionally activates (queues/resumes) items dropped into the active/up-next zones, and
    /// immediately enforces concurrency & order (cleanly yielding displaced active downloads
    /// back into `Queued` with progress saved!).
    pub async fn reorder(
        &self,
        ordered_ids: Vec<String>,
        activate_ids: Vec<String>,
    ) -> Result<()> {
        let activate_set: HashSet<String> = activate_ids.into_iter().collect();
        {
            let mut tasks = self.inner.tasks.write().await;
            let mut next_order = 1i64;
            let mut seen = HashSet::new();

            for id in &ordered_ids {
                if let Some(t) = tasks.get_mut(id) {
                    t.queue_order = next_order;
                    next_order += 1;
                    seen.insert(id.clone());
                    if activate_set.contains(id)
                        && matches!(
                            t.status,
                            DownloadStatus::Paused
                                | DownloadStatus::Failed
                                | DownloadStatus::Cancelled
                        )
                    {
                        t.status = DownloadStatus::Queued;
                        t.waiting_for_network = false;
                        t.error = None;
                        t.speed_bytes_per_sec = 0;
                        t.eta_seconds = None;
                    }
                    let _ = self.inner.storage.upsert_download(t);
                }
            }

            // Preserve relative order of any remaining tasks not explicitly listed
            let mut rest: Vec<(String, i64, String)> = tasks
                .values()
                .filter(|t| !seen.contains(&t.id))
                .map(|t| (t.id.clone(), t.queue_order, t.created_at.clone()))
                .collect();
            rest.sort_by(|a, b| a.1.cmp(&b.1).then_with(|| a.2.cmp(&b.2)));
            for (id, _, _) in rest {
                if let Some(t) = tasks.get_mut(&id) {
                    t.queue_order = next_order;
                    next_order += 1;
                    let _ = self.inner.storage.upsert_download(t);
                }
            }
        }

        self.enforce_concurrency_and_order().await;
        Ok(())
    }

    /// Ensures only the top `max_concurrent_downloads` active/queued tasks (by `queue_order`)
    /// are actively running. Any running task pushed below that cutoff is cleanly yielded back
    /// to `Queued` with its exact byte progress flushed to disk, then higher-order queued tasks
    /// start immediately!
    pub async fn enforce_concurrency_and_order(&self) {
        let max_concurrent = self
            .inner
            .settings
            .read()
            .await
            .max_concurrent_downloads
            .clamp(1, 10);

        // Canonical lock order: ALWAYS lock `controls` BEFORE `tasks` (prevents lock-order
        // inversion deadlock with `schedule_queued` / `start_task`).
        let yield_waiters: Vec<watch::Receiver<bool>> = {
            let controls = self.inner.controls.lock().await;
            let mut tasks = self.inner.tasks.write().await;

            let mut candidates: Vec<(String, i64, String)> = tasks
                .values()
                .filter(|t| {
                    matches!(
                        t.status,
                        DownloadStatus::Downloading
                            | DownloadStatus::Starting
                            | DownloadStatus::Queued
                    )
                })
                .map(|t| (t.id.clone(), t.queue_order, t.created_at.clone()))
                .collect();
            candidates.sort_by(|a, b| a.1.cmp(&b.1).then_with(|| a.2.cmp(&b.2)));

            let desired_active: HashSet<String> = candidates
                .into_iter()
                .take(max_concurrent)
                .map(|(id, _, _)| id)
                .collect();

            let mut waiters = Vec::new();
            for (id, ctrl) in controls.iter() {
                if !desired_active.contains(id) && *ctrl.stop_tx.borrow() == StopSignal::Running {
                    if let Some(t) = tasks.get_mut(id) {
                        if matches!(
                            t.status,
                            DownloadStatus::Downloading | DownloadStatus::Starting
                        ) {
                            t.status = DownloadStatus::Queued;
                            t.speed_bytes_per_sec = 0;
                            t.eta_seconds = None;
                            let _ = self.inner.storage.upsert_download(t);
                            self.record_event(
                                id,
                                "INFO",
                                "Yielded active slot to higher-priority item (progress saved)",
                            );
                        }
                    }
                    let _ = ctrl.stop_tx.send(StopSignal::Yielded);
                    waiters.push(ctrl.done_rx.clone());
                }
            }
            waiters
        };

        self.emit_snapshot().await;

        if !yield_waiters.is_empty() {
            join_all(
                yield_waiters
                    .into_iter()
                    .map(|rx| wait_settled(rx, Duration::from_secs(120))),
            )
            .await;
        }

        self.emit_snapshot().await;
        self.schedule_queued().await;
    }

    /// Updates a download task's queue priority (`High`, `Normal`, `Low`) and persists it.
    pub async fn set_priority(&self, id: &str, priority: DownloadPriority) -> Result<()> {
        {
            let mut tasks = self.inner.tasks.write().await;
            if let Some(target) = tasks.get_mut(id) {
                target.priority = priority;
                let _ = self.inner.storage.upsert_download(target);
            } else {
                return Err(DebridError::NotFound(format!("Download {id}")));
            }
        }
        self.record_event(id, "INFO", format!("Priority set to {}", priority.as_str()));
        self.emit_snapshot().await;
        self.schedule_queued().await;
        Ok(())
    }

    /// Moves a queued download to the very front of the queue ("Up Next" / Download Now).
    pub async fn move_to_top(&self, id: &str) -> Result<()> {
        {
            let mut tasks = self.inner.tasks.write().await;
            let min_order = tasks
                .values()
                .filter(|t| t.id != id)
                .map(|t| t.queue_order)
                .min()
                .unwrap_or(1);

            if let Some(target) = tasks.get_mut(id) {
                target.queue_order = min_order.saturating_sub(1);
                if matches!(
                    target.status,
                    DownloadStatus::Paused | DownloadStatus::Failed | DownloadStatus::Cancelled
                ) {
                    target.status = DownloadStatus::Queued;
                    target.waiting_for_network = false;
                    target.error = None;
                }
                let _ = self.inner.storage.upsert_download(target);
            } else {
                return Err(DebridError::NotFound(format!("Download {id}")));
            }
        }
        self.enforce_concurrency_and_order().await;
        Ok(())
    }

    /// Explicitly cancels a download and removes its partial `.debridpart` & `.debridmeta.json` files.
    pub async fn cancel(&self, id: &str) -> Result<()> {
        let op_lock = self.task_op_lock(id);
        let _op_guard = op_lock.lock().await;

        let (done_rx, file_path) = {
            let controls = self.inner.controls.lock().await;
            let mut tasks = self.inner.tasks.write().await;
            let Some(t) = tasks.get_mut(id) else {
                return Err(DebridError::NotFound(format!("Download {id}")));
            };
            t.status = DownloadStatus::Cancelled;
            t.waiting_for_network = false;
            t.speed_bytes_per_sec = 0;
            t.eta_seconds = None;
            let _ = self.inner.storage.upsert_download(t);
            let rx = controls.get(id).map(|ctrl| {
                let _ = ctrl.stop_tx.send(StopSignal::Cancelled);
                ctrl.done_rx.clone()
            });
            (rx, t.file_path.clone())
        };

        if let Some(rx) = done_rx {
            wait_settled(rx, Duration::from_secs(60)).await;
        }

        remove_file_with_retry(&part_file_path(&file_path)).await;
        remove_file_with_retry(&self.meta_path_for(&file_path)).await;
        if self.inner.state_dir.is_some() {
            remove_file_with_retry(&meta_file_path(&file_path)).await;
        }
        remove_dir_with_retry(&zip_stage_dir(&file_path)).await;
        remove_dir_with_retry(&hls::hls_stage_dir(&file_path)).await;

        drop(_op_guard);
        self.emit_snapshot().await;
        self.schedule_queued().await;
        Ok(())
    }

    pub async fn remove(&self, id: &str, delete_file: bool) -> Result<()> {
        let op_lock = self.task_op_lock(id);
        let _op_guard = op_lock.lock().await;

        let done_rx = {
            let controls = self.inner.controls.lock().await;
            controls.get(id).map(|ctrl| {
                let _ = ctrl.stop_tx.send(StopSignal::Cancelled);
                ctrl.done_rx.clone()
            })
        };

        if let Some(rx) = done_rx {
            wait_settled(rx, Duration::from_secs(60)).await;
        }

        let target_path = self
            .inner
            .tasks
            .read()
            .await
            .get(id)
            .map(|t| t.file_path.clone());

        if let Some(ref path_str) = target_path {
            remove_file_with_retry(&part_file_path(path_str)).await;
            remove_file_with_retry(&self.meta_path_for(path_str)).await;
            if self.inner.state_dir.is_some() {
                remove_file_with_retry(&meta_file_path(path_str)).await;
            }
            remove_dir_with_retry(&zip_stage_dir(path_str)).await;
            remove_dir_with_retry(&hls::hls_stage_dir(path_str)).await;

            if delete_file {
                let p = Path::new(path_str);
                if p.exists() {
                    let mut last_err: Option<std::io::Error> = None;
                    for _ in 0..5 {
                        match std::fs::remove_file(p) {
                            Ok(()) => {
                                last_err = None;
                                break;
                            }
                            Err(e) => {
                                last_err = Some(e);
                                tokio::time::sleep(Duration::from_millis(100)).await;
                            }
                        }
                    }
                    if let Some(err) = last_err {
                        if p.exists() {
                            return Err(DebridError::Other(format!(
                                "Could not delete file from device (is it open in another app?): {err}"
                            )));
                        }
                    }
                }
            }
        }

        self.inner.tasks.write().await.remove(id);
        if let Ok(mut g) = self.inner.task_events.lock() {
            g.remove(id);
        }
        self.inner.storage.delete_download(id)?;

        drop(_op_guard);
        if let Ok(mut locks) = self.inner.task_op_locks.lock() {
            locks.remove(id);
        }
        self.emit_snapshot().await;
        self.schedule_queued().await;
        Ok(())
    }

    /// Computes streaming checksum for a completed download (single-flight per download ID),
    /// resolving an expected hash in priority order:
    /// 1. Already-stored `expected_md5` on the download task / cloud source
    /// 2. TorBox API per-file `md5` backfill (logging clearly if TorBox returns `md5: null` or `file_id` is missing)
    /// 3. Local sidecar checksum manifests (`.md5` / `.sha256` / `.sha1`) in the file's folder, `save_dir`, or `MD5/`-style subfolders
    /// 4. On-demand cloud torrent sidecar manifests (`<= 1 MiB`, e.g. `MD5/pack-bins.md5`), cached per pack
    ///
    /// Persists resolved `expected_md5` + terminal state (`verified` / `mismatch` / `computed` / `error`)
    /// to SQLite, records timeline events, and broadcasts updated snapshots.
    ///
    /// Triggering verification twice while a large file is still hashing safely joins the
    /// single in-flight verification task instead of starting a second hash or leaving the
    /// task stuck in `"verifying"`. Transient `"verifying"` is kept in memory only so an
    /// abrupt app exit can never leave a row stuck in SQLite.
    pub async fn verify_download_integrity(&self, id: &str) -> Result<crate::models::ChecksumResult> {
        let mut rx = {
            let mut in_flight = self.inner.verifying_tasks.lock().await;
            if let Some(existing_rx) = in_flight.get(id) {
                existing_rx.clone()
            } else {
                // Validate task eligibility & capture metadata BEFORE spawning the single-flight worker
                let (file_path, save_dir, existing_md5, source_provider, cloud_source, prev_status) = {
                    let mut tasks = self.inner.tasks.write().await;
                    let Some(t) = tasks.get_mut(id) else {
                        return Err(DebridError::NotFound(format!("Download {id}")));
                    };
                    if t.status != DownloadStatus::Completed {
                        return Err(DebridError::InvalidInput(
                            "Download must finish before verifying file integrity.".into(),
                        ));
                    }
                    let expected = t
                        .expected_md5
                        .clone()
                        .map(|s| s.trim().to_ascii_lowercase())
                        .filter(|s| !s.is_empty())
                        .or_else(|| {
                            t.cloud_source
                                .as_ref()
                                .and_then(|cs| cs.expected_md5.clone())
                                .map(|s| s.trim().to_ascii_lowercase())
                                .filter(|s| !s.is_empty())
                        });
                    let prev_status = t
                        .integrity_status
                        .clone()
                        .filter(|s| s != "verifying");
                    // Keep transient "verifying" in memory only (never write "verifying" to SQLite!)
                    t.integrity_status = Some("verifying".to_string());
                    t.integrity_error = None;
                    (
                        PathBuf::from(&t.file_path),
                        PathBuf::from(&t.save_dir),
                        expected,
                        t.source_provider,
                        t.cloud_source.clone(),
                        prev_status,
                    )
                };

                let (tx, rx) = watch::channel::<Option<VerifyOutcome>>(None);
                in_flight.insert(id.to_string(), rx.clone());
                drop(in_flight);

                self.emit_snapshot().await;

                let mgr = self.clone();
                let tid = id.to_string();
                tokio::spawn(async move {
                    let outcome = mgr
                        .run_integrity_verification_job(
                            &tid,
                            file_path,
                            save_dir,
                            existing_md5,
                            source_provider,
                            cloud_source,
                            prev_status,
                        )
                        .await;
                    {
                        let mut in_flight = mgr.inner.verifying_tasks.lock().await;
                        in_flight.remove(&tid);
                    }
                    let _ = tx.send(Some(outcome));
                });

                rx
            }
        };

        loop {
            if let Some(res) = rx.borrow().clone() {
                return res.map_err(DebridError::Other);
            }
            if rx.changed().await.is_err() {
                return Err(DebridError::Other(
                    "Integrity verification ended unexpectedly".into(),
                ));
            }
        }
    }

    async fn persist_expected_md5_during_verify(
        &self,
        id: &str,
        md5_val: &str,
        prev_status: Option<&str>,
    ) {
        let mut tasks = self.inner.tasks.write().await;
        if let Some(t) = tasks.get_mut(id) {
            t.expected_md5 = Some(md5_val.to_string());
            if let Some(ref mut src) = t.cloud_source {
                src.expected_md5 = Some(md5_val.to_string());
            }
            // Persist expected_md5 to SQLite immediately without writing transient "verifying"
            let mut persist_copy = t.clone();
            persist_copy.integrity_status = prev_status.map(str::to_string);
            let _ = self.inner.storage.upsert_download(&persist_copy);
        }
    }

    async fn fetch_cloud_sidecar_text(
        &self,
        account_id: &str,
        item_id: &str,
        kind: CloudItemKind,
        file: &crate::models::CloudFile,
    ) -> std::result::Result<String, String> {
        let cache_key = (
            account_id.to_string(),
            item_id.to_string(),
            file.id.clone(),
        );
        const SIDECAR_TTL: Duration = Duration::from_secs(300);
        {
            let guard = self.inner.sidecar_cache.lock().await;
            if let Some((fetched_at, cached)) = guard.get(&cache_key) {
                if fetched_at.elapsed() < SIDECAR_TTL {
                    return Ok(cached.clone());
                }
            }
        }

        let direct_url = if let Some(url) = file
            .direct_link
            .as_deref()
            .map(str::trim)
            .filter(|u| !u.is_empty())
        {
            url.to_string()
        } else {
            let Some(ref refresher) = self.inner.link_refresher else {
                return Err("no link refresher configured".to_string());
            };
            let src = CloudDownloadSource {
                account_id: account_id.to_string(),
                item_id: item_id.to_string(),
                file_id: Some(file.id.clone()),
                kind,
                zip: false,
                selected_file_ids: None,
                expected_md5: None,
            };
            refresher(src)
                .await
                .map_err(|e| format!("failed to resolve link: {e}"))?
        };

        let resp = self
            .inner
            .client
            .get(&direct_url)
            .timeout(Duration::from_secs(20))
            .send()
            .await
            .map_err(|e| format!("HTTP request failed: {e}"))?;
        if !resp.status().is_success() {
            return Err(format!("HTTP {}", resp.status().as_u16()));
        }
        if let Some(cl) = resp.content_length() {
            if cl > checksum::MAX_SIDECAR_BYTES {
                return Err(format!("sidecar exceeds {} bytes ({cl})", checksum::MAX_SIDECAR_BYTES));
            }
        }

        let mut buf: Vec<u8> = Vec::new();
        let mut stream = resp.bytes_stream();
        while let Some(chunk) = stream.next().await {
            let chunk = chunk.map_err(|e| format!("stream error: {e}"))?;
            if (buf.len() as u64) + (chunk.len() as u64) > checksum::MAX_SIDECAR_BYTES {
                return Err(format!("sidecar exceeds {} bytes", checksum::MAX_SIDECAR_BYTES));
            }
            buf.extend_from_slice(&chunk);
        }
        if buf.is_empty() {
            return Err("empty sidecar response".to_string());
        }

        let text = String::from_utf8_lossy(&buf).into_owned();
        {
            let mut guard = self.inner.sidecar_cache.lock().await;
            guard.retain(|_, (ts, _)| ts.elapsed() < SIDECAR_TTL);
            if guard.len() >= 32 {
                if let Some(oldest_key) = guard
                    .iter()
                    .min_by_key(|(_, (ts, _))| *ts)
                    .map(|(k, _)| k.clone())
                {
                    guard.remove(&oldest_key);
                }
            }
            guard.insert(cache_key, (Instant::now(), text.clone()));
        }
        Ok(text)
    }

    async fn run_integrity_verification_job(
        &self,
        id: &str,
        file_path: PathBuf,
        save_dir: PathBuf,
        mut expected_md5: Option<String>,
        source_provider: Option<DebridProviderKind>,
        cloud_source: Option<CloudDownloadSource>,
        prev_status: Option<String>,
    ) -> VerifyOutcome {
        let mut verify_algo: &'static str = "md5";
        let mut expected_hash: Option<String> = expected_md5.clone();
        let mut source_desc: Option<String> = expected_md5.as_ref().map(|_| "provider".to_string());
        let mut fetched_cloud_item: Option<CloudItem> = None;
        let mut target_cloud_path: Option<String> = None;

        // 1. Backfill `expected_md5` from TorBox API for existing downloads whose `expected_md5` is NULL
        if expected_hash.is_none() && source_provider == Some(DebridProviderKind::TorBox) {
            if let Some(ref cs) = cloud_source {
                if !cs.zip && !cs.item_id.trim().is_empty() {
                    if let Some(fid) = cs.file_id.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                        if let Some(fetcher) = self.get_cloud_item_fetcher() {
                            match fetcher(cs.account_id.clone(), cs.item_id.clone(), cs.kind).await {
                                Ok(item) => {
                                    if let Some(matched) = item.files.iter().find(|f| f.id.trim() == fid) {
                                        target_cloud_path = Some(matched.name.clone());
                                        if let Some(fetched_md5) = matched
                                            .md5
                                            .as_deref()
                                            .map(|m| m.trim().to_ascii_lowercase())
                                            .filter(|m| !m.is_empty())
                                        {
                                            expected_md5 = Some(fetched_md5.clone());
                                            expected_hash = Some(fetched_md5.clone());
                                            verify_algo = "md5";
                                            source_desc = Some("TorBox API".to_string());
                                            self.persist_expected_md5_during_verify(
                                                id,
                                                &fetched_md5,
                                                prev_status.as_deref(),
                                            )
                                            .await;
                                            self.record_event(
                                                id,
                                                "INFO",
                                                format!("Fetched provider MD5 from TorBox: {fetched_md5}"),
                                            );
                                            self.emit_snapshot().await;
                                        } else {
                                            let label = if matched.short_name.is_empty() {
                                                &matched.name
                                            } else {
                                                &matched.short_name
                                            };
                                            self.record_event(
                                                id,
                                                "INFO",
                                                format!(
                                                    "TorBox API returned md5: null for file_id={fid} ({label}) — checking sidecar checksum files"
                                                ),
                                            );
                                        }
                                    } else {
                                        self.record_event(
                                            id,
                                            "WARN",
                                            format!(
                                                "TorBox file_id={fid} not found in item {} ({} files) — checking sidecar checksum files",
                                                cs.item_id,
                                                item.files.len()
                                            ),
                                        );
                                    }
                                    fetched_cloud_item = Some(item);
                                }
                                Err(e) => {
                                    self.record_event(
                                        id,
                                        "WARN",
                                        format!("Could not fetch provider MD5 from TorBox: {e}"),
                                    );
                                }
                            }
                        }
                    }
                }
            }
        }

        // 2. Fallback: discover local sidecar checksum manifests (.md5 / .sha256 / .sha1)
        // in the file's parent folder, save_dir, and common subfolders like `MD5/`.
        if expected_hash.is_none() {
            let fp = file_path.clone();
            let sd = save_dir.clone();
            if let Ok(Some(found)) = tokio::task::spawn_blocking(move || {
                checksum::discover_local_sidecar_checksum(&fp, &sd)
            })
            .await
            {
                verify_algo = found.algorithm;
                expected_hash = Some(found.hash.clone());
                source_desc = Some(format!("sidecar {}", found.source_label));
                if found.algorithm == "md5" {
                    expected_md5 = Some(found.hash.clone());
                    self.persist_expected_md5_during_verify(
                        id,
                        &found.hash,
                        prev_status.as_deref(),
                    )
                    .await;
                    self.emit_snapshot().await;
                }
                self.record_event(
                    id,
                    "INFO",
                    format!(
                        "Found expected {} in local sidecar {}: {}",
                        found.algorithm.to_ascii_uppercase(),
                        found.source_label,
                        found.hash
                    ),
                );
            }
        }

        // 3. Fallback: if no local sidecar exists and download came from a cloud torrent,
        // inspect `item.files` for small sidecar manifests (<= 1 MiB, e.g. `MD5/pack-bins.md5`),
        // fetch on demand (cached per pack), and parse to resolve the expected hash.
        if expected_hash.is_none() {
            if let Some(ref cs) = cloud_source {
                if !cs.zip && !cs.item_id.trim().is_empty() {
                    if fetched_cloud_item.is_none() {
                        if let Some(fetcher) = self.get_cloud_item_fetcher() {
                            match fetcher(cs.account_id.clone(), cs.item_id.clone(), cs.kind).await {
                                Ok(item) => {
                                    fetched_cloud_item = Some(item);
                                }
                                Err(e) => {
                                    self.record_event(
                                        id,
                                        "WARN",
                                        format!("Could not inspect cloud torrent for sidecar checksums: {e}"),
                                    );
                                }
                            }
                        }
                    }

                    if let Some(ref item) = fetched_cloud_item {
                        let target_filename = file_path
                            .file_name()
                            .and_then(|n| n.to_str())
                            .unwrap_or("")
                            .to_string();
                        let target_fid = cs.file_id.as_deref().map(str::trim);
                        if target_cloud_path.is_none() {
                            if let Some(fid) = target_fid.filter(|s| !s.is_empty()) {
                                target_cloud_path = item
                                    .files
                                    .iter()
                                    .find(|f| f.id.trim() == fid)
                                    .map(|f| f.name.clone());
                            }
                        }

                        let mut target_paths = Vec::new();
                        if let Some(ref cp) = target_cloud_path {
                            target_paths.push(cp.clone());
                        }
                        target_paths.push(file_path.to_string_lossy().to_string());
                        if let Ok(rel) = file_path.strip_prefix(&save_dir) {
                            let rel_str = rel.to_string_lossy().to_string();
                            if !rel_str.is_empty() {
                                target_paths.push(rel_str);
                            }
                        }

                        let mut cloud_candidates: Vec<(u8, &'static str, &crate::models::CloudFile)> = item
                            .files
                            .iter()
                            .filter(|f| {
                                if target_fid == Some(f.id.trim()) {
                                    return false;
                                }
                                if !target_filename.is_empty()
                                    && f.short_name.eq_ignore_ascii_case(&target_filename)
                                {
                                    return false;
                                }
                                f.size <= checksum::MAX_SIDECAR_BYTES
                            })
                            .filter_map(|f| {
                                let algo = checksum::sidecar_algorithm_for_filename(&f.short_name)
                                    .or_else(|| checksum::sidecar_algorithm_for_filename(&f.name))?;
                                Some((checksum::algo_priority(algo), algo, f))
                            })
                            .collect();
                        cloud_candidates.sort_by(|a, b| {
                            a.0.cmp(&b.0)
                                .then_with(|| a.2.size.cmp(&b.2.size))
                                .then_with(|| a.2.name.cmp(&b.2.name))
                        });

                        for (_, algo, sidecar_file) in cloud_candidates.into_iter().take(5) {
                            let sidecar_label = concise_cloud_sidecar_label(sidecar_file, &item.name);
                            match self
                                .fetch_cloud_sidecar_text(&cs.account_id, &cs.item_id, cs.kind, sidecar_file)
                                .await
                            {
                                Ok(manifest_text) => {
                                    let entries = checksum::parse_checksum_manifest(&manifest_text, Some(algo));
                                    let sidecar_dir = sidecar_file
                                        .name
                                        .rsplit_once(['/', '\\'])
                                        .map(|(dir, _)| dir);
                                    if let Some((matched_algo, matched_hash)) =
                                        checksum::lookup_entry_in_manifest(
                                            &entries,
                                            sidecar_dir,
                                            &target_paths,
                                            &target_filename,
                                        )
                                    {
                                        verify_algo = matched_algo;
                                        expected_hash = Some(matched_hash.clone());
                                        source_desc = Some(format!("cloud sidecar {sidecar_label}"));
                                        if matched_algo == "md5" {
                                            expected_md5 = Some(matched_hash.clone());
                                            self.persist_expected_md5_during_verify(
                                                id,
                                                &matched_hash,
                                                prev_status.as_deref(),
                                            )
                                            .await;
                                            self.emit_snapshot().await;
                                        }
                                        self.record_event(
                                            id,
                                            "INFO",
                                            format!(
                                                "Fetched expected {} from cloud sidecar {}: {}",
                                                matched_algo.to_ascii_uppercase(),
                                                sidecar_label,
                                                matched_hash
                                            ),
                                        );
                                        break;
                                    }
                                }
                                Err(e) => {
                                    self.record_event(
                                        id,
                                        "WARN",
                                        format!("Could not fetch cloud sidecar {sidecar_label}: {e}"),
                                    );
                                }
                            }
                        }
                    }
                }
            }
        }

        // 4. Compute streaming checksum of local file and compare against resolved expected hash
        let expected_clone = expected_hash.clone();
        let path_clone = file_path.clone();
        let algo_for_hash = verify_algo;
        let join_res = tokio::task::spawn_blocking(move || {
            crate::extract::compute_file_checksum(&path_clone, algo_for_hash, expected_clone.as_deref())
        })
        .await;

        let hash_res = match join_res {
            Ok(r) => r,
            Err(e) => Err(DebridError::Other(format!(
                "Integrity verification task panicked: {e}"
            ))),
        };

        let algo_upper = verify_algo.to_ascii_uppercase();
        let origin_label = source_desc.as_deref().unwrap_or("expected checksum");

        match hash_res {
            Ok(res) => {
                let (status_str, err_msg, log_level, log_msg) = match res.expected_match {
                    Some(true) => (
                        "verified".to_string(),
                        None,
                        "INFO",
                        format!("Integrity verified: {algo_upper} {} matches {origin_label}", res.digest),
                    ),
                    Some(false) => {
                        let exp = expected_hash.as_deref().unwrap_or("");
                        let detail = format!("{algo_upper} mismatch (expected {exp}, got {})", res.digest);
                        (
                            "mismatch".to_string(),
                            Some(detail.clone()),
                            "ERROR",
                            format!("Integrity check FAILED ({origin_label}) — {detail}"),
                        )
                    }
                    None => (
                        "computed".to_string(),
                        None,
                        "INFO",
                        format!("Computed {algo_upper} {} (no provider or sidecar checksum found)", res.digest),
                    ),
                };
                {
                    let mut tasks = self.inner.tasks.write().await;
                    if let Some(t) = tasks.get_mut(id) {
                        if let Some(ref md5_val) = expected_md5 {
                            t.expected_md5 = Some(md5_val.clone());
                            if let Some(ref mut src) = t.cloud_source {
                                src.expected_md5 = Some(md5_val.clone());
                            }
                        }
                        t.integrity_status = Some(status_str);
                        t.integrity_digest = Some(res.digest.clone());
                        t.integrity_error = err_msg;
                        let _ = self.inner.storage.upsert_download(t);
                    }
                }
                self.record_event(id, log_level, log_msg);
                self.emit_snapshot().await;
                Ok(res)
            }
            Err(e) => {
                let msg = e.to_string();
                {
                    let mut tasks = self.inner.tasks.write().await;
                    if let Some(t) = tasks.get_mut(id) {
                        t.integrity_status = Some("error".to_string());
                        t.integrity_error = Some(msg.clone());
                        let _ = self.inner.storage.upsert_download(t);
                    }
                }
                self.record_event(id, "ERROR", format!("Integrity check error: {msg}"));
                self.emit_snapshot().await;
                Err(msg)
            }
        }
    }

    pub async fn set_subtitle_summary(&self, id: &str, summary: String) {
        {
            let mut tasks = self.inner.tasks.write().await;
            if let Some(t) = tasks.get_mut(id) {
                t.subtitle_summary = Some(summary);
                let _ = self.inner.storage.upsert_download(t);
            }
        }
        self.emit_snapshot().await;
    }

    pub async fn set_extract_summary(&self, id: &str, summary: String) {
        {
            let mut tasks = self.inner.tasks.write().await;
            if let Some(t) = tasks.get_mut(id) {
                t.extract_summary = Some(summary);
                let _ = self.inner.storage.upsert_download(t);
            }
        }
        self.emit_snapshot().await;
    }

    /// Extracts a completed archive download (HatchZip in-place when enabled, or pure-Rust ZIP
    /// extraction only when the user explicitly disabled in-place HatchZip mode).
    pub async fn extract_archive(&self, id: &str, password: Option<String>) -> Result<String> {
        let task = self
            .inner
            .tasks
            .read()
            .await
            .get(id)
            .cloned()
            .ok_or_else(|| DebridError::NotFound(format!("Download {id}")))?;
        let archive_path = PathBuf::from(&task.file_path);
        if !crate::extract::is_supported_archive(&archive_path) {
            return Err(DebridError::InvalidInput(
                "This file is not a supported archive (.zip, .7z, .rar, .tar).".into(),
            ));
        }
        let settings = self.inner.settings.read().await.clone();
        let runs_dir = self
            .inner
            .runs_dir
            .read()
            .map(|g| g.clone())
            .unwrap_or_else(|_| std::env::temp_dir().join("debridrelay-hatchzip-runs"));

        let use_hatchzip = settings.extract_use_hatchzip && !cfg!(target_os = "android");
        if use_hatchzip {
            let Some(tool) = crate::extract::find_hatchzip(Some(&settings.hatchzip_path)) else {
                let msg = "HatchZip not installed — install from hatchzip.dev".to_string();
                self.set_extract_summary(id, msg.clone()).await;
                self.record_event(id, "WARN", msg.clone());
                return Err(DebridError::Other(msg));
            };
            self.set_extract_summary(id, "Extracting in place (HatchZip)...".into())
                .await;
            self.record_event(id, "INFO", "Started HatchZip in-place extraction");
            let res = tokio::task::spawn_blocking(move || {
                crate::extract::extract_with_hatchzip(
                    &tool,
                    &archive_path,
                    password.as_deref(),
                    &runs_dir,
                )
            })
            .await
            .map_err(|e| DebridError::Other(format!("Extraction task panicked: {e}")))?;

            match res {
                Ok(out_dir) => {
                    let folder_name = out_dir
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or("extracted");
                    let summary = format!("Extracted to {folder_name}");
                    self.set_extract_summary(id, summary.clone()).await;
                    self.record_event(id, "INFO", format!("HatchZip finished -> {folder_name}"));
                    Ok(out_dir.to_string_lossy().to_string())
                }
                Err(e) => {
                    let summary = format!("Extract failed: {e}");
                    self.set_extract_summary(id, summary).await;
                    self.record_event(id, "ERROR", format!("HatchZip failed: {e}"));
                    Err(e)
                }
            }
        } else {
            self.set_extract_summary(id, "Extracting archive...".into())
                .await;
            self.record_event(id, "INFO", "Started standard archive extraction");
            let res = tokio::task::spawn_blocking(move || {
                crate::extract::extract_zip_standard(&archive_path)
            })
            .await
            .map_err(|e| DebridError::Other(format!("Extraction task panicked: {e}")))?;

            match res {
                Ok(out_dir) => {
                    let folder_name = out_dir
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or("extracted");
                    let summary = format!("Extracted to {folder_name}");
                    self.set_extract_summary(id, summary.clone()).await;
                    self.record_event(id, "INFO", format!("Extraction finished -> {folder_name}"));
                    Ok(out_dir.to_string_lossy().to_string())
                }
                Err(e) => {
                    let summary = format!("Extract failed: {e}");
                    self.set_extract_summary(id, summary).await;
                    self.record_event(id, "ERROR", format!("Extraction failed: {e}"));
                    Err(e)
                }
            }
        }
    }

    fn ensure_network_watcher(&self) {
        if self
            .inner
            .network_watcher_active
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
        {
            return;
        }
        let mgr = self.clone();
        tokio::spawn(async move {
            let mut delay_secs = 5u64;
            loop {
                tokio::time::sleep(Duration::from_secs(delay_secs)).await;
                let waiting: Vec<(String, String)> = {
                    let tasks = mgr.inner.tasks.read().await;
                    tasks
                        .values()
                        .filter(|t| t.waiting_for_network && t.status == DownloadStatus::Paused)
                        .map(|t| (t.id.clone(), t.url.clone()))
                        .collect()
                };
                if waiting.is_empty() {
                    break;
                }
                let auto_enabled = mgr.inner.settings.read().await.auto_resume_on_reconnect;
                if !auto_enabled {
                    break;
                }
                let probe_url = &waiting[0].1;
                if probe_tcp_reachable(probe_url).await {
                    for (tid, _) in waiting {
                        mgr.record_event(&tid, "INFO", "Connection restored — auto-resuming");
                        let _ = mgr.resume(&tid).await;
                    }
                    break;
                }
                delay_secs = match delay_secs {
                    5 => 8,
                    8 => 12,
                    _ => 15,
                };
            }
            mgr.inner
                .network_watcher_active
                .store(false, Ordering::SeqCst);
        });
    }

    pub async fn clear_completed(&self) -> Result<usize> {
        let count = self.inner.storage.clear_completed_downloads()?;
        {
            let mut tasks = self.inner.tasks.write().await;
            tasks.retain(|_, t| {
                !matches!(
                    t.status,
                    DownloadStatus::Completed | DownloadStatus::Cancelled
                )
            });
        }
        self.emit_snapshot().await;
        Ok(count)
    }

    pub fn schedule_queued(
        &self,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send + '_>> {
        Box::pin(async move {
            let max_concurrent = self
                .inner
                .settings
                .read()
                .await
                .max_concurrent_downloads
                .clamp(1, 10);

            let to_start: Vec<String> = {
                let controls = self.inner.controls.lock().await;
                let active_count = controls.len();
                if active_count >= max_concurrent {
                    return;
                }
                let slots = max_concurrent - active_count;

                let tasks = self.inner.tasks.read().await;
                let mut queued: Vec<&DownloadTask> = tasks
                    .values()
                    .filter(|t| t.status == DownloadStatus::Queued && !controls.contains_key(&t.id))
                    .collect();
                queued.sort_by(|a, b| {
                    a.queue_order
                        .cmp(&b.queue_order)
                        .then_with(|| a.created_at.cmp(&b.created_at))
                });
                queued
                    .into_iter()
                    .take(slots)
                    .map(|t| t.id.clone())
                    .collect()
            };

            for id in to_start {
                self.start_task(id).await;
            }
        })
    }

    async fn start_task(&self, id: String) {
        let max_concurrent = self
            .inner
            .settings
            .read()
            .await
            .max_concurrent_downloads
            .clamp(1, 10);
        let run_id = self.inner.next_run_id.fetch_add(1, Ordering::SeqCst);
        let (stop_tx, stop_rx) = watch::channel(StopSignal::Running);
        let (done_tx, done_rx) = watch::channel(false);

        // Register ActiveControl BEFORE spawning the worker so fast completion, concurrent
        // `resume()`, or concurrent `schedule_queued()` can NEVER double-start or exceed
        // `max_concurrent`! Canonical lock order: `controls` before `tasks`.
        {
            let mut controls = self.inner.controls.lock().await;
            if controls.contains_key(&id) || controls.len() >= max_concurrent {
                return;
            }
            {
                let mut tasks = self.inner.tasks.write().await;
                if let Some(t) = tasks.get_mut(&id) {
                    if t.status != DownloadStatus::Queued {
                        return;
                    }
                    t.status = DownloadStatus::Starting;
                    t.error = None;
                    let _ = self.inner.storage.upsert_download(t);
                } else {
                    return;
                }
            }
            controls.insert(
                id.clone(),
                ActiveControl {
                    run_id,
                    stop_tx,
                    done_rx,
                },
            );
        }

        self.emit_snapshot().await;

        let manager = self.clone();
        let task_id = id.clone();

        tokio::spawn(async move {
            let run_res = manager.execute_download(&task_id, stop_rx.clone()).await;

            // Only update Failed / WaitingNetwork status if this run was NOT stopped/cancelled
            let mut start_net_watcher = false;
            if let Err(e) = run_res {
                let sig = *stop_rx.borrow();
                if sig == StopSignal::Running {
                    let auto_resume = manager
                        .inner
                        .settings
                        .read()
                        .await
                        .auto_resume_on_reconnect;
                    let is_net_drop = auto_resume && is_transient_network_error(&e);
                    let mut tasks = manager.inner.tasks.write().await;
                    if let Some(t) = tasks.get_mut(&task_id) {
                        t.speed_bytes_per_sec = 0;
                        t.eta_seconds = None;
                        if is_net_drop {
                            t.status = DownloadStatus::Paused;
                            t.waiting_for_network = true;
                            t.error = Some(
                                "Waiting for internet connection — will auto-resume".to_string(),
                            );
                            start_net_watcher = true;
                        } else {
                            t.status = DownloadStatus::Failed;
                            t.waiting_for_network = false;
                            t.error = Some(e.to_string());
                        }
                        let _ = manager.inner.storage.upsert_download(t);
                    }
                    drop(tasks);
                    if is_net_drop {
                        manager.record_event(
                            &task_id,
                            "WARN",
                            format!("Network drop ({e}) — waiting to reconnect"),
                        );
                    } else {
                        manager.record_event(&task_id, "ERROR", format!("Failed: {e}"));
                    }
                }
            }

            // Remove ONLY our own ActiveControl entry, then notify all pause()/resume() waiters!
            {
                let mut controls = manager.inner.controls.lock().await;
                if controls.get(&task_id).is_some_and(|c| c.run_id == run_id) {
                    controls.remove(&task_id);
                }
            }
            let _ = done_tx.send(true);

            if start_net_watcher {
                manager.ensure_network_watcher();
            }

            manager.emit_snapshot().await;
            manager.schedule_queued().await;
        });
    }

    async fn execute_download(
        &self,
        task_id: &str,
        stop_rx: watch::Receiver<StopSignal>,
    ) -> Result<()> {
        let mut task = self
            .inner
            .tasks
            .read()
            .await
            .get(task_id)
            .cloned()
            .ok_or_else(|| DebridError::NotFound(task_id.into()))?;

        let part_path = part_file_path(&task.file_path);
        let meta_path = self.meta_path_for(&task.file_path);
        let legacy_meta_path = meta_file_path(&task.file_path);
        let final_path = PathBuf::from(&task.file_path);
        let stage_dir = zip_stage_dir(&task.file_path);

        if let Some(parent) = part_path.parent() {
            std::fs::create_dir_all(parent)?;
        }

        // =========================================================================
        // STEP 0: RESUMABLE CLOUD ZIP ASSEMBLY (all providers, full or selected files!)
        // =========================================================================
        if load_zip_stage_manifest(&stage_dir).is_some() {
            return self
                .execute_cloud_zip_assembly(task_id, &mut task, &stage_dir, &part_path, &final_path, stop_rx)
                .await;
        }
        if task.cloud_source.as_ref().is_some_and(|s| s.zip)
            && self.get_cloud_item_fetcher().is_some()
            && self.inner.link_refresher.is_some()
        {
            if self
                .try_prepare_cloud_zip_stage(task_id, &task, &stage_dir)
                .await
            {
                return self
                    .execute_cloud_zip_assembly(
                        task_id,
                        &mut task,
                        &stage_dir,
                        &part_path,
                        &final_path,
                        stop_rx,
                    )
                    .await;
            } else if task.url.starts_with("cloud-zip://") {
                return Err(DebridError::Other(
                    "Could not fetch cloud item file list for resumable ZIP download".into(),
                ));
            }
        }

        // =========================================================================
        // STEP 0.5: RESUMABLE HLS (.m3u8) STREAM DOWNLOADER + LOSSLESS MP4 REMUX
        // =========================================================================
        if hls::is_hls_url(&task.url) {
            return self
                .execute_hls_download(task_id, &mut task, &part_path, &final_path, stop_rx)
                .await;
        }

        // =========================================================================
        // STEP 1: MDM-STYLE RESUME CHECK FIRST (NEVER truncate existing `.debridpart`!)
        // =========================================================================
        let existing_state = ResumeState::load(&meta_path)
            .or_else(|| {
                (meta_path != legacy_meta_path)
                    .then(|| ResumeState::load(&legacy_meta_path))
                    .flatten()
            })
            .or_else(|| ResumeState::from_legacy_task(&task, &part_path));

        if let Some(saved) = existing_state {
            // Crash between final rename and deleting `.debridmeta.json`: already complete!
            if !part_path.exists()
                && final_path.exists()
                && std::fs::metadata(&final_path)
                    .map(|m| m.len() == saved.size)
                    .unwrap_or(false)
                && saved.downloaded() == saved.size
            {
                let _ = std::fs::remove_file(&meta_path);
                self.mark_completed(task_id, saved.size).await;
                return Ok(());
            }

            if part_path.exists() {
                let part_len = std::fs::metadata(&part_path)?.len();
                if part_len == saved.size {
                    let mut planner = Planner::resume(saved.size, MIN_SEGMENT_SIZE, &saved.segments)
                        .map_err(|_| {
                            DebridError::Other("Saved resume segments were inconsistent".into())
                        })?;

                    let allocated = disk::allocated_file_bytes(&part_path);
                    if let Err(msg) = disk::check_space(Path::new(&task.save_dir), saved.size, allocated) {
                        self.record_event(task_id, "ERROR", msg.clone());
                        return Err(DebridError::Other(msg));
                    }

                    let file = OpenOptions::new().read(true).write(true).open(&part_path)?;
                    // Ensure existing pre-v0.5.2 large `.debridpart` files are converted to sparse
                    // and unwritten holes are punched via `FSCTL_SET_ZERO_DATA` so far-offset writes
                    // start in <5ms instead of zero-filling gigabytes!
                    let mut converted_sparse = false;
                    if saved.size >= sparse::MIN_SIZE && !sparse::is_sparse(&file) {
                        if sparse::set(&file, true) {
                            converted_sparse = true;
                            for seg in &saved.segments {
                                if seg.cursor < seg.end {
                                    // Align BOTH hole boundaries strictly inside the unwritten region
                                    // to 64 KiB NTFS sparse compression units so we NEVER touch any
                                    // cluster holding downloaded bytes in this or an adjacent segment!
                                    let aligned_start = (seg.cursor + 65_535) & !65_535;
                                    let aligned_end = seg.end & !65_535;
                                    if aligned_start < aligned_end {
                                        sparse::punch_hole(&file, aligned_start, aligned_end);
                                    }
                                }
                            }
                        }
                    }
                    let is_sparse_now = sparse::is_sparse(&file);
                    if converted_sparse {
                        self.record_event(task_id, "INFO", "Converted legacy part file to NTFS sparse");
                    }

                    // If stopped right after the final byte landed, finalize immediately!
                    if planner.is_complete() {
                        self.finalize_part_file(task_id, file, &part_path, &meta_path, &final_path, saved.size)
                            .await?;
                        return Ok(());
                    }

                    // Spread remaining work up to user's configured connections (MDM Planner::spread)
                    let desired_conns = task.connections.clamp(1, 32);
                    if saved.size >= MIN_SEGMENT_SIZE && desired_conns > 1 {
                        planner.spread(desired_conns);
                    }

                    if *stop_rx.borrow() != StopSignal::Running {
                        return Ok(());
                    }

                    task.total_bytes = saved.size;
                    task.downloaded_bytes = planner.downloaded();
                    task.supports_range = true;
                    task.is_sparse = is_sparse_now;
                    task.waiting_for_network = false;
                    task.remote_host = crate::diagnostics::url_host_only(
                        if !saved.final_url.is_empty() {
                            &saved.final_url
                        } else {
                            &task.url
                        },
                    );
                    task.segments = planner.to_segment_progress();
                    task.status = DownloadStatus::Downloading;
                    task.error = None;
                    {
                        let mut map = self.inner.tasks.write().await;
                        if *stop_rx.borrow() != StopSignal::Running {
                            return Ok(());
                        }
                        if let Some(t) = map.get_mut(task_id) {
                            if !matches!(
                                t.status,
                                DownloadStatus::Starting
                                    | DownloadStatus::Downloading
                                    | DownloadStatus::Queued
                            ) {
                                return Ok(());
                            }
                            t.total_bytes = task.total_bytes;
                            t.downloaded_bytes = task.downloaded_bytes;
                            t.supports_range = task.supports_range;
                            t.is_sparse = task.is_sparse;
                            t.waiting_for_network = false;
                            t.remote_host = task.remote_host.clone();
                            t.segments = task.segments.clone();
                            t.status = DownloadStatus::Downloading;
                            t.error = None;
                            let _ = self.inner.storage.upsert_download(t);
                        } else {
                            return Ok(());
                        }
                    }
                    self.record_event(
                        task_id,
                        "INFO",
                        format!(
                            "Resumed at {} / {} ({} segments, 64B overlap check)",
                            fmt_bytes_brief(task.downloaded_bytes),
                            fmt_bytes_brief(saved.size),
                            task.segments.len()
                        ),
                    );
                    self.emit_snapshot().await;

                    let completed = self
                        .run_planned(
                            task_id,
                            &task,
                            saved,
                            planner,
                            Arc::new(file),
                            &part_path,
                            &meta_path,
                            stop_rx.clone(),
                        )
                        .await?;

                    return self
                        .finish_after_transfer(
                            task_id,
                            completed,
                            &part_path,
                            &meta_path,
                            &final_path,
                            &stop_rx,
                        )
                        .await;
                }
            }
        }

        // =========================================================================
        // STEP 2: FRESH DOWNLOAD — Range-First Probe (`GET Range: bytes=0-0`)
        // =========================================================================
        if *stop_rx.borrow() != StopSignal::Running {
            return Ok(());
        }

        let probe = self.probe_url_with_refresh(&mut task, &stop_rx).await?;

        if *stop_rx.borrow() != StopSignal::Running {
            return Ok(());
        }

        // If server gave a better Content-Disposition filename on fresh download
        if task.downloaded_bytes == 0 && task.segments.is_empty() {
            if let Some(remote_name) = probe.filename.clone() {
                let clean = sanitize_filename(&remote_name);
                let lower_name = task.name.to_ascii_lowercase();
                let generic_name = lower_name.starts_with("download")
                    || !task.name.contains('.')
                    || lower_name.ends_with(".php")
                    || lower_name.ends_with(".asp")
                    || lower_name.ends_with(".aspx")
                    || lower_name.ends_with(".cgi")
                    || lower_name == "uc"
                    || lower_name == "get";
                if !clean.is_empty() && generic_name {
                    let target_parent = final_path
                        .parent()
                        .filter(|p| !p.as_os_str().is_empty())
                        .unwrap_or_else(|| Path::new(&task.save_dir));
                    let new_path = unique_file_path(target_parent, &clean);
                    task.name = new_path
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or(&clean)
                        .to_string();
                    task.file_path = new_path.to_string_lossy().to_string();
                }
            }
        }

        let part_path = part_file_path(&task.file_path);
        let meta_path = self.meta_path_for(&task.file_path);
        let final_path = PathBuf::from(&task.file_path);

        // If a cloud ZIP link (any provider!) does NOT support HTTP Range, automatically switch
        // to resumable multi-connection individual-file download + local ZIP packing so pausing
        // NEVER restarts from 0%!
        if !probe.supports_range
            && task.cloud_source.as_ref().is_some_and(|s| s.zip)
            && self.get_cloud_item_fetcher().is_some()
            && self.inner.link_refresher.is_some()
        {
            let stage_dir = zip_stage_dir(&task.file_path);
            if self
                .try_prepare_cloud_zip_stage(task_id, &task, &stage_dir)
                .await
            {
                return self
                    .execute_cloud_zip_assembly(
                        task_id,
                        &mut task,
                        &stage_dir,
                        &part_path,
                        &final_path,
                        stop_rx,
                    )
                    .await;
            }
        }

        let prev_downloaded = task.downloaded_bytes;
        let can_resume_single_stream = probe.supports_range
            && probe.total_bytes == 0
            && prev_downloaded > 0
            && part_path.exists();
        // Recover orphan `.debridpart` when a Range-capable server previously lacked Content-Length
        // or when `.debridmeta.json` was missing: resume from existing prefix & verify 64-byte overlap!
        let orphan_prefix_resume = if probe.supports_range
            && probe.total_bytes > 0
            && prev_downloaded > 0
            && part_path.exists()
        {
            std::fs::metadata(&part_path)
                .ok()
                .map(|m| m.len().min(prev_downloaded))
                .filter(|&len| len > 0 && len <= probe.total_bytes)
        } else {
            None
        };

        task.total_bytes = probe.total_bytes;
        task.supports_range = probe.supports_range;
        task.downloaded_bytes = if let Some(prefix) = orphan_prefix_resume {
            prefix
        } else if can_resume_single_stream {
            std::fs::metadata(&part_path)
                .map(|m| m.len().min(prev_downloaded))
                .unwrap_or(0)
        } else {
            0
        };
        task.waiting_for_network = false;
        task.remote_host = crate::diagnostics::url_host_only(&probe.final_url);
        task.error = None;

        self.record_event(
            task_id,
            "INFO",
            format!(
                "Probed {} • {} • {}",
                if probe.supports_range { "206 Range" } else { "200 Stream (no resume)" },
                if probe.total_bytes > 0 {
                    fmt_bytes_brief(probe.total_bytes)
                } else {
                    "unknown size".into()
                },
                task.remote_host.as_deref().unwrap_or("unknown-host")
            ),
        );
        if !probe.supports_range && prev_downloaded > 0 {
            self.record_event(
                task_id,
                "WARN",
                format!(
                    "Server ignored byte-range (HTTP 200 only) — restarting from 0% (was {})",
                    fmt_bytes_brief(prev_downloaded)
                ),
            );
        }

        if probe.total_bytes > 0 {
            let allocated = if orphan_prefix_resume.is_some() {
                disk::allocated_file_bytes(&part_path)
            } else {
                0
            };
            if let Err(msg) = disk::check_space(Path::new(&task.save_dir), probe.total_bytes, allocated) {
                self.record_event(task_id, "ERROR", msg.clone());
                return Err(DebridError::Other(msg));
            }
        }

        // EVERY known-size download that supports Range (whether 1 connection or 32!) uses the
        // exact same MDM Planner + atomic `.debridmeta.json` + 64-byte overlap verification path!
        if probe.supports_range && probe.total_bytes > 0 {
            let seg_count = if probe.total_bytes >= MIN_SEGMENT_SIZE && task.connections > 1 {
                let max_by_size = (probe.total_bytes / MIN_SEGMENT_SIZE).max(1) as usize;
                task.connections.min(max_by_size).max(1)
            } else {
                1
            };

            let (file, mut planner) = if let Some(prefix) = orphan_prefix_resume {
                let f = OpenOptions::new()
                    .read(true)
                    .write(true)
                    .open(&part_path)?;
                if probe.total_bytes >= sparse::MIN_SIZE && !sparse::is_sparse(&f) {
                    if sparse::set(&f, true) {
                        task.is_sparse = true;
                    }
                }
                if f.metadata()?.len() < probe.total_bytes {
                    f.set_len(probe.total_bytes)?;
                }
                let p = Planner::resume(
                    probe.total_bytes,
                    MIN_SEGMENT_SIZE,
                    &[SavedSegment {
                        start: 0,
                        cursor: prefix,
                        end: probe.total_bytes,
                    }],
                )
                .unwrap_or_else(|_| Planner::new(probe.total_bytes, MIN_SEGMENT_SIZE));
                self.record_event(
                    task_id,
                    "INFO",
                    format!(
                        "Recovered partial file at {} / {} (64B overlap check)",
                        fmt_bytes_brief(prefix),
                        fmt_bytes_brief(probe.total_bytes)
                    ),
                );
                (f, p)
            } else {
                let f = OpenOptions::new()
                    .read(true)
                    .write(true)
                    .create(true)
                    .truncate(true)
                    .open(&part_path)?;
                // CRITICAL (MDM sparse.rs): mark large part files sparse BEFORE `set_len` so writing
                // segments 1..N at multi-GB offsets doesn't force Windows NTFS to zero-fill gigabytes!
                if probe.total_bytes >= sparse::MIN_SIZE {
                    if sparse::set(&f, true) {
                        task.is_sparse = true;
                        self.record_event(task_id, "INFO", "NTFS sparse allocation enabled");
                    }
                }
                f.set_len(probe.total_bytes)?;
                (f, Planner::new(probe.total_bytes, MIN_SEGMENT_SIZE))
            };
            planner.spread(seg_count);

            let saved = ResumeState::new(
                task.url.clone(),
                probe.final_url.clone(),
                final_path.clone(),
                probe.total_bytes,
                probe.etag.clone(),
                probe.last_modified.clone(),
                planner.save(),
            );
            // Persist initial sidecar immediately so even a stop 50ms later has valid metadata
            saved.write_atomic(&meta_path)?;

            task.segments = planner.to_segment_progress();
            task.status = DownloadStatus::Downloading;
            {
                let mut map = self.inner.tasks.write().await;
                if *stop_rx.borrow() != StopSignal::Running {
                    return Ok(());
                }
                if let Some(t) = map.get_mut(task_id) {
                    if !matches!(
                        t.status,
                        DownloadStatus::Starting
                            | DownloadStatus::Downloading
                            | DownloadStatus::Queued
                    ) {
                        return Ok(());
                    }
                    t.name = task.name.clone();
                    t.file_path = task.file_path.clone();
                    t.total_bytes = task.total_bytes;
                    t.downloaded_bytes = task.downloaded_bytes;
                    t.supports_range = task.supports_range;
                    t.is_sparse = task.is_sparse;
                    t.waiting_for_network = false;
                    t.remote_host = task.remote_host.clone();
                    t.segments = task.segments.clone();
                    t.status = DownloadStatus::Downloading;
                    t.error = None;
                    let _ = self.inner.storage.upsert_download(t);
                } else {
                    return Ok(());
                }
            }
            self.emit_snapshot().await;

            let completed = self
                .run_planned(
                    task_id,
                    &task,
                    saved,
                    planner,
                    Arc::new(file),
                    &part_path,
                    &meta_path,
                    stop_rx.clone(),
                )
                .await?;

            return self
                .finish_after_transfer(
                    task_id,
                    completed,
                    &part_path,
                    &meta_path,
                    &final_path,
                    &stop_rx,
                )
                .await;
        }

        // =========================================================================
        // STEP 3: Fallback for servers without Range support or unknown size
        // =========================================================================
        task.segments = if probe.total_bytes > 0 {
            vec![SegmentProgress {
                index: 0,
                start: 0,
                end: probe.total_bytes - 1,
                downloaded: 0,
                done: false,
            }]
        } else {
            Vec::new()
        };
        task.status = DownloadStatus::Downloading;
        {
            let mut map = self.inner.tasks.write().await;
            if *stop_rx.borrow() != StopSignal::Running {
                return Ok(());
            }
            if let Some(t) = map.get_mut(task_id) {
                if !matches!(
                    t.status,
                    DownloadStatus::Starting
                        | DownloadStatus::Downloading
                        | DownloadStatus::Queued
                ) {
                    return Ok(());
                }
                t.name = task.name.clone();
                t.file_path = task.file_path.clone();
                t.total_bytes = task.total_bytes;
                t.downloaded_bytes = task.downloaded_bytes;
                t.supports_range = task.supports_range;
                t.waiting_for_network = false;
                t.remote_host = task.remote_host.clone();
                t.segments = task.segments.clone();
                t.status = DownloadStatus::Downloading;
                t.error = None;
                let _ = self.inner.storage.upsert_download(t);
            } else {
                return Ok(());
            }
        }
        self.emit_snapshot().await;

        let completed = self
            .run_single_stream(task_id, &task, &probe.final_url, &part_path, stop_rx.clone())
            .await?;

        self.finish_after_transfer(
            task_id,
            completed,
            &part_path,
            &meta_path,
            &final_path,
            &stop_rx,
        )
        .await
    }

    async fn finish_after_transfer(
        &self,
        task_id: &str,
        completed_file: Option<(Option<File>, u64)>,
        part_path: &Path,
        meta_path: &Path,
        final_path: &Path,
        stop_rx: &watch::Receiver<StopSignal>,
    ) -> Result<()> {
        let stop_signal = *stop_rx.borrow();
        match stop_signal {
            StopSignal::Cancelled => {
                drop(completed_file);
                remove_file_with_retry(part_path).await;
                remove_file_with_retry(meta_path).await;
                return Ok(());
            }
            StopSignal::Paused => {
                drop(completed_file);
                let mut tasks = self.inner.tasks.write().await;
                if let Some(t) = tasks.get_mut(task_id) {
                    t.status = DownloadStatus::Paused;
                    t.speed_bytes_per_sec = 0;
                    t.eta_seconds = None;
                    let _ = self.inner.storage.upsert_download(t);
                }
                return Ok(());
            }
            StopSignal::Yielded => {
                drop(completed_file);
                let mut tasks = self.inner.tasks.write().await;
                if let Some(t) = tasks.get_mut(task_id) {
                    t.status = DownloadStatus::Queued;
                    t.speed_bytes_per_sec = 0;
                    t.eta_seconds = None;
                    let _ = self.inner.storage.upsert_download(t);
                }
                return Ok(());
            }
            StopSignal::Running => {}
        }

        if let Some((maybe_file, final_size)) = completed_file {
            if let Some(f) = maybe_file {
                self.finalize_part_file(task_id, f, part_path, meta_path, final_path, final_size)
                    .await?;
            } else {
                // Single-stream already flushed and closed `part_path`
                if final_path.exists() {
                    let _ = std::fs::remove_file(final_path);
                }
                let p = part_path.to_path_buf();
                let d = final_path.to_path_buf();
                tokio::task::spawn_blocking(move || retry_rename(&p, &d))
                    .await
                    .map_err(|e| DebridError::Other(format!("Rename task failed: {e}")))??;
                let _ = std::fs::remove_file(meta_path);
                self.mark_completed(task_id, final_size).await;
            }
        }
        Ok(())
    }

    async fn finalize_part_file(
        &self,
        task_id: &str,
        file: File,
        part_path: &Path,
        meta_path: &Path,
        final_path: &Path,
        total_bytes: u64,
    ) -> Result<()> {
        let p = part_path.to_path_buf();
        let d = final_path.to_path_buf();
        let m = meta_path.to_path_buf();
        tokio::task::spawn_blocking(move || -> std::io::Result<()> {
            file.set_len(total_bytes)?;
            // Every byte is now written: clear sparse attribute so finished file is a normal file
            if total_bytes >= sparse::MIN_SIZE {
                sparse::set(&file, false);
            }
            file.sync_all()?;
            drop(file);
            if d.exists() {
                let _ = std::fs::remove_file(&d);
            }
            retry_rename(&p, &d)?;
            // Only remove `.debridmeta.json` AFTER the rename succeeded!
            let _ = std::fs::remove_file(&m);
            Ok(())
        })
        .await
        .map_err(|e| DebridError::Other(format!("Finalize task panicked: {e}")))??;

        self.mark_completed(task_id, total_bytes).await;
        Ok(())
    }

    async fn mark_completed(&self, task_id: &str, final_size: u64) {
        let mut completed_evt: Option<DownloadCompletedEvent> = None;
        let mut final_path_for_post: Option<PathBuf> = None;
        let mut task_save_dir = String::new();
        let mut subs_override: Option<bool> = None;
        let mut expected_md5_for_verify: Option<String> = None;
        {
            let mut tasks = self.inner.tasks.write().await;
            if let Some(t) = tasks.get_mut(task_id) {
                t.status = DownloadStatus::Completed;
                t.waiting_for_network = false;
                t.is_sparse = false;
                if final_size > 0 {
                    t.total_bytes = final_size;
                    t.downloaded_bytes = final_size;
                } else if t.total_bytes == 0 {
                    t.total_bytes = t.downloaded_bytes;
                } else {
                    t.downloaded_bytes = t.total_bytes;
                }
                for s in &mut t.segments {
                    s.downloaded = s.total_bytes();
                    s.done = true;
                }
                t.speed_bytes_per_sec = 0;
                t.eta_seconds = Some(0);
                t.completed_at = Some(Utc::now().to_rfc3339());
                t.error = None;
                t.integrity_status = None;
                t.integrity_digest = None;
                t.integrity_error = None;
                let _ = self.inner.storage.upsert_download(t);
                final_path_for_post = Some(PathBuf::from(&t.file_path));
                task_save_dir = t.save_dir.clone();
                subs_override = t.auto_subtitles_override;
                expected_md5_for_verify = t
                    .expected_md5
                    .clone()
                    .filter(|s| !s.trim().is_empty())
                    .or_else(|| {
                        t.cloud_source
                            .as_ref()
                            .and_then(|cs| cs.expected_md5.clone())
                            .filter(|s| !s.trim().is_empty())
                    });
                completed_evt = Some(DownloadCompletedEvent {
                    id: t.id.clone(),
                    name: t.name.clone(),
                    file_path: t.file_path.clone(),
                    total_bytes: t.total_bytes,
                });
            }
        }
        if let Some(evt) = completed_evt {
            self.record_event(
                task_id,
                "INFO",
                format!("Completed ({})", fmt_bytes_brief(evt.total_bytes)),
            );
            let _ = self.inner.saved_file_tx.send(evt.file_path.clone());
            let _ = self.inner.completed_tx.send(evt);
        }

        let settings_snapshot = self.inner.settings.read().await.clone();
        if let Some(mut final_path) = final_path_for_post {
            let is_video = crate::subtitles::parser::is_video_file(&final_path);

            // Optional auto-sorting into Movies/Title (Year)/ or TV/Show/Season XX/ (OFF by default)
            if settings_snapshot.organize_media_folders && is_video && !task_save_dir.trim().is_empty()
            {
                if let Some(target_path) =
                    crate::organize_video_destination(Path::new(&task_save_dir), &final_path)
                {
                    let src = final_path.clone();
                    let dst = target_path.clone();
                    let move_res = tokio::task::spawn_blocking(move || -> std::io::Result<()> {
                        if let Some(parent) = dst.parent() {
                            std::fs::create_dir_all(parent)?;
                        }
                        if dst.exists() {
                            return Ok(());
                        }
                        match retry_rename(&src, &dst) {
                            Ok(()) => Ok(()),
                            Err(_) => {
                                std::fs::copy(&src, &dst)?;
                                let _ = std::fs::remove_file(&src);
                                Ok(())
                            }
                        }
                    })
                    .await;
                    if let Ok(Ok(())) = move_res {
                        if target_path.exists() {
                            final_path = target_path.clone();
                            let new_file_str = target_path.to_string_lossy().to_string();
                            let new_dir_str = target_path
                                .parent()
                                .map(|p| p.to_string_lossy().to_string())
                                .unwrap_or_else(|| task_save_dir.clone());
                            {
                                let mut tasks = self.inner.tasks.write().await;
                                if let Some(t) = tasks.get_mut(task_id) {
                                    t.file_path = new_file_str.clone();
                                    t.save_dir = new_dir_str;
                                    let _ = self.inner.storage.upsert_download(t);
                                }
                            }
                            let _ = self.inner.saved_file_tx.send(new_file_str.clone());
                            self.record_event(
                                task_id,
                                "INFO",
                                format!("Organized into {}", target_path.parent().and_then(|p| p.file_name()).and_then(|n| n.to_str()).unwrap_or("library folder")),
                            );
                            let snap = self.snapshot().await;
                            let _ = self.inner.events_tx.send(snap);
                        }
                    }
                }
            }

            // Automatically fetch & Neural Speech VAD AutoSync subtitles for finished video downloads!
            let should_fetch_subs = subs_override.unwrap_or(settings_snapshot.auto_fetch_subtitles);
            if should_fetch_subs && is_video {
                let mgr = self.clone();
                let tid = task_id.to_string();
                let sub_path = final_path.clone();
                let sub_settings = settings_snapshot.clone();
                tokio::spawn(async move {
                    mgr.set_subtitle_summary(&tid, "Fetching subtitles...".to_string())
                        .await;
                    let client = mgr.inner.client.clone();
                    match crate::subtitles::fetch_and_sync_subtitles(
                        &client,
                        &sub_path,
                        &sub_settings,
                    )
                    .await
                    {
                        Ok(report) => {
                            for sub in &report.downloaded {
                                mgr.notify_saved_file(sub.saved_path.clone());
                            }
                            let summary = format_subtitle_report_summary(&report);
                            mgr.set_subtitle_summary(&tid, summary).await;
                        }
                        Err(e) => {
                            mgr.set_subtitle_summary(&tid, format!("Subtitles skipped: {e}"))
                                .await;
                        }
                    }
                });
            }

            // Optional Plex / Jellyfin / Emby library rescan on completed video (OFF by default)
            if is_video
                && !settings_snapshot.media_server_kind.trim().is_empty()
                && !settings_snapshot.media_server_url.trim().is_empty()
            {
                let client = self.inner.client.clone();
                let kind = settings_snapshot.media_server_kind.clone();
                let url = settings_snapshot.media_server_url.clone();
                let token = settings_snapshot.media_server_token.clone();
                let mgr = self.clone();
                let tid = task_id.to_string();
                tokio::spawn(async move {
                    match crate::trigger_media_server_rescan(&client, &kind, &url, &token).await {
                        Ok(msg) => mgr.record_event(&tid, "INFO", msg),
                        Err(e) => mgr.record_event(&tid, "WARN", format!("Media rescan failed: {e}")),
                    }
                });
            }

            // Optional post-download MD5 integrity verification when provider supplied a checksum
            if settings_snapshot.auto_verify_integrity && expected_md5_for_verify.is_some() {
                let mgr = self.clone();
                let tid = task_id.to_string();
                tokio::spawn(async move {
                    let _ = mgr.verify_download_integrity(&tid).await;
                });
            }

            // Optional HatchZip in-place archive extraction (strictly OFF by default!)
            if settings_snapshot.auto_extract_archives
                && crate::extract::is_supported_archive(&final_path)
            {
                let mgr = self.clone();
                let tid = task_id.to_string();
                tokio::spawn(async move {
                    let _ = mgr.extract_archive(&tid, None).await;
                });
            }
        }
    }

    async fn try_prepare_cloud_zip_stage(
        &self,
        task_id: &str,
        task: &DownloadTask,
        stage_dir: &Path,
    ) -> bool {
        let Some(ref src) = task.cloud_source else {
            return false;
        };
        let Some(fetcher) = self.get_cloud_item_fetcher() else {
            return false;
        };
        let Ok(item) = fetcher(src.account_id.clone(), src.item_id.clone(), src.kind).await else {
            return false;
        };
        if item.files.is_empty() {
            return false;
        }
        let chosen_files: Vec<crate::models::CloudFile> = match src.selected_file_ids.as_ref() {
            Some(ids) if !ids.is_empty() => {
                let wanted: HashSet<&str> = ids.iter().map(|s| s.as_str()).collect();
                let picked: Vec<_> = item
                    .files
                    .iter()
                    .filter(|f| wanted.contains(f.id.as_str()))
                    .cloned()
                    .collect();
                if picked.is_empty() {
                    item.files.clone()
                } else {
                    picked
                }
            }
            _ => item.files.clone(),
        };
        let mut used_paths: HashSet<String> = HashSet::new();
        let mut entries = Vec::with_capacity(chosen_files.len());
        for (idx, f) in chosen_files.iter().enumerate() {
            let rel_raw = if f.name.trim().is_empty() {
                f.short_name.as_str()
            } else {
                f.name.as_str()
            };
            let base_archive_path = crate::remote_zip::sanitize_entry_rel_path(rel_raw)
                .map(|p| p.to_string_lossy().replace('\\', "/"))
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| sanitize_filename(&f.short_name));
            let mut archive_path = base_archive_path.clone();
            let mut dup = 1usize;
            while !used_paths.insert(archive_path.to_ascii_lowercase()) {
                archive_path = format!("{idx}_{dup}_{base_archive_path}");
                dup += 1;
            }
            let safe_leaf = sanitize_filename(&f.short_name);
            let stage_name = format!("{idx:04}_{safe_leaf}");
            entries.push(ZipStageEntry {
                index: idx,
                file_id: f.id.clone(),
                archive_path,
                stage_name,
                size: f.size,
                completed: false,
            });
        }
        let manifest = ZipStageManifest {
            version: 1,
            entries,
        };
        if let Err(e) = save_zip_stage_manifest(stage_dir, &manifest) {
            self.record_event(
                task_id,
                "WARN",
                format!("Could not prepare resumable ZIP stage: {e}"),
            );
            return false;
        }
        true
    }

    /// Downloads every member file of a cloud torrent/web-download using the full multi-connection
    /// HTTP 206 Range engine (with exact byte-level pause/resume & GCRA speed limiting) into
    /// `<file_path>.debridzip_stage/`, then packs all files locally into a ZIP64 archive.
    async fn execute_cloud_zip_assembly(
        &self,
        task_id: &str,
        task: &mut DownloadTask,
        stage_dir: &Path,
        part_path: &Path,
        final_path: &Path,
        stop_rx: watch::Receiver<StopSignal>,
    ) -> Result<()> {
        let cloud_src = task
            .cloud_source
            .clone()
            .ok_or_else(|| DebridError::Other("Missing cloud source for resumable ZIP".into()))?;
        let refresher = self
            .inner
            .link_refresher
            .clone()
            .ok_or_else(|| DebridError::Other("Missing link refresher for resumable ZIP".into()))?;

        let mut manifest = load_zip_stage_manifest(stage_dir)
            .ok_or_else(|| DebridError::Other("Missing resumable ZIP stage manifest".into()))?;

        // Reconcile already-completed member files & partial sidecars before resuming
        let mut completed_bytes = 0u64;
        let mut partial_bytes = 0u64;
        for entry in &mut manifest.entries {
            let entry_final = stage_dir.join(&entry.stage_name);
            if entry_final.exists() {
                if let Ok(meta) = std::fs::metadata(&entry_final) {
                    if (entry.size == 0 && entry.completed)
                        || (entry.size > 0 && meta.len() == entry.size)
                    {
                        entry.completed = true;
                        completed_bytes = completed_bytes.saturating_add(entry.size);
                        continue;
                    }
                }
            }
            entry.completed = false;
            let ef_str = entry_final.to_string_lossy().to_string();
            let em = self.meta_path_for(&ef_str);
            let ep = part_file_path(&ef_str);
            if let Some(st) =
                ResumeState::load(&em).or_else(|| ResumeState::load(&meta_file_path(&ef_str)))
            {
                if ep.exists()
                    && std::fs::metadata(&ep)
                        .map(|m| m.len() == st.size)
                        .unwrap_or(false)
                {
                    partial_bytes = partial_bytes.saturating_add(st.downloaded());
                }
            }
        }
        let _ = save_zip_stage_manifest(stage_dir, &manifest);

        let mut overall_total: u64 = manifest.entries.iter().map(|e| e.size).sum();
        let initial_done = completed_bytes.saturating_add(partial_bytes);

        task.total_bytes = overall_total;
        task.downloaded_bytes = if overall_total > 0 {
            initial_done.min(overall_total)
        } else {
            initial_done
        };
        task.supports_range = true;
        task.waiting_for_network = false;
        task.status = DownloadStatus::Downloading;
        task.error = None;
        {
            let mut map = self.inner.tasks.write().await;
            if *stop_rx.borrow() != StopSignal::Running {
                return Ok(());
            }
            if let Some(t) = map.get_mut(task_id) {
                if !matches!(
                    t.status,
                    DownloadStatus::Starting
                        | DownloadStatus::Downloading
                        | DownloadStatus::Queued
                ) {
                    return Ok(());
                }
                t.total_bytes = task.total_bytes;
                t.downloaded_bytes = task.downloaded_bytes;
                t.supports_range = true;
                t.waiting_for_network = false;
                t.status = DownloadStatus::Downloading;
                t.error = None;
                let _ = self.inner.storage.upsert_download(t);
            } else {
                return Ok(());
            }
        }
        self.record_event(
            task_id,
            "INFO",
            format!(
                "Resumable ZIP bundle ({} files, {}) • resumed at {}",
                manifest.entries.len(),
                fmt_bytes_brief(overall_total),
                fmt_bytes_brief(task.downloaded_bytes)
            ),
        );
        self.emit_snapshot().await;

        let total_entries = manifest.entries.len();
        for idx in 0..total_entries {
            if *stop_rx.borrow() != StopSignal::Running {
                break;
            }
            if manifest.entries[idx].completed {
                continue;
            }

            let base_offset: u64 = manifest
                .entries
                .iter()
                .filter(|e| e.completed)
                .map(|e| e.size)
                .sum();

            let entry = manifest.entries[idx].clone();
            let entry_final = stage_dir.join(&entry.stage_name);
            let entry_final_str = entry_final.to_string_lossy().to_string();
            let entry_part = part_file_path(&entry_final_str);
            let entry_meta = self.meta_path_for(&entry_final_str);
            let entry_legacy_meta = meta_file_path(&entry_final_str);

            let member_source = CloudDownloadSource {
                account_id: cloud_src.account_id.clone(),
                item_id: cloud_src.item_id.clone(),
                file_id: Some(entry.file_id.clone()),
                kind: cloud_src.kind,
                zip: false,
                selected_file_ids: None,
                expected_md5: None,
            };

            // Check if this member already has a valid crash-safe `.debridmeta.json` + `.debridpart`
            let existing_saved = ResumeState::load(&entry_meta).or_else(|| {
                (entry_meta != entry_legacy_meta)
                    .then(|| ResumeState::load(&entry_legacy_meta))
                    .flatten()
            });

            let (member_saved, member_planner, member_file, member_size) =
                if let Some(saved) = existing_saved.filter(|s| {
                    entry_part.exists()
                        && std::fs::metadata(&entry_part)
                            .map(|m| m.len() == s.size)
                            .unwrap_or(false)
                }) {
                    let mut p = Planner::resume(saved.size, MIN_SEGMENT_SIZE, &saved.segments)
                        .map_err(|_| {
                            DebridError::Other("Saved ZIP member segments inconsistent".into())
                        })?;
                    let desired_conns = task.connections.clamp(1, 32);
                    if saved.size >= MIN_SEGMENT_SIZE && desired_conns > 1 {
                        p.spread(desired_conns);
                    }
                    let f = OpenOptions::new()
                        .read(true)
                        .write(true)
                        .open(&entry_part)?;
                    if saved.size > 0 && manifest.entries[idx].size != saved.size {
                        manifest.entries[idx].size = saved.size;
                        overall_total = manifest.entries.iter().map(|e| e.size).sum();
                        let _ = save_zip_stage_manifest(stage_dir, &manifest);
                    }
                    let sz = saved.size;
                    (saved, p, f, sz)
                } else {
                    let fresh_url = refresher(member_source.clone()).await?;
                    if *stop_rx.borrow() != StopSignal::Running {
                        break;
                    }
                    let probe = self
                        .probe_url(&fresh_url, None, &stop_rx)
                        .await
                        .map_err(ProbeError::into_debrid)?;
                    if *stop_rx.borrow() != StopSignal::Running {
                        break;
                    }

                    let actual_size = if probe.total_bytes > 0 {
                        probe.total_bytes
                    } else {
                        entry.size
                    };
                    if actual_size != manifest.entries[idx].size {
                        manifest.entries[idx].size = actual_size;
                        overall_total = manifest.entries.iter().map(|e| e.size).sum();
                        let _ = save_zip_stage_manifest(stage_dir, &manifest);
                        let mut map = self.inner.tasks.write().await;
                        if let Some(t) = map.get_mut(task_id) {
                            t.total_bytes = overall_total;
                            let _ = self.inner.storage.upsert_download(t);
                        }
                    }

                    if actual_size == 0 {
                        let _ = File::create(&entry_final)?;
                        manifest.entries[idx].completed = true;
                        let _ = save_zip_stage_manifest(stage_dir, &manifest);
                        continue;
                    }

                    if !probe.supports_range {
                        // Rare fallback: individual member didn't support Range; stream straight to stage file
                        self.stream_zip_member_direct(
                            task_id,
                            &probe.final_url,
                            &entry_part,
                            base_offset,
                            overall_total,
                            stop_rx.clone(),
                        )
                        .await?;
                        if *stop_rx.borrow() != StopSignal::Running {
                            break;
                        }
                        if entry_final.exists() {
                            let _ = std::fs::remove_file(&entry_final);
                        }
                        let ep_c = entry_part.clone();
                        let ef_c = entry_final.clone();
                        tokio::task::spawn_blocking(move || retry_rename(&ep_c, &ef_c))
                            .await
                            .map_err(|e| DebridError::Other(format!("Rename failed: {e}")))??;
                        manifest.entries[idx].completed = true;
                        let _ = save_zip_stage_manifest(stage_dir, &manifest);
                        continue;
                    }

                    let seg_count = if actual_size >= MIN_SEGMENT_SIZE && task.connections > 1 {
                        let max_by_size = (actual_size / MIN_SEGMENT_SIZE).max(1) as usize;
                        task.connections.min(max_by_size).max(1)
                    } else {
                        1
                    };

                    let f = OpenOptions::new()
                        .read(true)
                        .write(true)
                        .create(true)
                        .truncate(true)
                        .open(&entry_part)?;
                    if actual_size >= sparse::MIN_SIZE {
                        sparse::set(&f, true);
                    }
                    f.set_len(actual_size)?;

                    let mut p = Planner::new(actual_size, MIN_SEGMENT_SIZE);
                    p.spread(seg_count);
                    let st = ResumeState::new(
                        fresh_url,
                        probe.final_url.clone(),
                        entry_final.clone(),
                        actual_size,
                        probe.etag.clone(),
                        probe.last_modified.clone(),
                        p.save(),
                    );
                    st.write_atomic(&entry_meta)?;
                    (st, p, f, actual_size)
                };

            let member_done = if member_planner.is_complete() {
                Some((Some(member_file), member_size))
            } else {
                let mut member_task_view = task.clone();
                member_task_view.url = member_saved.url.clone();
                member_task_view.cloud_source = Some(member_source);
                self.run_planned_with_offset(
                    task_id,
                    &member_task_view,
                    member_saved,
                    member_planner,
                    Arc::new(member_file),
                    &entry_part,
                    &entry_meta,
                    base_offset,
                    overall_total,
                    stop_rx.clone(),
                )
                .await?
            };

            if *stop_rx.borrow() != StopSignal::Running {
                break;
            }

            if let Some((Some(f), sz)) = member_done {
                let ep_c = entry_part.clone();
                let ef_c = entry_final.clone();
                let em_c = entry_meta.clone();
                tokio::task::spawn_blocking(move || -> std::io::Result<()> {
                    f.set_len(sz)?;
                    if sz >= sparse::MIN_SIZE {
                        sparse::set(&f, false);
                    }
                    f.sync_all()?;
                    drop(f);
                    if ef_c.exists() {
                        let _ = std::fs::remove_file(&ef_c);
                    }
                    retry_rename(&ep_c, &ef_c)?;
                    let _ = std::fs::remove_file(&em_c);
                    Ok(())
                })
                .await
                .map_err(|e| DebridError::Other(format!("Stage finalize panicked: {e}")))??;

                manifest.entries[idx].completed = true;
                manifest.entries[idx].size = sz;
                save_zip_stage_manifest(stage_dir, &manifest)?;
            }
        }

        // Check stop signal before packing (copy out of watch::Ref before any `.await`)
        let stop_sig = *stop_rx.borrow();
        match stop_sig {
            StopSignal::Cancelled => {
                remove_file_with_retry(part_path).await;
                remove_dir_with_retry(stage_dir).await;
                return Ok(());
            }
            StopSignal::Paused => {
                let mut tasks = self.inner.tasks.write().await;
                if let Some(t) = tasks.get_mut(task_id) {
                    t.status = DownloadStatus::Paused;
                    t.speed_bytes_per_sec = 0;
                    t.eta_seconds = None;
                    let _ = self.inner.storage.upsert_download(t);
                }
                return Ok(());
            }
            StopSignal::Yielded => {
                let mut tasks = self.inner.tasks.write().await;
                if let Some(t) = tasks.get_mut(task_id) {
                    t.status = DownloadStatus::Queued;
                    t.speed_bytes_per_sec = 0;
                    t.eta_seconds = None;
                    let _ = self.inner.storage.upsert_download(t);
                }
                return Ok(());
            }
            StopSignal::Running => {}
        }

        // All member files are durably on disk — pack locally into a ZIP64 archive (Store mode)!
        self.record_event(
            task_id,
            "INFO",
            format!("Packing {} files into ZIP archive...", manifest.entries.len()),
        );
        let stage_dir_c = stage_dir.to_path_buf();
        let part_path_c = part_path.to_path_buf();
        let final_path_c = final_path.to_path_buf();
        let entries_c = manifest.entries.clone();
        let stop_rx_pack = stop_rx.clone();

        let packed_size = tokio::task::spawn_blocking(move || -> Result<Option<u64>> {
            let out_f = File::create(&part_path_c)?;
            let mut zw = zip::ZipWriter::new(BufWriter::with_capacity(256 * 1024, out_f));
            let mut buf = vec![0u8; 64 * 1024];

            for entry in &entries_c {
                if *stop_rx_pack.borrow() != StopSignal::Running {
                    drop(zw);
                    let _ = std::fs::remove_file(&part_path_c);
                    return Ok(None);
                }
                let src_path = stage_dir_c.join(&entry.stage_name);
                let file_len = std::fs::metadata(&src_path).map(|m| m.len()).unwrap_or(0);
                let opts = zip::write::SimpleFileOptions::default()
                    .compression_method(zip::CompressionMethod::Stored)
                    .large_file(file_len >= 0xFFFF_FFFF);
                zw.start_file(&entry.archive_path, opts)
                    .map_err(|e| DebridError::Other(format!("ZIP start_file error: {e}")))?;

                let mut src = File::open(&src_path)?;
                loop {
                    if *stop_rx_pack.borrow() != StopSignal::Running {
                        drop(zw);
                        let _ = std::fs::remove_file(&part_path_c);
                        return Ok(None);
                    }
                    let n = src.read(&mut buf)?;
                    if n == 0 {
                        break;
                    }
                    zw.write_all(&buf[..n])?;
                }
            }

            let bw = zw
                .finish()
                .map_err(|e| DebridError::Other(format!("ZIP finish error: {e}")))?;
            let f = bw
                .into_inner()
                .map_err(|e| DebridError::Other(format!("ZIP flush error: {}", e.error())))?;
            f.sync_all()?;
            let final_sz = f.metadata()?.len();
            drop(f);

            if final_path_c.exists() {
                let _ = std::fs::remove_file(&final_path_c);
            }
            retry_rename(&part_path_c, &final_path_c)?;
            Ok(Some(final_sz))
        })
        .await
        .map_err(|e| DebridError::Other(format!("ZIP packing task panicked: {e}")))??;

        let Some(final_zip_size) = packed_size else {
            let sig_after = *stop_rx.borrow();
            if sig_after == StopSignal::Cancelled {
                remove_file_with_retry(part_path).await;
                remove_dir_with_retry(stage_dir).await;
            } else {
                let mut tasks = self.inner.tasks.write().await;
                if let Some(t) = tasks.get_mut(task_id) {
                    t.status = if sig_after == StopSignal::Yielded {
                        DownloadStatus::Queued
                    } else {
                        DownloadStatus::Paused
                    };
                    t.speed_bytes_per_sec = 0;
                    t.eta_seconds = None;
                    let _ = self.inner.storage.upsert_download(t);
                }
            }
            return Ok(());
        };

        remove_dir_with_retry(stage_dir).await;
        self.mark_completed(task_id, final_zip_size).await;
        Ok(())
    }

    async fn execute_hls_download(
        &self,
        task_id: &str,
        task: &mut DownloadTask,
        part_path: &Path,
        final_path: &Path,
        mut stop_rx: watch::Receiver<StopSignal>,
    ) -> Result<()> {
        let stage_dir = hls::hls_stage_dir(&task.file_path);
        std::fs::create_dir_all(&stage_dir)?;

        let fetch_text = |url: String, headers: Option<HashMap<String, String>>| {
            let client = self.inner.client.clone();
            async move {
                let req = apply_custom_headers(
                    client.get(&url).header(ACCEPT_ENCODING, "identity"),
                    headers.as_ref(),
                );
                let resp = req.send().await?.error_for_status()?;
                let final_url = resp.url().to_string();
                let text = resp.text().await?;
                Ok::<(String, String), DebridError>((final_url, text))
            }
        };

        let (resolved_url, first_text) = tokio::select! {
            _ = stop_rx.changed() => return Ok(()),
            r = fetch_text(task.url.clone(), task.request_headers.clone()) => r?,
        };

        let Some(parsed) = hls::parse_m3u8(&resolved_url, &first_text) else {
            return Err(DebridError::Other(
                "Stream URL did not return a valid HLS (.m3u8) playlist".into(),
            ));
        };

        let (media_url, init_url, segments, encrypted, has_separate_audio, total_duration) =
            match parsed {
                hls::ParsedM3u8::Master {
                    variants,
                    has_separate_audio,
                } => {
                    if has_separate_audio {
                        (resolved_url.clone(), None, Vec::new(), false, true, 0.0)
                    } else if let Some(best) = variants.first() {
                        let (m_url, m_text) = tokio::select! {
                            _ = stop_rx.changed() => return Ok(()),
                            r = fetch_text(best.url.clone(), task.request_headers.clone()) => r?,
                        };
                        match hls::parse_m3u8(&m_url, &m_text) {
                            Some(hls::ParsedM3u8::Media {
                                init_url,
                                segments,
                                encrypted,
                                total_duration_secs,
                            }) => (m_url, init_url, segments, encrypted, false, total_duration_secs),
                            _ => {
                                return Err(DebridError::Other(
                                    "Master HLS playlist did not resolve to a valid media stream"
                                        .into(),
                                ))
                            }
                        }
                    } else {
                        return Err(DebridError::Other(
                            "HLS master playlist contained no playable video variants".into(),
                        ));
                    }
                }
                hls::ParsedM3u8::Media {
                    init_url,
                    segments,
                    encrypted,
                    total_duration_secs,
                } => (
                    resolved_url.clone(),
                    init_url,
                    segments,
                    encrypted,
                    false,
                    total_duration_secs,
                ),
            };

        // If stream has split audio tracks or AES-128 encryption, stream cleanly via bundled FFmpeg
        if has_separate_audio || encrypted {
            let Some(ffmpeg) = crate::subtitles::sync::find_ffmpeg_binary() else {
                return Err(DebridError::Other(
                    "FFmpeg is required to download encrypted or split-audio HLS streams".into(),
                ));
            };
            self.record_event(
                task_id,
                "INFO",
                "Downloading multi-track/encrypted HLS stream via FFmpeg (-c copy)",
            );
            return self
                .execute_hls_via_ffmpeg(
                    task_id,
                    task,
                    &ffmpeg,
                    &media_url,
                    part_path,
                    final_path,
                    &stage_dir,
                    total_duration,
                    stop_rx,
                )
                .await;
        }

        if segments.is_empty() {
            return Err(DebridError::Other(
                "HLS media playlist contained zero downloadable segments".into(),
            ));
        }

        let total_segs = segments.len();
        task.status = DownloadStatus::Downloading;
        task.supports_range = true; // Resumable at segment boundary!
        task.error = None;
        task.waiting_for_network = false;
        task.remote_host = crate::diagnostics::url_host_only(&media_url);
        {
            let mut map = self.inner.tasks.write().await;
            if *stop_rx.borrow() != StopSignal::Running {
                return Ok(());
            }
            if let Some(t) = map.get_mut(task_id) {
                if !matches!(
                    t.status,
                    DownloadStatus::Starting
                        | DownloadStatus::Downloading
                        | DownloadStatus::Queued
                ) {
                    return Ok(());
                }
                t.status = DownloadStatus::Downloading;
                t.supports_range = true;
                t.error = None;
                t.waiting_for_network = false;
                t.remote_host = task.remote_host.clone();
                let _ = self.inner.storage.upsert_download(t);
            } else {
                return Ok(());
            }
        }
        self.record_event(
            task_id,
            "INFO",
            format!("HLS stream resolved: {total_segs} segments ({:.0}s)", total_duration),
        );
        self.emit_snapshot().await;

        // 1. Download optional fMP4 init segment first
        if let Some(ref init_u) = init_url {
            let init_path = stage_dir.join("init.bin");
            if !init_path.exists() {
                let req = apply_custom_headers(
                    self.inner.client.get(init_u).header(ACCEPT_ENCODING, "identity"),
                    task.request_headers.as_ref(),
                );
                let resp = tokio::select! {
                    _ = stop_rx.changed() => return Ok(()),
                    r = req.send() => r?.error_for_status()?,
                };
                let bytes = tokio::select! {
                    _ = stop_rx.changed() => return Ok(()),
                    b = resp.bytes() => b?,
                };
                std::fs::write(&init_path, &bytes)?;
            }
        }

        // 2. Download all media segments concurrently (resuming any already-staged segments!)
        let concurrency = task.connections.clamp(1, 8);
        let sem = Arc::new(tokio::sync::Semaphore::new(concurrency));
        let done_segs = Arc::new(AtomicU64::new(0));
        let done_bytes = Arc::new(AtomicU64::new(0));
        let headers_arc = Arc::new(task.request_headers.clone());

        // Count pre-existing segments on resume
        for idx in 0..total_segs {
            let sp = stage_dir.join(format!("seg_{idx:06}.bin"));
            if let Ok(meta) = std::fs::metadata(&sp) {
                if meta.len() > 0 {
                    done_segs.fetch_add(1, Ordering::Relaxed);
                    done_bytes.fetch_add(meta.len(), Ordering::Relaxed);
                }
            }
        }

        let (rep_stop_tx, mut rep_stop_rx) = watch::channel(false);
        let rep_mgr = self.clone();
        let rep_tid = task_id.to_string();
        let rep_segs = done_segs.clone();
        let rep_bytes = done_bytes.clone();
        let reporter = tokio::spawn(async move {
            let mut last_tick = Instant::now();
            let mut last_b = rep_bytes.load(Ordering::Relaxed);
            let mut smooth_speed = 0.0f64;
            loop {
                tokio::select! {
                    _ = rep_stop_rx.changed() => break,
                    _ = tokio::time::sleep(Duration::from_millis(PROGRESS_REPORT_INTERVAL_MS)) => {}
                }
                let cur_b = rep_bytes.load(Ordering::Relaxed);
                let cur_s = rep_segs.load(Ordering::Relaxed) as usize;
                let elapsed = last_tick.elapsed().as_secs_f64().max(0.05);
                let delta = cur_b.saturating_sub(last_b);
                let inst = delta as f64 / elapsed;
                smooth_speed = if smooth_speed == 0.0 {
                    inst
                } else {
                    smooth_speed * 0.65 + inst * 0.35
                };
                last_tick = Instant::now();
                last_b = cur_b;
                let speed_u64 = smooth_speed as u64;
                let est_total = if cur_s > 0 {
                    ((cur_b as f64 / cur_s as f64) * total_segs as f64) as u64
                } else {
                    cur_b
                }
                .max(cur_b);
                let rem = est_total.saturating_sub(cur_b);
                let eta = if speed_u64 > 0 && rem > 0 {
                    Some(rem / speed_u64)
                } else {
                    None
                };
                {
                    let mut map = rep_mgr.inner.tasks.write().await;
                    if let Some(t) = map.get_mut(&rep_tid) {
                        if t.status == DownloadStatus::Downloading {
                            t.downloaded_bytes = cur_b;
                            t.total_bytes = est_total;
                            t.speed_bytes_per_sec = speed_u64;
                            t.eta_seconds = eta;
                            t.segments = vec![SegmentProgress {
                                index: 0,
                                start: 0,
                                end: est_total.saturating_sub(1),
                                downloaded: cur_b,
                                done: cur_s >= total_segs,
                            }];
                        }
                    }
                }
                rep_mgr.emit_snapshot().await;
            }
        });

        let (abort_tx, abort_rx) = watch::channel(false);
        let mut handles = Vec::with_capacity(total_segs);
        for (idx, seg_url) in segments.into_iter().enumerate() {
            let sp = stage_dir.join(format!("seg_{idx:06}.bin"));
            if std::fs::metadata(&sp).map(|m| m.len() > 0).unwrap_or(false) {
                continue;
            }
            let sem = sem.clone();
            let mgr = self.clone();
            let client = self.inner.client.clone();
            let hdrs = headers_arc.clone();
            let done_segs = done_segs.clone();
            let done_bytes = done_bytes.clone();
            let mut s_rx = stop_rx.clone();
            let mut a_rx = abort_rx.clone();
            let a_tx = abort_tx.clone();

            handles.push(tokio::spawn(async move {
                let _permit = tokio::select! {
                    _ = s_rx.changed() => return Ok(()),
                    _ = a_rx.changed() => return Ok(()),
                    p = sem.acquire_owned() => match p {
                        Ok(p) => p,
                        Err(_) => return Ok(()),
                    },
                };
                if *s_rx.borrow() != StopSignal::Running || *a_rx.borrow() {
                    return Ok(());
                }

                let mut last_err = None;
                for attempt in 0..4usize {
                    if *s_rx.borrow() != StopSignal::Running || *a_rx.borrow() {
                        return Ok(());
                    }
                    let req = apply_custom_headers(
                        client.get(&seg_url).header(ACCEPT_ENCODING, "identity"),
                        hdrs.as_ref().as_ref(),
                    );
                    let resp_res = tokio::select! {
                        _ = s_rx.changed() => return Ok(()),
                        _ = a_rx.changed() => return Ok(()),
                        _ = tokio::time::sleep(Duration::from_secs(WORKER_HEADER_TIMEOUT_SECS)) => {
                            last_err = Some(DebridError::Other(format!("HLS segment {idx} timed out")));
                            continue;
                        }
                        r = req.send() => r,
                    };
                    match resp_res {
                        Ok(resp) if resp.status().is_success() => {
                            let bytes_res = tokio::select! {
                                _ = s_rx.changed() => return Ok(()),
                                _ = a_rx.changed() => return Ok(()),
                                b = resp.bytes() => b,
                            };
                            match bytes_res {
                                Ok(bytes) => {
                                    let tmp_p = sp.with_extension("tmp");
                                    std::fs::write(&tmp_p, &bytes)?;
                                    retry_rename(&tmp_p, &sp)?;
                                    let len = bytes.len() as u64;
                                    done_bytes.fetch_add(len, Ordering::Relaxed);
                                    done_segs.fetch_add(1, Ordering::Relaxed);
                                    mgr.throttle_if_needed(len, &mut s_rx, Some(&mut a_rx)).await;
                                    return Ok(());
                                }
                                Err(e) => last_err = Some(DebridError::Http(e)),
                            }
                        }
                        Ok(resp) => {
                            last_err = Some(DebridError::Other(format!(
                                "HLS segment {idx} HTTP {}",
                                resp.status()
                            )));
                        }
                        Err(e) => last_err = Some(DebridError::Http(e)),
                    }
                    if attempt < 3 {
                        tokio::time::sleep(Duration::from_millis(400 * (attempt as u64 + 1))).await;
                    }
                }
                let _ = a_tx.send(true);
                Err(last_err.unwrap_or_else(|| DebridError::Other("HLS segment failed".into())))
            }));
        }

        let mut first_err: Option<DebridError> = None;
        for h in handles {
            match h.await {
                Ok(Ok(())) => {}
                Ok(Err(e)) => {
                    if first_err.is_none() {
                        first_err = Some(e);
                    }
                }
                Err(e) => {
                    if first_err.is_none() {
                        first_err = Some(DebridError::Other(format!("HLS worker panicked: {e}")));
                    }
                }
            }
        }

        let _ = rep_stop_tx.send(true);
        let _ = reporter.await;

        if *stop_rx.borrow() != StopSignal::Running {
            let cur_b = done_bytes.load(Ordering::Relaxed);
            let mut map = self.inner.tasks.write().await;
            if let Some(t) = map.get_mut(task_id) {
                t.downloaded_bytes = cur_b;
                t.speed_bytes_per_sec = 0;
                t.eta_seconds = None;
                let _ = self.inner.storage.upsert_download(t);
            }
            return Ok(());
        }
        if let Some(err) = first_err {
            return Err(err);
        }

        // 3. Concatenate staged segments & lossless remux into .mp4
        let raw_concat = stage_dir.join("concat.bin");
        let stage_clone = stage_dir.clone();
        let raw_clone = raw_concat.clone();
        let part_clone = part_path.to_path_buf();
        let has_init = init_url.is_some();

        let final_size = tokio::task::spawn_blocking(move || -> Result<u64> {
            {
                let mut out = BufWriter::new(File::create(&raw_clone)?);
                if has_init {
                    let init_p = stage_clone.join("init.bin");
                    if init_p.exists() {
                        let mut f = File::open(&init_p)?;
                        std::io::copy(&mut f, &mut out)?;
                    }
                }
                for idx in 0..total_segs {
                    let sp = stage_clone.join(format!("seg_{idx:06}.bin"));
                    let mut f = File::open(&sp)?;
                    std::io::copy(&mut f, &mut out)?;
                }
                out.flush()?;
            }
            let remuxed = crate::subtitles::sync::find_ffmpeg_binary()
                .map(|ff| hls::remux_stream_to_mp4(&ff, &raw_clone, &part_clone))
                .unwrap_or(false);
            if !remuxed {
                retry_rename(&raw_clone, &part_clone)?;
            }
            Ok(std::fs::metadata(&part_clone)?.len())
        })
        .await
        .map_err(|e| DebridError::Other(format!("HLS assembly panicked: {e}")))??;

        retry_rename(part_path, final_path)?;
        remove_dir_with_retry(&stage_dir).await;
        self.mark_completed(task_id, final_size).await;
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    async fn execute_hls_via_ffmpeg(
        &self,
        task_id: &str,
        task: &mut DownloadTask,
        ffmpeg: &Path,
        stream_url: &str,
        part_path: &Path,
        final_path: &Path,
        stage_dir: &Path,
        total_duration_secs: f64,
        mut stop_rx: watch::Receiver<StopSignal>,
    ) -> Result<()> {
        use tokio::io::{AsyncBufReadExt, BufReader};

        task.status = DownloadStatus::Downloading;
        task.supports_range = false;
        task.error = None;
        task.waiting_for_network = false;
        {
            let mut map = self.inner.tasks.write().await;
            if *stop_rx.borrow() != StopSignal::Running {
                return Ok(());
            }
            if let Some(t) = map.get_mut(task_id) {
                if !matches!(
                    t.status,
                    DownloadStatus::Starting
                        | DownloadStatus::Downloading
                        | DownloadStatus::Queued
                ) {
                    return Ok(());
                }
                t.status = DownloadStatus::Downloading;
                t.supports_range = false;
                t.error = None;
                t.waiting_for_network = false;
                let _ = self.inner.storage.upsert_download(t);
            } else {
                return Ok(());
            }
        }
        self.emit_snapshot().await;

        let mut cmd = tokio::process::Command::new(ffmpeg);
        cmd.args(["-v", "error", "-y", "-protocol_whitelist", "file,http,https,tcp,tls,crypto"]);
        if let Some(hdr_str) = hls::format_ffmpeg_headers(task.request_headers.as_ref()) {
            cmd.args(["-headers", &hdr_str]);
        }
        cmd.args(["-i", stream_url, "-c", "copy", "-movflags", "+faststart", "-f", "mp4", "-progress", "pipe:1"])
            .arg(part_path)
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null());
        #[cfg(target_os = "windows")]
        {
            cmd.creation_flags(0x0800_0000);
        }

        let mut child = cmd.spawn().map_err(DebridError::Io)?;
        let stdout = child.stdout.take();
        let mut reader = stdout.map(|s| BufReader::new(s).lines());
        let mut last_tick = Instant::now();
        let mut last_bytes = 0u64;
        let mut cur_bytes = 0u64;

        loop {
            if let Some(ref mut lines) = reader {
                let next_line = tokio::select! {
                    _ = stop_rx.changed() => {
                        let _ = child.kill().await;
                        let _ = child.wait().await;
                        return Ok(());
                    }
                    l = lines.next_line() => l,
                };
                match next_line {
                    Ok(Some(line)) => {
                        if let Some(val) = line.strip_prefix("total_size=") {
                            if let Ok(b) = val.trim().parse::<u64>() {
                                cur_bytes = b;
                            }
                        } else if let Some(val) = line.strip_prefix("out_time_us=") {
                            if let Ok(us) = val.trim().parse::<f64>() {
                                if last_tick.elapsed() >= Duration::from_millis(PROGRESS_REPORT_INTERVAL_MS) {
                                    let secs = us / 1_000_000.0;
                                    let elapsed = last_tick.elapsed().as_secs_f64().max(0.1);
                                    let speed = ((cur_bytes.saturating_sub(last_bytes)) as f64 / elapsed) as u64;
                                    last_tick = Instant::now();
                                    last_bytes = cur_bytes;
                                    let est_total = if total_duration_secs > 1.0 && secs > 0.5 {
                                        ((cur_bytes as f64 / secs) * total_duration_secs) as u64
                                    } else {
                                        cur_bytes
                                    }
                                    .max(cur_bytes);
                                    {
                                        let mut map = self.inner.tasks.write().await;
                                        if let Some(t) = map.get_mut(task_id) {
                                            if t.status == DownloadStatus::Downloading {
                                                t.downloaded_bytes = cur_bytes;
                                                t.total_bytes = est_total;
                                                t.speed_bytes_per_sec = speed;
                                            }
                                        }
                                    }
                                    self.emit_snapshot().await;
                                }
                            }
                        }
                    }
                    Ok(None) | Err(_) => break,
                }
            } else {
                break;
            }
        }

        let status = tokio::select! {
            _ = stop_rx.changed() => {
                let _ = child.kill().await;
                let _ = child.wait().await;
                return Ok(());
            }
            st = child.wait() => st.map_err(DebridError::Io)?,
        };

        if !status.success() {
            return Err(DebridError::Other(
                "FFmpeg could not download this HLS stream (it may be DRM-protected or expired)"
                    .into(),
            ));
        }

        let final_size = std::fs::metadata(part_path).map(|m| m.len()).unwrap_or(0);
        if final_size == 0 {
            return Err(DebridError::Other("Downloaded HLS video was empty".into()));
        }
        retry_rename(part_path, final_path)?;
        remove_dir_with_retry(stage_dir).await;
        self.mark_completed(task_id, final_size).await;
        Ok(())
    }

    async fn stream_zip_member_direct(
        &self,
        task_id: &str,
        url: &str,
        part_path: &Path,
        base_offset: u64,
        overall_total: u64,
        mut stop_rx: watch::Receiver<StopSignal>,
    ) -> Result<()> {
        let req = self
            .inner
            .client
            .get(url)
            .header(ACCEPT_ENCODING, "identity");
        let resp = tokio::select! {
            _ = stop_rx.changed() => return Ok(()),
            r = req.send() => r?,
        };
        let resp = resp.error_for_status()?;
        let mut file = File::create(part_path)?;
        let mut stream = resp.bytes_stream();
        let mut downloaded = 0u64;
        let mut last_tick = Instant::now();
        let mut last_bytes = 0u64;
        let mut smooth_speed = 0.0f64;

        loop {
            let next_item = tokio::select! {
                _ = stop_rx.changed() => return Ok(()),
                item = stream.next() => item,
            };
            let Some(item) = next_item else {
                break;
            };
            let chunk = item?;
            file.write_all(&chunk)?;
            downloaded = downloaded.saturating_add(chunk.len() as u64);
            self.throttle_if_needed(chunk.len() as u64, &mut stop_rx, None)
                .await;

            if last_tick.elapsed() >= Duration::from_millis(PROGRESS_REPORT_INTERVAL_MS) {
                let elapsed = last_tick.elapsed().as_secs_f64().max(0.05);
                let delta = downloaded.saturating_sub(last_bytes);
                let inst = delta as f64 / elapsed;
                smooth_speed = if smooth_speed == 0.0 {
                    inst
                } else {
                    smooth_speed * 0.65 + inst * 0.35
                };
                last_tick = Instant::now();
                last_bytes = downloaded;
                let speed_u64 = smooth_speed as u64;
                let total_done = base_offset.saturating_add(downloaded);
                let eta = if speed_u64 > 0 && overall_total > total_done {
                    Some((overall_total - total_done) / speed_u64)
                } else {
                    None
                };
                {
                    let mut map = self.inner.tasks.write().await;
                    if let Some(t) = map.get_mut(task_id) {
                        t.downloaded_bytes = if overall_total > 0 {
                            total_done.min(overall_total)
                        } else {
                            total_done
                        };
                        t.speed_bytes_per_sec = speed_u64;
                        t.eta_seconds = eta;
                    }
                }
                self.emit_snapshot().await;
            }
        }
        file.flush()?;
        file.sync_all()?;
        Ok(())
    }

    /// MDM-style multi-connection segmented engine:
    /// - Dynamic work-stealing via `Planner`
    /// - Positioned lock-free file writes via `Arc<File>` on `spawn_blocking`
    /// - 64-byte resume overlap verification against existing `.debridpart` bytes on disk
    /// - Strict HTTP 206 & Content-Range verification (never corrupts partial files on HTTP 200)
    /// - Automatic Debrid signed-link refresh on HTTP 401/403/404/410
    /// - Crash-safe periodic + final `part.sync_data()` -> atomic `.debridmeta.json` + SQLite save
    #[allow(clippy::too_many_arguments)]
    async fn run_planned(
        &self,
        task_id: &str,
        task: &DownloadTask,
        saved: ResumeState,
        planner: Planner,
        file: Arc<File>,
        part_path: &Path,
        meta_path: &Path,
        stop_rx: watch::Receiver<StopSignal>,
    ) -> Result<Option<(Option<File>, u64)>> {
        let total = saved.size;
        self.run_planned_with_offset(
            task_id,
            task,
            saved,
            planner,
            file,
            part_path,
            meta_path,
            0,
            total,
            stop_rx,
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    async fn run_planned_with_offset(
        &self,
        task_id: &str,
        task: &DownloadTask,
        saved: ResumeState,
        planner: Planner,
        file: Arc<File>,
        part_path: &Path,
        meta_path: &Path,
        progress_offset: u64,
        overall_total_bytes: u64,
        stop_rx: watch::Receiver<StopSignal>,
    ) -> Result<Option<(Option<File>, u64)>> {
        let total_bytes = saved.size;
        let report_total = overall_total_bytes.max(progress_offset.saturating_add(total_bytes));
        let worker_count = if total_bytes >= MIN_SEGMENT_SIZE {
            task.connections.clamp(1, 32)
        } else {
            1
        };

        let planner = Arc::new(std::sync::Mutex::new(planner));
        let initial_url = if !saved.final_url.is_empty() {
            saved.final_url.clone()
        } else {
            task.url.clone()
        };
        let target_url = Arc::new(RwLock::new(initial_url));
        let refresh_state = Arc::new(Mutex::new((0u64, 0usize))); // (url_generation, refresh_count)
        let saved_state = Arc::new(Mutex::new(saved));
        let in_flight_bytes = Arc::new(AtomicU64::new(0));
        let (abort_tx, abort_rx) = watch::channel(false);

        // 1. Lightweight 250ms UI progress/speed reporter — NEVER performs disk sync I/O so UI &
        //    speed readings stay silky-smooth with zero stalls!
        let (rep_stop_tx, mut rep_stop_rx) = watch::channel(false);
        let reporter_handle = {
            let mgr = self.clone();
            let tid = task_id.to_string();
            let planner = planner.clone();
            let in_flight = in_flight_bytes.clone();

            tokio::spawn(async move {
                let mut prev_bytes = planner.lock().unwrap().downloaded();
                let mut prev_time = Instant::now();
                let mut smooth_speed = 0.0f64;

                loop {
                    tokio::select! {
                        _ = rep_stop_rx.changed() => {
                            if *rep_stop_rx.borrow() {
                                break;
                            }
                        }
                        _ = tokio::time::sleep(Duration::from_millis(PROGRESS_REPORT_INTERVAL_MS)) => {}
                    }

                    let (committed_bytes, ui_segs) = {
                        let p = planner.lock().unwrap();
                        (p.downloaded(), p.to_segment_progress())
                    };
                    let held = in_flight.load(Ordering::Relaxed);
                    let live_bytes = committed_bytes.saturating_add(held).min(total_bytes);
                    let overall_live = progress_offset.saturating_add(live_bytes).min(report_total);

                    let now = Instant::now();
                    let elapsed = now.duration_since(prev_time).as_secs_f64().max(0.05);
                    let delta = live_bytes.saturating_sub(prev_bytes);
                    let inst_speed = delta as f64 / elapsed;
                    smooth_speed = if smooth_speed == 0.0 {
                        inst_speed
                    } else {
                        smooth_speed * 0.65 + inst_speed * 0.35
                    };
                    prev_bytes = live_bytes;
                    prev_time = now;

                    let speed_u64 = smooth_speed as u64;
                    let eta = if speed_u64 > 0 && report_total > overall_live {
                        Some((report_total - overall_live) / speed_u64)
                    } else {
                        None
                    };

                    {
                        let mut map = mgr.inner.tasks.write().await;
                        if let Some(t) = map.get_mut(&tid) {
                            if t.status == DownloadStatus::Downloading {
                                t.downloaded_bytes = overall_live;
                                t.speed_bytes_per_sec = speed_u64;
                                t.eta_seconds = eta;
                                t.segments = ui_segs;
                            }
                        }
                    }
                    mgr.emit_snapshot().await;
                }
            })
        };

        // 2. Decoupled adaptive background checkpoint task (MDM #361/#782):
        //    - Time-based ONLY (>= 30s initial), NEVER every 64 MiB / 2s!
        //    - Measures `sync_data()` latency: backs off on slower disks and disables mid-transfer
        //      periodic `FlushFileBuffers` if a flush exceeds 1s (Pause/Stop/Exit/Complete STILL
        //      always run a guaranteed final `sync_data()` + `.debridmeta.json` + SQLite save!).
        let mut ckpt_stop_rx = rep_stop_tx.subscribe();
        let run_stopping = Arc::new(AtomicBool::new(false));
        let checkpoint_handle = {
            let mgr = self.clone();
            let tid = task_id.to_string();
            let planner = planner.clone();
            let file = file.clone();
            let saved_state = saved_state.clone();
            let target_url = target_url.clone();
            let meta_path = meta_path.to_path_buf();
            let mut ckpt_task_stop_rx = stop_rx.clone();
            let run_stopping = run_stopping.clone();

            tokio::spawn(async move {
                let mut last_persisted_bytes = planner.lock().unwrap().downloaded();
                let mut interval_secs = PERIODIC_SYNC_INITIAL_SECS;

                loop {
                    tokio::select! {
                        _ = ckpt_stop_rx.changed() => {
                            if *ckpt_stop_rx.borrow() {
                                break;
                            }
                        }
                        _ = ckpt_task_stop_rx.changed() => {
                            if *ckpt_task_stop_rx.borrow() != StopSignal::Running {
                                run_stopping.store(true, Ordering::Release);
                                break;
                            }
                        }
                        _ = tokio::time::sleep(Duration::from_secs(interval_secs)) => {}
                    }

                    if *ckpt_stop_rx.borrow()
                        || *ckpt_task_stop_rx.borrow() != StopSignal::Running
                        || run_stopping.load(Ordering::Acquire)
                    {
                        break;
                    }

                    let (cur_bytes, saved_segs, ui_segs) = {
                        let p = planner.lock().unwrap();
                        (p.downloaded(), p.save(), p.to_segment_progress())
                    };
                    if cur_bytes.saturating_sub(last_persisted_bytes) < PERIODIC_SYNC_MIN_NEW_BYTES {
                        continue;
                    }

                    let cur_url = target_url.read().await.clone();
                    let mut st_clone = {
                        let mut st = saved_state.lock().await;
                        st.final_url = cur_url;
                        st.clone()
                    };
                    let f_clone = file.clone();
                    let mp_clone = meta_path.clone();
                    let stop_flag = run_stopping.clone();
                    let stop_watch = ckpt_task_stop_rx.clone();
                    let flush_started = Instant::now();
                    let save_res = tokio::task::spawn_blocking(move || -> std::io::Result<Option<ResumeState>> {
                        f_clone.sync_data()?;
                        // If pause/cancel/completion began while `FlushFileBuffers` was running,
                        // skip writing the stale pre-pause snapshot so the authoritative post-worker
                        // final flush writes the exact up-to-date byte cursors instead!
                        if stop_flag.load(Ordering::Acquire)
                            || *stop_watch.borrow() != StopSignal::Running
                        {
                            return Ok(None);
                        }
                        st_clone.segments = saved_segs;
                        st_clone.write_atomic(&mp_clone)?;
                        Ok(Some(st_clone))
                    })
                    .await;
                    let flush_took = flush_started.elapsed();

                    if *ckpt_stop_rx.borrow()
                        || *ckpt_task_stop_rx.borrow() != StopSignal::Running
                        || run_stopping.load(Ordering::Acquire)
                    {
                        break;
                    }

                    if let Ok(Ok(Some(updated))) = save_res {
                        *saved_state.lock().await = updated;
                        last_persisted_bytes = cur_bytes;
                        mgr.record_event(
                            &tid,
                            "INFO",
                            format!(
                                "Checkpoint saved ({} in {} ms)",
                                fmt_bytes_brief(cur_bytes),
                                flush_took.as_millis()
                            ),
                        );
                        let mut map = mgr.inner.tasks.write().await;
                        if let Some(t) = map.get_mut(&tid) {
                            if t.status == DownloadStatus::Downloading {
                                let overall_cur = progress_offset.saturating_add(cur_bytes).min(report_total);
                                t.downloaded_bytes = overall_cur.max(t.downloaded_bytes);
                                t.segments = ui_segs;
                                let _ = mgr.inner.storage.upsert_download(t);
                            }
                        }
                    }

                    // Adaptive slow-disk protection (MDM `Synced::fits` principle):
                    // If `FlushFileBuffers` stalled disk I/O > 1s, stop periodic mid-transfer flushes
                    // completely so the download flies uninterrupted (Pause/Stop/Complete still sync!).
                    if flush_took >= Duration::from_secs(1) {
                        break;
                    } else if flush_took >= Duration::from_millis(300) {
                        interval_secs = (interval_secs * 2).min(PERIODIC_SYNC_MAX_SECS);
                    }
                }
            })
        };

        // Spawn dynamic work-stealing workers — each opens its own OS handle on `part_path`
        // so Windows synchronous `FileObject->Lock` never serializes parallel segment writes!
        let mut workers = Vec::with_capacity(worker_count);
        let request_headers = Arc::new(task.request_headers.clone());
        for wid in 0..worker_count {
            let mgr = self.clone();
            let tid = task_id.to_string();
            let cloud_source = task.cloud_source.clone();
            let request_headers = request_headers.clone();
            let planner = planner.clone();
            let in_flight = in_flight_bytes.clone();
            let worker_file = OpenOptions::new()
                .read(true)
                .write(true)
                .open(part_path)
                .map(Arc::new)
                .unwrap_or_else(|_| file.clone());
            let target_url = target_url.clone();
            let refresh_state = refresh_state.clone();
            let stop_rx = stop_rx.clone();
            let abort_rx = abort_rx.clone();
            let abort_tx = abort_tx.clone();

            workers.push(tokio::spawn(async move {
                let res = mgr
                    .run_worker(
                        wid as WorkerId,
                        &tid,
                        cloud_source.as_ref(),
                        request_headers.as_ref().as_ref(),
                        total_bytes,
                        planner,
                        in_flight,
                        worker_file,
                        target_url,
                        refresh_state,
                        stop_rx,
                        abort_rx,
                    )
                    .await;
                if res.is_err() {
                    let _ = abort_tx.send(true);
                }
                res
            }));
        }

        let mut first_error: Option<DebridError> = None;
        for w in workers {
            match w.await {
                Ok(Ok(())) => {}
                Ok(Err(e)) => {
                    if first_error.is_none() {
                        first_error = Some(e);
                    }
                }
                Err(e) => {
                    if first_error.is_none() {
                        first_error = Some(DebridError::Other(format!("Worker panicked: {e}")));
                    }
                }
            }
        }

        // Stop & await BOTH reporter and background checkpoint task BEFORE final authoritative flush (MDM `#106`)
        run_stopping.store(true, Ordering::Release);
        let _ = rep_stop_tx.send(true);
        let _ = reporter_handle.await;
        let _ = checkpoint_handle.await;

        // =========================================================================
        // GUARANTEED FINAL SYNC TO DISK + SIDECAR + SQLITE BEFORE RETURNING!
        // =========================================================================
        let (final_bytes, ui_segs, final_saved_segs, is_complete) = {
            let p = planner.lock().unwrap();
            (p.downloaded(), p.to_segment_progress(), p.save(), p.is_complete())
        };
        let final_url = target_url.read().await.clone();

        if *stop_rx.borrow() != StopSignal::Cancelled {
            let mut st_clone = {
                let mut st = saved_state.lock().await;
                st.final_url = final_url.clone();
                st.clone()
            };
            let f_clone = file.clone();
            let mp_clone = meta_path.to_path_buf();
            let save_res = tokio::task::spawn_blocking(move || {
                st_clone.save(&mp_clone, final_saved_segs, &f_clone)
            })
            .await;
            if let Ok(Err(io_err)) = save_res {
                if first_error.is_none() && *stop_rx.borrow() == StopSignal::Running {
                    first_error = Some(DebridError::Io(io_err));
                }
            }

            {
                let mut map = self.inner.tasks.write().await;
                if let Some(t) = map.get_mut(task_id) {
                    t.downloaded_bytes = progress_offset.saturating_add(final_bytes).min(report_total);
                    t.segments = ui_segs;
                    t.speed_bytes_per_sec = 0;
                    t.eta_seconds = None;
                    let _ = self.inner.storage.upsert_download(t);
                }
            }
        }

        if *stop_rx.borrow() != StopSignal::Running {
            return Ok(None);
        }

        if let Some(err) = first_error {
            return Err(err);
        }

        if !is_complete {
            return Err(DebridError::Other(format!(
                "Download ended incomplete ({final_bytes} / {total_bytes} bytes); partial progress saved for resume"
            )));
        }

        // Unwrap the shared Arc<File> (all workers & reporter have exited and dropped their clones)
        let owned_file = Arc::try_unwrap(file)
            .map_err(|_| DebridError::Other("Part file handle still in use".into()))?;
        Ok(Some((Some(owned_file), total_bytes)))
    }

    #[allow(clippy::too_many_arguments)]
    async fn run_worker(
        &self,
        worker_id: WorkerId,
        task_id: &str,
        cloud_source: Option<&CloudDownloadSource>,
        request_headers: Option<&HashMap<String, String>>,
        total_bytes: u64,
        planner: Arc<std::sync::Mutex<Planner>>,
        in_flight_bytes: Arc<AtomicU64>,
        file: Arc<File>,
        target_url: Arc<RwLock<String>>,
        refresh_state: Arc<Mutex<(u64, usize)>>,
        mut stop_rx: watch::Receiver<StopSignal>,
        mut abort_rx: watch::Receiver<bool>,
    ) -> Result<()> {
        let mut after: Option<u64> = None;
        let mut attempt = 0usize;

        loop {
            if *stop_rx.borrow() != StopSignal::Running || *abort_rx.borrow() {
                planner.lock().unwrap().release(worker_id);
                return Ok(());
            }

            let next = {
                let mut p = planner.lock().unwrap();
                let a = p.assign(worker_id, after.take());
                (a, p.is_complete())
            };

            let assignment = match next {
                (Some(a), _) => a,
                (None, true) => return Ok(()),
                (None, false) => {
                    // Nothing large enough to steal right now; wait briefly in case a peer fails/releases
                    if !cancellable_sleep(
                        Duration::from_millis(120),
                        &mut stop_rx,
                        &mut abort_rx,
                    )
                    .await
                    {
                        return Ok(());
                    }
                    continue;
                }
            };

            // MDM-style 64-byte resume overlap check: re-fetch up to 64 bytes immediately before
            // `assignment.from` and compare byte-for-byte with `.debridpart` on disk!
            let overlap = assignment.written.min(VERIFY_OVERLAP);
            let req_start = assignment.from - overlap;
            let req_end = assignment.to - 1;
            let range_header = format!("bytes={req_start}-{req_end}");

            let (url_snapshot, url_gen) = {
                let g = refresh_state.lock().await.0;
                (target_url.read().await.clone(), g)
            };

            let req_fut = apply_custom_headers(
                self.inner
                    .client
                    .get(&url_snapshot)
                    .header(RANGE, range_header)
                    .header(ACCEPT_ENCODING, "identity"),
                request_headers,
            )
            .send();

            let mut header_timed_out = false;
            let resp_opt = tokio::select! {
                _ = stop_rx.changed() => None,
                _ = abort_rx.changed() => None,
                _ = tokio::time::sleep(Duration::from_secs(WORKER_HEADER_TIMEOUT_SECS)) => {
                    header_timed_out = true;
                    None
                }
                r = req_fut => Some(r),
            };

            if header_timed_out {
                planner.lock().unwrap().release(worker_id);
                attempt += 1;
                if attempt >= MAX_RETRIES {
                    return Err(DebridError::Other(format!(
                        "Worker {worker_id} timed out waiting for HTTP response headers; partial file preserved"
                    )));
                }
                if !cancellable_sleep(
                    Duration::from_secs((1u64 << attempt.min(3)).min(8)),
                    &mut stop_rx,
                    &mut abort_rx,
                )
                .await
                {
                    return Ok(());
                }
                continue;
            }

            let Some(req_res) = resp_opt else {
                planner.lock().unwrap().release(worker_id);
                return Ok(());
            };

            let resp = match req_res {
                Ok(r) => r,
                Err(e) => {
                    planner.lock().unwrap().release(worker_id);
                    attempt += 1;
                    if attempt >= MAX_RETRIES {
                        return Err(DebridError::Http(e));
                    }
                    if !cancellable_sleep(
                        Duration::from_secs((1u64 << attempt.min(3)).min(8)),
                        &mut stop_rx,
                        &mut abort_rx,
                    )
                    .await
                    {
                        return Ok(());
                    }
                    continue;
                }
            };

            let status = resp.status();

            // Expired signed Debrid URL (e.g. TorBox 3-hour link expired while paused): auto-refresh!
            if matches!(
                status,
                StatusCode::BAD_REQUEST
                    | StatusCode::UNAUTHORIZED
                    | StatusCode::FORBIDDEN
                    | StatusCode::NOT_FOUND
                    | StatusCode::GONE
            ) {
                planner.lock().unwrap().release(worker_id);
                if let Some(src) = cloud_source {
                    if self
                        .try_refresh_task_url(task_id, src, url_gen, &target_url, &refresh_state)
                        .await
                    {
                        attempt = 0;
                        continue;
                    }
                }
                // Check if other workers are still running (per-host connection cap)
                let others_working = planner.lock().unwrap().active_workers() > 0;
                if others_working && status == StatusCode::FORBIDDEN {
                    return Ok(());
                }
                attempt += 1;
                if attempt >= 3 {
                    return Err(DebridError::Other(format!(
                        "Server returned HTTP {} (link may have expired; partial file preserved)",
                        status.as_u16()
                    )));
                }
                if !cancellable_sleep(Duration::from_secs(2), &mut stop_rx, &mut abort_rx).await {
                    return Ok(());
                }
                continue;
            }

            // Strictly enforce HTTP 206 Partial Content so we NEVER write byte 0 at an offset!
            if status == StatusCode::OK {
                planner.lock().unwrap().release(worker_id);
                return Err(DebridError::Other(
                    "Server ignored byte-range request (returned HTTP 200 instead of 206); partial file preserved"
                        .into(),
                ));
            }

            if status == StatusCode::TOO_MANY_REQUESTS || status == StatusCode::SERVICE_UNAVAILABLE
            {
                planner.lock().unwrap().release(worker_id);
                let others_working = planner.lock().unwrap().active_workers() > 0;
                if others_working && attempt >= 2 {
                    // Gracefully retire extra connection when host throttles concurrent streams
                    return Ok(());
                }
                attempt += 1;
                if attempt >= MAX_RETRIES {
                    return Err(DebridError::Other(format!(
                        "Server throttled connection (HTTP {}); partial file preserved",
                        status.as_u16()
                    )));
                }
                if !cancellable_sleep(
                    Duration::from_secs((1u64 << attempt.min(3)).min(8)),
                    &mut stop_rx,
                    &mut abort_rx,
                )
                .await
                {
                    return Ok(());
                }
                continue;
            }

            if status != StatusCode::PARTIAL_CONTENT {
                planner.lock().unwrap().release(worker_id);
                attempt += 1;
                if attempt >= MAX_RETRIES {
                    return Err(DebridError::Other(format!(
                        "Segment worker failed with HTTP {}",
                        status.as_u16()
                    )));
                }
                if !cancellable_sleep(
                    Duration::from_secs((1u64 << attempt.min(3)).min(8)),
                    &mut stop_rx,
                    &mut abort_rx,
                )
                .await
                {
                    return Ok(());
                }
                continue;
            }

            // Validate Content-Range header matches exact requested start & total size!
            if let Some(cr_str) = resp.headers().get(CONTENT_RANGE).and_then(|v| v.to_str().ok()) {
                if let Some((got_start, _got_end, got_total)) = parse_content_range(cr_str) {
                    if got_start != req_start {
                        planner.lock().unwrap().release(worker_id);
                        return Err(DebridError::Other(format!(
                            "Server returned wrong byte offset (expected {req_start}, got {got_start}); partial file preserved"
                        )));
                    }
                    if let Some(t) = got_total {
                        if t != total_bytes {
                            planner.lock().unwrap().release(worker_id);
                            return Err(DebridError::Other(format!(
                                "Remote file size changed ({total_bytes} -> {t} bytes); refusing to corrupt partial file"
                            )));
                        }
                    }
                }
            }

            let mut stream = resp.bytes_stream();
            let mut pos = assignment.from;
            let mut overlap_needed = overlap as usize;
            let mut overlap_buf: Vec<u8> = if overlap_needed > 0 {
                Vec::with_capacity(overlap_needed)
            } else {
                Vec::new()
            };
            let mut stream_err: Option<reqwest::Error> = None;
            let mut read_timed_out = false;
            let mut segment_done_end: Option<u64> = None;
            let mut lost_or_split = false;
            let mut received_any_new = false;

            // Double-buffered 512 KiB async disk writer: network reads overlap 100% with disk I/O!
            let mut write_buf: Vec<u8> = Vec::with_capacity(WRITE_BATCH_BYTES);
            let mut write_buf_start: u64 = pos;
            let mut last_write_flush = Instant::now();
            let mut pending_write: Option<tokio::task::JoinHandle<Result<Option<u64>>>> = None;

            async fn finish_pending(
                pending: &mut Option<tokio::task::JoinHandle<Result<Option<u64>>>>,
            ) -> Result<Option<u64>> {
                if let Some(h) = pending.take() {
                    h.await
                        .map_err(|e| DebridError::Other(format!("Disk write panicked: {e}")))?
                } else {
                    Ok(None)
                }
            }

            let submit_batch = |buf: &mut Vec<u8>,
                                buf_start: u64,
                                f: &Arc<File>,
                                pl: &Arc<std::sync::Mutex<Planner>>,
                                inflight: &Arc<AtomicU64>,
                                wid: WorkerId|
             -> Option<tokio::task::JoinHandle<Result<Option<u64>>>> {
                if buf.is_empty() {
                    return None;
                }
                let data = std::mem::replace(buf, Vec::with_capacity(WRITE_BATCH_BYTES));
                let len = data.len() as u64;
                let f_clone = f.clone();
                let pl_clone = pl.clone();
                let inflight_clone = inflight.clone();
                Some(tokio::task::spawn_blocking(move || {
                    let res = write_all_at(&f_clone, buf_start, &data);
                    inflight_clone.fetch_sub(len, Ordering::Relaxed);
                    res?;
                    let end = pl_clone.lock().unwrap().commit(wid, buf_start + len);
                    Ok(end)
                }))
            };

            loop {
                if *stop_rx.borrow() != StopSignal::Running || *abort_rx.borrow() {
                    if finish_pending(&mut pending_write).await.is_ok() {
                        if let Some(h) = submit_batch(
                            &mut write_buf,
                            write_buf_start,
                            &file,
                            &planner,
                            &in_flight_bytes,
                            worker_id,
                        ) {
                            let _ = h.await;
                        }
                    } else if !write_buf.is_empty() {
                        in_flight_bytes.fetch_sub(write_buf.len() as u64, Ordering::Relaxed);
                        write_buf.clear();
                    }
                    planner.lock().unwrap().release(worker_id);
                    return Ok(());
                }

                let next_chunk = tokio::select! {
                    _ = stop_rx.changed() => {
                        if finish_pending(&mut pending_write).await.is_ok() {
                            if let Some(h) = submit_batch(&mut write_buf, write_buf_start, &file, &planner, &in_flight_bytes, worker_id) {
                                let _ = h.await;
                            }
                        } else if !write_buf.is_empty() {
                            in_flight_bytes.fetch_sub(write_buf.len() as u64, Ordering::Relaxed);
                            write_buf.clear();
                        }
                        planner.lock().unwrap().release(worker_id);
                        return Ok(());
                    }
                    _ = abort_rx.changed() => {
                        if finish_pending(&mut pending_write).await.is_ok() {
                            if let Some(h) = submit_batch(&mut write_buf, write_buf_start, &file, &planner, &in_flight_bytes, worker_id) {
                                let _ = h.await;
                            }
                        } else if !write_buf.is_empty() {
                            in_flight_bytes.fetch_sub(write_buf.len() as u64, Ordering::Relaxed);
                            write_buf.clear();
                        }
                        planner.lock().unwrap().release(worker_id);
                        return Ok(());
                    }
                    _ = tokio::time::sleep(Duration::from_secs(WORKER_READ_TIMEOUT_SECS)) => {
                        read_timed_out = true;
                        None
                    }
                    item = stream.next() => item,
                };

                let Some(item) = next_chunk else {
                    break;
                };

                let chunk = match item {
                    Ok(c) => c,
                    Err(e) => {
                        stream_err = Some(e);
                        break;
                    }
                };

                if chunk.is_empty() {
                    continue;
                }

                let mut offset = 0usize;

                // Phase 1: MDM 64-byte resume overlap verification!
                if overlap_needed > 0 {
                    let take = overlap_needed.min(chunk.len());
                    overlap_buf.extend_from_slice(&chunk[..take]);
                    overlap_needed -= take;
                    offset += take;

                    if overlap_needed == 0 {
                        let f_clone = file.clone();
                        let expected_len = overlap_buf.len();
                        let disk_bytes = tokio::task::spawn_blocking(move || {
                            read_exact_at(&f_clone, req_start, expected_len)
                        })
                        .await
                        .map_err(|e| DebridError::Other(format!("Overlap read panicked: {e}")))??;

                        if disk_bytes != overlap_buf {
                            planner.lock().unwrap().release(worker_id);
                            return Err(DebridError::Other(
                                "Remote file contents changed since pause (overlap check failed); partial file preserved"
                                    .into(),
                            ));
                        }
                    }

                    if offset >= chunk.len() {
                        continue;
                    }
                }

                // Phase 2: Claim -> double-buffered 512 KiB async disk write -> commit!
                while offset < chunk.len() {
                    let rem_len = (chunk.len() - offset) as u64;
                    let granted = match planner.lock().unwrap().claim(worker_id, pos, rem_len) {
                        Claim::Granted(n) => n,
                        Claim::Lost => {
                            lost_or_split = true;
                            break;
                        }
                    };

                    if granted == 0 {
                        // Segment end shrank to `pos` due to dynamic work-stealing!
                        if let Some(end) = finish_pending(&mut pending_write).await? {
                            segment_done_end = Some(end);
                        }
                        if let Some(h) = submit_batch(
                            &mut write_buf,
                            write_buf_start,
                            &file,
                            &planner,
                            &in_flight_bytes,
                            worker_id,
                        ) {
                            if let Some(end) = h.await.map_err(|e| {
                                DebridError::Other(format!("Disk write panicked: {e}"))
                            })?? {
                                segment_done_end = Some(end);
                            }
                        } else if segment_done_end.is_none() {
                            if let Some(end) = planner.lock().unwrap().commit(worker_id, pos) {
                                segment_done_end = Some(end);
                            }
                        }
                        lost_or_split = true;
                        break;
                    }

                    if write_buf.is_empty() {
                        write_buf_start = pos;
                    }
                    write_buf.extend_from_slice(&chunk[offset..offset + granted as usize]);
                    in_flight_bytes.fetch_add(granted, Ordering::Relaxed);
                    pos += granted;
                    offset += granted as usize;
                    received_any_new = true;
                    self.throttle_if_needed(granted, &mut stop_rx, Some(&mut abort_rx))
                        .await;
                    if *stop_rx.borrow() != StopSignal::Running || *abort_rx.borrow() {
                        break;
                    }

                    let reached_batch = write_buf.len() >= WRITE_BATCH_BYTES;
                    let reached_time = last_write_flush.elapsed() >= Duration::from_millis(500);
                    if reached_batch || reached_time {
                        // Wait only for the PREVIOUS background write (bounded 2x buffer) then submit
                        // this batch asynchronously so TCP reads resume immediately!
                        if let Some(end) = finish_pending(&mut pending_write).await? {
                            segment_done_end = Some(end);
                        }
                        pending_write = submit_batch(
                            &mut write_buf,
                            write_buf_start,
                            &file,
                            &planner,
                            &in_flight_bytes,
                            worker_id,
                        );
                        last_write_flush = Instant::now();
                        if segment_done_end.is_some() {
                            break;
                        }
                    }
                }

                if segment_done_end.is_some() || lost_or_split {
                    break;
                }
            }

            // Always drain any in-flight background write AND remaining buffer before committing/retrying
            if let Some(end) = finish_pending(&mut pending_write).await? {
                segment_done_end = Some(end);
            }
            if let Some(h) = submit_batch(
                &mut write_buf,
                write_buf_start,
                &file,
                &planner,
                &in_flight_bytes,
                worker_id,
            ) {
                if let Some(end) = h
                    .await
                    .map_err(|e| DebridError::Other(format!("Disk write panicked: {e}")))??
                {
                    segment_done_end = Some(end);
                }
            }

            if let Some(end) = segment_done_end {
                after = Some(end);
                attempt = 0;
                continue;
            }

            if lost_or_split {
                planner.lock().unwrap().release(worker_id);
                attempt = 0;
                continue;
            }

            // Stream ended prematurely, stalled, or errored: release worker (committed bytes are preserved!)
            planner.lock().unwrap().release(worker_id);
            if received_any_new && !read_timed_out {
                attempt = 0;
            } else {
                attempt += 1;
            }

            if attempt >= MAX_RETRIES {
                return match stream_err {
                    Some(e) => Err(DebridError::Http(e)),
                    None if read_timed_out => Err(DebridError::Other(format!(
                        "Worker {worker_id} timed out waiting for data at byte {pos}; partial file preserved"
                    ))),
                    None => Err(DebridError::Other(format!(
                        "Worker {worker_id} stream ended prematurely at byte {pos}; partial file preserved"
                    ))),
                };
            }

            if !cancellable_sleep(
                Duration::from_secs((1u64 << attempt.min(3)).min(8)),
                &mut stop_rx,
                &mut abort_rx,
            )
            .await
            {
                return Ok(());
            }
        }
    }

    /// Deduplicated Debrid signed-link refresh across concurrent segment workers.
    async fn try_refresh_task_url(
        &self,
        task_id: &str,
        source: &CloudDownloadSource,
        seen_gen: u64,
        target_url: &Arc<RwLock<String>>,
        refresh_state: &Arc<Mutex<(u64, usize)>>,
    ) -> bool {
        let Some(refresher) = &self.inner.link_refresher else {
            return false;
        };

        let mut guard = refresh_state.lock().await;
        // Another worker already refreshed the link while we waited for the lock!
        if guard.0 > seen_gen {
            return true;
        }
        // Cap refreshes per download session to avoid hammering provider API
        if guard.1 >= 2 {
            return false;
        }
        guard.1 += 1;

        match refresher(source.clone()).await {
            Ok(fresh_url) if !fresh_url.trim().is_empty() => {
                let fresh = fresh_url.trim().to_string();
                *target_url.write().await = fresh.clone();
                guard.0 += 1;
                let mut tasks = self.inner.tasks.write().await;
                if let Some(t) = tasks.get_mut(task_id) {
                    t.url = fresh.clone();
                    t.remote_host = crate::diagnostics::url_host_only(&fresh);
                    let _ = self.inner.storage.upsert_download(t);
                }
                drop(tasks);
                self.record_event(task_id, "INFO", "Refreshed expired Debrid download link");
                true
            }
            _ => false,
        }
    }

    async fn run_single_stream(
        &self,
        task_id: &str,
        task: &DownloadTask,
        final_url: &str,
        part_path: &Path,
        mut stop_rx: watch::Receiver<StopSignal>,
    ) -> Result<Option<(Option<File>, u64)>> {
        let mut downloaded = if task.supports_range && part_path.exists() {
            std::fs::metadata(part_path)
                .map(|m| m.len().min(task.downloaded_bytes))
                .unwrap_or(0)
        } else {
            0
        };
        let total = task.total_bytes;

        let mut active_url = final_url.to_string();
        let mut refreshed = false;
        let resp = loop {
            let mut req = apply_custom_headers(
                self.inner
                    .client
                    .get(&active_url)
                    .header(ACCEPT_ENCODING, "identity"),
                task.request_headers.as_ref(),
            );
            if downloaded > 0 && task.supports_range {
                req = req.header(RANGE, format!("bytes={downloaded}-"));
            }

            let resp = tokio::select! {
                _ = stop_rx.changed() => return Ok(None),
                r = req.send() => r?,
            };
            let status = resp.status();
            if !refreshed
                && matches!(
                    status,
                    StatusCode::BAD_REQUEST
                        | StatusCode::UNAUTHORIZED
                        | StatusCode::FORBIDDEN
                        | StatusCode::NOT_FOUND
                        | StatusCode::GONE
                )
            {
                if let (Some(src), Some(refresher)) = (&task.cloud_source, &self.inner.link_refresher)
                {
                    if let Ok(fresh_url) = refresher(src.clone()).await {
                        let fresh = fresh_url.trim().to_string();
                        if !fresh.is_empty() {
                            refreshed = true;
                            active_url = fresh.clone();
                            {
                                let mut tasks = self.inner.tasks.write().await;
                                if let Some(t) = tasks.get_mut(task_id) {
                                    t.url = fresh.clone();
                                    t.remote_host = crate::diagnostics::url_host_only(&fresh);
                                    let _ = self.inner.storage.upsert_download(t);
                                }
                            }
                            self.record_event(
                                task_id,
                                "INFO",
                                "Refreshed expired Debrid download link",
                            );
                            continue;
                        }
                    }
                }
            }
            break resp.error_for_status()?;
        };

        // Never seek & write byte 0 at an offset if server returned 200 or wrong Content-Range!
        let range_offset_matches = resp
            .headers()
            .get(CONTENT_RANGE)
            .and_then(|v| v.to_str().ok())
            .and_then(parse_content_range)
            .map(|(start, _, _)| start == downloaded)
            .unwrap_or(false);

        let mut file =
            if downloaded > 0 && resp.status() == StatusCode::PARTIAL_CONTENT && range_offset_matches
            {
                let mut f = OpenOptions::new().write(true).open(part_path)?;
                f.seek(SeekFrom::Start(downloaded))?;
                f
            } else {
                downloaded = 0;
                File::create(part_path)?
            };

        let mut stream = resp.bytes_stream();
        let mut last_tick = Instant::now();
        let mut last_bytes = downloaded;
        let mut smooth_speed = 0.0f64;

        loop {
            let next_item = tokio::select! {
                _ = stop_rx.changed() => {
                    let _ = file.flush();
                    let _ = file.sync_data();
                    self.flush_single_stream_progress(task_id, downloaded, false).await;
                    return Ok(None);
                }
                item = stream.next() => item,
            };

            let Some(item) = next_item else {
                break;
            };

            let chunk = item?;
            file.write_all(&chunk)?;
            downloaded = downloaded.saturating_add(chunk.len() as u64);
            self.throttle_if_needed(chunk.len() as u64, &mut stop_rx, None)
                .await;

            if last_tick.elapsed() >= Duration::from_millis(PROGRESS_REPORT_INTERVAL_MS) {
                let elapsed = last_tick.elapsed().as_secs_f64().max(0.05);
                let delta = downloaded.saturating_sub(last_bytes);
                let inst = delta as f64 / elapsed;
                smooth_speed = if smooth_speed == 0.0 {
                    inst
                } else {
                    smooth_speed * 0.65 + inst * 0.35
                };
                last_tick = Instant::now();
                last_bytes = downloaded;

                let speed_u64 = smooth_speed as u64;
                let eta = if speed_u64 > 0 && total > downloaded {
                    Some((total - downloaded) / speed_u64)
                } else {
                    None
                };

                {
                    let mut map = self.inner.tasks.write().await;
                    if let Some(t) = map.get_mut(task_id) {
                        t.downloaded_bytes = downloaded;
                        t.speed_bytes_per_sec = speed_u64;
                        t.eta_seconds = eta;
                        if let Some(seg) = t.segments.first_mut() {
                            seg.downloaded = downloaded;
                        }
                        let _ = self.inner.storage.upsert_download(t);
                    }
                }
                self.emit_snapshot().await;
            }
        }

        file.flush()?;
        file.sync_all()?;
        drop(file);
        self.flush_single_stream_progress(task_id, downloaded, true)
            .await;

        Ok(Some((None, downloaded)))
    }

    async fn flush_single_stream_progress(&self, task_id: &str, downloaded: u64, done: bool) {
        let mut map = self.inner.tasks.write().await;
        if let Some(t) = map.get_mut(task_id) {
            t.downloaded_bytes = downloaded;
            t.speed_bytes_per_sec = 0;
            t.eta_seconds = None;
            if let Some(seg) = t.segments.first_mut() {
                seg.downloaded = downloaded;
                seg.done = done;
            }
            let _ = self.inner.storage.upsert_download(t);
        }
    }

    /// Exact global GCRA virtual-time bandwidth pacer shared across all concurrent downloads and
    /// all parallel HTTP Range workers.
    ///
    /// Unlike a fixed-window counter that wipes overshoot debt every 100ms (which broke speed
    /// limiting on 8-32 connection Range downloads), every received chunk reserves its exact
    /// wire time `bytes / limit_bps` on a single monotonic virtual clock `pacer_next_slot`.
    /// Sleeping is immediately cancellable on Pause/Cancel (`stop_rx`), worker abort (`abort_rx`),
    /// or live speed-limit updates (`speed_limit_tx`).
    async fn throttle_if_needed(
        &self,
        bytes_written: u64,
        stop_rx: &mut watch::Receiver<StopSignal>,
        mut abort_rx: Option<&mut watch::Receiver<bool>>,
    ) {
        if bytes_written == 0 {
            return;
        }
        let limit_kbps = self.inner.speed_limit_kbps.load(Ordering::Relaxed);
        if limit_kbps == 0 {
            return;
        }

        let mut limit_rx = self.inner.speed_limit_tx.subscribe();
        let active_limit_kbps = *limit_rx.borrow_and_update();
        if active_limit_kbps == 0 {
            return;
        }
        let limit_bps = (active_limit_kbps as f64) * 1024.0;
        let cost = Duration::from_secs_f64((bytes_written as f64) / limit_bps);

        let wait = {
            let mut slot = self.inner.pacer_next_slot.lock().unwrap();
            let now = Instant::now();
            // Small 40ms burst allowance avoids micro-stutters on first packet without ever
            // letting sustained throughput exceed `limit_kbps`.
            let floor = now.checked_sub(Duration::from_millis(40)).unwrap_or(now);
            let base = if *slot < floor { floor } else { *slot };
            let target = base + cost;
            *slot = target;
            target.saturating_duration_since(now)
        };

        if wait.is_zero() {
            return;
        }

        if let Some(abort) = abort_rx.as_mut() {
            tokio::select! {
                _ = stop_rx.changed() => {}
                _ = abort.changed() => {}
                _ = limit_rx.changed() => {}
                _ = tokio::time::sleep(wait) => {}
            }
        } else {
            tokio::select! {
                _ = stop_rx.changed() => {}
                _ = limit_rx.changed() => {}
                _ = tokio::time::sleep(wait) => {}
            }
        }
    }

    async fn probe_url_with_refresh(
        &self,
        task: &mut DownloadTask,
        stop_rx: &watch::Receiver<StopSignal>,
    ) -> Result<ProbeInfo> {
        match self
            .probe_url(&task.url, task.request_headers.as_ref(), stop_rx)
            .await
        {
            Ok(info) => Ok(info),
            Err(ProbeError::LinkExpired(code)) => {
                if let (Some(src), Some(refresher)) = (&task.cloud_source, &self.inner.link_refresher)
                {
                    if let Ok(fresh_url) = refresher(src.clone()).await {
                        let fresh = fresh_url.trim().to_string();
                        if !fresh.is_empty() {
                            task.url = fresh;
                            let _ = self.inner.storage.upsert_download(task);
                            return self
                                .probe_url(&task.url, task.request_headers.as_ref(), stop_rx)
                                .await
                                .map_err(ProbeError::into_debrid);
                        }
                    }
                }
                Err(DebridError::Other(format!(
                    "Download link returned HTTP {code} (expired or unauthorized)"
                )))
            }
            Err(e) => Err(e.into_debrid()),
        }
    }

    /// Range-first probe (`GET Range: bytes=0-0`):
    /// Never assumes `supports_range = false` just because a CDN omitted `Accept-Ranges` on `HEAD`!
    /// Falls back to `HEAD` only if `GET Range` returned `416` or wasn't usable.
    async fn probe_url(
        &self,
        url: &str,
        request_headers: Option<&HashMap<String, String>>,
        stop_rx: &watch::Receiver<StopSignal>,
    ) -> std::result::Result<ProbeInfo, ProbeError> {
        let mut stop = stop_rx.clone();

        // 1. Primary probe: `GET Range: bytes=0-0` (1 round trip, works on TorBox, RD, AD, R2, S3, Bunny!)
        let get_fut = apply_custom_headers(
            self.inner
                .client
                .get(url)
                .header(RANGE, "bytes=0-0")
                .header(ACCEPT_ENCODING, "identity"),
            request_headers,
        )
        .send();

        let resp_res = tokio::select! {
            _ = stop.changed() => return Err(ProbeError::Cancelled),
            _ = tokio::time::sleep(Duration::from_secs(WORKER_HEADER_TIMEOUT_SECS)) => {
                return Err(ProbeError::Other("Timed out waiting for server headers".into()));
            }
            r = get_fut => r,
        };

        if let Ok(resp) = resp_res {
            let status = resp.status();
            let final_url = resp.url().to_string();
            let filename = resp
                .headers()
                .get(CONTENT_DISPOSITION)
                .and_then(|v| v.to_str().ok())
                .and_then(parse_content_disposition_filename);
            let etag = resp
                .headers()
                .get(ETAG)
                .and_then(|v| v.to_str().ok())
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty() && !s.starts_with("W/"));
            let last_modified = resp
                .headers()
                .get(LAST_MODIFIED)
                .and_then(|v| v.to_str().ok())
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty());

            if status == StatusCode::PARTIAL_CONTENT {
                let total_from_range = resp
                    .headers()
                    .get(CONTENT_RANGE)
                    .and_then(|v| v.to_str().ok())
                    .and_then(parse_content_range)
                    .and_then(|(_, _, total)| total);

                let total_bytes = match total_from_range {
                    Some(n) if n > 0 => n,
                    _ => self
                        .head_content_length(&final_url, request_headers, &mut stop)
                        .await
                        .unwrap_or(0),
                };

                return Ok(ProbeInfo {
                    total_bytes,
                    supports_range: true,
                    filename,
                    final_url,
                    etag,
                    last_modified,
                });
            }

            if status == StatusCode::OK {
                let total_bytes = resp
                    .headers()
                    .get(CONTENT_LENGTH)
                    .and_then(|v| v.to_str().ok())
                    .and_then(|s| s.parse::<u64>().ok())
                    .unwrap_or(0);
                let advertises_ranges = resp
                    .headers()
                    .get(ACCEPT_RANGES)
                    .and_then(|v| v.to_str().ok())
                    .map(|s| s.to_ascii_lowercase().contains("bytes"))
                    .unwrap_or(false);
                // Some CDNs/proxies ignore a 1-byte `bytes=0-0` probe even while supporting ranges;
                // if `Accept-Ranges: bytes` is advertised on a multi-byte file, confirm with `bytes=0-1`.
                if advertises_ranges && total_bytes > 1 {
                    drop(resp);
                    let retry_fut = apply_custom_headers(
                        self.inner
                            .client
                            .get(&final_url)
                            .header(RANGE, "bytes=0-1")
                            .header(ACCEPT_ENCODING, "identity"),
                        request_headers,
                    )
                    .send();
                    let retry_res = tokio::select! {
                        _ = stop.changed() => return Err(ProbeError::Cancelled),
                        _ = tokio::time::sleep(Duration::from_secs(WORKER_HEADER_TIMEOUT_SECS)) => {
                            return Ok(ProbeInfo {
                                total_bytes,
                                supports_range: false,
                                filename,
                                final_url,
                                etag,
                                last_modified,
                            });
                        }
                        r = retry_fut => r,
                    };
                    if let Ok(r2) = retry_res {
                        if r2.status() == StatusCode::PARTIAL_CONTENT {
                            let cr_total = r2
                                .headers()
                                .get(CONTENT_RANGE)
                                .and_then(|v| v.to_str().ok())
                                .and_then(parse_content_range)
                                .and_then(|(_, _, t)| t)
                                .unwrap_or(total_bytes);
                            return Ok(ProbeInfo {
                                total_bytes: cr_total,
                                supports_range: true,
                                filename,
                                final_url: r2.url().to_string(),
                                etag,
                                last_modified,
                            });
                        }
                    }
                }
                return Ok(ProbeInfo {
                    total_bytes,
                    supports_range: false,
                    filename,
                    final_url,
                    etag,
                    last_modified,
                });
            }

            if matches!(
                status,
                StatusCode::BAD_REQUEST
                    | StatusCode::UNAUTHORIZED
                    | StatusCode::FORBIDDEN
                    | StatusCode::NOT_FOUND
                    | StatusCode::GONE
            ) {
                return Err(ProbeError::LinkExpired(status.as_u16()));
            }
        }

        // 2. Fallback to `HEAD` (e.g. 0-byte file returning 416, or proxy blocking Range header on probe)
        let head_fut =
            apply_custom_headers(self.inner.client.head(url), request_headers).send();
        let resp = tokio::select! {
            _ = stop.changed() => return Err(ProbeError::Cancelled),
            r = head_fut => r.map_err(ProbeError::Http)?,
        };

        let status = resp.status();
        if matches!(
            status,
            StatusCode::BAD_REQUEST
                | StatusCode::UNAUTHORIZED
                | StatusCode::FORBIDDEN
                | StatusCode::NOT_FOUND
                | StatusCode::GONE
        ) {
            return Err(ProbeError::LinkExpired(status.as_u16()));
        }
        let resp = resp.error_for_status().map_err(ProbeError::Http)?;

        let total_bytes = resp
            .headers()
            .get(CONTENT_LENGTH)
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.parse::<u64>().ok())
            .unwrap_or(0);
        let supports_range = resp
            .headers()
            .get(ACCEPT_RANGES)
            .and_then(|v| v.to_str().ok())
            .map(|s| s.to_lowercase().contains("bytes"))
            .unwrap_or(false);
        let filename = resp
            .headers()
            .get(CONTENT_DISPOSITION)
            .and_then(|v| v.to_str().ok())
            .and_then(parse_content_disposition_filename);
        let etag = resp
            .headers()
            .get(ETAG)
            .and_then(|v| v.to_str().ok())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty() && !s.starts_with("W/"));
        let last_modified = resp
            .headers()
            .get(LAST_MODIFIED)
            .and_then(|v| v.to_str().ok())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());

        Ok(ProbeInfo {
            total_bytes,
            supports_range,
            filename,
            final_url: resp.url().to_string(),
            etag,
            last_modified,
        })
    }

    async fn head_content_length(
        &self,
        url: &str,
        request_headers: Option<&HashMap<String, String>>,
        stop_rx: &mut watch::Receiver<StopSignal>,
    ) -> Option<u64> {
        let fut = apply_custom_headers(self.inner.client.head(url), request_headers).send();
        let resp = tokio::select! {
            _ = stop_rx.changed() => return None,
            r = fut => r.ok()?,
        };
        if !resp.status().is_success() {
            return None;
        }
        resp.headers()
            .get(CONTENT_LENGTH)
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.parse::<u64>().ok())
    }
}

struct ProbeInfo {
    total_bytes: u64,
    supports_range: bool,
    filename: Option<String>,
    final_url: String,
    etag: Option<String>,
    last_modified: Option<String>,
}

enum ProbeError {
    LinkExpired(u16),
    Http(reqwest::Error),
    Other(String),
    Cancelled,
}

impl ProbeError {
    fn into_debrid(self) -> DebridError {
        match self {
            Self::LinkExpired(code) => {
                DebridError::Other(format!("Download link returned HTTP {code}"))
            }
            Self::Http(e) => DebridError::Http(e),
            Self::Other(msg) => DebridError::Other(msg),
            Self::Cancelled => DebridError::Other("Cancelled".into()),
        }
    }
}

async fn wait_settled(mut done_rx: watch::Receiver<bool>, timeout: Duration) -> bool {
    if *done_rx.borrow() {
        return true;
    }
    tokio::time::timeout(timeout, async move {
        while !*done_rx.borrow() {
            if done_rx.changed().await.is_err() {
                break;
            }
        }
    })
    .await
    .is_ok()
}

async fn cancellable_sleep(
    dur: Duration,
    stop_rx: &mut watch::Receiver<StopSignal>,
    abort_rx: &mut watch::Receiver<bool>,
) -> bool {
    if *stop_rx.borrow() != StopSignal::Running || *abort_rx.borrow() {
        return false;
    }
    tokio::select! {
        _ = stop_rx.changed() => *stop_rx.borrow() == StopSignal::Running,
        _ = abort_rx.changed() => !*abort_rx.borrow(),
        _ = tokio::time::sleep(dur) => true,
    }
}

async fn remove_file_with_retry(path: &Path) {
    if !path.exists() {
        return;
    }
    for _ in 0..4 {
        if std::fs::remove_file(path).is_ok() || !path.exists() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(80)).await;
    }
}

/// Parses `Content-Range: bytes <start>-<end>/<total|*>` -> `(start, end, Option<total>)`.
pub fn parse_content_range(header: &str) -> Option<(u64, u64, Option<u64>)> {
    let trimmed = header.trim();
    let rest = if trimmed.len() >= 6 && trimmed[..6].eq_ignore_ascii_case("bytes ") {
        trimmed[6..].trim()
    } else {
        return None;
    };
    let (range_part, total_part) = rest.split_once('/')?;
    let (start_s, end_s) = range_part.trim().split_once('-')?;
    let start = start_s.trim().parse::<u64>().ok()?;
    let end = end_s.trim().parse::<u64>().ok()?;
    let total = match total_part.trim() {
        "*" => None,
        n => Some(n.parse::<u64>().ok()?),
    };
    Some((start, end, total))
}

pub fn build_segments(total_bytes: u64, count: usize) -> Vec<SegmentProgress> {
    let mut p = Planner::new(total_bytes, 1);
    p.spread(count.max(1));
    p.to_segment_progress()
}

fn guess_filename_from_url(url: &str) -> String {
    if let Ok(parsed) = url::Url::parse(url) {
        if let Some(seg) = parsed
            .path_segments()
            .and_then(|mut s| s.next_back())
            .filter(|s| !s.is_empty())
        {
            let decoded = urlencoding::decode(seg).unwrap_or_else(|_| seg.into());
            if !decoded.trim().is_empty() {
                return decoded.to_string();
            }
        }
    }
    format!("download-{}.bin", &Uuid::new_v4().to_string()[..8])
}

fn parse_content_disposition_filename(header: &str) -> Option<String> {
    for part in header.split(';') {
        let trimmed = part.trim();
        if let Some(rest) = trimmed.strip_prefix("filename*=") {
            let clean = rest.trim().trim_matches('"');
            if let Some((_, val)) = clean.split_once("''") {
                if let Ok(decoded) = urlencoding::decode(val) {
                    return Some(decoded.to_string());
                }
            }
        }
    }
    for part in header.split(';') {
        let trimmed = part.trim();
        if let Some(rest) = trimmed.strip_prefix("filename=") {
            let clean = rest.trim().trim_matches('"');
            if !clean.is_empty() {
                return Some(clean.to_string());
            }
        }
    }
    None
}

pub fn sanitize_filename(name: &str) -> String {
    let base = name.rsplit(['/', '\\']).next().unwrap_or(name).trim();
    sanitize_path_component(base).unwrap_or_else(|| "download.bin".to_string())
}

fn is_windows_reserved_stem(stem: &str) -> bool {
    matches!(
        stem.to_ascii_uppercase().as_str(),
        "CON"
            | "PRN"
            | "AUX"
            | "NUL"
            | "COM1"
            | "COM2"
            | "COM3"
            | "COM4"
            | "COM5"
            | "COM6"
            | "COM7"
            | "COM8"
            | "COM9"
            | "LPT1"
            | "LPT2"
            | "LPT3"
            | "LPT4"
            | "LPT5"
            | "LPT6"
            | "LPT7"
            | "LPT8"
            | "LPT9"
    )
}

fn sanitize_path_component(raw: &str) -> Option<String> {
    let trimmed_raw = raw.trim();
    if trimmed_raw.is_empty() || trimmed_raw == "." || trimmed_raw == ".." {
        return None;
    }
    // Strip Windows drive prefixes like "C:" or "D:" if passed in an untrusted relative path
    let bytes = trimmed_raw.as_bytes();
    if bytes.len() == 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        return None;
    }
    let sanitized: String = trimmed_raw
        .chars()
        .map(|c| match c {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => '_',
            c if c.is_control() => '_',
            c => c,
        })
        .collect();
    let trimmed = sanitized.trim_end_matches(['.', ' ']).trim();
    if trimmed.is_empty() || trimmed == "." || trimmed == ".." {
        return None;
    }
    let stem = trimmed.split('.').next().unwrap_or(trimmed);
    if is_windows_reserved_stem(stem) {
        Some(format!("_{trimmed}"))
    } else {
        Some(trimmed.to_string())
    }
}

fn normalize_folder_match_key(raw: &str) -> String {
    raw.chars()
        .map(|c| match c {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => ' ',
            c if c.is_control() => ' ',
            c => c.to_ascii_lowercase(),
        })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .trim_end_matches('.')
        .trim()
        .to_string()
}

/// Resolves a torrent/cloud member's relative path (e.g. `"GamePack/MD5/QuickSFV.EXE"`) under
/// `save_dir`, preserving internal subdirectories (`MD5/`), deduplicating a leading root folder
/// when it matches `save_dir`'s leaf or `root_folder_hint`, and sanitizing against path traversal
/// (`..`, absolute paths, Windows drive letters, and reserved device names).
///
/// Returns `(dest_dir, sanitized_filename)`.
pub fn resolve_member_destination(
    save_dir: &Path,
    relative_path: &str,
    root_folder_hint: Option<&str>,
) -> (PathBuf, String) {
    let mut parts: Vec<String> = relative_path
        .split(['/', '\\'])
        .filter_map(sanitize_path_component)
        .collect();

    if parts.is_empty() {
        return (save_dir.to_path_buf(), "download.bin".to_string());
    }

    // Deduplicate top-level torrent root folder if it matches `save_dir`'s leaf folder or the
    // torrent's own title so we never produce `...\PackName\PackName\MD5\QuickSFV.EXE`.
    if parts.len() >= 2 {
        let first_key = normalize_folder_match_key(&parts[0]);
        let save_leaf_key = save_dir
            .file_name()
            .and_then(|n| n.to_str())
            .map(normalize_folder_match_key)
            .unwrap_or_default();
        let hint_key = root_folder_hint
            .map(normalize_folder_match_key)
            .unwrap_or_default();

        if !first_key.is_empty() && (first_key == save_leaf_key || first_key == hint_key) {
            parts.remove(0);
        }
    }

    let file_name = parts.pop().unwrap_or_else(|| "download.bin".to_string());
    let mut dest_dir = save_dir.to_path_buf();
    for dir_seg in parts {
        dest_dir.push(dir_seg);
    }
    (dest_dir, file_name)
}

fn unique_file_path(dir: &Path, filename: &str) -> PathBuf {
    let is_free = |p: &Path| {
        let s = p.to_string_lossy();
        !p.exists()
            && !part_file_path(&s).exists()
            && !meta_file_path(&s).exists()
            && !zip_stage_dir(&s).exists()
    };

    let candidate = dir.join(filename);
    if is_free(&candidate) {
        return candidate;
    }

    let path = Path::new(filename);
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("download");
    let ext = path.extension().and_then(|e| e.to_str());

    for n in 1..10_000 {
        let name = match ext {
            Some(e) => format!("{stem} ({n}).{e}"),
            None => format!("{stem} ({n})"),
        };
        let next = dir.join(name);
        if is_free(&next) {
            return next;
        }
    }
    dir.join(format!("{}-{filename}", &Uuid::new_v4().to_string()[..6]))
}

pub fn format_subtitle_report_summary(report: &crate::models::SubtitleFetchReport) -> String {
    let count = report.downloaded.len();
    if count == 0 {
        return "No subtitles found".to_string();
    }
    let mut langs: Vec<String> = Vec::new();
    let mut synced_count = 0usize;
    let mut hash_count = 0usize;
    for s in &report.downloaded {
        let up = s.language.to_uppercase();
        if !langs.contains(&up) {
            langs.push(up);
        }
        if s.synced {
            synced_count += 1;
        }
        if s.hash_matched {
            hash_count += 1;
        }
    }
    let mut text = format!(
        "{count} sub{} saved ({})",
        if count == 1 { "" } else { "s" },
        langs.join(", ")
    );
    if synced_count > 0 {
        text.push_str(&format!(" • Auto-synced ({synced_count})"));
    } else if hash_count > 0 {
        text.push_str(" • Hash-synced");
    }
    text
}

fn fmt_bytes_brief(bytes: u64) -> String {
    let gb = bytes as f64 / (1024.0 * 1024.0 * 1024.0);
    if gb >= 1.0 {
        return format!("{gb:.2} GB");
    }
    let mb = bytes as f64 / (1024.0 * 1024.0);
    if mb >= 1.0 {
        return format!("{mb:.1} MB");
    }
    let kb = bytes as f64 / 1024.0;
    if kb >= 1.0 {
        return format!("{kb:.0} KB");
    }
    format!("{bytes} B")
}

/// Returns `true` when an error looks like a transient internet/connectivity drop (and NOT a
/// permanent auth/404, overlap mismatch, or disk-full error).
pub fn is_transient_network_error(err: &DebridError) -> bool {
    match err {
        DebridError::Http(e) => {
            if let Some(status) = e.status() {
                matches!(status.as_u16(), 502 | 503 | 504 | 522 | 524)
            } else {
                e.is_connect() || e.is_timeout() || e.is_request() || e.is_body()
            }
        }
        DebridError::Other(msg) => {
            let m = msg.to_ascii_lowercase();
            if m.contains("overlap check failed")
                || m.contains("not enough free disk space")
                || m.contains("exceeds the 4 gb")
                || m.contains("http 401")
                || m.contains("http 403")
                || m.contains("http 404")
                || m.contains("http 410")
                || m.contains("http 200 instead of 206")
                || m.contains("remote file size changed")
            {
                return false;
            }
            m.contains("timed out waiting")
                || m.contains("stream ended prematurely")
                || m.contains("dns error")
                || m.contains("connection reset")
                || m.contains("connection refused")
                || m.contains("network is unreachable")
                || m.contains("broken pipe")
        }
        _ => false,
    }
}

async fn probe_tcp_reachable(raw_url: &str) -> bool {
    let mut targets: Vec<String> = Vec::new();
    if let Ok(parsed) = url::Url::parse(raw_url) {
        if let Some(host) = parsed.host_str() {
            let port = parsed.port_or_known_default().unwrap_or(443);
            targets.push(format!("{host}:{port}"));
        }
    }
    for addr in targets {
        if let Ok(Ok(_)) =
            tokio::time::timeout(Duration::from_secs(4), tokio::net::TcpStream::connect(&addr))
                .await
        {
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{CloudFile, CloudItemStatus};
    use std::sync::atomic::AtomicUsize;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    async fn spawn_range_server(
        files: Arc<HashMap<String, Vec<u8>>>,
        non_range_paths: Arc<HashSet<String>>,
        byte_zero_hits: Arc<AtomicUsize>,
    ) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            loop {
                let Ok((mut socket, _)) = listener.accept().await else {
                    break;
                };
                let files = files.clone();
                let non_range = non_range_paths.clone();
                let hits = byte_zero_hits.clone();
                tokio::spawn(async move {
                    let mut buf = vec![0u8; 4096];
                    let Ok(n) = socket.read(&mut buf).await else {
                        return;
                    };
                    if n == 0 {
                        return;
                    }
                    let req = String::from_utf8_lossy(&buf[..n]);
                    let mut lines = req.lines();
                    let first = lines.next().unwrap_or_default();
                    let mut parts = first.split_whitespace();
                    let method = parts.next().unwrap_or("GET");
                    let path = parts.next().unwrap_or("/");
                    let mut range_hdr: Option<String> = None;
                    for line in lines {
                        if let Some((k, v)) = line.split_once(':') {
                            if k.eq_ignore_ascii_case("range") {
                                range_hdr = Some(v.trim().to_string());
                            }
                        }
                    }

                    let Some(payload) = files.get(path) else {
                        let _ = socket
                            .write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                            .await;
                        return;
                    };
                    let total = payload.len();

                    if !non_range.contains(path) {
                        if let Some(ref rh) = range_hdr {
                            if let Some(spec) = rh.strip_prefix("bytes=") {
                                let (s_str, e_str) = spec.split_once('-').unwrap_or(("0", ""));
                                let start: usize = s_str.parse().unwrap_or(0);
                                let end: usize = if e_str.is_empty() {
                                    total.saturating_sub(1)
                                } else {
                                    e_str.parse().unwrap_or(total.saturating_sub(1)).min(total.saturating_sub(1))
                                };
                                if start == 0 && end > 0 {
                                    hits.fetch_add(1, Ordering::SeqCst);
                                }
                                if start <= end && start < total {
                                    let slice = &payload[start..=end];
                                    let header = format!(
                                        "HTTP/1.1 206 Partial Content\r\nAccept-Ranges: bytes\r\nContent-Range: bytes {start}-{end}/{total}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                                        slice.len()
                                    );
                                    let _ = socket.write_all(header.as_bytes()).await;
                                    if method != "HEAD" {
                                        for chunk in slice.chunks(16 * 1024) {
                                            if socket.write_all(chunk).await.is_err() {
                                                break;
                                            }
                                        }
                                    }
                                    return;
                                }
                            }
                        }
                    }

                    if method != "HEAD" {
                        hits.fetch_add(1, Ordering::SeqCst);
                    }
                    let header = format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {total}\r\nConnection: close\r\n\r\n"
                    );
                    let _ = socket.write_all(header.as_bytes()).await;
                    if method != "HEAD" {
                        for chunk in payload.chunks(16 * 1024) {
                            if socket.write_all(chunk).await.is_err() {
                                break;
                            }
                        }
                    }
                });
            }
        });
        format!("http://127.0.0.1:{}", addr.port())
    }

    #[tokio::test]
    async fn test_gcra_speed_limit_multi_connection() {
        let dir = tempfile::tempdir().unwrap();
        let storage = Arc::new(Storage::open(&dir.path().join("test.db")).unwrap());
        let mut settings = AppSettings::default();
        settings.download_dir = dir.path().join("dl").to_string_lossy().to_string();
        settings.connections_per_download = 8;
        settings.max_concurrent_downloads = 1;
        // 512 KB/s across 8 connections on a 1.5 MiB file -> must take ~2.5-3.2s (NEVER < 1.5s!)
        settings.speed_limit_kbps = 512;

        let payload: Vec<u8> = (0..(1536 * 1024)).map(|i| (i % 251) as u8).collect();
        let mut map = HashMap::new();
        map.insert("/video.mkv".to_string(), payload.clone());
        let base = spawn_range_server(
            Arc::new(map),
            Arc::new(HashSet::new()),
            Arc::new(AtomicUsize::new(0)),
        )
        .await;

        let mgr = DownloadManager::new(storage, settings, Client::new(), None).unwrap();
        let started = Instant::now();
        let task = mgr
            .enqueue(
                format!("{base}/video.mkv"),
                Some("video.mkv".into()),
                None,
                None,
                Some(8),
                None,
            )
            .await
            .unwrap();

        loop {
            let snap = mgr.snapshot().await;
            let cur = snap.tasks.iter().find(|t| t.id == task.id).unwrap();
            if cur.status == DownloadStatus::Completed {
                break;
            }
            assert_ne!(cur.status, DownloadStatus::Failed, "err: {:?}", cur.error);
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        let elapsed = started.elapsed();
        // 1536 KiB / 512 KiB/s = 3.0s theoretical; allow reasonable overhead margin (>= 2.2s)
        assert!(
            elapsed >= Duration::from_millis(2200),
            "8-connection speed limit was bypassed! Completed 1.5 MiB at 512 KB/s in {:?}",
            elapsed
        );
        let saved = std::fs::read(&task.file_path).unwrap();
        assert_eq!(saved, payload);
    }

    #[tokio::test]
    async fn test_compressed_cloud_zip_pause_and_resume() {
        let dir = tempfile::tempdir().unwrap();
        let storage = Arc::new(Storage::open(&dir.path().join("test.db")).unwrap());
        let mut settings = AppSettings::default();
        settings.download_dir = dir.path().join("dl").to_string_lossy().to_string();
        settings.connections_per_download = 4;
        settings.max_concurrent_downloads = 1;
        // Limit to 400 KB/s so we reliably pause mid-transfer
        settings.speed_limit_kbps = 400;

        let f1: Vec<u8> = (0..(900 * 1024)).map(|i| ((i * 7) % 253) as u8).collect();
        let f2: Vec<u8> = (0..(900 * 1024)).map(|i| ((i * 13) % 241) as u8).collect();

        let mut map = HashMap::new();
        map.insert("/zip_stream.zip".to_string(), vec![0u8; 64]); // non-range dynamic zip endpoint
        map.insert("/file1.bin".to_string(), f1.clone());
        map.insert("/file2.bin".to_string(), f2.clone());

        let mut non_range = HashSet::new();
        non_range.insert("/zip_stream.zip".to_string());

        let byte_zero_hits = Arc::new(AtomicUsize::new(0));
        let base = spawn_range_server(Arc::new(map), Arc::new(non_range), byte_zero_hits.clone()).await;

        let base_for_refresh = base.clone();
        let refresher: LinkRefresher = Arc::new(move |src: CloudDownloadSource| {
            let b = base_for_refresh.clone();
            Box::pin(async move {
                match src.file_id.as_deref() {
                    Some("1") => Ok(format!("{b}/file1.bin")),
                    Some("2") => Ok(format!("{b}/file2.bin")),
                    _ => Ok(format!("{b}/zip_stream.zip")),
                }
            })
        });

        let mgr = DownloadManager::new(storage, settings, Client::new(), Some(refresher)).unwrap();
        let f1_len = f1.len() as u64;
        let f2_len = f2.len() as u64;
        let fetcher: CloudItemFetcher = Arc::new(move |acc_id, item_id, kind| {
            Box::pin(async move {
                Ok(CloudItem {
                    id: item_id,
                    provider: DebridProviderKind::TorBox,
                    account_id: acc_id,
                    kind,
                    name: "Pack".into(),
                    hash: None,
                    size: f1_len + f2_len,
                    progress: 100.0,
                    status: CloudItemStatus::Cached,
                    raw_status: "cached".into(),
                    download_speed: 0,
                    upload_speed: 0,
                    seeds: 0,
                    peers: 0,
                    cached: true,
                    download_ready: true,
                    created_at: None,
                    files: vec![
                        CloudFile {
                            id: "1".into(),
                            name: "Pack/file1.bin".into(),
                            short_name: "file1.bin".into(),
                            size: f1_len,
                            direct_link: None,
                            md5: None,
                        },
                        CloudFile {
                            id: "2".into(),
                            name: "Pack/file2.bin".into(),
                            short_name: "file2.bin".into(),
                            size: f2_len,
                            direct_link: None,
                            md5: None,
                        },
                    ],
                })
            })
        });
        mgr.set_cloud_item_fetcher(fetcher);

        let task = mgr
            .enqueue(
                format!("{base}/zip_stream.zip"),
                Some("Pack.zip".into()),
                None,
                Some(DebridProviderKind::TorBox),
                Some(4),
                Some(CloudDownloadSource {
                    account_id: "acc1".into(),
                    item_id: "t1".into(),
                    file_id: None,
                    kind: CloudItemKind::Torrent,
                    zip: true,
                    selected_file_ids: None,
                    expected_md5: None,
                }),
            )
            .await
            .unwrap();

        // Wait until >= 300 KB downloaded, then pause
        loop {
            let snap = mgr.snapshot().await;
            let cur = snap.tasks.iter().find(|t| t.id == task.id).unwrap();
            if cur.downloaded_bytes >= 300 * 1024 {
                assert!(cur.supports_range, "Cloud ZIP assembly must report supports_range=true");
                break;
            }
            assert_ne!(cur.status, DownloadStatus::Failed, "err: {:?}", cur.error);
            tokio::time::sleep(Duration::from_millis(40)).await;
        }

        mgr.pause(&task.id).await.unwrap();
        let paused_bytes = mgr
            .snapshot()
            .await
            .tasks
            .into_iter()
            .find(|t| t.id == task.id)
            .unwrap()
            .downloaded_bytes;
        assert!(paused_bytes > 0);
        let hits_at_pause = byte_zero_hits.load(Ordering::SeqCst);

        // Uncap speed and resume — must continue from saved bytes without restarting at 0%!
        let mut fast = mgr.inner.settings.read().await.clone();
        fast.speed_limit_kbps = 0;
        mgr.update_settings(fast).await;
        mgr.resume(&task.id).await.unwrap();

        loop {
            let snap = mgr.snapshot().await;
            let cur = snap.tasks.iter().find(|t| t.id == task.id).unwrap();
            if cur.status == DownloadStatus::Completed {
                break;
            }
            assert_ne!(cur.status, DownloadStatus::Failed, "err: {:?}", cur.error);
            tokio::time::sleep(Duration::from_millis(40)).await;
        }

        // Only file2.bin (not already-started file1.bin) may request byte 0 after resume!
        let hits_after = byte_zero_hits.load(Ordering::SeqCst);
        assert!(
            hits_after <= hits_at_pause + 1,
            "ZIP download restarted from byte 0 on resume! hits_at_pause={hits_at_pause}, hits_after={hits_after}"
        );

        // Verify valid ZIP containing exact original bytes & no leftover stage directory
        assert!(!zip_stage_dir(&task.file_path).exists());
        let zf = File::open(&task.file_path).unwrap();
        let mut archive = zip::ZipArchive::new(zf).unwrap();
        assert_eq!(archive.len(), 2);
        let mut got1 = Vec::new();
        archive.by_name("Pack/file1.bin").unwrap().read_to_end(&mut got1).unwrap();
        let mut got2 = Vec::new();
        archive.by_name("Pack/file2.bin").unwrap().read_to_end(&mut got2).unwrap();
        assert_eq!(got1, f1);
        assert_eq!(got2, f2);
    }

    #[tokio::test]
    async fn test_orphan_part_resumes_without_truncating() {
        let dir = tempfile::tempdir().unwrap();
        let storage = Arc::new(Storage::open(&dir.path().join("test.db")).unwrap());
        let mut settings = AppSettings::default();
        settings.download_dir = dir.path().join("dl").to_string_lossy().to_string();
        settings.connections_per_download = 2;
        settings.max_concurrent_downloads = 1;

        let payload: Vec<u8> = (0..(1200 * 1024)).map(|i| ((i * 3) % 251) as u8).collect();
        let mut map = HashMap::new();
        map.insert("/archive.zip".to_string(), payload.clone());
        let hits = Arc::new(AtomicUsize::new(0));
        let base = spawn_range_server(Arc::new(map), Arc::new(HashSet::new()), hits.clone()).await;

        let mgr = DownloadManager::new(storage, settings, Client::new(), None).unwrap();
        let dl_dir = dir.path().join("dl");
        std::fs::create_dir_all(&dl_dir).unwrap();
        let final_path = dl_dir.join("archive.zip");
        let part_path = part_file_path(&final_path.to_string_lossy());
        let prefix_len = 400 * 1024;
        std::fs::write(&part_path, &payload[..prefix_len]).unwrap();

        let task = DownloadTask {
            id: Uuid::new_v4().to_string(),
            name: "archive.zip".into(),
            url: format!("{base}/archive.zip"),
            save_dir: dl_dir.to_string_lossy().to_string(),
            file_path: final_path.to_string_lossy().to_string(),
            total_bytes: 0,
            downloaded_bytes: prefix_len as u64,
            speed_bytes_per_sec: 0,
            eta_seconds: None,
            status: DownloadStatus::Paused,
            priority: DownloadPriority::Normal,
            queue_order: 1,
            error: None,
            connections: 2,
            supports_range: true,
            segments: Vec::new(),
            source_provider: None,
            cloud_source: None,
            subtitle_summary: None,
            waiting_for_network: false,
            auto_subtitles_override: None,
            extract_summary: None,
            remote_host: None,
            is_sparse: false,
            expected_md5: None,
            integrity_status: None,
            integrity_digest: None,
            integrity_error: None,
            request_headers: None,
            created_at: Utc::now().to_rfc3339(),
            completed_at: None,
        };
        mgr.inner.storage.upsert_download(&task).unwrap();
        mgr.inner.tasks.write().await.insert(task.id.clone(), task.clone());

        mgr.resume(&task.id).await.unwrap();
        loop {
            let snap = mgr.snapshot().await;
            let cur = snap.tasks.iter().find(|t| t.id == task.id).unwrap();
            if cur.status == DownloadStatus::Completed {
                break;
            }
            assert_ne!(cur.status, DownloadStatus::Failed, "err: {:?}", cur.error);
            tokio::time::sleep(Duration::from_millis(30)).await;
        }
        // Byte 0 was NEVER re-requested (only 0-0 probe, which doesn't increment hits)!
        assert_eq!(hits.load(Ordering::SeqCst), 0);
        assert_eq!(std::fs::read(&final_path).unwrap(), payload);
    }

    #[tokio::test]
    async fn test_one_by_one_and_steam_reorder_preempts_cleanly() {
        let dir = tempfile::tempdir().unwrap();
        let storage = Arc::new(Storage::open(&dir.path().join("test.db")).unwrap());
        let mut settings = AppSettings::default();
        settings.download_dir = dir.path().join("dl").to_string_lossy().to_string();
        settings.connections_per_download = 2;
        settings.max_concurrent_downloads = 2;
        settings.speed_limit_kbps = 350;

        let p1: Vec<u8> = (0..(900 * 1024)).map(|i| ((i * 5) % 251) as u8).collect();
        let p2: Vec<u8> = (0..(900 * 1024)).map(|i| ((i * 11) % 239) as u8).collect();
        let mut map = HashMap::new();
        map.insert("/first.bin".to_string(), p1.clone());
        map.insert("/second.bin".to_string(), p2.clone());
        let base = spawn_range_server(
            Arc::new(map),
            Arc::new(HashSet::new()),
            Arc::new(AtomicUsize::new(0)),
        )
        .await;

        let mgr = DownloadManager::new(storage, settings.clone(), Client::new(), None).unwrap();
        let t1 = mgr
            .enqueue(format!("{base}/first.bin"), Some("first.bin".into()), None, None, Some(2), None)
            .await
            .unwrap();
        let t2 = mgr
            .enqueue(format!("{base}/second.bin"), Some("second.bin".into()), None, None, Some(2), None)
            .await
            .unwrap();

        // Wait until BOTH are actively downloading concurrently
        loop {
            let snap = mgr.snapshot().await;
            let s1 = snap.tasks.iter().find(|t| t.id == t1.id).unwrap();
            let s2 = snap.tasks.iter().find(|t| t.id == t2.id).unwrap();
            if s1.downloaded_bytes >= 64 * 1024 && s2.downloaded_bytes >= 64 * 1024 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(30)).await;
        }

        // Enable One-by-one mode (max_concurrent_downloads = 1): t2 must yield cleanly to Queued!
        let mut one_by_one = settings.clone();
        one_by_one.max_concurrent_downloads = 1;
        mgr.update_settings(one_by_one.clone()).await;

        let snap_after_1x = mgr.snapshot().await;
        let s1 = snap_after_1x.tasks.iter().find(|t| t.id == t1.id).unwrap();
        let s2 = snap_after_1x.tasks.iter().find(|t| t.id == t2.id).unwrap();
        assert_eq!(s1.status, DownloadStatus::Downloading);
        assert_eq!(s2.status, DownloadStatus::Queued);
        assert!(s2.downloaded_bytes > 0, "Yielded task must keep its saved progress");

        // Steam drag-to-reorder: move t2 ABOVE t1! t1 yields cleanly to Queued, t2 takes the active slot!
        mgr.reorder(vec![t2.id.clone(), t1.id.clone()], vec![])
            .await
            .unwrap();

        let snap_after_swap = mgr.snapshot().await;
        let s1_swap = snap_after_swap.tasks.iter().find(|t| t.id == t1.id).unwrap();
        let s2_swap = snap_after_swap.tasks.iter().find(|t| t.id == t2.id).unwrap();
        assert_eq!(s1_swap.status, DownloadStatus::Queued);
        assert!(matches!(
            s2_swap.status,
            DownloadStatus::Starting | DownloadStatus::Downloading
        ));
        assert!(s1_swap.downloaded_bytes > 0);

        // Uncap speed so both finish quickly in exact order (t2 finishes first, then t1 resumes & finishes!)
        let mut fast = one_by_one;
        fast.speed_limit_kbps = 0;
        mgr.update_settings(fast).await;

        loop {
            let snap = mgr.snapshot().await;
            let done_all = snap.tasks.iter().all(|t| t.status == DownloadStatus::Completed);
            if done_all {
                break;
            }
            for t in &snap.tasks {
                assert_ne!(t.status, DownloadStatus::Failed, "err: {:?}", t.error);
            }
            tokio::time::sleep(Duration::from_millis(30)).await;
        }

        assert_eq!(std::fs::read(&t1.file_path).unwrap(), p1);
        assert_eq!(std::fs::read(&t2.file_path).unwrap(), p2);
    }

    #[tokio::test]
    async fn test_cloud_zip_selected_files_subset_all_providers() {
        let dir = tempfile::tempdir().unwrap();
        let storage = Arc::new(Storage::open(&dir.path().join("test.db")).unwrap());
        let mut settings = AppSettings::default();
        settings.download_dir = dir.path().join("dl").to_string_lossy().to_string();
        settings.connections_per_download = 2;
        settings.max_concurrent_downloads = 1;

        let f1: Vec<u8> = b"episode-01-payload-data-0123456789".repeat(2048);
        let f2: Vec<u8> = b"unselected-junk-file".repeat(512);
        let f3: Vec<u8> = b"episode-03-payload-data-abcdefghij".repeat(2048);

        let mut map = HashMap::new();
        map.insert("/ep1.mkv".to_string(), f1.clone());
        map.insert("/junk.txt".to_string(), f2.clone());
        map.insert("/ep3.mkv".to_string(), f3.clone());
        let base = spawn_range_server(
            Arc::new(map),
            Arc::new(HashSet::new()),
            Arc::new(AtomicUsize::new(0)),
        )
        .await;

        let b_ref = base.clone();
        let refresher: LinkRefresher = Arc::new(move |src: CloudDownloadSource| {
            let b = b_ref.clone();
            Box::pin(async move {
                match src.file_id.as_deref() {
                    Some("f1") => Ok(format!("{b}/ep1.mkv")),
                    Some("f2") => Ok(format!("{b}/junk.txt")),
                    Some("f3") => Ok(format!("{b}/ep3.mkv")),
                    _ => Err(DebridError::NotFound("no file".into())),
                }
            })
        });

        let mgr = DownloadManager::new(storage, settings, Client::new(), Some(refresher)).unwrap();
        let (l1, l2, l3) = (f1.len() as u64, f2.len() as u64, f3.len() as u64);
        let fetcher: CloudItemFetcher = Arc::new(move |acc_id, item_id, kind| {
            Box::pin(async move {
                Ok(CloudItem {
                    id: item_id,
                    provider: DebridProviderKind::RealDebrid,
                    account_id: acc_id,
                    kind,
                    name: "SeasonPack".into(),
                    hash: None,
                    size: l1 + l2 + l3,
                    progress: 100.0,
                    status: CloudItemStatus::Ready,
                    raw_status: "downloaded".into(),
                    download_speed: 0,
                    upload_speed: 0,
                    seeds: 0,
                    peers: 0,
                    cached: true,
                    download_ready: true,
                    created_at: None,
                    files: vec![
                        CloudFile {
                            id: "f1".into(),
                            name: "SeasonPack/ep1.mkv".into(),
                            short_name: "ep1.mkv".into(),
                            size: l1,
                            direct_link: None,
                            md5: None,
                        },
                        CloudFile {
                            id: "f2".into(),
                            name: "SeasonPack/junk.txt".into(),
                            short_name: "junk.txt".into(),
                            size: l2,
                            direct_link: None,
                            md5: None,
                        },
                        CloudFile {
                            id: "f3".into(),
                            name: "SeasonPack/ep3.mkv".into(),
                            short_name: "ep3.mkv".into(),
                            size: l3,
                            direct_link: None,
                            md5: None,
                        },
                    ],
                })
            })
        });
        mgr.set_cloud_item_fetcher(fetcher);

        // Enqueue via `cloud-zip://` on Real-Debrid selecting ONLY f1 and f3!
        let task = mgr
            .enqueue(
                "cloud-zip://acc_rd/rd_item_9".into(),
                Some("SeasonPack.zip".into()),
                None,
                Some(DebridProviderKind::RealDebrid),
                Some(2),
                Some(CloudDownloadSource {
                    account_id: "acc_rd".into(),
                    item_id: "rd_item_9".into(),
                    file_id: None,
                    kind: CloudItemKind::Torrent,
                    zip: true,
                    selected_file_ids: Some(vec!["f1".into(), "f3".into()]),
                    expected_md5: None,
                }),
            )
            .await
            .unwrap();

        loop {
            let snap = mgr.snapshot().await;
            let cur = snap.tasks.iter().find(|t| t.id == task.id).unwrap();
            if cur.status == DownloadStatus::Completed {
                break;
            }
            assert_ne!(cur.status, DownloadStatus::Failed, "err: {:?}", cur.error);
            tokio::time::sleep(Duration::from_millis(30)).await;
        }

        let zf = File::open(&task.file_path).unwrap();
        let mut archive = zip::ZipArchive::new(zf).unwrap();
        assert_eq!(archive.len(), 2, "Only the 2 selected files should be packed");
        let mut names = Vec::new();
        for i in 0..archive.len() {
            let mut entry = archive.by_index(i).unwrap();
            names.push(entry.name().to_string());
            let mut buf = Vec::new();
            std::io::Read::read_to_end(&mut entry, &mut buf).unwrap();
            if entry.name().ends_with("ep1.mkv") {
                assert_eq!(buf, f1);
            } else if entry.name().ends_with("ep3.mkv") {
                assert_eq!(buf, f3);
            } else {
                panic!("Unexpected entry in ZIP: {}", entry.name());
            }
        }
        assert!(names.iter().any(|n| n.ends_with("ep1.mkv")));
        assert!(names.iter().any(|n| n.ends_with("ep3.mkv")));
    }

    #[tokio::test]
    async fn test_custom_browser_headers_cookie_referer_and_secret_redaction() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        let dir = tempfile::tempdir().unwrap();
        let storage = Arc::new(Storage::open(&dir.path().join("db.sqlite")).unwrap());
        let mut settings = AppSettings::default();
        settings.download_dir = dir.path().join("dl").to_string_lossy().to_string();
        settings.connections_per_download = 2;

        let payload: Vec<u8> = (0..(1_400_000usize))
            .map(|i| ((i * 29 + 11) % 251) as u8)
            .collect();
        let payload_arc = Arc::new(payload.clone());

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let expected_cookie = "session=top_secret_school_token";
        let expected_referer = "https://portal.school.edu/math";
        let expected_ua = "DebridRelayTestBrowser/1.0";

        let srv_payload = payload_arc.clone();
        tokio::spawn(async move {
            loop {
                let Ok((mut sock, _)) = listener.accept().await else {
                    break;
                };
                let body = srv_payload.clone();
                tokio::spawn(async move {
                    let mut buf = vec![0u8; 8192];
                    let n = sock.read(&mut buf).await.unwrap_or(0);
                    if n == 0 {
                        return;
                    }
                    let req_str = String::from_utf8_lossy(&buf[..n]).to_string();
                    let lower = req_str.to_ascii_lowercase();
                    let ok_cookie = lower.contains(&format!("cookie: {expected_cookie}"));
                    let ok_ref = lower.contains(&format!("referer: {expected_referer}"));
                    let ok_ua = lower.contains(&format!("user-agent: {}", expected_ua.to_ascii_lowercase()));
                    if !(ok_cookie && ok_ref && ok_ua) {
                        let _ = sock
                            .write_all(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                            .await;
                        return;
                    }
                    let total = body.len();
                    let mut start = 0usize;
                    let mut end = total - 1;
                    let mut partial = false;
                    for line in req_str.lines() {
                        if let Some(rest) = line.to_ascii_lowercase().strip_prefix("range: bytes=") {
                            let parts: Vec<&str> = rest.trim().split('-').collect();
                            if parts.len() == 2 {
                                start = parts[0].parse().unwrap_or(0);
                                end = parts[1].parse().unwrap_or(total - 1).min(total - 1);
                                partial = true;
                            }
                        }
                    }
                    let slice = &body[start..=end];
                    let hdr = if partial {
                        format!(
                            "HTTP/1.1 206 Partial Content\r\nAccept-Ranges: bytes\r\nContent-Range: bytes {start}-{end}/{total}\r\nContent-Length: {}\r\nContent-Disposition: attachment; filename=\"exam_bank.pdf\"\r\nConnection: close\r\n\r\n",
                            slice.len()
                        )
                    } else {
                        format!(
                            "HTTP/1.1 200 OK\r\nAccept-Ranges: bytes\r\nContent-Length: {}\r\nContent-Disposition: attachment; filename=\"exam_bank.pdf\"\r\nConnection: close\r\n\r\n",
                            slice.len()
                        )
                    };
                    let _ = sock.write_all(hdr.as_bytes()).await;
                    let _ = sock.write_all(slice).await;
                });
            }
        });

        let mut headers = HashMap::new();
        headers.insert("Cookie".into(), expected_cookie.into());
        headers.insert("Referer".into(), expected_referer.into());
        headers.insert("User-Agent".into(), expected_ua.into());

        let mgr = DownloadManager::new(storage.clone(), settings, Client::new(), None).unwrap();
        let task = mgr
            .enqueue_with_headers(
                format!("http://{addr}/getfile.php?id=42"),
                None,
                None,
                None,
                Some(2),
                None,
                Some(false),
                Some(headers),
            )
            .await
            .unwrap();

        // Security check: serialized DownloadTask MUST NEVER contain the raw Cookie secret!
        let serialized = serde_json::to_string(&task).unwrap();
        assert!(
            !serialized.contains(expected_cookie),
            "Cookie leaked into serialized DownloadTask JSON!"
        );

        // Wait for completion
        let final_path = loop {
            let snap = mgr.snapshot().await;
            let cur = snap.tasks.iter().find(|t| t.id == task.id).unwrap();
            if cur.status == DownloadStatus::Completed {
                assert_eq!(cur.name, "exam_bank.pdf", "Should upgrade generic getfile.php name via Content-Disposition");
                break cur.file_path.clone();
            }
            assert_ne!(cur.status, DownloadStatus::Failed, "err: {:?}", cur.error);
            tokio::time::sleep(Duration::from_millis(25)).await;
        };

        let disk_bytes = std::fs::read(&final_path).unwrap();
        assert_eq!(disk_bytes, payload);

        // Verify SQLite round-trip preserves request_headers for pause/resume across restarts
        let loaded = storage.list_downloads().unwrap();
        let row = loaded.iter().find(|t| t.id == task.id).unwrap();
        assert_eq!(
            row.request_headers
                .as_ref()
                .and_then(|m| m.get("cookie"))
                .map(|s| s.as_str()),
            Some(expected_cookie)
        );
    }

    #[tokio::test]
    async fn test_hls_m3u8_parallel_download_with_headers() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        let dir = tempfile::tempdir().unwrap();
        let storage = Arc::new(Storage::open(&dir.path().join("db.sqlite")).unwrap());
        let mut settings = AppSettings::default();
        settings.download_dir = dir.path().join("dl").to_string_lossy().to_string();
        settings.connections_per_download = 4;

        let seg_count = 6usize;
        let segs: Vec<Vec<u8>> = (0..seg_count)
            .map(|i| vec![(i as u8 + 1) * 17; 32 * 1024])
            .collect();
        let expected_concat: Vec<u8> = segs.iter().flatten().copied().collect();
        let segs_arc = Arc::new(segs);

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let expected_cookie = "hls_auth=ok999";

        let srv_segs = segs_arc.clone();
        tokio::spawn(async move {
            loop {
                let Ok((mut sock, _)) = listener.accept().await else {
                    break;
                };
                let segs = srv_segs.clone();
                tokio::spawn(async move {
                    let mut buf = vec![0u8; 4096];
                    let n = sock.read(&mut buf).await.unwrap_or(0);
                    if n == 0 {
                        return;
                    }
                    let req = String::from_utf8_lossy(&buf[..n]);
                    if !req.to_ascii_lowercase().contains(&format!("cookie: {expected_cookie}")) {
                        let _ = sock
                            .write_all(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                            .await;
                        return;
                    }
                    let path = req
                        .lines()
                        .next()
                        .and_then(|l| l.split_whitespace().nth(1))
                        .unwrap_or("/");
                    if path == "/master.m3u8" {
                        let body = "#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=800000,RESOLUTION=640x360\nlow.m3u8\n#EXT-X-STREAM-INF:BANDWIDTH=4500000,RESOLUTION=1920x1080\nhigh.m3u8\n";
                        let hdr = format!("HTTP/1.1 200 OK\r\nContent-Type: application/vnd.apple.mpegurl\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
                        let _ = sock.write_all(hdr.as_bytes()).await;
                        let _ = sock.write_all(body.as_bytes()).await;
                    } else if path == "/high.m3u8" {
                        let mut body = String::from("#EXTM3U\n#EXT-X-VERSION:3\n#EXT-X-TARGETDURATION:4\n");
                        for i in 0..segs.len() {
                            body.push_str(&format!("#EXTINF:4.0,\nseg{i}.ts\n"));
                        }
                        body.push_str("#EXT-X-ENDLIST\n");
                        let hdr = format!("HTTP/1.1 200 OK\r\nContent-Type: application/vnd.apple.mpegurl\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
                        let _ = sock.write_all(hdr.as_bytes()).await;
                        let _ = sock.write_all(body.as_bytes()).await;
                    } else if let Some(idx) = path
                        .strip_prefix("/seg")
                        .and_then(|s| s.strip_suffix(".ts"))
                        .and_then(|s| s.parse::<usize>().ok())
                    {
                        if let Some(data) = segs.get(idx) {
                            let hdr = format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", data.len());
                            let _ = sock.write_all(hdr.as_bytes()).await;
                            let _ = sock.write_all(data).await;
                        }
                    }
                });
            }
        });

        let mut headers = HashMap::new();
        headers.insert("Cookie".into(), expected_cookie.into());

        let mgr = DownloadManager::new(storage, settings, Client::new(), None).unwrap();
        let task = mgr
            .enqueue_with_headers(
                format!("http://{addr}/master.m3u8"),
                Some("Sample Anime Episode 01.m3u8".into()),
                None,
                None,
                Some(4),
                None,
                Some(false),
                Some(headers),
            )
            .await
            .unwrap();

        assert_eq!(task.name, "Sample Anime Episode 01.mp4");

        let final_path = loop {
            let snap = mgr.snapshot().await;
            let cur = snap.tasks.iter().find(|t| t.id == task.id).unwrap();
            if cur.status == DownloadStatus::Completed {
                break cur.file_path.clone();
            }
            assert_ne!(cur.status, DownloadStatus::Failed, "err: {:?}", cur.error);
            tokio::time::sleep(Duration::from_millis(25)).await;
        };

        // Raw dummy bytes won't remux in ffmpeg so fallback moves raw concatenated bytes cleanly
        let disk_bytes = std::fs::read(&final_path).unwrap();
        assert_eq!(disk_bytes, expected_concat);
        assert!(!hls::hls_stage_dir(&task.file_path).exists());
    }

    #[test]
    fn test_resolve_member_destination_preserves_subfolders_and_blocks_traversal() {
        let pack_root = Path::new("E:/Downloads/Games/OpenArchive-Release-Pack");

        // 1. Nested MD5 subfolder with matching top-level torrent folder deduplicated
        let (dir1, name1) = resolve_member_destination(
            pack_root,
            "OpenArchive-Release-Pack/MD5/QuickSFV.EXE",
            Some("OpenArchive-Release-Pack"),
        );
        assert_eq!(dir1, pack_root.join("MD5"));
        assert_eq!(name1, "QuickSFV.EXE");

        let (dir2, name2) = resolve_member_destination(
            pack_root,
            "OpenArchive-Release-Pack/MD5/pack-bins.md5",
            Some("OpenArchive-Release-Pack"),
        );
        assert_eq!(dir2, pack_root.join("MD5"));
        assert_eq!(name2, "pack-bins.md5");

        // 2. Root-level file stays directly in pack_root
        let (dir3, name3) = resolve_member_destination(
            pack_root,
            "OpenArchive-Release-Pack/Verify BIN files before installation.bat",
            Some("OpenArchive-Release-Pack"),
        );
        assert_eq!(dir3, pack_root);
        assert_eq!(name3, "Verify BIN files before installation.bat");

        // 3. Relative path WITHOUT top-level torrent wrapper (e.g. "MD5/QuickSFV.ini") still keeps MD5/
        let (dir4, name4) = resolve_member_destination(
            pack_root,
            "MD5/QuickSFV.ini",
            Some("OpenArchive-Release-Pack"),
        );
        assert_eq!(dir4, pack_root.join("MD5"));
        assert_eq!(name4, "QuickSFV.ini");

        // 4. Real-Debrid leading slash + multi-level nested subdirectories
        let (dir5, name5) = resolve_member_destination(
            pack_root,
            "/OpenArchive-Release-Pack/Data/Audio/en.pak",
            Some("OpenArchive-Release-Pack"),
        );
        assert_eq!(dir5, pack_root.join("Data").join("Audio"));
        assert_eq!(name5, "en.pak");

        // 5. Path traversal, Windows drive letters, and reserved device names are neutralized
        let (dir6, name6) = resolve_member_destination(
            pack_root,
            "../../Windows/C:/System32/../CON.txt",
            None,
        );
        assert!(dir6.starts_with(pack_root));
        assert!(!dir6.to_string_lossy().contains(".."));
        assert!(!dir6.to_string_lossy().contains("C:"));
        assert_eq!(name6, "_CON.txt");
    }

    #[tokio::test]
    async fn test_enqueue_full_creates_nested_subfolder_and_preserves_pack_save_dir() {
        let dir = tempfile::tempdir().unwrap();
        let storage = Arc::new(Storage::open(&dir.path().join("db.sqlite")).unwrap());
        let pack_dir = dir.path().join("OpenArchive-Release-Pack");
        let mut settings = AppSettings::default();
        settings.download_dir = dir.path().to_string_lossy().to_string();
        settings.auto_verify_integrity = true;

        let md5_body = b"d41d8cd98f00b204e9800998ecf8427e *../fg-01.bin\r\n".to_vec();
        let expected_md5 = format!(
            "{:x}",
            <md5::Md5 as sha2::Digest>::digest(&md5_body)
        );
        let mut files = HashMap::new();
        files.insert("/pack-bins.md5".to_string(), md5_body.clone());
        let hits = Arc::new(AtomicUsize::new(0));
        let base = spawn_range_server(Arc::new(files), Arc::new(HashSet::new()), hits).await;

        let mgr = DownloadManager::new(storage, settings, Client::new(), None).unwrap();
        let task = mgr
            .enqueue_full(
                format!("{base}/pack-bins.md5"),
                Some("pack-bins.md5".into()),
                Some(pack_dir.to_string_lossy().to_string()),
                Some(DebridProviderKind::TorBox),
                Some(2),
                Some(CloudDownloadSource {
                    account_id: "acc1".into(),
                    item_id: "183081901".into(),
                    file_id: Some("8".into()),
                    kind: CloudItemKind::Torrent,
                    zip: false,
                    selected_file_ids: None,
                    expected_md5: Some(expected_md5.clone()),
                }),
                Some(false),
                None,
                Some("OpenArchive-Release-Pack/MD5/pack-bins.md5".into()),
                Some("OpenArchive-Release-Pack".into()),
                Some(expected_md5.clone()),
            )
            .await
            .unwrap();

        // save_dir stays at pack_dir (for clean pack grouping) while file_path preserves MD5/ subfolder!
        assert_eq!(Path::new(&task.save_dir), pack_dir.as_path());
        assert_eq!(
            Path::new(&task.file_path),
            pack_dir.join("MD5").join("pack-bins.md5").as_path()
        );
        assert_eq!(task.expected_md5.as_deref(), Some(expected_md5.as_str()));

        // Wait for completion AND automatic MD5 verification!
        let mut verified = false;
        for _ in 0..100 {
            let snap = mgr.snapshot().await;
            let cur = snap.tasks.iter().find(|t| t.id == task.id).unwrap();
            if cur.status == DownloadStatus::Completed
                && cur.integrity_status.as_deref() == Some("verified")
            {
                assert_eq!(cur.integrity_digest.as_deref(), Some(expected_md5.as_str()));
                verified = true;
                break;
            }
            assert_ne!(cur.status, DownloadStatus::Failed, "err: {:?}", cur.error);
            tokio::time::sleep(Duration::from_millis(30)).await;
        }
        assert!(verified, "Expected auto MD5 verification to succeed on completed file");
        assert_eq!(
            std::fs::read(pack_dir.join("MD5").join("pack-bins.md5")).unwrap(),
            md5_body
        );
    }

    #[tokio::test]
    async fn test_integrity_verification_flags_md5_mismatch() {
        let dir = tempfile::tempdir().unwrap();
        let storage = Arc::new(Storage::open(&dir.path().join("db.sqlite")).unwrap());
        let mut settings = AppSettings::default();
        settings.download_dir = dir.path().join("dl").to_string_lossy().to_string();
        settings.auto_verify_integrity = true;

        let payload = b"corrupted-or-mismatched-payload-bytes".to_vec();
        let mut files = HashMap::new();
        files.insert("/bin.dat".to_string(), payload.clone());
        let hits = Arc::new(AtomicUsize::new(0));
        let base = spawn_range_server(Arc::new(files), Arc::new(HashSet::new()), hits).await;

        let mgr = DownloadManager::new(storage, settings, Client::new(), None).unwrap();
        let task = mgr
            .enqueue_full(
                format!("{base}/bin.dat"),
                Some("bin.dat".into()),
                None,
                Some(DebridProviderKind::TorBox),
                Some(1),
                None,
                Some(false),
                None,
                None,
                None,
                Some("00000000000000000000000000000000".into()),
            )
            .await
            .unwrap();

        let mut saw_mismatch = false;
        for _ in 0..100 {
            let snap = mgr.snapshot().await;
            let cur = snap.tasks.iter().find(|t| t.id == task.id).unwrap();
            if cur.status == DownloadStatus::Completed
                && cur.integrity_status.as_deref() == Some("mismatch")
            {
                assert!(
                    cur.integrity_error
                        .as_deref()
                        .unwrap_or("")
                        .contains("MD5 mismatch"),
                    "Expected mismatch error detail, got {:?}",
                    cur.integrity_error
                );
                saw_mismatch = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(30)).await;
        }
        assert!(saw_mismatch, "Expected auto-verification to flag MD5 mismatch");
    }

    #[tokio::test]
    async fn test_rapid_pause_resume_and_concurrent_resume_single_flight_sparse() {
        // 6 MiB payload (>= sparse::MIN_SIZE = 5 MiB -> exercises NTFS sparse path on Windows!)
        let payload: Vec<u8> = (0..(6 * 1024 * 1024usize))
            .map(|i| ((i.wrapping_mul(131) + 19) % 251) as u8)
            .collect();
        let expected_md5 = format!(
            "{:x}",
            <md5::Md5 as sha2::Digest>::digest(&payload)
        );
        let payload_arc = Arc::new(payload.clone());

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let srv_payload = payload_arc.clone();
        tokio::spawn(async move {
            loop {
                let Ok((mut socket, _)) = listener.accept().await else {
                    break;
                };
                let data = srv_payload.clone();
                tokio::spawn(async move {
                    let mut buf = vec![0u8; 4096];
                    let n = socket.read(&mut buf).await.unwrap_or(0);
                    if n == 0 {
                        return;
                    }
                    let req = String::from_utf8_lossy(&buf[..n]);
                    let mut range_bounds: Option<(usize, usize)> = None;
                    for line in req.lines() {
                        if let Some(val) = line.to_ascii_lowercase().strip_prefix("range: bytes=") {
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
                    if let Some((s, e)) = range_bounds {
                        let slice = &data[s..=e];
                        let header = format!(
                            "HTTP/1.1 206 Partial Content\r\nContent-Length: {}\r\nContent-Range: bytes {s}-{e}/{}\r\nAccept-Ranges: bytes\r\nConnection: close\r\n\r\n",
                            slice.len(),
                            data.len()
                        );
                        if socket.write_all(header.as_bytes()).await.is_err() {
                            return;
                        }
                        // Paced 16 KiB chunks (~8 MiB/s across 8 connections) so all 3 rapid
                        // pause/resume cycles reliably interrupt active multi-segment transfers!
                        let mut off = 0usize;
                        while off < slice.len() {
                            let end = (off + 16 * 1024).min(slice.len());
                            if socket.write_all(&slice[off..end]).await.is_err() {
                                return;
                            }
                            off = end;
                            if slice.len() > 1 {
                                tokio::time::sleep(Duration::from_millis(20)).await;
                            }
                        }
                    }
                });
            }
        });

        let dir = tempfile::tempdir().unwrap();
        let storage = Arc::new(Storage::open(&dir.path().join("race.db")).unwrap());
        let mut settings = AppSettings::default();
        settings.download_dir = dir.path().join("dl").to_string_lossy().to_string();
        settings.connections_per_download = 8;
        settings.max_concurrent_downloads = 2;
        settings.auto_fetch_subtitles = false;
        settings.auto_verify_integrity = true;

        let mgr = DownloadManager::new(storage, settings, Client::new(), None).unwrap();
        let task = mgr
            .enqueue_full(
                format!("http://{addr}/fg-01.bin"),
                Some("fg-01.bin".into()),
                None,
                Some(DebridProviderKind::TorBox),
                Some(8),
                None,
                Some(false),
                None,
                None,
                None,
                Some(expected_md5.clone()),
            )
            .await
            .unwrap();

        // Perform 3 rapid pause -> concurrent multi-resume cycles!
        let mut last_paused_bytes = 0u64;
        let mut paused_cycles = 0usize;
        for cycle in 0..3 {
            // Wait until ~400 KiB lands beyond previous pause
            for _ in 0..100 {
                let snap = mgr.snapshot().await;
                let cur = snap.tasks.iter().find(|t| t.id == task.id).unwrap();
                if cur.status == DownloadStatus::Completed {
                    break;
                }
                if cur.downloaded_bytes >= last_paused_bytes + 384 * 1024 {
                    break;
                }
                assert_ne!(cur.status, DownloadStatus::Failed, "cycle {cycle}: {:?}", cur.error);
                tokio::time::sleep(Duration::from_millis(20)).await;
            }

            let cur_status = mgr
                .snapshot()
                .await
                .tasks
                .into_iter()
                .find(|t| t.id == task.id)
                .unwrap()
                .status;
            if cur_status == DownloadStatus::Completed {
                break;
            }

            // Pause must strictly wait for full settlement & remove ActiveControl before returning!
            mgr.pause(&task.id).await.unwrap();
            assert!(
                !mgr.inner.controls.lock().await.contains_key(&task.id),
                "ActiveControl MUST be fully settled and removed before pause() returns (cycle {cycle})"
            );
            let paused_task = mgr
                .snapshot()
                .await
                .tasks
                .into_iter()
                .find(|t| t.id == task.id)
                .unwrap();
            if paused_task.status == DownloadStatus::Completed {
                break;
            }
            assert_eq!(paused_task.status, DownloadStatus::Paused);
            assert!(paused_task.downloaded_bytes >= last_paused_bytes);
            last_paused_bytes = paused_task.downloaded_bytes;
            paused_cycles += 1;

            // Verify sidecar matches exact paused bytes on disk immediately upon pause() return
            let meta = ResumeState::load(&meta_file_path(&paused_task.file_path))
                .expect("Sidecar must be durably written before pause() returns");
            assert_eq!(meta.downloaded(), paused_task.downloaded_bytes);

            // Fire 6 CONCURRENT resume() calls simultaneously to stress single-flight guards!
            let (r1, r2, r3, r4, r5, r6) = tokio::join!(
                mgr.resume(&task.id),
                mgr.resume(&task.id),
                mgr.resume(&task.id),
                mgr.resume(&task.id),
                mgr.resume(&task.id),
                mgr.resume(&task.id),
            );
            assert!(r1.is_ok() && r2.is_ok() && r3.is_ok() && r4.is_ok() && r5.is_ok() && r6.is_ok());

            // Calling resume AGAIN while actively downloading must be an instant no-op!
            let started_noop = Instant::now();
            mgr.resume(&task.id).await.unwrap();
            assert!(
                started_noop.elapsed() < Duration::from_secs(1),
                "resume() on already-running task must be an instant no-op, not block!"
            );
        }
        assert!(
            paused_cycles >= 2,
            "Expected at least 2 mid-transfer pause/resume cycles, ran {paused_cycles}"
        );

        // Wait for completion AND auto MD5 integrity verification!
        let mut final_path = None;
        for _ in 0..200 {
            let snap = mgr.snapshot().await;
            let cur = snap.tasks.iter().find(|t| t.id == task.id).unwrap();
            if cur.status == DownloadStatus::Completed
                && cur.integrity_status.as_deref() == Some("verified")
            {
                final_path = Some(cur.file_path.clone());
                break;
            }
            assert_ne!(cur.status, DownloadStatus::Failed, "err: {:?}", cur.error);
            tokio::time::sleep(Duration::from_millis(40)).await;
        }
        let final_path = final_path.expect("Expected sparse multi-segment download to complete & verify");
        let disk_bytes = std::fs::read(&final_path).unwrap();
        assert_eq!(disk_bytes.len(), payload.len());
        assert_eq!(disk_bytes, payload, "Sparse multi-segment file must have ZERO holes or shifted bytes");

        // Audit event timeline: NEVER two consecutive "Resumed at" events without an intervening "Paused cleanly"!
        let events = mgr.get_events(&task.id);
        let mut saw_resume_without_pause = false;
        let mut last_was_resume = false;
        for ev in &events {
            if ev.message.starts_with("Resumed at ") {
                if last_was_resume {
                    saw_resume_without_pause = true;
                }
                last_was_resume = true;
            } else if ev.message.starts_with("Paused cleanly") {
                last_was_resume = false;
            }
        }
        assert!(
            !saw_resume_without_pause,
            "Double-resume detected in timeline without intervening pause! events={events:?}"
        );
    }

    #[tokio::test]
    async fn test_verify_integrity_backfills_torbox_md5_and_compares() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("torbox_md5_backfill.db");
        let storage = Arc::new(Storage::open(&db_path).unwrap());
        let mut settings = AppSettings::default();
        settings.download_dir = dir.path().join("dl").to_string_lossy().to_string();
        std::fs::create_dir_all(&settings.download_dir).unwrap();

        let good_payload = b"archive-pack-part-01-bin-valid-bytes-1234567890".to_vec();
        let good_md5 = format!("{:x}", <md5::Md5 as sha2::Digest>::digest(&good_payload));
        let bad_payload = b"corrupted-local-bytes-on-disk".to_vec();

        let good_path = Path::new(&settings.download_dir).join("fg-01.bin");
        let bad_path = Path::new(&settings.download_dir).join("fg-02.bin");
        std::fs::write(&good_path, &good_payload).unwrap();
        std::fs::write(&bad_path, &bad_payload).unwrap();

        let mgr = DownloadManager::new(storage.clone(), settings, Client::new(), None).unwrap();
        let good_md5_srv = good_md5.clone();
        let fetch_calls = Arc::new(AtomicUsize::new(0));
        let fetch_calls_srv = fetch_calls.clone();
        let fetcher: CloudItemFetcher = Arc::new(move |acc_id, item_id, kind| {
            let md5_val = good_md5_srv.clone();
            let calls = fetch_calls_srv.clone();
            Box::pin(async move {
                calls.fetch_add(1, Ordering::SeqCst);
                Ok(CloudItem {
                    id: item_id,
                    provider: DebridProviderKind::TorBox,
                    account_id: acc_id,
                    kind,
                    name: "OpenArchive-Release-Pack".into(),
                    hash: None,
                    size: 1000,
                    progress: 100.0,
                    status: CloudItemStatus::Cached,
                    raw_status: "cached".into(),
                    download_speed: 0,
                    upload_speed: 0,
                    seeds: 0,
                    peers: 0,
                    cached: true,
                    download_ready: true,
                    created_at: None,
                    files: vec![
                        CloudFile {
                            id: "0".into(),
                            name: "OpenArchive-Release-Pack/fg-01.bin".into(),
                            short_name: "fg-01.bin".into(),
                            size: 47,
                            direct_link: None,
                            md5: Some(md5_val),
                        },
                        CloudFile {
                            id: "1".into(),
                            name: "OpenArchive-Release-Pack/fg-02.bin".into(),
                            short_name: "fg-02.bin".into(),
                            size: 29,
                            direct_link: None,
                            md5: Some("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".into()),
                        },
                    ],
                })
            })
        });
        mgr.set_cloud_item_fetcher(fetcher);

        let make_legacy_torbox_task = |id: &str, name: &str, path: &Path, fid: &str| DownloadTask {
            id: id.into(),
            name: name.into(),
            url: "https://cdn.torbox.app/legacy".into(),
            save_dir: path.parent().unwrap().to_string_lossy().to_string(),
            file_path: path.to_string_lossy().to_string(),
            total_bytes: std::fs::metadata(path).unwrap().len(),
            downloaded_bytes: std::fs::metadata(path).unwrap().len(),
            speed_bytes_per_sec: 0,
            eta_seconds: Some(0),
            status: DownloadStatus::Completed,
            priority: DownloadPriority::Normal,
            queue_order: 1,
            error: None,
            connections: 8,
            supports_range: true,
            segments: Vec::new(),
            source_provider: Some(DebridProviderKind::TorBox),
            cloud_source: Some(CloudDownloadSource {
                account_id: "tb_acc".into(),
                item_id: "183081901".into(),
                file_id: Some(fid.into()),
                kind: CloudItemKind::Torrent,
                zip: false,
                selected_file_ids: None,
                expected_md5: None, // Legacy download: NULL expected_md5!
            }),
            subtitle_summary: None,
            waiting_for_network: false,
            auto_subtitles_override: None,
            extract_summary: None,
            remote_host: Some("cdn.torbox.app".into()),
            is_sparse: false,
            expected_md5: None, // NULL in DB!
            integrity_status: None,
            integrity_digest: None,
            integrity_error: None,
            request_headers: None,
            created_at: Utc::now().to_rfc3339(),
            completed_at: Some(Utc::now().to_rfc3339()),
        };

        let t_good = make_legacy_torbox_task("tb-good", "fg-01.bin", &good_path, "0");
        let t_bad = make_legacy_torbox_task("tb-bad", "fg-02.bin", &bad_path, "1");
        storage.upsert_download(&t_good).unwrap();
        storage.upsert_download(&t_bad).unwrap();
        {
            let mut tasks = mgr.inner.tasks.write().await;
            tasks.insert(t_good.id.clone(), t_good);
            tasks.insert(t_bad.id.clone(), t_bad);
        }

        // 1. Matching file: must fetch MD5 from TorBox, persist expected_md5, and mark "verified" (NOT "computed")!
        let res_good = mgr.verify_download_integrity("tb-good").await.unwrap();
        assert_eq!(res_good.digest, good_md5);
        assert_eq!(res_good.expected_match, Some(true));

        let db_rows = storage.list_downloads().unwrap();
        let row_good = db_rows.iter().find(|r| r.id == "tb-good").unwrap();
        assert_eq!(row_good.expected_md5.as_deref(), Some(good_md5.as_str()));
        assert_eq!(
            row_good.cloud_source.as_ref().and_then(|c| c.expected_md5.as_deref()),
            Some(good_md5.as_str())
        );
        assert_eq!(row_good.integrity_status.as_deref(), Some("verified"));
        assert_eq!(row_good.integrity_digest.as_deref(), Some(good_md5.as_str()));

        // 2. Corrupted file: must fetch MD5 from TorBox, persist expected_md5, and mark "mismatch"!
        let res_bad = mgr.verify_download_integrity("tb-bad").await.unwrap();
        assert_eq!(res_bad.expected_match, Some(false));

        let db_rows2 = storage.list_downloads().unwrap();
        let row_bad = db_rows2.iter().find(|r| r.id == "tb-bad").unwrap();
        assert_eq!(
            row_bad.expected_md5.as_deref(),
            Some("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa")
        );
        assert_eq!(row_bad.integrity_status.as_deref(), Some("mismatch"));
        assert!(row_bad
            .integrity_error
            .as_deref()
            .unwrap_or("")
            .contains("MD5 mismatch"));
        assert_eq!(fetch_calls.load(Ordering::SeqCst), 2);
    }

    #[tokio::test]
    async fn test_verify_integrity_double_trigger_single_flight_and_unsticks_stale_verifying() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("single_flight_verify.db");
        let storage = Arc::new(Storage::open(&db_path).unwrap());
        let mut settings = AppSettings::default();
        settings.download_dir = dir.path().join("dl").to_string_lossy().to_string();
        std::fs::create_dir_all(&settings.download_dir).unwrap();

        let payload: Vec<u8> = (0..(2 * 1024 * 1024usize))
            .map(|i| ((i * 19 + 7) % 251) as u8)
            .collect();
        let expected_md5 = format!("{:x}", <md5::Md5 as sha2::Digest>::digest(&payload));
        let path = Path::new(&settings.download_dir).join("fg-01.bin");
        std::fs::write(&path, &payload).unwrap();

        // Simulate a legacy stuck row with `integrity_status = "verifying"` left in SQLite!
        let stuck_task = DownloadTask {
            id: "fg-01-stuck".into(),
            name: "fg-01.bin".into(),
            url: "https://cdn.torbox.app/fg-01.bin".into(),
            save_dir: settings.download_dir.clone(),
            file_path: path.to_string_lossy().to_string(),
            total_bytes: payload.len() as u64,
            downloaded_bytes: payload.len() as u64,
            speed_bytes_per_sec: 0,
            eta_seconds: Some(0),
            status: DownloadStatus::Completed,
            priority: DownloadPriority::Normal,
            queue_order: 1,
            error: None,
            connections: 8,
            supports_range: true,
            segments: Vec::new(),
            source_provider: Some(DebridProviderKind::TorBox),
            cloud_source: Some(CloudDownloadSource {
                account_id: "tb_acc".into(),
                item_id: "183081901".into(),
                file_id: Some("0".into()),
                kind: CloudItemKind::Torrent,
                zip: false,
                selected_file_ids: None,
                expected_md5: None,
            }),
            subtitle_summary: None,
            waiting_for_network: false,
            auto_subtitles_override: None,
            extract_summary: None,
            remote_host: Some("cdn.torbox.app".into()),
            is_sparse: false,
            expected_md5: None,
            integrity_status: Some("verifying".into()), // Stuck from previous crash/exit!
            integrity_digest: None,
            integrity_error: None,
            request_headers: None,
            created_at: Utc::now().to_rfc3339(),
            completed_at: Some(Utc::now().to_rfc3339()),
        };
        storage.upsert_download(&stuck_task).unwrap();

        // Initializing DownloadManager MUST immediately clear the stale 'verifying' state!
        let mgr = DownloadManager::new(storage.clone(), settings, Client::new(), None).unwrap();
        let initial = mgr
            .snapshot()
            .await
            .tasks
            .into_iter()
            .find(|t| t.id == "fg-01-stuck")
            .unwrap();
        assert_eq!(
            initial.integrity_status, None,
            "Startup normalization must clear stale 'verifying' status!"
        );

        // Attach a slow TorBox fetcher (150ms) and trigger 3 concurrent verify calls!
        let fetch_count = Arc::new(AtomicUsize::new(0));
        let fc = fetch_count.clone();
        let md5_srv = expected_md5.clone();
        let payload_len = payload.len() as u64;
        let fetcher: CloudItemFetcher = Arc::new(move |acc_id, item_id, kind| {
            let fc = fc.clone();
            let md5_val = md5_srv.clone();
            Box::pin(async move {
                fc.fetch_add(1, Ordering::SeqCst);
                tokio::time::sleep(Duration::from_millis(150)).await;
                Ok(CloudItem {
                    id: item_id,
                    provider: DebridProviderKind::TorBox,
                    account_id: acc_id,
                    kind,
                    name: "Pack".into(),
                    hash: None,
                    size: payload_len,
                    progress: 100.0,
                    status: CloudItemStatus::Cached,
                    raw_status: "cached".into(),
                    download_speed: 0,
                    upload_speed: 0,
                    seeds: 0,
                    peers: 0,
                    cached: true,
                    download_ready: true,
                    created_at: None,
                    files: vec![CloudFile {
                        id: "0".into(),
                        name: "Pack/fg-01.bin".into(),
                        short_name: "fg-01.bin".into(),
                        size: payload_len,
                        direct_link: None,
                        md5: Some(md5_val),
                    }],
                })
            })
        });
        mgr.set_cloud_item_fetcher(fetcher);

        let (r1, r2, r3) = tokio::join!(
            mgr.verify_download_integrity("fg-01-stuck"),
            mgr.verify_download_integrity("fg-01-stuck"),
            mgr.verify_download_integrity("fg-01-stuck"),
        );
        let c1 = r1.unwrap();
        let c2 = r2.unwrap();
        let c3 = r3.unwrap();
        assert_eq!(c1.digest, expected_md5);
        assert_eq!(c2.digest, expected_md5);
        assert_eq!(c3.digest, expected_md5);
        assert_eq!(c1.expected_match, Some(true));
        assert_eq!(c2.expected_match, Some(true));
        assert_eq!(c3.expected_match, Some(true));
        assert_eq!(
            fetch_count.load(Ordering::SeqCst),
            1,
            "Concurrent duplicate triggers must run single-flight (only 1 fetch & 1 hash)!"
        );
        assert!(
            mgr.inner.verifying_tasks.lock().await.is_empty(),
            "verifying_tasks map must be empty after completion"
        );
        let final_task = mgr
            .snapshot()
            .await
            .tasks
            .into_iter()
            .find(|t| t.id == "fg-01-stuck")
            .unwrap();
        assert_eq!(final_task.integrity_status.as_deref(), Some("verified"));
        assert_eq!(final_task.expected_md5.as_deref(), Some(expected_md5.as_str()));
    }

    #[tokio::test]
    async fn test_verify_integrity_torbox_null_md5_logs_and_falls_back_to_local_md5_sidecar() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("local_sidecar_verify.db");
        let storage = Arc::new(Storage::open(&db_path).unwrap());
        let pack_dir = dir.path().join("OpenArchive-Release-Pack");
        let md5_dir = pack_dir.join("MD5");
        std::fs::create_dir_all(&md5_dir).unwrap();

        let mut settings = AppSettings::default();
        settings.download_dir = pack_dir.to_string_lossy().to_string();

        let good_payload = b"fg-01-repack-good-payload-bytes".to_vec();
        let good_md5 = format!("{:x}", <md5::Md5 as sha2::Digest>::digest(&good_payload));
        let bad_payload = b"fg-02-corrupted-bytes".to_vec();
        let expected_bad_md5 = "11112222333344445555666677778888".to_string();

        let good_path = pack_dir.join("fg-01.bin");
        let bad_path = pack_dir.join("fg-02.bin");
        std::fs::write(&good_path, &good_payload).unwrap();
        std::fs::write(&bad_path, &bad_payload).unwrap();
        std::fs::write(
            md5_dir.join("pack-bins.md5"),
            format!(
                "; QuickSFV checksum manifest\r\n{good_md5} *../fg-01.bin\r\n{expected_bad_md5} *../fg-02.bin\r\n"
            ),
        )
        .unwrap();

        let mgr = DownloadManager::new(storage.clone(), settings, Client::new(), None).unwrap();
        let fetcher: CloudItemFetcher = Arc::new(move |acc_id, item_id, kind| {
            Box::pin(async move {
                Ok(CloudItem {
                    id: item_id,
                    provider: DebridProviderKind::TorBox,
                    account_id: acc_id,
                    kind,
                    name: "OpenArchive-Release-Pack".into(),
                    hash: None,
                    size: 1000,
                    progress: 100.0,
                    status: CloudItemStatus::Cached,
                    raw_status: "cached".into(),
                    download_speed: 0,
                    upload_speed: 0,
                    seeds: 0,
                    peers: 0,
                    cached: true,
                    download_ready: true,
                    created_at: None,
                    files: vec![
                        CloudFile {
                            id: "0".into(),
                            name: "OpenArchive-Release-Pack/fg-01.bin".into(),
                            short_name: "fg-01.bin".into(),
                            size: 31,
                            direct_link: None,
                            md5: None, // Real TorBox behavior on unzipped torrent files
                        },
                        CloudFile {
                            id: "1".into(),
                            name: "OpenArchive-Release-Pack/fg-02.bin".into(),
                            short_name: "fg-02.bin".into(),
                            size: 21,
                            direct_link: None,
                            md5: None,
                        },
                    ],
                })
            })
        });
        mgr.set_cloud_item_fetcher(fetcher);

        let make_task = |id: &str, name: &str, path: &Path, fid: &str| DownloadTask {
            id: id.into(),
            name: name.into(),
            url: "https://cdn.torbox.app/legacy".into(),
            save_dir: pack_dir.to_string_lossy().to_string(),
            file_path: path.to_string_lossy().to_string(),
            total_bytes: std::fs::metadata(path).unwrap().len(),
            downloaded_bytes: std::fs::metadata(path).unwrap().len(),
            speed_bytes_per_sec: 0,
            eta_seconds: Some(0),
            status: DownloadStatus::Completed,
            priority: DownloadPriority::Normal,
            queue_order: 1,
            error: None,
            connections: 8,
            supports_range: true,
            segments: Vec::new(),
            source_provider: Some(DebridProviderKind::TorBox),
            cloud_source: Some(CloudDownloadSource {
                account_id: "tb_acc".into(),
                item_id: "183081901".into(),
                file_id: Some(fid.into()),
                kind: CloudItemKind::Torrent,
                zip: false,
                selected_file_ids: None,
                expected_md5: None,
            }),
            subtitle_summary: None,
            waiting_for_network: false,
            auto_subtitles_override: None,
            extract_summary: None,
            remote_host: Some("cdn.torbox.app".into()),
            is_sparse: false,
            expected_md5: None,
            integrity_status: None,
            integrity_digest: None,
            integrity_error: None,
            request_headers: None,
            created_at: Utc::now().to_rfc3339(),
            completed_at: Some(Utc::now().to_rfc3339()),
        };

        let t1 = make_task("tb-null-good", "fg-01.bin", &good_path, "0");
        let t2 = make_task("tb-null-bad", "fg-02.bin", &bad_path, "1");
        storage.upsert_download(&t1).unwrap();
        storage.upsert_download(&t2).unwrap();
        {
            let mut tasks = mgr.inner.tasks.write().await;
            tasks.insert(t1.id.clone(), t1);
            tasks.insert(t2.id.clone(), t2);
        }

        let res1 = mgr.verify_download_integrity("tb-null-good").await.unwrap();
        assert_eq!(res1.algorithm, "md5");
        assert_eq!(res1.digest, good_md5);
        assert_eq!(res1.expected_match, Some(true));

        let events1 = mgr.get_events("tb-null-good");
        assert!(
            events1.iter().any(|e| e.level == "info" && e.message.contains("md5: null")),
            "Expected INFO log for TorBox md5: null, got: {events1:?}"
        );
        assert!(
            events1.iter().any(|e| e.message.contains("MD5/pack-bins.md5")),
            "Expected log mentioning local sidecar MD5/pack-bins.md5, got: {events1:?}"
        );

        let res2 = mgr.verify_download_integrity("tb-null-bad").await.unwrap();
        assert_eq!(res2.expected_match, Some(false));

        let rows = storage.list_downloads().unwrap();
        let row1 = rows.iter().find(|r| r.id == "tb-null-good").unwrap();
        assert_eq!(row1.expected_md5.as_deref(), Some(good_md5.as_str()));
        assert_eq!(row1.integrity_status.as_deref(), Some("verified"));

        let row2 = rows.iter().find(|r| r.id == "tb-null-bad").unwrap();
        assert_eq!(row2.expected_md5.as_deref(), Some(expected_bad_md5.as_str()));
        assert_eq!(row2.integrity_status.as_deref(), Some("mismatch"));
    }

    #[tokio::test]
    async fn test_verify_integrity_torbox_null_md5_fetches_cloud_md5_sidecar_and_caches() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("cloud_sidecar_verify.db");
        let storage = Arc::new(Storage::open(&db_path).unwrap());
        let pack_dir = dir.path().join("OpenArchive-Release-Pack");
        std::fs::create_dir_all(&pack_dir).unwrap();

        let mut settings = AppSettings::default();
        settings.download_dir = pack_dir.to_string_lossy().to_string();

        let good_payload = b"fg-01-valid-payload-from-cloud-sidecar".to_vec();
        let good_md5 = format!("{:x}", <md5::Md5 as sha2::Digest>::digest(&good_payload));
        let bad_payload = b"fg-02-corrupted-payload-from-cloud-sidecar".to_vec();
        let expected_bad_md5 = "deadbeefdeadbeefdeadbeefdeadbeef".to_string();

        // NOTE: No local .md5 file on disk! Must fetch MD5/pack-bins.md5 from cloud torrent on demand.
        let good_path = pack_dir.join("fg-01.bin");
        let bad_path = pack_dir.join("fg-02.bin");
        std::fs::write(&good_path, &good_payload).unwrap();
        std::fs::write(&bad_path, &bad_payload).unwrap();

        let manifest_body = format!(
            "; Generated by QuickSFV\r\n{good_md5} *../fg-01.bin\r\n{expected_bad_md5} *../fg-02.bin\r\n"
        );
        let manifest_len = manifest_body.len() as u64;

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let http_gets = Arc::new(AtomicUsize::new(0));
        let http_gets_srv = http_gets.clone();
        let body_srv = manifest_body.clone();
        tokio::spawn(async move {
            loop {
                let Ok((mut sock, _)) = listener.accept().await else {
                    break;
                };
                let gets = http_gets_srv.clone();
                let body = body_srv.clone();
                tokio::spawn(async move {
                    let mut buf = vec![0u8; 2048];
                    let _ = sock.read(&mut buf).await;
                    gets.fetch_add(1, Ordering::SeqCst);
                    let hdr = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        body.len()
                    );
                    let _ = sock.write_all(hdr.as_bytes()).await;
                    let _ = sock.write_all(body.as_bytes()).await;
                });
            }
        });

        let refresh_calls = Arc::new(AtomicUsize::new(0));
        let refresh_calls_cb = refresh_calls.clone();
        let refresher: LinkRefresher = Arc::new(move |src| {
            let calls = refresh_calls_cb.clone();
            Box::pin(async move {
                assert_eq!(src.file_id.as_deref(), Some("8"));
                calls.fetch_add(1, Ordering::SeqCst);
                Ok(format!("http://{addr}/MD5/pack-bins.md5"))
            })
        });

        let mgr = DownloadManager::new(storage.clone(), settings, Client::new(), Some(refresher)).unwrap();
        let fetcher: CloudItemFetcher = Arc::new(move |acc_id, item_id, kind| {
            Box::pin(async move {
                Ok(CloudItem {
                    id: item_id,
                    provider: DebridProviderKind::TorBox,
                    account_id: acc_id,
                    kind,
                    name: "OpenArchive-Release-Pack".into(),
                    hash: None,
                    size: 1000,
                    progress: 100.0,
                    status: CloudItemStatus::Cached,
                    raw_status: "cached".into(),
                    download_speed: 0,
                    upload_speed: 0,
                    seeds: 0,
                    peers: 0,
                    cached: true,
                    download_ready: true,
                    created_at: None,
                    files: vec![
                        CloudFile {
                            id: "0".into(),
                            name: "OpenArchive-Release-Pack/fg-01.bin".into(),
                            short_name: "fg-01.bin".into(),
                            size: 38,
                            direct_link: None,
                            md5: None,
                        },
                        CloudFile {
                            id: "1".into(),
                            name: "OpenArchive-Release-Pack/fg-02.bin".into(),
                            short_name: "fg-02.bin".into(),
                            size: 42,
                            direct_link: None,
                            md5: None,
                        },
                        CloudFile {
                            id: "8".into(),
                            name: "OpenArchive-Release-Pack/MD5/pack-bins.md5".into(),
                            short_name: "pack-bins.md5".into(),
                            size: manifest_len,
                            direct_link: None,
                            md5: None,
                        },
                    ],
                })
            })
        });
        mgr.set_cloud_item_fetcher(fetcher);

        let make_task = |id: &str, name: &str, path: &Path, fid: &str| DownloadTask {
            id: id.into(),
            name: name.into(),
            url: "https://cdn.torbox.app/legacy".into(),
            save_dir: pack_dir.to_string_lossy().to_string(),
            file_path: path.to_string_lossy().to_string(),
            total_bytes: std::fs::metadata(path).unwrap().len(),
            downloaded_bytes: std::fs::metadata(path).unwrap().len(),
            speed_bytes_per_sec: 0,
            eta_seconds: Some(0),
            status: DownloadStatus::Completed,
            priority: DownloadPriority::Normal,
            queue_order: 1,
            error: None,
            connections: 8,
            supports_range: true,
            segments: Vec::new(),
            source_provider: Some(DebridProviderKind::TorBox),
            cloud_source: Some(CloudDownloadSource {
                account_id: "tb_acc".into(),
                item_id: "183081901".into(),
                file_id: Some(fid.into()),
                kind: CloudItemKind::Torrent,
                zip: false,
                selected_file_ids: None,
                expected_md5: None,
            }),
            subtitle_summary: None,
            waiting_for_network: false,
            auto_subtitles_override: None,
            extract_summary: None,
            remote_host: Some("cdn.torbox.app".into()),
            is_sparse: false,
            expected_md5: None,
            integrity_status: None,
            integrity_digest: None,
            integrity_error: None,
            request_headers: None,
            created_at: Utc::now().to_rfc3339(),
            completed_at: Some(Utc::now().to_rfc3339()),
        };

        let t1 = make_task("cloud-sc-good", "fg-01.bin", &good_path, "0");
        let t2 = make_task("cloud-sc-bad", "fg-02.bin", &bad_path, "1");
        storage.upsert_download(&t1).unwrap();
        storage.upsert_download(&t2).unwrap();
        {
            let mut tasks = mgr.inner.tasks.write().await;
            tasks.insert(t1.id.clone(), t1);
            tasks.insert(t2.id.clone(), t2);
        }

        let res1 = mgr.verify_download_integrity("cloud-sc-good").await.unwrap();
        assert_eq!(res1.digest, good_md5);
        assert_eq!(res1.expected_match, Some(true));

        let res2 = mgr.verify_download_integrity("cloud-sc-bad").await.unwrap();
        assert_eq!(res2.expected_match, Some(false));

        // Cloud sidecar must be cached across files in the same torrent pack!
        assert_eq!(refresh_calls.load(Ordering::SeqCst), 1);
        assert_eq!(http_gets.load(Ordering::SeqCst), 1);

        let rows = storage.list_downloads().unwrap();
        let r1 = rows.iter().find(|r| r.id == "cloud-sc-good").unwrap();
        assert_eq!(r1.expected_md5.as_deref(), Some(good_md5.as_str()));
        assert_eq!(r1.integrity_status.as_deref(), Some("verified"));

        let r2 = rows.iter().find(|r| r.id == "cloud-sc-bad").unwrap();
        assert_eq!(r2.expected_md5.as_deref(), Some(expected_bad_md5.as_str()));
        assert_eq!(r2.integrity_status.as_deref(), Some("mismatch"));
    }

    #[tokio::test]
    async fn test_verify_integrity_logs_warn_on_missing_torbox_file_id_and_supports_sha256_sidecar() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("warn_sha256_verify.db");
        let storage = Arc::new(Storage::open(&db_path).unwrap());
        let dl_dir = dir.path().join("iso");
        std::fs::create_dir_all(&dl_dir).unwrap();

        let mut settings = AppSettings::default();
        settings.download_dir = dl_dir.to_string_lossy().to_string();

        let payload = b"ubuntu-24.04-desktop-amd64-iso-sample".to_vec();
        let sha256 = format!("{:x}", <sha2::Sha256 as sha2::Digest>::digest(&payload));
        let iso_path = dl_dir.join("ubuntu.iso");
        std::fs::write(&iso_path, &payload).unwrap();
        std::fs::write(
            dl_dir.join("SHA256SUMS.sha256"),
            format!("{sha256}  ubuntu.iso\n"),
        )
        .unwrap();

        let mgr = DownloadManager::new(storage.clone(), settings, Client::new(), None).unwrap();
        let fetcher: CloudItemFetcher = Arc::new(move |acc_id, item_id, kind| {
            Box::pin(async move {
                Ok(CloudItem {
                    id: item_id,
                    provider: DebridProviderKind::TorBox,
                    account_id: acc_id,
                    kind,
                    name: "Ubuntu".into(),
                    hash: None,
                    size: 100,
                    progress: 100.0,
                    status: CloudItemStatus::Cached,
                    raw_status: "cached".into(),
                    download_speed: 0,
                    upload_speed: 0,
                    seeds: 0,
                    peers: 0,
                    cached: true,
                    download_ready: true,
                    created_at: None,
                    files: vec![CloudFile {
                        id: "0".into(),
                        name: "Ubuntu/other.iso".into(),
                        short_name: "other.iso".into(),
                        size: 100,
                        direct_link: None,
                        md5: None,
                    }],
                })
            })
        });
        mgr.set_cloud_item_fetcher(fetcher);

        let task = DownloadTask {
            id: "missing-fid-sha256".into(),
            name: "ubuntu.iso".into(),
            url: "https://cdn.torbox.app/ubuntu.iso".into(),
            save_dir: dl_dir.to_string_lossy().to_string(),
            file_path: iso_path.to_string_lossy().to_string(),
            total_bytes: payload.len() as u64,
            downloaded_bytes: payload.len() as u64,
            speed_bytes_per_sec: 0,
            eta_seconds: Some(0),
            status: DownloadStatus::Completed,
            priority: DownloadPriority::Normal,
            queue_order: 1,
            error: None,
            connections: 4,
            supports_range: true,
            segments: Vec::new(),
            source_provider: Some(DebridProviderKind::TorBox),
            cloud_source: Some(CloudDownloadSource {
                account_id: "tb_acc".into(),
                item_id: "555".into(),
                file_id: Some("99".into()), // Missing from item.files!
                kind: CloudItemKind::Torrent,
                zip: false,
                selected_file_ids: None,
                expected_md5: None,
            }),
            subtitle_summary: None,
            waiting_for_network: false,
            auto_subtitles_override: None,
            extract_summary: None,
            remote_host: Some("cdn.torbox.app".into()),
            is_sparse: false,
            expected_md5: None,
            integrity_status: None,
            integrity_digest: None,
            integrity_error: None,
            request_headers: None,
            created_at: Utc::now().to_rfc3339(),
            completed_at: Some(Utc::now().to_rfc3339()),
        };
        storage.upsert_download(&task).unwrap();
        mgr.inner.tasks.write().await.insert(task.id.clone(), task);

        let res = mgr.verify_download_integrity("missing-fid-sha256").await.unwrap();
        assert_eq!(res.algorithm, "sha256");
        assert_eq!(res.digest, sha256);
        assert_eq!(res.expected_match, Some(true));

        let events = mgr.get_events("missing-fid-sha256");
        assert!(
            events.iter().any(|e| e.level == "warn" && e.message.contains("file_id=99 not found")),
            "Expected WARN log when file_id is not found in TorBox item.files, got: {events:?}"
        );

        let rows = storage.list_downloads().unwrap();
        let row = rows.iter().find(|r| r.id == "missing-fid-sha256").unwrap();
        assert_eq!(row.integrity_status.as_deref(), Some("verified"));
        assert_eq!(row.integrity_digest.as_deref(), Some(sha256.as_str()));
        assert_eq!(
            row.expected_md5, None,
            "SHA-256 hash must not be written into expected_md5 column"
        );
    }
}
