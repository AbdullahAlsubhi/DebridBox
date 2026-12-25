use std::collections::HashMap;

use async_trait::async_trait;
use reqwest::Client;
use serde::Deserialize;

use crate::debrid::DebridProvider;
use crate::error::{DebridError, Result};
use crate::models::{
    AddTorrentOptions, AddTorrentResult, CloudFile, CloudItem, CloudItemKind, CloudItemStatus,
    DebridProviderKind, TorrentAction, UserAccountInfo,
};

const BASE_URL: &str = "https://api.real-debrid.com/rest/1.0";

pub struct RealDebridProvider {
    client: Client,
    api_key: String,
}

impl RealDebridProvider {
    pub fn new(client: Client, api_key: String) -> Self {
        Self {
            client,
            api_key: api_key.trim().to_string(),
        }
    }

    fn auth_header(&self) -> String {
        format!("Bearer {}", self.api_key)
    }

    async fn check_status(resp: reqwest::Response) -> Result<reqwest::Response> {
        let status = resp.status();
        if status.is_success() {
            return Ok(resp);
        }
        let body = resp.text().await.unwrap_or_default();
        let msg = serde_json::from_str::<RdErrorBody>(&body)
            .map(|e| e.error)
            .unwrap_or_else(|_| format!("HTTP {}: {}", status.as_u16(), body));
        if status.as_u16() == 401 || status.as_u16() == 403 {
            return Err(DebridError::Auth {
                provider: "Real-Debrid".into(),
                message: msg,
            });
        }
        Err(DebridError::Api {
            provider: "Real-Debrid".into(),
            message: msg,
        })
    }

    async fn unrestrict_link(&self, link: &str) -> Result<RdUnrestrictResp> {
        let resp = self
            .client
            .post(format!("{BASE_URL}/unrestrict/link"))
            .header("Authorization", self.auth_header())
            .form(&[("link", link)])
            .send()
            .await?;
        let resp = Self::check_status(resp).await?;
        Ok(resp.json().await?)
    }

    async fn select_all_files(&self, torrent_id: &str) -> Result<()> {
        let resp = self
            .client
            .post(format!("{BASE_URL}/torrents/selectFiles/{torrent_id}"))
            .header("Authorization", self.auth_header())
            .form(&[("files", "all")])
            .send()
            .await?;
        Self::check_status(resp).await?;
        Ok(())
    }

    fn map_status(raw: &str) -> (CloudItemStatus, bool) {
        match raw {
            "downloaded" => (CloudItemStatus::Ready, true),
            "downloading" | "magnet_conversion" | "compressing" | "uploading" => {
                (CloudItemStatus::Downloading, false)
            }
            "queued" => (CloudItemStatus::Queued, false),
            "waiting_files_selection" => (CloudItemStatus::WaitingSelection, false),
            "error" | "magnet_error" | "virus" | "dead" => (CloudItemStatus::Error, false),
            _ => (CloudItemStatus::Unknown, false),
        }
    }

    fn map_torrent_summary(account_id: &str, t: RdTorrentListItem) -> CloudItem {
        let (status, ready) = Self::map_status(&t.status);
        let files: Vec<CloudFile> = t
            .links
            .iter()
            .enumerate()
            .map(|(idx, link)| CloudFile {
                id: link.clone(),
                name: if t.links.len() == 1 {
                    t.filename.clone()
                } else {
                    format!("{} — File {}", t.filename, idx + 1)
                },
                short_name: if t.links.len() == 1 {
                    t.filename.clone()
                } else {
                    format!("File #{}", idx + 1)
                },
                size: if t.links.len() == 1 { t.bytes } else { 0 },
                direct_link: Some(link.clone()),
                md5: None,
            })
            .collect();

        CloudItem {
            id: t.id,
            provider: DebridProviderKind::RealDebrid,
            account_id: account_id.to_string(),
            kind: CloudItemKind::Torrent,
            name: t.filename,
            hash: Some(t.hash.to_lowercase()),
            size: t.bytes,
            progress: t.progress.clamp(0.0, 100.0),
            status,
            raw_status: t.status,
            download_speed: t.speed.unwrap_or(0),
            upload_speed: 0,
            seeds: t.seeders.unwrap_or(0),
            peers: 0,
            cached: ready,
            download_ready: ready,
            created_at: Some(t.added),
            files,
        }
    }
}

