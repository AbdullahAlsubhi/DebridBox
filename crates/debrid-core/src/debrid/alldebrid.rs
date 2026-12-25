use std::collections::HashMap;

use async_trait::async_trait;
use chrono::{DateTime, Utc};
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

const BASE_V4: &str = "https://api.alldebrid.com/v4";
const BASE_V41: &str = "https://api.alldebrid.com/v4.1";

pub struct AllDebridProvider {
    client: Client,
    api_key: String,
}

impl AllDebridProvider {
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
    ) -> Result<T> {
        let status = resp.status();
        let text = resp.text().await?;
        let env: AdEnvelope<T> = serde_json::from_str(&text).map_err(|_| DebridError::Api {
            provider: "AllDebrid".into(),
            message: format!("Invalid response (HTTP {})", status.as_u16()),
        })?;
        if env.status != "success" {
            let err_msg = env
                .error
                .map(|e| format!("{}: {}", e.code, e.message))
                .unwrap_or_else(|| "AllDebrid request failed".into());
            if err_msg.contains("AUTH_") {
                return Err(DebridError::Auth {
                    provider: "AllDebrid".into(),
                    message: err_msg,
                });
            }
            return Err(DebridError::Api {
                provider: "AllDebrid".into(),
                message: err_msg,
            });
        }
        env.data.ok_or_else(|| DebridError::Api {
            provider: "AllDebrid".into(),
            message: "Empty data from AllDebrid".into(),
        })
    }

    fn flatten_files(nodes: &[Value], prefix: &str, out: &mut Vec<CloudFile>) {
        for node in nodes {
            let name = node
                .get("n")
                .and_then(|v| v.as_str())
                .unwrap_or("file")
                .to_string();
            let full = if prefix.is_empty() {
                name.clone()
            } else {
                format!("{prefix}/{name}")
            };
            if let Some(children) = node.get("e").and_then(|v| v.as_array()) {
                Self::flatten_files(children, &full, out);
            } else if let Some(link) = node.get("l").and_then(|v| v.as_str()) {
                let size = node.get("s").and_then(|v| v.as_u64()).unwrap_or(0);
                out.push(CloudFile {
                    id: link.to_string(),
                    name: full,
                    short_name: name,
                    size,
                    direct_link: Some(link.to_string()),
                    md5: None,
                });
            }
        }
    }

    fn map_magnet(account_id: &str, m: AdMagnetItem) -> CloudItem {
        let (status, ready) = match m.status_code {
            4 => (CloudItemStatus::Ready, true),
            0 => (CloudItemStatus::Queued, false),
            1 => (CloudItemStatus::Downloading, false),
            2 | 3 => (CloudItemStatus::Uploading, false),
            _ => (CloudItemStatus::Error, false),
        };

        let progress = if ready {
            100.0
        } else if m.size > 0 {
            ((m.downloaded as f64 / m.size as f64) * 100.0).clamp(0.0, 100.0)
        } else {
            0.0
        };

        let mut files = Vec::new();
        if let Some(arr) = m.files.as_ref().and_then(|v| v.as_array()) {
            Self::flatten_files(arr, "", &mut files);
        }

        let created_at = DateTime::<Utc>::from_timestamp(m.upload_date, 0).map(|d| d.to_rfc3339());

        CloudItem {
            id: m.id.to_string(),
            provider: DebridProviderKind::AllDebrid,
            account_id: account_id.to_string(),
            kind: CloudItemKind::Torrent,
            name: m.filename,
            hash: Some(m.hash.to_lowercase()),
            size: m.size,
            progress,
            status,
            raw_status: m.status,
            download_speed: m.download_speed.unwrap_or(0),
            upload_speed: m.upload_speed.unwrap_or(0),
            seeds: m.seeders.unwrap_or(0),
            peers: 0,
            cached: ready,
            download_ready: ready,
            created_at,
            files,
        }
    }

    async fn unlock_link(&self, link: &str) -> Result<AdUnlockLink> {
        let resp = self
            .client
            .post(format!("{BASE_V4}/link/unlock"))
            .header("Authorization", self.auth_header())
            .form(&[("link", link)])
            .send()
            .await?;
        let data: AdUnlockData = Self::parse_envelope(resp).await?;
        Ok(AdUnlockLink {
            link: data.link,
            filename: data.filename,
        })
    }
}

