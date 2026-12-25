use std::path::Path;
use std::sync::Mutex;

use chrono::Utc;
use rusqlite::{params, Connection, OptionalExtension};

use crate::error::Result;
use crate::models::{
    AppSettings, CloudDownloadSource, CustomIndexer, DebridAccount, DebridProviderKind,
    DownloadPriority, DownloadStatus, DownloadTask, SearchCategory, SegmentProgress, WatchItem,
};

pub struct Storage {
    conn: Mutex<Connection>,
}

impl Storage {
    pub fn open(db_path: &Path) -> Result<Self> {
        if let Some(parent) = db_path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let conn = Connection::open(db_path)?;
        conn.busy_timeout(std::time::Duration::from_secs(5))?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "foreign_keys", "ON")?;

        let storage = Self {
            conn: Mutex::new(conn),
        };
        storage.migrate()?;
        Ok(storage)
    }

    fn migrate(&self) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute_batch(
            r#"
            CREATE TABLE IF NOT EXISTS accounts (
                id TEXT PRIMARY KEY,
                provider TEXT NOT NULL,
                label TEXT NOT NULL,
                api_key TEXT NOT NULL,
                is_active INTEGER NOT NULL DEFAULT 0,
                created_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS settings (
                key TEXT PRIMARY KEY,
                value TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS custom_indexers (
                id TEXT PRIMARY KEY,
                name TEXT NOT NULL,
                url TEXT NOT NULL,
                api_key TEXT NOT NULL,
                enabled INTEGER NOT NULL DEFAULT 1
            );

            CREATE TABLE IF NOT EXISTS downloads (
                id TEXT PRIMARY KEY,
                name TEXT NOT NULL,
                url TEXT NOT NULL,
                save_dir TEXT NOT NULL,
                file_path TEXT NOT NULL,
                total_bytes INTEGER NOT NULL DEFAULT 0,
                downloaded_bytes INTEGER NOT NULL DEFAULT 0,
                status TEXT NOT NULL,
                error TEXT,
                connections INTEGER NOT NULL DEFAULT 8,
                supports_range INTEGER NOT NULL DEFAULT 0,
                segments_json TEXT NOT NULL DEFAULT '[]',
                source_provider TEXT,
                subtitle_summary TEXT,
                cloud_source_json TEXT,
                auto_subtitles_override INTEGER,
                extract_summary TEXT,
                priority TEXT NOT NULL DEFAULT 'normal',
                queue_order INTEGER NOT NULL DEFAULT 0,
                request_headers_json TEXT,
                expected_md5 TEXT,
                integrity_status TEXT,
                integrity_digest TEXT,
                integrity_error TEXT,
                created_at TEXT NOT NULL,
                completed_at TEXT
            );
            "#,
        )?;
        // Non-destructive migrations for existing databases
        let _ = conn.execute("ALTER TABLE downloads ADD COLUMN subtitle_summary TEXT", []);
        let _ = conn.execute("ALTER TABLE downloads ADD COLUMN cloud_source_json TEXT", []);
        let _ = conn.execute("ALTER TABLE downloads ADD COLUMN auto_subtitles_override INTEGER", []);
        let _ = conn.execute("ALTER TABLE downloads ADD COLUMN extract_summary TEXT", []);
        let _ = conn.execute(
            "ALTER TABLE downloads ADD COLUMN priority TEXT NOT NULL DEFAULT 'normal'",
            [],
        );
        let _ = conn.execute(
            "ALTER TABLE downloads ADD COLUMN queue_order INTEGER NOT NULL DEFAULT 0",
            [],
        );
        let _ = conn.execute("ALTER TABLE downloads ADD COLUMN request_headers_json TEXT", []);
        let _ = conn.execute("ALTER TABLE downloads ADD COLUMN expected_md5 TEXT", []);
        let _ = conn.execute("ALTER TABLE downloads ADD COLUMN integrity_status TEXT", []);
        let _ = conn.execute("ALTER TABLE downloads ADD COLUMN integrity_digest TEXT", []);
        let _ = conn.execute("ALTER TABLE downloads ADD COLUMN integrity_error TEXT", []);
        conn.execute_batch(
            r#"
            CREATE TABLE IF NOT EXISTS watch_list (
                id TEXT PRIMARY KEY,
                query TEXT NOT NULL,
                category TEXT NOT NULL DEFAULT 'all',
                quality_filter TEXT NOT NULL DEFAULT '',
                min_seeders INTEGER NOT NULL DEFAULT 0,
                auto_add_cached INTEGER NOT NULL DEFAULT 0,
                enabled INTEGER NOT NULL DEFAULT 1,
                last_checked_at TEXT,
                seen_hashes_json TEXT NOT NULL DEFAULT '[]',
                last_match_title TEXT,
                last_new_count INTEGER NOT NULL DEFAULT 0,
                created_at TEXT NOT NULL
            );
            "#,
        )?;
        Ok(())
    }

    // ---- Accounts ----

    pub fn list_accounts(&self) -> Result<Vec<DebridAccount>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT id, provider, label, api_key, is_active, created_at FROM accounts ORDER BY created_at ASC",
        )?;
        let rows = stmt.query_map([], |row| {
            let provider_str: String = row.get(1)?;
            Ok(DebridAccount {
                id: row.get(0)?,
                provider: DebridProviderKind::from_db_str(&provider_str)
                    .unwrap_or(DebridProviderKind::TorBox),
                label: row.get(2)?,
                api_key: row.get(3)?,
                is_active: row.get::<_, i64>(4)? != 0,
                created_at: row.get(5)?,
            })
        })?;

        let mut list = Vec::new();
        for r in rows {
            list.push(r?);
        }
        drop(stmt);
        // Resolve & transparently migrate API keys to OS keychain (Windows Credential Manager)
        for acc in &mut list {
            let slot = format!("account/{}", acc.id);
            if crate::keystore::is_sentinel(&acc.api_key) {
                if let Some(real) = crate::keystore::read_secret(&slot) {
                    acc.api_key = real;
                } else {
                    acc.api_key.clear();
                }
            } else if crate::keystore::is_supported() && !acc.api_key.trim().is_empty() {
                if crate::keystore::save_secret(&slot, &acc.api_key) {
                    let _ = conn.execute(
                        "UPDATE accounts SET api_key = ?1 WHERE id = ?2",
                        params![crate::keystore::SENTINEL, acc.id],
                    );
                }
            }
        }
        Ok(list)
    }

    pub fn get_active_account(&self) -> Result<Option<DebridAccount>> {
        let accounts = self.list_accounts()?;
        if let Some(active) = accounts.iter().find(|a| a.is_active) {
            return Ok(Some(active.clone()));
        }
        Ok(accounts.into_iter().next())
    }

    pub fn get_account(&self, id: &str) -> Result<Option<DebridAccount>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT id, provider, label, api_key, is_active, created_at FROM accounts WHERE id = ?1",
        )?;
        let res = stmt
            .query_row(params![id], |row| {
                let provider_str: String = row.get(1)?;
                Ok(DebridAccount {
                    id: row.get(0)?,
                    provider: DebridProviderKind::from_db_str(&provider_str)
                        .unwrap_or(DebridProviderKind::TorBox),
                    label: row.get(2)?,
                    api_key: row.get(3)?,
                    is_active: row.get::<_, i64>(4)? != 0,
                    created_at: row.get(5)?,
                })
            })
            .optional()?;
        drop(stmt);
        if let Some(mut acc) = res {
            let slot = format!("account/{}", acc.id);
            if crate::keystore::is_sentinel(&acc.api_key) {
                acc.api_key = crate::keystore::read_secret(&slot).unwrap_or_default();
            } else if crate::keystore::is_supported() && !acc.api_key.trim().is_empty() {
                if crate::keystore::save_secret(&slot, &acc.api_key) {
                    let _ = conn.execute(
                        "UPDATE accounts SET api_key = ?1 WHERE id = ?2",
                        params![crate::keystore::SENTINEL, acc.id],
                    );
                }
            }
            return Ok(Some(acc));
        }
        Ok(None)
    }

    pub fn upsert_account(&self, account: &DebridAccount) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        if account.is_active {
            conn.execute("UPDATE accounts SET is_active = 0", [])?;
        }
        let slot = format!("account/{}", account.id);
        let stored_key = if crate::keystore::is_supported()
            && !account.api_key.trim().is_empty()
            && !crate::keystore::is_sentinel(&account.api_key)
            && crate::keystore::save_secret(&slot, &account.api_key)
        {
            crate::keystore::SENTINEL.to_string()
        } else {
            account.api_key.clone()
        };
        conn.execute(
            r#"
            INSERT INTO accounts (id, provider, label, api_key, is_active, created_at)
            VALUES (?1, ?2, ?3, ?4, ?5, ?6)
            ON CONFLICT(id) DO UPDATE SET
                provider = excluded.provider,
                label = excluded.label,
                api_key = excluded.api_key,
                is_active = excluded.is_active
            "#,
            params![
                account.id,
                account.provider.as_str(),
                account.label,
                stored_key,
                if account.is_active { 1 } else { 0 },
                account.created_at,
            ],
        )?;
        Ok(())
    }

    pub fn set_active_account(&self, id: &str) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute("UPDATE accounts SET is_active = 0", [])?;
        conn.execute(
            "UPDATE accounts SET is_active = 1 WHERE id = ?1",
            params![id],
        )?;
        Ok(())
    }

    pub fn delete_account(&self, id: &str) -> Result<()> {
        crate::keystore::delete_secret(&format!("account/{id}"));
        let conn = self.conn.lock().unwrap();
        conn.execute("DELETE FROM accounts WHERE id = ?1", params![id])?;
        let active_count: i64 =
            conn.query_row("SELECT COUNT(*) FROM accounts WHERE is_active = 1", [], |r| {
                r.get(0)
            })?;
        if active_count == 0 {
            conn.execute(
                "UPDATE accounts SET is_active = 1 WHERE id = (SELECT id FROM accounts ORDER BY created_at ASC LIMIT 1)",
                [],
            )?;
        }
        Ok(())
    }

    // ---- Settings ----

    pub fn get_settings(&self) -> Result<AppSettings> {
        let conn = self.conn.lock().unwrap();
        let val: Option<String> = conn
            .query_row(
                "SELECT value FROM settings WHERE key = 'app_settings'",
                [],
                |row| row.get(0),
            )
            .optional()?;
        match val {
            Some(json) => {
                let mut settings: AppSettings = serde_json::from_str(&json).unwrap_or_default();
                let mut migrated_secret = false;
                let mut resolve_field = |slot: &str, field: &mut String| {
                    if crate::keystore::is_sentinel(field) {
                        *field = crate::keystore::read_secret(slot).unwrap_or_default();
                    } else if crate::keystore::is_supported() && !field.trim().is_empty() {
                        if crate::keystore::save_secret(slot, field) {
                            migrated_secret = true;
                        }
                    }
                };
                resolve_field("setting/subdl_api_key", &mut settings.subdl_api_key);
                resolve_field("setting/wyzie_api_key", &mut settings.wyzie_api_key);
                resolve_field("setting/media_server_token", &mut settings.media_server_token);
                resolve_field("setting/browser_bridge_token", &mut settings.browser_bridge_token);

                if settings.schema_version < crate::models::CURRENT_SETTINGS_SCHEMA {
                    for id in ["fitgirl", "eztv", "limetorrents", "linuxtracker"] {
                        if !settings.enabled_search_engines.iter().any(|e| e == id) {
                            settings.enabled_search_engines.push(id.to_string());
                        }
                    }
                    settings.schema_version = crate::models::CURRENT_SETTINGS_SCHEMA;
                    migrated_secret = true;
                }
                if migrated_secret {
                    let stored = Self::mask_settings_for_db(&settings);
                    if let Ok(updated_json) = serde_json::to_string(&stored) {
                        let _ = conn.execute(
                            "INSERT INTO settings (key, value) VALUES ('app_settings', ?1) ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                            params![updated_json],
                        );
                    }
                }
                Ok(settings)
            }
            None => Ok(AppSettings::default()),
        }
    }

    fn mask_settings_for_db(settings: &AppSettings) -> AppSettings {
        let mut stored = settings.clone();
        if crate::keystore::is_supported() {
            let store_field = |slot: &str, field: &mut String| {
                if field.trim().is_empty() {
                    crate::keystore::delete_secret(slot);
                } else if !crate::keystore::is_sentinel(field)
                    && crate::keystore::save_secret(slot, field)
                {
                    *field = crate::keystore::SENTINEL.to_string();
                }
            };
            store_field("setting/subdl_api_key", &mut stored.subdl_api_key);
            store_field("setting/wyzie_api_key", &mut stored.wyzie_api_key);
            store_field("setting/media_server_token", &mut stored.media_server_token);
            store_field("setting/browser_bridge_token", &mut stored.browser_bridge_token);
        }
        stored
    }

    pub fn save_settings(&self, settings: &AppSettings) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        let stored = Self::mask_settings_for_db(settings);
        let json = serde_json::to_string(&stored)?;
        conn.execute(
            "INSERT INTO settings (key, value) VALUES ('app_settings', ?1) ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![json],
        )?;
        Ok(())
    }

    // ---- Custom Torznab Indexers ----

    pub fn list_custom_indexers(&self) -> Result<Vec<CustomIndexer>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT id, name, url, api_key, enabled FROM custom_indexers ORDER BY name ASC",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok(CustomIndexer {
                id: row.get(0)?,
                name: row.get(1)?,
                url: row.get(2)?,
                api_key: row.get(3)?,
                enabled: row.get::<_, i64>(4)? != 0,
            })
        })?;
        let mut list = Vec::new();
        for r in rows {
            list.push(r?);
        }
        Ok(list)
    }

    pub fn upsert_custom_indexer(&self, indexer: &CustomIndexer) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            r#"
            INSERT INTO custom_indexers (id, name, url, api_key, enabled)
            VALUES (?1, ?2, ?3, ?4, ?5)
            ON CONFLICT(id) DO UPDATE SET
                name = excluded.name,
                url = excluded.url,
                api_key = excluded.api_key,
                enabled = excluded.enabled
            "#,
            params![
                indexer.id,
                indexer.name,
                indexer.url,
                indexer.api_key,
                if indexer.enabled { 1 } else { 0 },
            ],
        )?;
        Ok(())
    }

    pub fn delete_custom_indexer(&self, id: &str) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute("DELETE FROM custom_indexers WHERE id = ?1", params![id])?;
        Ok(())
    }

    // ---- Downloads ----

    pub fn list_downloads(&self) -> Result<Vec<DownloadTask>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            r#"
            SELECT id, name, url, save_dir, file_path, total_bytes, downloaded_bytes,
                   status, error, connections, supports_range, segments_json,
                   source_provider, subtitle_summary, cloud_source_json, created_at, completed_at,
                   auto_subtitles_override, extract_summary, priority, queue_order,
                   request_headers_json, expected_md5, integrity_status, integrity_digest,
                   integrity_error
            FROM downloads
            ORDER BY created_at DESC
            "#,
        )?;

        let rows = stmt.query_map([], |row| {
            let status_str: String = row.get(7)?;
            let segments_json: String = row.get(11)?;
            let provider_str: Option<String> = row.get(12)?;
            let cloud_source_json: Option<String> = row.get(14)?;
            let auto_subs_raw: Option<i64> = row.get(17)?;
            let extract_summary: Option<String> = row.get(18)?;
            let priority_str: Option<String> = row.get(19)?;
            let queue_order: i64 = row.get::<_, Option<i64>>(20)?.unwrap_or(0);
            let request_headers_json: Option<String> = row.get(21)?;
            let expected_md5_col: Option<String> = row.get(22)?;
            let integrity_status: Option<String> = row.get(23)?;
            let integrity_digest: Option<String> = row.get(24)?;
            let integrity_error: Option<String> = row.get(25)?;
            let url_str: String = row.get(2)?;
            let remote_host = crate::diagnostics::url_host_only(&url_str);
            let segments: Vec<SegmentProgress> =
                serde_json::from_str(&segments_json).unwrap_or_default();
            let cloud_source: Option<CloudDownloadSource> = cloud_source_json
                .as_deref()
                .and_then(|j| serde_json::from_str(j).ok());
            let expected_md5 = expected_md5_col
                .filter(|s| !s.trim().is_empty())
                .or_else(|| {
                    cloud_source
                        .as_ref()
                        .and_then(|cs| cs.expected_md5.clone())
                        .filter(|s| !s.trim().is_empty())
                });
            let request_headers: Option<std::collections::HashMap<String, String>> =
                request_headers_json
                    .as_deref()
                    .and_then(|j| serde_json::from_str(j).ok());
            Ok(DownloadTask {
                id: row.get(0)?,
                name: row.get(1)?,
                url: url_str,
                save_dir: row.get(3)?,
                file_path: row.get(4)?,
                total_bytes: row.get::<_, i64>(5)? as u64,
                downloaded_bytes: row.get::<_, i64>(6)? as u64,
                speed_bytes_per_sec: 0,
                eta_seconds: None,
                status: DownloadStatus::from_db_str(&status_str),
                priority: priority_str
                    .as_deref()
                    .map(DownloadPriority::from_db_str)
                    .unwrap_or_default(),
                queue_order,
                error: row.get(8)?,
                connections: row.get::<_, i64>(9)? as usize,
                supports_range: row.get::<_, i64>(10)? != 0,
                segments,
                source_provider: provider_str
                    .as_deref()
                    .and_then(DebridProviderKind::from_db_str),
                cloud_source,
                subtitle_summary: row.get(13)?,
                waiting_for_network: false,
                auto_subtitles_override: auto_subs_raw.map(|v| v != 0),
                extract_summary,
                remote_host,
                is_sparse: false,
                expected_md5,
                integrity_status,
                integrity_digest,
                integrity_error,
                request_headers,
                created_at: row.get(15)?,
                completed_at: row.get(16)?,
            })
        })?;

        let mut tasks = Vec::new();
        for r in rows {
            tasks.push(r?);
        }
        Ok(tasks)
    }

    pub fn upsert_download(&self, task: &DownloadTask) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        let segments_json = serde_json::to_string(&task.segments)?;
        let provider_str = task.source_provider.map(|p| p.as_str().to_string());
        let cloud_source_json = match &task.cloud_source {
            Some(src) => Some(serde_json::to_string(src)?),
            None => None,
        };
        let auto_subs_int: Option<i64> = task.auto_subtitles_override.map(|b| if b { 1 } else { 0 });
        let request_headers_json = match &task.request_headers {
            Some(map) if !map.is_empty() => Some(serde_json::to_string(map)?),
            _ => None,
        };
        conn.execute(
            r#"
            INSERT INTO downloads (
                id, name, url, save_dir, file_path, total_bytes, downloaded_bytes,
                status, error, connections, supports_range, segments_json,
                source_provider, subtitle_summary, cloud_source_json, created_at, completed_at,
                auto_subtitles_override, extract_summary, priority, queue_order,
                request_headers_json, expected_md5, integrity_status, integrity_digest,
                integrity_error
            )
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21, ?22, ?23, ?24, ?25, ?26)
            ON CONFLICT(id) DO UPDATE SET
                name = excluded.name,
                url = excluded.url,
                save_dir = excluded.save_dir,
                file_path = excluded.file_path,
                total_bytes = excluded.total_bytes,
                downloaded_bytes = excluded.downloaded_bytes,
                status = excluded.status,
                error = excluded.error,
                connections = excluded.connections,
                supports_range = excluded.supports_range,
                segments_json = excluded.segments_json,
                source_provider = excluded.source_provider,
                subtitle_summary = excluded.subtitle_summary,
                cloud_source_json = excluded.cloud_source_json,
                completed_at = excluded.completed_at,
                auto_subtitles_override = excluded.auto_subtitles_override,
                extract_summary = excluded.extract_summary,
                priority = excluded.priority,
                queue_order = excluded.queue_order,
                request_headers_json = excluded.request_headers_json,
                expected_md5 = excluded.expected_md5,
                integrity_status = excluded.integrity_status,
                integrity_digest = excluded.integrity_digest,
                integrity_error = excluded.integrity_error
            "#,
            params![
                task.id,
                task.name,
                task.url,
                task.save_dir,
                task.file_path,
                task.total_bytes as i64,
                task.downloaded_bytes as i64,
                task.status.as_str(),
                task.error,
                task.connections as i64,
                if task.supports_range { 1 } else { 0 },
                segments_json,
                provider_str,
                task.subtitle_summary,
                cloud_source_json,
                task.created_at,
                task.completed_at,
                auto_subs_int,
                task.extract_summary,
                task.priority.as_str(),
                task.queue_order,
                request_headers_json,
                task.expected_md5,
                task.integrity_status,
                task.integrity_digest,
                task.integrity_error,
            ],
        )?;
        Ok(())
    }

    pub fn delete_download(&self, id: &str) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute("DELETE FROM downloads WHERE id = ?1", params![id])?;
        Ok(())
    }

    pub fn clear_completed_downloads(&self) -> Result<usize> {
        let conn = self.conn.lock().unwrap();
        let affected = conn.execute(
            "DELETE FROM downloads WHERE status IN ('completed', 'cancelled')",
            [],
        )?;
        Ok(affected)
    }

    pub fn normalize_interrupted_downloads(&self) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "UPDATE downloads SET status = 'paused' WHERE status IN ('downloading', 'starting', 'queued')",
            [],
        )?;
        // Clear any transient 'verifying' status left behind if the app closed mid-hash
        conn.execute(
            "UPDATE downloads SET integrity_status = NULL WHERE integrity_status = 'verifying'",
            [],
        )?;
        Ok(())
    }

    pub fn now_iso() -> String {
        Utc::now().to_rfc3339()
    }

    // ---- Watch List ----

    pub fn list_watch_items(&self) -> Result<Vec<WatchItem>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            r#"
            SELECT id, query, category, quality_filter, min_seeders, auto_add_cached,
                   enabled, last_checked_at, seen_hashes_json, last_match_title,
                   last_new_count, created_at
            FROM watch_list
            ORDER BY created_at DESC
            "#,
        )?;
        let rows = stmt.query_map([], |row| {
            let cat_str: String = row.get(2)?;
            let cat: SearchCategory =
                serde_json::from_str(&format!("\"{cat_str}\"")).unwrap_or(SearchCategory::All);
            let seen_json: String = row.get(8)?;
            let seen_hashes: Vec<String> = serde_json::from_str(&seen_json).unwrap_or_default();
            Ok(WatchItem {
                id: row.get(0)?,
                query: row.get(1)?,
                category: cat,
                quality_filter: row.get(3)?,
                min_seeders: row.get::<_, i64>(4)?.max(0) as u32,
                auto_add_cached: row.get::<_, i64>(5)? != 0,
                enabled: row.get::<_, i64>(6)? != 0,
                last_checked_at: row.get(7)?,
                seen_hashes,
                last_match_title: row.get(9)?,
                last_new_count: row.get::<_, i64>(10)?.max(0) as usize,
                created_at: row.get(11)?,
            })
        })?;
        let mut list = Vec::new();
        for r in rows {
            list.push(r?);
        }
        Ok(list)
    }

    pub fn upsert_watch_item(&self, item: &WatchItem) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        let cat_str = serde_json::to_string(&item.category)
            .unwrap_or_else(|_| "\"all\"".into())
            .trim_matches('"')
            .to_string();
        let seen_json = serde_json::to_string(&item.seen_hashes)?;
        conn.execute(
            r#"
            INSERT INTO watch_list (
                id, query, category, quality_filter, min_seeders, auto_add_cached,
                enabled, last_checked_at, seen_hashes_json, last_match_title,
                last_new_count, created_at
            )
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)
            ON CONFLICT(id) DO UPDATE SET
                query = excluded.query,
                category = excluded.category,
                quality_filter = excluded.quality_filter,
                min_seeders = excluded.min_seeders,
                auto_add_cached = excluded.auto_add_cached,
                enabled = excluded.enabled,
                last_checked_at = excluded.last_checked_at,
                seen_hashes_json = excluded.seen_hashes_json,
                last_match_title = excluded.last_match_title,
                last_new_count = excluded.last_new_count
            "#,
            params![
                item.id,
                item.query,
                cat_str,
                item.quality_filter,
                item.min_seeders as i64,
                if item.auto_add_cached { 1 } else { 0 },
                if item.enabled { 1 } else { 0 },
                item.last_checked_at,
                seen_json,
                item.last_match_title,
                item.last_new_count as i64,
                item.created_at,
            ],
        )?;
        Ok(())
    }

    pub fn delete_watch_item(&self, id: &str) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute("DELETE FROM watch_list WHERE id = ?1", params![id])?;
        Ok(())
    }
}
