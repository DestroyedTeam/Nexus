/**
 * Nexus Desktop — Three-Scene Built-in Dynamic Wallpaper Engine (Phase 4 · v0.2.0-M4)
 *
 * Supports independent wallpaper configs across 3 scenes:
 * - `startup`      : Launch Welcome Screen
 * - `project_init` : New Project Wizard / Init Flow
 * - `workspace`    : Main Workbench Canvas
 *
 * Includes 6 curated dual-theme presets, strict media URL validation,
 * and GPU / reduced-motion / visibility-aware frame throttling decisions.
 */

export type WallpaperScene = "startup" | "project_init" | "workspace";

export type WallpaperMode = "none" | "solid" | "gradient" | "image" | "video" | "canvas";

export type CanvasShaderPreset =
  | "aurora_mesh"
  | "neural_grid"
  | "liquid_prism"
  | "starfield_drift";

export type GpuBudgetLevel = "low" | "balanced" | "high";

export type PerformanceProfileId = "eco_battery" | "balanced_flagship" | "geek_max";

export type PerformanceProfileSetting = PerformanceProfileId | "custom";

export interface SceneWallpaperConfig {
  mode: WallpaperMode;
  presetId?: string;
  solidColor: string;
  gradientCss: string;
  mediaUrl: string;
  canvasPreset: CanvasShaderPreset;
  opacity: number;
  blurPx: number;
  scrimOpacity: number;
  animate: boolean;
  fpsCap: number;
}

export type AllSceneWallpapers = Record<WallpaperScene, SceneWallpaperConfig>;

export interface WallpaperPresetMeta {
  id: string;
  nameZh: string;
  nameEn: string;
  descZh: string;
  descEn: string;
  swatches: [string, string, string];
  recommendedTheme: "dark" | "light" | "both";
  lightGradientCss: string;
  lightSolidColor: string;
  config: SceneWallpaperConfig;
}

export interface WallpaperMediaValidationResult {
  valid: boolean;
  normalizedUrl: string;
  protocol?: string;
  reason?: string;
}

export type AnimationPauseReason =
  | "none"
  | "mode_static"
  | "disabled"
  | "reduce_motion"
  | "gpu_low"
  | "document_hidden";

export interface EffectiveAnimationResolution {
  shouldAnimate: boolean;
  effectiveFps: number;
  pausedReason: AnimationPauseReason;
}

export interface PerformancePresetMeta {
  id: PerformanceProfileId;
  nameZh: string;
  nameEn: string;
  taglineZh: string;
  taglineEn: string;
  chipsZh: string[];
  chipsEn: string[];
  material: "liquid-glass" | "neural-console";
  density: "comfortable" | "compact";
  reduceMotion: boolean;
  gpuBudget: GpuBudgetLevel;
  subagentMaxConcurrent: number;
  subagentMaxDepth: number;
  subagentMaxTotal: number;
  compactionThresholdPct: number;
  wallpapers: AllSceneWallpapers;
}

export const WALLPAPER_SCENES: ReadonlyArray<{
  id: WallpaperScene;
  labelZh: string;
  labelEn: string;
  descZh: string;
  descEn: string;
}> = [
  {
    id: "startup",
    labelZh: "启动欢迎页",
    labelEn: "Startup Welcome",
    descZh: "冷启动首屏与快速进入工作区时的沉浸背景",
    descEn: "Ambient canvas behind the launch welcome view",
  },
  {
    id: "project_init",
    labelZh: "新建项目向导",
    labelEn: "Project Wizard",
    descZh: "初始化仓库、克隆与工作区脚手架时的视觉底幕",
    descEn: "Focused backdrop while creating or importing projects",
  },
  {
    id: "workspace",
    labelZh: "工作区主画布",
    labelEn: "Main Workspace",
    descZh: "日常对话、代码审查与终端协作的低干扰护眼背景",
    descEn: "Low-glare ambient layer behind chat, code, and consoles",
  },
];

