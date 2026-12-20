pub mod linuxtracker;
pub mod qbit_plugin;
pub mod torznab;

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use futures_util::future::join_all;
use regex::Regex;
use reqwest::Client;

use crate::debrid::DebridProvider;
use crate::error::Result;
use crate::models::{
    CustomIndexer, IndexerHealthStatus, SearchCategory, SearchEngineDescriptor, SearchPluginInfo,
    SearchProviderStatus, SearchResponse, SearchResult,
};

#[async_trait]
pub trait SearchProvider: Send + Sync {
    fn id(&self) -> String;
    fn name(&self) -> String;
    fn description(&self) -> String;
    fn categories(&self) -> Vec<String>;
    fn supports_category(&self, _category: SearchCategory) -> bool {
        true
    }
    async fn search(&self, query: &str, category: SearchCategory) -> Result<Vec<SearchResult>>;
}

pub fn built_in_providers(client: &Client) -> Vec<Arc<dyn SearchProvider>> {
    vec![Arc::new(linuxtracker::LinuxTrackerProvider::new(
        client.clone(),
    ))]
}

pub fn list_engine_descriptors(
    client: &Client,
    enabled_ids: &[String],
    custom_indexers: &[CustomIndexer],
    search_plugins: &[SearchPluginInfo],
) -> Vec<SearchEngineDescriptor> {
    let enabled_set: HashSet<&str> = enabled_ids.iter().map(|s| s.as_str()).collect();
    let mut list: Vec<SearchEngineDescriptor> = built_in_providers(client)
        .into_iter()
        .map(|p| {
            let id = p.id();
            SearchEngineDescriptor {
                enabled: enabled_set.is_empty() || enabled_set.contains(id.as_str()),
                id,
                name: p.name(),
                description: p.description(),
                categories: p.categories(),
                built_in: true,
            }
        })
        .collect();

    for plugin in search_plugins {
        list.push(SearchEngineDescriptor {
            id: format!("plugin:{}", plugin.id),
            name: plugin.name.clone(),
            description: if plugin.url.is_empty() {
                format!("qBittorrent plugin v{}", plugin.version)
            } else {
                format!("qBittorrent plugin v{} ({})", plugin.version, plugin.url)
            },
            categories: if plugin.categories.is_empty() {
                vec!["All".into()]
            } else {
                plugin.categories.clone()
            },
            built_in: false,
            enabled: plugin.enabled,
        });
    }

    for idx in custom_indexers {
        list.push(SearchEngineDescriptor {
            id: format!("torznab:{}", idx.id),
            name: idx.name.clone(),
            description: format!("Torznab / Jackett / Prowlarr ({})", idx.url),
            categories: vec!["All".into()],
            built_in: false,
            enabled: idx.enabled,
        });
    }

    list
}

/// Pings every built-in, plugin, and custom Torznab search engine in parallel with a tight timeout and
/// returns online status + latency in milliseconds.
pub async fn check_indexers_health(
    client: &Client,
    custom_indexers: &[CustomIndexer],
    search_plugins: &[SearchPluginInfo],
    app_data_dir: &Path,
) -> Vec<IndexerHealthStatus> {
    let mut targets: Vec<(Arc<dyn SearchProvider>, bool)> = built_in_providers(client)
        .into_iter()
        .map(|p| (p, true))
        .collect();
    for plugin in search_plugins.iter().filter(|p| p.enabled) {
        targets.push((
            Arc::new(qbit_plugin::QbitPluginProvider::new(
                app_data_dir.to_path_buf(),
                plugin.clone(),
            )),
            false,
        ));
    }
    for ci in custom_indexers {
        targets.push((
            Arc::new(torznab::TorznabProvider::new(client.clone(), ci.clone())),
            false,
        ));
    }

    let futs = targets.into_iter().map(|(provider, built_in)| async move {
        let id = provider.id();
        let name = provider.name();
        let probe_query = "ubuntu";
        let start = Instant::now();
        let res = tokio::time::timeout(
            Duration::from_secs(8),
            provider.search(probe_query, SearchCategory::All),
        )
        .await;
        let latency_ms = start.elapsed().as_millis() as u64;
        match res {
            Ok(Ok(items)) => IndexerHealthStatus {
                id,
                name,
                built_in,
                online: true,
                latency_ms,
                result_count: items.len(),
                error: None,
            },
            Ok(Err(e)) => IndexerHealthStatus {
                id,
                name,
                built_in,
                online: false,
                latency_ms,
                result_count: 0,
                error: Some(e.to_string()),
            },
            Err(_) => IndexerHealthStatus {
                id,
                name,
                built_in,
                online: false,
                latency_ms,
                result_count: 0,
                error: Some("Timed out (8s)".into()),
            },
        }
    });

    join_all(futs).await
}

