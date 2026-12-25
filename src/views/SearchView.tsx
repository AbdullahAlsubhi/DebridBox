import { memo, useMemo, useRef, useState, useEffect } from "react";
import {
  ArrowDown,
  ArrowUp,
  Bookmark,
  CheckSquare,
  ChevronDown,
  ChevronUp,
  Clock,
  CloudUpload,
  Copy,
  Download,
  ExternalLink,
  FileArchive,
  Filter,
  Languages,
  Loader2,
  Puzzle,
  RefreshCw,
  Search,
  SlidersHorizontal,
  Square,
  X,
  Zap,
} from "lucide-react";
import { BrandLoader, BrandMark } from "../components/BrandMark";
import {
  COUNT_FILES,
  COUNT_ITEMS,
  COUNT_RESULTS,
  formatPlural,
  translateCategory,
  useI18n,
  type TranslationKey,
} from "../lib/i18n";
import type {
  AccountView,
  CloudItem,
  SaveChoice,
  SearchCategory,
  SearchEngineDescriptor,
  SearchResponse,
  SearchResult,
} from "../types";
import { api } from "../lib/api";
import {
  formatBytes,
  formatRelativeDate,
  isTorrentJunkFile,
  joinFolderPath,
  sanitizeFolderName,
} from "../lib/format";

interface SearchViewProps {
  activeAccount: AccountView | null;
  autoDownloadCached: boolean;
  createPackSubfolder?: boolean;
  isAndroid?: boolean;
  engines?: SearchEngineDescriptor[];
  watchNewCount?: number;
  onOpenWatchList?: () => void;
  onOpenSearchPlugins?: (autoCheck?: boolean) => void;
  recentSearches: string[];
  onSearchPerformed: (query: string) => void;
  onRemoveRecentSearch: (query: string) => void;
  onClearRecentSearches: () => void;
  externalSearch: { query: string; category: SearchCategory; nonce: number } | null;
  requestSaveDir: (itemName: string, sizeHint?: number) => Promise<SaveChoice | null>;
  onCloudUpdated: () => void;
  onNeedsFilePick: (item: CloudItem, saveDir: string | null) => void;
  onDownloadStarted: () => void;
  onGoToSettings: () => void;
  onNotify: (type: "success" | "error" | "info", title: string, detail?: string) => void;
  focusTrigger: number;
}

type QualityTag = "4k" | "1080p" | "720p" | "hdr" | "dv" | "atmos" | "x265" | "remux";

const QUALITY_TAGS: {
  id: QualityTag;
  label: string;
  group: "res" | "fmt";
  re: RegExp;
}[] = [
  { id: "4k", label: "4K / 2160p", group: "res", re: /\b(2160p|4k|uhd)\b/i },
  { id: "1080p", label: "1080p", group: "res", re: /\b1080p\b/i },
  { id: "720p", label: "720p", group: "res", re: /\b720p\b/i },
  { id: "dv", label: "Dolby Vision", group: "fmt", re: /(?:^|[\s.\-_(\[+/,])(dolby[\s.\-_]*vision|dovi|dv)(?:$|[\s.\-_)\]+/,])/i },
  { id: "hdr", label: "HDR", group: "fmt", re: /(?:^|[\s.\-_(\[+/,])(hdr10\+?|hdr10plus|hdr10p|hdr|hlg)(?:$|[\s.\-_)\]+/,]|(?=[a-z0-9]))/i },
  { id: "atmos", label: "Dolby Atmos", group: "fmt", re: /(?:^|[\s.\-_(\[+/,])(dolby[\s.\-_]*atmos|atmos)(?:$|[\s.\-_)\]+/,])/i },
  { id: "x265", label: "x265 / HEVC", group: "fmt", re: /\b(x265|h\.?265|hevc)\b/i },
  { id: "remux", label: "Remux", group: "fmt", re: /\bremux\b/i },
];

function mediaTagBadgeClass(tag: string): string {
  switch (tag) {
    case "Dolby Vision":
      return "border-fuchsia-500/45 bg-fuchsia-500/15 text-fuchsia-300";
    case "HDR10+":
      return "border-orange-500/45 bg-orange-500/15 text-orange-300";
    case "HDR10":
    case "HDR":
    case "HLG":
      return "border-amber-500/45 bg-amber-500/15 text-amber-300";
    case "Dolby Atmos":
      return "border-cyan-500/45 bg-cyan-500/15 text-cyan-300";
    case "TrueHD":
    case "Dolby DD+":
      return "border-sky-500/40 bg-sky-500/15 text-sky-300";
    case "IMAX":
      return "border-rose-500/40 bg-rose-500/15 text-rose-300";
    case "REMUX":
      return "border-emerald-500/40 bg-emerald-500/15 text-emerald-300";
    case "4K":
      return "border-violet-400/40 bg-violet-500/15 text-violet-200";
    case "10-bit":
      return "border-teal-500/35 bg-teal-500/15 text-teal-300";
    default:
      return "border-white/[0.12] bg-white/[0.05] text-slate-300";
  }
}

function mediaTagToQualityFilter(tag: string): QualityTag | null {
  switch (tag) {
    case "Dolby Vision":
      return "dv";
    case "HDR10+":
    case "HDR10":
    case "HDR":
    case "HLG":
      return "hdr";
    case "Dolby Atmos":
      return "atmos";
    case "4K":
      return "4k";
    case "REMUX":
      return "remux";
    default:
      return null;
  }
}

const CATEGORIES: { id: SearchCategory; labelKey: TranslationKey }[] = [
  { id: "all", labelKey: "search.cat.all" },
  { id: "movies", labelKey: "search.cat.movies" },
  { id: "tv", labelKey: "search.cat.tv" },
  { id: "anime", labelKey: "search.cat.anime" },
  { id: "games", labelKey: "search.cat.games" },
  { id: "software", labelKey: "search.cat.software" },
  { id: "music", labelKey: "search.cat.music" },
  { id: "books", labelKey: "search.cat.books" },
];

const LANGUAGE_CODES: { code: string; labelKey: TranslationKey }[] = [
  { code: "ALL", labelKey: "search.lang.ALL" },
  { code: "ARA", labelKey: "search.lang.ARA" },
  { code: "ENG", labelKey: "search.lang.ENG" },
  { code: "MULTI", labelKey: "search.lang.MULTI" },
  { code: "DUAL", labelKey: "search.lang.DUAL" },
  { code: "JPN", labelKey: "search.lang.JPN" },
  { code: "FRE", labelKey: "search.lang.FRE" },
  { code: "SPA", labelKey: "search.lang.SPA" },
  { code: "GER", labelKey: "search.lang.GER" },
  { code: "RUS", labelKey: "search.lang.RUS" },
  { code: "ITA", labelKey: "search.lang.ITA" },
  { code: "POR", labelKey: "search.lang.POR" },
  { code: "KOR", labelKey: "search.lang.KOR" },
  { code: "TUR", labelKey: "search.lang.TUR" },
  { code: "HIN", labelKey: "search.lang.HIN" },
  { code: "CHI", labelKey: "search.lang.CHI" },
];

function languageBadgeClass(code: string): string {
  switch (code) {
    case "ARA":
      return "border-amber-500/40 bg-amber-500/15 text-amber-300";
    case "ENG":
      return "border-sky-500/35 bg-sky-500/15 text-sky-300";
    case "MULTI":
    case "DUAL":
      return "border-violet-500/35 bg-violet-500/15 text-violet-300";
    case "JPN":
      return "border-pink-500/35 bg-pink-500/15 text-pink-300";
    default:
      return "border-white/[0.12] bg-white/[0.05] text-slate-300";
  }
}

type SortKey = "cached" | "title" | "size" | "seeders" | "leechers" | "source" | "date";

function matchesCategory(item: SearchResult, cat: SearchCategory): boolean {
  if (cat === "all") return true;
  const c = (item.category || "").toLowerCase();
  switch (cat) {
    case "movies":
      return c === "movies" || c === "movie" || c === "film";
    case "tv":
      return c === "tv" || c === "series";
    case "anime":
      return c === "anime";
    case "games":
      return c === "games" || c === "game";
    case "software":
      return c === "software" || c === "apps" || c === "linux";
    case "music":
      return c === "music" || c === "audio";
    case "books":
      return c === "books" || c === "ebook";
    default:
      return true;
  }
}

const INITIAL_PAGE_SIZE = 40;
const PAGE_STEP = 40;

interface MobileSearchCardProps {
  item: SearchResult;
  selected: boolean;
  onToggleSelect: (id: string) => void;
  busyHash: string | null;
  onDownload: (item: SearchResult) => void;
  onSendToCloud: (item: SearchResult) => void;
  onCopyMagnet: (item: SearchResult) => void;
  onToggleQuality: (tag: QualityTag) => void;
  onSelectLanguage: (code: string) => void;
}

