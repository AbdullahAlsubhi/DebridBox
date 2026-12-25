import { useEffect, useMemo, useState } from "react";
import {
  CheckSquare,
  Copy,
  Download,
  Eye,
  FileArchive,
  Film,
  FolderOpen,
  FolderPlus,
  Loader2,
  Play,
  Square,
  X,
} from "lucide-react";
import type { CloudFile, CloudItem } from "../types";
import type { RemoteZipTarget } from "./RemoteZipModal";
import type { VideoPreviewTarget } from "./VideoPreviewPlayer";
import { BrandLoader } from "./BrandMark";
import { api } from "../lib/api";
import { COUNT_FILES, COUNT_SUBTITLES, formatPlural, useI18n } from "../lib/i18n";
import {
  formatBytes,
  isTorrentJunkFile,
  joinFolderPath,
  sanitizeFolderName,
} from "../lib/format";

function pickDefaultSelectedIds(files: CloudFile[]): Set<string> {
  const real = files.filter(
    (f) => !isTorrentJunkFile(f.short_name, f.size) && !isTorrentJunkFile(f.name, f.size)
  );
  const chosen = real.length > 0 ? real : files;
  return new Set(chosen.map((f) => f.id));
}

interface FilePickerModalProps {
  item: CloudItem | null;
  initialSaveDir: string | null;
  defaultDir: string;
  recentDirs: string[];
  defaultCreateSubfolder: boolean;
  autoFetchSubtitles?: boolean;
  isAndroid?: boolean;
  onSaveDirUsed: (dir: string) => void;
  onPreview?: (target: VideoPreviewTarget) => void;
  onInspectZip?: (target: RemoteZipTarget) => void;
  onClose: () => void;
  onDownloadsStarted: (count: number) => void;
  onNotify: (type: "success" | "error" | "info", title: string, detail?: string) => void;
}

