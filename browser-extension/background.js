// DebridRelay Browser Integration v1.2.0 — Manifest V3 Background Worker
// Works in Chrome, Edge, Brave, Opera, Vivaldi (Service Worker) & Firefox (MV3 Event Page).

const ext = globalThis.browser ?? globalThis.chrome;
const IS_CHROMIUM = Boolean(
  globalThis.chrome &&
    globalThis.chrome.downloads &&
    globalThis.chrome.downloads.onDeterminingFilename
);

const DEFAULT_PORT = 45821;
const DEFAULT_SETTINGS = {
  enabled: true,
  showVideoPopup: true, // Floating "Download video" button on web pages (set false to always hide & use toolbar popup)
  minSizeKb: 0, // 0 = catch ALL files (PDFs, images, installers, archives, videos)
  excludedDomains: [],
  customPort: 0,
  customToken: "",
};

const handledDownloadIds = new Set();
const tabMediaMap = new Map(); // tabId -> Map<normalizedUrl, MediaEntry>
const tabUrlMap = new Map(); // tabId -> last known top-level URL
let cachedBundledConfig = null;

async function loadBundledConfig() {
  if (cachedBundledConfig) return cachedBundledConfig;
  try {
    const url = ext.runtime.getURL("bridge-config.json");
    const resp = await fetch(url, { cache: "no-store" });
    if (resp.ok) {
      const data = await resp.json();
      cachedBundledConfig = {
        port: Number(data?.port) >= 1024 ? Number(data.port) : DEFAULT_PORT,
        token: typeof data?.token === "string" ? data.token.trim() : "",
      };
      return cachedBundledConfig;
    }
  } catch {
    // Fallback to defaults if config file not present
  }
  cachedBundledConfig = { port: DEFAULT_PORT, token: "" };
  return cachedBundledConfig;
}

async function getStoredSettings() {
  const data = await ext.storage.local.get(["settings", "recentCaptures"]);
  const merged = {
    ...DEFAULT_SETTINGS,
    ...(data.settings || {}),
  };
  if (typeof merged.showVideoPopup !== "boolean") {
    merged.showVideoPopup = true;
  }
  if (!Array.isArray(merged.excludedDomains)) {
    merged.excludedDomains = [];
  }
  const recentCaptures = Array.isArray(data.recentCaptures) ? data.recentCaptures : [];
  return { settings: merged, recentCaptures };
}

async function saveStoredSettings(patch) {
  const { settings } = await getStoredSettings();
  const next = { ...settings, ...patch };
  await ext.storage.local.set({ settings: next });
  await updateBadgeFromStatus(next);

  // Broadcast floating-popup preference change to all open tabs immediately
  if (Object.prototype.hasOwnProperty.call(patch, "showVideoPopup")) {
    try {
      const tabs = await ext.tabs.query({});
      for (const tab of tabs) {
        if (typeof tab.id === "number") {
          const videos = getTabVideosList(tab.id);
          ext.tabs
            .sendMessage(tab.id, {
              type: "videosUpdated",
              videos,
              showVideoPopup: next.showVideoPopup,
            })
            .catch(() => {});
        }
      }
    } catch {
      // Ignore tab broadcast failures
    }
  }
  return next;
}

async function resolveBridgeEndpoint(settings) {
  const bundled = await loadBundledConfig();
  const port =
    Number(settings.customPort) >= 1024 && Number(settings.customPort) <= 65535
      ? Number(settings.customPort)
      : bundled.port || DEFAULT_PORT;
  const token =
    typeof settings.customToken === "string" && settings.customToken.trim().length > 0
      ? settings.customToken.trim()
      : bundled.token || "";
  return { port, token, baseUrl: `http://127.0.0.1:${port}` };
}

async function bridgeFetch(endpoint, path, options = {}, timeoutMs = 1800) {
  const controller = new AbortController();
  const timer = setTimeout(() => controller.abort(), timeoutMs);
  try {
    const headers = new Headers(options.headers || {});
    if (endpoint.token) {
      headers.set("X-DebridRelay-Token", endpoint.token);
    }
    if (options.body && !headers.has("Content-Type")) {
      headers.set("Content-Type", "application/json");
    }
    const resp = await fetch(`${endpoint.baseUrl}${path}`, {
      ...options,
      headers,
      signal: controller.signal,
    });
    const text = await resp.text();
    let json = null;
    try {
      json = text ? JSON.parse(text) : null;
    } catch {
      json = null;
    }
    return { ok: resp.ok, status: resp.status, data: json, raw: text };
  } catch (err) {
    return {
      ok: false,
      status: 0,
      data: null,
      error: err?.name === "AbortError" ? "Timed out" : String(err?.message || err),
    };
  } finally {
    clearTimeout(timer);
  }
}

