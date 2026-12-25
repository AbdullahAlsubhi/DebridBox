import { memo, useEffect, useMemo, useState } from "react";
import {
  CheckSquare,
  Cloud,
  Download,
  FileArchive,
  FolderOpen,
  Globe,
  Loader2,
  Pause,
  Play,
  Plus,
  RefreshCw,
  Search,
  Square,
  Trash2,
  X,
  Zap,
} from "lucide-react";
import type {
  AccountView,
  CloudItem,
  CloudItemStatus,
  SaveChoice,
  SpeedUnit,
  TorrentAction,
} from "../types";
import { api } from "../lib/api";
import type { RemoteZipTarget } from "../components/RemoteZipModal";
import { BrandLoader } from "../components/BrandMark";
import {
  COUNT_FILES,
  COUNT_ITEMS,
  COUNT_SEEDS,
  COUNT_SUBTITLES,
  formatPlural,
  useI18n,
  type TranslationKey,
} from "../lib/i18n";
import {
  formatBytes,
  formatRelativeDate,
  formatSpeed,
  isTorrentJunkFile,
  joinFolderPath,
  providerAccent,
  sanitizeFolderName,
} from "../lib/format";

interface CloudViewProps {
  activeAccount: AccountView | null;
  items: CloudItem[];
  loading: boolean;
  speedUnit: SpeedUnit;
  isAndroid?: boolean;
  autoFetchSubtitles?: boolean;
  createPackSubfolder?: boolean;
  requestSaveDir: (itemName: string, sizeHint?: number) => Promise<SaveChoice | null>;
  onRefresh: () => void;
  onOpenFiles: (item: CloudItem) => void;
  onInspectZip?: (target: RemoteZipTarget) => void;
  onOpenQuickAdd: () => void;
  onDownloadStarted: () => void;
  onGoToSettings: () => void;
  onNotify: (type: "success" | "error" | "info", title: string, detail?: string) => void;
}

type CloudFilter = "all" | "ready" | "active" | "webdl";

function statusBadge(
  status: CloudItemStatus,
  raw: string,
  t: (k: TranslationKey) => string
) {
  switch (status) {
    case "cached":
      return (
        <span className="inline-flex items-center gap-1 rounded-md border border-emerald-500/35 bg-emerald-500/15 px-2 py-0.5 text-[11px] font-semibold text-emerald-300">
          <Zap className="h-3 w-3 fill-emerald-400" />
          {t("cloud.status.cached")}
        </span>
      );
    case "ready":
      return (
        <span className="inline-flex items-center rounded-md border border-emerald-500/30 bg-emerald-500/10 px-2 py-0.5 text-[11px] font-medium text-emerald-300">
          {t("cloud.status.ready")}
        </span>
      );
    case "downloading":
      return (
        <span className="inline-flex items-center rounded-md border border-indigo-500/35 bg-indigo-500/15 px-2 py-0.5 text-[11px] font-medium text-indigo-300">
          {t("cloud.status.downloading")}
        </span>
      );
    case "uploading":
      return (
        <span className="inline-flex items-center rounded-md border border-cyan-500/35 bg-cyan-500/15 px-2 py-0.5 text-[11px] font-medium text-cyan-300">
          {t("cloud.status.uploading")}
        </span>
      );
    case "queued":
      return (
        <span className="inline-flex items-center rounded-md border border-amber-500/35 bg-amber-500/15 px-2 py-0.5 text-[11px] font-medium text-amber-300">
          {t("cloud.status.queued")}
        </span>
      );
    case "paused":
      return (
        <span className="inline-flex items-center rounded-md border border-slate-500/30 bg-slate-500/15 px-2 py-0.5 text-[11px] font-medium text-slate-300">
          {t("cloud.status.paused")}
        </span>
      );
    case "error":
      return (
        <span className="inline-flex items-center rounded-md border border-rose-500/35 bg-rose-500/15 px-2 py-0.5 text-[11px] font-medium text-rose-300">
          {t("cloud.status.error")}
        </span>
      );
    default:
      return (
        <span className="inline-flex items-center rounded-md border border-white/[0.08] bg-white/[0.04] px-2 py-0.5 text-[11px] text-slate-400">
          {raw || t("cloud.status.unknown")}
        </span>
      );
  }
}

const CLOUD_PAGE_SIZE = 50;