export function FilePickerModal({
  item,
  initialSaveDir,
  defaultDir,
  recentDirs,
  defaultCreateSubfolder,
  autoFetchSubtitles = true,
  isAndroid = false,
  onSaveDirUsed,
  onPreview,
  onInspectZip,
  onClose,
  onDownloadsStarted,
  onNotify,
}: FilePickerModalProps) {
  const { t, lang } = useI18n();
  const [detailedItem, setDetailedItem] = useState<CloudItem | null>(item);
  const [loading, setLoading] = useState(false);
  const [selectedIds, setSelectedIds] = useState<Set<string>>(new Set());
  const [busyId, setBusyId] = useState<string | null>(null);
  const [filter, setFilter] = useState("");
  const [saveDir, setSaveDir] = useState<string>(initialSaveDir || recentDirs[0] || defaultDir);
  const [createSubfolder, setCreateSubfolder] = useState<boolean>(defaultCreateSubfolder);
  const [subfolderName, setSubfolderName] = useState<string>("");

  const uniqueDirs = useMemo(
    () =>
      Array.from(
        new Set([saveDir, defaultDir, ...recentDirs].filter((p) => p && p.trim().length > 0))
      ),
    [saveDir, defaultDir, recentDirs]
  );

  useEffect(() => {
    if (item) {
      setSaveDir(initialSaveDir || recentDirs[0] || defaultDir);
      setCreateSubfolder(defaultCreateSubfolder);
      setSubfolderName(sanitizeFolderName(item.name));
    }
  }, [item, initialSaveDir, defaultDir, defaultCreateSubfolder]);

  useEffect(() => {
    if (!item) {
      setDetailedItem(null);
      return;
    }
    setDetailedItem(item);
    setFilter("");

    // Select real content files by default (auto-skipping YTS/RARBG promo junk .txt/.jpg/.nfo)
    if (item.files.length > 0) {
      setSelectedIds(pickDefaultSelectedIds(item.files));
    } else {
      setSelectedIds(new Set());
    }

    let cancelled = false;
    setLoading(true);
    api
      .getCloudItemDetails(item.id, item.kind, item.account_id)
      .then((fresh) => {
        if (!cancelled) {
          setDetailedItem(fresh);
          setSelectedIds(pickDefaultSelectedIds(fresh.files));
        }
      })
      .catch(() => {
        // Keep initial item data if refresh fails
      })
      .finally(() => {
        if (!cancelled) setLoading(false);
      });

    return () => {
      cancelled = true;
    };
  }, [item]);

  const current = detailedItem ?? item;

  const filteredFiles = useMemo(() => {
    if (!current) return [];
    const q = filter.trim().toLowerCase();
    const list = q
      ? current.files.filter(
          (f) =>
            f.short_name.toLowerCase().includes(q) ||
            f.name.toLowerCase().includes(q)
        )
      : current.files;
    return [...list].sort((a, b) => b.size - a.size);
  }, [current, filter]);

  if (!current) return null;

  const toggleFile = (id: string) => {
    setSelectedIds((prev) => {
      const next = new Set(prev);
      if (next.has(id)) next.delete(id);
      else next.add(id);
      return next;
    });
  };

  const toggleAll = () => {
    if (selectedIds.size === filteredFiles.length) {
      setSelectedIds(new Set());
    } else {
      setSelectedIds(new Set(filteredFiles.map((f) => f.id)));
    }
  };

  const handleDownloadSingle = async (file: CloudFile) => {
    setBusyId(file.id);
    try {
      const targetDir = saveDir.trim() || defaultDir;
      await api.downloadCloudFile({
        itemId: current.id,
        fileId: file.id,
        fileName: file.short_name,
        kind: current.kind,
        zip: false,
        accountId: current.account_id,
        saveDir: targetDir,
        relativePath: file.name,
        rootFolder: current.name,
        expectedMd5: file.md5 ?? null,
      });
      onSaveDirUsed(targetDir);
      onNotify("success", t("toast.downloadStartedPlain"), file.short_name);
      onDownloadsStarted(1);
    } catch (e) {
      onNotify("error", t("toast.downloadFailed"), String(e));
    } finally {
      setBusyId(null);
    }
  };

  const handleDownloadSelected = async () => {
    const chosen = current.files.filter((f) => selectedIds.has(f.id));
    if (chosen.length === 0) return;
    const parentDir = saveDir.trim() || defaultDir;
    const useSub = createSubfolder && chosen.length >= 2;
    const targetDir = useSub
      ? joinFolderPath(parentDir, subfolderName || current.name)
      : parentDir;

    setBusyId("__batch__");
    let started = 0;
    for (const file of chosen) {
      try {
        await api.downloadCloudFile({
          itemId: current.id,
          fileId: file.id,
          fileName: file.short_name,
          kind: current.kind,
          zip: false,
          accountId: current.account_id,
          saveDir: targetDir,
          relativePath: file.name,
          rootFolder: current.name,
          expectedMd5: file.md5 ?? null,
        });
        started++;
      } catch (e) {
        onNotify("error", t("toast.failedItem", { name: file.short_name }), String(e));
      }
    }
    setBusyId(null);
    if (started > 0) {
      onSaveDirUsed(parentDir);
      onNotify(
        "success",
        t("filePicker.queued", { files: formatPlural(lang, started, COUNT_FILES) }),
        t("toast.savingTo", { dir: targetDir })
      );
      onDownloadsStarted(started);
      onClose();
    }
  };

  const handleDownloadSelectedAsZip = async () => {
    const chosen = current.files.filter((f) => selectedIds.has(f.id));
    if (chosen.length === 0) return;
    const targetDir = saveDir.trim() || defaultDir;
    const baseName = (subfolderName || current.name).trim();
    const zipName = /\.zip$/i.test(baseName) ? baseName : `${baseName}.zip`;
    setBusyId("__batch_zip__");
    try {
      await api.downloadCloudFile({
        itemId: current.id,
        fileId: chosen.length === 1 ? chosen[0].id : null,
        fileName: chosen.length === 1 ? chosen[0].short_name : zipName,
        kind: current.kind,
        zip: chosen.length > 1,
        selectedFileIds: chosen.length > 1 ? chosen.map((f) => f.id) : null,
        accountId: current.account_id,
        saveDir: targetDir,
        relativePath: chosen.length === 1 ? chosen[0].name : null,
        rootFolder: current.name,
        expectedMd5: chosen.length === 1 ? chosen[0].md5 ?? null : null,
      });
      onSaveDirUsed(targetDir);
      onNotify(
        "success",
        t("toast.zipDownloadStarted"),
        chosen.length === 1 ? chosen[0].short_name : zipName
      );
      onDownloadsStarted(1);
      onClose();
    } catch (e) {
      onNotify("error", t("toast.zipDownloadFailed"), String(e));
    } finally {
      setBusyId(null);
    }
  };

  const handleDownloadZip = async () => {
    const targetDir = saveDir.trim() || defaultDir;
    setBusyId("__zip__");
    try {
      await api.downloadCloudFile({
        itemId: current.id,
        fileId: null,
        fileName: `${current.name}.zip`,
        kind: current.kind,
        zip: true,
        accountId: current.account_id,
        saveDir: targetDir,
      });
      onSaveDirUsed(targetDir);
      onNotify("success", t("toast.zipDownloadStarted"), `${current.name}.zip`);
      onDownloadsStarted(1);
      onClose();
    } catch (e) {
      onNotify("error", t("toast.zipDownloadFailed"), String(e));
    } finally {
      setBusyId(null);
    }
  };

  const handleStream = async (file: CloudFile) => {
    setBusyId(`stream:${file.id}`);
    try {
      const urlPromise = api.getCloudDownloadLink(
        current.id,
        file.id,
        current.kind,
        false,
        current.account_id
      );
      const isVid = /\.(mkv|mp4|avi|mov|m4v|webm|ts|m2ts|wmv|flv)$/i.test(file.short_name);
      const subsPromise =
        !isAndroid && autoFetchSubtitles && isVid
          ? api.prepareStreamSubtitles(file.short_name).catch(() => [] as string[])
          : Promise.resolve([] as string[]);
      const [url, subs] = await Promise.all([urlPromise, subsPromise]);
      const player = await api.streamUrl(url, subs, file.short_name);
      onNotify(
        "info",
        t("toast.playingIn", { player }),
        subs.length > 0
          ? `${file.short_name} (+${formatPlural(lang, subs.length, COUNT_SUBTITLES)})`
          : file.short_name
      );
    } catch (e) {
      onNotify("error", t("toast.streamFailed"), String(e));
    } finally {
      setBusyId(null);
    }
  };

  const handlePreview = async (file: CloudFile) => {
    if (!onPreview) return;
    setBusyId(`preview:${file.id}`);
    try {
      const url = await api.getCloudDownloadLink(
        current.id,
        file.id,
        current.kind,
        false,
        current.account_id
      );
      onPreview({ url, title: file.short_name });
    } catch (e) {
      onNotify("error", t("toast.previewFailed"), String(e));
    } finally {
      setBusyId(null);
    }
  };

  const handleCopyLink = async (file: CloudFile) => {
    setBusyId(`copy:${file.id}`);
    try {
      const url = await api.getCloudDownloadLink(
        current.id,
        file.id,
        current.kind,
        false,
        current.account_id
      );
      await api.copyText(url);
      onNotify("success", t("toast.directLinkCopied"), file.short_name);
    } catch (e) {
      onNotify("error", t("toast.fetchLinkFailed"), String(e));
    } finally {
      setBusyId(null);
    }
  };

  const selectedBytes = current.files
    .filter((f) => selectedIds.has(f.id))
    .reduce((acc, f) => acc + f.size, 0);

  return (
    <div
      className="db-backdrop-enter fixed inset-0 z-50 flex items-end sm:items-center justify-center bg-black/80 md:backdrop-blur-sm p-2 sm:p-4"
      onClick={() => {
        if (busyId === null) onClose();
      }}
    >
      <div
        role="dialog"
        aria-modal="true"
        aria-label={current.name}
        onClick={(e) => e.stopPropagation()}
        className="db-modal-enter w-full max-w-3xl max-h-[88vh] flex flex-col rounded-2xl border border-white/[0.1] bg-[#111622] shadow-2xl overflow-hidden"
      >
        {/* Header */}
        <div className="flex items-start justify-between gap-4 px-5 py-4 border-b border-white/[0.07]">
          <div className="min-w-0">
            <h2 dir="auto" className="text-sm font-semibold text-white truncate">
              {current.name}
            </h2>
            <p className="text-xs text-slate-400 mt-0.5 tabular-nums">
              {t("filePicker.meta", {
                files: formatPlural(lang, current.files.length, COUNT_FILES),
                size: formatBytes(current.size),
              })}
            </p>
          </div>
          <button
            onClick={onClose}
            aria-label={t("common.close")}
            className="rounded-lg p-1.5 text-slate-400 hover:text-white hover:bg-white/[0.06] cursor-pointer"
          >
            <X className="h-4 w-4" />
          </button>
        </div>

        {/* Toolbar */}
        <div className="flex flex-wrap items-center gap-2 px-5 py-3 border-b border-white/[0.06] bg-[#0d111a]">
          <button
            onClick={toggleAll}
            className="inline-flex items-center gap-1.5 rounded-lg border border-white/[0.08] bg-white/[0.03] hover:bg-white/[0.07] px-2.5 py-1.5 text-xs text-slate-200 cursor-pointer"
          >
            {selectedIds.size === filteredFiles.length && filteredFiles.length > 0 ? (
              <CheckSquare className="h-3.5 w-3.5 text-indigo-400" />
            ) : (
              <Square className="h-3.5 w-3.5 text-slate-400" />
            )}
            <span>
              {selectedIds.size === filteredFiles.length
                ? t("common.deselectAll")
                : t("common.selectAll")}
            </span>
          </button>

          <input
            type="text"
            value={filter}
            onChange={(e) => setFilter(e.target.value)}
            placeholder={t("filePicker.filterPlaceholder")}
            className="flex-1 min-w-[180px] rounded-lg border border-white/[0.08] bg-[#141a27] px-3 py-1.5 text-xs text-slate-100 placeholder:text-slate-500 focus:border-indigo-500 focus:outline-none"
          />

          {(current.files.length > 1 ||
            current.provider === "tor_box" ||
            current.provider === "premiumize") && (
            <div className="flex items-center gap-1.5">
              {onInspectZip &&
                current.files.length > 0 &&
                (current.provider === "tor_box" || current.provider === "premiumize") && (
                <button
                  type="button"
                  onClick={() =>
                    onInspectZip({
                      mode: "cloud",
                      itemId: current.id,
                      fileId: null,
                      kind: current.kind,
                      zip: true,
                      accountId: current.account_id,
                      title: `${current.name}.zip`,
                    })
                  }
                  disabled={busyId !== null}
                  title={t("filePicker.browseZipTitle")}
                  className="inline-flex items-center gap-1.5 rounded-lg border border-white/[0.1] bg-white/[0.04] hover:bg-white/[0.08] px-2.5 py-1.5 text-xs font-medium text-slate-200 disabled:opacity-50 cursor-pointer"
                >
                  <FileArchive className="h-3.5 w-3.5 text-[#D4BE98]" />
                  <span className="hidden sm:inline">{t("cloud.browseZip")}</span>
                </button>
              )}
              <button
                type="button"
                onClick={handleDownloadZip}
                disabled={busyId !== null}
                title={t("filePicker.downloadZipTitle")}
                className="inline-flex items-center gap-1.5 rounded-lg border border-white/[0.1] bg-white/[0.04] hover:bg-white/[0.08] px-3 py-1.5 text-xs font-medium text-slate-200 disabled:opacity-50 cursor-pointer"
              >
                {busyId === "__zip__" ? (
                  <Loader2 className="h-3.5 w-3.5 animate-spin" />
                ) : (
                  <FileArchive className="h-3.5 w-3.5 text-amber-400" />
                )}
                <span>{t("filePicker.downloadZip")}</span>
              </button>
            </div>
          )}
        </div>

        {/* File List */}
        <div className="flex-1 overflow-y-auto divide-y divide-white/[0.05]">
          {loading && current.files.length === 0 ? (
            <div className="flex items-center justify-center py-12">
              <BrandLoader size={44} label={t("filePicker.loading")} />
            </div>
          ) : filteredFiles.length === 0 ? (
            <div className="py-12 text-center text-xs text-slate-500">
              {t("filePicker.empty")}
            </div>
          ) : (
            filteredFiles.map((file) => {
              const checked = selectedIds.has(file.id);
              const isVideo = /\.(mkv|mp4|avi|mov|webm|m4v)$/i.test(file.short_name);
              const isZip = /\.zip$/i.test(file.short_name);
              const isJunk =
                isTorrentJunkFile(file.short_name, file.size) ||
                isTorrentJunkFile(file.name, file.size);
              return (
                <div
                  key={file.id}
                  className={`flex items-center gap-2.5 sm:gap-3 px-3.5 sm:px-5 py-2.5 hover:bg-white/[0.03] transition-colors ${
                    isJunk ? "opacity-65" : ""
                  }`}
                >
                  <button
                    onClick={() => toggleFile(file.id)}
                    className="shrink-0 text-slate-400 hover:text-indigo-300 cursor-pointer"
                  >
                    {checked ? (
                      <CheckSquare className="h-4 w-4 text-indigo-400" />
                    ) : (
                      <Square className="h-4 w-4" />
                    )}
                  </button>
                  <div className="min-w-0 flex-1">
                    <div className="flex items-center gap-1.5">
                      {isVideo && <Film className="h-3.5 w-3.5 text-cyan-400 shrink-0" />}
                      <span dir="auto" className="text-xs font-medium text-slate-200 truncate">
                        {file.short_name}
                      </span>
                      {isJunk && (
                        <span className="rounded bg-white/[0.06] border border-white/[0.08] px-1.5 py-0.5 text-[9px] font-medium text-slate-400 shrink-0">
                          {t("filePicker.promoInfo")}
                        </span>
                      )}
                    </div>
                    <div className="flex items-center gap-2 text-[11px] text-slate-500">
                      <span dir="ltr" className="sm:hidden text-slate-400 tabular-nums shrink-0">
                        {file.size > 0 ? formatBytes(file.size) : "—"}
                      </span>
                      {file.name !== file.short_name && (
                        <span dir="auto" className="truncate">{file.name}</span>
                      )}
                    </div>
                  </div>
                  <div className="hidden sm:block text-xs text-slate-400 tabular-nums shrink-0 w-20 text-end">
                    <span dir="ltr">{file.size > 0 ? formatBytes(file.size) : "—"}</span>
                  </div>
                  <div className="flex items-center gap-1 shrink-0">
                    {isZip && onInspectZip && (
                      <button
                        type="button"
                        onClick={() =>
                          onInspectZip({
                            mode: "cloud",
                            itemId: current.id,
                            fileId: file.id,
                            kind: current.kind,
                            zip: false,
                            accountId: current.account_id,
                            title: file.short_name,
                          })
                        }
                        disabled={busyId !== null}
                        title={t("filePicker.inspectZipTitle")}
                        className="rounded-md p-1.5 text-[#D4BE98] hover:bg-[#D4BE98]/15 disabled:opacity-50 cursor-pointer"
                      >
                        <FileArchive className="h-3.5 w-3.5" />
                      </button>
                    )}
                    {isVideo && onPreview && (
                      <button
                        type="button"
                        onClick={() => handlePreview(file)}
                        disabled={busyId !== null}
                        title={t("filePicker.previewTitle")}
                        className="rounded-md p-1.5 text-[#D4BE98] hover:bg-[#D4BE98]/15 disabled:opacity-50 cursor-pointer"
                      >
                        {busyId === `preview:${file.id}` ? (
                          <Loader2 className="h-3.5 w-3.5 animate-spin" />
                        ) : (
                          <Eye className="h-3.5 w-3.5" />
                        )}
                      </button>
                    )}
                    {isVideo && (
                      <button
                        onClick={() => handleStream(file)}
                        disabled={busyId !== null}
                        title={t("filePicker.streamTitle")}
                        className="rounded-md p-1.5 text-cyan-300 hover:bg-cyan-500/15 disabled:opacity-50 cursor-pointer"
                      >
                        {busyId === `stream:${file.id}` ? (
                          <Loader2 className="h-3.5 w-3.5 animate-spin" />
                        ) : (
                          <Play className="h-3.5 w-3.5" />
                        )}
                      </button>
                    )}
                    <button
                      onClick={() => handleCopyLink(file)}
                      disabled={busyId !== null}
                      title={t("filePicker.copyLinkTitle")}
                      className="rounded-md p-1.5 text-slate-400 hover:text-white hover:bg-white/[0.08] disabled:opacity-50 cursor-pointer"
                    >
                      {busyId === `copy:${file.id}` ? (
                        <Loader2 className="h-3.5 w-3.5 animate-spin" />
                      ) : (
                        <Copy className="h-3.5 w-3.5" />
                      )}
                    </button>
                    <button
                      onClick={() => handleDownloadSingle(file)}
                      disabled={busyId !== null}
                      title={t("filePicker.downloadSingleTitle")}
                      className="rounded-md bg-indigo-600/80 hover:bg-indigo-500 p-1.5 text-white disabled:opacity-50 cursor-pointer"
                    >
                      {busyId === file.id ? (
                        <Loader2 className="h-3.5 w-3.5 animate-spin" />
                      ) : (
                        <Download className="h-3.5 w-3.5" />
                      )}
                    </button>
                  </div>
                </div>
              );
            })
          )}
        </div>

        {/* Footer with Inline Save Folder Picker */}
        <div className="px-5 py-3.5 border-t border-white/[0.07] bg-[#0d111a] space-y-2.5">
          <div className="flex items-center gap-2">
            <span className="text-[11px] font-medium text-slate-400 shrink-0">{t("filePicker.saveTo")}</span>
            <select
              dir="ltr"
              value={saveDir}
              onChange={(e) => setSaveDir(e.target.value)}
              className="flex-1 min-w-0 rounded-lg border border-white/[0.09] bg-[#0b0e14] px-2.5 py-1.5 text-xs font-mono text-slate-200 focus:border-indigo-500 focus:outline-none"
            >
              {uniqueDirs.map((dir) => (
                <option key={dir} value={dir} className="bg-[#111622]">
                  {dir}
                </option>
              ))}
            </select>
            {!isAndroid && (
              <button
                type="button"
                onClick={async () => {
                  const picked = await api.pickFolder(saveDir || defaultDir);
                  if (picked) setSaveDir(picked);
                }}
                className="inline-flex items-center gap-1 rounded-lg border border-white/[0.1] bg-white/[0.04] hover:bg-white/[0.09] px-2.5 py-1.5 text-xs text-slate-200 cursor-pointer shrink-0"
              >
                <FolderOpen className="h-3.5 w-3.5 text-cyan-400" />
                <span>{t("common.browse")}</span>
              </button>
            )}
          </div>

          {selectedIds.size >= 2 && (
            <div className="flex flex-wrap items-center gap-2 text-xs">
              <label className="inline-flex items-center gap-1.5 text-slate-300 cursor-pointer select-none shrink-0">
                <input
                  type="checkbox"
                  checked={createSubfolder}
                  onChange={(e) => setCreateSubfolder(e.target.checked)}
                  className="accent-cyan-500"
                />
                <FolderPlus className="h-3.5 w-3.5 text-cyan-400" />
                <span>{t("filePicker.createSubfolder")}</span>
              </label>
              {createSubfolder && (
                <input
                  dir={subfolderName ? "auto" : undefined}
                  type="text"
                  value={subfolderName}
                  onChange={(e) => setSubfolderName(e.target.value)}
                  placeholder={sanitizeFolderName(current.name)}
                  className="flex-1 min-w-[180px] rounded-lg border border-white/[0.09] bg-[#0b0e14] px-2.5 py-1 text-[11px] font-mono text-cyan-200 focus:border-cyan-500 focus:outline-none"
                />
              )}
            </div>
          )}

          <div className="flex flex-wrap items-center justify-between gap-2.5">
            <div className="text-xs text-slate-400 tabular-nums">
              {t("filePicker.selected")}{" "}
              <span className="text-slate-200 font-medium">
                {formatPlural(lang, selectedIds.size, COUNT_FILES)}
              </span>
              {selectedBytes > 0 && (
                <>
                  {" "}
                  (<span dir="ltr">{formatBytes(selectedBytes)}</span>)
                </>
              )}
            </div>
            <div className="flex flex-wrap items-center gap-2">
              <button
                onClick={onClose}
                className="rounded-lg border border-white/[0.08] px-3.5 py-2 text-xs font-medium text-slate-300 hover:bg-white/[0.05] cursor-pointer"
              >
                {t("common.close")}
              </button>
              {selectedIds.size >= 2 && (
                <button
                  type="button"
                  onClick={handleDownloadSelectedAsZip}
                  disabled={busyId !== null}
                  title={t("filePicker.downloadSelectedZipTitle")}
                  className="inline-flex items-center gap-2 rounded-lg border border-[#E78A4E]/50 bg-[#E78A4E]/15 hover:bg-[#E78A4E]/25 px-3.5 py-2 text-xs font-semibold text-[#EAE0CC] disabled:opacity-50 cursor-pointer"
                >
                  {busyId === "__batch_zip__" ? (
                    <Loader2 className="h-3.5 w-3.5 animate-spin text-[#E78A4E]" />
                  ) : (
                    <FileArchive className="h-3.5 w-3.5 text-[#E78A4E]" />
                  )}
                  <span>{t("filePicker.downloadSelectedZip", { count: selectedIds.size })}</span>
                </button>
              )}
              <button
                onClick={handleDownloadSelected}
                disabled={selectedIds.size === 0 || busyId !== null}
                className="inline-flex items-center gap-2 rounded-lg bg-indigo-600 hover:bg-indigo-500 px-4 py-2 text-xs font-semibold text-white disabled:opacity-50 cursor-pointer"
              >
                {busyId === "__batch__" ? (
                  <Loader2 className="h-3.5 w-3.5 animate-spin" />
                ) : (
                  <Download className="h-3.5 w-3.5" />
                )}
                <span>{t("filePicker.downloadSelected", { count: selectedIds.size })}</span>
              </button>
            </div>
          </div>
        </div>
      </div>
    </div>
  );
}
