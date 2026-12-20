import { createContext, useContext, useMemo, type ReactNode } from "react";
import type { AppLanguage, AppTheme } from "../types";
import { EN, type TranslationKey } from "./locales/en";
import { AR } from "./locales/ar";
import { ES } from "./locales/es";
import { RU } from "./locales/ru";
import { FR } from "./locales/fr";
import { DE } from "./locales/de";
import { PT } from "./locales/pt";
import { TR } from "./locales/tr";

export type { TranslationKey };

export const LANG_STORAGE_KEY = "debridrelay_lang";
export const THEME_STORAGE_KEY = "debridrelay_theme";

export interface LanguageOption {
  code: AppLanguage;
  badge: string;
  nativeName: string;
  dir: "ltr" | "rtl";
}

export const SUPPORTED_LANGUAGES: LanguageOption[] = [
  { code: "en", badge: "EN", nativeName: "English", dir: "ltr" },
  { code: "ar", badge: "ع", nativeName: "العربية", dir: "rtl" },
  { code: "es", badge: "ES", nativeName: "Español", dir: "ltr" },
  { code: "ru", badge: "RU", nativeName: "Русский", dir: "ltr" },
  { code: "fr", badge: "FR", nativeName: "Français", dir: "ltr" },
  { code: "de", badge: "DE", nativeName: "Deutsch", dir: "ltr" },
  { code: "pt", badge: "PT", nativeName: "Português", dir: "ltr" },
  { code: "tr", badge: "TR", nativeName: "Türkçe", dir: "ltr" },
];

const DICTS: Record<AppLanguage, Record<TranslationKey, string>> = {
  en: EN,
  ar: AR,
  es: ES,
  ru: RU,
  fr: FR,
  de: DE,
  pt: PT,
  tr: TR,
};

let activeLanguage: AppLanguage = "en";

export function normalizeLanguage(raw: string | null | undefined): AppLanguage {
  if (raw && raw in DICTS) {
    return raw as AppLanguage;
  }
  return "en";
}

export function setActiveLanguage(lang: AppLanguage | string | undefined) {
  activeLanguage = normalizeLanguage(lang);
}

export function getActiveLanguage(): AppLanguage {
  return activeLanguage;
}

export function readStoredLanguage(): AppLanguage {
  try {
    const val = localStorage.getItem(LANG_STORAGE_KEY) || localStorage.getItem("debridbox_lang");
    if (val && !localStorage.getItem(LANG_STORAGE_KEY)) {
      localStorage.setItem(LANG_STORAGE_KEY, val);
    }
    return normalizeLanguage(val);
  } catch {
    return "en";
  }
}

export function writeStoredLanguage(lang: AppLanguage) {
  try {
    localStorage.setItem(LANG_STORAGE_KEY, lang);
  } catch {
    // ignore storage quota/privacy restrictions
  }
}

export function writeStoredTheme(theme: AppTheme | string) {
  try {
    localStorage.setItem(THEME_STORAGE_KEY, theme);
  } catch {
    // ignore
  }
}

export interface PluralForms {
  enOne: string;
  enOther: string;
  arZero?: string;
  arOne: string;
  arTwo: string;
  arFew: string;
  arMany: string;
  esOne?: string;
  esOther?: string;
  ruOne?: string;
  ruFew?: string;
  ruMany?: string;
  frOne?: string;
  frOther?: string;
  deOne?: string;
  deOther?: string;
  ptOne?: string;
  ptOther?: string;
  trOther?: string;
}

