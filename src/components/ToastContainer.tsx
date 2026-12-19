import { CheckCircle2, AlertCircle, Info, X } from "lucide-react";
import type { ToastItem } from "../types";

interface ToastContainerProps {
  toasts: ToastItem[];
  onDismiss: (id: string) => void;
}

export function ToastContainer({ toasts, onDismiss }: ToastContainerProps) {
  if (toasts.length === 0) return null;

  return (
    <div
      aria-live="polite"
      className="fixed bottom-[68px] md:bottom-5 inset-x-3 md:inset-x-auto md:end-5 z-50 flex flex-col gap-2 md:max-w-sm md:w-full pointer-events-none"
    >
      {toasts.map((t) => (
        <div
          key={t.id}
          role={t.type === "error" ? "alert" : "status"}
          className={`db-toast-enter pointer-events-auto flex items-start gap-2.5 rounded-xl border px-3.5 py-3 shadow-xl shadow-black/45 md:backdrop-blur-md ${
            t.type === "success"
              ? "border-[#E78A4E]/35 bg-[#0f1d1b] md:bg-[#0f1d1b]/95 text-[#F9DFC9]"
              : t.type === "error"
              ? "border-rose-500/35 bg-[#1f1016] md:bg-[#1f1016]/95 text-rose-100"
              : "border-[#D4BE98]/22 bg-[#121726] md:bg-[#121726]/95 text-[#EAE0CC]"
          }`}
        >
          {t.type === "success" && (
            <CheckCircle2 className="h-4 w-4 text-[#E78A4E] shrink-0 mt-0.5" />
          )}
          {t.type === "error" && (
            <AlertCircle className="h-4 w-4 text-rose-400 shrink-0 mt-0.5" />
          )}
          {t.type === "info" && (
            <Info className="h-4 w-4 text-[#D4BE98] shrink-0 mt-0.5" />
          )}
          <div className="min-w-0 flex-1">
            <div className="text-xs font-semibold leading-snug">{t.title}</div>
            {t.detail && (
              <div className="mt-0.5 text-[11px] opacity-80 break-words leading-snug">
                {t.detail}
              </div>
            )}
          </div>
          <button
            onClick={() => onDismiss(t.id)}
            className="text-slate-400 hover:text-white transition-colors cursor-pointer"
          >
            <X className="h-3.5 w-3.5" />
          </button>
        </div>
      ))}
    </div>
  );
}
