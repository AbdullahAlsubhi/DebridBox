//! Premiumize.me REST v1 provider implementation (clean-room).

use std::collections::HashMap;

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use reqwest::multipart::{Form, Part};
use reqwest::Client;
use serde::Deserialize;

use crate::debrid::{friendly_provider_error, DebridProvider};
use crate::error::{DebridError, Result};
use crate::models::{
    AddTorrentOptions, AddTorrentResult, CloudFile, CloudItem, CloudItemKind, CloudItemStatus,
    DebridProviderKind, TorrentAction, UserAccountInfo,
};

const BASE_URL: &str = "https://www.premiumize.me/api";

pub struct PremiumizeProvider {
    client: Client,
    api_key: String,
}

impl PremiumizeProvider {
    pub fn new(client: Client, api_key: String) -> Self {
        Self {
            client,
            api_key: api_key.trim().to_string(),
        }
    }

    fn err_from_status(status: &str, message: Option<String>) -> DebridError {
        let raw = message.unwrap_or_else(|| format!("Premiumize returned status '{status}'"));
        let lower = raw.to_ascii_lowercase();
        let friendly = friendly_provider_error("Premiumize", &raw);
        if lower.contains("not logged in")
            || lower.contains("apikey")
            || lower.contains("invalid api")
            || lower.contains("auth")
        {
            DebridError::Auth {
                provider: "Premiumize".into(),
                message: friendly,
            }
        } else {
            DebridError::Api {
                provider: "Premiumize".into(),
                message: friendly,
            }
        }
    }

    async fn fetch_folder_files(&self, folder_id: &str) -> Vec<CloudFile> {
        let Ok(resp) = self
            .client
            .get(format!("{BASE_URL}/folder/list"))
            .query(&[("apikey", self.api_key.as_str()), ("id", folder_id)])
            .send()
            .await
        else {
            return Vec::new();
        };
        let Ok(parsed) = resp.json::<PmFolderListResp>().await else {
            return Vec::new();
        };
        if parsed.status != "success" {
            return Vec::new();
        }
        parsed
            .content
            .unwrap_or_default()
            .into_iter()
            .filter(|c| c.kind.as_deref() == Some("file"))
            .map(|c| {
                let name = c.name.unwrap_or_else(|| "file".into());
                let short = name.rsplit('/').next().unwrap_or(&name).to_string();
                CloudFile {
                    id: c.id,
                    name,
                    short_name: short,
                    size: c.size.unwrap_or(0).max(0) as u64,
                    direct_link: c.link,
                    md5: None,
                }
            })
            .collect()
    }

    async fn fetch_single_item(&self, file_id: &str) -> Option<CloudFile> {
        let resp = self
            .client
            .get(format!("{BASE_URL}/item/details"))
            .query(&[("apikey", self.api_key.as_str()), ("id", file_id)])
            .send()
            .await
            .ok()?;
        let parsed = resp.json::<PmItemDetailsResp>().await.ok()?;
        if parsed.status.as_deref() == Some("error") {
            return None;
        }
        let name = parsed.name.unwrap_or_else(|| "file".into());
        let short = name.rsplit('/').next().unwrap_or(&name).to_string();
        Some(CloudFile {
            id: parsed.id.unwrap_or_else(|| file_id.to_string()),
            name,
            short_name: short,
            size: parsed.size.unwrap_or(0).max(0) as u64,
            direct_link: parsed.link,
            md5: None,
        })
    }