#[async_trait]
impl DebridProvider for AllDebridProvider {
    fn kind(&self) -> DebridProviderKind {
        DebridProviderKind::AllDebrid
    }

    async fn get_user_info(&self) -> Result<UserAccountInfo> {
        let resp = self
            .client
            .get(format!("{BASE_V4}/user"))
            .header("Authorization", self.auth_header())
            .send()
            .await?;
        let data: AdUserWrapper = Self::parse_envelope(resp).await?;
        let u = data.user;
        let expires_at = u
            .premium_until
            .and_then(|ts| DateTime::<Utc>::from_timestamp(ts, 0))
            .map(|d| d.to_rfc3339());

        Ok(UserAccountInfo {
            provider: DebridProviderKind::AllDebrid,
            username: Some(u.username),
            email: u.email,
            plan_name: if u.is_premium {
                "Premium".into()
            } else {
                "Free".into()
            },
            is_premium: u.is_premium,
            expires_at,
            total_downloaded_bytes: None,
        })
    }

    async fn check_cached(&self, _hashes: &[String]) -> Result<HashMap<String, bool>> {
        Ok(HashMap::new())
    }

    async fn list_items(&self, account_id: &str) -> Result<Vec<CloudItem>> {
        let resp = self
            .client
            .get(format!("{BASE_V41}/magnet/status"))
            .header("Authorization", self.auth_header())
            .send()
            .await?;
        let data: AdMagnetStatusList = Self::parse_envelope(resp).await?;
        let mut items: Vec<CloudItem> = data
            .magnets
            .into_iter()
            .map(|m| Self::map_magnet(account_id, m))
            .collect();
        items.sort_by(|a, b| b.created_at.cmp(&a.created_at));
        Ok(items)
    }

    async fn get_item_details(
        &self,
        account_id: &str,
        item_id: &str,
        _kind: CloudItemKind,
    ) -> Result<CloudItem> {
        let resp = self
            .client
            .get(format!("{BASE_V41}/magnet/status?id={item_id}"))
            .header("Authorization", self.auth_header())
            .send()
            .await?;
        let data: AdMagnetStatusSingle = Self::parse_envelope(resp).await?;
        Ok(Self::map_magnet(account_id, data.magnets))
    }

    async fn add_magnet(
        &self,
        magnet: &str,
        _options: &AddTorrentOptions,
    ) -> Result<AddTorrentResult> {
        let resp = self
            .client
            .post(format!("{BASE_V4}/magnet/upload"))
            .header("Authorization", self.auth_header())
            .form(&[("magnets[]", magnet.trim())])
            .send()
            .await?;
        let data: AdUploadResp = Self::parse_envelope(resp).await?;
        let first = data
            .magnets
            .into_iter()
            .next()
            .ok_or_else(|| DebridError::Api {
                provider: "AllDebrid".into(),
                message: "No magnet result returned".into(),
            })?;
        Ok(AddTorrentResult {
            item_id: first.id.unwrap_or_default().to_string(),
            name: first.name,
            hash: first.hash,
            cached: first.ready.unwrap_or(false),
            message: if first.ready.unwrap_or(false) {
                "Cached and ready on AllDebrid!".into()
            } else {
                "Magnet added to AllDebrid".into()
            },
        })
    }

    async fn add_torrent_bytes(
        &self,
        file_name: &str,
        bytes: Vec<u8>,
        _options: &AddTorrentOptions,
    ) -> Result<AddTorrentResult> {
        let part = Part::bytes(bytes)
            .file_name(file_name.to_string())
            .mime_str("application/x-bittorrent")
            .map_err(|e| DebridError::Other(e.to_string()))?;
        let form = Form::new().part("files[]", part);
        let resp = self
            .client
            .post(format!("{BASE_V4}/magnet/upload/file"))
            .header("Authorization", self.auth_header())
            .multipart(form)
            .send()
            .await?;
        let data: AdUploadFilesResp = Self::parse_envelope(resp).await?;
        let first = data
            .files
            .into_iter()
            .next()
            .ok_or_else(|| DebridError::Api {
                provider: "AllDebrid".into(),
                message: "No file upload result returned".into(),
            })?;
        Ok(AddTorrentResult {
            item_id: first.id.unwrap_or_default().to_string(),
            name: first.name,
            hash: first.hash,
            cached: first.ready.unwrap_or(false),
            message: "Torrent file uploaded to AllDebrid".into(),
        })
    }

