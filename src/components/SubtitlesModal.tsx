import { useEffect, useState } from "react";
import {
  CheckCircle2,
  Crosshair,
  Download,
  FolderOpen,
  Loader2,
  RefreshCw,
  RotateCcw,
  Subtitles,
  Wand2,
  X,
} from "lucide-react";
import type { ExistingSubtitleInfo, SubtitleFetchReport } from "../types";
import { api } from "../lib/api";
import { COUNT_SUBTITLES, formatPlural, useI18n } from "../lib/i18n";
import { formatBytes } from "../lib/format";
import { BrandLoader } from "./BrandMark";

interface SubtitlesModalProps {
  target: { videoPath: string; taskId: string | null; title: string } | null;
  onClose: () => void;
  onNotify: (type: "success" | "error" | "info", title: string, detail?: string) => void;
}

export function SubtitlesModal({ target, onClose, onNotify }: SubtitlesModalProps) {
  const { t, lang } = useI18n();
  const [existing, setExisting] = useState<ExistingSubtitleInfo[]>([]);
  const [loadingList, setLoadingList] = useState(false);
  const [busyAction, setBusyAction] = useState<string | null>(null);
  const [lastReport, setLastReport] = useState<SubtitleFetchReport | null>(null);

  const refreshExisting = async (videoPath: string) => {
    setLoadingList(true);
    try {
      const list = await api.listVideoSubtitles(videoPath);
      setExisting(list);
    } catch {
      setExisting([]);
    } finally {
      setLoadingList(false);
    }
  };

  useEffect(() => {
    if (!target) {
      setLastReport(null);
      setExisting([]);
      return;
    }
    setLastReport(null);
    refreshExisting(target.videoPath);
  }, [target]);

  if (!target) return null;

  const handleFetchAndSync = async () => {
    setBusyAction("fetch");
    try {
      const report = await api.fetchSubtitlesForFile(target.videoPath, target.taskId);
      setLastReport(report);
      await refreshExisting(target.videoPath);
      if (report.downloaded.length > 0) {
        onNotify(
          "success",
          t("subs.savedFresh", {
            subs: formatPlural(lang, report.downloaded.length, COUNT_SUBTITLES),
          }),
          report.reference_source
            ? t("toast.syncRef", { ref: report.reference_source })
            : undefined
        );
      } else {
        onNotify(
          "info",
          t("toast.noNewSubs"),
          report.errors[0] || t("toast.noNewSubsHint")
        );
      }
    } catch (e) {
      onNotify("error", t("toast.subFetchFailed"), String(e));
    } finally {
      setBusyAction(null);
    }
  };

  const handleResyncExisting = async () => {
    setBusyAction("sync");
    try {
      const report = await api.resyncVideoSubtitles(target.videoPath, target.taskId);
      setLastReport(report);
      await refreshExisting(target.videoPath);
      const syncedCount = report.downloaded.filter((d) => d.synced).length;
      onNotify(
        "success",
        syncedCount > 0
          ? t("subs.autoSynced", { subs: formatPlural(lang, syncedCount, COUNT_SUBTITLES) })
          : t("toast.subsAlreadySynced"),
        report.reference_source ?? undefined
      );
    } catch (e) {
      onNotify("error", t("toast.autoSyncSkipped"), String(e));
    } finally {
      setBusyAction(null);
    }
  };

  const handleSyncOthersTo = async (sub: ExistingSubtitleInfo) => {
    setBusyAction(`ref:${sub.file_path}`);
    try {
      const report = await api.syncSubtitlesToReference(
        target.videoPath,
        sub.file_path,
        target.taskId
      );
      setLastReport(report);
      await refreshExisting(target.videoPath);
      const syncedCount = report.downloaded.filter((d) => d.synced).length;
      onNotify(
        "success",
        syncedCount > 0
          ? t("subs.syncedTo", {
              subs: formatPlural(lang, syncedCount, COUNT_SUBTITLES),
              file: sub.file_name,
            })
          : t("subs.alreadyMatch", { file: sub.file_name })
      );
    } catch (e) {
      onNotify("error", t("toast.syncRefFailed"), String(e));
    } finally {
      setBusyAction(null);
    }
  };

  const handleNudge = async (sub: ExistingSubtitleInfo, offsetMs: number) => {
    setBusyAction(`nudge:${sub.file_path}`);
    try {
      const msg = await api.nudgeSubtitleFile(sub.file_path, offsetMs);
      await refreshExisting(target.videoPath);
      onNotify("success", msg);
    } catch (e) {
      onNotify("error", t("toast.shiftSubFailed"), String(e));
    } finally {
      setBusyAction(null);
    }
  };

  const handleRestore = async (sub: ExistingSubtitleInfo) => {
    setBusyAction(`restore:${sub.file_path}`);
    try {
      const msg = await api.restoreSubtitleBackup(sub.file_path);
      await refreshExisting(target.videoPath);
      onNotify("success", msg);
    } catch (e) {
      onNotify("error", t("toast.restoreFailed"), String(e));
    } finally {
      setBusyAction(null);
    }
  };

  return (
    <div
      className="db-backdrop-enter fixed inset-0 z-50 flex items-end sm:items-center justify-center bg-black/80 md:backdrop-blur-sm p-2 sm:p-4"
      onClick={() => {
        if (busyAction === null) onClose();
      }}
    >
      <div
        role="dialog"
        aria-modal="true"
        aria-label={t("subs.title")}
        onClick={(e) => e.stopPropagation()}
        className="db-modal-enter w-full max-w-2xl max-h-[88vh] flex flex-col rounded-2xl border border-white/[0.12] bg-[#111622] shadow-2xl overflow-hidden"
      >
        {/* Header */}
        <div className="flex items-start justify-between gap-3 px-5 py-4 border-b border-white/[0.08]">
          <div className="min-w-0">
            <div className="flex items-center gap-2">
              <Subtitles className="h-4 w-4 text-amber-400 shrink-0" />
              <h2 className="text-sm font-semibold text-white">
                {t("subs.title")}
              </h2>
            </div>
            <p dir="auto" className="text-xs text-slate-400 truncate mt-0.5" title={target.videoPath}>
              {target.title}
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

        {/* Action Toolbar */}
        <div className="flex flex-wrap items-center justify-between gap-2 px-5 py-3 border-b border-white/[0.07] bg-[#0d111a]">
          <div className="flex flex-wrap items-center gap-2">
            <button
              onClick={handleFetchAndSync}
              disabled={busyAction !== null}
              className="inline-flex items-center gap-1.5 rounded-lg bg-amber-600 hover:bg-amber-500 px-3.5 py-2 text-xs font-semibold text-white disabled:opacity-50 cursor-pointer"
            >
              {busyAction === "fetch" ? (
                <Loader2 className="h-3.5 w-3.5 animate-spin" />
              ) : (
                <Download className="h-3.5 w-3.5" />
              )}
              <span>{t("subs.fetchFresh")}</span>
            </button>

            <button
              onClick={handleResyncExisting}
              disabled={busyAction !== null || existing.length === 0}
              className="inline-flex items-center gap-1.5 rounded-lg border border-emerald-500/40 bg-emerald-500/15 hover:bg-emerald-500/25 px-3.5 py-2 text-xs font-semibold text-emerald-200 disabled:opacity-40 cursor-pointer"
            >
              {busyAction === "sync" ? (
                <Loader2 className="h-3.5 w-3.5 animate-spin" />
              ) : (
                <Wand2 className="h-3.5 w-3.5" />
              )}
              <span>{t("subs.autoSyncExisting")}</span>
            </button>
          </div>

          <div className="flex items-center gap-2">
            <span className="rounded-md border border-emerald-500/30 bg-emerald-500/10 px-2 py-0.5 text-[10px] font-semibold text-emerald-300">
              {t("subs.autoSyncReady")}
            </span>
            <button
              onClick={() => api.revealInFolder(target.videoPath)}
              title={t("subs.openVideoFolder")}
              className="rounded-lg border border-white/[0.08] p-1.5 text-slate-400 hover:text-white hover:bg-white/[0.06] cursor-pointer"
            >
              <FolderOpen className="h-3.5 w-3.5" />
            </button>
          </div>
        </div>

        {/* Body */}
        <div className="flex-1 overflow-y-auto p-5 space-y-4">
          {/* Last Sync Report Breakdown */}
          {lastReport && (
            <div className="rounded-xl border border-indigo-500/30 bg-indigo-500/10 p-3.5 space-y-2">
              <div className="flex flex-wrap items-center justify-between gap-2 text-xs">
                <span className="font-semibold text-indigo-200">
                  {t("subs.syncReport")} {lastReport.imdb_id ? `(${lastReport.imdb_id})` : ""}
                </span>
                <span className="text-[11px] text-cyan-300 font-medium">
                  {t("subs.reference")}{" "}
                  {lastReport.reference_source ?? t("subs.noReference")}
                </span>
              </div>
              {lastReport.downloaded.length > 0 && (
                <div className="space-y-1.5">
                  {lastReport.downloaded.map((r, i) => (
                    <div
                      key={`${r.file_name}-${i}`}
                      className="flex flex-wrap items-center justify-between gap-2 rounded-lg bg-black/30 px-3 py-2 text-[11px]"
                    >
                      <div className="min-w-0 flex-1">
                        <div dir="ltr" className="font-mono text-slate-100 truncate text-start">
                          {r.file_name}
                        </div>
                        <div dir="auto" className="text-slate-400 truncate">
                          {r.source} • {r.release_name}
                        </div>
                      </div>
                      <span
                        className={`rounded border px-2 py-0.5 font-semibold shrink-0 ${
                          r.synced
                            ? "border-emerald-500/40 bg-emerald-500/20 text-emerald-300"
                            : r.hash_matched
                            ? "border-cyan-500/40 bg-cyan-500/15 text-cyan-300"
                            : "border-white/[0.1] bg-white/[0.05] text-slate-300"
                        }`}
                      >
                        {r.sync_note}
                      </span>
                    </div>
                  ))}
                </div>
              )}
              {lastReport.errors.length > 0 && (
                <div className="text-[11px] text-amber-300">
                  {lastReport.errors.join(" • ")}
                </div>
              )}
            </div>
          )}

          {/* Existing Subtitle Files Next to Video + Sync-To-This + Manual Nudge + Undo */}
          <div className="space-y-2">
            <div className="flex items-center justify-between">
              <h3 className="text-xs font-semibold text-slate-300">
                {t("subs.filesInFolder", { count: existing.length })}
              </h3>
              <button
                onClick={() => refreshExisting(target.videoPath)}
                className="inline-flex items-center gap-1 text-[11px] text-slate-400 hover:text-white cursor-pointer"
              >
                <RefreshCw className={`h-3 w-3 ${loadingList ? "animate-spin" : ""}`} />
                <span>{t("common.refresh")}</span>
              </button>
            </div>

            {loadingList && existing.length === 0 ? (
              <div className="py-10 flex items-center justify-center">
                <BrandLoader size={40} label={t("subs.scanning")} />
              </div>
            ) : existing.length === 0 ? (
              <div className="rounded-xl border border-dashed border-white/[0.1] p-6 text-center text-xs text-slate-500">
                {t("subs.emptyBefore")}{" "}
                <span className="text-amber-300 font-medium">{t("subs.fetchFresh")}</span>{" "}
                {t("subs.emptyAfter")}
              </div>
            ) : (
              <div className="space-y-2">
                {existing.map((sub) => (
                  <div
                    key={sub.file_path}
                    className="rounded-xl border border-white/[0.08] bg-[#0b0e16] px-3.5 py-3 space-y-2.5"
                  >
                    <div className="flex flex-wrap items-center justify-between gap-2">
                      <div className="flex items-center gap-2 min-w-0">
                        <CheckCircle2 className="h-3.5 w-3.5 text-emerald-400 shrink-0" />
                        <span
                          dir="ltr"
                          className="text-xs font-mono text-slate-100 truncate text-start"
                          title={sub.file_name}
                        >
                          {sub.file_name}
                        </span>
                      </div>
                      <div className="flex items-center gap-2 shrink-0">
                        <span className="text-[11px] text-slate-500 tabular-nums">
                          {t("subs.lines", { count: sub.cue_count })} •{" "}
                          <span dir="ltr">{formatBytes(sub.size_bytes)}</span>
                        </span>
                        {existing.length > 1 && (
                          <button
                            onClick={() => handleSyncOthersTo(sub)}
                            disabled={busyAction !== null}
                            title={t("subs.syncOthersTitle")}
                            className="inline-flex items-center gap-1 rounded-md border border-cyan-500/35 bg-cyan-500/10 hover:bg-cyan-500/20 px-2 py-0.5 text-[10px] font-semibold text-cyan-300 disabled:opacity-40 cursor-pointer"
                          >
                            {busyAction === `ref:${sub.file_path}` ? (
                              <Loader2 className="h-3 w-3 animate-spin" />
                            ) : (
                              <Crosshair className="h-3 w-3" />
                            )}
                            <span>{t("subs.syncOthers")}</span>
                          </button>
                        )}
                        {sub.has_backup && (
                          <button
                            onClick={() => handleRestore(sub)}
                            disabled={busyAction !== null}
                            title={t("subs.undoTitle")}
                            className="inline-flex items-center gap-1 rounded-md border border-amber-500/35 bg-amber-500/10 hover:bg-amber-500/20 px-2 py-0.5 text-[10px] font-semibold text-amber-200 disabled:opacity-40 cursor-pointer"
                          >
                            <RotateCcw className="h-3 w-3" />
                            <span>{t("common.undo")}</span>
                          </button>
                        )}
                      </div>
                    </div>

                    {/* Manual Fine-Tune Nudge Controls */}
                    <div className="flex flex-wrap items-center gap-1 text-[11px]">
                      <span className="text-slate-500 me-1">{t("subs.shift")}</span>
                      <div dir="ltr" className="inline-flex flex-wrap items-center gap-1">
                        {[-5000, -1000, -500, -200, 200, 500, 1000, 5000].map((ms) => (
                          <button
                            key={ms}
                            onClick={() => handleNudge(sub, ms)}
                            disabled={busyAction !== null}
                            className="rounded border border-white/[0.09] bg-white/[0.04] hover:bg-indigo-500/20 hover:text-indigo-200 px-1.5 py-0.5 font-mono text-slate-300 disabled:opacity-40 cursor-pointer"
                          >
                            {ms > 0 ? `+${ms / 1000}s` : `${ms / 1000}s`}
                          </button>
                        ))}
                      </div>
                    </div>
                  </div>
                ))}
              </div>
            )}
          </div>
        </div>
      </div>
    </div>
  );
}