/** Proper plural formatter across English, Arabic (4-form), Russian (3-form Slavic), ES, FR, DE, PT, and TR. */
export function formatPlural(
  lang: AppLanguage,
  count: number,
  forms: PluralForms
): string {
  const n = Math.abs(Math.trunc(count));
  const sub = (tpl: string) => tpl.replace(/\{n\}/g, String(count));

  switch (lang) {
    case "ar": {
      if (n === 0 && forms.arZero) return sub(forms.arZero);
      if (n === 1) return sub(forms.arOne);
      if (n === 2) return sub(forms.arTwo);
      const mod100 = n % 100;
      if (mod100 >= 3 && mod100 <= 10) return sub(forms.arFew);
      return sub(forms.arMany);
    }
    case "ru": {
      if (forms.ruOne && forms.ruFew && forms.ruMany) {
        const mod10 = n % 10;
        const mod100 = n % 100;
        if (mod10 === 1 && mod100 !== 11) return sub(forms.ruOne);
        if (mod10 >= 2 && mod10 <= 4 && (mod100 < 12 || mod100 > 14)) return sub(forms.ruFew);
        return sub(forms.ruMany);
      }
      break;
    }
    case "es":
      if (forms.esOne && forms.esOther) return sub(n === 1 ? forms.esOne : forms.esOther);
      break;
    case "fr":
      if (forms.frOne && forms.frOther) return sub(n <= 1 ? forms.frOne : forms.frOther);
      break;
    case "de":
      if (forms.deOne && forms.deOther) return sub(n === 1 ? forms.deOne : forms.deOther);
      break;
    case "pt":
      if (forms.ptOne && forms.ptOther) return sub(n === 1 ? forms.ptOne : forms.ptOther);
      break;
    case "tr":
      if (forms.trOther) return sub(forms.trOther);
      break;
    default:
      break;
  }
  return sub(n === 1 ? forms.enOne : forms.enOther);
}

export function translate(
  lang: AppLanguage,
  key: TranslationKey,
  params?: Record<string, string | number>
): string {
  const dict = DICTS[lang] ?? EN;
  let text: string = dict[key] ?? EN[key];
  if (params) {
    for (const [k, v] of Object.entries(params)) {
      text = text.replace(new RegExp(`\\{${k}\\}`, "g"), String(v));
    }
  }
  return text;
}

export function translateCategory(lang: AppLanguage, raw: string): string {
  switch (raw.toLowerCase()) {
    case "movies":
    case "movie":
      return translate(lang, "search.cat.movies");
    case "tv":
    case "series":
      return translate(lang, "search.cat.tv");
    case "anime":
      return translate(lang, "search.cat.anime");
    case "games":
    case "game":
      return translate(lang, "search.cat.games");
    case "software":
    case "apps":
      return translate(lang, "search.cat.software");
    case "music":
    case "audio":
      return translate(lang, "search.cat.music");
    case "books":
    case "ebook":
      return translate(lang, "search.cat.books");
    case "all":
      return translate(lang, "search.cat.all");
    default:
      return raw;
  }
}

export function translateSubLang(lang: AppLanguage, code: string, fallback: string): string {
  const key = `sublang.${code}` as TranslationKey;
  if (key in EN) return translate(lang, key);
  return fallback;
}

export const COUNT_FILES: PluralForms = {
  enOne: "{n} file",
  enOther: "{n} files",
  arOne: "ملف واحد",
  arTwo: "ملفان",
  arFew: "{n} ملفات",
  arMany: "{n} ملفاً",
  esOne: "{n} archivo",
  esOther: "{n} archivos",
  ruOne: "{n} файл",
  ruFew: "{n} файла",
  ruMany: "{n} файлов",
  frOne: "{n} fichier",
  frOther: "{n} fichiers",
  deOne: "{n} Datei",
  deOther: "{n} Dateien",
  ptOne: "{n} arquivo",
  ptOther: "{n} arquivos",
  trOther: "{n} dosya",
};

export const COUNT_RESULTS: PluralForms = {
  enOne: "{n} result",
  enOther: "{n} results",
  arZero: "0 نتائج",
  arOne: "نتيجة واحدة",
  arTwo: "نتيجتان",
  arFew: "{n} نتائج",
  arMany: "{n} نتيجة",
  esOne: "{n} resultado",
  esOther: "{n} resultados",
  ruOne: "{n} результат",
  ruFew: "{n} результата",
  ruMany: "{n} результатов",
  frOne: "{n} résultat",
  frOther: "{n} résultats",
  deOne: "{n} Ergebnis",
  deOther: "{n} Ergebnisse",
  ptOne: "{n} resultado",
  ptOther: "{n} resultados",
  trOther: "{n} sonuç",
};

export const COUNT_ITEMS: PluralForms = {
  enOne: "{n} item",
  enOther: "{n} items",
  arOne: "عنصر واحد",
  arTwo: "عنصران",
  arFew: "{n} عناصر",
  arMany: "{n} عنصراً",
  esOne: "{n} elemento",
  esOther: "{n} elementos",
  ruOne: "{n} элемент",
  ruFew: "{n} элемента",
  ruMany: "{n} элементов",
  frOne: "{n} élément",
  frOther: "{n} éléments",
  deOne: "{n} Element",
  deOther: "{n} Elemente",
  ptOne: "{n} item",
  ptOther: "{n} itens",
  trOther: "{n} öğe",
};

