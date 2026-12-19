import { memo, useCallback, useEffect, useState } from "react";
import {
  Bookmark,
  CheckCircle2,
  Download,
  Loader2,
  Pause,
  Play,
  Plus,
  RefreshCw,
  Trash2,
  Zap,
} from "lucide-react";
import type {
  AccountView,
  CloudItem,
  SaveChoice,
  SearchCategory,
  WatchCheckMatch,
  WatchItem,
} from "../types";
import { api } from "../lib/api";
import { formatBytes, formatRelativeDate } from "../lib/format";
import { BrandLoader } from "../components/BrandMark";
import {
  COUNT_ITEMS,
  COUNT_MATCHES,
  COUNT_SEEDS,
  formatPlural,
  translateCategory,
  useI18n,
  type TranslationKey,
} from "../lib/i18n";

interface WatchListViewProps {
  activeAccount: AccountView | null;
  intervalMins: number;
  autoEnabled: boolean;
  recentMatches: WatchCheckMatch[];
  onMatchesFound: (matches: WatchCheckMatch[]) => void;
  onClearMatches: () => void;
  requestSaveDir: (itemName: string, sizeHint?: number) => Promise<SaveChoice | null>;
  onCloudUpdated: () => void;
  onNeedsFilePick: (item: CloudItem, saveDir: string | null) => void;
  onDownloadStarted: () => void;
  onGoToSettings: () => void;
  onNotify: (type: "success" | "error" | "info", title: string, detail?: string) => void;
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

const QUALITIES = [
  { id: "", label: "any" },
  { id: "2160p", label: "2160p / 4K" },
  { id: "1080p", label: "1080p" },
  { id: "720p", label: "720p" },
  { id: "REMUX", label: "REMUX" },
];

export const WatchListView = memo(function WatchListView({
  activeAccount,
  intervalMins,
  autoEnabled,
  recentMatches,
  onMatchesFound,
  onClearMatches,
  requestSaveDir,
  onCloudUpdated,
  onNeedsFilePick,
  onDownloadStarted,
  onGoToSettings,
  onNotify,
}: WatchListViewProps) {
  const { lang, t } = useI18n();
  const [items, setItems] = useState<WatchItem[]>([]);
  const [loading, setLoading] = useState(true);
  const [query, setQuery] = useState("");
  const [category, setCategory] = useState<SearchCategory>("all");
  const [quality, setQuality] = useState("");
  const [minSeeders, setMinSeeders] = useState(1);
  const [autoAddCached, setAutoAddCached] = useState(false);
  const [saving, setSaving] = useState(false);
  const [checkingId, setCheckingId] = useState<string | null>(null);
  const [busyHash, setBusyHash] = useState<string | null>(null);

  const load = useCallback(async () => {
    try {
      const list = await api.listWatchItems();
      setItems(list);
    } catch (err) {
      onNotify("error", t("toast.watchLoadFailed"), String(err));
    } finally {
      setLoading(false);
    }
  }, [onNotify, t]);

  useEffect(() => {
    load();
  }, [load]);

  const handleAdd = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!query.trim() || saving) return;
    setSaving(true);
    try {
      await api.saveWatchItem({
        query: query.trim(),
        category,
        qualityFilter: quality,
        minSeeders: Math.max(0, Number(minSeeders) || 0),
        autoAddCached,
        enabled: true,
      });
      setQuery("");
      await load();
      onNotify("success", t("toast.watchAdded"), query.trim());
    } catch (err) {
      onNotify("error", t("toast.watchSaveFailed"), String(err));
    } finally {
      setSaving(false);
    }
  };

  const handleToggleEnabled = async (item: WatchItem) => {
    try {
      await api.saveWatchItem({
        id: item.id,
        query: item.query,
        category: item.category,
        qualityFilter: item.quality_filter,
        minSeeders: item.min_seeders,
        autoAddCached: item.auto_add_cached,
        enabled: !item.enabled,
      });
      await load();
    } catch (err) {
      onNotify("error", t("toast.updateFailed"), String(err));
    }
  };