export const CANVAS_SHADER_OPTIONS: ReadonlyArray<{
  id: CanvasShaderPreset;
  labelZh: string;
  labelEn: string;
}> = [
  { id: "aurora_mesh", labelZh: "Tahoe 极光流体 (Aurora Mesh)", labelEn: "Aurora Mesh" },
  { id: "liquid_prism", labelZh: "液态棱镜折射 (Liquid Prism)", labelEn: "Liquid Prism" },
  { id: "neural_grid", labelZh: "神经微视差网格 (Neural Grid)", labelEn: "Neural Grid" },
  { id: "starfield_drift", labelZh: "深空缓漂星尘 (Starfield Drift)", labelEn: "Starfield Drift" },
];

export const WALLPAPER_PRESETS: ReadonlyArray<WallpaperPresetMeta> = [
  {
    id: "tahoe_aurora",
    nameZh: "Tahoe 极光玻璃",
    nameEn: "Tahoe Aurora",
    descZh: "柔和青蓝与紫罗兰极光漫射，暗/亮双主题皆通透克制",
    descEn: "Soft cyan-indigo aurora ribbons tuned for high text legibility",
    swatches: ["#0d1b2a", "#2563eb", "#6366f1"],
    recommendedTheme: "both",
    lightSolidColor: "#eef4fb",
    lightGradientCss:
      "radial-gradient(ellipse 80% 65% at 18% 15%, rgba(56, 189, 248, 0.24), transparent 62%), radial-gradient(ellipse 75% 60% at 84% 22%, rgba(99, 102, 241, 0.2), transparent 60%), radial-gradient(ellipse 70% 65% at 50% 92%, rgba(16, 185, 129, 0.14), transparent 65%), linear-gradient(155deg, #f3f7fc 0%, #eef2fb 50%, #f5f8fc 100%)",
    config: {
      mode: "canvas",
      presetId: "tahoe_aurora",
      solidColor: "#0e1522",
      gradientCss:
        "radial-gradient(ellipse 80% 62% at 18% 16%, rgba(56, 189, 248, 0.28), transparent 60%), radial-gradient(ellipse 74% 58% at 82% 24%, rgba(99, 102, 241, 0.26), transparent 58%), radial-gradient(ellipse 68% 60% at 52% 90%, rgba(16, 185, 129, 0.16), transparent 62%), linear-gradient(160deg, #0b101b 0%, #101726 52%, #0c121e 100%)",
      mediaUrl: "",
      canvasPreset: "aurora_mesh",
      opacity: 0.72,
      blurPx: 0,
      scrimOpacity: 0.28,
      animate: true,
      fpsCap: 30,
    },
  },
  {
    id: "midnight_prism",
    nameZh: "午夜棱镜",
    nameEn: "Midnight Prism",
    descZh: "macOS Liquid Glass 折射光斑，流光细腻不刺眼",
    descEn: "Refractive prism caustics inspired by liquid glass optics",
    swatches: ["#111322", "#3b82f6", "#a855f7"],
    recommendedTheme: "both",
    lightSolidColor: "#f2f1fb",
    lightGradientCss:
      "radial-gradient(circle at 24% 24%, rgba(59, 130, 246, 0.2), transparent 55%), radial-gradient(circle at 78% 30%, rgba(168, 85, 247, 0.18), transparent 55%), radial-gradient(circle at 50% 82%, rgba(236, 72, 153, 0.12), transparent 58%), linear-gradient(145deg, #f7f8fc 0%, #f1effa 55%, #f6f8fd 100%)",
    config: {
      mode: "canvas",
      presetId: "midnight_prism",
      solidColor: "#101220",
      gradientCss:
        "radial-gradient(circle at 22% 22%, rgba(59, 130, 246, 0.26), transparent 52%), radial-gradient(circle at 78% 32%, rgba(168, 85, 247, 0.24), transparent 54%), radial-gradient(circle at 48% 84%, rgba(236, 72, 153, 0.14), transparent 56%), linear-gradient(145deg, #0b0d17 0%, #13162a 55%, #0c0e19 100%)",
      mediaUrl: "",
      canvasPreset: "liquid_prism",
      opacity: 0.74,
      blurPx: 0,
      scrimOpacity: 0.3,
      animate: true,
      fpsCap: 30,
    },
  },
  {
    id: "neural_blueprint",
    nameZh: "神经蓝图",
    nameEn: "Neural Blueprint",
    descZh: "微视差极客点阵连线，适合高密度架构推演与工程工作台",
    descEn: "Subtle interactive vector lattice for high-density engineering",
    swatches: ["#0b1320", "#0ea5e9", "#38bdf8"],
    recommendedTheme: "both",
    lightSolidColor: "#eef4f9",
    lightGradientCss:
      "radial-gradient(ellipse 75% 60% at 50% 0%, rgba(14, 165, 233, 0.16), transparent 64%), linear-gradient(180deg, #f3f7fb 0%, #eaf1f8 100%)",
    config: {
      mode: "canvas",
      presetId: "neural_blueprint",
      solidColor: "#0a111c",
      gradientCss:
        "radial-gradient(ellipse 75% 60% at 50% 0%, rgba(14, 165, 233, 0.2), transparent 64%), linear-gradient(180deg, #090f18 0%, #0d1624 100%)",
      mediaUrl: "",
      canvasPreset: "neural_grid",
      opacity: 0.68,
      blurPx: 0,
      scrimOpacity: 0.26,
      animate: true,
      fpsCap: 30,
    },
  },
  {
    id: "obsidian_minimal",
    nameZh: "黑曜极简",
    nameEn: "Obsidian Minimal",
    descZh: "零 GPU 动画开销的纯净中性墨色，专注代码与长文阅读",
    descEn: "Zero-animation matte neutral surface for maximum battery life",
    swatches: ["#0d1016", "#161b24", "#2a3140"],
    recommendedTheme: "both",
    lightSolidColor: "#f5f6f9",
    lightGradientCss: "linear-gradient(180deg, #f7f8fa 0%, #f1f3f7 100%)",
    config: {
      mode: "solid",
      presetId: "obsidian_minimal",
      solidColor: "#0e1117",
      gradientCss: "linear-gradient(180deg, #0e1117 0%, #121620 100%)",
      mediaUrl: "",
      canvasPreset: "aurora_mesh",
      opacity: 0.92,
      blurPx: 0,
      scrimOpacity: 0.14,
      animate: false,
      fpsCap: 15,
    },
  },
  {
    id: "alpine_mist",
    nameZh: "雪山晨雾",
    nameEn: "Alpine Mist",
    descZh: "多点柔和晨雾渐变，浅色主题绝配，深色下自动转为月光霜蓝",
    descEn: "Airy alpine mist gradient tuned for Light theme, moonlit in Dark",
    swatches: ["#e6f0fa", "#d8ecff", "#e8f5ee"],
    recommendedTheme: "light",
    lightSolidColor: "#f2f6fb",
    lightGradientCss:
      "radial-gradient(ellipse 85% 68% at 15% 18%, rgba(125, 211, 252, 0.34), transparent 62%), radial-gradient(ellipse 75% 62% at 86% 24%, rgba(165, 180, 252, 0.28), transparent 60%), radial-gradient(ellipse 72% 58% at 52% 94%, rgba(110, 231, 183, 0.24), transparent 65%), linear-gradient(160deg, #f8fbff 0%, #edf4fb 50%, #f4faf7 100%)",
    config: {
      mode: "gradient",
      presetId: "alpine_mist",
      solidColor: "#141d29",
      gradientCss:
        "radial-gradient(ellipse 85% 68% at 15% 18%, rgba(56, 189, 248, 0.22), transparent 62%), radial-gradient(ellipse 75% 62% at 86% 24%, rgba(129, 140, 248, 0.2), transparent 60%), radial-gradient(ellipse 72% 58% at 52% 94%, rgba(52, 211, 153, 0.15), transparent 65%), linear-gradient(160deg, #101722 0%, #152030 50%, #111b26 100%)",
      mediaUrl: "",
      canvasPreset: "aurora_mesh",
      opacity: 0.85,
      blurPx: 0,
      scrimOpacity: 0.18,
      animate: true,
      fpsCap: 30,
    },
  },
  {
    id: "deep_cosmos",
    nameZh: "深空星尘",
    nameEn: "Deep Cosmos",
    descZh: "微光星尘缓漂与深邃宇宙景深，沉浸且绝不抢夺文字焦点",
    descEn: "Calm drifting micro-starfield with subtle depth parallax",
    swatches: ["#070913", "#1e1b4b", "#38bdf8"],
    recommendedTheme: "dark",
    lightSolidColor: "#eef2f8",
    lightGradientCss:
      "radial-gradient(ellipse 76% 60% at 25% 20%, rgba(99, 102, 241, 0.16), transparent 62%), radial-gradient(ellipse 70% 58% at 80% 78%, rgba(56, 189, 248, 0.16), transparent 62%), linear-gradient(160deg, #f3f6fc 0%, #ebeff8 100%)",
    config: {
      mode: "canvas",
      presetId: "deep_cosmos",
      solidColor: "#070912",
      gradientCss:
        "radial-gradient(ellipse 76% 60% at 25% 20%, rgba(79, 70, 229, 0.24), transparent 62%), radial-gradient(ellipse 70% 58% at 80% 78%, rgba(14, 165, 233, 0.18), transparent 62%), linear-gradient(160deg, #060811 0%, #0d1024 55%, #070a14 100%)",
      mediaUrl: "",
      canvasPreset: "starfield_drift",
      opacity: 0.78,
      blurPx: 0,
      scrimOpacity: 0.32,
      animate: true,
      fpsCap: 30,
    },
  },
];

