import type { AppTheme } from "../types";

export interface ThemePreset {
  id: AppTheme;
  name: string;
  isDefault?: boolean;
  bg: string;
  surface: string;
  fg: string;
  accent: string;
  isPureBlack?: boolean;
}

export const THEME_PRESETS: ThemePreset[] = [
  {
    id: "dark",
    name: "Matte Graphite",
    isDefault: true,
    bg: "#1B1B1E",
    surface: "#222226",
    fg: "#EAE0CC",
    accent: "#E78A4E",
  },
  {
    id: "oled",
    name: "True OLED Black",
    bg: "#000000",
    surface: "#09090B",
    fg: "#EAE0CC",
    accent: "#E78A4E",
    isPureBlack: true,
  },
  {
    id: "catppuccin",
    name: "Catppuccin",
    bg: "#1E1E2E",
    surface: "#27273A",
    fg: "#CDD6F4",
    accent: "#CBA6F7",
  },
  {
    id: "dracula",
    name: "Dracula",
    bg: "#282A36",
    surface: "#313444",
    fg: "#F8F8F2",
    accent: "#BD93F9",
  },
  {
    id: "everforest",
    name: "Everforest",
    bg: "#272E33",
    surface: "#313B41",
    fg: "#D3C6AA",
    accent: "#A7C080",
  },
  {
    id: "gruvbox",
    name: "Gruvbox Material",
    bg: "#282828",
    surface: "#32302F",
    fg: "#D4BE98",
    accent: "#D8A657",
  },
  {
    id: "monokai",
    name: "Monokai",
    bg: "#272822",
    surface: "#32332B",
    fg: "#F8F8F2",
    accent: "#A6E22E",
  },
  {
    id: "nord",
    name: "Nord",
    bg: "#2E3440",
    surface: "#3B4252",
    fg: "#ECEFF4",
    accent: "#88C0D0",
  },
  {
    id: "onedark",
    name: "One Dark Pro",
    bg: "#282C34",
    surface: "#313640",
    fg: "#ABB2BF",
    accent: "#61AFEF",
  },
  {
    id: "tokyonight",
    name: "Tokyo Night",
    bg: "#1A1B26",
    surface: "#24283B",
    fg: "#C0CAF5",
    accent: "#7AA2F7",
  },
  {
    id: "solarized",
    name: "Solarized Dark",
    bg: "#002B36",
    surface: "#073642",
    fg: "#EEE8D5",
    accent: "#2AA198",
  },
  {
    id: "vesper",
    name: "Vesper",
    bg: "#101010",
    surface: "#181818",
    fg: "#F4F4F4",
    accent: "#FFC799",
    isPureBlack: true,
  },
];

const VALID_THEMES = new Set<string>(THEME_PRESETS.map((p) => p.id));

export function normalizeTheme(raw: string | null | undefined): AppTheme {
  if (raw && VALID_THEMES.has(raw)) {
    return raw as AppTheme;
  }
  return "dark";
}

export function getThemePreset(theme: AppTheme | string | null | undefined): ThemePreset {
  const id = normalizeTheme(theme);
  return THEME_PRESETS.find((p) => p.id === id) ?? THEME_PRESETS[0];
}

export function applyThemeToDocument(theme: AppTheme | string | null | undefined, animate = false) {
  const preset = getThemePreset(theme);
  const root = document.documentElement;
  if (animate) {
    root.classList.add("db-theme-switching");
  }
  if (preset.id === "dark") {
    root.removeAttribute("data-theme");
  } else {
    root.setAttribute("data-theme", preset.id);
  }
  root.style.setProperty("--splash-bg", preset.bg);
  root.style.setProperty("--splash-accent", preset.accent);

  const meta = document.querySelector('meta[name="theme-color"]');
  if (meta) {
    meta.setAttribute("content", preset.bg);
  }
  try {
    localStorage.setItem("debridrelay_theme", preset.id);
  } catch {
    // ignore
  }
  if (animate) {
    window.setTimeout(() => root.classList.remove("db-theme-switching"), 220);
  }
}