export const COUNT_SEEDS: PluralForms = {
  enOne: "{n} seed",
  enOther: "{n} seeds",
  arZero: "0 بذور",
  arOne: "بذرة واحدة",
  arTwo: "بذرتان",
  arFew: "{n} بذور",
  arMany: "{n} بذرة",
  esOne: "{n} semilla",
  esOther: "{n} semillas",
  ruOne: "{n} сид",
  ruFew: "{n} сида",
  ruMany: "{n} сидов",
  frOne: "{n} seed",
  frOther: "{n} seeds",
  deOne: "{n} Seed",
  deOther: "{n} Seeds",
  ptOne: "{n} seed",
  ptOther: "{n} seeds",
  trOther: "{n} kaynak",
};

export const COUNT_DOWNLOADS: PluralForms = {
  enOne: "{n} download",
  enOther: "{n} downloads",
  arOne: "تنزيل واحد",
  arTwo: "تنزيلان",
  arFew: "{n} تنزيلات",
  arMany: "{n} تنزيلاً",
  esOne: "{n} descarga",
  esOther: "{n} descargas",
  ruOne: "{n} загрузка",
  ruFew: "{n} загрузки",
  ruMany: "{n} загрузок",
  frOne: "{n} téléchargement",
  frOther: "{n} téléchargements",
  deOne: "{n} Download",
  deOther: "{n} Downloads",
  ptOne: "{n} download",
  ptOther: "{n} downloads",
  trOther: "{n} indirme",
};

export const COUNT_MATCHES: PluralForms = {
  enOne: "{n} new match",
  enOther: "{n} new matches",
  arOne: "مطابقة جديدة واحدة",
  arTwo: "مطابقتان جديدتان",
  arFew: "{n} مطابقات جديدة",
  arMany: "{n} مطابقة جديدة",
  esOne: "{n} coincidencia nueva",
  esOther: "{n} coincidencias nuevas",
  ruOne: "{n} новое совпадение",
  ruFew: "{n} новых совпадения",
  ruMany: "{n} новых совпадений",
  frOne: "{n} nouveau résultat",
  frOther: "{n} nouveaux résultats",
  deOne: "{n} neuer Treffer",
  deOther: "{n} neue Treffer",
  ptOne: "{n} nova correspondência",
  ptOther: "{n} novas correspondências",
  trOther: "{n} yeni eşleşme",
};

export const COUNT_SUBTITLES: PluralForms = {
  enOne: "{n} subtitle",
  enOther: "{n} subtitles",
  arOne: "ترجمة واحدة",
  arTwo: "ترجمتان",
  arFew: "{n} ترجمات",
  arMany: "{n} ترجمة",
  esOne: "{n} subtítulo",
  esOther: "{n} subtítulos",
  ruOne: "{n} субтитр",
  ruFew: "{n} субтитра",
  ruMany: "{n} субтитров",
  frOne: "{n} sous-titre",
  frOther: "{n} sous-titres",
  deOne: "{n} Untertitel",
  deOther: "{n} Untertitel",
  ptOne: "{n} legenda",
  ptOther: "{n} legendas",
  trOther: "{n} altyazı",
};

interface I18nContextValue {
  lang: AppLanguage;
  dir: "ltr" | "rtl";
  isRtl: boolean;
  t: (key: TranslationKey, params?: Record<string, string | number>) => string;
}

const I18nContext = createContext<I18nContextValue>({
  lang: "en",
  dir: "ltr",
  isRtl: false,
  t: (key, params) => translate("en", key, params),
});

export function I18nProvider({
  lang,
  children,
}: {
  lang: AppLanguage;
  children: ReactNode;
}) {
  setActiveLanguage(lang);
  const value = useMemo<I18nContextValue>(
    () => ({
      lang,
      dir: lang === "ar" ? "rtl" : "ltr",
      isRtl: lang === "ar",
      t: (key, params) => translate(lang, key, params),
    }),
    [lang]
  );
  return <I18nContext.Provider value={value}>{children}</I18nContext.Provider>;
}

export function useI18n(): I18nContextValue {
  return useContext(I18nContext);
}