#[async_trait]
impl DebridProvider for RealDebridProvider {
    fn kind(&self) -> DebridProviderKind {
        DebridProviderKind::RealDebrid
    }

    async fn get_user_info(&self) -> Result<UserAccountInfo> {
        let resp = self
            .client
            .get(format!("{BASE_URL}/user"))
            .header("Authorization", self.auth_header())
            .send()
            .await?;
        let resp = Self::check_status(resp).await?;
        let u: RdUser = resp.json().await?;
        let is_premium = u.account_type == "premium" || u.premium.unwrap_or(0) > 0;
        Ok(UserAccountInfo {
            provider: DebridProviderKind::RealDebrid,
            username: Some(u.username),
            email: u.email,
            plan_name: if is_premium {
                "Premium".into()
            } else {
                "Free".into()
            },
            is_premium,
            expires_at: u.expiration,
            total_downloaded_bytes: None,
        })
    }

    async fn check_cached(&self, _hashes: &[String]) -> Result<HashMap<String, bool>> {
        // Real-Debrid disabled the public /torrents/instantAvailability endpoint.
        Ok(HashMap::new())
    }

    async fn list_items(&self, account_id: &str) -> Result<Vec<CloudItem>> {
        let resp = self
            .client
            .get(format!("{BASE_URL}/torrents?limit=100"))
            .header("Authorization", self.auth_header())
            .send()
            .await?;
        let resp = Self::check_status(resp).await?;
        let list: Vec<RdTorrentListItem> = resp.json().await?;
        Ok(list
            .into_iter()
            .map(|t| Self::map_torrent_summary(account_id, t))
            .collect())
    }

    async fn get_item_details(
        &self,
        account_id: &str,
        item_id: &str,
        _kind: CloudItemKind,
    ) -> Result<CloudItem> {
        let resp = self
            .client
            .get(format!("{BASE_URL}/torrents/info/{item_id}"))
            .header("Authorization", self.auth_header())
            .send()
            .await?;
        let resp = Self::check_status(resp).await?;
        let info: RdTorrentInfo = resp.json().await?;
        let (status, ready) = Self::map_status(&info.status);

        let selected_files: Vec<&RdTorrentFile> = info
            .files
            .iter()
            .filter(|f| f.selected == 1)
            .collect();

        let files: Vec<CloudFile> = if selected_files.len() == info.links.len() {
            selected_files
                .into_iter()
                .zip(info.links.iter())
                .map(|(f, link)| {
                    let clean = f.path.trim_start_matches('/').to_string();
                    let short = clean.rsplit('/').next().unwrap_or(&clean).to_string();
                    CloudFile {
                        id: link.clone(),
                        name: clean,
                        short_name: short,
                        size: f.bytes,
                        direct_link: Some(link.clone()),
                        md5: None,
                    }
                })
                .collect()
        } else {
            info.links
                .iter()
                .enumerate()
                .map(|(idx, link)| CloudFile {
                    id: link.clone(),
                    name: if info.links.len() == 1 {
                        info.filename.clone()
                    } else {
                        format!("{} (Part {})", info.filename, idx + 1)
                    },
                    short_name: if info.links.len() == 1 {
                        info.filename.clone()
                    } else {
                        format!("Part {}", idx + 1)
                    },
                    size: if info.links.len() == 1 { info.bytes } else { 0 },
                    direct_link: Some(link.clone()),
                    md5: None,
                })
                .collect()
        };

        Ok(CloudItem {
            id: info.id,
            provider: DebridProviderKind::RealDebrid,
            account_id: account_id.to_string(),
            kind: CloudItemKind::Torrent,
            name: info.filename,
            hash: Some(info.hash.to_lowercase()),
            size: info.bytes,
            progress: info.progress.clamp(0.0, 100.0),
            status,
            raw_status: info.status,
            download_speed: info.speed.unwrap_or(0),
            upload_speed: 0,
            seeds: info.seeders.unwrap_or(0),
            peers: 0,
            cached: ready,
            download_ready: ready,
            created_at: Some(info.added),
            files,
        })
    }