const MobileSearchCard = memo(function MobileSearchCard({
  item,
  selected,
  onToggleSelect,
  busyHash,
  onDownload,
  onSendToCloud,
  onCopyMagnet,
  onToggleQuality,
  onSelectLanguage,
}: MobileSearchCardProps) {
  const { t } = useI18n();
  const isDlBusy = busyHash === `dl:${item.id}`;
  const isCloudBusy = busyHash === `cloud:${item.id}`;
  const langs = item.languages ?? [];
  const mediaTags = item.media_tags ?? [];

  return (
    <article
      className={`touch-card rounded-xl border p-3 space-y-2 transition-colors ${
        selected
          ? "border-[#E78A4E]/50 bg-[#E78A4E]/[0.08]"
          : "border-white/[0.07] bg-[#111622]"
      }`}
    >
      <div className="flex items-start gap-2.5">
        <button
          type="button"
          onClick={() => onToggleSelect(item.id)}
          aria-label={t("search.selectForBulk")}
          className="mt-0.5 shrink-0 text-slate-500 hover:text-[#E78A4E] cursor-pointer"
        >
          {selected ? (
            <CheckSquare className="h-4 w-4 text-[#E78A4E]" />
          ) : (
            <Square className="h-4 w-4" />
          )}
        </button>
        <h3 dir="auto" className="min-w-0 flex-1 text-[13px] font-medium text-slate-100 leading-snug line-clamp-2 break-words">
          {item.title}
        </h3>
      </div>

      {(item.cached !== null || mediaTags.length > 0 || langs.length > 0) && (
        <div className="flex flex-wrap items-center gap-1 text-[10px]">
          {item.cached === true ? (
            <span className="inline-flex items-center gap-0.5 rounded border border-emerald-500/40 bg-emerald-500/15 px-1.5 py-0.5 font-semibold text-emerald-300">
              <Zap className="h-2.5 w-2.5 fill-emerald-400 text-emerald-400" />
              {t("search.badge.cached")}
            </span>
          ) : item.cached === false ? (
            <span className="rounded border border-white/[0.07] bg-white/[0.03] px-1.5 py-0.5 text-slate-400">
              {t("search.badge.cloud")}
            </span>
          ) : null}

          {mediaTags.map((tag) => {
            const filterId = mediaTagToQualityFilter(tag);
            return filterId ? (
              <button
                key={tag}
                type="button"
                onClick={() => onToggleQuality(filterId)}
                className={`rounded border px-1.5 py-0.5 font-semibold tracking-wide ${mediaTagBadgeClass(
                  tag
                )}`}
              >
                {tag}
              </button>
            ) : (
              <span
                key={tag}
                className={`rounded border px-1.5 py-0.5 font-semibold tracking-wide ${mediaTagBadgeClass(
                  tag
                )}`}
              >
                {tag}
              </span>
            );
          })}

          {langs.map((code) => (
            <button
              key={code}
              type="button"
              onClick={() => onSelectLanguage(code)}
              className={`rounded border px-1.5 py-0.5 font-semibold tracking-wide ${languageBadgeClass(
                code
              )}`}
            >
              {code}
            </button>
          ))}
        </div>
      )}

      <div className="flex items-center justify-between gap-2 pt-0.5">
        <div className="min-w-0 flex flex-wrap items-center gap-x-2.5 gap-y-0.5 text-[11px] text-slate-400 tabular-nums">
          <span dir="ltr" className="font-semibold text-slate-200">
            {item.size > 0 ? formatBytes(item.size) : "—"}
          </span>
          <span
            dir="ltr"
            className={
              item.seeders >= 20
                ? "text-emerald-400 font-semibold"
                : item.seeders > 0
                ? "text-amber-300 font-medium"
                : "text-slate-500"
            }
          >
            ↑ {item.seeders}
          </span>
          <span className="truncate max-w-[100px] text-slate-500">{item.source}</span>
          {item.published_at && (
            <span className="text-slate-500">{formatRelativeDate(item.published_at)}</span>
          )}
        </div>

        <div className="flex items-center gap-1.5 shrink-0">
          <button
            type="button"
            onClick={() => onCopyMagnet(item)}
            aria-label={t("search.copyMagnet")}
            className="db-press min-h-[38px] min-w-[38px] flex items-center justify-center rounded-lg border border-white/[0.08] bg-white/[0.03] text-slate-300 active:bg-white/[0.1]"
          >
            <Copy className="h-3.5 w-3.5" />
          </button>
          <button
            type="button"
            onClick={() => onSendToCloud(item)}
            disabled={busyHash !== null}
            aria-label={t("search.addToCloudAria")}
            className="db-press min-h-[38px] min-w-[38px] flex items-center justify-center rounded-lg border border-white/[0.08] bg-white/[0.03] text-indigo-300 active:bg-indigo-500/20 disabled:opacity-50"
          >
            {isCloudBusy ? (
              <Loader2 className="h-3.5 w-3.5 animate-spin" />
            ) : (
              <CloudUpload className="h-3.5 w-3.5" />
            )}
          </button>
          <button
            type="button"
            onClick={() => onDownload(item)}
            disabled={busyHash !== null}
            className={`db-press min-h-[38px] inline-flex items-center gap-1 rounded-lg px-3 text-xs font-semibold text-white disabled:opacity-50 ${
              item.cached
                ? "bg-emerald-600 active:bg-emerald-500"
                : "bg-indigo-600 active:bg-indigo-500"
            }`}
          >
            {isDlBusy ? (
              <Loader2 className="h-3.5 w-3.5 animate-spin" />
            ) : (
              <Download className="h-3.5 w-3.5" />
            )}
            <span>{t("common.get")}</span>
          </button>
        </div>
      </div>
    </article>
  );
});