export function getWallpaperPresetById(presetId: string | undefined): WallpaperPresetMeta | null {
  if (!presetId) return null;
  return WALLPAPER_PRESETS.find((p) => p.id === presetId) ?? null;
}

export function clampWallpaperConfig(config: SceneWallpaperConfig): SceneWallpaperConfig {
  const opacity = Number.isFinite(config.opacity) ? Math.min(1, Math.max(0, config.opacity)) : 0.7;
  const blurPx = Number.isFinite(config.blurPx) ? Math.min(40, Math.max(0, Math.round(config.blurPx))) : 0;
  const scrimOpacity = Number.isFinite(config.scrimOpacity)
    ? Math.min(0.92, Math.max(0, config.scrimOpacity))
    : 0.28;
  const fpsCap = Number.isFinite(config.fpsCap)
    ? Math.min(60, Math.max(15, Math.round(config.fpsCap)))
    : 30;

  return {
    ...config,
    opacity: Math.round(opacity * 100) / 100,
    blurPx,
    scrimOpacity: Math.round(scrimOpacity * 100) / 100,
    fpsCap,
  };
}

export function applyPresetToSceneConfig(
  presetId: string,
  overrides?: Partial<SceneWallpaperConfig>
): SceneWallpaperConfig {
  const preset = getWallpaperPresetById(presetId) ?? WALLPAPER_PRESETS[0];
  return clampWallpaperConfig({
    ...preset.config,
    ...(overrides ?? {}),
    presetId: preset.id,
  });
}

