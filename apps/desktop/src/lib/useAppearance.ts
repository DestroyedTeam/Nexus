import { useCallback, useEffect, useSyncExternalStore } from "react";
import { nexusBridge } from "./tauriBridge";
import {
  PERFORMANCE_PRESETS,
  clampWallpaperConfig,
  createDefaultSceneWallpapers,
  type AllSceneWallpapers,
  type GpuBudgetLevel,
  type PerformanceProfileId,
  type PerformanceProfileSetting,
  type SceneWallpaperConfig,
  type WallpaperMode,
  type WallpaperScene,
} from "./wallpaperEngine";

export type ThemePreference = "auto" | "dark" | "light";
export type ResolvedTheme = "dark" | "light";
export type ThemePreset = "tahoe-glass" | "linear-carbon" | "tokyo-night" | "paper-light" | "solarized";
export type UiFontFamily = "system" | "inter" | "geist" | "pingfang";
export type MonoFontFamily = "sf-mono" | "jetbrains-mono" | "fira-code" | "menlo";
export type UiDensity = "comfortable" | "compact";
export type UiMaterial = "liquid-glass" | "neural-console";
export type FocusStyle = "pill" | "subtle-glow" | "none";
export type ComposerDensity = "compact" | "comfortable" | "spacious";

export const UI_FONT_STACKS: Record<UiFontFamily, string> = {
  system: '-apple-system, BlinkMacSystemFont, "SF Pro Text", "PingFang SC", "Hiragino Sans GB", "Noto Sans CJK SC", sans-serif',
  inter: '"Inter", -apple-system, BlinkMacSystemFont, "PingFang SC", "Hiragino Sans GB", "Noto Sans CJK SC", sans-serif',
  geist: '"Geist", -apple-system, BlinkMacSystemFont, "PingFang SC", "Hiragino Sans GB", "Noto Sans CJK SC", sans-serif',
  pingfang: '"PingFang SC", "Hiragino Sans GB", -apple-system, BlinkMacSystemFont, "Noto Sans CJK SC", sans-serif',
};
export const MONO_FONT_STACKS: Record<MonoFontFamily, string> = {
  "sf-mono": '"SF Mono", Menlo, "PingFang SC", "Noto Sans CJK SC", monospace',
  "jetbrains-mono": '"JetBrains Mono", "SF Mono", Menlo, "PingFang SC", "Noto Sans CJK SC", monospace',
  "fira-code": '"Fira Code", "SF Mono", Menlo, "PingFang SC", "Noto Sans CJK SC", monospace',
  menlo: 'Menlo, "SF Mono", "PingFang SC", "Noto Sans CJK SC", monospace',
};
export interface ThemePresetMeta { id: ThemePreset; nameZh: string; nameEn: string; descZh: string; descEn: string; swatches: [string, string, string, string]; suggestedMode?: ThemePreference }
export const THEME_PRESETS: ReadonlyArray<ThemePresetMeta> = [
  { id: "tahoe-glass", nameZh: "Tahoe Glass", nameEn: "Tahoe Glass", descZh: "macOS Tahoe 通透液态玻璃与高对比度中性墨色", descEn: "Translucent macOS Tahoe vibrancy with crisp neutral ink", swatches: ["#14161b", "#1d2028", "#4c8dff", "#eceef2"] },
  { id: "linear-carbon", nameZh: "Linear Carbon", nameEn: "Linear Carbon", descZh: "极致精密碳黑工程界面，1px 发丝边框与低噪点聚焦", descEn: "Precision carbon engineering chrome with hairline dividers", swatches: ["#0d0e11", "#16181d", "#7b8cff", "#f1f2f6"] },
  { id: "tokyo-night", nameZh: "Tokyo Night", nameEn: "Tokyo Night", descZh: "深靛蓝夜色画布搭配柔和青蓝高亮，长时间编码护眼", descEn: "Deep indigo night canvas with calm electric cyan accents", swatches: ["#161826", "#1f2335", "#7aa2f7", "#c0caf5"] },
  { id: "paper-light", nameZh: "Paper Light", nameEn: "Paper Light", descZh: "温润纸墨阅读表面，极佳的中文与代码可读性", descEn: "Warm editorial paper surface tuned for long reading", swatches: ["#fbfaf7", "#f2efe9", "#1d4ed8", "#1c1917"], suggestedMode: "light" },
  { id: "solarized", nameZh: "Solarized", nameEn: "Solarized", descZh: "经典科学低眩光对比配色，兼顾深浅双模式", descEn: "Classic precision low-glare palette in dark and light", swatches: ["#002b36", "#073642", "#268bd2", "#93a1a1"] },
];