  const handleDelete = async (item: WatchItem) => {
    try {
      await api.deleteWatchItem(item.id);
      setItems((prev) => prev.filter((w) => w.id !== item.id));
      onNotify("info", t("toast.watchRemoved"), item.query);
    } catch (err) {
      onNotify("error", t("toast.deleteFailed"), String(err));
    }
  };

  const handleCheckOne = async (item: WatchItem) => {
    setCheckingId(item.id);
    try {
      const summary = await api.checkWatchItem(item.id);
      await load();
      if (summary.new_matches.length > 0) {
        onMatchesFound(summary.new_matches);
        const mLabel = formatPlural(lang, summary.new_matches.length, COUNT_MATCHES);
        onNotify("success", t("toast.foundMatches", { matches: mLabel }), item.query);
      } else {
        onNotify("info", t("toast.noNewReleases"), item.query);
      }
      if (summary.auto_added_count > 0) onCloudUpdated();
    } catch (err) {
      onNotify("error", t("toast.checkFailed"), String(err));
    } finally {
      setCheckingId(null);
    }
  };

  const handleCheckAll = async () => {
    setCheckingId("__all__");
    try {
      const summary = await api.checkAllWatchItems();
      await load();
      const cLabel = formatPlural(lang, summary.checked_count, COUNT_ITEMS);
      if (summary.new_matches.length > 0) {
        onMatchesFound(summary.new_matches);
        const mLabel = formatPlural(lang, summary.new_matches.length, COUNT_MATCHES);
        onNotify(
          "success",
          t("toast.foundMatches", { matches: mLabel }),
          t("toast.checkedWatches", { items: cLabel })
        );
      } else {
        onNotify(
          "info",
          t("toast.watchUpToDate"),
          t("toast.checkedWatches", { items: cLabel })
        );
      }
      if (summary.auto_added_count > 0) onCloudUpdated();
    } catch (err) {
      onNotify("error", t("toast.watchCheckFailed"), String(err));
    } finally {
      setCheckingId(null);
    }
  };

  const handleGetMatch = async (m: WatchCheckMatch) => {
    if (!activeAccount) {
      onNotify("info", t("toast.connectFirst"), t("toast.connectFirstShort"));
      onGoToSettings();
      return;
    }
    const choice = await requestSaveDir(m.result.title, m.result.size);
    if (!choice) return;
    const key = m.result.info_hash || m.result.id;
    setBusyHash(key);
    try {
      const outcome = await api.sendAndDownload(
        m.result.magnet,
        m.result.title,
        true,
        choice.dir,
        choice.fetchSubtitles
      );
      onCloudUpdated();
      if (outcome.started_downloads.length > 0) {
        onNotify("success", t("toast.downloadStartedPlain"), outcome.started_downloads[0].name);
        onDownloadStarted();
      } else if (outcome.needs_file_selection && outcome.item) {
        onNeedsFilePick(outcome.item, choice.dir);
      } else {
        onNotify("success", t("toast.sentToCloud"), outcome.added.message);
      }
    } catch (err) {
      onNotify("error", t("toast.getReleaseFailed"), String(err));
    } finally {
      setBusyHash(null);
    }
  };

