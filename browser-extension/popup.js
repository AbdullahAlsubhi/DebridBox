const ext = globalThis.browser ?? globalThis.chrome;

const statusPill = document.getElementById("status-pill");
const statusText = document.getElementById("status-text");
const versionLabel = document.getElementById("version-label");
const activeBanner = document.getElementById("active-banner");
const activeText = document.getElementById("active-text");
const warnBanner = document.getElementById("warn-banner");
const warnText = document.getElementById("warn-text");
const pairBanner = document.getElementById("pair-banner");
const pairText = document.getElementById("pair-text");
const btnPair = document.getElementById("btn-pair");
const permBanner = document.getElementById("perm-banner");
const btnGrantPerms = document.getElementById("btn-grant-perms");
const videosCard = document.getElementById("videos-card");
const videosLabel = document.getElementById("videos-label");
const videosList = document.getElementById("videos-list");
const toggleEnabled = document.getElementById("toggle-enabled");
const toggleVideoPopup = document.getElementById("toggle-video-popup");
const minSizeSelect = document.getElementById("min-size-select");
const siteDivider = document.getElementById("site-divider");
const siteRow = document.getElementById("site-row");
const siteHostEl = document.getElementById("site-host");
const btnSkipSite = document.getElementById("btn-skip-site");
const recentList = document.getElementById("recent-list");
const btnClearRecent = document.getElementById("btn-clear-recent");
const inputPort = document.getElementById("input-port");
const inputToken = document.getElementById("input-token");
const btnSaveConn = document.getElementById("btn-save-conn");
const btnResetConn = document.getElementById("btn-reset-conn");

let currentState = null;

function formatBytes(bytes) {
  if (!bytes || bytes <= 0) return "";
  if (bytes >= 1024 * 1024 * 1024) return `${(bytes / (1024 * 1024 * 1024)).toFixed(2)} GB`;
  if (bytes >= 1024 * 1024) return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
  if (bytes >= 1024) return `${(bytes / 1024).toFixed(0)} KB`;
  return `${bytes} B`;
}

function formatSpeed(bps) {
  if (!bps || bps <= 0) return "0 KB/s";
  if (bps >= 1024 * 1024) return `${(bps / (1024 * 1024)).toFixed(1)} MB/s`;
  return `${(bps / 1024).toFixed(0)} KB/s`;
}

function renderStatus(status, enabled) {
  statusPill.classList.remove("online", "paused", "offline");
  warnBanner.classList.add("hidden");
  activeBanner.classList.add("hidden");
  pairBanner.classList.add("hidden");

  if (!enabled) {
    statusPill.classList.add("paused");
    statusText.textContent = "Paused";
  } else if (status?.connected && status?.enabledInApp) {
    statusPill.classList.add("online");
    statusText.textContent = "Connected";
    if (status.version) {
      versionLabel.textContent = `v${status.version} • 127.0.0.1:${status.port}`;
    }
    if (status.activeDownloads > 0) {
      activeBanner.classList.remove("hidden");
      const plural = status.activeDownloads === 1 ? "download" : "downloads";
      activeText.textContent = `${status.activeDownloads} active ${plural} • ${formatSpeed(status.totalSpeedBps)}`;
    }
  } else if (status?.connected && !status?.enabledInApp) {
    statusPill.classList.add("paused");
    statusText.textContent = "Disabled in App";
    warnBanner.classList.remove("hidden");
    warnText.textContent = "Browser integration is turned off in DebridRelay Settings.";
  } else if (status?.needsPair && status?.appRunning) {
    statusPill.classList.add("paused");
    statusText.textContent = "Pair Required";
    pairBanner.classList.remove("hidden");
    pairText.textContent = "Click Connect, then Allow in DebridRelay";
    btnPair.disabled = false;
    btnPair.textContent = "Connect";
  } else if (status?.authError && status?.appRunning) {
    statusPill.classList.add("offline");
    statusText.textContent = "Token Error";
    pairBanner.classList.remove("hidden");
    pairText.textContent = "Token mismatch — reconnect with DebridRelay";
    btnPair.disabled = false;
    btnPair.textContent = "Connect";
  } else {
    statusPill.classList.add("offline");
    statusText.textContent = "App Closed";
    warnBanner.classList.remove("hidden");
    warnText.textContent = "Open DebridRelay desktop app to connect (browser downloads active).";
  }
}