type Normalizer<T> = (raw: unknown) => T | null;
export const normalizeThemePreference: Normalizer<ThemePreference> = (raw) => raw === "auto" || raw === "system" ? "auto" : raw === "dark" || raw === "light" ? raw : null;
export const normalizeThemePreset: Normalizer<ThemePreset> = (raw) => ["tahoe-glass", "linear-carbon", "tokyo-night", "paper-light", "solarized"].includes(String(raw)) ? raw as ThemePreset : null;
export const normalizeUiFontFamily: Normalizer<UiFontFamily> = (raw) => ["system", "sf-pro", "inter", "geist", "pingfang"].includes(String(raw)) ? (raw === "sf-pro" ? "system" : raw as UiFontFamily) : null;
export const normalizeMonoFontFamily: Normalizer<MonoFontFamily> = (raw) => ["sf-mono", "jetbrains-mono", "fira-code", "menlo"].includes(String(raw)) ? raw as MonoFontFamily : null;
export const normalizeDensity: Normalizer<UiDensity> = (raw) => raw === "comfortable" || raw === "compact" ? raw : null;
export const normalizeUiMaterial: Normalizer<UiMaterial> = (raw) => raw === "liquid-glass" || raw === "neural-console" ? raw : null;
export const normalizeFocusStyle: Normalizer<FocusStyle> = (raw) => {
  if (raw === "pill" || raw === "subtle-glow" || raw === "none") return raw;
  if (raw === "soft") return "subtle-glow";
  if (raw === "minimal") return "none";
  if (raw === "a11y") return "pill";
  return null;
};
export const normalizeComposerDensity: Normalizer<ComposerDensity> = (raw) => raw === "compact" || raw === "comfortable" || raw === "spacious" ? raw : null;
export const normalizePerformanceProfile: Normalizer<PerformanceProfileSetting> = (raw) =>
  raw === "eco_battery" || raw === "balanced_flagship" || raw === "geek_max" || raw === "custom"
    ? raw
    : null;
export const normalizeGpuBudget: Normalizer<GpuBudgetLevel> = (raw) =>
  raw === "low" || raw === "balanced" || raw === "high" ? raw : null;

const VALID_WALLPAPER_MODES = new Set<WallpaperMode>([
  "none",
  "solid",
  "gradient",
  "image",
  "video",
  "canvas",
]);

const VALID_CANVAS_PRESETS = new Set([
  "aurora_mesh",
  "neural_grid",
  "liquid_prism",
  "starfield_drift",
]);

export function normalizeSceneWallpaper(
  raw: unknown,
  fallback: SceneWallpaperConfig
): SceneWallpaperConfig | null {
  if (!raw) return null;
  let parsed: unknown = raw;
  if (typeof raw === "string") {
    try {
      parsed = JSON.parse(raw);
    } catch {
      return null;
    }
  }
  if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) return null;
  const obj = parsed as Partial<SceneWallpaperConfig>;
  if (obj.mode !== undefined && !VALID_WALLPAPER_MODES.has(obj.mode)) {
    return null;
  }
  const merged: SceneWallpaperConfig = {
    mode: obj.mode ?? fallback.mode,
    presetId: typeof obj.presetId === "string" ? obj.presetId : fallback.presetId,
    solidColor: typeof obj.solidColor === "string" ? obj.solidColor : fallback.solidColor,
    gradientCss: typeof obj.gradientCss === "string" ? obj.gradientCss : fallback.gradientCss,
    mediaUrl: typeof obj.mediaUrl === "string" ? obj.mediaUrl : fallback.mediaUrl,
    canvasPreset:
      typeof obj.canvasPreset === "string" && VALID_CANVAS_PRESETS.has(obj.canvasPreset)
        ? (obj.canvasPreset as SceneWallpaperConfig["canvasPreset"])
        : fallback.canvasPreset,
    opacity: typeof obj.opacity === "number" ? obj.opacity : fallback.opacity,
    blurPx: typeof obj.blurPx === "number" ? obj.blurPx : fallback.blurPx,
    scrimOpacity: typeof obj.scrimOpacity === "number" ? obj.scrimOpacity : fallback.scrimOpacity,
    animate: typeof obj.animate === "boolean" ? obj.animate : fallback.animate,
    fpsCap: typeof obj.fpsCap === "number" ? obj.fpsCap : fallback.fpsCap,
  };
  return clampWallpaperConfig(merged);
}