export function createDefaultSceneWallpapers(): AllSceneWallpapers {
  return {
    startup: applyPresetToSceneConfig("tahoe_aurora", {
      opacity: 0.8,
      scrimOpacity: 0.24,
      fpsCap: 30,
    }),
    project_init: applyPresetToSceneConfig("neural_blueprint", {
      opacity: 0.72,
      scrimOpacity: 0.28,
      fpsCap: 30,
    }),
    workspace: applyPresetToSceneConfig("tahoe_aurora", {
      opacity: 0.48,
      scrimOpacity: 0.38,
      fpsCap: 30,
    }),
  };
}

export const DEFAULT_SCENE_WALLPAPERS: AllSceneWallpapers = createDefaultSceneWallpapers();

export const PERFORMANCE_PRESETS: ReadonlyArray<PerformancePresetMeta> = [
  {
    id: "eco_battery",
    nameZh: "轻量省电",
    nameEn: "Eco Battery",
    taglineZh: "零模糊 · 静态护航 · 极致续航",
    taglineEn: "Zero blur · Static backdrop · Max battery",
    chipsZh: ["Neural Console", "动效暂停", "低 GPU", "子代理 2 / L2"],
    chipsEn: ["Neural Console", "Static", "Low GPU", "SubAgents 2 / L2"],
    material: "neural-console",
    density: "comfortable",
    reduceMotion: true,
    gpuBudget: "low",
    subagentMaxConcurrent: 2,
    subagentMaxDepth: 2,
    subagentMaxTotal: 12,
    compactionThresholdPct: 75,
    wallpapers: {
      startup: applyPresetToSceneConfig("obsidian_minimal", { animate: false, fpsCap: 15 }),
      project_init: applyPresetToSceneConfig("obsidian_minimal", { animate: false, fpsCap: 15 }),
      workspace: applyPresetToSceneConfig("obsidian_minimal", {
        mode: "none",
        animate: false,
        fpsCap: 15,
      }),
    },
  },
  {
    id: "balanced_flagship",
    nameZh: "均衡旗舰",
    nameEn: "Balanced Flagship",
    taglineZh: "Tahoe 液态玻璃 · 30fps 优雅律动",
    taglineEn: "Tahoe Liquid Glass · Smooth 30fps ambient motion",
    chipsZh: ["Liquid Glass", "30fps 动态壁纸", "均衡 GPU", "子代理 6 / L3"],
    chipsEn: ["Liquid Glass", "30fps Canvas", "Balanced GPU", "SubAgents 6 / L3"],
    material: "liquid-glass",
    density: "comfortable",
    reduceMotion: false,
    gpuBudget: "balanced",
    subagentMaxConcurrent: 6,
    subagentMaxDepth: 3,
    subagentMaxTotal: 24,
    compactionThresholdPct: 82,
    wallpapers: createDefaultSceneWallpapers(),
  },
  {
    id: "geek_max",
    nameZh: "极客全开",
    nameEn: "Geek Max",
    taglineZh: "60fps 交互着色器 · 高密度信息流",
    taglineEn: "60fps interactive shaders · Compact high-density telemetry",
    chipsZh: ["60fps 交互壁纸", "高密度紧凑", "高 GPU", "子代理 10 / L5 · 90% 上下文"],
    chipsEn: ["60fps Interactive", "Compact Density", "High GPU", "SubAgents 10 / L5 · 90%"],
    material: "liquid-glass",
    density: "compact",
    reduceMotion: false,
    gpuBudget: "high",
    subagentMaxConcurrent: 10,
    subagentMaxDepth: 5,
    subagentMaxTotal: 48,
    compactionThresholdPct: 90,
    wallpapers: {
      startup: applyPresetToSceneConfig("midnight_prism", {
        opacity: 0.84,
        scrimOpacity: 0.22,
        animate: true,
        fpsCap: 60,
      }),
      project_init: applyPresetToSceneConfig("neural_blueprint", {
        opacity: 0.78,
        scrimOpacity: 0.24,
        animate: true,
        fpsCap: 60,
      }),
      workspace: applyPresetToSceneConfig("deep_cosmos", {
        opacity: 0.62,
        scrimOpacity: 0.34,
        animate: true,
        fpsCap: 60,
      }),
    },
  },
];

