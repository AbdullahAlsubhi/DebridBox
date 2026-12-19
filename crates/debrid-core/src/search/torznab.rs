use async_trait::async_trait;
use quick_xml::events::Event;
use quick_xml::Reader;
use reqwest::Client;

use crate::error::Result;
use crate::models::{build_magnet_uri, extract_info_hash, CustomIndexer, SearchCategory, SearchResult};
use crate::search::SearchProvider;

pub struct TorznabProvider {
    client: Client,
    indexer: CustomIndexer,
}

impl TorznabProvider {
    pub fn new(client: Client, indexer: CustomIndexer) -> Self {
        Self { client, indexer }
    }

    fn cat_code(category: SearchCategory) -> Option<&'static str> {
        match category {
            SearchCategory::All => None,
            SearchCategory::Movies => Some("2000"),
            SearchCategory::Tv => Some("5000"),
            SearchCategory::Anime => Some("5070"),
            SearchCategory::Games => Some("4050,1000"),
            SearchCategory::Software => Some("4000"),
            SearchCategory::Music => Some("3000"),
            SearchCategory::Books => Some("7000"),
        }
    }
}

#[async_trait]
impl SearchProvider for TorznabProvider {
    fn id(&self) -> String {
        format!("torznab:{}", self.indexer.id)
    }

    fn name(&self) -> String {
        self.indexer.name.clone()
    }

    fn description(&self) -> String {
        format!("Custom Torznab indexer ({})", self.indexer.url)
    }

    fn categories(&self) -> Vec<String> {
        vec!["All".into()]
    }

    async fn search(&self, query: &str, category: SearchCategory) -> Result<Vec<SearchResult>> {
        let base = self.indexer.url.trim().trim_end_matches('?');
        let sep = if base.contains('?') { '&' } else { '?' };
        let mut url = format!(
            "{base}{sep}t=search&apikey={}&q={}",
            urlencoding::encode(&self.indexer.api_key),
            urlencoding::encode(query),
        );
        if let Some(cat) = Self::cat_code(category) {
            url.push_str("&cat=");
            url.push_str(cat);
        }

        let xml = self
            .client
            .get(url)
            .send()
            .await?
            .error_for_status()?
            .text()
            .await?;

        Ok(parse_torznab_xml(&xml, &self.indexer.name, &self.id()))
    }
}