function storageGet(key: string): string | null { try { return typeof window === "undefined" ? null : window.localStorage.getItem(key); } catch { return null; } }
function storageSet(key: string, value: string): void { try { if (typeof window !== "undefined") window.localStorage.setItem(key, value); } catch { /* Storage may be unavailable in preview mode. */ } }
function osTheme(): ResolvedTheme { return typeof window !== "undefined" && typeof window.matchMedia === "function" && window.matchMedia("(prefers-color-scheme: dark)").matches ? "dark" : "light"; }

export interface AppearanceSnapshot {
  themePreference: ThemePreference;
  themePreset: ThemePreset;
  uiFontFamily: UiFontFamily;
  monoFontFamily: MonoFontFamily;
  fontSizePx: number;
  density: UiDensity;
  uiMaterial: UiMaterial;
  focusStyle: FocusStyle;
  composerDensity: ComposerDensity;
  reduceMotion: boolean;
  performanceProfile: PerformanceProfileSetting;
  gpuBudget: GpuBudgetLevel;
  wallpapers: AllSceneWallpapers;
  osResolvedTheme: ResolvedTheme;
}

const DEFAULT_WALLPAPERS = createDefaultSceneWallpapers();

function readStoredWallpapers(): AllSceneWallpapers {
  return {
    startup:
      normalizeSceneWallpaper(storageGet("nx-wallpaper-startup"), DEFAULT_WALLPAPERS.startup) ??
      DEFAULT_WALLPAPERS.startup,
    project_init:
      normalizeSceneWallpaper(
        storageGet("nx-wallpaper-project_init"),
        DEFAULT_WALLPAPERS.project_init
      ) ?? DEFAULT_WALLPAPERS.project_init,
    workspace:
      normalizeSceneWallpaper(
        storageGet("nx-wallpaper-workspace"),
        DEFAULT_WALLPAPERS.workspace
      ) ?? DEFAULT_WALLPAPERS.workspace,
  };
}

