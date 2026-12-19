import { Moon, Power, X } from "lucide-react";
import { useI18n } from "../lib/i18n";

interface PowerActionBannerProps {
  action: "sleep" | "shutdown" | null;
  secondsLeft: number;
  onCancel: () => void;
  onExecuteNow: () => void;
}

export function PowerActionBanner({
  action,
  secondsLeft,
  onCancel,
  onExecuteNow,
}: PowerActionBannerProps) {
  const { t } = useI18n();
  if (!action) return null;

  const isShutdown = action === "shutdown";

  return (
    <div className="fixed inset-x-0 top-4 z-50 flex justify-center px-4 pointer-events-none">
      <div className="db-banner-enter pointer-events-auto flex flex-wrap items-center gap-3 rounded-2xl border border-amber-500/50 bg-[#101521]/95 backdrop-blur-md px-5 py-3 shadow-2xl shadow-black/70">
        <div className="flex h-8 w-8 items-center justify-center rounded-xl bg-amber-500/20 text-amber-300">
          {isShutdown ? <Power className="h-4 w-4" /> : <Moon className="h-4 w-4" />}
        </div>
        <div className="text-xs">
          <div className="font-semibold text-white">
            {isShutdown ? t("power.shutdownIn") : t("power.sleepIn")}{" "}
            <span dir="ltr" className="font-mono text-amber-300">
              {secondsLeft}
              {t("power.secondsShort")}
            </span>
          </div>
          <div className="text-[11px] text-slate-400">{t("power.cancelHint")}</div>
        </div>
        <div className="flex items-center gap-2 ms-2">
          <button
            onClick={onExecuteNow}
            className="rounded-lg border border-amber-500/40 bg-amber-500/15 hover:bg-amber-500/25 px-3 py-1.5 text-xs font-medium text-amber-200 cursor-pointer"
          >
            {isShutdown ? t("power.shutdownNow") : t("power.sleepNow")}
          </button>
          <button
            onClick={onCancel}
            className="db-press inline-flex items-center gap-1 rounded-lg bg-rose-600 hover:bg-rose-500 px-3.5 py-1.5 text-xs font-semibold text-white cursor-pointer"
          >
            <X className="h-3.5 w-3.5" />
            <span>{t("common.cancel")}</span>
          </button>
        </div>
      </div>
    </div>
  );
}