const SAFE_RASTER_DATA_IMAGE_RE =
  /^data:image\/(png|jpeg|jpg|webp|gif|avif|bmp);base64,[a-zA-Z0-9+/=\s]+$/i;

const DANGEROUS_PROTOCOL_RE = /^(javascript|vbscript|data:text|data:application|data:image\/svg)/i;

/**
 * Validates wallpaper media URLs strictly:
 * - Allows `https://`, `asset://`, `tauri://`, `blob:`, safe raster `data:image/*`,
 *   `file://` local image/video assets, and local loopback `http://127.0.0.1` / `http://localhost`.
 * - Rejects `javascript:`, `vbscript:`, `data:text/*`, SVG scripts, and malformed schemes.
 */
export function validateWallpaperMediaUrl(rawUrl: string): WallpaperMediaValidationResult {
  const trimmed = (rawUrl ?? "").trim();
  if (!trimmed) {
    return { valid: false, normalizedUrl: "", reason: "empty_url" };
  }

  // Reject control characters or embedded whitespace injection
  if (/[\u0000-\u001f\u007f]/.test(trimmed)) {
    return { valid: false, normalizedUrl: "", reason: "control_chars" };
  }

  const lower = trimmed.toLowerCase();
  if (DANGEROUS_PROTOCOL_RE.test(lower)) {
    return { valid: false, normalizedUrl: "", reason: "unsafe_protocol" };
  }

  if (lower.startsWith("data:image/")) {
    if (SAFE_RASTER_DATA_IMAGE_RE.test(trimmed)) {
      return { valid: true, normalizedUrl: trimmed, protocol: "data:" };
    }
    return { valid: false, normalizedUrl: "", reason: "unsafe_data_image" };
  }

  if (lower.startsWith("blob:")) {
    // Allow standard blob URLs (blob:https://..., blob:tauri://..., blob:http://localhost...)
    if (/^blob:(https?:|tauri:|asset:|null)/i.test(trimmed)) {
      return { valid: true, normalizedUrl: trimmed, protocol: "blob:" };
    }
    return { valid: false, normalizedUrl: "", reason: "invalid_blob_url" };
  }

  try {
    const parsed = new URL(trimmed);
    const proto = parsed.protocol.toLowerCase();
    if (proto === "https:" || proto === "asset:" || proto === "tauri:" || proto === "file:") {
      return { valid: true, normalizedUrl: parsed.href, protocol: proto };
    }
    if (
      proto === "http:" &&
      (parsed.hostname === "127.0.0.1" || parsed.hostname === "localhost")
    ) {
      return { valid: true, normalizedUrl: parsed.href, protocol: proto };
    }
    return { valid: false, normalizedUrl: "", protocol: proto, reason: "unsupported_protocol" };
  } catch {
    return { valid: false, normalizedUrl: "", reason: "malformed_url" };
  }
}

