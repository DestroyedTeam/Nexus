import React, { useEffect, useMemo, useRef, useState } from "react";
import {
  Activity,
  AlertTriangle,
  AppWindow,
  BarChart3,
  BatteryCharging,
  Blocks,
  Bot,
  CalendarClock,
  Check,
  CircleDot,
  Copy,
  Cpu,
  Database,
  Fingerprint,
  Flame,
  GitBranch,
  GitPullRequest,
  History,
  Image as ImageIcon,
  Info,
  Layers,
  Loader2,
  Lock,
  MessageSquareWarning,
  Monitor,
  Moon,
  Palette,
  Plug,
  Plus,
  RefreshCw,
  RotateCcw,
  Server,
  Shield,
  ShieldAlert,
  ShieldCheck,
  SlidersHorizontal,
  Sparkles,
  Stethoscope,
  Sun,
  Trash2,
  X,
} from "lucide-react";
import { axProps } from "../lib/axContract";
import {
  MODEL_OPTIONS,
  MODEL_ROLE_SLOTS,
  VAULT_CREDENTIAL_SLOTS,
  type Dictionary,
  type Locale,
} from "../lib/i18n";
import {
  THEME_PRESETS,
  type MonoFontFamily,
  type ThemePreference,
  type ThemePreset,
  type UiDensity,
  type UiFontFamily,
  useAppearance,
} from "../lib/useAppearance";
import { nexusBridge } from "../lib/tauriBridge";
import {
  CANVAS_SHADER_OPTIONS,
  DEFAULT_SCENE_WALLPAPERS,
  PERFORMANCE_PRESETS,
  WALLPAPER_PRESETS,
  WALLPAPER_SCENES,
  applyPresetToSceneConfig,
  clampWallpaperConfig,
  resolveThemeAwareSolid,
  validateWallpaperMediaUrl,
  type AllSceneWallpapers,
  type CanvasShaderPreset,
  type GpuBudgetLevel,
  type PerformanceProfileId,
  type PerformanceProfileSetting,
  type SceneWallpaperConfig,
  type WallpaperMode,
  type WallpaperScene,
} from "../lib/wallpaperEngine";
import type {
  BiometricCapabilityInfo,
  ConfigFieldMeta,
  ConfigRevisionSummary,
  L2SecurityPolicyState,
  ModelOptionSchema,
  ModelRole,
  PermissionDecision,
  PermissionMode,
  ProviderHealthEntry,
  SecretSidecarSummary,
  ServerResponse,
  ToolPermissionRule,
  TouchIdUnlockReceipt,
} from "../lib/wireProtocol";
import { EntityMonogramTile, resolveEntityMonogram } from "./EntityMonogramTile";
import { GlassSelect } from "./GlassSelect";
import { WallpaperLayer } from "./WallpaperLayer";

export type SettingsTab =
  | "appearance"
  | "models"
  | "subagents"
  | "git_defaults"
  | "permissions"
  | "daemon_mcp"
  | "history";

export interface SettingsConfigCatalogItem {
  path: string;
  apply_mode?: "hot_reload" | "restart_required";
  risk_level?: string;
  description?: string;
  category?: string;
}

export interface SettingsSubagentGovernance {
  max_depth: number;
  max_concurrent_per_session: number;
  max_total_per_session: number;
}

export interface SettingsModalProps {
  open: boolean;
  dict: Dictionary;
  locale: Locale;
  themePreference: ThemePreference;
  themePreset: ThemePreset;
  uiFontFamily: UiFontFamily;
  monoFontFamily: MonoFontFamily;
  fontSizePx: number;
  density: UiDensity;
  modelRoles: Record<ModelRole, string>;
  magpieBaseUrl: string;
  fallbackChain: string;
  maxRetries: number;
  circuitBreakerThreshold: number;
  defaultPermissionMode: PermissionMode;
  permissionRules: ToolPermissionRule[];
  providerHealth: ProviderHealthEntry[];
  biometrics: BiometricCapabilityInfo;
  unlockReceipt: TouchIdUnlockReceipt | null;
  policyState: L2SecurityPolicyState;
  sidecars: SecretSidecarSummary[];
  configHistory: ConfigRevisionSummary[];
  currentConfigRev: number;
  onClose: () => void;
  onSelectTheme: (mode: ThemePreference) => void;
  onSelectThemePreset: (preset: ThemePreset) => void;
  onSelectUiFont: (font: UiFontFamily) => void;
  onSelectMonoFont: (font: MonoFontFamily) => void;
  onSelectLocale: (locale: Locale) => void;
  onChangeFontSize: (size: number) => void;
  onSelectDensity: (density: UiDensity) => void;
  onSelectRoleModel: (role: ModelRole, modelId: string) => void;
  onSaveMagpieBaseUrl: (url: string) => Promise<void>;
  onSaveResilience: (fallback: string, retries: number, threshold: number) => Promise<void>;
  onSelectDefaultPermissionMode: (mode: PermissionMode) => void;
  onUpsertPermissionRule: (rule: ToolPermissionRule) => Promise<void>;
  onDeletePermissionRule: (ruleId: string) => Promise<void>;
  onRollbackConfig: (targetRev: number) => Promise<void>;
  onSealSecret: (credId: string, providerScope: string, secretValue: string) => Promise<void>;
  onAuthenticateTouchId: (preferDevFallback: boolean) => Promise<void>;
  onToggleL2Policy: (field: string, enabled: boolean) => Promise<void>;

  // Phase 4 (v0.2.0-M4) optional stratified props (100% backward-compatible)
  initialTab?: SettingsTab;
  requestedTab?: { tab: SettingsTab; nonce: number } | null;
  performanceProfile?: PerformanceProfileSetting;
  gpuBudget?: GpuBudgetLevel;
  wallpapers?: AllSceneWallpapers;
  onChangeWallpaper?: (scene: WallpaperScene, next: SceneWallpaperConfig) => void;
  onApplyPreset?: (presetId: PerformanceProfileId) => Promise<void> | void;
  onChangeGpuBudget?: (budget: GpuBudgetLevel) => void;
  pendingRestartKeys?: string[];
  onRestartDaemon?: () => Promise<boolean | void> | boolean | void;
  configCatalog?: SettingsConfigCatalogItem[];
  subagentGovernance?: SettingsSubagentGovernance;
  onSaveSubagentGovernance?: (cfg: SettingsSubagentGovernance) => Promise<void> | void;
  onOpenAbout?: () => void;
  onOpenFeedback?: () => void;
  onOpenMarketplace?: () => void;
  onOpenRag?: () => void;
  onOpenPrConsole?: () => void;
  onOpenIssueConsole?: () => void;
  onOpenUsage?: () => void;
  onOpenUsageLeaderboard?: () => void;
  onOpenScheduledTasks?: () => void;
  outputDisclosure?: "compact" | "balanced" | "verbose";
  onChangeOutputDisclosure?: (level: "compact" | "balanced" | "verbose") => void;
  transportMode?: "live_uds" | "loopback_wire" | "offline";
  connectionStatus?: "connected" | "reconnecting" | "disconnected";
  daemonVersion?: string;
  daemonBootId?: string | null;
  onRunDaemonDoctor?: () => Promise<string | void> | string | void;
  availableModels?: ModelOptionSchema[];
  modelCatalogSource?: "live" | "fallback";
  modelCatalogLoading?: boolean;
  onRefreshModels?: () => Promise<void> | void;
}

const FONT_SIZES = [12, 13, 14, 15, 16, 18, 20];
const UI_FONTS: ReadonlyArray<{ id: UiFontFamily; label: string }> = [
  { id: "system", label: "System SF Pro" },
  { id: "inter", label: "Inter" },
  { id: "geist", label: "Geist" },
  { id: "pingfang", label: "PingFang SC" },
];
const MONO_FONTS: ReadonlyArray<{ id: MonoFontFamily; label: string }> = [
  { id: "sf-mono", label: "SF Mono" },
  { id: "jetbrains-mono", label: "JetBrains Mono" },
  { id: "fira-code", label: "Fira Code" },
  { id: "menlo", label: "Menlo" },
];
const PERMISSION_MODES: ReadonlyArray<PermissionMode> = [
  "plan",
  "ask",
  "auto_edit",
  "full_access",
];
const DECISIONS: ReadonlyArray<PermissionDecision> = ["allow", "ask", "deny"];

const SOLID_COLOR_SWATCHES = [
  "#0e1117",
  "#131722",
  "#0f172a",
  "#161826",
  "#181614",
  "#eef4fb",
  "#f5f6f9",
  "#f4f6fa",
  "#fbfaf7",
];

const MCP_CAPABILITY_DOMAINS: ReadonlyArray<{
  key: string;
  zh: string;
  en: string;
  tools: number;
}> = [
  { key: "config", zh: "配置、预设与重启", en: "Config & Presets", tools: 12 },
  { key: "appearance", zh: "外观与三场景壁纸", en: "Appearance & Wallpapers", tools: 5 },
  { key: "sessions", zh: "会话、模型与富卡片", en: "Sessions & Models", tools: 10 },
  { key: "subagents", zh: "子代理树治理", en: "SubAgents", tools: 4 },
  { key: "git", zh: "项目、Git 与工作树", en: "Projects & Git", tools: 9 },
  { key: "github", zh: "PR & Issue 控制台", en: "PR & Issues", tools: 11 },
  { key: "scheduler", zh: "定时调度与 FinOps", en: "Scheduler & FinOps", tools: 8 },
  { key: "ecosystem", zh: "MCP、技能与市场", en: "Ecosystem", tools: 4 },
  { key: "feedback", zh: "诊断脱敏与自动提 Issue", en: "Diagnostics & Feedback", tools: 2 },
];

const COLD_START_POLICY_KEYS = new Set<string>([
  "seatbelt_strict_enforced",
  "offline_local_only_lock",
]);

function clampInt(val: number, min: number, max: number): number {
  if (!Number.isFinite(val)) return min;
  return Math.max(min, Math.min(max, Math.round(val)));
}

function formatModelContextWindow(tokens: number): string {
  if (tokens >= 1_000_000) return `${Math.round(tokens / 1_000_000)}M`;
  if (tokens >= 1000) return `${Math.round(tokens / 1000)}K`;
  return String(tokens);
}

interface InlineNoticeState {
  text: string;
  isError?: boolean;
}

function resolveConfigWriteError(
  resp: ServerResponse | { ok?: boolean; code?: string; message?: string; error?: string } | null | undefined,
  err: unknown,
  isEn: boolean
): string | null {
  if (err !== undefined && err !== null) {
    const raw = err instanceof Error ? err.message : String(err);
    return isEn ? `Save failed: ${raw}` : `保存失败：${raw}`;
  }
  if (!resp) {
    return isEn ? "Save failed: no response from daemon." : "保存失败：守护进程未返回响应。";
  }
  const maybeRecord = resp as {
    kind?: string;
    ok?: boolean;
    code?: string;
    message?: string;
    error?: string;
  };
  if (maybeRecord.kind === "error" || maybeRecord.ok === false) {
    const code = maybeRecord.code ?? "";
    const msg = maybeRecord.message ?? maybeRecord.error ?? "";
    const combined = `${code} ${msg}`.toLowerCase();
    if (combined.includes("l2") || combined.includes("forbidden")) {
      return isEn
        ? `Blocked by L2 security baseline (${code || "L2Forbidden"}): ${msg || "Unlock with Touch ID or update via secure local policy."}`
        : `受 L2 安全基线拦截（${code || "L2Forbidden"}）：${msg || "此项禁止直接写入，请通过 Touch ID 解锁或本地安全策略操作。"}`;
    }
    if (combined.includes("l1") || combined.includes("sensitive") || combined.includes("approval")) {
      return isEn
        ? `Human approval required (${code || "L1Sensitive"}): ${msg || "Please confirm this sensitive configuration change."}`
        : `需要人工审批确认（${code || "L1Sensitive"}）：${msg || "请在审批弹窗或安全策略面板确认此敏感配置变更。"}`;
    }
    const detail = [code, msg].filter(Boolean).join(": ");
    return isEn
      ? `Save rejected: ${detail || "unknown error"}`
      : `配置写入被拒绝：${detail || "未知错误"}`;
  }
  return null;
}

function formatGpuBudgetCaption(budget: GpuBudgetLevel, isEn: boolean): string {
  if (isEn) {
    if (budget === "low") return "Low GPU";
    if (budget === "high") return "High GPU";
    return "Balanced GPU";
  }
  if (budget === "low") return "低耗 GPU";
  if (budget === "high") return "高帧 GPU";
  return "均衡 GPU";
}

function formatWallpaperSceneMeta(cfg: SceneWallpaperConfig, isEn: boolean): string {
  if (cfg.mode === "none") return isEn ? "Off" : "已关闭";
  if (cfg.mode === "solid") return isEn ? "Solid" : "纯净单色";
  if (cfg.mode === "gradient") return isEn ? "Gradient" : "多点渐变";
  if (cfg.mode === "image") return isEn ? "Image" : "静态图片";
  if (cfg.mode === "video") return isEn ? "Video" : "循环视频";
  switch (cfg.canvasPreset) {
    case "aurora_mesh":
      return isEn ? "Aurora Mesh" : "极光流体";
    case "liquid_prism":
      return isEn ? "Liquid Prism" : "液态棱镜";
    case "neural_grid":
      return isEn ? "Neural Grid" : "神经网格";
    case "starfield_drift":
      return isEn ? "Starfield Drift" : "深空星尘";
    default:
      return cfg.canvasPreset;
  }
}

const ApplyModeBadge: React.FC<{
  mode: "hot_reload" | "restart_required";
  isEn: boolean;
}> = ({ mode, isEn }) => (
  <span
    className={`nx-apply-badge ${mode === "hot_reload" ? "is-hot-reload" : "is-restart-required"}`}
    data-apply-mode={mode}
  >
    {mode === "hot_reload"
      ? isEn
        ? "Hot Reload"
        : "即时生效"
      : isEn
        ? "Restart Required"
        : "需重启生效"}
  </span>
);

