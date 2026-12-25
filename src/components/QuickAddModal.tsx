import { useEffect, useMemo, useState } from "react";
import {
  CheckSquare,
  ClipboardPaste,
  FileUp,
  Globe,
  Link2,
  Loader2,
  Magnet,
  Square,
  X,
} from "lucide-react";
import { api } from "../lib/api";
import {
  fileToBase64,
  isTorrentJunkFile,
  joinFolderPath,
  sanitizeFolderName,
} from "../lib/format";
import { COUNT_FILES, COUNT_ITEMS, formatPlural, useI18n } from "../lib/i18n";
import type { CloudItem, SaveChoice } from "../types";

interface QuickAddModalProps {
  open: boolean;
  onClose: () => void;
  requestSaveDir: (itemName: string, sizeHint?: number) => Promise<SaveChoice | null>;
  onCloudAdded: () => void;
  onNeedsFilePick: (item: CloudItem, saveDir: string | null) => void;
  onDownloadStarted: () => void;
  onNotify: (type: "success" | "error" | "info", title: string, detail?: string) => void;
}

type AddMode = "magnet" | "torrent_file" | "hoster" | "direct";

export function QuickAddModal({
  open,
  onClose,
  requestSaveDir,
  onCloudAdded,
  onNeedsFilePick,
  onDownloadStarted,
  onNotify,
}: QuickAddModalProps) {
  const { lang, t } = useI18n();
  const [mode, setMode] = useState<AddMode>("magnet");
  const [input, setInput] = useState("");
  const [customName, setCustomName] = useState("");
  const [autoDownload, setAutoDownload] = useState(true);
  const [onlyIfCached, setOnlyIfCached] = useState(false);
  const [torrentFile, setTorrentFile] = useState<File | null>(null);
  const [busy, setBusy] = useState(false);
  const [uncheckedLinks, setUncheckedLinks] = useState<Set<number>>(new Set());

  const parsedLinks = useMemo(() => {
    if (mode === "torrent_file") return [];
    const rawLines = input
      .split(/\r?\n/)
      .map((l) => l.trim())
      .filter((l) => l.length > 0);
    // Deduplicate identical pasted lines while preserving order
    return Array.from(new Set(rawLines));
  }, [input, mode]);

  const isMultiLink = parsedLinks.length > 1;

  useEffect(() => {
    setUncheckedLinks(new Set());
  }, [input, mode]);

  const selectedLinks = useMemo(
    () => parsedLinks.filter((_, idx) => !uncheckedLinks.has(idx)),
    [parsedLinks, uncheckedLinks]
  );

  const toggleLinkIdx = (idx: number) => {
    setUncheckedLinks((prev) => {
      const next = new Set(prev);
      if (next.has(idx)) next.delete(idx);
      else next.add(idx);
      return next;
    });
  };

  const toggleAllLinks = () => {
    if (selectedLinks.length === parsedLinks.length) {
      setUncheckedLinks(new Set(parsedLinks.map((_, i) => i)));
    } else {
      setUncheckedLinks(new Set());
    }
  };

  const linkShortLabel = (raw: string) => {
    const dn = /[?&]dn=([^&]+)/i.exec(raw);
    if (dn) {
      try {
        return decodeURIComponent(dn[1].replace(/\+/g, " "));
      } catch {
        return dn[1];
      }
    }
    try {
      const u = new URL(raw);
      const seg = u.pathname.split("/").filter(Boolean).pop();
      if (seg) return decodeURIComponent(seg);
      return u.hostname;
    } catch {
      return raw.length > 64 ? `${raw.slice(0, 61)}...` : raw;
    }
  };

  if (!open) return null;

  const handleSubmit = async (e: React.FormEvent) => {
    e.preventDefault();
    setBusy(true);
    try {
      const targets = isMultiLink ? selectedLinks : parsedLinks;
      if (mode === "magnet") {
        if (targets.length === 0) throw new Error(t("quickAdd.errMagnet"));
        const magnets = targets.map((v) =>
          v.startsWith("magnet:") ? v : `magnet:?xt=urn:btih:${v}`
        );

        if (magnets.length === 1) {
          const magnet = magnets[0];
          if (autoDownload && !onlyIfCached) {
            const choice = await requestSaveDir(customName.trim() || "Magnet Download");
            if (choice === null) return;
            const outcome = await api.sendAndDownload(
              magnet,
              customName.trim() || null,
              true,
              choice.dir,
              choice.fetchSubtitles
            );
            onCloudAdded();
            if (outcome.started_downloads.length > 0) {
              onNotify(
                "success",
                t("toast.instantDownloadStarted"),
                outcome.started_downloads[0].name
              );
              onDownloadStarted();
            } else if (outcome.needs_file_selection && outcome.item) {
              onNotify("info", t("toast.cachedPickFiles"), t("toast.cachedPickFilesDetail"));
              onClose();
              onNeedsFilePick(outcome.item, choice.dir);
              return;
            } else {
              onNotify("success", t("toast.sentToCloud"), outcome.added.message);
            }
          } else {
            const res = await api.addMagnet(
              magnet,
              onlyIfCached,
              customName.trim() || null
            );
            onCloudAdded();
            onNotify("success", t("toast.addedToCloud"), res.message);
          }
        } else {
          let choice: SaveChoice | null = null;
          if (autoDownload && !onlyIfCached) {
            choice = await requestSaveDir(formatPlural(lang, magnets.length, COUNT_ITEMS));
            if (choice === null) return;
          }
          let started = 0;
          let addedCloud = 0;
          let failed = 0;
          for (const magnet of magnets) {
            try {
              if (autoDownload && !onlyIfCached && choice) {
                const outcome = await api.sendAndDownload(
                  magnet,
                  null,
                  true,
                  choice.dir,
                  choice.fetchSubtitles
                );
                if (outcome.started_downloads.length > 0) {
                  started += outcome.started_downloads.length;
                } else if (outcome.needs_file_selection && outcome.item) {
                  const realFiles = outcome.item.files.filter(
                    (f) =>
                      !isTorrentJunkFile(f.short_name, f.size) &&
                      !isTorrentJunkFile(f.name, f.size)
                  );
                  const filesToQueue = realFiles.length > 0 ? realFiles : outcome.item.files;
                  const targetDir =
                    filesToQueue.length >= 2
                      ? joinFolderPath(choice.dir, sanitizeFolderName(outcome.item.name))
                      : choice.dir;
                  for (const f of filesToQueue) {
                    await api.downloadCloudFile({
                      itemId: outcome.item.id,
                      fileId: f.id,
                      fileName: f.short_name,
                      kind: outcome.item.kind,
                      zip: false,
                      accountId: outcome.item.account_id,
                      saveDir: targetDir,
                      fetchSubtitles: choice.fetchSubtitles,
                      relativePath: f.name,
                      rootFolder: outcome.item.name,
                      expectedMd5: f.md5 ?? null,
                    });
                    started++;
                  }
                } else {
                  addedCloud++;
                }
              } else {
                await api.addMagnet(magnet, onlyIfCached, null);
                addedCloud++;
              }
            } catch {
              failed++;
            }
          }
          onCloudAdded();
          if (started > 0) {
            onNotify(
              "success",
              t("filePicker.queued", { files: formatPlural(lang, started, COUNT_FILES) }),
              failed > 0 ? t("toast.failedCount", { count: failed }) : undefined
            );
            onDownloadStarted();
          } else if (addedCloud > 0) {
            onNotify("success", t("toast.addedToCloud"), formatPlural(lang, addedCloud, COUNT_ITEMS));
          } else if (failed > 0) {
            throw new Error(t("toast.failedCount", { count: failed }));
          }
        }
      } else if (mode === "torrent_file") {
        if (!torrentFile) throw new Error(t("quickAdd.errTorrent"));
        const b64 = await fileToBase64(torrentFile);
        const res = await api.addTorrentFileBase64(
          torrentFile.name,
          b64,
          onlyIfCached
        );
        onCloudAdded();
        onNotify("success", t("toast.torrentUploaded"), res.message);
      } else if (mode === "hoster") {
        if (targets.length === 0) throw new Error(t("quickAdd.errHoster"));
        let choice: SaveChoice | null = null;
        if (autoDownload) {
          const label =
            targets.length === 1
              ? targets[0].split("/").pop() || "Debrid Link"
              : formatPlural(lang, targets.length, COUNT_ITEMS);
          choice = await requestSaveDir(label);
          if (choice === null) return;
        }
        let started = 0;
        let sent = 0;
        let failed = 0;
        let firstName = "";
        for (const val of targets) {
          try {
            const outcome = await api.addWebLink(
              val,
              autoDownload,
              choice?.dir ?? null,
              choice?.fetchSubtitles
            );
            if (outcome.started_downloads.length > 0) {
              if (!firstName) firstName = outcome.started_downloads[0].name;
              started += outcome.started_downloads.length;
            } else {
              sent++;
            }
          } catch {
            failed++;
          }
        }
        onCloudAdded();
        if (started > 0) {
          onNotify(
            "success",
            targets.length === 1
              ? t("toast.unlockedDownloading")
              : t("filePicker.queued", { files: formatPlural(lang, started, COUNT_FILES) }),
            targets.length === 1 ? firstName : failed > 0 ? t("toast.failedCount", { count: failed }) : undefined
          );
          onDownloadStarted();
        } else if (sent > 0) {
          onNotify("success", t("toast.webLinkSent"), formatPlural(lang, sent, COUNT_ITEMS));
        } else if (failed > 0) {
          throw new Error(t("toast.failedCount", { count: failed }));
        }
      } else if (mode === "direct") {
        if (targets.length === 0) throw new Error(t("quickAdd.errDirect"));
        const label =
          targets.length === 1
            ? customName.trim() || targets[0].split("/").pop()?.split("?")[0] || "Direct Download"
            : formatPlural(lang, targets.length, COUNT_ITEMS);
        const choice = await requestSaveDir(label);
        if (choice === null) return;
        let started = 0;
        let failed = 0;
        let firstName = "";
        for (const val of targets) {
          try {
            const task = await api.enqueueDirectDownload({
              url: val,
              name: targets.length === 1 ? customName.trim() || null : null,
              saveDir: choice.dir,
              fetchSubtitles: choice.fetchSubtitles,
            });
            if (!firstName) firstName = task.name;
            started++;
          } catch {
            failed++;
          }
        }
        if (started > 0) {
          onNotify(
            "success",
            targets.length === 1
              ? t("toast.multiDownloadStarted")
              : t("filePicker.queued", { files: formatPlural(lang, started, COUNT_FILES) }),
            targets.length === 1 ? firstName : failed > 0 ? t("toast.failedCount", { count: failed }) : undefined
          );
          onDownloadStarted();
        } else if (failed > 0) {
          throw new Error(t("toast.failedCount", { count: failed }));
        }
      }

      setInput("");
      setCustomName("");
      setTorrentFile(null);
      onClose();
    } catch (err) {
      onNotify("error", t("toast.actionFailed"), String(err));
    } finally {
      setBusy(false);
    }
  };

  const handlePaste = async () => {
    try {
      let text = await api.readClipboardText(true);
      if (!text && navigator.clipboard?.readText) {
        text = await navigator.clipboard.readText();
      }
      if (text?.trim()) {
        setInput(text.trim());
      } else {
        onNotify("info", t("quickAdd.clipboardEmpty"));
      }
    } catch {
      onNotify("info", t("quickAdd.tapHoldPaste"));
    }
  };

  return (
    <div
      className="db-backdrop-enter fixed inset-0 z-50 flex items-end sm:items-center justify-center bg-black/80 md:backdrop-blur-sm p-2 sm:p-4"
      onClick={() => {
        if (!busy) onClose();
      }}
    >
      <div
        role="dialog"
        aria-modal="true"
        aria-label={t("quickAdd.title")}
        onClick={(e) => e.stopPropagation()}
        className="db-modal-enter w-full max-w-lg max-h-[90vh] flex flex-col rounded-2xl border border-white/[0.1] bg-[#111622] shadow-2xl overflow-hidden"
      >
        <div className="flex items-center justify-between px-4 sm:px-5 py-3.5 border-b border-white/[0.07]">
          <h2 className="text-sm font-semibold text-white">{t("quickAdd.title")}</h2>
          <button
            onClick={onClose}
            className="min-h-[36px] min-w-[36px] flex items-center justify-center rounded-lg text-slate-400 hover:text-white hover:bg-white/[0.06] cursor-pointer"
          >
            <X className="h-4 w-4" />
          </button>
        </div>

        {/* Mode Tabs */}
        <div className="grid grid-cols-4 gap-1 p-2 border-b border-white/[0.06] bg-[#0d111a]">
          {[
            { id: "magnet" as const, label: t("quickAdd.tab.magnet"), icon: Magnet },
            { id: "torrent_file" as const, label: t("quickAdd.tab.torrent"), icon: FileUp },
            { id: "hoster" as const, label: t("quickAdd.tab.hoster"), icon: Globe },
            { id: "direct" as const, label: t("quickAdd.tab.direct"), icon: Link2 },
          ].map((tab) => {
            const Icon = tab.icon;
            return (
              <button
                key={tab.id}
                type="button"
                onClick={() => setMode(tab.id)}
                className={`min-h-[40px] flex flex-col sm:flex-row items-center justify-center gap-1 sm:gap-1.5 rounded-lg py-1.5 px-1 text-[11px] sm:text-xs font-medium transition-colors cursor-pointer ${
                  mode === tab.id
                    ? "bg-indigo-600/20 text-indigo-300 border border-indigo-500/30"
                    : "text-slate-400 hover:text-slate-200 hover:bg-white/[0.04] border border-transparent"
                }`}
              >
                <Icon className="h-3.5 w-3.5" />
                <span dir={tab.id === "torrent_file" ? "ltr" : undefined}>{tab.label}</span>
              </button>
            );
          })}
        </div>

        <form onSubmit={handleSubmit} className="p-4 sm:p-5 space-y-4 overflow-y-auto">
          {mode === "torrent_file" ? (
            <label className="flex flex-col items-center justify-center gap-2 rounded-xl border-2 border-dashed border-white/[0.12] hover:border-indigo-500/50 bg-[#0d111a] px-4 py-8 text-center cursor-pointer transition-colors">
              <FileUp className="h-7 w-7 text-indigo-400" />
              <div className="text-xs font-medium text-slate-200">
                {torrentFile ? torrentFile.name : t("quickAdd.pickTorrent")}
              </div>
              <div className="text-[11px] text-slate-500">
                {t("quickAdd.torrentHint")}
              </div>
              <input
                type="file"
                accept=".torrent"
                className="hidden"
                onChange={(e) => setTorrentFile(e.target.files?.[0] ?? null)}
              />
            </label>
          ) : (
            <div>
              <div className="flex items-center justify-between gap-2 mb-1.5">
                <label className="block text-xs font-medium text-slate-300">
                  {mode === "magnet"
                    ? t("quickAdd.magnetLabel")
                    : mode === "hoster"
                    ? t("quickAdd.hosterLabel")
                    : t("quickAdd.directLabel")}
                </label>
                <button
                  type="button"
                  onClick={handlePaste}
                  className="inline-flex items-center gap-1 rounded-md border border-indigo-500/35 bg-indigo-500/15 px-2.5 py-1 text-[11px] font-semibold text-indigo-200 hover:bg-indigo-500/25 cursor-pointer"
                >
                  <ClipboardPaste className="h-3 w-3" />
                  <span>{t("common.paste")}</span>
                </button>
              </div>
              <textarea
                rows={isMultiLink ? 4 : 3}
                dir={input.trim() ? "ltr" : undefined}
                value={input}
                onChange={(e) => setInput(e.target.value)}
                placeholder={
                  mode === "magnet" ? t("quickAdd.magnetPlaceholder") : "https://..."
                }
                autoFocus
                className="w-full rounded-xl border border-white/[0.1] bg-[#0b0e16] px-3 py-2.5 text-xs font-mono text-slate-100 placeholder:text-slate-500 focus:border-indigo-500 focus:outline-none resize-none"
              />
              <p className="mt-1 text-[10px] text-slate-500">
                {t("quickAdd.multiLinksHint")}
              </p>

              {isMultiLink && (
                <div className="mt-2.5 rounded-xl border border-[#E78A4E]/25 bg-[#0b0e16] overflow-hidden">
                  <div className="flex items-center justify-between gap-2 px-3 py-1.5 border-b border-white/[0.06] bg-white/[0.02] text-[11px]">
                    <span className="font-medium text-[#EAE0CC] tabular-nums">
                      {t("quickAdd.detectedLinks", {
                        selected: selectedLinks.length,
                        total: parsedLinks.length,
                      })}
                    </span>
                    <button
                      type="button"
                      onClick={toggleAllLinks}
                      className="text-[11px] font-medium text-[#E78A4E] hover:text-[#F09B63] cursor-pointer"
                    >
                      {selectedLinks.length === parsedLinks.length
                        ? t("common.deselectAll")
                        : t("common.selectAll")}
                    </button>
                  </div>
                  <div className="max-h-36 overflow-y-auto divide-y divide-white/[0.04]">
                    {parsedLinks.map((lnk, idx) => {
                      const checked = !uncheckedLinks.has(idx);
                      return (
                        <button
                          key={`${idx}:${lnk}`}
                          type="button"
                          onClick={() => toggleLinkIdx(idx)}
                          className={`w-full flex items-center gap-2 px-3 py-1.5 text-start text-[11px] transition-colors cursor-pointer ${
                            checked
                              ? "text-slate-200 hover:bg-white/[0.04]"
                              : "text-slate-500 line-through hover:bg-white/[0.03]"
                          }`}
                        >
                          {checked ? (
                            <CheckSquare className="h-3.5 w-3.5 text-[#E78A4E] shrink-0" />
                          ) : (
                            <Square className="h-3.5 w-3.5 text-slate-600 shrink-0" />
                          )}
                          <span dir="ltr" className="truncate font-mono" title={lnk}>
                            {linkShortLabel(lnk)}
                          </span>
                        </button>
                      );
                    })}
                  </div>
                </div>
              )}
            </div>
          )}

          {(mode === "magnet" || mode === "direct") && !isMultiLink && (
            <div>
              <label className="block text-xs font-medium text-slate-400 mb-1">
                {t("quickAdd.customName")}
              </label>
              <input
                type="text"
                value={customName}
                onChange={(e) => setCustomName(e.target.value)}
                placeholder={t("quickAdd.customNamePlaceholder")}
                className="w-full rounded-lg border border-white/[0.08] bg-[#0b0e16] px-3 py-2 text-xs text-slate-100 placeholder:text-slate-500 focus:border-indigo-500 focus:outline-none"
              />
            </div>
          )}

          <div className="flex flex-wrap items-center gap-4 text-xs text-slate-300">
            {(mode === "magnet" || mode === "hoster") && (
              <label className="inline-flex items-center gap-2 cursor-pointer">
                <input
                  type="checkbox"
                  checked={autoDownload}
                  onChange={(e) => setAutoDownload(e.target.checked)}
                  className="rounded border-white/20 bg-slate-800 accent-indigo-500"
                />
                <span>{t("quickAdd.autoDownload")}</span>
              </label>
            )}
            {(mode === "magnet" || mode === "torrent_file") && (
              <label className="inline-flex items-center gap-2 cursor-pointer">
                <input
                  type="checkbox"
                  checked={onlyIfCached}
                  onChange={(e) => setOnlyIfCached(e.target.checked)}
                  className="rounded border-white/20 bg-slate-800 accent-emerald-500"
                />
                <span>{t("quickAdd.onlyIfCached")}</span>
              </label>
            )}
          </div>

          <div className="flex items-center justify-end gap-2 pt-2">
            <button
              type="button"
              onClick={onClose}
              className="rounded-lg border border-white/[0.08] px-4 py-2 text-xs font-medium text-slate-300 hover:bg-white/[0.05] cursor-pointer"
            >
              {t("common.cancel")}
            </button>
            <button
              type="submit"
              disabled={busy || (isMultiLink && selectedLinks.length === 0)}
              className="db-press inline-flex items-center gap-2 rounded-lg bg-indigo-600 hover:bg-indigo-500 px-4 py-2 text-xs font-semibold text-white disabled:opacity-50 cursor-pointer"
            >
              {busy && <Loader2 className="h-3.5 w-3.5 animate-spin" />}
              <span>
                {isMultiLink
                  ? mode === "direct" || autoDownload
                    ? t("quickAdd.startSelected", { count: selectedLinks.length })
                    : t("quickAdd.sendSelected", { count: selectedLinks.length })
                  : mode === "direct"
                  ? t("quickAdd.startDownload")
                  : t("quickAdd.sendToDebrid")}
              </span>
            </button>
          </div>
        </form>
      </div>
    </div>
  );
}
