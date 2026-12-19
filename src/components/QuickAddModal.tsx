import { useState } from "react";
import { ClipboardPaste, FileUp, Globe, Link2, Loader2, Magnet, X } from "lucide-react";
import { api } from "../lib/api";
import { fileToBase64 } from "../lib/format";
import { useI18n } from "../lib/i18n";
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
  const { t } = useI18n();
  const [mode, setMode] = useState<AddMode>("magnet");
  const [input, setInput] = useState("");
  const [customName, setCustomName] = useState("");
  const [autoDownload, setAutoDownload] = useState(true);
  const [onlyIfCached, setOnlyIfCached] = useState(false);
  const [torrentFile, setTorrentFile] = useState<File | null>(null);
  const [busy, setBusy] = useState(false);

  if (!open) return null;

  const handleSubmit = async (e: React.FormEvent) => {
    e.preventDefault();
    setBusy(true);
    try {
      if (mode === "magnet") {
        const val = input.trim();
        if (!val) throw new Error(t("quickAdd.errMagnet"));
        const magnet = val.startsWith("magnet:")
          ? val
          : `magnet:?xt=urn:btih:${val}`;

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
        const val = input.trim();
        if (!val) throw new Error(t("quickAdd.errHoster"));
        let choice: SaveChoice | null = null;
        if (autoDownload) {
          choice = await requestSaveDir(val.split("/").pop() || "Debrid Link");
          if (choice === null) return;
        }
        const outcome = await api.addWebLink(
          val,
          autoDownload,
          choice?.dir ?? null,
          choice?.fetchSubtitles
        );
        onCloudAdded();
        if (outcome.started_downloads.length > 0) {
          onNotify("success", t("toast.unlockedDownloading"), outcome.started_downloads[0].name);
          onDownloadStarted();
        } else {
          onNotify("success", t("toast.webLinkSent"), outcome.added.message);
        }
      } else if (mode === "direct") {
        const val = input.trim();
        if (!val) throw new Error(t("quickAdd.errDirect"));
        const fallbackName = val.split("/").pop()?.split("?")[0] || "Direct Download";
        const choice = await requestSaveDir(customName.trim() || fallbackName);
        if (choice === null) return;
        const task = await api.enqueueDirectDownload({
          url: val,
          name: customName.trim() || null,
          saveDir: choice.dir,
          fetchSubtitles: choice.fetchSubtitles,
        });
        onNotify("success", t("toast.multiDownloadStarted"), task.name);
        onDownloadStarted();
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
                rows={3}
                dir={input.trim() ? "ltr" : undefined}
                value={input}
                onChange={(e) => setInput(e.target.value)}
                placeholder={
                  mode === "magnet" ? t("quickAdd.magnetPlaceholder") : "https://..."
                }
                autoFocus
                className="w-full rounded-xl border border-white/[0.1] bg-[#0b0e16] px-3 py-2.5 text-xs font-mono text-slate-100 placeholder:text-slate-500 focus:border-indigo-500 focus:outline-none resize-none"
              />
            </div>
          )}

          {(mode === "magnet" || mode === "direct") && (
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
              disabled={busy}
              className="db-press inline-flex items-center gap-2 rounded-lg bg-indigo-600 hover:bg-indigo-500 px-4 py-2 text-xs font-semibold text-white disabled:opacity-50 cursor-pointer"
            >
              {busy && <Loader2 className="h-3.5 w-3.5 animate-spin" />}
              <span>
                {mode === "direct" ? t("quickAdd.startDownload") : t("quickAdd.sendToDebrid")}
              </span>
            </button>
          </div>
        </form>
      </div>
    </div>
  );
}