export const SettingsModal: React.FC<SettingsModalProps> = ({
  open,
  dict,
  locale,
  themePreference,
  themePreset,
  uiFontFamily,
  monoFontFamily,
  fontSizePx,
  density,
  modelRoles,
  magpieBaseUrl,
  fallbackChain,
  maxRetries,
  circuitBreakerThreshold,
  defaultPermissionMode,
  permissionRules,
  providerHealth,
  biometrics,
  unlockReceipt,
  policyState,
  sidecars,
  configHistory,
  currentConfigRev,
  onClose,
  onSelectTheme,
  onSelectThemePreset,
  onSelectUiFont,
  onSelectMonoFont,
  onSelectLocale,
  onChangeFontSize,
  onSelectDensity,
  onSelectRoleModel,
  onSaveMagpieBaseUrl,
  onSaveResilience,
  onSelectDefaultPermissionMode,
  onUpsertPermissionRule,
  onDeletePermissionRule,
  onRollbackConfig,
  onSealSecret,
  onAuthenticateTouchId,
  onToggleL2Policy,
  initialTab,
  requestedTab,
  performanceProfile: controlledProfile,
  gpuBudget: controlledGpuBudget,
  wallpapers: controlledWallpapers,
  onChangeWallpaper,
  onApplyPreset,
  onChangeGpuBudget,
  pendingRestartKeys = [],
  onRestartDaemon,
  configCatalog = [],
  subagentGovernance,
  onSaveSubagentGovernance,
  onOpenAbout,
  onOpenFeedback,
  onOpenMarketplace,
  onOpenRag,
  onOpenPrConsole,
  onOpenIssueConsole,
  onOpenUsage,
  onOpenUsageLeaderboard,
  onOpenScheduledTasks,
  outputDisclosure: controlledOutputDisclosure,
  onChangeOutputDisclosure,
  transportMode = "live_uds",
  connectionStatus = "connected",
  daemonVersion,
  daemonBootId,
  onRunDaemonDoctor,
  availableModels = [],
  modelCatalogSource = "fallback",
  modelCatalogLoading = false,
  onRefreshModels,
}) => {
  const isEn = locale === "en-US";
  const appearance = useAppearance();

  const [viewMode, setViewMode] = useState<"pro" | "simple">("pro");
  const [activeTab, setActiveTab] = useState<SettingsTab>(
    requestedTab?.tab ?? initialTab ?? "appearance"
  );

  // Local fallback state when optional Phase 4 props are not controlled by parent
  const [localProfile, setLocalProfile] = useState<PerformanceProfileSetting>(
    controlledProfile ?? "balanced_flagship"
  );
  const [localGpuBudget, setLocalGpuBudget] = useState<GpuBudgetLevel>(
    controlledGpuBudget ?? "balanced"
  );
  const [localWallpapers, setLocalWallpapers] = useState<AllSceneWallpapers>(
    controlledWallpapers ?? DEFAULT_SCENE_WALLPAPERS
  );
  const [localDisclosure, setLocalDisclosure] = useState<"compact" | "balanced" | "verbose">(() => {
    try {
      const saved = window.localStorage?.getItem("nx-output-disclosure");
      if (saved === "compact" || saved === "balanced" || saved === "verbose") return saved;
    } catch {
      // ignore storage errors
    }
    return "balanced";
  });
  const [doctorBusy, setDoctorBusy] = useState(false);
  const [doctorNotice, setDoctorNotice] = useState<InlineNoticeState | null>(null);
  const [selectedWpScene, setSelectedWpScene] = useState<WallpaperScene>("workspace");
  const [applyingPreset, setApplyingPreset] = useState<PerformanceProfileId | null>(null);

  const effectiveProfile = controlledProfile ?? localProfile;
  const effectiveGpuBudget = controlledGpuBudget ?? localGpuBudget;
  const effectiveWallpapers = controlledWallpapers ?? localWallpapers;
  const effectiveDisclosure = controlledOutputDisclosure ?? localDisclosure;
  const handleUsageLaunch = onOpenUsage ?? onOpenUsageLeaderboard;

  // Models & Vault drafts
  const [secretDrafts, setSecretDrafts] = useState<Record<string, string>>({});
  const [sealingCred, setSealingCred] = useState<string | null>(null);
  const [vaultNotice, setVaultNotice] = useState<string | null>(null);

  const [magpieUrlDraft, setMagpieUrlDraft] = useState(magpieBaseUrl);
  const [fallbackDraft, setFallbackDraft] = useState(fallbackChain);
  const [retriesDraft, setRetriesDraft] = useState(maxRetries);
  const [breakerDraft, setBreakerDraft] = useState(circuitBreakerThreshold);
  const [modelSearch, setModelSearch] = useState("");
  const catalogModels = availableModels.length > 0
    ? availableModels
    : MODEL_OPTIONS.map((opt) => ({
        model_id: opt.id,
        provider: opt.provider,
        display_name: opt.label,
        owned_by: opt.provider,
        context_window: 128000,
        max_output_tokens: 8192,
        reasoning_efforts: ["low", "medium", "high"],
        service_tiers: ["default", "priority"],
        verbosities: ["low", "medium", "high"],
        supports_thinking_budget: true,
        supports_reasoning: true,
        supports_vision: false,
        supports_pdf: false,
        supports_prompt_caching: false,
      }));
  const filteredCatalogModels = catalogModels.filter((model) => {
    const query = modelSearch.trim().toLowerCase();
    return !query || [model.display_name, model.model_id, model.owned_by, model.provider]
      .filter(Boolean).some((value) => String(value).toLowerCase().includes(query));
  });

  // Permission rules drafts
  const [newRuleTool, setNewRuleTool] = useState("");
  const [newRuleArg, setNewRuleArg] = useState("");
  const [newRuleDecision, setNewRuleDecision] = useState<PermissionDecision>("allow");
  const [newRuleNote, setNewRuleNote] = useState("");
  const [fullAccessConfirmOpen, setFullAccessConfirmOpen] = useState(false);

  // SubAgent Governance & Compaction drafts
  const [subGovDraft, setSubGovDraft] = useState<SettingsSubagentGovernance>({
    max_depth: clampInt(subagentGovernance?.max_depth ?? 3, 1, 5),
    max_concurrent_per_session: clampInt(
      subagentGovernance?.max_concurrent_per_session ?? 6,
      1,
      16
    ),
    max_total_per_session: clampInt(subagentGovernance?.max_total_per_session ?? 24, 1, 64),
  });
  const [compactionPct, setCompactionPct] = useState<number>(82);
  const [savingSubGov, setSavingSubGov] = useState(false);
  const [subGovNotice, setSubGovNotice] = useState<InlineNoticeState | null>(null);

  // Git & Worktree defaults drafts
  const [gitDefaultBranch, setGitDefaultBranch] = useState("main");
  const [gitWorktreeByDefault, setGitWorktreeByDefault] = useState(true);
  const [gitAutoPruneMerged, setGitAutoPruneMerged] = useState(false);
  const [gitSaving, setGitSaving] = useState(false);
  const [gitNotice, setGitNotice] = useState<InlineNoticeState | null>(null);

  // Cold-start Daemon / Telemetry / Proxy / Sandbox drafts
  const [daemonSocketDir, setDaemonSocketDir] = useState("~/.nexus/run");
  const [telemetryOtlpEndpoint, setTelemetryOtlpEndpoint] = useState("");
  const [networkProxyUrl, setNetworkProxyUrl] = useState("");
  const [sandboxEnabled, setSandboxEnabled] = useState(true);
  const [localPendingKeys, setLocalPendingKeys] = useState<string[]>([]);
  const [coldNotice, setColdNotice] = useState<InlineNoticeState | null>(null);
  const [restartingDaemon, setRestartingDaemon] = useState(false);
  const [copiedMcpCmd, setCopiedMcpCmd] = useState(false);

  // Schema Explain
  const [explainKey, setExplainKey] = useState("ui.theme_preset");
  const [explainedMeta, setExplainedMeta] = useState<ConfigFieldMeta | null>(null);

  // Optional macOS Global Shortcut opt-in (strictly OFF by default on cold launch)
  const [globalShortcutEnabled, setGlobalShortcutEnabled] = useState(false);
  const [globalShortcutBusy, setGlobalShortcutBusy] = useState(false);
  const [globalShortcutError, setGlobalShortcutError] = useState<string | null>(null);
  const globalShortcutUserToggledRef = useRef(false);

  useEffect(() => {
    setMagpieUrlDraft(magpieBaseUrl);
  }, [magpieBaseUrl]);

  useEffect(() => {
    setFallbackDraft(fallbackChain);
    setRetriesDraft(maxRetries);
    setBreakerDraft(circuitBreakerThreshold);
  }, [fallbackChain, maxRetries, circuitBreakerThreshold]);

  useEffect(() => {
    if (subagentGovernance) {
      setSubGovDraft({
        max_depth: clampInt(subagentGovernance.max_depth, 1, 5),
        max_concurrent_per_session: clampInt(
          subagentGovernance.max_concurrent_per_session,
          1,
          16
        ),
        max_total_per_session: clampInt(subagentGovernance.max_total_per_session, 1, 64),
      });
    }
  }, [
    subagentGovernance?.max_depth,
    subagentGovernance?.max_concurrent_per_session,
    subagentGovernance?.max_total_per_session,
  ]);

  useEffect(() => {
    if (!open || activeTab !== "permissions" || defaultPermissionMode === "full_access") {
      setFullAccessConfirmOpen(false);
    }
  }, [open, activeTab, defaultPermissionMode]);

  useEffect(() => {
    if (!open) return;
    const targetTab = requestedTab?.tab ?? initialTab;
    if (targetTab) {
      setActiveTab(targetTab);
      setViewMode("pro");
    }
  }, [open, requestedTab?.tab, requestedTab?.nonce, initialTab]);

  useEffect(() => {
    if (!open) return;
    let cancelled = false;
    globalShortcutUserToggledRef.current = false;
    void nexusBridge.explainConfig("ui.theme_preset").then((resp) => {
      if (!cancelled && resp.kind === "config_explained") {
        setExplainedMeta(resp.meta);
      }
    });
    void Promise.all([
      nexusBridge.getConfig("context.compaction_threshold_pct").catch(() => null),
      nexusBridge.getConfig("git.default_branch").catch(() => null),
      nexusBridge.getConfig("git.worktree_by_default").catch(() => null),
      nexusBridge.getConfig("git.auto_prune_merged").catch(() => null),
      nexusBridge.getConfig("daemon.socket_dir").catch(() => null),
      nexusBridge.getConfig("telemetry.otlp_endpoint").catch(() => null),
      nexusBridge.getConfig("network.proxy_url").catch(() => null),
      nexusBridge.getConfig("security.sandbox_enabled").catch(() => null),
      nexusBridge.getGlobalShortcutEnabled().catch(() => false),
    ]).then((results) => {
      if (cancelled) return;
      const [
        compactionResp,
        gitBranchResp,
        gitWorktreeResp,
        gitPruneResp,
        socketDirResp,
        otlpResp,
        proxyResp,
        sandboxResp,
        shortcutEnabled,
      ] = results;

      if (compactionResp?.kind === "config_value" && typeof compactionResp.value === "number") {
        setCompactionPct(clampInt(compactionResp.value, 50, 95));
      }
      if (
        gitBranchResp?.kind === "config_value" &&
        typeof gitBranchResp.value === "string" &&
        gitBranchResp.value.trim().length > 0
      ) {
        setGitDefaultBranch(gitBranchResp.value);
      }
      if (gitWorktreeResp?.kind === "config_value" && typeof gitWorktreeResp.value === "boolean") {
        setGitWorktreeByDefault(gitWorktreeResp.value);
      }
      if (gitPruneResp?.kind === "config_value" && typeof gitPruneResp.value === "boolean") {
        setGitAutoPruneMerged(gitPruneResp.value);
      }
      if (
        socketDirResp?.kind === "config_value" &&
        typeof socketDirResp.value === "string" &&
        socketDirResp.value.trim().length > 0
      ) {
        setDaemonSocketDir(socketDirResp.value);
      }
      if (otlpResp?.kind === "config_value" && typeof otlpResp.value === "string") {
        setTelemetryOtlpEndpoint(otlpResp.value);
      }
      if (proxyResp?.kind === "config_value" && typeof proxyResp.value === "string") {
        setNetworkProxyUrl(proxyResp.value);
      }
      if (sandboxResp?.kind === "config_value" && typeof sandboxResp.value === "boolean") {
        setSandboxEnabled(sandboxResp.value);
      }
      if (typeof shortcutEnabled === "boolean" && !globalShortcutUserToggledRef.current) {
        setGlobalShortcutEnabled(shortcutEnabled);
        setGlobalShortcutError(null);
      }
    });
    return () => {
      cancelled = true;
    };
  }, [open]);

  const mergedPendingRestartKeys = useMemo(
    () => Array.from(new Set([...pendingRestartKeys, ...localPendingKeys])),
    [pendingRestartKeys, localPendingKeys]
  );

  const activeSceneWallpaper = useMemo(
    () =>
      clampWallpaperConfig(
        effectiveWallpapers[selectedWpScene] ?? DEFAULT_SCENE_WALLPAPERS[selectedWpScene]
      ),
    [effectiveWallpapers, selectedWpScene]
  );

  const mediaUrlCheck = useMemo(() => {
    if (activeSceneWallpaper.mode !== "image" && activeSceneWallpaper.mode !== "video") {
      return null;
    }
    if (!activeSceneWallpaper.mediaUrl.trim()) return null;
    return validateWallpaperMediaUrl(activeSceneWallpaper.mediaUrl);
  }, [activeSceneWallpaper.mode, activeSceneWallpaper.mediaUrl]);

  if (!open) return null;

  const updateSceneWallpaper = (scene: WallpaperScene, patch: Partial<SceneWallpaperConfig>) => {
    const current = effectiveWallpapers[scene] ?? DEFAULT_SCENE_WALLPAPERS[scene];
    const next = clampWallpaperConfig({ ...current, ...patch });
    if (onChangeWallpaper) {
      onChangeWallpaper(scene, next);
    } else {
      setLocalWallpapers((prev) => ({ ...prev, [scene]: next }));
    }
    setLocalProfile("custom");
  };

  const handleSelectGpuBudget = (budget: GpuBudgetLevel) => {
    if (onChangeGpuBudget) {
      onChangeGpuBudget(budget);
    } else {
      setLocalGpuBudget(budget);
    }
    setLocalProfile("custom");
  };

  const handleApplyPreset = async (presetId: PerformanceProfileId) => {
    const preset = PERFORMANCE_PRESETS.find((p) => p.id === presetId);
    if (!preset) return;
    setApplyingPreset(presetId);
    try {
      setLocalProfile(presetId);
      if (onApplyPreset) {
        await onApplyPreset(presetId);
      } else {
        appearance.setUiMaterial(preset.material);
        appearance.setReduceMotion(preset.reduceMotion);
        onSelectDensity(preset.density);
        setLocalGpuBudget(preset.gpuBudget);
        setLocalWallpapers(preset.wallpapers);
        onChangeGpuBudget?.(preset.gpuBudget);
        if (onChangeWallpaper) {
          onChangeWallpaper("startup", preset.wallpapers.startup);
          onChangeWallpaper("project_init", preset.wallpapers.project_init);
          onChangeWallpaper("workspace", preset.wallpapers.workspace);
        }
      }
      setSubGovDraft({
        max_depth: preset.subagentMaxDepth,
        max_concurrent_per_session: preset.subagentMaxConcurrent,
        max_total_per_session: preset.subagentMaxTotal,
      });
      setCompactionPct(preset.compactionThresholdPct);
    } finally {
      setApplyingPreset(null);
    }
  };

  const handleSeal = async (credId: string, providerLabel: string) => {
    const raw = (secretDrafts[credId] ?? "").trim();
    if (raw.length < 6) {
      setVaultNotice(dict.settings.modelsSecretTooShort);
      return;
    }
    setSealingCred(credId);
    setVaultNotice(null);
    try {
      await onSealSecret(credId, providerLabel, raw);
      setSecretDrafts((prev) => ({ ...prev, [credId]: "" }));
      setVaultNotice(dict.settings.modelsSealSuccess(credId));
    } catch (err) {
      setVaultNotice(String(err));
    } finally {
      setSealingCred(null);
    }
  };

  const handleAddRule = async (e: React.FormEvent) => {
    e.preventDefault();
    const tool = newRuleTool.trim();
    if (!tool) return;
    const rule: ToolPermissionRule = {
      rule_id: `prm_${Math.random().toString(36).slice(2, 10).toUpperCase()}`,
      tool_pattern: tool,
      argument_pattern: newRuleArg.trim() || null,
      decision: newRuleDecision,
      scope: "global",
      note: newRuleNote.trim(),
      created_at_ms: Date.now(),
    };
    await onUpsertPermissionRule(rule);
    setNewRuleTool("");
    setNewRuleArg("");
    setNewRuleNote("");
  };

  const handleExplainSubmit = async (e: React.FormEvent) => {
    e.preventDefault();
    const trimmed = explainKey.trim();
    if (!trimmed) return;
    const resp = await nexusBridge.explainConfig(trimmed);
    if (resp.kind === "config_explained") {
      setExplainedMeta(resp.meta);
    }
  };

  const handleSaveSubagents = async (e: React.FormEvent) => {
    e.preventDefault();
    setSavingSubGov(true);
    setSubGovNotice(null);
    try {
      const sanitized: SettingsSubagentGovernance = {
        max_depth: clampInt(subGovDraft.max_depth, 1, 5),
        max_concurrent_per_session: clampInt(subGovDraft.max_concurrent_per_session, 1, 16),
        max_total_per_session: clampInt(subGovDraft.max_total_per_session, 1, 64),
      };
      if (onSaveSubagentGovernance) {
        await onSaveSubagentGovernance(sanitized);
      } else {
        const govResps = await Promise.all([
          nexusBridge.setConfig("subagents.max_depth", sanitized.max_depth),
          nexusBridge.setConfig(
            "subagents.max_concurrent_per_session",
            sanitized.max_concurrent_per_session
          ),
          nexusBridge.setConfig("subagents.max_total_per_session", sanitized.max_total_per_session),
        ]);
        for (const resp of govResps) {
          const errMsg = resolveConfigWriteError(resp, null, isEn);
          if (errMsg) {
            setSubGovNotice({ text: errMsg, isError: true });
            return;
          }
        }
      }
      const compactionResp = await nexusBridge.setConfig(
        "context.compaction_threshold_pct",
        clampInt(compactionPct, 50, 95)
      );
      const compactionErr = resolveConfigWriteError(compactionResp, null, isEn);
      if (compactionErr) {
        setSubGovNotice({ text: compactionErr, isError: true });
        return;
      }
      setSubGovNotice({
        text: isEn
          ? "SubAgent quotas and compaction threshold applied immediately."
          : "子代理调度配额与上下文压缩阈值已即时生效。",
      });
    } catch (err) {
      setSubGovNotice({
        text: resolveConfigWriteError(null, err, isEn) ?? String(err),
        isError: true,
      });
    } finally {
      setSavingSubGov(false);
    }
  };

  const handleSaveGitDefaults = async (e: React.FormEvent) => {
    e.preventDefault();
    setGitSaving(true);
    setGitNotice(null);
    try {
      const branch = gitDefaultBranch.trim() || "main";
      const resps = await Promise.all([
        nexusBridge.setConfig("git.default_branch", branch),
        nexusBridge.setConfig("git.worktree_by_default", gitWorktreeByDefault),
        nexusBridge.setConfig("git.auto_prune_merged", gitAutoPruneMerged),
      ]);
      for (const resp of resps) {
        const errMsg = resolveConfigWriteError(resp, null, isEn);
        if (errMsg) {
          setGitNotice({ text: errMsg, isError: true });
          return;
        }
      }
      setGitNotice({
        text: isEn
          ? "Git & Worktree defaults saved and applied immediately."
          : "Git 与工作树默认项已保存并即时生效。",
      });
    } catch (err) {
      setGitNotice({
        text: resolveConfigWriteError(null, err, isEn) ?? String(err),
        isError: true,
      });
    } finally {
      setGitSaving(false);
    }
  };

  const handleSaveColdConfigKey = async (
    key: string,
    value: string | boolean
  ): Promise<boolean> => {
    setColdNotice(null);
    try {
      const resp = await nexusBridge.setConfig(key, value);
      const errMsg = resolveConfigWriteError(resp, null, isEn);
      if (errMsg) {
        setColdNotice({ text: errMsg, isError: true });
        return false;
      }
      setLocalPendingKeys((prev) => (prev.includes(key) ? prev : [...prev, key]));
      setColdNotice({
        text: isEn
          ? `Saved ${key}. Restart daemon to activate this cold-start setting.`
          : `已保存 ${key}，重启守护进程后立即生效。`,
      });
      return true;
    } catch (err) {
      setColdNotice({
        text: resolveConfigWriteError(null, err, isEn) ?? String(err),
        isError: true,
      });
      return false;
    }
  };

  const handleRestartDaemonNow = async () => {
    if (!onRestartDaemon || restartingDaemon) return;
    setRestartingDaemon(true);
    try {
      const outcome = await onRestartDaemon();
      if (outcome === false) {
        setColdNotice({
          text: isEn
            ? "Connected to external unmanaged daemon; please restart nexusd manually to apply cold-start settings."
            : "当前连接外部守护进程（未托管），请手动重启 nexusd 使冷启动配置生效。",
          isError: true,
        });
        return;
      }
      setLocalPendingKeys([]);
      setColdNotice({
        text: isEn
          ? "Daemon restarted and cold-start settings applied."
          : "守护进程已重启，冷启动配置全部生效。",
      });
    } catch (err) {
      setColdNotice({
        text: isEn ? `Daemon restart failed: ${String(err)}` : `守护进程重启失败：${String(err)}`,
        isError: true,
      });
    } finally {
      setRestartingDaemon(false);
    }
  };

  const handleCopyMcpCommand = () => {
    const cmd = "nexus mcp-server --stdio";
    if (typeof navigator !== "undefined" && navigator.clipboard?.writeText) {
      void navigator.clipboard.writeText(cmd).catch(() => {});
    }
    setCopiedMcpCmd(true);
    window.setTimeout(() => setCopiedMcpCmd(false), 1600);
  };

  const handleSelectOutputDisclosure = (level: "compact" | "balanced" | "verbose") => {
    setLocalDisclosure(level);
    try {
      window.localStorage?.setItem("nx-output-disclosure", level);
    } catch {
      // ignore storage errors
    }
    onChangeOutputDisclosure?.(level);
  };

  const handleRunDoctor = async () => {
    if (doctorBusy) return;
    setDoctorBusy(true);
    setDoctorNotice(null);
    try {
      if (onRunDaemonDoctor) {
        const res = await onRunDaemonDoctor();
        setDoctorNotice({
          text:
            typeof res === "string" && res.trim()
              ? res
              : isEn
                ? "Daemon doctor check passed."
                : "后台守护进程自检通过。",
        });
      } else {
        const resp = await nexusBridge.collectDiagnostics("settings_doctor", []);
        if (resp.kind === "diagnostic_bundle_result") {
          setDoctorNotice({
            text: isEn
              ? `Doctor healthy · nexusd v${resp.bundle.daemon_version} (${resp.bundle.os}/${resp.bundle.arch})`
              : `自检正常 · nexusd v${resp.bundle.daemon_version}（${resp.bundle.os}/${resp.bundle.arch}）`,
          });
        } else {
          setDoctorNotice({
            text: isEn ? "Daemon diagnostics collected." : "已完成守护进程诊断检查。",
          });
        }
      }
    } catch (err) {
      setDoctorNotice({
        text: isEn ? `Doctor check failed: ${String(err)}` : `自检失败：${String(err)}`,
        isError: true,
      });
    } finally {
      setDoctorBusy(false);
    }
  };

  const normalizedTab: Exclude<SettingsTab, "history"> =
    activeTab === "history" ? "daemon_mcp" : activeTab;

  const navItems: ReadonlyArray<{
    id: Exclude<SettingsTab, "history">;
    label: string;
    icon: React.ReactNode;
    badgeCount?: number;
  }> = [
    {
      id: "appearance",
      label: dict.settings.tabAppearance,
      icon: <Palette size={15} strokeWidth={1.75} aria-hidden="true" />,
    },
    {
      id: "models",
      label: dict.settings.tabModels,
      icon: <Cpu size={15} strokeWidth={1.75} aria-hidden="true" />,
    },
    {
      id: "subagents",
      label: isEn ? "SubAgents & Quotas" : "子代理与调度",
      icon: <Bot size={15} strokeWidth={1.75} aria-hidden="true" />,
    },
    {
      id: "git_defaults",
      label: isEn ? "Git & Worktrees" : "Git 与工作树",
      icon: <GitBranch size={15} strokeWidth={1.75} aria-hidden="true" />,
    },
    {
      id: "permissions",
      label: dict.settings.tabPermissions,
      icon: <Shield size={15} strokeWidth={1.75} aria-hidden="true" />,
    },
    {
      id: "daemon_mcp",
      label: isEn ? "Extensions, MCP & Diagnostics" : "扩展、MCP 与诊断",
      icon: <Server size={15} strokeWidth={1.75} aria-hidden="true" />,
      badgeCount: mergedPendingRestartKeys.length,
    },
  ];

  const isUnlocked = Boolean(unlockReceipt?.unlocked);

  const policyRows: ReadonlyArray<{
    key: keyof Dictionary["settings"]["securityPolicyLabels"];
    checked: boolean;
  }> = [
    { key: "seatbelt_strict_enforced", checked: policyState.seatbeltStrictEnforced },
    { key: "audit_token_lineage_enforced", checked: policyState.auditTokenLineageEnforced },
    { key: "offline_local_only_lock", checked: policyState.offlineLocalOnlyLock },
    { key: "deny_unverified_mcp_exec", checked: policyState.denyUnverifiedMcpExec },
    { key: "keychain_anti_rollback_guard", checked: policyState.keychainAntiRollbackGuard },
  ];

  const explainedPathStr = explainedMeta ? explainedMeta.path.join(".") : "";
  const explainedCatalogMatch = configCatalog.find((c) => c.path === explainedPathStr);
  const explainedApplyMode: "hot_reload" | "restart_required" =
    explainedCatalogMatch?.apply_mode ??
    (explainedMeta?.volatile_hot_reload ? "hot_reload" : "restart_required");

  const wallpaperModeOptions: ReadonlyArray<{ value: WallpaperMode; label: string }> = [
    { value: "none", label: isEn ? "Off (Transparent)" : "关闭（透明）" },
    { value: "solid", label: isEn ? "Solid Color" : "纯净单色" },
    { value: "gradient", label: isEn ? "Multi-Stop Gradient" : "多点渐变" },
    { value: "image", label: isEn ? "Static Image" : "静态图片" },
    { value: "video", label: isEn ? "Looping Video" : "循环视频" },
    { value: "canvas", label: isEn ? "Interactive Canvas Shader" : "交互动效 Canvas" },
  ];

  const gpuBudgetOptions: ReadonlyArray<{ value: GpuBudgetLevel; label: string }> = [
    { value: "low", label: isEn ? "Low (Battery Saver · Static)" : "低预算（省电 · 静态单帧）" },
    { value: "balanced", label: isEn ? "Balanced (30fps Cap)" : "均衡模式（30fps 节流）" },
    { value: "high", label: isEn ? "High (60fps Fluid)" : "高预算（60fps 丝滑渲染）" },
  ];

  const totalMcpTools = MCP_CAPABILITY_DOMAINS.reduce((acc, d) => acc + d.tools, 0);

  const renderPresetBar = () => (
    <section
      className="nx-perf-preset-bar"
      {...axProps(
        "nx-settings-perf-preset-bar",
        isEn ? "Quality and Performance Presets" : "画质与性能一键预设"
      )}
    >
      <div className="nx-perf-preset-head">
        <div className="nx-perf-preset-title-wrap">
          <SlidersHorizontal size={14} strokeWidth={1.9} aria-hidden="true" />
          <h3 className="nx-settings-h3">
            {isEn ? "Quality & Performance Profiles" : "画质与性能预设"}
          </h3>
          <ApplyModeBadge mode="hot_reload" isEn={isEn} />
        </div>
        {effectiveProfile === "custom" && (
          <span className="nx-rwi-pill is-muted">
            {isEn ? "Custom Tuned" : "已自定义微调"}
          </span>
        )}
      </div>

      <div className="nx-perf-preset-grid">
        {PERFORMANCE_PRESETS.map((preset) => {
          const isSelected = effectiveProfile === preset.id;
          const isBusy = applyingPreset === preset.id;
          const title = isEn ? preset.nameEn : preset.nameZh;
          const tagline = isEn ? preset.taglineEn : preset.taglineZh;
          const chips = isEn ? preset.chipsEn : preset.chipsZh;
          return (
            <button
              key={preset.id}
              type="button"
              aria-pressed={isSelected}
              disabled={isBusy}
              className={`nx-perf-preset-card ${isSelected ? "is-selected" : ""}`}
              onClick={() => void handleApplyPreset(preset.id)}
              {...axProps(`nx-settings-preset-${preset.id}`, title)}
            >
              <div className="nx-perf-card-top">
                <span className="nx-perf-card-ident">
                  <span className="nx-perf-card-icon" aria-hidden="true">
                    {preset.id === "eco_battery" && <BatteryCharging size={13} strokeWidth={2} />}
                    {preset.id === "balanced_flagship" && <Sparkles size={13} strokeWidth={2} />}
                    {preset.id === "geek_max" && <Flame size={13} strokeWidth={2} />}
                  </span>
                  <span>{title}</span>
                </span>
                {isBusy ? (
                  <Loader2 size={12} className="nx-spin" aria-hidden="true" />
                ) : isSelected ? (
                  <Check size={13} strokeWidth={2.4} aria-hidden="true" />
                ) : null}
              </div>
              <span className="nx-perf-card-tagline">{tagline}</span>
              <div className="nx-perf-card-chips">
                {chips.map((c) => (
                  <span key={c} className="nx-perf-chip">
                    {c}
                  </span>
                ))}
              </div>
            </button>
          );
        })}
      </div>
    </section>
  );

  const renderWallpaperStudio = () => (
    <section
      className="nx-wp-studio"
      {...axProps(
        "nx-settings-wallpaper-studio",
        isEn ? "Three-Scene Dynamic Wallpaper Studio" : "三场景动态壁纸工作室"
      )}
    >
      <div className="nx-settings-h3-row">
        <div>
          <h3 className="nx-settings-h3">
            <ImageIcon size={14} strokeWidth={1.85} aria-hidden="true" />
            <span>{isEn ? "Three-Scene Dynamic Wallpaper Studio" : "三场景动态壁纸工作室"}</span>
          </h3>
          <p className="nx-settings-sub">
            {isEn
              ? "Assign independent wallpapers across Startup, Project Wizard, and Workspace with automatic GPU & contrast protection."
              : "为启动欢迎页、新建项目向导、工作区主画布分别配置动态壁纸，自动启用 GPU 节流与文字对比度遮罩。"}
          </p>
        </div>
      </div>

      {/* Scene Switcher */}
      <div
        className="nx-wp-scene-tabs"
        role="tablist"
        aria-label={isEn ? "Wallpaper scenes" : "壁纸场景切换"}
      >
        {WALLPAPER_SCENES.map((sc) => {
          const isSelected = selectedWpScene === sc.id;
          const scCfg = effectiveWallpapers[sc.id] ?? DEFAULT_SCENE_WALLPAPERS[sc.id];
          return (
            <button
              key={sc.id}
              type="button"
              role="tab"
              aria-selected={isSelected}
              className={`nx-wp-scene-tab ${isSelected ? "is-selected" : ""}`}
              onClick={() => setSelectedWpScene(sc.id)}
              {...axProps(`nx-wp-scene-tab-${sc.id}`, isEn ? sc.labelEn : sc.labelZh)}
            >
              <span className="nx-wp-scene-tab-title">{isEn ? sc.labelEn : sc.labelZh}</span>
              <span className="nx-wp-scene-tab-meta">
                {formatWallpaperSceneMeta(scCfg, isEn)}
              </span>
            </button>
          );
        })}
      </div>

      {/* Live Preview + Controls */}
      <div className="nx-wp-studio-layout">
        <div
          className="nx-wp-preview-frame"
          data-preview-scene={selectedWpScene}
          aria-label={isEn ? "Live wallpaper preview" : "实时壁纸预览"}
        >
          <WallpaperLayer
            scene={selectedWpScene}
            config={activeSceneWallpaper}
            resolvedTheme={appearance.resolvedTheme}
            material={appearance.uiMaterial}
            reduceMotion={appearance.reduceMotion}
            gpuBudget={effectiveGpuBudget}
          />
          <div className="nx-wp-preview-chrome">
            <div className="nx-wp-preview-dots" aria-hidden="true">
              <span />
              <span />
              <span />
            </div>
            <div className="nx-wp-preview-mock">
              <strong>
                {WALLPAPER_SCENES.find((s) => s.id === selectedWpScene)?.[
                  isEn ? "labelEn" : "labelZh"
                ]}
              </strong>
              <span>
                {isEn
                  ? `Theme: ${appearance.resolvedTheme === "dark" ? "Dark" : "Light"} · ${formatGpuBudgetCaption(effectiveGpuBudget, true)}`
                  : `主题：${appearance.resolvedTheme === "dark" ? "深色" : "浅色"} · ${formatGpuBudgetCaption(effectiveGpuBudget, false)}`}
              </span>
            </div>
          </div>
        </div>

        <div className="nx-wp-controls-col">
          <div className="nx-wp-controls-grid">
            <label className="nx-field-stack">
              <span className="nx-field-label">
                {isEn ? "Wallpaper Mode" : "壁纸渲染模式"}
              </span>
              <GlassSelect
                size="sm"
                className="nx-uios-select"
                aria-label={isEn ? "Wallpaper Mode" : "壁纸渲染模式"}
                data-automation-id="nx-wp-select-mode"
                value={activeSceneWallpaper.mode}
                options={wallpaperModeOptions}
                onChange={(next) =>
                  updateSceneWallpaper(selectedWpScene, { mode: next as WallpaperMode })
                }
              />
            </label>

            <label className="nx-field-stack">
              <span className="nx-field-label">
                {isEn ? "GPU Budget" : "GPU 渲染预算"}
              </span>
              <GlassSelect
                size="sm"
                className="nx-uios-select"
                aria-label={isEn ? "GPU Budget" : "GPU 渲染预算"}
                data-automation-id="nx-wp-select-gpu"
                value={effectiveGpuBudget}
                options={gpuBudgetOptions}
                onChange={(next) => handleSelectGpuBudget(next as GpuBudgetLevel)}
              />
            </label>
          </div>

          {activeSceneWallpaper.mode === "canvas" && (
            <label className="nx-field-stack">
              <span className="nx-field-label">
                {isEn ? "Interactive Canvas Shader" : "交互式 Canvas 着色器"}
              </span>
              <GlassSelect
                size="sm"
                className="nx-uios-select"
                aria-label={isEn ? "Interactive Canvas Shader" : "交互式 Canvas 着色器"}
                data-automation-id="nx-wp-select-shader"
                value={activeSceneWallpaper.canvasPreset}
                options={CANVAS_SHADER_OPTIONS.map((opt) => ({
                  value: opt.id,
                  label: isEn ? opt.labelEn : opt.labelZh,
                }))}
                onChange={(next) =>
                  updateSceneWallpaper(selectedWpScene, {
                    canvasPreset: next as CanvasShaderPreset,
                  })
                }
              />
            </label>
          )}

          {activeSceneWallpaper.mode === "solid" && (() => {
            const displayedSolidColor = resolveThemeAwareSolid(
              activeSceneWallpaper,
              appearance.resolvedTheme
            );
            return (
              <div className="nx-field-stack">
                <span className="nx-field-label">{isEn ? "Solid Color" : "纯色基底"}</span>
                <div className="nx-wp-color-row">
                  {SOLID_COLOR_SWATCHES.map((hex) => (
                    <button
                      key={hex}
                      type="button"
                      className={`nx-wp-color-swatch ${
                        displayedSolidColor.toLowerCase() === hex.toLowerCase() ? "is-selected" : ""
                      }`}
                      style={{ backgroundColor: hex }}
                      aria-label={hex}
                      onClick={() => updateSceneWallpaper(selectedWpScene, { solidColor: hex })}
                    />
                  ))}
                  <input
                    type="text"
                    className="nx-text-input"
                    style={{ maxWidth: 112 }}
                    value={displayedSolidColor}
                    aria-label={isEn ? "Custom hex color" : "自定义十六进制色值"}
                    onChange={(e) =>
                      updateSceneWallpaper(selectedWpScene, { solidColor: e.target.value })
                    }
                  />
                </div>
              </div>
            );
          })()}

          {(activeSceneWallpaper.mode === "image" || activeSceneWallpaper.mode === "video") && (
            <div className="nx-field-stack">
              <span className="nx-field-label">
                {activeSceneWallpaper.mode === "video"
                  ? isEn
                    ? "Looping Video URL (https://, file://, asset://)"
                    : "循环视频地址（支持 https://、file://、asset://）"
                  : isEn
                    ? "Image URL (https://, file://, asset://, data:image/)"
                    : "图片地址（支持 https://、file://、asset://、data:image/）"}
              </span>
              <input
                type="text"
                className="nx-text-input"
                value={activeSceneWallpaper.mediaUrl}
                placeholder={
                  activeSceneWallpaper.mode === "video"
                    ? "https://example.com/ambient-loop.mp4"
                    : "https://example.com/wallpaper.webp"
                }
                onChange={(e) =>
                  updateSceneWallpaper(selectedWpScene, { mediaUrl: e.target.value })
                }
                {...axProps(
                  "nx-wp-input-media-url",
                  isEn ? "Wallpaper media URL" : "壁纸媒体地址"
                )}
              />
              {mediaUrlCheck && !mediaUrlCheck.valid && (
                <p className="nx-wp-url-error" role="alert">
                  {isEn
                    ? "Blocked unsafe or invalid URL. Allowed: https://, file://, asset://, blob:, or raster data:image/."
                    : "已拦截不安全或无效地址。仅允许 https://、file://、asset://、blob: 或安全位图 data:image/。"}
                </p>
              )}
            </div>
          )}

          {/* Sliders */}
          {activeSceneWallpaper.mode !== "none" && (
            <div className="nx-wp-sliders-grid">
              <div className="nx-wp-slider-item">
                <div className="nx-wp-slider-head">
                  <label htmlFor="nx-wp-range-opacity">
                    {isEn ? "Opacity" : "壁纸透明度"}
                  </label>
                  <strong>{Math.round(activeSceneWallpaper.opacity * 100)}%</strong>
                </div>
                <input
                  id="nx-wp-range-opacity"
                  type="range"
                  className="nx-uios-range"
                  min={0}
                  max={100}
                  step={2}
                  value={Math.round(activeSceneWallpaper.opacity * 100)}
                  onChange={(e) =>
                    updateSceneWallpaper(selectedWpScene, {
                      opacity: Number(e.target.value) / 100,
                    })
                  }
                />
              </div>

              <div className="nx-wp-slider-item">
                <div className="nx-wp-slider-head">
                  <label htmlFor="nx-wp-range-blur">{isEn ? "Blur" : "背景模糊度"}</label>
                  <strong>{activeSceneWallpaper.blurPx}px</strong>
                </div>
                <input
                  id="nx-wp-range-blur"
                  type="range"
                  className="nx-uios-range"
                  min={0}
                  max={32}
                  step={1}
                  value={activeSceneWallpaper.blurPx}
                  onChange={(e) =>
                    updateSceneWallpaper(selectedWpScene, { blurPx: Number(e.target.value) })
                  }
                />
              </div>

              <div className="nx-wp-slider-item">
                <div className="nx-wp-slider-head">
                  <label htmlFor="nx-wp-range-scrim">
                    {isEn ? "Readability Scrim" : "文字护眼遮罩"}
                  </label>
                  <strong>{Math.round(activeSceneWallpaper.scrimOpacity * 100)}%</strong>
                </div>
                <input
                  id="nx-wp-range-scrim"
                  type="range"
                  className="nx-uios-range"
                  min={0}
                  max={85}
                  step={2}
                  value={Math.round(activeSceneWallpaper.scrimOpacity * 100)}
                  onChange={(e) =>
                    updateSceneWallpaper(selectedWpScene, {
                      scrimOpacity: Number(e.target.value) / 100,
                    })
                  }
                />
              </div>

              <div className="nx-wp-slider-item">
                <div className="nx-wp-slider-head">
                  <label htmlFor="nx-wp-range-fps">{isEn ? "FPS Cap" : "帧率上限"}</label>
                  <strong>{activeSceneWallpaper.fpsCap} fps</strong>
                </div>
                <input
                  id="nx-wp-range-fps"
                  type="range"
                  className="nx-uios-range"
                  min={15}
                  max={60}
                  step={5}
                  value={activeSceneWallpaper.fpsCap}
                  onChange={(e) =>
                    updateSceneWallpaper(selectedWpScene, { fpsCap: Number(e.target.value) })
                  }
                />
              </div>
            </div>
          )}

          {activeSceneWallpaper.mode !== "none" && (
            <label className="nx-ui-reduce-motion">
              <input
                type="checkbox"
                className="nx-uios-checkbox"
                checked={activeSceneWallpaper.animate}
                onChange={(e) =>
                  updateSceneWallpaper(selectedWpScene, { animate: e.target.checked })
                }
              />
              <span>
                {isEn
                  ? "Enable dynamic wallpaper motion (auto-pauses on battery / hidden tab)"
                  : "启用动态壁纸动画（低 GPU 预算、减少动效或切后台时自动冻结）"}
              </span>
            </label>
          )}
        </div>
      </div>

      {/* 6 Curated Built-In Wallpaper Presets */}
      <div className="nx-field-stack">
        <span className="nx-field-label">
          {isEn ? "Curated Built-in Wallpaper Presets (6)" : "内置高质感精选壁纸预设（6 套）"}
        </span>
        <div className="nx-wp-preset-strip">
          {WALLPAPER_PRESETS.map((wp) => {
            const isSelected = activeSceneWallpaper.presetId === wp.id;
            const label = isEn ? wp.nameEn : wp.nameZh;
            return (
              <button
                key={wp.id}
                type="button"
                aria-pressed={isSelected}
                className={`nx-wp-preset-pill ${isSelected ? "is-selected" : ""}`}
                onClick={() =>
                  updateSceneWallpaper(selectedWpScene, applyPresetToSceneConfig(wp.id))
                }
                title={isEn ? wp.descEn : wp.descZh}
                {...axProps(`nx-wp-preset-${wp.id}`, label)}
              >
                <div className="nx-wp-preset-swatches" aria-hidden="true">
                  {wp.swatches.map((hex, i) => (
                    <span key={i} style={{ backgroundColor: hex }} />
                  ))}
                </div>
                <span className="nx-wp-preset-name">{label}</span>
              </button>
            );
          })}
        </div>
      </div>
    </section>
  );

  return (
    <div
      className="nx-modal-scrim"
      onClick={(e) => {
        if (e.target === e.currentTarget) onClose();
      }}
    >
      <dialog
        open
        role="dialog"
        aria-modal="true"
        className="nx-settings-modal nx-settings-v4"
        {...axProps("nx-settings-dialog-main", dict.settings.dialogAria)}
      >
        {viewMode === "pro" && (
          <aside className="nx-settings-rail">
            <div className="nx-settings-rail-title">{dict.settings.title}</div>
            <div
              role="tablist"
              aria-orientation="vertical"
              className="nx-settings-tablist"
              {...axProps("nx-settings-tablist-nav", dict.settings.tablistAria)}
            >
              {navItems.map((item) => {
                const selected = normalizedTab === item.id;
                return (
                  <button
                    key={item.id}
                    type="button"
                    role="tab"
                    aria-selected={selected}
                    className={`nx-settings-tab-btn ${selected ? "is-selected" : ""}`}
                    onClick={() => setActiveTab(item.id)}
                    {...axProps(`nx-settings-tab-${item.id}`, item.label)}
                  >
                    {item.icon}
                    <span>{item.label}</span>
                    {item.badgeCount && item.badgeCount > 0 ? (
                      <span
                        className="nx-settings-rail-dot"
                        aria-label={
                          isEn
                            ? `${item.badgeCount} pending restart settings`
                            : `${item.badgeCount} 项需重启生效`
                        }
                      >
                        {item.badgeCount}
                      </span>
                    ) : null}
                  </button>
                );
              })}
            </div>

            {(onOpenAbout || onOpenFeedback) && (
              <div className="nx-settings-rail-footer">
                {onOpenFeedback && (
                  <button
                    type="button"
                    className="nx-settings-rail-footer-btn"
                    onClick={onOpenFeedback}
                    {...axProps(
                      "nx-settings-btn-feedback",
                      isEn ? "Feedback / Report Issue" : "问题反馈"
                    )}
                  >
                    <MessageSquareWarning size={13} strokeWidth={1.8} aria-hidden="true" />
                    <span>{isEn ? "Feedback" : "问题反馈"}</span>
                  </button>
                )}
                {onOpenAbout && (
                  <button
                    type="button"
                    className="nx-settings-rail-footer-btn"
                    onClick={onOpenAbout}
                    {...axProps("nx-settings-btn-about", isEn ? "About Nexus" : "关于 Nexus")}
                  >
                    <Info size={13} strokeWidth={1.8} aria-hidden="true" />
                    <span>{isEn ? "About Nexus" : "关于 Nexus"}</span>
                  </button>
                )}
              </div>
            )}
          </aside>
        )}

        <section className="nx-settings-content">
          <header className="nx-settings-header">
            <h2 className="nx-settings-pane-title">
              {viewMode === "simple"
                ? isEn
                  ? "Quick Quality & Appearance Presets"
                  : "简洁画质与外观预设"
                : navItems.find((n) => n.id === normalizedTab)?.label}
            </h2>

            <div className="nx-settings-header-right">
              <div
                className="nx-settings-view-switch"
                role="group"
                aria-label={isEn ? "Settings view mode" : "设置视图模式切换"}
              >
                <button
                  type="button"
                  aria-pressed={viewMode === "simple"}
                  className={`nx-settings-view-btn ${viewMode === "simple" ? "is-active" : ""}`}
                  onClick={() => setViewMode("simple")}
                  {...axProps(
                    "nx-settings-view-simple",
                    isEn ? "Simple Presets" : "简洁预设"
                  )}
                >
                  <Sparkles size={12} strokeWidth={1.9} aria-hidden="true" />
                  <span>{isEn ? "Simple Presets" : "简洁预设"}</span>
                </button>
                <button
                  type="button"
                  aria-pressed={viewMode === "pro"}
                  className={`nx-settings-view-btn ${viewMode === "pro" ? "is-active" : ""}`}
                  onClick={() => setViewMode("pro")}
                  {...axProps(
                    "nx-settings-view-pro",
                    isEn ? "Pro Full Control" : "专业全控"
                  )}
                >
                  <Layers size={12} strokeWidth={1.9} aria-hidden="true" />
                  <span>{isEn ? "Pro Full Control" : "专业全控"}</span>
                </button>
              </div>

              <button
                type="button"
                className="nx-icon-btn"
                onClick={onClose}
                {...axProps("nx-settings-btn-close", dict.settings.closeAria)}
              >
                <X size={16} strokeWidth={1.75} aria-hidden="true" />
              </button>
            </div>
          </header>

          <div className="nx-settings-scroll">
            {/* Always-Visible Top Game-Style Quality / Performance Preset Bar */}
            {renderPresetBar()}

            {/* SIMPLE VIEW MODE: Focused Preset + Wallpaper Studio */}
            {viewMode === "simple" ? (
              <div className="nx-settings-stack">
                {renderWallpaperStudio()}

                <div className="nx-settings-simple-footer">
                  <div>
                    <div className="nx-info-card-title">
                      {isEn
                        ? "Need granular routing, subagent quotas, Git defaults, or MCP daemon settings?"
                        : "需要精细调节模型路由、子代理配额、Git 默认项或冷启动守护进程参数？"}
                    </div>
                    <p className="nx-settings-sub">
                      {isEn
                        ? "Switch to Pro Full Control to access all 6 stratified engineering panes."
                        : "随时切换至「专业全控」展开全部 6 大工程分层配置面板。"}
                    </p>
                  </div>
                  <button
                    type="button"
                    className="nx-primary-btn"
                    onClick={() => setViewMode("pro")}
                  >
                    <Layers size={13} strokeWidth={1.9} aria-hidden="true" />
                    <span>{isEn ? "Open Pro Full Control" : "展开专业全控"}</span>
                  </button>
                </div>
              </div>
            ) : (
              <>
                {/* TAB 1: Appearance, Materials & Three-Scene Dynamic Wallpaper */}
                {normalizedTab === "appearance" && (
                  <div className="nx-settings-stack">
                    {/* Basic Appearance first for immediate first-fold ergonomics */}
                    <div className="nx-settings-group">
                      <div className="nx-settings-h3-row">
                        <h3 className="nx-settings-h3">{dict.settings.appearanceModeHeading}</h3>
                      </div>
                      <p className="nx-settings-sub">{dict.settings.appearanceModeSub}</p>
                      <div className="nx-appearance-cards">
                        {(["auto", "dark", "light"] as const).map((mode) => {
                          const active = themePreference === mode;
                          const label = dict.appearance[mode];
                          const desc =
                            mode === "auto"
                              ? dict.appearance.autoDesc
                              : mode === "dark"
                                ? dict.appearance.darkDesc
                                : dict.appearance.lightDesc;
                          const aria =
                            mode === "auto"
                              ? dict.appearance.autoAria
                              : mode === "dark"
                                ? dict.appearance.darkAria
                                : dict.appearance.lightAria;
                          return (
                            <button
                              key={mode}
                              type="button"
                              aria-pressed={active}
                              className={`nx-appearance-card ${active ? "is-selected" : ""}`}
                              onClick={() => onSelectTheme(mode)}
                              {...axProps(`nx-settings-btn-theme-${mode}`, aria)}
                            >
                              <span className="nx-appearance-card-icon" aria-hidden="true">
                                {mode === "auto" && <Monitor size={16} strokeWidth={1.75} />}
                                {mode === "dark" && <Moon size={16} strokeWidth={1.75} />}
                                {mode === "light" && <Sun size={16} strokeWidth={1.75} />}
                              </span>
                              <span className="nx-appearance-card-title">{label}</span>
                              <span className="nx-appearance-card-desc">{desc}</span>
                            </button>
                          );
                        })}
                      </div>
                    </div>

                    <div className="nx-settings-group">
                      <div className="nx-settings-h3-row">
                        <h3 className="nx-settings-h3">{dict.settings.appearancePresetHeading}</h3>
                      </div>
                      <p className="nx-settings-sub">{dict.settings.appearancePresetSub}</p>
                      <div className="nx-preset-grid">
                        {THEME_PRESETS.map((preset) => {
                          const active = themePreset === preset.id;
                          const label = isEn ? preset.nameEn : preset.nameZh;
                          const desc = isEn ? preset.descEn : preset.descZh;
                          return (
                            <button
                              key={preset.id}
                              type="button"
                              aria-pressed={active}
                              className={`nx-preset-card ${active ? "is-selected" : ""}`}
                              onClick={() => onSelectThemePreset(preset.id)}
                              {...axProps(`nx-settings-btn-preset-${preset.id}`, label)}
                            >
                              <div className="nx-preset-swatches" aria-hidden="true">
                                {preset.swatches.map((hex, i) => (
                                  <span
                                    key={i}
                                    className="nx-preset-swatch"
                                    style={{ backgroundColor: hex }}
                                  />
                                ))}
                              </div>
                              <span className="nx-preset-title">{label}</span>
                              <span className="nx-preset-desc">{desc}</span>
                            </button>
                          );
                        })}
                      </div>
                    </div>

                    <div className="nx-settings-two-col">
                      <div className="nx-settings-group">
                        <div className="nx-settings-h3-row">
                          <h3 className="nx-settings-h3">
                            {dict.settings.appearanceLanguageHeading}
                          </h3>
                        </div>
                        <div className="nx-segment-row">
                          {(["zh-CN", "en-US"] as const).map((loc) => (
                            <button
                              key={loc}
                              type="button"
                              aria-pressed={locale === loc}
                              className={`nx-segment-choice ${locale === loc ? "is-selected" : ""}`}
                              onClick={() => onSelectLocale(loc)}
                              {...axProps(
                                `nx-settings-btn-locale-${loc.toLowerCase()}`,
                                loc === "zh-CN" ? dict.language.zhCN : dict.language.enUS
                              )}
                            >
                              {loc === "zh-CN" ? dict.language.zhCN : dict.language.enUS}
                            </button>
                          ))}
                        </div>
                      </div>

                      <div className="nx-settings-group">
                        <div className="nx-settings-h3-row">
                          <h3 className="nx-settings-h3">
                            {dict.settings.appearanceDensityHeading}
                          </h3>
                        </div>
                        <div className="nx-segment-row">
                          {(["comfortable", "compact"] as const).map((d) => (
                            <button
                              key={d}
                              type="button"
                              aria-pressed={density === d}
                              className={`nx-segment-choice ${density === d ? "is-selected" : ""}`}
                              onClick={() => onSelectDensity(d)}
                              {...axProps(
                                `nx-settings-btn-density-${d}`,
                                d === "comfortable"
                                  ? dict.settings.densityComfortable
                                  : dict.settings.densityCompact
                              )}
                            >
                              {d === "comfortable"
                                ? dict.settings.densityComfortable
                                : dict.settings.densityCompact}
                            </button>
                          ))}
                        </div>
                      </div>
                    </div>

                    <div className="nx-settings-group">
                      <div className="nx-settings-h3-row">
                        <h3 className="nx-settings-h3">
                          {isEn ? "Default Output Disclosure" : "默认输出披露层级"}
                        </h3>
                        <ApplyModeBadge mode="hot_reload" isEn={isEn} />
                      </div>
                      <p className="nx-settings-sub">
                        {isEn
                          ? "Choose how much tool execution detail is shown by default in conversation turns."
                          : "控制对话中工具调用与思考轨迹的默认展开详略程度。"}
                      </p>
                      <div className="nx-segment-row">
                        {(["compact", "balanced", "verbose"] as const).map((level) => (
                          <button
                            key={level}
                            type="button"
                            aria-pressed={effectiveDisclosure === level}
                            className={`nx-segment-choice ${
                              effectiveDisclosure === level ? "is-selected" : ""
                            }`}
                            onClick={() => handleSelectOutputDisclosure(level)}
                            {...axProps(
                              `nx-settings-btn-disclosure-${level}`,
                              dict.canvas.disclosureLevels[level]
                            )}
                          >
                            {dict.canvas.disclosureLevels[level]}
                          </button>
                        ))}
                      </div>
                    </div>

                    <div className="nx-settings-group">
                      <div className="nx-settings-h3-row">
                        <h3 className="nx-settings-h3">
                          {dict.settings.appearanceFontSizeHeading}
                        </h3>
                      </div>
                      <div className="nx-segment-row">
                        {FONT_SIZES.map((sz) => (
                          <button
                            key={sz}
                            type="button"
                            aria-pressed={fontSizePx === sz}
                            className={`nx-segment-choice ${fontSizePx === sz ? "is-selected" : ""}`}
                            onClick={() => onChangeFontSize(sz)}
                            {...axProps(`nx-settings-btn-font-${sz}`, `${sz}px`)}
                          >
                            {sz}px
                          </button>
                        ))}
                      </div>
                    </div>

                    <div className="nx-settings-group">
                      <div className="nx-settings-h3-row">
                        <h3 className="nx-settings-h3">{dict.settings.appearanceUiFontHeading}</h3>
                      </div>
                      <div className="nx-segment-row">
                        {UI_FONTS.map((f) => (
                          <button
                            key={f.id}
                            type="button"
                            aria-pressed={uiFontFamily === f.id}
                            className={`nx-segment-choice ${
                              uiFontFamily === f.id ? "is-selected" : ""
                            }`}
                            onClick={() => onSelectUiFont(f.id)}
                            {...axProps(`nx-settings-btn-uifont-${f.id}`, f.label)}
                          >
                            {f.label}
                          </button>
                        ))}
                      </div>
                    </div>

                    <div className="nx-settings-group">
                      <div className="nx-settings-h3-row">
                        <h3 className="nx-settings-h3">
                          {dict.settings.appearanceMonoFontHeading}
                        </h3>
                      </div>
                      <div className="nx-segment-row">
                        {MONO_FONTS.map((f) => (
                          <button
                            key={f.id}
                            type="button"
                            aria-pressed={monoFontFamily === f.id}
                            className={`nx-segment-choice ${
                              monoFontFamily === f.id ? "is-selected" : ""
                            }`}
                            onClick={() => onSelectMonoFont(f.id)}
                            {...axProps(`nx-settings-btn-monofont-${f.id}`, f.label)}
                          >
                            {f.label}
                          </button>
                        ))}
                      </div>
                    </div>

                    <section className="nx-settings-group nx-ui-personalization">
                      <div className="nx-settings-h3-row">
                        <h3 className="nx-settings-h3">
                          {isEn ? "Surface Material & Interaction" : "界面材质与交互"}
                        </h3>
                      </div>
                      <div className="nx-ui-personalization-grid">
                        <label className="nx-field-stack">
                          <span className="nx-field-label">
                            {isEn ? "Surface Material" : "界面材质"}
                          </span>
                          <GlassSelect
                            className="nx-uios-select"
                            aria-label={isEn ? "Surface Material" : "界面材质"}
                            value={appearance.uiMaterial}
                            options={[
                              {
                                value: "liquid-glass",
                                label: isEn ? "Liquid Glass" : "液态玻璃",
                              },
                              {
                                value: "neural-console",
                                label: isEn ? "Neural Console" : "神经控制台",
                              },
                            ]}
                            onChange={(next) =>
                              appearance.setUiMaterial(next as typeof appearance.uiMaterial)
                            }
                          />
                        </label>
                        <label className="nx-field-stack">
                          <span className="nx-field-label">
                            {isEn ? "Focus Ring" : "聚焦样式"}
                          </span>
                          <GlassSelect
                            className="nx-uios-select"
                            aria-label={isEn ? "Focus Ring" : "聚焦样式"}
                            value={appearance.focusStyle}
                            options={[
                              {
                                value: "subtle-glow",
                                label: isEn ? "Subtle Glow" : "柔和微光",
                              },
                              {
                                value: "pill",
                                label: isEn ? "Pill Ring (High Contrast)" : "胶囊轮廓 · 高对比",
                              },
                              {
                                value: "none",
                                label: isEn ? "None (Minimal)" : "无光晕 · 极简",
                              },
                            ]}
                            onChange={(next) =>
                              appearance.setFocusStyle(next as typeof appearance.focusStyle)
                            }
                          />
                        </label>
                        <label className="nx-field-stack">
                          <span className="nx-field-label">
                            {isEn ? "Composer Density" : "输入框密度"}
                          </span>
                          <GlassSelect
                            className="nx-uios-select"
                            aria-label={isEn ? "Composer Density" : "输入框密度"}
                            value={appearance.composerDensity}
                            options={[
                              {
                                value: "compact",
                                label: isEn ? "Compact · 2 rows" : "紧凑 · 2 行",
                              },
                              {
                                value: "comfortable",
                                label: isEn ? "Comfortable · 3 rows" : "舒适 · 3 行",
                              },
                              {
                                value: "spacious",
                                label: isEn ? "Spacious · 4 rows" : "宽松 · 4 行",
                              },
                            ]}
                            onChange={(next) =>
                              appearance.setComposerDensity(
                                next as typeof appearance.composerDensity
                              )
                            }
                          />
                        </label>
                      </div>
                      <label className="nx-ui-reduce-motion">
                        <input
                          type="checkbox"
                          className="nx-uios-checkbox"
                          checked={appearance.reduceMotion}
                          onChange={(event) => appearance.setReduceMotion(event.target.checked)}
                        />
                        <span>{isEn ? "Reduce interface motion" : "减少界面动效"}</span>
                      </label>

                      <div
                        className="nx-info-card nx-tool-icon-auto-status"
                        role="status"
                        aria-label={
                          isEn ? "Automatic Tool Icon Resolution" : "自动工具图标解析"
                        }
                      >
                        <div className="nx-schema-result-head">
                          <span className="nx-info-card-title">
                            {isEn ? "Automatic Tool Icon Resolution" : "自动工具图标解析"}
                          </span>
                          <span className="nx-rwi-pill is-ok">
                            {isEn ? "Auto · Zero Config" : "自动溯源 · 免配置"}
                          </span>
                        </div>
                        <p className="nx-info-card-body">
                          {isEn
                            ? "Tool icons are resolved automatically at runtime from MCP service manifests, Skill metadata assets, and live RWI macOS target applications—no manual icon setup required."
                            : "工具图标由系统自动溯源解析，无需手动配置：自动识别 MCP 服务图标、Skills 元数据图标，并在 RWI Computer Use 操控桌面时实时映射目标 macOS 应用图标。"}
                        </p>
                        <div className="nx-segment-row" aria-hidden="true">
                          <span className="nx-rwi-pill is-muted">
                            <Plug size={12} strokeWidth={1.75} />
                            <span>{isEn ? "MCP Services" : "MCP 服务"}</span>
                          </span>
                          <span className="nx-rwi-pill is-muted">
                            <Sparkles size={12} strokeWidth={1.75} />
                            <span>{isEn ? "Skills Metadata" : "Skills 元数据"}</span>
                          </span>
                          <span className="nx-rwi-pill is-muted">
                            <AppWindow size={12} strokeWidth={1.75} />
                            <span>
                              {isEn ? "RWI Live App Icons" : "RWI 实时动态应用图标"}
                            </span>
                          </span>
                        </div>
                      </div>
                    </section>

                    {renderWallpaperStudio()}
                  </div>
                )}

                {/* TAB 2: Models & Resilience */}
                {normalizedTab === "models" && (
                  <div className="nx-settings-stack">
                    <div className="nx-settings-group">
                      <div className="nx-settings-h3-row">
                        <h3 className="nx-settings-h3">{dict.settings.modelsMagpieUrlHeading}</h3>
                      </div>
                      <p className="nx-settings-sub">{dict.settings.modelsMagpieUrlSub}</p>
                      <form
                        className="nx-schema-form"
                        onSubmit={(e) => {
                          e.preventDefault();
                          void onSaveMagpieBaseUrl(magpieUrlDraft.trim());
                        }}
                      >
                        <input
                          type="url"
                          value={magpieUrlDraft}
                          placeholder="http://127.0.0.1:3333/v1"
                          className="nx-text-input"
                          onChange={(e) => setMagpieUrlDraft(e.target.value)}
                          {...axProps(
                            "nx-settings-input-magpie-url",
                            dict.settings.modelsMagpieUrlHeading
                          )}
                        />
                        <button type="submit" className="nx-secondary-btn">
                          {dict.settings.modelsSaveUrlBtn}
                        </button>
                        <button
                          type="button"
                          className="nx-icon-btn"
                          aria-label={isEn ? "Refresh models" : "刷新模型"}
                          title={isEn ? "Refresh models" : "刷新模型"}
                          disabled={modelCatalogLoading}
                          onClick={() => void onRefreshModels?.()}
                        >
                          <RefreshCw size={13} className={modelCatalogLoading ? "is-spinning" : ""} aria-hidden="true" />
                        </button>
                      </form>
                      <div className="nx-model-settings-toolbar">
                        <input
                          type="search"
                          value={modelSearch}
                          onChange={(event) => setModelSearch(event.target.value)}
                          placeholder={isEn ? "Search model, owner, or id" : "搜索模型、提供方或 ID"}
                          aria-label={isEn ? "Search available models" : "搜索可用模型"}
                          className="nx-text-input"
                        />
                        <span className={`nx-model-catalog-badge is-${modelCatalogSource}`}>
                          {modelCatalogSource === "live"
                            ? `Magpie · ${availableModels.length}`
                            : isEn
                              ? "Offline Fallback"
                              : "离线兜底"}
                        </span>
                      </div>
                    </div>

                    <div className="nx-settings-group">
                      <div className="nx-settings-h3-row">
                        <h3 className="nx-settings-h3">{dict.settings.modelsRolesHeading}</h3>
                      </div>
                      <p className="nx-settings-sub">{dict.settings.modelsRolesSub}</p>
                      <div className="nx-role-pool-list">
                        {MODEL_ROLE_SLOTS.map((slot) => (
                          <div key={slot.role} className="nx-role-pool-row">
                            <label htmlFor={`nx-role-${slot.role}`} className="nx-role-pool-label">
                              <span>{isEn ? slot.labelEn : slot.labelZh}</span>
                              <code className="nx-vault-card-key">{slot.configKey}</code>
                            </label>
                            <GlassSelect
                              id={`nx-role-${slot.role}`}
                              aria-label={isEn ? slot.labelEn : slot.labelZh}
                              value={modelRoles[slot.role]}
                              options={filteredCatalogModels.map((opt) => ({
                                value: opt.model_id,
                                label: `${opt.display_name ?? opt.model_id} · ${opt.owned_by ?? opt.provider} · ${formatModelContextWindow(opt.context_window)}${opt.supports_vision ? " · Vision" : ""}${opt.supports_reasoning || opt.reasoning_efforts.length > 0 ? " · Reasoning" : ""}${(opt.owned_by ?? "").toLowerCase().includes("free") ? " · Free" : ""}`,
                              }))}
                              onChange={(next) => onSelectRoleModel(slot.role, next)}
                              className="nx-compact-select nx-uios-select"
                              size="sm"
                            />
                          </div>
                        ))}
                      </div>
                    </div>

                    <div className="nx-settings-group">
                      <div className="nx-settings-h3-row">
                        <h3 className="nx-settings-h3">{dict.settings.modelsResilienceHeading}</h3>
                      </div>
                      <p className="nx-settings-sub">{dict.settings.modelsResilienceSub}</p>
                      <div className="nx-resilience-grid">
                        <label className="nx-field-stack">
                          <span className="nx-field-label">
                            {dict.settings.modelsFallbackLabel}
                          </span>
                          <input
                            type="text"
                            value={fallbackDraft}
                            className="nx-text-input"
                            onChange={(e) => setFallbackDraft(e.target.value)}
                          />
                        </label>
                        <div className="nx-settings-two-col">
                          <label className="nx-field-stack">
                            <span className="nx-field-label">
                              {dict.settings.modelsRetriesLabel}
                            </span>
                            <input
                              type="number"
                              min={0}
                              max={8}
                              value={retriesDraft}
                              className="nx-text-input"
                              onChange={(e) => setRetriesDraft(Number(e.target.value))}
                            />
                          </label>
                          <label className="nx-field-stack">
                            <span className="nx-field-label">
                              {dict.settings.modelsBreakerLabel}
                            </span>
                            <input
                              type="number"
                              min={1}
                              max={10}
                              value={breakerDraft}
                              className="nx-text-input"
                              onChange={(e) => setBreakerDraft(Number(e.target.value))}
                            />
                          </label>
                        </div>
                        <div>
                          <button
                            type="button"
                            className="nx-secondary-btn"
                            onClick={() =>
                              void onSaveResilience(fallbackDraft, retriesDraft, breakerDraft)
                            }
                          >
                            {dict.settings.modelsSaveUrlBtn}
                          </button>
                        </div>
                      </div>
                    </div>

                    {providerHealth.length > 0 && (
                      <div className="nx-settings-group">
                        <div className="nx-settings-h3-row">
                          <h3 className="nx-settings-h3">{dict.settings.modelsHealthHeading}</h3>
                        </div>
                        <div className="nx-health-table-wrap">
                          <table className="nx-health-table">
                            <thead>
                              <tr>
                                <th>{dict.inspector.traceColModel}</th>
                                <th>{dict.inspector.traceColStatus}</th>
                                <th>{dict.inspector.traceColTokens}</th>
                              </tr>
                            </thead>
                            <tbody>
                              {providerHealth.map((h) => (
                                <tr key={`${h.provider_id}-${h.role}`}>
                                  <td>
                                    <span className="nx-rwi-mono">{h.model_id}</span>
                                  </td>
                                  <td>
                                    <span
                                      className={`nx-rwi-pill ${
                                        h.in_cooldown
                                          ? "is-warn"
                                          : h.healthy
                                            ? "is-ok"
                                            : "is-danger"
                                      }`}
                                    >
                                      {h.in_cooldown
                                        ? dict.inspector.traceCooldown
                                        : h.healthy
                                          ? dict.inspector.traceHealthy
                                          : dict.inspector.traceDegraded}
                                    </span>
                                  </td>
                                  <td className="nx-rwi-mono">
                                    {h.total_input_tokens}/{h.total_output_tokens}
                                  </td>
                                </tr>
                              ))}
                            </tbody>
                          </table>
                        </div>
                      </div>
                    )}

                    <div className="nx-settings-group">
                      <div className="nx-settings-h3-row">
                        <h3 className="nx-settings-h3">{dict.settings.modelsVaultHeading}</h3>
                      </div>
                      <p className="nx-settings-sub">{dict.settings.modelsVaultSub}</p>
                      {vaultNotice && <div className="nx-inline-notice">{vaultNotice}</div>}

                      <div className="nx-vault-list">
                        {VAULT_CREDENTIAL_SLOTS.map((slot) => {
                          const sidecar = sidecars.find((sc) => sc.cred_id === slot.credId);
                          const monogram = resolveEntityMonogram(slot.providerLabel);
                          const slug = slot.credId.replace(/\./g, "-");
                          const isSealing = sealingCred === slot.credId;

                          return (
                            <div key={slot.credId} className="nx-vault-card">
                              <div className="nx-vault-card-top">
                                <div className="nx-vault-card-ident">
                                  <EntityMonogramTile code={monogram.code} tone={monogram.tone} />
                                  <div>
                                    <div className="nx-vault-card-title">{slot.providerLabel}</div>
                                    <div className="nx-vault-card-key">{slot.credId}</div>
                                  </div>
                                </div>
                                <span className={`nx-rwi-pill ${sidecar ? "is-ok" : "is-muted"}`}>
                                  {sidecar
                                    ? `${dict.settings.modelsConfigured}${
                                        sidecar.fingerprint_prefix
                                          ? ` · ${dict.settings.modelsFingerprint} ${sidecar.fingerprint_prefix}`
                                          : ""
                                      }`
                                    : dict.settings.modelsNotConfigured}
                                </span>
                              </div>

                              <div className="nx-vault-input-row">
                                <input
                                  type="password"
                                  autoComplete="off"
                                  value={secretDrafts[slot.credId] ?? ""}
                                  placeholder={dict.settings.modelsInputPlaceholder}
                                  className="nx-text-input"
                                  onChange={(e) =>
                                    setSecretDrafts((prev) => ({
                                      ...prev,
                                      [slot.credId]: e.target.value,
                                    }))
                                  }
                                  {...axProps(
                                    `nx-vault-input-${slug}`,
                                    `${slot.providerLabel} ${slot.envKey}`
                                  )}
                                />
                                <button
                                  type="button"
                                  disabled={isSealing}
                                  className="nx-primary-btn"
                                  onClick={() => void handleSeal(slot.credId, slot.providerLabel)}
                                  {...axProps(
                                    `nx-vault-btn-seal-${slug}`,
                                    `${dict.settings.modelsSealBtn} ${slot.credId}`
                                  )}
                                >
                                  {isSealing
                                    ? dict.settings.modelsSealingBtn
                                    : dict.settings.modelsSealBtn}
                                </button>
                              </div>
                            </div>
                          );
                        })}
                      </div>
                    </div>
                  </div>
                )}

                {/* TAB 3: SubAgent Governance & Context Compaction */}
                {normalizedTab === "subagents" && (
                  <form
                    className="nx-settings-stack"
                    onSubmit={(e) => void handleSaveSubagents(e)}
                  >
                    <div className="nx-settings-group">
                      <div className="nx-settings-h3-row">
                        <h3 className="nx-settings-h3">
                          <Bot size={14} strokeWidth={1.85} aria-hidden="true" />
                          <span>
                            {isEn ? "SubAgent Tree Governance Quotas" : "子代理递归树配额治理"}
                          </span>
                        </h3>
                      </div>
                      <p className="nx-settings-sub">
                        {isEn
                          ? "Control maximum recursion depth, concurrent active subagents, and session-wide spawn ceiling."
                          : "精细控制单会话内子代理的最大递归层级、并发运行上限及累计派生额度，保存后立即下发至调度器。"}
                      </p>

                      {subGovNotice && (
                        <div
                          className={`nx-inline-notice ${subGovNotice.isError ? "is-error" : ""}`}
                          role={subGovNotice.isError ? "alert" : "status"}
                        >
                          {subGovNotice.text}
                        </div>
                      )}

                      <div className="nx-wp-sliders-grid">
                        <div className="nx-wp-slider-item">
                          <div className="nx-wp-slider-head">
                            <label htmlFor="nx-set-sub-depth">
                              {isEn ? "Max Recursion Depth (max_depth)" : "最大递归深度 (max_depth)"}
                            </label>
                            <strong>L{subGovDraft.max_depth}</strong>
                          </div>
                          <input
                            id="nx-set-sub-depth"
                            type="range"
                            className="nx-uios-range"
                            min={1}
                            max={5}
                            step={1}
                            value={subGovDraft.max_depth}
                            onChange={(e) =>
                              setSubGovDraft((prev) => ({
                                ...prev,
                                max_depth: clampInt(Number(e.target.value), 1, 5),
                              }))
                            }
                          />
                        </div>

                        <div className="nx-wp-slider-item">
                          <div className="nx-wp-slider-head">
                            <label htmlFor="nx-set-sub-concurrent">
                              {isEn
                                ? "Max Concurrent (max_concurrent)"
                                : "单会话最大并发 (max_concurrent)"}
                            </label>
                            <strong>{subGovDraft.max_concurrent_per_session}</strong>
                          </div>
                          <input
                            id="nx-set-sub-concurrent"
                            type="range"
                            className="nx-uios-range"
                            min={1}
                            max={16}
                            step={1}
                            value={subGovDraft.max_concurrent_per_session}
                            onChange={(e) =>
                              setSubGovDraft((prev) => ({
                                ...prev,
                                max_concurrent_per_session: clampInt(Number(e.target.value), 1, 16),
                              }))
                            }
                          />
                        </div>

                        <div className="nx-wp-slider-item">
                          <div className="nx-wp-slider-head">
                            <label htmlFor="nx-set-sub-total">
                              {isEn ? "Max Total Spawns (max_total)" : "单会话累计上限 (max_total)"}
                            </label>
                            <strong>{subGovDraft.max_total_per_session}</strong>
                          </div>
                          <input
                            id="nx-set-sub-total"
                            type="range"
                            className="nx-uios-range"
                            min={4}
                            max={64}
                            step={2}
                            value={subGovDraft.max_total_per_session}
                            onChange={(e) =>
                              setSubGovDraft((prev) => ({
                                ...prev,
                                max_total_per_session: clampInt(Number(e.target.value), 4, 64),
                              }))
                            }
                          />
                        </div>

                        <div className="nx-wp-slider-item">
                          <div className="nx-wp-slider-head">
                            <label htmlFor="nx-set-sub-compact">
                              {isEn
                                ? "Context Compaction Threshold"
                                : "上下文自动压缩触发阈值"}
                            </label>
                            <strong>{compactionPct}%</strong>
                          </div>
                          <input
                            id="nx-set-sub-compact"
                            type="range"
                            className="nx-uios-range"
                            min={50}
                            max={95}
                            step={1}
                            value={compactionPct}
                            onChange={(e) =>
                              setCompactionPct(clampInt(Number(e.target.value), 50, 95))
                            }
                          />
                        </div>
                      </div>

                      <div>
                        <button
                          type="submit"
                          className="nx-primary-btn"
                          disabled={savingSubGov}
                          {...axProps(
                            "nx-settings-btn-save-subagents",
                            isEn ? "Save SubAgent Quotas" : "保存子代理与压缩配置"
                          )}
                        >
                          {savingSubGov && <Loader2 size={12} className="nx-spin" aria-hidden="true" />}
                          <span>
                            {isEn ? "Apply Governance Settings" : "保存并即时生效"}
                          </span>
                        </button>
                      </div>
                    </div>
                  </form>
                )}

                {/* TAB 4: Git & Worktree Defaults */}
                {normalizedTab === "git_defaults" && (
                  <form
                    className="nx-settings-stack"
                    onSubmit={(e) => void handleSaveGitDefaults(e)}
                  >
                    <div className="nx-settings-group">
                      <div className="nx-settings-h3-row">
                        <h3 className="nx-settings-h3">
                          <GitBranch size={14} strokeWidth={1.85} aria-hidden="true" />
                          <span>{isEn ? "Git & Worktree Defaults" : "Git 与工作树默认策略"}</span>
                        </h3>
                      </div>
                      <p className="nx-settings-sub">
                        {isEn
                          ? "Configure default base branch and isolated worktree hygiene for new sessions, PR reviews, and issue fixes."
                          : "统一设置新建会话、PR 审查与 Issue 修复时的默认主分支及隔离 Worktree 清理策略。"}
                      </p>

                      {gitNotice && (
                        <div
                          className={`nx-inline-notice ${gitNotice.isError ? "is-error" : ""}`}
                          role={gitNotice.isError ? "alert" : "status"}
                        >
                          {gitNotice.text}
                        </div>
                      )}

                      <label className="nx-field-stack">
                        <span className="nx-field-label">
                          {isEn ? "Default Main Branch (git.default_branch)" : "默认主分支 (git.default_branch)"}
                        </span>
                        <input
                          type="text"
                          className="nx-text-input"
                          value={gitDefaultBranch}
                          placeholder="main"
                          onChange={(e) => setGitDefaultBranch(e.target.value)}
                          {...axProps(
                            "nx-settings-input-git-branch",
                            isEn ? "Default Main Branch" : "默认主分支"
                          )}
                        />
                      </label>

                      <div className="nx-policy-list">
                        <div className="nx-policy-row">
                          <div>
                            <div className="nx-policy-title">
                              {isEn
                                ? "Create Isolated Worktree by Default"
                                : "默认启用隔离 Worktree 工作树"}
                            </div>
                            <div className="nx-policy-desc">
                              {isEn
                                ? "Start new coding tasks in a dedicated git worktree to keep the main checkout clean."
                                : "新建任务会话时默认派生独立 git worktree，保护主分支工作目录零污染。"}
                            </div>
                          </div>
                          <button
                            type="button"
                            role="switch"
                            aria-checked={gitWorktreeByDefault}
                            className={`nx-switch nx-uios-switch ${gitWorktreeByDefault ? "is-on" : ""}`}
                            onClick={() => setGitWorktreeByDefault((v) => !v)}
                            {...axProps(
                              "nx-settings-switch-worktree-default",
                              isEn ? "Worktree by default" : "默认启用隔离 Worktree"
                            )}
                          >
                            <span className="nx-switch-thumb" aria-hidden="true" />
                          </button>
                        </div>

                        <div className="nx-policy-row">
                          <div>
                            <div className="nx-policy-title">
                              {isEn
                                ? "Auto-Prune Merged Branches"
                                : "自动清理已合并分支 (auto_prune_merged)"}
                            </div>
                            <div className="nx-policy-desc">
                              {isEn
                                ? "Automatically prune merged local worktree branches after PR merge or cleanup."
                                : "当 PR 合并或会话归档后，自动清理已合并至主分支的本地临时分支。"}
                            </div>
                          </div>
                          <button
                            type="button"
                            role="switch"
                            aria-checked={gitAutoPruneMerged}
                            className={`nx-switch nx-uios-switch ${gitAutoPruneMerged ? "is-on" : ""}`}
                            onClick={() => setGitAutoPruneMerged((v) => !v)}
                            {...axProps(
                              "nx-settings-switch-auto-prune",
                              isEn ? "Auto prune merged branches" : "自动清理已合并分支"
                            )}
                          >
                            <span className="nx-switch-thumb" aria-hidden="true" />
                          </button>
                        </div>
                      </div>

                      <div>
                        <button
                          type="submit"
                          className="nx-primary-btn"
                          disabled={gitSaving}
                          {...axProps(
                            "nx-settings-btn-save-git",
                            isEn ? "Save Git Defaults" : "保存 Git 默认项"
                          )}
                        >
                          {gitSaving && <Loader2 size={12} className="nx-spin" aria-hidden="true" />}
                          <span>{isEn ? "Save Git Defaults" : "保存并即时生效"}</span>
                        </button>
                      </div>
                    </div>
                  </form>
                )}

                {/* TAB 5: Permissions & Security */}
                {normalizedTab === "permissions" && (
                  <div className="nx-settings-stack">
                    <div className="nx-settings-group">
                      <div className="nx-settings-h3-row">
                        <h3 className="nx-settings-h3">
                          {dict.settings.permissionsDefaultHeading}
                        </h3>
                      </div>
                      <p className="nx-settings-sub">{dict.settings.permissionsDefaultSub}</p>
                      <div className="nx-segment-row">
                        {PERMISSION_MODES.map((m) => (
                          <button
                            key={m}
                            type="button"
                            aria-pressed={defaultPermissionMode === m}
                            className={`nx-segment-choice ${
                              defaultPermissionMode === m ? "is-selected" : ""
                            }`}
                            onClick={() => {
                              if (m === "full_access" && defaultPermissionMode !== "full_access") {
                                setFullAccessConfirmOpen(true);
                                return;
                              }
                              setFullAccessConfirmOpen(false);
                              onSelectDefaultPermissionMode(m);
                            }}
                            {...axProps(
                              `nx-settings-btn-default-perm-${m}`,
                              dict.permissions[m].label
                            )}
                          >
                            {dict.permissions[m].short}
                          </button>
                        ))}
                      </div>
                      {fullAccessConfirmOpen && (
                        <div
                          className="nx-perm-confirm-panel is-inline"
                          role="alertdialog"
                          {...axProps(
                            "nx-settings-perm-confirm-dialog",
                            isEn
                              ? "Set Default to Full Access?"
                              : "确认将默认权限设为「完全访问」？"
                          )}
                        >
                          <div className="nx-perm-confirm-head">
                            <ShieldAlert size={14} strokeWidth={2} aria-hidden="true" />
                            <span>
                              {isEn
                                ? "Set Default to Full Access?"
                                : "确认将默认权限设为「完全访问」？"}
                            </span>
                          </div>
                          <p className="nx-perm-confirm-body">
                            {isEn
                              ? "New sessions will automatically run file edits and shell commands within sandbox and L2 safety baselines without per-step prompts. L2 hard guards (Keychain, OS auth, anti-self-tamper) stay enforced."
                              : "设为默认后，新建会话将在沙箱与 L2 安全基线内自动执行文件修改与终端命令，不再逐次弹窗询问。钥匙串、系统鉴权与防自篡改等 L2 硬护栏仍强制生效。"}
                          </p>
                          <div className="nx-perm-confirm-actions">
                            <button
                              type="button"
                              className="nx-perm-confirm-cancel"
                              onClick={() => setFullAccessConfirmOpen(false)}
                              {...axProps(
                                "nx-settings-perm-confirm-cancel",
                                isEn ? "Cancel" : "取消"
                              )}
                            >
                              {isEn ? "Cancel" : "取消"}
                            </button>
                            <button
                              type="button"
                              className="nx-perm-confirm-accept"
                              onClick={() => {
                                setFullAccessConfirmOpen(false);
                                onSelectDefaultPermissionMode("full_access");
                              }}
                              {...axProps(
                                "nx-settings-perm-confirm-full-access",
                                isEn ? "Confirm Full Access" : "确认开启完全访问"
                              )}
                            >
                              {isEn ? "Confirm Full Access" : "确认开启完全访问"}
                            </button>
                          </div>
                        </div>
                      )}
                    </div>

                    {/* Granular ToolPermissionRule CRUD Table */}
                    <div className="nx-settings-group">
                      <div className="nx-settings-h3-row">
                        <h3 className="nx-settings-h3">{dict.settings.permissionsRulesHeading}</h3>
                      </div>
                      <p className="nx-settings-sub">{dict.settings.permissionsRulesSub}</p>

                      <form className="nx-perm-rule-form" onSubmit={(e) => void handleAddRule(e)}>
                        <input
                          type="text"
                          value={newRuleTool}
                          placeholder={dict.settings.permissionsToolPlaceholder}
                          className="nx-text-input"
                          onChange={(e) => setNewRuleTool(e.target.value)}
                          {...axProps(
                            "nx-perm-input-tool",
                            dict.settings.permissionsToolPlaceholder
                          )}
                        />
                        <input
                          type="text"
                          value={newRuleArg}
                          placeholder={dict.settings.permissionsArgPlaceholder}
                          className="nx-text-input"
                          onChange={(e) => setNewRuleArg(e.target.value)}
                          {...axProps("nx-perm-input-arg", dict.settings.permissionsArgPlaceholder)}
                        />
                        <GlassSelect
                          value={newRuleDecision}
                          options={DECISIONS.map((d) => ({
                            value: d,
                            label: dict.permissionDecisions[d],
                          }))}
                          onChange={(next) => setNewRuleDecision(next as PermissionDecision)}
                          className="nx-compact-select nx-uios-select"
                          size="sm"
                          {...axProps(
                            "nx-perm-select-decision",
                            dict.settings.permissionsRulesHeading
                          )}
                        />
                        <button
                          type="submit"
                          className="nx-primary-btn"
                          {...axProps(
                            "nx-perm-btn-add-rule",
                            dict.settings.permissionsAddRuleBtn
                          )}
                        >
                          <Plus size={13} strokeWidth={1.8} aria-hidden="true" />
                          <span>{dict.settings.permissionsAddRuleBtn}</span>
                        </button>
                      </form>

                      {permissionRules.length === 0 ? (
                        <p className="nx-rwi-muted">{dict.settings.permissionsEmptyRules}</p>
                      ) : (
                        <div className="nx-perm-rules-list">
                          {permissionRules.map((rule) => (
                            <div key={rule.rule_id} className="nx-perm-rule-row">
                              <div className="nx-perm-rule-main">
                                <code className="nx-tool-name">{rule.tool_pattern}</code>
                                {rule.argument_pattern && (
                                  <code className="nx-rwi-mono">{rule.argument_pattern}</code>
                                )}
                                <span
                                  className={`nx-rwi-pill ${
                                    rule.decision === "allow"
                                      ? "is-ok"
                                      : rule.decision === "deny"
                                        ? "is-danger"
                                        : "is-warn"
                                  }`}
                                >
                                  {dict.permissionDecisions[rule.decision]}
                                </span>
                                {rule.note && <span className="nx-policy-desc">{rule.note}</span>}
                              </div>
                              <button
                                type="button"
                                className="nx-icon-btn"
                                onClick={() => void onDeletePermissionRule(rule.rule_id)}
                                {...axProps(
                                  `nx-perm-btn-del-${rule.rule_id
                                    .toLowerCase()
                                    .replace(/[^a-z0-9-]/g, "-")}`,
                                  `${dict.settings.permissionsDeleteRuleAria} ${rule.tool_pattern}`
                                )}
                              >
                                <Trash2 size={13} strokeWidth={1.75} aria-hidden="true" />
                              </button>
                            </div>
                          ))}
                        </div>
                      )}
                    </div>

                    {/* Touch ID + L2 Immutable Baselines */}
                    <div className="nx-settings-group">
                      <div className="nx-settings-h3-row">
                        <h3 className="nx-settings-h3">{dict.settings.securityTouchIdHeading}</h3>
                      </div>
                      <p className="nx-settings-sub">{dict.settings.securityTouchIdSub}</p>
                      <div className="nx-touchid-card">
                        <div className="nx-touchid-status">
                          {isUnlocked ? (
                            <ShieldCheck
                              size={18}
                              strokeWidth={1.75}
                              className="nx-status-ok-icon"
                            />
                          ) : (
                            <Lock size={18} strokeWidth={1.75} />
                          )}
                          <div>
                            <div className="nx-touchid-state-text">
                              {isUnlocked
                                ? dict.settings.securityUnlocked
                                : dict.settings.securityLocked}
                            </div>
                            <div className="nx-touchid-detail">{biometrics.detail}</div>
                          </div>
                        </div>
                        <div className="nx-touchid-actions">
                          <button
                            type="button"
                            className="nx-primary-btn"
                            onClick={() => void onAuthenticateTouchId(false)}
                            {...axProps(
                              "nx-security-btn-touchid-unlock",
                              dict.settings.securityUnlockBtn
                            )}
                          >
                            <Fingerprint size={14} strokeWidth={1.75} aria-hidden="true" />
                            <span>{dict.settings.securityUnlockBtn}</span>
                          </button>
                          {biometrics.devFallbackPermitted && (
                            <button
                              type="button"
                              className="nx-secondary-btn"
                              onClick={() => void onAuthenticateTouchId(true)}
                              {...axProps(
                                "nx-security-btn-dev-unlock",
                                dict.settings.securityDevUnlockBtn
                              )}
                            >
                              <span>{dict.settings.securityDevUnlockBtn}</span>
                            </button>
                          )}
                        </div>
                      </div>
                    </div>

                    <div className="nx-settings-group">
                      <div className="nx-settings-h3-row">
                        <h3 className="nx-settings-h3">{dict.settings.securityPoliciesHeading}</h3>
                        <ApplyModeBadge mode="restart_required" isEn={isEn} />
                      </div>
                      <p className="nx-settings-sub">{dict.settings.securityPoliciesSub}</p>
                      {!isUnlocked && (
                        <div className="nx-inline-notice">{dict.settings.securityLockedHint}</div>
                      )}
                      {coldNotice && (
                        <div
                          className={`nx-inline-notice ${coldNotice.isError ? "is-error" : ""}`}
                          role={coldNotice.isError ? "alert" : "status"}
                        >
                          {coldNotice.text}
                        </div>
                      )}
                      <div className="nx-policy-list">
                        {/* Explicit security.sandbox_enabled cold-start switch */}
                        <div className="nx-policy-row">
                          <div>
                            <div className="nx-settings-h3-row">
                              <span className="nx-policy-title">
                                {isEn
                                  ? "Process Sandbox Isolation (security.sandbox_enabled)"
                                  : "进程沙箱隔离基线 (security.sandbox_enabled)"}
                              </span>
                              <ApplyModeBadge mode="restart_required" isEn={isEn} />
                            </div>
                            <div className="nx-policy-desc">
                              {isEn
                                ? "Enforces Seatbelt / OS sandbox boundaries on daemon worker spawns. Requires daemon restart."
                                : "为守护进程派生的工具执行器启用操作系统级沙箱隔离边界，变更后需重启守护进程生效。"}
                            </div>
                          </div>
                          <button
                            type="button"
                            role="switch"
                            aria-checked={sandboxEnabled}
                            className={`nx-switch nx-uios-switch ${sandboxEnabled ? "is-on" : ""}`}
                            onClick={() => {
                              const prev = sandboxEnabled;
                              const next = !prev;
                              setSandboxEnabled(next);
                              void handleSaveColdConfigKey("security.sandbox_enabled", next).then(
                                (ok) => {
                                  if (!ok) setSandboxEnabled(prev);
                                }
                              );
                            }}
                            {...axProps(
                              "nx-security-switch-sandbox-enabled",
                              isEn ? "Process Sandbox Isolation" : "进程沙箱隔离基线"
                            )}
                          >
                            <span className="nx-switch-thumb" aria-hidden="true" />
                          </button>
                        </div>

                        {policyRows.map((row) => {
                          const text = dict.settings.securityPolicyLabels[row.key];
                          const slug = row.key.replace(/_/g, "-");
                          const isColdPolicy = COLD_START_POLICY_KEYS.has(row.key);
                          return (
                            <div
                              key={row.key}
                              className={`nx-policy-row ${!isUnlocked ? "is-locked" : ""}`}
                            >
                              <div>
                                <div className="nx-settings-h3-row">
                                  <span className="nx-policy-title">{text.title}</span>
                                  <ApplyModeBadge
                                    mode={isColdPolicy ? "restart_required" : "hot_reload"}
                                    isEn={isEn}
                                  />
                                </div>
                                <div className="nx-policy-desc">{text.desc}</div>
                              </div>
                              <button
                                type="button"
                                role="switch"
                                aria-checked={row.checked}
                                disabled={!isUnlocked}
                                className={`nx-switch nx-uios-switch ${row.checked ? "is-on" : ""}`}
                                onClick={() => void onToggleL2Policy(row.key, !row.checked)}
                                {...axProps(`nx-security-switch-${slug}`, text.title)}
                              >
                                <span className="nx-switch-thumb" aria-hidden="true" />
                              </button>
                            </div>
                          );
                        })}
                      </div>
                    </div>

                    <div className="nx-settings-group">
                      <div className="nx-settings-h3-row">
                        <h3 className="nx-settings-h3">{dict.settings.globalShortcutHeading}</h3>
                        <ApplyModeBadge mode="hot_reload" isEn={isEn} />
                      </div>
                      <p className="nx-settings-sub">{dict.settings.globalShortcutSub}</p>
                      <div className="nx-policy-list">
                        <div className="nx-policy-row">
                          <div>
                            <div className="nx-settings-h3-row">
                              <span className="nx-policy-title">
                                {dict.settings.globalShortcutSwitchTitle}
                              </span>
                            </div>
                            <div className="nx-policy-desc">
                              {dict.settings.globalShortcutSwitchDesc}
                            </div>
                          </div>
                          <button
                            type="button"
                            role="switch"
                            aria-checked={globalShortcutEnabled}
                            disabled={globalShortcutBusy}
                            className={`nx-switch nx-uios-switch ${globalShortcutEnabled ? "is-on" : ""}`}
                            onClick={() => {
                              if (globalShortcutBusy) return;
                              globalShortcutUserToggledRef.current = true;
                              const next = !globalShortcutEnabled;
                              setGlobalShortcutBusy(true);
                              setGlobalShortcutError(null);
                              void nexusBridge
                                .setGlobalShortcutEnabled(next)
                                .then((confirmed) => {
                                  setGlobalShortcutEnabled(Boolean(confirmed));
                                })
                                .catch((err: unknown) => {
                                  const msg = err instanceof Error ? err.message : String(err);
                                  setGlobalShortcutError(
                                    `${dict.settings.globalShortcutErrorPrefix}${msg}`
                                  );
                                })
                                .finally(() => {
                                  setGlobalShortcutBusy(false);
                                });
                            }}
                            {...axProps(
                              "nx-settings-switch-global-shortcut",
                              dict.settings.globalShortcutSwitchTitle
                            )}
                          >
                            <span className="nx-switch-thumb" aria-hidden="true" />
                          </button>
                        </div>
                      </div>
                      {globalShortcutError && (
                        <p className="nx-settings-sub" role="alert">
                          {globalShortcutError}
                        </p>
                      )}
                    </div>

                    <div className="nx-settings-group">
                      <div className="nx-settings-h3-row">
                        <h3 className="nx-settings-h3">{dict.settings.securitySchemaHeading}</h3>
                      </div>
                      <p className="nx-settings-sub">{dict.settings.securitySchemaSub}</p>
                      <form
                        className="nx-schema-form"
                        onSubmit={(e) => void handleExplainSubmit(e)}
                      >
                        <input
                          type="text"
                          value={explainKey}
                          placeholder={dict.settings.securitySchemaPlaceholder}
                          className="nx-text-input"
                          onChange={(e) => setExplainKey(e.target.value)}
                          {...axProps(
                            "nx-security-input-explain-key",
                            dict.settings.securitySchemaHeading
                          )}
                        />
                        <button
                          type="submit"
                          className="nx-secondary-btn"
                          {...axProps(
                            "nx-security-btn-explain",
                            dict.settings.securitySchemaExplainBtn
                          )}
                        >
                          {dict.settings.securitySchemaExplainBtn}
                        </button>
                      </form>

                      {explainedMeta && (
                        <div className="nx-info-card">
                          <div className="nx-schema-result-head">
                            <code className="nx-rwi-mono">{explainedMeta.path.join(".")}</code>
                            <div className="nx-segment-row">
                              <ApplyModeBadge mode={explainedApplyMode} isEn={isEn} />
                              <span className="nx-rwi-pill is-muted">
                                {explainedMeta.risk_level}
                              </span>
                            </div>
                          </div>
                          <div className="nx-info-card-title">
                            {isEn && explainedMeta.title_en
                              ? explainedMeta.title_en
                              : explainedMeta.title}
                          </div>
                          <p className="nx-info-card-body">
                            {isEn && explainedMeta.description_en
                              ? explainedMeta.description_en
                              : explainedMeta.description_zh}
                          </p>
                        </div>
                      )}
                    </div>
                  </div>
                )}

                {/* TAB 6: Extensions & Automation, Diagnostics & About, MCP Control Plane, Daemon Cold-Start & Audit History */}
                {normalizedTab === "daemon_mcp" && (
                  <div className="nx-settings-stack">
                    {/* Extensions & Automation — 1-Click Secondary Console Launchers */}
                    <div
                      className="nx-settings-group"
                      {...axProps(
                        "nx-settings-extensions-section",
                        isEn ? "Extensions and Automation" : "扩展与自动化控制台"
                      )}
                    >
                      <div className="nx-settings-h3-row">
                        <h3 className="nx-settings-h3">
                          <Blocks size={14} strokeWidth={1.85} aria-hidden="true" />
                          <span>{isEn ? "Extensions & Automation" : "扩展与自动化"}</span>
                        </h3>
                      </div>
                      <p className="nx-settings-sub">
                        {isEn
                          ? "Launch workspace consoles on demand without cluttering the sidebar."
                          : "按需一键直达 6 大扩展与自动化控制台，保持主工作区纯净聚焦。"}
                      </p>
                      <div className="nx-settings-console-grid">
                        {[
                          {
                            id: "marketplace",
                            label: dict.sidebar.marketplace,
                            desc: isEn ? "Skills, Plugins & MCP servers" : "Skills、插件与外部 MCP",
                            icon: <Blocks size={14} strokeWidth={1.8} aria-hidden="true" />,
                            onClick: onOpenMarketplace,
                          },
                          {
                            id: "rag",
                            label: dict.sidebar.rag,
                            desc: isEn ? "Hybrid BM25 + Vector index" : "本地混合知识库索引与检索",
                            icon: <Database size={14} strokeWidth={1.8} aria-hidden="true" />,
                            onClick: onOpenRag,
                          },
                          {
                            id: "prs",
                            label: dict.sidebar.prConsoleNav,
                            desc: isEn ? "Pull request review & triage" : "PR 审阅、CI 与合并工作流",
                            icon: <GitPullRequest size={14} strokeWidth={1.8} aria-hidden="true" />,
                            onClick: onOpenPrConsole,
                          },
                          {
                            id: "issues",
                            label: dict.sidebar.issueConsoleNav,
                            desc: isEn ? "Issue queue & fix dispatch" : "Issue 列表与自动修复分派",
                            icon: <CircleDot size={14} strokeWidth={1.8} aria-hidden="true" />,
                            onClick: onOpenIssueConsole,
                          },
                          {
                            id: "usage",
                            label: dict.sidebar.usageLeaderboardNav,
                            desc: isEn ? "Token usage & FinOps breakdown" : "项目 Token 消耗与 FinOps 排行",
                            icon: <BarChart3 size={14} strokeWidth={1.8} aria-hidden="true" />,
                            onClick: handleUsageLaunch,
                          },
                          {
                            id: "scheduled-tasks",
                            label: dict.sidebar.scheduledTasksNav,
                            desc: isEn ? "Recurring cron & autonomous jobs" : "周期 Cron 与自动巡检调度",
                            icon: <CalendarClock size={14} strokeWidth={1.8} aria-hidden="true" />,
                            onClick: onOpenScheduledTasks,
                          },
                        ].map((consoleItem) => (
                          <button
                            key={consoleItem.id}
                            type="button"
                            className="nx-settings-console-card"
                            disabled={!consoleItem.onClick}
                            onClick={() => {
                              if (!consoleItem.onClick) return;
                              onClose();
                              consoleItem.onClick();
                            }}
                            {...axProps(
                              `nx-settings-launch-${consoleItem.id}`,
                              consoleItem.label
                            )}
                          >
                            <span className="nx-settings-console-icon">{consoleItem.icon}</span>
                            <span className="nx-settings-console-copy">
                              <span className="nx-settings-console-title">{consoleItem.label}</span>
                              <span className="nx-settings-console-desc">{consoleItem.desc}</span>
                            </span>
                          </button>
                        ))}
                      </div>
                    </div>

                    {/* Diagnostics & About — Daemon Live Status + Doctor + About + Feedback */}
                    <div
                      className="nx-settings-group"
                      {...axProps(
                        "nx-settings-diagnostics-section",
                        isEn ? "Diagnostics and About" : "运行诊断与关于"
                      )}
                    >
                      <div className="nx-settings-h3-row">
                        <h3 className="nx-settings-h3">
                          <Activity size={14} strokeWidth={1.85} aria-hidden="true" />
                          <span>{isEn ? "Diagnostics & About" : "运行诊断与关于"}</span>
                        </h3>
                        <span
                          className={`nx-rwi-pill ${
                            transportMode === "offline" || connectionStatus === "disconnected"
                              ? "is-danger"
                              : connectionStatus === "reconnecting"
                                ? "is-warn"
                                : "is-ok"
                          }`}
                        >
                          {transportMode === "offline" || connectionStatus === "disconnected"
                            ? isEn
                              ? "Daemon Offline"
                              : "服务离线"
                            : connectionStatus === "reconnecting"
                              ? isEn
                                ? "Reconnecting…"
                                : "正在重连…"
                              : transportMode === "live_uds"
                                ? dict.sidebar.connectedLive
                                : dict.sidebar.connectedLoopback}
                        </span>
                      </div>
                      <p className="nx-settings-sub">
                        {daemonVersion
                          ? isEn
                            ? `Daemon nexusd v${daemonVersion}${daemonBootId ? ` · Boot ${daemonBootId.slice(0, 12)}` : ""}`
                            : `守护进程 nexusd v${daemonVersion}${daemonBootId ? ` · 启动标识 ${daemonBootId.slice(0, 12)}` : ""}`
                          : isEn
                            ? "Inspect daemon health, run diagnostics, view version info, or report an issue."
                            : "查看后台守护进程实时状态、运行自检诊断、查看版本信息或提交问题反馈。"}
                      </p>
                      {doctorNotice && (
                        <div
                          className={`nx-inline-notice ${doctorNotice.isError ? "is-error" : ""}`}
                          role={doctorNotice.isError ? "alert" : "status"}
                        >
                          {doctorNotice.text}
                        </div>
                      )}
                      <div className="nx-settings-diag-actions">
                        <button
                          type="button"
                          className="nx-secondary-btn"
                          disabled={doctorBusy}
                          onClick={() => void handleRunDoctor()}
                          {...axProps(
                            "nx-settings-btn-daemon-doctor",
                            isEn ? "Run Daemon Doctor" : "运行守护进程自检"
                          )}
                        >
                          {doctorBusy ? (
                            <Loader2 size={13} className="nx-spin" aria-hidden="true" />
                          ) : (
                            <Stethoscope size={13} strokeWidth={1.8} aria-hidden="true" />
                          )}
                          <span>{isEn ? "Run Doctor" : "运行自检 Doctor"}</span>
                        </button>

                        {onOpenAbout && (
                          <button
                            type="button"
                            className="nx-secondary-btn"
                            onClick={onOpenAbout}
                            {...axProps(
                              "nx-settings-diag-btn-about",
                              isEn ? "About Nexus" : "关于 Nexus"
                            )}
                          >
                            <Info size={13} strokeWidth={1.8} aria-hidden="true" />
                            <span>{isEn ? "About Nexus" : "关于 Nexus"}</span>
                          </button>
                        )}

                        {onOpenFeedback && (
                          <button
                            type="button"
                            className="nx-secondary-btn"
                            onClick={onOpenFeedback}
                            {...axProps(
                              "nx-settings-diag-btn-feedback",
                              isEn ? "Submit Feedback" : "问题反馈"
                            )}
                          >
                            <MessageSquareWarning size={13} strokeWidth={1.8} aria-hidden="true" />
                            <span>{isEn ? "Submit Feedback" : "问题反馈"}</span>
                          </button>
                        )}
                      </div>
                    </div>

                    {/* Pending Restart Alert Box */}
                    {mergedPendingRestartKeys.length > 0 && (
                      <div className="nx-restart-banner" role="status">
                        <div className="nx-restart-banner-main">
                          <span className="nx-restart-banner-icon" aria-hidden="true">
                            <AlertTriangle size={15} strokeWidth={2} />
                          </span>
                          <div className="nx-restart-banner-copy">
                            <div className="nx-restart-banner-headline">
                              <strong>
                                {isEn
                                  ? `${mergedPendingRestartKeys.length} cold-start changes awaiting daemon restart`
                                  : `当前有 ${mergedPendingRestartKeys.length} 项冷启动配置待重启生效`}
                              </strong>
                              <ApplyModeBadge mode="restart_required" isEn={isEn} />
                            </div>
                            <div className="nx-restart-banner-keys">
                              {mergedPendingRestartKeys.map((k) => (
                                <code key={k} className="nx-restart-key-chip">
                                  {k}
                                </code>
                              ))}
                            </div>
                          </div>
                        </div>
                        {onRestartDaemon && (
                          <button
                            type="button"
                            className="nx-restart-btn-primary"
                            disabled={restartingDaemon}
                            onClick={() => void handleRestartDaemonNow()}
                            {...axProps(
                              "nx-settings-btn-restart-daemon",
                              isEn ? "Restart Daemon Now" : "立即重启生效"
                            )}
                          >
                            {restartingDaemon ? (
                              <Loader2 size={12} className="nx-spin" aria-hidden="true" />
                            ) : (
                              <RefreshCw size={12} strokeWidth={2} aria-hidden="true" />
                            )}
                            <span>{isEn ? "Restart Daemon Now" : "立即重启生效"}</span>
                          </button>
                        )}
                      </div>
                    )}

                    {/* External MCP Control Plane Status */}
                    <div className="nx-settings-group">
                      <div className="nx-settings-h3-row">
                        <h3 className="nx-settings-h3">
                          <Plug size={14} strokeWidth={1.85} aria-hidden="true" />
                          <span>
                            {isEn
                              ? "External MCP Control Plane (nexus mcp-server)"
                              : "MCP 外部控制面（nexus mcp-server）"}
                          </span>
                        </h3>
                      </div>
                      <div className="nx-mcp-status-card">
                        <div className="nx-mcp-status-top">
                          <div>
                            <div className="nx-info-card-title">
                              {isEn
                                ? "JSON-RPC 2.0 Stdio Control Plane Ready"
                                : "JSON-RPC 2.0 Stdio 外部控制面已就绪"}
                            </div>
                            <p className="nx-settings-sub">
                              {isEn
                                ? `Exposes ${totalMcpTools} typed tools across ${MCP_CAPABILITY_DOMAINS.length} domains for external IDEs and peer agents.`
                                : `面向外部 IDE 与多代理系统开放 ${MCP_CAPABILITY_DOMAINS.length} 大域、共 ${totalMcpTools} 项强类型控制工具。`}
                            </p>
                          </div>
                          <span className="nx-rwi-pill is-ok">
                            {isEn ? `Ready · ${totalMcpTools} Tools` : `就绪 · ${totalMcpTools} 能力`}
                          </span>
                        </div>

                        <div className="nx-mcp-cap-grid">
                          {MCP_CAPABILITY_DOMAINS.map((dom) => (
                            <span key={dom.key} className="nx-rwi-pill is-muted">
                              {isEn ? dom.en : dom.zh} · {dom.tools}
                            </span>
                          ))}
                        </div>

                        <div className="nx-mcp-cmd-bar">
                          <code>nexus mcp-server --stdio</code>
                          <button
                            type="button"
                            className="nx-mini-btn"
                            onClick={handleCopyMcpCommand}
                          >
                            {copiedMcpCmd ? (
                              <Check size={11} strokeWidth={2.2} aria-hidden="true" />
                            ) : (
                              <Copy size={11} strokeWidth={1.9} aria-hidden="true" />
                            )}
                            <span>
                              {copiedMcpCmd
                                ? isEn
                                  ? "Copied"
                                  : "已复制"
                                : isEn
                                  ? "Copy CLI"
                                  : "复制启动命令"}
                            </span>
                          </button>
                        </div>
                      </div>
                    </div>

                    {/* Cold-Start Daemon & Telemetry Settings */}
                    <div className="nx-settings-group">
                      <div className="nx-settings-h3-row">
                        <h3 className="nx-settings-h3">
                          <Server size={14} strokeWidth={1.85} aria-hidden="true" />
                          <span>
                            {isEn
                              ? "Daemon Socket, Telemetry & Proxy (Cold-Start)"
                              : "守护进程、遥测与代理配置（冷启动项）"}
                          </span>
                        </h3>
                        <ApplyModeBadge mode="restart_required" isEn={isEn} />
                      </div>
                      <p className="nx-settings-sub">
                        {isEn
                          ? "Changes here persist immediately to config storage and take effect after restarting nexusd."
                          : "以下底层运行态参数会立即写入配置，并在重启守护进程后完全生效。"}
                      </p>

                      {coldNotice && (
                        <div
                          className={`nx-inline-notice ${coldNotice.isError ? "is-error" : ""}`}
                          role={coldNotice.isError ? "alert" : "status"}
                        >
                          {coldNotice.text}
                        </div>
                      )}

                      <div className="nx-cold-config-list">
                        {[
                          {
                            key: "daemon.socket_dir",
                            label: isEn ? "Daemon Socket Directory" : "守护进程 Socket 目录",
                            placeholder: "~/.nexus/run",
                            value: daemonSocketDir,
                            onChange: setDaemonSocketDir,
                          },
                          {
                            key: "telemetry.otlp_endpoint",
                            label: isEn ? "OpenTelemetry OTLP Endpoint" : "OpenTelemetry OTLP 上报地址",
                            placeholder: "http://127.0.0.1:4317",
                            value: telemetryOtlpEndpoint,
                            onChange: setTelemetryOtlpEndpoint,
                          },
                          {
                            key: "network.proxy_url",
                            label: isEn ? "Outbound Network Proxy URL" : "全局网络代理地址",
                            placeholder: "http://127.0.0.1:7890",
                            value: networkProxyUrl,
                            onChange: setNetworkProxyUrl,
                          },
                        ].map((field) => {
                          const isPending = mergedPendingRestartKeys.includes(field.key);
                          return (
                            <div
                              key={field.key}
                              className={`nx-cold-config-card ${isPending ? "is-pending" : ""}`}
                            >
                              <div className="nx-cold-config-head">
                                <div>
                                  <span className="nx-field-label">{field.label}</span>{" "}
                                  <code className="nx-vault-card-key">{field.key}</code>
                                </div>
                                <ApplyModeBadge mode="restart_required" isEn={isEn} />
                              </div>
                              <div className="nx-schema-form">
                                <input
                                  type="text"
                                  className="nx-text-input"
                                  value={field.value}
                                  placeholder={field.placeholder}
                                  aria-label={field.key}
                                  onChange={(e) => field.onChange(e.target.value)}
                                />
                                <button
                                  type="button"
                                  className="nx-secondary-btn"
                                  onClick={() =>
                                    void handleSaveColdConfigKey(field.key, field.value.trim())
                                  }
                                >
                                  {isEn ? "Save" : "保存"}
                                </button>
                              </div>
                            </div>
                          );
                        })}
                      </div>
                    </div>

                    {/* Config Catalog Apply-Mode Matrix (when provided) */}
                    {configCatalog.length > 0 && (
                      <div className="nx-settings-group">
                        <div className="nx-settings-h3-row">
                          <h3 className="nx-settings-h3">
                            {isEn ? "Configuration Schema Catalog" : "全量配置生效模式目录"}
                          </h3>
                          <span className="nx-rwi-pill is-muted">{configCatalog.length}</span>
                        </div>
                        <div className="nx-catalog-table">
                          {configCatalog.map((item) => (
                            <div key={item.path} className="nx-catalog-row">
                              <div className="nx-catalog-row-main">
                                <code className="nx-rwi-mono">{item.path}</code>
                                {item.description && (
                                  <span className="nx-catalog-row-desc">{item.description}</span>
                                )}
                              </div>
                              <div className="nx-segment-row">
                                <ApplyModeBadge
                                  mode={
                                    item.apply_mode === "restart_required"
                                      ? "restart_required"
                                      : "hot_reload"
                                  }
                                  isEn={isEn}
                                />
                                {item.risk_level && (
                                  <span className="nx-rwi-pill is-muted">{item.risk_level}</span>
                                )}
                              </div>
                            </div>
                          ))}
                        </div>
                      </div>
                    )}

                    {/* Schema Explain + Config Audit History & Rollback */}
                    <div className="nx-settings-group">
                      <div className="nx-settings-row-head">
                        <div>
                          <div className="nx-settings-h3-row">
                            <h3 className="nx-settings-h3">{dict.settings.historyHeading}</h3>
                          </div>
                          <p className="nx-settings-sub">{dict.settings.historySub}</p>
                        </div>
                        <span className="nx-rwi-mono">
                          {dict.settings.historyCurrentRev(currentConfigRev)}
                        </span>
                      </div>

                      {configHistory.length === 0 ? (
                        <p className="nx-rwi-muted">{dict.settings.historyEmpty}</p>
                      ) : (
                        <div className="nx-history-list">
                          {configHistory.map((entry) => (
                            <div key={entry.revision} className="nx-history-row">
                              <div className="nx-history-meta">
                                <History size={13} strokeWidth={1.75} aria-hidden="true" />
                                <span className="nx-rwi-mono">#{entry.revision}</span>
                                <span className="nx-history-summary">{entry.summary}</span>
                              </div>
                              {entry.revision !== currentConfigRev && (
                                <button
                                  type="button"
                                  className="nx-mini-btn"
                                  onClick={() => void onRollbackConfig(entry.revision)}
                                  {...axProps(
                                    `nx-settings-btn-rollback-${entry.revision}`,
                                    dict.settings.historyRollbackAria(entry.revision)
                                  )}
                                >
                                  <RotateCcw size={11} strokeWidth={1.75} aria-hidden="true" />
                                  <span>{dict.settings.historyRollback}</span>
                                </button>
                              )}
                            </div>
                          ))}
                        </div>
                      )}
                    </div>
                  </div>
                )}
              </>
            )}
          </div>
        </section>
      </dialog>
    </div>
  );
};