const listeners = new Set<() => void>();
let snapshot: AppearanceSnapshot = {
  themePreference: normalizeThemePreference(storageGet("nx-theme-preference")) ?? "auto",
  themePreset: normalizeThemePreset(storageGet("nx-theme-preset")) ?? "tahoe-glass",
  uiFontFamily: normalizeUiFontFamily(storageGet("nx-ui-font-family")) ?? "system",
  monoFontFamily: normalizeMonoFontFamily(storageGet("nx-mono-font-family")) ?? "sf-mono",
  fontSizePx: Math.min(20, Math.max(12, Number(storageGet("nx-font-size")) || 14)),
  density: normalizeDensity(storageGet("nx-ui-density")) ?? "comfortable",
  uiMaterial: normalizeUiMaterial(storageGet("nx-ui-material")) ?? "liquid-glass",
  focusStyle: normalizeFocusStyle(storageGet("nx-focus-style")) ?? "subtle-glow",
  composerDensity: normalizeComposerDensity(storageGet("nx-composer-density")) ?? "comfortable",
  reduceMotion: storageGet("nx-reduce-motion") === "true",
  performanceProfile:
    normalizePerformanceProfile(storageGet("nx-performance-profile")) ?? "balanced_flagship",
  gpuBudget: normalizeGpuBudget(storageGet("nx-gpu-budget")) ?? "balanced",
  wallpapers: readStoredWallpapers(),
  osResolvedTheme: osTheme(),
};
const subscribe = (listener: () => void) => { listeners.add(listener); return () => { listeners.delete(listener); }; };
const getSnapshot = () => snapshot;
function commit(patch: Partial<AppearanceSnapshot>): void {
  snapshot = { ...snapshot, ...patch };
  const root = typeof document === "undefined" ? null : document.documentElement;
  if (root) {
    root.dataset.theme = snapshot.themePreference === "auto" ? snapshot.osResolvedTheme : snapshot.themePreference;
    root.dataset.themeMode = snapshot.themePreference;
    root.dataset.themePreset = snapshot.themePreset;
    root.dataset.density = snapshot.density;
    root.dataset.material = snapshot.uiMaterial;
    root.dataset.focusStyle = snapshot.focusStyle;
    root.dataset.composerDensity = snapshot.composerDensity;
    root.dataset.reduceMotion = String(snapshot.reduceMotion);
    root.dataset.gpuBudget = snapshot.gpuBudget;
    root.dataset.performanceProfile = snapshot.performanceProfile;
    root.style.setProperty("--nx-font-sans", UI_FONT_STACKS[snapshot.uiFontFamily]);
    root.style.setProperty("--nx-font-mono", MONO_FONT_STACKS[snapshot.monoFontFamily]);
    root.style.setProperty("--nx-chat-font-size", `${snapshot.fontSizePx}px`);
  }
  storageSet("nx-theme-preference", snapshot.themePreference);
  storageSet("nx-theme-preset", snapshot.themePreset);
  storageSet("nx-ui-font-family", snapshot.uiFontFamily);
  storageSet("nx-mono-font-family", snapshot.monoFontFamily);
  storageSet("nx-font-size", String(snapshot.fontSizePx));
  storageSet("nx-ui-density", snapshot.density);
  storageSet("nx-ui-material", snapshot.uiMaterial);
  storageSet("nx-focus-style", snapshot.focusStyle);
  storageSet("nx-composer-density", snapshot.composerDensity);
  storageSet("nx-reduce-motion", String(snapshot.reduceMotion));
  storageSet("nx-performance-profile", snapshot.performanceProfile);
  storageSet("nx-gpu-budget", snapshot.gpuBudget);
  storageSet("nx-wallpaper-startup", JSON.stringify(snapshot.wallpapers.startup));
  storageSet("nx-wallpaper-project_init", JSON.stringify(snapshot.wallpapers.project_init));
  storageSet("nx-wallpaper-workspace", JSON.stringify(snapshot.wallpapers.workspace));
  listeners.forEach((listener) => listener());
}
let initialized = false;
let themePreferenceBeforePaperLight: ThemePreference | null = null;
let boundMatchMediaFn: typeof window.matchMedia | null = null;
let boundMediaQueryList: MediaQueryList | null = null;
let boundMediaHandler: ((event: MediaQueryListEvent) => void) | null = null;

