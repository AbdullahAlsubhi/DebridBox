import { useEffect, useState } from "react";
import logoUrl from "../assets/logo.png";
import logoLoadingUrl from "../assets/logo-loading.webp";
import { getActiveLanguage, translate } from "../lib/i18n";

function usePrefersReducedMotion(): boolean {
  const [reduced, setReduced] = useState(() => {
    if (typeof window === "undefined" || !window.matchMedia) return false;
    return window.matchMedia("(prefers-reduced-motion: reduce)").matches;
  });

  useEffect(() => {
    if (typeof window === "undefined" || !window.matchMedia) return;
    const mq = window.matchMedia("(prefers-reduced-motion: reduce)");
    const onChange = (e: MediaQueryListEvent) => setReduced(e.matches);
    mq.addEventListener("change", onChange);
    return () => mq.removeEventListener("change", onChange);
  }, []);

  return reduced;
}

interface BrandMarkProps {
  size?: number;
  className?: string;
  alt?: string;
}

export function BrandMark({ size = 28, className = "", alt = "DebridRelay" }: BrandMarkProps) {
  return (
    <img
      src={logoUrl}
      width={size}
      height={size}
      alt={alt}
      draggable={false}
      decoding="async"
      className={`shrink-0 select-none object-contain ${className}`}
      style={{ width: size, height: size }}
    />
  );
}

interface BrandLoaderProps {
  size?: number;
  label?: string;
  className?: string;
}

export function BrandLoader({ size = 48, label, className = "" }: BrandLoaderProps) {
  const reducedMotion = usePrefersReducedMotion();

  return (
    <div
      role="status"
      aria-live="polite"
      className={`flex flex-col items-center justify-center gap-3 text-[#99896E] ${className}`}
    >
      <img
        src={reducedMotion ? logoUrl : logoLoadingUrl}
        width={size}
        height={size}
        alt={label ? "" : translate(getActiveLanguage(), "app.loading")}
        aria-hidden={Boolean(label)}
        draggable={false}
        className={`shrink-0 select-none object-contain ${
          reducedMotion ? "db-loader-breathe" : ""
        }`}
        style={{ width: size, height: size }}
      />
      {label && <span className="text-xs font-medium text-[#99896E]">{label}</span>}
    </div>
  );
}