pub async fn aggregate_search(
    client: &Client,
    query: &str,
    category: SearchCategory,
    selected_engines: Option<&[String]>,
    enabled_default_engines: &[String],
    custom_indexers: &[CustomIndexer],
    search_plugins: &[SearchPluginInfo],
    app_data_dir: &Path,
    debrid_provider: Option<Arc<dyn DebridProvider>>,
    check_cache: bool,
) -> SearchResponse {
    let overall_start = Instant::now();
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return SearchResponse {
            query: String::new(),
            results: Vec::new(),
            provider_statuses: Vec::new(),
            cache_checked: false,
            cache_provider: None,
            elapsed_ms: 0,
        };
    }

    let filter_set: HashSet<String> = match selected_engines {
        Some(list) if !list.is_empty() => list.iter().cloned().collect(),
        _ => {
            let mut s: HashSet<String> = enabled_default_engines.iter().cloned().collect();
            for p in search_plugins.iter().filter(|p| p.enabled) {
                s.insert(format!("plugin:{}", p.id));
            }
            for ci in custom_indexers.iter().filter(|c| c.enabled) {
                s.insert(format!("torznab:{}", ci.id));
            }
            s
        }
    };

    let mut active_providers: Vec<Arc<dyn SearchProvider>> = built_in_providers(client)
        .into_iter()
        .filter(|p| {
            (filter_set.is_empty() || filter_set.contains(&p.id()))
                && p.supports_category(category)
        })
        .collect();

    for plugin in search_plugins {
        let pid = format!("plugin:{}", plugin.id);
        if plugin.enabled && (filter_set.is_empty() || filter_set.contains(&pid)) {
            let provider =
                qbit_plugin::QbitPluginProvider::new(app_data_dir.to_path_buf(), plugin.clone());
            if provider.supports_category(category) {
                active_providers.push(Arc::new(provider));
            }
        }
    }

    for ci in custom_indexers {
        let tid = format!("torznab:{}", ci.id);
        if ci.enabled && (filter_set.is_empty() || filter_set.contains(&tid)) {
            active_providers.push(Arc::new(torznab::TorznabProvider::new(
                client.clone(),
                ci.clone(),
            )));
        }
    }

    let futures = active_providers.into_iter().map(|provider| {
        let q = trimmed.to_string();
        async move {
            let start = Instant::now();
            let id = provider.id();
            let name = provider.name();
            let res =
                tokio::time::timeout(Duration::from_secs(12), provider.search(&q, category)).await;
            let elapsed_ms = start.elapsed().as_millis() as u64;
            match res {
                Ok(Ok(items)) => {
                    let status = SearchProviderStatus {
                        id,
                        name,
                        count: items.len(),
                        elapsed_ms,
                        error: None,
                    };
                    (items, status)
                }
                Ok(Err(e)) => {
                    let status = SearchProviderStatus {
                        id,
                        name,
                        count: 0,
                        elapsed_ms,
                        error: Some(e.to_string()),
                    };
                    (Vec::new(), status)
                }
                Err(_) => {
                    let status = SearchProviderStatus {
                        id,
                        name,
                        count: 0,
                        elapsed_ms,
                        error: Some("Timed out (12s)".to_string()),
                    };
                    (Vec::new(), status)
                }
            }
        }
    });

    let completed = join_all(futures).await;

    let mut provider_statuses = Vec::new();
    let mut merged: HashMap<String, SearchResult> = HashMap::new();
    let mut fallback_items: Vec<SearchResult> = Vec::new();

    for (items, status) in completed {
        provider_statuses.push(status);
        for mut item in items {
            // Normalize category, embedded languages & HDR/Dolby media tags across all indexers
            item.category = normalize_category(&item.category, &item.title, &item.source_id);
            item.languages = detect_languages(&item.title);
            item.media_tags = detect_media_tags(&item.title, &item.category);
            if item.source_ids.is_empty() {
                item.source_ids.push(item.source_id.clone());
            }

            let hash = item.info_hash.trim().to_lowercase();
            if hash.len() == 40 {
                merged
                    .entry(hash)
                    .and_modify(|existing| {
                        if item.seeders > existing.seeders {
                            existing.seeders = item.seeders;
                            existing.leechers = existing.leechers.max(item.leechers);
                        }
                        if existing.size == 0 && item.size > 0 {
                            existing.size = item.size;
                        }
                        if existing.category.is_empty() && !item.category.is_empty() {
                            existing.category = item.category.clone();
                        }
                        for tag in &item.media_tags {
                            if !existing.media_tags.contains(tag) {
                                existing.media_tags.push(tag.clone());
                            }
                        }
                        if existing.published_at.is_none() && item.published_at.is_some() {
                            existing.published_at = item.published_at.clone();
                        }
                        if existing.details_url.is_none() && item.details_url.is_some() {
                            existing.details_url = item.details_url.clone();
                        }
                        if !existing.source_ids.contains(&item.source_id) {
                            existing.source_ids.push(item.source_id.clone());
                        }
                        if !existing.source.contains(&item.source) {
                            existing.source = format!("{} • {}", existing.source, item.source);
                        }
                    })
                    .or_insert(item);
            } else {
                fallback_items.push(item);
            }
        }
    }

    let mut results: Vec<SearchResult> = merged.into_values().collect();
    results.extend(fallback_items);

    // Enrich with debrid cache status
    let mut cache_checked = false;
    let mut cache_provider = None;

    if check_cache {
        if let Some(provider) = debrid_provider {
            let kind = provider.kind();
            if kind.supports_cache_check() {
                let hashes: Vec<String> = results
                    .iter()
                    .map(|r| r.info_hash.clone())
                    .filter(|h| h.len() == 40)
                    .collect();

                if !hashes.is_empty() {
                    if let Ok(cache_map) = provider.check_cached(&hashes).await {
                        cache_checked = true;
                        cache_provider = Some(kind);
                        for item in &mut results {
                            if let Some(&is_cached) = cache_map.get(&item.info_hash) {
                                item.cached = Some(is_cached);
                                if is_cached {
                                    item.cached_provider = Some(kind);
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    // Default sort: cached first, then highest seeders, then largest size
    results.sort_by(|a, b| {
        let ca = a.cached.unwrap_or(false);
        let cb = b.cached.unwrap_or(false);
        cb.cmp(&ca)
            .then_with(|| b.seeders.cmp(&a.seeders))
            .then_with(|| b.size.cmp(&a.size))
    });

    SearchResponse {
        query: trimmed.to_string(),
        results,
        provider_statuses,
        cache_checked,
        cache_provider,
        elapsed_ms: overall_start.elapsed().as_millis() as u64,
    }
}

/// Normalizes tracker categories using strong source/title heuristics so games never show "Anime"
/// and TV series never show "Books". Returns an empty string when uncertain instead of misleading labels.
pub fn normalize_category(raw_category: &str, title: &str, source_id: &str) -> String {
    // 1. Authoritative single-purpose indexers
    match source_id {
        "linuxtracker" => return "Software".into(),
        _ => {}
    }

    static GAME_RE: OnceLock<Regex> = OnceLock::new();
    static TV_RE: OnceLock<Regex> = OnceLock::new();
    static ANIME_RE: OnceLock<Regex> = OnceLock::new();
    static BOOK_RE: OnceLock<Regex> = OnceLock::new();
    static MUSIC_RE: OnceLock<Regex> = OnceLock::new();
    static SOFTWARE_RE: OnceLock<Regex> = OnceLock::new();
    static MOVIE_RE: OnceLock<Regex> = OnceLock::new();

    let game_re = GAME_RE.get_or_init(|| {
        Regex::new(r"(?i)\b(pc\s*game|indie\s*game|gog|game\s*pack|linux\s*game)\b").unwrap()
    });
    let tv_re = TV_RE.get_or_init(|| {
        Regex::new(r"(?i)\b(s\d{1,2}e\d{1,2}|s\d{1,2}\s*-\s*s\d{1,2}|season\s*\d+|complete\s*series|miniseries)\b").unwrap()
    });
    let anime_re = ANIME_RE.get_or_init(|| {
        Regex::new(r"(?i)\b(anime|msubs|batch\s*bd|bdrip.*10bit.*flac)\b").unwrap()
    });
    let book_re = BOOK_RE.get_or_init(|| {
        Regex::new(r"(?i)(\.pdf\b|\b(epub|mobi|azw3|cbz|cbr|djvu|audiobook|ebook|e-book|comics?\s*collection)\b)").unwrap()
    });
    let music_re = MUSIC_RE.get_or_init(|| {
        Regex::new(r"(?i)\b(flac|mp3\s*320|320kbps|discography|vinyl\s*rip|soundtrack|ost\b|lossless)\b").unwrap()
    });
    let software_re = SOFTWARE_RE.get_or_init(|| {
        Regex::new(r"(?i)(\.iso\b|\b(ubuntu|debian|fedora|archlinux|linux\s*mint|opensuse|freebsd|x64\s*multilingual|portable)\b)").unwrap()
    });
    let movie_re = MOVIE_RE.get_or_init(|| {
        Regex::new(r"(?i)\b(19|20)\d\d\b.*\b(2160p|1080p|720p|bluray|web-?dl|webrip|remux|bdrip|hdrip|dvdrip)\b").unwrap()
    });

    if game_re.is_match(title) {
        return "Games".into();
    }
    if book_re.is_match(title) {
        return "Books".into();
    }
    if anime_re.is_match(title) {
        return "Anime".into();
    }
    if tv_re.is_match(title) {
        return "TV".into();
    }
    if software_re.is_match(title) {
        return "Software".into();
    }
    if music_re.is_match(title) {
        return "Music".into();
    }
    if movie_re.is_match(title) {
        return "Movies".into();
    }

    // Fallback to clean mapped tracker category (omit noisy/generic labels)
    let raw = raw_category.to_lowercase();
    if raw.contains("anime") {
        "Anime".into()
    } else if raw.contains("game") || raw.contains("console") {
        "Games".into()
    } else if raw.contains("tv") || raw.contains("series") || raw.contains("show") {
        "TV".into()
    } else if raw.contains("movie") || raw.contains("film") {
        "Movies".into()
    } else if raw.contains("book") || raw.contains("ebook") || raw.contains("comic") {
        "Books".into()
    } else if raw.contains("music") || raw.contains("audio") || raw.contains("flac") {
        "Music".into()
    } else if raw.contains("soft") || raw.contains("app") || raw.contains("unix") || raw.contains("linux") || raw.contains("pc") {
        "Software".into()
    } else {
        String::new()
    }
}

/// Detects embedded audio/subtitle languages from torrent release titles using strict word boundaries.
pub fn detect_languages(title: &str) -> Vec<String> {
    static PATTERNS: OnceLock<Vec<(&'static str, Regex)>> = OnceLock::new();
    let patterns = PATTERNS.get_or_init(|| {
        vec![
            (
                "ARA",
                Regex::new(r"(?i)(?:^|[\s.\-_(\[+/,])(ara|arab|arabic|ar-?en|ar-?sub|arabs|عربي|عربية|مترجم)(?:$|[\s.\-_)\]+/,])").unwrap(),
            ),
            (
                "ENG",
                Regex::new(r"(?i)(?:^|[\s.\-_(\[+/,])(eng|english|en-us|en-gb)(?:$|[\s.\-_)\]+/,])").unwrap(),
            ),
            (
                "ENG",
                Regex::new(r"(?:^|[\s.\-_(\[+/,])(EN)(?:$|[\s.\-_)\]+/,])").unwrap(),
            ),
            (
                "MULTI",
                Regex::new(r"(?i)(?:^|[\s.\-_(\[+/,])(multi\d*|multi-?sub|multi-?subs|msubs|multilang|multilingual)(?:$|[\s.\-_)\]+/,])").unwrap(),
            ),
            (
                "DUAL",
                Regex::new(r"(?i)(?:^|[\s.\-_(\[+/,])(dual|dual-?audio)(?:$|[\s.\-_)\]+/,])").unwrap(),
            ),
            (
                "JPN",
                Regex::new(r"(?i)(?:^|[\s.\-_(\[+/,])(jpn|jap|japanese)(?:$|[\s.\-_)\]+/,])").unwrap(),
            ),
            (
                "FRE",
                Regex::new(r"(?i)(?:^|[\s.\-_(\[+/,])(fre|fra|french|truefrench|vff|vfq|vostfr)(?:$|[\s.\-_)\]+/,])").unwrap(),
            ),
            (
                "SPA",
                Regex::new(r"(?i)(?:^|[\s.\-_(\[+/,])(spa|esp|spanish|latino|castellano)(?:$|[\s.\-_)\]+/,])").unwrap(),
            ),
            (
                "GER",
                Regex::new(r"(?i)(?:^|[\s.\-_(\[+/,])(ger|deu|german|deutsch)(?:$|[\s.\-_)\]+/,])").unwrap(),
            ),
            (
                "RUS",
                Regex::new(r"(?i)(?:^|[\s.\-_(\[+/,])(rus|russian)(?:$|[\s.\-_)\]+/,])").unwrap(),
            ),
            (
                "ITA",
                Regex::new(r"(?i)(?:^|[\s.\-_(\[+/,])(ita|italian|italiano)(?:$|[\s.\-_)\]+/,])").unwrap(),
            ),
            (
                "POR",
                Regex::new(r"(?i)(?:^|[\s.\-_(\[+/,])(por|pt-br|portuguese|dublado|legendado)(?:$|[\s.\-_)\]+/,])").unwrap(),
            ),
            (
                "KOR",
                Regex::new(r"(?i)(?:^|[\s.\-_(\[+/,])(kor|korean)(?:$|[\s.\-_)\]+/,])").unwrap(),
            ),
            (
                "TUR",
                Regex::new(r"(?i)(?:^|[\s.\-_(\[+/,])(tur|turkish)(?:$|[\s.\-_)\]+/,])").unwrap(),
            ),
            (
                "HIN",
                Regex::new(r"(?i)(?:^|[\s.\-_(\[+/,])(hin|hindi)(?:$|[\s.\-_)\]+/,])").unwrap(),
            ),
            (
                "CHI",
                Regex::new(r"(?i)(?:^|[\s.\-_(\[+/,])(chi|chs|cht|chinese|mandarin|cantonese)(?:$|[\s.\-_)\]+/,])").unwrap(),
            ),
        ]
    });

    let mut langs = Vec::new();
    for (code, re) in patterns {
        if re.is_match(title) && !langs.iter().any(|l| l == code) {
            langs.push((*code).to_string());
        }
    }
    langs
}

/// Detects HDR, Dolby Vision, Dolby Atmos/Audio, IMAX, 4K, REMUX, and 10-bit badges from
/// movie, TV, and anime torrent release titles using strict separator boundaries (never matching
/// `DVD`/`DVDRip` as Dolby Vision).
pub fn detect_media_tags(title: &str, category: &str) -> Vec<String> {
    if !category.is_empty() && !matches!(category, "Movies" | "TV" | "Anime") {
        return Vec::new();
    }

    static DV_RE: OnceLock<Regex> = OnceLock::new();
    static HDR10PLUS_RE: OnceLock<Regex> = OnceLock::new();
    static HDR10_RE: OnceLock<Regex> = OnceLock::new();
    static HDR_RE: OnceLock<Regex> = OnceLock::new();
    static HLG_RE: OnceLock<Regex> = OnceLock::new();
    static ATMOS_RE: OnceLock<Regex> = OnceLock::new();
    static TRUEHD_RE: OnceLock<Regex> = OnceLock::new();
    static DDP_RE: OnceLock<Regex> = OnceLock::new();
    static IMAX_RE: OnceLock<Regex> = OnceLock::new();
    static RES4K_RE: OnceLock<Regex> = OnceLock::new();
    static REMUX_RE: OnceLock<Regex> = OnceLock::new();
    static BIT10_RE: OnceLock<Regex> = OnceLock::new();
    static BLURAY_RE: OnceLock<Regex> = OnceLock::new();
    static HEVC_RE: OnceLock<Regex> = OnceLock::new();
    static SDR_RE: OnceLock<Regex> = OnceLock::new();
    static BT2020_RE: OnceLock<Regex> = OnceLock::new();

    let dv_re = DV_RE.get_or_init(|| {
        Regex::new(r"(?i)(?:^|[\s.\-_(\[+/,])(dolby[\s.\-_]*vision|dovi|dv)(?:$|[\s.\-_)\]+/,])")
            .unwrap()
    });
    let hdr10plus_re = HDR10PLUS_RE.get_or_init(|| {
        Regex::new(r"(?i)(?:^|[\s.\-_(\[+/,])(hdr[\s.\-_]*10\+|(?:hdr[\s.\-_]*10[\s.\-_]*plus|hdr10p)(?:$|[\s.\-_)\]+/,]))")
            .unwrap()
    });
    let hdr10_re = HDR10_RE.get_or_init(|| {
        Regex::new(r"(?i)(?:^|[\s.\-_(\[+/,])(hdr[\s.\-_]*10)(?:$|[\s.\-_)\]+/,])").unwrap()
    });
    let hdr_re = HDR_RE.get_or_init(|| {
        Regex::new(r"(?i)(?:^|[\s.\-_(\[+/,])(hdr|pq)(?:$|[\s.\-_)\]+/,])").unwrap()
    });
    let hlg_re = HLG_RE.get_or_init(|| {
        Regex::new(r"(?i)(?:^|[\s.\-_(\[+/,])(hlg)(?:$|[\s.\-_)\]+/,])").unwrap()
    });
    let atmos_re = ATMOS_RE.get_or_init(|| {
        Regex::new(r"(?i)(?:^|[\s.\-_(\[+/,])(dolby[\s.\-_]*atmos|atmos)(?:$|[\s.\-_)\]+/,])")
            .unwrap()
    });
    let truehd_re = TRUEHD_RE.get_or_init(|| {
        Regex::new(
            r"(?i)(?:^|[\s.\-_(\[+/,])(dolby[\s.\-_]*true[\s.\-_]*hd|true[\s.\-_]*hd)(?:$|[\s.\-_)\]+/,])",
        )
        .unwrap()
    });
    let ddp_re = DDP_RE.get_or_init(|| {
        Regex::new(r"(?i)(?:^|[\s.\-_(\[+/,])(dolby[\s.\-_]*digital(?:[\s.\-_]*plus|\+)|ddp(?:\d(?:\.\d)?)?|dd\+(?:\d(?:\.\d)?)?|e-?ac-?3)(?:$|[\s.\-_)\]+/,])")
            .unwrap()
    });
    let imax_re = IMAX_RE.get_or_init(|| {
        Regex::new(r"(?i)(?:^|[\s.\-_(\[+/,])(imax)(?:$|[\s.\-_)\]+/,])").unwrap()
    });
    let res4k_re = RES4K_RE.get_or_init(|| {
        Regex::new(r"(?i)(?:^|[\s.\-_(\[+/,])(2160p|4k|uhd(?:remux)?)(?:$|[\s.\-_)\]+/,])").unwrap()
    });
    let remux_re = REMUX_RE.get_or_init(|| {
        Regex::new(r"(?i)(?:^|[\s.\-_(\[+/,])((?:uhd|bd)?remux)(?:$|[\s.\-_)\]+/,])").unwrap()
    });
    let bit10_re = BIT10_RE.get_or_init(|| {
        Regex::new(r"(?i)(?:^|[\s.\-_(\[+/,])(10[\s.\-_]*bit|hi10p?)(?:$|[\s.\-_)\]+/,])").unwrap()
    });
    let bluray_re = BLURAY_RE.get_or_init(|| {
        Regex::new(r"(?i)(?:^|[\s.\-_(\[+/,])(blu[\s.\-_]?ray|bdremux|uhdremux|uhd)(?:$|[\s.\-_)\]+/,])")
            .unwrap()
    });
    let hevc_re = HEVC_RE.get_or_init(|| {
        Regex::new(r"(?i)(?:^|[\s.\-_(\[+/,])(hevc|x265|h[\s.\-_]?265)(?:$|[\s.\-_)\]+/,])")
            .unwrap()
    });
    let sdr_re = SDR_RE.get_or_init(|| {
        Regex::new(r"(?i)(?:^|[\s.\-_(\[+/,])(sdr)(?:$|[\s.\-_)\]+/,])").unwrap()
    });
    let bt2020_re = BT2020_RE.get_or_init(|| {
        Regex::new(r"(?i)(?:^|[\s.\-_(\[+/,])(bt[\s.\-_]?2020)(?:$|[\s.\-_)\]+/,])").unwrap()
    });

    let has_4k = res4k_re.is_match(title);
    let has_remux = remux_re.is_match(title);
    let has_sdr = sdr_re.is_match(title);

    let mut tags = Vec::new();
    if dv_re.is_match(title) {
        tags.push("Dolby Vision".to_string());
    }
    if hdr10plus_re.is_match(title) {
        tags.push("HDR10+".to_string());
    } else if hdr10_re.is_match(title) {
        tags.push("HDR10".to_string());
    } else if hdr_re.is_match(title) || bt2020_re.is_match(title) {
        tags.push("HDR".to_string());
    } else if hlg_re.is_match(title) {
        tags.push("HLG".to_string());
    } else if has_4k && has_remux && bluray_re.is_match(title) && hevc_re.is_match(title) && !has_sdr {
        // Commercial 2160p HEVC UHD Blu-ray Remux discs are 10-bit HDR10 by spec unless tagged SDR
        tags.push("HDR".to_string());
    }

    if atmos_re.is_match(title) {
        tags.push("Dolby Atmos".to_string());
    } else if truehd_re.is_match(title) {
        tags.push("TrueHD".to_string());
    } else if ddp_re.is_match(title) {
        tags.push("Dolby DD+".to_string());
    }

    if imax_re.is_match(title) {
        tags.push("IMAX".to_string());
    }
    if has_4k {
        tags.push("4K".to_string());
    }
    if has_remux {
        tags.push("REMUX".to_string());
    }
    if bit10_re.is_match(title) {
        tags.push("10-bit".to_string());
    }

    tags
}

pub fn decode_html_entities(input: &str) -> String {
    input
        .replace("&#8211;", "–")
        .replace("&#8212;", "—")
        .replace("&#8217;", "'")
        .replace("&#8216;", "'")
        .replace("&#8220;", "\"")
        .replace("&#8221;", "\"")
        .replace("&#038;", "&")
        .replace("&amp;", "&")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&#39;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&nbsp;", " ")
}

pub fn parse_human_size(text: &str) -> u64 {
    let cleaned = text.trim();
    let mut parts = cleaned.split_whitespace();
    let num: f64 = match parts.next().and_then(|s| s.replace(',', "").parse().ok()) {
        Some(n) => n,
        None => return 0,
    };
    let unit = parts.next().unwrap_or("B").to_lowercase();
    let mult: f64 = match unit.as_str() {
        "tib" | "tb" => 1024.0_f64.powi(4),
        "gib" | "gb" => 1024.0_f64.powi(3),
        "mib" | "mb" => 1024.0_f64.powi(2),
        "kib" | "kb" => 1024.0,
        _ => 1.0,
    };
    (num * mult).max(0.0) as u64
}
