import { useCallback, useEffect, useState } from "react";
import { nexusBridge } from "./tauriBridge";

export type ThemePreference = "auto" | "dark" | "light";
export type ResolvedTheme = "dark" | "light";
export type ThemePreset =
  | "tahoe-glass"
  | "linear-carbon"
  | "tokyo-night"
  | "paper-light"
  | "solarized";
export type UiFontFamily = "system" | "inter" | "geist" | "pingfang";
export type MonoFontFamily = "sf-mono" | "jetbrains-mono" | "fira-code" | "menlo";
export type UiDensity = "comfortable" | "compact";

const THEME_STORAGE_KEY = "nx-theme-preference";
const PRESET_STORAGE_KEY = "nx-theme-preset";
const UI_FONT_STORAGE_KEY = "nx-ui-font-family";
const MONO_FONT_STORAGE_KEY = "nx-mono-font-family";
const FONT_SIZE_STORAGE_KEY = "nx-font-size";
const DENSITY_STORAGE_KEY = "nx-ui-density";

export const UI_FONT_STACKS: Record<UiFontFamily, string> = {
  system:
    '-apple-system, BlinkMacSystemFont, "SF Pro Text", "PingFang SC", "Hiragino Sans GB", "Noto Sans CJK SC", sans-serif',
  inter:
    '"Inter", -apple-system, BlinkMacSystemFont, "PingFang SC", "Hiragino Sans GB", "Noto Sans CJK SC", sans-serif',
  geist:
    '"Geist", -apple-system, BlinkMacSystemFont, "PingFang SC", "Hiragino Sans GB", "Noto Sans CJK SC", sans-serif',
  pingfang:
    '"PingFang SC", "Hiragino Sans GB", -apple-system, BlinkMacSystemFont, "Noto Sans CJK SC", sans-serif',
};

export const MONO_FONT_STACKS: Record<MonoFontFamily, string> = {
  "sf-mono": '"SF Mono", Menlo, "PingFang SC", "Noto Sans CJK SC", monospace',
  "jetbrains-mono":
    '"JetBrains Mono", "SF Mono", Menlo, "PingFang SC", "Noto Sans CJK SC", monospace',
  "fira-code": '"Fira Code", "SF Mono", Menlo, "PingFang SC", "Noto Sans CJK SC", monospace',
  menlo: 'Menlo, "SF Mono", "PingFang SC", "Noto Sans CJK SC", monospace',
};

export interface ThemePresetMeta {
  id: ThemePreset;
  nameZh: string;
  nameEn: string;
  descZh: string;
  descEn: string;
  swatches: [string, string, string, string];
  suggestedMode?: ThemePreference;
}

export const THEME_PRESETS: ReadonlyArray<ThemePresetMeta> = [
  {
    id: "tahoe-glass",
    nameZh: "Tahoe Glass",
    nameEn: "Tahoe Glass",
    descZh: "macOS Tahoe 通透液态玻璃与高对比度中性墨色",
    descEn: "Translucent macOS Tahoe vibrancy with crisp neutral ink",
    swatches: ["#14161b", "#1d2028", "#4c8dff", "#eceef2"],
  },
  {
    id: "linear-carbon",
    nameZh: "Linear Carbon",
    nameEn: "Linear Carbon",
    descZh: "极致精密碳黑工程界面，1px 发丝边框与低噪点聚焦",
    descEn: "Precision carbon engineering chrome with hairline dividers",
    swatches: ["#0d0e11", "#16181d", "#7b8cff", "#f1f2f6"],
  },
  {
    id: "tokyo-night",
    nameZh: "Tokyo Night",
    nameEn: "Tokyo Night",
    descZh: "深靛蓝夜色画布搭配柔和青蓝高亮，长时间编码护眼",
    descEn: "Deep indigo night canvas with calm electric cyan accents",
    swatches: ["#161826", "#1f2335", "#7aa2f7", "#c0caf5"],
  },
  {
    id: "paper-light",
    nameZh: "Paper Light",
    nameEn: "Paper Light",
    descZh: "温润纸墨阅读表面，极佳的中文与代码可读性",
    descEn: "Warm editorial paper surface tuned for long reading",
    swatches: ["#fbfaf7", "#f2efe9", "#1d4ed8", "#1c1917"],
    suggestedMode: "light",
  },
  {
    id: "solarized",
    nameZh: "Solarized",
    nameEn: "Solarized",
    descZh: "经典科学低眩光对比配色，兼顾深浅双模式",
    descEn: "Classic precision low-glare palette in dark and light",
    swatches: ["#002b36", "#073642", "#268bd2", "#93a1a1"],
  },
];

export function normalizeThemePreference(raw: unknown): ThemePreference | null {
  if (typeof raw !== "string") return null;
  const lower = raw.trim().toLowerCase();
  if (lower === "auto" || lower === "system") return "auto";
  if (lower === "dark") return "dark";
  if (lower === "light") return "light";
  return null;
}