function renderTabVideos(videos) {
  videosList.textContent = "";
  if (!Array.isArray(videos) || videos.length === 0) {
    videosCard.classList.add("hidden");
    return;
  }
  videosCard.classList.remove("hidden");
  videosLabel.textContent = `Videos on this page (${videos.length})`;

  for (const video of videos.slice(0, 8)) {
    const row = document.createElement("div");
    row.className = "video-item";

    const info = document.createElement("div");
    info.className = "video-info";

    const name = document.createElement("div");
    name.className = "recent-name";
    name.dir = "auto";
    name.textContent = video.name || "Video";
    name.title = video.name || "";

    const parts = [video.format || "MP4"];
    if (video.quality) parts.push(video.quality);
    const sz = formatBytes(video.size);
    if (sz) parts.push(sz);

    const sub = document.createElement("div");
    sub.className = "video-sub";
    sub.textContent = parts.join(" • ");

    const dlBtn = document.createElement("button");
    dlBtn.type = "button";
    dlBtn.className = "btn-dl";
    dlBtn.textContent = "Download";
    dlBtn.addEventListener("click", async () => {
      dlBtn.disabled = true;
      dlBtn.textContent = "...";
      const res = await sendMsg({ type: "downloadMedia", media: video });
      if (res?.ok) {
        dlBtn.classList.add("sent");
        dlBtn.textContent = "Sent ✓";
        setTimeout(() => refresh(), 700);
      } else {
        dlBtn.disabled = false;
        dlBtn.textContent = "Failed";
        setTimeout(() => {
          dlBtn.textContent = "Download";
        }, 1800);
      }
    });

    info.append(name, sub);
    row.append(info, dlBtn);
    videosList.appendChild(row);
  }
}

function renderSiteToggle(host, excludedDomains) {
  if (!host || host === "localhost" || host === "127.0.0.1") {
    siteDivider.classList.add("hidden");
    siteRow.classList.add("hidden");
    return;
  }
  siteDivider.classList.remove("hidden");
  siteRow.classList.remove("hidden");
  siteHostEl.textContent = host;
  const skipped = excludedDomains.some((d) => d.toLowerCase() === host.toLowerCase());
  btnSkipSite.textContent = skipped ? "Skipped ✓" : "Skip site";
  btnSkipSite.classList.toggle("active", skipped);
}

function renderRecent(items) {
  recentList.textContent = "";
  if (!items || items.length === 0) {
    btnClearRecent.classList.add("hidden");
    const empty = document.createElement("div");
    empty.className = "empty";
    empty.textContent = "No browser downloads captured yet.";
    recentList.appendChild(empty);
    return;
  }
  btnClearRecent.classList.remove("hidden");
  for (const item of items.slice(0, 6)) {
    const row = document.createElement("div");
    row.className = "recent-item";

    const name = document.createElement("div");
    name.className = "recent-name";
    name.dir = "auto";
    name.textContent = item.name || "Download";
    name.title = item.name || "";

    const meta = document.createElement("div");
    meta.className = "recent-meta";
    meta.textContent = formatBytes(item.size) || item.host || "";

    row.appendChild(name);
    row.appendChild(meta);
    recentList.appendChild(row);
  }
}

async function sendMsg(payload) {
  return await ext.runtime.sendMessage(payload);
}

async function checkHostPermissions() {
  if (!ext.permissions || typeof ext.permissions.contains !== "function") {
    permBanner.classList.add("hidden");
    return;
  }
  try {
    const granted = await ext.permissions.contains({ origins: ["<all_urls>"] });
    permBanner.classList.toggle("hidden", Boolean(granted));
  } catch {
    permBanner.classList.add("hidden");
  }
}

