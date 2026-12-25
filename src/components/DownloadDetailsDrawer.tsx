import { useEffect, useState } from "react";
import {
  Activity,
  CheckCircle2,
  ClipboardCopy,
  FileArchive,
  FolderOpen,
  HardDrive,
  Loader2,
  ShieldCheck,
  ShieldX,
  WifiOff,
  X,
} from "lucide-react";
import type { ChecksumResult, DownloadEvent, DownloadTask, SpeedUnit } from "../types";
import { api } from "../lib/api";
import { useI18n } from "../lib/i18n";
import { formatBytes, formatEta, formatSpeed } from "../lib/format";

interface DownloadDetailsDrawerProps {
  task: DownloadTask | null;
  speedHistory: number[];
  speedUnit: SpeedUnit;
  onClose: () => void;
  onExtract?: (task: DownloadTask) => void;
  onCopyDebugReport: () => void;
  onNotify: (type: "success" | "error" | "info", title: string, detail?: string) => void;
}

const isArchiveName = (name: string) =>
  /\.(zip|7z|rar|tar|tar\.gz|tgz|tar\.xz|tar\.zst)$/i.test(name);

function SpeedSparkline({ samples, speedUnit }: { samples: number[]; speedUnit: SpeedUnit }) {
  const { t } = useI18n();
  const width = 380;
  const height = 74;
  const pad = 4;
  const data = samples.length >= 2 ? samples : [0, samples[0] ?? 0];
  const maxVal = Math.max(1024, ...data);
  const stepX = (width - pad * 2) / Math.max(1, data.length - 1);

  const points = data.map((v, i) => {
    const x = pad + i * stepX;
    const y = height - pad - (v / maxVal) * (height - pad * 2);
    return `${x.toFixed(1)},${y.toFixed(1)}`;
  });
  const linePath = `M ${points.join(" L ")}`;
  const areaPath = `${linePath} L ${(width - pad).toFixed(1)},${height - pad} L ${pad},${
    height - pad
  } Z`;
  const peak = Math.max(...data);

  return (
    <div className="rounded-xl border border-white/[0.08] bg-[#0b0e16] p-3 space-y-1.5">
      <div className="flex items-center justify-between text-[11px]">
        <span className="inline-flex items-center gap-1.5 font-semibold text-slate-300">
          <Activity className="h-3.5 w-3.5 text-emerald-400" />
          {t("drawer.liveSpeed")}
        </span>
        <span className="text-slate-400 tabular-nums">
          {t("drawer.peak")}{" "}
          <span dir="ltr" className="text-emerald-300 font-medium">
            {formatSpeed(peak, speedUnit)}
          </span>
        </span>
      </div>
      <svg
        viewBox={`0 0 ${width} ${height}`}
        className="w-full h-[74px] overflow-visible"
        preserveAspectRatio="none"
        aria-label={t("drawer.speedGraphAria")}
      >
        <defs>
          <linearGradient id="dbSparkFill" x1="0" y1="0" x2="0" y2="1">
            <stop offset="0%" stopColor="#E78A4E" stopOpacity="0.32" />
            <stop offset="100%" stopColor="#E78A4E" stopOpacity="0.02" />
          </linearGradient>
        </defs>
        <path d={areaPath} fill="url(#dbSparkFill)" />
        <path d={linePath} fill="none" stroke="#E78A4E" strokeWidth="2" strokeLinejoin="round" />
      </svg>
    </div>
  );
}

