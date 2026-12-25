import { memo, useCallback, useEffect, useMemo, useRef, useState } from "react";
import {
  ArrowUpDown,
  ArrowUpToLine,
  CheckCircle2,
  CheckSquare,
  ChevronDown,
  ChevronRight,
  ChevronUp,
  ClipboardCopy,
  Clock,
  Download,
  ExternalLink,
  File,
  FileArchive,
  FileText,
  Film,
  FolderOpen,
  Gauge,
  GripVertical,
  Image as ImageIcon,
  Info,
  Layers,
  LayoutList,
  List,
  ListOrdered,
  Loader2,
  Package,
  Pause,
  Play,
  Plus,
  Power,
  RotateCcw,
  ShieldAlert,
  ShieldCheck,
  Square,
  Subtitles,
  Trash2,
  WifiOff,
  X,
} from "lucide-react";
import type {
  DownloadStatus,
  DownloadTask,
  DownloadsSnapshot,
  PowerAction,
  SpeedUnit,
} from "../types";
import { api } from "../lib/api";
import {
  formatBytes,
  formatCompletedAtFull,
  formatCompletedAtShort,
  formatEta,
  formatSpeed,
  providerAccent,
  providerDisplayName,
} from "../lib/format";
import { DeleteFileModal } from "../components/DeleteFileModal";
import { DownloadDetailsDrawer } from "../components/DownloadDetailsDrawer";
import { PauseNoResumeModal } from "../components/PauseNoResumeModal";
import { COUNT_DOWNLOADS, COUNT_ITEMS, formatPlural, useI18n, type TranslationKey } from "../lib/i18n";

interface DownloadsViewProps {
  snapshot: DownloadsSnapshot;
  speedUnit: SpeedUnit;
  maxConcurrent: number;
  defaultDownloadDir?: string;
  onToggleOneByOne: () => void;
  isAndroid?: boolean;
  powerAction: PowerAction;
  onPowerActionChange: (action: PowerAction) => void;
  onOpenQuickAdd: () => void;
  onOpenSubtitles: (target: { videoPath: string; taskId: string | null; title: string }) => void;
  onNotify: (type: "success" | "error" | "info", title: string, detail?: string) => void;
}

type DlFilter = "all" | "active" | "completed" | "failed";
type DlSort = "queue" | "folder" | "name" | "size" | "progress" | "newest";
type DlViewMode = "cards" | "compact";
type DropZoneId = "downloading" | "queued" | "paused";

function compactSourceLabel(provider: DownloadTask["source_provider"]): string {
  switch (provider) {
    case "tor_box":
      return "TorBox";
    case "real_debrid":
      return "RD";
    case "all_debrid":
      return "AD";
    case "premiumize":
      return "PM";
    default:
      return "Web";
  }
}

function CompactFileIcon({ name }: { name: string }) {
  const lower = name.toLowerCase();
  if (/\.(mkv|mp4|avi|mov|m4v|webm|ts|m2ts|wmv|flv)$/.test(lower)) {
    return <Film className="h-3.5 w-3.5 text-[#E78A4E] shrink-0" />;
  }
  if (/\.(zip|7z|rar|tar|tar\.gz|tgz|tar\.xz|tar\.zst)$/.test(lower)) {
    return <FileArchive className="h-3.5 w-3.5 text-[#D4BE98] shrink-0" />;
  }
  if (/\.(pdf|doc|docx|txt|md|epub|xls|xlsx|ppt|pptx)$/.test(lower)) {
    return <FileText className="h-3.5 w-3.5 text-rose-300 shrink-0" />;
  }
  if (/\.(png|jpg|jpeg|webp|gif|bmp|svg|avif)$/.test(lower)) {
    return <ImageIcon className="h-3.5 w-3.5 text-cyan-300 shrink-0" />;
  }
  if (/\.(exe|msi|apk|iso|dmg|deb|rpm|appimage)$/.test(lower)) {
    return <Package className="h-3.5 w-3.5 text-indigo-300 shrink-0" />;
  }
  return <File className="h-3.5 w-3.5 text-slate-400 shrink-0" />;
}

interface PointerDragState {
  task: DownloadTask;
  x: number;
  y: number;
  offsetX: number;
  offsetY: number;
  width: number;
}

function queueOrderVal(t: DownloadTask): number {
  return typeof t.queue_order === "number" ? t.queue_order : 0;
}

function normalizeFolderKey(dir: string): string {
  return (dir || "").trim().replace(/[\\/]+$/, "").toLowerCase();
}

function folderLeafName(dir: string): string {
  const clean = (dir || "").trim().replace(/[\\/]+$/, "");
  if (!clean) return "";
  const parts = clean.split(/[\\/]/).filter(Boolean);
  return parts[parts.length - 1] || clean;
}

interface DownloadPackGroup {
  kind: "group";
  key: string;
  title: string;
  saveDir: string;
  sourceProvider: DownloadTask["source_provider"];
  tasks: DownloadTask[];
  downloadingCount: number;
  queuedCount: number;
  pausedCount: number;
  completedCount: number;
  failedCount: number;
  totalBytes: number;
  downloadedBytes: number;
  speedBps: number;
  etaSeconds: number | null;
  completedAt: string | null;
  overallStatus: DownloadStatus;
}

type DownloadListEntry =
  | { kind: "single"; task: DownloadTask }
  | DownloadPackGroup;

const GENERIC_FOLDER_NAMES = new Set([
  "debridrelay",
  "debridbox",
  "downloads",
  "download",
  "movies",
  "tv",
  "shows",
  "anime",
  "games",
  "software",
  "music",
]);

function getPackGroupKey(task: DownloadTask, defaultDirNorm: string): string | null {
  if (task.cloud_source && !task.cloud_source.zip && task.cloud_source.item_id) {
    return `cloud:${task.cloud_source.account_id}:${task.cloud_source.item_id}`;
  }
  const saveNorm = normalizeFolderKey(task.save_dir);
  if (!saveNorm || !defaultDirNorm) return null;
  if (
    saveNorm.startsWith(`${defaultDirNorm}\\`) ||
    saveNorm.startsWith(`${defaultDirNorm}/`)
  ) {
    // Group files placed inside a dedicated pack subfolder under the default download dir
    const rel = saveNorm.slice(defaultDirNorm.length + 1);
    const firstSeg = rel.split(/[\\/]/)[0];
    if (firstSeg && !GENERIC_FOLDER_NAMES.has(firstSeg)) {
      return `subdir:${defaultDirNorm}/${firstSeg}`;
    }
    if (rel.includes("\\") || rel.includes("/")) {
      return `subdir:${saveNorm}`;
    }
  }
  return null;
}