export const SearchView = memo(function SearchView({
  activeAccount,
  autoDownloadCached,
  createPackSubfolder = true,
  isAndroid = false,
  engines = [],
  watchNewCount = 0,
  onOpenWatchList,
  onOpenSearchPlugins,
  recentSearches,
  onSearchPerformed,
  onRemoveRecentSearch,
  onClearRecentSearches,
  externalSearch,
  requestSaveDir,
  onCloudUpdated,
  onNeedsFilePick,
  onDownloadStarted,
  onGoToSettings,
  onNotify,
  focusTrigger,
}: SearchViewProps) {
  const { lang, t } = useI18n();
  const inputRef = useRef<HTMLInputElement>(null);
  const [query, setQuery] = useState("");
  const [historyOpen, setHistoryOpen] = useState(false);
  const [category, setCategory] = useState<SearchCategory>("all");
  const [searching, setSearching] = useState(false);
  const [response, setResponse] = useState<SearchResponse | null>(null);
  const [activeTrackerFilters, setActiveTrackerFilters] = useState<Set<string>>(new Set());
  const [activeQualityFilters, setActiveQualityFilters] = useState<Set<QualityTag>>(new Set());
  const [cachedOnly, setCachedOnly] = useState(false);
  const [languageFilter, setLanguageFilter] = useState<string>("ALL");
  const [includeMulti, setIncludeMulti] = useState<boolean>(true);
  const [textFilter, setTextFilter] = useState("");
  const [sortKey, setSortKey] = useState<SortKey>("cached");
  const [sortDir, setSortDir] = useState<"asc" | "desc">("desc");
  const [busyHash, setBusyHash] = useState<string | null>(null);
  const [selectedIds, setSelectedIds] = useState<Set<string>>(new Set());
  const [bulkProgress, setBulkProgress] = useState<{
    mode: "download" | "zip" | "cloud";
    done: number;
    total: number;
  } | null>(null);
  const [visibleCount, setVisibleCount] = useState<number>(INITIAL_PAGE_SIZE);
  const [mobileFiltersOpen, setMobileFiltersOpen] = useState<boolean>(false);
  const [trackersExpanded, setTrackersExpanded] = useState<boolean>(false);

  useEffect(() => {
    window.__debridrelayResetAndFocusSearch = () => {
      setQuery("");
      setResponse(null);
      setActiveTrackerFilters(new Set());
      setActiveQualityFilters(new Set());
      setTextFilter("");
      setCachedOnly(false);
      setLanguageFilter("ALL");
      setHistoryOpen(false);
      setTrackersExpanded(false);
      setMobileFiltersOpen(false);
      // Focus synchronously inside the user tap gesture so Android WebView opens the keyboard immediately
      const el = inputRef.current;
      if (el) {
        el.focus();
        if (isAndroid) {
          el.click();
        }
        requestAnimationFrame(() => {
          el.focus();
        });
      }
    };
    return () => {
      delete window.__debridrelayResetAndFocusSearch;
    };
  }, [isAndroid]);

  useEffect(() => {
    if (focusTrigger > 0) {
      requestAnimationFrame(() => {
        inputRef.current?.focus();
        inputRef.current?.select();
      });
    }
  }, [focusTrigger]);

  const runSearch = async (qOverride?: string, catOverride?: SearchCategory) => {
    const q = (qOverride ?? query).trim();
    if (!q) return;
    setHistoryOpen(false);
    onSearchPerformed(q);
    if (catOverride !== undefined) {
      setCategory(catOverride);
    }
    setActiveTrackerFilters(new Set());
    setActiveQualityFilters(new Set());
    setSelectedIds(new Set());
    setTrackersExpanded(false);
    setSearching(true);
    try {
      // Always fetch across all enabled engines with category="all" so switching category tabs
      // (Movies / TV / Anime / Games / Software / Music / Books) filters instantaneously!
      const res = await api.searchTorrents({
        query: q,
        category: "all",
        engines: null,
        checkCache: true,
      });
      setResponse(res);
    } catch (err) {
      onNotify("error", t("toast.searchFailed"), String(err));
    } finally {
      setSearching(false);
    }
  };

  // Triggered when user searches from Home dashboard
  useEffect(() => {
    if (externalSearch && externalSearch.query.trim()) {
      setQuery(externalSearch.query);
      setCategory(externalSearch.category);
      runSearch(externalSearch.query, externalSearch.category);
    }
  }, [externalSearch?.nonce]);

  const handleSearch = (e?: React.FormEvent) => {
    e?.preventDefault();
    runSearch();
  };

  const toggleTrackerFilter = (engineId: string) => {
    setActiveTrackerFilters((prev) => {
      const next = new Set(prev);
      if (next.has(engineId)) next.delete(engineId);
      else next.add(engineId);
      return next;
    });
  };

  const toggleQualityFilter = (tag: QualityTag) => {
    setActiveQualityFilters((prev) => {
      const next = new Set(prev);
      if (next.has(tag)) next.delete(tag);
      else next.add(tag);
      return next;
    });
  };

  const filteredHistory = useMemo(() => {
    const q = query.trim().toLowerCase();
    return recentSearches.filter((h) => !q || h.toLowerCase().includes(q));
  }, [recentSearches, query]);

  const qualityCounts = useMemo(() => {
    const counts: Record<QualityTag, number> = {
      "4k": 0,
      "1080p": 0,
      "720p": 0,
      dv: 0,
      hdr: 0,
      atmos: 0,
      x265: 0,
      remux: 0,
    };
    if (!response) return counts;
    for (const r of response.results) {
      if (!matchesCategory(r, category)) continue;
      for (const qt of QUALITY_TAGS) {
        if (qt.re.test(r.title)) counts[qt.id]++;
      }
    }
    return counts;
  }, [response, category]);

  const handleSort = (key: SortKey) => {
    if (sortKey === key) {
      setSortDir((d) => (d === "desc" ? "asc" : "desc"));
    } else {
      setSortKey(key);
      setSortDir(key === "title" || key === "source" ? "asc" : "desc");
    }
  };

  const categoryCounts = useMemo(() => {
    const counts: Record<SearchCategory, number> = {
      all: 0,
      movies: 0,
      tv: 0,
      anime: 0,
      games: 0,
      software: 0,
      music: 0,
      books: 0,
    };
    if (!response) return counts;
    counts.all = response.results.length;
    for (const r of response.results) {
      for (const c of CATEGORIES) {
        if (c.id !== "all" && matchesCategory(r, c.id)) {
          counts[c.id]++;
        }
      }
    }
    return counts;
  }, [response]);

  const langCounts = useMemo(() => {
    const counts: Record<string, number> = {};
    if (!response) return counts;
    for (const r of response.results) {
      if (!matchesCategory(r, category)) continue;
      for (const code of r.languages ?? []) {
        counts[code] = (counts[code] ?? 0) + 1;
      }
    }
    return counts;
  }, [response, category]);

  const displayedResults = useMemo(() => {
    if (!response) return [];
    let list = response.results;

    // 1. Category filter (NOW WORKS INSTANTLY!)
    if (category !== "all") {
      list = list.filter((r) => matchesCategory(r, category));
    }

    // 2. Clickable Tracker multi-select filter
    if (activeTrackerFilters.size > 0) {
      list = list.filter((r) => {
        const ids =
          r.source_ids && r.source_ids.length > 0 ? r.source_ids : [r.source_id];
        return ids.some((id) => activeTrackerFilters.has(id));
      });
    }

    // 2.5 Quality Quick-Filter Chips (OR across resolutions, AND across format tags like x265 / HDR / Remux)
    if (activeQualityFilters.size > 0) {
      const resSelected = QUALITY_TAGS.filter(
        (qt) => qt.group === "res" && activeQualityFilters.has(qt.id)
      );
      const fmtSelected = QUALITY_TAGS.filter(
        (qt) => qt.group === "fmt" && activeQualityFilters.has(qt.id)
      );
      list = list.filter((r) => {
        if (resSelected.length > 0 && !resSelected.some((qt) => qt.re.test(r.title))) {
          return false;
        }
        if (fmtSelected.length > 0 && !fmtSelected.every((qt) => qt.re.test(r.title))) {
          return false;
        }
        return true;
      });
    }

    // 3. Cached-Only filter
    if (cachedOnly) {
      list = list.filter((r) => r.cached === true);
    }

    // 4. Embedded Language filter
    if (languageFilter !== "ALL") {
      list = list.filter((r) => {
        const langs = r.languages ?? [];
        if (langs.includes(languageFilter)) return true;
        if (
          includeMulti &&
          languageFilter !== "MULTI" &&
          languageFilter !== "DUAL" &&
          langs.includes("MULTI")
        ) {
          return true;
        }
        return false;
      });
    }

    // 5. Text sub-filter
    const q = textFilter.trim().toLowerCase();
    if (q) {
      list = list.filter(
        (r) =>
          r.title.toLowerCase().includes(q) ||
          r.source.toLowerCase().includes(q) ||
          r.category.toLowerCase().includes(q) ||
          (r.languages ?? []).some((l) => l.toLowerCase().includes(q)) ||
          (r.media_tags ?? []).some((t) => t.toLowerCase().includes(q))
      );
    }

    const dir = sortDir === "desc" ? -1 : 1;
    return [...list].sort((a, b) => {
      switch (sortKey) {
        case "cached": {
          const ca = a.cached ? 1 : 0;
          const cb = b.cached ? 1 : 0;
          if (ca !== cb) return (ca - cb) * dir;
          return (a.seeders - b.seeders) * dir;
        }
        case "title":
          return a.title.localeCompare(b.title) * dir;
        case "size":
          return (a.size - b.size) * dir;
        case "seeders":
          return (a.seeders - b.seeders) * dir;
        case "leechers":
          return (a.leechers - b.leechers) * dir;
        case "source":
          return a.source.localeCompare(b.source) * dir;
        case "date": {
          const da = a.published_at ? Date.parse(a.published_at) : 0;
          const db = b.published_at ? Date.parse(b.published_at) : 0;
          return (da - db) * dir;
        }
      }
    });
  }, [
    response,
    category,
    activeTrackerFilters,
    activeQualityFilters,
    cachedOnly,
    languageFilter,
    includeMulti,
    textFilter,
    sortKey,
    sortDir,
  ]);

  const cachedCount = useMemo(
    () =>
      response?.results.filter((r) => matchesCategory(r, category) && r.cached === true)
        .length ?? 0,
    [response, category]
  );

  useEffect(() => {
    setVisibleCount(INITIAL_PAGE_SIZE);
  }, [
    response,
    category,
    activeTrackerFilters,
    activeQualityFilters,
    cachedOnly,
    languageFilter,
    includeMulti,
    textFilter,
    sortKey,
    sortDir,
  ]);

  const visibleResults = useMemo(
    () => displayedResults.slice(0, visibleCount),
    [displayedResults, visibleCount]
  );

  const selectedResults = useMemo(
    () => (response ? response.results.filter((r) => selectedIds.has(r.id)) : []),
    [response, selectedIds]
  );

  const selectedBytes = useMemo(
    () => selectedResults.reduce((acc, r) => acc + (r.size || 0), 0),
    [selectedResults]
  );

  const allVisibleSelected =
    visibleResults.length > 0 && visibleResults.every((r) => selectedIds.has(r.id));

  const toggleSelectResult = (id: string) => {
    setSelectedIds((prev) => {
      const next = new Set(prev);
      if (next.has(id)) next.delete(id);
      else next.add(id);
      return next;
    });
  };

  const toggleSelectAllVisible = () => {
    if (allVisibleSelected) {
      setSelectedIds((prev) => {
        const next = new Set(prev);
        for (const r of visibleResults) next.delete(r.id);
        return next;
      });
    } else {
      setSelectedIds((prev) => {
        const next = new Set(prev);
        for (const r of visibleResults) next.add(r.id);
        return next;
      });
    }
  };

  const handleBulkDownloadSelected = async (asSeparateZips = false) => {
    if (selectedResults.length === 0 || bulkProgress) return;
    if (!activeAccount) {
      onNotify("info", t("toast.connectFirst"), t("toast.connectFirstDetail"));
      onGoToSettings();
      return;
    }

    const batchLabel =
      selectedResults.length === 1
        ? selectedResults[0].title
        : formatPlural(lang, selectedResults.length, COUNT_ITEMS);
    const choice = await requestSaveDir(batchLabel, selectedBytes);
    if (choice === null) return;

    const mode = asSeparateZips ? "zip" : "download";
    setBulkProgress({ mode, done: 0, total: selectedResults.length });
    let startedDownloads = 0;
    let addedToCloudOnly = 0;
    let failed = 0;

    for (let idx = 0; idx < selectedResults.length; idx++) {
      const item = selectedResults[idx];
      try {
        const outcome = await api.sendAndDownload(
          item.magnet,
          item.title,
          true,
          choice.dir,
          choice.fetchSubtitles
        );
        if (outcome.started_downloads.length > 0) {
          startedDownloads += outcome.started_downloads.length;
        } else if (outcome.needs_file_selection && outcome.item) {
          const realFiles = outcome.item.files.filter(
            (f) => !isTorrentJunkFile(f.short_name, f.size) && !isTorrentJunkFile(f.name, f.size)
          );
          const filesToQueue = realFiles.length > 0 ? realFiles : outcome.item.files;
          if (asSeparateZips && filesToQueue.length >= 2) {
            const zipBase = (outcome.item.name || item.title).trim();
            const zipName = /\.zip$/i.test(zipBase) ? zipBase : `${zipBase}.zip`;
            await api.downloadCloudFile({
              itemId: outcome.item.id,
              fileId: null,
              fileName: zipName,
              kind: outcome.item.kind,
              zip: true,
              selectedFileIds: filesToQueue.map((f) => f.id),
              accountId: outcome.item.account_id,
              saveDir: choice.dir,
              fetchSubtitles: choice.fetchSubtitles,
            });
            startedDownloads++;
          } else {
            const targetDir =
              createPackSubfolder && filesToQueue.length >= 2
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
              startedDownloads++;
            }
          }
        } else {
          addedToCloudOnly++;
        }
      } catch {
        failed++;
      }
      setBulkProgress({ mode, done: idx + 1, total: selectedResults.length });
    }

    setBulkProgress(null);
    setSelectedIds(new Set());
    onCloudUpdated();

    if (startedDownloads > 0) {
      onNotify(
        "success",
        t("filePicker.queued", { files: formatPlural(lang, startedDownloads, COUNT_FILES) }),
        addedToCloudOnly > 0
          ? `${t("toast.addedToCloud")} (+${addedToCloudOnly})`
          : failed > 0
          ? t("toast.failedCount", { count: failed })
          : t("toast.savingTo", { dir: choice.dir })
      );
      onDownloadStarted();
    } else if (addedToCloudOnly > 0) {
      onNotify(
        "success",
        t("toast.addedToCloud"),
        formatPlural(lang, addedToCloudOnly, COUNT_ITEMS)
      );
    } else if (failed > 0) {
      onNotify("error", t("toast.debridActionFailed"), t("toast.failedCount", { count: failed }));
    }
  };

  const handleBulkAddToCloud = async () => {
    if (selectedResults.length === 0 || bulkProgress) return;
    if (!activeAccount) {
      onNotify("info", t("toast.connectFirst"), t("toast.connectFirstShort"));
      onGoToSettings();
      return;
    }

    setBulkProgress({ mode: "cloud", done: 0, total: selectedResults.length });
    let added = 0;
    let failed = 0;

    for (let idx = 0; idx < selectedResults.length; idx++) {
      const item = selectedResults[idx];
      try {
        await api.addMagnet(item.magnet, false, item.title);
        added++;
      } catch {
        failed++;
      }
      setBulkProgress({ mode: "cloud", done: idx + 1, total: selectedResults.length });
    }

    setBulkProgress(null);
    setSelectedIds(new Set());
    onCloudUpdated();
    if (added > 0) {
      onNotify(
        "success",
        t("toast.sentToCloud"),
        failed > 0
          ? `${formatPlural(lang, added, COUNT_ITEMS)} · ${t("toast.failedCount", { count: failed })}`
          : formatPlural(lang, added, COUNT_ITEMS)
      );
    } else if (failed > 0) {
      onNotify("error", t("toast.sendToCloudFailed"), t("toast.failedCount", { count: failed }));
    }
  };

  const activeMobileFilterCount =
    activeTrackerFilters.size +
    activeQualityFilters.size +
    (languageFilter !== "ALL" ? 1 : 0) +
    (textFilter.trim() ? 1 : 0);

  const handleInstantDownload = async (item: SearchResult) => {
    if (!activeAccount) {
      onNotify("info", t("toast.connectFirst"), t("toast.connectFirstDetail"));
      onGoToSettings();
      return;
    }

    let choice: SaveChoice | null = null;
    if (autoDownloadCached) {
      choice = await requestSaveDir(item.title, item.size);
      if (choice === null) return; // User cancelled save dialog
    }

    setBusyHash(`dl:${item.id}`);
    try {
      const outcome = await api.sendAndDownload(
        item.magnet,
        item.title,
        autoDownloadCached,
        choice?.dir ?? null,
        choice?.fetchSubtitles
      );
      onCloudUpdated();
      if (outcome.started_downloads.length > 0) {
        onNotify(
          "success",
          t("toast.multiDownloadStarted"),
          outcome.started_downloads[0].name
        );
        onDownloadStarted();
      } else if (outcome.needs_file_selection && outcome.item) {
        onNotify("info", t("toast.cachedChooseFiles"), item.title);
        onNeedsFilePick(outcome.item, choice?.dir ?? null);
      } else {
        onNotify("success", t("toast.addedToCloud"), outcome.added.message);
      }
    } catch (err) {
      onNotify("error", t("toast.debridActionFailed"), String(err));
    } finally {
      setBusyHash(null);
    }
  };

  const handleSendToCloud = async (item: SearchResult) => {
    if (!activeAccount) {
      onNotify("info", t("toast.connectFirst"), t("toast.connectFirstShort"));
      onGoToSettings();
      return;
    }
    setBusyHash(`cloud:${item.id}`);
    try {
      const res = await api.addMagnet(item.magnet, false, item.title);
      onCloudUpdated();
      onNotify("success", t("toast.sentToCloud"), res.message);
    } catch (err) {
      onNotify("error", t("toast.sendToCloudFailed"), String(err));
    } finally {
      setBusyHash(null);
    }
  };

  const handleCopyMagnet = async (item: SearchResult) => {
    await api.copyText(item.magnet);
    onNotify("info", t("toast.magnetCopied"), item.title);
  };

  const SortIcon = ({ col }: { col: SortKey }) => {
    if (sortKey !== col) return null;
    return sortDir === "desc" ? (
      <ArrowDown className="h-3 w-3 inline ms-1 text-indigo-400" />
    ) : (
      <ArrowUp className="h-3 w-3 inline ms-1 text-indigo-400" />
    );
  };

  return (
    <div className="flex flex-col h-full overflow-hidden">
      {/* Top Search Header */}
      <div className="relative shrink-0 border-b border-white/[0.07] bg-[#0e121b] px-3 md:px-5 pt-3 md:pt-4 pb-2.5 md:pb-3 space-y-2.5 md:space-y-3">
        <form onSubmit={handleSearch} className="flex items-center gap-2">
          <div className="relative flex-1 min-w-0">
            <Search className="pointer-events-none absolute start-3 md:start-3.5 top-1/2 -translate-y-1/2 h-4 w-4 text-slate-400" />
            <input
              ref={inputRef}
              type="text"
              value={query}
              onChange={(e) => setQuery(e.target.value)}
              onFocus={() => setHistoryOpen(true)}
              onBlur={() => setTimeout(() => setHistoryOpen(false), 160)}
              placeholder={isAndroid ? t("search.placeholderMobile") : t("search.placeholder")}
              className="w-full min-h-[44px] md:min-h-0 rounded-xl border border-white/[0.1] bg-[#0b0e14] ps-9 md:ps-10 pe-3 md:pe-20 py-2.5 text-sm text-white placeholder:text-slate-500 focus:border-indigo-500 focus:outline-none focus:ring-2 focus:ring-indigo-500/20"
            />
            {!isAndroid && (
              <kbd className="pointer-events-none hidden md:inline-block absolute end-3 top-1/2 -translate-y-1/2 rounded bg-white/[0.06] px-1.5 py-0.5 text-[10px] font-mono text-slate-400">
                <span dir="ltr">Ctrl+K</span>
              </kbd>
            )}

            {/* Recent Searches Dropdown */}
            {historyOpen && filteredHistory.length > 0 && (
              <div className="db-dropdown-enter absolute inset-x-0 top-full mt-1.5 z-30 rounded-xl border border-white/[0.12] bg-[#111622] shadow-2xl overflow-hidden">
                <div className="flex items-center justify-between px-3 py-1.5 border-b border-white/[0.06] text-[10px] uppercase tracking-wider text-slate-500">
                  <span className="inline-flex items-center gap-1 font-semibold">
                    <Clock className="h-3 w-3" />
                    {t("home.recentSearches")}
                  </span>
                  <button
                    type="button"
                    onMouseDown={(e) => e.preventDefault()}
                    onClick={() => onClearRecentSearches()}
                    className="text-slate-500 hover:text-rose-300 cursor-pointer"
                  >
                    {t("common.clear")}
                  </button>
                </div>
                <div className="max-h-56 overflow-y-auto py-1">
                  {filteredHistory.map((item) => (
                    <div
                      key={item}
                      onMouseDown={(e) => e.preventDefault()}
                      onClick={() => {
                        setQuery(item);
                        runSearch(item);
                      }}
                      className="group flex items-center justify-between gap-2 px-3 py-1.5 text-xs text-slate-200 hover:bg-white/[0.06] cursor-pointer"
                    >
                      <span className="flex items-center gap-2 min-w-0 truncate">
                        <Search className="h-3 w-3 text-slate-500 shrink-0" />
                        <span className="truncate">{item}</span>
                      </span>
                      <button
                        type="button"
                        onClick={(e) => {
                          e.stopPropagation();
                          onRemoveRecentSearch(item);
                        }}
                        className="opacity-0 group-hover:opacity-100 rounded p-0.5 text-slate-500 hover:text-rose-400 cursor-pointer"
                      >
                        <X className="h-3 w-3" />
                      </button>
                    </div>
                  ))}
                </div>
              </div>
            )}
          </div>

          <button
            type="submit"
            disabled={searching || !query.trim()}
            className="db-press min-h-[44px] md:min-h-0 inline-flex items-center justify-center gap-2 rounded-xl bg-[#E78A4E] hover:bg-[#F09B63] active:bg-[#CF763C] px-3.5 md:px-5 py-2.5 text-xs font-semibold text-[#1B1B1E] disabled:opacity-45 cursor-pointer shrink-0"
          >
            {searching ? (
              <Loader2 className="h-4 w-4 animate-spin" />
            ) : (
              <Search className="h-4 w-4" />
            )}
            <span className="hidden sm:inline">{t("common.search")}</span>
          </button>
          {onOpenSearchPlugins && (
            <button
              type="button"
              onClick={() => onOpenSearchPlugins(false)}
              title={t("plugins.button")}
              aria-label={t("plugins.button")}
              className="db-press min-h-[44px] md:min-h-0 inline-flex items-center justify-center gap-1.5 rounded-xl border border-[#D4BE98]/18 bg-[#222226] hover:bg-[#2A2A2F] hover:border-[#E78A4E]/35 px-3 py-2 text-xs font-medium text-[#D4BE98] hover:text-[#EAE0CC] cursor-pointer shrink-0"
            >
              <Puzzle className="h-4 w-4 text-[#E78A4E] shrink-0" />
              <span className="hidden lg:inline">{t("plugins.button")}</span>
            </button>
          )}
          {onOpenWatchList && (
            <button
              type="button"
              onClick={onOpenWatchList}
              aria-label={t("home.openWatchList")}
              className="db-press md:hidden relative min-h-[44px] min-w-[44px] inline-flex items-center justify-center rounded-xl border border-[#D4BE98]/18 bg-[#222226] text-[#D4BE98] shrink-0"
            >
              <Bookmark className="h-4 w-4" />
              {watchNewCount > 0 && (
                <span className="absolute -top-1 -end-1 h-4 min-w-4 rounded-full bg-[#E78A4E] px-1 text-[10px] font-bold text-[#1B1B1E] flex items-center justify-center tabular-nums">
                  {watchNewCount}
                </span>
              )}
            </button>
          )}
        </form>

        {/* Instant Category Pills (single-row horizontal scroll on mobile!) */}
        <div className="flex flex-col md:flex-row md:flex-wrap md:items-center md:justify-between gap-2">
          <div className="flex items-center gap-1 overflow-x-auto no-scrollbar pb-0.5">
            {CATEGORIES.map((c) => {
              const cnt = response ? categoryCounts[c.id] : null;
              return (
                <button
                  key={c.id}
                  type="button"
                  onClick={() => setCategory(c.id)}
                  className={`min-h-[34px] md:min-h-0 rounded-lg px-2.5 py-1 text-xs font-medium transition-colors cursor-pointer shrink-0 tabular-nums ${
                    category === c.id
                      ? "bg-indigo-500/20 text-indigo-300 border border-indigo-500/35"
                      : "text-slate-400 hover:text-slate-200 hover:bg-white/[0.04] border border-transparent"
                  }`}
                >
                  {t(c.labelKey)}
                  {cnt !== null && cnt > 0 && c.id !== "all" && (
                    <span className="ms-1 text-[10px] opacity-75">({cnt})</span>
                  )}
                </button>
              );
            })}
          </div>

          {/* Mobile Compact Action Row: Cached + Sort + Collapsible Filters */}
          {response && (
            <div className="flex md:hidden items-center gap-1.5 overflow-x-auto no-scrollbar">
              {response.cache_checked && (
                <button
                  type="button"
                  onClick={() => setCachedOnly((v) => !v)}
                  className={`min-h-[36px] inline-flex items-center gap-1 rounded-lg border px-2.5 py-1 text-xs font-medium shrink-0 ${
                    cachedOnly
                      ? "border-emerald-500/50 bg-emerald-500/20 text-emerald-300"
                      : "border-white/[0.08] bg-white/[0.03] text-slate-300"
                  }`}
                >
                  <Zap className="h-3.5 w-3.5 text-emerald-400 fill-emerald-400" />
                  <span>{t("search.cachedCount", { count: cachedCount })}</span>
                </button>
              )}

              <select
                value={`${sortKey}:${sortDir}`}
                onChange={(e) => {
                  const [k, d] = e.target.value.split(":") as [SortKey, "asc" | "desc"];
                  setSortKey(k);
                  setSortDir(d);
                }}
                aria-label={t("search.sort.aria")}
                className="min-h-[36px] rounded-lg border border-white/[0.08] bg-[#0b0e14] px-2 py-1 text-xs text-slate-200 focus:outline-none shrink-0"
              >
                <option value="cached:desc" className="bg-[#111622]">{t("search.sort.best")}</option>
                <option value="seeders:desc" className="bg-[#111622]">{t("search.sort.seeds")}</option>
                <option value="size:desc" className="bg-[#111622]">{t("search.sort.largest")}</option>
                <option value="size:asc" className="bg-[#111622]">{t("search.sort.smallest")}</option>
                <option value="date:desc" className="bg-[#111622]">{t("search.sort.newest")}</option>
              </select>

              <button
                type="button"
                onClick={() => setMobileFiltersOpen((v) => !v)}
                className={`min-h-[36px] inline-flex items-center gap-1.5 rounded-lg border px-2.5 py-1 text-xs font-medium shrink-0 ${
                  mobileFiltersOpen || activeMobileFilterCount > 0
                    ? "border-indigo-500/50 bg-indigo-500/20 text-indigo-200"
                    : "border-white/[0.08] bg-white/[0.03] text-slate-300"
                }`}
              >
                <SlidersHorizontal className="h-3.5 w-3.5" />
                <span>{t("search.filters")}</span>
                {activeMobileFilterCount > 0 && (
                  <span className="rounded-full bg-indigo-500 px-1.5 text-[10px] font-bold text-white">
                    {activeMobileFilterCount}
                  </span>
                )}
              </button>

              <span className="ms-auto text-[11px] text-slate-400 tabular-nums shrink-0 ps-1">
                {displayedResults.length}
              </span>
            </div>
          )}

          <div
            className={`${
              mobileFiltersOpen ? "flex" : "hidden md:flex"
            } flex-wrap items-center gap-2`}
          >
            {/* Embedded Language Filter */}
            <div className="inline-flex items-center gap-1.5 rounded-lg border border-white/[0.08] bg-[#0b0e14] px-2 py-1">
              <Languages className="h-3.5 w-3.5 text-amber-400 shrink-0" />
              <select
                value={languageFilter}
                onChange={(e) => setLanguageFilter(e.target.value)}
                title={t("search.filterByLangTitle")}
                className="bg-transparent text-xs text-slate-200 focus:outline-none cursor-pointer pe-1"
              >
                {LANGUAGE_CODES.map((opt) => {
                  const count = opt.code === "ALL" ? null : langCounts[opt.code] ?? 0;
                  return (
                    <option
                      key={opt.code}
                      value={opt.code}
                      className="bg-[#111622] text-slate-100"
                    >
                      {t(opt.labelKey)}
                      {response && count !== null ? ` (${count})` : ""}
                    </option>
                  );
                })}
              </select>
            </div>

            {languageFilter !== "ALL" &&
              languageFilter !== "MULTI" &&
              languageFilter !== "DUAL" && (
                <label className="inline-flex items-center gap-1.5 text-[11px] text-slate-400 cursor-pointer select-none">
                  <input
                    type="checkbox"
                    checked={includeMulti}
                    onChange={(e) => setIncludeMulti(e.target.checked)}
                    className="accent-violet-500"
                  />
                  <span dir="ltr">+MULTI</span>
                </label>
              )}

            {response && response.cache_checked && (
              <button
                type="button"
                onClick={() => setCachedOnly((v) => !v)}
                className={`inline-flex items-center gap-1.5 rounded-lg border px-2.5 py-1 text-xs font-medium transition-colors cursor-pointer ${
                  cachedOnly
                    ? "border-emerald-500/50 bg-emerald-500/20 text-emerald-300"
                    : "border-white/[0.08] bg-white/[0.03] text-slate-300 hover:bg-white/[0.07]"
                }`}
              >
                <Zap className="h-3.5 w-3.5 text-emerald-400 fill-emerald-400" />
                <span>{t("search.cachedCount", { count: cachedCount })}</span>
              </button>
            )}

            {response && (
              <div className="relative">
                <Filter className="pointer-events-none absolute start-2.5 top-1/2 -translate-y-1/2 h-3 w-3 text-slate-500" />
                <input
                  type="text"
                  data-filter-input="true"
                  value={textFilter}
                  onChange={(e) => setTextFilter(e.target.value)}
                  placeholder={t("search.filterResults")}
                  className="w-36 sm:w-44 rounded-lg border border-white/[0.08] bg-[#0b0e14] ps-7 pe-2.5 py-1 text-xs text-slate-200 placeholder:text-slate-500 focus:border-indigo-500 focus:outline-none"
                />
              </div>
            )}
          </div>
        </div>

        {/* Quality Quick-Filter Chips (4K / 1080p / 720p / x265 / HDR / Remux) */}
        {response && QUALITY_TAGS.some((qt) => qualityCounts[qt.id] > 0) && (
          <div
            className={`${
              mobileFiltersOpen ? "flex" : "hidden md:flex"
            } flex-wrap items-center gap-1.5 text-[11px]`}
          >
            <span className="text-slate-500 font-medium me-0.5">{t("search.quality")}</span>
            {activeQualityFilters.size > 0 && (
              <button
                type="button"
                onClick={() => setActiveQualityFilters(new Set())}
                className="inline-flex items-center gap-1 rounded-md border border-cyan-500/40 bg-cyan-500/20 px-2 py-0.5 text-[11px] font-medium text-cyan-200 hover:bg-cyan-500/30 cursor-pointer"
              >
                <X className="h-3 w-3" />
                <span>{t("search.any")}</span>
              </button>
            )}
            {QUALITY_TAGS.filter((qt) => qualityCounts[qt.id] > 0 || activeQualityFilters.has(qt.id)).map(
              (qt) => {
                const selected = activeQualityFilters.has(qt.id);
                return (
                  <button
                    key={qt.id}
                    type="button"
                    onClick={() => toggleQualityFilter(qt.id)}
                    className={`rounded-md border px-2 py-0.5 font-medium transition-colors tabular-nums cursor-pointer ${
                      selected
                        ? "border-cyan-500/60 bg-cyan-500/20 text-cyan-200"
                        : "border-white/[0.08] bg-white/[0.03] text-slate-300 hover:bg-white/[0.07] hover:text-white"
                    }`}
                  >
                    <span dir="ltr">{qt.label}</span>
                    <span className="ms-1 opacity-70">({qualityCounts[qt.id]})</span>
                  </button>
                );
              }
            )}
          </div>
        )}

        {/* Compact Collapsible Tracker Summary Bar (expand on demand to filter by tracker) */}
        {response && (() => {
          const workingTrackers = response.provider_statuses.filter((s) => !s.error && s.count > 0);
          const failedTrackers = response.provider_statuses.filter((s) => Boolean(s.error));
          const sortedStatuses = [...response.provider_statuses].sort((a, b) => {
            if (Boolean(a.error) !== Boolean(b.error)) return a.error ? 1 : -1;
            return b.count - a.count;
          });
          return (
            <div
              className={`${
                mobileFiltersOpen ? "flex" : "hidden md:flex"
              } flex-col gap-2 text-[11px] text-slate-400 pt-1`}
            >
              <div className="flex flex-wrap items-center gap-1.5">
                <span className="font-medium text-slate-300 tabular-nums me-1">
                  {t("search.resultsElapsed", {
                    count: formatPlural(lang, displayedResults.length, COUNT_RESULTS),
                    ms: response.elapsed_ms,
                  })}
                </span>

                <button
                  type="button"
                  onClick={() => setTrackersExpanded((v) => !v)}
                  aria-expanded={trackersExpanded}
                  className={`inline-flex items-center gap-1.5 rounded-md border px-2 py-0.5 tabular-nums transition-colors cursor-pointer ${
                    trackersExpanded || activeTrackerFilters.size > 0
                      ? "border-[#E78A4E]/40 bg-[#E78A4E]/12 text-[#EAE0CC]"
                      : "border-white/[0.08] bg-white/[0.03] text-slate-300 hover:bg-white/[0.07]"
                  }`}
                >
                  <span className="font-medium">{t("search.sourcesBtn")}</span>
                  <span className="text-[#E78A4E] font-semibold">
                    {t("search.sourcesOk", { count: workingTrackers.length })}
                  </span>
                  {failedTrackers.length > 0 && (
                    <>
                      <span className="opacity-40">·</span>
                      <span className="text-rose-300 font-medium">
                        {t("search.sourcesFailed", { count: failedTrackers.length })}
                      </span>
                    </>
                  )}
                  {trackersExpanded ? (
                    <ChevronUp className="h-3 w-3 opacity-80" />
                  ) : (
                    <ChevronDown className="h-3 w-3 opacity-80" />
                  )}
                </button>

                {activeTrackerFilters.size > 0 && (
                  <button
                    type="button"
                    onClick={() => setActiveTrackerFilters(new Set())}
                    className="inline-flex items-center gap-1 rounded-md border border-indigo-500/40 bg-indigo-500/20 px-2 py-0.5 text-[11px] font-medium text-indigo-200 hover:bg-indigo-500/30 cursor-pointer"
                  >
                    <X className="h-3 w-3" />
                    <span>
                      {t("search.allTrackers")} ({activeTrackerFilters.size})
                    </span>
                  </button>
                )}

                {!activeAccount && (
                  <button
                    onClick={onGoToSettings}
                    className="ms-auto inline-flex items-center gap-1 text-amber-300 hover:text-amber-200 underline underline-offset-2 cursor-pointer"
                  >
                    <Zap className="h-3 w-3 shrink-0" />
                    <span>{t("search.addTorboxKeyHint")}</span>
                  </button>
                )}
              </div>

              {trackersExpanded && (
                <div className="db-banner-enter flex flex-wrap items-center gap-1.5 rounded-lg border border-white/[0.07] bg-white/[0.02] p-2">
                  {sortedStatuses.map((st) => {
                    const isSelected = activeTrackerFilters.has(st.id);
                    const isDimmed = activeTrackerFilters.size > 0 && !isSelected;
                    return (
                      <button
                        key={st.id}
                        type="button"
                        onClick={() => !st.error && st.count > 0 && toggleTrackerFilter(st.id)}
                        title={
                          st.error
                            ? t("search.trackerErrTitle", { error: st.error })
                            : t("search.trackerOkTitle", {
                                name: st.name,
                                count: formatPlural(lang, st.count, COUNT_ITEMS),
                                ms: st.elapsed_ms,
                              })
                        }
                        className={`inline-flex items-center gap-1 rounded-md px-2 py-0.5 border tabular-nums transition-colors ${
                          st.error
                            ? "border-rose-500/30 bg-rose-500/10 text-rose-300 cursor-default"
                            : isSelected
                            ? "border-indigo-400 bg-indigo-500/25 text-white font-semibold cursor-pointer shadow-sm"
                            : st.count === 0
                            ? "border-white/[0.05] bg-white/[0.02] text-slate-600 cursor-default"
                            : isDimmed
                            ? "border-white/[0.06] bg-white/[0.02] text-slate-500 hover:text-slate-200 cursor-pointer"
                            : "border-white/[0.08] bg-white/[0.03] text-slate-300 hover:border-indigo-500/40 hover:bg-indigo-500/10 cursor-pointer"
                        }`}
                      >
                        <span>{st.name}:</span>
                        <span className="font-semibold">
                          {st.error ? t("search.errShort") : st.count}
                        </span>
                      </button>
                    );
                  })}
                </div>
              )}
            </div>
          );
        })()}
        {/* Bulk Multi-Select Download Bar */}
        {selectedResults.length > 0 && (
          <div className="db-banner-enter flex flex-wrap items-center justify-between gap-2 rounded-xl border border-[#E78A4E]/35 bg-[#E78A4E]/10 px-3.5 py-2 text-xs">
            <div className="text-[#EAE0CC] font-medium tabular-nums">
              {t("search.selectedSummary", {
                items: formatPlural(lang, selectedResults.length, COUNT_ITEMS),
                size: formatBytes(selectedBytes),
              })}
            </div>
            <div className="flex flex-wrap items-center gap-2">
              <button
                type="button"
                onClick={() => setSelectedIds(new Set())}
                disabled={bulkProgress !== null}
                className="inline-flex items-center gap-1 rounded-lg border border-white/[0.1] bg-white/[0.04] hover:bg-white/[0.08] px-2.5 py-1 text-xs text-slate-200 cursor-pointer disabled:opacity-50"
              >
                <X className="h-3 w-3" />
                <span>{t("common.clear")}</span>
              </button>
              <button
                type="button"
                onClick={handleBulkAddToCloud}
                disabled={bulkProgress !== null}
                className="db-press inline-flex items-center gap-1.5 rounded-lg border border-indigo-500/40 bg-indigo-500/15 hover:bg-indigo-500/25 px-3 py-1 text-xs font-semibold text-indigo-200 cursor-pointer disabled:opacity-50"
              >
                {bulkProgress?.mode === "cloud" ? (
                  <Loader2 className="h-3.5 w-3.5 animate-spin" />
                ) : (
                  <CloudUpload className="h-3.5 w-3.5" />
                )}
                <span>
                  {bulkProgress?.mode === "cloud"
                    ? t("cloud.queueing", { done: bulkProgress.done, total: bulkProgress.total })
                    : t("search.addSelectedCloud", { count: selectedResults.length })}
                </span>
              </button>
              <button
                type="button"
                onClick={() => handleBulkDownloadSelected(false)}
                disabled={bulkProgress !== null}
                className="db-press inline-flex items-center gap-1.5 rounded-lg bg-emerald-600 hover:bg-emerald-500 px-3 py-1 text-xs font-semibold text-white cursor-pointer disabled:opacity-50"
              >
                {bulkProgress?.mode === "download" ? (
                  <Loader2 className="h-3.5 w-3.5 animate-spin" />
                ) : (
                  <Download className="h-3.5 w-3.5" />
                )}
                <span>
                  {bulkProgress?.mode === "download"
                    ? t("cloud.queueing", { done: bulkProgress.done, total: bulkProgress.total })
                    : t("search.downloadSelected", { count: selectedResults.length })}
                </span>
              </button>
              <button
                type="button"
                onClick={() => handleBulkDownloadSelected(true)}
                disabled={bulkProgress !== null}
                title={t("bulk.separateZipsTitle")}
                className="db-press inline-flex items-center gap-1.5 rounded-lg border border-[#E78A4E]/50 bg-[#E78A4E]/15 hover:bg-[#E78A4E]/25 px-3 py-1 text-xs font-semibold text-[#EAE0CC] cursor-pointer disabled:opacity-50"
              >
                {bulkProgress?.mode === "zip" ? (
                  <Loader2 className="h-3.5 w-3.5 animate-spin text-[#E78A4E]" />
                ) : (
                  <FileArchive className="h-3.5 w-3.5 text-[#E78A4E]" />
                )}
                <span>
                  {bulkProgress?.mode === "zip"
                    ? t("cloud.queueing", { done: bulkProgress.done, total: bulkProgress.total })
                    : t("bulk.separateZips", { count: selectedResults.length })}
                </span>
              </button>
            </div>
          </div>
        )}
        {searching && response && (
          <div
            aria-hidden="true"
            className="pointer-events-none absolute inset-x-0 bottom-0 h-[2px] overflow-hidden bg-[#E78A4E]/15"
          >
            <div className="h-full w-full bg-[#E78A4E] db-bar-indeterminate" />
          </div>
        )}
      </div>

      {/* Main Results Table */}
      <div className="flex-1 overflow-y-auto overflow-x-hidden">
        {!response && !searching ? (
          <div className="db-view-enter h-full flex flex-col items-center justify-center p-8 text-center">
            <div className="flex h-16 w-16 items-center justify-center rounded-2xl bg-[#222226] border border-[#D4BE98]/15 mb-4">
              <BrandMark size={38} />
            </div>
            <h2 className="text-base font-semibold text-white">
              {t("nav.search")}
            </h2>
            {onOpenSearchPlugins && engines.filter((e) => e.enabled).length <= 1 && (
              <div className="mt-4 flex flex-wrap items-center justify-center gap-2">
                <button
                  type="button"
                  onClick={() => onOpenSearchPlugins(false)}
                  className="db-press inline-flex items-center gap-1.5 rounded-lg bg-[#E78A4E] hover:bg-[#F09B63] px-3.5 py-2 text-xs font-semibold text-[#1B1B1E] cursor-pointer"
                >
                  <Puzzle className="h-3.5 w-3.5" />
                  <span>{t("plugins.button")}</span>
                </button>
                <button
                  type="button"
                  onClick={() => onOpenSearchPlugins(true)}
                  className="db-press inline-flex items-center gap-1.5 rounded-lg border border-[#D4BE98]/22 bg-[#222226] hover:bg-[#2A2A2F] px-3.5 py-2 text-xs font-medium text-[#EAE0CC] cursor-pointer"
                >
                  <RefreshCw className="h-3.5 w-3.5 text-[#E78A4E]" />
                  <span>{t("plugins.checkUpdates")}</span>
                </button>
              </div>
            )}
            <div className="mt-5 flex flex-wrap justify-center gap-2">
              {["Cyberpunk 2077", "Breaking Bad S01", "The Batman", "Frieren 1080p"].map(
                (sample) => (
                  <button
                    key={sample}
                    onClick={() => {
                      setQuery(sample);
                      runSearch(sample);
                    }}
                    className="db-press rounded-lg border border-white/[0.08] bg-white/[0.03] hover:bg-white/[0.07] px-3 py-1.5 text-xs text-slate-300 cursor-pointer"
                  >
                    {t("search.trySample", { sample })}
                  </button>
                )
              )}
            </div>
          </div>
        ) : searching && !response ? (
          <div className="db-view-enter h-full flex items-center justify-center">
            <BrandLoader size={54} label={t("search.loading")} />
          </div>
        ) : displayedResults.length === 0 ? (
          <div className="h-full flex flex-col items-center justify-center gap-2.5 text-slate-500 text-xs p-6 text-center">
            <p>{t("search.noMatches")}</p>
            <div className="flex flex-wrap items-center justify-center gap-2">
              {category !== "all" && (
                <button
                  onClick={() => setCategory("all")}
                  className="rounded-lg border border-white/[0.1] bg-white/[0.04] px-3 py-1.5 text-indigo-300 hover:bg-white/[0.08] cursor-pointer"
                >
                  {t("search.showAllCategories")}
                </button>
              )}
              {activeTrackerFilters.size > 0 && (
                <button
                  onClick={() => setActiveTrackerFilters(new Set())}
                  className="rounded-lg border border-white/[0.1] bg-white/[0.04] px-3 py-1.5 text-indigo-300 hover:bg-white/[0.08] cursor-pointer"
                >
                  {t("search.clearTrackerFilter")}
                </button>
              )}
              {cachedOnly && (
                <button
                  onClick={() => setCachedOnly(false)}
                  className="rounded-lg border border-white/[0.1] bg-white/[0.04] px-3 py-1.5 text-indigo-300 hover:bg-white/[0.08] cursor-pointer"
                >
                  {t("search.showUncached")}
                </button>
              )}
              {languageFilter !== "ALL" && (
                <>
                  <button
                    onClick={() => {
                      const langWord =
                        languageFilter === "ARA"
                          ? "arabic"
                          : languageFilter.toLowerCase();
                      const nextQ = `${query.trim()} ${langWord}`.trim();
                      setQuery(nextQ);
                      runSearch(nextQ);
                    }}
                    className="rounded-lg border border-amber-500/35 bg-amber-500/15 px-3 py-1.5 text-amber-200 hover:bg-amber-500/25 cursor-pointer"
                  >
                    {t("search.searchWithLang", {
                      word: languageFilter === "ARA" ? "arabic" : languageFilter.toLowerCase(),
                    })}
                  </button>
                  <button
                    onClick={() => setLanguageFilter("ALL")}
                    className="rounded-lg border border-white/[0.1] bg-white/[0.04] px-3 py-1.5 text-slate-300 hover:bg-white/[0.08] cursor-pointer"
                  >
                    {t("search.resetLangFilter")}
                  </button>
                </>
              )}
            </div>
          </div>
        ) : (
          <>
            {/* Mobile Lightweight Touch Cards (paginated + content-visibility:auto) */}
            <div className="md:hidden p-3 space-y-2.5 pb-6">
              {visibleResults.map((item) => (
                <MobileSearchCard
                  key={item.id}
                  item={item}
                  selected={selectedIds.has(item.id)}
                  onToggleSelect={toggleSelectResult}
                  busyHash={busyHash}
                  onDownload={handleInstantDownload}
                  onSendToCloud={handleSendToCloud}
                  onCopyMagnet={handleCopyMagnet}
                  onToggleQuality={toggleQualityFilter}
                  onSelectLanguage={setLanguageFilter}
                />
              ))}
            </div>

            {/* Desktop Responsive Fluid Table (zero horizontal scroll at any window size) */}
            <table className="hidden md:table table-fixed w-full text-start border-collapse">
              <thead className="sticky top-0 z-10 bg-[#101521]/95 md:backdrop-blur border-b border-white/[0.08] text-[11px] uppercase tracking-wider text-slate-400 select-none">
              <tr>
                <th className="py-2.5 ps-4 pe-1 w-[2.5rem] text-start align-middle">
                  <button
                    type="button"
                    onClick={toggleSelectAllVisible}
                    title={allVisibleSelected ? t("common.deselectAll") : t("common.selectAll")}
                    aria-label={allVisibleSelected ? t("common.deselectAll") : t("common.selectAll")}
                    className="inline-flex items-center justify-center text-slate-400 hover:text-[#E78A4E] cursor-pointer"
                  >
                    {allVisibleSelected ? (
                      <CheckSquare className="h-3.5 w-3.5 text-[#E78A4E]" />
                    ) : (
                      <Square className="h-3.5 w-3.5" />
                    )}
                  </button>
                </th>
                <th
                  onClick={() => handleSort("cached")}
                  className="py-2.5 ps-2 pe-3 w-[6.75rem] text-start whitespace-nowrap cursor-pointer hover:text-white"
                >
                  {t("search.col.cache")} <SortIcon col="cached" />
                </th>
                <th
                  onClick={() => handleSort("title")}
                  className="py-2.5 px-2 text-start whitespace-nowrap cursor-pointer hover:text-white"
                >
                  {t("search.col.name")} <SortIcon col="title" />
                </th>
                <th
                  onClick={() => handleSort("size")}
                  className="py-2.5 px-2 w-[5.75rem] text-end whitespace-nowrap cursor-pointer hover:text-white"
                >
                  {t("search.col.size")} <SortIcon col="size" />
                </th>
                <th
                  onClick={() => handleSort("seeders")}
                  className="py-2.5 px-2 w-[4.75rem] text-end whitespace-nowrap cursor-pointer hover:text-white"
                >
                  {t("search.col.seeds")} <SortIcon col="seeders" />
                </th>
                <th
                  onClick={() => handleSort("leechers")}
                  className="py-2.5 px-2 w-[4.5rem] text-end whitespace-nowrap hidden xl:table-cell cursor-pointer hover:text-white"
                >
                  {t("search.col.peers")} <SortIcon col="leechers" />
                </th>
                <th
                  onClick={() => handleSort("source")}
                  className="py-2.5 px-2 w-[9.5rem] text-start whitespace-nowrap hidden xl:table-cell cursor-pointer hover:text-white"
                >
                  {t("search.col.source")} <SortIcon col="source" />
                </th>
                <th
                  onClick={() => handleSort("date")}
                  className="py-2.5 px-2 w-[6.75rem] text-end whitespace-nowrap hidden 2xl:table-cell cursor-pointer hover:text-white"
                >
                  {t("search.col.age")} <SortIcon col="date" />
                </th>
                <th className="py-2.5 ps-3 pe-5 w-[12rem] text-end whitespace-nowrap">{t("search.col.actions")}</th>
              </tr>
            </thead>
            <tbody className="divide-y divide-white/[0.04] text-xs">
              {visibleResults.map((item) => {
                const isDlBusy = busyHash === `dl:${item.id}`;
                const isCloudBusy = busyHash === `cloud:${item.id}`;
                const isSelected = selectedIds.has(item.id);
                const langs = item.languages ?? [];
                const mediaTags = item.media_tags ?? [];
                return (
                  <tr
                    key={item.id}
                    className={`group transition-colors ${
                      isSelected
                        ? "bg-[#E78A4E]/[0.08] hover:bg-[#E78A4E]/[0.12]"
                        : "hover:bg-indigo-500/[0.06]"
                    }`}
                  >
                    <td className="py-2.5 ps-4 pe-1 align-middle">
                      <button
                        type="button"
                        onClick={() => toggleSelectResult(item.id)}
                        title={t("search.selectForBulk")}
                        aria-label={t("search.selectForBulk")}
                        className="inline-flex items-center justify-center text-slate-500 hover:text-[#E78A4E] cursor-pointer"
                      >
                        {isSelected ? (
                          <CheckSquare className="h-3.5 w-3.5 text-[#E78A4E]" />
                        ) : (
                          <Square className="h-3.5 w-3.5" />
                        )}
                      </button>
                    </td>
                    <td className="py-2.5 ps-2 pe-3 whitespace-nowrap align-middle">
                      {item.cached === true ? (
                        <span className="inline-flex items-center gap-1 rounded-md border border-emerald-500/35 bg-emerald-500/15 px-2 py-0.5 text-[11px] font-semibold text-emerald-300">
                          <Zap className="h-3 w-3 fill-emerald-400 text-emerald-400" />
                          {t("search.badge.cached")}
                        </span>
                      ) : item.cached === false ? (
                        <span className="inline-flex items-center rounded-md border border-white/[0.06] bg-white/[0.02] px-2 py-0.5 text-[11px] text-slate-500">
                          {t("search.badge.cloud")}
                        </span>
                      ) : (
                        <span className="text-slate-600 text-[11px]">—</span>
                      )}
                    </td>

                    <td className="py-2.5 px-2 min-w-0 overflow-hidden">
                      <div
                        dir="auto"
                        className="font-medium text-slate-100 truncate"
                        title={item.title}
                      >
                        {item.title}
                      </div>
                      {(item.category || mediaTags.length > 0 || langs.length > 0) && (
                        <div className="flex flex-wrap items-center gap-1.5 mt-1 text-[10px]">
                          {item.category && (
                            <span className="text-slate-400 font-medium">
                              {translateCategory(lang, item.category)}
                            </span>
                          )}
                          {mediaTags.map((tag) => {
                            const filterId = mediaTagToQualityFilter(tag);
                            return filterId ? (
                              <button
                                key={tag}
                                type="button"
                                onClick={() => toggleQualityFilter(filterId)}
                                title={t("search.filterByTag", { tag })}
                                className={`rounded border px-1.5 py-[1px] font-semibold tracking-wide cursor-pointer hover:brightness-110 transition-[filter] ${mediaTagBadgeClass(
                                  tag
                                )}`}
                              >
                                {tag}
                              </button>
                            ) : (
                              <span
                                key={tag}
                                className={`rounded border px-1.5 py-[1px] font-semibold tracking-wide ${mediaTagBadgeClass(
                                  tag
                                )}`}
                              >
                                {tag}
                              </span>
                            );
                          })}
                          {langs.map((code) => (
                            <button
                              key={code}
                              type="button"
                              onClick={() => setLanguageFilter(code)}
                              title={t("search.filterByTag", { tag: code })}
                              className={`rounded border px-1.5 py-[1px] font-semibold tracking-wide cursor-pointer ${languageBadgeClass(
                                code
                              )}`}
                            >
                              {code}
                            </button>
                          ))}
                          <span className="xl:hidden text-slate-500">
                            · {item.source}
                          </span>
                        </div>
                      )}
                    </td>

                    <td className="py-2.5 px-2 text-end text-slate-300 tabular-nums whitespace-nowrap">
                      <span dir="ltr">{item.size > 0 ? formatBytes(item.size) : "—"}</span>
                    </td>

                    <td className="py-2.5 px-2 text-end tabular-nums whitespace-nowrap">
                      <span
                        className={
                          item.seeders >= 20
                            ? "text-emerald-400 font-semibold"
                            : item.seeders > 0
                            ? "text-amber-300 font-medium"
                            : "text-slate-500"
                        }
                      >
                        {item.seeders}
                      </span>
                    </td>

                    <td className="py-2.5 px-2 text-end text-slate-400 tabular-nums hidden xl:table-cell whitespace-nowrap">
                      {item.leechers}
                    </td>

                    <td
                      className="py-2.5 px-2 text-slate-400 truncate hidden xl:table-cell"
                      title={item.source}
                    >
                      {item.source}
                    </td>

                    <td className="py-2.5 px-2 text-end text-slate-500 tabular-nums hidden 2xl:table-cell whitespace-nowrap">
                      {formatRelativeDate(item.published_at)}
                    </td>

                    <td className="py-2.5 ps-3 pe-5 text-end whitespace-nowrap align-middle">
                      <div className="inline-flex items-center justify-end gap-1">
                        <button
                          onClick={() => handleInstantDownload(item)}
                          disabled={busyHash !== null}
                          title={
                            item.cached
                              ? t("search.getCachedTitle")
                              : t("search.getUncachedTitle")
                          }
                          className={`db-press inline-flex items-center gap-1 rounded-md px-2 py-1 text-[11px] font-semibold cursor-pointer disabled:opacity-50 ${
                            item.cached
                              ? "bg-emerald-600 hover:bg-emerald-500 text-white"
                              : "bg-indigo-600/90 hover:bg-indigo-500 text-white"
                          }`}
                        >
                          {isDlBusy ? (
                            <Loader2 className="h-3 w-3 animate-spin" />
                          ) : (
                            <Download className="h-3 w-3" />
                          )}
                          <span>{t("common.get")}</span>
                        </button>

                        <button
                          onClick={() => handleSendToCloud(item)}
                          disabled={busyHash !== null}
                          title={t("search.sendToCloudTitle")}
                          className="rounded-md p-1.5 text-slate-400 hover:text-indigo-300 hover:bg-white/[0.07] disabled:opacity-50 cursor-pointer"
                        >
                          {isCloudBusy ? (
                            <Loader2 className="h-3.5 w-3.5 animate-spin" />
                          ) : (
                            <CloudUpload className="h-3.5 w-3.5" />
                          )}
                        </button>

                        <button
                          onClick={() => handleCopyMagnet(item)}
                          title={t("search.copyMagnetTitle")}
                          className="rounded-md p-1.5 text-slate-400 hover:text-white hover:bg-white/[0.07] cursor-pointer"
                        >
                          <Copy className="h-3.5 w-3.5" />
                        </button>

                        {item.details_url && (
                          <a
                            href={item.details_url}
                            target="_blank"
                            rel="noreferrer"
                            title={t("search.openDetailsPage")}
                            className="rounded-md p-1.5 text-slate-500 hover:text-slate-200 hover:bg-white/[0.07]"
                          >
                            <ExternalLink className="h-3.5 w-3.5" />
                          </a>
                        )}
                      </div>
                    </td>
                  </tr>
                );
              })}
            </tbody>
          </table>

          {displayedResults.length > visibleResults.length && (
            <div className="flex items-center justify-center gap-2 py-4 px-4 pb-8">
              <button
                type="button"
                onClick={() => setVisibleCount((c) => c + PAGE_STEP)}
                className="db-press min-h-[44px] rounded-xl border border-indigo-500/40 bg-indigo-500/15 hover:bg-indigo-500/25 px-4 py-2 text-xs font-semibold text-indigo-200 cursor-pointer tabular-nums"
              >
                {t("common.loadMore", {
                  shown: visibleResults.length,
                  total: displayedResults.length,
                })}
              </button>
              <button
                type="button"
                onClick={() => setVisibleCount(displayedResults.length)}
                className="db-press min-h-[44px] rounded-xl border border-white/[0.08] bg-white/[0.03] hover:bg-white/[0.07] px-3.5 py-2 text-xs font-medium text-slate-300 cursor-pointer"
              >
                {t("common.showAll")}
              </button>
            </div>
          )}
          </>
        )}
      </div>

      {/* Bottom Search Bar (qBittorrent-style Search plugins... shortcut) */}
      {onOpenSearchPlugins && (
        <div className="shrink-0 flex items-center justify-between gap-3 border-t border-[#D4BE98]/10 bg-[#151518] px-3.5 md:px-5 py-2 text-xs">
          <div className="flex items-center gap-2 text-[11px] text-[#99896E] min-w-0 truncate">
            <span className="inline-block h-1.5 w-1.5 rounded-full bg-[#E78A4E] shrink-0" />
            <span className="truncate tabular-nums">
              {t("plugins.activeCount", {
                count: engines.filter((e) => e.enabled).length,
              })}
            </span>
          </div>
          <button
            type="button"
            onClick={() => onOpenSearchPlugins(false)}
            className="db-press inline-flex items-center gap-1.5 rounded-lg border border-[#D4BE98]/18 bg-[#222226] hover:bg-[#2A2A2F] hover:border-[#E78A4E]/40 px-3 py-1.5 text-xs font-medium text-[#EAE0CC] cursor-pointer shrink-0"
          >
            <Puzzle className="h-3.5 w-3.5 text-[#E78A4E]" />
            <span>{t("plugins.button")}</span>
          </button>
        </div>
      )}
    </div>
  );
});