function ensureMatchMediaBinding(): void {
  if (typeof window === "undefined" || typeof window.matchMedia !== "function") return;
  if (boundMatchMediaFn === window.matchMedia && boundMediaQueryList) return;
  if (boundMediaQueryList && boundMediaHandler) {
    boundMediaQueryList.removeEventListener("change", boundMediaHandler);
  }
  boundMatchMediaFn = window.matchMedia;
  const media = window.matchMedia("(prefers-color-scheme: dark)");
  const handler = (event: MediaQueryListEvent) =>
    commit({ osResolvedTheme: event.matches ? "dark" : "light" });
  boundMediaQueryList = media;
  boundMediaHandler = handler;
  media.addEventListener("change", handler);
  commit({ osResolvedTheme: media.matches ? "dark" : "light" });
}
function initialize(): void {
  ensureMatchMediaBinding();
  if (initialized) return;
  initialized = true;
  if (typeof window === "undefined" || typeof window.matchMedia !== "function") {
    commit({});
  }
  void nexusBridge.listenNativeThemeChange((theme) => commit({ osResolvedTheme: theme })).catch(() => {});
  const keys: Array<[keyof AppearanceSnapshot, string, Normalizer<unknown>]> = [
    ["themePreference", "ui.theme", normalizeThemePreference],
    ["themePreset", "ui.theme_preset", normalizeThemePreset],
    ["uiFontFamily", "ui.font_family", normalizeUiFontFamily],
    ["monoFontFamily", "ui.mono_font_family", normalizeMonoFontFamily],
    ["fontSizePx", "ui.font_size", (value) => typeof value === "number" ? Math.min(20, Math.max(12, Math.round(value))) : null],
    ["density", "ui.density", normalizeDensity],
    ["uiMaterial", "ui.material", normalizeUiMaterial],
    ["focusStyle", "ui.focus_style", normalizeFocusStyle],
    ["composerDensity", "ui.composer_density", normalizeComposerDensity],
    ["reduceMotion", "ui.reduce_motion", (value) => typeof value === "boolean" ? value : null],
    ["performanceProfile", "ui.performance_profile", normalizePerformanceProfile],
    ["gpuBudget", "ui.gpu_budget", normalizeGpuBudget],
  ];
  const wallpaperScenes: WallpaperScene[] = ["startup", "project_init", "workspace"];
  void Promise.all([
    ...keys.map(([, key]) => nexusBridge.getConfig(key).catch(() => null)),
    ...wallpaperScenes.map((scene) => nexusBridge.getConfig(`ui.wallpaper.${scene}`).catch(() => null)),
  ]).then((values) => {
    const patch: Partial<AppearanceSnapshot> = {};
    keys.forEach(([field, , normalize], index) => {
      const result = values[index];
      if (result?.kind !== "config_value") return;
      const value = normalize(result.value);
      if (value !== null) Object.assign(patch, { [field]: value });
    });
    let wpChanged = false;
    const nextWallpapers: AllSceneWallpapers = { ...snapshot.wallpapers };
    wallpaperScenes.forEach((scene, offset) => {
      const result = values[keys.length + offset];
      if (result?.kind !== "config_value" || result.value == null) return;
      const normalized = normalizeSceneWallpaper(result.value, snapshot.wallpapers[scene]);
      if (normalized) {
        nextWallpapers[scene] = normalized;
        wpChanged = true;
      }
    });
    if (wpChanged) {
      patch.wallpapers = nextWallpapers;
    }
    if (Object.keys(patch).length) commit(patch);
  });
}

