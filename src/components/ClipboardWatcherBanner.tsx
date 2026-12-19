import { ClipboardCheck, Download, Globe, Link2, Loader2, Magnet, X } from "lucide-react";
import { useState } from "react";
import type { ClipboardMatch } from "../types";
import { useI18n } from "../lib/i18n";

interface ClipboardWatcherBannerProps {
  match: ClipboardMatch | null;
  onAccept: (match: ClipboardMatch) => Promise<void>;
  onDismiss: () => void;
}

export function ClipboardWatcherBanner({
  match,
  onAccept,
  onDismiss,
}: ClipboardWatcherBannerProps) {
  const { t } = useI18n();
  const [busy, setBusy] = useState(false);

  if (!match) return null;

  const Icon =
    match.kind === "magnet" ? Magnet : match.kind === "hoster" ? Globe : Link2;
  const badgeText =
    match.kind === "magnet"
      ? t("clipboard.magnet")
      : match.kind === "hoster"
      ? t("clipboard.hoster")
      : t("clipboard.direct");

  const handleGo = async () => {
    setBusy(true);
    try {
      await onAccept(match);
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="db-toast-enter fixed bottom-[68px] md:bottom-5 inset-x-3 md:inset-x-auto md:start-5 z-40 md:w-[390px] rounded-2xl border border-indigo-500/40 bg-[#101521] md:bg-[#101521]/95 md:backdrop-blur-md p-3.5 shadow-2xl shadow-black/60">
      <div className="flex items-start gap-3">
        <div className="flex h-9 w-9 shrink-0 items-center justify-center rounded-xl border border-indigo-500/35 bg-indigo-500/15 text-indigo-300">
          <Icon className="h-4 w-4" />
        </div>
        <div className="min-w-0 flex-1 space-y-1">
          <div className="flex items-center gap-1.5 text-[11px] font-semibold text-indigo-300">
            <ClipboardCheck className="h-3.5 w-3.5" />
            <span>{badgeText}</span>
          </div>
          <div dir="auto" className="text-xs font-medium text-white truncate" title={match.url}>
            {match.label}
          </div>
          <div className="flex items-center gap-2 pt-1.5">
            <button
              onClick={handleGo}
              disabled={busy}
              className="db-press inline-flex items-center gap-1.5 rounded-lg bg-emerald-600 hover:bg-emerald-500 px-3 py-1.5 text-[11px] font-semibold text-white disabled:opacity-50 cursor-pointer"
            >
              {busy ? (
                <Loader2 className="h-3 w-3 animate-spin" />
              ) : (
                <Download className="h-3 w-3" />
              )}
              <span>
                {match.kind === "direct" ? t("clipboard.downloadNow") : t("clipboard.sendDownload")}
              </span>
            </button>
            <button
              onClick={onDismiss}
              disabled={busy}
              className="rounded-lg border border-white/[0.08] px-2.5 py-1.5 text-[11px] text-slate-400 hover:text-white hover:bg-white/[0.05] cursor-pointer"
            >
              {t("common.ignore")}
            </button>
          </div>
        </div>
        <button
          onClick={onDismiss}
          disabled={busy}
          className="rounded-lg p-1 text-slate-500 hover:text-white hover:bg-white/[0.06] cursor-pointer"
        >
          <X className="h-3.5 w-3.5" />
        </button>
      </div>
    </div>
  );
}