/**
 * Determines whether a scene wallpaper should animate and at what FPS ceiling.
 * Automatically pauses when reduced motion is requested, GPU budget is low,
 * the document is hidden, or the mode is inherently static.
 */
export function resolveEffectiveAnimation(
  config: SceneWallpaperConfig,
  reduceMotion: boolean,
  gpuBudget: GpuBudgetLevel,
  isDocumentHidden: boolean
): EffectiveAnimationResolution {
  if (config.mode === "none" || config.mode === "solid" || config.mode === "image") {
    return { shouldAnimate: false, effectiveFps: 0, pausedReason: "mode_static" };
  }
  if (!config.animate) {
    return { shouldAnimate: false, effectiveFps: 0, pausedReason: "disabled" };
  }
  if (reduceMotion) {
    return { shouldAnimate: false, effectiveFps: 0, pausedReason: "reduce_motion" };
  }
  if (gpuBudget === "low") {
    return { shouldAnimate: false, effectiveFps: 0, pausedReason: "gpu_low" };
  }
  if (isDocumentHidden) {
    return { shouldAnimate: false, effectiveFps: 0, pausedReason: "document_hidden" };
  }

  const budgetCeiling = gpuBudget === "high" ? 60 : 30;
  const requestedCap = Number.isFinite(config.fpsCap) ? Math.max(15, Math.round(config.fpsCap)) : 30;
  return {
    shouldAnimate: true,
    effectiveFps: Math.min(requestedCap, budgetCeiling),
    pausedReason: "none",
  };
}

export function resolveThemeAwareGradient(
  config: SceneWallpaperConfig,
  resolvedTheme: "dark" | "light"
): string {
  const preset = getWallpaperPresetById(config.presetId);
  if (resolvedTheme === "light" && preset) {
    return preset.lightGradientCss;
  }
  if (config.gradientCss && config.gradientCss.trim().length > 0) {
    return config.gradientCss;
  }
  return resolvedTheme === "light"
    ? WALLPAPER_PRESETS[4].lightGradientCss
    : WALLPAPER_PRESETS[0].config.gradientCss;
}

export function resolveThemeAwareSolid(
  config: SceneWallpaperConfig,
  resolvedTheme: "dark" | "light"
): string {
  const preset = getWallpaperPresetById(config.presetId);
  if (resolvedTheme === "light" && preset && config.solidColor === preset.config.solidColor) {
    return preset.lightSolidColor;
  }
  return config.solidColor || (resolvedTheme === "light" ? "#f4f6fa" : "#0e1117");
}