btnPair.addEventListener("click", async () => {
  btnPair.disabled = true;
  btnPair.textContent = "Click Allow…";
  pairText.textContent = "Approve the prompt inside DebridRelay";
  const res = await sendMsg({ type: "startPairing" });
  if (res?.ok) {
    await refresh();
  } else {
    btnPair.disabled = false;
    btnPair.textContent = "Retry";
    pairText.textContent = res?.error || "Pairing failed — try again";
  }
});

btnGrantPerms.addEventListener("click", async () => {
  try {
    const granted = await ext.permissions.request({
      origins: ["<all_urls>", "http://127.0.0.1/*"],
    });
    if (granted) {
      permBanner.classList.add("hidden");
      await refresh();
    }
  } catch {
    // Ignore permission prompt cancellation
  }
});

async function refresh() {
  await checkHostPermissions();
  const res = await sendMsg({ type: "getState" });
  if (!res?.ok) return;
  currentState = res;
  toggleEnabled.checked = Boolean(res.settings.enabled);
  toggleVideoPopup.checked = res.settings.showVideoPopup !== false;
  minSizeSelect.value = String(res.settings.minSizeKb ?? 0);
  inputPort.value = String(res.settings.customPort || res.bundled?.port || 45821);
  inputToken.value = res.settings.customToken || "";
  inputToken.placeholder = res.bundled?.token ? "Auto-configured from DebridRelay" : "Paste pairing token";
  renderStatus(res.status, res.settings.enabled);
  renderTabVideos(res.tabVideos || []);
  renderSiteToggle(res.activeTabHost, res.settings.excludedDomains || []);
  renderRecent(res.recentCaptures || []);
}

toggleEnabled.addEventListener("change", async () => {
  const res = await sendMsg({
    type: "updateSettings",
    patch: { enabled: toggleEnabled.checked },
  });
  if (res?.ok) {
    currentState.settings = res.settings;
    renderStatus(res.status, res.settings.enabled);
  }
});

toggleVideoPopup.addEventListener("change", async () => {
  const res = await sendMsg({
    type: "updateSettings",
    patch: { showVideoPopup: toggleVideoPopup.checked },
  });
  if (res?.ok) {
    currentState.settings = res.settings;
  }
});

minSizeSelect.addEventListener("change", async () => {
  await sendMsg({
    type: "updateSettings",
    patch: { minSizeKb: Number(minSizeSelect.value || 0) },
  });
});

btnSkipSite.addEventListener("click", async () => {
  if (!currentState?.activeTabHost) return;
  const host = currentState.activeTabHost.toLowerCase();
  const prev = currentState.settings.excludedDomains || [];
  const exists = prev.some((d) => d.toLowerCase() === host);
  const nextList = exists
    ? prev.filter((d) => d.toLowerCase() !== host)
    : [...prev, host];
  const res = await sendMsg({
    type: "updateSettings",
    patch: { excludedDomains: nextList },
  });
  if (res?.ok) {
    currentState.settings = res.settings;
    renderSiteToggle(currentState.activeTabHost, res.settings.excludedDomains || []);
  }
});

btnClearRecent.addEventListener("click", async () => {
  await sendMsg({ type: "clearRecent" });
  renderRecent([]);
});

btnSaveConn.addEventListener("click", async () => {
  const port = Number(inputPort.value || 45821);
  const token = inputToken.value.trim();
  const res = await sendMsg({
    type: "updateSettings",
    patch: {
      customPort: port >= 1024 && port <= 65535 ? port : 0,
      customToken: token,
    },
  });
  if (res?.ok) {
    currentState.settings = res.settings;
    renderStatus(res.status, res.settings.enabled);
  }
});

btnResetConn.addEventListener("click", async () => {
  const res = await sendMsg({
    type: "updateSettings",
    patch: { customPort: 0, customToken: "" },
  });
  if (res?.ok) {
    await refresh();
  }
});

refresh();