    fn map_transfer(&self, account_id: &str, t: PmTransfer) -> CloudItem {
        let raw = t.status.unwrap_or_else(|| "unknown".into());
        let lower = raw.to_ascii_lowercase();
        let download_ready = lower == "finished" || lower == "seeding";
        let status = match lower.as_str() {
            "finished" => CloudItemStatus::Ready,
            "seeding" => CloudItemStatus::Uploading,
            "running" => CloudItemStatus::Downloading,
            "waiting" | "queued" => CloudItemStatus::Queued,
            "error" | "banned" | "timeout" => CloudItemStatus::Error,
            _ => CloudItemStatus::Unknown,
        };
        let progress = (t.progress.unwrap_or(if download_ready { 1.0 } else { 0.0 }) * 100.0)
            .clamp(0.0, 100.0);
        // Encode folder/file pointer so get_item_details & get_download_link stay self-contained
        let encoded_id = if let Some(ref fid) = t.folder_id.filter(|s| !s.is_empty()) {
            format!("{}:folder:{fid}", t.id)
        } else if let Some(ref file_id) = t.file_id.filter(|s| !s.is_empty()) {
            format!("{}:file:{file_id}", t.id)
        } else {
            t.id
        };
        CloudItem {
            id: encoded_id,
            provider: DebridProviderKind::Premiumize,
            account_id: account_id.to_string(),
            kind: CloudItemKind::Torrent,
            name: t.name.unwrap_or_else(|| "Premiumize Transfer".into()),
            hash: None,
            size: 0,
            progress,
            status,
            raw_status: raw,
            download_speed: 0,
            upload_speed: 0,
            seeds: 0,
            peers: 0,
            cached: download_ready,
            download_ready,
            created_at: None,
            files: Vec::new(),
        }
    }
}

#[async_trait]
impl DebridProvider for PremiumizeProvider {
    fn kind(&self) -> DebridProviderKind {
        DebridProviderKind::Premiumize
    }

    async fn get_user_info(&self) -> Result<UserAccountInfo> {
        let resp = self
            .client
            .get(format!("{BASE_URL}/account/info"))
            .query(&[("apikey", self.api_key.as_str())])
            .send()
            .await?;
        let parsed: PmAccountResp = resp.json().await?;
        if parsed.status != "success" {
            return Err(Self::err_from_status(&parsed.status, parsed.message));
        }
        let now_ts = Utc::now().timestamp();
        let premium_until = parsed.premium_until.unwrap_or(0.0) as i64;
        let is_premium = premium_until > now_ts;
        let expires_at = if premium_until > 0 {
            DateTime::<Utc>::from_timestamp(premium_until, 0).map(|d| d.to_rfc3339())
        } else {
            None
        };
        Ok(UserAccountInfo {
            provider: DebridProviderKind::Premiumize,
            username: parsed.customer_id.map(|v| format!("#{v}")),
            email: None,
            plan_name: if is_premium {
                "Premium".into()
            } else {
                "Free".into()
            },
            is_premium,
            expires_at,
            total_downloaded_bytes: None,
        })
    }

    async fn check_cached(&self, hashes: &[String]) -> Result<HashMap<String, bool>> {
        let mut out = HashMap::new();
        for chunk in hashes.chunks(100) {
            let mut params: Vec<(&str, String)> = vec![("apikey", self.api_key.clone())];
            for h in chunk {
                params.push(("items[]", h.trim().to_ascii_lowercase()));
            }
            let Ok(resp) = self
                .client
                .get(format!("{BASE_URL}/cache/check"))
                .query(&params)
                .send()
                .await
            else {
                continue;
            };
            if let Ok(parsed) = resp.json::<PmCacheResp>().await {
                if parsed.status == "success" {
                    if let Some(flags) = parsed.response {
                        for (h, ok) in chunk.iter().zip(flags.into_iter()) {
                            out.insert(h.trim().to_ascii_lowercase(), ok);
                        }
                    }
                }
            }
        }
        Ok(out)
    }

    async fn list_items(&self, account_id: &str) -> Result<Vec<CloudItem>> {
        let resp = self
            .client
            .get(format!("{BASE_URL}/transfer/list"))
            .query(&[("apikey", self.api_key.as_str())])
            .send()
            .await?;
        let parsed: PmTransferListResp = resp.json().await?;
        if parsed.status != "success" {
            return Err(Self::err_from_status(&parsed.status, parsed.message));
        }
        Ok(parsed
            .transfers
            .unwrap_or_default()
            .into_iter()
            .map(|t| self.map_transfer(account_id, t))
            .collect())
    }