export function normalizeThemePreset(raw: unknown): ThemePreset | null {
  if (typeof raw !== "string") return null;
  const lower = raw.trim().toLowerCase();
  if (
    lower === "tahoe-glass" ||
    lower === "linear-carbon" ||
    lower === "tokyo-night" ||
    lower === "paper-light" ||
    lower === "solarized"
  ) {
    return lower;
  }
  return null;
}

export function normalizeUiFontFamily(raw: unknown): UiFontFamily | null {
  if (typeof raw !== "string") return null;
  const lower = raw.trim().toLowerCase();
  if (lower === "system" || lower === "sf-pro") return "system";
  if (lower === "inter") return "inter";
  if (lower === "geist") return "geist";
  if (lower === "pingfang") return "pingfang";
  return null;
}

export function normalizeMonoFontFamily(raw: unknown): MonoFontFamily | null {
  if (typeof raw !== "string") return null;
  const lower = raw.trim().toLowerCase();
  if (
    lower === "sf-mono" ||
    lower === "jetbrains-mono" ||
    lower === "fira-code" ||
    lower === "menlo"
  ) {
    return lower;
  }
  return null;
}

export function normalizeDensity(raw: unknown): UiDensity | null {
  if (typeof raw !== "string") return null;
  const lower = raw.trim().toLowerCase();
  if (lower === "comfortable" || lower === "compact") return lower;
  return null;
}

function safeStorageGet(key: string): string | null {
  try {
    if (typeof window !== "undefined" && typeof window.localStorage?.getItem === "function") {
      return window.localStorage.getItem(key);
    }
  } catch {
    // ignore storage errors
  }
  return null;
}

function safeStorageSet(key: string, value: string): void {
  try {
    if (typeof window !== "undefined" && typeof window.localStorage?.setItem === "function") {
      window.localStorage.setItem(key, value);
    }
  } catch {
    // ignore storage errors
  }
}

function readOsPrefersDark(): boolean {
  if (typeof window === "undefined" || typeof window.matchMedia !== "function") {
    return true;
  }
  return window.matchMedia("(prefers-color-scheme: dark)").matches;
}

/**
 * Full Appearance & Typography synchronization hook:
 * - 3-Mode `auto` / `dark` / `light` synced with `matchMedia` AND native macOS `NSWindow`
 * - 5 curated Theme Presets (`ui.theme_preset`)
 * - UI Font Family (`ui.font_family`), Mono Font Family (`ui.mono_font_family`),
 *   Font Size (`ui.font_size`, 12..20px), and Density (`ui.density`) applied live via CSS vars
 * - Bidirectional sync with `nexusd` / `nexus-vault`
 */
