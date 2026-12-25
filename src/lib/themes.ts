import type { AppTheme, CustomThemeColors } from "../types";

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

export const CUSTOM_THEME_STORAGE_KEY = "debridrelay_custom_theme";

export const DEFAULT_CUSTOM_THEME: CustomThemeColors = {
  bg: "#151821",
  surface: "#1E2330",
  fg: "#EDF2F7",
  accent: "#38BDF8",
};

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

const VALID_THEMES = new Set<string>([...THEME_PRESETS.map((p) => p.id), "custom"]);

const CUSTOM_CSS_VAR_KEYS = [
  "--bg-base",
  "--bg-sidebar",
  "--bg-footer",
  "--bg-card",
  "--bg-card-alt",
  "--bg-elevated",
  "--bg-input",
  "--bg-sticky",
  "--fg-primary",
  "--fg-sand",
  "--fg-muted",
  "--fg-subtle",
  "--accent-copper",
  "--accent-copper-hover",
  "--accent-copper-active",
  "--accent-ink",
  "--border-hairline",
  "--border-strong",
] as const;

export function isValidHexColor(raw: string | null | undefined): raw is string {
  return typeof raw === "string" && /^#[0-9a-fA-F]{6}$/.test(raw.trim());
}

function hexToRgb(hex: string): [number, number, number] {
  const clean = hex.replace("#", "");
  return [
    parseInt(clean.slice(0, 2), 16),
    parseInt(clean.slice(2, 4), 16),
    parseInt(clean.slice(4, 6), 16),
  ];
}

function rgbToHex(r: number, g: number, b: number): string {
  const clamp = (n: number) => Math.max(0, Math.min(255, Math.round(n)));
  return (
    "#" +
    [clamp(r), clamp(g), clamp(b)]
      .map((n) => n.toString(16).padStart(2, "0"))
      .join("")
  );
}

function mixHex(a: string, b: string, weightA: number): string {
  const [ar, ag, ab] = hexToRgb(a);
  const [br, bg, bb] = hexToRgb(b);
  const w = Math.max(0, Math.min(1, weightA));
  return rgbToHex(ar * w + br * (1 - w), ag * w + bg * (1 - w), ab * w + bb * (1 - w));
}

function relativeLuminance(hex: string): number {
  const [r, g, b] = hexToRgb(hex).map((c) => {
    const s = c / 255;
    return s <= 0.03928 ? s / 12.92 : Math.pow((s + 0.055) / 1.055, 2.4);
  });
  return 0.2126 * r + 0.7152 * g + 0.0722 * b;
}

export function loadCustomThemeColors(): CustomThemeColors {
  try {
    const raw = localStorage.getItem(CUSTOM_THEME_STORAGE_KEY);
    if (raw) {
      const parsed = JSON.parse(raw) as Partial<CustomThemeColors>;
      return {
        bg: isValidHexColor(parsed.bg) ? parsed.bg : DEFAULT_CUSTOM_THEME.bg,
        surface: isValidHexColor(parsed.surface) ? parsed.surface : DEFAULT_CUSTOM_THEME.surface,
        fg: isValidHexColor(parsed.fg) ? parsed.fg : DEFAULT_CUSTOM_THEME.fg,
        accent: isValidHexColor(parsed.accent) ? parsed.accent : DEFAULT_CUSTOM_THEME.accent,
      };
    }
  } catch {
    // ignore
  }
  return { ...DEFAULT_CUSTOM_THEME };
}

export function saveCustomThemeColors(colors: CustomThemeColors): CustomThemeColors {
  const clean: CustomThemeColors = {
    bg: isValidHexColor(colors.bg) ? colors.bg : DEFAULT_CUSTOM_THEME.bg,
    surface: isValidHexColor(colors.surface) ? colors.surface : DEFAULT_CUSTOM_THEME.surface,
    fg: isValidHexColor(colors.fg) ? colors.fg : DEFAULT_CUSTOM_THEME.fg,
    accent: isValidHexColor(colors.accent) ? colors.accent : DEFAULT_CUSTOM_THEME.accent,
  };
  try {
    localStorage.setItem(CUSTOM_THEME_STORAGE_KEY, JSON.stringify(clean));
  } catch {
    // ignore
  }
  return clean;
}

