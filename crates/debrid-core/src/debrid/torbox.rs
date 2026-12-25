use std::collections::HashMap;

use async_trait::async_trait;
use reqwest::multipart::{Form, Part};
use reqwest::Client;
use serde::Deserialize;
use serde_json::Value;

use crate::debrid::DebridProvider;
use crate::error::{DebridError, Result};
use crate::models::{
    AddTorrentOptions, AddTorrentResult, CloudFile, CloudItem, CloudItemKind, CloudItemStatus,
    DebridProviderKind, TorrentAction, UserAccountInfo,
};

const BASE_URL: &str = "https://api.torbox.app/v1/api";

pub struct TorBoxProvider {
    client: Client,
    api_key: String,
}

impl TorBoxProvider {
    pub fn new(client: Client, api_key: String) -> Self {
        Self {
            client,
            api_key: api_key.trim().to_string(),
        }
    }

    fn auth_header(&self) -> String {
        format!("Bearer {}", self.api_key)
    }

    async fn parse_envelope<T: for<'de> Deserialize<'de>>(
        resp: reqwest::Response,
    ) -> Result<TorBoxEnvelope<T>> {
        let status = resp.status();
        let text = resp.text().await?;
        let parsed: std::result::Result<TorBoxEnvelope<T>, _> = serde_json::from_str(&text);
        match parsed {
            Ok(env) => {
                if !env.success {
                    let msg = env
                        .detail
                        .or(env.error)
                        .unwrap_or_else(|| format!("HTTP {}", status.as_u16()));
                    if status.as_u16() == 401 || status.as_u16() == 403 {
                        return Err(DebridError::Auth {
                            provider: "TorBox".to_string(),
                            message: msg,
                        });
                    }
                    return Err(DebridError::Api {
                        provider: "TorBox".to_string(),
                        message: msg,
                    });
                }
                Ok(env)
            }
            Err(_) => {
                if status.as_u16() == 401 || status.as_u16() == 403 {
                    return Err(DebridError::Auth {
                        provider: "TorBox".to_string(),
                        message: format!("Invalid TorBox API key (HTTP {})", status.as_u16()),
                    });
                }
                Err(DebridError::Api {
                    provider: "TorBox".to_string(),
                    message: format!(
                        "Unexpected TorBox response (HTTP {}): {}",
                        status.as_u16(),
                        text.chars().take(240).collect::<String>()
                    ),
                })
            }
        }
    }

    fn map_torrent(&self, account_id: &str, t: TbTorrentItem) -> CloudItem {
        let raw_status = t.download_state.clone().unwrap_or_else(|| "unknown".into());
        let lower = raw_status.to_lowercase();
        let download_ready = t.download_present.unwrap_or(false)
            || t.download_finished.unwrap_or(false)
            || t.cached.unwrap_or(false);

        let status = if lower.contains("error") || lower.contains("fail") {
            CloudItemStatus::Error
        } else if lower.contains("pause") {
            CloudItemStatus::Paused
        } else if lower.contains("queue") {
            CloudItemStatus::Queued
        } else if t.cached.unwrap_or(false) && download_ready {
            CloudItemStatus::Cached
        } else if download_ready || lower.contains("complete") || lower.contains("ready") {
            CloudItemStatus::Ready
        } else if lower.contains("upload") || lower.contains("seed") {
            CloudItemStatus::Uploading
        } else if lower.contains("download") || lower.contains("meta") || lower.contains("check") {
            CloudItemStatus::Downloading
        } else {
            CloudItemStatus::Unknown
        };

        let progress_raw = t.progress.unwrap_or(0.0);
        let progress = if progress_raw <= 1.0 && (progress_raw > 0.0 || !download_ready) {
            (progress_raw * 100.0).clamp(0.0, 100.0)
        } else if download_ready && progress_raw == 0.0 {
            100.0
        } else {
            progress_raw.clamp(0.0, 100.0)
        };

        let files = t
            .files
            .unwrap_or_default()
            .into_iter()
            .map(|f| {
                let short = f
                    .short_name
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| {
                        f.name
                            .rsplit(['/', '\\'])
                            .next()
                            .unwrap_or(&f.name)
                            .to_string()
                    });
                CloudFile {
                    id: f.id.to_string(),
                    name: f.name,
                    short_name: short,
                    size: f.size.max(0) as u64,
                    direct_link: None,
                    md5: f
                        .md5
                        .map(|m| m.trim().to_ascii_lowercase())
                        .filter(|m| !m.is_empty()),
                }
            })
            .collect();

