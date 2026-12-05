import { useCallback, useEffect, useSyncExternalStore } from "react";
import { nexusBridge } from "./tauriBridge";

export type ThemePreference = "auto" | "dark" | "light";
export type ResolvedTheme = "dark" | "light";
export type ThemePreset = "tahoe-glass" | "linear-carbon" | "tokyo-night" | "paper-light" | "solarized";
export type UiFontFamily = "system" | "inter" | "geist" | "pingfang";
export type MonoFontFamily = "sf-mono" | "jetbrains-mono" | "fira-code" | "menlo";
export type UiDensity = "comfortable" | "compact";
export type UiMaterial = "liquid-glass" | "neural-console";
export type FocusStyle = "soft" | "minimal" | "a11y";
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
export const normalizeFocusStyle: Normalizer<FocusStyle> = (raw) => raw === "soft" || raw === "minimal" || raw === "a11y" ? raw : null;
export const normalizeComposerDensity: Normalizer<ComposerDensity> = (raw) => raw === "compact" || raw === "comfortable" || raw === "spacious" ? raw : null;

function storageGet(key: string): string | null { try { return typeof window === "undefined" ? null : window.localStorage.getItem(key); } catch { return null; } }
function storageSet(key: string, value: string): void { try { if (typeof window !== "undefined") window.localStorage.setItem(key, value); } catch { /* Storage may be unavailable in preview mode. */ } }
function osTheme(): ResolvedTheme { return typeof window !== "undefined" && typeof window.matchMedia === "function" && window.matchMedia("(prefers-color-scheme: dark)").matches ? "dark" : "light"; }

interface Snapshot {
  themePreference: ThemePreference; themePreset: ThemePreset; uiFontFamily: UiFontFamily; monoFontFamily: MonoFontFamily;
  fontSizePx: number; density: UiDensity; uiMaterial: UiMaterial; focusStyle: FocusStyle; composerDensity: ComposerDensity;
  reduceMotion: boolean; osResolvedTheme: ResolvedTheme;
}
const listeners = new Set<() => void>();
let snapshot: Snapshot = {
  themePreference: normalizeThemePreference(storageGet("nx-theme-preference")) ?? "auto",
  themePreset: normalizeThemePreset(storageGet("nx-theme-preset")) ?? "tahoe-glass",
  uiFontFamily: normalizeUiFontFamily(storageGet("nx-ui-font-family")) ?? "system",
  monoFontFamily: normalizeMonoFontFamily(storageGet("nx-mono-font-family")) ?? "sf-mono",
  fontSizePx: Math.min(20, Math.max(12, Number(storageGet("nx-font-size")) || 14)),
  density: normalizeDensity(storageGet("nx-ui-density")) ?? "comfortable",
  uiMaterial: normalizeUiMaterial(storageGet("nx-ui-material")) ?? "liquid-glass",
  focusStyle: normalizeFocusStyle(storageGet("nx-focus-style")) ?? "soft",
  composerDensity: normalizeComposerDensity(storageGet("nx-composer-density")) ?? "comfortable",
  reduceMotion: storageGet("nx-reduce-motion") === "true", osResolvedTheme: osTheme(),
};
const subscribe = (listener: () => void) => { listeners.add(listener); return () => { listeners.delete(listener); }; };
const getSnapshot = () => snapshot;
function commit(patch: Partial<Snapshot>): void {
  snapshot = { ...snapshot, ...patch };
  const root = typeof document === "undefined" ? null : document.documentElement;
  if (root) {
    root.dataset.theme = snapshot.themePreference === "auto" ? snapshot.osResolvedTheme : snapshot.themePreference;
    root.dataset.themeMode = snapshot.themePreference; root.dataset.themePreset = snapshot.themePreset; root.dataset.density = snapshot.density;
    root.dataset.material = snapshot.uiMaterial; root.dataset.focusStyle = snapshot.focusStyle; root.dataset.composerDensity = snapshot.composerDensity;
    root.dataset.reduceMotion = String(snapshot.reduceMotion);
    root.style.setProperty("--nx-font-sans", UI_FONT_STACKS[snapshot.uiFontFamily]); root.style.setProperty("--nx-font-mono", MONO_FONT_STACKS[snapshot.monoFontFamily]); root.style.setProperty("--nx-chat-font-size", `${snapshot.fontSizePx}px`);
  }
  storageSet("nx-theme-preference", snapshot.themePreference); storageSet("nx-theme-preset", snapshot.themePreset);
  storageSet("nx-ui-font-family", snapshot.uiFontFamily); storageSet("nx-mono-font-family", snapshot.monoFontFamily); storageSet("nx-font-size", String(snapshot.fontSizePx)); storageSet("nx-ui-density", snapshot.density);
  storageSet("nx-ui-material", snapshot.uiMaterial); storageSet("nx-focus-style", snapshot.focusStyle); storageSet("nx-composer-density", snapshot.composerDensity); storageSet("nx-reduce-motion", String(snapshot.reduceMotion));
  listeners.forEach((listener) => listener());
}
let initialized = false;
function initialize(): void {
  if (initialized) return;
  initialized = true;
  const media = typeof window !== "undefined" && typeof window.matchMedia === "function" ? window.matchMedia("(prefers-color-scheme: dark)") : null;
  if (media) commit({ osResolvedTheme: media.matches ? "dark" : "light" }); else commit({});
  media?.addEventListener("change", (event) => commit({ osResolvedTheme: event.matches ? "dark" : "light" }));
  void nexusBridge.listenNativeThemeChange((theme) => commit({ osResolvedTheme: theme })).catch(() => {});
  const keys: Array<[keyof Snapshot, string, Normalizer<unknown>]> = [
    ["themePreference", "ui.theme", normalizeThemePreference], ["themePreset", "ui.theme_preset", normalizeThemePreset], ["uiFontFamily", "ui.font_family", normalizeUiFontFamily], ["monoFontFamily", "ui.mono_font_family", normalizeMonoFontFamily],
    ["fontSizePx", "ui.font_size", (value) => typeof value === "number" ? Math.min(20, Math.max(12, Math.round(value))) : null], ["density", "ui.density", normalizeDensity],
    ["uiMaterial", "ui.material", normalizeUiMaterial], ["focusStyle", "ui.focus_style", normalizeFocusStyle], ["composerDensity", "ui.composer_density", normalizeComposerDensity], ["reduceMotion", "ui.reduce_motion", (value) => typeof value === "boolean" ? value : null],
  ];
  void Promise.all(keys.map(([, key]) => nexusBridge.getConfig(key).catch(() => null))).then((values) => {
    const patch: Partial<Snapshot> = {};
    values.forEach((result, index) => { if (result?.kind !== "config_value") return; const [field, , normalize] = keys[index]; const value = normalize(result.value); if (value !== null) Object.assign(patch, { [field]: value }); });
    if (Object.keys(patch).length) commit(patch);
  });
}

