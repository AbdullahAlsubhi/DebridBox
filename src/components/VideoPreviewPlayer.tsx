import { useEffect, useState } from "react";
import { AlertCircle, ExternalLink, Film, X } from "lucide-react";
import { api } from "../lib/api";
import { useI18n } from "../lib/i18n";

export interface VideoPreviewTarget {
  url: string;
  title: string;
}

interface VideoPreviewPlayerProps {
  target: VideoPreviewTarget | null;
  onClose: () => void;
  onNotify: (type: "success" | "error" | "info", title: string, detail?: string) => void;
}

export function VideoPreviewPlayer({
  target,
  onClose,
  onNotify,
}: VideoPreviewPlayerProps) {
  const { t } = useI18n();
  const [failed, setFailed] = useState(false);

  useEffect(() => {
    setFailed(false);
  }, [target?.url]);

  if (!target) return null;

  const openExternal = async () => {
    try {
      const player = await api.streamUrl(target.url, null, target.title);
      onNotify("info", t("toast.openingIn", { player }), target.title);
      onClose();
    } catch (err) {
      onNotify("error", t("toast.openExternalFailed"), String(err));
    }
  };

  return (
    <div className="db-toast-enter fixed bottom-[68px] md:bottom-4 inset-x-2 sm:inset-x-auto sm:end-4 sm:w-[420px] z-[60] rounded-2xl border border-[#D4BE98]/22 bg-[#151518] shadow-2xl overflow-hidden">
      <div className="flex items-center justify-between gap-2 px-3 py-2 border-b border-[#D4BE98]/12 bg-[#18181B]">
        <div className="flex items-center gap-1.5 min-w-0">
          <Film className="h-3.5 w-3.5 text-[#E78A4E] shrink-0" />
          <span dir="auto" className="text-[11px] font-medium text-[#EAE0CC] truncate" title={target.title}>
            {target.title}
          </span>
        </div>
        <div className="flex items-center gap-1 shrink-0">
          <button
            type="button"
            onClick={openExternal}
            title={t("preview.openExternalTitle")}
            className="inline-flex items-center gap-1 rounded-md border border-[#D4BE98]/18 bg-[#D4BE98]/[0.05] hover:bg-[#D4BE98]/[0.12] px-2 py-1 text-[10px] font-medium text-[#D4BE98] cursor-pointer"
          >
            <ExternalLink className="h-3 w-3" />
            <span dir="ltr">MPV / VLC</span>
          </button>
          <button
            type="button"
            onClick={onClose}
            aria-label={t("preview.closeAria")}
            className="rounded-md p-1 text-[#99896E] hover:text-[#EAE0CC] hover:bg-[#D4BE98]/10 cursor-pointer"
          >
            <X className="h-3.5 w-3.5" />
          </button>
        </div>
      </div>

      {failed ? (
        <div className="p-5 text-center space-y-2.5 bg-[#1B1B1E]">
          <AlertCircle className="h-6 w-6 text-[#D86F5B] mx-auto" />
          <div className="text-xs font-medium text-[#EAE0CC]">{t("preview.unsupported")}</div>
          <p className="text-[11px] text-[#99896E]">{t("preview.unsupportedHint")}</p>
          <button
            type="button"
            onClick={openExternal}
            className="db-press inline-flex items-center gap-1.5 rounded-lg bg-[#E78A4E] hover:bg-[#F09B63] px-3.5 py-1.5 text-xs font-semibold text-[#1B1B1E] cursor-pointer"
          >
            <ExternalLink className="h-3.5 w-3.5" />
            <span>{t("preview.openInExternal")}</span>
          </button>
        </div>
      ) : (
        <video
          key={target.url}
          src={target.url}
          controls
          autoPlay
          playsInline
          onError={() => setFailed(true)}
          className="w-full max-h-[260px] bg-black block"
        />
      )}
    </div>
  );
}
