import { memo, useEffect, useMemo, useState, type ReactNode } from "react";
import {
  Activity,
  Bug,
  CheckCircle2,
  ChevronDown,
  ClipboardCopy,
  ClipboardPaste,
  Coffee,
  Download,
  ExternalLink,
  FileArchive,
  FileDown,
  FileUp,
  FolderOpen,
  Github,
  Globe,
  Heart,
  KeyRound,
  Loader2,
  Magnet,
  Palette,
  Plus,
  Puzzle,
  RefreshCw,
  RotateCcw,
  Save,
  Search,
  Server,
  Share2,
  ShieldCheck,
  SlidersHorizontal,
  Subtitles,
  Trash2,
  Wrench,
  X,
} from "lucide-react";
import { BrandMark } from "../components/BrandMark";
import type {
  AccountView,
  AppLanguage,
  AppSettings,
  AppTheme,
  BrowserBridgeStatus,
  CustomIndexer,
  CustomThemeColors,
  DebridProviderKind,
  HatchZipStatus,
  IndexerHealthStatus,
  PlatformInfo,
  ProtocolAssociationStatus,
  SearchEngineDescriptor,
  UpdateCheckResult,
  UpdateProgressEvent,
  UserAccountInfo,
} from "../types";
import { api } from "../lib/api";
import { formatBytes, providerAccent } from "../lib/format";
import {
  DEFAULT_CUSTOM_THEME,
  THEME_PRESETS,
  applyThemeToDocument,
  getThemePreset,
  isValidHexColor,
  loadCustomThemeColors,
  normalizeTheme,
  saveCustomThemeColors,
} from "../lib/themes";
import {
  normalizeLanguage,
  SUPPORTED_LANGUAGES,
  translateSubLang,
  useI18n,
  writeStoredLanguage,
  writeStoredTheme,
  type TranslationKey,
} from "../lib/i18n";

interface SettingsViewProps {
  settings: AppSettings;
  accounts: AccountView[];
  engines: SearchEngineDescriptor[];
  isAndroid?: boolean;
  platformInfo?: PlatformInfo | null;
  initialUpdateResult?: UpdateCheckResult | null;
  onRefreshPlatformInfo?: () => void;
  onSettingsSaved: (s: AppSettings) => void;
  onAccountsChanged: () => void;
  onEnginesChanged: () => void;
  onOpenSearchPlugins?: (autoCheck?: boolean) => void;
  onNotify: (type: "success" | "error" | "info", title: string, detail?: string) => void;
}

type SettingsTab =
  | "general"
  | "accounts"
  | "downloads"
  | "subtitles"
  | "search"
  | "system";

const TABS: { id: SettingsTab; labelKey: TranslationKey; icon: typeof Search }[] = [
  { id: "general", labelKey: "settings.tab.general", icon: SlidersHorizontal },
  { id: "accounts", labelKey: "settings.tab.accounts", icon: KeyRound },
  { id: "downloads", labelKey: "settings.tab.downloads", icon: Download },
  { id: "subtitles", labelKey: "settings.tab.subtitles", icon: Subtitles },
  { id: "search", labelKey: "settings.tab.search", icon: Search },
  { id: "system", labelKey: "settings.tab.system", icon: Wrench },
];

const PROVIDER_OPTIONS: {
  id: DebridProviderKind;
  name: string;
  apiUrl: string;
}[] = [
  { id: "tor_box", name: "TorBox", apiUrl: "https://torbox.app/settings" },
  { id: "real_debrid", name: "Real-Debrid", apiUrl: "https://real-debrid.com/apitoken" },
  { id: "all_debrid", name: "AllDebrid", apiUrl: "https://alldebrid.com/apikeys" },
  { id: "premiumize", name: "Premiumize", apiUrl: "https://www.premiumize.me/account" },
];

const SUBTITLE_LANGS: { code: string; label: string }[] = [
  { code: "ar", label: "Arabic" },
  { code: "en", label: "English" },
  { code: "fr", label: "French" },
  { code: "es", label: "Spanish" },
  { code: "de", label: "German" },
  { code: "tr", label: "Turkish" },
  { code: "ru", label: "Russian" },
  { code: "it", label: "Italian" },
  { code: "pt", label: "Portuguese" },
  { code: "ja", label: "Japanese" },
  { code: "ko", label: "Korean" },
  { code: "hi", label: "Hindi" },
  { code: "zh", label: "Chinese" },
  { code: "fa", label: "Persian" },
  { code: "nl", label: "Dutch" },
  { code: "pl", label: "Polish" },
];

function Switch({
  checked,
  onChange,
  label,
}: {
  checked: boolean;
  onChange: (next: boolean) => void;
  label: string;
}) {
  return (
    <button
      type="button"
      role="switch"
      aria-checked={checked}
      aria-label={label}
      onClick={() => onChange(!checked)}
      className={`relative inline-flex h-5 w-9 shrink-0 items-center rounded-full transition-colors duration-200 cursor-pointer ${
        checked ? "bg-[#E78A4E]" : "bg-[#D4BE98]/20"
      }`}
    >
      <span
        className={`inline-block h-3.5 w-3.5 rounded-full transition-all duration-200 ${
          checked
            ? "ltr:translate-x-[18px] rtl:-translate-x-[18px] bg-[#1B1B1E]"
            : "ltr:translate-x-[3px] rtl:-translate-x-[3px] bg-[#D4BE98]"
        }`}
      />
    </button>
  );
}

function SettingRow({
  label,
  hint,
  children,
}: {
  label: string;
  hint?: string;
  children: ReactNode;
}) {
  return (
    <div className="flex items-center justify-between gap-4 py-2.5">
      <div className="min-w-0">
        <div className="text-xs font-medium text-[#EAE0CC]">{label}</div>
        {hint && <div className="text-[11px] text-[#99896E] mt-0.5">{hint}</div>}
      </div>
      <div className="shrink-0">{children}</div>
    </div>
  );
}

function ToggleRow({
  label,
  hint,
  checked,
  disabled = false,
  onChange,
}: {
  label: string;
  hint?: string;
  checked: boolean;
  disabled?: boolean;
  onChange: (next: boolean) => void;
}) {
  return (
    <div
      onClick={() => {
        if (!disabled) onChange(!checked);
      }}
      className={`flex items-center justify-between gap-4 py-2.5 select-none ${
        disabled ? "opacity-55 cursor-not-allowed" : "cursor-pointer"
      }`}
    >
      <div className="min-w-0">
        <div className="text-xs font-medium text-[#EAE0CC]">{label}</div>
        {hint && <div className="text-[11px] text-[#99896E] mt-0.5">{hint}</div>}
      </div>
      <div onClick={(e) => e.stopPropagation()} className="shrink-0">
        <Switch
          checked={checked}
          onChange={(v) => {
            if (!disabled) onChange(v);
          }}
          label={label}
        />
      </div>
    </div>
  );
}

function DropdownCard({
  title,
  badge,
  icon,
  defaultOpen = false,
  children,
}: {
  title: string;
  badge?: string;
  icon?: ReactNode;
  defaultOpen?: boolean;
  children: ReactNode;
}) {
  const [open, setOpen] = useState(defaultOpen);
  return (
    <section className="rounded-xl border border-[#D4BE98]/12 bg-[#222226] overflow-hidden">
      <button
        type="button"
        onClick={() => setOpen((v) => !v)}
        aria-expanded={open}
        className="w-full flex items-center justify-between gap-3 px-4 py-3 text-start hover:bg-[#D4BE98]/[0.03] transition-colors cursor-pointer"
      >
        <span className="flex items-center gap-2 min-w-0">
          {icon}
          <span className="text-xs font-semibold text-[#EAE0CC] truncate">{title}</span>
          {badge && (
            <span className="rounded border border-[#D4BE98]/16 bg-[#D4BE98]/[0.05] px-1.5 py-0.5 text-[10px] font-medium text-[#99896E] shrink-0">
              {badge}
            </span>
          )}
        </span>
        <ChevronDown
          className={`h-4 w-4 text-[#99896E] transition-transform duration-200 shrink-0 ${
            open ? "rotate-180" : ""
          }`}
        />
      </button>
      <div className="db-collapse" data-open={open}>
        <div>
          <div className="border-t border-[#D4BE98]/10 px-4 py-3 space-y-3">{children}</div>
        </div>
      </div>
    </section>
  );
}

