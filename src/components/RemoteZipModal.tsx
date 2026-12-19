import { useEffect, useMemo, useState } from "react";
import {
  CheckSquare,
  Download,
  FileArchive,
  FolderOpen,
  Loader2,
  Lock,
  Square,
  X,
} from "lucide-react";
import type {
  CloudItemKind,
  RemoteZipEntry,
  RemoteZipListing,
  RemoteZipProgressEvent,
} from "../types";
import { api } from "../lib/api";
import { COUNT_FILES, formatPlural, useI18n } from "../lib/i18n";
import { formatBytes, isTorrentJunkFile } from "../lib/format";
import { BrandLoader } from "./BrandMark";

export type RemoteZipTarget =
  | {
      mode: "url";
      url: string;
      title: string;
    }
  | {
      mode: "cloud";
      itemId: string;
      fileId: string | null;
      kind: CloudItemKind;
      zip: boolean;
      accountId: string | null;
      title: string;
    };

interface RemoteZipModalProps {
  target: RemoteZipTarget | null;
  defaultDir: string;
  recentDirs: string[];
  isAndroid?: boolean;
  onSaveDirUsed: (dir: string) => void;
  onClose: () => void;
  onNotify: (type: "success" | "error" | "info", title: string, detail?: string) => void;
}

function pickDefaultEntries(entries: RemoteZipEntry[]): Set<string> {
  const supported = entries.filter((e) => e.supported);
  const real = supported.filter(
    (e) =>
      !isTorrentJunkFile(e.short_name, e.uncompressed_size) &&
      !isTorrentJunkFile(e.name, e.uncompressed_size)
  );
  return new Set((real.length > 0 ? real : supported).map((e) => e.name));
}