    async fn add_magnet(
        &self,
        magnet: &str,
        _options: &AddTorrentOptions,
    ) -> Result<AddTorrentResult> {
        let resp = self
            .client
            .post(format!("{BASE_URL}/torrents/addMagnet"))
            .header("Authorization", self.auth_header())
            .form(&[("magnet", magnet.trim())])
            .send()
            .await?;
        let resp = Self::check_status(resp).await?;
        let added: RdAddMagnetResp = resp.json().await?;
        let _ = self.select_all_files(&added.id).await;

        Ok(AddTorrentResult {
            item_id: added.id,
            name: None,
            hash: None,
            cached: false,
            message: "Magnet added to Real-Debrid and files selected".into(),
        })
    }

    async fn add_torrent_bytes(
        &self,
        _file_name: &str,
        bytes: Vec<u8>,
        _options: &AddTorrentOptions,
    ) -> Result<AddTorrentResult> {
        let resp = self
            .client
            .put(format!("{BASE_URL}/torrents/addTorrent"))
            .header("Authorization", self.auth_header())
            .body(bytes)
            .send()
            .await?;
        let resp = Self::check_status(resp).await?;
        let added: RdAddMagnetResp = resp.json().await?;
        let _ = self.select_all_files(&added.id).await;

        Ok(AddTorrentResult {
            item_id: added.id,
            name: None,
            hash: None,
            cached: false,
            message: "Torrent uploaded to Real-Debrid and files selected".into(),
        })
    }

    async fn add_web_link(&self, url: &str) -> Result<AddTorrentResult> {
        let unrestricted = self.unrestrict_link(url.trim()).await?;
        Ok(AddTorrentResult {
            item_id: unrestricted.download,
            name: Some(unrestricted.filename),
            hash: None,
            cached: true,
            message: "Link unrestricted via Real-Debrid".into(),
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
                let un = self.unrestrict_link(link).await?;
                return Ok(un.download);
            }
        }
        // Fallback: fetch torrent info and unrestrict first link
        let details = self
            .get_item_details("", item_id, CloudItemKind::Torrent)
            .await?;
        let first_link = details
            .files
            .first()
            .and_then(|f| f.direct_link.as_deref())
            .ok_or_else(|| DebridError::NotFound("No downloadable links ready yet".into()))?;
        let un = self.unrestrict_link(first_link).await?;
        Ok(un.download)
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
                    .delete(format!("{BASE_URL}/torrents/delete/{item_id}"))
                    .header("Authorization", self.auth_header())
                    .send()
                    .await?;
                Self::check_status(resp).await?;
                Ok("Deleted from Real-Debrid".into())
            }
            _ => Err(DebridError::Unsupported(
                "Real-Debrid only supports deleting torrents".into(),
            )),
        }
    }
}

#[derive(Debug, Deserialize)]
struct RdErrorBody {
    error: String,
}

#[derive(Debug, Deserialize)]
struct RdUser {
    username: String,
    email: Option<String>,
    #[serde(rename = "type")]
    account_type: String,
    premium: Option<i64>,
    expiration: Option<String>,
}

#[derive(Debug, Deserialize)]
struct RdTorrentListItem {
    id: String,
    filename: String,
    hash: String,
    bytes: u64,
    progress: f64,
    status: String,
    added: String,
    #[serde(default)]
    links: Vec<String>,
    speed: Option<u64>,
    seeders: Option<u32>,
}

#[derive(Debug, Deserialize)]
struct RdTorrentFile {
    path: String,
    bytes: u64,
    selected: u8,
}

#[derive(Debug, Deserialize)]
struct RdTorrentInfo {
    id: String,
    filename: String,
    hash: String,
    bytes: u64,
    progress: f64,
    status: String,
    added: String,
    #[serde(default)]
    files: Vec<RdTorrentFile>,
    #[serde(default)]
    links: Vec<String>,
    speed: Option<u64>,
    seeders: Option<u32>,
}

#[derive(Debug, Deserialize)]
struct RdAddMagnetResp {
    id: String,
}

#[derive(Debug, Deserialize)]
struct RdUnrestrictResp {
    filename: String,
    download: String,
}