        CloudItem {
            id: t.id.to_string(),
            provider: DebridProviderKind::TorBox,
            account_id: account_id.to_string(),
            kind: CloudItemKind::Torrent,
            name: t.name.unwrap_or_else(|| format!("Torrent #{}", t.id)),
            hash: t.hash.map(|h| h.to_lowercase()),
            size: t.size.unwrap_or(0).max(0) as u64,
            progress,
            status,
            raw_status,
            download_speed: t.download_speed.unwrap_or(0).max(0) as u64,
            upload_speed: t.upload_speed.unwrap_or(0).max(0) as u64,
            seeds: t.seeds.unwrap_or(0).max(0) as u32,
            peers: t.peers.unwrap_or(0).max(0) as u32,
            cached: t.cached.unwrap_or(false),
            download_ready,
            created_at: t.created_at,
            files,
        }
    }

    fn map_webdl(&self, account_id: &str, w: TbWebItem) -> CloudItem {
        let raw_status = w.download_state.clone().unwrap_or_else(|| "unknown".into());
        let download_ready =
            w.download_present.unwrap_or(false) || w.download_finished.unwrap_or(false);
        let status = if download_ready {
            if w.cached.unwrap_or(false) {
                CloudItemStatus::Cached
            } else {
                CloudItemStatus::Ready
            }
        } else if raw_status.to_lowercase().contains("error") {
            CloudItemStatus::Error
        } else {
            CloudItemStatus::Downloading
        };

        let progress_raw = w.progress.unwrap_or(0.0);
        let progress = if progress_raw <= 1.0 && (progress_raw > 0.0 || !download_ready) {
            (progress_raw * 100.0).clamp(0.0, 100.0)
        } else if download_ready {
            100.0
        } else {
            progress_raw.clamp(0.0, 100.0)
        };

        let files = w
            .files
            .unwrap_or_default()
            .into_iter()
            .map(|f| {
                let short = f
                    .short_name
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| {
                        f.name
                            .rsplit(['/', '\\'])
                            .next()
                            .unwrap_or(&f.name)
                            .to_string()
                    });
                CloudFile {
                    id: f.id.to_string(),
                    name: f.name,
                    short_name: short,
                    size: f.size.max(0) as u64,
                    direct_link: None,
                    md5: f
                        .md5
                        .map(|m| m.trim().to_ascii_lowercase())
                        .filter(|m| !m.is_empty()),
                }
            })
            .collect();

        CloudItem {
            id: w.id.to_string(),
            provider: DebridProviderKind::TorBox,
            account_id: account_id.to_string(),
            kind: CloudItemKind::WebDownload,
            name: w.name.unwrap_or_else(|| format!("WebDL #{}", w.id)),
            hash: w.hash,
            size: w.size.unwrap_or(0).max(0) as u64,
            progress,
            status,
            raw_status,
            download_speed: w.download_speed.unwrap_or(0).max(0) as u64,
            upload_speed: 0,
            seeds: 0,
            peers: 0,
            cached: w.cached.unwrap_or(false),
            download_ready,
            created_at: w.created_at,
            files,
        }
    }
}

#[async_trait]
impl DebridProvider for TorBoxProvider {
    fn kind(&self) -> DebridProviderKind {
        DebridProviderKind::TorBox
    }

    async fn get_user_info(&self) -> Result<UserAccountInfo> {
        let resp = self
            .client
            .get(format!("{BASE_URL}/user/me"))
            .header("Authorization", self.auth_header())
            .send()
            .await?;

        let env: TorBoxEnvelope<TbUserData> = Self::parse_envelope(resp).await?;
        let data = env.data.ok_or_else(|| DebridError::Api {
            provider: "TorBox".into(),
            message: "Empty user data".into(),
        })?;

        let plan_name = match data.plan.unwrap_or(0) {
            0 => "Free",
            1 => "Essential",
            2 => "Pro",
            3 => "Standard",
            _ => "Premium",
        }
        .to_string();

        let is_premium = data.is_subscribed.unwrap_or(false) || data.plan.unwrap_or(0) > 0;

        Ok(UserAccountInfo {
            provider: DebridProviderKind::TorBox,
            username: data.email.clone(),
            email: data.email,
            plan_name,
            is_premium,
            expires_at: data.premium_expires_at,
            total_downloaded_bytes: data.total_bytes_downloaded.map(|b| b.max(0) as u64),
        })
    }