export const SettingsView = memo(function SettingsView({
  settings,
  accounts,
  engines,
  isAndroid = false,
  platformInfo = null,
  initialUpdateResult = null,
  onRefreshPlatformInfo,
  onSettingsSaved,
  onAccountsChanged,
  onEnginesChanged,
  onOpenSearchPlugins,
  onNotify,
}: SettingsViewProps) {
  const { lang, t } = useI18n();
  const [tab, setTab] = useState<SettingsTab>(() =>
    accounts.length === 0 ? "accounts" : "general"
  );
  const [draft, setDraft] = useState<AppSettings>(settings);
  const [savingSettings, setSavingSettings] = useState(false);
  const [customColors, setCustomColors] = useState<CustomThemeColors>(() =>
    loadCustomThemeColors()
  );

  // Add account form
  const [provider, setProvider] = useState<DebridProviderKind>("tor_box");
  const [label, setLabel] = useState("My TorBox");
  const [apiKey, setApiKey] = useState("");
  const [testingKey, setTestingKey] = useState(false);
  const [addingAccount, setAddingAccount] = useState(false);
  const [testedInfo, setTestedInfo] = useState<UserAccountInfo | null>(null);

  // Custom Torznab indexers
  const [indexers, setIndexers] = useState<CustomIndexer[]>([]);
  const [idxName, setIdxName] = useState("");
  const [idxUrl, setIdxUrl] = useState("");
  const [idxKey, setIdxKey] = useState("");

  // Updates & FFmpeg status
  const [ffmpegReady, setFfmpegReady] = useState<boolean | null>(null);
  const [checkingUpdate, setCheckingUpdate] = useState(false);
  const [updateResult, setUpdateResult] = useState<UpdateCheckResult | null>(
    initialUpdateResult
  );
  const [installingUpdate, setInstallingUpdate] = useState(false);
  const [updateProgress, setUpdateProgress] = useState<UpdateProgressEvent | null>(null);

  // Protocol associations (Windows magnet: / .torrent)
  const [assocStatus, setAssocStatus] = useState<ProtocolAssociationStatus | null>(null);
  const [togglingAssoc, setTogglingAssoc] = useState(false);

  // Browser extension bridge & desktop autostart
  const [bridgeStatus, setBridgeStatus] = useState<BrowserBridgeStatus | null>(null);
  const [autostartEnabled, setAutostartEnabled] = useState(false);
  const [togglingAutostart, setTogglingAutostart] = useState(false);
  const [regenTokenBusy, setRegenTokenBusy] = useState(false);

  // HatchZip, keychain, media server test
  const [hatchStatus, setHatchStatus] = useState<HatchZipStatus | null>(null);
  const [keychainActive, setKeychainActive] = useState(false);
  const [testingMediaServer, setTestingMediaServer] = useState(false);

  // Indexer health check
  const [checkingHealth, setCheckingHealth] = useState(false);
  const [healthMap, setHealthMap] = useState<Record<string, IndexerHealthStatus>>({});

  // Backup / restore
  const [includeBackupKeys, setIncludeBackupKeys] = useState(false);
  const [importJsonText, setImportJsonText] = useState("");
  const [showImportBox, setShowImportBox] = useState(false);
  const [importingBackup, setImportingBackup] = useState(false);

  // Diagnostics
  const [includeDebugFilenames, setIncludeDebugFilenames] = useState(false);
  const [debugPreview, setDebugPreview] = useState<string | null>(null);
  const [loadingDebug, setLoadingDebug] = useState(false);
  const [appVersion, setAppVersion] = useState<string>(
    initialUpdateResult?.current_version ?? ""
  );

  useEffect(() => {
    let active = true;
    api.getAppVersion().then((v) => {
      if (active && v) setAppVersion(v);
    });
    return () => {
      active = false;
    };
  }, []);

  useEffect(() => {
    setDraft(settings);
  }, [settings]);

  useEffect(() => {
    if (initialUpdateResult) {
      setUpdateResult(initialUpdateResult);
      if (initialUpdateResult.current_version) {
        setAppVersion((prev) => prev || initialUpdateResult.current_version);
      }
    }
  }, [initialUpdateResult]);

  const hasUnsavedChanges = useMemo(
    () => JSON.stringify(draft) !== JSON.stringify(settings),
    [draft, settings]
  );

  useEffect(() => {
    api.listCustomIndexers().then(setIndexers).catch(() => {});
    api.checkFfmpegAvailable().then(setFfmpegReady).catch(() => setFfmpegReady(false));
    api
      .getHatchZipStatus()
      .then(setHatchStatus)
      .catch(() => setHatchStatus({ available: false, path: null }));
    api.isKeychainActive().then(setKeychainActive).catch(() => setKeychainActive(false));
    if (!isAndroid) {
      api.getProtocolAssociations().then(setAssocStatus).catch(() => {});
      api.getBrowserBridgeStatus().then(setBridgeStatus).catch(() => {});
      api.getAutostartEnabled().then(setAutostartEnabled).catch(() => {});
    }
    let unlistenUpdate: (() => void) | null = null;
    api
      .onUpdateProgress((evt) => setUpdateProgress(evt))
      .then((fn) => {
        unlistenUpdate = fn;
      })
      .catch(() => {});
    return () => {
      if (unlistenUpdate) unlistenUpdate();
    };
  }, [isAndroid]);

  const handleToggleAssociations = async (enable: boolean) => {
    setTogglingAssoc(true);
    try {
      const next = await api.setProtocolAssociations(enable);
      setAssocStatus(next);
      onNotify("success", enable ? t("toast.registeredDefault") : t("toast.associationsRemoved"));
    } catch (e) {
      onNotify("error", t("toast.associationsFailed"), String(e));
    } finally {
      setTogglingAssoc(false);
    }
  };

  const handleCheckIndexerHealth = async () => {
    setCheckingHealth(true);
    try {
      const list = await api.checkIndexersHealth();
      const map: Record<string, IndexerHealthStatus> = {};
      let okCount = 0;
      for (const item of list) {
        map[item.id] = item;
        if (item.online) okCount++;
      }
      setHealthMap(map);
      onNotify("info", t("toast.enginesOnline", { ok: okCount, total: list.length }));
    } catch (e) {
      onNotify("error", t("toast.healthCheckFailed"), String(e));
    } finally {
      setCheckingHealth(false);
    }
  };

  const handleExportBackup = async (mode: "file" | "copy" | "share") => {
    try {
      const json = await api.exportSettingsBundle(includeBackupKeys);
      if (mode === "share" && isAndroid) {
        await api.shareText("DebridRelay Backup", json);
        return;
      }
      if (mode === "copy" || isAndroid) {
        await api.copyText(json);
        onNotify(
          "success",
          t("toast.backupCopied"),
          includeBackupKeys ? t("toast.includesKeys") : t("toast.keysExcluded")
        );
        return;
      }
      const path = await api.pickSaveTextFile("debridrelay-backup.json", "JSON Backup", "json");
      if (!path) return;
      await api.writeTextFile(path, json);
      onNotify("success", t("toast.backupExported"));
    } catch (e) {
      onNotify("error", t("toast.exportFailed"), String(e));
    }
  };

  const applyImportJson = async (raw: string) => {
    if (!raw.trim()) return;
    setImportingBackup(true);
    try {
      const summary = await api.importSettingsBundle(raw);
      const freshSettings = await api.getSettings();
      const freshIdx = await api.listCustomIndexers();
      setIndexers(freshIdx);
      onSettingsSaved(freshSettings);
      onAccountsChanged();
      onEnginesChanged();
      setShowImportBox(false);
      setImportJsonText("");
      const notes = [
        summary.imported_indexers > 0
          ? t("toast.importIndexers", { count: summary.imported_indexers })
          : null,
        summary.imported_accounts > 0
          ? t("toast.importAccounts", { count: summary.imported_accounts })
          : null,
        summary.skipped_cross_os_paths ? t("toast.keptLocalPaths") : null,
      ]
        .filter(Boolean)
        .join(" · ");
      onNotify("success", t("toast.backupImported"), notes || undefined);
    } catch (e) {
      onNotify("error", t("toast.importFailed"), String(e));
    } finally {
      setImportingBackup(false);
    }
  };

  const handleImportFromFile = async () => {
    try {
      const path = await api.pickJsonFile();
      if (!path) return;
      const content = await api.readTextFile(path);
      await applyImportJson(content);
    } catch (e) {
      onNotify("error", t("toast.readFileFailed"), String(e));
    }
  };

  const handleDebugAction = async (action: "preview" | "copy" | "export" | "share") => {
    setLoadingDebug(true);
    try {
      const report = await api.getDebugReport(includeDebugFilenames);
      if (action === "preview") {
        setDebugPreview(debugPreview ? null : report);
      } else if (action === "share" && isAndroid) {
        await api.shareText("DebridRelay Debug Report", report);
      } else if (action === "copy") {
        await api.copyText(report);
        onNotify("success", t("toast.debugReportCopied"));
      } else {
        const path = await api.pickSaveTextFile(
          "debridrelay-debug-report.txt",
          "Text Report",
          "txt"
        );
        if (path) {
          await api.writeTextFile(path, report);
          onNotify("success", t("toast.reportExported"));
        }
      }
    } catch (e) {
      onNotify("error", t("toast.debugReportFailed"), String(e));
    } finally {
      setLoadingDebug(false);
    }
  };

  const handleInstallUpdate = async () => {
    if (!updateResult?.download_url) return;
    setInstallingUpdate(true);
    setUpdateProgress({ downloaded: 0, total: 0, stage: "downloading" });
    try {
      const msg = await api.downloadAndInstallUpdate(
        updateResult.download_url,
        updateResult.latest_version || "latest"
      );
      onNotify("success", t("toast.updateReady"), msg);
    } catch (e) {
      onNotify("error", t("toast.updateFailed"), String(e));
      setUpdateProgress(null);
    } finally {
      setInstallingUpdate(false);
    }
  };

  const handleCheckUpdates = async () => {
    setCheckingUpdate(true);
    try {
      const res = await api.checkForUpdates(draft.update_feed_url || null);
      setUpdateResult(res);
      onNotify(res.update_available ? "success" : "info", res.status_message);
    } catch (e) {
      onNotify("error", t("toast.updateCheckFailed"), String(e));
    } finally {
      setCheckingUpdate(false);
    }
  };

  const handleProviderSelect = (p: DebridProviderKind) => {
    setProvider(p);
    setTestedInfo(null);
    if (p === "tor_box") setLabel("My TorBox");
    else if (p === "real_debrid") setLabel("My Real-Debrid");
    else if (p === "premiumize") setLabel("My Premiumize");
    else setLabel("My AllDebrid");
  };

  const handleTestKey = async () => {
    if (!apiKey.trim()) return;
    setTestingKey(true);
    setTestedInfo(null);
    try {
      const info = await api.testApiKey(provider, apiKey.trim());
      setTestedInfo(info);
      onNotify("success", t("toast.verified"), info.plan_name);
    } catch (e) {
      onNotify("error", t("toast.verificationFailed"), String(e));
    } finally {
      setTestingKey(false);
    }
  };

  const handleAddAccount = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!apiKey.trim()) return;
    setAddingAccount(true);
    try {
      const res = await api.addAccount(provider, label, apiKey.trim(), true);
      setApiKey("");
      setTestedInfo(null);
      onAccountsChanged();
      onNotify("success", t("toast.providerConnected", { provider: res.account.provider_name }));
    } catch (err) {
      onNotify("error", t("toast.addAccountFailed"), String(err));
    } finally {
      setAddingAccount(false);
    }
  };

  const handleSaveSettings = async () => {
    setSavingSettings(true);
    try {
      const saved = await api.updateSettings(draft);
      onSettingsSaved(saved);
      onEnginesChanged();
      api.getHatchZipStatus().then(setHatchStatus).catch(() => {});
      onNotify("success", t("toast.settingsSaved"));
    } catch (err) {
      onNotify("error", t("toast.saveFailed"), String(err));
    } finally {
      setSavingSettings(false);
    }
  };

  const applyThemeImmediate = async (theme: AppTheme, customOverride?: CustomThemeColors) => {
    const normalized = normalizeTheme(theme);
    const activeCustom = customOverride ?? customColors;
    const preset =
      normalized === "custom"
        ? {
            id: "custom" as const,
            name: "Custom",
            bg: activeCustom.bg,
            surface: activeCustom.surface,
            fg: activeCustom.fg,
            accent: activeCustom.accent,
            isPureBlack: activeCustom.bg.toLowerCase() === "#000000",
          }
        : getThemePreset(normalized);
    const next: AppSettings = { ...draft, theme: normalized };
    setDraft(next);
    writeStoredTheme(normalized);
    applyThemeToDocument(normalized, true, normalized === "custom" ? activeCustom : undefined);
    if (isAndroid) {
      api.setAndroidThemeOled(Boolean(preset.isPureBlack)).catch(() => {});
    }
    try {
      const saved = await api.updateSettings(next);
      onSettingsSaved(saved);
    } catch {
      onSettingsSaved(next);
    }
  };

  const updateCustomColor = (key: keyof CustomThemeColors, raw: string) => {
    const next = { ...customColors, [key]: raw };
    setCustomColors(next);
    if (isValidHexColor(raw)) {
      const saved = saveCustomThemeColors(next);
      if (normalizeTheme(draft.theme) === "custom") {
        applyThemeToDocument("custom", false, saved);
        if (isAndroid) {
          api.setAndroidThemeOled(saved.bg.toLowerCase() === "#000000").catch(() => {});
        }
      }
    }
  };

  const startCustomFromPreset = (presetId: AppTheme) => {
    const src =
      presetId === "custom"
        ? DEFAULT_CUSTOM_THEME
        : getThemePreset(presetId);
    const cloned = saveCustomThemeColors({
      bg: src.bg,
      surface: src.surface,
      fg: src.fg,
      accent: src.accent,
    });
    setCustomColors(cloned);
    void applyThemeImmediate("custom", cloned);
  };

  const applyLanguageImmediate = async (language: AppLanguage) => {
    const next: AppSettings = { ...draft, language };
    setDraft(next);
    writeStoredLanguage(language);
    try {
      const saved = await api.updateSettings(next);
      onSettingsSaved(saved);
    } catch {
      onSettingsSaved(next);
    }
  };

  const toggleDefaultEngine = (id: string) => {
    setDraft((prev) => {
      const set = new Set(prev.enabled_search_engines);
      if (set.has(id)) set.delete(id);
      else set.add(id);
      return { ...prev, enabled_search_engines: Array.from(set) };
    });
  };

  const toggleSubtitleLanguage = (code: string) => {
    setDraft((prev) => {
      const list = prev.subtitle_languages ?? [];
      if (list.includes(code)) {
        const next = list.filter((c) => c !== code);
        return { ...prev, subtitle_languages: next.length > 0 ? next : [code] };
      }
      return { ...prev, subtitle_languages: [...list, code] };
    });
  };

  const handleAddIndexer = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!idxName.trim() || !idxUrl.trim()) return;
    try {
      const created = await api.saveCustomIndexer({
        id: null,
        name: idxName.trim(),
        url: idxUrl.trim(),
        apiKey: idxKey.trim(),
        enabled: true,
      });
      setIndexers((prev) => [...prev, created]);
      setIdxName("");
      setIdxUrl("");
      setIdxKey("");
      onEnginesChanged();
      onNotify("success", t("toast.indexerAdded"), created.name);
    } catch (err) {
      onNotify("error", t("toast.saveIndexerFailed"), String(err));
    }
  };

  const handleDeleteIndexer = async (id: string) => {
    try {
      await api.deleteCustomIndexer(id);
      setIndexers((prev) => prev.filter((i) => i.id !== id));
      onEnginesChanged();
    } catch (err) {
      onNotify("error", t("toast.removeIndexerFailed"), String(err));
    }
  };

  const [togglingPluginId, setTogglingPluginId] = useState<string | null>(null);

  const togglePluginEngine = async (pluginId: string, nextEnabled: boolean) => {
    setTogglingPluginId(pluginId);
    try {
      await api.toggleSearchPlugin(pluginId, nextEnabled);
      onEnginesChanged();
    } catch (err) {
      onNotify("error", t("toast.actionFailed"), String(err));
    } finally {
      setTogglingPluginId(null);
    }
  };

  const builtInEngines = engines.filter((e) => e.built_in);
  const pluginEngines = engines.filter((e) => !e.built_in && e.id.startsWith("plugin:"));
  const displayedEngines = [...builtInEngines, ...pluginEngines];
  const enabledDisplayedCount =
    builtInEngines.filter((e) => draft.enabled_search_engines.includes(e.id)).length +
    pluginEngines.filter((e) => e.enabled).length;
  const assocActive = Boolean(
    assocStatus?.magnet_registered && assocStatus?.torrent_registered
  );
  const inputCls =
    "w-full rounded-lg border border-[#D4BE98]/15 bg-[#161619] px-3 py-2 text-xs text-[#EAE0CC] placeholder:text-[#766A56] focus:border-[#E78A4E] focus:outline-none";
  const btnGhostCls =
    "db-press inline-flex items-center justify-center gap-1.5 rounded-lg border border-[#D4BE98]/16 bg-[#D4BE98]/[0.04] hover:bg-[#D4BE98]/[0.1] px-3 py-1.5 text-xs font-medium text-[#EAE0CC] disabled:opacity-45 cursor-pointer";
  const btnPrimaryCls =
    "db-press inline-flex items-center justify-center gap-1.5 rounded-lg bg-[#E78A4E] hover:bg-[#F09B63] px-3 py-1.5 text-xs font-semibold text-[#1B1B1E] disabled:opacity-45 cursor-pointer";

  const hasSubKeys = Boolean(draft.subdl_api_key?.trim() || draft.wyzie_api_key?.trim());
  const mediaServerBadge = draft.media_server_kind
    ? draft.media_server_kind[0].toUpperCase() + draft.media_server_kind.slice(1)
    : draft.organize_media_folders
    ? t("settings.sortingOn")
    : undefined;
  const activeDraftLang = normalizeLanguage(draft.language);
  const activeDraftTheme = normalizeTheme(draft.theme);
  const activeProviderOption =
    PROVIDER_OPTIONS.find((p) => p.id === provider) ?? PROVIDER_OPTIONS[0];

  return (
    <div className="relative flex flex-col h-full overflow-hidden">
      {/* Sticky Header + Category Tabs */}
      <header className="shrink-0 border-b border-[#D4BE98]/10 bg-[#151518] px-3.5 md:px-6 pt-3.5 md:pt-5 pb-3">
        <div className="w-full max-w-[1200px] mx-auto space-y-3">
          <div className="flex items-center justify-between gap-2">
            <h2 className="text-base md:text-lg font-semibold text-[#EAE0CC] tracking-tight">
              {t("settings.title")}
            </h2>
            {appVersion && (
              <span
                dir="ltr"
                className="rounded border border-[#D4BE98]/14 bg-[#D4BE98]/[0.04] px-2 py-0.5 text-[10px] font-mono text-[#99896E]"
              >
                v{appVersion}
              </span>
            )}
          </div>

          <div
            role="tablist"
            aria-label={t("settings.categoriesAria")}
            className="flex items-center gap-1 overflow-x-auto no-scrollbar"
          >
            {TABS.map((item) => {
              const Icon = item.icon;
              const active = tab === item.id;
              return (
                <button
                  key={item.id}
                  type="button"
                  role="tab"
                  aria-selected={active}
                  onClick={() => setTab(item.id)}
                  className={`relative inline-flex items-center gap-1.5 rounded-lg px-3 py-1.5 text-xs font-medium whitespace-nowrap shrink-0 transition-colors cursor-pointer ${
                    active
                      ? "bg-[#E78A4E]/15 text-[#E78A4E] border border-[#E78A4E]/30"
                      : "text-[#99896E] hover:text-[#EAE0CC] hover:bg-[#D4BE98]/[0.05] border border-transparent"
                  }`}
                >
                  <Icon className="h-3.5 w-3.5 shrink-0" />
                  <span>{t(item.labelKey)}</span>
                  {item.id === "system" && updateResult?.update_available && (
                    <span className="h-1.5 w-1.5 rounded-full bg-[#E78A4E]" />
                  )}
                </button>
              );
            })}
          </div>
        </div>
      </header>

      {/* Active Tab Content */}
      <div className="flex-1 overflow-y-auto px-3.5 md:px-6 py-4 md:py-5">
        <div key={tab} className="db-view-enter w-full max-w-[1200px] mx-auto space-y-3 pb-20">
          {/* GENERAL */}
          {tab === "general" && (
            <>
              <section className="rounded-xl border border-[#D4BE98]/12 bg-[#222226] px-4 py-1 divide-y divide-[#D4BE98]/10">
                {/* Language Dropdown */}
                <SettingRow label={t("settings.language")}>
                  <div className="inline-flex items-center gap-2">
                    <Globe className="h-3.5 w-3.5 text-[#E78A4E] shrink-0" />
                    <label className="sr-only" htmlFor="language-select">
                      {t("settings.language")}
                    </label>
                    <select
                      id="language-select"
                      value={activeDraftLang}
                      onChange={(e) => applyLanguageImmediate(normalizeLanguage(e.target.value))}
                      className="min-w-[170px] rounded-lg border border-[#D4BE98]/16 bg-[#161619] px-3 py-1.5 text-xs font-medium text-[#EAE0CC] focus:border-[#E78A4E] focus:outline-none cursor-pointer"
                    >
                      {SUPPORTED_LANGUAGES.map((opt) => (
                        <option key={opt.code} value={opt.code} className="bg-[#161619]">
                          {opt.nativeName} ({opt.badge})
                        </option>
                      ))}
                    </select>
                  </div>
                </SettingRow>

                {/* Theme Dropdown + Live Swatch + Custom Theme Editor */}
                <div className="py-2.5 space-y-3">
                  <div className="flex flex-wrap items-center justify-between gap-3">
                    <div className="min-w-0">
                      <div className="text-xs font-medium text-[#EAE0CC]">{t("settings.theme")}</div>
                      <div className="text-[11px] text-[#99896E] mt-0.5">
                        {t("settings.themeHint")}
                      </div>
                    </div>
                    <div className="flex flex-wrap items-center gap-2">
                      {(() => {
                        const cur =
                          activeDraftTheme === "custom"
                            ? customColors
                            : getThemePreset(activeDraftTheme);
                        return (
                          <div
                            aria-hidden="true"
                            className="flex h-7 w-9 items-center justify-center gap-1 rounded-lg border shrink-0"
                            style={{
                              backgroundColor: cur.bg,
                              borderColor: cur.accent,
                            }}
                          >
                            <span
                              className="h-2 w-2 rounded-full"
                              style={{ backgroundColor: cur.fg }}
                            />
                            <span
                              className="h-2 w-2 rounded-full"
                              style={{ backgroundColor: cur.accent }}
                            />
                          </div>
                        );
                      })()}
                      <label className="sr-only" htmlFor="theme-preset-select">
                        {t("settings.themePreset")}
                      </label>
                      <select
                        id="theme-preset-select"
                        value={activeDraftTheme}
                        onChange={(e) => applyThemeImmediate(normalizeTheme(e.target.value))}
                        className="min-w-[170px] rounded-lg border border-[#D4BE98]/16 bg-[#161619] px-3 py-1.5 text-xs font-medium text-[#EAE0CC] focus:border-[#E78A4E] focus:outline-none cursor-pointer"
                      >
                        {THEME_PRESETS.map((preset) => (
                          <option key={preset.id} value={preset.id} className="bg-[#161619]">
                            {preset.id === "dark"
                              ? `${t("settings.themeDark")} (${t("settings.themeDefaultBadge")})`
                              : preset.id === "oled"
                              ? t("settings.themeOled")
                              : preset.name}
                          </option>
                        ))}
                        <option value="custom" className="bg-[#161619]">
                          {t("settings.themeCustom")}
                        </option>
                      </select>
                      {activeDraftTheme !== "custom" && (
                        <button
                          type="button"
                          onClick={() => startCustomFromPreset(activeDraftTheme)}
                          title={t("settings.themeCustomizeTitle")}
                          className="db-press inline-flex items-center gap-1 rounded-lg border border-[#D4BE98]/16 bg-[#18181B] hover:bg-[#D4BE98]/[0.08] px-2.5 py-1.5 text-[11px] font-medium text-[#EAE0CC] cursor-pointer"
                        >
                          <Palette className="h-3.5 w-3.5 text-[#E78A4E]" />
                          <span className="hidden sm:inline">{t("settings.themeCustomize")}</span>
                        </button>
                      )}
                      {activeDraftTheme !== "dark" && (
                        <button
                          type="button"
                          onClick={() => applyThemeImmediate("dark")}
                          title={t("settings.themeReset")}
                          aria-label={t("settings.themeReset")}
                          className="db-press inline-flex items-center gap-1 rounded-lg border border-[#D4BE98]/14 bg-[#18181B] px-2 py-1.5 text-[11px] font-medium text-[#99896E] hover:text-[#EAE0CC] cursor-pointer"
                        >
                          <RotateCcw className="h-3 w-3" />
                          <span className="hidden sm:inline">{t("settings.themeReset")}</span>
                        </button>
                      )}
                    </div>
                  </div>

                  {/* Inline Custom Theme Color Editor */}
                  {activeDraftTheme === "custom" && (
                    <div className="db-banner-enter rounded-xl border border-[#E78A4E]/30 bg-[#18181B] p-3.5 space-y-3">
                      <div className="flex flex-wrap items-center justify-between gap-2">
                        <div className="flex items-center gap-2 text-xs font-semibold text-[#EAE0CC]">
                          <Palette className="h-3.5 w-3.5 text-[#E78A4E]" />
                          <span>{t("settings.customThemeTitle")}</span>
                        </div>
                        <div className="flex flex-wrap items-center gap-2">
                          <select
                            value=""
                            onChange={(e) => {
                              if (e.target.value) {
                                startCustomFromPreset(normalizeTheme(e.target.value));
                              }
                            }}
                            aria-label={t("settings.customCopyFrom")}
                            className="rounded-lg border border-[#D4BE98]/16 bg-[#161619] px-2 py-1 text-[11px] text-[#D4BE98] focus:border-[#E78A4E] focus:outline-none cursor-pointer"
                          >
                            <option value="" className="bg-[#161619]">
                              {t("settings.customCopyFrom")}
                            </option>
                            {THEME_PRESETS.map((p) => (
                              <option key={p.id} value={p.id} className="bg-[#161619]">
                                {p.name}
                              </option>
                            ))}
                          </select>
                          <button
                            type="button"
                            onClick={() => startCustomFromPreset("custom")}
                            className="inline-flex items-center gap-1 rounded-lg border border-[#D4BE98]/14 bg-[#161619] hover:bg-[#D4BE98]/[0.08] px-2 py-1 text-[11px] text-[#99896E] hover:text-[#EAE0CC] cursor-pointer"
                          >
                            <RotateCcw className="h-3 w-3" />
                            <span>{t("settings.themeReset")}</span>
                          </button>
                        </div>
                      </div>

                      <div className="grid grid-cols-1 sm:grid-cols-2 lg:grid-cols-4 gap-2.5">
                        {(
                          [
                            { key: "bg" as const, labelKey: "settings.customBg" as const },
                            { key: "surface" as const, labelKey: "settings.customSurface" as const },
                            { key: "accent" as const, labelKey: "settings.customAccent" as const },
                            { key: "fg" as const, labelKey: "settings.customText" as const },
                          ] as const
                        ).map((field) => {
                          const val = customColors[field.key];
                          const pickerVal = isValidHexColor(val)
                            ? val
                            : DEFAULT_CUSTOM_THEME[field.key];
                          return (
                            <div
                              key={field.key}
                              className="rounded-lg border border-[#D4BE98]/12 bg-[#161619] p-2.5 space-y-1.5"
                            >
                              <div className="text-[11px] font-medium text-[#99896E]">
                                {t(field.labelKey)}
                              </div>
                              <div className="flex items-center gap-2">
                                <label
                                  className="relative h-7 w-9 rounded-md border border-white/15 overflow-hidden cursor-pointer shrink-0"
                                  style={{ backgroundColor: pickerVal }}
                                >
                                  <input
                                    type="color"
                                    value={pickerVal}
                                    onChange={(e) => updateCustomColor(field.key, e.target.value)}
                                    aria-label={t(field.labelKey)}
                                    className="absolute inset-0 opacity-0 w-full h-full cursor-pointer"
                                  />
                                </label>
                                <input
                                  type="text"
                                  dir="ltr"
                                  value={val}
                                  maxLength={7}
                                  onChange={(e) => updateCustomColor(field.key, e.target.value)}
                                  className="w-full min-w-0 rounded-md border border-[#D4BE98]/14 bg-[#18181B] px-2 py-1 font-mono text-[11px] uppercase text-[#EAE0CC] focus:border-[#E78A4E] focus:outline-none"
                                />
                              </div>
                            </div>
                          );
                        })}
                      </div>
                    </div>
                  )}
                </div>
              </section>

              <section className="rounded-xl border border-[#D4BE98]/12 bg-[#222226] px-4 py-1 divide-y divide-[#D4BE98]/10">
                <SettingRow label={t("settings.speedUnit")}>
                  <div dir="ltr" className="inline-flex rounded-lg border border-[#D4BE98]/14 bg-[#161619] p-0.5">
                    <button
                      type="button"
                      onClick={() => setDraft({ ...draft, speed_unit: "mbps" })}
                      className={`rounded-md px-2.5 py-1 text-xs font-semibold cursor-pointer ${
                        draft.speed_unit !== "mbs"
                          ? "bg-[#E78A4E] text-[#1B1B1E]"
                          : "text-[#99896E] hover:text-[#EAE0CC]"
                      }`}
                    >
                      Mbps
                    </button>
                    <button
                      type="button"
                      onClick={() => setDraft({ ...draft, speed_unit: "mbs" })}
                      className={`rounded-md px-2.5 py-1 text-xs font-semibold cursor-pointer ${
                        draft.speed_unit === "mbs"
                          ? "bg-[#E78A4E] text-[#1B1B1E]"
                          : "text-[#99896E] hover:text-[#EAE0CC]"
                      }`}
                    >
                      MB/s
                    </button>
                  </div>
                </SettingRow>

                {!isAndroid && (
                  <>
                    <ToggleRow
                      label={t("settings.minimizeToTray")}
                      checked={draft.minimize_to_tray}
                      onChange={(v) => setDraft({ ...draft, minimize_to_tray: v })}
                    />
                    <ToggleRow
                      label={t("settings.startWithSystem")}
                      hint={t("settings.startWithSystemDesc")}
                      checked={autostartEnabled}
                      disabled={togglingAutostart}
                      onChange={async (v) => {
                        setTogglingAutostart(true);
                        try {
                          const res = await api.setAutostartEnabled(v);
                          setAutostartEnabled(res);
                        } catch (e) {
                          onNotify("error", t("toast.saveFailed"), String(e));
                        } finally {
                          setTogglingAutostart(false);
                        }
                      }}
                    />
                  </>
                )}

                <ToggleRow
                  label={t("settings.watchClipboard")}
                  checked={draft.watch_clipboard}
                  onChange={(v) => setDraft({ ...draft, watch_clipboard: v })}
                />

                <ToggleRow
                  label={t("settings.notifyComplete")}
                  checked={draft.notify_on_complete}
                  onChange={(v) => setDraft({ ...draft, notify_on_complete: v })}
                />

                <ToggleRow
                  label={t("settings.playSound")}
                  checked={draft.play_completion_sound}
                  onChange={(v) => setDraft({ ...draft, play_completion_sound: v })}
                />

                {!isAndroid && assocStatus?.supported && (
                  <SettingRow
                    label={t("settings.handleProtocols")}
                    hint={assocActive ? t("settings.registered") : t("settings.notSet")}
                  >
                    <button
                      type="button"
                      disabled={togglingAssoc}
                      onClick={() => handleToggleAssociations(!assocActive)}
                      className={
                        assocActive
                          ? "db-press inline-flex items-center gap-1.5 rounded-lg border border-[#D86F5B]/40 bg-[#D86F5B]/12 hover:bg-[#D86F5B]/20 px-3 py-1.5 text-xs font-medium text-[#EBB8AD] disabled:opacity-45 cursor-pointer"
                          : btnGhostCls
                      }
                    >
                      {togglingAssoc ? (
                        <Loader2 className="h-3.5 w-3.5 animate-spin" />
                      ) : (
                        <Magnet className="h-3.5 w-3.5" />
                      )}
                      <span>
                        {assocActive ? t("settings.unregister") : t("settings.setDefault")}
                      </span>
                    </button>
                  </SettingRow>
                )}
              </section>

              {isAndroid && (
                <section className="rounded-xl border border-[#D4BE98]/12 bg-[#222226] px-4 py-1 divide-y divide-[#D4BE98]/10">
                  <SettingRow label={t("settings.storageAccess")}>
                    {platformInfo?.storage_permission_granted ? (
                      <span className="inline-flex items-center gap-1 text-xs font-medium text-[#E78A4E]">
                        <CheckCircle2 className="h-3.5 w-3.5" />
                        {t("settings.allowed")}
                      </span>
                    ) : (
                      <button
                        type="button"
                        onClick={async () => {
                          try {
                            await api.requestAndroidStoragePermission();
                          } catch (err) {
                            onNotify("error", t("toast.actionFailed"), String(err));
                          }
                          onRefreshPlatformInfo?.();
                        }}
                        className={btnPrimaryCls}
                      >
                        {t("common.allow")}
                      </button>
                    )}
                  </SettingRow>
                  <SettingRow label={t("settings.notifications")}>
                    {platformInfo?.notification_permission_granted ? (
                      <span className="inline-flex items-center gap-1 text-xs font-medium text-[#E78A4E]">
                        <CheckCircle2 className="h-3.5 w-3.5" />
                        {t("settings.allowed")}
                      </span>
                    ) : (
                      <button
                        type="button"
                        onClick={async () => {
                          try {
                            await api.requestAndroidNotificationPermission();
                          } catch (err) {
                            onNotify("error", t("toast.actionFailed"), String(err));
                          }
                          onRefreshPlatformInfo?.();
                        }}
                        className={btnPrimaryCls}
                      >
                        {t("common.allow")}
                      </button>
                    )}
                  </SettingRow>
                </section>
              )}
            </>
          )}

          {/* ACCOUNTS */}
          {tab === "accounts" && (
            <>
              <section className="rounded-xl border border-[#D4BE98]/12 bg-[#222226] p-4 space-y-3">
                <div className="flex items-center justify-between gap-2">
                  <span className="text-[11px] font-semibold uppercase tracking-wider text-[#99896E]">
                    {t("settings.connected")}
                  </span>
                  {keychainActive && (
                    <span className="inline-flex items-center gap-1 rounded border border-[#E78A4E]/30 bg-[#E78A4E]/10 px-2 py-0.5 text-[10px] font-medium text-[#E78A4E]">
                      <ShieldCheck className="h-3 w-3" />
                      {t("settings.credentialManager")}
                    </span>
                  )}
                </div>

                {accounts.length === 0 ? (
                  <div className="py-4 text-center text-xs text-[#99896E]">
                    {t("settings.noAccounts")}
                  </div>
                ) : (
                  <div className="space-y-2">
                    {accounts.map((acc) => (
                      <div
                        key={acc.id}
                        className={`flex flex-wrap items-center justify-between gap-2.5 rounded-xl border px-3.5 py-2.5 ${
                          acc.is_active
                            ? "border-[#E78A4E]/40 bg-[#E78A4E]/10"
                            : "border-[#D4BE98]/10 bg-[#18181B]"
                        }`}
                      >
                        <div className="flex items-center gap-2.5 min-w-0">
                          <span
                            dir="ltr"
                            className={`rounded border px-2 py-0.5 text-[10px] font-semibold shrink-0 ${providerAccent(
                              acc.provider
                            )}`}
                          >
                            {acc.provider_name}
                          </span>
                          <div className="min-w-0">
                            <div className="text-xs font-semibold text-[#EAE0CC] truncate">
                              {acc.label}
                            </div>
                            <div dir="ltr" className="text-[11px] font-mono text-[#99896E] truncate text-start">
                              {acc.masked_api_key}
                            </div>
                          </div>
                        </div>
                        <div className="flex items-center gap-1.5">
                          {acc.is_active ? (
                            <span className="inline-flex items-center gap-1 rounded-md bg-[#E78A4E]/18 px-2 py-1 text-[11px] font-semibold text-[#E78A4E]">
                              <CheckCircle2 className="h-3 w-3" />
                              {t("common.active")}
                            </span>
                          ) : (
                            <button
                              type="button"
                              onClick={async () => {
                                await api.setActiveAccount(acc.id);
                                onAccountsChanged();
                              }}
                              className={btnGhostCls}
                            >
                              {t("common.use")}
                            </button>
                          )}
                          <button
                            type="button"
                            aria-label={t("settings.removeAccountAria", { label: acc.label })}
                            onClick={async () => {
                              await api.deleteAccount(acc.id);
                              onAccountsChanged();
                              onNotify("info", t("toast.removedLabel", { label: acc.label }));
                            }}
                            className="rounded-lg p-1.5 text-[#99896E] hover:text-[#D86F5B] hover:bg-[#D86F5B]/10 cursor-pointer"
                          >
                            <Trash2 className="h-3.5 w-3.5" />
                          </button>
                        </div>
                      </div>
                    ))}
                  </div>
                )}
              </section>

              <DropdownCard
                title={t("settings.addAccount")}
                icon={<Plus className="h-3.5 w-3.5 text-[#E78A4E]" />}
                defaultOpen={accounts.length === 0}
              >
                <form onSubmit={handleAddAccount} className="space-y-3">
                  <div className="grid grid-cols-2 sm:grid-cols-4 gap-2">
                    {PROVIDER_OPTIONS.map((p) => (
                      <button
                        key={p.id}
                        type="button"
                        onClick={() => handleProviderSelect(p.id)}
                        className={`rounded-lg border px-3 py-2 text-xs font-semibold transition-colors cursor-pointer ${
                          provider === p.id
                            ? "border-[#E78A4E]/55 bg-[#E78A4E]/15 text-[#EAE0CC]"
                            : "border-[#D4BE98]/12 bg-[#161619] text-[#99896E] hover:text-[#EAE0CC]"
                        }`}
                      >
                        {p.name}
                      </button>
                    ))}
                  </div>

                  <div className="grid grid-cols-1 sm:grid-cols-3 gap-2.5">
                    <div>
                      <label
                        htmlFor="add-account-label"
                        className="block text-[11px] font-medium text-[#D4BE98] mb-1"
                      >
                        {t("settings.label")}
                      </label>
                      <input
                        id="add-account-label"
                        type="text"
                        value={label}
                        onChange={(e) => setLabel(e.target.value)}
                        className={inputCls}
                      />
                    </div>
                    <div className="sm:col-span-2">
                      <div className="flex items-center justify-between gap-2 mb-1">
                        <label
                          htmlFor="add-account-key"
                          className="block text-[11px] font-medium text-[#D4BE98]"
                        >
                          {t("settings.apiKey")}
                        </label>
                        <button
                          type="button"
                          onClick={() => api.openExternalUrl(activeProviderOption.apiUrl)}
                          className="inline-flex items-center gap-1 text-[11px] font-medium text-[#E78A4E] hover:underline cursor-pointer"
                        >
                          <span>
                            {t("settings.getApiKey", { provider: activeProviderOption.name })}
                          </span>
                          <ExternalLink className="h-3 w-3 shrink-0" />
                        </button>
                      </div>
                      <div className="flex gap-1.5">
                        <input
                          id="add-account-key"
                          type="password"
                          dir={apiKey ? "ltr" : undefined}
                          value={apiKey}
                          onChange={(e) => setApiKey(e.target.value)}
                          placeholder={t("settings.pasteApiKey")}
                          className={`${inputCls} font-mono`}
                        />
                        {isAndroid && (
                          <button
                            type="button"
                            onClick={async () => {
                              try {
                                const txt = await api.readClipboardText(true);
                                if (txt?.trim()) setApiKey(txt.trim());
                              } catch {
                                // ignore
                              }
                            }}
                            className={`${btnGhostCls} shrink-0`}
                          >
                            <ClipboardPaste className="h-3.5 w-3.5" />
                            <span>{t("common.paste")}</span>
                          </button>
                        )}
                      </div>
                    </div>
                  </div>

                  {testedInfo && (
                    <div className="flex items-center gap-2 rounded-lg border border-[#E78A4E]/30 bg-[#E78A4E]/10 px-3 py-2 text-xs text-[#EAE0CC]">
                      <ShieldCheck className="h-3.5 w-3.5 text-[#E78A4E]" />
                      <span dir="ltr">
                        {testedInfo.plan_name}
                        {testedInfo.email ? ` · ${testedInfo.email}` : ""}
                      </span>
                    </div>
                  )}

                  <div className="flex items-center justify-end gap-2">
                    <button
                      type="button"
                      onClick={handleTestKey}
                      disabled={testingKey || !apiKey.trim()}
                      className={btnGhostCls}
                    >
                      {testingKey && <Loader2 className="h-3.5 w-3.5 animate-spin" />}
                      <span>{t("common.test")}</span>
                    </button>
                    <button
                      type="submit"
                      disabled={addingAccount || !apiKey.trim()}
                      className={btnPrimaryCls}
                    >
                      {addingAccount ? (
                        <Loader2 className="h-3.5 w-3.5 animate-spin" />
                      ) : (
                        <Plus className="h-3.5 w-3.5" />
                      )}
                      <span>{t("settings.saveAccount")}</span>
                    </button>
                  </div>
                </form>
              </DropdownCard>
            </>
          )}

          {/* DOWNLOADS */}
          {tab === "downloads" && (
            <>
              <section className="rounded-xl border border-[#D4BE98]/12 bg-[#222226] p-4 space-y-4">
                <div>
                  <label
                    htmlFor="download-dir-input"
                    className="block text-[11px] font-medium text-[#D4BE98] mb-1.5"
                  >
                    {t("settings.downloadFolder")}
                  </label>
                  <div className="flex gap-2">
                    <input
                      id="download-dir-input"
                      type="text"
                      dir="ltr"
                      value={draft.download_dir}
                      onChange={(e) => setDraft({ ...draft, download_dir: e.target.value })}
                      className={`${inputCls} font-mono`}
                    />
                    {!isAndroid && (
                      <button
                        type="button"
                        onClick={async () => {
                          const folder = await api.pickFolder(draft.download_dir);
                          if (folder) setDraft({ ...draft, download_dir: folder });
                        }}
                        className={`${btnGhostCls} shrink-0`}
                      >
                        <FolderOpen className="h-3.5 w-3.5" />
                        <span>{t("common.browse")}</span>
                      </button>
                    )}
                  </div>
                </div>

                <div className="grid grid-cols-1 sm:grid-cols-3 gap-4">
                  <div>
                    <div className="flex items-center justify-between text-xs mb-1.5">
                      <span className="text-[#D4BE98]">{t("settings.connections")}</span>
                      <span dir="ltr" className="font-mono font-semibold text-[#E78A4E]">
                        {draft.connections_per_download}x
                      </span>
                    </div>
                    <input
                      type="range"
                      min={1}
                      max={32}
                      value={draft.connections_per_download}
                      onChange={(e) =>
                        setDraft({
                          ...draft,
                          connections_per_download: Number(e.target.value),
                        })
                      }
                      className="w-full accent-[#E78A4E]"
                    />
                  </div>

                  <div>
                    <div className="flex items-center justify-between text-xs mb-1.5">
                      <span className="text-[#D4BE98]">{t("settings.simultaneous")}</span>
                      <span className="font-mono font-semibold text-[#E78A4E]">
                        {draft.max_concurrent_downloads}
                      </span>
                    </div>
                    <input
                      type="range"
                      min={1}
                      max={10}
                      value={draft.max_concurrent_downloads}
                      onChange={(e) =>
                        setDraft({
                          ...draft,
                          max_concurrent_downloads: Number(e.target.value),
                        })
                      }
                      className="w-full accent-[#E78A4E]"
                    />
                  </div>

                  <div>
                    <label
                      htmlFor="speed-limit-input"
                      className="block text-xs text-[#D4BE98] mb-1"
                    >
                      {t("settings.speedLimit")}
                    </label>
                    <input
                      id="speed-limit-input"
                      type="number"
                      min={0}
                      step={512}
                      placeholder={t("settings.unlimited")}
                      value={draft.speed_limit_kbps}
                      onChange={(e) =>
                        setDraft({
                          ...draft,
                          speed_limit_kbps: Math.max(0, Number(e.target.value) || 0),
                        })
                      }
                      className={`${inputCls} font-mono py-1.5`}
                    />
                  </div>
                </div>
              </section>

              <section className="rounded-xl border border-[#D4BE98]/12 bg-[#222226] px-4 py-1 divide-y divide-[#D4BE98]/10">
                <ToggleRow
                  label={t("settings.askSaveLocation")}
                  checked={draft.ask_save_location}
                  onChange={(v) => setDraft({ ...draft, ask_save_location: v })}
                />
                <ToggleRow
                  label={t("settings.createPackSubfolder")}
                  checked={draft.create_pack_subfolder}
                  onChange={(v) => setDraft({ ...draft, create_pack_subfolder: v })}
                />
                <ToggleRow
                  label={t("settings.autoResumeReconnect")}
                  checked={draft.auto_resume_on_reconnect ?? true}
                  onChange={(v) => setDraft({ ...draft, auto_resume_on_reconnect: v })}
                />
                <ToggleRow
                  label={t("settings.autoVerifyIntegrity")}
                  hint={t("settings.autoVerifyIntegrityHint")}
                  checked={draft.auto_verify_integrity ?? true}
                  onChange={(v) => setDraft({ ...draft, auto_verify_integrity: v })}
                />
                <SettingRow label={t("settings.torboxSeeding")}>
                  <select
                    value={draft.torbox_seed_preference}
                    onChange={(e) =>
                      setDraft({
                        ...draft,
                        torbox_seed_preference: Number(e.target.value),
                      })
                    }
                    className="rounded-lg border border-[#D4BE98]/15 bg-[#161619] px-2.5 py-1.5 text-xs text-[#EAE0CC] focus:border-[#E78A4E] focus:outline-none"
                  >
                    <option value={1}>{t("settings.seedAuto")}</option>
                    <option value={2}>{t("settings.seedAlways")}</option>
                    <option value={3}>{t("settings.seedNever")}</option>
                  </select>
                </SettingRow>
              </section>

              {!isAndroid && (
                <section className="rounded-xl border border-[#D4BE98]/12 bg-[#222226] p-4 space-y-3">
                  <div className="flex flex-wrap items-center justify-between gap-2">
                    <div className="flex items-center gap-2 min-w-0">
                      <Puzzle className="h-4 w-4 text-[#E78A4E] shrink-0" />
                      <div className="min-w-0">
                        <div className="text-xs font-semibold text-[#EAE0CC]">
                          {t("settings.browserExtTitle")}
                        </div>
                        <div className="text-[11px] text-[#99896E] mt-0.5">
                          {t("settings.browserExtDesc")}
                        </div>
                      </div>
                    </div>
                    {bridgeStatus && (
                      <span
                        dir="ltr"
                        className={`inline-flex items-center gap-1.5 rounded-full border px-2.5 py-0.5 text-[10.5px] font-semibold shrink-0 ${
                          bridgeStatus.running && (draft.browser_integration_enabled ?? true)
                            ? "border-emerald-500/35 bg-emerald-500/10 text-emerald-300"
                            : "border-rose-500/35 bg-rose-500/10 text-rose-300"
                        }`}
                      >
                        <span
                          className={`h-1.5 w-1.5 rounded-full ${
                            bridgeStatus.running && (draft.browser_integration_enabled ?? true)
                              ? "bg-emerald-400"
                              : "bg-rose-400"
                          }`}
                        />
                        {bridgeStatus.running
                          ? t("settings.browserExtListening", {
                              port: String(bridgeStatus.port),
                            })
                          : t("settings.browserExtOffline")}
                      </span>
                    )}
                  </div>

                  <div className="rounded-lg border border-[#D4BE98]/10 bg-[#18181B]/70 px-3 divide-y divide-[#D4BE98]/10">
                    <ToggleRow
                      label={t("settings.browserExtEnabled")}
                      checked={draft.browser_integration_enabled ?? true}
                      onChange={async (v) => {
                        const next = { ...draft, browser_integration_enabled: v };
                        setDraft(next);
                        try {
                          const saved = await api.updateSettings(next);
                          onSettingsSaved(saved);
                          api.getBrowserBridgeStatus().then(setBridgeStatus).catch(() => {});
                        } catch (e) {
                          onNotify("error", t("toast.saveFailed"), String(e));
                        }
                      }}
                    />
                    <ToggleRow
                      label={t("settings.browserExtBringFront")}
                      checked={draft.browser_bring_to_front ?? false}
                      onChange={async (v) => {
                        const next = { ...draft, browser_bring_to_front: v };
                        setDraft(next);
                        try {
                          const saved = await api.updateSettings(next);
                          onSettingsSaved(saved);
                        } catch (e) {
                          onNotify("error", t("toast.saveFailed"), String(e));
                        }
                      }}
                    />
                  </div>

                  <div className="flex flex-wrap items-center gap-2">
                    <button
                      type="button"
                      onClick={async () => {
                        try {
                          const p = await api.openBrowserExtensionFolder(false);
                          api.getBrowserBridgeStatus().then(setBridgeStatus).catch(() => {});
                          onNotify("info", t("settings.browserExtOpenChromium"), p);
                        } catch (e) {
                          onNotify("error", t("toast.openFolderFailed"), String(e));
                        }
                      }}
                      className={btnPrimaryCls}
                    >
                      <FolderOpen className="h-3.5 w-3.5" />
                      <span>{t("settings.browserExtOpenChromium")}</span>
                    </button>
                    <button
                      type="button"
                      onClick={async () => {
                        try {
                          const p = await api.openBrowserExtensionFolder(true);
                          onNotify("info", t("settings.browserExtOpenFirefox"), p);
                        } catch (e) {
                          onNotify("error", t("toast.openFolderFailed"), String(e));
                        }
                      }}
                      className={btnGhostCls}
                    >
                      <FolderOpen className="h-3.5 w-3.5" />
                      <span>{t("settings.browserExtOpenFirefox")}</span>
                    </button>
                    {bridgeStatus?.extension_dir && (
                      <button
                        type="button"
                        onClick={async () => {
                          await api.copyText(bridgeStatus.extension_dir);
                          onNotify(
                            "success",
                            t("settings.browserExtPathCopied"),
                            bridgeStatus.extension_dir
                          );
                        }}
                        className={btnGhostCls}
                      >
                        <ClipboardCopy className="h-3.5 w-3.5" />
                        <span>{t("settings.browserExtCopyPath")}</span>
                      </button>
                    )}
                  </div>

                  <div className="rounded-lg border border-[#D4BE98]/10 bg-[#161619] px-3 py-2.5 space-y-1.5 text-[11px] text-[#B8A88C]">
                    <div>{t("settings.browserExtStepChromium")}</div>
                    <div>{t("settings.browserExtStepFirefox")}</div>
                  </div>

                  {bridgeStatus?.token && (
                    <div className="flex flex-wrap items-center justify-between gap-2 pt-0.5 text-[11px] text-[#99896E]">
                      <div className="flex items-center gap-1.5 min-w-0">
                        <KeyRound className="h-3 w-3 text-[#E78A4E] shrink-0" />
                        <span>{t("settings.browserExtTokenLabel")}:</span>
                        <code dir="ltr" className="font-mono text-[#D4BE98]">
                          {bridgeStatus.token.slice(0, 8)}••••••••
                        </code>
                      </div>
                      <div className="flex items-center gap-1.5">
                        <button
                          type="button"
                          onClick={async () => {
                            await api.copyText(bridgeStatus.token);
                            onNotify("success", t("settings.browserExtTokenCopied"));
                          }}
                          className="rounded-md border border-[#D4BE98]/14 bg-[#18181B] hover:bg-[#D4BE98]/[0.08] px-2 py-1 text-[10.5px] font-medium text-[#D4BE98] cursor-pointer"
                        >
                          {t("settings.browserExtCopyToken")}
                        </button>
                        <button
                          type="button"
                          disabled={regenTokenBusy}
                          onClick={async () => {
                            setRegenTokenBusy(true);
                            try {
                              const nextSt = await api.regenerateBrowserBridgeToken();
                              setBridgeStatus(nextSt);
                              onNotify("info", t("settings.browserExtTokenRegened"));
                            } catch (e) {
                              onNotify("error", t("toast.saveFailed"), String(e));
                            } finally {
                              setRegenTokenBusy(false);
                            }
                          }}
                          className="inline-flex items-center gap-1 rounded-md border border-[#D4BE98]/14 bg-[#18181B] hover:bg-[#D4BE98]/[0.08] px-2 py-1 text-[10.5px] font-medium text-[#99896E] hover:text-[#EAE0CC] disabled:opacity-50 cursor-pointer"
                        >
                          <RefreshCw className={`h-3 w-3 ${regenTokenBusy ? "animate-spin" : ""}`} />
                          <span>{t("settings.browserExtRegenToken")}</span>
                        </button>
                      </div>
                    </div>
                  )}
                </section>
              )}

              {!isAndroid && (
                <section className="rounded-xl border border-[#D4BE98]/12 bg-[#222226] p-4">
                  <label
                    htmlFor="media-player-input"
                    className="block text-[11px] font-medium text-[#D4BE98] mb-1.5"
                  >
                    {t("settings.mediaPlayer")}
                  </label>
                  <div className="flex gap-2">
                    <input
                      id="media-player-input"
                      type="text"
                      dir={draft.media_player_path ? "ltr" : undefined}
                      value={draft.media_player_path}
                      onChange={(e) =>
                        setDraft({ ...draft, media_player_path: e.target.value })
                      }
                      placeholder={t("settings.systemDefault")}
                      className={`${inputCls} font-mono`}
                    />
                    <button
                      type="button"
                      onClick={async () => {
                        const exe = await api.pickExecutable();
                        if (exe) setDraft({ ...draft, media_player_path: exe });
                      }}
                      className={`${btnGhostCls} shrink-0`}
                    >
                      {t("common.browse")}
                    </button>
                  </div>
                </section>
              )}

              {(draft.recent_download_dirs ?? []).length > 0 && (
                <DropdownCard
                  title={t("settings.recentFolders")}
                  badge={String(draft.recent_download_dirs.length)}
                >
                  <div className="flex flex-wrap gap-1.5">
                    {draft.recent_download_dirs.map((dir) => (
                      <span
                        key={dir}
                        className="inline-flex items-center gap-1.5 rounded-lg border border-[#D4BE98]/14 bg-[#161619] px-2.5 py-1 text-[11px] font-mono text-[#D4BE98] max-w-full"
                      >
                        <span dir="ltr" className="truncate max-w-[260px]" title={dir}>
                          {dir}
                        </span>
                        <button
                          type="button"
                          onClick={() =>
                            setDraft({
                              ...draft,
                              recent_download_dirs: draft.recent_download_dirs.filter(
                                (p) => p !== dir
                              ),
                            })
                          }
                          className="text-[#99896E] hover:text-[#D86F5B] cursor-pointer"
                        >
                          <X className="h-3 w-3" />
                        </button>
                      </span>
                    ))}
                  </div>
                  <button
                    type="button"
                    onClick={() => setDraft({ ...draft, recent_download_dirs: [] })}
                    className="text-[11px] text-[#99896E] hover:text-[#D86F5B] cursor-pointer"
                  >
                    {t("common.clearAll")}
                  </button>
                </DropdownCard>
              )}

              <DropdownCard
                title={t("settings.archiveExtraction")}
                icon={<FileArchive className="h-3.5 w-3.5 text-[#D4BE98]" />}
                badge={draft.auto_extract_archives ? t("common.on") : t("common.off")}
              >
                <div className="divide-y divide-[#D4BE98]/10 -my-1">
                  <ToggleRow
                    label={isAndroid ? t("settings.autoExtractZip") : t("settings.autoExtract")}
                    checked={draft.auto_extract_archives ?? false}
                    onChange={(v) => setDraft({ ...draft, auto_extract_archives: v })}
                  />
                  {!isAndroid && (
                    <ToggleRow
                      label={t("settings.useHatchZip")}
                      hint={t("settings.lowDiskSpace")}
                      checked={draft.extract_use_hatchzip ?? true}
                      onChange={(v) => setDraft({ ...draft, extract_use_hatchzip: v })}
                    />
                  )}
                </div>
                {!isAndroid && (
                  <div className="space-y-1.5 pt-1">
                    <div className="flex items-center justify-between text-[11px]">
                      <label htmlFor="hatchzip-path-input" className="text-[#D4BE98]">
                        {t("settings.hatchZipPath")}
                      </label>
                      <a
                        href="https://hatchzip.dev"
                        target="_blank"
                        rel="noreferrer"
                        className="inline-flex items-center gap-0.5 text-[#99896E] hover:text-[#E78A4E]"
                      >
                        {hatchStatus?.available ? t("settings.installed") : "hatchzip.dev"}
                        <ExternalLink className="h-2.5 w-2.5" />
                      </a>
                    </div>
                    <div className="flex gap-2">
                      <input
                        id="hatchzip-path-input"
                        type="text"
                        dir={draft.hatchzip_path ? "ltr" : undefined}
                        value={draft.hatchzip_path ?? ""}
                        onChange={(e) => setDraft({ ...draft, hatchzip_path: e.target.value })}
                        placeholder={t("settings.autoDetect")}
                        className={`${inputCls} font-mono`}
                      />
                      <button
                        type="button"
                        onClick={async () => {
                          const exe = await api.pickExecutable();
                          if (exe) setDraft({ ...draft, hatchzip_path: exe });
                        }}
                        className={`${btnGhostCls} shrink-0`}
                      >
                        {t("common.browse")}
                      </button>
                    </div>
                  </div>
                )}
              </DropdownCard>
            </>
          )}

          {/* SUBTITLES */}
          {tab === "subtitles" && (
            <>
              <section className="rounded-xl border border-[#D4BE98]/12 bg-[#222226] px-4 py-1 divide-y divide-[#D4BE98]/10">
                <ToggleRow
                  label={t("settings.autoDownloadSubs")}
                  checked={draft.auto_fetch_subtitles}
                  onChange={(v) => setDraft({ ...draft, auto_fetch_subtitles: v })}
                />
                <ToggleRow
                  label={t("settings.autoSyncTiming")}
                  checked={draft.auto_sync_subtitles}
                  onChange={(v) => setDraft({ ...draft, auto_sync_subtitles: v })}
                />
                <ToggleRow
                  label={t("settings.askOnVideo")}
                  checked={draft.ask_subtitles_on_video ?? false}
                  onChange={(v) => setDraft({ ...draft, ask_subtitles_on_video: v })}
                />
                <SettingRow label={t("settings.filesPerLang")}>
                  <div className="flex items-center gap-3 w-40">
                    <input
                      type="range"
                      min={1}
                      max={5}
                      value={draft.subtitles_per_language}
                      onChange={(e) =>
                        setDraft({
                          ...draft,
                          subtitles_per_language: Number(e.target.value),
                        })
                      }
                      className="flex-1 accent-[#E78A4E]"
                    />
                    <span className="text-xs font-mono font-semibold text-[#E78A4E] w-4 text-end">
                      {draft.subtitles_per_language}
                    </span>
                  </div>
                </SettingRow>
              </section>

              <section className="rounded-xl border border-[#D4BE98]/12 bg-[#222226] p-4 space-y-2.5">
                <div className="text-[11px] font-semibold uppercase tracking-wider text-[#99896E]">
                  {t("settings.languages")}
                </div>
                <div className="flex flex-wrap gap-1.5">
                  {SUBTITLE_LANGS.map((sl) => {
                    const active = (draft.subtitle_languages ?? []).includes(sl.code);
                    return (
                      <button
                        key={sl.code}
                        type="button"
                        onClick={() => toggleSubtitleLanguage(sl.code)}
                        className={`rounded-lg border px-2.5 py-1 text-xs font-medium transition-colors cursor-pointer ${
                          active
                            ? "border-[#E78A4E]/55 bg-[#E78A4E]/15 text-[#E78A4E]"
                            : "border-[#D4BE98]/12 bg-[#161619] text-[#99896E] hover:text-[#EAE0CC]"
                        }`}
                      >
                        {translateSubLang(lang, sl.code, sl.label)}
                      </button>
                    );
                  })}
                </div>
              </section>

              <DropdownCard
                title={t("settings.apiKeys")}
                badge={hasSubKeys ? t("settings.set") : t("common.optional")}
              >
                <div className="grid grid-cols-1 sm:grid-cols-2 gap-3">
                  <div>
                    <div className="flex items-center justify-between gap-2 mb-1">
                      <label
                        htmlFor="subdl-key"
                        className="block text-[11px] font-medium text-[#D4BE98]"
                      >
                        SubDL
                      </label>
                      <button
                        type="button"
                        onClick={() => api.openExternalUrl("https://subdl.com/panel/api")}
                        className="inline-flex items-center gap-1 text-[11px] font-medium text-[#E78A4E] hover:underline cursor-pointer"
                      >
                        <span>{t("settings.getApiKey", { provider: "SubDL" })}</span>
                        <ExternalLink className="h-3 w-3 shrink-0" />
                      </button>
                    </div>
                    <input
                      id="subdl-key"
                      type="password"
                      dir="ltr"
                      value={draft.subdl_api_key}
                      onChange={(e) => setDraft({ ...draft, subdl_api_key: e.target.value })}
                      placeholder={t("common.optional")}
                      className={`${inputCls} font-mono`}
                    />
                  </div>
                  <div>
                    <label
                      htmlFor="wyzie-key"
                      className="block text-[11px] font-medium text-[#D4BE98] mb-1"
                    >
                      Wyzie
                    </label>
                    <input
                      id="wyzie-key"
                      type="password"
                      dir="ltr"
                      value={draft.wyzie_api_key}
                      onChange={(e) => setDraft({ ...draft, wyzie_api_key: e.target.value })}
                      placeholder={t("common.optional")}
                      className={`${inputCls} font-mono`}
                    />
                  </div>
                </div>
              </DropdownCard>
            </>
          )}

          {/* SEARCH & LIBRARY */}
          {tab === "search" && (
            <>
              <section className="rounded-xl border border-[#D4BE98]/12 bg-[#222226] px-4 py-1 divide-y divide-[#D4BE98]/10">
                <ToggleRow
                  label={t("settings.autoCheckCache")}
                  checked={draft.auto_check_cache}
                  onChange={(v) => setDraft({ ...draft, auto_check_cache: v })}
                />
                <ToggleRow
                  label={t("settings.autoDownloadCached")}
                  checked={draft.auto_download_cached}
                  onChange={(v) => setDraft({ ...draft, auto_download_cached: v })}
                />
              </section>

              <section className="rounded-xl border border-[#D4BE98]/12 bg-[#222226] p-4 space-y-3">
                <div className="flex flex-wrap items-center justify-between gap-2">
                  <span className="text-[11px] font-semibold uppercase tracking-wider text-[#99896E]">
                    {t("settings.engines", {
                      enabled: enabledDisplayedCount,
                      total: displayedEngines.length,
                    })}
                  </span>
                  <div className="flex items-center gap-2">
                    {onOpenSearchPlugins && (
                      <button
                        type="button"
                        onClick={() => onOpenSearchPlugins(false)}
                        className={btnPrimaryCls}
                      >
                        <Puzzle className="h-3.5 w-3.5" />
                        <span>{t("plugins.button")}</span>
                      </button>
                    )}
                    <button
                      type="button"
                      onClick={handleCheckIndexerHealth}
                      disabled={checkingHealth}
                      className={btnGhostCls}
                    >
                      {checkingHealth ? (
                        <Loader2 className="h-3.5 w-3.5 animate-spin" />
                      ) : (
                        <Activity className="h-3.5 w-3.5" />
                      )}
                      <span>{t("settings.checkHealth")}</span>
                    </button>
                  </div>
                </div>

                <div className="grid grid-cols-2 sm:grid-cols-3 gap-2">
                  {displayedEngines.map((eng) => {
                    const isPlugin = !eng.built_in && eng.id.startsWith("plugin:");
                    const pluginId = isPlugin ? eng.id.slice("plugin:".length) : "";
                    const checked = isPlugin
                      ? eng.enabled
                      : draft.enabled_search_engines.includes(eng.id);
                    const health = healthMap[eng.id];
                    const busy = isPlugin && togglingPluginId === pluginId;
                    return (
                      <label
                        key={eng.id}
                        title={eng.description}
                        className={`flex items-center gap-2 rounded-lg border px-2.5 py-2 cursor-pointer transition-colors ${
                          checked
                            ? "border-[#E78A4E]/40 bg-[#E78A4E]/10 text-[#EAE0CC]"
                            : "border-[#D4BE98]/10 bg-[#161619] text-[#99896E]"
                        } ${busy ? "opacity-60 pointer-events-none" : ""}`}
                      >
                        <input
                          type="checkbox"
                          checked={checked}
                          disabled={busy}
                          onChange={() =>
                            isPlugin
                              ? togglePluginEngine(pluginId, !checked)
                              : toggleDefaultEngine(eng.id)
                          }
                          className="accent-[#E78A4E] shrink-0"
                        />
                        <span className="text-xs font-medium truncate flex-1">{eng.name}</span>
                        {isPlugin && !health && (
                          <span className="rounded bg-[#D4BE98]/10 px-1 py-0.5 text-[9px] font-mono text-[#99896E] shrink-0">
                            .py
                          </span>
                        )}
                        {health && (
                          <span
                            title={health.error ?? `${health.result_count} results`}
                            className={`text-[10px] font-mono shrink-0 ${
                              health.online ? "text-[#E78A4E]" : "text-[#D86F5B]"
                            }`}
                          >
                            {health.online ? `${health.latency_ms}ms` : "off"}
                          </span>
                        )}
                      </label>
                    );
                  })}
                </div>
              </section>

              <DropdownCard
                title={t("settings.customIndexers")}
                badge={indexers.length > 0 ? String(indexers.length) : undefined}
              >
                {indexers.length > 0 && (
                  <div className="space-y-1.5">
                    {indexers.map((idx) => (
                      <div
                        key={idx.id}
                        className="flex items-center justify-between gap-2 rounded-lg border border-[#D4BE98]/10 bg-[#161619] px-3 py-1.5 text-xs"
                      >
                        <span className="font-medium text-[#EAE0CC] shrink-0">{idx.name}</span>
                        <span dir="ltr" className="text-[#99896E] font-mono truncate flex-1 text-start">
                          {idx.url}
                        </span>
                        <button
                          type="button"
                          onClick={() => handleDeleteIndexer(idx.id)}
                          className="p-1 text-[#99896E] hover:text-[#D86F5B] cursor-pointer"
                        >
                          <Trash2 className="h-3.5 w-3.5" />
                        </button>
                      </div>
                    ))}
                  </div>
                )}

                <form onSubmit={handleAddIndexer} className="grid grid-cols-1 sm:grid-cols-12 gap-2">
                  <input
                    type="text"
                    value={idxName}
                    onChange={(e) => setIdxName(e.target.value)}
                    placeholder={t("settings.name")}
                    className={`sm:col-span-3 ${inputCls}`}
                  />
                  <input
                    type="text"
                    dir="ltr"
                    value={idxUrl}
                    onChange={(e) => setIdxUrl(e.target.value)}
                    placeholder={t("settings.torznabUrl")}
                    className={`sm:col-span-5 ${inputCls} font-mono`}
                  />
                  <input
                    type="password"
                    dir="ltr"
                    value={idxKey}
                    onChange={(e) => setIdxKey(e.target.value)}
                    placeholder={t("settings.apiKey")}
                    className={`sm:col-span-2 ${inputCls} font-mono`}
                  />
                  <button type="submit" className={`sm:col-span-2 ${btnPrimaryCls}`}>
                    <Plus className="h-3.5 w-3.5" />
                    <span>{t("common.add")}</span>
                  </button>
                </form>

                <button
                  type="button"
                  onClick={() => {
                    setIdxName("Jackett");
                    setIdxUrl("http://127.0.0.1:9117/api/v2.0/indexers/all/results/torznab/api");
                  }}
                  className="text-[11px] text-[#99896E] hover:text-[#E78A4E] cursor-pointer"
                >
                  {t("settings.fillJackett")}
                </button>
              </DropdownCard>

              <DropdownCard
                title={t("settings.libraryWatchList")}
                icon={<Server className="h-3.5 w-3.5 text-[#D4BE98]" />}
                badge={mediaServerBadge}
              >
                <div className="divide-y divide-[#D4BE98]/10 -my-1">
                  <ToggleRow
                    label={t("settings.autoSortMedia")}
                    checked={draft.organize_media_folders ?? false}
                    onChange={(v) => setDraft({ ...draft, organize_media_folders: v })}
                  />
                  <SettingRow label={t("settings.mediaServerRescan")}>
                    <select
                      value={draft.media_server_kind ?? ""}
                      onChange={(e) =>
                        setDraft({ ...draft, media_server_kind: e.target.value })
                      }
                      className="rounded-lg border border-[#D4BE98]/15 bg-[#161619] px-2.5 py-1.5 text-xs text-[#EAE0CC] focus:border-[#E78A4E] focus:outline-none"
                    >
                      <option value="">{t("common.off")}</option>
                      <option value="plex">Plex</option>
                      <option value="jellyfin">Jellyfin</option>
                      <option value="emby">Emby</option>
                    </select>
                  </SettingRow>
                </div>

                {draft.media_server_kind && (
                  <div className="grid grid-cols-1 sm:grid-cols-12 gap-2 pt-1">
                    <input
                      type="url"
                      dir="ltr"
                      value={draft.media_server_url ?? ""}
                      onChange={(e) => setDraft({ ...draft, media_server_url: e.target.value })}
                      placeholder={
                        draft.media_server_kind === "plex"
                          ? "http://127.0.0.1:32400"
                          : "http://127.0.0.1:8096"
                      }
                      className={`sm:col-span-6 ${inputCls} font-mono`}
                    />
                    <input
                      type="password"
                      dir="ltr"
                      value={draft.media_server_token ?? ""}
                      onChange={(e) =>
                        setDraft({ ...draft, media_server_token: e.target.value })
                      }
                      placeholder={
                        draft.media_server_kind === "plex" ? "X-Plex-Token" : t("settings.apiToken")
                      }
                      className={`sm:col-span-4 ${inputCls} font-mono`}
                    />
                    <button
                      type="button"
                      disabled={testingMediaServer || !(draft.media_server_url ?? "").trim()}
                      onClick={async () => {
                        setTestingMediaServer(true);
                        try {
                          const msg = await api.testMediaServerRescan(
                            draft.media_server_kind ?? "",
                            draft.media_server_url ?? "",
                            draft.media_server_token ?? ""
                          );
                          onNotify("success", msg);
                        } catch (err) {
                          onNotify("error", t("toast.testFailed"), String(err));
                        } finally {
                          setTestingMediaServer(false);
                        }
                      }}
                      className={`sm:col-span-2 ${btnGhostCls}`}
                    >
                      {testingMediaServer ? (
                        <Loader2 className="h-3.5 w-3.5 animate-spin" />
                      ) : (
                        t("common.test")
                      )}
                    </button>
                  </div>
                )}

                <div className="border-t border-[#D4BE98]/10 pt-2 flex flex-wrap items-center justify-between gap-3">
                  <label className="flex items-center gap-2 text-xs text-[#EAE0CC] cursor-pointer">
                    <Switch
                      checked={draft.watch_list_enabled ?? true}
                      onChange={(v) => setDraft({ ...draft, watch_list_enabled: v })}
                      label={t("settings.autoCheckWatch")}
                    />
                    <span>{t("settings.autoCheckWatch")}</span>
                  </label>
                  <div className="flex items-center gap-1.5 text-xs text-[#99896E]">
                    <span>{t("settings.every")}</span>
                    <input
                      type="number"
                      min={10}
                      max={720}
                      value={draft.watch_list_interval_mins ?? 30}
                      disabled={!(draft.watch_list_enabled ?? true)}
                      onChange={(e) =>
                        setDraft({
                          ...draft,
                          watch_list_interval_mins: Math.max(
                            10,
                            Math.min(720, Number(e.target.value) || 30)
                          ),
                        })
                      }
                      className="w-16 rounded-lg border border-[#D4BE98]/15 bg-[#161619] px-2 py-1 text-xs text-[#EAE0CC] tabular-nums focus:border-[#E78A4E] focus:outline-none disabled:opacity-45"
                    />
                    <span>{t("settings.minShort")}</span>
                  </div>
                </div>
              </DropdownCard>
            </>
          )}

          {/* SYSTEM */}
          {tab === "system" && (
            <>
              <section className="rounded-xl border border-[#D4BE98]/12 bg-[#222226] p-4 space-y-3">
                <div className="flex items-center justify-between gap-2">
                  <span className="text-[11px] font-semibold uppercase tracking-wider text-[#99896E]">
                    {t("settings.updates")}
                  </span>
                  {!isAndroid && ffmpegReady !== null && (
                    <span
                      className={`rounded border px-2 py-0.5 text-[10px] font-medium ${
                        ffmpegReady
                          ? "border-[#E78A4E]/30 bg-[#E78A4E]/10 text-[#E78A4E]"
                          : "border-[#D86F5B]/35 bg-[#D86F5B]/10 text-[#EBB8AD]"
                      }`}
                    >
                      {ffmpegReady ? t("settings.ffmpegReady") : t("settings.ffmpegMissing")}
                    </span>
                  )}
                </div>

                <div className="flex flex-wrap items-center gap-2">
                  <input
                    type="text"
                    dir="ltr"
                    value={draft.update_feed_url}
                    onChange={(e) => setDraft({ ...draft, update_feed_url: e.target.value })}
                    placeholder={t("settings.releaseFeedUrl")}
                    className={`flex-1 min-w-[200px] ${inputCls} font-mono`}
                  />
                  <button
                    type="button"
                    onClick={handleCheckUpdates}
                    disabled={checkingUpdate || installingUpdate}
                    className={btnGhostCls}
                  >
                    {checkingUpdate ? (
                      <Loader2 className="h-3.5 w-3.5 animate-spin" />
                    ) : (
                      <RefreshCw className="h-3.5 w-3.5" />
                    )}
                    <span>{t("common.check")}</span>
                  </button>
                </div>

                {updateResult && (
                  <div className="rounded-lg border border-[#D4BE98]/14 bg-[#161619] px-3 py-2.5 text-xs space-y-2">
                    <div className="flex flex-wrap items-center justify-between gap-2">
                      <span dir="auto" className="text-[#EAE0CC]">{updateResult.status_message}</span>
                      {updateResult.update_available && updateResult.download_url && (
                        <button
                          type="button"
                          disabled={installingUpdate}
                          onClick={handleInstallUpdate}
                          className={btnPrimaryCls}
                        >
                          {installingUpdate ? (
                            <Loader2 className="h-3.5 w-3.5 animate-spin" />
                          ) : (
                            <Download className="h-3.5 w-3.5" />
                          )}
                          <span>
                            {installingUpdate
                              ? updateProgress?.stage === "installing"
                                ? t("settings.installing")
                                : t("settings.downloading")
                              : t("common.install")}
                          </span>
                        </button>
                      )}
                    </div>
                    {installingUpdate && updateProgress && (
                      <div className="space-y-1">
                        <div className="h-1.5 w-full rounded-full bg-[#D4BE98]/15 overflow-hidden">
                          <div
                            className="h-full rounded-full bg-[#E78A4E] transition-all duration-150"
                            style={{
                              width:
                                updateProgress.total > 0
                                  ? `${Math.min(
                                      100,
                                      (updateProgress.downloaded / updateProgress.total) * 100
                                    )}%`
                                  : "35%",
                            }}
                          />
                        </div>
                        <div dir="ltr" className="text-[10px] text-[#99896E] tabular-nums text-start">
                          {formatBytes(updateProgress.downloaded)}
                          {updateProgress.total > 0
                            ? ` / ${formatBytes(updateProgress.total)}`
                            : ""}
                        </div>
                      </div>
                    )}
                  </div>
                )}
              </section>

              <DropdownCard title={t("settings.backupRestore")}>
                <ToggleRow
                  label={t("settings.includeApiKeys")}
                  checked={includeBackupKeys}
                  onChange={setIncludeBackupKeys}
                />
                <div className="flex flex-wrap gap-2">
                  {!isAndroid && (
                    <button
                      type="button"
                      onClick={() => handleExportBackup("file")}
                      className={btnPrimaryCls}
                    >
                      <FileDown className="h-3.5 w-3.5" />
                      <span>{t("common.export")}</span>
                    </button>
                  )}
                  <button
                    type="button"
                    onClick={() => handleExportBackup("copy")}
                    className={btnGhostCls}
                  >
                    <ClipboardCopy className="h-3.5 w-3.5" />
                    <span>{t("settings.copyJson")}</span>
                  </button>
                  {isAndroid && (
                    <button
                      type="button"
                      onClick={() => handleExportBackup("share")}
                      className={btnPrimaryCls}
                    >
                      <Share2 className="h-3.5 w-3.5" />
                      <span>{t("common.share")}</span>
                    </button>
                  )}
                  {!isAndroid && (
                    <button
                      type="button"
                      onClick={handleImportFromFile}
                      disabled={importingBackup}
                      className={btnGhostCls}
                    >
                      <FileUp className="h-3.5 w-3.5" />
                      <span>{t("common.import")}</span>
                    </button>
                  )}
                  <button
                    type="button"
                    onClick={() => setShowImportBox((v) => !v)}
                    className={btnGhostCls}
                  >
                    <ClipboardPaste className="h-3.5 w-3.5" />
                    <span>{t("settings.pasteJson")}</span>
                  </button>
                </div>

                {showImportBox && (
                  <div className="space-y-2 pt-1">
                    <textarea
                      rows={4}
                      dir="ltr"
                      value={importJsonText}
                      onChange={(e) => setImportJsonText(e.target.value)}
                      placeholder='{"format_version": 1, ...}'
                      className={`${inputCls} font-mono`}
                    />
                    <div className="flex justify-end gap-2">
                      {isAndroid && (
                        <button
                          type="button"
                          onClick={async () => {
                            try {
                              const txt = await api.readClipboardText(true);
                              if (txt?.trim()) setImportJsonText(txt.trim());
                            } catch {
                              // ignore
                            }
                          }}
                          className={btnGhostCls}
                        >
                          {t("common.paste")}
                        </button>
                      )}
                      <button
                        type="button"
                        onClick={() => {
                          setShowImportBox(false);
                          setImportJsonText("");
                        }}
                        className={btnGhostCls}
                      >
                        {t("common.cancel")}
                      </button>
                      <button
                        type="button"
                        disabled={!importJsonText.trim() || importingBackup}
                        onClick={() => applyImportJson(importJsonText)}
                        className={btnPrimaryCls}
                      >
                        {t("common.restore")}
                      </button>
                    </div>
                  </div>
                )}
              </DropdownCard>

              <DropdownCard title={t("settings.diagnostics")} badge={t("settings.localOnly")}>
                <div className="divide-y divide-[#D4BE98]/10 -my-1">
                  <ToggleRow
                    label={t("settings.keepLocalLogs")}
                    checked={draft.diagnostics_enabled ?? true}
                    onChange={(v) => setDraft({ ...draft, diagnostics_enabled: v })}
                  />
                  <ToggleRow
                    label={t("settings.includeFilenames")}
                    checked={includeDebugFilenames}
                    onChange={setIncludeDebugFilenames}
                  />
                </div>
                <div className="flex flex-wrap gap-2 pt-1">
                  <button
                    type="button"
                    disabled={loadingDebug}
                    onClick={() => handleDebugAction("copy")}
                    className={btnPrimaryCls}
                  >
                    <ClipboardCopy className="h-3.5 w-3.5" />
                    <span>{t("settings.copyReport")}</span>
                  </button>
                  {isAndroid ? (
                    <button
                      type="button"
                      disabled={loadingDebug}
                      onClick={() => handleDebugAction("share")}
                      className={btnGhostCls}
                    >
                      <Share2 className="h-3.5 w-3.5" />
                      <span>{t("common.share")}</span>
                    </button>
                  ) : (
                    <button
                      type="button"
                      disabled={loadingDebug}
                      onClick={() => handleDebugAction("export")}
                      className={btnGhostCls}
                    >
                      <FileDown className="h-3.5 w-3.5" />
                      <span>{t("common.export")}</span>
                    </button>
                  )}
                  <button
                    type="button"
                    disabled={loadingDebug}
                    onClick={() => handleDebugAction("preview")}
                    className={btnGhostCls}
                  >
                    {debugPreview ? t("common.hide") : t("common.preview")}
                  </button>
                  <button
                    type="button"
                    onClick={async () => {
                      await api.clearDiagnosticLogs().catch(() => {});
                      setDebugPreview(null);
                      onNotify("info", t("toast.logsCleared"));
                    }}
                    className="inline-flex items-center gap-1.5 rounded-lg border border-[#D86F5B]/30 bg-[#D86F5B]/10 hover:bg-[#D86F5B]/20 px-3 py-1.5 text-xs font-medium text-[#EBB8AD] cursor-pointer"
                  >
                    <Trash2 className="h-3.5 w-3.5" />
                    <span>{t("common.clear")}</span>
                  </button>
                </div>
                {debugPreview !== null && (
                  <pre
                    dir="ltr"
                    className="max-h-56 overflow-auto rounded-lg border border-[#D4BE98]/12 bg-[#161619] p-3 text-[11px] font-mono text-[#D4BE98] whitespace-pre-wrap break-words select-all text-left"
                  >
                    {debugPreview}
                  </pre>
                )}
              </DropdownCard>

              <section className="rounded-xl border border-[#D4BE98]/12 bg-[#222226] p-4 space-y-3.5">
                <div className="text-[11px] font-semibold uppercase tracking-wider text-[#99896E]">
                  {t("settings.aboutSupport")}
                </div>

                <div className="flex items-center gap-3 min-w-0">
                  <div className="flex h-10 w-10 shrink-0 items-center justify-center rounded-xl border border-[#D4BE98]/12 bg-[#161619]">
                    <BrandMark size={26} />
                  </div>
                  <div className="min-w-0 space-y-0.5">
                    <div className="flex flex-wrap items-center gap-2">
                      <span className="text-sm font-semibold text-[#EAE0CC] tracking-tight">
                        DebridRelay
                      </span>
                      {appVersion && (
                        <span
                          dir="ltr"
                          className="rounded border border-[#D4BE98]/14 bg-[#161619] px-1.5 py-0.5 text-[10px] font-mono text-[#99896E]"
                        >
                          v{appVersion}
                        </span>
                      )}
                    </div>
                    <p className="text-xs text-[#99896E]">
                      {t("settings.aboutTagline")}
                    </p>
                  </div>
                </div>

                <div className="flex flex-wrap items-center gap-2 pt-0.5">
                  <button
                    type="button"
                    onClick={() => api.openExternalUrl("https://ko-fi.com/debridrelay")}
                    className="db-press inline-flex items-center justify-center gap-1.5 rounded-lg border border-[#E78A4E]/40 bg-[#E78A4E]/15 hover:bg-[#E78A4E]/25 px-3 py-1.5 text-xs font-semibold text-[#E78A4E] transition-colors cursor-pointer"
                  >
                    <Coffee className="h-3.5 w-3.5 shrink-0" />
                    <span>{t("settings.supportKofi")}</span>
                    <ExternalLink className="h-3 w-3 opacity-70 shrink-0" />
                  </button>
                  <button
                    type="button"
                    onClick={() =>
                      api.openExternalUrl("https://github.com/sponsors/AbdullahAlsubhi")
                    }
                    className={btnGhostCls}
                  >
                    <Heart className="h-3.5 w-3.5 text-[#E78A4E] shrink-0" />
                    <span>{t("settings.githubSponsors")}</span>
                  </button>
                  <button
                    type="button"
                    onClick={() =>
                      api.openExternalUrl("https://github.com/AbdullahAlsubhi/DebridRelay")
                    }
                    className={btnGhostCls}
                  >
                    <Github className="h-3.5 w-3.5 text-[#D4BE98] shrink-0" />
                    <span>{t("settings.github")}</span>
                  </button>
                  <button
                    type="button"
                    onClick={() => api.openExternalUrl("https://x.com/DebridRelay")}
                    className={btnGhostCls}
                  >
                    <svg
                      viewBox="0 0 24 24"
                      aria-hidden="true"
                      className="h-3.5 w-3.5 fill-current text-[#D4BE98] shrink-0"
                    >
                      <path d="M18.244 2.25h3.308l-7.227 8.26 8.502 11.24H16.17l-5.214-6.817L4.99 21.75H1.68l7.73-8.835L1.254 2.25H8.08l4.713 6.231zm-1.161 17.52h1.833L7.084 4.126H5.117z" />
                    </svg>
                    <span dir="ltr">{t("settings.xAccount")}</span>
                  </button>
                  <button
                    type="button"
                    onClick={() =>
                      api.openExternalUrl("https://github.com/AbdullahAlsubhi/DebridRelay/issues")
                    }
                    className={btnGhostCls}
                  >
                    <Bug className="h-3.5 w-3.5 text-[#99896E] shrink-0" />
                    <span>{t("settings.reportIssue")}</span>
                  </button>
                </div>
              </section>
            </>
          )}
        </div>
      </div>

      {/* Compact Centered Floating Save Pill */}
      {hasUnsavedChanges && (
        <div className="pointer-events-none absolute bottom-3 md:bottom-4 inset-x-0 z-30 flex justify-center px-3">
          <div className="db-toast-enter pointer-events-auto inline-flex items-center gap-2 rounded-full border border-[#E78A4E]/45 bg-[#151518] ps-3.5 pe-1.5 py-1.5 shadow-xl shadow-black/60">
            <span className="h-2 w-2 rounded-full bg-[#E78A4E] shrink-0" />
            <span className="text-xs font-medium text-[#EAE0CC] pe-1">
              {t("settings.unsaved")}
            </span>
            <button
              type="button"
              onClick={() => setDraft(settings)}
              disabled={savingSettings}
              title={t("settings.discardTitle")}
              className="inline-flex items-center gap-1 rounded-full px-2.5 py-1 text-xs font-medium text-[#99896E] hover:text-[#EAE0CC] hover:bg-[#D4BE98]/10 disabled:opacity-45 cursor-pointer"
            >
              <RotateCcw className="h-3 w-3" />
              <span>{t("common.discard")}</span>
            </button>
            <button
              type="button"
              onClick={handleSaveSettings}
              disabled={savingSettings}
              className="db-press inline-flex items-center gap-1.5 rounded-full bg-[#E78A4E] hover:bg-[#F09B63] px-3.5 py-1 text-xs font-semibold text-[#1B1B1E] disabled:opacity-45 cursor-pointer"
            >
              {savingSettings ? (
                <Loader2 className="h-3 w-3 animate-spin" />
              ) : (
                <Save className="h-3 w-3" />
              )}
              <span>{t("common.save")}</span>
            </button>
          </div>
        </div>
      )}
    </div>
  );
});
