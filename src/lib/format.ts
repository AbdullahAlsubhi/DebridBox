import type {
  AppLanguage,
  ClipboardMatch,
  DebridProviderKind,
  SpeedUnit,
  UserAccountInfo,
} from "../types";
import { formatPlural, getActiveLanguage, translate } from "./i18n";

let activeSpeedUnit: SpeedUnit = "mbps";

export function setSpeedUnit(unit: SpeedUnit | string | undefined) {
  activeSpeedUnit = unit === "mbs" ? "mbs" : "mbps";
}

export function getSpeedUnit(): SpeedUnit {
  return activeSpeedUnit;
}

export function formatBytes(bytes: number | null | undefined): string {
  if (!bytes || bytes <= 0 || !Number.isFinite(bytes)) return "0 B";
  const units = ["B", "KB", "MB", "GB", "TB"];
  let value = bytes;
  let unitIdx = 0;
  while (value >= 1024 && unitIdx < units.length - 1) {
    value /= 1024;
    unitIdx++;
  }
  const decimals = unitIdx === 0 ? 0 : value >= 100 ? 0 : value >= 10 ? 1 : 2;
  return `${value.toFixed(decimals)} ${units[unitIdx]}`;
}

export function formatSpeed(
  bytesPerSec: number | null | undefined,
  unitOverride?: SpeedUnit
): string {
  const unit = unitOverride ?? activeSpeedUnit;
  if (!bytesPerSec || bytesPerSec <= 0 || !Number.isFinite(bytesPerSec)) {
    return unit === "mbs" ? "0 B/s" : "0 Mbps";
  }

  if (unit === "mbs") {
    return `${formatBytes(bytesPerSec)}/s`;
  }

  // Standard networking Megabits per second (SI base 1000: 1 Mbps = 1,000,000 bits/s)
  const bitsPerSec = bytesPerSec * 8;
  const units = ["bps", "Kbps", "Mbps", "Gbps"];
  let value = bitsPerSec;
  let unitIdx = 0;
  while (value >= 1000 && unitIdx < units.length - 1) {
    value /= 1000;
    unitIdx++;
  }
  const decimals = unitIdx === 0 ? 0 : value >= 100 ? 0 : value >= 10 ? 1 : 2;
  return `${value.toFixed(decimals)} ${units[unitIdx]}`;
}

const ETA_UNITS: Record<AppLanguage, { h: string; m: string; s: string }> = {
  en: { h: "h", m: "m", s: "s" },
  ar: { h: "س", m: "د", s: "ث" },
  es: { h: "h", m: "m", s: "s" },
  ru: { h: "ч", m: "м", s: "с" },
  fr: { h: "h", m: "min", s: "s" },
  de: { h: "h", m: "m", s: "s" },
  pt: { h: "h", m: "m", s: "s" },
  tr: { h: "sa", m: "dk", s: "sn" },
};

export function formatEta(seconds: number | null | undefined): string {
  const lang = getActiveLanguage();
  if (seconds == null || !Number.isFinite(seconds) || seconds < 0) return "—";
  if (seconds === 0) return translate(lang, "common.done");
  const hrs = Math.floor(seconds / 3600);
  const mins = Math.floor((seconds % 3600) / 60);
  const secs = Math.floor(seconds % 60);
  const u = ETA_UNITS[lang] ?? ETA_UNITS.en;
  if (hrs > 0) return `${hrs}${u.h} ${mins}${u.m}`;
  if (mins > 0) return `${mins}${u.m} ${secs}${u.s}`;
  return `${secs}${u.s}`;
}

const REL_TEXT: Record<
  AppLanguage,
  { now: string; m: string; h: string; d: string; mo: string; locale: string }