  return (
    <div className="h-full overflow-y-auto p-3.5 md:p-6 xl:p-8">
      <div className="w-full max-w-[1600px] mx-auto space-y-4 md:space-y-5 pb-6">
        {/* Header */}
        <div className="flex flex-wrap items-center justify-between gap-3">
          <div>
            <div className="flex items-center gap-2">
              <Bookmark className="h-4 w-4 text-[#E78A4E]" />
              <h1 className="text-lg font-semibold text-[#EAE0CC] tracking-tight">
                {t("watch.title")}
              </h1>
            </div>
            <p className="text-xs text-[#99896E] mt-0.5">
              {autoEnabled
                ? t("watch.autoSubtitle", { mins: intervalMins })
                : t("watch.pausedSubtitle")}
            </p>
          </div>
          <button
            type="button"
            onClick={handleCheckAll}
            disabled={checkingId !== null || items.length === 0}
            className="db-press inline-flex items-center gap-1.5 rounded-xl bg-[#E78A4E] hover:bg-[#F09B63] px-3.5 py-2 text-xs font-semibold text-[#1B1B1E] disabled:opacity-45 cursor-pointer"
          >
            {checkingId === "__all__" ? (
              <Loader2 className="h-3.5 w-3.5 animate-spin" />
            ) : (
              <RefreshCw className="h-3.5 w-3.5" />
            )}
            <span>{t("watch.checkAllNow")}</span>
          </button>
        </div>

        {/* Add Watch Form */}
        <form
          onSubmit={handleAdd}
          className="rounded-2xl border border-[#D4BE98]/14 bg-[#222226] p-4 space-y-3"
        >
          <div className="grid grid-cols-1 md:grid-cols-12 gap-2.5">
            <div className="md:col-span-5">
              <label
                htmlFor="watch-query"
                className="block text-[11px] font-medium text-[#D4BE98] mb-1"
              >
                {t("watch.searchQuery")}
              </label>
              <input
                id="watch-query"
                type="text"
                value={query}
                onChange={(e) => setQuery(e.target.value)}
                placeholder={t("watch.queryPlaceholder")}
                className="w-full rounded-lg border border-[#D4BE98]/16 bg-[#161619] px-3 py-2 text-xs text-[#EAE0CC] placeholder:text-[#766A56] focus:border-[#E78A4E] focus:outline-none"
              />
            </div>
            <div className="md:col-span-2">
              <label
                htmlFor="watch-category"
                className="block text-[11px] font-medium text-[#D4BE98] mb-1"
              >
                {t("watch.category")}
              </label>
              <select
                id="watch-category"
                value={category}
                onChange={(e) => setCategory(e.target.value as SearchCategory)}
                className="w-full rounded-lg border border-[#D4BE98]/16 bg-[#161619] px-2.5 py-2 text-xs text-[#EAE0CC] focus:border-[#E78A4E] focus:outline-none"
              >
                {CATEGORIES.map((c) => (
                  <option key={c.id} value={c.id}>
                    {t(c.labelKey)}
                  </option>
                ))}
              </select>
            </div>
            <div className="md:col-span-2">
              <label
                htmlFor="watch-quality"
                className="block text-[11px] font-medium text-[#D4BE98] mb-1"
              >
                {t("watch.quality")}
              </label>
              <select
                id="watch-quality"
                value={quality}
                onChange={(e) => setQuality(e.target.value)}
                className="w-full rounded-lg border border-[#D4BE98]/16 bg-[#161619] px-2.5 py-2 text-xs text-[#EAE0CC] focus:border-[#E78A4E] focus:outline-none"
              >
                {QUALITIES.map((q) => (
                  <option key={q.id} value={q.id}>
                    {q.id === "" ? t("watch.anyQuality") : q.label}
                  </option>
                ))}
              </select>
            </div>
            <div className="md:col-span-1">
              <label
                htmlFor="watch-seeds"
                className="block text-[11px] font-medium text-[#D4BE98] mb-1 truncate"
              >
                {t("watch.minSeeds")}
              </label>
              <input
                id="watch-seeds"
                type="number"
                min={0}
                max={9999}
                value={minSeeders}
                onChange={(e) => setMinSeeders(Number(e.target.value))}
                className="w-full rounded-lg border border-[#D4BE98]/16 bg-[#161619] px-2.5 py-2 text-xs text-[#EAE0CC] tabular-nums focus:border-[#E78A4E] focus:outline-none"
              />
            </div>
            <div className="md:col-span-2 flex items-end">
              <button
                type="submit"
                disabled={!query.trim() || saving}
                className="db-press w-full inline-flex items-center justify-center gap-1.5 rounded-lg bg-[#E78A4E] hover:bg-[#F09B63] px-3 py-2 text-xs font-semibold text-[#1B1B1E] disabled:opacity-45 cursor-pointer"
              >
                {saving ? (
                  <Loader2 className="h-3.5 w-3.5 animate-spin" />
                ) : (
                  <Plus className="h-3.5 w-3.5" />
                )}
                <span>{t("watch.addWatch")}</span>
              </button>
            </div>
          </div>

          <label className="inline-flex items-center gap-2 text-xs text-[#D4BE98] cursor-pointer select-none">
            <input
              type="checkbox"
              checked={autoAddCached}
              onChange={(e) => setAutoAddCached(e.target.checked)}
              className="accent-[#E78A4E]"
            />
            <span>{t("watch.autoAddCached")}</span>
          </label>
        </form>

        {/* Recent Matches */}
        {recentMatches.length > 0 && (
          <section className="db-banner-enter rounded-2xl border border-[#E78A4E]/30 bg-[#222226] p-4 space-y-3">
            <div className="flex items-center justify-between gap-2">
              <div className="flex items-center gap-2">
                <Zap className="h-4 w-4 text-[#E78A4E]" />
                <h2 className="text-sm font-semibold text-[#EAE0CC]">
                  {t("watch.newMatches", { count: recentMatches.length })}
                </h2>
              </div>
              <button
                type="button"
                onClick={onClearMatches}
                className="text-xs text-[#99896E] hover:text-[#EAE0CC] cursor-pointer"
              >
                {t("common.dismiss")}
              </button>
            </div>

            <div className="space-y-2 max-h-80 overflow-y-auto pe-0.5">
              {recentMatches.map((m, idx) => {
                const key = m.result.info_hash || `${m.result.id}-${idx}`;
                const busy = busyHash === (m.result.info_hash || m.result.id);
                return (
                  <div
                    key={key}
                    className="flex flex-wrap sm:flex-nowrap items-center justify-between gap-2.5 rounded-xl border border-[#D4BE98]/12 bg-[#18181B] px-3.5 py-2.5"
                  >
                    <div className="min-w-0 flex-1">
                      <div dir="auto" className="text-xs font-medium text-[#EAE0CC] truncate">
                        {m.result.title}
                      </div>
                      <div className="mt-0.5 flex flex-wrap items-center gap-2 text-[11px] text-[#99896E] tabular-nums">
                        <span className="text-[#D4BE98]">{m.watch_query}</span>
                        <span>· <span dir="ltr">{formatBytes(m.result.size)}</span></span>
                        <span>· {formatPlural(lang, m.result.seeders, COUNT_SEEDS)}</span>
                        <span>· {m.result.source}</span>
                        {m.result.cached === true && (
                          <span className="inline-flex items-center gap-0.5 text-[#E78A4E] font-medium">
                            <Zap className="h-3 w-3" /> {t("search.badge.cached")}
                          </span>
                        )}
                        {m.auto_added && (
                          <span className="inline-flex items-center gap-0.5 text-[#D4BE98] font-medium">
                            <CheckCircle2 className="h-3 w-3" /> {t("watch.autoAdded")}
                          </span>
                        )}
                      </div>
                    </div>
                    <button
                      type="button"
                      disabled={busy || !m.result.magnet}
                      onClick={() => handleGetMatch(m)}
                      className="db-press inline-flex items-center gap-1 rounded-lg bg-[#E78A4E] hover:bg-[#F09B63] px-3 py-1.5 text-xs font-semibold text-[#1B1B1E] disabled:opacity-45 cursor-pointer shrink-0"
                    >
                      {busy ? (
                        <Loader2 className="h-3.5 w-3.5 animate-spin" />
                      ) : (
                        <Download className="h-3.5 w-3.5" />
                      )}
                      <span>{t("common.get")}</span>
                    </button>
                  </div>
                );
              })}
            </div>
          </section>
        )}

        {/* Saved Watch Items */}
        <section className="rounded-2xl border border-[#D4BE98]/14 bg-[#222226] p-4 space-y-3">
          <h2 className="text-sm font-semibold text-[#EAE0CC]">
            {t("watch.savedWatches", { count: items.length })}
          </h2>

          {loading ? (
            <div className="py-10 flex items-center justify-center">
              <BrandLoader size={42} label={t("watch.loading")} />
            </div>
          ) : items.length === 0 ? (
            <div className="rounded-xl border border-dashed border-[#D4BE98]/15 py-10 px-4 text-center text-xs text-[#766A56]">
              {t("watch.empty")}
            </div>
          ) : (
            <div className="space-y-2">
              {items.map((item) => (
                <div
                  key={item.id}
                  className={`flex flex-wrap items-center justify-between gap-3 rounded-xl border px-4 py-3 transition-colors duration-150 ${
                    item.enabled
                      ? "border-[#D4BE98]/12 bg-[#18181B] hover:border-[#D4BE98]/22"
                      : "border-[#D4BE98]/08 bg-[#161619] opacity-60"
                  }`}
                >
                  <div className="min-w-0 flex-1 space-y-1">
                    <div className="flex flex-wrap items-center gap-2">
                      <span dir="auto" className="text-xs font-semibold text-[#EAE0CC] truncate">
                        {item.query}
                      </span>
                      <span className="rounded border border-[#D4BE98]/18 bg-[#D4BE98]/[0.06] px-1.5 py-0.5 text-[10px] capitalize text-[#D4BE98]">
                        {translateCategory(lang, item.category)}
                      </span>
                      {item.quality_filter && (
                        <span
                          dir="ltr"
                          className="rounded border border-[#D4BE98]/18 bg-[#D4BE98]/[0.06] px-1.5 py-0.5 text-[10px] font-mono text-[#D4BE98]"
                        >
                          {item.quality_filter}
                        </span>
                      )}
                      {item.min_seeders > 0 && (
                        <span className="text-[10px] text-[#99896E] tabular-nums">
                          {t("watch.minSeedsBadge", { count: item.min_seeders })}
                        </span>
                      )}
                      {item.auto_add_cached && (
                        <span className="rounded border border-[#E78A4E]/35 bg-[#E78A4E]/12 px-1.5 py-0.5 text-[10px] font-medium text-[#E78A4E]">
                          {t("watch.autoAddCachedBadge")}
                        </span>
                      )}
                      {item.last_new_count > 0 && (
                        <span
                          dir="ltr"
                          className="rounded-full bg-[#E78A4E] px-1.5 py-0.5 text-[10px] font-bold text-[#1B1B1E] tabular-nums"
                        >
                          +{item.last_new_count}
                        </span>
                      )}
                    </div>
                    <div className="text-[11px] text-[#99896E] truncate">
                      {item.last_checked_at
                        ? t("watch.checkedAt", { time: formatRelativeDate(item.last_checked_at) })
                        : t("watch.neverChecked")}
                      {item.last_match_title
                        ? ` · ${t("watch.latest", { title: item.last_match_title })}`
                        : ""}
                    </div>
                  </div>

                  <div className="flex items-center gap-1.5 shrink-0">
                    <button
                      type="button"
                      onClick={() => handleToggleEnabled(item)}
                      title={item.enabled ? t("watch.pauseWatch") : t("watch.resumeWatch")}
                      className="rounded-lg border border-[#D4BE98]/16 bg-[#D4BE98]/[0.04] hover:bg-[#D4BE98]/[0.1] p-1.5 text-[#D4BE98] cursor-pointer"
                    >
                      {item.enabled ? (
                        <Pause className="h-3.5 w-3.5" />
                      ) : (
                        <Play className="h-3.5 w-3.5 text-[#E78A4E]" />
                      )}
                    </button>
                    <button
                      type="button"
                      onClick={() => handleCheckOne(item)}
                      disabled={checkingId !== null}
                      title={t("watch.checkNow")}
                      className="inline-flex items-center gap-1 rounded-lg border border-[#D4BE98]/16 bg-[#D4BE98]/[0.04] hover:bg-[#D4BE98]/[0.1] px-2.5 py-1.5 text-xs text-[#EAE0CC] disabled:opacity-45 cursor-pointer"
                    >
                      {checkingId === item.id ? (
                        <Loader2 className="h-3.5 w-3.5 animate-spin text-[#E78A4E]" />
                      ) : (
                        <RefreshCw className="h-3.5 w-3.5" />
                      )}
                      <span>{t("common.check")}</span>
                    </button>
                    <button
                      type="button"
                      onClick={() => handleDelete(item)}
                      title={t("watch.deleteWatch")}
                      className="rounded-lg p-1.5 text-[#99896E] hover:text-[#D86F5B] hover:bg-[#D86F5B]/10 cursor-pointer"
                    >
                      <Trash2 className="h-3.5 w-3.5" />
                    </button>
                  </div>
                </div>
              ))}
            </div>
          )}
        </section>
      </div>
    </div>
  );
});