export function useAppearance() {
  const state = useSyncExternalStore(subscribe, getSnapshot, getSnapshot);
  useEffect(initialize, []);
  useEffect(() => {
    if (typeof window === "undefined" || typeof window.matchMedia !== "function") return;
    const media = window.matchMedia("(prefers-color-scheme: dark)");
    const sync = (event: MediaQueryListEvent) => commit({ osResolvedTheme: event.matches ? "dark" : "light" });
    commit({ osResolvedTheme: media.matches ? "dark" : "light" });
    media.addEventListener("change", sync);
    return () => media.removeEventListener("change", sync);
  }, []);
  useEffect(() => { void nexusBridge.setNativeWindowAppearance(state.themePreference).catch(() => {}); }, [state.themePreference]);
  const save = useCallback(<K extends keyof Snapshot>(field: K, key: string, value: Snapshot[K]) => { commit({ [field]: value }); void nexusBridge.setConfig(key, value).catch(() => {}); }, []);
  const setThemePreference = useCallback((value: ThemePreference) => save("themePreference", "ui.theme", value), [save]);
  const setThemePreset = useCallback((value: ThemePreset) => { save("themePreset", "ui.theme_preset", value); if (value === "paper-light") save("themePreference", "ui.theme", "light"); }, [save]);
  const setUiFontFamily = useCallback((value: UiFontFamily) => save("uiFontFamily", "ui.font_family", value), [save]);
  const setMonoFontFamily = useCallback((value: MonoFontFamily) => save("monoFontFamily", "ui.mono_font_family", value), [save]);
  const setFontSizePx = useCallback((value: number) => save("fontSizePx", "ui.font_size", Math.min(20, Math.max(12, Math.round(value)))), [save]);
  const setDensity = useCallback((value: UiDensity) => save("density", "ui.density", value), [save]);
  const setUiMaterial = useCallback((value: UiMaterial) => save("uiMaterial", "ui.material", value), [save]);
  const setFocusStyle = useCallback((value: FocusStyle) => save("focusStyle", "ui.focus_style", value), [save]);
  const setComposerDensity = useCallback((value: ComposerDensity) => save("composerDensity", "ui.composer_density", value), [save]);
  const setReduceMotion = useCallback((value: boolean) => save("reduceMotion", "ui.reduce_motion", value), [save]);
  const cycleThemePreference = useCallback(() => { const next = state.themePreference === "auto" ? "dark" : state.themePreference === "dark" ? "light" : "auto"; save("themePreference", "ui.theme", next); }, [save, state.themePreference]);
  return { ...state, resolvedTheme: state.themePreference === "auto" ? state.osResolvedTheme : state.themePreference, setThemePreference, setThemePreset, setUiFontFamily, setMonoFontFamily, setFontSizePx, setDensity, setUiMaterial, setFocusStyle, setComposerDensity, setReduceMotion, cycleThemePreference };
}