    async fn check_cached(&self, hashes: &[String]) -> Result<HashMap<String, bool>> {
        let mut result = HashMap::new();
        if hashes.is_empty() {
            return Ok(result);
        }

        let normalized: Vec<String> = hashes
            .iter()
            .map(|h| h.trim().to_lowercase())
            .filter(|h| !h.is_empty())
            .collect();

        for h in &normalized {
            result.insert(h.clone(), false);
        }

        for chunk in normalized.chunks(100) {
            let body = serde_json::json!({ "hashes": chunk });
            let resp = self
                .client
                .post(format!("{BASE_URL}/torrents/checkcached?format=list"))
                .header("Authorization", self.auth_header())
                .json(&body)
                .send()
                .await?;

            let env: TorBoxEnvelope<Value> = Self::parse_envelope(resp).await?;
            if let Some(data) = env.data {
                match data {
                    Value::Array(items) => {
                        for item in items {
                            if let Some(h) = item.get("hash").and_then(|v| v.as_str()) {
                                result.insert(h.to_lowercase(), true);
                            }
                        }
                    }
                    Value::Object(map) => {
                        for (k, v) in map {
                            if !v.is_null() {
                                result.insert(k.to_lowercase(), true);
                            }
                        }
                    }
                    _ => {}
                }
            }
        }

        Ok(result)
    }

    async fn list_items(&self, account_id: &str) -> Result<Vec<CloudItem>> {
        let torrents_fut = self
            .client
            .get(format!("{BASE_URL}/torrents/mylist?bypass_cache=true"))
            .header("Authorization", self.auth_header())
            .send();

        let webdl_fut = self
            .client
            .get(format!("{BASE_URL}/webdl/mylist?bypass_cache=true"))
            .header("Authorization", self.auth_header())
            .send();

        let (t_res, w_res) = tokio::join!(torrents_fut, webdl_fut);

        let mut items = Vec::new();

        let t_env: TorBoxEnvelope<Vec<TbTorrentItem>> = Self::parse_envelope(t_res?).await?;
        if let Some(list) = t_env.data {
            for t in list {
                items.push(self.map_torrent(account_id, t));
            }
        }

        if let Ok(w_resp) = w_res {
            if let Ok(w_env) = Self::parse_envelope::<Vec<TbWebItem>>(w_resp).await {
                if let Some(list) = w_env.data {
                    for w in list {
                        items.push(self.map_webdl(account_id, w));
                    }
                }
            }
        }

        items.sort_by(|a, b| b.created_at.cmp(&a.created_at));
        Ok(items)
    }

    async fn get_item_details(
        &self,
        account_id: &str,
        item_id: &str,
        kind: CloudItemKind,
    ) -> Result<CloudItem> {
        let endpoint = match kind {
            CloudItemKind::WebDownload => {
                format!("{BASE_URL}/webdl/mylist?id={item_id}&bypass_cache=true")
            }
            _ => format!("{BASE_URL}/torrents/mylist?id={item_id}&bypass_cache=true"),
        };

        let resp = self
            .client
            .get(endpoint)
            .header("Authorization", self.auth_header())
            .send()
            .await?;

        match kind {
            CloudItemKind::WebDownload => {
                let env: TorBoxEnvelope<Value> = Self::parse_envelope(resp).await?;
                let data = env.data.ok_or_else(|| DebridError::NotFound(item_id.into()))?;
                if let Ok(item) = serde_json::from_value::<TbWebItem>(data.clone()) {
                    return Ok(self.map_webdl(account_id, item));
                }
                if let Ok(list) = serde_json::from_value::<Vec<TbWebItem>>(data) {
                    if let Some(first) = list.into_iter().next() {
                        return Ok(self.map_webdl(account_id, first));
                    }
                }
                Err(DebridError::NotFound(format!("Web download {item_id}")))
            }
            _ => {
                let env: TorBoxEnvelope<Value> = Self::parse_envelope(resp).await?;
                let data = env.data.ok_or_else(|| DebridError::NotFound(item_id.into()))?;
                if let Ok(item) = serde_json::from_value::<TbTorrentItem>(data.clone()) {
                    return Ok(self.map_torrent(account_id, item));
                }
                if let Ok(list) = serde_json::from_value::<Vec<TbTorrentItem>>(data) {
                    if let Some(first) = list.into_iter().next() {
                        return Ok(self.map_torrent(account_id, first));
                    }
                }
                Err(DebridError::NotFound(format!("Torrent {item_id}")))
            }
        }
    }