    async fn get_item_details(
        &self,
        account_id: &str,
        item_id: &str,
        _kind: CloudItemKind,
    ) -> Result<CloudItem> {
        let items = self.list_items(account_id).await?;
        let transfer_prefix = item_id.split(':').next().unwrap_or(item_id);
        let mut item = items
            .into_iter()
            .find(|i| i.id == item_id || i.id.split(':').next() == Some(transfer_prefix))
            .ok_or_else(|| DebridError::NotFound(format!("Transfer {item_id}")))?;

        let parts: Vec<&str> = item.id.splitn(3, ':').collect();
        if parts.len() == 3 {
            match parts[1] {
                "folder" => {
                    item.files = self.fetch_folder_files(parts[2]).await;
                    item.size = item.files.iter().map(|f| f.size).sum();
                }
                "file" => {
                    if let Some(f) = self.fetch_single_item(parts[2]).await {
                        item.size = f.size;
                        item.files = vec![f];
                    }
                }
                _ => {}
            }
        }
        Ok(item)
    }

    async fn add_magnet(
        &self,
        magnet: &str,
        _options: &AddTorrentOptions,
    ) -> Result<AddTorrentResult> {
        let resp = self
            .client
            .post(format!("{BASE_URL}/transfer/create"))
            .query(&[("apikey", self.api_key.as_str())])
            .form(&[("src", magnet)])
            .send()
            .await?;
        let parsed: PmCreateResp = resp.json().await?;
        if parsed.status != "success" {
            return Err(Self::err_from_status(&parsed.status, parsed.message));
        }
        Ok(AddTorrentResult {
            item_id: parsed.id.unwrap_or_default(),
            name: parsed.name,
            hash: None,
            cached: false,
            message: parsed
                .message
                .unwrap_or_else(|| "Added to Premiumize cloud".into()),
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
            .unwrap_or_else(|_| Part::bytes(Vec::new()));
        let form = Form::new().part("file", part);
        let resp = self
            .client
            .post(format!("{BASE_URL}/transfer/create"))
            .query(&[("apikey", self.api_key.as_str())])
            .multipart(form)
            .send()
            .await?;
        let parsed: PmCreateResp = resp.json().await?;
        if parsed.status != "success" {
            return Err(Self::err_from_status(&parsed.status, parsed.message));
        }
        Ok(AddTorrentResult {
            item_id: parsed.id.unwrap_or_default(),
            name: parsed.name,
            hash: None,
            cached: false,
            message: parsed
                .message
                .unwrap_or_else(|| "Torrent uploaded to Premiumize".into()),
        })
    }

    async fn add_web_link(&self, url: &str) -> Result<AddTorrentResult> {
        let resp = self
            .client
            .post(format!("{BASE_URL}/transfer/directdl"))
            .query(&[("apikey", self.api_key.as_str())])
            .form(&[("src", url)])
            .send()
            .await?;
        let parsed: PmDirectDlResp = resp.json().await?;
        if parsed.status != "success" {
            return Err(Self::err_from_status(&parsed.status, parsed.message));
        }
        let first = parsed.content.unwrap_or_default().into_iter().next();
        if let Some(entry) = first {
            return Ok(AddTorrentResult {
                item_id: entry.link.unwrap_or_default(),
                name: entry.path,
                hash: None,
                cached: true,
                message: "Link unlocked via Premiumize".into(),
            });
        }
        Ok(AddTorrentResult {
            item_id: parsed.location.unwrap_or_default(),
            name: parsed.filename,
            hash: None,
            cached: true,
            message: "Link unlocked via Premiumize".into(),
        })
    }

    async fn get_download_link(
        &self,
        item_id: &str,
        file_id: Option<&str>,
        _kind: CloudItemKind,
        zip: bool,
    ) -> Result<String> {
        let parts: Vec<&str> = item_id.splitn(3, ':').collect();
        if zip {
            let folder_id = if parts.len() == 3 && parts[1] == "folder" {
                Some(parts[2])
            } else {
                None
            };
            if let Some(fid) = folder_id {
                let resp = self
                    .client
                    .post(format!("{BASE_URL}/zip/generate"))
                    .query(&[("apikey", self.api_key.as_str())])
                    .form(&[("folders[]", fid)])
                    .send()
                    .await?;
                let parsed: PmZipResp = resp.json().await?;
                if parsed.status == "success" {
                    if let Some(loc) = parsed.location {
                        return Ok(loc);
                    }
                }
                return Err(Self::err_from_status(&parsed.status, parsed.message));
            }
        }
        let target_file = file_id.or_else(|| {
            if parts.len() == 3 && parts[1] == "file" {
                Some(parts[2])
            } else {
                None
            }
        });
        if let Some(fid) = target_file {
            if let Some(item) = self.fetch_single_item(fid).await {
                if let Some(link) = item.direct_link {
                    return Ok(link);
                }
            }
        }
        Err(DebridError::NotFound(
            "Could not resolve a direct download link for this Premiumize item.".into(),
        ))
    }

    async fn control_item(
        &self,
        item_id: &str,
        _kind: CloudItemKind,
        action: TorrentAction,
    ) -> Result<String> {
        let raw_id = item_id.split(':').next().unwrap_or(item_id);
        match action {
            TorrentAction::Delete => {
                let resp = self
                    .client
                    .post(format!("{BASE_URL}/transfer/delete"))
                    .query(&[("apikey", self.api_key.as_str())])
                    .form(&[("id", raw_id)])
                    .send()
                    .await?;
                let parsed: PmBasicResp = resp.json().await?;
                if parsed.status != "success" {
                    return Err(Self::err_from_status(&parsed.status, parsed.message));
                }
                Ok("Removed from Premiumize transfers".into())
            }
            _ => Err(DebridError::Unsupported(
                "Premiumize only supports deleting transfers from the cloud list.".into(),
            )),
        }
    }
}

#[derive(Deserialize)]
struct PmBasicResp {
    status: String,
    message: Option<String>,
}

#[derive(Deserialize)]
struct PmAccountResp {
    status: String,
    message: Option<String>,
    customer_id: Option<serde_json::Value>,
    premium_until: Option<f64>,
}

#[derive(Deserialize)]
struct PmCacheResp {
    status: String,
    response: Option<Vec<bool>>,
}

#[derive(Deserialize)]
struct PmTransfer {
    id: String,
    name: Option<String>,
    status: Option<String>,
    progress: Option<f64>,
    folder_id: Option<String>,
    file_id: Option<String>,
}

#[derive(Deserialize)]
struct PmTransferListResp {
    status: String,
    message: Option<String>,
    transfers: Option<Vec<PmTransfer>>,
}

#[derive(Deserialize)]
struct PmFolderItem {
    id: String,
    name: Option<String>,
    #[serde(rename = "type")]
    kind: Option<String>,
    size: Option<i64>,
    link: Option<String>,
}

#[derive(Deserialize)]
struct PmFolderListResp {
    status: String,
    content: Option<Vec<PmFolderItem>>,
}

#[derive(Deserialize)]
struct PmItemDetailsResp {
    status: Option<String>,
    id: Option<String>,
    name: Option<String>,
    size: Option<i64>,
    link: Option<String>,
}

#[derive(Deserialize)]
struct PmCreateResp {
    status: String,
    id: Option<String>,
    name: Option<String>,
    message: Option<String>,
}

#[derive(Deserialize)]
struct PmDirectEntry {
    path: Option<String>,
    link: Option<String>,
}

#[derive(Deserialize)]
struct PmDirectDlResp {
    status: String,
    message: Option<String>,
    location: Option<String>,
    filename: Option<String>,
    content: Option<Vec<PmDirectEntry>>,
}

#[derive(Deserialize)]
struct PmZipResp {
    status: String,
    message: Option<String>,
    location: Option<String>,
}