export function deriveCustomThemeVars(colors: CustomThemeColors): Record<string, string> {
  const bgLum = relativeLuminance(colors.bg);
  const isLightBg = bgLum > 0.45;
  const sidebar = isLightBg
    ? mixHex(colors.bg, "#000000", 0.94)
    : mixHex(colors.bg, "#000000", 0.8);
  const footer = isLightBg
    ? mixHex(colors.bg, "#000000", 0.9)
    : mixHex(colors.bg, "#000000", 0.68);
  const cardAlt = mixHex(colors.surface, colors.bg, 0.52);
  const elevated = isLightBg
    ? mixHex(colors.surface, "#000000", 0.92)
    : mixHex(colors.surface, "#ffffff", 0.9);
  const input = isLightBg
    ? mixHex(colors.bg, "#ffffff", 0.6)
    : mixHex(colors.bg, "#000000", 0.86);
  const [sr, sg, sb] = hexToRgb(sidebar);
  const [fr, fgC, fb] = hexToRgb(colors.fg);
  const accentLum = relativeLuminance(colors.accent);
  const accentInk = accentLum > 0.36 ? "#111318" : "#F8FAFC";

  return {
    "--bg-base": colors.bg,
    "--bg-sidebar": sidebar,
    "--bg-footer": footer,
    "--bg-card": colors.surface,
    "--bg-card-alt": cardAlt,
    "--bg-elevated": elevated,
    "--bg-input": input,
    "--bg-sticky": `rgba(${sr}, ${sg}, ${sb}, 0.96)`,
    "--fg-primary": colors.fg,
    "--fg-sand": mixHex(colors.fg, colors.bg, 0.84),
    "--fg-muted": mixHex(colors.fg, colors.bg, 0.62),
    "--fg-subtle": mixHex(colors.fg, colors.bg, 0.42),
    "--accent-copper": colors.accent,
    "--accent-copper-hover": mixHex(colors.accent, "#ffffff", 0.84),
    "--accent-copper-active": mixHex(colors.accent, "#000000", 0.84),
    "--accent-ink": accentInk,
    "--border-hairline": `rgba(${fr}, ${fgC}, ${fb}, 0.12)`,
    "--border-strong": `rgba(${fr}, ${fgC}, ${fb}, 0.22)`,
  };
}

export function normalizeTheme(raw: string | null | undefined): AppTheme {
  if (raw && VALID_THEMES.has(raw)) {
    return raw as AppTheme;
  }
  return "dark";
}

export function getThemePreset(theme: AppTheme | string | null | undefined): ThemePreset {
  const id = normalizeTheme(theme);
  if (id === "custom") {
    const c = loadCustomThemeColors();
    return {
      id: "custom",
      name: "Custom",
      bg: c.bg,
      surface: c.surface,
      fg: c.fg,
      accent: c.accent,
      isPureBlack: c.bg.toLowerCase() === "#000000",
    };
  }
  return THEME_PRESETS.find((p) => p.id === id) ?? THEME_PRESETS[0];
}

export function applyThemeToDocument(
  theme: AppTheme | string | null | undefined,
  animate = false,
  customOverride?: CustomThemeColors
) {
  const id = normalizeTheme(theme);
  const customColors = id === "custom" ? customOverride ?? loadCustomThemeColors() : null;
  const preset =
    id === "custom" && customColors
      ? {
          id: "custom" as const,
          name: "Custom",
          bg: customColors.bg,
          surface: customColors.surface,
          fg: customColors.fg,
          accent: customColors.accent,
          isPureBlack: customColors.bg.toLowerCase() === "#000000",
        }
      : getThemePreset(id);

  const root = document.documentElement;
  if (animate) {
    root.classList.add("db-theme-switching");
  }

  // Clear any custom inline CSS variables when switching away from Custom theme
  if (id !== "custom") {
    for (const k of CUSTOM_CSS_VAR_KEYS) {
      root.style.removeProperty(k);
    }
    root.style.removeProperty("color-scheme");
  }

  if (preset.id === "dark") {
    root.removeAttribute("data-theme");
  } else {
    root.setAttribute("data-theme", preset.id);
  }

  if (id === "custom" && customColors) {
    const vars = deriveCustomThemeVars(customColors);
    for (const [k, v] of Object.entries(vars)) {
      root.style.setProperty(k, v);
    }
    root.style.colorScheme = relativeLuminance(customColors.bg) > 0.45 ? "light" : "dark";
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
