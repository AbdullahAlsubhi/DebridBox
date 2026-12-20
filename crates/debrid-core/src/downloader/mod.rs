pub mod disk;
pub mod planner;
pub mod sparse;
pub mod state;

use std::collections::{HashMap, VecDeque};
use std::fs::{File, OpenOptions};
use std::future::Future;
use std::io::{Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use chrono::Utc;
use futures_util::future::join_all;
use futures_util::StreamExt;
use reqwest::header::{
    ACCEPT_ENCODING, ACCEPT_RANGES, CONTENT_DISPOSITION, CONTENT_LENGTH, CONTENT_RANGE, ETAG,
    LAST_MODIFIED, RANGE,
};
use reqwest::{Client, StatusCode};
use tokio::sync::{broadcast, watch, Mutex, RwLock};
use uuid::Uuid;

use crate::downloader::planner::{Claim, Planner, WorkerId};
use crate::downloader::state::{
    meta_file_path, meta_file_path_in, part_file_path, read_exact_at, retry_rename, write_all_at,
    ResumeState,
};
use crate::error::{DebridError, Result};
use crate::models::{
    AppSettings, CloudDownloadSource, DebridProviderKind, DownloadCompletedEvent, DownloadEvent,
    DownloadStatus, DownloadTask, DownloadsSnapshot, SegmentProgress,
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum StopSignal {
    Running,
    Paused,
    Cancelled,
}

struct ActiveControl {
    run_id: u64,
    stop_tx: watch::Sender<StopSignal>,
    done_rx: watch::Receiver<bool>,
}

struct DownloadInner {
    tasks: RwLock<HashMap<String, DownloadTask>>,
    controls: Mutex<HashMap<String, ActiveControl>>,
    next_run_id: AtomicU64,
    storage: Arc<Storage>,
    settings: RwLock<AppSettings>,
    client: Client,
    link_refresher: Option<LinkRefresher>,
    /// Optional private directory for `.debridmeta.json` sidecar files (used on Android to
    /// isolate atomic renames from MediaProvider FUSE while `.debridpart` & final files stay
    /// in user-accessible `Download/DebridRelay`).
    state_dir: Option<PathBuf>,
    events_tx: broadcast::Sender<DownloadsSnapshot>,
    completed_tx: broadcast::Sender<DownloadCompletedEvent>,
    saved_file_tx: broadcast::Sender<String>,
    speed_limit_kbps: AtomicU64,
    global_bytes_window: AtomicU64,
    global_window_start: Mutex<Instant>,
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
        let existing = storage.list_downloads()?;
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
                }
            }
            map.insert(task.id.clone(), task);
        }

        let (events_tx, _) = broadcast::channel(64);
        let (completed_tx, _) = broadcast::channel(64);
        let (saved_file_tx, _) = broadcast::channel(64);
        let initial_limit = settings.speed_limit_kbps;
        let runs_dir = state_dir
            .as_ref()
            .and_then(|d| d.parent().map(|p| p.join("hatchzip-runs")))
            .unwrap_or_else(|| std::env::temp_dir().join("debridrelay-hatchzip-runs"));
        let inner = Arc::new(DownloadInner {
            tasks: RwLock::new(map),
            controls: Mutex::new(HashMap::new()),
            next_run_id: AtomicU64::new(1),
            storage,
            settings: RwLock::new(settings),
            client,
            link_refresher,
            state_dir,
            events_tx,
            completed_tx,
            saved_file_tx,
            speed_limit_kbps: AtomicU64::new(initial_limit),
            global_bytes_window: AtomicU64::new(0),
            global_window_start: Mutex::new(Instant::now()),
            task_events: std::sync::Mutex::new(HashMap::new()),
            network_watcher_active: AtomicBool::new(false),
            runs_dir: std::sync::RwLock::new(runs_dir),
        });

        Ok(Self { inner })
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
        self.inner
            .speed_limit_kbps
            .store(settings.speed_limit_kbps, Ordering::Relaxed);
        *self.inner.settings.write().await = settings;
        self.schedule_queued().await;
    }

    pub async fn snapshot(&self) -> DownloadsSnapshot {
        let tasks_map = self.inner.tasks.read().await;
        let mut tasks: Vec<DownloadTask> = tasks_map.values().cloned().collect();
        fn status_rank(s: DownloadStatus) -> u8 {
            match s {
                DownloadStatus::Downloading => 0,
                DownloadStatus::Starting => 1,
                DownloadStatus::Paused => 2,
                DownloadStatus::Queued => 3,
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
                DownloadStatus::Queued => a.created_at.cmp(&b.created_at),
                DownloadStatus::Completed => {
                    let ca = a.completed_at.as_deref().unwrap_or(&a.created_at);
                    let cb = b.completed_at.as_deref().unwrap_or(&b.created_at);
                    cb.cmp(ca)
                }
                _ => b.created_at.cmp(&a.created_at),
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
        let trimmed_url = url.trim().to_string();
        if !trimmed_url.starts_with("http://") && !trimmed_url.starts_with("https://") {
            return Err(DebridError::InvalidInput(
                "Download URL must start with http:// or https://".into(),
            ));
        }

        let settings = self.inner.settings.read().await.clone();
        let target_dir = save_dir
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| settings.download_dir.clone());
        std::fs::create_dir_all(&target_dir)?;

        let raw_name = suggested_name
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| guess_filename_from_url(&trimmed_url));
        let clean_name = sanitize_filename(&raw_name);
        let file_path = unique_file_path(Path::new(&target_dir), &clean_name);
        let final_name = file_path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or(&clean_name)
            .to_string();

        let connections = connections_override
            .unwrap_or(settings.connections_per_download)
            .clamp(1, 32);

        let remote_host = crate::diagnostics::url_host_only(&trimmed_url);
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
    /// 1. Marks task `Paused` immediately.
    /// 2. Signals `StopSignal::Paused` to cancel all in-flight HTTP reads instantaneously.
    /// 3. Awaits worker settlement (`part.sync_data()` + atomic `.debridmeta.json` + SQLite flush)
    ///    so a subsequent Resume is 100% race-free and NEVER loses bytes!
    pub async fn pause(&self, id: &str) -> Result<()> {
        let done_rx = {
            let controls = self.inner.controls.lock().await;
            controls.get(id).map(|ctrl| {
                let _ = ctrl.stop_tx.send(StopSignal::Paused);
                ctrl.done_rx.clone()
            })
        };

        let mut paused_without_range = false;
        {
            let mut tasks = self.inner.tasks.write().await;
            if let Some(t) = tasks.get_mut(id) {
                t.waiting_for_network = false;
                if matches!(
                    t.status,
                    DownloadStatus::Queued
                        | DownloadStatus::Starting
                        | DownloadStatus::Downloading
                ) {
                    paused_without_range = !t.supports_range && t.downloaded_bytes > 0;
                    t.status = DownloadStatus::Paused;
                    t.speed_bytes_per_sec = 0;
                    t.eta_seconds = None;
                    let _ = self.inner.storage.upsert_download(t);
                }
            } else {
                return Err(DebridError::NotFound(format!("Download {id}")));
            }
        }
        if paused_without_range {
            self.record_event(
                id,
                "WARN",
                "Paused (server does not support Range — resuming will restart from 0%)",
            );
        } else {
            self.record_event(id, "INFO", "Paused cleanly (progress saved)");
        }
        self.emit_snapshot().await;

        // Wait for active workers to finish closing sockets + flushing part & sidecar to disk!
        if let Some(rx) = done_rx {
            wait_settled(rx, Duration::from_secs(8)).await;
        }

        self.emit_snapshot().await;
        self.schedule_queued().await;
        Ok(())
    }

    /// Resumes a paused, failed, or cancelled download from its exact saved byte offsets.
    /// Awaits any prior settling worker first (MDM `#1328`) so rapid Stop -> Start never races!
    pub async fn resume(&self, id: &str) -> Result<()> {
        let settling_rx = {
            let controls = self.inner.controls.lock().await;
            controls.get(id).map(|ctrl| ctrl.done_rx.clone())
        };
        if let Some(rx) = settling_rx {
            wait_settled(rx, Duration::from_secs(8)).await;
        }

        {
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
        self.emit_snapshot().await;
        self.schedule_queued().await;
        Ok(())
    }

    /// Stops (pauses) ALL downloading, starting, and queued tasks cleanly, awaiting full
    /// `sync_data()` + `.debridmeta.json` + SQLite flush for every active worker!
    pub async fn pause_all(&self) -> Result<usize> {
        let mut count = 0usize;
        // Mark all active/queued tasks Paused FIRST so exiting workers cannot pull queued items.
        {
            let mut tasks = self.inner.tasks.write().await;
            for t in tasks.values_mut() {
                t.waiting_for_network = false;
                if matches!(
                    t.status,
                    DownloadStatus::Queued
                        | DownloadStatus::Starting
                        | DownloadStatus::Downloading
                ) {
                    t.status = DownloadStatus::Paused;
                    t.speed_bytes_per_sec = 0;
                    t.eta_seconds = None;
                    let _ = self.inner.storage.upsert_download(t);
                    count += 1;
                }
            }
        }

        let wait_list: Vec<watch::Receiver<bool>> = {
            let controls = self.inner.controls.lock().await;
            controls
                .values()
                .map(|ctrl| {
                    let _ = ctrl.stop_tx.send(StopSignal::Paused);
                    ctrl.done_rx.clone()
                })
                .collect()
        };

        self.emit_snapshot().await;

        // Wait in parallel for every active download to flush its sidecar + SQLite state
        if !wait_list.is_empty() {
            join_all(
                wait_list
                    .into_iter()
                    .map(|rx| wait_settled(rx, Duration::from_secs(8))),
            )
            .await;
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
                    .map(|rx| wait_settled(rx, Duration::from_secs(8))),
            )
            .await;
        }

        let mut count = 0usize;
        {
            let mut tasks = self.inner.tasks.write().await;
            for t in tasks.values_mut() {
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

    /// Moves a queued download to the very front of the queue ("Up Next").
    pub async fn move_to_top(&self, id: &str) -> Result<()> {
        {
            let mut tasks = self.inner.tasks.write().await;
            let earliest = tasks
                .values()
                .filter(|t| t.status == DownloadStatus::Queued && t.id != id)
                .filter_map(|t| chrono::DateTime::parse_from_rfc3339(&t.created_at).ok())
                .map(|dt| dt.with_timezone(&Utc))
                .min();

            if let Some(target) = tasks.get_mut(id) {
                if target.status == DownloadStatus::Queued {
                    let base = earliest.unwrap_or_else(Utc::now);
                    let bumped = base - chrono::Duration::seconds(1);
                    target.created_at = bumped.to_rfc3339();
                    let _ = self.inner.storage.upsert_download(target);
                }
            } else {
                return Err(DebridError::NotFound(format!("Download {id}")));
            }
        }
        self.emit_snapshot().await;
        Ok(())
    }

    /// Explicitly cancels a download and removes its partial `.debridpart` & `.debridmeta.json` files.
    pub async fn cancel(&self, id: &str) -> Result<()> {
        let done_rx = {
            let controls = self.inner.controls.lock().await;
            controls.get(id).map(|ctrl| {
                let _ = ctrl.stop_tx.send(StopSignal::Cancelled);
                ctrl.done_rx.clone()
            })
        };

        let file_path = {
            let mut tasks = self.inner.tasks.write().await;
            if let Some(t) = tasks.get_mut(id) {
                t.status = DownloadStatus::Cancelled;
                t.waiting_for_network = false;
                t.speed_bytes_per_sec = 0;
                t.eta_seconds = None;
                let _ = self.inner.storage.upsert_download(t);
                t.file_path.clone()
            } else {
                return Err(DebridError::NotFound(format!("Download {id}")));
            }
        };

        if let Some(rx) = done_rx {
            wait_settled(rx, Duration::from_secs(6)).await;
        }

        remove_file_with_retry(&part_file_path(&file_path)).await;
        remove_file_with_retry(&self.meta_path_for(&file_path)).await;
        if self.inner.state_dir.is_some() {
            remove_file_with_retry(&meta_file_path(&file_path)).await;
        }

        self.emit_snapshot().await;
        self.schedule_queued().await;
        Ok(())
    }

    pub async fn remove(&self, id: &str, delete_file: bool) -> Result<()> {
        let done_rx = {
            let controls = self.inner.controls.lock().await;
            controls.get(id).map(|ctrl| {
                let _ = ctrl.stop_tx.send(StopSignal::Cancelled);
                ctrl.done_rx.clone()
            })
        };

        if let Some(rx) = done_rx {
            wait_settled(rx, Duration::from_secs(6)).await;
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

        self.emit_snapshot().await;
        self.schedule_queued().await;
        Ok(())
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
                queued.sort_by(|a, b| a.created_at.cmp(&b.created_at));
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
        let run_id = self.inner.next_run_id.fetch_add(1, Ordering::SeqCst);
        let (stop_tx, stop_rx) = watch::channel(StopSignal::Running);
        let (done_tx, done_rx) = watch::channel(false);

        // Register ActiveControl BEFORE spawning the worker so fast completion can NEVER race insert!
        {
            let mut controls = self.inner.controls.lock().await;
            if controls.contains_key(&id) {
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

        if let Some(parent) = part_path.parent() {
            std::fs::create_dir_all(parent)?;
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
                                    // Align hole start up to 64 KiB boundary (NTFS sparse cluster granularity)
                                    // so we NEVER touch any cluster holding downloaded bytes!
                                    let aligned_start = (seg.cursor + 65_535) & !65_535;
                                    if aligned_start < seg.end {
                                        sparse::punch_hole(&file, aligned_start, seg.end);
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
                        map.insert(task_id.to_string(), task.clone());
                    }
                    self.inner.storage.upsert_download(&task)?;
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
                if !clean.is_empty() && task.name.starts_with("download") {
                    let new_path = unique_file_path(Path::new(&task.save_dir), &clean);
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

        let prev_downloaded = task.downloaded_bytes;
        let can_resume_single_stream = probe.supports_range
            && probe.total_bytes == 0
            && prev_downloaded > 0
            && part_path.exists();

        task.total_bytes = probe.total_bytes;
        task.supports_range = probe.supports_range;
        task.downloaded_bytes = if can_resume_single_stream {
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
            if let Err(msg) = disk::check_space(Path::new(&task.save_dir), probe.total_bytes, 0) {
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

            let file = OpenOptions::new()
                .read(true)
                .write(true)
                .create(true)
                .truncate(true)
                .open(&part_path)?;
            // CRITICAL (MDM sparse.rs): mark large part files sparse BEFORE `set_len` so writing
            // segments 1..N at multi-GB offsets doesn't force Windows NTFS to zero-fill gigabytes!
            if probe.total_bytes >= sparse::MIN_SIZE {
                if sparse::set(&file, true) {
                    task.is_sparse = true;
                    self.record_event(task_id, "INFO", "NTFS sparse allocation enabled");
                }
            }
            file.set_len(probe.total_bytes)?;

            let mut planner = Planner::new(probe.total_bytes, MIN_SEGMENT_SIZE);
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
                map.insert(task_id.to_string(), task.clone());
            }
            self.inner.storage.upsert_download(&task)?;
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
            map.insert(task_id.to_string(), task.clone());
        }
        self.inner.storage.upsert_download(&task)?;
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
                let _ = self.inner.storage.upsert_download(t);
                final_path_for_post = Some(PathBuf::from(&t.file_path));
                task_save_dir = t.save_dir.clone();
                subs_override = t.auto_subtitles_override;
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
        let total_bytes = saved.size;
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
                    let eta = if speed_u64 > 0 && total_bytes > live_bytes {
                        Some((total_bytes - live_bytes) / speed_u64)
                    } else {
                        None
                    };

                    {
                        let mut map = mgr.inner.tasks.write().await;
                        if let Some(t) = map.get_mut(&tid) {
                            if t.status == DownloadStatus::Downloading {
                                t.downloaded_bytes = live_bytes;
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
        let checkpoint_handle = {
            let mgr = self.clone();
            let tid = task_id.to_string();
            let planner = planner.clone();
            let file = file.clone();
            let saved_state = saved_state.clone();
            let target_url = target_url.clone();
            let meta_path = meta_path.to_path_buf();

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
                        _ = tokio::time::sleep(Duration::from_secs(interval_secs)) => {}
                    }

                    if *ckpt_stop_rx.borrow() {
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
                    let flush_started = Instant::now();
                    let save_res = tokio::task::spawn_blocking(move || {
                        st_clone.save(&mp_clone, saved_segs, &f_clone).map(|()| st_clone)
                    })
                    .await;
                    let flush_took = flush_started.elapsed();

                    if let Ok(Ok(updated)) = save_res {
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
                                t.downloaded_bytes = cur_bytes.max(t.downloaded_bytes);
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
        for wid in 0..worker_count {
            let mgr = self.clone();
            let tid = task_id.to_string();
            let cloud_source = task.cloud_source.clone();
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
                    t.downloaded_bytes = final_bytes;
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

            let req_fut = self
                .inner
                .client
                .get(&url_snapshot)
                .header(RANGE, range_header)
                .header(ACCEPT_ENCODING, "identity")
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
                    let _ = finish_pending(&mut pending_write).await;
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
                    planner.lock().unwrap().release(worker_id);
                    return Ok(());
                }

                let next_chunk = tokio::select! {
                    _ = stop_rx.changed() => {
                        let _ = finish_pending(&mut pending_write).await;
                        if let Some(h) = submit_batch(&mut write_buf, write_buf_start, &file, &planner, &in_flight_bytes, worker_id) {
                            let _ = h.await;
                        }
                        planner.lock().unwrap().release(worker_id);
                        return Ok(());
                    }
                    _ = abort_rx.changed() => {
                        let _ = finish_pending(&mut pending_write).await;
                        if let Some(h) = submit_batch(&mut write_buf, write_buf_start, &file, &planner, &in_flight_bytes, worker_id) {
                            let _ = h.await;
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
                    self.throttle_if_needed(granted).await;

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
            let mut req = self
                .inner
                .client
                .get(&active_url)
                .header(ACCEPT_ENCODING, "identity");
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
            self.throttle_if_needed(chunk.len() as u64).await;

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

    async fn throttle_if_needed(&self, bytes_written: u64) {
        let limit_kbps = self.inner.speed_limit_kbps.load(Ordering::Relaxed);
        if limit_kbps == 0 {
            return;
        }
        // Smooth 100ms sub-windows instead of 1-second burst/sleep stutters
        let window = Duration::from_millis(100);
        let limit_per_window = ((limit_kbps * 1024) / 10).max(16 * 1024);
        let accumulated = self
            .inner
            .global_bytes_window
            .fetch_add(bytes_written, Ordering::Relaxed)
            + bytes_written;

        let sleep_dur = {
            let mut start = self.inner.global_window_start.lock().await;
            let elapsed = start.elapsed();
            if elapsed >= window {
                *start = Instant::now();
                self.inner.global_bytes_window.store(0, Ordering::Relaxed);
                None
            } else if accumulated > limit_per_window {
                Some(window.saturating_sub(elapsed))
            } else {
                None
            }
        };

        if let Some(d) = sleep_dur {
            tokio::time::sleep(d).await;
        }
    }

    async fn probe_url_with_refresh(
        &self,
        task: &mut DownloadTask,
        stop_rx: &watch::Receiver<StopSignal>,
    ) -> Result<ProbeInfo> {
        match self.probe_url(&task.url, stop_rx).await {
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
                                .probe_url(&task.url, stop_rx)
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
        stop_rx: &watch::Receiver<StopSignal>,
    ) -> std::result::Result<ProbeInfo, ProbeError> {
        let mut stop = stop_rx.clone();

        // 1. Primary probe: `GET Range: bytes=0-0` (1 round trip, works on TorBox, RD, AD, R2, S3, Bunny!)
        let get_fut = self
            .inner
            .client
            .get(url)
            .header(RANGE, "bytes=0-0")
            .header(ACCEPT_ENCODING, "identity")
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
                    _ => self.head_content_length(&final_url, &mut stop).await.unwrap_or(0),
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
                // Server answered 200 OK to `Range: bytes=0-0` -> truly does NOT support Range!
                let total_bytes = resp
                    .headers()
                    .get(CONTENT_LENGTH)
                    .and_then(|v| v.to_str().ok())
                    .and_then(|s| s.parse::<u64>().ok())
                    .unwrap_or(0);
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
        let head_fut = self.inner.client.head(url).send();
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
        stop_rx: &mut watch::Receiver<StopSignal>,
    ) -> Option<u64> {
        let fut = self.inner.client.head(url).send();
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

async fn wait_settled(mut done_rx: watch::Receiver<bool>, timeout: Duration) {
    if *done_rx.borrow() {
        return;
    }
    let _ = tokio::time::timeout(timeout, async move {
        while !*done_rx.borrow() {
            if done_rx.changed().await.is_err() {
                break;
            }
        }
    })
    .await;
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
    let sanitized: String = base
        .chars()
        .map(|c| match c {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => '_',
            c if c.is_control() => '_',
            c => c,
        })
        .collect();
    let trimmed = sanitized.trim_matches('.').trim();
    if trimmed.is_empty() {
        "download.bin".to_string()
    } else {
        trimmed.to_string()
    }
}

fn unique_file_path(dir: &Path, filename: &str) -> PathBuf {
    let is_free = |p: &Path| {
        let s = p.to_string_lossy();
        !p.exists() && !part_file_path(&s).exists() && !meta_file_path(&s).exists()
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