export function useAppearance() {
  const state = useSyncExternalStore(subscribe, getSnapshot, getSnapshot);
  useEffect(initialize, []);
  useEffect(() => { void nexusBridge.setNativeWindowAppearance(state.themePreference).catch(() => {}); }, [state.themePreference]);
  const save = useCallback(<K extends keyof AppearanceSnapshot>(field: K, key: string, value: AppearanceSnapshot[K]) => { commit({ [field]: value }); void nexusBridge.setConfig(key, value).catch(() => {}); }, []);
  const setThemePreference = useCallback((value: ThemePreference) => {
    themePreferenceBeforePaperLight = null;
    save("themePreference", "ui.theme", value);
  }, [save]);
  const setThemePreset = useCallback((value: ThemePreset) => {
    save("themePreset", "ui.theme_preset", value);
    if (value === "paper-light") {
      if (snapshot.themePreference !== "light") {
        themePreferenceBeforePaperLight = snapshot.themePreference;
      }
      save("themePreference", "ui.theme", "light");
    } else if (themePreferenceBeforePaperLight !== null) {
      const restore = themePreferenceBeforePaperLight;
      themePreferenceBeforePaperLight = null;
      save("themePreference", "ui.theme", restore);
    }
  }, [save]);
  const setUiFontFamily = useCallback((value: UiFontFamily) => save("uiFontFamily", "ui.font_family", value), [save]);
  const setMonoFontFamily = useCallback((value: MonoFontFamily) => save("monoFontFamily", "ui.mono_font_family", value), [save]);
  const setFontSizePx = useCallback((value: number) => save("fontSizePx", "ui.font_size", Math.min(20, Math.max(12, Math.round(value)))), [save]);
  const setDensity = useCallback((value: UiDensity) => save("density", "ui.density", value), [save]);
  const setUiMaterial = useCallback((value: UiMaterial) => save("uiMaterial", "ui.material", value), [save]);
  const setFocusStyle = useCallback((value: FocusStyle) => save("focusStyle", "ui.focus_style", value), [save]);
  const setComposerDensity = useCallback((value: ComposerDensity) => save("composerDensity", "ui.composer_density", value), [save]);
  const setReduceMotion = useCallback((value: boolean) => save("reduceMotion", "ui.reduce_motion", value), [save]);
  const setPerformanceProfile = useCallback(
    (value: PerformanceProfileSetting) => save("performanceProfile", "ui.performance_profile", value),
    [save]
  );
  const setGpuBudget = useCallback((value: GpuBudgetLevel) => {
    commit({ gpuBudget: value, performanceProfile: "custom" });
    void nexusBridge.setConfig("ui.gpu_budget", value).catch(() => {});
    void nexusBridge.setConfig("ui.performance_profile", "custom").catch(() => {});
  }, []);
  const setSceneWallpaper = useCallback((scene: WallpaperScene, next: SceneWallpaperConfig) => {
    const clamped = clampWallpaperConfig(next);
    const updated: AllSceneWallpapers = {
      ...snapshot.wallpapers,
      [scene]: clamped,
    };
    commit({ wallpapers: updated, performanceProfile: "custom" });
    void nexusBridge.setConfig(`ui.wallpaper.${scene}`, clamped).catch(() => {});
    void nexusBridge.setConfig("ui.performance_profile", "custom").catch(() => {});
  }, []);
  const applyPresetSnapshot = useCallback((presetId: PerformanceProfileId) => {
    const preset = PERFORMANCE_PRESETS.find((p) => p.id === presetId);
    if (!preset) return;
    const nextWallpapers: AllSceneWallpapers = {
      startup: clampWallpaperConfig(preset.wallpapers.startup),
      project_init: clampWallpaperConfig(preset.wallpapers.project_init),
      workspace: clampWallpaperConfig(preset.wallpapers.workspace),
    };
    commit({
      performanceProfile: preset.id,
      uiMaterial: preset.material,
      density: preset.density,
      reduceMotion: preset.reduceMotion,
      gpuBudget: preset.gpuBudget,
      wallpapers: nextWallpapers,
    });
    void Promise.all([
      nexusBridge.setConfig("ui.performance_profile", preset.id).catch(() => {}),
      nexusBridge.setConfig("ui.material", preset.material).catch(() => {}),
      nexusBridge.setConfig("ui.density", preset.density).catch(() => {}),
      nexusBridge.setConfig("ui.reduce_motion", preset.reduceMotion).catch(() => {}),
      nexusBridge.setConfig("ui.gpu_budget", preset.gpuBudget).catch(() => {}),
      nexusBridge.setConfig("ui.wallpaper.startup", nextWallpapers.startup).catch(() => {}),
      nexusBridge.setConfig("ui.wallpaper.project_init", nextWallpapers.project_init).catch(() => {}),
      nexusBridge.setConfig("ui.wallpaper.workspace", nextWallpapers.workspace).catch(() => {}),
    ]);
  }, []);
  const cycleThemePreference = useCallback(() => { const next = state.themePreference === "auto" ? "dark" : state.themePreference === "dark" ? "light" : "auto"; save("themePreference", "ui.theme", next); }, [save, state.themePreference]);
  return {
    ...state,
    material: state.uiMaterial,
    resolvedTheme: state.themePreference === "auto" ? state.osResolvedTheme : state.themePreference,
    setThemePreference,
    setThemePreset,
    setUiFontFamily,
    setMonoFontFamily,
    setFontSizePx,
    setDensity,
    setUiMaterial,
    setFocusStyle,
    setComposerDensity,
    setReduceMotion,
    setPerformanceProfile,
    setGpuBudget,
    setSceneWallpaper,
    applyPresetSnapshot,
    cycleThemePreference,
  };
}
