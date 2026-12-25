// DebridRelay Floating Video Downloader Overlay (IDM / MDM style)
// Runs inside a closed Shadow DOM so site CSS can never interfere with it.

(() => {
  if (globalThis.__debridRelayVideoInjected) return;
  globalThis.__debridRelayVideoInjected = true;

  const ext = globalThis.browser ?? globalThis.chrome;
  if (!ext || !ext.runtime) return;

  const IS_TOP = window === window.top;
  let showVideoPopup = true;
  let dismissedForPage = false;
  let detectedVideos = [];
  let menuOpen = false;
  let hostEl = null;
  let shadow = null;
  let rootWrap = null;
  let mainBtn = null;
  let labelEl = null;
  let badgeEl = null;
  let menuToggleBtn = null;
  let dropdownEl = null;
  let activeVideoEl = null;
  let lastReportedUrls = "";
  let repositionRaf = null;

  function formatBytes(bytes) {
    if (!bytes || bytes <= 0) return "";
    if (bytes >= 1024 * 1024 * 1024) return `${(bytes / (1024 * 1024 * 1024)).toFixed(2)} GB`;
    if (bytes >= 1024 * 1024) return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
    if (bytes >= 1024) return `${(bytes / 1024).toFixed(0)} KB`;
    return `${bytes} B`;
  }

  function findBestVisibleVideo() {
    const vids = Array.from(document.querySelectorAll("video"));
    let best = null;
    let bestArea = 0;
    for (const v of vids) {
      const rect = v.getBoundingClientRect();
      if (rect.width < 200 || rect.height < 110) continue;
      if (rect.bottom < 0 || rect.top > window.innerHeight) continue;
      const area = rect.width * rect.height;
      if (area > bestArea) {
        bestArea = area;
        best = v;
      }
    }
    return best;
  }

  function scanDomVideos() {
    const found = [];
    const seen = new Set();
    const vids = Array.from(document.querySelectorAll("video"));
    for (const v of vids) {
      const candidates = [v.currentSrc, v.src];
      for (const srcEl of v.querySelectorAll("source")) {
        if (srcEl.src) candidates.push(srcEl.src);
      }
      for (const raw of candidates) {
        if (!raw || typeof raw !== "string") continue;
        const trimmed = raw.trim();
        if (!trimmed.startsWith("http://") && !trimmed.startsWith("https://")) continue;
        if (seen.has(trimmed)) continue;
        seen.add(trimmed);
        found.push({
          url: trimmed,
          width: v.videoWidth || 0,
          height: v.videoHeight || 0,
          pageUrl: location.href,
        });
      }
    }

    const sig = found.map((f) => `${f.url}@${f.height}`).join("|");
    if (found.length > 0 && sig !== lastReportedUrls) {
      lastReportedUrls = sig;
      ext.runtime
        .sendMessage({ type: "reportDomVideos", videos: found })
        .then((res) => {
          if (res?.ok) {
            showVideoPopup = res.showVideoPopup !== false;
            detectedVideos = Array.isArray(res.videos) ? res.videos : [];
            renderOverlay();
          }
        })
        .catch(() => {});
    } else if (detectedVideos.length > 0) {
      scheduleReposition();
    }
  }

  function ensureHost() {
    if (hostEl && document.documentElement.contains(hostEl)) return;
    hostEl = document.createElement("div");
    hostEl.setAttribute("data-debridrelay-overlay", "1");
    hostEl.style.cssText =
      "position:fixed !important;z-index:2147483646 !important;top:0;left:0;width:0;height:0;pointer-events:none !important;";
    shadow = hostEl.attachShadow({ mode: "closed" });

    const style = document.createElement("style");
    style.textContent = `
      * { box-sizing: border-box; font-family: -apple-system, BlinkMacSystemFont, "Segoe UI", Roboto, sans-serif; }
      .wrap {
        position: fixed;
        pointer-events: auto;
        display: flex;
        flex-direction: column;
        align-items: flex-end;
        gap: 6px;
        opacity: 0.92;
        transition: opacity 0.16s ease, transform 0.16s ease;
      }
      .wrap:hover { opacity: 1; }
      .pill {
        display: inline-flex;
        align-items: center;
        background: rgba(21, 21, 24, 0.95);
        border: 1px solid rgba(231, 138, 78, 0.45);
        border-radius: 10px;
        box-shadow: 0 8px 24px rgba(0, 0, 0, 0.52);
        backdrop-filter: blur(8px);
        overflow: hidden;
        color: #eae0cc;
        font-size: 12px;
        line-height: 1;
      }
      .btn-main {
        display: inline-flex;
        align-items: center;
        gap: 7px;
        padding: 7px 10px;
        background: transparent;
        border: none;
        color: #eae0cc;
        font-size: 12px;
        font-weight: 600;
        cursor: pointer;
        white-space: nowrap;
      }
      .btn-main:hover { background: rgba(231, 138, 78, 0.16); }
      .btn-main.sent { color: #34d399; }
      .icon {
        width: 14px;
        height: 14px;
        color: #e78a4e;
        flex-shrink: 0;
      }
      .btn-main.sent .icon { color: #34d399; }
      .meta-badge {
        font-size: 10.5px;
        font-weight: 600;
        color: #1b1b1e;
        background: #e78a4e;
        border-radius: 5px;
        padding: 2px 5px;
      }
      .sep {
        width: 1px;
        height: 18px;
        background: rgba(212, 190, 152, 0.16);
      }
      .icon-btn {
        display: inline-flex;
        align-items: center;
        justify-content: center;
        width: 26px;
        height: 28px;
        background: transparent;
        border: none;
        color: #99896e;
        cursor: pointer;
        font-size: 13px;
      }
      .icon-btn:hover { color: #eae0cc; background: rgba(255, 255, 255, 0.08); }
      .dropdown {
        width: 310px;
        max-width: calc(100vw - 24px);
        background: rgba(21, 21, 24, 0.97);
        border: 1px solid rgba(212, 190, 152, 0.18);
        border-radius: 11px;
        box-shadow: 0 14px 36px rgba(0, 0, 0, 0.65);
        backdrop-filter: blur(10px);
        overflow: hidden;
        color: #eae0cc;
      }
      .dd-head {
        padding: 8px 11px;
        font-size: 10.5px;
        font-weight: 700;
        letter-spacing: 0.05em;
        text-transform: uppercase;
        color: #99896e;
        border-bottom: 1px solid rgba(212, 190, 152, 0.1);
        display: flex;
        justify-content: space-between;
        align-items: center;
      }
      .dd-list {
        max-height: 220px;
        overflow-y: auto;
        padding: 5px;
        display: flex;
        flex-direction: column;
        gap: 4px;
      }
      .dd-item {
        display: flex;
        align-items: center;
        justify-content: space-between;
        gap: 8px;
        padding: 6px 8px;
        border-radius: 8px;
        background: rgba(34, 34, 38, 0.9);
        border: 1px solid rgba(212, 190, 152, 0.08);
        color: #eae0cc;
        cursor: pointer;
        text-align: left;
        width: 100%;
      }
      .dd-item:hover {
        border-color: rgba(231, 138, 78, 0.45);
        background: rgba(231, 138, 78, 0.12);
      }
      .dd-info { min-width: 0; flex: 1; }
      .dd-name {
        font-size: 11.5px;
        font-weight: 600;
        overflow: hidden;
        text-overflow: ellipsis;
        white-space: nowrap;
      }
      .dd-sub {
        font-size: 10px;
        color: #99896e;
        margin-top: 2px;
      }
      .dd-tag {
        font-size: 10px;
        font-weight: 700;
        color: #e78a4e;
        background: rgba(231, 138, 78, 0.15);
        border: 1px solid rgba(231, 138, 78, 0.3);
        border-radius: 5px;
        padding: 2px 6px;
        flex-shrink: 0;
      }
      .dd-foot {
        border-top: 1px solid rgba(212, 190, 152, 0.1);
        padding: 6px 8px;
        display: flex;
        align-items: center;
        justify-content: space-between;
        gap: 6px;
      }
      .foot-btn {
        background: transparent;
        border: 1px solid rgba(212, 190, 152, 0.14);
        border-radius: 7px;
        color: #99896e;
        font-size: 10.5px;
        font-weight: 500;
        padding: 4px 8px;
        cursor: pointer;
      }
      .foot-btn:hover {
        color: #eae0cc;
        border-color: rgba(231, 138, 78, 0.45);
      }
      .hidden { display: none !important; }
    `;

    rootWrap = document.createElement("div");
    rootWrap.className = "wrap hidden";

    const pill = document.createElement("div");
    pill.className = "pill";

    mainBtn = document.createElement("button");
    mainBtn.type = "button";
    mainBtn.className = "btn-main";
    mainBtn.innerHTML = `<svg class="icon" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.4" stroke-linecap="round" stroke-linejoin="round"><path d="M21 15v4a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-4"/><polyline points="7 10 12 15 17 10"/><line x1="12" y1="15" x2="12" y2="3"/></svg>`;
    labelEl = document.createElement("span");
    labelEl.textContent = "Download video";
    badgeEl = document.createElement("span");
    badgeEl.className = "meta-badge hidden";
    mainBtn.appendChild(labelEl);
    mainBtn.appendChild(badgeEl);

    const sep1 = document.createElement("div");
    sep1.className = "sep";

    menuToggleBtn = document.createElement("button");
    menuToggleBtn.type = "button";
    menuToggleBtn.className = "icon-btn";
    menuToggleBtn.title = "Select video / hide options";
    menuToggleBtn.textContent = "▾";

    const sep2 = document.createElement("div");
    sep2.className = "sep";

    const closeBtn = document.createElement("button");
    closeBtn.type = "button";
    closeBtn.className = "icon-btn";
    closeBtn.title = "Hide on this page";
    closeBtn.textContent = "×";

    pill.append(mainBtn, sep1, menuToggleBtn, sep2, closeBtn);

    dropdownEl = document.createElement("div");
    dropdownEl.className = "dropdown hidden";

    rootWrap.append(pill, dropdownEl);
    shadow.append(style, rootWrap);
    document.documentElement.appendChild(hostEl);

    mainBtn.addEventListener("click", (e) => {
      e.stopPropagation();
      if (detectedVideos.length === 1) {
        triggerDownload(detectedVideos[0]);
      } else if (detectedVideos.length > 1) {
        menuOpen = !menuOpen;
        renderDropdown();
      }
    });

    menuToggleBtn.addEventListener("click", (e) => {
      e.stopPropagation();
      menuOpen = !menuOpen;
      renderDropdown();
    });

    closeBtn.addEventListener("click", (e) => {
      e.stopPropagation();
      dismissedForPage = true;
      menuOpen = false;
      renderOverlay();
    });

    document.addEventListener("click", () => {
      if (menuOpen) {
        menuOpen = false;
        renderDropdown();
      }
    });
  }

  async function triggerDownload(media) {
    if (!media) return;
    menuOpen = false;
    renderDropdown();
    const prevLabel = labelEl.textContent;
    labelEl.textContent = "Sending...";
    try {
      const res = await ext.runtime.sendMessage({ type: "downloadMedia", media });
      if (res?.ok) {
        mainBtn.classList.add("sent");
        labelEl.textContent = "Sent to DebridRelay";
        setTimeout(() => {
          mainBtn.classList.remove("sent");
          labelEl.textContent = prevLabel;
        }, 2500);
      } else {
        labelEl.textContent = "Open DebridRelay app";
        setTimeout(() => {
          labelEl.textContent = prevLabel;
        }, 2500);
      }
    } catch {
      labelEl.textContent = prevLabel;
    }
  }

  function renderDropdown() {
    if (!dropdownEl) return;
    if (!menuOpen || detectedVideos.length === 0) {
      dropdownEl.classList.add("hidden");
      return;
    }
    dropdownEl.classList.remove("hidden");
    dropdownEl.textContent = "";

    const head = document.createElement("div");
    head.className = "dd-head";
    head.textContent = `Detected videos (${detectedVideos.length})`;

    const list = document.createElement("div");
    list.className = "dd-list";
    for (const v of detectedVideos) {
      const item = document.createElement("button");
      item.type = "button";
      item.className = "dd-item";
      item.addEventListener("click", (e) => {
        e.stopPropagation();
        triggerDownload(v);
      });

      const info = document.createElement("div");
      info.className = "dd-info";

      const name = document.createElement("div");
      name.className = "dd-name";
      name.dir = "auto";
      name.textContent = v.name || "Video";
      name.title = v.name || "";

      const subParts = [v.format || "MP4"];
      if (v.quality) subParts.push(v.quality);
      const sz = formatBytes(v.size);
      if (sz) subParts.push(sz);

      const sub = document.createElement("div");
      sub.className = "dd-sub";
      sub.textContent = subParts.join(" • ");

      const tag = document.createElement("span");
      tag.className = "dd-tag";
      tag.textContent = "Download";

      info.append(name, sub);
      item.append(info, tag);
      list.appendChild(item);
    }

    const foot = document.createElement("div");
    foot.className = "dd-foot";

    const hideAlwaysBtn = document.createElement("button");
    hideAlwaysBtn.type = "button";
    hideAlwaysBtn.className = "foot-btn";
    hideAlwaysBtn.textContent = "Always hide popup (use toolbar icon)";
    hideAlwaysBtn.addEventListener("click", async (e) => {
      e.stopPropagation();
      showVideoPopup = false;
      menuOpen = false;
      renderOverlay();
      try {
        await ext.runtime.sendMessage({ type: "hideVideoPopupAlways" });
      } catch {}
    });

    foot.appendChild(hideAlwaysBtn);
    dropdownEl.append(head, list, foot);
  }

  function positionOverlay() {
    if (!rootWrap || rootWrap.classList.contains("hidden")) return;
    activeVideoEl = findBestVisibleVideo();
    if (activeVideoEl) {
      const rect = activeVideoEl.getBoundingClientRect();
      const top = Math.max(8, Math.min(window.innerHeight - 48, rect.top + 10));
      const right = Math.max(8, Math.min(window.innerWidth - 220, window.innerWidth - rect.right + 10));
      rootWrap.style.top = `${Math.round(top)}px`;
      rootWrap.style.right = `${Math.round(right)}px`;
      rootWrap.style.bottom = "auto";
    } else if (IS_TOP) {
      rootWrap.style.top = "auto";
      rootWrap.style.bottom = "18px";
      rootWrap.style.right = "18px";
    }
  }

  function scheduleReposition() {
    if (repositionRaf) return;
    repositionRaf = requestAnimationFrame(() => {
      repositionRaf = null;
      positionOverlay();
    });
  }

  function renderOverlay() {
    const isFullscreen = Boolean(document.fullscreenElement);
    activeVideoEl = findBestVisibleVideo();

    // Only show inside a frame that holds a visible <video>, OR in the top frame as fallback
    const canShowInThisFrame = Boolean(activeVideoEl) || IS_TOP;
    const shouldShow =
      showVideoPopup &&
      !dismissedForPage &&
      !isFullscreen &&
      canShowInThisFrame &&
      detectedVideos.length > 0;

    if (!shouldShow) {
      if (rootWrap) rootWrap.classList.add("hidden");
      return;
    }

    ensureHost();
    rootWrap.classList.remove("hidden");

    const top = detectedVideos[0];
    if (detectedVideos.length === 1) {
      labelEl.textContent = "Download video";
      const meta = [top.quality || top.format, formatBytes(top.size)].filter(Boolean).join(" • ");
      if (meta) {
        badgeEl.textContent = meta;
        badgeEl.classList.remove("hidden");
      } else {
        badgeEl.classList.add("hidden");
      }
    } else {
      labelEl.textContent = "Download video";
      badgeEl.textContent = String(detectedVideos.length);
      badgeEl.classList.remove("hidden");
    }

    renderDropdown();
    positionOverlay();
  }

  // Listen to live video updates from background sniffer
  ext.runtime.onMessage.addListener((msg) => {
    if (msg?.type === "videosUpdated") {
      if (typeof msg.showVideoPopup === "boolean") {
        showVideoPopup = msg.showVideoPopup;
      }
      if (Array.isArray(msg.videos)) {
        detectedVideos = msg.videos;
      }
      renderOverlay();
    }
  });

  // Initial sync on page load
  ext.runtime
    .sendMessage({ type: "getTabVideos" })
    .then((res) => {
      if (res?.ok) {
        showVideoPopup = res.showVideoPopup !== false;
        detectedVideos = Array.isArray(res.videos) ? res.videos : [];
        renderOverlay();
      }
    })
    .catch(() => {});

  // Scan DOM <video> tags on load, playback, and dynamic DOM mutations (throttled)
  scanDomVideos();
  let scanTimer = null;
  const scheduleScan = () => {
    if (scanTimer) return;
    scanTimer = setTimeout(() => {
      scanTimer = null;
      scanDomVideos();
    }, 600);
  };

  document.addEventListener("loadedmetadata", scheduleScan, true);
  document.addEventListener("play", scheduleScan, true);
  document.addEventListener("fullscreenchange", renderOverlay);
  window.addEventListener("scroll", scheduleReposition, { passive: true });
  window.addEventListener("resize", scheduleReposition, { passive: true });

  const mo = new MutationObserver(scheduleScan);
  if (document.body) {
    mo.observe(document.body, { childList: true, subtree: true });
  }
})();
