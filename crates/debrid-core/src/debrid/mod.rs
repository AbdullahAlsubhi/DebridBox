pub mod alldebrid;
pub mod premiumize;
pub mod realdebrid;
pub mod torbox;

use std::collections::HashMap;
use std::sync::Arc;

use async_trait::async_trait;
use reqwest::Client;

use crate::error::Result;
use crate::models::{
    AddTorrentOptions, AddTorrentResult, CloudItem, CloudItemKind, DebridAccount,
    DebridProviderKind, TorrentAction, UserAccountInfo,
};

#[async_trait]
pub trait DebridProvider: Send + Sync {
    fn kind(&self) -> DebridProviderKind;

    async fn get_user_info(&self) -> Result<UserAccountInfo>;

    async fn check_cached(&self, hashes: &[String]) -> Result<HashMap<String, bool>>;

    async fn list_items(&self, account_id: &str) -> Result<Vec<CloudItem>>;

    async fn get_item_details(
        &self,
        account_id: &str,
        item_id: &str,
        kind: CloudItemKind,
    ) -> Result<CloudItem>;

    async fn add_magnet(
        &self,
        magnet: &str,
        options: &AddTorrentOptions,
    ) -> Result<AddTorrentResult>;

    async fn add_torrent_bytes(
        &self,
        file_name: &str,
        bytes: Vec<u8>,
        options: &AddTorrentOptions,
    ) -> Result<AddTorrentResult>;

    async fn add_web_link(&self, url: &str) -> Result<AddTorrentResult>;

    async fn get_download_link(
        &self,
        item_id: &str,
        file_id: Option<&str>,
        kind: CloudItemKind,
        zip: bool,
    ) -> Result<String>;

    async fn control_item(
        &self,
        item_id: &str,
        kind: CloudItemKind,
        action: TorrentAction,
    ) -> Result<String>;
}

pub fn create_provider(client: Client, account: &DebridAccount) -> Arc<dyn DebridProvider> {
    match account.provider {
        DebridProviderKind::TorBox => {
            Arc::new(torbox::TorBoxProvider::new(client, account.api_key.clone()))
        }
        DebridProviderKind::RealDebrid => Arc::new(realdebrid::RealDebridProvider::new(
            client,
            account.api_key.clone(),
        )),
        DebridProviderKind::AllDebrid => Arc::new(alldebrid::AllDebridProvider::new(
            client,
            account.api_key.clone(),
        )),
        DebridProviderKind::Premiumize => Arc::new(premiumize::PremiumizeProvider::new(
            client,
            account.api_key.clone(),
        )),
    }
}

/// Translates cryptic TorBox, Real-Debrid, AllDebrid, and Premiumize API codes into plain English.
pub fn friendly_provider_error(provider: &str, raw: &str) -> String {
    let trimmed = raw.trim();
    let lower = trimmed.to_ascii_lowercase();

    if lower.contains("bad_token")
        || lower.contains("auth_bad_apikey")
        || lower.contains("invalid api")
        || lower.contains("invalid_token")
        || lower.contains("not logged in")
        || lower.contains("bad_auth")
        || lower.contains("http 401")
    {
        return format!("Your {provider} API key was rejected. Paste a fresh key in Settings.");
    }
    if lower.contains("active_limit")
        || lower.contains("too many active")
        || lower.contains("concurrent")
        || lower.contains("download_limit")
    {
        return format!(
            "Your {provider} active slot limit is full. Wait for a cloud item to finish or delete an old one."
        );
    }
    if lower.contains("plan_restricted")
        || lower.contains("account_locked")
        || lower.contains("not premium")
        || lower.contains("no_premium")
        || lower.contains("premium required")
        || lower.contains("must_be_premium")
        || lower.contains("expired")
        || lower.contains("error_code\":9")
        || lower.contains("error_code\": 9")
    {
        return format!(
            "Your {provider} premium subscription appears expired or doesn't include this action."
        );
    }
    if lower.contains("fair use") || lower.contains("fairuse") || lower.contains("points") {
        return format!("You've reached your {provider} fair-use quota for now.");
    }
    if lower.contains("rate_limit")
        || lower.contains("too many requests")
        || lower.contains("http 429")
    {
        return format!("{provider} is rate-limiting requests. Wait a few seconds and try again.");
    }
    if lower.contains("infringing") || lower.contains("copyright") || lower.contains("dmca") {
        return format!("{provider} blocked this file due to a content restriction.");
    }
    if lower.contains("hoster_unsupported")
        || lower.contains("unsupported_hoster")
        || lower.contains("link_host_not_supported")
    {
        return format!("{provider} does not support that hoster link.");
    }
    if lower.contains("magnet_invalid") || lower.contains("invalid magnet") {
        return "That magnet link or info hash looks invalid or incomplete.".into();
    }
    if lower.contains("no_servers")
        || lower.contains("hoster_unavailable")
        || lower.contains("http 502")
        || lower.contains("http 503")
        || lower.contains("http 504")
    {
        return format!("{provider}'s servers are temporarily unavailable. Try again shortly.");
    }
    if lower.contains("auth_blocked") || lower.contains("ip_blocked") {
        return format!(
            "{provider} blocked this sign-in for security — check your email to approve this IP."
        );
    }

    trimmed.to_string()
}