> = {
  en: { now: "just now", m: "{n}m ago", h: "{n}h ago", d: "{n}d ago", mo: "{n}mo ago", locale: "en-US" },
  ar: { now: "الآن", m: "منذ {n} د", h: "منذ {n} س", d: "منذ {n} ي", mo: "منذ {n} ش", locale: "ar-EG-u-nu-latn" },
  es: { now: "ahora", m: "hace {n}m", h: "hace {n}h", d: "hace {n}d", mo: "hace {n}m", locale: "es-ES" },
  ru: { now: "только что", m: "{n} м назад", h: "{n} ч назад", d: "{n} д назад", mo: "{n} мес назад", locale: "ru-RU" },
  fr: { now: "à l'instant", m: "il y a {n}m", h: "il y a {n}h", d: "il y a {n}j", mo: "il y a {n} mois", locale: "fr-FR" },
  de: { now: "gerade eben", m: "vor {n}m", h: "vor {n}h", d: "vor {n}T", mo: "vor {n} Mon.", locale: "de-DE" },
  pt: { now: "agora", m: "há {n}m", h: "há {n}h", d: "há {n}d", mo: "há {n} meses", locale: "pt-BR" },
  tr: { now: "şimdi", m: "{n}dk önce", h: "{n}sa önce", d: "{n}g önce", mo: "{n}ay önce", locale: "tr-TR" },
};

export function formatRelativeDate(iso: string | null | undefined): string {
  const lang = getActiveLanguage();
  if (!iso) return "—";
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return "—";
  const r = REL_TEXT[lang] ?? REL_TEXT.en;
  const diffSec = Math.floor((Date.now() - d.getTime()) / 1000);
  if (diffSec < 60) return r.now;
  if (diffSec < 3600) {
    return r.m.replace("{n}", String(Math.floor(diffSec / 60)));
  }
  if (diffSec < 86400) {
    return r.h.replace("{n}", String(Math.floor(diffSec / 3600)));
  }
  const days = Math.floor(diffSec / 86400);
  if (days < 30) return r.d.replace("{n}", String(days));
  if (days < 365) {
    return r.mo.replace("{n}", String(Math.floor(days / 30)));
  }
  return d.toLocaleDateString(r.locale);
}

export function formatCompletedAtShort(iso: string | null | undefined): string {
  if (!iso) return "";
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return "";
  const lang = getActiveLanguage();
  const locale = (REL_TEXT[lang] ?? REL_TEXT.en).locale;
  const now = new Date();
  const sameYear = d.getFullYear() === now.getFullYear();
  const sameDay =
    sameYear && d.getMonth() === now.getMonth() && d.getDate() === now.getDate();

  if (sameDay) {
    return d.toLocaleTimeString(locale, { hour: "numeric", minute: "2-digit" });
  }
  if (sameYear) {
    return d.toLocaleString(locale, {
      month: "short",
      day: "numeric",
      hour: "numeric",
      minute: "2-digit",
    });
  }
  return d.toLocaleString(locale, {
    year: "numeric",
    month: "short",
    day: "numeric",
    hour: "numeric",
    minute: "2-digit",
  });
}

export function formatCompletedAtFull(iso: string | null | undefined): string {
  if (!iso) return "";
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return "";
  const lang = getActiveLanguage();
  const locale = (REL_TEXT[lang] ?? REL_TEXT.en).locale;
  return d.toLocaleString(locale, {
    year: "numeric",
    month: "short",
    day: "numeric",
    hour: "numeric",
    minute: "2-digit",
    second: "2-digit",
  });
}

export function isTorrentJunkFile(name: string, size: number): boolean {
  const lower = (name || "").trim().toLowerCase();
  const base = lower.split(/[\\/]/).pop() || lower;
  const ext = base.includes(".") ? base.split(".").pop() || "" : "";

  // Never skip verification / checksum / hash / parity files
  if (
    [
      "md5",
      "sfv",
      "sha1",
      "sha256",
      "sha512",
      "sha3",
      "b2sum",
      "blake2",
      "blake3",
      "crc",
      "crc32",
      "par",
      "par2",
      "sig",
      "asc",
      "cksum",
    ].includes(ext)
  ) {
    return false;
  }

  // Protect checksum manifests even if saved as .txt or inside an MD5/checksums subfolder
  if (
    base.includes("checksum") ||
    base.includes("md5sum") ||
    base.includes("sha1sum") ||
    base.includes("sha256sum") ||
    base.includes("sha512sum") ||
    base.includes("b2sum") ||
    lower.includes("/md5/") ||
    lower.includes("\\md5\\") ||
    lower.startsWith("md5/") ||
    lower.startsWith("md5\\") ||
    lower.includes("/checksums/") ||
    lower.includes("\\checksums\\")
  ) {
    return false;
  }

  // Explicit tracker decoy executables / promo info files (never match movie tags like [YTS.MX].mp4)
  if (
    base.includes("rarbg_do_not_mirror") ||
    base.startsWith("yifystatus") ||
    base.startsWith("www.yts.") ||
    base === "readme.txt"
  ) {
    return true;
  }

  if (["txt", "nfo", "url", "lnk", "website", "html", "htm", "torrent"].includes(ext)) {
    return true;
  }

  if (
    ["jpg", "jpeg", "png", "gif", "bmp", "webp"].includes(ext) &&
    size < 5 * 1024 * 1024
  ) {
    return true;
  }

  if (
    ["mkv", "mp4", "avi", "mov", "m4v", "wmv", "ts"].includes(ext) &&
    (base.includes("sample.") ||
      base.startsWith("sample") ||
      lower.includes("/sample/") ||
      lower.includes("\\sample\\")) &&
    size < 150 * 1024 * 1024
  ) {
    return true;
  }

  return false;
}