export function RemoteZipModal({
  target,
  defaultDir,
  recentDirs,
  isAndroid = false,
  onSaveDirUsed,
  onClose,
  onNotify,
}: RemoteZipModalProps) {
  const { t, lang } = useI18n();
  const [listing, setListing] = useState<RemoteZipListing | null>(null);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [filter, setFilter] = useState("");
  const [selected, setSelected] = useState<Set<string>>(new Set());
  const [preserveSubdirs, setPreserveSubdirs] = useState(false);
  const [saveDir, setSaveDir] = useState(recentDirs[0] || defaultDir);
  const [downloading, setDownloading] = useState(false);
  const [progress, setProgress] = useState<RemoteZipProgressEvent | null>(null);
  const [batchStatus, setBatchStatus] = useState<{ done: number; total: number } | null>(
    null
  );

  const uniqueDirs = useMemo(
    () =>
      Array.from(
        new Set([saveDir, defaultDir, ...recentDirs].filter((p) => p && p.trim().length > 0))
      ),
    [saveDir, defaultDir, recentDirs]
  );

  useEffect(() => {
    if (!target) {
      setListing(null);
      setError(null);
      setProgress(null);
      setBatchStatus(null);
      return;
    }
    setSaveDir(recentDirs[0] || defaultDir);
    setFilter("");
    setError(null);
    setListing(null);
    setLoading(true);
    let cancelled = false;

    const req =
      target.mode === "url"
        ? api.listRemoteZip(target.url)
        : api.listCloudRemoteZip({
            itemId: target.itemId,
            fileId: target.fileId,
            kind: target.kind,
            zip: target.zip,
            accountId: target.accountId,
          });

    req
      .then((res) => {
        if (!cancelled) {
          setListing(res);
          setSelected(pickDefaultEntries(res.entries));
        }
      })
      .catch((err) => {
        if (!cancelled) {
          setError(String(err));
        }
      })
      .finally(() => {
        if (!cancelled) setLoading(false);
      });

    return () => {
      cancelled = true;
    };
  }, [target, defaultDir, recentDirs]);

  useEffect(() => {
    if (!target) return;
    let unlisten: (() => void) | null = null;
    api
      .onRemoteZipProgress((evt) => setProgress(evt))
      .then((fn) => {
        unlisten = fn;
      })
      .catch(() => {});
    return () => {
      if (unlisten) unlisten();
    };
  }, [target]);

  const filteredEntries = useMemo(() => {
    if (!listing) return [];
    const q = filter.trim().toLowerCase();
    const list = q
      ? listing.entries.filter(
          (e) =>
            e.short_name.toLowerCase().includes(q) || e.name.toLowerCase().includes(q)
        )
      : listing.entries;
    return [...list].sort((a, b) => b.uncompressed_size - a.uncompressed_size);
  }, [listing, filter]);

  const selectableFiltered = useMemo(
    () => filteredEntries.filter((e) => e.supported),
    [filteredEntries]
  );

  const selectedEntries = useMemo(
    () => (listing ? listing.entries.filter((e) => e.supported && selected.has(e.name)) : []),
    [listing, selected]
  );

  const selectedUncompressed = useMemo(
    () => selectedEntries.reduce((sum, e) => sum + e.uncompressed_size, 0),
    [selectedEntries]
  );

  if (!target) return null;

  const allSelected =
    selectableFiltered.length > 0 &&
    selectableFiltered.every((e) => selected.has(e.name));

  const toggleOne = (name: string) => {
    setSelected((prev) => {
      const next = new Set(prev);
      if (next.has(name)) next.delete(name);
      else next.add(name);
      return next;
    });
  };

  const toggleAll = () => {
    if (allSelected) {
      setSelected((prev) => {
        const next = new Set(prev);
        for (const e of selectableFiltered) next.delete(e.name);
        return next;
      });
    } else {
      setSelected((prev) => {
        const next = new Set(prev);
        for (const e of selectableFiltered) next.add(e.name);
        return next;
      });
    }
  };

  const handleExtractSelected = async () => {
    if (!listing || selectedEntries.length === 0 || downloading) return;
    const dest = saveDir.trim() || defaultDir;
    setDownloading(true);
    setBatchStatus({ done: 0, total: selectedEntries.length });
    setProgress(null);
    let ok = 0;

    for (let i = 0; i < selectedEntries.length; i++) {
      const entry = selectedEntries[i];
      setBatchStatus({ done: i, total: selectedEntries.length });
      setProgress({ name: entry.short_name, downloaded: 0, total: entry.compressed_size });
      try {
        await api.downloadRemoteZipEntry({
          url: listing.url,
          entry,
          saveDir: dest,
          preserveSubdirs,
        });
        ok++;
      } catch (err) {
        onNotify("error", t("toast.failedItem", { name: entry.short_name }), String(err));
      }
    }

    setDownloading(false);
    setProgress(null);
    setBatchStatus(null);
    if (ok > 0) {
      onSaveDirUsed(dest);
      onNotify(
        "success",
        t("remoteZip.extracted", { files: formatPlural(lang, ok, COUNT_FILES) }),
        dest
      );
      if (ok === selectedEntries.length) onClose();
    }
  };

  const pct =
    progress && progress.total > 0
      ? Math.min(100, (progress.downloaded / progress.total) * 100)
      : 0;

  return (
    <div
      className="db-backdrop-enter fixed inset-0 z-50 flex items-end sm:items-center justify-center bg-black/80 md:backdrop-blur-sm p-2 sm:p-4"
      onClick={() => {
        if (!downloading) onClose();
      }}
    >
      <div
        role="dialog"
        aria-modal="true"
        aria-label={t("remoteZip.title", { title: target.title })}
        onClick={(e) => e.stopPropagation()}
        className="db-modal-enter w-full max-w-3xl max-h-[88vh] flex flex-col rounded-2xl border border-[#D4BE98]/18 bg-[#222226] shadow-2xl overflow-hidden"
      >
        {/* Header */}
        <div className="flex items-start justify-between gap-4 px-5 py-4 border-b border-[#D4BE98]/12">
          <div className="min-w-0 flex items-start gap-2.5">
            <FileArchive className="h-5 w-5 text-[#E78A4E] shrink-0 mt-0.5" />
            <div className="min-w-0">
              <h2 className="text-sm font-semibold text-[#EAE0CC] truncate">
                {t("remoteZip.title", { title: target.title })}
              </h2>
              <p className="text-xs text-[#99896E] mt-0.5 tabular-nums">
                {listing
                  ? t("remoteZip.meta", {
                      files: formatPlural(lang, listing.entries.length, COUNT_FILES),
                      archive: formatBytes(listing.archive_size),
                      extracted: formatBytes(listing.total_uncompressed),
                    })
                  : t("remoteZip.readingHint")}
              </p>
            </div>
          </div>
          <button
            type="button"
            onClick={onClose}
            disabled={downloading}
            aria-label={t("common.close")}
            className="rounded-lg p-1.5 text-[#99896E] hover:text-[#EAE0CC] hover:bg-[#D4BE98]/10 disabled:opacity-40 cursor-pointer"
          >
            <X className="h-4 w-4" />
          </button>
        </div>

        {/* Toolbar */}
        {listing && (
          <div className="flex flex-wrap items-center gap-2 px-5 py-3 border-b border-[#D4BE98]/10 bg-[#18181B]">
            <button
              type="button"
              onClick={toggleAll}
              disabled={downloading}
              className="inline-flex items-center gap-1.5 rounded-lg border border-[#D4BE98]/16 bg-[#D4BE98]/[0.04] hover:bg-[#D4BE98]/[0.09] px-2.5 py-1.5 text-xs text-[#EAE0CC] disabled:opacity-45 cursor-pointer"
            >
              {allSelected ? (
                <CheckSquare className="h-3.5 w-3.5 text-[#E78A4E]" />
              ) : (
                <Square className="h-3.5 w-3.5 text-[#99896E]" />
              )}
              <span>{allSelected ? t("common.deselectAll") : t("common.selectAll")}</span>
            </button>

            <input
              type="text"
              value={filter}
              onChange={(e) => setFilter(e.target.value)}
              placeholder={t("remoteZip.filterPlaceholder")}
              className="flex-1 min-w-[160px] rounded-lg border border-[#D4BE98]/16 bg-[#161619] px-3 py-1.5 text-xs text-[#EAE0CC] placeholder:text-[#766A56] focus:border-[#E78A4E] focus:outline-none"
            />

            <label className="inline-flex items-center gap-1.5 text-xs text-[#D4BE98] cursor-pointer select-none">
              <input
                type="checkbox"
                checked={preserveSubdirs}
                onChange={(e) => setPreserveSubdirs(e.target.checked)}
                disabled={downloading}
                className="accent-[#E78A4E]"
              />
              <span>{t("remoteZip.preserveSubdirs")}</span>
            </label>
          </div>
        )}

        {/* Body */}
        <div className="flex-1 overflow-y-auto divide-y divide-[#D4BE98]/10">
          {loading ? (
            <div className="flex items-center justify-center py-14">
              <BrandLoader size={44} label={t("remoteZip.loading")} />
            </div>
          ) : error ? (
            <div className="m-5 rounded-xl border border-[#D86F5B]/40 bg-[#D86F5B]/10 p-4 text-xs text-[#F6DAD4] space-y-1">
              <div className="font-semibold text-[#D86F5B]">{t("remoteZip.errorTitle")}</div>
              <p className="leading-relaxed break-words">{error}</p>
            </div>
          ) : filteredEntries.length === 0 ? (
            <div className="py-12 text-center text-xs text-[#766A56]">
              {t("remoteZip.empty")}
            </div>
          ) : (
            filteredEntries.map((entry) => {
              const checked = selected.has(entry.name);
              const isJunk =
                isTorrentJunkFile(entry.short_name, entry.uncompressed_size) ||
                isTorrentJunkFile(entry.name, entry.uncompressed_size);
              return (
                <button
                  key={entry.name}
                  type="button"
                  disabled={!entry.supported || downloading}
                  onClick={() => toggleOne(entry.name)}
                  className={`w-full text-start flex items-center gap-3 px-4 sm:px-5 py-2.5 transition-colors ${
                    entry.supported
                      ? "hover:bg-[#D4BE98]/[0.04] cursor-pointer"
                      : "opacity-50 cursor-not-allowed"
                  } ${isJunk ? "opacity-65" : ""}`}
                >
                  <span className="shrink-0 text-[#99896E]">
                    {entry.is_encrypted ? (
                      <Lock className="h-4 w-4 text-[#D86F5B]" />
                    ) : checked ? (
                      <CheckSquare className="h-4 w-4 text-[#E78A4E]" />
                    ) : (
                      <Square className="h-4 w-4" />
                    )}
                  </span>
                  <div className="min-w-0 flex-1">
                    <div className="flex items-center gap-1.5">
                      <span dir="auto" className="text-xs font-medium text-[#EAE0CC] truncate">
                        {entry.short_name}
                      </span>
                      {!entry.supported && (
                        <span className="rounded border border-[#D86F5B]/35 bg-[#D86F5B]/10 px-1.5 py-0.5 text-[9px] font-medium text-[#EBB8AD] shrink-0">
                          {entry.is_encrypted
                            ? t("remoteZip.encrypted")
                            : t("remoteZip.method", { method: entry.compression_method })}
                        </span>
                      )}
                      {isJunk && entry.supported && (
                        <span className="rounded border border-[#D4BE98]/15 bg-[#D4BE98]/[0.05] px-1.5 py-0.5 text-[9px] text-[#99896E] shrink-0">
                          {t("filePicker.promoInfo")}
                        </span>
                      )}
                    </div>
                    {entry.name !== entry.short_name && (
                      <div dir="auto" className="text-[11px] text-[#766A56] truncate">{entry.name}</div>
                    )}
                  </div>
                  <div className="text-end shrink-0 tabular-nums">
                    <div dir="ltr" className="text-xs text-[#D4BE98]">
                      {formatBytes(entry.uncompressed_size)}
                    </div>
                    {entry.compressed_size !== entry.uncompressed_size && (
                      <div className="text-[10px] text-[#766A56]">
                        {t("remoteZip.packed", { size: formatBytes(entry.compressed_size) })}
                      </div>
                    )}
                  </div>
                </button>
              );
            })
          )}
        </div>

        {/* Live extraction progress */}
        {downloading && progress && (
          <div className="px-5 py-2.5 border-t border-[#D4BE98]/12 bg-[#161619] space-y-1.5">
            <div className="flex items-center justify-between gap-2 text-[11px] text-[#D4BE98]">
              <span dir="auto" className="truncate font-medium">
                {batchStatus ? `[${batchStatus.done + 1}/${batchStatus.total}] ` : ""}
                {progress.name}
              </span>
              <span dir="ltr" className="tabular-nums text-[#E78A4E] shrink-0">
                {formatBytes(progress.downloaded)}
                {progress.total > 0 ? ` / ${formatBytes(progress.total)}` : ""}
              </span>
            </div>
            <div className="h-1.5 w-full rounded-full bg-[#D4BE98]/15 overflow-hidden">
              <div
                className="h-full rounded-full bg-[#E78A4E] transition-all duration-150"
                style={{ width: `${Math.max(2, pct)}%` }}
              />
            </div>
          </div>
        )}

        {/* Footer */}
        <div className="px-5 py-3.5 border-t border-[#D4BE98]/12 bg-[#18181B] space-y-2.5">
          <div className="flex items-center gap-2">
            <span className="text-[11px] font-medium text-[#99896E] shrink-0">{t("filePicker.saveTo")}</span>
            <select
              dir="ltr"
              value={saveDir}
              onChange={(e) => setSaveDir(e.target.value)}
              disabled={downloading}
              className="flex-1 min-w-0 rounded-lg border border-[#D4BE98]/16 bg-[#161619] px-2.5 py-1.5 text-xs font-mono text-[#EAE0CC] focus:border-[#E78A4E] focus:outline-none"
            >
              {uniqueDirs.map((dir) => (
                <option key={dir} value={dir}>
                  {dir}
                </option>
              ))}
            </select>
            {!isAndroid && (
              <button
                type="button"
                disabled={downloading}
                onClick={async () => {
                  const picked = await api.pickFolder(saveDir || defaultDir);
                  if (picked) setSaveDir(picked);
                }}
                className="inline-flex items-center gap-1 rounded-lg border border-[#D4BE98]/18 bg-[#D4BE98]/[0.04] hover:bg-[#D4BE98]/[0.1] px-2.5 py-1.5 text-xs text-[#EAE0CC] disabled:opacity-45 cursor-pointer shrink-0"
              >
                <FolderOpen className="h-3.5 w-3.5 text-[#D4BE98]" />
                <span>{t("common.browse")}</span>
              </button>
            )}
          </div>

          <div className="flex flex-wrap items-center justify-between gap-2.5">
            <div className="text-xs text-[#99896E] tabular-nums">
              {t("filePicker.selected")}{" "}
              <span className="text-[#EAE0CC] font-medium">
                {formatPlural(lang, selectedEntries.length, COUNT_FILES)}
              </span>
              {selectedUncompressed > 0 && (
                <>
                  {" "}
                  (<span dir="ltr">{formatBytes(selectedUncompressed)}</span>)
                </>
              )}
            </div>
            <div className="flex items-center gap-2">
              <button
                type="button"
                onClick={onClose}
                disabled={downloading}
                className="rounded-lg border border-[#D4BE98]/16 px-3.5 py-2 text-xs font-medium text-[#D4BE98] hover:bg-[#D4BE98]/[0.06] disabled:opacity-40 cursor-pointer"
              >
                {t("common.close")}
              </button>
              <button
                type="button"
                onClick={handleExtractSelected}
                disabled={selectedEntries.length === 0 || downloading || !listing}
                className="inline-flex items-center gap-1.5 rounded-lg bg-[#E78A4E] hover:bg-[#F09B63] px-4 py-2 text-xs font-semibold text-[#1B1B1E] disabled:opacity-45 cursor-pointer transition-colors"
              >
                {downloading ? (
                  <Loader2 className="h-3.5 w-3.5 animate-spin" />
                ) : (
                  <Download className="h-3.5 w-3.5" />
                )}
                <span>{downloading ? t("settings.downloading") : t("remoteZip.downloadSelected")}</span>
              </button>
            </div>
          </div>
        </div>
      </div>
    </div>
  );
}