export const CloudView = memo(function CloudView({
  activeAccount,
  items,
  loading,
  speedUnit,
  isAndroid = false,
  autoFetchSubtitles = true,
  createPackSubfolder = true,
  requestSaveDir,
  onRefresh,
  onOpenFiles,
  onInspectZip,
  onOpenQuickAdd,
  onDownloadStarted,
  onGoToSettings,
  onNotify,
}: CloudViewProps) {
  const { lang, t } = useI18n();
  const [filter, setFilter] = useState<CloudFilter>("all");
  const [search, setSearch] = useState("");
  const [busyId, setBusyId] = useState<string | null>(null);
  const [selectedKeys, setSelectedKeys] = useState<Set<string>>(new Set());
  const [confirmBulkDelete, setConfirmBulkDelete] = useState(false);
  const [bulkDeleting, setBulkDeleting] = useState(false);
  const [bulkDownloading, setBulkDownloading] = useState<{
    mode: "files" | "zip";
    done: number;
    total: number;
  } | null>(null);
  const [visibleCount, setVisibleCount] = useState(CLOUD_PAGE_SIZE);

  const itemKey = (i: CloudItem) => `${i.kind}:${i.id}`;

  const toggleSelectItem = (item: CloudItem) => {
    const k = itemKey(item);
    setConfirmBulkDelete(false);
    setSelectedKeys((prev) => {
      const next = new Set(prev);
      if (next.has(k)) next.delete(k);
      else next.add(k);
      return next;
    });
  };

  const filtered = useMemo(() => {
    const q = search.trim().toLowerCase();
    return items.filter((item) => {
      if (filter === "ready" && !item.download_ready) return false;
      if (
        filter === "active" &&
        !["downloading", "queued", "uploading"].includes(item.status)
      )
        return false;
      if (filter === "webdl" && item.kind !== "web_download") return false;
      if (q && !item.name.toLowerCase().includes(q)) return false;
      return true;
    });
  }, [items, filter, search]);

  useEffect(() => {
    setVisibleCount(CLOUD_PAGE_SIZE);
  }, [filter, search]);

  const visibleFiltered = useMemo(
    () => filtered.slice(0, visibleCount),
    [filtered, visibleCount]
  );

  const selectedItems = useMemo(
    () => items.filter((i) => selectedKeys.has(itemKey(i))),
    [items, selectedKeys]
  );

  const selectedBytes = useMemo(
    () => selectedItems.reduce((acc, i) => acc + i.size, 0),
    [selectedItems]
  );

  const readySelectedItems = useMemo(
    () => selectedItems.filter((i) => i.download_ready),
    [selectedItems]
  );

  const readySelectedBytes = useMemo(
    () => readySelectedItems.reduce((acc, i) => acc + i.size, 0),
    [readySelectedItems]
  );

  const allFilteredSelected =
    filtered.length > 0 && filtered.every((i) => selectedKeys.has(itemKey(i)));

  const toggleSelectAllFiltered = () => {
    setConfirmBulkDelete(false);
    if (allFilteredSelected) {
      setSelectedKeys((prev) => {
        const next = new Set(prev);
        for (const i of filtered) next.delete(itemKey(i));
        return next;
      });
    } else {
      setSelectedKeys((prev) => {
        const next = new Set(prev);
        for (const i of filtered) next.add(itemKey(i));
        return next;
      });
    }
  };

  const handleBulkDelete = async () => {
    if (selectedItems.length === 0) return;
    if (!confirmBulkDelete) {
      setConfirmBulkDelete(true);
      return;
    }
    setBulkDeleting(true);
    let deleted = 0;
    let failed = 0;
    const chunk = 4;
    for (let i = 0; i < selectedItems.length; i += chunk) {
      const batch = selectedItems.slice(i, i + chunk);
      const res = await Promise.allSettled(
        batch.map((item) =>
          api.controlCloudItem(item.id, item.kind, "delete", item.account_id)
        )
      );
      for (const r of res) {
        if (r.status === "fulfilled") deleted++;
        else failed++;
      }
    }
    setBulkDeleting(false);
    setConfirmBulkDelete(false);
    setSelectedKeys(new Set());
    if (deleted > 0) {
      const label = formatPlural(lang, deleted, COUNT_ITEMS);
      onNotify(
        "success",
        t("toast.deletedItems", { items: label }),
        failed > 0 ? t("toast.failedCount", { count: failed }) : undefined
      );
      onRefresh();
    } else if (failed > 0) {
      onNotify("error", t("toast.deleteCloudFailed", { count: failed }));
    }
  };

  const handleBulkDownload = async (asSeparateZips: boolean) => {
    if (readySelectedItems.length === 0 || bulkDownloading) return;
    const batchLabel =
      readySelectedItems.length === 1
        ? readySelectedItems[0].name
        : formatPlural(lang, readySelectedItems.length, COUNT_ITEMS);
    const choice = await requestSaveDir(batchLabel, readySelectedBytes);
    if (choice === null) return;

    const mode = asSeparateZips ? "zip" : "files";
    setConfirmBulkDelete(false);
    setBulkDownloading({ mode, done: 0, total: readySelectedItems.length });
    let queuedFiles = 0;
    let failedItems = 0;

    for (let idx = 0; idx < readySelectedItems.length; idx++) {
      const item = readySelectedItems[idx];
      try {
        let resolvedItem = item;
        if (resolvedItem.files.length === 0) {
          resolvedItem = await api
            .getCloudItemDetails(item.id, item.kind, item.account_id)
            .catch(() => item);
        }
        const realFiles = resolvedItem.files.filter(
          (f) => !isTorrentJunkFile(f.short_name, f.size) && !isTorrentJunkFile(f.name, f.size)
        );
        const effectiveFiles = realFiles.length > 0 ? realFiles : resolvedItem.files;
        const zipBase = resolvedItem.name.trim();
        const zipName = /\.zip$/i.test(zipBase) ? zipBase : `${zipBase}.zip`;

        if (effectiveFiles.length === 0) {
          await api.downloadCloudFile({
            itemId: resolvedItem.id,
            fileId: null,
            fileName: zipName,
            kind: resolvedItem.kind,
            zip: true,
            accountId: resolvedItem.account_id,
            saveDir: choice.dir,
            fetchSubtitles: choice.fetchSubtitles,
          });
          queuedFiles++;
        } else if (effectiveFiles.length === 1) {
          const f = effectiveFiles[0];
          await api.downloadCloudFile({
            itemId: resolvedItem.id,
            fileId: f.id,
            fileName: f.short_name,
            kind: resolvedItem.kind,
            zip: false,
            accountId: resolvedItem.account_id,
            saveDir: choice.dir,
            fetchSubtitles: choice.fetchSubtitles,
            relativePath: f.name,
            rootFolder: resolvedItem.name,
            expectedMd5: f.md5 ?? null,
          });
          queuedFiles++;
        } else if (asSeparateZips) {
          // One resumable ZIP per selected cloud item so multi-file packs don't flood Downloads
          await api.downloadCloudFile({
            itemId: resolvedItem.id,
            fileId: null,
            fileName: zipName,
            kind: resolvedItem.kind,
            zip: true,
            selectedFileIds: effectiveFiles.map((f) => f.id),
            accountId: resolvedItem.account_id,
            saveDir: choice.dir,
            fetchSubtitles: choice.fetchSubtitles,
          });
          queuedFiles++;
        } else {
          const targetDir = createPackSubfolder
            ? joinFolderPath(choice.dir, sanitizeFolderName(resolvedItem.name))
            : choice.dir;
          for (const f of effectiveFiles) {
            await api.downloadCloudFile({
              itemId: resolvedItem.id,
              fileId: f.id,
              fileName: f.short_name,
              kind: resolvedItem.kind,
              zip: false,
              accountId: resolvedItem.account_id,
              saveDir: targetDir,
              fetchSubtitles: choice.fetchSubtitles,
              relativePath: f.name,
              rootFolder: resolvedItem.name,
              expectedMd5: f.md5 ?? null,
            });
            queuedFiles++;
          }
        }
      } catch {
        failedItems++;
      }
      setBulkDownloading({ mode, done: idx + 1, total: readySelectedItems.length });
    }

    setBulkDownloading(null);
    setSelectedKeys(new Set());
    if (queuedFiles > 0) {
      onNotify(
        "success",
        t("filePicker.queued", { files: formatPlural(lang, queuedFiles, COUNT_FILES) }),
        failedItems > 0 ? t("toast.failedCount", { count: failedItems }) : t("toast.savingTo", { dir: choice.dir })
      );
      onDownloadStarted();
    } else if (failedItems > 0) {
      onNotify("error", t("toast.startDownloadFailed"), t("toast.failedCount", { count: failedItems }));
    }
  };

  const handleControl = async (item: CloudItem, action: TorrentAction) => {
    setBusyId(`${action}:${item.id}`);
    try {
      const msg = await api.controlCloudItem(
        item.id,
        item.kind,
        action,
        item.account_id
      );
      onNotify("success", msg, item.name);
      onRefresh();
    } catch (err) {
      onNotify("error", t("toast.failedControl", { action }), String(err));
    } finally {
      setBusyId(null);
    }
  };

  const handleQuickDownload = async (item: CloudItem) => {
    let resolvedItem = item;
    if (resolvedItem.files.length === 0) {
      setBusyId(`dl:${item.id}`);
      try {
        resolvedItem = await api
          .getCloudItemDetails(item.id, item.kind, item.account_id)
          .catch(() => item);
      } finally {
        setBusyId(null);
      }
    }

    const realFiles = resolvedItem.files.filter(
      (f) => !isTorrentJunkFile(f.short_name, f.size) && !isTorrentJunkFile(f.name, f.size)
    );
    const effectiveFiles = realFiles.length > 0 ? realFiles : resolvedItem.files;

    if (
      effectiveFiles.length > 1 ||
      (effectiveFiles.length === 0 && resolvedItem.provider === "real_debrid")
    ) {
      onOpenFiles(resolvedItem);
      return;
    }
    const firstFile = effectiveFiles[0] ?? null;
    const targetName = firstFile ? firstFile.short_name : `${resolvedItem.name}.zip`;
    const choice = await requestSaveDir(targetName, firstFile?.size ?? resolvedItem.size);
    if (choice === null) return;

    setBusyId(`dl:${resolvedItem.id}`);
    try {
      await api.downloadCloudFile({
        itemId: resolvedItem.id,
        fileId: firstFile ? firstFile.id : null,
        fileName: targetName,
        kind: resolvedItem.kind,
        zip: firstFile === null,
        accountId: resolvedItem.account_id,
        saveDir: choice.dir,
        fetchSubtitles: choice.fetchSubtitles,
        relativePath: firstFile ? firstFile.name : null,
        rootFolder: resolvedItem.name,
        expectedMd5: firstFile ? firstFile.md5 ?? null : null,
      });
      onNotify("success", t("toast.downloadStartedPlain"), firstFile?.short_name ?? resolvedItem.name);
      onDownloadStarted();
    } catch (err) {
      onNotify("error", t("toast.startDownloadFailed"), String(err));
    } finally {
      setBusyId(null);
    }
  };

  const isVideoFileName = (name: string) =>
    /\.(mkv|mp4|avi|mov|m4v|webm|ts|m2ts|wmv|flv)$/i.test(name);

  const handleQuickPlay = async (item: CloudItem) => {
    setBusyId(`play:${item.id}`);
    try {
      let current = item;
      if (current.files.length === 0) {
        current = await api
          .getCloudItemDetails(item.id, item.kind, item.account_id)
          .catch(() => item);
      }
      const videos = current.files
        .filter((f) => isVideoFileName(f.short_name) && !isTorrentJunkFile(f.short_name, f.size))
        .sort((a, b) => b.size - a.size);
      const chosen = videos[0] ?? current.files[0] ?? null;
      const playTitle = chosen?.short_name || current.name;

      const urlPromise = api.getCloudDownloadLink(
        current.id,
        chosen ? chosen.id : null,
        current.kind,
        false,
        current.account_id
      );
      const subsPromise =
        !isAndroid && autoFetchSubtitles
          ? api.prepareStreamSubtitles(playTitle).catch(() => [] as string[])
          : Promise.resolve([] as string[]);

      const [url, subs] = await Promise.all([urlPromise, subsPromise]);
      const player = await api.streamUrl(url, subs, playTitle);
      onNotify(
        "info",
        t("toast.playingIn", { player }),
        subs.length > 0
          ? `${playTitle} (+${formatPlural(lang, subs.length, COUNT_SUBTITLES)})`
          : playTitle
      );
    } catch (err) {
      onNotify("error", t("toast.playbackFailed"), String(err));
    } finally {
      setBusyId(null);
    }
  };

  if (!activeAccount) {
    return (
      <div className="h-full flex flex-col items-center justify-center p-8 text-center">
        <div className="flex h-14 w-14 items-center justify-center rounded-2xl bg-amber-500/10 border border-amber-500/25 mb-4">
          <Cloud className="h-7 w-7 text-amber-400" />
        </div>
        <h2 className="text-base font-semibold text-white">
          {t("cloud.noAccountTitle")}
        </h2>
        <p className="mt-1.5 max-w-md text-xs text-slate-400">
          {t("cloud.noAccountDesc")}
        </p>
        <button
          onClick={onGoToSettings}
          className="db-press mt-5 rounded-xl bg-indigo-600 hover:bg-indigo-500 px-5 py-2.5 text-xs font-semibold text-white cursor-pointer"
        >
          {t("cloud.connectButton")}
        </button>
      </div>
    );
  }

  return (
    <div className="flex flex-col h-full overflow-hidden">
      {/* Header */}
      <div className="shrink-0 border-b border-white/[0.07] bg-[#0e121b] px-3.5 md:px-5 py-3.5 md:py-4 space-y-3">
        <div className="flex flex-wrap items-center justify-between gap-2.5">
          <div className="flex flex-wrap items-center gap-2 min-w-0">
            <h2 className="text-sm md:text-base font-semibold text-white">{t("cloud.title")}</h2>
            <span
              className={`rounded-md border px-2 py-0.5 text-[11px] font-semibold truncate max-w-[200px] ${providerAccent(
                activeAccount.provider
              )}`}
            >
              {activeAccount.provider_name} · {activeAccount.label}
            </span>
          </div>

          <div className="flex items-center gap-2">
            <button
              onClick={onOpenQuickAdd}
              className="db-press min-h-[38px] md:min-h-0 inline-flex items-center gap-1.5 rounded-lg bg-indigo-600 hover:bg-indigo-500 px-3 py-1.5 text-xs font-semibold text-white cursor-pointer"
            >
              <Plus className="h-3.5 w-3.5" />
              <span className="hidden sm:inline">{t("cloud.addMagnetFile")}</span>
              <span className="sm:hidden">{t("common.add")}</span>
            </button>
            <button
              onClick={onRefresh}
              disabled={loading}
              className="db-press min-h-[38px] md:min-h-0 inline-flex items-center gap-1.5 rounded-lg border border-white/[0.08] bg-white/[0.03] hover:bg-white/[0.07] px-3 py-1.5 text-xs font-medium text-slate-200 disabled:opacity-50 cursor-pointer"
            >
              <RefreshCw className={`h-3.5 w-3.5 ${loading ? "animate-spin" : ""}`} />
              <span className="hidden sm:inline">{t("common.refresh")}</span>
            </button>
          </div>
        </div>

        <div className="flex flex-col sm:flex-row sm:flex-wrap sm:items-center sm:justify-between gap-2">
          <div className="flex items-center gap-1 overflow-x-auto no-scrollbar max-w-full">
            {[
              { id: "all" as const, label: t("cloud.tab.all", { count: items.length }) },
              {
                id: "ready" as const,
                label: t("cloud.tab.ready", {
                  count: items.filter((i) => i.download_ready).length,
                }),
              },
              {
                id: "active" as const,
                label: t("cloud.tab.active", {
                  count: items.filter((i) =>
                    ["downloading", "queued", "uploading"].includes(i.status)
                  ).length,
                }),
              },
              {
                id: "webdl" as const,
                label: t("cloud.tab.web", {
                  count: items.filter((i) => i.kind === "web_download").length,
                }),
              },
            ].map((tab) => (
              <button
                key={tab.id}
                onClick={() => setFilter(tab.id)}
                className={`min-h-[34px] md:min-h-0 rounded-lg px-2.5 py-1 text-xs font-medium transition-colors cursor-pointer shrink-0 ${
                  filter === tab.id
                    ? "bg-indigo-500/20 text-indigo-300 border border-indigo-500/35"
                    : "text-slate-400 hover:text-slate-200 hover:bg-white/[0.04] border border-transparent"
                }`}
              >
                {tab.label}
              </button>
            ))}
          </div>

          <div className="flex items-center gap-2">
            {filtered.length > 0 && (
              <button
                type="button"
                onClick={toggleSelectAllFiltered}
                className="min-h-[36px] md:min-h-0 inline-flex items-center gap-1.5 rounded-lg border border-white/[0.08] bg-white/[0.03] hover:bg-white/[0.07] px-2.5 py-1.5 text-xs text-slate-300 cursor-pointer shrink-0"
              >
                {allFilteredSelected ? (
                  <CheckSquare className="h-3.5 w-3.5 text-indigo-400" />
                ) : (
                  <Square className="h-3.5 w-3.5 text-slate-400" />
                )}
                <span>{allFilteredSelected ? t("common.unselect") : t("common.selectAll")}</span>
              </button>
            )}
            <div className="relative flex-1 sm:flex-initial">
              <Search className="pointer-events-none absolute start-2.5 top-1/2 -translate-y-1/2 h-3.5 w-3.5 text-slate-500" />
              <input
                type="text"
                data-filter-input="true"
                value={search}
                onChange={(e) => setSearch(e.target.value)}
                placeholder={t("cloud.filterPlaceholder")}
                className="w-full sm:w-52 min-h-[36px] md:min-h-0 rounded-lg border border-white/[0.08] bg-[#0b0e14] ps-8 pe-3 py-1.5 text-xs text-slate-200 placeholder:text-slate-500 focus:border-indigo-500 focus:outline-none"
              />
            </div>
          </div>
        </div>

        {/* Bulk Action Bar (Download Selected + Delete Selected) */}
        {selectedItems.length > 0 && (
          <div className="db-banner-enter flex flex-wrap items-center justify-between gap-2 rounded-xl border border-[#E78A4E]/35 bg-[#E78A4E]/10 px-3.5 py-2 text-xs">
            <div className="text-[#EAE0CC] font-medium tabular-nums">
              {t("cloud.selectedSummary", {
                items: formatPlural(lang, selectedItems.length, COUNT_ITEMS),
                size: formatBytes(selectedBytes),
              })}
            </div>
            <div className="flex flex-wrap items-center gap-2">
              <button
                type="button"
                onClick={() => {
                  setSelectedKeys(new Set());
                  setConfirmBulkDelete(false);
                }}
                disabled={bulkDeleting || bulkDownloading !== null}
                className="inline-flex items-center gap-1 rounded-lg border border-white/[0.1] bg-white/[0.04] hover:bg-white/[0.08] px-2.5 py-1 text-xs text-slate-200 cursor-pointer disabled:opacity-50"
              >
                <X className="h-3 w-3" />
                <span>{t("common.clear")}</span>
              </button>
              {readySelectedItems.length > 0 && (
                <>
                  <button
                    type="button"
                    onClick={() => handleBulkDownload(false)}
                    disabled={bulkDeleting || bulkDownloading !== null}
                    className="db-press inline-flex items-center gap-1.5 rounded-lg bg-emerald-600 hover:bg-emerald-500 px-3 py-1 text-xs font-semibold text-white cursor-pointer disabled:opacity-50"
                  >
                    {bulkDownloading?.mode === "files" ? (
                      <Loader2 className="h-3.5 w-3.5 animate-spin" />
                    ) : (
                      <Download className="h-3.5 w-3.5" />
                    )}
                    <span>
                      {bulkDownloading?.mode === "files"
                        ? t("cloud.queueing", {
                            done: bulkDownloading.done,
                            total: bulkDownloading.total,
                          })
                        : t("cloud.downloadSelected", { count: readySelectedItems.length })}
                    </span>
                  </button>
                  <button
                    type="button"
                    onClick={() => handleBulkDownload(true)}
                    disabled={bulkDeleting || bulkDownloading !== null}
                    title={t("bulk.separateZipsTitle")}
                    className="db-press inline-flex items-center gap-1.5 rounded-lg border border-[#E78A4E]/50 bg-[#E78A4E]/15 hover:bg-[#E78A4E]/25 px-3 py-1 text-xs font-semibold text-[#EAE0CC] cursor-pointer disabled:opacity-50"
                  >
                    {bulkDownloading?.mode === "zip" ? (
                      <Loader2 className="h-3.5 w-3.5 animate-spin text-[#E78A4E]" />
                    ) : (
                      <FileArchive className="h-3.5 w-3.5 text-[#E78A4E]" />
                    )}
                    <span>
                      {bulkDownloading?.mode === "zip"
                        ? t("cloud.queueing", {
                            done: bulkDownloading.done,
                            total: bulkDownloading.total,
                          })
                        : t("bulk.separateZips", { count: readySelectedItems.length })}
                    </span>
                  </button>
                </>
              )}
              <button
                type="button"
                onClick={handleBulkDelete}
                disabled={bulkDeleting || bulkDownloading !== null}
                className={`inline-flex items-center gap-1.5 rounded-lg px-3 py-1 text-xs font-semibold text-white cursor-pointer disabled:opacity-50 ${
                  confirmBulkDelete
                    ? "bg-rose-600 hover:bg-rose-500 ring-2 ring-rose-400/50"
                    : "bg-rose-600/80 hover:bg-rose-600"
                }`}
              >
                {bulkDeleting ? (
                  <Loader2 className="h-3.5 w-3.5 animate-spin" />
                ) : (
                  <Trash2 className="h-3.5 w-3.5" />
                )}
                <span>
                  {bulkDeleting
                    ? t("cloud.deleting")
                    : confirmBulkDelete
                    ? t("cloud.confirmDelete", { count: selectedItems.length })
                    : t("cloud.deleteSelected", { count: selectedItems.length })}
                </span>
              </button>
            </div>
          </div>
        )}
      </div>

      {/* Cloud Items List */}
      <div className="flex-1 overflow-y-auto p-3.5 md:p-5 space-y-2.5">
        {loading && items.length === 0 ? (
          <div className="db-view-enter h-full flex items-center justify-center">
            <BrandLoader size={48} label={t("cloud.loading")} />
          </div>
        ) : filtered.length === 0 ? (
          <div className="h-full flex flex-col items-center justify-center text-xs text-slate-500 gap-2">
            <Cloud className="h-8 w-8 text-slate-700" />
            <p>{t("cloud.empty")}</p>
          </div>
        ) : (
          <>
          {visibleFiltered.map((item) => {
            const isSelected = selectedKeys.has(itemKey(item));
            return (
            <div
              key={`${item.kind}:${item.id}`}
              className={`touch-card rounded-xl border px-3.5 md:px-4 py-3 md:py-3.5 transition-colors ${
                isSelected
                  ? "border-indigo-500/45 bg-indigo-500/[0.08]"
                  : "border-white/[0.07] bg-[#111622] hover:border-white/[0.13]"
              }`}
            >
              <div className="flex flex-col sm:flex-row sm:items-start sm:justify-between gap-2.5 sm:gap-3">
                <div className="flex items-start gap-2.5 min-w-0 flex-1 w-full">
                  <button
                    type="button"
                    onClick={() => toggleSelectItem(item)}
                    title={t("cloud.selectForBulk")}
                    className="mt-0.5 shrink-0 text-slate-500 hover:text-indigo-300 cursor-pointer"
                  >
                    {isSelected ? (
                      <CheckSquare className="h-4 w-4 text-indigo-400" />
                    ) : (
                      <Square className="h-4 w-4" />
                    )}
                  </button>
                  <div className="min-w-0 flex-1">
                  <div className="flex items-center gap-2">
                    {item.kind === "web_download" && (
                      <Globe className="h-3.5 w-3.5 text-cyan-400 shrink-0" />
                    )}
                    <h3
                      dir="auto"
                      className="text-sm font-medium text-white truncate"
                      title={item.name}
                    >
                      {item.name}
                    </h3>
                  </div>

                  <div className="mt-1.5 flex flex-wrap items-center gap-2.5 text-[11px] text-slate-400 tabular-nums">
                    {statusBadge(item.status, item.raw_status, t)}
                    <span dir="ltr">{formatBytes(item.size)}</span>
                    {item.files.length > 0 && (
                      <span>{formatPlural(lang, item.files.length, COUNT_FILES)}</span>
                    )}
                    {item.download_speed > 0 && (
                      <span dir="ltr" className="text-indigo-300 font-medium">
                        ↓ {formatSpeed(item.download_speed, speedUnit)}
                      </span>
                    )}
                    {item.seeds > 0 && (
                      <span className="text-emerald-400">
                        {formatPlural(lang, item.seeds, COUNT_SEEDS)}
                      </span>
                    )}
                    {item.created_at && (
                      <span className="text-slate-500">
                        {formatRelativeDate(item.created_at)}
                      </span>
                    )}
                  </div>
                  </div>
                </div>

                {/* Action buttons */}
                <div className="flex flex-wrap items-center gap-1.5 shrink-0 ps-6 sm:ps-0">
                  {item.download_ready &&
                    (() => {
                      const isSingleZip =
                        Boolean(onInspectZip) &&
                        ((item.files.length === 1 && /\.zip$/i.test(item.files[0].short_name)) ||
                          (item.files.length === 0 && /\.zip$/i.test(item.name)));
                      const canPlay =
                        !isSingleZip &&
                        (item.files.length === 0 ||
                          item.files.some(
                            (f) => isVideoFileName(f.short_name) || isVideoFileName(f.name)
                          ));
                      return (
                        <>
                          {isSingleZip && onInspectZip ? (
                            <button
                              type="button"
                              onClick={() =>
                                onInspectZip({
                                  mode: "cloud",
                                  itemId: item.id,
                                  fileId: item.files[0]?.id ?? null,
                                  kind: item.kind,
                                  zip: false,
                                  accountId: item.account_id,
                                  title: item.files[0]?.short_name ?? item.name,
                                })
                              }
                              title={t("cloud.browseZipTitle")}
                              className="db-press min-h-[36px] md:min-h-0 inline-flex items-center gap-1.5 rounded-lg border border-white/[0.1] bg-white/[0.04] hover:bg-white/[0.09] px-2.5 py-1.5 text-xs font-medium text-slate-200 cursor-pointer"
                            >
                              <FileArchive className="h-3.5 w-3.5 text-[#D4BE98]" />
                              <span>{t("cloud.browseZip")}</span>
                            </button>
                          ) : canPlay ? (
                            <button
                              onClick={() => handleQuickPlay(item)}
                              disabled={busyId !== null}
                              title={
                                isAndroid
                                  ? t("cloud.playMobileTitle")
                                  : t("cloud.playDesktopTitle")
                              }
                              className="db-press min-h-[36px] md:min-h-0 inline-flex items-center gap-1.5 rounded-lg border border-cyan-500/40 bg-cyan-500/15 hover:bg-cyan-500/25 px-2.5 py-1.5 text-xs font-semibold text-cyan-200 disabled:opacity-50 cursor-pointer"
                            >
                              {busyId === `play:${item.id}` ? (
                                <Loader2 className="h-3.5 w-3.5 animate-spin" />
                              ) : (
                                <Play className="h-3.5 w-3.5" />
                              )}
                              <span>{t("common.play")}</span>
                            </button>
                          ) : null}

                          <button
                            onClick={() => handleQuickDownload(item)}
                            disabled={busyId !== null}
                            className="db-press inline-flex items-center gap-1.5 rounded-lg bg-emerald-600 hover:bg-emerald-500 px-3 py-1.5 text-xs font-semibold text-white disabled:opacity-50 cursor-pointer"
                          >
                            {busyId === `dl:${item.id}` ? (
                              <Loader2 className="h-3.5 w-3.5 animate-spin" />
                            ) : (
                              <Download className="h-3.5 w-3.5" />
                            )}
                            <span>{t("common.download")}</span>
                          </button>

                          <button
                            onClick={() => onOpenFiles(item)}
                            className="inline-flex items-center gap-1.5 rounded-lg border border-white/[0.09] bg-white/[0.04] hover:bg-white/[0.09] px-2.5 py-1.5 text-xs font-medium text-slate-200 cursor-pointer"
                          >
                            <FolderOpen className="h-3.5 w-3.5 text-indigo-300" />
                            <span>{t("common.files")}</span>
                          </button>
                        </>
                      );
                    })()}

                  {item.provider === "tor_box" && item.kind === "torrent" && (
                    <>
                      {item.status === "paused" ? (
                        <button
                          onClick={() => handleControl(item, "resume")}
                          disabled={busyId !== null}
                          title={t("cloud.resumeTorrent")}
                          className="rounded-lg p-1.5 text-slate-400 hover:text-emerald-300 hover:bg-white/[0.06] cursor-pointer"
                        >
                          <Play className="h-3.5 w-3.5" />
                        </button>
                      ) : !item.download_ready ? (
                        <button
                          onClick={() => handleControl(item, "pause")}
                          disabled={busyId !== null}
                          title={t("cloud.pauseTorrent")}
                          className="rounded-lg p-1.5 text-slate-400 hover:text-amber-300 hover:bg-white/[0.06] cursor-pointer"
                        >
                          <Pause className="h-3.5 w-3.5" />
                        </button>
                      ) : null}
                    </>
                  )}

                  <button
                    onClick={() => handleControl(item, "delete")}
                    disabled={busyId !== null}
                    title={t("cloud.deleteFromCloud")}
                    className="rounded-lg p-1.5 text-slate-500 hover:text-rose-400 hover:bg-rose-500/10 cursor-pointer"
                  >
                    {busyId === `delete:${item.id}` ? (
                      <Loader2 className="h-3.5 w-3.5 animate-spin" />
                    ) : (
                      <Trash2 className="h-3.5 w-3.5" />
                    )}
                  </button>
                </div>
              </div>

              {/* Cloud Progress Bar (when not 100% ready) */}
              {!item.download_ready && (
                <div className="mt-3 flex items-center gap-3">
                  <div className="flex-1 h-1.5 rounded-full bg-white/[0.07] overflow-hidden">
                    <div
                      className="h-full w-full ltr:origin-left rtl:origin-right rounded-full bg-[#E78A4E] transition-transform duration-300"
                      style={{
                        transform: `scaleX(${Math.max(0.02, Math.min(1, item.progress / 100))})`,
                      }}
                    />
                  </div>
                  <span className="text-[11px] font-medium text-slate-300 tabular-nums w-12 text-end">
                    <span dir="ltr">{item.progress.toFixed(1)}%</span>
                  </span>
                </div>
              )}
            </div>
            );
          })}
          {filtered.length > visibleFiltered.length && (
            <div className="flex items-center justify-center py-3">
              <button
                type="button"
                onClick={() => setVisibleCount((c) => c + CLOUD_PAGE_SIZE)}
                className="db-press min-h-[44px] rounded-xl border border-indigo-500/40 bg-indigo-500/15 px-4 py-2 text-xs font-semibold text-indigo-200 cursor-pointer"
              >
                {t("common.loadMore", {
                  shown: visibleFiltered.length,
                  total: filtered.length,
                })}
              </button>
            </div>
          )}
          </>
        )}
      </div>
    </div>
  );
});
