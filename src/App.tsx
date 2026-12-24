import { useCallback, useEffect, useRef, useState } from "react";
import {
  Bookmark,
  Cloud,
  Download,
  Home,
  Loader2,
  PanelLeftOpen,
  Plus,
  Search,
  Settings,
  ShieldAlert,
  X,
} from "lucide-react";
import { Sidebar } from "./components/Sidebar";
import { ToastContainer } from "./components/ToastContainer";
import { FilePickerModal } from "./components/FilePickerModal";
import { QuickAddModal } from "./components/QuickAddModal";
import {
  SaveLocationModal,
  looksLikeVideoItem,
  type SaveLocationResult,
} from "./components/SaveLocationModal";
import { SubtitlesModal } from "./components/SubtitlesModal";
import { RemoteZipModal, type RemoteZipTarget } from "./components/RemoteZipModal";
import { VideoPreviewPlayer, type VideoPreviewTarget } from "./components/VideoPreviewPlayer";
import { ClipboardWatcherBanner } from "./components/ClipboardWatcherBanner";
import { PowerActionBanner } from "./components/PowerActionBanner";
import { SearchPluginsModal } from "./components/SearchPluginsModal";
import { HomeView } from "./views/HomeView";
import { SearchView } from "./views/SearchView";
import { CloudView } from "./views/CloudView";
import { DownloadsView } from "./views/DownloadsView";
import { WatchListView } from "./views/WatchListView";
import { SettingsView } from "./views/SettingsView";
import { api } from "./lib/api";
import { detectClipboardLink, formatSpeed, setSpeedUnit } from "./lib/format";
import { playCompletionChime } from "./lib/sound";
import {
  applyThemeToDocument,
  getThemePreset,
  normalizeTheme,
} from "./lib/themes";
import {
  COUNT_MATCHES,
  I18nProvider,
  formatPlural,
  getActiveLanguage,
  normalizeLanguage,
  readStoredLanguage,
  setActiveLanguage,
  translate,
  writeStoredLanguage,
  writeStoredTheme,
} from "./lib/i18n";
import type {
  AccountView,
  AppSettings,
  ClipboardMatch,
  CloudItem,
  DownloadsSnapshot,
  ExternalIntake,
  NavTab,
  PlatformInfo,
  PowerAction,
  SaveChoice,
  SearchCategory,
  SearchEngineDescriptor,
  ToastItem,
  UpdateCheckResult,
  UpdateProgressEvent,
  UserAccountInfo,
  WatchCheckMatch,
} from "./types";

declare global {
  interface Window {
    __debridrelayHandleBack?: () => boolean;
    __debridrelayCloseDetailsDrawer?: () => boolean;
    __debridrelayToggleDetailsDrawer?: () => void;
    __debridrelayToggleSelectedDownload?: () => void;
    __debridrelayResetAndFocusSearch?: () => void;
    __debridrelaySplashShownAt?: number;
  }
}

const INITIAL_IS_ANDROID =
  typeof navigator !== "undefined" && /android/i.test(navigator.userAgent);

const DEFAULT_SETTINGS: AppSettings = {
  download_dir: "",
  ask_save_location: true,
  recent_download_dirs: [],
  create_pack_subfolder: true,
  minimize_to_tray: true,
  notify_on_complete: true,
  play_completion_sound: false,
  watch_clipboard: true,
  recent_searches: [],
  update_feed_url: "",
  connections_per_download: 8,
  max_concurrent_downloads: 3,
  speed_limit_kbps: 0,
  auto_check_cache: true,
  auto_download_cached: true,
  enabled_search_engines: ["linuxtracker"],
  torbox_seed_preference: 1,
  media_player_path: "",
  theme: "dark",
  language: readStoredLanguage(),
  speed_unit: "mbps",
  auto_fetch_subtitles: true,
  subtitle_languages: ["ar", "en"],
  subtitles_per_language: 3,
  auto_sync_subtitles: true,
  subdl_api_key: "",
  wyzie_api_key: "",
  diagnostics_enabled: true,
  ask_subtitles_on_video: true,
  auto_resume_on_reconnect: true,
  auto_extract_archives: false,
  extract_use_hatchzip: true,
  hatchzip_path: "",
  organize_media_folders: false,
  media_server_kind: "",
  media_server_url: "",
  media_server_token: "",
  watch_list_enabled: true,
  watch_list_interval_mins: 30,
  schema_version: 4,
};

const EMPTY_DOWNLOADS: DownloadsSnapshot = {
  tasks: [],
  total_speed_bytes_per_sec: 0,
  active_count: 0,
};

