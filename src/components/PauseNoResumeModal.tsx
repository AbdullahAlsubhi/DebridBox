import { AlertTriangle, Pause, X } from "lucide-react";
import type { DownloadTask } from "../types";
import { formatBytes } from "../lib/format";
import { useI18n } from "../lib/i18n";

interface PauseNoResumeModalProps {
  task: DownloadTask | null;
  onKeepDownloading: () => void;
  onConfirmPause: (task: DownloadTask) => void;
}

export function PauseNoResumeModal({
  task,
  onKeepDownloading,
  onConfirmPause,
}: PauseNoResumeModalProps) {
  const { t } = useI18n();
  if (!task) return null;

  return (
    <div
      className="db-backdrop-enter fixed inset-0 z-[70] flex items-end sm:items-center justify-center bg-black/80 md:backdrop-blur-sm p-2 sm:p-4"
      onClick={onKeepDownloading}
    >
      <div
        role="dialog"
        aria-modal="true"
        aria-label={t("downloads.pauseWarnTitle")}
        onClick={(e) => e.stopPropagation()}
        className="db-modal-enter w-full max-w-md rounded-2xl border border-[#E78A4E]/35 bg-[#111622] shadow-2xl overflow-hidden"
      >
        <div className="flex items-start justify-between gap-3 px-5 py-4 border-b border-white/[0.08]">
          <div className="flex items-center gap-2.5">
            <div className="flex h-8 w-8 items-center justify-center rounded-xl bg-[#E78A4E]/15 border border-[#E78A4E]/35 shrink-0">
              <AlertTriangle className="h-4 w-4 text-[#E78A4E]" />
            </div>
            <h2 className="text-sm font-semibold text-white">
              {t("downloads.pauseWarnTitle")}
            </h2>
          </div>
          <button
            type="button"
            onClick={onKeepDownloading}
            aria-label={t("common.close")}
            className="rounded-lg p-1.5 text-slate-400 hover:text-white hover:bg-white/[0.06] cursor-pointer"
          >
            <X className="h-4 w-4" />
          </button>
        </div>

        <div className="p-5 space-y-4">
          <div dir="auto" className="rounded-xl border border-white/[0.08] bg-[#0b0e16] px-3 py-2 text-xs font-medium text-slate-200 break-all">
            {task.name}
          </div>

          <p className="text-xs leading-relaxed text-slate-300">
            {t("downloads.pauseWarnBody", {
              downloaded: formatBytes(task.downloaded_bytes),
            })}
          </p>

          <div className="flex flex-wrap items-center justify-end gap-2 pt-1">
            <button
              type="button"
              onClick={() => onConfirmPause(task)}
              className="db-press inline-flex items-center gap-1.5 rounded-lg border border-rose-500/35 bg-rose-500/10 hover:bg-rose-500/20 px-3.5 py-2 text-xs font-medium text-rose-200 cursor-pointer"
            >
              <Pause className="h-3.5 w-3.5" />
              <span>{t("downloads.pauseWarnConfirm")}</span>
            </button>
            <button
              type="button"
              onClick={onKeepDownloading}
              className="db-press rounded-lg bg-[#E78A4E] hover:bg-[#F09B63] px-4 py-2 text-xs font-semibold text-[#1B1B1E] cursor-pointer"
            >
              {t("downloads.pauseWarnKeep")}
            </button>
          </div>
        </div>
      </div>
    </div>
  );
}