function longestCommonPrefix(names: string[]): string {
  if (names.length < 2) return "";
  let prefix = names[0];
  for (let i = 1; i < names.length; i++) {
    const cur = names[i];
    let j = 0;
    const max = Math.min(prefix.length, cur.length);
    while (j < max && prefix[j].toLowerCase() === cur[j].toLowerCase()) j++;
    prefix = prefix.slice(0, j);
    if (prefix.length < 6) return "";
  }
  return prefix.replace(/[\s._\-[({]+$/, "").trim();
}

function relativeSubfolderLabel(task: DownloadTask): string | null {
  const base = (task.save_dir || "").trim().replace(/[\\/]+$/, "");
  const full = (task.file_path || "").trim();
  if (!base || !full) return null;
  const baseNorm = base.replace(/\\/g, "/").toLowerCase();
  const fullSlash = full.replace(/\\/g, "/");
  const fullNorm = fullSlash.toLowerCase();
  if (!fullNorm.startsWith(`${baseNorm}/`)) return null;
  const rel = fullSlash.slice(baseNorm.length + 1);
  const lastSlash = rel.lastIndexOf("/");
  if (lastSlash <= 0) return null;
  return rel.slice(0, lastSlash + 1);
}

function derivePackTitle(tasks: DownloadTask[], defaultDirNorm: string): string {
  const first = tasks[0];
  if (!first) return "Download Pack";
  // Pick the shallowest non-generic save_dir across the pack so a child inside a nested subfolder
  // (e.g. `MD5/`) can never hijack the pack title.
  let bestSaveDir = first.save_dir;
  let bestDepth = (first.save_dir || "").split(/[\\/]/).filter(Boolean).length;
  for (const t of tasks) {
    const d = (t.save_dir || "").split(/[\\/]/).filter(Boolean).length;
    if (d > 0 && d < bestDepth) {
      bestDepth = d;
      bestSaveDir = t.save_dir;
    }
  }
  const saveNorm = normalizeFolderKey(bestSaveDir);
  const leaf = folderLeafName(bestSaveDir);
  if (
    leaf &&
    saveNorm !== defaultDirNorm &&
    !GENERIC_FOLDER_NAMES.has(leaf.toLowerCase())
  ) {
    return leaf;
  }
  const common = longestCommonPrefix(tasks.map((t) => t.name));
  if (common.length >= 6) return common;
  return first.name;
}

function packChildStatusRank(status: DownloadStatus): number {
  switch (status) {
    case "downloading":
    case "starting":
      return 0;
    case "queued":
      return 1;
    case "paused":
      return 2;
    case "failed":
    case "cancelled":
      return 3;
    case "completed":
      return 4;
  }
}

function buildGroupedEntries(
  tasks: DownloadTask[],
  defaultDownloadDir?: string
): DownloadListEntry[] {
  const defaultDirNorm = normalizeFolderKey(defaultDownloadDir ?? "");
  const buckets = new Map<string, DownloadTask[]>();
  for (const task of tasks) {
    const key = getPackGroupKey(task, defaultDirNorm);
    if (!key) continue;
    const arr = buckets.get(key);
    if (arr) arr.push(task);
    else buckets.set(key, [task]);
  }

  const emittedGroups = new Set<string>();
  const entries: DownloadListEntry[] = [];

  for (const task of tasks) {
    const key = getPackGroupKey(task, defaultDirNorm);
    const groupTasks = key ? buckets.get(key) : undefined;
    if (!key || !groupTasks || groupTasks.length < 2) {
      entries.push({ kind: "single", task });
      continue;
    }
    if (emittedGroups.has(key)) continue;
    emittedGroups.add(key);

    const sortedChildren = [...groupTasks].sort((a, b) => {
      const ra = packChildStatusRank(a.status);
      const rb = packChildStatusRank(b.status);
      if (ra !== rb) return ra - rb;
      const oa = queueOrderVal(a);
      const ob = queueOrderVal(b);
      if (oa !== ob) return oa - ob;
      return a.name.localeCompare(b.name);
    });

    let downloadingCount = 0;
    let queuedCount = 0;
    let pausedCount = 0;
    let completedCount = 0;
    let failedCount = 0;
    let totalBytes = 0;
    let downloadedBytes = 0;
    let speedBps = 0;
    let latestCompletedAt: string | null = null;

    for (const item of sortedChildren) {
      if (item.status === "downloading" || item.status === "starting") downloadingCount++;
      else if (item.status === "queued") queuedCount++;
      else if (item.status === "paused") pausedCount++;
      else if (item.status === "completed") completedCount++;
      else failedCount++;

      const itemTotal = item.total_bytes > 0 ? item.total_bytes : item.downloaded_bytes;
      totalBytes += itemTotal;
      downloadedBytes += item.status === "completed" ? itemTotal : item.downloaded_bytes;
      if (item.status === "downloading" || item.status === "starting") {
        speedBps += item.speed_bytes_per_sec || 0;
      }
      if (item.completed_at && (!latestCompletedAt || item.completed_at > latestCompletedAt)) {
        latestCompletedAt = item.completed_at;
      }
    }

    const overallStatus: DownloadStatus =
      downloadingCount > 0
        ? "downloading"
        : queuedCount > 0
        ? "queued"
        : pausedCount > 0
        ? "paused"
        : failedCount > 0
        ? "failed"
        : "completed";

    const remainingBytes = Math.max(0, totalBytes - downloadedBytes);
    const etaSeconds =
      speedBps > 0 && remainingBytes > 0 ? Math.round(remainingBytes / speedBps) : null;

    entries.push({
      kind: "group",
      key,
      title: derivePackTitle(sortedChildren, defaultDirNorm),
      saveDir: sortedChildren[0].save_dir,
      sourceProvider: sortedChildren[0].source_provider,
      tasks: sortedChildren,
      downloadingCount,
      queuedCount,
      pausedCount,
      completedCount,
      failedCount,
      totalBytes,
      downloadedBytes,
      speedBps,
      etaSeconds,
      completedAt: latestCompletedAt,
      overallStatus,
    });
  }

  return entries;
}

function taskProgressFraction(t: DownloadTask): number {
  if (t.status === "completed") return 1;
  if (t.total_bytes > 0) return Math.min(1, t.downloaded_bytes / t.total_bytes);
  return 0;
}

function statusColor(status: DownloadStatus) {
  switch (status) {
    case "downloading":
      return "text-emerald-300 bg-emerald-500/15 border-emerald-500/30";
    case "starting":
    case "queued":
      return "text-indigo-300 bg-indigo-500/15 border-indigo-500/30";
    case "paused":
      return "text-amber-300 bg-amber-500/15 border-amber-500/30";
    case "completed":
      return "text-cyan-300 bg-cyan-500/15 border-cyan-500/30";
    case "failed":
    case "cancelled":
      return "text-rose-300 bg-rose-500/15 border-rose-500/30";
  }
}

export const DownloadsView = memo(function DownloadsView({
  snapshot,
  speedUnit,
  maxConcurrent,
  defaultDownloadDir = "",
  onToggleOneByOne,
  isAndroid = false,
  powerAction,
  onPowerActionChange,
  onOpenQuickAdd,
  onOpenSubtitles,
  onNotify,
}: DownloadsViewProps) {
  const { lang, t } = useI18n();
  const [filter, setFilter] = useState<DlFilter>("all");
  const [sortBy, setSortBy] = useState<DlSort>(() => {
    try {
      const saved = localStorage.getItem("debridrelay_downloads_sort");
      if (
        saved === "queue" ||
        saved === "folder" ||
        saved === "name" ||
        saved === "size" ||
        saved === "progress" ||
        saved === "newest"
      ) {
        return saved;
      }
    } catch {
      // ignore
    }
    return "queue";
  });
  const handleSortChange = useCallback((next: DlSort) => {
    setSortBy(next);
    try {
      localStorage.setItem("debridrelay_downloads_sort", next);
    } catch {
      // ignore
    }
  }, []);
  const [viewMode, setViewMode] = useState<DlViewMode>(() => {
    try {
      const saved = localStorage.getItem("debridrelay_downloads_view");
      if (saved === "compact" || saved === "cards") return saved;
    } catch {
      // ignore
    }
    return "cards";
  });
  const handleViewModeChange = useCallback((next: DlViewMode) => {
    setViewMode(next);
    try {
      localStorage.setItem("debridrelay_downloads_view", next);
    } catch {
      // ignore
    }
  }, []);
  const isCompact = viewMode === "compact";
  const listGroupCls = isCompact
    ? "rounded-xl border border-white/[0.07] bg-[#111622] divide-y divide-white/[0.05] overflow-hidden"
    : "space-y-2.5";
  const [deleteTarget, setDeleteTarget] = useState<DownloadTask | null>(null);
  const [pauseWarnTarget, setPauseWarnTarget] = useState<DownloadTask | null>(null);
  const [detailsTaskId, setDetailsTaskId] = useState<string | null>(null);
  const [selectedId, setSelectedId] = useState<string | null>(null);
  const [checkedIds, setCheckedIds] = useState<Set<string>>(new Set());
  const [expandedPacks, setExpandedPacks] = useState<Set<string>>(new Set());
  const [confirmPackDeleteKey, setConfirmPackDeleteKey] = useState<string | null>(null);
  const [confirmBulkDeleteDisk, setConfirmBulkDeleteDisk] = useState(false);
  const [bulkBusy, setBulkBusy] = useState<"list" | "disk" | null>(null);
  const [pointerDrag, setPointerDrag] = useState<PointerDragState | null>(null);
  const draggingId = pointerDrag?.task.id ?? null;
  const [dropIndicator, setDropIndicator] = useState<{
    targetId: string;
    pos: "before" | "after";
  } | null>(null);
  const [dropZoneHover, setDropZoneHover] = useState<DropZoneId | null>(null);
  const speedHistoryRef = useRef<Map<string, number[]>>(new Map());
  const listScrollRef = useRef<HTMLDivElement | null>(null);
  const lastCheckedIdRef = useRef<string | null>(null);
  const suppressClickUntilRef = useRef<number>(0);
  const dropIndicatorRef = useRef<{ targetId: string; pos: "before" | "after" } | null>(null);
  const dropZoneHoverRef = useRef<DropZoneId | null>(null);
  const isOneByOne = maxConcurrent <= 1;

  // Record lightweight 40-sample sparkline history per task without adding backend IPC overhead
  useEffect(() => {
    const map = speedHistoryRef.current;
    const seen = new Set<string>();
    for (const t of snapshot.tasks) {
      seen.add(t.id);
      if (t.status === "downloading" || t.status === "starting") {
        const arr = map.get(t.id) ?? [];
        const next = [...arr.slice(-39), t.speed_bytes_per_sec];
        map.set(t.id, next);
      }
    }
    for (const key of map.keys()) {
      if (!seen.has(key)) map.delete(key);
    }
  }, [snapshot]);

  // Register Android back-button handler while details drawer is open
  useEffect(() => {
    window.__debridrelayCloseDetailsDrawer = () => {
      if (detailsTaskId !== null) {
        setDetailsTaskId(null);
        return true;
      }
      return false;
    };
    window.__debridrelayToggleDetailsDrawer = () => {
      if (detailsTaskId !== null) {
        setDetailsTaskId(null);
      } else {
        const pick = selectedId ?? snapshot.tasks[0]?.id ?? null;
        if (pick) setDetailsTaskId(pick);
      }
    };
    window.__debridrelayToggleSelectedDownload = () => {
      const target =
        snapshot.tasks.find((t) => t.id === selectedId) ??
        snapshot.tasks.find((t) => ["downloading", "starting", "queued", "paused"].includes(t.status));
      if (!target) return;
      if (["downloading", "starting", "queued"].includes(target.status)) {
        api.pauseDownload(target.id).catch(() => {});
      } else if (["paused", "failed", "cancelled"].includes(target.status)) {
        api.resumeDownload(target.id).catch(() => {});
      }
    };
    return () => {
      delete window.__debridrelayCloseDetailsDrawer;
      delete window.__debridrelayToggleDetailsDrawer;
      delete window.__debridrelayToggleSelectedDownload;
    };
  }, [detailsTaskId, selectedId, snapshot.tasks]);

  const detailsTask = useMemo(
    () => snapshot.tasks.find((t) => t.id === detailsTaskId) ?? null,
    [snapshot.tasks, detailsTaskId]
  );

  const isVideoName = (name: string) =>
    /\.(mkv|mp4|avi|mov|m4v|webm|ts|m2ts|wmv|flv)$/i.test(name);
  const isArchiveName = (name: string) =>
    /\.(zip|7z|rar|tar|tar\.gz|tgz|tar\.xz|tar\.zst)$/i.test(name);

  const handleCopyDebugReport = useCallback(async () => {
    try {
      const report = await api.getDebugReport(false);
      await api.copyText(report);
      onNotify("success", t("toast.debugCopied"), t("toast.debugCopiedDetail"));
    } catch (e) {
      onNotify("error", t("toast.debugCopyFailed"), String(e));
    }
  }, [onNotify, t]);

  const handleExtractArchive = useCallback(
    async (task: DownloadTask) => {
      onNotify("info", t("toast.extractingArchive"), task.name);
      try {
        const outDir = await api.extractDownloadArchive(task.id);
        onNotify("success", t("toast.archiveExtracted"), outDir);
      } catch (e) {
        onNotify("error", t("toast.extractionFailed"), String(e));
      }
    },
    [onNotify, t]
  );

  const handlePickLocalVideoSubs = async () => {
    const file = await api.pickVideoFile();
    if (!file) return;
    const shortName = file.split(/[\\/]/).pop() || file;
    onOpenSubtitles({ videoPath: file, taskId: null, title: shortName });
  };

  const filtered = useMemo(() => {
    const base = snapshot.tasks.filter((t) => {
      if (filter === "active")
        return ["downloading", "starting", "queued", "paused"].includes(t.status);
      if (filter === "completed") return t.status === "completed";
      if (filter === "failed")
        return t.status === "failed" || t.status === "cancelled";
      return true;
    });
    if (sortBy === "queue") return base;
    return [...base].sort((a, b) => {
      switch (sortBy) {
        case "folder": {
          const fa = normalizeFolderKey(a.save_dir);
          const fb = normalizeFolderKey(b.save_dir);
          if (fa !== fb) return fa.localeCompare(fb);
          const oa = queueOrderVal(a);
          const ob = queueOrderVal(b);
          if (oa !== ob) return oa - ob;
          return a.name.localeCompare(b.name);
        }
        case "name":
          return a.name.localeCompare(b.name);
        case "size":
          return (b.total_bytes || b.downloaded_bytes) - (a.total_bytes || a.downloaded_bytes);
        case "progress":
          return taskProgressFraction(b) - taskProgressFraction(a);
        case "newest":
          return b.created_at.localeCompare(a.created_at);
        default:
          return 0;
      }
    });
  }, [snapshot.tasks, filter, sortBy]);

  // All non-completed tasks in current queue order (backbone for Steam-style drag-and-drop)
  const queueOrderedTasks = useMemo(() => {
    const downloading = snapshot.tasks.filter(
      (t) => t.status === "downloading" || t.status === "starting"
    );
    const queued = snapshot.tasks.filter((t) => t.status === "queued");
    const paused = snapshot.tasks.filter(
      (t) => t.status === "paused" || t.status === "failed" || t.status === "cancelled"
    );
    return [...downloading, ...queued, ...paused];
  }, [snapshot.tasks]);

  const useSteamSections =
    sortBy === "queue" && (filter === "all" || filter === "active");

  const groupedEntries = useMemo(
    () => buildGroupedEntries(filtered, defaultDownloadDir),
    [filtered, defaultDownloadDir]
  );

  const steamSections = useMemo(() => {
    if (!useSteamSections) return null;
    const downloading: DownloadListEntry[] = [];
    const queued: DownloadListEntry[] = [];
    const paused: DownloadListEntry[] = [];
    const completed: DownloadListEntry[] = [];
    for (const entry of groupedEntries) {
      const st = entry.kind === "group" ? entry.overallStatus : entry.task.status;
      if (st === "downloading" || st === "starting") downloading.push(entry);
      else if (st === "queued") queued.push(entry);
      else if (st === "completed") completed.push(entry);
      else paused.push(entry);
    }
    return { downloading, queued, paused, completed };
  }, [groupedEntries, useSteamSections]);

  const togglePackExpanded = useCallback((packKey: string) => {
    setExpandedPacks((prev) => {
      const next = new Set(prev);
      if (next.has(packKey)) next.delete(packKey);
      else next.add(packKey);
      return next;
    });
  }, []);

  const toggleCheckPack = useCallback((group: DownloadPackGroup) => {
    setConfirmBulkDeleteDisk(false);
    const ids = group.tasks.map((t) => t.id);
    setCheckedIds((prev) => {
      const allSelected = ids.every((id) => prev.has(id));
      const next = new Set(prev);
      if (allSelected) {
        for (const id of ids) next.delete(id);
      } else {
        for (const id of ids) next.add(id);
      }
      return next;
    });
  }, []);

  const handlePausePack = useCallback(
    async (group: DownloadPackGroup) => {
      const targets = group.tasks.filter((x) =>
        ["downloading", "starting", "queued"].includes(x.status)
      );
      for (const item of targets) {
        await api.pauseDownload(item.id).catch(() => {});
      }
    },
    []
  );

  const handleResumePack = useCallback(
    async (group: DownloadPackGroup) => {
      const targets = group.tasks.filter((x) =>
        ["paused", "failed", "cancelled"].includes(x.status)
      );
      for (const item of targets) {
        await api.resumeDownload(item.id).catch(() => {});
      }
    },
    []
  );

  const handleVerifyIntegrity = useCallback(
    async (task: DownloadTask) => {
      try {
        const res = await api.verifyDownloadIntegrity(task.id);
        if (res.expected_match === true) {
          onNotify("success", t("downloads.integrity.verifiedToast"), task.name);
        } else if (res.expected_match === false) {
          onNotify(
            "error",
            t("downloads.integrity.mismatchToast"),
            `${task.name} (${res.digest.slice(0, 12)}…)`
          );
        } else {
          onNotify("info", `${res.algorithm.toUpperCase()}: ${res.digest.slice(0, 16)}…`, task.name);
        }
      } catch (e) {
        onNotify("error", t("toast.checksumFailed"), String(e));
      }
    },
    [onNotify, t]
  );

  const handleVerifyPack = useCallback(
    async (group: DownloadPackGroup) => {
      const completed = group.tasks.filter((x) => x.status === "completed");
      if (completed.length === 0) return;
      const withMd5 = completed.filter(
        (x) => Boolean(x.expected_md5 || x.cloud_source?.expected_md5)
      );
      const targets = withMd5.length > 0 ? withMd5 : completed;
      let verified = 0;
      let mismatched = 0;
      let failed = 0;
      for (const item of targets) {
        try {
          const res = await api.verifyDownloadIntegrity(item.id);
          if (res.expected_match === false) mismatched++;
          else verified++;
        } catch {
          failed++;
        }
      }
      if (mismatched > 0) {
        onNotify(
          "error",
          t("downloads.integrity.mismatchToast"),
          t("downloads.integrity.packSummary", {
            verified,
            mismatch: mismatched,
            total: targets.length,
          })
        );
      } else if (failed > 0) {
        onNotify("error", t("toast.checksumFailed"), t("toast.failedCount", { count: failed }));
      } else {
        onNotify(
          "success",
          t("downloads.integrity.verifiedToast"),
          t("downloads.integrity.packSummary", {
            verified,
            mismatch: 0,
            total: targets.length,
          })
        );
      }
    },
    [onNotify, t]
  );

  const handleRemovePack = useCallback(
    async (group: DownloadPackGroup, deleteFiles: boolean) => {
      if (deleteFiles && confirmPackDeleteKey !== group.key) {
        setConfirmPackDeleteKey(group.key);
        return;
      }
      setConfirmPackDeleteKey(null);
      let done = 0;
      let failed = 0;
      for (const item of group.tasks) {
        try {
          await api.removeDownload(item.id, deleteFiles);
          done++;
        } catch {
          failed++;
        }
      }
      if (done > 0) {
        const label = formatPlural(lang, done, COUNT_ITEMS);
        onNotify(
          deleteFiles ? "success" : "info",
          deleteFiles
            ? t("toast.deletedFilesCount", { items: label })
            : t("toast.removedListCount", { items: label }),
          failed > 0 ? t("toast.failedCount", { count: failed }) : undefined
        );
      } else if (failed > 0) {
        onNotify(
          "error",
          deleteFiles ? t("toast.deleteFileFailed") : t("toast.removeFailed"),
          t("toast.failedCount", { count: failed })
        );
      }
    },
    [confirmPackDeleteKey, lang, onNotify, t]
  );

  // Prune checked IDs that no longer exist in snapshot
  useEffect(() => {
    setCheckedIds((prev) => {
      if (prev.size === 0) return prev;
      const live = new Set(snapshot.tasks.map((t) => t.id));
      let changed = false;
      const next = new Set<string>();
      for (const id of prev) {
        if (live.has(id)) next.add(id);
        else changed = true;
      }
      return changed ? next : prev;
    });
  }, [snapshot.tasks]);

  const clearDragState = useCallback(() => {
    setPointerDrag(null);
    dropIndicatorRef.current = null;
    setDropIndicator(null);
    dropZoneHoverRef.current = null;
    setDropZoneHover(null);
    document.body.style.userSelect = "";
    document.body.style.cursor = "";
  }, []);

  const commitReorder = useCallback(
    async (orderedIds: string[], activateIds: string[] = []) => {
      try {
        await api.reorderDownloads(orderedIds, activateIds);
      } catch (e) {
        onNotify("error", t("toast.reorderFailed"), String(e));
      }
    },
    [onNotify, t]
  );

  const handleDropOnCard = useCallback(
    (sourceId: string, targetTask: DownloadTask, pos: "before" | "after") => {
      clearDragState();
      if (!sourceId || sourceId === targetTask.id) return;
      const baseIds = queueOrderedTasks.map((t) => t.id);
      const without = baseIds.filter((id) => id !== sourceId);
      const targetIdx = without.indexOf(targetTask.id);
      if (targetIdx === -1) return;
      const insertAt = pos === "before" ? targetIdx : targetIdx + 1;
      without.splice(insertAt, 0, sourceId);

      const sourceTask = queueOrderedTasks.find((t) => t.id === sourceId);
      const targetIsLiveOrQueued =
        targetTask.status === "downloading" ||
        targetTask.status === "starting" ||
        targetTask.status === "queued";
      const targetIsPaused =
        targetTask.status === "paused" ||
        targetTask.status === "failed" ||
        targetTask.status === "cancelled";
      const sourceIsLiveOrQueued =
        sourceTask &&
        (sourceTask.status === "downloading" ||
          sourceTask.status === "starting" ||
          sourceTask.status === "queued");
      const sourceIsInactive =
        sourceTask &&
        (sourceTask.status === "paused" ||
          sourceTask.status === "failed" ||
          sourceTask.status === "cancelled");
      const activate = targetIsLiveOrQueued && sourceIsInactive ? [sourceId] : [];
      void (async () => {
        if (targetIsPaused && sourceIsLiveOrQueued) {
          await api.pauseDownload(sourceId).catch(() => {});
        }
        await commitReorder(without, activate);
      })();
    },
    [clearDragState, queueOrderedTasks, commitReorder]
  );

  const handleDropOnSection = useCallback(
    (sourceId: string, zone: DropZoneId) => {
      clearDragState();
      if (!sourceId) return;
      const sourceTask = queueOrderedTasks.find((t) => t.id === sourceId);
      if (!sourceTask) return;
      const without = queueOrderedTasks.filter((t) => t.id !== sourceId);
      let insertAt = without.length;
      if (zone === "downloading") {
        insertAt = 0;
      } else if (zone === "queued") {
        const afterActiveIdx = without.findIndex(
          (t) => t.status !== "downloading" && t.status !== "starting" && t.status !== "queued"
        );
        insertAt = afterActiveIdx === -1 ? without.length : afterActiveIdx;
      }
      const nextIds = without.map((t) => t.id);
      nextIds.splice(insertAt, 0, sourceId);
      const sourceIsLiveOrQueued =
        sourceTask.status === "downloading" ||
        sourceTask.status === "starting" ||
        sourceTask.status === "queued";
      const activate =
        (zone === "downloading" || zone === "queued") &&
        (sourceTask.status === "paused" ||
          sourceTask.status === "failed" ||
          sourceTask.status === "cancelled")
          ? [sourceId]
          : [];
      void (async () => {
        if (zone === "paused" && sourceIsLiveOrQueued) {
          await api.pauseDownload(sourceId).catch(() => {});
        }
        await commitReorder(nextIds, activate);
      })();
    },
    [clearDragState, queueOrderedTasks, commitReorder]
  );

  // Refs kept fresh so window pointer listeners always see current queue & drop callbacks
  const queueOrderedTasksRef = useRef(queueOrderedTasks);
  queueOrderedTasksRef.current = queueOrderedTasks;
  const handleDropOnCardRef = useRef(handleDropOnCard);
  handleDropOnCardRef.current = handleDropOnCard;
  const handleDropOnSectionRef = useRef(handleDropOnSection);
  handleDropOnSectionRef.current = handleDropOnSection;

  // Pointer-event drag-and-drop (avoids WebView2/Tauri OLE drag conflict that shows 🚫 cursor)
  const beginQueuePointerDrag = useCallback(
    (task: DownloadTask, e: React.PointerEvent<HTMLElement>, fromHandle: boolean) => {
      if (e.button !== 0) return;
      if (queueOrderedTasksRef.current.length <= 1) return;
      if (!fromHandle) {
        const target = e.target as HTMLElement | null;
        if (target?.closest("button, a, input, select, textarea, [data-no-drag='true']")) {
          return;
        }
      } else {
        e.preventDefault();
      }

      const cardEl = (e.currentTarget.closest("[data-queue-card-id]") ??
        e.currentTarget) as HTMLElement;
      const rect = cardEl.getBoundingClientRect();
      const startX = e.clientX;
      const startY = e.clientY;
      const offsetX = Math.min(Math.max(startX - rect.left, 16), Math.min(rect.width, 460) - 16);
      const offsetY = Math.min(Math.max(startY - rect.top, 12), Math.max(rect.height, 44) - 12);
      const ghostWidth = Math.min(rect.width, 520);
      let started = false;

      const updateHitTest = (clientX: number, clientY: number) => {
        const scroller = listScrollRef.current;
        if (!scroller) return;

        // Smooth edge auto-scroll when dragging near top or bottom of queue list
        const sRect = scroller.getBoundingClientRect();
        const edge = 56;
        if (clientY < sRect.top + edge) {
          scroller.scrollTop -= Math.max(4, Math.round(((sRect.top + edge - clientY) / edge) * 18));
        } else if (clientY > sRect.bottom - edge) {
          scroller.scrollTop += Math.max(
            4,
            Math.round(((clientY - (sRect.bottom - edge)) / edge) * 18)
          );
        }

        // 1. Hit-test queue cards
        const cardNodes = scroller.querySelectorAll<HTMLElement>("[data-queue-card-id]");
        for (const node of cardNodes) {
          const cid = node.dataset.queueCardId;
          if (!cid || cid === task.id) continue;
          const r = node.getBoundingClientRect();
          if (clientY >= r.top - 7 && clientY <= r.bottom + 7) {
            const pos: "before" | "after" = clientY < r.top + r.height / 2 ? "before" : "after";
            if (
              dropIndicatorRef.current?.targetId !== cid ||
              dropIndicatorRef.current?.pos !== pos
            ) {
              dropIndicatorRef.current = { targetId: cid, pos };
              setDropIndicator({ targetId: cid, pos });
            }
            if (dropZoneHoverRef.current !== null) {
              dropZoneHoverRef.current = null;
              setDropZoneHover(null);
            }
            return;
          }
        }

        // 2. Hit-test section drop zones (empty Downloading Now / Up Next / Paused)
        const zoneNodes = scroller.querySelectorAll<HTMLElement>("[data-drop-zone]");
        for (const zNode of zoneNodes) {
          const z = zNode.dataset.dropZone as DropZoneId | undefined;
          if (!z) continue;
          const r = zNode.getBoundingClientRect();
          if (
            clientY >= r.top - 8 &&
            clientY <= r.bottom + 8 &&
            clientX >= r.left - 8 &&
            clientX <= r.right + 8
          ) {
            if (dropZoneHoverRef.current !== z) {
              dropZoneHoverRef.current = z;
              setDropZoneHover(z);
            }
            if (dropIndicatorRef.current !== null) {
              dropIndicatorRef.current = null;
              setDropIndicator(null);
            }
            return;
          }
        }

        if (dropIndicatorRef.current !== null) {
          dropIndicatorRef.current = null;
          setDropIndicator(null);
        }
        if (dropZoneHoverRef.current !== null) {
          dropZoneHoverRef.current = null;
          setDropZoneHover(null);
        }
      };

      const cleanup = () => {
        window.removeEventListener("pointermove", onMove);
        window.removeEventListener("pointerup", onUp);
        window.removeEventListener("pointercancel", onCancel);
        window.removeEventListener("keydown", onKeyDown);
      };

      const onMove = (ev: PointerEvent) => {
        if (!started) {
          const dist = Math.hypot(ev.clientX - startX, ev.clientY - startY);
          if (dist < (fromHandle ? 3 : 7)) return;
          started = true;
          try {
            window.getSelection()?.removeAllRanges();
          } catch {
            // ignore
          }
          document.body.style.userSelect = "none";
          document.body.style.cursor = "grabbing";
        }
        setPointerDrag({
          task,
          x: ev.clientX,
          y: ev.clientY,
          offsetX,
          offsetY,
          width: ghostWidth,
        });
        updateHitTest(ev.clientX, ev.clientY);
      };

      const onUp = () => {
        cleanup();
        if (!started) return;
        suppressClickUntilRef.current = Date.now() + 200;
        const ind = dropIndicatorRef.current;
        const zone = dropZoneHoverRef.current;
        if (ind) {
          const targetTask = queueOrderedTasksRef.current.find((x) => x.id === ind.targetId);
          if (targetTask) {
            handleDropOnCardRef.current(task.id, targetTask, ind.pos);
            return;
          }
        } else if (zone) {
          handleDropOnSectionRef.current(task.id, zone);
          return;
        }
        clearDragState();
      };

      const onCancel = () => {
        cleanup();
        if (started) clearDragState();
      };

      const onKeyDown = (ev: KeyboardEvent) => {
        if (ev.key === "Escape") {
          cleanup();
          clearDragState();
        }
      };

      window.addEventListener("pointermove", onMove);
      window.addEventListener("pointerup", onUp);
      window.addEventListener("pointercancel", onCancel);
      window.addEventListener("keydown", onKeyDown);
    },
    [clearDragState]
  );

  // Multi-select helpers (especially handy for deleting multiple completed downloads in one click)
  const toggleCheckTask = useCallback(
    (taskId: string, shiftKey: boolean, scopeIds: string[]) => {
      setConfirmBulkDeleteDisk(false);
      setCheckedIds((prev) => {
        const next = new Set(prev);
        if (shiftKey && lastCheckedIdRef.current && scopeIds.includes(lastCheckedIdRef.current)) {
          const a = scopeIds.indexOf(lastCheckedIdRef.current);
          const b = scopeIds.indexOf(taskId);
          if (a !== -1 && b !== -1) {
            const [lo, hi] = a <= b ? [a, b] : [b, a];
            const shouldSelect = !prev.has(taskId);
            for (let i = lo; i <= hi; i++) {
              if (shouldSelect) next.add(scopeIds[i]);
              else next.delete(scopeIds[i]);
            }
            return next;
          }
        }
        if (next.has(taskId)) next.delete(taskId);
        else next.add(taskId);
        return next;
      });
      lastCheckedIdRef.current = taskId;
    },
    []
  );

  const toggleSelectScope = useCallback((scopeIds: string[]) => {
    setConfirmBulkDeleteDisk(false);
    if (scopeIds.length === 0) return;
    setCheckedIds((prev) => {
      const allSelected = scopeIds.every((id) => prev.has(id));
      const next = new Set(prev);
      if (allSelected) {
        for (const id of scopeIds) next.delete(id);
      } else {
        for (const id of scopeIds) next.add(id);
      }
      return next;
    });
  }, []);

  const checkedTasks = useMemo(
    () => snapshot.tasks.filter((t) => checkedIds.has(t.id)),
    [snapshot.tasks, checkedIds]
  );

  const checkedTotalBytes = useMemo(
    () => checkedTasks.reduce((acc, t) => acc + (t.total_bytes || t.downloaded_bytes || 0), 0),
    [checkedTasks]
  );

  const handleBulkRemove = useCallback(
    async (deleteFiles: boolean) => {
      if (checkedTasks.length === 0 || bulkBusy !== null) return;
      if (deleteFiles && !confirmBulkDeleteDisk) {
        setConfirmBulkDeleteDisk(true);
        return;
      }
      setBulkBusy(deleteFiles ? "disk" : "list");
      let done = 0;
      let failed = 0;
      for (const item of checkedTasks) {
        try {
          await api.removeDownload(item.id, deleteFiles);
          done++;
        } catch {
          failed++;
        }
      }
      setBulkBusy(null);
      setConfirmBulkDeleteDisk(false);
      setCheckedIds(new Set());
      if (done > 0) {
        const label = formatPlural(lang, done, COUNT_ITEMS);
        onNotify(
          deleteFiles ? "success" : "info",
          deleteFiles
            ? t("toast.deletedFilesCount", { items: label })
            : t("toast.removedListCount", { items: label }),
          failed > 0 ? t("toast.failedCount", { count: failed }) : undefined
        );
      } else if (failed > 0) {
        onNotify(
          "error",
          deleteFiles ? t("toast.deleteFileFailed") : t("toast.removeFailed"),
          t("toast.failedCount", { count: failed })
        );
      }
    },
    [checkedTasks, bulkBusy, confirmBulkDeleteDisk, lang, onNotify, t]
  );

  const handleNudgeTask = useCallback(
    (task: DownloadTask, direction: "up" | "down") => {
      const ids = queueOrderedTasks.map((t) => t.id);
      const idx = ids.indexOf(task.id);
      if (idx === -1) return;
      const targetIdx = direction === "up" ? idx - 1 : idx + 1;
      if (targetIdx < 0 || targetIdx >= ids.length) return;
      const neighbor = queueOrderedTasks[targetIdx];
      const next = [...ids];
      [next[idx], next[targetIdx]] = [next[targetIdx], next[idx]];
      const activate =
        direction === "up" &&
        (task.status === "paused" || task.status === "failed" || task.status === "cancelled") &&
        (neighbor.status === "downloading" ||
          neighbor.status === "starting" ||
          neighbor.status === "queued")
          ? [task.id]
          : [];
      void commitReorder(next, activate);
    },
    [queueOrderedTasks, commitReorder]
  );

  const distinctFolderCount = useMemo(() => {
    const set = new Set<string>();
    for (const item of filtered) {
      const k = normalizeFolderKey(item.save_dir);
      if (k) set.add(k);
    }
    return set.size;
  }, [filtered]);

  const folderGroups = useMemo(() => {
    if (sortBy !== "folder") return null;
    const groups: { key: string; saveDir: string; tasks: DownloadTask[] }[] = [];
    for (const task of filtered) {
      const key = normalizeFolderKey(task.save_dir);
      const last = groups[groups.length - 1];
      if (last && last.key === key) {
        last.tasks.push(task);
      } else {
        groups.push({ key, saveDir: task.save_dir, tasks: [task] });
      }
    }
    return groups;
  }, [filtered, sortBy]);

  const completedCount = snapshot.tasks.filter(
    (t) => t.status === "completed"
  ).length;
  const failedCount = snapshot.tasks.filter(
    (t) => t.status === "failed" || t.status === "cancelled"
  ).length;
  const runningOrQueuedCount = snapshot.tasks.filter((t) =>
    ["downloading", "starting", "queued"].includes(t.status)
  ).length;
  const resumableCount = snapshot.tasks.filter((t) =>
    ["paused", "failed", "cancelled"].includes(t.status)
  ).length;

  const wrap = async (fn: () => Promise<unknown>, errTitle: string) => {
    try {
      await fn();
    } catch (e) {
      onNotify("error", errTitle, String(e));
    }
  };

  const renderSingleTask = (
    task: DownloadTask,
    scopeIds: string[],
    allowQueueDrag: boolean,
    forceShowFolderChip?: boolean
  ) => {
    const isQueueable = allowQueueDrag && task.status !== "completed" && queueOrderedTasks.length > 1;
    const qIdx = isQueueable ? queueOrderedTasks.findIndex((x) => x.id === task.id) : -1;
    return (
      <DownloadCard
        key={task.id}
        task={task}
        compact={isCompact}
        selected={selectedId === task.id}
        checked={checkedIds.has(task.id)}
        onToggleCheck={(shift) => toggleCheckTask(task.id, shift, scopeIds)}
        onSelect={() => {
          if (Date.now() < suppressClickUntilRef.current) return;
          setSelectedId(task.id);
        }}
        speedUnit={speedUnit}
        isAndroid={isAndroid}
        isVideo={isVideoName(task.name)}
        isArchive={isArchiveName(task.name)}
        showFolderChip={forceShowFolderChip ?? distinctFolderCount > 1}
        draggableQueue={isQueueable}
        isDragging={draggingId === task.id}
        dropPos={dropIndicator?.targetId === task.id ? dropIndicator.pos : null}
        canMoveUp={isQueueable && qIdx > 0}
        canMoveDown={isQueueable && qIdx >= 0 && qIdx < queueOrderedTasks.length - 1}
        onMoveUp={() => handleNudgeTask(task, "up")}
        onMoveDown={() => handleNudgeTask(task, "down")}
        onPointerDragStart={(e, fromHandle) => beginQueuePointerDrag(task, e, fromHandle)}
        onOpenDetails={() => {
          if (Date.now() < suppressClickUntilRef.current) return;
          setSelectedId(task.id);
          setDetailsTaskId(task.id);
        }}
        onExtract={() => handleExtractArchive(task)}
        onVerifyIntegrity={() => void handleVerifyIntegrity(task)}
        onCopyDebug={handleCopyDebugReport}
        onOpenSubs={() =>
          onOpenSubtitles({
            videoPath: task.file_path,
            taskId: task.id,
            title: task.name,
          })
        }
        onPause={() => {
          if (
            !task.supports_range &&
            task.status === "downloading" &&
            task.downloaded_bytes > 0
          ) {
            setPauseWarnTarget(task);
          } else {
            wrap(() => api.pauseDownload(task.id), t("toast.pauseFailed"));
          }
        }}
        onResume={() => wrap(() => api.resumeDownload(task.id), t("toast.resumeFailed"))}
        onMoveToTop={() =>
          wrap(async () => {
            await api.moveDownloadToTop(task.id);
            onNotify("info", t("toast.movedToTop"), task.name);
          }, t("toast.moveToTopFailed"))
        }
        onRemoveList={() =>
          wrap(() => api.removeDownload(task.id, false), t("toast.removeFailed"))
        }
        onDeleteFromDevice={() => setDeleteTarget(task)}
        onOpenFile={() =>
          wrap(() => api.openFilePath(task.file_path), t("toast.openFileFailed"))
        }
        onRevealFolder={() =>
          wrap(() => api.revealInFolder(task.file_path), t("toast.openFolderFailed"))
        }
      />
    );
  };

  const renderListEntry = (
    entry: DownloadListEntry,
    scopeIds: string[],
    allowQueueDrag: boolean
  ) => {
    if (entry.kind === "single") {
      return renderSingleTask(entry.task, scopeIds, allowQueueDrag);
    }
    const childIds = entry.tasks.map((x) => x.id);
    const allChecked = childIds.length > 0 && childIds.every((id) => checkedIds.has(id));
    const someChecked = !allChecked && childIds.some((id) => checkedIds.has(id));
    const expanded = expandedPacks.has(entry.key);
    return (
      <DownloadPackCard
        key={entry.key}
        group={entry}
        compact={isCompact}
        expanded={expanded}
        allChecked={allChecked}
        someChecked={someChecked}
        confirmDelete={confirmPackDeleteKey === entry.key}
        speedUnit={speedUnit}
        onToggleExpand={() => {
          setConfirmPackDeleteKey(null);
          togglePackExpanded(entry.key);
        }}
        onToggleCheck={() => toggleCheckPack(entry)}
        onPauseAll={() => void handlePausePack(entry)}
        onResumeAll={() => void handleResumePack(entry)}
        onVerifyAll={() => void handleVerifyPack(entry)}
        onRevealFolder={() =>
          wrap(
            () => api.revealInFolder(entry.tasks[0]?.file_path || entry.saveDir),
            t("toast.openFolderFailed")
          )
        }
        onRemoveAll={() => void handleRemovePack(entry, false)}
        onDeleteAll={() => void handleRemovePack(entry, true)}
        renderChildren={() =>
          entry.tasks.map((child) => renderSingleTask(child, childIds, allowQueueDrag, false))
        }
      />
    );
  };

  return (
    <div className="flex flex-col h-full overflow-hidden">
      {/* Header */}
      <div className="shrink-0 border-b border-white/[0.07] bg-[#0e121b] px-3.5 md:px-5 py-3.5 md:py-4 space-y-3">
        <div className="flex flex-wrap items-center justify-between gap-2.5">
          <div className="flex items-center gap-2.5">
            <h2 className="text-sm md:text-base font-semibold text-white">
              {isAndroid ? t("downloads.titleMobile") : t("downloads.titleDesktop")}
            </h2>
            <div className="inline-flex items-center gap-1.5 rounded-lg border border-emerald-500/25 bg-emerald-500/10 px-2.5 py-1 text-xs font-semibold text-emerald-300 tabular-nums">
              <Gauge className="h-3.5 w-3.5" />
              <span dir="ltr">{formatSpeed(snapshot.total_speed_bytes_per_sec, speedUnit)}</span>
            </div>
          </div>

          <div className="flex flex-wrap items-center gap-2">
            {resumableCount > 0 && (
              <button
                onClick={() =>
                  wrap(async () => {
                    const n = await api.resumeAllDownloads();
                    if (n > 0) {
                      const lbl = formatPlural(lang, n, COUNT_DOWNLOADS);
                      onNotify("success", t("toast.startedItems", { items: lbl }));
                    }
                  }, t("toast.startAllDlFailed"))
                }
                title={t("downloads.startAllTitle")}
                className="db-press min-h-[38px] md:min-h-0 inline-flex items-center gap-1.5 rounded-lg border border-emerald-500/40 bg-emerald-500/15 hover:bg-emerald-500/25 px-3 py-1.5 text-xs font-semibold text-emerald-200 cursor-pointer"
              >
                <Play className="h-3.5 w-3.5" />
                <span>{t("downloads.startAllCount", { count: resumableCount })}</span>
              </button>
            )}
            {runningOrQueuedCount > 0 && (
              <button
                onClick={() =>
                  wrap(async () => {
                    const n = await api.pauseAllDownloads();
                    if (n > 0) {
                      const lbl = formatPlural(lang, n, COUNT_DOWNLOADS);
                      onNotify("info", t("toast.stoppedItemsSaved", { items: lbl }));
                    }
                  }, t("toast.stopAllDlFailed"))
                }
                title={t("downloads.stopAllTitle")}
                className="db-press min-h-[38px] md:min-h-0 inline-flex items-center gap-1.5 rounded-lg border border-amber-500/40 bg-amber-500/15 hover:bg-amber-500/25 px-3 py-1.5 text-xs font-semibold text-amber-200 cursor-pointer"
              >
                <Pause className="h-3.5 w-3.5" />
                <span>{t("downloads.stopAllCount", { count: runningOrQueuedCount })}</span>
              </button>
            )}
            {!isAndroid && (
              <button
                onClick={handlePickLocalVideoSubs}
                title={t("downloads.subsLocalVideoTitle")}
                className="db-press inline-flex items-center gap-1.5 rounded-lg border border-amber-500/35 bg-amber-500/15 hover:bg-amber-500/25 px-3 py-1.5 text-xs font-medium text-amber-200 cursor-pointer"
              >
                <Subtitles className="h-3.5 w-3.5" />
                <span>{t("downloads.subsLocalVideo")}</span>
              </button>
            )}
            <button
              onClick={onOpenQuickAdd}
              className="db-press min-h-[38px] md:min-h-0 inline-flex items-center gap-1.5 rounded-lg bg-indigo-600 hover:bg-indigo-500 px-3 py-1.5 text-xs font-semibold text-white cursor-pointer"
            >
              <Plus className="h-3.5 w-3.5" />
              <span>{isAndroid ? t("downloads.addUrl") : t("downloads.addDirectUrl")}</span>
            </button>
            {completedCount > 0 && (
              <button
                onClick={() =>
                  wrap(async () => {
                    const n = await api.clearCompletedDownloads();
                    const lbl = formatPlural(lang, n, COUNT_ITEMS);
                    onNotify("info", t("toast.clearedItems", { items: lbl }));
                  }, t("toast.clearCompletedFailed"))
                }
                className="min-h-[38px] md:min-h-0 inline-flex items-center gap-1.5 rounded-lg border border-white/[0.08] bg-white/[0.03] hover:bg-white/[0.07] px-3 py-1.5 text-xs font-medium text-slate-300 cursor-pointer"
              >
                <Trash2 className="h-3.5 w-3.5" />
                <span>{t("common.clear")}</span>
              </button>
            )}
          </div>
        </div>

        {/* Filter Tabs + Post-Download Power Action (Desktop Only) */}
        <div className="flex flex-wrap items-center justify-between gap-2">
          <div className="flex items-center gap-1 overflow-x-auto no-scrollbar max-w-full">
            {[
              { id: "all" as const, label: t("downloads.tab.all", { count: snapshot.tasks.length }) },
              {
                id: "active" as const,
                label: t("downloads.tab.active", {
                  count: snapshot.tasks.length - completedCount - failedCount,
                }),
              },
              { id: "completed" as const, label: t("downloads.tab.done", { count: completedCount }) },
              { id: "failed" as const, label: t("downloads.tab.failed", { count: failedCount }) },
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

          <div className="flex flex-wrap items-center gap-2">
            {/* View Density Toggle (Cards vs MDM-style Compact Table) */}
            <div
              role="group"
              aria-label={t("downloads.viewModeAria")}
              className="inline-flex items-center rounded-lg border border-white/[0.08] bg-[#0b0e14] p-0.5"
            >
              <button
                type="button"
                onClick={() => handleViewModeChange("cards")}
                aria-pressed={!isCompact}
                title={t("downloads.viewCards")}
                className={`inline-flex items-center gap-1 rounded-md px-2 py-0.5 text-xs font-medium transition-colors cursor-pointer ${
                  !isCompact
                    ? "bg-[#E78A4E]/20 text-[#E78A4E]"
                    : "text-slate-400 hover:text-slate-200"
                }`}
              >
                <LayoutList className="h-3.5 w-3.5" />
                <span className="hidden xl:inline">{t("downloads.viewCards")}</span>
              </button>
              <button
                type="button"
                onClick={() => handleViewModeChange("compact")}
                aria-pressed={isCompact}
                title={t("downloads.viewCompact")}
                className={`inline-flex items-center gap-1 rounded-md px-2 py-0.5 text-xs font-medium transition-colors cursor-pointer ${
                  isCompact
                    ? "bg-[#E78A4E]/20 text-[#E78A4E]"
                    : "text-slate-400 hover:text-slate-200"
                }`}
              >
                <List className="h-3.5 w-3.5" />
                <span className="hidden xl:inline">{t("downloads.viewCompact")}</span>
              </button>
            </div>

            {/* One-by-one Download Mode Toggle (Steam-style sequential queue vs concurrent) */}
            <button
              type="button"
              onClick={onToggleOneByOne}
              aria-pressed={isOneByOne}
              title={t("downloads.oneByOneTitle")}
              className={`db-press inline-flex items-center gap-1.5 rounded-lg border px-2.5 py-1 text-xs font-medium transition-colors cursor-pointer ${
                isOneByOne
                  ? "border-[#E78A4E]/50 bg-[#E78A4E]/15 text-[#EAE0CC]"
                  : "border-white/[0.08] bg-[#0b0e14] text-slate-300 hover:bg-white/[0.05] hover:text-white"
              }`}
            >
              <ListOrdered
                className={`h-3.5 w-3.5 shrink-0 ${
                  isOneByOne ? "text-[#E78A4E]" : "text-slate-400"
                }`}
              />
              <span>{t("downloads.oneByOne")}</span>
              <span
                dir="ltr"
                className={`rounded px-1.5 py-0 text-[10px] font-bold tabular-nums ${
                  isOneByOne
                    ? "bg-[#E78A4E] text-[#1B1B1E]"
                    : "bg-white/[0.08] text-slate-400"
                }`}
              >
                {isOneByOne ? "1" : `${maxConcurrent}x`}
              </span>
            </button>

            {/* Sort Selector (Queue Order / Save Folder / Name / Size / Progress / Newest) */}
            <div
              className={`inline-flex items-center gap-1.5 rounded-lg border px-2.5 py-1 text-xs ${
                sortBy === "folder"
                  ? "border-[#E78A4E]/40 bg-[#E78A4E]/12 text-[#EAE0CC]"
                  : "border-white/[0.08] bg-[#0b0e14] text-slate-300"
              }`}
            >
              <ArrowUpDown className="h-3.5 w-3.5 text-[#E78A4E] shrink-0" />
              <select
                value={sortBy}
                onChange={(e) => handleSortChange(e.target.value as DlSort)}
                aria-label={t("downloads.sort.aria")}
                className="bg-transparent text-xs font-medium text-slate-100 focus:outline-none cursor-pointer"
              >
                <option value="queue" className="bg-[#111622]">
                  {t("downloads.sort.queue")}
                </option>
                <option value="folder" className="bg-[#111622]">
                  {t("downloads.sort.folder")}
                </option>
                <option value="name" className="bg-[#111622]">
                  {t("downloads.sort.name")}
                </option>
                <option value="size" className="bg-[#111622]">
                  {t("downloads.sort.size")}
                </option>
                <option value="progress" className="bg-[#111622]">
                  {t("downloads.sort.progress")}
                </option>
                <option value="newest" className="bg-[#111622]">
                  {t("downloads.sort.newest")}
                </option>
              </select>
            </div>

            {!isAndroid && (
              <div
                className={`inline-flex items-center gap-1.5 rounded-lg border px-2.5 py-1 text-xs ${
                  powerAction !== "none"
                    ? "border-amber-500/45 bg-amber-500/15 text-amber-200"
                    : "border-white/[0.08] bg-[#0b0e14] text-slate-400"
                }`}
              >
                <Power className="h-3.5 w-3.5 shrink-0" />
                <span className="hidden sm:inline text-[11px]">{t("downloads.whenDone")}</span>
                <select
                  value={powerAction}
                  onChange={(e) => onPowerActionChange(e.target.value as PowerAction)}
                  title={t("downloads.whenDoneTitle")}
                  className="bg-transparent text-xs font-medium text-slate-100 focus:outline-none cursor-pointer"
                >
                  <option value="none" className="bg-[#111622]">
                    {t("downloads.power.none")}
                  </option>
                  <option value="sleep" className="bg-[#111622]">
                    {t("downloads.power.sleep")}
                  </option>
                  <option value="shutdown" className="bg-[#111622]">
                    {t("downloads.power.shutdown")}
                  </option>
                </select>
              </div>
            )}
          </div>
        </div>

        {/* Multi-Select Bulk Action Bar */}
        {checkedTasks.length > 0 && (
          <div className="db-banner-enter flex flex-wrap items-center justify-between gap-2 rounded-xl border border-[#E78A4E]/35 bg-[#E78A4E]/10 px-3.5 py-2 text-xs">
            <div className="flex items-center gap-2 text-[#EAE0CC] font-medium tabular-nums">
              <span>
                {t("downloads.selectedSummary", {
                  items: formatPlural(lang, checkedTasks.length, COUNT_ITEMS),
                  size: formatBytes(checkedTotalBytes),
                })}
              </span>
              {filtered.length > checkedTasks.length && (
                <button
                  type="button"
                  onClick={() => toggleSelectScope(filtered.map((x) => x.id))}
                  disabled={bulkBusy !== null}
                  className="rounded-md border border-white/[0.1] bg-white/[0.05] hover:bg-white/[0.1] px-2 py-0.5 text-[11px] text-slate-200 cursor-pointer disabled:opacity-50"
                >
                  {t("common.selectAll")} ({filtered.length})
                </button>
              )}
            </div>
            <div className="flex flex-wrap items-center gap-2">
              <button
                type="button"
                onClick={() => {
                  setCheckedIds(new Set());
                  setConfirmBulkDeleteDisk(false);
                }}
                disabled={bulkBusy !== null}
                className="inline-flex items-center gap-1 rounded-lg border border-white/[0.1] bg-white/[0.04] hover:bg-white/[0.08] px-2.5 py-1 text-xs text-slate-200 cursor-pointer disabled:opacity-50"
              >
                <X className="h-3 w-3" />
                <span>{t("common.clear")}</span>
              </button>
              <button
                type="button"
                onClick={() => handleBulkRemove(false)}
                disabled={bulkBusy !== null}
                className="db-press inline-flex items-center gap-1.5 rounded-lg border border-white/[0.12] bg-white/[0.06] hover:bg-white/[0.12] px-3 py-1 text-xs font-medium text-slate-100 cursor-pointer disabled:opacity-50"
              >
                {bulkBusy === "list" ? (
                  <Loader2 className="h-3.5 w-3.5 animate-spin" />
                ) : (
                  <X className="h-3.5 w-3.5" />
                )}
                <span>{t("downloads.removeSelectedList", { count: checkedTasks.length })}</span>
              </button>
              <button
                type="button"
                onClick={() => handleBulkRemove(true)}
                disabled={bulkBusy !== null}
                className={`db-press inline-flex items-center gap-1.5 rounded-lg px-3 py-1 text-xs font-semibold text-white cursor-pointer disabled:opacity-50 ${
                  confirmBulkDeleteDisk
                    ? "bg-rose-600 hover:bg-rose-500 ring-2 ring-rose-400/50"
                    : "bg-rose-600/85 hover:bg-rose-600"
                }`}
              >
                {bulkBusy === "disk" ? (
                  <Loader2 className="h-3.5 w-3.5 animate-spin" />
                ) : (
                  <Trash2 className="h-3.5 w-3.5" />
                )}
                <span>
                  {bulkBusy === "disk"
                    ? t("cloud.deleting")
                    : confirmBulkDeleteDisk
                    ? t("downloads.confirmDeleteDisk", { count: checkedTasks.length })
                    : t("downloads.deleteSelectedDisk", { count: checkedTasks.length })}
                </span>
              </button>
            </div>
          </div>
        )}
      </div>

      {/* Downloads List */}
      <div ref={listScrollRef} className="flex-1 overflow-y-auto p-3.5 md:p-5 space-y-3">
        {filtered.length === 0 ? (
          <div className="h-full flex flex-col items-center justify-center text-center p-8">
            <div className="flex h-14 w-14 items-center justify-center rounded-2xl bg-white/[0.04] border border-white/[0.07] mb-3">
              <Download className="h-6 w-6 text-slate-500" />
            </div>
            <h3 className="text-sm font-medium text-slate-300">
              {t("downloads.emptyTitle")}
            </h3>
            <p className="mt-1 max-w-sm text-xs text-slate-500">
              {isAndroid ? t("downloads.emptyMobile") : t("downloads.emptyDesktop")}
            </p>
          </div>
        ) : folderGroups ? (
          folderGroups.map((group) => {
            const groupIds = group.tasks.map((x) => x.id);
            const allGroupChecked =
              groupIds.length > 0 && groupIds.every((id) => checkedIds.has(id));
            return (
            <section key={group.key || "__default__"} className="space-y-2.5">
              <div className="sticky top-0 z-10 flex items-center justify-between gap-2 rounded-xl border border-[#D4BE98]/15 bg-[#151518]/95 md:backdrop-blur px-3.5 py-2 text-xs">
                <div className="flex items-center gap-2 min-w-0">
                  <button
                    type="button"
                    onClick={() => toggleSelectScope(groupIds)}
                    title={allGroupChecked ? t("common.unselect") : t("common.selectAll")}
                    className="shrink-0 text-slate-400 hover:text-[#E78A4E] cursor-pointer"
                  >
                    {allGroupChecked ? (
                      <CheckSquare className="h-3.5 w-3.5 text-[#E78A4E]" />
                    ) : (
                      <Square className="h-3.5 w-3.5" />
                    )}
                  </button>
                  <FolderOpen className="h-3.5 w-3.5 text-[#E78A4E] shrink-0" />
                  <span
                    dir="ltr"
                    title={group.saveDir}
                    className="font-mono text-[11px] font-medium text-[#EAE0CC] truncate"
                  >
                    {group.saveDir || "—"}
                  </span>
                  <span className="rounded-full bg-[#D4BE98]/12 px-2 py-0.5 text-[10px] font-semibold text-[#D4BE98] tabular-nums shrink-0">
                    {group.tasks.length}
                  </span>
                </div>
                {group.saveDir && (
                  <button
                    type="button"
                    onClick={() =>
                      wrap(() => api.revealInFolder(group.saveDir), t("toast.openFolderFailed"))
                    }
                    className="inline-flex items-center gap-1 rounded-md border border-white/[0.08] bg-white/[0.03] hover:bg-white/[0.08] px-2 py-1 text-[11px] text-slate-300 hover:text-white cursor-pointer shrink-0"
                  >
                    <ExternalLink className="h-3 w-3" />
                    <span className="hidden sm:inline">{t("downloads.openFolder")}</span>
                  </button>
                )}
              </div>
              <div className={listGroupCls}>
                {group.tasks.map((task) => (
                  <DownloadCard
                    key={task.id}
                    task={task}
                    compact={isCompact}
                    selected={selectedId === task.id}
                    checked={checkedIds.has(task.id)}
                    onToggleCheck={(shift) => toggleCheckTask(task.id, shift, groupIds)}
                    onSelect={() => setSelectedId(task.id)}
                    speedUnit={speedUnit}
                    isAndroid={isAndroid}
                    isVideo={isVideoName(task.name)}
                    isArchive={isArchiveName(task.name)}
                    showFolderChip={false}
                    onOpenDetails={() => {
                      setSelectedId(task.id);
                      setDetailsTaskId(task.id);
                    }}
                    onExtract={() => handleExtractArchive(task)}
                    onVerifyIntegrity={() => void handleVerifyIntegrity(task)}
                    onCopyDebug={handleCopyDebugReport}
                    onOpenSubs={() =>
                      onOpenSubtitles({
                        videoPath: task.file_path,
                        taskId: task.id,
                        title: task.name,
                      })
                    }
                    onPause={() => {
                      if (
                        !task.supports_range &&
                        task.status === "downloading" &&
                        task.downloaded_bytes > 0
                      ) {
                        setPauseWarnTarget(task);
                      } else {
                        wrap(() => api.pauseDownload(task.id), t("toast.pauseFailed"));
                      }
                    }}
                    onResume={() => wrap(() => api.resumeDownload(task.id), t("toast.resumeFailed"))}
                    onMoveToTop={() =>
                      wrap(async () => {
                        await api.moveDownloadToTop(task.id);
                        onNotify("info", t("toast.movedToTop"), task.name);
                      }, t("toast.moveToTopFailed"))
                    }
                    onRemoveList={() =>
                      wrap(() => api.removeDownload(task.id, false), t("toast.removeFailed"))
                    }
                    onDeleteFromDevice={() => setDeleteTarget(task)}
                    onOpenFile={() =>
                      wrap(() => api.openFilePath(task.file_path), t("toast.openFileFailed"))
                    }
                    onRevealFolder={() =>
                      wrap(() => api.revealInFolder(task.file_path), t("toast.openFolderFailed"))
                    }
                  />
                ))}
              </div>
            </section>
            );
          })
        ) : steamSections ? (
          <div className="space-y-4">
            {(steamSections.downloading.length > 0 || draggingId !== null) && (() => {
              const scopeIds = steamSections.downloading.flatMap((e) =>
                e.kind === "group" ? e.tasks.map((x) => x.id) : [e.task.id]
              );
              return (
              <section className="space-y-2">
                <div className="flex items-center justify-between gap-2 px-1 text-[11px] font-semibold uppercase tracking-wider text-[#99896E]">
                  <span className="inline-flex items-center gap-2">
                    <span className="h-1.5 w-1.5 rounded-full bg-[#E78A4E]" />
                    <span>{t("downloads.section.downloading", { count: steamSections.downloading.length })}</span>
                  </span>
                  {queueOrderedTasks.length > 1 && (
                    <span className="text-[10px] font-normal normal-case tracking-normal text-[#766A56]">
                      {t("downloads.dragReorderHint")}
                    </span>
                  )}
                </div>
                {steamSections.downloading.length === 0 ? (
                  <div
                    data-drop-zone="downloading"
                    className={`rounded-xl border border-dashed px-4 py-3 text-center text-xs transition-colors ${
                      dropZoneHover === "downloading"
                        ? "border-[#E78A4E] bg-[#E78A4E]/15 text-[#EAE0CC]"
                        : "border-white/[0.12] bg-white/[0.02] text-slate-500"
                    }`}
                  >
                    {t("downloads.dropToDownloadNow")}
                  </div>
                ) : (
                  <div className={listGroupCls}>
                    {steamSections.downloading.map((entry) =>
                      renderListEntry(entry, scopeIds, true)
                    )}
                  </div>
                )}
              </section>
              );
            })()}

            {(steamSections.queued.length > 0 ||
              draggingId !== null ||
              (steamSections.downloading.length > 0 && steamSections.paused.length > 0)) && (() => {
              const scopeIds = steamSections.queued.flatMap((e) =>
                e.kind === "group" ? e.tasks.map((x) => x.id) : [e.task.id]
              );
              return (
              <section className="space-y-2">
                <div className="flex items-center justify-between gap-2 px-1 text-[11px] font-semibold uppercase tracking-wider text-[#99896E]">
                  <span>{t("downloads.section.upNext", { count: steamSections.queued.length })}</span>
                </div>
                {steamSections.queued.length === 0 ? (
                  <div
                    data-drop-zone="queued"
                    className={`rounded-xl border border-dashed px-4 py-3 text-center text-xs transition-colors ${
                      dropZoneHover === "queued"
                        ? "border-[#E78A4E] bg-[#E78A4E]/15 text-[#EAE0CC]"
                        : "border-white/[0.12] bg-white/[0.02] text-slate-500"
                    }`}
                  >
                    {t("downloads.dropToQueueNext")}
                  </div>
                ) : (
                  <div className={listGroupCls}>
                    {steamSections.queued.map((entry) => renderListEntry(entry, scopeIds, true))}
                  </div>
                )}
              </section>
              );
            })()}

            {(steamSections.paused.length > 0 || draggingId !== null) && (() => {
              const scopeIds = steamSections.paused.flatMap((e) =>
                e.kind === "group" ? e.tasks.map((x) => x.id) : [e.task.id]
              );
              return (
              <section className="space-y-2">
                <div className="flex items-center justify-between gap-2 px-1 text-[11px] font-semibold uppercase tracking-wider text-[#766A56]">
                  <span>{t("downloads.section.paused", { count: steamSections.paused.length })}</span>
                </div>
                {steamSections.paused.length === 0 ? (
                  <div
                    data-drop-zone="paused"
                    className={`rounded-xl border border-dashed px-4 py-3 text-center text-xs transition-colors ${
                      dropZoneHover === "paused"
                        ? "border-[#E78A4E] bg-[#E78A4E]/15 text-[#EAE0CC]"
                        : "border-white/[0.12] bg-white/[0.02] text-slate-500"
                    }`}
                  >
                    {t("downloads.dropToPause")}
                  </div>
                ) : (
                  <div className={listGroupCls}>
                    {steamSections.paused.map((entry) => renderListEntry(entry, scopeIds, true))}
                  </div>
                )}
              </section>
              );
            })()}

            {steamSections.completed.length > 0 && (() => {
              const completedIds = steamSections.completed.flatMap((e) =>
                e.kind === "group" ? e.tasks.map((x) => x.id) : [e.task.id]
              );
              const allCompletedChecked =
                completedIds.length > 0 && completedIds.every((id) => checkedIds.has(id));
              return (
              <section className="space-y-2">
                <div className="flex items-center justify-between gap-2 px-1 text-[11px] font-semibold uppercase tracking-wider text-[#766A56]">
                  <span>
                    {t("downloads.section.completed", { count: steamSections.completed.length })}
                  </span>
                  <button
                    type="button"
                    onClick={() => toggleSelectScope(completedIds)}
                    className="inline-flex items-center gap-1.5 rounded-md border border-white/[0.08] bg-white/[0.03] hover:bg-white/[0.08] px-2 py-0.5 text-[10px] font-medium normal-case tracking-normal text-slate-300 hover:text-white cursor-pointer"
                  >
                    {allCompletedChecked ? (
                      <CheckSquare className="h-3 w-3 text-[#E78A4E]" />
                    ) : (
                      <Square className="h-3 w-3 text-slate-400" />
                    )}
                    <span>{allCompletedChecked ? t("common.unselect") : t("common.selectAll")}</span>
                  </button>
                </div>
                <div className={listGroupCls}>
                  {steamSections.completed.map((entry) =>
                    renderListEntry(entry, completedIds, false)
                  )}
                </div>
              </section>
              );
            })()}
          </div>
        ) : (() => {
          const flatIds = filtered.map((x) => x.id);
          const allFlatChecked = flatIds.length > 0 && flatIds.every((id) => checkedIds.has(id));
          return (
          <div className="space-y-2.5">
            {filtered.length > 1 && (
              <div className="flex items-center justify-end px-1">
                <button
                  type="button"
                  onClick={() => toggleSelectScope(flatIds)}
                  className="inline-flex items-center gap-1.5 rounded-md border border-white/[0.08] bg-white/[0.03] hover:bg-white/[0.08] px-2.5 py-1 text-[11px] font-medium text-slate-300 hover:text-white cursor-pointer"
                >
                  {allFlatChecked ? (
                    <CheckSquare className="h-3.5 w-3.5 text-[#E78A4E]" />
                  ) : (
                    <Square className="h-3.5 w-3.5 text-slate-400" />
                  )}
                  <span>{allFlatChecked ? t("common.unselect") : t("common.selectAll")}</span>
                </button>
              </div>
            )}
            <div className={listGroupCls}>
              {groupedEntries.map((entry) => renderListEntry(entry, flatIds, false))}
            </div>
          </div>
          );
        })()}
      </div>

      {/* Floating Steam-style Pointer Drag Ghost */}
      {pointerDrag && (
        <div
          aria-hidden="true"
          className="pointer-events-none fixed top-0 left-0 z-50 rounded-xl border border-[#E78A4E]/70 bg-[#1B1B1E]/95 px-4 py-3 shadow-[0_18px_40px_rgba(0,0,0,0.65)] backdrop-blur-md"
          style={{
            width: `${pointerDrag.width}px`,
            transform: `translate3d(${Math.round(pointerDrag.x - pointerDrag.offsetX)}px, ${Math.round(
              pointerDrag.y - pointerDrag.offsetY
            )}px, 0)`,
          }}
        >
          <div className="flex items-center gap-2.5 min-w-0">
            <GripVertical className="h-4 w-4 text-[#E78A4E] shrink-0" />
            <span dir="auto" className="text-sm font-medium text-white truncate flex-1">
              {pointerDrag.task.name}
            </span>
            <span className="text-xs font-semibold text-[#E78A4E] tabular-nums shrink-0" dir="ltr">
              {pointerDrag.task.total_bytes > 0
                ? `${Math.min(
                    100,
                    (pointerDrag.task.downloaded_bytes / pointerDrag.task.total_bytes) * 100
                  ).toFixed(1)}%`
                : "0.0%"}
            </span>
          </div>
        </div>
      )}

      <DownloadDetailsDrawer
        task={detailsTask}
        speedHistory={detailsTask ? speedHistoryRef.current.get(detailsTask.id) ?? [] : []}
        speedUnit={speedUnit}
        onClose={() => setDetailsTaskId(null)}
        onExtract={handleExtractArchive}
        onCopyDebugReport={handleCopyDebugReport}
        onNotify={onNotify}
      />

      <DeleteFileModal
        task={deleteTarget}
        onClose={() => setDeleteTarget(null)}
        onDeleteFromDevice={async (tItem) => {
          try {
            await api.removeDownload(tItem.id, true);
            onNotify("success", t("toast.deletedFromDevice"), tItem.name);
          } catch (e) {
            onNotify("error", t("toast.deleteFileFailed"), String(e));
            throw e;
          }
        }}
        onRemoveFromListOnly={async (tItem) => {
          try {
            await api.removeDownload(tItem.id, false);
            onNotify("info", t("toast.removedFromList"), tItem.name);
          } catch (e) {
            onNotify("error", t("toast.removeFailed"), String(e));
            throw e;
          }
        }}
      />

      <PauseNoResumeModal
        task={pauseWarnTarget}
        onKeepDownloading={() => setPauseWarnTarget(null)}
        onConfirmPause={(tItem) => {
          setPauseWarnTarget(null);
          wrap(() => api.pauseDownload(tItem.id), t("toast.pauseFailed"));
        }}
      />
    </div>
  );
});

interface DownloadCardProps {
  task: DownloadTask;
  compact?: boolean;
  selected?: boolean;
  checked?: boolean;
  onToggleCheck?: (shiftKey: boolean) => void;
  onSelect?: () => void;
  speedUnit: SpeedUnit;
  isAndroid: boolean;
  isVideo: boolean;
  isArchive: boolean;
  showFolderChip?: boolean;
  draggableQueue?: boolean;
  isDragging?: boolean;
  dropPos?: "before" | "after" | null;
  canMoveUp?: boolean;
  canMoveDown?: boolean;
  onMoveUp?: () => void;
  onMoveDown?: () => void;
  onPointerDragStart?: (e: React.PointerEvent<HTMLElement>, fromHandle: boolean) => void;
  onOpenDetails: () => void;
  onExtract: () => void;
  onVerifyIntegrity: () => void;
  onCopyDebug: () => void;
  onOpenSubs: () => void;
  onPause: () => void;
  onResume: () => void;
  onMoveToTop: () => void;
  onRemoveList: () => void;
  onDeleteFromDevice: () => void;
  onOpenFile: () => void;
  onRevealFolder: () => void;
}

const DownloadCard = memo(function DownloadCard({
  task,
  compact = false,
  selected = false,
  checked = false,
  onToggleCheck,
  onSelect,
  speedUnit,
  isAndroid,
  isVideo,
  isArchive,
  showFolderChip = false,
  draggableQueue = false,
  isDragging = false,
  dropPos = null,
  canMoveUp = false,
  canMoveDown = false,
  onMoveUp,
  onMoveDown,
  onPointerDragStart,
  onOpenDetails,
  onExtract,
  onVerifyIntegrity,
  onCopyDebug,
  onOpenSubs,
  onPause,
  onResume,
  onMoveToTop,
  onRemoveList,
  onDeleteFromDevice,
  onOpenFile,
  onRevealFolder,
}: DownloadCardProps) {
  const { t } = useI18n();
  const pct =
    task.total_bytes > 0
      ? Math.min(100, (task.downloaded_bytes / task.total_bytes) * 100)
      : task.status === "completed"
      ? 100
      : 0;

  const isRunning =
    task.status === "downloading" ||
    task.status === "starting" ||
    task.status === "queued";

  const statusLabel = task.waiting_for_network
    ? t("downloads.status.waitingNetwork")
    : t(`downloads.status.${task.status}` as TranslationKey);
  const completedShort =
    task.status === "completed" ? formatCompletedAtShort(task.completed_at) : "";
  const completedFull =
    task.status === "completed" ? formatCompletedAtFull(task.completed_at) : "";
  const subDirLabel = relativeSubfolderLabel(task);
  const integrityStatus = task.integrity_status ?? null;
  const isVerifying = integrityStatus === "verifying";

  if (compact) {
    const sizeBytes = task.total_bytes > 0 ? task.total_bytes : task.downloaded_bytes;
    return (
      <div
        data-queue-card-id={draggableQueue ? task.id : undefined}
        onPointerDown={(e) => {
          if (draggableQueue && onPointerDragStart) {
            onPointerDragStart(e, false);
          }
        }}
        onClick={onSelect}
        onDoubleClick={() => {
          if (task.status === "completed") onOpenFile();
          else onOpenDetails();
        }}
        className={`group relative flex items-center gap-2 px-2.5 py-1.5 text-xs transition-colors ${
          isDragging
            ? "opacity-35 bg-[#E78A4E]/[0.08]"
            : checked
            ? "bg-[#E78A4E]/[0.1]"
            : selected
            ? "bg-white/[0.05]"
            : "hover:bg-white/[0.035]"
        }`}
      >
        {dropPos === "before" && (
          <div
            aria-hidden="true"
            className="pointer-events-none absolute top-0 inset-x-1 h-[2.5px] rounded-full bg-[#E78A4E] shadow-[0_0_8px_rgba(231,138,78,0.8)]"
          />
        )}
        {dropPos === "after" && (
          <div
            aria-hidden="true"
            className="pointer-events-none absolute bottom-0 inset-x-1 h-[2.5px] rounded-full bg-[#E78A4E] shadow-[0_0_8px_rgba(231,138,78,0.8)]"
          />
        )}

        {/* Drag handle */}
        {draggableQueue && (
          <div
            role="button"
            tabIndex={-1}
            data-drag-handle="true"
            onPointerDown={(e) => {
              e.stopPropagation();
              onPointerDragStart?.(e, true);
            }}
            title={t("downloads.dragReorderHint")}
            className="text-[#766A56] hover:text-[#EAE0CC] cursor-grab active:cursor-grabbing shrink-0 select-none touch-none"
          >
            <GripVertical className="h-3.5 w-3.5" />
          </div>
        )}

        {/* Multi-select checkbox */}
        {onToggleCheck && (
          <button
            type="button"
            data-no-drag="true"
            onClick={(e) => {
              e.stopPropagation();
              onToggleCheck(e.shiftKey);
            }}
            title={t("downloads.selectForBulk")}
            aria-label={t("downloads.selectForBulk")}
            className="shrink-0 text-slate-500 hover:text-[#E78A4E] cursor-pointer"
          >
            {checked ? (
              <CheckSquare className="h-3.5 w-3.5 text-[#E78A4E]" />
            ) : (
              <Square className="h-3.5 w-3.5" />
            )}
          </button>
        )}

        {/* Source pill (MDM-style Web / TorBox / RD / AD / PM tag) */}
        <span
          dir="ltr"
          className={`inline-flex items-center justify-center rounded px-1.5 py-0.5 text-[10px] font-semibold w-12 shrink-0 border ${
            task.source_provider
              ? providerAccent(task.source_provider)
              : "border-emerald-500/35 bg-emerald-500/15 text-emerald-300"
          }`}
        >
          {compactSourceLabel(task.source_provider)}
        </span>

        {/* File type icon + filename + optional subfolder/integrity chip */}
        <div className="flex items-center gap-1.5 min-w-0 flex-1">
          <CompactFileIcon name={task.name} />
          {subDirLabel && (
            <span
              dir="ltr"
              title={task.file_path}
              className="rounded border border-white/[0.08] bg-white/[0.04] px-1 py-0 text-[10px] font-mono text-slate-400 shrink-0"
            >
              {subDirLabel}
            </span>
          )}
          <button
            type="button"
            dir="auto"
            onClick={(e) => {
              e.stopPropagation();
              if (task.status === "completed") {
                onOpenFile();
              } else {
                onOpenDetails();
              }
            }}
            onDoubleClick={(e) => e.stopPropagation()}
            title={
              task.status === "completed"
                ? isAndroid
                  ? t("downloads.openAndroidTitle")
                  : t("home.openFile")
                : task.file_path || task.name
            }
            className={`text-start text-xs font-medium text-white hover:text-[#E78A4E] truncate cursor-pointer min-w-0 ${
              task.status === "completed" ? "hover:underline underline-offset-2" : ""
            }`}
          >
            {task.name}
          </button>
          {task.status === "completed" && integrityStatus === "verified" && (
            <span
              title={
                task.integrity_digest
                  ? `MD5: ${task.integrity_digest}`
                  : t("downloads.integrity.verified")
              }
              className="inline-flex items-center gap-0.5 rounded bg-emerald-500/15 border border-emerald-500/30 px-1 py-0 text-[9.5px] font-semibold text-emerald-300 shrink-0"
            >
              <ShieldCheck className="h-2.5 w-2.5" />
            </span>
          )}
          {task.status === "completed" && integrityStatus === "mismatch" && (
            <span
              title={task.integrity_error || t("downloads.integrity.mismatch")}
              className="inline-flex items-center gap-0.5 rounded bg-rose-500/20 border border-rose-500/40 px-1.5 py-0 text-[9.5px] font-semibold text-rose-200 shrink-0"
            >
              <ShieldAlert className="h-2.5 w-2.5" />
              <span>{t("downloads.integrity.mismatch")}</span>
            </span>
          )}
          {task.status === "completed" && isVerifying && (
            <Loader2 className="h-3 w-3 animate-spin text-indigo-300 shrink-0" />
          )}
        </div>

        {/* Size */}
        <span
          dir="ltr"
          className="hidden sm:inline-block w-20 text-end text-[11px] text-slate-300 tabular-nums shrink-0"
        >
          {sizeBytes > 0 ? formatBytes(sizeBytes) : "—"}
        </span>

        {/* Status / Inline Progress / Speed */}
        <div className="w-32 sm:w-52 flex items-center gap-2 shrink-0 tabular-nums">
          {task.status === "downloading" ? (
            <div className="flex items-center gap-1.5 w-full">
              <div className="flex-1 h-1.5 rounded-full bg-white/[0.08] overflow-hidden min-w-[36px]">
                <div
                  className="h-full w-full ltr:origin-left rtl:origin-right rounded-full bg-[#E78A4E]"
                  style={{ transform: `scaleX(${Math.max(0.02, Math.min(1, pct / 100))})` }}
                />
              </div>
              <span dir="ltr" className="text-[11px] font-semibold text-emerald-300 shrink-0">
                {formatSpeed(task.speed_bytes_per_sec, speedUnit)}
              </span>
              <span dir="ltr" className="hidden md:inline text-[10px] text-slate-400 shrink-0">
                {pct.toFixed(0)}%
              </span>
            </div>
          ) : task.status === "completed" ? (
            <span
              title={completedFull || statusLabel}
              className="inline-flex items-center gap-1 text-[11px] truncate"
            >
              <span className="font-medium text-[#D4BE98] shrink-0">{statusLabel}</span>
              {completedShort && (
                <span dir="ltr" className="text-[10.5px] text-slate-400 tabular-nums truncate">
                  · {completedShort}
                </span>
              )}
            </span>
          ) : task.status === "paused" ? (
            <span className="inline-flex items-center gap-1.5 text-[11px] text-amber-300 truncate">
              <span className="truncate">{statusLabel}</span>
              {pct > 0 && (
                <span dir="ltr" className="text-slate-400 shrink-0">
                  {pct.toFixed(0)}%
                </span>
              )}
            </span>
          ) : task.status === "failed" || task.status === "cancelled" ? (
            <span
              title={task.error || statusLabel}
              className="text-[11px] font-medium text-rose-300 truncate"
            >
              {statusLabel}
            </span>
          ) : (
            <span className="text-[11px] text-slate-400 truncate">{statusLabel}</span>
          )}
        </div>

        {/* Compact Action Icons */}
        <div
          data-no-drag="true"
          className="flex items-center justify-end gap-0.5 shrink-0 md:min-w-[140px]"
          onClick={(e) => e.stopPropagation()}
          onDoubleClick={(e) => e.stopPropagation()}
        >
          {draggableQueue && (canMoveUp || canMoveDown) && (
            <>
              <button
                type="button"
                disabled={!canMoveUp}
                onClick={() => onMoveUp?.()}
                title={t("downloads.moveUpTitle")}
                className="rounded p-1 text-slate-400 hover:text-white hover:bg-white/[0.08] disabled:opacity-25 cursor-pointer disabled:cursor-default"
              >
                <ChevronUp className="h-3 w-3" />
              </button>
              <button
                type="button"
                disabled={!canMoveDown}
                onClick={() => onMoveDown?.()}
                title={t("downloads.moveDownTitle")}
                className="rounded p-1 text-slate-400 hover:text-white hover:bg-white/[0.08] disabled:opacity-25 cursor-pointer disabled:cursor-default"
              >
                <ChevronDown className="h-3 w-3" />
              </button>
            </>
          )}
          {isRunning && (
            <button
              type="button"
              onClick={onPause}
              title={t("downloads.pauseTitle")}
              className="rounded p-1 text-slate-300 hover:text-amber-300 hover:bg-amber-500/15 cursor-pointer"
            >
              <Pause className="h-3 w-3" />
            </button>
          )}
          {(task.status === "paused" ||
            task.status === "failed" ||
            task.status === "cancelled") && (
            <button
              type="button"
              onClick={onResume}
              title={t("downloads.resumeTitle")}
              className="rounded p-1 text-emerald-300 hover:bg-emerald-500/15 cursor-pointer"
            >
              {task.status === "paused" ? (
                <Play className="h-3 w-3" />
              ) : (
                <RotateCcw className="h-3 w-3" />
              )}
            </button>
          )}
          {task.status === "completed" && (
            <button
              type="button"
              disabled={isVerifying}
              onClick={onVerifyIntegrity}
              title={t("downloads.integrity.verifyTitle")}
              className={`rounded p-1 cursor-pointer disabled:opacity-50 ${
                integrityStatus === "mismatch"
                  ? "text-rose-300 hover:bg-rose-500/15"
                  : integrityStatus === "verified"
                  ? "text-emerald-300 hover:bg-emerald-500/15"
                  : "text-slate-400 hover:text-emerald-300 hover:bg-emerald-500/15"
              }`}
            >
              {isVerifying ? (
                <Loader2 className="h-3 w-3 animate-spin" />
              ) : integrityStatus === "mismatch" ? (
                <ShieldAlert className="h-3 w-3" />
              ) : (
                <ShieldCheck className="h-3 w-3" />
              )}
            </button>
          )}
          {task.status === "completed" && (
            <button
              type="button"
              onClick={onOpenFile}
              title={isAndroid ? t("downloads.openAndroidTitle") : t("home.openFile")}
              className="rounded-md bg-[#E78A4E]/15 hover:bg-[#E78A4E]/28 border border-[#E78A4E]/35 px-2 py-0.5 text-[10.5px] font-semibold text-[#EAE0CC] hover:text-white cursor-pointer shrink-0 me-0.5"
            >
              {isAndroid ? t("common.openWith") : t("common.open")}
            </button>
          )}
          <button
            type="button"
            onClick={onOpenDetails}
            title={t("downloads.detailsTitle")}
            className="rounded p-1 text-slate-400 hover:text-indigo-200 hover:bg-white/[0.08] cursor-pointer"
          >
            <Info className="h-3 w-3" />
          </button>
          {task.status === "completed" && isVideo && (
            <button
              type="button"
              onClick={onOpenSubs}
              title={t("downloads.subsAndSyncTitle")}
              className="hidden md:inline-flex rounded p-1 text-amber-300 hover:bg-amber-500/15 cursor-pointer"
            >
              <Subtitles className="h-3 w-3" />
            </button>
          )}
          {task.status === "completed" && isArchive && (
            <button
              type="button"
              onClick={onExtract}
              title={t("downloads.extractTitle")}
              className="hidden md:inline-flex rounded p-1 text-indigo-300 hover:bg-indigo-500/15 cursor-pointer"
            >
              <FileArchive className="h-3 w-3" />
            </button>
          )}
          <button
            type="button"
            onClick={onRevealFolder}
            title={t("downloads.showInFolder")}
            className="rounded p-1 text-slate-400 hover:text-white hover:bg-white/[0.08] cursor-pointer"
          >
            <FolderOpen className="h-3 w-3" />
          </button>
          <button
            type="button"
            onClick={onRemoveList}
            title={t("downloads.removeListTitle")}
            className="rounded p-1 text-slate-500 hover:text-slate-200 hover:bg-white/[0.08] cursor-pointer"
          >
            <X className="h-3 w-3" />
          </button>
          <button
            type="button"
            onClick={onDeleteFromDevice}
            title={t("downloads.deletePermTitle")}
            className="rounded p-1 text-slate-500 hover:text-rose-400 hover:bg-rose-500/15 cursor-pointer"
          >
            <Trash2 className="h-3 w-3" />
          </button>
        </div>
      </div>
    );
  }

  return (
    <div
      data-queue-card-id={draggableQueue ? task.id : undefined}
      onPointerDown={(e) => {
        if (draggableQueue && onPointerDragStart) {
          onPointerDragStart(e, false);
        }
      }}
      onClick={onSelect}
      className={`relative rounded-xl border px-4 py-3.5 space-y-3 transition-all duration-150 ${
        isDragging
          ? "opacity-35 scale-[0.99] border-dashed border-[#E78A4E]/60 bg-[#111622]"
          : checked
          ? "border-[#E78A4E]/55 bg-[#E78A4E]/[0.07]"
          : selected
          ? "border-[#E78A4E]/45 bg-[#111622]"
          : "border-white/[0.07] bg-[#111622] hover:border-[#D4BE98]/20"
      }`}
    >
      {dropPos === "before" && (
        <div
          aria-hidden="true"
          className="pointer-events-none absolute -top-[5px] inset-x-2 h-[3px] rounded-full bg-[#E78A4E] shadow-[0_0_8px_rgba(231,138,78,0.75)]"
        />
      )}
      {dropPos === "after" && (
        <div
          aria-hidden="true"
          className="pointer-events-none absolute -bottom-[5px] inset-x-2 h-[3px] rounded-full bg-[#E78A4E] shadow-[0_0_8px_rgba(231,138,78,0.75)]"
        />
      )}
      {/* Row 1: Drag Handle + Checkbox + Filename + Badges + Actions */}
      <div className="flex flex-col sm:flex-row sm:items-start sm:justify-between gap-2.5 sm:gap-3">
        <div className="flex items-start gap-2.5 min-w-0 flex-1 w-full">
          {draggableQueue && (
            <div
              role="button"
              tabIndex={-1}
              data-drag-handle="true"
              onPointerDown={(e) => {
                e.stopPropagation();
                onPointerDragStart?.(e, true);
              }}
              title={t("downloads.dragReorderHint")}
              className="mt-0.5 flex flex-col items-center justify-center text-[#766A56] hover:text-[#EAE0CC] cursor-grab active:cursor-grabbing shrink-0 select-none touch-none"
            >
              <GripVertical className="h-4 w-4" />
            </div>
          )}
          {onToggleCheck && (
            <button
              type="button"
              data-no-drag="true"
              onClick={(e) => {
                e.stopPropagation();
                onToggleCheck(e.shiftKey);
              }}
              title={t("downloads.selectForBulk")}
              aria-label={t("downloads.selectForBulk")}
              className="mt-0.5 shrink-0 text-slate-500 hover:text-[#E78A4E] cursor-pointer"
            >
              {checked ? (
                <CheckSquare className="h-4 w-4 text-[#E78A4E]" />
              ) : (
                <Square className="h-4 w-4" />
              )}
            </button>
          )}
          <div className="min-w-0 flex-1">
          <div className="flex items-center gap-2 min-w-0">
            {task.status === "completed" && (
              <CheckCircle2 className="h-4 w-4 text-cyan-400 shrink-0" />
            )}
            {subDirLabel && (
              <span
                dir="ltr"
                title={task.file_path}
                className="rounded border border-white/[0.08] bg-white/[0.04] px-1.5 py-0.5 text-[10.5px] font-mono text-slate-400 shrink-0"
              >
                {subDirLabel}
              </span>
            )}
            <button
              type="button"
              dir="auto"
              onClick={(e) => {
                e.stopPropagation();
                if (task.status === "completed") {
                  onOpenFile();
                } else {
                  onOpenDetails();
                }
              }}
              onDoubleClick={(e) => e.stopPropagation()}
              className={`text-start text-sm font-medium text-white truncate cursor-pointer ${
                task.status === "completed"
                  ? "hover:text-[#E78A4E] hover:underline underline-offset-2"
                  : "hover:text-indigo-200"
              }`}
              title={
                task.status === "completed"
                  ? isAndroid
                    ? t("downloads.openAndroidTitle")
                    : t("home.openFile")
                  : t("downloads.inspectTitle")
              }
            >
              {task.name}
            </button>
          </div>

          <div className="mt-1.5 flex flex-wrap items-center gap-2 text-[11px] tabular-nums">
            <span
              className={`rounded border px-1.5 py-0.5 font-semibold uppercase tracking-wide text-[10px] ${statusColor(
                task.status
              )}`}
            >
              {statusLabel}
            </span>

            {showFolderChip && task.save_dir && (
              <button
                type="button"
                onClick={(e) => {
                  e.stopPropagation();
                  onRevealFolder();
                }}
                title={task.save_dir}
                className="inline-flex items-center gap-1 rounded border border-white/[0.08] bg-white/[0.03] hover:bg-white/[0.07] px-1.5 py-0.5 text-[10px] text-slate-300 max-w-[140px] truncate cursor-pointer"
              >
                <FolderOpen className="h-2.5 w-2.5 text-[#D4BE98] shrink-0" />
                <span dir="ltr" className="truncate">
                  {folderLeafName(task.save_dir)}
                </span>
              </button>
            )}

            {task.waiting_for_network && (
              <span className="inline-flex items-center gap-1 rounded border border-amber-500/40 bg-amber-500/15 px-1.5 py-0.5 text-[10px] font-medium text-amber-200">
                <WifiOff className="h-3 w-3 text-amber-400 animate-pulse" />
                {t("downloads.autoResuming")}
              </span>
            )}

            {task.source_provider && (
              <span
                dir="ltr"
                className={`rounded border px-1.5 py-0.5 text-[10px] font-medium ${providerAccent(
                  task.source_provider
                )}`}
              >
                {providerDisplayName(task.source_provider)}
              </span>
            )}

            <span className="inline-flex items-center gap-1 text-slate-400">
              <Layers className="h-3 w-3 text-indigo-400" />
              {task.supports_range && task.segments.length > 1
                ? t("downloads.parallel", { count: task.segments.length })
                : t("downloads.singleStream")}
            </span>

            {!task.supports_range &&
              (task.status === "downloading" || task.status === "paused") &&
              (task.total_bytes > 0 || task.downloaded_bytes > 0) && (
                <span
                  title={t("downloads.noResumeBadgeTitle")}
                  className="inline-flex items-center rounded border border-[#E78A4E]/35 bg-[#E78A4E]/12 px-1.5 py-0.5 text-[10px] font-medium text-[#E78A4E]"
                >
                  {t("downloads.noResumeBadge")}
                </span>
              )}

            <span dir="ltr" className="text-slate-300">
              {formatBytes(task.downloaded_bytes)}
              {task.total_bytes > 0 && ` / ${formatBytes(task.total_bytes)}`}
            </span>

            {task.status === "downloading" && (
              <>
                <span dir="ltr" className="text-emerald-300 font-semibold">
                  {formatSpeed(task.speed_bytes_per_sec, speedUnit)}
                </span>
                <span className="text-slate-400">
                  {t("common.eta", { time: formatEta(task.eta_seconds) })}
                </span>
              </>
            )}

            {task.status === "completed" && completedShort && (
              <span
                title={completedFull}
                className="inline-flex items-center gap-1 text-slate-400 tabular-nums"
              >
                <Clock className="h-3 w-3 text-slate-500 shrink-0" />
                <span dir="ltr">{completedShort}</span>
              </span>
            )}

            {task.subtitle_summary && (
              <span className="inline-flex items-center gap-1 rounded border border-amber-500/30 bg-amber-500/10 px-1.5 py-0.5 text-[10px] font-medium text-amber-200">
                <Subtitles className="h-3 w-3 text-amber-400" />
                {task.subtitle_summary}
              </span>
            )}

            {task.extract_summary && (
              <span className="inline-flex items-center gap-1 rounded border border-indigo-500/30 bg-indigo-500/10 px-1.5 py-0.5 text-[10px] font-medium text-indigo-200">
                <FileArchive className="h-3 w-3 text-indigo-400" />
                {task.extract_summary}
              </span>
            )}

            {task.status === "completed" && integrityStatus === "verifying" && (
              <span className="inline-flex items-center gap-1 rounded border border-indigo-500/35 bg-indigo-500/15 px-1.5 py-0.5 text-[10px] font-medium text-indigo-200">
                <Loader2 className="h-3 w-3 animate-spin" />
                {t("downloads.integrity.verifying")}
              </span>
            )}

            {task.status === "completed" && integrityStatus === "verified" && (
              <span
                title={task.integrity_digest ? `MD5: ${task.integrity_digest}` : undefined}
                className="inline-flex items-center gap-1 rounded border border-emerald-500/35 bg-emerald-500/12 px-1.5 py-0.5 text-[10px] font-semibold text-emerald-300"
              >
                <ShieldCheck className="h-3 w-3" />
                {t("downloads.integrity.verified")}
              </span>
            )}

            {task.status === "completed" && integrityStatus === "mismatch" && (
              <span
                title={task.integrity_error || undefined}
                className="inline-flex items-center gap-1 rounded border border-rose-500/45 bg-rose-500/15 px-1.5 py-0.5 text-[10px] font-semibold text-rose-200"
              >
                <ShieldAlert className="h-3 w-3 text-rose-400" />
                {t("downloads.integrity.mismatch")}
              </span>
            )}
          </div>
          </div>
        </div>

        {/* Action buttons */}
        <div className="flex flex-wrap items-center gap-1.5 sm:gap-1 shrink-0">
          {draggableQueue && (canMoveUp || canMoveDown) && (
            <div className="inline-flex items-center rounded-lg border border-white/[0.08] bg-white/[0.03] overflow-hidden">
              <button
                type="button"
                disabled={!canMoveUp}
                onClick={(e) => {
                  e.stopPropagation();
                  onMoveUp?.();
                }}
                title={t("downloads.moveUpTitle")}
                aria-label={t("downloads.moveUpTitle")}
                className="p-1.5 text-slate-300 hover:text-white hover:bg-white/[0.08] disabled:opacity-30 cursor-pointer disabled:cursor-default"
              >
                <ChevronUp className="h-3.5 w-3.5" />
              </button>
              <button
                type="button"
                disabled={!canMoveDown}
                onClick={(e) => {
                  e.stopPropagation();
                  onMoveDown?.();
                }}
                title={t("downloads.moveDownTitle")}
                aria-label={t("downloads.moveDownTitle")}
                className="p-1.5 text-slate-300 hover:text-white hover:bg-white/[0.08] disabled:opacity-30 cursor-pointer disabled:cursor-default"
              >
                <ChevronDown className="h-3.5 w-3.5" />
              </button>
            </div>
          )}

          {task.status === "queued" && (
            <button
              onClick={onMoveToTop}
              title={t("downloads.moveToTopTitle")}
              className="rounded-lg border border-indigo-500/30 bg-indigo-500/15 hover:bg-indigo-500/25 p-1.5 text-indigo-300 cursor-pointer"
            >
              <ArrowUpToLine className="h-3.5 w-3.5" />
            </button>
          )}

          {isRunning && (
            <button
              onClick={onPause}
              title={
                !task.supports_range && task.status === "downloading" && task.downloaded_bytes > 0
                  ? t("downloads.pauseNoResumeTitle")
                  : t("downloads.pauseTitle")
              }
              className="rounded-lg border border-white/[0.08] bg-white/[0.04] hover:bg-amber-500/20 hover:text-amber-300 p-1.5 text-slate-300 cursor-pointer"
            >
              <Pause className="h-3.5 w-3.5" />
            </button>
          )}

          {(task.status === "paused" ||
            task.status === "failed" ||
            task.status === "cancelled") && (
            <button
              onClick={onResume}
              title={
                task.status === "paused"
                  ? task.supports_range
                    ? t("downloads.resumeTitle")
                    : t("downloads.restartFromZeroTitle")
                  : t("downloads.retryTitle")
              }
              className="rounded-lg border border-emerald-500/30 bg-emerald-500/15 hover:bg-emerald-500/25 p-1.5 text-emerald-300 cursor-pointer"
            >
              {task.status === "paused" ? (
                <Play className="h-3.5 w-3.5" />
              ) : (
                <RotateCcw className="h-3.5 w-3.5" />
              )}
            </button>
          )}

          {task.status === "completed" && isVideo && (
            <button
              onClick={onOpenSubs}
              title={t("downloads.subsAndSyncTitle")}
              className="inline-flex items-center gap-1 rounded-lg border border-amber-500/35 bg-amber-500/15 hover:bg-amber-500/25 px-2.5 py-1.5 text-xs font-medium text-amber-200 cursor-pointer"
            >
              <Subtitles className="h-3.5 w-3.5" />
              <span>{t("downloads.subsAndSync")}</span>
            </button>
          )}

          {task.status === "completed" && isArchive && (
            <button
              onClick={onExtract}
              title={t("downloads.extractTitle")}
              className="inline-flex items-center gap-1 rounded-lg border border-indigo-500/35 bg-indigo-500/15 hover:bg-indigo-500/25 px-2.5 py-1.5 text-xs font-medium text-indigo-200 cursor-pointer"
            >
              <FileArchive className="h-3.5 w-3.5" />
              <span>{t("downloads.extract")}</span>
            </button>
          )}

          {task.status === "completed" && (
            <button
              type="button"
              disabled={isVerifying}
              onClick={onVerifyIntegrity}
              title={t("downloads.integrity.verifyTitle")}
              className={`inline-flex items-center gap-1 rounded-lg border px-2 py-1.5 text-xs font-medium cursor-pointer disabled:opacity-50 ${
                integrityStatus === "mismatch"
                  ? "border-rose-500/40 bg-rose-500/15 hover:bg-rose-500/25 text-rose-200"
                  : integrityStatus === "verified"
                  ? "border-emerald-500/35 bg-emerald-500/12 hover:bg-emerald-500/20 text-emerald-200"
                  : "border-white/[0.1] bg-white/[0.04] hover:bg-emerald-500/15 hover:text-emerald-200 text-slate-300"
              }`}
            >
              {isVerifying ? (
                <Loader2 className="h-3.5 w-3.5 animate-spin" />
              ) : integrityStatus === "mismatch" ? (
                <ShieldAlert className="h-3.5 w-3.5" />
              ) : (
                <ShieldCheck className="h-3.5 w-3.5" />
              )}
              <span className="hidden lg:inline">{t("downloads.integrity.verify")}</span>
            </button>
          )}

          <button
            onClick={onOpenDetails}
            title={t("downloads.detailsTitle")}
            className="rounded-lg p-1.5 text-slate-400 hover:text-indigo-200 hover:bg-white/[0.07] cursor-pointer"
          >
            <Info className="h-3.5 w-3.5" />
          </button>

          {task.status === "completed" && (
            <button
              onClick={onOpenFile}
              title={isAndroid ? t("downloads.openAndroidTitle") : t("home.openFile")}
              className="min-h-[36px] md:min-h-0 inline-flex items-center gap-1 rounded-lg bg-cyan-600/80 hover:bg-cyan-500 px-2.5 py-1.5 text-xs font-medium text-white cursor-pointer"
            >
              <ExternalLink className="h-3.5 w-3.5" />
              <span>{isAndroid ? t("common.openWith") : t("common.open")}</span>
            </button>
          )}

          <button
            onClick={onRevealFolder}
            title={t("downloads.showInFolder")}
            className="rounded-lg p-1.5 text-slate-400 hover:text-white hover:bg-white/[0.07] cursor-pointer"
          >
            <FolderOpen className="h-3.5 w-3.5" />
          </button>

          <button
            onClick={onRemoveList}
            title={t("downloads.removeListTitle")}
            className="rounded-lg p-1.5 text-slate-500 hover:text-slate-200 hover:bg-white/[0.07] cursor-pointer"
          >
            <X className="h-3.5 w-3.5" />
          </button>

          <button
            onClick={onDeleteFromDevice}
            title={t("downloads.deletePermTitle")}
            className="rounded-lg p-1.5 text-slate-500 hover:text-rose-400 hover:bg-rose-500/15 cursor-pointer"
          >
            <Trash2 className="h-3.5 w-3.5" />
          </button>
        </div>
      </div>

      {/* Row 2: Overall Progress + Live Multi-Segment Bar (GPU scaleX transform = zero reflow!) */}
      <div className="space-y-1.5">
        <div className="flex items-center gap-3">
          <div className="flex-1 h-2 rounded-full bg-white/[0.07] overflow-hidden">
            {task.status === "starting" && pct < 1 ? (
              <div className="h-full w-full rounded-full bg-[#E78A4E] db-bar-indeterminate" />
            ) : (
              <div
                className={`h-full w-full ltr:origin-left rtl:origin-right rounded-full transition-transform duration-200 ${
                  task.status === "downloading" ? "will-change-transform " : ""
                }${
                  task.status === "completed"
                    ? "bg-[#D4BE98]"
                    : task.status === "failed" || task.status === "cancelled"
                    ? "bg-[#D86F5B]"
                    : task.status === "paused"
                    ? "bg-[#D4BE98]/55"
                    : "bg-[#E78A4E]"
                }`}
                style={{ transform: `scaleX(${Math.max(0, Math.min(1, pct / 100))})` }}
              />
            )}
          </div>
          <span className="text-xs font-semibold text-slate-200 tabular-nums w-12 text-end">
            <span dir="ltr">{pct.toFixed(1)}%</span>
          </span>
        </div>

        {/* Multi-segment visualizer (IDM / MDM style) */}
        {task.segments.length > 1 && task.status !== "completed" && (
          <div
            className="grid gap-1"
            style={{
              gridTemplateColumns: `repeat(${task.segments.length}, minmax(0, 1fr))`,
            }}
          >
            {task.segments.map((seg) => {
              const segTotal = seg.end >= seg.start ? seg.end - seg.start + 1 : 1;
              const segFrac = seg.done
                ? 1
                : Math.max(0, Math.min(1, seg.downloaded / segTotal));
              return (
                <div
                  key={seg.index}
                  title={t("downloads.chunkTooltip", {
                    index: seg.index + 1,
                    pct: (segFrac * 100).toFixed(0),
                  })}
                  className="h-1 rounded-full bg-white/[0.06] overflow-hidden"
                >
                  <div
                    className={`h-full w-full ltr:origin-left rtl:origin-right transition-transform duration-200 ${
                      seg.done ? "bg-emerald-400" : "bg-indigo-400"
                    }`}
                    style={{ transform: `scaleX(${segFrac})` }}
                  />
                </div>
              );
            })}
          </div>
        )}
      </div>

      {task.error && (
        <div
          className={`flex flex-wrap items-center justify-between gap-2 rounded-lg border px-3 py-1.5 text-[11px] ${
            task.waiting_for_network
              ? "border-amber-500/30 bg-amber-500/10 text-amber-200"
              : "border-rose-500/25 bg-rose-500/10 text-rose-300"
          }`}
        >
          <span dir="auto" className="min-w-0 break-words">{task.error}</span>
          {task.status === "failed" && (
            <button
              type="button"
              onClick={onCopyDebug}
              className="inline-flex items-center gap-1 rounded border border-rose-400/35 bg-rose-500/15 hover:bg-rose-500/25 px-2 py-0.5 text-[10px] font-semibold text-rose-100 cursor-pointer shrink-0"
            >
              <ClipboardCopy className="h-3 w-3" />
              <span>{t("downloads.copyDebugInfo")}</span>
            </button>
          )}
        </div>
      )}
    </div>
  );
});

interface DownloadPackCardProps {
  group: DownloadPackGroup;
  compact: boolean;
  expanded: boolean;
  allChecked: boolean;
  someChecked: boolean;
  confirmDelete: boolean;
  speedUnit: SpeedUnit;
  onToggleExpand: () => void;
  onToggleCheck: () => void;
  onPauseAll: () => void;
  onResumeAll: () => void;
  onVerifyAll: () => void;
  onRevealFolder: () => void;
  onRemoveAll: () => void;
  onDeleteAll: () => void;
  renderChildren: () => React.ReactNode;
}

const DownloadPackCard = memo(function DownloadPackCard({
  group,
  compact,
  expanded,
  allChecked,
  someChecked,
  confirmDelete,
  speedUnit,
  onToggleExpand,
  onToggleCheck,
  onPauseAll,
  onResumeAll,
  onVerifyAll,
  onRevealFolder,
  onRemoveAll,
  onDeleteAll,
  renderChildren,
}: DownloadPackCardProps) {
  const { t } = useI18n();
  const totalCount = group.tasks.length;
  const pct =
    group.totalBytes > 0
      ? Math.min(100, (group.downloadedBytes / group.totalBytes) * 100)
      : totalCount > 0
      ? Math.min(100, (group.completedCount / totalCount) * 100)
      : 0;
  const hasRunning = group.downloadingCount > 0 || group.queuedCount > 0;
  const hasPaused = group.pausedCount > 0 || group.failedCount > 0;
  const packMismatchCount = group.tasks.filter((x) => x.integrity_status === "mismatch").length;
  const packVerifyingCount = group.tasks.filter((x) => x.integrity_status === "verifying").length;
  const packVerifiedCount = group.tasks.filter((x) => x.integrity_status === "verified").length;
  const packCompletedShort =
    group.overallStatus === "completed" ? formatCompletedAtShort(group.completedAt) : "";
  const packCompletedFull =
    group.overallStatus === "completed" ? formatCompletedAtFull(group.completedAt) : "";
  const filesPill =
    group.overallStatus === "completed"
      ? t("downloads.pack.filesCount", { count: totalCount })
      : t("downloads.pack.filesDone", { done: group.completedCount, total: totalCount });

  if (compact) {
    return (
      <div className="bg-transparent">
        <div
          onClick={onToggleExpand}
          className={`group relative flex items-center gap-2 px-2.5 py-2 text-xs transition-colors cursor-pointer ${
            allChecked
              ? "bg-[#E78A4E]/[0.1]"
              : expanded
              ? "bg-white/[0.045]"
              : "hover:bg-white/[0.035]"
          }`}
        >
          {/* Multi-select checkbox for entire pack */}
          <button
            type="button"
            onClick={(e) => {
              e.stopPropagation();
              onToggleCheck();
            }}
            title={t("downloads.selectForBulk")}
            aria-label={t("downloads.selectForBulk")}
            className="shrink-0 text-slate-500 hover:text-[#E78A4E] cursor-pointer"
          >
            {allChecked ? (
              <CheckSquare className="h-3.5 w-3.5 text-[#E78A4E]" />
            ) : someChecked ? (
              <CheckSquare className="h-3.5 w-3.5 text-[#E78A4E]/55" />
            ) : (
              <Square className="h-3.5 w-3.5" />
            )}
          </button>

          {/* Expand chevron */}
          <button
            type="button"
            onClick={(e) => {
              e.stopPropagation();
              onToggleExpand();
            }}
            aria-expanded={expanded}
            title={expanded ? t("downloads.pack.collapseTitle") : t("downloads.pack.expandTitle")}
            className="shrink-0 text-[#E78A4E] hover:text-white cursor-pointer"
          >
            <ChevronRight
              className={`h-3.5 w-3.5 transition-transform duration-150 ${
                expanded ? "rotate-90" : "rtl:rotate-180"
              }`}
            />
          </button>

          {/* Source pill */}
          <span
            dir="ltr"
            className={`inline-flex items-center justify-center rounded px-1.5 py-0.5 text-[10px] font-semibold w-12 shrink-0 border ${
              group.sourceProvider
                ? providerAccent(group.sourceProvider)
                : "border-emerald-500/35 bg-emerald-500/15 text-emerald-300"
            }`}
          >
            {compactSourceLabel(group.sourceProvider)}
          </span>

          {/* Pack icon + title + file count pill */}
          <div className="flex items-center gap-1.5 min-w-0 flex-1">
            <Layers className="h-3.5 w-3.5 text-[#E78A4E] shrink-0" />
            <span dir="auto" title={group.title} className="text-xs font-semibold text-white truncate">
              {group.title}
            </span>
            <span className="inline-flex items-center rounded-md border border-[#E78A4E]/30 bg-[#E78A4E]/12 px-1.5 py-0 text-[10px] font-semibold text-[#E78A4E] shrink-0 tabular-nums">
              {filesPill}
            </span>
          </div>

          {/* Combined size */}
          <span
            dir="ltr"
            className="hidden sm:inline-block w-20 text-end text-[11px] text-slate-300 tabular-nums shrink-0"
          >
            {group.totalBytes > 0 ? formatBytes(group.totalBytes) : "—"}
          </span>

          {/* Combined status / progress / speed */}
          <div className="w-32 sm:w-52 flex items-center gap-2 shrink-0 tabular-nums">
            {group.overallStatus === "downloading" ? (
              <div className="flex items-center gap-1.5 w-full">
                <div className="flex-1 h-1.5 rounded-full bg-white/[0.08] overflow-hidden min-w-[36px]">
                  <div
                    className="h-full w-full ltr:origin-left rtl:origin-right rounded-full bg-[#E78A4E]"
                    style={{ transform: `scaleX(${Math.max(0.02, Math.min(1, pct / 100))})` }}
                  />
                </div>
                <span dir="ltr" className="text-[11px] font-semibold text-emerald-300 shrink-0">
                  {formatSpeed(group.speedBps, speedUnit)}
                </span>
                <span dir="ltr" className="hidden md:inline text-[10px] text-slate-400 shrink-0">
                  {pct.toFixed(0)}%
                </span>
              </div>
            ) : group.overallStatus === "completed" ? (
              <span
                title={packCompletedFull || t("downloads.status.completed")}
                className="inline-flex items-center gap-1 text-[11px] truncate"
              >
                <span className="font-medium text-[#D4BE98] shrink-0">
                  {t("downloads.status.completed")}
                </span>
                {packCompletedShort && (
                  <span dir="ltr" className="text-[10.5px] text-slate-400 tabular-nums truncate">
                    · {packCompletedShort}
                  </span>
                )}
              </span>
            ) : group.overallStatus === "paused" ? (
              <span className="inline-flex items-center gap-1.5 text-[11px] text-amber-300 truncate">
                <span className="truncate">{t("downloads.status.paused")}</span>
                {pct > 0 && (
                  <span dir="ltr" className="text-slate-400 shrink-0">
                    {pct.toFixed(0)}%
                  </span>
                )}
              </span>
            ) : group.overallStatus === "failed" ? (
              <span className="text-[11px] font-medium text-rose-300 truncate">
                {t("downloads.status.failed")}
              </span>
            ) : (
              <span className="text-[11px] text-slate-400 truncate">
                {t("downloads.status.queued")}
              </span>
            )}
          </div>

          {/* Pack action icons */}
          <div
            className="flex items-center justify-end gap-0.5 shrink-0 md:min-w-[120px]"
            onClick={(e) => e.stopPropagation()}
          >
            {hasRunning && (
              <button
                type="button"
                onClick={onPauseAll}
                title={t("downloads.pack.pauseAll")}
                className="rounded p-1 text-slate-300 hover:text-amber-300 hover:bg-amber-500/15 cursor-pointer"
              >
                <Pause className="h-3 w-3" />
              </button>
            )}
            {hasPaused && (
              <button
                type="button"
                onClick={onResumeAll}
                title={t("downloads.pack.resumeAll")}
                className="rounded p-1 text-emerald-300 hover:bg-emerald-500/15 cursor-pointer"
              >
                <Play className="h-3 w-3" />
              </button>
            )}
            {group.completedCount > 0 && (
              <button
                type="button"
                disabled={packVerifyingCount > 0}
                onClick={onVerifyAll}
                title={t("downloads.integrity.verifyPackTitle")}
                className={`rounded p-1 cursor-pointer disabled:opacity-50 ${
                  packMismatchCount > 0
                    ? "text-rose-300 hover:bg-rose-500/15"
                    : packVerifiedCount === group.completedCount && packVerifiedCount > 0
                    ? "text-emerald-300 hover:bg-emerald-500/15"
                    : "text-slate-400 hover:text-emerald-300 hover:bg-emerald-500/15"
                }`}
              >
                {packVerifyingCount > 0 ? (
                  <Loader2 className="h-3 w-3 animate-spin" />
                ) : packMismatchCount > 0 ? (
                  <ShieldAlert className="h-3 w-3" />
                ) : (
                  <ShieldCheck className="h-3 w-3" />
                )}
              </button>
            )}
            <button
              type="button"
              onClick={onRevealFolder}
              title={t("downloads.showInFolder")}
              className="rounded p-1 text-slate-400 hover:text-white hover:bg-white/[0.08] cursor-pointer"
            >
              <FolderOpen className="h-3 w-3" />
            </button>
            <button
              type="button"
              onClick={onRemoveAll}
              title={t("downloads.pack.removeAll")}
              className="rounded p-1 text-slate-500 hover:text-slate-200 hover:bg-white/[0.08] cursor-pointer"
            >
              <X className="h-3 w-3" />
            </button>
            <button
              type="button"
              onClick={onDeleteAll}
              title={t("downloads.pack.deleteAll")}
              className={`rounded p-1 cursor-pointer ${
                confirmDelete
                  ? "bg-rose-500/25 text-rose-200 px-1.5 text-[10px] font-semibold"
                  : "text-slate-500 hover:text-rose-300 hover:bg-rose-500/15"
              }`}
            >
              {confirmDelete ? (
                <span>{t("downloads.pack.confirmDelete", { count: totalCount })}</span>
              ) : (
                <Trash2 className="h-3 w-3" />
              )}
            </button>
          </div>
        </div>

        {/* Collapsible Nested Files Dropdown */}
        {expanded && (
          <div className="border-t border-[#E78A4E]/15 bg-[#0b0e14]/85 ps-5 md:ps-7 pe-1 py-1">
            <div className="flex items-center justify-between gap-2 px-2 py-1 text-[10.5px] text-[#99896E] border-b border-white/[0.05]">
              <span>
                {t("downloads.pack.summary", {
                  done: group.completedCount,
                  active: group.downloadingCount,
                  queued: group.queuedCount,
                })}
              </span>
              <button
                type="button"
                onClick={onToggleExpand}
                className="text-[#E78A4E] hover:underline cursor-pointer"
              >
                {t("downloads.pack.collapseTitle")}
              </button>
            </div>
            <div className="max-h-[420px] overflow-y-auto divide-y divide-white/[0.04]">
              {renderChildren()}
            </div>
          </div>
        )}
      </div>
    );
  }

  // Cards Mode Pack Card
  return (
    <div
      className={`rounded-xl border transition-all overflow-hidden ${
        allChecked
          ? "border-[#E78A4E]/55 bg-[#E78A4E]/[0.05]"
          : expanded
          ? "border-[#E78A4E]/35 bg-[#111622]"
          : "border-white/[0.08] bg-[#111622] hover:border-white/[0.15]"
      }`}
    >
      <div
        onClick={onToggleExpand}
        className="p-3.5 md:p-4 space-y-2.5 cursor-pointer"
      >
        <div className="flex items-start justify-between gap-3">
          <div className="min-w-0 flex-1 flex items-start gap-2.5">
            <button
              type="button"
              onClick={(e) => {
                e.stopPropagation();
                onToggleCheck();
              }}
              title={t("downloads.selectForBulk")}
              aria-label={t("downloads.selectForBulk")}
              className="mt-0.5 shrink-0 text-slate-500 hover:text-[#E78A4E] cursor-pointer"
            >
              {allChecked ? (
                <CheckSquare className="h-4 w-4 text-[#E78A4E]" />
              ) : someChecked ? (
                <CheckSquare className="h-4 w-4 text-[#E78A4E]/55" />
              ) : (
                <Square className="h-4 w-4" />
              )}
            </button>

            <button
              type="button"
              onClick={(e) => {
                e.stopPropagation();
                onToggleExpand();
              }}
              aria-expanded={expanded}
              title={expanded ? t("downloads.pack.collapseTitle") : t("downloads.pack.expandTitle")}
              className="mt-0.5 shrink-0 rounded-md border border-[#E78A4E]/25 bg-[#E78A4E]/10 p-1 text-[#E78A4E] hover:bg-[#E78A4E]/20 cursor-pointer"
            >
              <ChevronRight
                className={`h-3.5 w-3.5 transition-transform duration-150 ${
                  expanded ? "rotate-90" : "rtl:rotate-180"
                }`}
              />
            </button>

            <div className="min-w-0 flex-1 space-y-1.5">
              <div className="flex items-center gap-2 min-w-0">
                <Layers className="h-4 w-4 text-[#E78A4E] shrink-0" />
                <span
                  dir="auto"
                  title={group.title}
                  className="text-sm font-semibold text-white truncate"
                >
                  {group.title}
                </span>
                <span className="inline-flex items-center rounded-md border border-[#E78A4E]/35 bg-[#E78A4E]/15 px-2 py-0.5 text-[10.5px] font-semibold text-[#E78A4E] shrink-0 tabular-nums">
                  {filesPill}
                </span>
              </div>

              <div className="flex flex-wrap items-center gap-2 text-[11px] text-slate-400">
                <span
                  className={`inline-flex items-center rounded border px-1.5 py-0.5 text-[10px] font-semibold uppercase ${statusColor(
                    group.overallStatus
                  )}`}
                >
                  {t(`downloads.status.${group.overallStatus}` as TranslationKey)}
                </span>
                {group.sourceProvider && (
                  <span
                    className={`rounded border px-1.5 py-0.5 text-[10px] font-medium ${providerAccent(
                      group.sourceProvider
                    )}`}
                  >
                    {providerDisplayName(group.sourceProvider)}
                  </span>
                )}
                {group.totalBytes > 0 && (
                  <span dir="ltr" className="tabular-nums text-slate-300">
                    {formatBytes(group.downloadedBytes)} / {formatBytes(group.totalBytes)}
                  </span>
                )}
                {group.overallStatus === "downloading" && group.speedBps > 0 && (
                  <span dir="ltr" className="font-semibold text-emerald-300 tabular-nums">
                    {formatSpeed(group.speedBps, speedUnit)}
                  </span>
                )}
                {group.overallStatus === "downloading" && group.etaSeconds !== null && (
                  <span dir="ltr" className="tabular-nums text-slate-400">
                    {t("common.eta", { time: formatEta(group.etaSeconds) })}
                  </span>
                )}
                {group.overallStatus === "completed" && packCompletedShort && (
                  <span
                    title={packCompletedFull}
                    className="inline-flex items-center gap-1 text-slate-400 tabular-nums"
                  >
                    <Clock className="h-3 w-3 text-slate-500 shrink-0" />
                    <span dir="ltr">{packCompletedShort}</span>
                  </span>
                )}
                <span className="text-[10.5px] text-[#99896E]">
                  {t("downloads.pack.summary", {
                    done: group.completedCount,
                    active: group.downloadingCount,
                    queued: group.queuedCount,
                  })}
                </span>
              </div>
            </div>
          </div>

          <div
            className="flex items-center gap-1.5 shrink-0"
            onClick={(e) => e.stopPropagation()}
          >
            {hasRunning && (
              <button
                type="button"
                onClick={onPauseAll}
                title={t("downloads.pack.pauseAll")}
                className="db-press rounded-lg border border-amber-500/35 bg-amber-500/10 hover:bg-amber-500/20 p-1.5 text-amber-200 cursor-pointer"
              >
                <Pause className="h-3.5 w-3.5" />
              </button>
            )}
            {hasPaused && (
              <button
                type="button"
                onClick={onResumeAll}
                title={t("downloads.pack.resumeAll")}
                className="db-press rounded-lg border border-emerald-500/35 bg-emerald-500/15 hover:bg-emerald-500/25 p-1.5 text-emerald-200 cursor-pointer"
              >
                <Play className="h-3.5 w-3.5" />
              </button>
            )}
            {group.completedCount > 0 && (
              <button
                type="button"
                disabled={packVerifyingCount > 0}
                onClick={onVerifyAll}
                title={t("downloads.integrity.verifyPackTitle")}
                className={`rounded-lg border p-1.5 cursor-pointer disabled:opacity-50 ${
                  packMismatchCount > 0
                    ? "border-rose-500/40 bg-rose-500/15 text-rose-200 hover:bg-rose-500/25"
                    : packVerifiedCount === group.completedCount && packVerifiedCount > 0
                    ? "border-emerald-500/35 bg-emerald-500/12 text-emerald-200 hover:bg-emerald-500/20"
                    : "border-white/[0.08] bg-white/[0.03] text-slate-300 hover:text-emerald-200 hover:bg-emerald-500/15"
                }`}
              >
                {packVerifyingCount > 0 ? (
                  <Loader2 className="h-3.5 w-3.5 animate-spin" />
                ) : packMismatchCount > 0 ? (
                  <ShieldAlert className="h-3.5 w-3.5" />
                ) : (
                  <ShieldCheck className="h-3.5 w-3.5" />
                )}
              </button>
            )}
            <button
              type="button"
              onClick={onRevealFolder}
              title={t("downloads.showInFolder")}
              className="rounded-lg border border-white/[0.08] bg-white/[0.03] hover:bg-white/[0.08] p-1.5 text-slate-300 hover:text-white cursor-pointer"
            >
              <FolderOpen className="h-3.5 w-3.5" />
            </button>
            <button
              type="button"
              onClick={onRemoveAll}
              title={t("downloads.pack.removeAll")}
              className="rounded-lg border border-white/[0.08] bg-white/[0.03] hover:bg-white/[0.08] p-1.5 text-slate-400 hover:text-white cursor-pointer"
            >
              <X className="h-3.5 w-3.5" />
            </button>
            <button
              type="button"
              onClick={onDeleteAll}
              title={t("downloads.pack.deleteAll")}
              className={`rounded-lg border p-1.5 cursor-pointer ${
                confirmDelete
                  ? "border-rose-500/50 bg-rose-500/25 px-2.5 text-xs font-semibold text-rose-100"
                  : "border-white/[0.08] bg-white/[0.03] hover:border-rose-500/40 hover:bg-rose-500/15 text-slate-400 hover:text-rose-300"
              }`}
            >
              {confirmDelete ? (
                <span>{t("downloads.pack.confirmDelete", { count: totalCount })}</span>
              ) : (
                <Trash2 className="h-3.5 w-3.5" />
              )}
            </button>
          </div>
        </div>

        {/* Combined Pack Progress Bar */}
        <div className="flex items-center gap-3">
          <div className="flex-1 h-2 rounded-full bg-white/[0.07] overflow-hidden">
            <div
              className={`h-full w-full ltr:origin-left rtl:origin-right rounded-full transition-transform duration-300 ${
                group.overallStatus === "completed"
                  ? "bg-cyan-400"
                  : group.overallStatus === "failed"
                  ? "bg-rose-400"
                  : group.overallStatus === "paused"
                  ? "bg-amber-400"
                  : "bg-[#E78A4E]"
              }`}
              style={{ transform: `scaleX(${Math.max(0.01, Math.min(1, pct / 100))})` }}
            />
          </div>
          <span dir="ltr" className="text-xs font-semibold text-slate-300 tabular-nums shrink-0 w-11 text-end">
            {pct.toFixed(1)}%
          </span>
        </div>
      </div>

      {/* Expandable Nested Files Dropdown */}
      {expanded && (
        <div className="border-t border-white/[0.08] bg-[#0b0e14]/75 px-3 py-2.5">
          <div className="max-h-[420px] overflow-y-auto space-y-2 pe-1">
            {renderChildren()}
          </div>
        </div>
      )}
    </div>
  );
});
