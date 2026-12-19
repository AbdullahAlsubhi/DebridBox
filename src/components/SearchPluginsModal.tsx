import { useCallback, useEffect, useState } from "react";
import {
  AlertTriangle,
  CheckCircle2,
  Download,
  ExternalLink,
  FolderOpen,
  Globe,
  Loader2,
  Plus,
  Puzzle,
  RefreshCw,
  Server,
  Trash2,
  X,
} from "lucide-react";
import type {
  AppSettings,
  CustomIndexer,
  LocalTorznabCandidate,
  PluginUpdateReport,
  PythonRuntimeStatus,
  QbitImportCandidate,
  SearchEngineDescriptor,
  SearchPluginInfo,
} from "../types";
import { api } from "../lib/api";
import { useI18n } from "../lib/i18n";

interface SearchPluginsModalProps {
  open: boolean;
  isAndroid?: boolean;
  settings: AppSettings | null;
  engines: SearchEngineDescriptor[];
  onClose: () => void;
  onSettingsChange?: (next: AppSettings) => void;
  onEnginesChanged: () => void;
  onNotify: (type: "success" | "error" | "info", title: string, detail?: string) => void;
  initialCheckUpdates?: boolean;
}

type InstallTab = "url" | "qbit" | "torznab";

export function SearchPluginsModal({
  open,
  isAndroid = false,
  settings,
  engines,
  onClose,
  onSettingsChange,
  onEnginesChanged,
  onNotify,
  initialCheckUpdates = false,
}: SearchPluginsModalProps) {
  const { t } = useI18n();
  const [pythonStatus, setPythonStatus] = useState<PythonRuntimeStatus | null>(null);
  const [plugins, setPlugins] = useState<SearchPluginInfo[]>([]);
  const [customIndexers, setCustomIndexers] = useState<CustomIndexer[]>([]);
  const [qbitCandidates, setQbitCandidates] = useState<QbitImportCandidate[]>([]);
  const [localTorznab, setLocalTorznab] = useState<LocalTorznabCandidate[]>([]);
  const [loading, setLoading] = useState(false);

  const [showInstall, setShowInstall] = useState(false);
  const [installTab, setInstallTab] = useState<InstallTab>(isAndroid ? "torznab" : "url");
  const [urlInput, setUrlInput] = useState("");
  const [installingUrl, setInstallingUrl] = useState(false);
  const [importingQbit, setImportingQbit] = useState(false);
  const [checkingUpdates, setCheckingUpdates] = useState(false);
  const [updateReport, setUpdateReport] = useState<PluginUpdateReport | null>(null);
  const [busyId, setBusyId] = useState<string | null>(null);

  // Torznab form state
  const [tzName, setTzName] = useState("");
  const [tzUrl, setTzUrl] = useState("");
  const [tzKey, setTzKey] = useState("");
  const [savingTz, setSavingTz] = useState(false);

  const builtInEngines = engines.filter((e) => e.built_in);

  const loadAll = useCallback(async () => {
    setLoading(true);
    try {
      const [py, list, indexers] = await Promise.all([
        api.getPythonRuntimeStatus().catch(() => null),
        api.listSearchPlugins().catch(() => [] as SearchPluginInfo[]),
        api.listCustomIndexers().catch(() => [] as CustomIndexer[]),
      ]);
      setPythonStatus(py);
      setPlugins(list);
      setCustomIndexers(indexers);

      if (!isAndroid) {
        api
          .scanQbittorrentPlugins()
          .then((found) => setQbitCandidates(found))
          .catch(() => setQbitCandidates([]));
      }
      api
        .detectLocalTorznabServers()
        .then((servers) => setLocalTorznab(servers))
        .catch(() => setLocalTorznab([]));
    } finally {
      setLoading(false);
    }
  }, [isAndroid]);

  useEffect(() => {
    if (!open) return;
    setUpdateReport(null);
    setInstallTab(isAndroid ? "torznab" : "url");
    loadAll();
  }, [open, isAndroid, loadAll]);

  // Auto-open the install panel on fresh clean installs (only 1 built-in engine and 0 plugins/indexers)
  useEffect(() => {
    if (!open || loading) return;
    if (builtInEngines.length <= 1 && plugins.length === 0 && customIndexers.length === 0) {
      setShowInstall(true);
    }
  }, [open, loading, builtInEngines.length, plugins.length, customIndexers.length]);

  useEffect(() => {
    if (!open) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") onClose();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [open, onClose]);

  const handleCheckUpdates = useCallback(async () => {
    if (checkingUpdates) return;
    setCheckingUpdates(true);
    setUpdateReport(null);
    try {
      const rep = await api.checkSearchPluginUpdates();
      setUpdateReport(rep);
      await loadAll();
      onEnginesChanged();
      onNotify(
        rep.errors.length > 0 && rep.installed.length === 0 && rep.updated.length === 0
          ? "error"
          : "success",
        t("plugins.title"),
        t("plugins.updateSummary", {
          installed: rep.installed.length,
          updated: rep.updated.length,
          upToDate: rep.up_to_date,
        })
      );
    } catch (e) {
      onNotify("error", t("plugins.updateFailed"), String(e));
    } finally {
      setCheckingUpdates(false);
    }
  }, [checkingUpdates, loadAll, onEnginesChanged, onNotify, t]);

  useEffect(() => {
    if (open && initialCheckUpdates && !isAndroid) {
      handleCheckUpdates();
    }
  }, [open, initialCheckUpdates, isAndroid, handleCheckUpdates]);

  if (!open) return null;

  const handleToggleBuiltIn = async (engineId: string) => {
    if (!settings) return;
    setBusyId(`builtin:${engineId}`);
    try {
      const current =
        settings.enabled_search_engines.length > 0
          ? settings.enabled_search_engines
          : builtInEngines.map((e) => e.id);
      const exists = current.includes(engineId);
      const nextIds = exists
        ? current.filter((id) => id !== engineId)
        : [...current, engineId];
      const saved = await api.updateSettings({
        ...settings,
        enabled_search_engines: nextIds,
      });
      onSettingsChange?.(saved);
      onEnginesChanged();
    } catch (e) {
      onNotify("error", t("toast.saveFailed"), String(e));
    } finally {
      setBusyId(null);
    }
  };

  const handleTogglePlugin = async (plugin: SearchPluginInfo) => {
    setBusyId(`plugin:${plugin.id}`);
    try {
      const next = await api.toggleSearchPlugin(plugin.id, !plugin.enabled);
      setPlugins(next);
      onEnginesChanged();
    } catch (e) {
      onNotify("error", t("toast.saveFailed"), String(e));
    } finally {
      setBusyId(null);
    }
  };

  const handleRemovePlugin = async (plugin: SearchPluginInfo) => {
    setBusyId(`plugin:${plugin.id}`);
    try {
      const next = await api.removeSearchPlugin(plugin.id);
      setPlugins(next);
      onEnginesChanged();
      onNotify("info", t("plugins.removedToast"), plugin.name);
      if (!isAndroid) {
        api.scanQbittorrentPlugins().then(setQbitCandidates).catch(() => {});
      }
    } catch (e) {
      onNotify("error", t("toast.removeIndexerFailed"), String(e));
    } finally {
      setBusyId(null);
    }
  };

  const handleToggleTorznab = async (idx: CustomIndexer) => {
    setBusyId(`torznab:${idx.id}`);
    try {
      await api.saveCustomIndexer({
        id: idx.id,
        name: idx.name,
        url: idx.url,
        apiKey: idx.api_key,
        enabled: !idx.enabled,
      });
      const updated = await api.listCustomIndexers();
      setCustomIndexers(updated);
      onEnginesChanged();
    } catch (e) {
      onNotify("error", t("toast.saveIndexerFailed"), String(e));
    } finally {
      setBusyId(null);
    }
  };

  const handleDeleteTorznab = async (idx: CustomIndexer) => {
    setBusyId(`torznab:${idx.id}`);
    try {
      await api.deleteCustomIndexer(idx.id);
      const updated = await api.listCustomIndexers();
      setCustomIndexers(updated);
      onEnginesChanged();
      onNotify("info", t("plugins.removedToast"), idx.name);
    } catch (e) {
      onNotify("error", t("toast.removeIndexerFailed"), String(e));
    } finally {
      setBusyId(null);
    }
  };

  const handleInstallFromUrl = async (e: React.FormEvent) => {
    e.preventDefault();
    const urls = urlInput
      .split(/\r?\n/)
      .map((s) => s.trim())
      .filter(Boolean);
    if (urls.length === 0) return;

    setInstallingUrl(true);
    let installedCount = 0;
    let lastError = "";
    let lastName = "";
    try {
      for (const u of urls) {
        try {
          const info = await api.installSearchPluginFromUrl(u);
          installedCount += 1;
          lastName = info.name;
        } catch (err) {
          lastError = String(err);
        }
      }
      if (installedCount > 0) {
        setUrlInput("");
        await loadAll();
        onEnginesChanged();
        onNotify(
          "success",
          t("plugins.installedToast"),
          installedCount === 1 ? lastName : `${installedCount} plugins`
        );
      }
      if (lastError) {
        onNotify("error", t("plugins.updateFailed"), lastError);
      }
    } finally {
      setInstallingUrl(false);
    }
  };

  const handleBrowseLocalPy = async () => {
    try {
      const files = await api.pickPluginFiles();
      if (!files.length) return;
      setInstallingUrl(true);
      let ok = 0;
      let lastName = "";
      let lastErr = "";
      for (const path of files) {
        try {
          const info = await api.installSearchPluginFromFile(path);
          ok += 1;
          lastName = info.name;
        } catch (err) {
          lastErr = String(err);
        }
      }
      if (ok > 0) {
        await loadAll();
        onEnginesChanged();
        onNotify("success", t("plugins.installedToast"), ok === 1 ? lastName : `${ok} plugins`);
      }
      if (lastErr) {
        onNotify("error", t("plugins.updateFailed"), lastErr);
      }
    } catch (err) {
      onNotify("error", t("plugins.updateFailed"), String(err));
    } finally {
      setInstallingUrl(false);
    }
  };

  const handleImportQbit = async (paths: string[]) => {
    setImportingQbit(true);
    try {
      const next = await api.importQbittorrentPlugins(paths);
      setPlugins(next);
      const scanned = await api.scanQbittorrentPlugins().catch(() => []);
      setQbitCandidates(scanned);
      onEnginesChanged();
      onNotify("success", t("plugins.importedToast"), `${paths.length || scanned.length}`);
    } catch (err) {
      onNotify("error", t("plugins.updateFailed"), String(err));
    } finally {
      setImportingQbit(false);
    }
  };

  const handleAddTorznab = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!tzName.trim() || !tzUrl.trim()) return;
    setSavingTz(true);
    try {
      await api.saveCustomIndexer({
        id: null,
        name: tzName.trim(),
        url: tzUrl.trim(),
        apiKey: tzKey.trim(),
        enabled: true,
      });
      setTzName("");
      setTzUrl("");
      setTzKey("");
      const updated = await api.listCustomIndexers();
      setCustomIndexers(updated);
      onEnginesChanged();
      onNotify("success", t("toast.indexerAdded"));
    } catch (err) {
      onNotify("error", t("toast.saveIndexerFailed"), String(err));
    } finally {
      setSavingTz(false);
    }
  };

  const unimportedQbit = qbitCandidates.filter((c) => !c.already_installed);
  const reachableTorznab = localTorznab.filter((s) => s.reachable);

  return (
    <div
      className="db-backdrop-enter fixed inset-0 z-50 flex items-center justify-center bg-black/70 p-3 md:p-6"
      onMouseDown={(e) => {
        if (e.target === e.currentTarget) onClose();
      }}
    >
      <div
        role="dialog"
        aria-modal="true"
        aria-labelledby="db-search-plugins-title"
        className="db-modal-enter w-full max-w-4xl max-h-[90vh] flex flex-col rounded-2xl border border-[#D4BE98]/18 bg-[#1B1B1E] shadow-2xl overflow-hidden"
      >
        {/* Header */}
        <div className="flex flex-wrap items-start justify-between gap-3 border-b border-[#D4BE98]/12 bg-[#151518] px-5 py-4">
          <div className="flex items-start gap-3 min-w-0">
            <div className="mt-0.5 flex h-9 w-9 shrink-0 items-center justify-center rounded-xl border border-[#E78A4E]/30 bg-[#E78A4E]/12 text-[#E78A4E]">
              <Puzzle className="h-4.5 w-4.5" />
            </div>
            <div className="min-w-0">
              <h2
                id="db-search-plugins-title"
                className="text-base font-semibold text-[#EAE0CC] leading-tight"
              >
                {t("plugins.title")}
              </h2>
              <p className="mt-0.5 text-xs text-[#99896E]">{t("plugins.subtitle")}</p>
            </div>
          </div>

          <div className="flex items-center gap-2 shrink-0">
            {isAndroid ? (
              <span className="inline-flex items-center gap-1.5 rounded-lg border border-[#D4BE98]/18 bg-[#222226] px-2.5 py-1 text-[11px] font-medium text-[#D4BE98]">
                <Server className="h-3.5 w-3.5 text-[#E78A4E]" />
                {t("plugins.androidTorznabOnly")}
              </span>
            ) : pythonStatus?.available ? (
              <span className="inline-flex items-center gap-1.5 rounded-lg border border-[#E78A4E]/30 bg-[#E78A4E]/10 px-2.5 py-1 text-[11px] font-medium text-[#E78A4E]">
                <CheckCircle2 className="h-3.5 w-3.5" />
                {t("plugins.pythonReady", { version: pythonStatus.version ?? "Python 3" })}
              </span>
            ) : pythonStatus ? (
              <a
                href="https://www.python.org/downloads/"
                target="_blank"
                rel="noreferrer"
                className="inline-flex items-center gap-1.5 rounded-lg border border-[#D86F5B]/40 bg-[#D86F5B]/12 px-2.5 py-1 text-[11px] font-medium text-[#EBB8AD] hover:bg-[#D86F5B]/20"
              >
                <AlertTriangle className="h-3.5 w-3.5" />
                <span>{t("plugins.pythonMissing")}</span>
                <ExternalLink className="h-3 w-3 opacity-80" />
              </a>
            ) : null}

            <button
              type="button"
              onClick={onClose}
              aria-label={t("common.close")}
              className="rounded-lg p-1.5 text-[#99896E] hover:bg-white/[0.06] hover:text-[#EAE0CC] cursor-pointer"
            >
              <X className="h-4 w-4" />
            </button>
          </div>
        </div>

        {/* Body */}
        <div className="flex-1 overflow-y-auto p-4 md:p-5 space-y-4">
          {/* Update summary banner */}
          {updateReport && (
            <div className="db-banner-enter rounded-xl border border-[#E78A4E]/30 bg-[#E78A4E]/10 px-3.5 py-2.5 text-xs text-[#EAE0CC] space-y-1">
              <div className="font-medium text-[#E78A4E]">
                {t("plugins.updateSummary", {
                  installed: updateReport.installed.length,
                  updated: updateReport.updated.length,
                  upToDate: updateReport.up_to_date,
                })}
              </div>
              {updateReport.installed.length > 0 && (
                <div className="text-[11px] text-[#D4BE98]">
                  + {updateReport.installed.join(", ")}
                </div>
              )}
              {updateReport.updated.length > 0 && (
                <div className="text-[11px] text-[#D4BE98]">
                  ↑ {updateReport.updated.join(", ")}
                </div>
              )}
              {updateReport.errors.length > 0 && (
                <div className="text-[11px] text-[#EBB8AD]">
                  {updateReport.errors.slice(0, 3).join(" · ")}
                </div>
              )}
            </div>
          )}

          {/* Unified Installed Search Engines Table */}
          <div className="rounded-xl border border-[#D4BE98]/12 bg-[#151518] overflow-hidden">
            <div className="overflow-x-auto">
              <table className="w-full text-start border-collapse text-xs">
                <thead className="border-b border-[#D4BE98]/10 bg-[#18181B] text-[11px] uppercase tracking-wider text-[#99896E]">
                  <tr>
                    <th className="py-2.5 ps-3.5 pe-2 text-start font-medium">{t("plugins.colName")}</th>
                    <th className="py-2.5 px-2 text-start font-medium">{t("plugins.colType")}</th>
                    <th className="py-2.5 px-2 text-start font-medium hidden sm:table-cell">
                      {t("plugins.colVersion")}
                    </th>
                    <th className="py-2.5 px-2 text-start font-medium hidden md:table-cell">
                      {t("plugins.colUrl")}
                    </th>
                    <th className="py-2.5 px-2 text-center font-medium">{t("plugins.colEnabled")}</th>
                    <th className="py-2.5 ps-2 pe-3.5 text-end font-medium w-10" />
                  </tr>
                </thead>
                <tbody className="divide-y divide-[#D4BE98]/[0.07]">
                  {/* Python qBittorrent Plugins */}
                  {plugins.map((p) => (
                    <tr key={`py:${p.id}`} className="hover:bg-white/[0.025]">
                      <td className="py-2.5 ps-3.5 pe-2 font-medium text-[#EAE0CC]">
                        <div className="truncate max-w-[200px]" title={p.name}>
                          {p.name}
                        </div>
                      </td>
                      <td className="py-2.5 px-2 whitespace-nowrap">
                        <span className="inline-flex items-center rounded-md border border-[#E78A4E]/30 bg-[#E78A4E]/12 px-2 py-0.5 text-[10px] font-semibold text-[#E78A4E]">
                          {t("plugins.typePython")}
                        </span>
                      </td>
                      <td className="py-2.5 px-2 font-mono text-[#D4BE98] hidden sm:table-cell whitespace-nowrap">
                        <span dir="ltr">{p.version}</span>
                      </td>
                      <td className="py-2.5 px-2 font-mono text-[11px] text-[#99896E] hidden md:table-cell">
                        <div dir="ltr" className="truncate max-w-[260px]" title={p.url}>
                          {p.url || "—"}
                        </div>
                      </td>
                      <td className="py-2.5 px-2 text-center">
                        <button
                          type="button"
                          disabled={busyId === `plugin:${p.id}`}
                          onClick={() => handleTogglePlugin(p)}
                          className={`rounded-md border px-2.5 py-0.5 text-[11px] font-semibold cursor-pointer transition-colors ${
                            p.enabled
                              ? "border-[#E78A4E]/40 bg-[#E78A4E]/15 text-[#E78A4E]"
                              : "border-[#D4BE98]/15 bg-[#222226] text-[#99896E]"
                          }`}
                        >
                          {p.enabled ? t("common.yes") : t("common.no")}
                        </button>
                      </td>
                      <td className="py-2.5 ps-2 pe-3.5 text-end">
                        <button
                          type="button"
                          disabled={busyId === `plugin:${p.id}`}
                          onClick={() => handleRemovePlugin(p)}
                          title={t("common.remove")}
                          className="rounded-md p-1 text-[#99896E] hover:bg-[#D86F5B]/15 hover:text-[#D86F5B] cursor-pointer"
                        >
                          <Trash2 className="h-3.5 w-3.5" />
                        </button>
                      </td>
                    </tr>
                  ))}

                  {/* Custom Torznab Indexers */}
                  {customIndexers.map((idx) => (
                    <tr key={`tz:${idx.id}`} className="hover:bg-white/[0.025]">
                      <td className="py-2.5 ps-3.5 pe-2 font-medium text-[#EAE0CC]">
                        <div className="truncate max-w-[200px]" title={idx.name}>
                          {idx.name}
                        </div>
                      </td>
                      <td className="py-2.5 px-2 whitespace-nowrap">
                        <span className="inline-flex items-center rounded-md border border-[#D4BE98]/25 bg-[#D4BE98]/10 px-2 py-0.5 text-[10px] font-semibold text-[#D4BE98]">
                          {t("plugins.typeTorznab")}
                        </span>
                      </td>
                      <td className="py-2.5 px-2 text-[#99896E] hidden sm:table-cell">—</td>
                      <td className="py-2.5 px-2 font-mono text-[11px] text-[#99896E] hidden md:table-cell">
                        <div dir="ltr" className="truncate max-w-[260px]" title={idx.url}>
                          {idx.url}
                        </div>
                      </td>
                      <td className="py-2.5 px-2 text-center">
                        <button
                          type="button"
                          disabled={busyId === `torznab:${idx.id}`}
                          onClick={() => handleToggleTorznab(idx)}
                          className={`rounded-md border px-2.5 py-0.5 text-[11px] font-semibold cursor-pointer transition-colors ${
                            idx.enabled
                              ? "border-[#E78A4E]/40 bg-[#E78A4E]/15 text-[#E78A4E]"
                              : "border-[#D4BE98]/15 bg-[#222226] text-[#99896E]"
                          }`}
                        >
                          {idx.enabled ? t("common.yes") : t("common.no")}
                        </button>
                      </td>
                      <td className="py-2.5 ps-2 pe-3.5 text-end">
                        <button
                          type="button"
                          disabled={busyId === `torznab:${idx.id}`}
                          onClick={() => handleDeleteTorznab(idx)}
                          title={t("common.remove")}
                          className="rounded-md p-1 text-[#99896E] hover:bg-[#D86F5B]/15 hover:text-[#D86F5B] cursor-pointer"
                        >
                          <Trash2 className="h-3.5 w-3.5" />
                        </button>
                      </td>
                    </tr>
                  ))}

                  {/* Built-in Engines */}
                  {builtInEngines.map((eng) => (
                    <tr key={`bi:${eng.id}`} className="hover:bg-white/[0.025]">
                      <td className="py-2.5 ps-3.5 pe-2 font-medium text-[#EAE0CC]">
                        <div className="truncate max-w-[200px]" title={eng.name}>
                          {eng.name}
                        </div>
                      </td>
                      <td className="py-2.5 px-2 whitespace-nowrap">
                        <span className="inline-flex items-center rounded-md border border-white/[0.08] bg-white/[0.04] px-2 py-0.5 text-[10px] font-medium text-[#99896E]">
                          {t("plugins.typeBuiltIn")}
                        </span>
                      </td>
                      <td className="py-2.5 px-2 text-[#99896E] hidden sm:table-cell">core</td>
                      <td className="py-2.5 px-2 text-[11px] text-[#99896E] hidden md:table-cell">
                        <div className="truncate max-w-[260px]" title={eng.description}>
                          {eng.description}
                        </div>
                      </td>
                      <td className="py-2.5 px-2 text-center">
                        <button
                          type="button"
                          disabled={busyId === `builtin:${eng.id}`}
                          onClick={() => handleToggleBuiltIn(eng.id)}
                          className={`rounded-md border px-2.5 py-0.5 text-[11px] font-semibold cursor-pointer transition-colors ${
                            eng.enabled
                              ? "border-[#E78A4E]/40 bg-[#E78A4E]/15 text-[#E78A4E]"
                              : "border-[#D4BE98]/15 bg-[#222226] text-[#99896E]"
                          }`}
                        >
                          {eng.enabled ? t("common.yes") : t("common.no")}
                        </button>
                      </td>
                      <td className="py-2.5 ps-2 pe-3.5 text-end text-[#564E41]">—</td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
          </div>

          {/* Expandable "Install a new one" Panel */}
          {showInstall && (
            <div className="db-banner-enter rounded-xl border border-[#E78A4E]/28 bg-[#222226] p-4 space-y-3.5">
              {/* Install method tabs */}
              <div className="flex flex-wrap items-center gap-1.5 border-b border-[#D4BE98]/10 pb-2.5">
                {!isAndroid && (
                  <button
                    type="button"
                    onClick={() => setInstallTab("url")}
                    className={`inline-flex items-center gap-1.5 rounded-lg px-3 py-1.5 text-xs font-medium cursor-pointer transition-colors ${
                      installTab === "url"
                        ? "bg-[#E78A4E]/16 text-[#E78A4E] border border-[#E78A4E]/35"
                        : "text-[#99896E] hover:text-[#EAE0CC] border border-transparent"
                    }`}
                  >
                    <Globe className="h-3.5 w-3.5" />
                    <span>{t("plugins.tabUrlFile")}</span>
                  </button>
                )}
                {!isAndroid && (
                  <button
                    type="button"
                    onClick={() => setInstallTab("qbit")}
                    className={`inline-flex items-center gap-1.5 rounded-lg px-3 py-1.5 text-xs font-medium cursor-pointer transition-colors ${
                      installTab === "qbit"
                        ? "bg-[#E78A4E]/16 text-[#E78A4E] border border-[#E78A4E]/35"
                        : "text-[#99896E] hover:text-[#EAE0CC] border border-transparent"
                    }`}
                  >
                    <Download className="h-3.5 w-3.5" />
                    <span>{t("plugins.tabImportQbit")}</span>
                    {qbitCandidates.length > 0 && (
                      <span className="rounded-full bg-[#E78A4E] px-1.5 text-[10px] font-bold text-[#1B1B1E] tabular-nums">
                        {qbitCandidates.length}
                      </span>
                    )}
                  </button>
                )}
                <button
                  type="button"
                  onClick={() => setInstallTab("torznab")}
                  className={`inline-flex items-center gap-1.5 rounded-lg px-3 py-1.5 text-xs font-medium cursor-pointer transition-colors ${
                    installTab === "torznab"
                      ? "bg-[#E78A4E]/16 text-[#E78A4E] border border-[#E78A4E]/35"
                      : "text-[#99896E] hover:text-[#EAE0CC] border border-transparent"
                  }`}
                >
                  <Server className="h-3.5 w-3.5" />
                  <span>{t("plugins.tabTorznab")}</span>
                </button>
              </div>

              {/* Tab 1: URL / Local .py */}
              {installTab === "url" && !isAndroid && (
                <form onSubmit={handleInstallFromUrl} className="space-y-3">
                  <div>
                    <label className="block text-[11px] font-medium text-[#D4BE98] mb-1.5">
                      {t("plugins.urlLabel")}
                    </label>
                    <textarea
                      rows={2}
                      dir={urlInput ? "ltr" : undefined}
                      value={urlInput}
                      onChange={(e) => setUrlInput(e.target.value)}
                      placeholder={t("plugins.urlPlaceholder")}
                      className="w-full rounded-lg border border-[#D4BE98]/15 bg-[#161619] px-3 py-2 text-xs font-mono text-[#EAE0CC] placeholder-[#766A56] focus:border-[#E78A4E]/50 focus:outline-none resize-none"
                    />
                  </div>
                  <div className="flex flex-wrap items-center gap-2">
                    <button
                      type="submit"
                      disabled={installingUrl || !urlInput.trim()}
                      className="db-press inline-flex items-center gap-1.5 rounded-lg bg-[#E78A4E] hover:bg-[#F09B63] px-3.5 py-2 text-xs font-semibold text-[#1B1B1E] disabled:opacity-45 cursor-pointer"
                    >
                      {installingUrl ? (
                        <Loader2 className="h-3.5 w-3.5 animate-spin" />
                      ) : (
                        <Plus className="h-3.5 w-3.5" />
                      )}
                      <span>{installingUrl ? t("plugins.installing") : t("plugins.installUrl")}</span>
                    </button>

                    <button
                      type="button"
                      disabled={installingUrl}
                      onClick={handleBrowseLocalPy}
                      className="db-press inline-flex items-center gap-1.5 rounded-lg border border-[#D4BE98]/18 bg-[#161619] hover:bg-[#2A2A2F] px-3.5 py-2 text-xs font-medium text-[#D4BE98] cursor-pointer"
                    >
                      <FolderOpen className="h-3.5 w-3.5" />
                      <span>{t("plugins.browseLocal")}</span>
                    </button>
                  </div>
                </form>
              )}

              {/* Tab 2: Import from qBittorrent */}
              {installTab === "qbit" && !isAndroid && (
                <div className="space-y-3">
                  <div className="flex flex-wrap items-center justify-between gap-2">
                    <p className="text-xs text-[#99896E]">{t("plugins.qbitScanDesc")}</p>
                    <div className="flex items-center gap-2">
                      {unimportedQbit.length > 0 && (
                        <button
                          type="button"
                          disabled={importingQbit}
                          onClick={() =>
                            handleImportQbit(unimportedQbit.map((c) => c.file_path))
                          }
                          className="db-press inline-flex items-center gap-1.5 rounded-lg bg-[#E78A4E] hover:bg-[#F09B63] px-3 py-1.5 text-xs font-semibold text-[#1B1B1E] disabled:opacity-50 cursor-pointer"
                        >
                          {importingQbit ? (
                            <Loader2 className="h-3.5 w-3.5 animate-spin" />
                          ) : (
                            <Download className="h-3.5 w-3.5" />
                          )}
                          <span>{t("plugins.qbitImportAll", { count: unimportedQbit.length })}</span>
                        </button>
                      )}
                      <button
                        type="button"
                        onClick={() =>
                          api.scanQbittorrentPlugins().then(setQbitCandidates).catch(() => {})
                        }
                        className="rounded-lg border border-[#D4BE98]/18 bg-[#161619] hover:bg-[#2A2A2F] px-2.5 py-1.5 text-xs text-[#D4BE98] cursor-pointer"
                      >
                        {t("plugins.rescan")}
                      </button>
                    </div>
                  </div>

                  {qbitCandidates.length === 0 ? (
                    <div className="rounded-lg border border-[#D4BE98]/10 bg-[#161619] px-3.5 py-3 text-xs text-[#99896E]">
                      {t("plugins.qbitNoneFound")}
                    </div>
                  ) : (
                    <div className="grid grid-cols-1 sm:grid-cols-2 gap-2 max-h-48 overflow-y-auto pe-1">
                      {qbitCandidates.map((c) => (
                        <div
                          key={c.id}
                          className="flex items-center justify-between gap-2 rounded-lg border border-[#D4BE98]/12 bg-[#161619] px-3 py-2 text-xs"
                        >
                          <div className="min-w-0">
                            <div className="font-medium text-[#EAE0CC] truncate">{c.name}</div>
                            <div dir="ltr" className="text-[11px] font-mono text-[#99896E] truncate">
                              v{c.version} {c.url ? `· ${c.url}` : ""}
                            </div>
                          </div>
                          {c.already_installed ? (
                            <span className="shrink-0 rounded-md border border-[#E78A4E]/30 bg-[#E78A4E]/10 px-2 py-0.5 text-[10px] font-semibold text-[#E78A4E]">
                              {t("plugins.qbitInstalled")}
                            </span>
                          ) : (
                            <button
                              type="button"
                              disabled={importingQbit}
                              onClick={() => handleImportQbit([c.file_path])}
                              className="shrink-0 rounded-md border border-[#D4BE98]/20 bg-[#222226] hover:bg-[#E78A4E] hover:text-[#1B1B1E] px-2.5 py-1 text-[11px] font-medium text-[#D4BE98] cursor-pointer transition-colors"
                            >
                              {t("plugins.qbitImportOne")}
                            </button>
                          )}
                        </div>
                      ))}
                    </div>
                  )}
                </div>
              )}

              {/* Tab 3: Torznab (Jackett / Prowlarr) */}
              {installTab === "torznab" && (
                <form onSubmit={handleAddTorznab} className="space-y-3">
                  <p className="text-xs text-[#99896E]">{t("plugins.torznabHint")}</p>

                  {reachableTorznab.length > 0 && (
                    <div className="flex flex-wrap items-center gap-2">
                      {reachableTorznab.map((srv) => (
                        <button
                          key={srv.kind}
                          type="button"
                          onClick={() => {
                            setTzName(`${srv.kind} All`);
                            setTzUrl(srv.suggested_torznab_url);
                          }}
                          className="inline-flex items-center gap-1.5 rounded-lg border border-[#E78A4E]/35 bg-[#E78A4E]/12 px-2.5 py-1 text-[11px] font-medium text-[#E78A4E] hover:bg-[#E78A4E]/20 cursor-pointer"
                        >
                          <CheckCircle2 className="h-3.5 w-3.5" />
                          <span>{t("plugins.torznabDetected", { kind: srv.kind })}</span>
                          <span className="underline">{t("plugins.torznabUseDetected", { kind: srv.kind })}</span>
                        </button>
                      ))}
                    </div>
                  )}

                  <div className="grid grid-cols-1 sm:grid-cols-12 gap-2">
                    <input
                      type="text"
                      value={tzName}
                      onChange={(e) => setTzName(e.target.value)}
                      placeholder={t("plugins.torznabNamePlaceholder")}
                      className="sm:col-span-3 rounded-lg border border-[#D4BE98]/15 bg-[#161619] px-3 py-2 text-xs text-[#EAE0CC] placeholder-[#766A56] focus:border-[#E78A4E]/50 focus:outline-none"
                    />
                    <input
                      type="text"
                      dir={tzUrl ? "ltr" : undefined}
                      value={tzUrl}
                      onChange={(e) => setTzUrl(e.target.value)}
                      placeholder={t("plugins.torznabUrlPlaceholder")}
                      className="sm:col-span-5 rounded-lg border border-[#D4BE98]/15 bg-[#161619] px-3 py-2 text-xs font-mono text-[#EAE0CC] placeholder-[#766A56] focus:border-[#E78A4E]/50 focus:outline-none"
                    />
                    <input
                      type="password"
                      dir={tzKey ? "ltr" : undefined}
                      value={tzKey}
                      onChange={(e) => setTzKey(e.target.value)}
                      placeholder={t("plugins.torznabKeyPlaceholder")}
                      className="sm:col-span-4 rounded-lg border border-[#D4BE98]/15 bg-[#161619] px-3 py-2 text-xs font-mono text-[#EAE0CC] placeholder-[#766A56] focus:border-[#E78A4E]/50 focus:outline-none"
                    />
                  </div>
                  <button
                    type="submit"
                    disabled={savingTz || !tzName.trim() || !tzUrl.trim()}
                    className="db-press inline-flex items-center gap-1.5 rounded-lg bg-[#E78A4E] hover:bg-[#F09B63] px-3.5 py-2 text-xs font-semibold text-[#1B1B1E] disabled:opacity-45 cursor-pointer"
                  >
                    {savingTz ? (
                      <Loader2 className="h-3.5 w-3.5 animate-spin" />
                    ) : (
                      <Plus className="h-3.5 w-3.5" />
                    )}
                    <span>{t("plugins.torznabAdd")}</span>
                  </button>
                </form>
              )}
            </div>
          )}

          {/* Legal Notice & Community Plugin Directory Link (qBittorrent style) */}
          <div className="space-y-1 text-[11px] text-[#99896E] px-0.5">
            <p>{t("plugins.legalWarning")}</p>
            <p>
              {t("plugins.morePluginsPrefix")}{" "}
              <a
                href="https://plugins.qbittorrent.org"
                target="_blank"
                rel="noreferrer"
                dir="ltr"
                className="text-[#E78A4E] hover:underline inline-flex items-center gap-1"
              >
                https://plugins.qbittorrent.org
                <ExternalLink className="h-3 w-3" />
              </a>
            </p>
          </div>
        </div>

        {/* Footer Action Bar (matches qBittorrent: Install a new one | Check for updates | Close) */}
        <div className="flex flex-wrap items-center justify-between gap-2 border-t border-[#D4BE98]/12 bg-[#151518] px-5 py-3.5">
          <div className="flex flex-wrap items-center gap-2">
            <button
              type="button"
              onClick={() => setShowInstall((v) => !v)}
              className="db-press inline-flex items-center gap-1.5 rounded-lg bg-[#E78A4E] hover:bg-[#F09B63] px-3.5 py-2 text-xs font-semibold text-[#1B1B1E] cursor-pointer"
            >
              <Plus className="h-3.5 w-3.5 stroke-[2.25]" />
              <span>{t("plugins.installNew")}</span>
            </button>

            {!isAndroid && (
              <button
                type="button"
                disabled={checkingUpdates}
                onClick={handleCheckUpdates}
                className="db-press inline-flex items-center gap-1.5 rounded-lg border border-[#D4BE98]/22 bg-[#222226] hover:bg-[#2A2A2F] px-3.5 py-2 text-xs font-medium text-[#EAE0CC] disabled:opacity-50 cursor-pointer"
              >
                {checkingUpdates ? (
                  <Loader2 className="h-3.5 w-3.5 animate-spin text-[#E78A4E]" />
                ) : (
                  <RefreshCw className="h-3.5 w-3.5 text-[#E78A4E]" />
                )}
                <span>
                  {checkingUpdates ? t("plugins.checkingUpdates") : t("plugins.checkUpdates")}
                </span>
              </button>
            )}
          </div>

          <button
            type="button"
            onClick={onClose}
            className="db-press rounded-lg border border-[#D4BE98]/16 bg-[#222226] hover:bg-[#2A2A2F] px-4 py-2 text-xs font-medium text-[#D4BE98] cursor-pointer"
          >
            {t("common.close")}
          </button>
        </div>
      </div>
    </div>
  );
}