export function useAppearance() {
  const [themePreference, setThemePreferenceState] = useState<ThemePreference>(
    () => normalizeThemePreference(safeStorageGet(THEME_STORAGE_KEY)) ?? "auto"
  );
  const [themePreset, setThemePresetState] = useState<ThemePreset>(
    () => normalizeThemePreset(safeStorageGet(PRESET_STORAGE_KEY)) ?? "tahoe-glass"
  );
  const [uiFontFamily, setUiFontFamilyState] = useState<UiFontFamily>(
    () => normalizeUiFontFamily(safeStorageGet(UI_FONT_STORAGE_KEY)) ?? "system"
  );
  const [monoFontFamily, setMonoFontFamilyState] = useState<MonoFontFamily>(
    () => normalizeMonoFontFamily(safeStorageGet(MONO_FONT_STORAGE_KEY)) ?? "sf-mono"
  );
  const [fontSizePx, setFontSizePxState] = useState<number>(() => {
    const raw = Number(safeStorageGet(FONT_SIZE_STORAGE_KEY));
    return Number.isFinite(raw) && raw >= 12 && raw <= 20 ? Math.round(raw) : 14;
  });
  const [density, setDensityState] = useState<UiDensity>(
    () => normalizeDensity(safeStorageGet(DENSITY_STORAGE_KEY)) ?? "comfortable"
  );
  const [osResolvedTheme, setOsResolvedTheme] = useState<ResolvedTheme>(() =>
    readOsPrefersDark() ? "dark" : "light"
  );

  const resolvedTheme: ResolvedTheme =
    themePreference === "auto" ? osResolvedTheme : themePreference;

  // Live OS appearance tracking (WebKit matchMedia + Tauri native window theme events)
  useEffect(() => {
    let cleanupMedia = () => {};
    if (typeof window !== "undefined" && typeof window.matchMedia === "function") {
      const mq = window.matchMedia("(prefers-color-scheme: dark)");
      setOsResolvedTheme(mq.matches ? "dark" : "light");
      const onChange = (ev: MediaQueryListEvent) => {
        setOsResolvedTheme(ev.matches ? "dark" : "light");
      };
      mq.addEventListener("change", onChange);
      cleanupMedia = () => mq.removeEventListener("change", onChange);
    }

    let unlistenNative = () => {};
    let cancelled = false;
    void nexusBridge
      .listenNativeThemeChange((nativeTheme) => {
        if (!cancelled) {
          setOsResolvedTheme(nativeTheme);
        }
      })
      .then((unsub) => {
        if (cancelled) {
          unsub();
        } else {
          unlistenNative = unsub;
        }
      });

    return () => {
      cancelled = true;
      cleanupMedia();
      unlistenNative();
    };
  }, []);

  // Apply DOM attributes, CSS custom properties, localStorage, and native NSWindow theme
  useEffect(() => {
    const root = document.documentElement;
    root.dataset.theme = resolvedTheme;
    root.dataset.themeMode = themePreference;
    root.dataset.themePreset = themePreset;
    root.dataset.density = density;
    root.style.setProperty("--nx-font-sans", UI_FONT_STACKS[uiFontFamily]);
    root.style.setProperty("--nx-font-mono", MONO_FONT_STACKS[monoFontFamily]);
    root.style.setProperty("--nx-chat-font-size", `${fontSizePx}px`);

    safeStorageSet(THEME_STORAGE_KEY, themePreference);
    safeStorageSet(PRESET_STORAGE_KEY, themePreset);
    safeStorageSet(UI_FONT_STORAGE_KEY, uiFontFamily);
    safeStorageSet(MONO_FONT_STORAGE_KEY, monoFontFamily);
    safeStorageSet(FONT_SIZE_STORAGE_KEY, String(fontSizePx));
    safeStorageSet(DENSITY_STORAGE_KEY, density);

    void nexusBridge.setNativeWindowAppearance(themePreference).catch(() => {
      // Ignore outside Tauri runtime
    });
  }, [resolvedTheme, themePreference, themePreset, uiFontFamily, monoFontFamily, fontSizePx, density]);

  // Initial pull from `nexusd` shared vault config
  useEffect(() => {
    let cancelled = false;
    void Promise.all([
      nexusBridge.getConfig("ui.theme").catch(() => null),
      nexusBridge.getConfig("ui.theme_preset").catch(() => null),
      nexusBridge.getConfig("ui.font_family").catch(() => null),
      nexusBridge.getConfig("ui.mono_font_family").catch(() => null),
      nexusBridge.getConfig("ui.font_size").catch(() => null),
      nexusBridge.getConfig("ui.density").catch(() => null),
    ]).then(([themeR, presetR, fontR, monoR, sizeR, densR]) => {
      if (cancelled) return;
      if (themeR?.kind === "config_value") {
        const v = normalizeThemePreference(themeR.value);
        if (v) setThemePreferenceState(v);
      }
      if (presetR?.kind === "config_value") {
        const v = normalizeThemePreset(presetR.value);
        if (v) setThemePresetState(v);
      }
      if (fontR?.kind === "config_value") {
        const v = normalizeUiFontFamily(fontR.value);
        if (v) setUiFontFamilyState(v);
      }
      if (monoR?.kind === "config_value") {
        const v = normalizeMonoFontFamily(monoR.value);
        if (v) setMonoFontFamilyState(v);
      }
      if (sizeR?.kind === "config_value" && typeof sizeR.value === "number") {
        setFontSizePxState(Math.min(20, Math.max(12, Math.round(sizeR.value))));
      }
      if (densR?.kind === "config_value") {
        const v = normalizeDensity(densR.value);
        if (v) setDensityState(v);
      }
    });
    return () => {
      cancelled = true;
    };
  }, []);

  const setThemePreference = useCallback((next: ThemePreference) => {
    setThemePreferenceState(next);
    void nexusBridge.setConfig("ui.theme", next).catch(() => {});
  }, []);

  const setThemePreset = useCallback((next: ThemePreset) => {
    setThemePresetState(next);
    void nexusBridge.setConfig("ui.theme_preset", next).catch(() => {});
    if (next === "paper-light") {
      setThemePreferenceState("light");
      void nexusBridge.setConfig("ui.theme", "light").catch(() => {});
    }
  }, []);

  const setUiFontFamily = useCallback((next: UiFontFamily) => {
    setUiFontFamilyState(next);
    void nexusBridge.setConfig("ui.font_family", next).catch(() => {});
  }, []);

  const setMonoFontFamily = useCallback((next: MonoFontFamily) => {
    setMonoFontFamilyState(next);
    void nexusBridge.setConfig("ui.mono_font_family", next).catch(() => {});
  }, []);

  const setFontSizePx = useCallback((next: number) => {
    const clamped = Math.min(20, Math.max(12, Math.round(next)));
    setFontSizePxState(clamped);
    void nexusBridge.setConfig("ui.font_size", clamped).catch(() => {});
  }, []);

  const setDensity = useCallback((next: UiDensity) => {
    setDensityState(next);
    void nexusBridge.setConfig("ui.density", next).catch(() => {});
  }, []);

  const cycleThemePreference = useCallback(() => {
    setThemePreferenceState((prev) => {
      const next: ThemePreference =
        prev === "auto" ? "dark" : prev === "dark" ? "light" : "auto";
      void nexusBridge.setConfig("ui.theme", next).catch(() => {});
      return next;
    });
  }, []);

  return {
    themePreference,
    resolvedTheme,
    themePreset,
    uiFontFamily,
    monoFontFamily,
    fontSizePx,
    density,
    setThemePreference,
    setThemePreset,
    setUiFontFamily,
    setMonoFontFamily,
    setFontSizePx,
    setDensity,
    cycleThemePreference,
  };
}