pub fn parse_torznab_xml(xml: &str, source_name: &str, source_id: &str) -> Vec<SearchResult> {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(true);

    let mut results = Vec::new();
    let mut in_item = false;
    let mut current_tag = String::new();

    let mut title = String::new();
    let mut link = String::new();
    let mut guid = String::new();
    let mut pub_date = String::new();
    let mut info_hash = String::new();
    let mut magnet_url = String::new();
    let mut size: u64 = 0;
    let mut seeders: u32 = 0;
    let mut peers: u32 = 0;
    let mut category = String::new();

    let mut buf = Vec::new();
    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) => {
                let tag = String::from_utf8_lossy(e.name().as_ref()).to_string();
                if tag == "item" {
                    in_item = true;
                    title.clear();
                    link.clear();
                    guid.clear();
                    pub_date.clear();
                    info_hash.clear();
                    magnet_url.clear();
                    size = 0;
                    seeders = 0;
                    peers = 0;
                    category.clear();
                } else if in_item {
                    if tag.ends_with(":attr") || tag == "attr" {
                        handle_torznab_attr(
                            &e,
                            &mut info_hash,
                            &mut magnet_url,
                            &mut size,
                            &mut seeders,
                            &mut peers,
                        );
                    }
                    current_tag = tag;
                }
            }
            Ok(Event::Empty(e)) if in_item => {
                let tag = String::from_utf8_lossy(e.name().as_ref()).to_string();
                if tag.ends_with(":attr") || tag == "attr" {
                    handle_torznab_attr(
                        &e,
                        &mut info_hash,
                        &mut magnet_url,
                        &mut size,
                        &mut seeders,
                        &mut peers,
                    );
                } else if tag == "enclosure" {
                    for attr in e.attributes().flatten() {
                        let k = String::from_utf8_lossy(attr.key.as_ref());
                        let v = String::from_utf8_lossy(&attr.value);
                        if k == "length" && size == 0 {
                            size = v.parse().unwrap_or(0);
                        } else if k == "url" && link.is_empty() {
                            link = v.to_string();
                        }
                    }
                }
            }
            Ok(Event::Text(e)) if in_item => {
                if let Ok(text) = e.unescape() {
                    let s = text.trim();
                    match current_tag.as_str() {
                        "title" => title.push_str(s),
                        "link" => link.push_str(s),
                        "guid" => guid.push_str(s),
                        "pubDate" => pub_date.push_str(s),
                        "size" => {
                            if size == 0 {
                                size = s.parse().unwrap_or(0);
                            }
                        }
                        "category" => {
                            if category.is_empty() {
                                category.push_str(s);
                            }
                        }
                        _ => {}
                    }
                }
            }
            Ok(Event::End(e)) => {
                let tag = String::from_utf8_lossy(e.name().as_ref()).to_string();
                if tag == "item" && in_item {
                    in_item = false;
                    let resolved_hash = if info_hash.len() == 40 {
                        info_hash.to_lowercase()
                    } else if let Some(h) = extract_info_hash(&magnet_url) {
                        h
                    } else if let Some(h) = extract_info_hash(&link) {
                        h
                    } else {
                        String::new()
                    };

                    let resolved_magnet = if magnet_url.starts_with("magnet:") {
                        magnet_url.clone()
                    } else if link.starts_with("magnet:") {
                        link.clone()
                    } else if !resolved_hash.is_empty() {
                        build_magnet_uri(&resolved_hash, &title)
                    } else {
                        String::new()
                    };

                    if !title.is_empty() && (!resolved_magnet.is_empty() || !link.is_empty()) {
                        let published_at = chrono::DateTime::parse_from_rfc2822(&pub_date)
                            .ok()
                            .map(|d| d.to_rfc3339());
                        let leechers = peers.saturating_sub(seeders);
                        results.push(SearchResult {
                            id: if !resolved_hash.is_empty() {
                                resolved_hash.clone()
                            } else {
                                uuid::Uuid::new_v4().to_string()
                            },
                            title: title.clone(),
                            info_hash: resolved_hash,
                            magnet: resolved_magnet,
                            torrent_url: if link.starts_with("http") {
                                Some(link.clone())
                            } else {
                                None
                            },
                            size,
                            seeders,
                            leechers,
                            source: source_name.to_string(),
                            source_id: source_id.to_string(),
                            source_ids: vec![source_id.to_string()],
                            category: category.clone(),
                            languages: Vec::new(),
                            media_tags: Vec::new(),
                            published_at,
                            details_url: if guid.starts_with("http") {
                                Some(guid.clone())
                            } else {
                                None
                            },
                            cached: None,
                            cached_provider: None,
                        });
                    }
                }
                current_tag.clear();
            }
            Ok(Event::Eof) => break,
            Err(_) => break,
            _ => {}
        }
        buf.clear();
    }

    results
}

fn handle_torznab_attr(
    e: &quick_xml::events::BytesStart<'_>,
    info_hash: &mut String,
    magnet_url: &mut String,
    size: &mut u64,
    seeders: &mut u32,
    peers: &mut u32,
) {
    let mut attr_name = String::new();
    let mut attr_value = String::new();
    for attr in e.attributes().flatten() {
        let k = String::from_utf8_lossy(attr.key.as_ref());
        let v = String::from_utf8_lossy(&attr.value);
        if k == "name" {
            attr_name = v.to_lowercase();
        } else if k == "value" {
            attr_value = v.to_string();
        }
    }
    match attr_name.as_str() {
        "infohash" => *info_hash = attr_value.trim().to_lowercase(),
        "magneturl" => *magnet_url = attr_value,
        "size" => {
            if let Ok(v) = attr_value.parse::<u64>() {
                *size = v;
            }
        }
        "seeders" => {
            if let Ok(v) = attr_value.parse::<u32>() {
                *seeders = v;
            }
        }
        "peers" => {
            if let Ok(v) = attr_value.parse::<u32>() {
                *peers = v;
            }
        }
        _ => {}
    }
}