/** Sanitizes a torrent/pack title into a safe Windows/Linux/macOS folder name. */
export function sanitizeFolderName(raw: string): string {
  const cleaned = (raw || "")
    .replace(/[<>:"/\\|?*\x00-\x1f]/g, " ")
    .replace(/\s+/g, " ")
    .replace(/[. ]+$/g, "")
    .trim();
  return cleaned.slice(0, 120) || "DebridRelay Pack";
}

/** Joins a base directory and child folder cleanly using the existing separator. */
export function joinFolderPath(baseDir: string, folderName: string): string {
  const base = (baseDir || "").trim().replace(/[\\/]+$/, "");
  const cleanChild = sanitizeFolderName(folderName);
  if (!base) return cleanChild;
  const sep = base.includes("\\") ? "\\" : "/";
  // Avoid double-nesting if the user already selected a folder with the same name
  const lastSeg = base.split(/[\\/]/).pop()?.toLowerCase() ?? "";
  if (lastSeg === cleanChild.toLowerCase()) {
    return base;
  }
  return `${base}${sep}${cleanChild}`;
}

const KNOWN_DEBRID_HOSTERS = [
  "1fichier.com",
  "rapidgator.net",
  "rg.to",
  "mega.nz",
  "mediafire.com",
  "nitroflare.com",
  "turbobit.net",
  "katfile.com",
  "ddownload.com",
  "pixeldrain.com",
  "gofile.io",
  "krakenfiles.com",
  "buzzheavier.com",
  "fuckingfast.co",
  "datanodes.to",
  "uploadgig.com",
  "alfafile.net",
  "filefactory.com",
  "hitfile.net",
  "mexa.sh",
];

const DIRECT_DOWNLOAD_EXT_RE =
  /\.(mkv|mp4|avi|mov|m4v|zip|rar|7z|tar|gz|iso|img|exe|msi|bin|flac|mp3|epub|pdf|apk)(\?.*)?$/i;

/** Detects a magnet URI, supported Debrid hoster link, or direct downloadable file URL from clipboard text. */
export function detectClipboardLink(raw: string | null | undefined): ClipboardMatch | null {
  if (!raw) return null;
  const text = raw.trim();
  if (!text || text.length > 3500 || /\r|\n/.test(text)) return null;

  if (/^magnet:\?xt=urn:btih:[a-zA-Z0-9]{32,40}/i.test(text)) {
    let label = "Magnet Link";
    try {
      const dnMatch = text.match(/[?&]dn=([^&]+)/i);
      if (dnMatch?.[1]) {
        label = decodeURIComponent(dnMatch[1].replace(/\+/g, " "));
      }
    } catch {
      // keep fallback label
    }
    return { kind: "magnet", url: text, label };
  }

  if (!/^https?:\/\/\S+$/i.test(text)) return null;
  try {
    const parsed = new URL(text);
    const host = parsed.hostname.toLowerCase().replace(/^www\./, "");
    if (KNOWN_DEBRID_HOSTERS.some((h) => host === h || host.endsWith(`.${h}`))) {
      const seg = parsed.pathname.split("/").filter(Boolean).pop() || host;
      return {
        kind: "hoster",
        url: text,
        label: `${host} • ${decodeURIComponent(seg)}`,
      };
    }
    if (DIRECT_DOWNLOAD_EXT_RE.test(parsed.pathname)) {
      const seg = parsed.pathname.split("/").filter(Boolean).pop() || parsed.hostname;
      return {
        kind: "direct",
        url: text,
        label: decodeURIComponent(seg),
      };
    }
  } catch {
    return null;
  }

  return null;
}

export function providerDisplayName(kind: DebridProviderKind): string {
  switch (kind) {
    case "tor_box":
      return "TorBox";
    case "real_debrid":
      return "Real-Debrid";
    case "all_debrid":
      return "AllDebrid";
    case "premiumize":
      return "Premiumize";
  }
}

export function providerAccent(_kind: DebridProviderKind): string {
  return "text-[#D4BE98] bg-[#D4BE98]/10 border-[#D4BE98]/25";
}

const SUB_TEXT: Record<
  AppLanguage,
  { checking: string; expired: string; today: string; lifetime: string; free: string }
> = {
  en: { checking: "Checking plan…", expired: "Expired", today: "Expires today", lifetime: "Lifetime", free: "Free plan" },
  ar: { checking: "جارٍ التحقق من الخطة…", expired: "منتهي الصلاحية", today: "ينتهي اليوم", lifetime: "مدى الحياة", free: "خطة مجانية" },
  es: { checking: "Comprobando plan…", expired: "Expirado", today: "Expira hoy", lifetime: "De por vida", free: "Plan gratuito" },
  ru: { checking: "Проверка тарифа…", expired: "Истёк", today: "Истекает сегодня", lifetime: "Навсегда", free: "Бесплатный план" },
  fr: { checking: "Vérification du forfait…", expired: "Expiré", today: "Expire aujourd'hui", lifetime: "À vie", free: "Forfait gratuit" },
  de: { checking: "Tarif wird geprüft…", expired: "Abgelaufen", today: "Läuft heute ab", lifetime: "Lebenslang", free: "Kostenloser Tarif" },
  pt: { checking: "Verificando plano…", expired: "Expirado", today: "Expira hoje", lifetime: "Vitalício", free: "Plano gratuito" },
  tr: { checking: "Plan kontrol ediliyor…", expired: "Süresi doldu", today: "Bugün sona eriyor", lifetime: "Ömür boyu", free: "Ücretsiz plan" },
};

export function formatSubscriptionDays(info: UserAccountInfo | null | undefined): string {
  const lang = getActiveLanguage();
  const s = SUB_TEXT[lang] ?? SUB_TEXT.en;
  if (!info) return s.checking;
  if (info.expires_at) {
    const expMs = new Date(info.expires_at).getTime();
    if (!Number.isNaN(expMs)) {
      const diffMs = expMs - Date.now();
      if (diffMs <= 0) return s.expired;
      const days = Math.ceil(diffMs / 86_400_000);
      if (days <= 0) return s.today;
      if (days > 3650) return s.lifetime;
      return formatPlural(lang, days, {
        enOne: "1 day left",
        enOther: "{n} days left",
        arOne: "متبقي يوم واحد",
        arTwo: "متبقي يومان",
        arFew: "متبقي {n} أيام",
        arMany: "متبقي {n} يوماً",
        esOne: "1 día restante",
        esOther: "{n} días restantes",
        ruOne: "Остался {n} день",
        ruFew: "Осталось {n} дня",
        ruMany: "Осталось {n} дней",
        frOne: "1 jour restant",
        frOther: "{n} jours restants",
        deOne: "Noch 1 Tag",
        deOther: "Noch {n} Tage",
        ptOne: "1 dia restante",
        ptOther: "{n} dias restantes",
        trOther: "{n} gün kaldı",
      });
    }
  }
  return info.plan_name || (info.is_premium ? translate(lang, "common.active") : s.free);
}

export function fileToBase64(file: File): Promise<string> {
  return new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => {
      const result = String(reader.result || "");
      const comma = result.indexOf(",");
      resolve(comma >= 0 ? result.slice(comma + 1) : result);
    };
    reader.onerror = () => reject(reader.error || new Error("Failed to read file"));
    reader.readAsDataURL(file);
  });
}