    async fn add_magnet(
        &self,
        magnet: &str,
        options: &AddTorrentOptions,
    ) -> Result<AddTorrentResult> {
        let mut form = Form::new()
            .text("magnet", magnet.trim().to_string())
            .text("seed", options.seed_preference.clamp(1, 3).to_string())
            .text("allow_zip", "true");

        if options.add_only_if_cached {
            form = form.text("add_only_if_cached", "true");
        }
        if options.as_queued {
            form = form.text("as_queued", "true");
        }
        if let Some(name) = &options.custom_name {
            if !name.trim().is_empty() {
                form = form.text("name", name.trim().to_string());
            }
        }

        let resp = self
            .client
            .post(format!("{BASE_URL}/torrents/createtorrent"))
            .header("Authorization", self.auth_header())
            .multipart(form)
            .send()
            .await?;

        let env: TorBoxEnvelope<TbCreateTorrentData> = Self::parse_envelope(resp).await?;
        let detail = env.detail.unwrap_or_else(|| "Torrent added to TorBox".into());
        let data = env.data.unwrap_or_default();
        let cached = detail.to_lowercase().contains("cached");
        let item_id = data
            .torrent_id
            .or(data.queued_id)
            .map(|i| i.to_string())
            .unwrap_or_default();

        Ok(AddTorrentResult {
            item_id,
            name: data.name,
            hash: data.hash,
            cached,
            message: detail,
        })
    }

    async fn add_torrent_bytes(
        &self,
        file_name: &str,
        bytes: Vec<u8>,
        options: &AddTorrentOptions,
    ) -> Result<AddTorrentResult> {
        let part = Part::bytes(bytes)
            .file_name(file_name.to_string())
            .mime_str("application/x-bittorrent")
            .map_err(|e| DebridError::Other(e.to_string()))?;

        let mut form = Form::new()
            .part("file", part)
            .text("seed", options.seed_preference.clamp(1, 3).to_string())
            .text("allow_zip", "true");

        if options.add_only_if_cached {
            form = form.text("add_only_if_cached", "true");
        }
        if options.as_queued {
            form = form.text("as_queued", "true");
        }

        let resp = self
            .client
            .post(format!("{BASE_URL}/torrents/createtorrent"))
            .header("Authorization", self.auth_header())
            .multipart(form)
            .send()
            .await?;

        let env: TorBoxEnvelope<TbCreateTorrentData> = Self::parse_envelope(resp).await?;
        let detail = env.detail.unwrap_or_else(|| "Torrent file uploaded to TorBox".into());
        let data = env.data.unwrap_or_default();
        let cached = detail.to_lowercase().contains("cached");
        let item_id = data
            .torrent_id
            .or(data.queued_id)
            .map(|i| i.to_string())
            .unwrap_or_default();

        Ok(AddTorrentResult {
            item_id,
            name: data.name,
            hash: data.hash,
            cached,
            message: detail,
        })
    }

    async fn add_web_link(&self, url: &str) -> Result<AddTorrentResult> {
        let form = Form::new().text("link", url.trim().to_string());
        let resp = self
            .client
            .post(format!("{BASE_URL}/webdl/createwebdownload"))
            .header("Authorization", self.auth_header())
            .multipart(form)
            .send()
            .await?;

        let env: TorBoxEnvelope<TbCreateWebData> = Self::parse_envelope(resp).await?;
        let detail = env.detail.unwrap_or_else(|| "Web download added to TorBox".into());
        let data = env.data.unwrap_or_default();
        let item_id = data.webdownload_id.map(|i| i.to_string()).unwrap_or_default();

        Ok(AddTorrentResult {
            item_id,
            name: data.name,
            hash: data.hash,
            cached: detail.to_lowercase().contains("cached"),
            message: detail,
        })
    }

    async fn get_download_link(
        &self,
        item_id: &str,
        file_id: Option<&str>,
        kind: CloudItemKind,
        zip: bool,
    ) -> Result<String> {
        let mut query: Vec<(&str, String)> = vec![("token", self.api_key.clone())];
        let endpoint = match kind {
            CloudItemKind::WebDownload => {
                query.push(("web_id", item_id.to_string()));
                if zip || file_id.is_none() {
                    query.push(("zip_link", "true".to_string()));
                } else if let Some(fid) = file_id {
                    query.push(("file_id", fid.to_string()));
                }
                format!("{BASE_URL}/webdl/requestdl")
            }
            _ => {
                query.push(("torrent_id", item_id.to_string()));
                if zip || file_id.is_none() {
                    query.push(("zip_link", "true".to_string()));
                } else if let Some(fid) = file_id {
                    query.push(("file_id", fid.to_string()));
                }
                format!("{BASE_URL}/torrents/requestdl")
            }
        };

        let resp = self
            .client
            .get(endpoint)
            .header("Authorization", self.auth_header())
            .query(&query)
            .send()
            .await?;

        let env: TorBoxEnvelope<String> = Self::parse_envelope(resp).await?;
        env.data.ok_or_else(|| DebridError::Api {
            provider: "TorBox".into(),
            message: "No download URL returned".into(),
        })
    }

