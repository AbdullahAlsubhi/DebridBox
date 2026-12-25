import { memo } from "react";
import {
  Bookmark,
  ChevronDown,
  Cloud,
  Download,
  Home,
  PanelLeftClose,
  PanelLeftOpen,
  Plus,
  Search,
  Settings,
} from "lucide-react";
import type {
  AccountView,
  DownloadsSnapshot,
  NavTab,
  SpeedUnit,
  UserAccountInfo,
} from "../types";
import {
  formatEta,
  formatSpeed,
  formatSubscriptionDays,
  providerAccent,
} from "../lib/format";
import { BrandMark } from "./BrandMark";
import { useI18n, type TranslationKey } from "../lib/i18n";

interface SidebarProps {
  activeTab: NavTab;
  onSelectTab: (tab: NavTab) => void;
  accounts: AccountView[];
  activeUserInfo?: UserAccountInfo | null;
  onSwitchAccount: (accountId: string) => void;
  onOpenQuickAdd: () => void;
  downloads: DownloadsSnapshot;
  cloudCount: number;
  watchNewCount?: number;
  speedUnit: SpeedUnit;
  updateAvailable?: boolean;
  hidden?: boolean;
  onToggleHidden?: () => void;
}

const DESKTOP_NAV_ITEMS: {
  id: NavTab;
  labelKey: TranslationKey;
  shortcut: string;
  icon: typeof Search;
}[] = [
  { id: "home", labelKey: "nav.home", shortcut: "1", icon: Home },
  { id: "search", labelKey: "nav.search", shortcut: "2", icon: Search },
  { id: "cloud", labelKey: "nav.cloud", shortcut: "3", icon: Cloud },
  { id: "downloads", labelKey: "nav.downloads", shortcut: "4", icon: Download },
  { id: "watchlist", labelKey: "nav.watchlist", shortcut: "6", icon: Bookmark },
  { id: "settings", labelKey: "nav.settings", shortcut: "5", icon: Settings },
];

// Keep the mobile bottom bar at 5 spacious tabs (Watch List lives in mobile Home/Search headers).
const MOBILE_NAV_ITEMS: {
  id: NavTab;
  shortLabelKey: TranslationKey;
  icon: typeof Search;
}[] = [
  { id: "home", shortLabelKey: "nav.home", icon: Home },
  { id: "search", shortLabelKey: "nav.search", icon: Search },
  { id: "cloud", shortLabelKey: "nav.cloudShort", icon: Cloud },
  { id: "downloads", shortLabelKey: "nav.downloads", icon: Download },
  { id: "settings", shortLabelKey: "nav.settings", icon: Settings },
];