    async fn add_web_link(&self, url: &str) -> Result<AddTorrentResult> {
        let unlocked = self.unlock_link(url.trim()).await?;
        Ok(AddTorrentResult {
            item_id: unlocked.link,
            name: unlocked.filename,
            hash: None,
            cached: true,
            message: "Link unlocked via AllDebrid".into(),
        })
    }

    async fn get_download_link(
        &self,
        item_id: &str,
        file_id: Option<&str>,
        _kind: CloudItemKind,
        _zip: bool,
    ) -> Result<String> {
        if let Some(link) = file_id {
            if link.starts_with("http://") || link.starts_with("https://") {
                let unlocked = self.unlock_link(link).await?;
                return Ok(unlocked.link);
            }
        }
        let details = self
            .get_item_details("", item_id, CloudItemKind::Torrent)
            .await?;
        let first = details
            .files
            .first()
            .and_then(|f| f.direct_link.as_deref())
            .ok_or_else(|| DebridError::NotFound("No downloadable links ready yet".into()))?;
        let unlocked = self.unlock_link(first).await?;
        Ok(unlocked.link)
    }

    async fn control_item(
        &self,
        item_id: &str,
        _kind: CloudItemKind,
        action: TorrentAction,
    ) -> Result<String> {
        match action {
            TorrentAction::Delete => {
                let resp = self
                    .client
                    .get(format!("{BASE_V4}/magnet/delete?id={item_id}"))
                    .header("Authorization", self.auth_header())
                    .send()
                    .await?;
                let _: Value = Self::parse_envelope(resp).await?;
                Ok("Deleted from AllDebrid".into())
            }
            _ => Err(DebridError::Unsupported(
                "AllDebrid only supports deleting magnets".into(),
            )),
        }
    }
}

#[derive(Debug, Deserialize)]
struct AdEnvelope<T> {
    status: String,
    data: Option<T>,
    error: Option<AdError>,
}

#[derive(Debug, Deserialize)]
struct AdError {
    code: String,
    message: String,
}

#[derive(Debug, Deserialize)]
struct AdUserWrapper {
    user: AdUser,
}

#[derive(Debug, Deserialize)]
struct AdUser {
    username: String,
    email: Option<String>,
    #[serde(rename = "isPremium", default)]
    is_premium: bool,
    #[serde(rename = "premiumUntil")]
    premium_until: Option<i64>,
}

#[derive(Debug, Deserialize)]
struct AdMagnetStatusList {
    #[serde(default)]
    magnets: Vec<AdMagnetItem>,
}

#[derive(Debug, Deserialize)]
struct AdMagnetStatusSingle {
    magnets: AdMagnetItem,
}

#[derive(Debug, Deserialize)]
struct AdMagnetItem {
    id: i64,
    filename: String,
    #[serde(default)]
    size: u64,
    #[serde(default)]
    hash: String,
    #[serde(default)]
    status: String,
    #[serde(rename = "statusCode", default)]
    status_code: i32,
    #[serde(default)]
    downloaded: u64,
    #[serde(rename = "downloadSpeed")]
    download_speed: Option<u64>,
    #[serde(rename = "uploadSpeed")]
    upload_speed: Option<u64>,
    seeders: Option<u32>,
    #[serde(rename = "uploadDate", default)]
    upload_date: i64,
    files: Option<Value>,
}

#[derive(Debug, Deserialize)]
struct AdUploadResp {
    #[serde(default)]
    magnets: Vec<AdUploadedItem>,
}

#[derive(Debug, Deserialize)]
struct AdUploadFilesResp {
    #[serde(default)]
    files: Vec<AdUploadedItem>,
}

#[derive(Debug, Deserialize)]
struct AdUploadedItem {
    id: Option<i64>,
    name: Option<String>,
    hash: Option<String>,
    ready: Option<bool>,
}

#[derive(Debug, Deserialize)]
struct AdUnlockData {
    link: String,
    filename: Option<String>,
}

struct AdUnlockLink {
    link: String,
    filename: Option<String>,
}
