import { useState } from "react";
import { AlertTriangle, Loader2, Trash2, X } from "lucide-react";
import type { DownloadTask } from "../types";
import { formatBytes } from "../lib/format";
import { useI18n } from "../lib/i18n";

interface DeleteFileModalProps {
  task: DownloadTask | null;
  onClose: () => void;
  onDeleteFromDevice: (task: DownloadTask) => Promise<void>;
  onRemoveFromListOnly: (task: DownloadTask) => Promise<void>;
}

export function DeleteFileModal({
  task,
  onClose,
  onDeleteFromDevice,
  onRemoveFromListOnly,
}: DeleteFileModalProps) {
  const { t } = useI18n();
  const [busy, setBusy] = useState<"disk" | "list" | null>(null);

  if (!task) return null;

  const handleDisk = async () => {
    setBusy("disk");
    try {
      await onDeleteFromDevice(task);
      onClose();
    } finally {
      setBusy(null);
    }
  };

  const handleList = async () => {
    setBusy("list");
    try {
      await onRemoveFromListOnly(task);
      onClose();
    } finally {
      setBusy(null);
    }
  };

  return (
    <div
      className="db-backdrop-enter fixed inset-0 z-50 flex items-end sm:items-center justify-center bg-black/80 md:backdrop-blur-sm p-2 sm:p-4"
      onClick={() => {
        if (busy === null) onClose();
      }}
    >
      <div
        role="dialog"
        aria-modal="true"
        aria-label={t("deleteModal.title")}
        onClick={(e) => e.stopPropagation()}
        className="db-modal-enter w-full max-w-md rounded-2xl border border-rose-500/30 bg-[#111622] shadow-2xl overflow-hidden"
      >
        <div className="flex items-start justify-between gap-3 px-5 py-4 border-b border-white/[0.08]">
          <div className="flex items-center gap-2.5">
            <div className="flex h-8 w-8 items-center justify-center rounded-xl bg-rose-500/15 border border-rose-500/30 shrink-0">
              <AlertTriangle className="h-4 w-4 text-rose-400" />
            </div>
            <div>
              <h2 className="text-sm font-semibold text-white">{t("deleteModal.title")}</h2>
              <p className="text-[11px] text-slate-400">{t("deleteModal.subtitle")}</p>
            </div>
          </div>
          <button
            onClick={onClose}
            disabled={busy !== null}
            className="rounded-lg p-1.5 text-slate-400 hover:text-white hover:bg-white/[0.06] cursor-pointer"
          >
            <X className="h-4 w-4" />
          </button>
        </div>

        <div className="p-5 space-y-4">
          <div className="rounded-xl border border-white/[0.08] bg-[#0b0e16] p-3 space-y-1">
            <div dir="auto" className="text-xs font-semibold text-white break-all">{task.name}</div>
            <div dir="ltr" className="text-[11px] font-mono text-slate-400 break-all text-start">
              {task.file_path}
            </div>
            {(task.total_bytes > 0 || task.downloaded_bytes > 0) && (
              <div className="text-[11px] text-slate-500 tabular-nums pt-0.5">
                {t("deleteModal.size", { size: formatBytes(task.total_bytes || task.downloaded_bytes) })}
              </div>
            )}
          </div>

          <div className="flex flex-wrap items-center justify-end gap-2">
            <button
              type="button"
              onClick={onClose}
              disabled={busy !== null}
              className="rounded-lg border border-white/[0.08] px-3 py-2 text-xs font-medium text-slate-300 hover:bg-white/[0.05] disabled:opacity-50 cursor-pointer"
            >
              {t("common.cancel")}
            </button>
            <button
              type="button"
              onClick={handleList}
              disabled={busy !== null}
              className="inline-flex items-center gap-1.5 rounded-lg border border-white/[0.1] bg-white/[0.04] hover:bg-white/[0.09] px-3 py-2 text-xs font-medium text-slate-200 disabled:opacity-50 cursor-pointer"
            >
              {busy === "list" && <Loader2 className="h-3.5 w-3.5 animate-spin" />}
              <span>{t("deleteModal.removeListOnly")}</span>
            </button>
            <button
              type="button"
              onClick={handleDisk}
              disabled={busy !== null}
              className="db-press inline-flex items-center gap-1.5 rounded-lg bg-rose-600 hover:bg-rose-500 px-3.5 py-2 text-xs font-semibold text-white disabled:opacity-50 cursor-pointer"
            >
              {busy === "disk" ? (
                <Loader2 className="h-3.5 w-3.5 animate-spin" />
              ) : (
                <Trash2 className="h-3.5 w-3.5" />
              )}
              <span>{t("deleteModal.deleteFromDevice")}</span>
            </button>
          </div>
        </div>
      </div>
    </div>
  );
}
