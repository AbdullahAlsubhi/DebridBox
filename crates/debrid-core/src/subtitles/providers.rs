use std::io::{Cursor, Read};

use regex::Regex;
use reqwest::Client;
use serde::Deserialize;

use crate::search::decode_html_entities;
use crate::subtitles::parser::ParsedMedia;

#[derive(Debug, Clone)]
pub struct SubtitleCandidate {
    pub source: String,
    pub language: String, // ISO 639-1 lowercase e.g. "ar", "en"
    pub release_name: String,
    pub download_url: String,
    pub is_zip_hint: bool,
    pub hash_matched: bool,
    pub score: i32,
}

#[derive(Debug, Clone, Copy)]
pub struct LangSpec {
    pub iso1: &'static str,
    pub iso2: &'static str,
    pub subdl: &'static str,
    pub subf2m: &'static str,
    pub yify: &'static str,
    pub display: &'static str,
}

pub const SUPPORTED_LANGUAGES: &[LangSpec] = &[
    LangSpec { iso1: "ar", iso2: "ara", subdl: "AR", subf2m: "arabic", yify: "Arabic", display: "Arabic" },
    LangSpec { iso1: "en", iso2: "eng", subdl: "EN", subf2m: "english", yify: "English", display: "English" },
    LangSpec { iso1: "fr", iso2: "fre", subdl: "FR", subf2m: "french", yify: "French", display: "French" },
    LangSpec { iso1: "es", iso2: "spa", subdl: "ES", subf2m: "spanish", yify: "Spanish", display: "Spanish" },
    LangSpec { iso1: "de", iso2: "ger", subdl: "DE", subf2m: "german", yify: "German", display: "German" },
    LangSpec { iso1: "tr", iso2: "tur", subdl: "TR", subf2m: "turkish", yify: "Turkish", display: "Turkish" },
    LangSpec { iso1: "ru", iso2: "rus", subdl: "RU", subf2m: "russian", yify: "Russian", display: "Russian" },
    LangSpec { iso1: "it", iso2: "ita", subdl: "IT", subf2m: "italian", yify: "Italian", display: "Italian" },
    LangSpec { iso1: "pt", iso2: "por", subdl: "PT", subf2m: "portuguese", yify: "Portuguese", display: "Portuguese" },
    LangSpec { iso1: "ja", iso2: "jpn", subdl: "JA", subf2m: "japanese", yify: "Japanese", display: "Japanese" },
    LangSpec { iso1: "ko", iso2: "kor", subdl: "KO", subf2m: "korean", yify: "Korean", display: "Korean" },
    LangSpec { iso1: "hi", iso2: "hin", subdl: "HI", subf2m: "hindi", yify: "Hindi", display: "Hindi" },
    LangSpec { iso1: "zh", iso2: "chi", subdl: "ZH", subf2m: "chinese", yify: "Chinese", display: "Chinese" },
    LangSpec { iso1: "fa", iso2: "per", subdl: "FA", subf2m: "farsi_persian", yify: "Farsi/Persian", display: "Persian" },
    LangSpec { iso1: "nl", iso2: "dut", subdl: "NL", subf2m: "dutch", yify: "Dutch", display: "Dutch" },
    LangSpec { iso1: "pl", iso2: "pol", subdl: "PL", subf2m: "polish", yify: "Polish", display: "Polish" },
];

pub fn lookup_lang(code: &str) -> Option<&'static LangSpec> {
    let lower = code.trim().to_lowercase();
    SUPPORTED_LANGUAGES
        .iter()
        .find(|l| l.iso1 == lower || l.iso2 == lower || l.subf2m == lower)
}

pub fn score_release_match(release_name: &str, media: &ParsedMedia, hash_matched: bool) -> i32 {
    let mut score = if hash_matched { 1000 } else { 0 };
    let rel_lower = release_name.to_lowercase();

    for tok in &media.release_tokens {
        if rel_lower.contains(tok) {
            // Reward high-signal source/group tokens heavily
            let bonus = match tok.as_str() {
                "bluray" | "webrip" | "webdl" | "web" | "remux" | "hdrip" | "bdrip" | "dvdrip" => 55,
                "2160p" | "1080p" | "720p" | "x265" | "x264" | "hevc" | "yify" | "yts" | "psa"
                | "subsplease" | "sparks" | "rarbg" | "galaxy" | "amzn" | "nf" | "dsnp" => 40,
                _ if tok.len() >= 4 => 15,
                _ => 5,
            };
            score += bonus;
        }
    }

    if let (Some(s), Some(e)) = (media.season, media.episode) {
        let pat1 = format!("s{s:02}e{e:02}");
        let pat2 = format!("{s}x{e:02}");
        if rel_lower.contains(&pat1) || rel_lower.contains(&pat2) {
            score += 80;
        }
    }

    score
}