export function DownloadDetailsDrawer({
  task,
  speedHistory,
  speedUnit,
  onClose,
  onExtract,
  onCopyDebugReport,
  onNotify,
}: DownloadDetailsDrawerProps) {
  const { t } = useI18n();
  const [events, setEvents] = useState<DownloadEvent[]>([]);
  const [algo, setAlgo] = useState<"sha256" | "md5">("sha256");
  const [expectedHash, setExpectedHash] = useState("");
  const [checkingHash, setCheckingHash] = useState(false);
  const [hashResult, setHashResult] = useState<ChecksumResult | null>(null);

    useEffect(() => {
    setHashResult(null);
    const providerMd5 =
      task?.expected_md5?.trim() || task?.cloud_source?.expected_md5?.trim() || "";
    const isTorBoxCloudFile =
      task?.source_provider === "tor_box" &&
      Boolean(task?.cloud_source?.item_id) &&
      Boolean(task?.cloud_source?.file_id) &&
      !task?.cloud_source?.zip;
    if (providerMd5) {
      setAlgo("md5");
      setExpectedHash(providerMd5);
    } else if (isTorBoxCloudFile) {
      setAlgo("md5");
      setExpectedHash("");
    } else {
      setExpectedHash("");
    }
  }, [
    task?.id,
    task?.expected_md5,
    task?.cloud_source?.expected_md5,
    task?.source_provider,
    task?.cloud_source?.item_id,
    task?.cloud_source?.file_id,
    task?.cloud_source?.zip,
  ]);

  useEffect(() => {
    if (!task) return;
    let disposed = false;
    const load = () => {
      api
        .getDownloadEvents(task.id)
        .then((list) => {
          if (!disposed) setEvents(list);
        })
        .catch(() => {});
    };
    load();
    const timer = setInterval(load, 1000);
    return () => {
      disposed = true;
      clearInterval(timer);
    };
  }, [task?.id]);

  useEffect(() => {
    if (!task) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") onClose();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [task, onClose]);

  if (!task) return null;

  const pct =
    task.total_bytes > 0
      ? Math.min(100, (task.downloaded_bytes / task.total_bytes) * 100)
      : task.status === "completed"
      ? 100
      : 0;

  const providerMd5 =
    task.expected_md5?.trim() || task.cloud_source?.expected_md5?.trim() || "";

  const handleComputeChecksum = async () => {
    setCheckingHash(true);
    setHashResult(null);
    try {
      const trimmedExpected = expectedHash.trim();
      const useStoredTaskVerify =
        algo === "md5" &&
        ((providerMd5 && trimmedExpected.toLowerCase() === providerMd5.toLowerCase()) ||
          (!providerMd5 && !trimmedExpected));
      const res = useStoredTaskVerify
        ? await api.verifyDownloadIntegrity(task.id)
        : await api.verifyFileChecksum(task.file_path, algo, trimmedExpected || null);
      setHashResult(res);
    } catch (e) {
      onNotify("error", t("toast.checksumFailed"), String(e));
    } finally {
      setCheckingHash(false);
    }
  };

  const levelColor = (lvl: string) => {
    if (lvl === "error") return "text-rose-300";
    if (lvl === "warn") return "text-amber-300";
    return "text-slate-300";
  };

  return (
    <div
      className="db-backdrop-enter fixed inset-0 z-50 flex justify-end bg-black/70 md:backdrop-blur-xs"
      onClick={onClose}
    >
      <aside
        role="dialog"
        aria-label={t("drawer.aria")}
        onClick={(e) => e.stopPropagation()}
        className="db-drawer-enter h-full w-full max-w-lg border-s border-white/[0.1] bg-[#0f1420] shadow-2xl flex flex-col overflow-hidden"
      >
        {/* Header */}
        <div className="shrink-0 flex items-start justify-between gap-3 px-5 py-4 border-b border-white/[0.08] bg-[#111622]">
          <div className="min-w-0">
            <h2 dir="auto" className="text-sm font-semibold text-white break-all">{task.name}</h2>
            <p className="text-[11px] text-slate-400 mt-0.5 tabular-nums flex flex-wrap items-center gap-x-1.5 gap-y-0.5">
              <span dir="ltr">{pct.toFixed(1)}%</span>
              <span>•</span>
              <span dir="ltr">
                {formatBytes(task.downloaded_bytes)}
                {task.total_bytes > 0 ? ` / ${formatBytes(task.total_bytes)}` : ""}
              </span>
              {task.status === "downloading" && (
                <>
                  <span>•</span>
                  <span dir="ltr">{formatSpeed(task.speed_bytes_per_sec, speedUnit)}</span>
                  <span>•</span>
                  <span>{t("common.eta", { time: formatEta(task.eta_seconds) })}</span>
                </>
              )}
            </p>
          </div>
          <button
            type="button"
            onClick={onClose}
            aria-label={t("drawer.closeAria")}
            className="rounded-lg p-1.5 text-slate-400 hover:text-white hover:bg-white/[0.07] cursor-pointer shrink-0"
          >
            <X className="h-4 w-4" />
          </button>
        </div>

        {/* Scrollable Content */}
        <div className="flex-1 overflow-y-auto p-5 space-y-4">
          {task.waiting_for_network && (
            <div className="flex items-center gap-2 rounded-xl border border-amber-500/40 bg-amber-500/15 px-3.5 py-2.5 text-xs text-amber-200">
              <WifiOff className="h-4 w-4 text-amber-400 shrink-0 animate-pulse" />
              <span>{t("drawer.connectionDropped")}</span>
            </div>
          )}

          {/* Speed Sparkline */}
          <SpeedSparkline samples={speedHistory} speedUnit={speedUnit} />

          {/* Metadata Grid */}
          <div className="grid grid-cols-2 gap-2.5 text-xs">
            <div className="rounded-xl border border-white/[0.07] bg-[#0b0e16] px-3 py-2">
              <div className="text-[10px] uppercase tracking-wider text-slate-500">
                {t("drawer.cdnHost")}
              </div>
              <div
                dir="ltr"
                className="font-mono text-slate-200 truncate mt-0.5 text-start"
                title={task.remote_host ?? ""}
              >
                {task.remote_host || "—"}
              </div>
            </div>
            <div className="rounded-xl border border-white/[0.07] bg-[#0b0e16] px-3 py-2">
              <div className="text-[10px] uppercase tracking-wider text-slate-500">
                {t("drawer.mode")}
              </div>
              <div className="text-slate-200 mt-0.5">
                {task.supports_range
                  ? t("drawer.modeRange", { count: task.connections })
                  : t("drawer.modeSingleNoResume")}
                {task.is_sparse ? ` • ${t("drawer.sparse")}` : ""}
              </div>
            </div>
            <div className="col-span-2 rounded-xl border border-white/[0.07] bg-[#0b0e16] px-3 py-2">
              <div className="flex items-center justify-between">
                <span className="inline-flex items-center gap-1 text-[10px] uppercase tracking-wider text-slate-500">
                  <HardDrive className="h-3 w-3" />
                  {t("drawer.savePath")}
                </span>
                <button
                  type="button"
                  onClick={() => api.revealInFolder(task.file_path).catch(() => {})}
                  className="inline-flex items-center gap-1 text-[11px] text-indigo-300 hover:text-indigo-200 cursor-pointer"
                >
                  <FolderOpen className="h-3 w-3" />
                  {t("drawer.openFolder")}
                </button>
              </div>
              <div dir="ltr" className="font-mono text-[11px] text-slate-300 break-all mt-0.5 text-start">
                {task.file_path}
              </div>
            </div>
          </div>

          {/* Per-Segment Progress */}
          {task.segments.length > 0 && (
            <div className="rounded-xl border border-white/[0.07] bg-[#0b0e16] p-3.5 space-y-2">
              <div className="text-[11px] font-semibold uppercase tracking-wider text-slate-400">
                {t("drawer.segments", { count: task.segments.length })}
              </div>
              <div className="space-y-2 max-h-48 overflow-y-auto pe-1">
                {task.segments.map((seg) => {
                  const total = seg.end >= seg.start ? seg.end - seg.start + 1 : 1;
                  const frac = seg.done ? 1 : Math.max(0, Math.min(1, seg.downloaded / total));
                  return (
                    <div key={seg.index} className="space-y-1">
                      <div className="flex items-center justify-between text-[11px] tabular-nums">
                        <span className="text-slate-300 font-medium">
                          #{seg.index + 1}{" "}
                          <span dir="ltr" className="text-slate-500 font-mono text-[10px]">
                            {formatBytes(seg.start)}–{formatBytes(seg.end)}
                          </span>
                        </span>
                        <span dir="ltr" className={seg.done ? "text-emerald-300" : "text-slate-400"}>
                          {(frac * 100).toFixed(1)}%
                        </span>
                      </div>
                      <div className="h-1.5 w-full rounded-full bg-white/[0.06] overflow-hidden">
                        <div
                          className={`h-full w-full ltr:origin-left rtl:origin-right ${
                            seg.done ? "bg-emerald-400" : "bg-indigo-400"
                          }`}
                          style={{ transform: `scaleX(${frac})` }}
                        />
                      </div>
                    </div>
                  );
                })}
              </div>
            </div>
          )}

          {/* Event Timeline */}
          <div className="rounded-xl border border-white/[0.07] bg-[#0b0e16] p-3.5 space-y-2">
            <div className="text-[11px] font-semibold uppercase tracking-wider text-slate-400">
              {t("drawer.eventTimeline")}
            </div>
            {events.length === 0 ? (
              <p className="text-xs text-slate-500">
                {t("drawer.noEvents")}
              </p>
            ) : (
              <div dir="ltr" className="space-y-1.5 max-h-52 overflow-y-auto font-mono text-[11px] text-start">
                {events.map((ev, i) => (
                  <div key={`${ev.timestamp}-${i}`} className="flex gap-2 leading-snug">
                    <span className="text-slate-500 shrink-0">{ev.timestamp}</span>
                    <span className={levelColor(ev.level)}>{ev.message}</span>
                  </div>
                ))}
              </div>
            )}
          </div>

          {/* Checksum Verification (Completed Files) */}
          {task.status === "completed" && (
            <div className="rounded-xl border border-white/[0.07] bg-[#0b0e16] p-3.5 space-y-2.5">
              <div className="flex flex-wrap items-center justify-between gap-2">
                <div className="flex items-center gap-1.5 text-[11px] font-semibold uppercase tracking-wider text-slate-400">
                  <CheckCircle2 className="h-3.5 w-3.5 text-cyan-400" />
                  {t("drawer.verifyChecksum")}
                </div>
                {task.integrity_status === "verifying" && (
                  <span className="inline-flex items-center gap-1 rounded bg-indigo-500/20 px-1.5 py-0.5 text-[10px] font-semibold text-indigo-200">
                    <Loader2 className="h-3 w-3 animate-spin" />
                    {t("downloads.integrity.verifying")}
                  </span>
                )}
                {task.integrity_status === "verified" && (
                  <span className="inline-flex items-center gap-1 rounded bg-emerald-500/20 px-1.5 py-0.5 text-[10px] font-semibold text-emerald-300">
                    <ShieldCheck className="h-3 w-3" />
                    {t("downloads.integrity.verified")}
                  </span>
                )}
                {task.integrity_status === "mismatch" && (
                  <span className="inline-flex items-center gap-1 rounded bg-rose-500/20 px-1.5 py-0.5 text-[10px] font-semibold text-rose-300">
                    <ShieldX className="h-3 w-3" />
                    {t("downloads.integrity.mismatch")}
                  </span>
                )}
              </div>
              {providerMd5 && (
                <div className="rounded-lg border border-white/[0.07] bg-[#111622] px-2.5 py-1.5 flex items-center justify-between gap-2 text-[11px]">
                  <span className="text-slate-400 shrink-0">{t("drawer.providerMd5")}</span>
                  <code dir="ltr" className="font-mono text-slate-200 truncate select-all">
                    {providerMd5}
                  </code>
                </div>
              )}
              {task.integrity_status === "mismatch" && task.integrity_error && !hashResult && (
                <div className="rounded-lg border border-rose-500/35 bg-rose-500/10 px-2.5 py-1.5 text-[11px] text-rose-200 break-all">
                  {task.integrity_error}
                </div>
              )}
              <div className="space-y-2">
                <div>
                  <label className="block text-[11px] font-medium text-slate-300 mb-1">
                    {t("drawer.algoLabel")}
                  </label>
                  <div className="flex flex-wrap gap-2">
                    <select
                      value={algo}
                      onChange={(e) => setAlgo(e.target.value as "sha256" | "md5")}
                      className="min-h-[38px] md:min-h-0 rounded-lg border border-white/[0.1] bg-[#141a27] px-2.5 py-1.5 text-xs text-white focus:border-indigo-500 focus:outline-none"
                    >
                      <option value="sha256">SHA-256</option>
                      <option value="md5">MD5</option>
                    </select>
                    <input
                      dir="ltr"
                      type="text"
                      value={expectedHash}
                      onChange={(e) => setExpectedHash(e.target.value)}
                      placeholder={t("drawer.hashPlaceholder")}
                      className="flex-1 min-w-[140px] min-h-[38px] md:min-h-0 rounded-lg border border-white/[0.1] bg-[#111622] px-2.5 py-1.5 text-xs font-mono text-white placeholder:text-slate-500 focus:border-indigo-500 focus:outline-none"
                    />
                    <button
                      type="button"
                      onClick={handleComputeChecksum}
                      disabled={checkingHash || task.integrity_status === "verifying"}
                      className="min-h-[38px] md:min-h-0 inline-flex items-center gap-1 rounded-lg bg-indigo-600 hover:bg-indigo-500 px-3 py-1.5 text-xs font-semibold text-white disabled:opacity-50 cursor-pointer shrink-0"
                    >
                      {(checkingHash || task.integrity_status === "verifying") && (
                        <Loader2 className="h-3.5 w-3.5 animate-spin" />
                      )}
                      <span>{t("drawer.verify")}</span>
                    </button>
                  </div>
                </div>
                {hashResult && (
                  <div className="rounded-lg border border-white/[0.08] bg-[#111622] p-2.5 space-y-1.5">
                    <div className="flex items-center justify-between gap-2">
                      <span className="text-[10px] uppercase font-semibold text-slate-400">
                        {hashResult.algorithm}
                      </span>
                      {hashResult.expected_match === true && (
                        <span className="inline-flex items-center gap-1 rounded bg-emerald-500/20 px-1.5 py-0.5 text-[10px] font-semibold text-emerald-300">
                          <ShieldCheck className="h-3 w-3" />
                          {t("drawer.verifiedMatch")}
                        </span>
                      )}
                      {hashResult.expected_match === false && (
                        <span className="inline-flex items-center gap-1 rounded bg-rose-500/20 px-1.5 py-0.5 text-[10px] font-semibold text-rose-300">
                          <ShieldX className="h-3 w-3" />
                          {t("drawer.mismatch")}
                        </span>
                      )}
                    </div>
                    <div dir="ltr" className="font-mono text-[11px] text-slate-200 break-all select-all text-start">
                      {hashResult.digest}
                    </div>
                  </div>
                )}
              </div>
            </div>
          )}
        </div>

        {/* Footer Actions */}
        <div className="shrink-0 flex flex-wrap items-center justify-between gap-2 px-5 py-3.5 border-t border-white/[0.08] bg-[#111622]">
          <button
            type="button"
            onClick={onCopyDebugReport}
            className="inline-flex items-center gap-1.5 rounded-lg border border-white/[0.1] bg-white/[0.04] hover:bg-white/[0.09] px-3 py-1.5 text-xs font-medium text-slate-200 cursor-pointer"
          >
            <ClipboardCopy className="h-3.5 w-3.5 text-indigo-300" />
            <span>{t("drawer.copyDebugReport")}</span>
          </button>

          {task.status === "completed" && isArchiveName(task.name) && onExtract && (
            <button
              type="button"
              onClick={() => onExtract(task)}
              className="inline-flex items-center gap-1.5 rounded-lg bg-indigo-600 hover:bg-indigo-500 px-3 py-1.5 text-xs font-semibold text-white cursor-pointer"
            >
              <FileArchive className="h-3.5 w-3.5" />
              <span>{t("drawer.extractArchive")}</span>
            </button>
          )}
        </div>
      </aside>
    </div>
  );
}