    async fn control_item(
        &self,
        item_id: &str,
        kind: CloudItemKind,
        action: TorrentAction,
    ) -> Result<String> {
        let numeric_id: i64 = item_id
            .parse()
            .map_err(|_| DebridError::InvalidInput(format!("Invalid TorBox ID: {item_id}")))?;

        match kind {
            CloudItemKind::WebDownload => {
                if action != TorrentAction::Delete {
                    return Err(DebridError::Unsupported(
                        "Only delete is supported for TorBox web downloads".into(),
                    ));
                }
                let body = serde_json::json!({
                    "webdl_id": numeric_id,
                    "operation": "delete",
                });
                let resp = self
                    .client
                    .post(format!("{BASE_URL}/webdl/controlwebdownload"))
                    .header("Authorization", self.auth_header())
                    .json(&body)
                    .send()
                    .await?;
                let env: TorBoxEnvelope<Value> = Self::parse_envelope(resp).await?;
                Ok(env.detail.unwrap_or_else(|| "Deleted web download".into()))
            }
            _ => {
                let operation = match action {
                    TorrentAction::Delete => "delete",
                    TorrentAction::Pause => "pause",
                    TorrentAction::Resume => "resume",
                    TorrentAction::Reannounce => "reannounce",
                };
                let body = serde_json::json!({
                    "torrent_id": numeric_id,
                    "operation": operation,
                });
                let resp = self
                    .client
                    .post(format!("{BASE_URL}/torrents/controltorrent"))
                    .header("Authorization", self.auth_header())
                    .json(&body)
                    .send()
                    .await?;
                let env: TorBoxEnvelope<Value> = Self::parse_envelope(resp).await?;
                Ok(env
                    .detail
                    .unwrap_or_else(|| format!("Performed '{operation}' on torrent")))
            }
        }
    }
}

#[derive(Debug, Deserialize)]
struct TorBoxEnvelope<T> {
    success: bool,
    error: Option<String>,
    detail: Option<String>,
    data: Option<T>,
}

#[derive(Debug, Deserialize)]
struct TbUserData {
    email: Option<String>,
    plan: Option<i64>,
    is_subscribed: Option<bool>,
    premium_expires_at: Option<String>,
    total_bytes_downloaded: Option<i64>,
}

#[derive(Debug, Deserialize)]
struct TbFileItem {
    id: i64,
    name: String,
    size: i64,
    short_name: Option<String>,
    #[serde(default)]
    md5: Option<String>,
}

#[derive(Debug, Deserialize)]
struct TbTorrentItem {
    id: i64,
    hash: Option<String>,
    name: Option<String>,
    size: Option<i64>,
    created_at: Option<String>,
    download_state: Option<String>,
    seeds: Option<i64>,
    peers: Option<i64>,
    progress: Option<f64>,
    download_speed: Option<i64>,
    upload_speed: Option<i64>,
    download_present: Option<bool>,
    download_finished: Option<bool>,
    cached: Option<bool>,
    files: Option<Vec<TbFileItem>>,
}

#[derive(Debug, Deserialize)]
struct TbWebItem {
    id: i64,
    hash: Option<String>,
    name: Option<String>,
    size: Option<i64>,
    created_at: Option<String>,
    download_state: Option<String>,
    progress: Option<f64>,
    download_speed: Option<i64>,
    download_present: Option<bool>,
    download_finished: Option<bool>,
    cached: Option<bool>,
    files: Option<Vec<TbFileItem>>,
}

#[derive(Debug, Default, Deserialize)]
struct TbCreateTorrentData {
    torrent_id: Option<i64>,
    queued_id: Option<i64>,
    hash: Option<String>,
    name: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
struct TbCreateWebData {
    webdownload_id: Option<i64>,
    hash: Option<String>,
    name: Option<String>,
}
