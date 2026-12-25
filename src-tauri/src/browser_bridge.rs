use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager};
use tokio::sync::RwLock;

use debrid_core::models::{generate_bridge_token, DEFAULT_BROWSER_BRIDGE_PORT};
use debrid_core::AppEngine;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BrowserBridgeStatus {
    pub running: bool,
    pub enabled: bool,
    pub port: u16,
    pub token: String,
    pub extension_dir: String,
    pub firefox_extension_dir: String,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct BrowserCapturedEvent {
    pub id: String,
    pub name: String,
    pub host: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct BrowserPairRequestEvent {
    pub request_id: String,
    pub browser: String,
    pub origin: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PairDecision {
    Pending,
    Approved,
    Denied,
}

#[derive(Debug, Clone)]
struct PairEntry {
    origin: String,
    browser: String,
    created_at: Instant,
    decision: PairDecision,
}

const PAIR_REQUEST_TTL: Duration = Duration::from_secs(90);

#[derive(Clone)]
pub struct BrowserBridgeState {
    inner: Arc<RwLock<BridgeRuntime>>,
}

struct BridgeRuntime {
    running: bool,
    port: u16,
    extension_dir: PathBuf,
    firefox_extension_dir: PathBuf,
    error: Option<String>,
    pending_pairs: HashMap<String, PairEntry>,
}

impl BrowserBridgeState {
    pub fn new(extension_dir: PathBuf, port: u16) -> Self {
        let firefox_extension_dir = extension_dir.join("firefox");
        Self {
            inner: Arc::new(RwLock::new(BridgeRuntime {
                running: false,
                port,
                extension_dir,
                firefox_extension_dir,
                error: None,
                pending_pairs: HashMap::new(),
            })),
        }
    }

    pub async fn create_pair_request(&self, origin: String, browser: String) -> (String, String) {
        let mut rt = self.inner.write().await;
        rt.pending_pairs
            .retain(|_, entry| entry.created_at.elapsed() < PAIR_REQUEST_TTL);
        if let Some((existing_id, existing)) = rt
            .pending_pairs
            .iter_mut()
            .find(|(_, e)| e.origin == origin && e.decision == PairDecision::Pending)
        {
            existing.created_at = Instant::now();
            if !browser.is_empty() {
                existing.browser = browser;
            }
            return (existing_id.clone(), existing.browser.clone());
        }
        let id = generate_bridge_token();
        let clean_browser = if browser.trim().is_empty() {
            if origin.to_ascii_lowercase().starts_with("moz-extension://") {
                "Firefox".to_string()
            } else {
                "Browser".to_string()
            }
        } else {
            browser.trim().chars().take(40).collect()
        };
        rt.pending_pairs.insert(
            id.clone(),
            PairEntry {
                origin,
                browser: clean_browser.clone(),
                created_at: Instant::now(),
                decision: PairDecision::Pending,
            },
        );
        (id, clean_browser)
    }

    pub async fn respond_pair_request(&self, request_id: &str, approve: bool) -> bool {
        let mut rt = self.inner.write().await;
        rt.pending_pairs
            .retain(|_, entry| entry.created_at.elapsed() < PAIR_REQUEST_TTL);
        if let Some(entry) = rt.pending_pairs.get_mut(request_id) {
            entry.decision = if approve {
                PairDecision::Approved
            } else {
                PairDecision::Denied
            };
            entry.created_at = Instant::now();
            true
        } else {
            false
        }
    }

    pub async fn poll_pair_request(&self, request_id: &str, origin: &str) -> PairDecision {
        let mut rt = self.inner.write().await;
        rt.pending_pairs
            .retain(|_, entry| entry.created_at.elapsed() < PAIR_REQUEST_TTL);
        let Some(entry) = rt.pending_pairs.get(request_id) else {
            return PairDecision::Denied;
        };
        if entry.origin != origin {
            return PairDecision::Denied;
        }
        match entry.decision {
            PairDecision::Pending => PairDecision::Pending,
            PairDecision::Approved => {
                rt.pending_pairs.remove(request_id);
                PairDecision::Approved
            }
            PairDecision::Denied => {
                rt.pending_pairs.remove(request_id);
                PairDecision::Denied
            }
        }
    }

    pub async fn status(&self, engine: &AppEngine) -> BrowserBridgeStatus {
        let rt = self.inner.read().await;
        let settings = engine.get_settings().unwrap_or_default();
        BrowserBridgeStatus {
            running: rt.running,
            enabled: settings.browser_integration_enabled,
            port: rt.port,
            token: settings.browser_bridge_token,
            extension_dir: rt.extension_dir.to_string_lossy().to_string(),
            firefox_extension_dir: rt.firefox_extension_dir.to_string_lossy().to_string(),
            error: rt.error.clone(),
        }
    }

    pub async fn extension_dirs(&self) -> (PathBuf, PathBuf) {
        let rt = self.inner.read().await;
        (rt.extension_dir.clone(), rt.firefox_extension_dir.clone())
    }
}

/// Resolves the clean user-accessible directory where the ready-to-load browser extension is synced.
pub fn resolve_extension_dir(app_data_dir: &Path) -> PathBuf {
    #[cfg(target_os = "windows")]
    {
        if let Ok(local_app) = std::env::var("LOCALAPPDATA") {
            let trimmed = local_app.trim();
            if !trimmed.is_empty() {
                return PathBuf::from(trimmed)
                    .join("DebridRelay")
                    .join("browser-extension");
            }
        }
    }
    app_data_dir.join("browser-extension")
}

// Embedded MV3 extension assets (zero extra bundle config needed across Windows & Linux!)
#[cfg(not(any(target_os = "android", target_os = "ios")))]
const EXT_MANIFEST_CHROMIUM: &str = include_str!("../../browser-extension/manifest.json");
#[cfg(not(any(target_os = "android", target_os = "ios")))]
const EXT_MANIFEST_FIREFOX: &str = include_str!("../../browser-extension/manifest.firefox.json");
#[cfg(not(any(target_os = "android", target_os = "ios")))]
const EXT_BACKGROUND_JS: &str = include_str!("../../browser-extension/background.js");
#[cfg(not(any(target_os = "android", target_os = "ios")))]
const EXT_CONTENT_JS: &str = include_str!("../../browser-extension/content.js");
#[cfg(not(any(target_os = "android", target_os = "ios")))]
const EXT_POPUP_HTML: &str = include_str!("../../browser-extension/popup.html");
#[cfg(not(any(target_os = "android", target_os = "ios")))]
const EXT_POPUP_CSS: &str = include_str!("../../browser-extension/popup.css");
#[cfg(not(any(target_os = "android", target_os = "ios")))]
const EXT_POPUP_JS: &str = include_str!("../../browser-extension/popup.js");
#[cfg(not(any(target_os = "android", target_os = "ios")))]
const EXT_ICON_16: &[u8] = include_bytes!("../../browser-extension/icons/icon16.png");
#[cfg(not(any(target_os = "android", target_os = "ios")))]
const EXT_ICON_32: &[u8] = include_bytes!("../../browser-extension/icons/icon32.png");
#[cfg(not(any(target_os = "android", target_os = "ios")))]
const EXT_ICON_48: &[u8] = include_bytes!("../../browser-extension/icons/icon48.png");
#[cfg(not(any(target_os = "android", target_os = "ios")))]
const EXT_ICON_64: &[u8] = include_bytes!("../../browser-extension/icons/icon64.png");
#[cfg(not(any(target_os = "android", target_os = "ios")))]
const EXT_ICON_128: &[u8] = include_bytes!("../../browser-extension/icons/icon128.png");

/// Writes/updates the ready-to-load browser extension files (both Chromium & Firefox variants)
/// along with the auto-paired `bridge-config.json` so users never have to paste tokens manually.
#[cfg(not(any(target_os = "android", target_os = "ios")))]
pub fn sync_extension_files(extension_dir: &Path, port: u16, token: &str) -> std::io::Result<()> {
    let config_json = serde_json::to_string_pretty(&serde_json::json!({
        "port": if port >= 1024 { port } else { DEFAULT_BROWSER_BRIDGE_PORT },
        "token": token,
    }))
    .unwrap_or_else(|_| format!("{{\"port\":{port},\"token\":\"\"}}"));

    let write_variant = |dir: &Path, manifest: &str| -> std::io::Result<()> {
        let icons_dir = dir.join("icons");
        std::fs::create_dir_all(&icons_dir)?;
        std::fs::write(dir.join("manifest.json"), manifest.as_bytes())?;
        std::fs::write(dir.join("background.js"), EXT_BACKGROUND_JS.as_bytes())?;
        std::fs::write(dir.join("content.js"), EXT_CONTENT_JS.as_bytes())?;
        std::fs::write(dir.join("popup.html"), EXT_POPUP_HTML.as_bytes())?;
        std::fs::write(dir.join("popup.css"), EXT_POPUP_CSS.as_bytes())?;
        std::fs::write(dir.join("popup.js"), EXT_POPUP_JS.as_bytes())?;
        std::fs::write(dir.join("bridge-config.json"), config_json.as_bytes())?;
        std::fs::write(icons_dir.join("icon16.png"), EXT_ICON_16)?;
        std::fs::write(icons_dir.join("icon32.png"), EXT_ICON_32)?;
        std::fs::write(icons_dir.join("icon48.png"), EXT_ICON_48)?;
        std::fs::write(icons_dir.join("icon64.png"), EXT_ICON_64)?;
        std::fs::write(icons_dir.join("icon128.png"), EXT_ICON_128)?;
        Ok(())
    };

    write_variant(extension_dir, EXT_MANIFEST_CHROMIUM)?;
    write_variant(&extension_dir.join("firefox"), EXT_MANIFEST_FIREFOX)?;
    Ok(())
}

#[cfg(any(target_os = "android", target_os = "ios"))]
pub fn sync_extension_files(_extension_dir: &Path, _port: u16, _token: &str) -> std::io::Result<()> {
    Ok(())
}

#[cfg(any(target_os = "android", target_os = "ios"))]
pub fn spawn_bridge(_app: AppHandle, _state: BrowserBridgeState) {}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
pub fn spawn_bridge(app: AppHandle, state: BrowserBridgeState) {
    tauri::async_runtime::spawn(async move {
        let Some(engine) = app.try_state::<AppEngine>() else {
            return;
        };
        let (port, token) = match engine.ensure_browser_bridge_credentials().await {
            Ok(creds) => creds,
            Err(e) => {
                let mut rt = state.inner.write().await;
                rt.running = false;
                rt.error = Some(format!("Failed to initialize bridge credentials: {e}"));
                return;
            }
        };

        {
            let rt = state.inner.read().await;
            let _ = sync_extension_files(&rt.extension_dir, port, &token);
        }

        let bind_addr = format!("127.0.0.1:{port}");
        let listener = match tokio::net::TcpListener::bind(&bind_addr).await {
            Ok(l) => {
                let mut rt = state.inner.write().await;
                rt.running = true;
                rt.port = port;
                rt.error = None;
                tracing::info!("Browser integration bridge listening on http://{bind_addr}");
                l
            }
            Err(e) => {
                let mut rt = state.inner.write().await;
                rt.running = false;
                rt.port = port;
                rt.error = Some(format!("Port {port} unavailable: {e}"));
                tracing::warn!("Browser bridge failed to bind {bind_addr}: {e}");
                return;
            }
        };

        loop {
            let Ok((socket, _peer)) = listener.accept().await else {
                tokio::time::sleep(std::time::Duration::from_millis(100)).await;
                continue;
            };
            let app_clone = app.clone();
            tokio::spawn(async move {
                let _ = tokio::time::timeout(
                    std::time::Duration::from_secs(5),
                    handle_connection(socket, app_clone),
                )
                .await;
            });
        }
    });
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
mod server {
    use std::collections::HashMap;

    use serde::Deserialize;
    use tauri::{AppHandle, Emitter, Manager};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpStream;

    use debrid_core::AppEngine;

    use super::{
        BrowserBridgeState, BrowserCapturedEvent, BrowserPairRequestEvent, PairDecision,
    };

    const MAX_REQUEST_BYTES: usize = 256 * 1024;

    #[derive(Debug, Deserialize, Default)]
    struct BrowserPairPayload {
        #[serde(default)]
        browser: String,
    }

    #[derive(Debug, Deserialize)]
    struct BrowserDownloadPayload {
        url: String,
        #[serde(default)]
        filename: Option<String>,
        #[serde(default)]
        referrer: Option<String>,
        #[serde(default)]
        user_agent: Option<String>,
        #[serde(default)]
        cookies: Option<String>,
        #[serde(default)]
        headers: Option<HashMap<String, String>>,
    }

    #[derive(Debug, Deserialize)]
    struct BrowserMagnetPayload {
        url: String,
    }

    fn ct_eq(a: &str, b: &str) -> bool {
        let ab = a.as_bytes();
        let bb = b.as_bytes();
        if ab.len() != bb.len() || ab.is_empty() {
            return false;
        }
        let mut diff = 0u8;
        for (&x, &y) in ab.iter().zip(bb.iter()) {
            diff |= x ^ y;
        }
        diff == 0
    }

    fn allowed_origin(origin: Option<&str>) -> Option<&str> {
        let Some(raw) = origin else {
            return None;
        };
        let lower = raw.trim().to_ascii_lowercase();
        if lower.starts_with("chrome-extension://")
            || lower.starts_with("moz-extension://")
            || lower.starts_with("extension://")
        {
            Some(raw.trim())
        } else {
            None
        }
    }

    async fn write_response(
        socket: &mut TcpStream,
        status: u16,
        reason: &str,
        body: &str,
        cors_origin: Option<&str>,
    ) {
        let mut hdr = format!(
            "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json; charset=utf-8\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n",
            body.len()
        );
        if let Some(orig) = cors_origin {
            hdr.push_str(&format!(
                "Access-Control-Allow-Origin: {orig}\r\nAccess-Control-Allow-Methods: GET, POST, OPTIONS\r\nAccess-Control-Allow-Headers: Content-Type, X-DebridRelay-Token\r\nVary: Origin\r\n"
            ));
        }
        hdr.push_str("\r\n");
        let _ = socket.write_all(hdr.as_bytes()).await;
        if !body.is_empty() {
            let _ = socket.write_all(body.as_bytes()).await;
        }
        let _ = socket.flush().await;
    }

    pub async fn handle_connection(mut socket: TcpStream, app: AppHandle) {
        let mut buf = Vec::with_capacity(4096);
        let mut tmp = [0u8; 4096];
        let mut header_end: Option<usize> = None;
        let mut content_length: usize = 0;

        loop {
            let n = match socket.read(&mut tmp).await {
                Ok(0) => break,
                Ok(n) => n,
                Err(_) => return,
            };
            if buf.len().saturating_add(n) > MAX_REQUEST_BYTES {
                write_response(
                    &mut socket,
                    413,
                    "Payload Too Large",
                    r#"{"ok":false,"error":"Payload too large"}"#,
                    None,
                )
                .await;
                return;
            }
            buf.extend_from_slice(&tmp[..n]);

            if header_end.is_none() {
                if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                    header_end = Some(pos + 4);
                    let hdr_text = String::from_utf8_lossy(&buf[..pos]);
                    for line in hdr_text.lines().skip(1) {
                        if let Some((k, v)) = line.split_once(':') {
                            if k.trim().eq_ignore_ascii_case("content-length") {
                                content_length = v.trim().parse::<usize>().unwrap_or(0);
                            }
                        }
                    }
                    if content_length > MAX_REQUEST_BYTES {
                        write_response(
                            &mut socket,
                            413,
                            "Payload Too Large",
                            r#"{"ok":false,"error":"Payload too large"}"#,
                            None,
                        )
                        .await;
                        return;
                    }
                }
            }

            if let Some(end) = header_end {
                if buf.len() >= end.saturating_add(content_length) {
                    break;
                }
            }
        }

        let Some(end) = header_end else {
            return;
        };

        let head_str = String::from_utf8_lossy(&buf[..end - 4]);
        let mut lines = head_str.lines();
        let Some(req_line) = lines.next() else {
            return;
        };
        let mut parts = req_line.split_whitespace();
        let method = parts.next().unwrap_or("");
        let raw_path = parts.next().unwrap_or("/");
        let path = raw_path.split('?').next().unwrap_or(raw_path);

        let mut headers = HashMap::<String, String>::new();
        for line in lines {
            if let Some((k, v)) = line.split_once(':') {
                headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
            }
        }

        // Strict Origin check: block all web-page origins (`http://`, `https://`) from hitting localhost!
        let raw_origin = headers.get("origin").map(|s| s.as_str());
        if let Some(orig) = raw_origin {
            if allowed_origin(Some(orig)).is_none() {
                write_response(
                    &mut socket,
                    403,
                    "Forbidden",
                    r#"{"ok":false,"error":"Web origins are not permitted"}"#,
                    None,
                )
                .await;
                return;
            }
        }
        let cors_origin = allowed_origin(raw_origin);

        if method.eq_ignore_ascii_case("OPTIONS") {
            write_response(&mut socket, 204, "No Content", "", cors_origin).await;
            return;
        }

        let Some(engine) = app.try_state::<AppEngine>() else {
            write_response(
                &mut socket,
                503,
                "Service Unavailable",
                r#"{"ok":false,"error":"Engine unavailable"}"#,
                cors_origin,
            )
            .await;
            return;
        };

        let settings = engine.get_settings().unwrap_or_default();
        let body_slice = &buf[end..buf.len().min(end + content_length)];

        // One-click pairing flow for store-installed extensions (read-only package without pre-baked token).
        // Strictly restricted to `chrome-extension://` / `moz-extension://` / `extension://` origins AND
        // requires explicit user click on "Allow" inside the DebridRelay desktop window!
        if path == "/api/v1/pair/request" && method.eq_ignore_ascii_case("POST") {
            let Some(orig) = cors_origin else {
                write_response(
                    &mut socket,
                    403,
                    "Forbidden",
                    r#"{"ok":false,"error":"Extension origin required for pairing"}"#,
                    None,
                )
                .await;
                return;
            };
            if !settings.browser_integration_enabled {
                write_response(
                    &mut socket,
                    503,
                    "Service Unavailable",
                    r#"{"ok":false,"error":"Browser integration is disabled in DebridRelay"}"#,
                    cors_origin,
                )
                .await;
                return;
            }
            let Some(bridge) = app.try_state::<BrowserBridgeState>() else {
                write_response(
                    &mut socket,
                    503,
                    "Service Unavailable",
                    r#"{"ok":false,"error":"Bridge state unavailable"}"#,
                    cors_origin,
                )
                .await;
                return;
            };
            let payload: BrowserPairPayload =
                serde_json::from_slice(body_slice).unwrap_or_default();
            let (request_id, browser_label) = bridge
                .create_pair_request(orig.to_string(), payload.browser)
                .await;
            let _ = app.emit(
                "browser:pair-request",
                &BrowserPairRequestEvent {
                    request_id: request_id.clone(),
                    browser: browser_label,
                    origin: orig.to_string(),
                },
            );
            if let Some(win) = app.get_webview_window("main") {
                let _ = win.unminimize();
                let _ = win.show();
                let _ = win.set_focus();
            }
            let resp = serde_json::json!({
                "ok": true,
                "request_id": request_id,
                "status": "pending",
            })
            .to_string();
            write_response(&mut socket, 200, "OK", &resp, cors_origin).await;
            return;
        }

        if path == "/api/v1/pair/poll" && method.eq_ignore_ascii_case("GET") {
            let Some(orig) = cors_origin else {
                write_response(
                    &mut socket,
                    403,
                    "Forbidden",
                    r#"{"ok":false,"error":"Extension origin required"}"#,
                    None,
                )
                .await;
                return;
            };
            let query = raw_path.split_once('?').map(|(_, q)| q).unwrap_or("");
            let req_id = query
                .split('&')
                .find_map(|pair| pair.strip_prefix("id="))
                .unwrap_or("")
                .trim();
            let Some(bridge) = app.try_state::<BrowserBridgeState>() else {
                write_response(
                    &mut socket,
                    503,
                    "Service Unavailable",
                    r#"{"ok":false,"error":"Bridge state unavailable"}"#,
                    cors_origin,
                )
                .await;
                return;
            };
            let resp = match bridge.poll_pair_request(req_id, orig).await {
                PairDecision::Pending => serde_json::json!({
                    "ok": true,
                    "status": "pending",
                }),
                PairDecision::Approved => serde_json::json!({
                    "ok": true,
                    "status": "approved",
                    "token": settings.browser_bridge_token,
                    "port": settings.browser_bridge_port,
                }),
                PairDecision::Denied => serde_json::json!({
                    "ok": true,
                    "status": "denied",
                }),
            }
            .to_string();
            write_response(&mut socket, 200, "OK", &resp, cors_origin).await;
            return;
        }

        let supplied_token = headers
            .get("x-debridrelay-token")
            .map(|s| s.as_str())
            .unwrap_or("");
        if !ct_eq(supplied_token, settings.browser_bridge_token.trim()) {
            write_response(
                &mut socket,
                401,
                "Unauthorized",
                r#"{"ok":false,"error":"Invalid pairing token","needs_pair":true,"app":"DebridRelay"}"#,
                cors_origin,
            )
            .await;
            return;
        }

        match (method, path) {
            ("GET", "/api/v1/ping") => {
                let snap = engine.get_downloads_snapshot().await;
                let resp = serde_json::json!({
                    "ok": true,
                    "app": "DebridRelay",
                    "version": env!("CARGO_PKG_VERSION"),
                    "enabled": settings.browser_integration_enabled,
                    "active_downloads": snap.active_count,
                    "total_speed_bps": snap.total_speed_bytes_per_sec,
                })
                .to_string();
                write_response(&mut socket, 200, "OK", &resp, cors_origin).await;
            }
            ("POST", "/api/v1/download") => {
                if !settings.browser_integration_enabled {
                    write_response(
                        &mut socket,
                        503,
                        "Service Unavailable",
                        r#"{"ok":false,"error":"Browser integration is disabled in DebridRelay"}"#,
                        cors_origin,
                    )
                    .await;
                    return;
                }
                let payload: BrowserDownloadPayload = match serde_json::from_slice(body_slice) {
                    Ok(p) => p,
                    Err(e) => {
                        let resp = serde_json::json!({
                            "ok": false,
                            "error": format!("Invalid JSON payload: {e}"),
                        })
                        .to_string();
                        write_response(&mut socket, 400, "Bad Request", &resp, cors_origin).await;
                        return;
                    }
                };
                let trimmed_url = payload.url.trim().to_string();
                let lower_url = trimmed_url.to_ascii_lowercase();
                if !lower_url.starts_with("http://") && !lower_url.starts_with("https://") {
                    write_response(
                        &mut socket,
                        400,
                        "Bad Request",
                        r#"{"ok":false,"error":"Only http:// and https:// download URLs are supported"}"#,
                        cors_origin,
                    )
                    .await;
                    return;
                }

                let mut req_headers = payload.headers.unwrap_or_default();
                if let Some(cookies) = payload.cookies.filter(|s| !s.trim().is_empty()) {
                    req_headers.insert("cookie".into(), cookies);
                }
                if let Some(referer) = payload.referrer.filter(|s| !s.trim().is_empty()) {
                    req_headers.insert("referer".into(), referer);
                }
                if let Some(ua) = payload.user_agent.filter(|s| !s.trim().is_empty()) {
                    req_headers.insert("user-agent".into(), ua);
                }
                let headers_opt = if req_headers.is_empty() {
                    None
                } else {
                    Some(req_headers)
                };

                let clean_name = payload
                    .filename
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty());

                match engine
                    .enqueue_direct_download_with_headers(
                        trimmed_url,
                        clean_name,
                        None,
                        None,
                        None,
                        headers_opt,
                    )
                    .await
                {
                    Ok(task) => {
                        let _ = app.emit(
                            "browser:captured",
                            &BrowserCapturedEvent {
                                id: task.id.clone(),
                                name: task.name.clone(),
                                host: task.remote_host.clone(),
                            },
                        );
                        if settings.browser_bring_to_front {
                            if let Some(win) = app.get_webview_window("main") {
                                let _ = win.unminimize();
                                let _ = win.show();
                                let _ = win.set_focus();
                            }
                        }
                        let resp = serde_json::json!({
                            "ok": true,
                            "id": task.id,
                            "name": task.name,
                        })
                        .to_string();
                        write_response(&mut socket, 200, "OK", &resp, cors_origin).await;
                    }
                    Err(e) => {
                        let resp = serde_json::json!({
                            "ok": false,
                            "error": e.to_string(),
                        })
                        .to_string();
                        write_response(
                            &mut socket,
                            500,
                            "Internal Server Error",
                            &resp,
                            cors_origin,
                        )
                        .await;
                    }
                }
            }
            ("POST", "/api/v1/magnet") => {
                if !settings.browser_integration_enabled {
                    write_response(
                        &mut socket,
                        503,
                        "Service Unavailable",
                        r#"{"ok":false,"error":"Browser integration is disabled in DebridRelay"}"#,
                        cors_origin,
                    )
                    .await;
                    return;
                }
                let payload: BrowserMagnetPayload = match serde_json::from_slice(body_slice) {
                    Ok(p) => p,
                    Err(e) => {
                        let resp = serde_json::json!({
                            "ok": false,
                            "error": format!("Invalid JSON payload: {e}"),
                        })
                        .to_string();
                        write_response(&mut socket, 400, "Bad Request", &resp, cors_origin).await;
                        return;
                    }
                };
                let raw_url = payload.url.trim().to_string();
                let lower = raw_url.to_ascii_lowercase();
                if !lower.starts_with("magnet:?")
                    && !lower.starts_with("http://")
                    && !lower.starts_with("https://")
                {
                    write_response(
                        &mut socket,
                        400,
                        "Bad Request",
                        r#"{"ok":false,"error":"Unsupported link scheme"}"#,
                        cors_origin,
                    )
                    .await;
                    return;
                }

                let intake = crate::ExternalIntake {
                    kind: "magnet".into(),
                    value: raw_url,
                    file_name: None,
                    data_base64: None,
                };
                if let Some(pending) = app.try_state::<crate::PendingIntake>() {
                    if let Ok(mut g) = pending.0.lock() {
                        g.push(intake.clone());
                    }
                }
                let _ = app.emit("app:external-intake", &vec![intake]);
                if let Some(win) = app.get_webview_window("main") {
                    let _ = win.unminimize();
                    let _ = win.show();
                    let _ = win.set_focus();
                }
                write_response(&mut socket, 200, "OK", r#"{"ok":true}"#, cors_origin).await;
            }
            _ => {
                write_response(
                    &mut socket,
                    404,
                    "Not Found",
                    r#"{"ok":false,"error":"Unknown endpoint"}"#,
                    cors_origin,
                )
                .await;
            }
        }
    }
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
use server::handle_connection;
