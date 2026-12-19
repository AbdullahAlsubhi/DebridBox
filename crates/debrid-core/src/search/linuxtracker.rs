use async_trait::async_trait;
use regex::Regex;
use reqwest::Client;

use crate::error::Result;
use crate::models::{build_magnet_uri, SearchCategory, SearchResult};
use crate::search::{decode_html_entities, parse_human_size, SearchProvider};

pub struct LinuxTrackerProvider {
    client: Client,
}

impl LinuxTrackerProvider {
    pub fn new(client: Client) -> Self {
        Self { client }
    }
}

#[async_trait]
impl SearchProvider for LinuxTrackerProvider {
    fn id(&self) -> String {
        "linuxtracker".to_string()
    }

    fn name(&self) -> String {
        "Linux Tracker".to_string()
    }

    fn description(&self) -> String {
        "Open-source Linux distributions & FOSS ISO torrents".to_string()
    }

    fn categories(&self) -> Vec<String> {
        vec!["Software".into()]
    }

    fn supports_category(&self, category: SearchCategory) -> bool {
        matches!(category, SearchCategory::All | SearchCategory::Software)
    }

    async fn search(&self, query: &str, _category: SearchCategory) -> Result<Vec<SearchResult>> {
        let encoded = urlencoding::encode(query.trim());
        let url = format!(
            "https://linuxtracker.org/index.php?page=torrents&search={encoded}&category=0&options=0&active=1"
        );
        let html = self
            .client
            .get(url)
            .send()
            .await?
            .error_for_status()?
            .text()
            .await?;

        Ok(parse_linuxtracker_html(&html))
    }
}

pub fn parse_linuxtracker_html(html: &str) -> Vec<SearchResult> {
    let row_re = Regex::new(r"(?s)<tr[^>]*>(.*?)</tr>").unwrap();
    let link_re =
        Regex::new(r#"(?s)<a[^>]*class="torrent-name"[^>]*href="/torrents/([a-fA-F0-9]{40})/"[^>]*>(.*?)</a>"#)
            .unwrap();
    let size_re =
        Regex::new(r#"(?i)<td[^>]*class="numeric muted-cell"[^>]*>\s*([0-9.,]+\s*(?:B|KB|MB|GB|TB|KiB|MiB|GiB|TiB))\s*</td>"#)
            .unwrap();
    let seeds_re =
        Regex::new(r#"(?s)class="numeric seeds[^"]*"[^>]*>.*?<strong>(\d+)</strong>(?:\s*<small>\+(\d+)\s*ext</small>)?"#)
            .unwrap();
    let leech_re =
        Regex::new(r#"(?s)class="numeric leeches[^"]*"[^>]*>.*?<strong>(\d+)</strong>(?:\s*<small>\+(\d+)\s*ext</small>)?"#)
            .unwrap();

    let mut out = Vec::new();
    for cap in row_re.captures_iter(html) {
        let row = &cap[1];
        let Some(lc) = link_re.captures(row) else {
            continue;
        };
        let hash = lc[1].to_lowercase();
        let title = decode_html_entities(lc[2].trim());
        if title.is_empty() {
            continue;
        }

        let size = size_re
            .captures(row)
            .and_then(|c| c.get(1))
            .map(|m| parse_human_size(m.as_str()))
            .unwrap_or(0);

        let seeders = seeds_re
            .captures(row)
            .map(|c| {
                let base: u32 = c.get(1).and_then(|m| m.as_str().parse().ok()).unwrap_or(0);
                let ext: u32 = c.get(2).and_then(|m| m.as_str().parse().ok()).unwrap_or(0);
                base.saturating_add(ext)
            })
            .unwrap_or(0);

        let leechers = leech_re
            .captures(row)
            .map(|c| {
                let base: u32 = c.get(1).and_then(|m| m.as_str().parse().ok()).unwrap_or(0);
                let ext: u32 = c.get(2).and_then(|m| m.as_str().parse().ok()).unwrap_or(0);
                base.saturating_add(ext)
            })
            .unwrap_or(0);

        let magnet = build_magnet_uri(&hash, &title);
        out.push(SearchResult {
            id: hash.clone(),
            title,
            info_hash: hash.clone(),
            magnet,
            torrent_url: None,
            size,
            seeders,
            leechers,
            source: "LinuxTracker".into(),
            source_id: "linuxtracker".into(),
            source_ids: vec!["linuxtracker".into()],
            category: "Software".into(),
            languages: Vec::new(),
            media_tags: Vec::new(),
            published_at: None,
            details_url: Some(format!("https://linuxtracker.org/torrents/{hash}/")),
            cached: None,
            cached_provider: None,
        });
    }

    out
}