function detectBrowserName() {
  const ua = String(navigator.userAgent || "");
  if (!IS_CHROMIUM || /Firefox\//i.test(ua)) return "Firefox";
  if (/Edg\//i.test(ua)) return "Microsoft Edge";
  if (/OPR\//i.test(ua)) return "Opera";
  if (/Vivaldi\//i.test(ua)) return "Vivaldi";
  if (globalThis.navigator?.brave) return "Brave";
  return "Chrome";
}

async function pingBridge(settings) {
  const endpoint = await resolveBridgeEndpoint(settings);
  const res = await bridgeFetch(endpoint, "/api/v1/ping", { method: "GET" }, 1200);
  if (res.ok && res.data?.ok) {
    return {
      connected: true,
      authError: false,
      needsPair: false,
      appRunning: true,
      enabledInApp: res.data.enabled !== false,
      version: res.data.version || "",
      activeDownloads: Number(res.data.active_downloads || 0),
      totalSpeedBps: Number(res.data.total_speed_bps || 0),
      port: endpoint.port,
    };
  }
  if (res.status === 401 || res.status === 403) {
    const canAutoPair = Boolean(res.data?.needs_pair || res.status === 401);
    return {
      connected: false,
      authError: true,
      needsPair: canAutoPair,
      appRunning: true,
      enabledInApp: false,
      port: endpoint.port,
      error: endpoint.token
        ? "Token mismatch — click Connect to pair with DebridRelay."
        : "Not paired yet — click Connect, then click Allow in DebridRelay.",
    };
  }
  return {
    connected: false,
    authError: !endpoint.token,
    needsPair: !endpoint.token,
    appRunning: false,
    enabledInApp: false,
    port: endpoint.port,
    error: "DebridRelay is not running (browser downloads active).",
  };
}

async function startOneClickPairing(settings) {
  const endpoint = await resolveBridgeEndpoint(settings);
  const req = await bridgeFetch(
    { ...endpoint, token: "" },
    "/api/v1/pair/request",
    {
      method: "POST",
      body: JSON.stringify({ browser: detectBrowserName() }),
    },
    3000
  );
  if (!req.ok || !req.data?.request_id) {
    return {
      ok: false,
      status: "unavailable",
      error:
        req.data?.error ||
        (req.status === 404
          ? "Update DebridRelay desktop to v0.14.1+ or paste the token from Settings."
          : "Open DebridRelay desktop app first, then click Connect."),
    };
  }

  const reqId = req.data.request_id;
  const deadline = Date.now() + 65000;
  while (Date.now() < deadline) {
    await new Promise((r) => setTimeout(r, 600));
    const poll = await bridgeFetch(
      { ...endpoint, token: "" },
      `/api/v1/pair/poll?id=${encodeURIComponent(reqId)}`,
      { method: "GET" },
      2500
    );
    if (!poll.ok || !poll.data) continue;
    if (poll.data.status === "approved" && typeof poll.data.token === "string" && poll.data.token) {
      const next = await saveStoredSettings({
        customToken: poll.data.token,
        customPort: Number(poll.data.port) >= 1024 ? Number(poll.data.port) : endpoint.port,
      });
      const status = await pingBridge(next);
      await updateBadgeFromStatus(next, status);
      return { ok: true, status: "approved", settings: next, bridgeStatus: status };
    }
    if (poll.data.status === "denied") {
      return { ok: false, status: "denied", error: "Connection request was denied in DebridRelay." };
    }
  }
  return { ok: false, status: "timeout", error: "Pairing timed out — click Connect to try again." };
}

async function updateTabVideoBadge(tabId) {
  try {
    const actionApi = ext.action || ext.browserAction;
    if (!actionApi || typeof tabId !== "number" || tabId < 0) return;
    const count = getTabVideosList(tabId).length;
    if (count > 0) {
      await actionApi.setBadgeText({ tabId, text: String(count) });
      await actionApi.setBadgeBackgroundColor({ tabId, color: "#E78A4E" });
    } else {
      await actionApi.setBadgeText({ tabId, text: "" });
    }
  } catch {
    // Ignore badge API errors on closed tabs
  }
}

async function updateBadgeFromStatus(settings, precomputedStatus = null) {
  try {
    const actionApi = ext.action || ext.browserAction;
    if (!actionApi) return;
    if (!settings.enabled) {
      await actionApi.setBadgeText({ text: "OFF" });
      await actionApi.setBadgeBackgroundColor({ color: "#52525B" });
      return;
    }
    const status = precomputedStatus || (await pingBridge(settings));
    if (status.connected && status.enabledInApp) {
      if (status.activeDownloads > 0) {
        await actionApi.setBadgeText({ text: String(status.activeDownloads) });
        await actionApi.setBadgeBackgroundColor({ color: "#E78A4E" });
      } else {
        await actionApi.setBadgeText({ text: "" });
      }
    } else if (status.authError) {
      await actionApi.setBadgeText({ text: "!" });
      await actionApi.setBadgeBackgroundColor({ color: "#B45309" });
    } else {
      await actionApi.setBadgeText({ text: "" });
    }
  } catch {
    // Ignore badge API errors
  }
}

function isHttpUrl(raw) {
  if (!raw || typeof raw !== "string") return false;
  const lower = raw.trim().toLowerCase();
  return lower.startsWith("http://") || lower.startsWith("https://");
}

function extractHostname(rawUrl) {
  try {
    return new URL(rawUrl).hostname.toLowerCase();
  } catch {
    return "";
  }
}

function isDomainExcluded(url, excludedDomains) {
  if (!Array.isArray(excludedDomains) || excludedDomains.length === 0) return false;
  const host = extractHostname(url);
  if (!host) return false;
  return excludedDomains.some((raw) => {
    const d = String(raw || "").trim().toLowerCase().replace(/^\*\./, "");
    return d && (host === d || host.endsWith(`.${d}`));
  });
}

function cleanSuggestedFilename(raw) {
  if (!raw || typeof raw !== "string") return "";
  const parts = raw.split(/[\\/]/).filter(Boolean);
  return parts.length > 0 ? parts[parts.length - 1].trim() : "";
}

function sanitizeVideoFilename(title, fallbackExt = "mp4", quality = "") {
  let clean = String(title || "")
    .replace(/[<>:"/\\|?*\x00-\x1f]/g, " ")
    .replace(/\s+/g, " ")
    .trim();
  if (clean.length > 110) clean = clean.slice(0, 110).trim();
  if (!clean) clean = "Video";
  if (quality && !clean.toLowerCase().includes(quality.toLowerCase())) {
    clean = `${clean} (${quality})`;
  }
  const lower = clean.toLowerCase();
  const extLower = fallbackExt.replace(/^\./, "").toLowerCase() || "mp4";
  if (!lower.endsWith(`.${extLower}`) && !/\.(mp4|mkv|webm|mov|m4v|avi|mp3|m4a|flac|ogg)$/.test(lower)) {
    clean = `${clean}.${extLower}`;
  }
  return clean;
}

function detectQualityTag(url, width = 0, height = 0) {
  const h = Number(height || 0);
  if (h >= 2100) return "4K";
  if (h >= 1400) return "1440p";
  if (h >= 1000) return "1080p";
  if (h >= 700) return "720p";
  if (h >= 460) return "480p";
  if (h >= 340) return "360p";
  const match = String(url || "").match(/(?:^|[^0-9])(2160|1440|1080|720|480|360)p?(?:[^0-9]|$)/i);
  if (match) {
    return match[1] === "2160" ? "4K" : `${match[1]}p`;
  }
  return "";
}

function getHeader(headers, name) {
  if (!Array.isArray(headers)) return "";
  const lower = name.toLowerCase();
  const found = headers.find((h) => h && h.name && h.name.toLowerCase() === lower);
  return found?.value ? String(found.value).trim() : "";
}

function parseContentRangeTotal(val) {
  if (!val) return 0;
  const m = String(val).match(/\/(\d+)\s*$/);
  return m ? Number(m[1]) || 0 : 0;
}

function parseFilenameFromUrl(rawUrl) {
  try {
    const u = new URL(rawUrl);
    const seg = decodeURIComponent(u.pathname.split("/").filter(Boolean).pop() || "");
    return seg;
  } catch {
    return "";
  }
}

function isNoisySegmentUrl(rawUrl) {
  const lower = String(rawUrl || "").toLowerCase();
  // Skip individual HLS/DASH media chunks and YouTube ciphered playback fragments
  if (lower.includes("googlevideo.com/videoplayback")) return true;
  const pathOnly = lower.split("?")[0].split("#")[0];
  if (/\.(ts|m4s|cmfv|cmfa|vtt|srt|jpg|jpeg|png|webp|gif|svg|css|js)$/.test(pathOnly)) return true;
  if (/\/(seg|segment|chunk|frag|fragment)[-_]?\d+/i.test(pathOnly)) return true;
  return false;
}

function isRestrictedVideoHost(rawUrl) {
  if (!IS_CHROMIUM) return false;
  const host = extractHostname(rawUrl);
  if (!host) return false;
  return (
    host === "youtube.com" ||
    host.endsWith(".youtube.com") ||
    host === "youtu.be" ||
    host === "googlevideo.com" ||
    host.endsWith(".googlevideo.com")
  );
}

function classifyMediaResponse(details) {
  if (!details || typeof details.tabId !== "number" || details.tabId < 0) return null;
  const url = details.url || "";
  if (!isHttpUrl(url)) return null;
  const host = extractHostname(url);
  if (host === "127.0.0.1" || host === "localhost") return null;
  if (isRestrictedVideoHost(url) || isRestrictedVideoHost(tabUrlMap.get(details.tabId) || "")) {
    return null;
  }
  if (isNoisySegmentUrl(url)) return null;

  const status = Number(details.statusCode || 0);
  if (status < 200 || status >= 300) return null;

  const contentType = getHeader(details.responseHeaders, "content-type")
    .split(";")[0]
    .trim()
    .toLowerCase();
  const contentLength = Number(getHeader(details.responseHeaders, "content-length") || 0);
  const rangeTotal = parseContentRangeTotal(getHeader(details.responseHeaders, "content-range"));
  const size = rangeTotal > 0 ? rangeTotal : contentLength;

  const pathOnly = url.split("?")[0].split("#")[0].toLowerCase();
  const isHls =
    contentType.includes("mpegurl") ||
    pathOnly.endsWith(".m3u8") ||
    pathOnly.endsWith(".m3u");

  if (isHls) {
    const quality = detectQualityTag(url);
    return {
      url,
      format: "HLS",
      ext: "mp4",
      mime: contentType || "application/vnd.apple.mpegurl",
      size: 0,
      quality,
      isStream: true,
      priority: pathOnly.includes("master") || pathOnly.includes("index") ? 3 : 2,
    };
  }

  const extMatch = pathOnly.match(/\.(mp4|mkv|webm|mov|m4v|avi|mp3|m4a|flac|ogg)$/);
  const isVideoMime = contentType.startsWith("video/") && contentType !== "video/mp2t";
  const isAudioMime = contentType.startsWith("audio/");

  if (isVideoMime || isAudioMime || extMatch) {
    // Ignore tiny preview sprites, sound pings, or ad trackers under 150 KB
    if (size > 0 && size < 150 * 1024) return null;
    const ext = extMatch
      ? extMatch[1]
      : contentType.includes("webm")
      ? "webm"
      : contentType.includes("matroska")
      ? "mkv"
      : contentType.includes("quicktime")
      ? "mov"
      : contentType.includes("mpeg") && isAudioMime
      ? "mp3"
      : contentType.includes("flac")
      ? "flac"
      : isAudioMime
      ? "m4a"
      : "mp4";
    const quality = detectQualityTag(url);
    return {
      url,
      format: ext.toUpperCase(),
      ext,
      mime: contentType || (isAudioMime ? "audio/mpeg" : "video/mp4"),
      size,
      quality,
      isStream: false,
      priority: isAudioMime ? 1 : 4,
    };
  }

  return null;
}

function getTabVideosList(tabId) {
  const bucket = tabMediaMap.get(tabId);
  if (!bucket || bucket.size === 0) return [];
  return Array.from(bucket.values())
    .sort((a, b) => {
      if ((b.priority || 0) !== (a.priority || 0)) return (b.priority || 0) - (a.priority || 0);
      if ((b.size || 0) !== (a.size || 0)) return (b.size || 0) - (a.size || 0);
      return (b.seenAt || 0) - (a.seenAt || 0);
    })
    .slice(0, 12);
}

async function addDetectedMedia(tabId, entry) {
  if (typeof tabId !== "number" || tabId < 0 || !isHttpUrl(entry.url)) return;
  if (
    isRestrictedVideoHost(entry.url) ||
    isRestrictedVideoHost(entry.referrer || tabUrlMap.get(tabId) || "")
  ) {
    return;
  }
  let bucket = tabMediaMap.get(tabId);
  if (!bucket) {
    bucket = new Map();
    tabMediaMap.set(tabId, bucket);
  }

  // Deduplicate by URL without volatile range params
  const key = entry.url.replace(/([?&])(range|bytestart|byteend)=[^&]*/gi, "");
  const existing = bucket.get(key);
  let tabTitle = existing?.tabTitle || "";
  let tabUrl = existing?.referrer || tabUrlMap.get(tabId) || "";

  if (!tabTitle || !tabUrl) {
    try {
      const tab = await ext.tabs.get(tabId);
      if (tab?.title) tabTitle = tab.title;
      if (tab?.url && isHttpUrl(tab.url)) tabUrl = tab.url;
    } catch {
      // Tab may have closed
    }
  }

  const urlName = parseFilenameFromUrl(entry.url);
  const genericUrlName =
    !urlName ||
    /^(master|index|playlist|video|stream|media|chunklist|manifest|play|file|download)\b/i.test(urlName) ||
    /^[a-f0-9_-]{18,}\./i.test(urlName);
  const baseTitle = !genericUrlName ? urlName : tabTitle || urlName || "Video";
  const quality = entry.quality || existing?.quality || "";
  const extName = entry.ext || existing?.ext || "mp4";
  const displayName = sanitizeVideoFilename(baseTitle, extName, quality);

  const merged = {
    id: existing?.id || `${Date.now().toString(36)}_${Math.random().toString(36).slice(2, 7)}`,
    url: entry.url,
    name: displayName,
    tabTitle,
    referrer: entry.referrer || tabUrl,
    format: entry.format || existing?.format || "MP4",
    ext: extName,
    mime: entry.mime || existing?.mime || "video/mp4",
    size: Math.max(Number(entry.size || 0), Number(existing?.size || 0)),
    quality,
    isStream: Boolean(entry.isStream || existing?.isStream),
    priority: Math.max(Number(entry.priority || 1), Number(existing?.priority || 1)),
    seenAt: Date.now(),
  };

  bucket.set(key, merged);
  if (bucket.size > 20) {
    const oldestKey = bucket.keys().next().value;
    if (oldestKey) bucket.delete(oldestKey);
  }

  const videos = getTabVideosList(tabId);
  await updateTabVideoBadge(tabId);

  try {
    const { settings } = await getStoredSettings();
    ext.tabs
      .sendMessage(tabId, {
        type: "videosUpdated",
        videos,
        showVideoPopup: settings.showVideoPopup,
      })
      .catch(() => {});
  } catch {
    // Ignore tabs without content script
  }
}

// ---- Network Video & HLS Sniffer (Read-only, zero slowdown) ----
if (ext.webRequest && ext.webRequest.onHeadersReceived) {
  try {
    ext.webRequest.onHeadersReceived.addListener(
      (details) => {
        const media = classifyMediaResponse(details);
        if (media) {
          addDetectedMedia(details.tabId, media);
        }
      },
      { urls: ["http://*/*", "https://*/*"] },
      ["responseHeaders"]
    );
  } catch {
    // Ignore if webRequest permission not granted yet
  }
}

// Clean up per-tab media list when navigating to a new page or closing the tab
if (ext.tabs && ext.tabs.onRemoved) {
  ext.tabs.onRemoved.addListener((tabId) => {
    tabMediaMap.delete(tabId);
    tabUrlMap.delete(tabId);
  });
}

if (ext.tabs && ext.tabs.onUpdated) {
  ext.tabs.onUpdated.addListener((tabId, changeInfo, tab) => {
    if (changeInfo.url && isHttpUrl(changeInfo.url)) {
      const prev = tabUrlMap.get(tabId);
      const prevNoHash = prev ? prev.split("#")[0] : "";
      const nextNoHash = changeInfo.url.split("#")[0];
      if (prevNoHash && prevNoHash !== nextNoHash) {
        tabMediaMap.delete(tabId);
        updateTabVideoBadge(tabId);
      }
      tabUrlMap.set(tabId, changeInfo.url);
    }
    if (changeInfo.status === "loading" && !changeInfo.url && tab?.url) {
      // Full reload of current page clears stale stream URLs
      tabMediaMap.delete(tabId);
      updateTabVideoBadge(tabId);
    }
  });
}

async function collectCookiesHeader(urls, incognito = false) {
  if (!ext.cookies || typeof ext.cookies.getAll !== "function") return "";
  let storeId = undefined;
  try {
    if (typeof ext.cookies.getAllCookieStores === "function" && incognito) {
      const stores = await ext.cookies.getAllCookieStores();
      const priv = stores.find((s) => s.id && s.id !== "0" && s.id !== "firefox-default");
      if (priv) storeId = priv.id;
    }
  } catch {
    // Ignore store lookup failures
  }

  const byName = new Map();
  const seenUrls = new Set();
  for (const rawUrl of urls) {
    if (!isHttpUrl(rawUrl) || seenUrls.has(rawUrl)) continue;
    seenUrls.add(rawUrl);
    try {
      const query = storeId ? { url: rawUrl, storeId } : { url: rawUrl };
      const list = await ext.cookies.getAll(query);
      if (Array.isArray(list)) {
        for (const c of list) {
          if (c && c.name && !byName.has(c.name)) {
            byName.set(c.name, `${c.name}=${c.value}`);
          }
        }
      }
    } catch {
      // Ignore cookie permission errors on restricted origins
    }
  }
  return Array.from(byName.values()).join("; ");
}

async function recordCapture(entry) {
  try {
    const { recentCaptures } = await getStoredSettings();
    const next = [entry, ...recentCaptures].slice(0, 12);
    await ext.storage.local.set({ recentCaptures: next });
  } catch {
    // Ignore storage errors
  }
}

async function sendDownloadToDebridRelay({
  url,
  fallbackUrl,
  filename,
  referrer,
  fileSize,
  mime,
  incognito,
}) {
  const { settings } = await getStoredSettings();
  const endpoint = await resolveBridgeEndpoint(settings);
  if (!endpoint.token) {
    return { sent: false, reason: "no_token" };
  }

  const targetUrl = isHttpUrl(url) ? url : fallbackUrl;
  if (!isHttpUrl(targetUrl)) {
    return { sent: false, reason: "non_http" };
  }

  const cookieUrls = [targetUrl];
  if (
    isHttpUrl(fallbackUrl) &&
    fallbackUrl !== targetUrl &&
    extractHostname(fallbackUrl) === extractHostname(targetUrl)
  ) {
    cookieUrls.push(fallbackUrl);
  }
  if (
    isHttpUrl(referrer) &&
    extractHostname(referrer) === extractHostname(targetUrl)
  ) {
    cookieUrls.push(referrer);
  }
  const cookies = await collectCookiesHeader(cookieUrls, incognito);

  const payload = {
    url: targetUrl,
    filename: cleanSuggestedFilename(filename) || undefined,
    referrer: isHttpUrl(referrer) ? referrer : undefined,
    user_agent: navigator.userAgent || undefined,
    cookies: cookies || undefined,
    file_size: typeof fileSize === "number" && fileSize > 0 ? fileSize : undefined,
    mime: typeof mime === "string" && mime ? mime : undefined,
  };

  const res = await bridgeFetch(
    endpoint,
    "/api/v1/download",
    {
      method: "POST",
      body: JSON.stringify(payload),
    },
    2200
  );

  if (res.ok && res.data?.ok) {
    await recordCapture({
      id: res.data.id || String(Date.now()),
      name: res.data.name || payload.filename || extractHostname(targetUrl) || "Download",
      host: extractHostname(targetUrl),
      size: payload.file_size || 0,
      at: Date.now(),
    });
    return { sent: true, data: res.data };
  }

  return {
    sent: false,
    status: res.status,
    reason: res.status === 503 ? "disabled_in_app" : res.error || "bridge_unreachable",
  };
}

async function sendMagnetToDebridRelay(url) {
  const { settings } = await getStoredSettings();
  const endpoint = await resolveBridgeEndpoint(settings);
  if (!endpoint.token) {
    return { sent: false, reason: "no_token" };
  }
  const res = await bridgeFetch(
    endpoint,
    "/api/v1/magnet",
    {
      method: "POST",
      body: JSON.stringify({ url }),
    },
    2200
  );
  return { sent: Boolean(res.ok && res.data?.ok), data: res.data };
}

function shouldInterceptItem(item, settings) {
  if (!settings.enabled) return false;
  const targetUrl = isHttpUrl(item.finalUrl) ? item.finalUrl : item.url;
  if (!isHttpUrl(targetUrl)) return false;
  const host = extractHostname(targetUrl);
  if (host === "127.0.0.1" || host === "localhost") return false;
  if (isDomainExcluded(targetUrl, settings.excludedDomains)) return false;
  if (item.referrer && isDomainExcluded(item.referrer, settings.excludedDomains)) return false;

  const minBytes = Math.max(0, Number(settings.minSizeKb || 0)) * 1024;
  if (minBytes > 0 && typeof item.fileSize === "number" && item.fileSize > 0 && item.fileSize < minBytes) {
    return false;
  }
  return true;
}

// ---- Chromium Download Interception ----
if (IS_CHROMIUM) {
  chrome.downloads.onDeterminingFilename.addListener((item, suggest) => {
    if (!item || handledDownloadIds.has(item.id)) {
      return false;
    }
    const targetUrl = isHttpUrl(item.finalUrl) ? item.finalUrl : item.url;
    if (!isHttpUrl(targetUrl)) {
      return false;
    }

    handledDownloadIds.add(item.id);
    setTimeout(() => handledDownloadIds.delete(item.id), 30000);

    (async () => {
      try {
        const { settings } = await getStoredSettings();
        if (!shouldInterceptItem(item, settings)) {
          suggest();
          return;
        }

        const result = await sendDownloadToDebridRelay({
          url: targetUrl,
          fallbackUrl: item.url,
          filename: item.filename,
          referrer: item.referrer,
          fileSize: item.fileSize,
          mime: item.mime,
          incognito: Boolean(item.incognito),
        });

        if (result.sent) {
          try {
            await chrome.downloads.cancel(item.id);
          } catch {}
          try {
            await chrome.downloads.erase({ id: item.id });
          } catch {}
          updateBadgeFromStatus(settings);
        } else {
          suggest();
        }
      } catch {
        try {
          suggest();
        } catch {}
      }
    })();

    return true;
  });
} else if (ext.downloads && ext.downloads.onCreated) {
  // ---- Firefox Download Interception ----
  ext.downloads.onCreated.addListener(async (item) => {
    if (!item || handledDownloadIds.has(item.id)) return;
    const targetUrl = isHttpUrl(item.finalUrl) ? item.finalUrl : item.url;
    if (!isHttpUrl(targetUrl)) return;

    handledDownloadIds.add(item.id);
    setTimeout(() => handledDownloadIds.delete(item.id), 30000);

    const { settings } = await getStoredSettings();
    if (!shouldInterceptItem(item, settings)) return;

    try {
      await ext.downloads.pause(item.id);
    } catch {}

    const result = await sendDownloadToDebridRelay({
      url: targetUrl,
      fallbackUrl: item.url,
      filename: item.filename,
      referrer: item.referrer,
      fileSize: item.fileSize,
      mime: item.mime,
      incognito: Boolean(item.incognito),
    });

    if (result.sent) {
      try {
        await ext.downloads.cancel(item.id);
      } catch {}
      try {
        await ext.downloads.erase({ id: item.id });
      } catch {}
      updateBadgeFromStatus(settings);
    } else {
      try {
        await ext.downloads.resume(item.id);
      } catch {}
    }
  });
}

// ---- Right-Click Context Menus ----
function registerContextMenus() {
  if (!ext.contextMenus) return;
  try {
    ext.contextMenus.removeAll(() => {
      ext.contextMenus.create({
        id: "debridrelay-download-link",
        title: "Download with DebridRelay",
        contexts: ["link", "image", "video", "audio"],
      });
      ext.contextMenus.create({
        id: "debridrelay-send-magnet",
        title: "Send Magnet / Torrent to DebridRelay Cloud",
        contexts: ["link"],
        targetUrlPatterns: ["magnet:*", "*://*/*.torrent", "*://*/*.torrent?*"],
      });
    });
  } catch {
    // Ignore context menu setup errors
  }
}

if (ext.runtime && ext.runtime.onInstalled) {
  ext.runtime.onInstalled.addListener(() => {
    registerContextMenus();
    getStoredSettings().then(({ settings }) => updateBadgeFromStatus(settings));
  });
}
if (ext.runtime && ext.runtime.onStartup) {
  ext.runtime.onStartup.addListener(() => {
    registerContextMenus();
    getStoredSettings().then(({ settings }) => updateBadgeFromStatus(settings));
  });
}

if (ext.contextMenus && ext.contextMenus.onClicked) {
  ext.contextMenus.onClicked.addListener(async (info, tab) => {
    const rawUrl = info.linkUrl || info.srcUrl || "";
    if (!rawUrl) return;
    if (info.menuItemId === "debridrelay-send-magnet" || rawUrl.toLowerCase().startsWith("magnet:?")) {
      await sendMagnetToDebridRelay(rawUrl);
      return;
    }
    if (info.menuItemId === "debridrelay-download-link" && isHttpUrl(rawUrl)) {
      await sendDownloadToDebridRelay({
        url: rawUrl,
        fallbackUrl: rawUrl,
        filename: "",
        referrer: info.pageUrl || tab?.url || "",
        fileSize: 0,
        mime: "",
        incognito: Boolean(tab?.incognito),
      });
    }
  });
}

// ---- Popup & Content Script RPC Handler ----
ext.runtime.onMessage.addListener((msg, sender, sendResponse) => {
  (async () => {
    try {
      if (msg?.type === "getState") {
        const [{ settings, recentCaptures }, bundled] = await Promise.all([
          getStoredSettings(),
          loadBundledConfig(),
        ]);
        const status = await pingBridge(settings);
        await updateBadgeFromStatus(settings, status);
        let activeTabHost = "";
        let activeTabId = -1;
        let tabVideos = [];
        try {
          const tabs = await ext.tabs.query({ active: true, currentWindow: true });
          if (tabs && tabs[0]) {
            activeTabId = typeof tabs[0].id === "number" ? tabs[0].id : -1;
            if (tabs[0].url && isHttpUrl(tabs[0].url)) {
              activeTabHost = extractHostname(tabs[0].url);
            }
            if (activeTabId >= 0) {
              tabVideos = getTabVideosList(activeTabId);
            }
          }
        } catch {
          // Ignore tab query failure
        }
        sendResponse({
          ok: true,
          settings,
          bundled,
          status,
          recentCaptures,
          activeTabHost,
          activeTabId,
          tabVideos,
        });
        return;
      }

      if (msg?.type === "getTabVideos") {
        const tabId = sender?.tab?.id;
        const { settings } = await getStoredSettings();
        const videos = typeof tabId === "number" ? getTabVideosList(tabId) : [];
        sendResponse({ ok: true, videos, showVideoPopup: settings.showVideoPopup });
        return;
      }

      if (msg?.type === "reportDomVideos") {
        const tabId = sender?.tab?.id;
        const { settings } = await getStoredSettings();
        if (typeof tabId === "number" && Array.isArray(msg.videos)) {
          for (const v of msg.videos) {
            if (!v || !isHttpUrl(v.url) || isNoisySegmentUrl(v.url)) continue;
            const pathOnly = v.url.split("?")[0].split("#")[0].toLowerCase();
            const isHls = pathOnly.endsWith(".m3u8") || pathOnly.endsWith(".m3u");
            const extMatch = pathOnly.match(/\.(mp4|mkv|webm|mov|m4v|avi)$/);
            const extName = isHls ? "mp4" : extMatch ? extMatch[1] : "mp4";
            await addDetectedMedia(tabId, {
              url: v.url,
              referrer: v.pageUrl || sender?.tab?.url || "",
              format: isHls ? "HLS" : extName.toUpperCase(),
              ext: extName,
              mime: isHls ? "application/vnd.apple.mpegurl" : `video/${extName}`,
              size: 0,
              quality: detectQualityTag(v.url, v.width, v.height),
              isStream: isHls,
              priority: isHls ? 3 : 4,
            });
          }
        }
        const videos = typeof tabId === "number" ? getTabVideosList(tabId) : [];
        sendResponse({ ok: true, videos, showVideoPopup: settings.showVideoPopup });
        return;
      }

      if (msg?.type === "downloadMedia") {
        const media = msg.media;
        if (!media || !isHttpUrl(media.url)) {
          sendResponse({ ok: false, error: "Invalid media URL" });
          return;
        }
        const res = await sendDownloadToDebridRelay({
          url: media.url,
          fallbackUrl: media.url,
          filename: media.name || "",
          referrer: media.referrer || sender?.tab?.url || "",
          fileSize: Number(media.size || 0),
          mime: media.mime || "",
          incognito: Boolean(sender?.tab?.incognito),
        });
        sendResponse({ ok: res.sent, data: res.data, reason: res.reason });
        return;
      }

      if (msg?.type === "hideVideoPopupAlways") {
        const next = await saveStoredSettings({ showVideoPopup: false });
        sendResponse({ ok: true, settings: next });
        return;
      }

      if (msg?.type === "updateSettings") {
        const next = await saveStoredSettings(msg.patch || {});
        const status = await pingBridge(next);
        await updateBadgeFromStatus(next, status);
        sendResponse({ ok: true, settings: next, status });
        return;
      }

      if (msg?.type === "startPairing") {
        const { settings } = await getStoredSettings();
        const result = await startOneClickPairing(settings);
        sendResponse(result);
        return;
      }

      if (msg?.type === "testConnection") {
        cachedBundledConfig = null;
        const { settings } = await getStoredSettings();
        const status = await pingBridge(settings);
        await updateBadgeFromStatus(settings, status);
        sendResponse({ ok: true, status });
        return;
      }

      if (msg?.type === "clearRecent") {
        await ext.storage.local.set({ recentCaptures: [] });
        sendResponse({ ok: true });
        return;
      }

      sendResponse({ ok: false, error: "Unknown message type" });
    } catch (err) {
      sendResponse({ ok: false, error: String(err?.message || err) });
    }
  })();
  return true;
});