export const Sidebar = memo(function Sidebar({
  activeTab,
  onSelectTab,
  accounts,
  activeUserInfo = null,
  onSwitchAccount,
  onOpenQuickAdd,
  downloads,
  cloudCount,
  watchNewCount = 0,
  speedUnit,
  updateAvailable = false,
  hidden = false,
  onToggleHidden,
}: SidebarProps) {
  const { t } = useI18n();
  const activeAccount = accounts.find((a) => a.is_active) ?? accounts[0] ?? null;

  const runningTasks = downloads.tasks.filter(
    (t) => t.status === "downloading" || t.status === "starting"
  );
  const totalBytes = runningTasks.reduce((sum, t) => sum + (t.total_bytes || 0), 0);
  const downloadedBytes = runningTasks.reduce(
    (sum, t) => sum + (t.downloaded_bytes || 0),
    0
  );
  const overallPct =
    totalBytes > 0 ? Math.min(100, (downloadedBytes / totalBytes) * 100) : 0;
  const remainingBytes = Math.max(0, totalBytes - downloadedBytes);
  const overallEta =
    downloads.total_speed_bytes_per_sec > 0 && remainingBytes > 0
      ? Math.round(remainingBytes / downloads.total_speed_bytes_per_sec)
      : runningTasks[0]?.eta_seconds ?? null;

  const daysLabel = formatSubscriptionDays(activeUserInfo);
  const isExpired = Boolean(
    activeUserInfo?.expires_at &&
      !Number.isNaN(Date.parse(activeUserInfo.expires_at)) &&
      Date.parse(activeUserInfo.expires_at) <= Date.now()
  );

  const providerInitials = activeAccount
    ? activeAccount.provider === "tor_box"
      ? "TB"
      : activeAccount.provider === "real_debrid"
      ? "RD"
      : activeAccount.provider === "all_debrid"
      ? "AD"
      : "PM"
    : "";

  return (
    <>
      {/* Desktop Sidebar — Smoothly collapses in place into a sleek icon rail (LTR & Arabic RTL) */}
      <aside
        data-collapsed={hidden ? "true" : "false"}
        className={`hidden md:flex shrink-0 flex-col border-e border-[#D4BE98]/12 bg-[#151518] select-none overflow-hidden transition-[width] duration-250 ease-[cubic-bezier(0.22,1,0.36,1)] will-change-[width] ${
          hidden ? "md:w-[68px]" : "md:w-60"
        }`}
      >
        {/* Compact Brand Header + Collapse Button (Logo stays pinned in exact vertical column) */}
        <div className="flex items-center h-12 px-[22px] pt-2 pb-1 gap-2.5">
          <button
            type="button"
            onClick={() => {
              if (hidden && onToggleHidden) onToggleHidden();
            }}
            title={hidden ? t("sidebar.showTitle") : "DebridRelay"}
            className={`inline-flex items-center justify-center shrink-0 ${
              hidden ? "cursor-pointer hover:opacity-90" : "cursor-default"
            }`}
          >
            <BrandMark size={24} />
          </button>
          <span
            dir="ltr"
            aria-hidden={hidden}
            className={`text-[13px] font-semibold tracking-tight text-[#EAE0CC] whitespace-nowrap overflow-hidden transition-[max-width,opacity] duration-200 ease-out ${
              hidden ? "max-w-0 opacity-0" : "max-w-[140px] opacity-100"
            }`}
          >
            DebridRelay
          </span>
          {onToggleHidden && !hidden && (
            <button
              type="button"
              onClick={onToggleHidden}
              title={t("sidebar.hideTitle")}
              aria-label={t("sidebar.hide")}
              className="db-press ms-auto inline-flex h-7 w-7 items-center justify-center rounded-lg text-[#99896E] hover:text-[#EAE0CC] hover:bg-[#D4BE98]/[0.08] transition-colors cursor-pointer shrink-0"
            >
              <PanelLeftClose className="h-4 w-4 rtl:scale-x-[-1]" />
            </button>
          )}
        </div>

        {/* Quick Add CTA (keeps icon locked horizontally while smoothly collapsing to a crisp square) */}
        <div className="px-3 pt-2 pb-2.5">
          <button
            type="button"
            onClick={onOpenQuickAdd}
            title={`${t("nav.addMagnetUrl")} (Ctrl+N)`}
            aria-label={t("nav.addMagnetUrl")}
            className={`db-press w-full h-9 flex items-center rounded-lg bg-[#E78A4E] hover:bg-[#F09B63] active:bg-[#CF763C] text-xs font-semibold text-[#1B1B1E] cursor-pointer transition-[padding,gap] duration-250 ease-[cubic-bezier(0.22,1,0.36,1)] ${
              hidden ? "justify-center px-0 gap-0" : "justify-start px-3 gap-2"
            }`}
          >
            <Plus className="h-4 w-4 stroke-[2.25] shrink-0" />
            <span
              aria-hidden={hidden}
              className={`whitespace-nowrap overflow-hidden transition-[max-width,opacity] duration-200 ease-out ${
                hidden ? "max-w-0 opacity-0" : "max-w-[135px] opacity-100"
              }`}
            >
              {t("nav.addMagnetUrl")}
            </span>
            <kbd
              aria-hidden={hidden}
              className={`hidden lg:inline-block rounded bg-[#1B1B1E]/15 text-[10px] font-mono font-semibold text-[#1B1B1E] shrink-0 overflow-hidden transition-[max-width,opacity,padding] duration-200 ease-out ${
                hidden ? "ms-0 max-w-0 opacity-0 px-0 py-0" : "ms-auto max-w-[52px] opacity-100 px-1.5 py-0.5"
              }`}
            >
              <span dir="ltr">Ctrl+N</span>
            </kbd>
          </button>
        </div>

        {/* Navigation Links — Icons stay locked in place as sidebar smoothly collapses */}
        <nav className="flex-1 px-3 py-1.5 space-y-1 overflow-y-auto overflow-x-hidden">
          {DESKTOP_NAV_ITEMS.map((item) => {
            const Icon = item.icon;
            const isActive = activeTab === item.id;
            const labelText = t(item.labelKey);
            const collapsedTitle =
              item.id === "cloud" && cloudCount > 0
                ? `${labelText} (${cloudCount})`
                : item.id === "downloads" && downloads.active_count > 0
                ? `${labelText} (${downloads.active_count})`
                : labelText;
            return (
              <button
                key={item.id}
                type="button"
                onClick={() => onSelectTab(item.id)}
                title={hidden ? collapsedTitle : undefined}
                aria-label={labelText}
                className={`db-press relative w-full h-10 flex items-center rounded-lg text-sm font-medium cursor-pointer transition-[background-color,color,border-color,padding,gap] duration-200 ${
                  hidden ? "px-[13px] gap-0" : "px-3 gap-2.5"
                } ${
                  isActive
                    ? "bg-[#E78A4E]/14 text-[#E78A4E] border border-[#E78A4E]/28"
                    : "text-[#99896E] hover:text-[#EAE0CC] hover:bg-[#D4BE98]/[0.05] border border-transparent"
                }`}
              >
                {isActive && (
                  <span
                    aria-hidden="true"
                    className="db-nav-indicator-y absolute start-0 inset-y-0 my-auto h-4 w-[2.5px] rounded-e-full bg-[#E78A4E]"
                  />
                )}
                <Icon className="h-4 w-4 shrink-0" />
                <span
                  aria-hidden={hidden}
                  className={`whitespace-nowrap overflow-hidden transition-[max-width,opacity] duration-200 ease-out ${
                    hidden ? "max-w-0 opacity-0" : "max-w-[140px] opacity-100"
                  }`}
                >
                  {labelText}
                </span>

                {/* Expanded trailing badges */}
                {!hidden && item.id === "downloads" && downloads.active_count > 0 && (
                  <span className="ms-auto inline-flex items-center rounded-full bg-[#E78A4E] px-2 py-0.5 text-[11px] font-bold text-[#1B1B1E] tabular-nums shrink-0">
                    {downloads.active_count}
                  </span>
                )}
                {!hidden && item.id === "watchlist" && watchNewCount > 0 && (
                  <span className="ms-auto inline-flex items-center rounded-full bg-[#E78A4E]/20 border border-[#E78A4E]/35 px-2 py-0.5 text-[10px] font-semibold text-[#E78A4E] tabular-nums shrink-0">
                    {watchNewCount}
                  </span>
                )}
                {!hidden && item.id === "cloud" && cloudCount > 0 && (
                  <span className="ms-auto text-[11px] text-[#766A56] tabular-nums shrink-0">
                    {cloudCount}
                  </span>
                )}
                {!hidden && item.id === "settings" && updateAvailable && (
                  <span
                    title={t("nav.updateAvailable")}
                    className="ms-auto h-2 w-2 rounded-full bg-[#E78A4E] shrink-0"
                  />
                )}

                {/* Collapsed mini corner indicators */}
                {hidden && item.id === "downloads" && downloads.active_count > 0 && (
                  <span className="absolute top-1 end-1 h-4 min-w-4 rounded-full bg-[#E78A4E] px-1 text-[9px] font-bold text-[#1B1B1E] flex items-center justify-center tabular-nums">
                    {downloads.active_count}
                  </span>
                )}
                {hidden && item.id === "watchlist" && watchNewCount > 0 && (
                  <span className="absolute top-1.5 end-1.5 h-2 w-2 rounded-full bg-[#E78A4E]" />
                )}
                {hidden && item.id === "settings" && updateAvailable && (
                  <span
                    title={t("nav.updateAvailable")}
                    className="absolute top-1.5 end-1.5 h-2 w-2 rounded-full bg-[#E78A4E]"
                  />
                )}
              </button>
            );
          })}
        </nav>

        {/* Expand Sidebar Button in Collapsed Rail */}
        {onToggleHidden && hidden && (
          <div className="px-3 pb-2 flex justify-center">
            <button
              type="button"
              onClick={onToggleHidden}
              title={t("sidebar.showTitle")}
              aria-label={t("sidebar.show")}
              className="db-press inline-flex h-9 w-full items-center justify-center rounded-lg border border-[#D4BE98]/14 bg-[#D4BE98]/[0.04] text-[#99896E] hover:text-[#EAE0CC] hover:border-[#E78A4E]/40 hover:bg-[#D4BE98]/[0.09] transition-colors cursor-pointer"
            >
              <PanelLeftOpen className="h-4 w-4 rtl:scale-x-[-1]" />
            </button>
          </div>
        )}

        {/* Live Speed + Progress Bar + ETA Widget */}
        {downloads.active_count > 0 &&
          (hidden ? (
            <button
              type="button"
              onClick={() => onSelectTab("downloads")}
              title={`${t("sidebar.downloadingCount", { count: downloads.active_count })} · ${formatSpeed(
                downloads.total_speed_bytes_per_sec,
                speedUnit
              )} (${overallPct.toFixed(0)}%)`}
              className="db-press mx-3 mb-2 rounded-xl border border-[#E78A4E]/35 bg-[#E78A4E]/12 py-2 px-1 flex flex-col items-center gap-1 hover:bg-[#E78A4E]/18 cursor-pointer"
            >
              <span className="h-2 w-2 rounded-full bg-[#E78A4E] animate-pulse" />
              <span dir="ltr" className="text-[10px] font-bold text-[#E78A4E] tabular-nums">
                {overallPct.toFixed(0)}%
              </span>
              <div className="h-1 w-8 rounded-full bg-[#D4BE98]/20 overflow-hidden">
                <div
                  className="h-full w-full ltr:origin-left rtl:origin-right rounded-full bg-[#E78A4E] transition-transform duration-300"
                  style={{ transform: `scaleX(${Math.max(0.05, Math.min(1, overallPct / 100))})` }}
                />
              </div>
            </button>
          ) : (
            <button
              type="button"
              onClick={() => onSelectTab("downloads")}
              className="db-banner-enter db-press mx-3 mb-2.5 rounded-xl border border-[#E78A4E]/30 bg-[#E78A4E]/10 px-3 py-2.5 text-start hover:bg-[#E78A4E]/15 cursor-pointer space-y-1.5"
            >
              <div className="flex items-center justify-between gap-2 text-[11px] text-[#E78A4E] font-medium">
                <span className="flex items-center gap-1.5 truncate">
                  <span className="h-2 w-2 rounded-full bg-[#E78A4E] animate-pulse shrink-0" />
                  <span className="truncate">
                    {t("sidebar.downloadingCount", { count: downloads.active_count })}
                  </span>
                </span>
                <span dir="ltr" className="tabular-nums font-semibold shrink-0">
                  {formatSpeed(downloads.total_speed_bytes_per_sec, speedUnit)}
                </span>
              </div>

              {runningTasks[0] && (
                <div
                  dir="auto"
                  className="text-[10px] text-[#D4BE98]/85 truncate"
                  title={runningTasks[0].name}
                >
                  {runningTasks.length === 1
                    ? runningTasks[0].name
                    : t("sidebar.moreCount", {
                        name: runningTasks[0].name,
                        count: runningTasks.length - 1,
                      })}
                </div>
              )}

              <div className="h-1.5 w-full rounded-full bg-[#D4BE98]/15 overflow-hidden">
                <div
                  className="h-full w-full ltr:origin-left rtl:origin-right rounded-full bg-[#E78A4E] transition-transform duration-300 will-change-transform"
                  style={{ transform: `scaleX(${Math.max(0.02, Math.min(1, overallPct / 100))})` }}
                />
              </div>

              <div className="flex items-center justify-between text-[10px] text-[#D4BE98]/80 tabular-nums">
                <span dir="ltr" className="font-semibold">
                  {overallPct.toFixed(1)}%
                </span>
                <span>{t("common.eta", { time: formatEta(overallEta) })}</span>
              </div>
            </button>
          ))}

        {/* Active Debrid Account Footer */}
        <div className="p-3 border-t border-[#D4BE98]/10 bg-[#141417]">
          {hidden ? (
            <button
              type="button"
              onClick={() => onSelectTab("settings")}
              title={
                activeAccount
                  ? `${activeAccount.provider_name} · ${activeAccount.label}${daysLabel ? ` (${daysLabel})` : ""}`
                  : t("sidebar.connectTitle")
              }
              className={`db-press w-full h-9 rounded-lg border flex items-center justify-center text-[11px] font-bold cursor-pointer ${
                activeAccount
                  ? providerAccent(activeAccount.provider)
                  : "border-dashed border-[#E78A4E]/45 bg-[#E78A4E]/10 text-[#E78A4E]"
              }`}
            >
              <span dir="ltr">{activeAccount ? providerInitials : "+"}</span>
            </button>
          ) : activeAccount ? (
            <div className="space-y-1.5">
              <div className="flex items-center justify-between">
                <span className="text-[10px] uppercase tracking-wider font-semibold text-[#766A56]">
                  {t("sidebar.activeDebrid")}
                </span>
                <span
                  dir="ltr"
                  className={`rounded border px-1.5 py-0.5 text-[10px] font-medium ${providerAccent(
                    activeAccount.provider
                  )}`}
                >
                  {activeAccount.provider_name}
                </span>
              </div>
              {accounts.length > 1 ? (
                <div className="space-y-1">
                  <div className="relative">
                    <select
                      value={activeAccount.id}
                      onChange={(e) => onSwitchAccount(e.target.value)}
                      className="w-full appearance-none rounded-md border border-[#D4BE98]/15 bg-[#222226] ps-2.5 pe-7 py-1.5 text-xs font-medium text-[#EAE0CC] focus:border-[#E78A4E] focus:outline-none cursor-pointer"
                    >
                      {accounts.map((acc) => (
                        <option key={acc.id} value={acc.id}>
                          {acc.label} ({acc.provider_name})
                        </option>
                      ))}
                    </select>
                    <ChevronDown className="pointer-events-none absolute end-2 top-1/2 -translate-y-1/2 h-3.5 w-3.5 text-[#99896E]" />
                  </div>
                  <div
                    className={`px-1 text-[11px] tabular-nums ${
                      isExpired ? "text-[#D86F5B] font-medium" : "text-[#99896E]"
                    }`}
                  >
                    {daysLabel}
                  </div>
                </div>
              ) : (
                <button
                  type="button"
                  onClick={() => onSelectTab("settings")}
                  className="w-full text-start rounded-md bg-[#D4BE98]/[0.04] hover:bg-[#D4BE98]/[0.08] px-2.5 py-1.5 transition-colors cursor-pointer"
                >
                  <div className="text-xs font-medium text-[#EAE0CC] truncate">
                    {activeAccount.label}
                  </div>
                  <div
                    className={`text-[11px] tabular-nums truncate ${
                      isExpired ? "text-[#D86F5B] font-medium" : "text-[#99896E]"
                    }`}
                  >
                    {daysLabel}
                  </div>
                </button>
              )}
            </div>
          ) : (
            <button
              type="button"
              onClick={() => onSelectTab("settings")}
              className="db-press w-full rounded-lg border border-dashed border-[#E78A4E]/45 bg-[#E78A4E]/10 hover:bg-[#E78A4E]/15 px-3 py-2 text-start cursor-pointer"
            >
              <div className="text-xs font-semibold text-[#E78A4E]">
                {t("sidebar.connectTitle")}
              </div>
              <div className="text-[11px] text-[#D4BE98]/75">
                {t("sidebar.connectHint")}
              </div>
            </button>
          )}
        </div>
      </aside>

      {/* Mobile / Compact Bottom Navigation Bar */}
      <nav
        aria-label={t("nav.primary")}
        className="md:hidden fixed bottom-0 inset-x-0 z-40 flex items-stretch justify-around border-t border-[#D4BE98]/12 bg-[#151518] px-1 pt-1 pb-[max(4px,env(safe-area-inset-bottom))] select-none"
      >
        {MOBILE_NAV_ITEMS.map((item) => {
          const Icon = item.icon;
          const isActive = activeTab === item.id;
          return (
            <button
              key={item.id}
              type="button"
              onClick={() => onSelectTab(item.id)}
              className={`db-press relative flex-1 min-h-[48px] flex flex-col items-center justify-center gap-0.5 rounded-xl px-1 py-1 text-[10px] font-medium ${
                isActive
                  ? "bg-[#E78A4E]/14 text-[#E78A4E]"
                  : "text-[#99896E] active:bg-[#D4BE98]/[0.06]"
              }`}
            >
              {isActive && (
                <span
                  aria-hidden="true"
                  className="db-nav-indicator-x absolute top-0 inset-x-0 mx-auto h-[2px] w-6 rounded-b-full bg-[#E78A4E]"
                />
              )}
              <Icon className="h-[19px] w-[19px]" />
              <span className="leading-tight truncate max-w-full">
                {t(item.shortLabelKey)}
              </span>
              {item.id === "downloads" && downloads.active_count > 0 && (
                <span className="absolute top-1 end-2 h-4 min-w-4 rounded-full bg-[#E78A4E] px-1 text-[10px] font-bold text-[#1B1B1E] flex items-center justify-center tabular-nums">
                  {downloads.active_count}
                </span>
              )}
              {item.id === "cloud" && cloudCount > 0 && !isActive && (
                <span className="absolute top-1 end-2 h-1.5 w-1.5 rounded-full bg-[#D4BE98]/70" />
              )}
              {item.id === "settings" && updateAvailable && (
                <span
                  aria-label={t("nav.updateAvailable")}
                  className="absolute top-1.5 end-3 h-2 w-2 rounded-full bg-[#E78A4E]"
                />
              )}
            </button>
          );
        })}
      </nav>
    </>
  );
});