/// 1. OpenSubtitles v3 (Stremio public endpoint — zero API key, supports 64-bit video hash!)
/// Returns `(matching_candidates, optional_hash_matched_reference_url)`
pub async fn search_opensubtitles_v3(
    client: &Client,
    media: &ParsedMedia,
    imdb_id: &str,
    video_hash: Option<(&str, u64)>,
    languages: &[&'static LangSpec],
) -> (Vec<SubtitleCandidate>, Option<String>) {
    let media_type = if media.is_series { "series" } else { "movie" };
    let id_part = if media.is_series {
        let s = media.season.unwrap_or(1);
        let e = media.episode.unwrap_or(1);
        format!("{imdb_id}:{s}:{e}")
    } else {
        imdb_id.to_string()
    };

    let url = if let Some((hash, size)) = video_hash {
        let encoded_name = urlencoding::encode(&media.raw_filename);
        format!(
            "https://opensubtitles-v3.strem.io/subtitles/{media_type}/{id_part}/videoHash={hash}&videoSize={size}&filename={encoded_name}.json"
        )
    } else {
        format!("https://opensubtitles-v3.strem.io/subtitles/{media_type}/{id_part}.json")
    };

    let Ok(resp) = client.get(&url).send().await else {
        return (Vec::new(), None);
    };
    let Ok(ok) = resp.error_for_status() else {
        return (Vec::new(), None);
    };
    let Ok(body) = ok.json::<OsStremioResp>().await else {
        return (Vec::new(), None);
    };

    let mut out = Vec::new();
    let mut hash_ref_url: Option<String> = None;

    for sub in body.subtitles.unwrap_or_default() {
        let is_hash = sub.m.as_deref() == Some("h");
        if is_hash && hash_ref_url.is_none() {
            hash_ref_url = Some(sub.url.clone());
        }

        let lang_code = sub.lang.to_lowercase();
        let Some(spec) = languages
            .iter()
            .copied()
            .find(|l| l.iso2 == lang_code || l.iso1 == lang_code)
        else {
            continue;
        };

        let rel = sub
            .movie_release_name
            .filter(|s| !s.trim().is_empty())
            .or(sub.subtitle_file_name)
            .unwrap_or_else(|| format!("OpenSubtitles #{}", sub.id));

        let score = score_release_match(&rel, media, is_hash) + 20;
        out.push(SubtitleCandidate {
            source: "OpenSubtitles".into(),
            language: spec.iso1.to_string(),
            release_name: rel,
            download_url: sub.url,
            is_zip_hint: false,
            hash_matched: is_hash,
            score,
        });
    }

    (out, hash_ref_url)
}

/// 2. Subf2m (full live Subscene archive + new Arabic/English/Anime uploads — zero API key!)
pub async fn search_subf2m(
    client: &Client,
    media: &ParsedMedia,
    languages: &[&'static LangSpec],
) -> Vec<SubtitleCandidate> {
    let mut search_query = media.clean_title.clone();
    if let Some(season) = media.season {
        let ordinal = match season {
            1 => "First Season",
            2 => "Second Season",
            3 => "Third Season",
            4 => "Fourth Season",
            5 => "Fifth Season",
            _ => "",
        };
        if !ordinal.is_empty() {
            search_query = format!("{} {ordinal}", media.clean_title);
        }
    }

    let search_url = format!(
        "https://subf2m.co/subtitles/searchbytitle?query={}",
        urlencoding::encode(&search_query)
    );
    let html = match client.get(&search_url).send().await {
        Ok(r) if r.status().is_success() => r.text().await.unwrap_or_default(),
        _ => return Vec::new(),
    };

    // Fallback to clean title without season ordinal if nothing found
    let title_slug = pick_best_subf2m_slug(&html, media);
    let title_slug = match title_slug {
        Some(s) => s,
        None if search_query != media.clean_title => {
            let fallback_url = format!(
                "https://subf2m.co/subtitles/searchbytitle?query={}",
                urlencoding::encode(&media.clean_title)
            );
            let h2 = match client.get(&fallback_url).send().await {
                Ok(r) if r.status().is_success() => r.text().await.unwrap_or_default(),
                _ => return Vec::new(),
            };
            match pick_best_subf2m_slug(&h2, media) {
                Some(s) => s,
                None => return Vec::new(),
            }
        }
        None => return Vec::new(),
    };

    let dl_re = Regex::new(r#"href=['"](/subtitles/[^'"]+/\d+)['"]"#).unwrap();
    let rel_re = Regex::new(r#"(?s)<ul class=['"]scrolllist['"]>(.*?)</ul>"#).unwrap();
    let li_re = Regex::new(r#"(?s)<li[^>]*>(.*?)</li>"#).unwrap();

    let mut out = Vec::new();
    for spec in languages {
        let lang_url = format!("https://subf2m.co{title_slug}/{}", spec.subf2m);
        let page = match client.get(&lang_url).send().await {
            Ok(r) if r.status().is_success() => r.text().await.unwrap_or_default(),
            _ => continue,
        };

        // Split by top-level subtitle <li class='item...'> blocks cleanly (handles nested <li> inside scrolllist)
        let split_marker = if page.contains("<li class='item") {
            "<li class='item"
        } else {
            "<li class=\"item"
        };
        for block in page.split(split_marker).skip(1) {
            let Some(dl_cap) = dl_re.captures(block) else {
                continue;
            };
            let sub_path = &dl_cap[1];

            let mut releases = Vec::new();
            if let Some(rc) = rel_re.captures(block) {
                for lcap in li_re.captures_iter(&rc[1]) {
                    let t = decode_html_entities(lcap[1].trim());
                    if !t.is_empty() {
                        releases.push(t);
                    }
                }
            }
            let release_name = if releases.is_empty() {
                format!("Subf2m {}", spec.display)
            } else {
                releases.join(" / ")
            };

            let good_bonus = if block.contains("rate good") { 30 } else { 0 };
            let score = score_release_match(&release_name, media, false) + good_bonus + 15;

            out.push(SubtitleCandidate {
                source: "Subscene (Subf2m)".into(),
                language: spec.iso1.to_string(),
                release_name: releases
                    .first()
                    .cloned()
                    .unwrap_or_else(|| format!("Subscene {}", spec.display)),
                download_url: format!("https://subf2m.co{sub_path}/download"),
                is_zip_hint: true,
                hash_matched: false,
                score,
            });
        }
    }

    out
}

fn pick_best_subf2m_slug(html: &str, media: &ParsedMedia) -> Option<String> {
    let re = Regex::new(r#"href="(/subtitles/[a-z0-9\-]+)"[^>]*>([^<]+)<"#).unwrap();
    let target = media.clean_title.to_lowercase();
    let mut best: Option<(i32, String)> = None;

    for cap in re.captures_iter(html) {
        let path = cap[1].to_string();
        if path.contains("searchbytitle") || path == "/subtitles" {
            continue;
        }
        let label = decode_html_entities(cap[2].trim()).to_lowercase();
        let mut score = 0i32;

        if label.starts_with(&target) {
            score += 60;
        } else if label.contains(&target) {
            score += 35;
        }
        if let Some(y) = media.year {
            if label.contains(&y.to_string()) {
                score += 50;
            } else if label.contains(&(y - 1).to_string()) || label.contains(&(y + 1).to_string()) {
                score += 20;
            }
        }
        if let Some(s) = media.season {
            let s_words = match s {
                1 => "first",
                2 => "second",
                3 => "third",
                4 => "fourth",
                5 => "fifth",
                _ => "",
            };
            if (!s_words.is_empty() && label.contains(s_words))
                || label.contains(&format!("season {s}"))
            {
                score += 45;
            }
        }

        if score > 0 && best.as_ref().map(|(b, _)| score > *b).unwrap_or(true) {
            best = Some((score, path));
        }
    }

    best.map(|(_, p)| p)
}

/// 3. YIFY Subtitles (zero API key, movies only, great Arabic & English coverage!)
pub async fn search_yify_subtitles(
    client: &Client,
    media: &ParsedMedia,
    imdb_id: &str,
    languages: &[&'static LangSpec],
) -> Vec<SubtitleCandidate> {
    if media.is_series {
        return Vec::new();
    }
    let url = format!("https://yifysubtitles.ch/movie-imdb/{imdb_id}");
    let html = match client.get(&url).send().await {
        Ok(r) if r.status().is_success() => r.text().await.unwrap_or_default(),
        _ => return Vec::new(),
    };

    let row_re = Regex::new(
        r#"(?s)<tr[^>]*data-id="\d+"[^>]*>.*?<span class="label[^"]*">(-?\d+)</span>.*?<span class="sub-lang">([^<]+)</span>.*?href="/subtitles/([^"]+)"[^>]*>.*?<span class="text-muted">subtitle</span>\s*([^<]*)</a>"#,
    )
    .unwrap();

    let mut out = Vec::new();
    for cap in row_re.captures_iter(&html) {
        let rating: i32 = cap[1].parse().unwrap_or(0);
        let lang_name = cap[2].trim();
        let slug = cap[3].trim();
        let rel_name = decode_html_entities(cap[4].trim());

        let Some(spec) = languages
            .iter()
            .copied()
            .find(|l| l.yify.eq_ignore_ascii_case(lang_name))
        else {
            continue;
        };

        let display_rel = if rel_name.is_empty() {
            slug.to_string()
        } else {
            rel_name
        };

        let score = score_release_match(&display_rel, media, false) + rating.clamp(-10, 50) + 10;
        out.push(SubtitleCandidate {
            source: "YIFY Subtitles".into(),
            language: spec.iso1.to_string(),
            release_name: display_rel,
            download_url: format!("https://yifysubtitles.ch/subtitle/{slug}.zip"),
            is_zip_hint: true,
            hash_matched: false,
            score,
        });
    }

    out
}

/// 4. SubDL Official API v1 (uses user's free SubDL API key from Settings)
pub async fn search_subdl(
    client: &Client,
    media: &ParsedMedia,
    imdb_id: Option<&str>,
    api_key: &str,
    languages: &[&'static LangSpec],
) -> Vec<SubtitleCandidate> {
    let key = api_key.trim();
    if key.is_empty() {
        return Vec::new();
    }

    let lang_csv: String = languages
        .iter()
        .map(|l| l.subdl)
        .collect::<Vec<_>>()
        .join(",");

    let mut params: Vec<(&str, String)> = vec![
        ("api_key", key.to_string()),
        ("languages", lang_csv),
        ("subs_per_page", "30".to_string()),
        ("type", if media.is_series { "tv".into() } else { "movie".into() }),
    ];

    if let Some(id) = imdb_id {
        params.push(("imdb_id", id.to_string()));
    } else {
        params.push(("film_name", media.clean_title.clone()));
    }
    if let Some(y) = media.year {
        params.push(("year", y.to_string()));
    }
    if let Some(s) = media.season {
        params.push(("season_number", s.to_string()));
    }
    if let Some(e) = media.episode {
        params.push(("episode_number", e.to_string()));
    }

    let resp = match client
        .get("https://api.subdl.com/api/v1/subtitles")
        .query(&params)
        .send()
        .await
    {
        Ok(r) if r.status().is_success() => r,
        _ => return Vec::new(),
    };

    let Ok(body) = resp.json::<SubDlResp>().await else {
        return Vec::new();
    };
    if !body.status {
        return Vec::new();
    }

    let mut out = Vec::new();
    for sub in body.subtitles.unwrap_or_default() {
        let Some(raw_url) = sub.url.filter(|u| !u.is_empty()) else {
            continue;
        };
        let sub_lang = sub.lang.as_deref().unwrap_or("").to_lowercase();
        let Some(spec) = languages.iter().copied().find(|l| {
            l.subdl.eq_ignore_ascii_case(&sub_lang)
                || l.display.eq_ignore_ascii_case(&sub_lang)
                || l.iso1 == sub_lang
        }) else {
            continue;
        };

        let release = sub
            .release_name
            .filter(|s| !s.trim().is_empty())
            .or(sub.name)
            .unwrap_or_else(|| "SubDL".into());

        let full_url = if raw_url.starts_with("http") {
            raw_url
        } else {
            format!("https://dl.subdl.com{raw_url}")
        };

        let score = score_release_match(&release, media, false) + 35;
        out.push(SubtitleCandidate {
            source: "SubDL".into(),
            language: spec.iso1.to_string(),
            release_name: release,
            download_url: full_url,
            is_zip_hint: true,
            hash_matched: false,
            score,
        });
    }

    out
}

/// 5. Wyzie Subs Aggregator (optional free key from sub.wyzie.io/redeem)
pub async fn search_wyzie(
    client: &Client,
    media: &ParsedMedia,
    imdb_id: &str,
    api_key: &str,
    languages: &[&'static LangSpec],
) -> Vec<SubtitleCandidate> {
    let key = api_key.trim();
    if key.is_empty() {
        return Vec::new();
    }

    let mut out = Vec::new();
    for spec in languages {
        let mut params = vec![
            ("id", imdb_id.to_string()),
            ("language", spec.iso1.to_string()),
            ("key", key.to_string()),
        ];
        if let Some(s) = media.season {
            params.push(("season", s.to_string()));
        }
        if let Some(e) = media.episode {
            params.push(("episode", e.to_string()));
        }

        let Ok(resp) = client
            .get("https://sub.wyzie.ru/search")
            .query(&params)
            .send()
            .await
        else {
            continue;
        };
        if !resp.status().is_success() {
            continue;
        }
        let Ok(items) = resp.json::<Vec<WyzieSub>>().await else {
            continue;
        };

        for item in items {
            let rel = item
                .display
                .or(item.release)
                .unwrap_or_else(|| format!("Wyzie {}", spec.display));
            let score = score_release_match(&rel, media, false) + 25;
            out.push(SubtitleCandidate {
                source: format!("Wyzie ({})", item.source.unwrap_or_else(|| "Agg".into())),
                language: spec.iso1.to_string(),
                release_name: rel,
                download_url: item.url,
                is_zip_hint: false,
                hash_matched: false,
                score,
            });
        }
    }

    out
}

/// Downloads a subtitle URL (raw `.srt`/`.ass` OR `.zip` archive), extracts the best subtitle file
/// (matching episode number if inside a season pack), and decodes Windows codepages (like CP1256 Arabic!)
/// cleanly to UTF-8.
pub async fn download_and_extract_subtitle(
    client: &Client,
    url: &str,
    language: &str,
    media: &ParsedMedia,
) -> Option<(String, String)> {
    let resp = client.get(url).send().await.ok()?.error_for_status().ok()?;
    let bytes = resp.bytes().await.ok()?;
    if bytes.len() < 32 {
        return None;
    }

    // Check ZIP magic header: PK\x03\x04
    if bytes.len() >= 4 && &bytes[0..4] == b"PK\x03\x04" {
        let (raw_sub_bytes, ext) = extract_best_sub_from_zip(&bytes, media)?;
        let decoded = decode_subtitle_bytes(&raw_sub_bytes, language);
        if decoded.trim().len() < 20 {
            return None;
        }
        return Some((decoded, ext));
    }

    // Reject HTML error pages accidentally returned as 200 OK
    let preview = String::from_utf8_lossy(&bytes[..bytes.len().min(200)]).to_lowercase();
    if preview.contains("<!doctype html") || preview.contains("<html") {
        return None;
    }

    let decoded = decode_subtitle_bytes(&bytes, language);
    if decoded.trim().len() < 20 {
        return None;
    }
    let ext = if decoded.contains("[Script Info]") || decoded.contains("Dialogue:") {
        "ass".to_string()
    } else if decoded.trim_start().starts_with("WEBVTT") {
        "vtt".to_string()
    } else {
        "srt".to_string()
    };

    Some((decoded, ext))
}

fn extract_best_sub_from_zip(zip_bytes: &[u8], media: &ParsedMedia) -> Option<(Vec<u8>, String)> {
    let cursor = Cursor::new(zip_bytes);
    let mut archive = zip::ZipArchive::new(cursor).ok()?;

    let mut best_idx: Option<(i32, usize, String)> = None;
    for i in 0..archive.len() {
        let Ok(file) = archive.by_index(i) else {
            continue;
        };
        if file.is_dir() {
            continue;
        }
        let name = file.name().to_string();
        if name.contains("__MACOSX") {
            continue;
        }
        let lower = name.to_lowercase();
        let ext = if lower.ends_with(".srt") {
            "srt"
        } else if lower.ends_with(".ass") {
            "ass"
        } else if lower.ends_with(".ssa") {
            "ssa"
        } else if lower.ends_with(".vtt") {
            "vtt"
        } else {
            continue;
        };

        let mut score = (file.size().min(500_000) / 1000) as i32;
        if ext == "srt" || ext == "ass" {
            score += 50;
        }
        if let (Some(s), Some(e)) = (media.season, media.episode) {
            let p1 = format!("s{s:02}e{e:02}");
            let p2 = format!("{s}x{e:02}");
            let p3 = format!("e{e:02}");
            if lower.contains(&p1) || lower.contains(&p2) {
                score += 500;
            } else if lower.contains(&p3) {
                score += 200;
            }
        }

        if best_idx.as_ref().map(|(b, _, _)| score > *b).unwrap_or(true) {
            best_idx = Some((score, i, ext.to_string()));
        }
    }

    let (_, idx, ext) = best_idx?;
    let mut entry = archive.by_index(idx).ok()?;
    let mut out = Vec::new();
    entry.read_to_end(&mut out).ok()?;
    Some((out, ext))
}

/// Decodes raw subtitle bytes to clean UTF-8, handling BOMs (UTF-8 / UTF-16LE / UTF-16BE)
/// and legacy language codepages (e.g. Windows-1256 for Arabic, Windows-1251 for Russian).
pub fn decode_subtitle_bytes(bytes: &[u8], language: &str) -> String {
    // 1. UTF-8 BOM
    if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
        return String::from_utf8_lossy(&bytes[3..]).to_string();
    }
    // 2. UTF-16 LE / BE BOM
    if bytes.starts_with(&[0xFF, 0xFE]) {
        let (cow, _, _) = encoding_rs::UTF_16LE.decode(&bytes[2..]);
        return cow.into_owned();
    }
    if bytes.starts_with(&[0xFE, 0xFF]) {
        let (cow, _, _) = encoding_rs::UTF_16BE.decode(&bytes[2..]);
        return cow.into_owned();
    }
    // 3. Valid UTF-8 directly
    if let Ok(utf8) = std::str::from_utf8(bytes) {
        return utf8.to_string();
    }
    // 4. Language-specific legacy codepage fallback (critical for Arabic CP1256!)
    let enc = match language.to_lowercase().as_str() {
        "ar" | "ara" | "fa" | "per" => encoding_rs::WINDOWS_1256,
        "ru" | "rus" => encoding_rs::WINDOWS_1251,
        "tr" | "tur" => encoding_rs::WINDOWS_1254,
        "pl" | "pol" => encoding_rs::WINDOWS_1250,
        "ja" | "jpn" => encoding_rs::SHIFT_JIS,
        "zh" | "chi" => encoding_rs::GBK,
        "ko" | "kor" => encoding_rs::EUC_KR,
        _ => encoding_rs::WINDOWS_1252,
    };
    let (cow, _, _) = enc.decode(bytes);
    cow.into_owned()
}

#[derive(Debug, Deserialize)]
struct OsStremioResp {
    subtitles: Option<Vec<OsStremioSub>>,
}

#[derive(Debug, Deserialize)]
struct OsStremioSub {
    id: String,
    url: String,
    lang: String,
    m: Option<String>,
    #[serde(rename = "subtitleFileName")]
    subtitle_file_name: Option<String>,
    #[serde(rename = "movieReleaseName")]
    movie_release_name: Option<String>,
}

#[derive(Debug, Deserialize)]
struct SubDlResp {
    #[serde(default)]
    status: bool,
    subtitles: Option<Vec<SubDlItem>>,
}

#[derive(Debug, Deserialize)]
struct SubDlItem {
    release_name: Option<String>,
    name: Option<String>,
    lang: Option<String>,
    url: Option<String>,
}

#[derive(Debug, Deserialize)]
struct WyzieSub {
    url: String,
    display: Option<String>,
    release: Option<String>,
    source: Option<String>,
}