export default function App() {
  const [activeTab, setActiveTab] = useState<NavTab>("home");
  const [platformInfo, setPlatformInfo] = useState<PlatformInfo | null>(null);
  const [storageBannerDismissed, setStorageBannerDismissed] = useState(false);
  const [settings, setSettings] = useState<AppSettings>(DEFAULT_SETTINGS);
  const isAndroid = platformInfo ? platformInfo.os === "android" : INITIAL_IS_ANDROID;
  const tabHistoryRef = useRef<NavTab[]>([]);
  const activeTabRef = useRef<NavTab>("home");
  const quickAddOpenRef = useRef(false);
  const searchPluginsOpenRef = useRef(false);
  const filePickOpenRef = useRef(false);
  const subtitlesOpenRef = useRef(false);
  const remoteZipOpenRef = useRef(false);
  const previewOpenRef = useRef(false);
  const [accounts, setAccounts] = useState<AccountView[]>([]);
  const [activeUserInfo, setActiveUserInfo] = useState<UserAccountInfo | null>(null);
  const [watchNewCount, setWatchNewCount] = useState(0);
  const [watchMatches, setWatchMatches] = useState<WatchCheckMatch[]>([]);
  const [remoteZipTarget, setRemoteZipTarget] = useState<RemoteZipTarget | null>(null);
  const [previewTarget, setPreviewTarget] = useState<VideoPreviewTarget | null>(null);
  const [engines, setEngines] = useState<SearchEngineDescriptor[]>([]);
  const [cloudItems, setCloudItems] = useState<CloudItem[]>([]);
  const [cloudLoading, setCloudLoading] = useState(false);
  const [downloads, setDownloads] = useState<DownloadsSnapshot>(EMPTY_DOWNLOADS);
  const [toasts, setToasts] = useState<ToastItem[]>([]);
  const [quickAddOpen, setQuickAddOpen] = useState(false);
  const [filePickState, setFilePickState] = useState<{
    item: CloudItem;
    saveDir: string | null;
  } | null>(null);
  const [subtitlesTarget, setSubtitlesTarget] = useState<{
    videoPath: string;
    taskId: string | null;
    title: string;
  } | null>(null);
  const [savePrompt, setSavePrompt] = useState<{
    itemName: string;
    sizeHint?: number;
    resolve: (choice: SaveChoice | null) => void;
  } | null>(null);
  const [startupUpdate, setStartupUpdate] = useState<UpdateCheckResult | null>(null);
  const [updateBannerDismissed, setUpdateBannerDismissed] = useState(false);
  const [bannerUpdating, setBannerUpdating] = useState(false);
  const [bannerUpdateProgress, setBannerUpdateProgress] =
    useState<UpdateProgressEvent | null>(null);
  const [externalSearch, setExternalSearch] = useState<{
    query: string;
    category: SearchCategory;
    nonce: number;
  } | null>(null);
  const [searchFocusTick, setSearchFocusTick] = useState(0);
  const [searchPluginsOpen, setSearchPluginsOpen] = useState(false);
  const [searchPluginsAutoCheck, setSearchPluginsAutoCheck] = useState(false);
  const [sidebarHidden, setSidebarHidden] = useState<boolean>(() => {
    try {
      return localStorage.getItem("debridrelay_sidebar_hidden") === "1";
    } catch {
      return false;
    }
  });

  const toggleSidebarHidden = useCallback(() => {
    setSidebarHidden((prev) => {
      const next = !prev;
      try {
        localStorage.setItem("debridrelay_sidebar_hidden", next ? "1" : "0");
      } catch {
        // ignore storage errors
      }
      return next;
    });
  }, []);

  // Clipboard Watcher state
  const [clipboardMatch, setClipboardMatch] = useState<ClipboardMatch | null>(null);
  const lastClipboardSeenRef = useRef<string | null>(null);
  const clipboardInitializedRef = useRef(false);

  // Post-Download Power Action state ("none" | "sleep" | "shutdown")
  const [powerAction, setPowerAction] = useState<PowerAction>("none");
  const [powerCountdown, setPowerCountdown] = useState<number | null>(null);
  const prevInFlightRef = useRef<number>(0);
  const completedSinceArmedRef = useRef<boolean>(false);

  const settingsRef = useRef(settings);
  useEffect(() => {
    settingsRef.current = settings;
  }, [settings]);

  const savePromptRef = useRef(savePrompt);
  useEffect(() => {
    savePromptRef.current = savePrompt;
  }, [savePrompt]);

  useEffect(() => {
    activeTabRef.current = activeTab;
  }, [activeTab]);
  useEffect(() => {
    quickAddOpenRef.current = quickAddOpen;
  }, [quickAddOpen]);
  useEffect(() => {
    searchPluginsOpenRef.current = searchPluginsOpen;
  }, [searchPluginsOpen]);
  useEffect(() => {
    filePickOpenRef.current = filePickState !== null;
  }, [filePickState]);
  useEffect(() => {
    subtitlesOpenRef.current = subtitlesTarget !== null;
  }, [subtitlesTarget]);
  useEffect(() => {
    remoteZipOpenRef.current = remoteZipTarget !== null;
  }, [remoteZipTarget]);
  useEffect(() => {
    previewOpenRef.current = previewTarget !== null;
  }, [previewTarget]);

  const navigateTab = useCallback((next: NavTab) => {
    setActiveTab((prev) => {
      if (prev !== next) {
        tabHistoryRef.current = [...tabHistoryRef.current.slice(-6), prev];
      }
      return next;
    });
  }, []);

  const refreshPlatformInfo = useCallback(async () => {
    try {
      const info = await api.getPlatformInfo();
      setPlatformInfo(info);
    } catch {
      // ignore on non-Tauri preview
    }
  }, []);

  const activeAccount =
    accounts.find((a) => a.is_active) ?? accounts[0] ?? null;

  // Fetch subscription metadata (days left / plan name) whenever the active Debrid account changes
  useEffect(() => {
    if (!activeAccount) {
      setActiveUserInfo(null);
      return;
    }
    let cancelled = false;
    setActiveUserInfo(null);
    api
      .getActiveUserInfo()
      .then((res) => {
        if (!cancelled) setActiveUserInfo(res?.user_info ?? null);
      })
      .catch(() => {
        if (!cancelled) setActiveUserInfo(null);
      });
    return () => {
      cancelled = true;
    };
  }, [activeAccount?.id]);

  const notify = useCallback(
    (type: "success" | "error" | "info", title: string, detail?: string) => {
      const id = `${Date.now()}-${Math.random().toString(36).slice(2, 7)}`;
      setToasts((prev) => [...prev.slice(-3), { id, type, title, detail }]);
      setTimeout(() => {
        setToasts((prev) => prev.filter((t) => t.id !== id));
      }, 4500);
    },
    []
  );

  const dismissToast = useCallback((id: string) => {
    setToasts((prev) => prev.filter((t) => t.id !== id));
  }, []);

  const refreshAccounts = useCallback(async () => {
    try {
      const list = await api.listAccounts();
      setAccounts(list);
      return list;
    } catch {
      return [];
    }
  }, []);

  const refreshEngines = useCallback(async () => {
    try {
      const list = await api.listSearchEngines();
      setEngines(list);
    } catch {
      // ignore
    }
  }, []);

  const refreshCloud = useCallback(async () => {
    setCloudLoading(true);
    try {
      const items = await api.listCloudItems();
      setCloudItems(items);
    } catch (err) {
      const msg = String(err);
      if (!msg.includes("No active debrid account")) {
        notify("error", translate(getActiveLanguage(), "toast.cloudRefreshErr"), msg);
      } else {
        setCloudItems([]);
      }
    } finally {
      setCloudLoading(false);
    }
  }, [notify]);

  // Promise-based Save Location + just-in-time video subtitle prompt (returns null if cancelled)
  const requestSaveDir = useCallback(
    (itemName: string, sizeHint?: number): Promise<SaveChoice | null> => {
      const current = settingsRef.current;
      const needsSubPrompt =
        Boolean(current.ask_subtitles_on_video) && looksLikeVideoItem(itemName);
      if (!current.ask_save_location && !needsSubPrompt) {
        return Promise.resolve({ dir: current.download_dir || "" });
      }
      return new Promise<SaveChoice | null>((resolve) => {
        setSavePrompt({ itemName, sizeHint, resolve });
      });
    },
    []
  );

  const handleConfirmSaveDir = useCallback(
    async (result: SaveLocationResult) => {
      const prompt = savePromptRef.current;
      setSavePrompt(null);
      if (prompt) {
        prompt.resolve({
          dir: result.dir,
          fetchSubtitles: result.fetchSubtitles,
        });
      }
      try {
        let updated = await api.rememberSaveDir(result.dir);
        let patch: Partial<AppSettings> = {};
        if (result.dontAskFolderAgain) {
          patch.download_dir = result.dir;
          patch.ask_save_location = false;
        }
        if (result.rememberSubtitles && typeof result.fetchSubtitles === "boolean") {
          patch.auto_fetch_subtitles = result.fetchSubtitles;
          patch.ask_subtitles_on_video = false;
          if (result.subtitleLanguages && result.subtitleLanguages.length > 0) {
            patch.subtitle_languages = result.subtitleLanguages;
          }
        }
        if (Object.keys(patch).length > 0) {
          updated = await api.updateSettings({ ...updated, ...patch });
          if (result.dontAskFolderAgain) {
            const lang = getActiveLanguage();
            notify(
              "info",
              translate(lang, "toast.defaultFolderUpdated"),
              translate(lang, "toast.defaultFolderHint")
            );
          }
        }
        setSettings(updated);
      } catch {
        // Keep chosenDir working even if persistence fails
      }
    },
    [notify]
  );

  const handleCancelSaveDir = useCallback(() => {
    const prompt = savePromptRef.current;
    setSavePrompt(null);
    if (prompt) {
      prompt.resolve(null);
    }
  }, []);

  const handleRemoveRecentDir = useCallback(async (dir: string) => {
    try {
      const updated = await api.removeRecentSaveDir(dir);
      setSettings(updated);
    } catch {
      // ignore
    }
  }, []);

  const handleSaveDirUsed = useCallback(async (dir: string) => {
    try {
      const updated = await api.rememberSaveDir(dir);
      setSettings(updated);
    } catch {
      // ignore
    }
  }, []);

  const handleSearchPerformed = useCallback(async (q: string) => {
    try {
      const updated = await api.rememberSearchQuery(q);
      setSettings(updated);
    } catch {
      // ignore
    }
  }, []);

  const handleRemoveRecentSearch = useCallback(async (q: string) => {
    try {
      const updated = await api.removeRecentSearch(q);
      setSettings(updated);
    } catch {
      // ignore
    }
  }, []);

  const handleClearRecentSearches = useCallback(async () => {
    try {
      const updated = await api.clearRecentSearches();
      setSettings(updated);
    } catch {
      // ignore
    }
  }, []);

  // Initial boot + download/completion event subscriptions
  useEffect(() => {
    const splashShownAt = window.__debridrelaySplashShownAt ?? performance.now();
    let splashDismissed = false;
    let minDelayTimer: number | null = null;
    const dismissSplashNow = () => {
      if (splashDismissed) return;
      splashDismissed = true;
      const el = document.getElementById("boot-splash");
      if (!el) return;
      requestAnimationFrame(() => {
        el.classList.add("is-done");
        window.setTimeout(() => el.remove(), 260);
      });
    };
    const scheduleDismissSplash = () => {
      if (splashDismissed) return;
      const elapsed = performance.now() - splashShownAt;
      const remaining = Math.max(0, 550 - elapsed);
      if (remaining <= 16) {
        dismissSplashNow();
      } else if (minDelayTimer === null) {
        minDelayTimer = window.setTimeout(dismissSplashNow, remaining);
      }
    };
    const splashMaxTimer = window.setTimeout(dismissSplashNow, 3500);

    Promise.all([
      refreshPlatformInfo(),
      api
        .getSettings()
        .then((s) => {
          const lang = normalizeLanguage(s.language);
          const theme = normalizeTheme(s.theme);
          setActiveLanguage(lang);
          writeStoredLanguage(lang);
          writeStoredTheme(theme);
          document.documentElement.lang = lang;
          document.documentElement.dir = lang === "ar" ? "rtl" : "ltr";
          applyThemeToDocument(theme, false);
          document.title = translate(lang, "app.title");
          setSettings({ ...s, language: lang, theme });
          window.setTimeout(() => {
            api
              .checkForUpdates(s.update_feed_url?.trim() || null)
              .then((res) => {
                if (res.update_available) {
                  setStartupUpdate(res);
                  const curLang = getActiveLanguage();
                  notify(
                    "info",
                    translate(curLang, "toast.updateAvailable", {
                      version: res.latest_version ?? "",
                    }),
                    translate(curLang, "toast.updateHint")
                  );
                }
              })
              .catch(() => {});
          }, 1500);
        })
        .catch(() => {})
        .finally(scheduleDismissSplash),
      refreshEngines(),
      api.getDownloadsSnapshot().then(setDownloads).catch(() => {}),
      refreshAccounts().then((list) => {
        if (list.length > 0) {
          refreshCloud();
        }
      }),
    ]);

    const onAppResume = () => {
      refreshPlatformInfo();
      api.getDownloadsSnapshot().then(setDownloads).catch(() => {});
    };
    window.addEventListener("debridrelay:resume", onAppResume);

    let unlistenUpdate: (() => void) | null = null;
    let unlistenCompleted: (() => void) | null = null;
    let unlistenWatch: (() => void) | null = null;

    api
      .onDownloadsUpdate((snap) => setDownloads(snap))
      .then((fn) => {
        unlistenUpdate = fn;
      })
      .catch(() => {});

    api
      .onDownloadCompleted((evt) => {
        completedSinceArmedRef.current = true;
        if (settingsRef.current.play_completion_sound) {
          playCompletionChime();
        }
        notify("success", translate(getActiveLanguage(), "toast.downloadComplete"), evt.name);
      })
      .then((fn) => {
        unlistenCompleted = fn;
      })
      .catch(() => {});

    api
      .onWatchListMatches((summary) => {
        if (summary.new_matches.length > 0) {
          setWatchMatches((prev) => [...summary.new_matches, ...prev].slice(0, 60));
          setWatchNewCount((n) => n + summary.new_matches.length);
          const count = summary.new_matches.length;
          notify(
            "info",
            formatPlural(getActiveLanguage(), count, COUNT_MATCHES),
            summary.new_matches[0]?.result.title
          );
        }
        if (summary.auto_added_count > 0) {
          refreshCloud();
        }
      })
      .then((fn) => {
        unlistenWatch = fn;
      })
      .catch(() => {});

    return () => {
      window.clearTimeout(splashMaxTimer);
      if (minDelayTimer !== null) window.clearTimeout(minDelayTimer);
      window.removeEventListener("debridrelay:resume", onAppResume);
      if (unlistenUpdate) unlistenUpdate();
      if (unlistenCompleted) unlistenCompleted();
      if (unlistenWatch) unlistenWatch();
    };
  }, [refreshPlatformInfo, refreshAccounts, refreshEngines, refreshCloud, notify]);

  // Android hardware / gesture Back button handler
  useEffect(() => {
    window.__debridrelayHandleBack = () => {
      if (savePromptRef.current) {
        handleCancelSaveDir();
        return true;
      }
      if (previewOpenRef.current) {
        setPreviewTarget(null);
        return true;
      }
      if (remoteZipOpenRef.current) {
        setRemoteZipTarget(null);
        return true;
      }
      if (window.__debridrelayCloseDetailsDrawer && window.__debridrelayCloseDetailsDrawer()) {
        return true;
      }
      if (subtitlesOpenRef.current) {
        setSubtitlesTarget(null);
        return true;
      }
      if (filePickOpenRef.current) {
        setFilePickState(null);
        return true;
      }
      if (searchPluginsOpenRef.current) {
        setSearchPluginsOpen(false);
        setSearchPluginsAutoCheck(false);
        return true;
      }
      if (quickAddOpenRef.current) {
        setQuickAddOpen(false);
        return true;
      }
      if (tabHistoryRef.current.length > 0) {
        const prev = tabHistoryRef.current.pop()!;
        setActiveTab(prev);
        return true;
      }
      if (activeTabRef.current !== "home") {
        setActiveTab("home");
        return true;
      }
      return false;
    };
    return () => {
      delete window.__debridrelayHandleBack;
    };
  }, [handleCancelSaveDir]);

  // Trigger optional 30-second countdown when all downloads complete and Power Action is armed
  useEffect(() => {
    const inFlight = downloads.tasks.filter((t) =>
      ["downloading", "starting", "queued"].includes(t.status)
    ).length;

    if (
      powerAction !== "none" &&
      prevInFlightRef.current > 0 &&
      inFlight === 0 &&
      completedSinceArmedRef.current &&
      powerCountdown === null
    ) {
      setPowerCountdown(30);
    }

    if (inFlight > 0 && powerCountdown !== null) {
      // New download started while counting down -> cancel power countdown automatically
      setPowerCountdown(null);
    }

    prevInFlightRef.current = inFlight;
  }, [downloads.tasks, powerAction, powerCountdown]);

  const executePowerActionNow = useCallback(
    async (action: "sleep" | "shutdown") => {
      setPowerCountdown(null);
      setPowerAction("none");
      completedSinceArmedRef.current = false;
      try {
        const msg = await api.triggerPowerAction(action);
        notify("info", msg);
      } catch (e) {
        notify("error", translate(getActiveLanguage(), "toast.powerFailed"), String(e));
      }
    },
    [notify]
  );

  // Tick down the 30-second safety countdown
  useEffect(() => {
    if (powerCountdown === null || powerAction === "none") return;
    if (powerCountdown <= 0) {
      executePowerActionNow(powerAction);
      return;
    }
    const timer = setTimeout(() => {
      setPowerCountdown((n) => (n !== null ? n - 1 : null));
    }, 1000);
    return () => clearTimeout(timer);
  }, [powerCountdown, powerAction, executePowerActionNow]);

  // Optional non-intrusive Clipboard Watcher (magnet, Debrid hoster, direct media/archive links).
  // On Android, checks ONLY on app focus/resume (never 2.5s background polling!) so battery stays
  // untouched and Samsung One UI / Android 12+ never spams clipboard toast notices.
  useEffect(() => {
    if (!settings.watch_clipboard) {
      setClipboardMatch(null);
      return;
    }

    let disposed = false;
    const poll = async () => {
      try {
        const txt = await api.readClipboardText(false);
        if (disposed) return;
        const normalized = txt?.trim() || null;
        if (!clipboardInitializedRef.current) {
          clipboardInitializedRef.current = true;
          lastClipboardSeenRef.current = normalized;
          return;
        }
        if (!normalized || normalized === lastClipboardSeenRef.current) return;
        lastClipboardSeenRef.current = normalized;
        const match = detectClipboardLink(normalized);
        if (match) {
          setClipboardMatch(match);
        }
      } catch {
        // ignore clipboard contention
      }
    };

    poll();
    const timer = isAndroid ? null : setInterval(poll, 2500);
    window.addEventListener("focus", poll);
    window.addEventListener("debridrelay:resume", poll);
    return () => {
      disposed = true;
      if (timer) clearInterval(timer);
      window.removeEventListener("focus", poll);
      window.removeEventListener("debridrelay:resume", poll);
    };
  }, [settings.watch_clipboard, isAndroid]);

  const handleAcceptClipboardLink = async (match: ClipboardMatch) => {
    setClipboardMatch(null);
    const lang = getActiveLanguage();
    if (match.kind !== "direct" && !activeAccount) {
      notify(
        "info",
        translate(lang, "toast.connectFirst"),
        translate(lang, "toast.connectFirstDetail")
      );
      setActiveTab("settings");
      return;
    }
    const choice = await requestSaveDir(match.label);
    if (choice === null) return;

    try {
      if (match.kind === "magnet") {
        const outcome = await api.sendAndDownload(
          match.url,
          match.label,
          true,
          choice.dir,
          choice.fetchSubtitles
        );
        refreshCloud();
        if (outcome.started_downloads.length > 0) {
          notify("success", translate(lang, "toast.downloadStarted"), outcome.started_downloads[0].name);
          setActiveTab("downloads");
        } else if (outcome.needs_file_selection && outcome.item) {
          setFilePickState({ item: outcome.item, saveDir: choice.dir });
        } else {
          notify("success", translate(lang, "toast.sentToCloud"), outcome.added.message);
          setActiveTab("cloud");
        }
      } else if (match.kind === "hoster") {
        const outcome = await api.addWebLink(
          match.url,
          true,
          choice.dir,
          choice.fetchSubtitles
        );
        refreshCloud();
        if (outcome.started_downloads.length > 0) {
          notify("success", translate(lang, "toast.unlockedDownloading"), outcome.started_downloads[0].name);
          setActiveTab("downloads");
        } else {
          notify("success", translate(lang, "toast.linkSentToDebrid"), outcome.added.message);
        }
      } else {
        const task = await api.enqueueDirectDownload({
          url: match.url,
          name: match.label,
          saveDir: choice.dir,
          fetchSubtitles: choice.fetchSubtitles,
        });
        notify("success", translate(lang, "toast.multiDownloadStarted"), task.name);
        setActiveTab("downloads");
      }
    } catch (e) {
      notify("error", translate(lang, "toast.clipboardFailed"), String(e));
    }
  };

  // Handle OS-dispatched magnet: links & .torrent files (cold start & single-instance)
  const handleExternalIntakes = useCallback(
    async (items: ExternalIntake[]) => {
      for (const intake of items) {
        if (!intake) continue;
        try {
          if (intake.kind === "magnet") {
            const dnMatch = /[?&]dn=([^&]+)/i.exec(intake.value);
            const label = dnMatch ? decodeURIComponent(dnMatch[1].replace(/\+/g, " ")) : "Magnet Download";
            const choice = await requestSaveDir(label);
            if (!choice) continue;
            const outcome = await api.sendAndDownload(
              intake.value,
              label,
              true,
              choice.dir,
              choice.fetchSubtitles
            );
            refreshCloud();
            if (outcome.started_downloads.length > 0) {
              notify("success", translate(getActiveLanguage(), "toast.magnetDownloadStarted"), outcome.started_downloads[0].name);
              setActiveTab("downloads");
            } else if (outcome.needs_file_selection && outcome.item) {
              setFilePickState({ item: outcome.item, saveDir: choice.dir });
            } else {
              notify("success", translate(getActiveLanguage(), "toast.magnetSentToCloud"), outcome.added.message);
              setActiveTab("cloud");
            }
          } else if (intake.kind === "torrent" && intake.data_base64 && intake.file_name) {
            const res = await api.addTorrentFileBase64(intake.file_name, intake.data_base64, false);
            refreshCloud();
            notify("success", translate(getActiveLanguage(), "toast.torrentUploaded"), res.message || intake.file_name);
            setActiveTab("cloud");
          }
        } catch (e) {
          notify("error", translate(getActiveLanguage(), "toast.openTorrentFailed"), String(e));
        }
      }
    },
    [requestSaveDir, refreshCloud, notify]
  );

  useEffect(() => {
    let unlisten: (() => void) | null = null;
    const drainIntake = () => {
      api
        .takePendingIntake()
        .then((items) => {
          if (items.length > 0) handleExternalIntakes(items);
        })
        .catch(() => {});
    };
    drainIntake();
    window.addEventListener("debridrelay:intake", drainIntake);
    api
      .onExternalIntake((items) => {
        if (items.length > 0) {
          // Drain queued items from single-instance buffer to prevent double-handling
          api.takePendingIntake().catch(() => {});
          handleExternalIntakes(items);
        }
      })
      .then((fn) => {
        unlisten = fn;
      })
      .catch(() => {});
    return () => {
      window.removeEventListener("debridrelay:intake", drainIntake);
      if (unlisten) unlisten();
    };
  }, [handleExternalIntakes]);

  // Apply active theme (dark vs true OLED black), language/dir & speed unit
  const appLang = normalizeLanguage(settings.language);
  setActiveLanguage(appLang);

  useEffect(() => {
    const root = document.documentElement;
    root.lang = appLang;
    root.dir = appLang === "ar" ? "rtl" : "ltr";
    document.title = translate(appLang, "app.title");
    writeStoredLanguage(appLang);
  }, [appLang]);

  const themeInitializedRef = useRef(false);
  useEffect(() => {
    const t = normalizeTheme(settings.theme);
    const preset = getThemePreset(t);
    const currentAttr = document.documentElement.getAttribute("data-theme") ?? "dark";
    const shouldAnimate = themeInitializedRef.current && currentAttr !== t;
    themeInitializedRef.current = true;
    writeStoredTheme(t);
    applyThemeToDocument(t, shouldAnimate);
    if (isAndroid) {
      api.setAndroidThemeOled(Boolean(preset.isPureBlack)).catch(() => {});
    }
  }, [settings.theme, isAndroid]);

  useEffect(() => {
    setSpeedUnit(settings.speed_unit);
  }, [settings.speed_unit]);

  // Gentle auto-poll when viewing Cloud with active non-ready transfers
  useEffect(() => {
    if (activeTab !== "cloud" || !activeAccount) return;
    const hasActive = cloudItems.some(
      (i) => !i.download_ready && ["downloading", "queued"].includes(i.status)
    );
    if (!hasActive) return;
    const timer = setInterval(() => {
      refreshCloud();
    }, 8000);
    return () => clearInterval(timer);
  }, [activeTab, activeAccount, cloudItems, refreshCloud]);

  // Keyboard shortcuts
  useEffect(() => {
    const isTypingTarget = (el: EventTarget | null) => {
      if (!(el instanceof HTMLElement)) return false;
      const tag = el.tagName;
      return tag === "INPUT" || tag === "TEXTAREA" || tag === "SELECT" || el.isContentEditable;
    };

    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        if (savePromptRef.current) {
          handleCancelSaveDir();
          return;
        }
        if (previewOpenRef.current) {
          setPreviewTarget(null);
          return;
        }
        if (remoteZipOpenRef.current) {
          setRemoteZipTarget(null);
          return;
        }
        setSubtitlesTarget(null);
        setQuickAddOpen(false);
        setFilePickState(null);
        return;
      }
      const mod = e.ctrlKey || e.metaKey;
      const lower = e.key.toLowerCase();
      if (mod && lower === "k") {
        e.preventDefault();
        setActiveTab("search");
        setSearchFocusTick((n) => n + 1);
      } else if (mod && lower === "n") {
        e.preventDefault();
        setQuickAddOpen(true);
      } else if (mod && lower === "b") {
        e.preventDefault();
        toggleSidebarHidden();
      } else if (mod && e.key === ",") {
        e.preventDefault();
        setActiveTab("settings");
      } else if (mod && lower === "i") {
        e.preventDefault();
        if (activeTabRef.current === "downloads") {
          window.__debridrelayToggleDetailsDrawer?.();
        }
      } else if (mod && lower === "r") {
        e.preventDefault();
        if (activeTabRef.current === "cloud") {
          refreshCloud();
        } else if (activeTabRef.current === "downloads") {
          api.getDownloadsSnapshot().then(setDownloads).catch(() => {});
        }
      } else if (mod && e.key === "1") {
        e.preventDefault();
        setActiveTab("home");
      } else if (mod && e.key === "2") {
        e.preventDefault();
        setActiveTab("search");
      } else if (mod && e.key === "3") {
        e.preventDefault();
        setActiveTab("cloud");
      } else if (mod && e.key === "4") {
        e.preventDefault();
        setActiveTab("downloads");
      } else if (mod && e.key === "5") {
        e.preventDefault();
        setActiveTab("settings");
      } else if (mod && e.key === "6") {
        e.preventDefault();
        setWatchNewCount(0);
        setActiveTab("watchlist");
      } else if (!mod && !e.altKey && e.key === "/" && !isTypingTarget(e.target)) {
        const input = document.querySelector<HTMLInputElement>(
          '[data-filter-input="true"]'
        );
        if (input && input.offsetParent !== null) {
          e.preventDefault();
          input.focus();
          input.select();
        }
      } else if (
        !mod &&
        !e.altKey &&
        e.code === "Space" &&
        activeTabRef.current === "downloads" &&
        !isTypingTarget(e.target) &&
        !(e.target instanceof HTMLButtonElement)
      ) {
        e.preventDefault();
        window.__debridrelayToggleSelectedDownload?.();
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [handleCancelSaveDir, refreshCloud, toggleSidebarHidden]);

  const handleSwitchAccount = useCallback(
    async (accountId: string) => {
      try {
        const updated = await api.setActiveAccount(accountId);
        setAccounts(updated);
        const chosen = updated.find((a) => a.id === accountId);
        notify("info", translate(getActiveLanguage(), "toast.switchedAccount"), chosen?.label);
        refreshCloud();
      } catch (err) {
        notify("error", translate(getActiveLanguage(), "toast.switchAccountFailed"), String(err));
      }
    },
    [notify, refreshCloud]
  );

  const handleQuickSearchFromHome = useCallback(
    (query: string, category: SearchCategory) => {
      setExternalSearch({ query, category, nonce: Date.now() });
      navigateTab("search");
    },
    [navigateTab]
  );

  const handleSelectSidebarTab = useCallback(
    (tab: NavTab) => {
      if (tab === "search" && activeTabRef.current === "search") {
        window.__debridrelayResetAndFocusSearch?.();
        return;
      }
      navigateTab(tab);
      if (tab === "watchlist") {
        setWatchNewCount(0);
      } else if (tab === "cloud" && activeAccount && cloudItems.length === 0) {
        refreshCloud();
      } else if (tab === "settings" && isAndroid) {
        refreshPlatformInfo();
      }
    },
    [navigateTab, activeAccount, cloudItems.length, refreshCloud, isAndroid, refreshPlatformInfo]
  );

  const handleOpenQuickAdd = useCallback(() => setQuickAddOpen(true), []);
  const handleNeedsFilePick = useCallback(
    (item: CloudItem, saveDir: string | null) => setFilePickState({ item, saveDir }),
    []
  );
  const handleOpenCloudFiles = useCallback(
    (item: CloudItem) => setFilePickState({ item, saveDir: null }),
    []
  );
  const handleGoToDownloads = useCallback(() => navigateTab("downloads"), [navigateTab]);
  const handleOpenSearchPlugins = useCallback((autoCheck = false) => {
    setSearchPluginsAutoCheck(autoCheck);
    setSearchPluginsOpen(true);
  }, []);

  const handleGoToSettings = useCallback(() => navigateTab("settings"), [navigateTab]);
  const handleGoToWatchList = useCallback(() => {
    setWatchNewCount(0);
    navigateTab("watchlist");
  }, [navigateTab]);
  const handleWatchMatchesFound = useCallback((matches: WatchCheckMatch[]) => {
    setWatchMatches((prev) => [...matches, ...prev].slice(0, 60));
  }, []);
  const handleClearWatchMatches = useCallback(() => {
    setWatchMatches([]);
    setWatchNewCount(0);
  }, []);
  const handlePowerActionChange = useCallback(
    (a: PowerAction) => {
      setPowerAction(a);
      completedSinceArmedRef.current = false;
      setPowerCountdown(null);
      if (a !== "none") {
        const lang = getActiveLanguage();
        notify(
          "info",
          a === "sleep"
            ? translate(lang, "toast.powerSleepArmed")
            : translate(lang, "toast.powerShutdownArmed"),
          translate(lang, "toast.powerCountdownHint")
        );
      }
    },
    [notify]
  );
  const handleToggleOneByOne = useCallback(async () => {
    const current = settingsRef.current;
    const isOneByOne = current.max_concurrent_downloads <= 1;
    let nextConcurrent = 1;
    if (isOneByOne) {
      let savedMulti = 3;
      try {
        const raw = Number(localStorage.getItem("debridrelay_prev_concurrent"));
        if (Number.isFinite(raw) && raw >= 2 && raw <= 10) {
          savedMulti = Math.round(raw);
        }
      } catch {
        // ignore
      }
      nextConcurrent = savedMulti;
    } else {
      try {
        localStorage.setItem(
          "debridrelay_prev_concurrent",
          String(Math.max(2, Math.min(10, current.max_concurrent_downloads)))
        );
      } catch {
        // ignore
      }
      nextConcurrent = 1;
    }
    try {
      const saved = await api.updateSettings({
        ...current,
        max_concurrent_downloads: nextConcurrent,
      });
      setSettings(saved);
    } catch (err) {
      notify("error", translate(getActiveLanguage(), "toast.saveFailed"), String(err));
    }
  }, [notify]);

  const handleAccountsChanged = useCallback(async () => {
    const list = await refreshAccounts();
    if (list.length > 0) refreshCloud();
    else setCloudItems([]);
  }, [refreshAccounts, refreshCloud]);

  useEffect(() => {
    if (!bannerUpdating) return;
    let unlisten: (() => void) | null = null;
    api
      .onUpdateProgress((evt) => setBannerUpdateProgress(evt))
      .then((fn) => {
        unlisten = fn;
      })
      .catch(() => {});
    return () => {
      if (unlisten) unlisten();
    };
  }, [bannerUpdating]);

  const handleBannerInstallUpdate = useCallback(async () => {
    if (!startupUpdate?.download_url || bannerUpdating) return;
    setBannerUpdating(true);
    setBannerUpdateProgress({ downloaded: 0, total: 0, stage: "downloading" });
    try {
      const msg = await api.downloadAndInstallUpdate(
        startupUpdate.download_url,
        startupUpdate.latest_version || "latest"
      );
      notify("success", translate(getActiveLanguage(), "toast.updateReady"), msg);
    } catch (e) {
      notify("error", translate(getActiveLanguage(), "toast.updateFailed"), String(e));
      setBannerUpdateProgress(null);
    } finally {
      setBannerUpdating(false);
    }
  }, [startupUpdate, bannerUpdating, notify]);

  const showAndroidStorageBanner =
    isAndroid &&
    platformInfo !== null &&
    !platformInfo.storage_permission_granted &&
    !storageBannerDismissed;

  const showUpdateBanner =
    Boolean(startupUpdate?.update_available && startupUpdate.download_url) &&
    !updateBannerDismissed;

  const bannerUpdatePct =
    bannerUpdateProgress && bannerUpdateProgress.total > 0
      ? Math.min(
          100,
          Math.round((bannerUpdateProgress.downloaded / bannerUpdateProgress.total) * 100)
        )
      : 0;

  return (
    <I18nProvider lang={appLang}>
    <div dir={appLang === "ar" ? "rtl" : "ltr"} className="flex h-screen w-screen overflow-hidden bg-[#0b0e14] text-slate-100">
      <Sidebar
        activeTab={activeTab}
        onSelectTab={handleSelectSidebarTab}
        accounts={accounts}
        activeUserInfo={activeUserInfo}
        onSwitchAccount={handleSwitchAccount}
        onOpenQuickAdd={handleOpenQuickAdd}
        downloads={downloads}
        cloudCount={cloudItems.length}
        watchNewCount={watchNewCount}
        speedUnit={settings.speed_unit}
        updateAvailable={Boolean(startupUpdate?.update_available)}
        hidden={sidebarHidden}
        onToggleHidden={toggleSidebarHidden}
      />

      <main className="flex-1 min-w-0 h-full pb-[60px] md:pb-0 overflow-hidden flex flex-col">
        {/* Compact Desktop Top Strip shown ONLY while sidebar is hidden */}
        {sidebarHidden && (
          <div className="hidden md:flex shrink-0 items-center gap-1.5 border-b border-[#D4BE98]/12 bg-[#151518] px-3 py-1.5 select-none">
            <button
              type="button"
              onClick={toggleSidebarHidden}
              title={translate(appLang, "sidebar.showTitle")}
              aria-label={translate(appLang, "sidebar.show")}
              className="db-press inline-flex items-center gap-1.5 rounded-lg border border-[#D4BE98]/15 bg-[#222226] hover:bg-[#2A2A2F] hover:border-[#E78A4E]/40 px-2.5 py-1 text-xs font-medium text-[#EAE0CC] cursor-pointer shrink-0"
            >
              <PanelLeftOpen className="h-3.5 w-3.5 text-[#E78A4E] rtl:scale-x-[-1]" />
              <span className="hidden lg:inline">{translate(appLang, "sidebar.show")}</span>
            </button>

            <span className="h-4 w-px bg-[#D4BE98]/12 mx-0.5 shrink-0" />

            <div className="flex items-center gap-1 overflow-x-auto no-scrollbar min-w-0">
              {(
                [
                  { id: "home" as const, label: translate(appLang, "nav.home"), icon: Home },
                  { id: "search" as const, label: translate(appLang, "nav.search"), icon: Search },
                  { id: "cloud" as const, label: translate(appLang, "nav.cloudShort"), icon: Cloud, badge: cloudItems.length > 0 ? cloudItems.length : 0 },
                  { id: "downloads" as const, label: translate(appLang, "nav.downloads"), icon: Download, accentBadge: downloads.active_count },
                  { id: "watchlist" as const, label: translate(appLang, "nav.watchlist"), icon: Bookmark, accentBadge: watchNewCount },
                  { id: "settings" as const, label: translate(appLang, "nav.settings"), icon: Settings },
                ] as const
              ).map((navItem) => {
                const NavIcon = navItem.icon;
                const isAct = activeTab === navItem.id;
                return (
                  <button
                    key={navItem.id}
                    type="button"
                    onClick={() => handleSelectSidebarTab(navItem.id)}
                    className={`db-press inline-flex items-center gap-1.5 rounded-lg px-2.5 py-1 text-xs font-medium transition-colors cursor-pointer shrink-0 ${
                      isAct
                        ? "bg-[#E78A4E]/15 text-[#E78A4E] border border-[#E78A4E]/30"
                        : "text-[#99896E] hover:text-[#EAE0CC] hover:bg-[#D4BE98]/[0.06] border border-transparent"
                    }`}
                  >
                    <NavIcon className="h-3.5 w-3.5 shrink-0" />
                    <span>{navItem.label}</span>
                    {"accentBadge" in navItem && navItem.accentBadge > 0 && (
                      <span className="inline-flex items-center rounded-full bg-[#E78A4E] px-1.5 py-0 text-[10px] font-bold text-[#1B1B1E] tabular-nums">
                        {navItem.accentBadge}
                      </span>
                    )}
                    {"badge" in navItem && navItem.badge > 0 && (
                      <span className="text-[10px] text-[#766A56] tabular-nums">
                        {navItem.badge}
                      </span>
                    )}
                  </button>
                );
              })}
            </div>

            <div className="ms-auto flex items-center gap-2 shrink-0">
              {downloads.active_count > 0 && (
                <button
                  type="button"
                  onClick={() => handleSelectSidebarTab("downloads")}
                  className="inline-flex items-center gap-1.5 rounded-lg border border-[#E78A4E]/30 bg-[#E78A4E]/10 px-2.5 py-1 text-[11px] font-semibold text-[#E78A4E] tabular-nums cursor-pointer"
                >
                  <span className="h-1.5 w-1.5 rounded-full bg-[#E78A4E] animate-pulse" />
                  <span dir="ltr">{formatSpeed(downloads.total_speed_bytes_per_sec, settings.speed_unit)}</span>
                </button>
              )}
              <button
                type="button"
                onClick={handleOpenQuickAdd}
                className="db-press inline-flex items-center gap-1 rounded-lg bg-[#E78A4E] hover:bg-[#F09B63] px-2.5 py-1 text-xs font-semibold text-[#1B1B1E] cursor-pointer"
              >
                <Plus className="h-3.5 w-3.5 stroke-[2.25]" />
                <span>{translate(appLang, "common.add")}</span>
              </button>
            </div>
          </div>
        )}
        {showAndroidStorageBanner && (
          <div className="db-banner-enter shrink-0 flex items-center justify-between gap-2.5 border-b border-amber-500/35 bg-amber-500/15 px-3.5 py-2 text-xs">
            <div className="flex items-center gap-2 min-w-0 text-amber-100">
              <ShieldAlert className="h-4 w-4 text-amber-400 shrink-0" />
              <span className="truncate">
                {translate(appLang, "banner.storageText")}{" "}
                <strong dir="ltr">Download/DebridRelay</strong>
              </span>
            </div>
            <div className="flex items-center gap-1.5 shrink-0">
              <button
                type="button"
                onClick={() =>
                  api.requestAndroidStoragePermission().catch((err) => {
                    notify("error", translate(appLang, "toast.actionFailed"), String(err));
                  })
                }
                className="db-press min-h-[34px] rounded-lg bg-amber-500 px-3 py-1 text-[11px] font-bold text-slate-950"
              >
                {translate(appLang, "common.allow")}
              </button>
              <button
                type="button"
                onClick={() => setStorageBannerDismissed(true)}
                className="min-h-[34px] rounded-lg px-2 py-1 text-[11px] text-amber-200/80"
              >
                {translate(appLang, "common.later")}
              </button>
            </div>
          </div>
        )}

        {showUpdateBanner && startupUpdate && (
          <div className="db-banner-enter shrink-0 border-b border-[#E78A4E]/30 bg-[#E78A4E]/12 px-3.5 py-2 text-xs">
            <div className="flex items-center justify-between gap-2.5">
              <div className="flex items-center gap-2 min-w-0 text-[#EAE0CC]">
                <Download className="h-4 w-4 text-[#E78A4E] shrink-0" />
                <span className="truncate font-medium">
                  {bannerUpdating
                    ? bannerUpdateProgress?.stage === "installing"
                      ? translate(appLang, "banner.installingUpdate")
                      : translate(appLang, "banner.updatingPct", { pct: bannerUpdatePct })
                    : translate(appLang, "banner.updateAvailable", {
                        version: startupUpdate.latest_version ?? "",
                      })}
                </span>
              </div>
              <div className="flex items-center gap-1.5 shrink-0">
                <button
                  type="button"
                  disabled={bannerUpdating}
                  onClick={handleBannerInstallUpdate}
                  className="db-press inline-flex items-center gap-1.5 min-h-[30px] rounded-lg bg-[#E78A4E] hover:bg-[#F09B63] px-3 py-1 text-[11px] font-semibold text-[#1B1B1E] disabled:opacity-60 cursor-pointer"
                >
                  {bannerUpdating ? (
                    <Loader2 className="h-3.5 w-3.5 animate-spin" />
                  ) : (
                    <Download className="h-3.5 w-3.5" />
                  )}
                  <span>
                    {bannerUpdating
                      ? bannerUpdateProgress?.stage === "installing"
                        ? translate(appLang, "settings.installing")
                        : `${bannerUpdatePct}%`
                      : translate(appLang, "banner.updateNow")}
                  </span>
                </button>
                {!bannerUpdating && (
                  <button
                    type="button"
                    aria-label={translate(appLang, "common.close")}
                    onClick={() => setUpdateBannerDismissed(true)}
                    className="inline-flex h-7 w-7 items-center justify-center rounded-lg text-[#D4BE98]/75 hover:bg-[#D4BE98]/10 hover:text-[#EAE0CC] cursor-pointer"
                  >
                    <X className="h-3.5 w-3.5" />
                  </button>
                )}
              </div>
            </div>
            {bannerUpdating && (
              <div className="mt-1.5 h-1 w-full rounded-full bg-[#D4BE98]/15 overflow-hidden">
                <div
                  className="h-full rounded-full bg-[#E78A4E] transition-all duration-150"
                  style={{
                    width:
                      bannerUpdateProgress && bannerUpdateProgress.total > 0
                        ? `${bannerUpdatePct}%`
                        : "30%",
                  }}
                />
              </div>
            )}
          </div>
        )}

        <div className="flex-1 min-h-0 overflow-hidden">
        {activeTab === "home" && (
          <div className="h-full db-view-enter">
          <HomeView
            activeAccount={activeAccount}
            activeUserInfo={activeUserInfo}
            watchNewCount={watchNewCount}
            downloads={downloads}
            cloudItems={cloudItems}
            speedUnit={settings.speed_unit}
            isAndroid={isAndroid}
            recentSearches={settings.recent_searches ?? []}
            onRemoveRecentSearch={handleRemoveRecentSearch}
            onClearRecentSearches={handleClearRecentSearches}
            onQuickSearch={handleQuickSearchFromHome}
            onNavigate={handleSelectSidebarTab}
            onOpenQuickAdd={handleOpenQuickAdd}
            onOpenSubtitles={setSubtitlesTarget}
            onOpenCloudFiles={handleOpenCloudFiles}
            onNotify={notify}
          />
          </div>
        )}

        {/* Keep SearchView mounted across tab switches so query, results & filters NEVER reset.
            All callbacks are memoized so 500ms download ticks NEVER re-render SearchView! */}
        <div className={activeTab === "search" ? "h-full db-view-enter" : "hidden"}>
          <SearchView
            activeAccount={activeAccount}
            autoDownloadCached={settings.auto_download_cached}
            createPackSubfolder={settings.create_pack_subfolder ?? true}
            isAndroid={isAndroid}
            engines={engines}
            watchNewCount={watchNewCount}
            onOpenWatchList={handleGoToWatchList}
            onOpenSearchPlugins={handleOpenSearchPlugins}
            recentSearches={settings.recent_searches ?? []}
            onSearchPerformed={handleSearchPerformed}
            onRemoveRecentSearch={handleRemoveRecentSearch}
            onClearRecentSearches={handleClearRecentSearches}
            externalSearch={externalSearch}
            requestSaveDir={requestSaveDir}
            onCloudUpdated={refreshCloud}
            onNeedsFilePick={handleNeedsFilePick}
            onDownloadStarted={handleGoToDownloads}
            onGoToSettings={handleGoToSettings}
            onNotify={notify}
            focusTrigger={searchFocusTick}
          />
        </div>

        {activeTab === "cloud" && (
          <div className="h-full db-view-enter">
          <CloudView
            activeAccount={activeAccount}
            items={cloudItems}
            loading={cloudLoading}
            speedUnit={settings.speed_unit}
            isAndroid={isAndroid}
            autoFetchSubtitles={settings.auto_fetch_subtitles}
            createPackSubfolder={settings.create_pack_subfolder ?? true}
            requestSaveDir={requestSaveDir}
            onRefresh={refreshCloud}
            onOpenFiles={handleOpenCloudFiles}
            onInspectZip={setRemoteZipTarget}
            onOpenQuickAdd={handleOpenQuickAdd}
            onDownloadStarted={handleGoToDownloads}
            onGoToSettings={handleGoToSettings}
            onNotify={notify}
          />
          </div>
        )}

        {activeTab === "downloads" && (
          <div className="h-full db-view-enter">
          <DownloadsView
            snapshot={downloads}
            speedUnit={settings.speed_unit}
            maxConcurrent={settings.max_concurrent_downloads}
            onToggleOneByOne={handleToggleOneByOne}
            isAndroid={isAndroid}
            powerAction={powerAction}
            onPowerActionChange={handlePowerActionChange}
            onOpenQuickAdd={handleOpenQuickAdd}
            onOpenSubtitles={setSubtitlesTarget}
            onNotify={notify}
          />
          </div>
        )}

        {activeTab === "watchlist" && (
          <div className="h-full db-view-enter">
          <WatchListView
            activeAccount={activeAccount}
            intervalMins={settings.watch_list_interval_mins ?? 30}
            autoEnabled={settings.watch_list_enabled ?? true}
            recentMatches={watchMatches}
            onMatchesFound={handleWatchMatchesFound}
            onClearMatches={handleClearWatchMatches}
            requestSaveDir={requestSaveDir}
            onCloudUpdated={refreshCloud}
            onNeedsFilePick={handleNeedsFilePick}
            onDownloadStarted={handleGoToDownloads}
            onGoToSettings={handleGoToSettings}
            onNotify={notify}
          />
          </div>
        )}

        {activeTab === "settings" && (
          <div className="h-full db-view-enter">
          <SettingsView
            settings={settings}
            accounts={accounts}
            engines={engines}
            isAndroid={isAndroid}
            platformInfo={platformInfo}
            initialUpdateResult={startupUpdate}
            onRefreshPlatformInfo={refreshPlatformInfo}
            onSettingsSaved={setSettings}
            onAccountsChanged={handleAccountsChanged}
            onEnginesChanged={refreshEngines}
            onOpenSearchPlugins={handleOpenSearchPlugins}
            onNotify={notify}
          />
          </div>
        )}
        </div>
      </main>

      <QuickAddModal
        open={quickAddOpen}
        onClose={() => setQuickAddOpen(false)}
        requestSaveDir={requestSaveDir}
        onCloudAdded={refreshCloud}
        onNeedsFilePick={(item, saveDir) => setFilePickState({ item, saveDir })}
        onDownloadStarted={() => setActiveTab("downloads")}
        onNotify={notify}
      />

      <SearchPluginsModal
        open={searchPluginsOpen}
        isAndroid={isAndroid}
        settings={settings}
        engines={engines}
        initialCheckUpdates={searchPluginsAutoCheck}
        onClose={() => {
          setSearchPluginsOpen(false);
          setSearchPluginsAutoCheck(false);
        }}
        onSettingsChange={setSettings}
        onEnginesChanged={refreshEngines}
        onNotify={notify}
      />

      <FilePickerModal
        item={filePickState?.item ?? null}
        initialSaveDir={filePickState?.saveDir ?? null}
        defaultDir={settings.download_dir}
        recentDirs={settings.recent_download_dirs ?? []}
        defaultCreateSubfolder={settings.create_pack_subfolder ?? true}
        autoFetchSubtitles={settings.auto_fetch_subtitles}
        isAndroid={isAndroid}
        onSaveDirUsed={handleSaveDirUsed}
        onPreview={setPreviewTarget}
        onInspectZip={setRemoteZipTarget}
        onClose={() => setFilePickState(null)}
        onDownloadsStarted={() => setActiveTab("downloads")}
        onNotify={notify}
      />

      <RemoteZipModal
        target={remoteZipTarget}
        defaultDir={settings.download_dir}
        recentDirs={settings.recent_download_dirs ?? []}
        isAndroid={isAndroid}
        onSaveDirUsed={handleSaveDirUsed}
        onClose={() => setRemoteZipTarget(null)}
        onNotify={notify}
      />

      <VideoPreviewPlayer
        target={previewTarget}
        onClose={() => setPreviewTarget(null)}
        onNotify={notify}
      />

      <SubtitlesModal
        target={subtitlesTarget}
        onClose={() => setSubtitlesTarget(null)}
        onNotify={notify}
      />

      <SaveLocationModal
        open={savePrompt !== null}
        itemName={savePrompt?.itemName ?? ""}
        sizeHint={savePrompt?.sizeHint ?? 0}
        defaultDir={settings.download_dir}
        recentDirs={settings.recent_download_dirs ?? []}
        isAndroid={isAndroid}
        askSaveLocation={settings.ask_save_location}
        askSubtitlesOnVideo={Boolean(settings.ask_subtitles_on_video)}
        defaultAutoSubtitles={settings.auto_fetch_subtitles}
        defaultSubtitleLanguages={settings.subtitle_languages ?? ["ar", "en"]}
        onConfirm={handleConfirmSaveDir}
        onRemoveRecent={handleRemoveRecentDir}
        onCancel={handleCancelSaveDir}
      />

      <ClipboardWatcherBanner
        match={clipboardMatch}
        onAccept={handleAcceptClipboardLink}
        onDismiss={() => setClipboardMatch(null)}
      />

      {!isAndroid && (
        <PowerActionBanner
          action={powerCountdown !== null && powerAction !== "none" ? powerAction : null}
          secondsLeft={powerCountdown ?? 0}
          onCancel={() => {
            setPowerCountdown(null);
            setPowerAction("none");
            api.triggerPowerAction("cancel_shutdown").catch(() => {});
            notify("info", translate(getActiveLanguage(), "toast.powerCancelled"));
          }}
          onExecuteNow={() => {
            if (powerAction !== "none") executePowerActionNow(powerAction);
          }}
        />
      )}

      <ToastContainer toasts={toasts} onDismiss={dismissToast} />
    </div>
    </I18nProvider>
  );
}
