import { Channel, invoke } from "@tauri-apps/api/core";
import { getCurrentWindow } from "@tauri-apps/api/window";
import {
  type ApprovalDecision,
  type ApprovalRequest,
  type ApplyDiffHunkDecision,
  type ArtifactKind,
  type ArtifactRecord,
  type BackgroundTaskSummary,
  type ComputerUseSubstrateStatus,
  type ConfigFieldMeta,
  type ConfigRevisionSummary,
  type ContextWindowBreakdown,
  type DaemonRestartActionResult,
  type DecodedWireFrame,
  type DiagnosticBundle,
  type ExternalMcpServerConfig,
  type FeedbackIssueResult,
  FrameTag,
  type GitHubIssueSummary,
  type GitWorkspaceStatus,
  type GoalSpec,
  type HtmlCardSpec,
  type IssueWorktreeSessionInfo,
  type ModelOptionSchema,
  type ModelRuntimeOptions,
  type GraphNodeStatus,
  type L2SecurityPolicyState,
  type LedgerEventTimestamp,
  type McpPromptDescriptor,
  type McpResourceDescriptor,
  type McpServerStatusSummary,
  type ModelRole,
  type PermissionMode,
  type PlanDraftRecord,
  type PluginStatusSummary,
  type PrCheckoutWorktreeInfo,
  type ProjectInitKind,
  type ProjectRecord,
  type ProjectUsageRow,
  type ProjectWorkspaceConfig,
  type PromptAttachment,
  type ProtocolUsageDailyPoint,
  type ProviderHealthEntry,
  type PullRequestDetail,
  type PullRequestSummary,
  type QueuedPromptRecord,
  type RagHitSummary,
  type RagIndexStats,
  type RewindScope,
  type ScheduledTaskEnriched,
  type SecretPresenceRecord,
  type SecretSidecarSummary,
  type SectionRecord,
  type SemanticEvent,
  type ServerResponse,
  type SessionAnnotation,
  type SessionCostSummary,
  type SessionOrganizationMeta,
  type SessionSearchHit,
  type SessionSummary,
  type SettingsPresetSummary,
  type ScheduledTaskRecord,
  type ShellBootstrapInfo,
  type SkillSummary,
  type StagedDiffBatchSummary,
  type SubAgentGovernanceConfig,
  type SubAgentRequest,
  type SubAgentRunSummary,
  type SubAgentTreeNode,
  type TodoStepItem,
  type TokenDeltaPacket,
  type ToolCallTrace,
  type ToolIconRuntimeMeta,
  type ToolIconSpec,
  type ToolPermissionRule,
  type TouchIdUnlockReceipt,
  type UsageLeaderboardSnapshot,
  type UserQuestionAnswer,
  type UserQuestionRequest,
  WireFrameStreamDecoder,
  encodeWireFrame,
} from "./wireProtocol";
import {
  DEFAULT_GITHUB_REPO_SLUG,
  buildClientFallbackDiagnosticsMarkdown,
  buildPrefilledGitHubIssueUrl,
  normalizeRepoSlug,
  sanitizeDiagnosticText,
} from "./feedbackDiagnostics";
import { MODEL_OPTIONS } from "./i18n";

export interface UiTelemetryPayload {
  appliedStreamSeq: number;
  appliedLedgerSeq: number;
  activeSessionId: string | null;
  stateRev: number;
  consoleErrorCount: number;
  axInteractiveCount: number;
  pendingApprovalIds: string[];
  activeSurface: string;
  imeComposing: boolean;
  xtermScreenReaderMode: boolean;
}

export function isTauriRuntime(): boolean {
  return (
    typeof window !== "undefined" &&
    Boolean((window as unknown as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__)
  );
}

const utf8Encoder = new TextEncoder();

function computeShortFingerprint(input: string): string {
  let h1 = 0x811c9dc5;
  let h2 = 0x9e3779b1;
  for (let i = 0; i < input.length; i++) {
    const c = input.charCodeAt(i);
    h1 = Math.imul(h1 ^ c, 0x01000193);
    h2 = Math.imul(h2 ^ (c + i), 0x85ebca6b);
  }
  const partA = (h1 >>> 0).toString(16).padStart(8, "0");
  const partB = (h2 >>> 0).toString(16).padStart(8, "0");
  return `${partA}${partB}`.slice(0, 12);
}

const PREVIEW_CONFIG_CATALOG: ConfigFieldMeta[] = [
  {
    path: ["ui", "theme"],
    title: "界面外观主题",
    title_en: "Appearance Theme",
    description_zh: "切换 CLI 与 macOS 桌面共享外观模式（auto 跟随系统 / dark 深色 / light 浅色）。",
    description_en: "Switch shared CLI & macOS Desktop appearance (`auto` / `dark` / `light`).",
    risk_level: "l0_safe",
    is_secret: false,
    volatile_hot_reload: true,
    apply_mode: "hot_reload",
    category: "appearance",
  },
  {
    path: ["ui", "theme_preset"],
    title: "视觉主题预设",
    title_en: "Visual Theme Preset",
    description_zh: "选择共享视觉预设（tahoe-glass / linear-carbon / tokyo-night / paper-light / solarized）。",
    description_en: "Select visual theme preset (`tahoe-glass`, `linear-carbon`, `tokyo-night`, `paper-light`, `solarized`).",
    risk_level: "l0_safe",
    is_secret: false,
    volatile_hot_reload: true,
    apply_mode: "hot_reload",
    category: "appearance",
  },
  {
    path: ["ui", "language"],
    title: "界面显示语言",
    title_en: "Display Language",
    description_zh: "切换 CLI TUI 与 macOS 桌面全局显示语言（zh-CN 简体中文 / en-US English）。",
    description_en: "Switch global display language across CLI TUI and macOS Desktop (`zh-CN` / `en-US`).",
    risk_level: "l0_safe",
    is_secret: false,
    volatile_hot_reload: true,
    apply_mode: "hot_reload",
    category: "appearance",
  },
  {
    path: ["ui", "font_size"],
    title: "正文字号",
    title_en: "Editor & Chat Font Size",
    description_zh: "调整对话流与代码差异视图正文字号（12–20）。",
    description_en: "Adjust font size for conversation stream and diff views (12–20).",
    risk_level: "l0_safe",
    is_secret: false,
    volatile_hot_reload: true,
    apply_mode: "hot_reload",
    category: "appearance",
  },
  {
    path: ["ui", "density"],
    title: "界面排版密度",
    title_en: "Interface Density",
    description_zh: "在舒适阅读模式（comfortable）与高密度工程模式（compact）间切换。",
    description_en: "Switch between `comfortable` and `compact` workspace density.",
    risk_level: "l0_safe",
    is_secret: false,
    volatile_hot_reload: true,
    apply_mode: "hot_reload",
    category: "appearance",
  },
  {
    path: ["ui", "material"],
    title: "界面视觉材质",
    title_en: "Surface Material",
    description_zh: "在 macOS Tahoe Liquid Glass 液态玻璃与 Neural Console 零模糊极速材质间切换。",
    description_en: "Switch between `liquid-glass` and zero-blur `neural-console` material.",
    risk_level: "l0_safe",
    is_secret: false,
    volatile_hot_reload: true,
    apply_mode: "hot_reload",
    category: "appearance",
  },
  {
    path: ["ui", "reduce_motion"],
    title: "减少动态效果",
    title_en: "Reduce Motion",
    description_zh: "开启后立即暂停动态壁纸与高频过渡动效，优先续航与无障碍体验。",
    description_en: "Pause dynamic wallpapers and high-frequency transitions immediately.",
    risk_level: "l0_safe",
    is_secret: false,
    volatile_hot_reload: true,
    apply_mode: "hot_reload",
    category: "appearance",
  },
  {
    path: ["ui", "gpu_budget"],
    title: "GPU 渲染预算",
    title_en: "GPU Render Budget",
    description_zh: "控制三场景壁纸着色器帧率上限（low 静态 / balanced 30fps / high 60fps）。",
    description_en: "Control wallpaper frame budget (`low` static, `balanced` 30fps, `high` 60fps).",
    risk_level: "l0_safe",
    is_secret: false,
    volatile_hot_reload: true,
    apply_mode: "hot_reload",
    category: "appearance",
  },
  {
    path: ["ui", "performance_profile"],
    title: "画质与性能预设",
    title_en: "Performance Preset Profile",
    description_zh: "一键联动材质、动效、GPU 预算与子代理配额的三档游戏预设。",
    description_en: "Three-tier preset linking material, motion, GPU budget, and SubAgent quotas.",
    risk_level: "l0_safe",
    is_secret: false,
    volatile_hot_reload: true,
    apply_mode: "hot_reload",
    category: "appearance",
  },
  {
    path: ["permissions", "default_mode"],
    title: "默认权限策略模式",
    title_en: "Default Permission Mode",
    description_zh: "设置新会话默认运行权限模式（plan / ask / auto_edit / full_access）。",
    description_en: "Default per-session runtime permission mode (`plan`, `ask`, `auto_edit`, `full_access`).",
    risk_level: "l0_safe",
    is_secret: false,
    volatile_hot_reload: true,
    apply_mode: "hot_reload",
    category: "permissions",
  },
  {
    path: ["routing", "session_primary"],
    title: "主会话默认模型",
    title_en: "Primary Session Model",
    description_zh: "在已授信 Provider 池中切换长程主会话默认模型。",
    description_en: "Select the default model slot for long-lived primary sessions.",
    risk_level: "l0_safe",
    is_secret: false,
    volatile_hot_reload: true,
    apply_mode: "hot_reload",
    category: "models",
  },
  {
    path: ["providers", "magpie", "base_url"],
    title: "Magpie 模型网关地址",
    title_en: "Magpie Gateway Base URL",
    description_zh: "配置本地或私有 Magpie OpenAI 兼容网关端点（L1 敏感变更）。",
    description_en: "Configure local or private Magpie OpenAI-compatible gateway URL (L1 sensitive).",
    risk_level: "l1_sensitive",
    is_secret: false,
    volatile_hot_reload: true,
    apply_mode: "hot_reload",
    category: "models",
  },
  {
    path: ["daemon", "socket_dir"],
    title: "守护进程 Socket 目录",
    title_en: "Daemon Socket Directory",
    description_zh: "nexusd Unix Domain Socket 监听目录，修改后需重启守护进程重新绑定。",
    description_en: "Unix Domain Socket directory for nexusd; requires daemon restart.",
    risk_level: "l1_sensitive",
    is_secret: false,
    volatile_hot_reload: false,
    apply_mode: "restart_required",
    category: "daemon",
  },
  {
    path: ["telemetry", "otlp_endpoint"],
    title: "OpenTelemetry OTLP 上报地址",
    title_en: "OpenTelemetry OTLP Endpoint",
    description_zh: "外部 OTLP gRPC/HTTP 遥测采集端点，需重启守护进程重建 Exporter。",
    description_en: "External OTLP exporter endpoint; requires daemon restart.",
    risk_level: "l1_sensitive",
    is_secret: false,
    volatile_hot_reload: false,
    apply_mode: "restart_required",
    category: "daemon",
  },
  {
    path: ["network", "proxy_url"],
    title: "全局网络代理地址",
    title_en: "Outbound Network Proxy URL",
    description_zh: "守护进程出站 HTTP/SOCKS 代理地址，变更后需重启守护进程重建连接池。",
    description_en: "Outbound proxy URL for daemon HTTP pools; requires daemon restart.",
    risk_level: "l1_sensitive",
    is_secret: false,
    volatile_hot_reload: false,
    apply_mode: "restart_required",
    category: "daemon",
  },
  {
    path: ["security", "sandbox_enabled"],
    title: "macOS Seatbelt 强隔离沙箱开关",
    title_en: "macOS Seatbelt Mandatory Sandbox",
    description_zh: "核心安全底线：严禁任何 AI/MCP 关闭沙箱，仅限人类在安全中心刷 Touch ID 修改，且需重启生效。",
    description_en: "L2 baseline: AI/MCP can never disable Seatbelt sandboxing; requires Touch ID & daemon restart.",
    risk_level: "l2_forbidden",
    is_secret: false,
    volatile_hot_reload: false,
    apply_mode: "restart_required",
    category: "security",
  },
  {
    path: ["security", "computer_use_self_tamper_lock"],
    title: "Computer Use 防自审批与鉴权硬锁",
    title_en: "Computer Use Anti-Self-Tamper Lock",
    description_zh: "核心安全底线：永久禁止 AI 通过 RWI 操控 Nexus.app 审批弹窗、钥匙串或 Touch ID 鉴权框。",
    description_en: "L2 baseline: blocks AI from using RWI Computer Use to click Nexus approvals, Keychain, or Touch ID.",
    risk_level: "l2_forbidden",
    is_secret: false,
    volatile_hot_reload: false,
    apply_mode: "restart_required",
    category: "security",
  },
];

const PREVIEW_SETTINGS_PRESETS: SettingsPresetSummary[] = [
  {
    id: "eco_battery",
    name: "轻量省电 (Eco Battery)",
    description: "降低 GPU 动效与背景渲染开销，优先紧凑排版与轻量 SubAgent 配额，适合续航与低噪办公。",
    apply_mode: "hot_reload",
    patches: [
      ["ui.material", "neural-console"],
      ["ui.reduce_motion", true],
      ["ui.gpu_budget", "low"],
      ["ui.performance_profile", "eco_battery"],
      ["ui.composer_density", "compact"],
      ["context.compaction_threshold_pct", 75],
    ],
    subagent_governance: {
      max_depth: 2,
      max_concurrent_per_session: 2,
      max_total_per_session: 8,
    },
  },
  {
    id: "balanced_flagship",
    name: "均衡旗舰 (Balanced Flagship)",
    description: "Liquid Glass 材质、流畅过渡动效与均衡多代理并发配额，兼顾观感与工程吞吐。",
    apply_mode: "hot_reload",
    patches: [
      ["ui.material", "liquid-glass"],
      ["ui.reduce_motion", false],
      ["ui.gpu_budget", "balanced"],
      ["ui.performance_profile", "balanced_flagship"],
      ["ui.composer_density", "comfortable"],
      ["context.compaction_threshold_pct", 82],
    ],
    subagent_governance: {
      max_depth: 3,
      max_concurrent_per_session: 6,
      max_total_per_session: 24,
    },
  },
  {
    id: "geek_max",
    name: "极客全开 (Geek Max)",
    description: "满血视觉预算、高密度信息流与最高 5 层 / 10 并发 SubAgent 调度配额，面向极限多代理工程。",
    apply_mode: "hot_reload",
    patches: [
      ["ui.material", "liquid-glass"],
      ["ui.reduce_motion", false],
      ["ui.gpu_budget", "high"],
      ["ui.performance_profile", "geek_max"],
      ["ui.density", "compact"],
      ["ui.composer_density", "compact"],
      ["context.compaction_threshold_pct", 90],
    ],
    subagent_governance: {
      max_depth: 5,
      max_concurrent_per_session: 10,
      max_total_per_session: 48,
    },
  },
];

function isRestartRequiredConfigKey(key: string): boolean {
  const catalogEntry = PREVIEW_CONFIG_CATALOG.find((m) => m.path.join(".") === key);
  if (catalogEntry?.apply_mode) {
    return catalogEntry.apply_mode === "restart_required";
  }
  return (
    key.startsWith("daemon.") ||
    key.startsWith("telemetry.") ||
    key.startsWith("network.") ||
    key === "security.sandbox_enabled" ||
    key === "security.computer_use_self_tamper_lock"
  );
}

const configMutationListeners = new Set<(key?: string) => void>();
function emitConfigMutated(key?: string): void {
  for (const listener of configMutationListeners) {
    try {
      listener(key);
    } catch {
      // ignore listener errors
    }
  }
}

const PREVIEW_MCP_SERVERS: McpServerStatusSummary[] = [
  {
    name: "nexus-computer-use",
    transport: "managed-rwi-sidecar",
    lazy_tier: "tier1-default-primary",
    status: "standby",
    tool_count: 53,
    summary: "RWI Native Computer Use substrate for desktop, window, and browser control.",
  },
  {
    name: "nexus-rag",
    transport: "in-process-zero-copy",
    lazy_tier: "core-resident",
    status: "healthy",
    tool_count: 4,
    summary: "Hybrid BM25 + Vector + Rerank local workspace knowledge base engine.",
  },
  {
    name: "nexus-web",
    transport: "in-process-zero-copy",
    lazy_tier: "tier1-lazy",
    status: "healthy",
    tool_count: 3,
    summary: "Policy-checked web search (Brave/Tavily/SearXNG/DuckDuckGo) and safe Markdown fetch.",
  },
  {
    name: "nexus-config",
    transport: "in-process-zero-copy",
    lazy_tier: "core-resident",
    status: "healthy",
    tool_count: 5,
    summary: "Explainable L0/L1/L2 configuration schema, CAS patches, and redacted secret metadata.",
  },
  {
    name: "nexus-fs",
    transport: "in-process-zero-copy",
    lazy_tier: "core-resident",
    status: "healthy",
    tool_count: 6,
    summary: "Optimistic-CAS single and 2PC transactional batch workspace file operations.",
  },
  {
    name: "nexus-pty",
    transport: "in-process-zero-copy",
    lazy_tier: "core-resident",
    status: "healthy",
    tool_count: 4,
    summary: "Seatbelt-isolated shared PTY execution with live streaming and hot-upgrade shim.",
  },
  {
    name: "nexus-memory",
    transport: "in-process-zero-copy",
    lazy_tier: "core-resident",
    status: "healthy",
    tool_count: 5,
    summary: "Four-tier FTS5 session & project memory with bounded summary card injection.",
  },
];

const PREVIEW_WORKSPACE_FILES: string[] = [
  "README.md",
  "Cargo.toml",
  "apps/desktop/package.json",
  "apps/desktop/src/App.tsx",
  "apps/desktop/src/styles/workbench.css",
  "apps/desktop/src/lib/tauriBridge.ts",
  "apps/desktop/src/lib/wireProtocol.ts",
  "apps/desktop/src/lib/useAppearance.ts",
  "apps/desktop/src/lib/i18n.ts",
  "apps/desktop/src-tauri/src/commands.rs",
  "apps/desktop/src-tauri/src/uds_client.rs",
  "crates/nexus-protocol/src/lib.rs",
  "crates/nexus-types/src/lib.rs",
  "crates/nexus-vault/src/schema.rs",
];

class BrowserPreviewFallbackDaemon {
  private projects: ProjectRecord[] = [
    {
      project_id: "prj_01JNXS0000COREHARNESS00001",
      name: "nexus",
      root_path: "/workspace/nexus",
      git_branch: "main",
      updated_at_ms: Date.now(),
    },
  ];
  private sections: SectionRecord[] = [
    {
      section_id: "sec_01JNXS0000WORKBENCH000001",
      project_id: "prj_01JNXS0000COREHARNESS00001",
      name: "工作台重构",
      sort_order: 0,
      collapsed: false,
      updated_at_ms: Date.now(),
    },
  ];
  private sessions: SessionSummary[] = [];
  private sessionMeta = new Map<string, SessionOrganizationMeta>();
  private sessionCreatedAtMs = new Map<string, number>();
  private sessionEventTimestamps = new Map<string, LedgerEventTimestamp[]>();
  private permissionRules: ToolPermissionRule[] = [
    {
      rule_id: "prm_01JNXS0000CARGOTEST000001",
      tool_pattern: "pty_exec",
      argument_pattern: "cargo test*",
      decision: "allow",
      scope: "global",
      note: "Allow read-only Rust test runs without prompting",
      created_at_ms: Date.now(),
    },
    {
      rule_id: "prm_01JNXS0000RMRFDENY0000002",
      tool_pattern: "pty_exec",
      argument_pattern: "rm -rf /*",
      decision: "deny",
      scope: "global",
      note: "Hard deny destructive recursive root deletion",
      created_at_ms: Date.now(),
    },
  ];
  private artifacts: ArtifactRecord[] = [];
  private stagedBatches = new Map<string, StagedDiffBatchSummary>();
  private plugins: PluginStatusSummary[] = [
    {
      id: "uios-studio",
      format: "SKILL.md",
      installed: true,
      hooks_count: 2,
      description: "UI Quality OS Creative Studio & macOS Tahoe craft standards (~/.agents/skills)",
    },
    {
      id: "apple-design",
      format: "SKILL.md",
      installed: true,
      hooks_count: 1,
      description: "Apple fluid motion, spring physics, materials, and typography guidelines",
    },
    {
      id: "nexus-memory-system",
      format: ".claude-plugin",
      installed: false,
      hooks_count: 3,
      description: "Cross-harness transactional CAS file-batch & FTS5 session search",
    },
  ];
  private ragStats: RagIndexStats = {
    total_documents: 0,
    total_chunks: 0,
    embedding_provider: "local_hash",
    embedding_dimensions: 256,
    last_indexed_at_ms: 0,
  };
  private indexedPaths: string[] = [];
  private scheduledTasks: ScheduledTaskRecord[] = [];
  private scheduledTasksEnriched = new Map<string, ScheduledTaskEnriched>();
  private projectWorkspaceConfigs = new Map<string, ProjectWorkspaceConfig>();
  private previewPrs: PullRequestSummary[] = [];
  private previewPrDetails = new Map<number, PullRequestDetail>();
  private previewIssues: GitHubIssueSummary[] = [];
  private previewNextPrNumber = 101;
  private previewNextIssueNumber = 201;
  private mergedBranchesPreview = new Set<string>();
  private toolIcons = new Map<string, ToolIconSpec>();
  private nextPtyId = 1;
  private gitBranches: { name: string; is_current: boolean; upstream: string | null; ahead: number; behind: number }[] = [
    { name: "main", is_current: true, upstream: "origin/main", ahead: 0, behind: 0 },
  ];
  private gitWorktrees: { path: string; branch: string | null; head: string; is_main: boolean; is_detached: boolean }[] = [
    { path: "/workspace/nexus", branch: "main", head: "0000000", is_main: true, is_detached: false },
  ];
  private gitChangedFiles: { path: string; status: string; staged: boolean }[] = [];

  private approvals = new Map<string, ApprovalRequest>();
  private resolvedBy = new Map<string, string>();
  private listeners = new Set<(raw: Uint8Array) => void>();
  private streamSeq = 1;

  private configState: Record<string, unknown> = {
    "ui.theme": "auto",
    "ui.theme_preset": "tahoe-glass",
    "ui.language": "zh-CN",
    "ui.font_family": "system",
    "ui.mono_font_family": "sf-mono",
    "ui.font_size": 14,
    "ui.density": "comfortable",
    "ui.focus_style": "subtle-glow",
    "ui.composer_density": "comfortable",
    "context.compaction_threshold_pct": 82,
    "git.default_branch": "main",
    "git.worktree_by_default": true,
    "git.auto_prune_merged": false,
    "daemon.socket_dir": "~/.nexus/run",
    "telemetry.otlp_endpoint": "",
    "network.proxy_url": "",
    "security.sandbox_enabled": true,
    "permissions.default_mode": "ask",
    "providers.magpie.base_url": "http://127.0.0.1:3333/v1",
    "routing.session_primary": "auto/deepseek-v4-pro",
    "routing.subagent_explore": "auto/deepseek-v4.1-flash",
    "routing.subagent_implement": "codex/gpt-6-luna",
    "routing.subagent_review": "group/kimi-k3.1-pro",
    "routing.background_utility": "auto/deepseek-v4.1-flash",
    "routing.fallback_chain": [
      "auto/deepseek-v4-pro",
      "group/glm-5.4",
      "group/kimi-k3.1-pro",
      "ollama/qwen3-coder",
    ],
    "routing.max_retries": 3,
    "routing.circuit_breaker_threshold": 4,
    "feedback.auto_prompt_on_crash": true,
    "feedback.github_repo": DEFAULT_GITHUB_REPO_SLUG,
  };
  private configRevision = 1;
  private daemonBootSeq = 1;
  private daemonBootId = "preview-boot-1";
  private pendingRestartKeys = new Set<string>();
  private configSnapshots = new Map<number, Record<string, unknown>>([
    [1, { ...this.configState }],
  ]);
  private configHistoryEntries: ConfigRevisionSummary[] = [
    {
      revision: 1,
      generation: 1,
      risk_level: "l0_safe",
      author_surface: "nexusd",
      summary: "Initial vault baseline (ui.theme=auto, ui.theme_preset=tahoe-glass)",
    },
  ];

  private sidecars = new Map<string, SecretSidecarSummary>();
  private policy: L2SecurityPolicyState = {
    vaultGeneration: 1,
    seatbeltStrictEnforced: true,
    auditTokenLineageEnforced: true,
    offlineLocalOnlyLock: false,
    denyUnverifiedMcpExec: true,
    keychainAntiRollbackGuard: true,
  };
  private unlockedTicket: string | null = null;
  private rwiState: ComputerUseSubstrateStatus = {
    enabled: true,
    preferred_substrate: "rwi",
    rwi_binary_path: "~/Library/Application Support/RealWorldInteraction/client-v1/bin/rwi-mcp",
    rwi_profile_path: "~/Library/Application Support/RealWorldInteraction/client-v1/profile.json",
    rwi_binary_found: false,
    rwi_profile_found: false,
    rwi_agent_running: false,
    rwi_version: null,
    tool_count: 0,
    paired_devices: [],
    active_leases: [],
    self_tamper_lock: true,
    live_hud_default: true,
    notes: ["Loopback preview mode; connect to live nexusd for hardware RWI Computer Use."],
  };

  // V3 Fallback State
  private queuedPromptsBySession = new Map<string, QueuedPromptRecord[]>();
  private annotationsBySession = new Map<string, SessionAnnotation[]>();
  private contextBudgetBySession = new Map<string, ContextWindowBreakdown>();
  private sessionCostBySession = new Map<string, SessionCostSummary>();
  private planBySession = new Map<string, PlanDraftRecord>();
  private todosBySession = new Map<string, TodoStepItem[]>();
  private goalBySession = new Map<string, GoalSpec>();
  private activeTurnTimers = new Map<string, ReturnType<typeof setTimeout>>();
  private skills: SkillSummary[] = [
    {
      id: "uios-studio",
      name: "UIOS Creative Studio",
      description: "macOS Tahoe & high-density engineering UI direction and micro-craft",
      source_format: "SKILL.md",
      source_path: "~/.agents/skills/uios-studio/SKILL.md",
      allowed_tools: ["fs_read", "fs_edit_cas", "grep", "glob"],
      enabled: true,
    },
    {
      id: "apple-design",
      name: "Apple Fluid Motion",
      description: "Interruptible springs, spatial consistency, and macOS typography guidance",
      source_format: "SKILL.md",
      source_path: "~/.agents/skills/apple-design/SKILL.md",
      allowed_tools: ["fs_read", "grep"],
      enabled: true,
    },
    {
      id: "strict-audit",
      name: "Strict Security Audit",
      description: "Read-only boundary, Seatbelt sandbox, and zero-trust vault audit",
      source_format: "SKILL.md",
      source_path: ".claude/skills/strict-audit/SKILL.md",
      allowed_tools: ["fs_read", "grep", "glob"],
      enabled: true,
    },
  ];
  private mcpServers: McpServerStatusSummary[] = structuredClone(PREVIEW_MCP_SERVERS);
  private externalMcpConfigs = new Map<string, ExternalMcpServerConfig>();
  private mcpResources: McpResourceDescriptor[] = [
    {
      server_id: "nexus-rag",
      uri: "rag://workspace/index",
      name: "Workspace RAG Index",
      description: "Local hybrid BM25 + Vector knowledge index stats",
      mime_type: "application/json",
    },
  ];
  private mcpPrompts: McpPromptDescriptor[] = [
    {
      server_id: "nexus-memory",
      name: "summarize_session_constraints",
      description: "Summarize pinned session annotations and workspace rules",
      arguments: ["session_id"],
    },
  ];
  private backgroundTasks: BackgroundTaskSummary[] = [];
  private subAgentRuns: SubAgentRunSummary[] = [];
  private subAgentGovernance: SubAgentGovernanceConfig = {
    max_depth: 3,
    max_concurrent_per_session: 6,
    max_total_per_session: 24,
  };
  private subAgentTreeNodes: SubAgentTreeNode[] = [];

  subscribe(cb: (raw: Uint8Array) => void): () => void {
    this.listeners.add(cb);
    const banner =
      "\x1b[36mnexus\x1b[0m · shared PTY ready\r\n" +
      "\x1b[32mnexus@macos\x1b[0m:\x1b[34mmain\x1b[0m$ ";
    queueMicrotask(() => {
      cb(encodeWireFrame(FrameTag.PtyStream, 1, utf8Encoder.encode(banner)));
    });
    return () => this.listeners.delete(cb);
  }

  broadcastSemanticEvent(ev: SemanticEvent) {
    this.broadcast(FrameTag.SemanticEvent, 0, utf8Encoder.encode(JSON.stringify(ev)));
  }

  private broadcast(tag: FrameTag, channelId: number, payload: Uint8Array) {
    const raw = encodeWireFrame(tag, channelId, payload);
    for (const fn of this.listeners) {
      fn(raw);
    }
  }

  listProjects(): ServerResponse {
    return { kind: "project_list", projects: structuredClone(this.projects) };
  }

  registerProject(name: string, rootPath: string): ServerResponse {
    const project: ProjectRecord = {
      project_id: `prj_${Math.random().toString(36).slice(2, 10).toUpperCase()}`,
      name,
      root_path: rootPath,
      git_branch: "main",
      updated_at_ms: Date.now(),
    };
    this.projects = [...this.projects, project];
    return { kind: "project_registered", project };
  }

  initWorkspaceProject(params: {
    kind: ProjectInitKind;
    name: string;
    localPath: string;
    remoteUrl?: string | null;
    defaultBranch?: string | null;
    worktreeByDefault?: boolean;
    initScript?: string | null;
  }): ServerResponse {
    const trimmedPath = params.localPath.trim();
    if (!trimmedPath || trimmedPath.includes("..")) {
      return {
        kind: "error",
        code: "ERR_INVALID_PROJECT_PATH",
        message: "localPath must be non-empty and must not contain '..'",
      };
    }
    if (params.kind === "clone_git") {
      const url = (params.remoteUrl ?? "").trim();
      if (
        !url ||
        url.startsWith("-") ||
        (!url.startsWith("https://") && !url.startsWith("ssh://") && !/^[^@\s/]+@[^:\s/]+:.+$/.test(url))
      ) {
        return {
          kind: "error",
          code: "ERR_INVALID_REMOTE_URL",
          message: "clone_git requires a valid HTTPS or SSH remoteUrl",
        };
      }
    }
    const branch = params.defaultBranch?.trim() || "main";
    const displayName =
      params.name.trim() || trimmedPath.split("/").filter(Boolean).pop() || "workspace";
    const project: ProjectRecord = {
      project_id: `prj_${Math.random().toString(36).slice(2, 10).toUpperCase()}`,
      name: displayName,
      root_path: trimmedPath,
      git_branch: branch,
      updated_at_ms: Date.now(),
    };
    this.projects = [...this.projects.filter((p) => p.root_path !== trimmedPath), project];
    this.projectWorkspaceConfigs.set(project.project_id, {
      project_id: project.project_id,
      worktree_by_default: Boolean(params.worktreeByDefault),
      init_script: params.initScript?.trim() || null,
      updated_at_ms: Date.now(),
    });
    return {
      kind: "workspace_project_initialized",
      project,
      branch,
      initialized_git: params.kind !== "attach_local",
      init_script_ok: params.initScript ? true : null,
      init_script_output: params.initScript ? "Preview init script completed" : null,
    };
  }

  listSections(projectId?: string): ServerResponse {
    const filtered = projectId
      ? this.sections.filter((s) => s.project_id === projectId)
      : this.sections;
    return { kind: "section_list", sections: structuredClone(filtered) };
  }

  upsertSection(
    sectionId: string | null,
    projectId: string,
    name: string,
    sortOrder: number,
    collapsed: boolean
  ): ServerResponse {
    const id = sectionId || `sec_${Math.random().toString(36).slice(2, 10).toUpperCase()}`;
    const record: SectionRecord = {
      section_id: id,
      project_id: projectId,
      name,
      sort_order: sortOrder,
      collapsed,
      updated_at_ms: Date.now(),
    };
    const exists = this.sections.some((s) => s.section_id === id);
    this.sections = exists
      ? this.sections.map((s) => (s.section_id === id ? record : s))
      : [...this.sections, record];
    return { kind: "section_upserted", section: structuredClone(record) };
  }

  listSessionMeta(projectId?: string): ServerResponse {
    const targetSessions = projectId
      ? this.sessions.filter((s) => s.project_id === projectId)
      : this.sessions;
    const items: SessionOrganizationMeta[] = targetSessions.map(
      (s) =>
        this.sessionMeta.get(s.session_id) ?? {
          session_id: s.session_id,
          section_id: null,
          parent_session_id: null,
          forked_from_ledger_seq: null,
          permission_mode: (this.configState["permissions.default_mode"] as PermissionMode) || "ask",
          pinned: false,
          archived: false,
          active_subagents: [],
        }
    );
    return { kind: "session_meta_list", items: structuredClone(items) };
  }

  moveSessionToSection(
    sessionId: string,
    sectionId: string | null,
    pinned?: boolean | null,
    targetProjectId?: string | null
  ): ServerResponse {
    const ses = this.sessions.find((s) => s.session_id === sessionId);
    if (ses && targetProjectId) {
      ses.project_id = targetProjectId;
      ses.updated_at_ms = Date.now();
    }
    const cur = this.sessionMeta.get(sessionId) ?? {
      session_id: sessionId,
      section_id: null,
      parent_session_id: null,
      forked_from_ledger_seq: null,
      permission_mode: "ask" as PermissionMode,
      pinned: false,
      archived: false,
      active_subagents: [],
    };
    const next: SessionOrganizationMeta = {
      ...cur,
      section_id: sectionId,
      pinned: pinned !== undefined && pinned !== null ? pinned : cur.pinned,
    };
    this.sessionMeta.set(sessionId, next);
    return { kind: "command_applied", command_id: "cmd_move", new_state_rev: ses?.state_rev ?? 1 };
  }

  deleteSession(sessionId: string): ServerResponse {
    const ses = this.sessions.find((s) => s.session_id === sessionId);
    if (!ses) {
      return { kind: "error", code: "SESSION_NOT_FOUND", message: `Session not found: ${sessionId}` };
    }
    this.sessions = this.sessions.filter((s) => s.session_id !== sessionId);
    this.sessionMeta.delete(sessionId);
    this.queuedPromptsBySession.delete(sessionId);
    this.annotationsBySession.delete(sessionId);
    this.contextBudgetBySession.delete(sessionId);
    this.sessionCostBySession.delete(sessionId);
    this.planBySession.delete(sessionId);
    this.todosBySession.delete(sessionId);
    this.goalBySession.delete(sessionId);
    return { kind: "command_applied", command_id: "cmd_delete", new_state_rev: ses.state_rev };
  }

  archiveSession(sessionId: string, archived: boolean): ServerResponse {
    const ses = this.sessions.find((s) => s.session_id === sessionId);
    if (!ses) {
      return { kind: "error", code: "SESSION_NOT_FOUND", message: `Session not found: ${sessionId}` };
    }
    ses.archived = archived;
    const cur = this.sessionMeta.get(sessionId) ?? {
      session_id: sessionId,
      section_id: null,
      parent_session_id: null,
      forked_from_ledger_seq: null,
      permission_mode: "ask" as PermissionMode,
      pinned: false,
      archived,
      active_subagents: [],
    };
    this.sessionMeta.set(sessionId, { ...cur, archived });
    return { kind: "command_applied", command_id: "cmd_archive", new_state_rev: ses.state_rev };
  }

  gitStatus(workspaceRoot: string): ServerResponse {
    const current = this.gitBranches.find((b) => b.is_current)?.name ?? "main";
    const stagedCount = this.gitChangedFiles.filter((f) => f.staged).length;
    const untrackedCount = this.gitChangedFiles.filter((f) => f.status === "untracked").length;
    const unstagedCount = this.gitChangedFiles.filter(
      (f) => !f.staged && f.status !== "untracked"
    ).length;
    const status: GitWorkspaceStatus = {
      workspace_root: workspaceRoot || "/workspace/nexus",
      is_git_repo: true,
      branch: current,
      head_short: "0000000",
      is_dirty: this.gitChangedFiles.length > 0,
      staged_count: stagedCount,
      unstaged_count: unstagedCount,
      untracked_count: untrackedCount,
      branches: structuredClone(this.gitBranches),
      worktrees: structuredClone(this.gitWorktrees),
      changed_files: structuredClone(this.gitChangedFiles),
    };
    return { kind: "git_status_result", status };
  }

  gitCheckoutBranch(branch: string, create = false): ServerResponse {
    const trimmed = branch.trim();
    if (!trimmed) {
      return { kind: "error", code: "ERR_INVALID_GIT_REF", message: "Branch must not be empty" };
    }
    const exists = this.gitBranches.some((b) => b.name === trimmed);
    if (!exists && !create) {
      return { kind: "error", code: "ERR_GIT_CHECKOUT", message: `Branch not found: ${trimmed}` };
    }
    if (!exists) {
      this.gitBranches = [
        ...this.gitBranches.map((b) => ({ ...b, is_current: false })),
        { name: trimmed, is_current: true, upstream: null, ahead: 0, behind: 0 },
      ];
    } else {
      this.gitBranches = this.gitBranches.map((b) => ({ ...b, is_current: b.name === trimmed }));
    }
    this.gitWorktrees = this.gitWorktrees.map((w) => (w.is_main ? { ...w, branch: trimmed } : w));
    return { kind: "command_applied", command_id: "cmd_git_checkout", new_state_rev: 1 };
  }

  gitCreateWorktree(worktreePath: string, branch: string): ServerResponse {
    const trimmed = branch.trim();
    if (!trimmed || !worktreePath.trim()) {
      return { kind: "error", code: "ERR_GIT_WORKTREE", message: "Invalid worktree arguments" };
    }
    this.gitWorktrees = [
      ...this.gitWorktrees,
      { path: worktreePath, branch: trimmed, head: "0000000", is_main: false, is_detached: false },
    ];
    if (!this.gitBranches.some((b) => b.name === trimmed)) {
      this.gitBranches = [
        ...this.gitBranches,
        { name: trimmed, is_current: false, upstream: null, ahead: 0, behind: 0 },
      ];
    }
    return { kind: "command_applied", command_id: "cmd_git_wt_add", new_state_rev: 1 };
  }

  gitRemoveWorktree(worktreePath: string): ServerResponse {
    this.gitWorktrees = this.gitWorktrees.filter((w) => w.path !== worktreePath);
    return { kind: "command_applied", command_id: "cmd_git_wt_rm", new_state_rev: 1 };
  }

  gitStageAndCommit(paths: string[], message: string): ServerResponse {
    if (!message.trim()) {
      return { kind: "error", code: "ERR_INVALID_COMMIT_MESSAGE", message: "Commit message required" };
    }
    if (paths.length === 0) {
      this.gitChangedFiles = [];
    } else {
      const set = new Set(paths);
      this.gitChangedFiles = this.gitChangedFiles.filter((f) => !set.has(f.path));
    }
    return { kind: "command_applied", command_id: "cmd_git_commit", new_state_rev: 1 };
  }

  forkSession(
    parentSessionId: string,
    atLedgerSeq?: number | null,
    title?: string | null,
    opts?: { targetProjectId?: string | null; targetSectionId?: string | null }
  ): ServerResponse {
    const parent = this.sessions.find((s) => s.session_id === parentSessionId);
    if (!parent) {
      return { kind: "error", code: "NOT_FOUND", message: "Parent session not found" };
    }
    const sid = `ses_01JNXS${Math.random().toString(36).slice(2, 10).toUpperCase()}`;
    const targetProjectId = opts?.targetProjectId || parent.project_id;
    const sameProject = targetProjectId === parent.project_id;
    const summary: SessionSummary = {
      session_id: sid,
      project_id: targetProjectId,
      title: title || `${parent.title} (Fork)`,
      worktree_path: parent.worktree_path,
      branch: parent.branch,
      status: "idle",
      state_rev: parent.state_rev,
      last_ledger_seq: atLedgerSeq ?? parent.last_ledger_seq,
      last_stream_seq: 0,
      updated_at_ms: Date.now(),
      archived: false,
    };
    const parentMeta = this.sessionMeta.get(parentSessionId);
    const resolvedSectionId =
      opts && opts.targetSectionId !== undefined
        ? opts.targetSectionId || null
        : sameProject
          ? (parentMeta?.section_id ?? null)
          : null;
    const meta: SessionOrganizationMeta = {
      session_id: sid,
      section_id: resolvedSectionId,
      parent_session_id: parentSessionId,
      forked_from_ledger_seq: atLedgerSeq ?? parent.last_ledger_seq,
      permission_mode: parentMeta?.permission_mode ?? "ask",
      pinned: false,
      archived: false,
      active_subagents: [],
    };
    this.sessions = [summary, ...this.sessions];
    this.sessionMeta.set(sid, meta);
    this.sessionCreatedAtMs.set(sid, summary.updated_at_ms);
    const parentEvents = this.sessionEventTimestamps.get(parentSessionId);
    if (parentEvents && parentEvents.length > 0) {
      const maxSeq = atLedgerSeq ?? parent.last_ledger_seq;
      this.sessionEventTimestamps.set(
        sid,
        parentEvents.filter((entry) => entry.ledger_seq <= maxSeq).map((entry) => ({ ...entry }))
      );
    }
    return {
      kind: "session_forked",
      summary: structuredClone(summary),
      meta: structuredClone(meta),
    };
  }

  setSessionPermissionMode(sessionId: string, mode: PermissionMode): ServerResponse {
    const s = this.sessions.find((x) => x.session_id === sessionId);
    if (!s) {
      return { kind: "error", code: "NOT_FOUND", message: "Session not found" };
    }
    s.state_rev += 1;
    s.last_ledger_seq += 1;
    const cur = this.sessionMeta.get(sessionId) ?? {
      session_id: sessionId,
      section_id: null,
      parent_session_id: null,
      forked_from_ledger_seq: null,
      permission_mode: mode,
      pinned: false,
      active_subagents: [],
    };
    this.sessionMeta.set(sessionId, { ...cur, permission_mode: mode });
    this.broadcastSemanticEvent({
      session_id: sessionId,
      ledger_seq: s.last_ledger_seq,
      state_rev: s.state_rev,
      payload: { event: "permission_mode_changed", mode, changed_by: "Nexus.app" },
    });
    return { kind: "command_applied", command_id: "cmd_perm", new_state_rev: s.state_rev };
  }

  listPermissionRules(): ServerResponse {
    return { kind: "permission_rule_list", rules: structuredClone(this.permissionRules) };
  }

  upsertPermissionRule(rule: ToolPermissionRule): ServerResponse {
    const exists = this.permissionRules.some((r) => r.rule_id === rule.rule_id);
    this.permissionRules = exists
      ? this.permissionRules.map((r) => (r.rule_id === rule.rule_id ? rule : r))
      : [rule, ...this.permissionRules];
    return { kind: "command_applied", command_id: "cmd_rule_upsert", new_state_rev: 1 };
  }

  deletePermissionRule(ruleId: string): ServerResponse {
    this.permissionRules = this.permissionRules.filter((r) => r.rule_id !== ruleId);
    return { kind: "command_applied", command_id: "cmd_rule_del", new_state_rev: 1 };
  }

  answerUserQuestion(
    sessionId: string,
    questionId: string,
    answers: UserQuestionAnswer[]
  ): ServerResponse {
    const s = this.sessions.find((x) => x.session_id === sessionId) ?? this.sessions[0];
    if (!s) {
      return { kind: "error", code: "NOT_FOUND", message: "Session not found" };
    }
    s.state_rev += 1;
    s.last_ledger_seq += 1;
    s.status = "running";
    this.broadcastSemanticEvent({
      session_id: s.session_id,
      ledger_seq: s.last_ledger_seq,
      state_rev: s.state_rev,
      payload: {
        event: "user_question_answered",
        question_id: questionId,
        answers,
        answered_by: "Nexus.app",
      },
    });
    return { kind: "command_applied", command_id: "cmd_answer", new_state_rev: s.state_rev };
  }

  listArtifacts(sessionId?: string): ServerResponse {
    const list = sessionId
      ? this.artifacts.filter((a) => a.session_id === sessionId)
      : this.artifacts;
    return { kind: "artifact_list", artifacts: structuredClone(list) };
  }

  createArtifact(
    sessionId: string,
    title: string,
    kind: ArtifactKind,
    language: string | null,
    content: string
  ): ServerResponse {
    const now = Date.now();
    const artifact: ArtifactRecord = {
      artifact_id: `art_${Math.random().toString(36).slice(2, 10).toUpperCase()}`,
      session_id: sessionId,
      title,
      kind,
      language,
      content,
      created_at_ms: now,
      updated_at_ms: now,
    };
    this.artifacts = [artifact, ...this.artifacts];
    const s = this.sessions.find((x) => x.session_id === sessionId);
    if (s) {
      s.state_rev += 1;
      s.last_ledger_seq += 1;
      this.broadcastSemanticEvent({
        session_id: sessionId,
        ledger_seq: s.last_ledger_seq,
        state_rev: s.state_rev,
        payload: { event: "artifact_published", artifact: structuredClone(artifact) },
      });
    }
    return { kind: "artifact_created", artifact: structuredClone(artifact) };
  }

  rollbackDiffBatch(sessionId: string, batchId: string): ServerResponse {
    const batch = this.stagedBatches.get(batchId);
    const restored = batch ? batch.files.map((f) => f.path) : ["apps/desktop/src/App.tsx"];
    if (batch) {
      this.stagedBatches.set(batchId, { ...batch, rollback_available: false });
    }
    const s = this.sessions.find((x) => x.session_id === sessionId);
    if (s) {
      s.state_rev += 1;
    }
    return {
      kind: "diff_batch_rolled_back",
      batch_id: batchId,
      restored_files: restored,
    };
  }

  providerHealthStatus(): ServerResponse {
    const entries: ProviderHealthEntry[] = [
      {
        provider_id: "magpie",
        model_id: String(this.configState["routing.session_primary"] ?? "auto/deepseek-v4-pro"),
        role: "session_primary",
        healthy: true,
        in_cooldown: false,
        cooldown_remaining_ms: 0,
        consecutive_failures: 0,
        total_requests: 12,
        total_input_tokens: 18420,
        total_output_tokens: 4920,
        last_error: null,
      },
      {
        provider_id: "magpie",
        model_id: String(this.configState["routing.subagent_explore"] ?? "auto/deepseek-v4.1-flash"),
        role: "subagent_explore",
        healthy: true,
        in_cooldown: false,
        cooldown_remaining_ms: 0,
        consecutive_failures: 0,
        total_requests: 8,
        total_input_tokens: 9100,
        total_output_tokens: 1840,
        last_error: null,
      },
      {
        provider_id: "magpie",
        model_id: String(this.configState["routing.subagent_implement"] ?? "codex/gpt-6-luna"),
        role: "subagent_implement",
        healthy: true,
        in_cooldown: false,
        cooldown_remaining_ms: 0,
        consecutive_failures: 0,
        total_requests: 5,
        total_input_tokens: 12400,
        total_output_tokens: 3420,
        last_error: null,
      },
    ];
    return { kind: "provider_health_report", entries, total_cost_usd: 0.042 };
  }

  ragStatus(): ServerResponse {
    return { kind: "rag_index_report", stats: structuredClone(this.ragStats) };
  }

  ragIndexPaths(paths: string[]): ServerResponse {
    const cleaned = paths.map((p) => p.trim()).filter(Boolean);
    for (const p of cleaned) {
      if (!this.indexedPaths.includes(p)) {
        this.indexedPaths.push(p);
      }
    }
    this.ragStats = {
      total_documents: Math.max(this.ragStats.total_documents, this.indexedPaths.length * 6),
      total_chunks: Math.max(this.ragStats.total_chunks, this.indexedPaths.length * 42),
      embedding_provider: "local_hash",
      embedding_dimensions: 256,
      last_indexed_at_ms: Date.now(),
    };
    return { kind: "rag_index_report", stats: structuredClone(this.ragStats) };
  }

  ragQuery(query: string, topK: number): ServerResponse {
    const q = query.trim();
    if (!q) {
      return { kind: "rag_query_results", hits: [], provider: this.ragStats.embedding_provider };
    }
    const basePaths =
      this.indexedPaths.length > 0
        ? this.indexedPaths
        : ["crates/nexus-protocol/src/lib.rs", "apps/desktop/src/App.tsx"];
    const hits: RagHitSummary[] = basePaths.slice(0, topK).map((src, idx) => ({
      chunk_id: `chk_${idx + 1}`,
      source_path: src,
      heading: idx === 0 ? "Protocol & StateGraph" : "Desktop Workbench",
      snippet: `Matched "${q}" in ${src} via Hybrid BM25 + Vector RRF + Reranker.`,
      score: Number((0.92 - idx * 0.08).toFixed(3)),
      bm25_rank: idx + 1,
      vector_rank: idx + 1,
      rerank_score: Number((0.95 - idx * 0.06).toFixed(3)),
    }));
    return { kind: "rag_query_results", hits, provider: this.ragStats.embedding_provider };
  }

  webSearch(query: string, limit: number): ServerResponse {
    return {
      kind: "web_search_results",
      provider: "duckduckgo",
      results: [
        {
          title: `Search result for ${query}`,
          url: `https://example.org/search?q=${encodeURIComponent(query)}`,
          snippet: `Preview search summary for "${query}" (limit ${limit}).`,
          source: "duckduckgo",
        },
      ],
    };
  }

  webFetch(url: string): ServerResponse {
    return {
      kind: "web_fetch_result",
      url,
      title: url,
      markdown: `# Fetched ${url}\n\nPreview content returned by loopback web_fetch.`,
      truncated: false,
    };
  }

  togglePlugin(pluginId: string, enabled: boolean): ServerResponse {
    this.plugins = this.plugins.map((p) =>
      p.id === pluginId ? { ...p, installed: enabled } : p
    );
    return { kind: "command_applied", command_id: "cmd_toggle_plugin", new_state_rev: 1 };
  }

  dispatchSubagent(request: SubAgentRequest): ServerResponse {
    return { kind: "sub_agent_dispatched", run_id: request.run_id, status: "queued" };
  }

  listWorkspaceFiles(query?: string): string[] {
    const q = (query ?? "").trim().toLowerCase();
    if (!q) return [...PREVIEW_WORKSPACE_FILES];
    return PREVIEW_WORKSPACE_FILES.filter((p) => p.toLowerCase().includes(q));
  }

  listSessions(): ServerResponse {
    return { kind: "session_list", sessions: structuredClone(this.sessions) };
  }

  private recordEventTimestamp(sessionId: string, ledgerSeq: number, timestampMs: number) {
    if (!sessionId || ledgerSeq <= 0 || !Number.isFinite(timestampMs) || timestampMs <= 0) {
      return;
    }
    const list = this.sessionEventTimestamps.get(sessionId) ?? [];
    const existingIdx = list.findIndex((item) => item.ledger_seq === ledgerSeq);
    if (existingIdx >= 0) {
      list[existingIdx] = { ledger_seq: ledgerSeq, created_at_ms: timestampMs };
    } else {
      list.push({ ledger_seq: ledgerSeq, created_at_ms: timestampMs });
    }
    this.sessionEventTimestamps.set(sessionId, list);
  }

  getSessionTimelineMeta(sessionId: string, afterLedgerSeq = 0): ServerResponse {
    const found = this.sessions.find((s) => s.session_id === sessionId);
    const createdAt = this.sessionCreatedAtMs.get(sessionId) ?? 0;
    const updatedAt = found?.updated_at_ms ?? 0;
    const eventTimestamps = (this.sessionEventTimestamps.get(sessionId) ?? []).filter(
      (entry) => entry.ledger_seq > afterLedgerSeq && entry.created_at_ms > 0
    );
    return {
      kind: "session_timeline_meta",
      session_id: sessionId,
      created_at_ms: createdAt,
      updated_at_ms: updatedAt,
      event_timestamps: structuredClone(eventTimestamps),
    };
  }

  createSession(
    projectId: string,
    title: string,
    workspaceRoot?: string | null,
    branch?: string | null
  ): ServerResponse {
    const sid = `ses_01JNXS${Math.random().toString(36).slice(2, 10).toUpperCase()}`;
    const project = this.projects.find((p) => p.project_id === projectId);
    const currentBranch = this.gitBranches.find((b) => b.is_current)?.name ?? "main";
    const now = Date.now();
    const summary: SessionSummary = {
      session_id: sid,
      project_id: projectId,
      title,
      worktree_path: workspaceRoot || project?.root_path || "/workspace/nexus",
      branch: branch || project?.git_branch || currentBranch,
      status: "idle",
      state_rev: 1,
      last_ledger_seq: 1,
      last_stream_seq: 0,
      updated_at_ms: now,
      archived: false,
    };
    this.sessions = [summary, ...this.sessions];
    this.sessionCreatedAtMs.set(sid, now);
    this.recordEventTimestamp(sid, 1, now);
    this.sessionMeta.set(sid, {
      session_id: sid,
      section_id: null,
      parent_session_id: null,
      forked_from_ledger_seq: null,
      permission_mode: (this.configState["permissions.default_mode"] as PermissionMode) || "ask",
      pinned: false,
      active_subagents: [],
    });
    const ev: SemanticEvent = {
      session_id: sid,
      ledger_seq: 1,
      state_rev: 1,
      created_at_ms: now,
      payload: { event: "session_created", title },
    };
    this.broadcastSemanticEvent(ev);
    return { kind: "session_created", summary };
  }

  attachSession(sessionId: string): ServerResponse {
    const found = this.sessions.find((s) => s.session_id === sessionId) ?? this.sessions[0];
    if (!found) {
      return { kind: "error", code: "NOT_FOUND", message: "Session not found" };
    }
    const missed: SemanticEvent[] = [];
    for (const req of this.approvals.values()) {
      if (req.session_id === found.session_id) {
        missed.push({
          session_id: found.session_id,
          ledger_seq: found.last_ledger_seq,
          state_rev: found.state_rev,
          payload: { event: "approval_pending", request: structuredClone(req) },
        });
      }
    }
    return { kind: "attached", summary: structuredClone(found), missed_events: missed };
  }

  submitPrompt(sessionId: string, expectedRev: number, prompt: string): ServerResponse {
    const s = this.sessions.find((x) => x.session_id === sessionId);
    if (!s) {
      return { kind: "error", code: "NOT_FOUND", message: "Session not found" };
    }
    if (s.state_rev !== expectedRev) {
      return {
        kind: "error",
        code: "CAS_CONFLICT",
        message: `Expected state_rev ${expectedRev}, actual ${s.state_rev}`,
      };
    }
    s.state_rev += 1;
    s.last_ledger_seq += 1;
    s.status = "running";
    const promptNow = Date.now();
    s.updated_at_ms = promptNow;
    this.recordEventTimestamp(sessionId, s.last_ledger_seq, promptNow);
    const turnRev = s.state_rev;

    this.broadcastSemanticEvent({
      session_id: sessionId,
      ledger_seq: s.last_ledger_seq,
      state_rev: turnRev,
      created_at_ms: promptNow,
      payload: { event: "user_prompt_committed", prompt },
    });

    setTimeout(() => {
      const thinkPkt: TokenDeltaPacket = {
        sessionId,
        streamSeq: this.streamSeq++,
        superstep: turnRev,
        lane: "thinking",
        delta: "Analyzing request and checking workspace context…",
      };
      this.broadcast(FrameTag.TokenDelta, 0, utf8Encoder.encode(JSON.stringify(thinkPkt)));

      const textPkt: TokenDeltaPacket = {
        sessionId,
        streamSeq: this.streamSeq++,
        superstep: turnRev,
        lane: "assistant",
        delta: `Completed request: ${prompt}`,
      };
      this.broadcast(FrameTag.TokenDelta, 0, utf8Encoder.encode(JSON.stringify(textPkt)));

      const doneNow = Date.now();
      s.status = "idle";
      s.updated_at_ms = doneNow;
      this.broadcastSemanticEvent({
        session_id: sessionId,
        ledger_seq: s.last_ledger_seq,
        state_rev: turnRev,
        created_at_ms: doneNow,
        payload: { event: "turn_completed", summary: `Turn #${turnRev} completed` },
      });
    }, 15);

    return { kind: "command_applied", command_id: "cmd_preview", new_state_rev: turnRev };
  }

  resolveApproval(
    sessionId: string,
    approvalId: string,
    expectedRev: number,
    decision: ApprovalDecision,
    actor = "Nexus.app"
  ): ServerResponse {
    const s = this.sessions.find((x) => x.session_id === sessionId);
    if (!s) {
      return { kind: "error", code: "NOT_FOUND", message: "Session not found" };
    }
    const existingActor = this.resolvedBy.get(approvalId);
    if (existingActor) {
      return {
        kind: "already_resolved_idempotent",
        command_id: "cmd_idempotent",
        current_state_rev: s.state_rev,
        resolved_by: existingActor,
      };
    }
    if (!this.approvals.has(approvalId)) {
      return { kind: "error", code: "APPROVAL_NOT_FOUND", message: "Approval missing" };
    }
    if (s.state_rev !== expectedRev) {
      return {
        kind: "error",
        code: "CAS_CONFLICT",
        message: `CAS mismatch: expected ${expectedRev}, actual ${s.state_rev}`,
      };
    }
    this.approvals.delete(approvalId);
    this.resolvedBy.set(approvalId, actor);
    s.state_rev += 1;
    s.last_ledger_seq += 1;
    s.status = "running";
    this.broadcastSemanticEvent({
      session_id: sessionId,
      ledger_seq: s.last_ledger_seq,
      state_rev: s.state_rev,
      payload: {
        event: "approval_resolved",
        approval_id: approvalId,
        decision,
        resolved_by: actor,
      },
    });
    return { kind: "command_applied", command_id: "cmd_resolve", new_state_rev: s.state_rev };
  }

  injectApproval(
    sessionId: string,
    title: string,
    summary: string,
    diffPreview: string | null
  ): ApprovalRequest {
    let s = this.sessions.find((x) => x.session_id === sessionId) ?? this.sessions[0];
    if (!s) {
      const created = this.createSession("prj_01JNXS0000COREHARNESS00001", "Approval Session");
      if (created.kind === "session_created") {
        s = this.sessions[0];
      }
    }
    s.state_rev += 1;
    s.last_ledger_seq += 1;
    s.status = "interrupted_awaiting_approval";
    const req: ApprovalRequest = {
      approval_id: `apr_${Math.random().toString(36).slice(2, 10).toUpperCase()}`,
      session_id: s.session_id,
      expected_state_rev: s.state_rev,
      risk_level: "l1_sensitive",
      title,
      summary,
      diff_preview: diffPreview,
      created_at_ms: Date.now(),
      expires_at_ms: null,
    };
    this.approvals.set(req.approval_id, req);
    this.broadcastSemanticEvent({
      session_id: s.session_id,
      ledger_seq: s.last_ledger_seq,
      state_rev: s.state_rev,
      payload: { event: "approval_pending", request: structuredClone(req) },
    });
    return req;
  }

  injectUserQuestion(request: UserQuestionRequest): void {
    let s = this.sessions.find((x) => x.session_id === request.session_id) ?? this.sessions[0];
    if (!s) {
      const created = this.createSession("prj_01JNXS0000COREHARNESS00001", "Question Session");
      if (created.kind === "session_created") {
        s = this.sessions[0];
      }
    }
    s.state_rev += 1;
    s.last_ledger_seq += 1;
    this.broadcastSemanticEvent({
      session_id: s.session_id,
      ledger_seq: s.last_ledger_seq,
      state_rev: s.state_rev,
      payload: {
        event: "user_question_pending",
        request: { ...request, session_id: s.session_id },
      },
    });
  }

  injectStagedDiffBatch(batch: StagedDiffBatchSummary): void {
    let s = this.sessions.find((x) => x.session_id === batch.session_id) ?? this.sessions[0];
    if (!s) {
      const created = this.createSession("prj_01JNXS0000COREHARNESS00001", "Diff Session");
      if (created.kind === "session_created") {
        s = this.sessions[0];
      }
    }
    const normalized = { ...batch, session_id: s.session_id };
    this.stagedBatches.set(normalized.batch_id, normalized);
    s.state_rev += 1;
    s.last_ledger_seq += 1;
    this.broadcastSemanticEvent({
      session_id: s.session_id,
      ledger_seq: s.last_ledger_seq,
      state_rev: s.state_rev,
      payload: { event: "staged_diff_batch", batch: normalized },
    });
  }

  injectToolCall(sessionId: string, trace: ToolCallTrace): void {
    const s = this.sessions.find((x) => x.session_id === sessionId) ?? this.sessions[0];
    if (!s) return;
    s.last_ledger_seq += 1;
    this.broadcastSemanticEvent({
      session_id: s.session_id,
      ledger_seq: s.last_ledger_seq,
      state_rev: s.state_rev,
      payload: { event: "tool_call_observed", trace },
    });
  }

  injectGraphTransition(
    sessionId: string,
    node: string,
    status: GraphNodeStatus,
    attempt: number,
    detail: string | null
  ): void {
    const s = this.sessions.find((x) => x.session_id === sessionId) ?? this.sessions[0];
    if (!s) return;
    s.last_ledger_seq += 1;
    this.broadcastSemanticEvent({
      session_id: s.session_id,
      ledger_seq: s.last_ledger_seq,
      state_rev: s.state_rev,
      payload: { event: "graph_node_transition", node, status, attempt, detail },
    });
  }

  injectSubAgentSpawned(
    sessionId: string,
    runId: string,
    role: ModelRole,
    objective: string
  ): void {
    const s = this.sessions.find((x) => x.session_id === sessionId) ?? this.sessions[0];
    if (!s) return;
    s.last_ledger_seq += 1;
    this.broadcastSemanticEvent({
      session_id: s.session_id,
      ledger_seq: s.last_ledger_seq,
      state_rev: s.state_rev,
      payload: { event: "sub_agent_spawned", run_id: runId, role, objective },
    });
  }

  getConfig(key: string): ServerResponse {
    const meta = PREVIEW_CONFIG_CATALOG.find((m) => m.path.join(".") === key) ?? null;
    return {
      kind: "config_value",
      key,
      value: this.configState[key] ?? null,
      redacted: false,
      risk_level: meta?.risk_level ?? "l0_safe",
      current_revision: this.configRevision,
      meta,
    };
  }

  setConfig(key: string, value: unknown): ServerResponse {
    this.configState = { ...this.configState, [key]: value };
    if (isRestartRequiredConfigKey(key)) {
      this.pendingRestartKeys.add(key);
    }
    this.configRevision += 1;
    this.configSnapshots.set(this.configRevision, { ...this.configState });
    this.configHistoryEntries = [
      {
        revision: this.configRevision,
        generation: this.policy.vaultGeneration,
        risk_level: "l0_safe",
        author_surface: "Nexus.app",
        summary: `Set ${key} = ${JSON.stringify(value)}`,
      },
      ...this.configHistoryEntries,
    ];
    return {
      kind: "command_applied",
      command_id: `cmd_cfg_${this.configRevision}`,
      new_state_rev: this.configRevision,
    };
  }

  getConfigCatalog(): ServerResponse {
    return {
      kind: "config_catalog_result",
      fields: structuredClone(PREVIEW_CONFIG_CATALOG),
      pending_restart_keys: Array.from(this.pendingRestartKeys),
      daemon_boot_id: this.daemonBootId,
    };
  }

  getDaemonRestartStatus(): ServerResponse {
    const pendingKeys = Array.from(this.pendingRestartKeys);
    return {
      kind: "daemon_restart_status_result",
      status: {
        restart_required: pendingKeys.length > 0,
        pending_keys: pendingKeys,
        daemon_boot_id: this.daemonBootId,
      },
    };
  }

  listSettingsPresets(): ServerResponse {
    return {
      kind: "settings_presets_result",
      presets: structuredClone(PREVIEW_SETTINGS_PRESETS),
      active_preset: String(this.configState["ui.performance_profile"] ?? "balanced_flagship"),
    };
  }

  applySettingsPreset(presetId: string): ServerResponse {
    const preset = PREVIEW_SETTINGS_PRESETS.find((p) => p.id === presetId);
    if (!preset) {
      return {
        kind: "error",
        code: "ERR_UNKNOWN_SETTINGS_PRESET",
        message: `unknown settings preset: ${presetId}`,
      };
    }
    const appliedKeys: string[] = [];
    const restartRequiredKeys: string[] = [];
    for (const [k, v] of preset.patches) {
      this.configState = { ...this.configState, [k]: v };
      appliedKeys.push(k);
      if (isRestartRequiredConfigKey(k)) {
        this.pendingRestartKeys.add(k);
        restartRequiredKeys.push(k);
      }
    }
    this.subAgentGovernance = structuredClone(preset.subagent_governance);
    this.configRevision += 1;
    this.configSnapshots.set(this.configRevision, { ...this.configState });
    this.configHistoryEntries = [
      {
        revision: this.configRevision,
        generation: this.policy.vaultGeneration,
        risk_level: "l0_safe",
        author_surface: "Nexus.app",
        summary: `Applied settings preset ${preset.id}`,
      },
      ...this.configHistoryEntries,
    ];
    return {
      kind: "settings_preset_applied",
      preset_id: preset.id,
      applied_keys: appliedKeys,
      apply_mode: restartRequiredKeys.length > 0 ? "restart_required" : preset.apply_mode,
      restart_required_keys: restartRequiredKeys,
      subagent_governance: structuredClone(this.subAgentGovernance),
    };
  }

  restartDaemon(): DaemonRestartActionResult {
    const previousBootId = this.daemonBootId;
    this.daemonBootSeq += 1;
    this.daemonBootId = `preview-boot-${this.daemonBootSeq}`;
    this.pendingRestartKeys.clear();
    return {
      restarted: true,
      reconnected: true,
      managed: false,
      previousBootId,
      daemonBootId: this.daemonBootId,
      transportMode: "loopback_wire",
      socketPath: "~/Library/Application Support/dev.nexus.harness/run/nexusd-ui.sock",
      note: "Reinitialized preview loopback daemon with a fresh boot ID.",
    };
  }

  explainConfig(key: string): ServerResponse {
    const meta = PREVIEW_CONFIG_CATALOG.find((m) => m.path.join(".") === key);
    if (meta) {
      return { kind: "config_explained", meta };
    }
    return {
      kind: "config_explained",
      meta: {
        path: key.split(".").filter(Boolean),
        title: `配置项 ${key}`,
        title_en: `Setting ${key}`,
        description_zh: "受 nexus-vault 策略管理的配置路径。",
        description_en: "Configuration path governed by nexus-vault risk policy.",
        risk_level: key.startsWith("security.") ? "l2_forbidden" : "l0_safe",
        is_secret: key.startsWith("credentials."),
        volatile_hot_reload: !key.startsWith("security."),
      },
    };
  }

  configHistory(limit: number): ServerResponse {
    return {
      kind: "config_history_list",
      current_revision: this.configRevision,
      entries: this.configHistoryEntries.slice(0, limit),
    };
  }

  rollbackConfig(targetRevision: number): ServerResponse {
    const snap = this.configSnapshots.get(targetRevision);
    if (!snap) {
      return {
        kind: "error",
        code: "ERR_CONFIG_ROLLBACK",
        message: `Revision #${targetRevision} not found`,
      };
    }
    this.configState = { ...snap };
    this.configRevision += 1;
    this.configSnapshots.set(this.configRevision, { ...this.configState });
    this.configHistoryEntries = [
      {
        revision: this.configRevision,
        generation: this.policy.vaultGeneration,
        risk_level: "l0_safe",
        author_surface: "Nexus.app",
        summary: `Rollback to revision #${targetRevision}`,
      },
      ...this.configHistoryEntries,
    ];
    return {
      kind: "command_applied",
      command_id: `cmd_rb_${this.configRevision}`,
      new_state_rev: this.configRevision,
    };
  }

  sealSecretRpc(credId: string, providerScope: string, secretValue: string): ServerResponse {
    if (secretValue.trim().length < 6) {
      return {
        kind: "error",
        code: "ERR_SECRET_TOO_SHORT",
        message: "Credential must be at least 6 characters",
      };
    }
    this.policy.vaultGeneration += 1;
    const sidecar: SecretSidecarSummary = {
      cred_id: credId,
      provider_scope: providerScope,
      created_by: "Nexus.app",
      updated_at_ms: Date.now(),
      fingerprint_prefix: computeShortFingerprint(secretValue.trim()),
    };
    this.sidecars.set(credId, sidecar);
    return { kind: "secret_sealed", cred_id: credId, sidecar };
  }

  listSecretSidecars(): ServerResponse {
    return {
      kind: "secret_sidecar_list",
      sidecars: Array.from(this.sidecars.values()),
    };
  }

  rwiStatus(): ServerResponse {
    return {
      kind: "computer_use_status_report",
      status: structuredClone(this.rwiState),
    };
  }

  rwiTargets(): ServerResponse {
    return {
      kind: "computer_use_targets_report",
      substrate: "rwi",
      targets: { devices: this.rwiState.paired_devices },
    };
  }

  rwiRoute(prompt: string): ServerResponse {
    const lower = prompt.toLowerCase();
    const required =
      lower.includes("rwi") ||
      lower.includes("click") ||
      lower.includes("window") ||
      lower.includes("desktop") ||
      prompt.includes("桌面") ||
      prompt.includes("窗口") ||
      prompt.includes("点击");
    return {
      kind: "computer_use_route_report",
      decision: {
        computer_use_required: required,
        preferred_substrate: "rwi",
        server_id: "nexus-computer-use",
        matched_signals: required ? ["desktop_intent"] : [],
        recommended_tools: required
          ? ["computer.targets", "computer.observe", "computer.act_checked"]
          : [],
        deprioritized_fallbacks: ["osascript", "cliclick", "screencapture"],
        policy_summary: "RWI is default primary Computer Use substrate; L2 self-tamper lock active.",
      },
    };
  }

  rwiEmergencyStop(reason: string): ServerResponse {
    const released = this.rwiState.active_leases.length;
    this.rwiState.active_leases = [];
    return {
      kind: "computer_use_stopped",
      released_leases: released,
      canceled_ops: 0,
      note: `Emergency stop acknowledged: ${reason}`,
    };
  }

  listMcpServers(): ServerResponse {
    return { kind: "mcp_server_list", servers: structuredClone(this.mcpServers) };
  }

  // --- V3 Flagship Parity Fallback Implementations ---

  private ensureContextBudget(sessionId: string): ContextWindowBreakdown {
    const existing = this.contextBudgetBySession.get(sessionId);
    if (existing) return existing;
    const modelId = String(this.configState["routing.session_primary"] ?? "auto/deepseek-v4-pro");
    const maxTokens = modelId.includes("1m") ? 1_000_000 : 200_000;
    const breakdown: ContextWindowBreakdown = {
      model_id: modelId,
      max_context_tokens: maxTokens,
      system_prompt_tokens: 1850,
      pinned_and_annotations_tokens: 320,
      skills_and_memory_tokens: 640,
      tools_and_mcp_tokens: 2480,
      conversation_history_tokens: 4120,
      tool_outputs_tokens: 1680,
      reserved_output_headroom: 8192,
      total_used_tokens: 11_090,
      utilization_pct: Number((((11_090 + 8192) / maxTokens) * 100).toFixed(1)),
      compaction_threshold_pct: 80,
      compaction_epoch: 0,
      compacted_through_ledger_seq: 0,
      instruction_sources: ["~/.nexus/AGENTS.md", "AGENTS.md", "CLAUDE.md"],
    };
    this.contextBudgetBySession.set(sessionId, breakdown);
    return breakdown;
  }

  private ensureSessionCost(sessionId: string): SessionCostSummary {
    const existing = this.sessionCostBySession.get(sessionId);
    if (existing) return existing;
    const modelId = String(this.configState["routing.session_primary"] ?? "auto/deepseek-v4-pro");
    const cost: SessionCostSummary = {
      session_id: sessionId,
      total_input_tokens: 11_090,
      total_output_tokens: 2_840,
      total_cache_read_tokens: 6_200,
      total_cache_creation_tokens: 1_850,
      estimated_cost_usd: 0.0184,
      by_model_tokens: { [modelId]: 13_930 },
    };
    this.sessionCostBySession.set(sessionId, cost);
    return cost;
  }

  submitPromptRich(
    sessionId: string,
    expectedRev: number,
    prompt: string,
    attachments: PromptAttachment[] = []
  ): ServerResponse {
    const suffix =
      attachments.length > 0
        ? `\n[Attachments: ${attachments.map((a) => a.name).join(", ")}]`
        : "";
    return this.submitPrompt(sessionId, expectedRev, `${prompt}${suffix}`);
  }

  cancelTurn(sessionId: string, reason?: string | null): ServerResponse {
    const s = this.sessions.find((x) => x.session_id === sessionId);
    const timer = this.activeTurnTimers.get(sessionId);
    if (timer) {
      clearTimeout(timer);
      this.activeTurnTimers.delete(sessionId);
    }
    if (!s) {
      return {
        kind: "turn_cancel_ack",
        command_id: "cmd_cancel",
        cancelled: false,
        new_state_rev: 1,
      };
    }
    const wasRunning = s.status === "running";
    s.status = "idle";
    s.state_rev += 1;
    s.last_ledger_seq += 1;
    this.broadcastSemanticEvent({
      session_id: sessionId,
      ledger_seq: s.last_ledger_seq,
      state_rev: s.state_rev,
      payload: {
        event: "turn_cancelled",
        reason: reason || "Interrupted by user",
        partial_summary: wasRunning ? "Stopped active turn cleanly" : null,
      },
    });
    return {
      kind: "turn_cancel_ack",
      command_id: "cmd_cancel",
      cancelled: true,
      new_state_rev: s.state_rev,
    };
  }

  steerTurn(sessionId: string, guidance: string, weight = 1.5): ServerResponse {
    const s = this.sessions.find((x) => x.session_id === sessionId);
    const rev = s ? ++s.state_rev : 1;
    if (s) {
      s.last_ledger_seq += 1;
      this.broadcastSemanticEvent({
        session_id: sessionId,
        ledger_seq: s.last_ledger_seq,
        state_rev: s.state_rev,
        payload: {
          event: "turn_steered",
          guidance,
          weight,
          steered_by: "Nexus.app",
        },
      });
    }
    return { kind: "command_applied", command_id: "cmd_steer", new_state_rev: rev };
  }

  queuePrompt(
    sessionId: string,
    prompt: string,
    attachments: PromptAttachment[] = []
  ): ServerResponse {
    const list = [...(this.queuedPromptsBySession.get(sessionId) ?? [])];
    const item: QueuedPromptRecord = {
      queue_id: `que_${Math.random().toString(36).slice(2, 10).toUpperCase()}`,
      session_id: sessionId,
      prompt,
      attachments,
      position: list.length,
      created_at_ms: Date.now(),
    };
    list.push(item);
    this.queuedPromptsBySession.set(sessionId, list);
    const s = this.sessions.find((x) => x.session_id === sessionId);
    if (s) {
      s.last_ledger_seq += 1;
      this.broadcastSemanticEvent({
        session_id: sessionId,
        ledger_seq: s.last_ledger_seq,
        state_rev: s.state_rev,
        payload: { event: "queue_updated", queued: structuredClone(list) },
      });
    }
    return { kind: "queued_prompt_list", items: structuredClone(list) };
  }

  listQueuedPrompts(sessionId: string): ServerResponse {
    const list = this.queuedPromptsBySession.get(sessionId) ?? [];
    return { kind: "queued_prompt_list", items: structuredClone(list) };
  }

  editQueuedPrompt(sessionId: string, queueId: string, prompt: string): ServerResponse {
    const list = (this.queuedPromptsBySession.get(sessionId) ?? []).map((item) =>
      item.queue_id === queueId ? { ...item, prompt } : item
    );
    this.queuedPromptsBySession.set(sessionId, list);
    const s = this.sessions.find((x) => x.session_id === sessionId);
    if (s) {
      s.last_ledger_seq += 1;
      this.broadcastSemanticEvent({
        session_id: sessionId,
        ledger_seq: s.last_ledger_seq,
        state_rev: s.state_rev,
        payload: { event: "queue_updated", queued: structuredClone(list) },
      });
    }
    return { kind: "queued_prompt_list", items: structuredClone(list) };
  }

  cancelQueuedPrompt(sessionId: string, queueId: string): ServerResponse {
    const list = (this.queuedPromptsBySession.get(sessionId) ?? [])
      .filter((item) => item.queue_id !== queueId)
      .map((item, idx) => ({ ...item, position: idx }));
    this.queuedPromptsBySession.set(sessionId, list);
    const s = this.sessions.find((x) => x.session_id === sessionId);
    if (s) {
      s.last_ledger_seq += 1;
      this.broadcastSemanticEvent({
        session_id: sessionId,
        ledger_seq: s.last_ledger_seq,
        state_rev: s.state_rev,
        payload: { event: "queue_updated", queued: structuredClone(list) },
      });
    }
    return { kind: "queued_prompt_list", items: structuredClone(list) };
  }

  reorderQueuedPrompt(
    sessionId: string,
    queueId: string,
    beforeQueueId?: string | null
  ): ServerResponse {
    const list = [...(this.queuedPromptsBySession.get(sessionId) ?? [])];
    const idx = list.findIndex((i) => i.queue_id === queueId);
    if (idx >= 0) {
      const [moved] = list.splice(idx, 1);
      if (beforeQueueId) {
        const targetIdx = list.findIndex((i) => i.queue_id === beforeQueueId);
        if (targetIdx >= 0) {
          list.splice(targetIdx, 0, moved);
        } else {
          list.push(moved);
        }
      } else {
        list.push(moved);
      }
    }
    const normalized = list.map((item, pos) => ({ ...item, position: pos }));
    this.queuedPromptsBySession.set(sessionId, normalized);
    const s = this.sessions.find((x) => x.session_id === sessionId);
    if (s) {
      s.last_ledger_seq += 1;
      this.broadcastSemanticEvent({
        session_id: sessionId,
        ledger_seq: s.last_ledger_seq,
        state_rev: s.state_rev,
        payload: { event: "queue_updated", queued: structuredClone(normalized) },
      });
    }
    return { kind: "queued_prompt_list", items: structuredClone(normalized) };
  }

  promoteQueuedPromptToSteer(sessionId: string, queueId: string): ServerResponse {
    const list = [...(this.queuedPromptsBySession.get(sessionId) ?? [])];
    const found = list.find((i) => i.queue_id === queueId);
    const remaining = list
      .filter((i) => i.queue_id !== queueId)
      .map((item, pos) => ({ ...item, position: pos }));
    this.queuedPromptsBySession.set(sessionId, remaining);
    const s = this.sessions.find((x) => x.session_id === sessionId);
    if (s) {
      s.last_ledger_seq += 1;
      this.broadcastSemanticEvent({
        session_id: sessionId,
        ledger_seq: s.last_ledger_seq,
        state_rev: s.state_rev,
        payload: { event: "queue_updated", queued: structuredClone(remaining) },
      });
      if (found) {
        this.steerTurn(sessionId, found.prompt, 2.0);
      }
    }
    return { kind: "command_applied", command_id: "cmd_promote", new_state_rev: s?.state_rev ?? 1 };
  }

  askSideQuestion(sessionId: string, question: string): ServerResponse {
    const modelId = String(this.configState["routing.background_utility"] ?? "auto/deepseek-v4.1-flash");
    return {
      kind: "side_question_answer",
      session_id: sessionId,
      question,
      answer: `[BTW · 0 ledger writes] Quick side answer for "${question.trim()}": inspected active session state without mutating conversation history.`,
      model_id: modelId,
      ledger_mutated: false,
    };
  }

  getContextBudget(sessionId: string): ServerResponse {
    return {
      kind: "context_budget_report",
      breakdown: structuredClone(this.ensureContextBudget(sessionId)),
    };
  }

  getSessionCost(sessionId: string): ServerResponse {
    return {
      kind: "session_cost_report",
      cost: structuredClone(this.ensureSessionCost(sessionId)),
    };
  }

  compactSession(sessionId: string, focusInstructions?: string | null): ServerResponse {
    const bd = this.ensureContextBudget(sessionId);
    const before = bd.total_used_tokens;
    const after = Math.max(2400, Math.round(before * 0.42));
    bd.conversation_history_tokens = Math.max(800, Math.round(bd.conversation_history_tokens * 0.35));
    bd.tool_outputs_tokens = Math.max(200, Math.round(bd.tool_outputs_tokens * 0.2));
    bd.total_used_tokens = after;
    bd.utilization_pct = Number(
      (((after + bd.reserved_output_headroom) / bd.max_context_tokens) * 100).toFixed(1)
    );
    bd.compaction_epoch += 1;
    const s = this.sessions.find((x) => x.session_id === sessionId);
    if (s) {
      bd.compacted_through_ledger_seq = s.last_ledger_seq;
      s.last_ledger_seq += 1;
      this.broadcastSemanticEvent({
        session_id: sessionId,
        ledger_seq: s.last_ledger_seq,
        state_rev: s.state_rev,
        payload: {
          event: "context_budget_updated",
          breakdown: structuredClone(bd),
        },
      });
    }
    return {
      kind: "session_compacted_report",
      epoch: bd.compaction_epoch,
      compacted_through_ledger_seq: bd.compacted_through_ledger_seq,
      summary_preview: focusInstructions
        ? `Compacted with focus: ${focusInstructions}`
        : "Rolling summary compacted; pinned constraints preserved.",
      tokens_before: before,
      tokens_after: after,
    };
  }

  switchSessionModel(
    sessionId: string,
    modelId: string,
    reasoningEffort?: string | null
  ): ServerResponse {
    const bd = this.ensureContextBudget(sessionId);
    const previous = bd.model_id;
    bd.model_id = modelId;
    bd.max_context_tokens = modelId.includes("1m") ? 1_000_000 : 200_000;
    bd.utilization_pct = Number(
      (((bd.total_used_tokens + bd.reserved_output_headroom) / bd.max_context_tokens) * 100).toFixed(
        1
      )
    );
    this.configState["routing.session_primary"] = modelId;
    const s = this.sessions.find((x) => x.session_id === sessionId);
    if (s) {
      s.last_ledger_seq += 1;
      this.broadcastSemanticEvent({
        session_id: sessionId,
        ledger_seq: s.last_ledger_seq,
        state_rev: s.state_rev,
        payload: {
          event: "session_model_switched",
          previous_model: previous,
          new_model: modelId,
          reasoning_effort: reasoningEffort ?? null,
          auto_compacted: false,
        },
      });
    }
    return {
      kind: "session_model_switched_report",
      previous_model: previous,
      new_model: modelId,
      reasoning_effort: reasoningEffort ?? null,
      auto_compacted: false,
      breakdown: structuredClone(bd),
    };
  }

  upsertAnnotation(
    sessionId: string,
    text: string,
    weight: number,
    pinned: boolean,
    scope = "session",
    annotationId?: string | null
  ): ServerResponse {
    const now = Date.now();
    const list = [...(this.annotationsBySession.get(sessionId) ?? [])];
    const id = annotationId || `ann_${Math.random().toString(36).slice(2, 10).toUpperCase()}`;
    const existing = list.find((a) => a.annotation_id === id);
    const record: SessionAnnotation = {
      annotation_id: id,
      session_id: sessionId,
      text,
      weight,
      pinned,
      scope,
      created_at_ms: existing?.created_at_ms ?? now,
      updated_at_ms: now,
    };
    const next = existing
      ? list.map((a) => (a.annotation_id === id ? record : a))
      : [record, ...list];
    next.sort((a, b) => Number(b.pinned) - Number(a.pinned) || b.weight - a.weight);
    this.annotationsBySession.set(sessionId, next);
    const s = this.sessions.find((x) => x.session_id === sessionId);
    if (s) {
      s.last_ledger_seq += 1;
      this.broadcastSemanticEvent({
        session_id: sessionId,
        ledger_seq: s.last_ledger_seq,
        state_rev: s.state_rev,
        payload: { event: "annotation_updated", annotations: structuredClone(next) },
      });
    }
    return { kind: "annotation_upserted", annotation: structuredClone(record) };
  }

  deleteAnnotation(sessionId: string, annotationId: string): ServerResponse {
    const next = (this.annotationsBySession.get(sessionId) ?? []).filter(
      (a) => a.annotation_id !== annotationId
    );
    this.annotationsBySession.set(sessionId, next);
    const s = this.sessions.find((x) => x.session_id === sessionId);
    if (s) {
      s.last_ledger_seq += 1;
      this.broadcastSemanticEvent({
        session_id: sessionId,
        ledger_seq: s.last_ledger_seq,
        state_rev: s.state_rev,
        payload: { event: "annotation_updated", annotations: structuredClone(next) },
      });
    }
    return { kind: "command_applied", command_id: "cmd_ann_del", new_state_rev: s?.state_rev ?? 1 };
  }

  listAnnotations(sessionId: string): ServerResponse {
    return {
      kind: "annotation_list",
      annotations: structuredClone(this.annotationsBySession.get(sessionId) ?? []),
    };
  }

  getSessionPlan(sessionId: string): ServerResponse {
    return {
      kind: "session_plan_report",
      plan: structuredClone(this.planBySession.get(sessionId) ?? null),
      steps: structuredClone(this.todosBySession.get(sessionId) ?? []),
    };
  }

  approvePlan(
    sessionId: string,
    planId: string,
    targetMode?: PermissionMode | null
  ): ServerResponse {
    const plan = this.planBySession.get(sessionId);
    if (plan && plan.plan_id === planId) {
      plan.status = "approved";
      if (targetMode) plan.target_execution_mode = targetMode;
      plan.updated_at_ms = Date.now();
    }
    if (targetMode) {
      this.setSessionPermissionMode(sessionId, targetMode);
    }
    const s = this.sessions.find((x) => x.session_id === sessionId);
    if (s) {
      s.last_ledger_seq += 1;
      this.broadcastSemanticEvent({
        session_id: sessionId,
        ledger_seq: s.last_ledger_seq,
        state_rev: s.state_rev,
        payload: {
          event: "plan_decision_recorded",
          plan_id: planId,
          status: "approved",
          feedback: null,
        },
      });
    }
    return { kind: "command_applied", command_id: "cmd_plan_ok", new_state_rev: s?.state_rev ?? 1 };
  }

  rejectPlan(sessionId: string, planId: string, feedback: string): ServerResponse {
    const plan = this.planBySession.get(sessionId);
    if (plan && plan.plan_id === planId) {
      plan.status = "rejected";
      plan.updated_at_ms = Date.now();
    }
    const s = this.sessions.find((x) => x.session_id === sessionId);
    if (s) {
      s.last_ledger_seq += 1;
      this.broadcastSemanticEvent({
        session_id: sessionId,
        ledger_seq: s.last_ledger_seq,
        state_rev: s.state_rev,
        payload: {
          event: "plan_decision_recorded",
          plan_id: planId,
          status: "rejected",
          feedback,
        },
      });
    }
    return { kind: "command_applied", command_id: "cmd_plan_rej", new_state_rev: s?.state_rev ?? 1 };
  }

  startGoalLoop(
    sessionId: string,
    objective: string,
    verificationCommand?: string | null,
    maxIterations = 8
  ): ServerResponse {
    const goal: GoalSpec = {
      goal_id: `gol_${Math.random().toString(36).slice(2, 10).toUpperCase()}`,
      session_id: sessionId,
      objective,
      verification_command: verificationCommand ?? null,
      max_iterations: maxIterations,
      current_iteration: 1,
      active: true,
      achieved: false,
      last_evidence: null,
    };
    this.goalBySession.set(sessionId, goal);
    const s = this.sessions.find((x) => x.session_id === sessionId);
    if (s) {
      s.last_ledger_seq += 1;
      this.broadcastSemanticEvent({
        session_id: sessionId,
        ledger_seq: s.last_ledger_seq,
        state_rev: s.state_rev,
        payload: { event: "goal_progress_updated", goal: structuredClone(goal) },
      });
    }
    return { kind: "goal_status_report", goal: structuredClone(goal) };
  }

  stopGoalLoop(sessionId: string): ServerResponse {
    const goal = this.goalBySession.get(sessionId) ?? null;
    if (goal) {
      goal.active = false;
      const s = this.sessions.find((x) => x.session_id === sessionId);
      if (s) {
        s.last_ledger_seq += 1;
        this.broadcastSemanticEvent({
          session_id: sessionId,
          ledger_seq: s.last_ledger_seq,
          state_rev: s.state_rev,
          payload: { event: "goal_progress_updated", goal: structuredClone(goal) },
        });
      }
    }
    return { kind: "goal_status_report", goal: structuredClone(goal) };
  }

  undoLastTurn(
    sessionId: string,
    targetLedgerSeq?: number | null,
    scope: RewindScope = "code_and_conversation"
  ): ServerResponse {
    const s = this.sessions.find((x) => x.session_id === sessionId);
    const seq = targetLedgerSeq ?? Math.max(0, (s?.last_ledger_seq ?? 1) - 1);
    const restoredFiles = scope === "conversation_only" ? [] : ["apps/desktop/src/App.tsx"];
    if (s) {
      s.state_rev += 1;
      this.broadcastSemanticEvent({
        session_id: sessionId,
        ledger_seq: s.last_ledger_seq + 1,
        state_rev: s.state_rev,
        payload: {
          event: "turn_rewound",
          target_ledger_seq: seq,
          scope,
          restored_files: restoredFiles,
        },
      });
    }
    return {
      kind: "turn_rewound_report",
      target_ledger_seq: seq,
      scope,
      restored_files: restoredFiles,
    };
  }

  listSkills(): ServerResponse {
    return { kind: "skill_catalog", skills: structuredClone(this.skills) };
  }

  invokeSkill(sessionId: string, skillId: string): ServerResponse {
    const found = this.skills.find((sk) => sk.id === skillId);
    const name = found?.name ?? skillId;
    const allowedTools = found?.allowed_tools ?? [];
    const s = this.sessions.find((x) => x.session_id === sessionId);
    if (s) {
      s.last_ledger_seq += 1;
      this.broadcastSemanticEvent({
        session_id: sessionId,
        ledger_seq: s.last_ledger_seq,
        state_rev: s.state_rev,
        payload: {
          event: "skill_activated",
          skill_id: skillId,
          name,
          allowed_tools: allowedTools,
        },
      });
    }
    return { kind: "skill_invoked", skill_id: skillId, name, allowed_tools: allowedTools };
  }

  upsertExternalMcpServer(config: ExternalMcpServerConfig): ServerResponse {
    this.externalMcpConfigs.set(config.server_id, structuredClone(config));
    const transportLabel =
      config.transport.type === "stdio"
        ? `stdio:${config.transport.command}`
        : `http:${config.transport.url}`;
    const summaryEntry: McpServerStatusSummary = {
      name: config.server_id,
      transport: transportLabel,
      lazy_tier: "external-user",
      status: config.enabled ? "healthy" : "disabled",
      tool_count: 3,
      summary: config.description || `External MCP (${transportLabel})`,
    };
    const exists = this.mcpServers.some((m) => m.name === config.server_id);
    this.mcpServers = exists
      ? this.mcpServers.map((m) => (m.name === config.server_id ? summaryEntry : m))
      : [summaryEntry, ...this.mcpServers];
    return {
      kind: "external_mcp_server_saved",
      config: structuredClone(config),
      tool_count: summaryEntry.tool_count,
      status: summaryEntry.status,
    };
  }

  removeExternalMcpServer(serverId: string): ServerResponse {
    this.externalMcpConfigs.delete(serverId);
    this.mcpServers = this.mcpServers.filter((m) => m.name !== serverId);
    return { kind: "command_applied", command_id: "cmd_mcp_rm", new_state_rev: 1 };
  }

  restartExternalMcpServer(serverId: string): ServerResponse {
    this.mcpServers = this.mcpServers.map((m) =>
      m.name === serverId ? { ...m, status: "healthy" } : m
    );
    return { kind: "command_applied", command_id: "cmd_mcp_restart", new_state_rev: 1 };
  }

  listExternalMcpResources(serverId?: string | null): ServerResponse {
    const list = serverId
      ? this.mcpResources.filter((r) => r.server_id === serverId)
      : this.mcpResources;
    return { kind: "mcp_resource_list", resources: structuredClone(list) };
  }

  readExternalMcpResource(serverId: string, uri: string): ServerResponse {
    return {
      kind: "mcp_resource_content",
      server_id: serverId,
      uri,
      mime_type: "text/plain",
      text: `Resource content for ${serverId}:${uri}`,
    };
  }

  listExternalMcpPrompts(serverId?: string | null): ServerResponse {
    const list = serverId
      ? this.mcpPrompts.filter((p) => p.server_id === serverId)
      : this.mcpPrompts;
    return { kind: "mcp_prompt_list", prompts: structuredClone(list) };
  }

  getExternalMcpPrompt(serverId: string, name: string): ServerResponse {
    return {
      kind: "mcp_prompt_content",
      server_id: serverId,
      name,
      messages: [{ role: "user", content: `Prompt ${name} from ${serverId}` }],
    };
  }

  listBackgroundTasks(sessionId?: string | null): ServerResponse {
    const list = sessionId
      ? this.backgroundTasks.filter((t) => !t.session_id || t.session_id === sessionId)
      : this.backgroundTasks;
    return { kind: "background_task_list", tasks: structuredClone(list) };
  }

  readBackgroundTask(taskId: string): ServerResponse {
    const found = this.backgroundTasks.find((t) => t.task_id === taskId);
    if (!found) {
      return { kind: "error", code: "NOT_FOUND", message: `Task ${taskId} not found` };
    }
    return { kind: "background_task_output", task: structuredClone(found) };
  }

  sendBackgroundTaskInput(taskId: string, input: string): ServerResponse {
    this.backgroundTasks = this.backgroundTasks.map((t) =>
      t.task_id === taskId ? { ...t, output_tail: `${t.output_tail}\n> ${input}` } : t
    );
    return { kind: "command_applied", command_id: "cmd_bgt_in", new_state_rev: 1 };
  }

  killBackgroundTask(taskId: string): ServerResponse {
    this.backgroundTasks = this.backgroundTasks.map((t) =>
      t.task_id === taskId ? { ...t, running: false, exit_code: 130 } : t
    );
    return { kind: "command_applied", command_id: "cmd_bgt_kill", new_state_rev: 1 };
  }

  listSubAgents(parentSessionId?: string | null): ServerResponse {
    const list = parentSessionId
      ? this.subAgentRuns.filter((r) => r.parent_session_id === parentSessionId)
      : this.subAgentRuns;
    return { kind: "sub_agent_list", runs: structuredClone(list) };
  }

  messageSubAgent(runId: string, message: string): ServerResponse {
    this.subAgentRuns = this.subAgentRuns.map((r) =>
      r.run_id === runId ? { ...r, summary: `Message delivered: ${message}` } : r
    );
    return { kind: "command_applied", command_id: "cmd_sub_msg", new_state_rev: 1 };
  }

  killSubAgent(runId: string): ServerResponse {
    const now = Date.now();
    this.subAgentRuns = this.subAgentRuns.map((r) =>
      r.run_id === runId ? { ...r, status: "cancelled", finished_at_ms: now } : r
    );
    this.subAgentTreeNodes = this.subAgentTreeNodes.map((n) =>
      n.run_id === runId ? { ...n, status: "cancelled", finished_at_ms: now } : n
    );
    return { kind: "command_applied", command_id: "cmd_sub_kill", new_state_rev: 1 };
  }

  getSubAgentGovernance(): ServerResponse {
    return {
      kind: "sub_agent_governance",
      config: structuredClone(this.subAgentGovernance),
    };
  }

  setSubAgentGovernance(config: SubAgentGovernanceConfig): ServerResponse {
    if (
      config.max_depth < 1 ||
      config.max_concurrent_per_session < 1 ||
      config.max_total_per_session < 1
    ) {
      return {
        kind: "error",
        code: "ERR_INVALID_SUBAGENT_GOVERNANCE",
        message: "governance limits must be >= 1",
      };
    }
    this.subAgentGovernance = structuredClone(config);
    return {
      kind: "sub_agent_governance",
      config: structuredClone(this.subAgentGovernance),
    };
  }

  listSubAgentTree(sessionId: string): ServerResponse {
    const nodes = this.subAgentTreeNodes
      .filter((n) => n.session_id === sessionId)
      .sort((a, b) => a.depth - b.depth || a.created_at_ms - b.created_at_ms);
    const activeCount = nodes.filter((n) => n.finished_at_ms === null).length;
    return {
      kind: "sub_agent_tree",
      nodes: structuredClone(nodes),
      governance: structuredClone(this.subAgentGovernance),
      active_count: activeCount,
      total_count: nodes.length,
    };
  }

  dispatchChildSubAgent(request: SubAgentRequest, parentRunId?: string | null): ServerResponse {
    const cfg = this.subAgentGovernance;
    let depth = 1;
    if (parentRunId) {
      const parent = this.subAgentTreeNodes.find((n) => n.run_id === parentRunId);
      if (!parent) {
        return {
          kind: "error",
          code: "ERR_SUBAGENT_PARENT_NOT_FOUND",
          message: `parent SubAgent not found: ${parentRunId}`,
        };
      }
      if (parent.session_id !== request.parent_session_id) {
        return {
          kind: "error",
          code: "ERR_SUBAGENT_SESSION_MISMATCH",
          message: `parent SubAgent ${parentRunId} belongs to another session`,
        };
      }
      depth = parent.depth + 1;
    }
    if (depth > cfg.max_depth) {
      return {
        kind: "error",
        code: "ERR_SUBAGENT_DEPTH_LIMIT",
        message: `SubAgent depth ${depth} exceeds max_depth ${cfg.max_depth}`,
      };
    }
    const sessionNodes = this.subAgentTreeNodes.filter(
      (n) => n.session_id === request.parent_session_id
    );
    const activeCount = sessionNodes.filter((n) => n.finished_at_ms === null).length;
    if (activeCount >= cfg.max_concurrent_per_session) {
      return {
        kind: "error",
        code: "ERR_SUBAGENT_CONCURRENCY_LIMIT",
        message: `active SubAgents ${activeCount} reached max_concurrent_per_session ${cfg.max_concurrent_per_session}`,
      };
    }
    if (sessionNodes.length >= cfg.max_total_per_session) {
      return {
        kind: "error",
        code: "ERR_SUBAGENT_TOTAL_LIMIT",
        message: `total SubAgents ${sessionNodes.length} reached max_total_per_session ${cfg.max_total_per_session}`,
      };
    }
    const now = Date.now();
    if (parentRunId) {
      this.subAgentTreeNodes = this.subAgentTreeNodes.map((n) =>
        n.run_id === parentRunId ? { ...n, children: [...n.children, request.run_id] } : n
      );
    }
    const estimatedIn = Math.max(120, Math.round(request.context_slice.objective.length * 4));
    const estimatedOut = Math.max(48, Math.round(estimatedIn * 0.4));
    const node: SubAgentTreeNode = {
      run_id: request.run_id,
      parent_run_id: parentRunId ?? null,
      session_id: request.parent_session_id,
      depth,
      role: request.role,
      status: "running",
      summary: request.context_slice.objective,
      token_usage_in: estimatedIn,
      token_usage_out: estimatedOut,
      created_at_ms: now,
      finished_at_ms: null,
      children: [],
      output_log: `[${request.role}] Objective: ${request.context_slice.objective}`,
    };
    this.subAgentTreeNodes = [...this.subAgentTreeNodes, node];
    this.subAgentRuns = [
      ...this.subAgentRuns,
      {
        run_id: request.run_id,
        parent_session_id: request.parent_session_id,
        role: request.role,
        objective: request.context_slice.objective,
        status: "running",
        write_paths: [...request.write_paths],
        started_at_ms: now,
        finished_at_ms: null,
        summary: null,
      },
    ];
    return { kind: "sub_agent_dispatched", run_id: request.run_id, status: "running" };
  }

  killSubAgentTree(sessionId: string, runId: string, cascade: boolean): ServerResponse {
    const root = this.subAgentTreeNodes.find((n) => n.run_id === runId);
    if (!root) {
      return {
        kind: "error",
        code: "ERR_SUBAGENT_NOT_FOUND",
        message: `SubAgent not found: ${runId}`,
      };
    }
    if (root.session_id !== sessionId) {
      return {
        kind: "error",
        code: "ERR_SUBAGENT_SESSION_MISMATCH",
        message: `SubAgent ${runId} belongs to another session`,
      };
    }
    const targetIds: string[] = [runId];
    if (cascade) {
      for (let i = 0; i < targetIds.length; i += 1) {
        const cur = this.subAgentTreeNodes.find((n) => n.run_id === targetIds[i]);
        if (cur) {
          for (const childId of cur.children) {
            if (!targetIds.includes(childId)) {
              targetIds.push(childId);
            }
          }
        }
      }
    }
    const targetSet = new Set(targetIds);
    const killed: string[] = [];
    const now = Date.now();
    this.subAgentTreeNodes = this.subAgentTreeNodes.map((n) => {
      if (targetSet.has(n.run_id) && n.finished_at_ms === null) {
        killed.push(n.run_id);
        return { ...n, status: "cancelled", finished_at_ms: now };
      }
      return n;
    });
    const killedSet = new Set(killed);
    this.subAgentRuns = this.subAgentRuns.map((r) =>
      killedSet.has(r.run_id) ? { ...r, status: "cancelled", finished_at_ms: now } : r
    );
    return { kind: "sub_agent_tree_killed", killed_run_ids: killed };
  }

  searchSessions(query: string, limit = 20): ServerResponse {
    const q = query.trim().toLowerCase();
    const hits: SessionSearchHit[] = this.sessions
      .filter((s) => !q || s.title.toLowerCase().includes(q))
      .slice(0, limit)
      .map((s) => ({
        session_id: s.session_id,
        title: s.title,
        ledger_seq: s.last_ledger_seq,
        snippet: s.title,
        score: 1.0,
      }));
    return { kind: "session_search_results", hits };
  }

  renameSession(sessionId: string, title: string): ServerResponse {
    this.sessions = this.sessions.map((s) =>
      s.session_id === sessionId ? { ...s, title, updated_at_ms: Date.now() } : s
    );
    return { kind: "command_applied", command_id: "cmd_rename", new_state_rev: 1 };
  }

  exportSession(sessionId: string, format = "markdown"): ServerResponse {
    const s = this.sessions.find((x) => x.session_id === sessionId);
    const content =
      format === "json"
        ? JSON.stringify({ session: s ?? null }, null, 2)
        : `# ${s?.title ?? sessionId}\n\nExported from Nexus Desktop.`;
    return { kind: "session_exported", session_id: sessionId, format, content };
  }

  listPlugins(query?: string): ServerResponse {
    const q = (query ?? "").trim().toLowerCase();
    const list = q
      ? this.plugins.filter(
          (p) => p.id.toLowerCase().includes(q) || p.description.toLowerCase().includes(q)
        )
      : this.plugins;
    return { kind: "plugin_catalog", plugins: structuredClone(list) };
  }

  writePty(data: string, channelId = 1) {
    const suffix =
      data === "\r" || data === "\n"
        ? "\r\n\x1b[32m✓ ok\x1b[0m\r\n\x1b[32mnexus@macos\x1b[0m:\x1b[34mmain\x1b[0m$ "
        : data;
    this.broadcast(FrameTag.PtyStream, channelId, utf8Encoder.encode(suffix));
  }

  unlockTouchId(reason: string): TouchIdUnlockReceipt {
    this.unlockedTicket = `l2seal_preview_${Date.now()}`;
    return {
      unlocked: true,
      method: "dev_fallback",
      sealTicketNonce: this.unlockedTicket,
      expiresAtMs: Date.now() + 120_000,
      reasonEcho: reason,
    };
  }

  getPolicy(): L2SecurityPolicyState {
    return structuredClone(this.policy);
  }

  togglePolicy(ticket: string, field: string, enabled: boolean): L2SecurityPolicyState {
    if (!this.unlockedTicket || ticket !== this.unlockedTicket) {
      throw new Error("ERR_L2_SEAL_LOCKED: Touch ID unlock required");
    }
    this.policy.vaultGeneration += 1;
    if (field === "seatbelt_strict_enforced") this.policy.seatbeltStrictEnforced = enabled;
    if (field === "audit_token_lineage_enforced") this.policy.auditTokenLineageEnforced = enabled;
    if (field === "offline_local_only_lock") this.policy.offlineLocalOnlyLock = enabled;
    if (field === "deny_unverified_mcp_exec") this.policy.denyUnverifiedMcpExec = enabled;
    if (field === "keychain_anti_rollback_guard") this.policy.keychainAntiRollbackGuard = enabled;
    return structuredClone(this.policy);
  }

  spawnPty(sessionId: string): ServerResponse {
    return { kind: "session_pty_spawned", session_id: sessionId, pty_id: this.nextPtyId++ };
  }

  listTasks(): ScheduledTaskRecord[] {
    return structuredClone(this.scheduledTasks);
  }

  upsertTask(task: ScheduledTaskRecord): void {
    this.scheduledTasks = [...this.scheduledTasks.filter((item) => item.task_id !== task.task_id), structuredClone(task)];
    const existing = this.scheduledTasksEnriched.get(task.task_id);
    if (existing) {
      this.scheduledTasksEnriched.set(task.task_id, {
        ...existing,
        record: structuredClone(task),
        next_run_at_ms: this.computeFallbackNextRunAt(task),
      });
    } else {
      this.scheduledTasksEnriched.set(task.task_id, {
        record: structuredClone(task),
        prompt: task.title,
        project_id: this.projects[0]?.project_id ?? null,
        session_id: null,
        next_run_at_ms: this.computeFallbackNextRunAt(task),
        last_run_at_ms: null,
        last_run_status: "idle",
        last_error: null,
        last_session_id: null,
        run_count: 0,
      });
    }
  }

  deleteTask(taskId: string): void {
    this.scheduledTasks = this.scheduledTasks.filter((task) => task.task_id !== taskId);
    this.scheduledTasksEnriched.delete(taskId);
  }

  private computeFallbackNextRunAt(task: ScheduledTaskRecord): number | null {
    if (!task.enabled) return null;
    const now = Date.now();
    if (task.trigger.kind === "interval") {
      return now + Math.max(10_000, task.trigger.every_ms);
    }
    if (task.trigger.kind === "once") {
      return task.trigger.run_at_ms;
    }
    return now + 3_600_000;
  }

  getProjectWorkspaceConfig(projectId: string): ServerResponse {
    return {
      kind: "project_workspace_config_result",
      config: structuredClone(this.projectWorkspaceConfigs.get(projectId) ?? null),
    };
  }

  listTasksEx(projectId?: string | null, sessionId?: string | null): ServerResponse {
    const items = Array.from(this.scheduledTasksEnriched.values()).filter((item) => {
      if (projectId && item.project_id !== projectId) return false;
      if (sessionId && item.session_id !== sessionId) return false;
      return true;
    });
    return {
      kind: "scheduled_tasks_ex_result",
      tasks: structuredClone(items),
    };
  }

  upsertTaskEx(
    task: ScheduledTaskRecord,
    prompt: string,
    projectId?: string | null,
    sessionId?: string | null
  ): ServerResponse {
    this.scheduledTasks = [
      ...this.scheduledTasks.filter((item) => item.task_id !== task.task_id),
      structuredClone(task),
    ];
    const prev = this.scheduledTasksEnriched.get(task.task_id);
    const enriched: ScheduledTaskEnriched = {
      record: structuredClone(task),
      prompt,
      project_id: projectId ?? null,
      session_id: sessionId ?? null,
      next_run_at_ms: this.computeFallbackNextRunAt(task),
      last_run_at_ms: prev?.last_run_at_ms ?? null,
      last_run_status: prev?.last_run_status ?? "idle",
      last_error: prev?.last_error ?? null,
      last_session_id: prev?.last_session_id ?? null,
      run_count: prev?.run_count ?? 0,
    };
    this.scheduledTasksEnriched.set(task.task_id, enriched);
    return this.listTasksEx();
  }

  runTaskNowEx(taskId: string): ServerResponse {
    const prev = this.scheduledTasksEnriched.get(taskId);
    const now = Date.now();
    if (!prev) {
      return {
        kind: "error",
        code: "ERR_TASK_NOT_FOUND",
        message: `Scheduled task not found: ${taskId}`,
      };
    }
    const next: ScheduledTaskEnriched = {
      ...prev,
      last_run_at_ms: now,
      last_run_status: "succeeded",
      last_error: null,
      last_session_id: prev.session_id ?? this.sessions[0]?.session_id ?? null,
      run_count: prev.run_count + 1,
      next_run_at_ms: this.computeFallbackNextRunAt(prev.record),
    };
    this.scheduledTasksEnriched.set(taskId, next);
    return {
      kind: "scheduled_task_triggered",
      task: structuredClone(next),
    };
  }

  gitMergeWorktree(
    repoPath: string,
    sourceBranch: string,
    targetBranch: string,
    deleteSourceWorktree = false
  ): ServerResponse {
    const cleanSource = sourceBranch.trim();
    const cleanTarget = targetBranch.trim() || "main";
    if (!cleanSource) {
      return { kind: "error", code: "ERR_GIT_MERGE", message: "sourceBranch must not be empty" };
    }
    this.mergedBranchesPreview.add(cleanSource);
    if (deleteSourceWorktree) {
      this.gitWorktrees = this.gitWorktrees.filter((w) => w.is_main || w.branch !== cleanSource);
      this.gitBranches = this.gitBranches.filter((b) => b.is_current || b.name !== cleanSource);
    }
    const statusResp = this.gitStatus(repoPath);
    const status =
      statusResp.kind === "git_status_result"
        ? statusResp.status
        : {
            workspace_root: repoPath,
            is_git_repo: true,
            branch: cleanTarget,
            head_short: "0000000",
            is_dirty: false,
            staged_count: 0,
            unstaged_count: 0,
            untracked_count: 0,
            branches: structuredClone(this.gitBranches),
            worktrees: structuredClone(this.gitWorktrees),
            changed_files: [],
          };
    return {
      kind: "git_merge_worktree_result",
      merged: true,
      source_branch: cleanSource,
      target_branch: cleanTarget,
      conflicts: [],
      summary: `Merged ${cleanSource} into ${cleanTarget}`,
      status,
    };
  }

  gitPruneMergedBranches(
    repoPath: string,
    baseBranch?: string | null,
    dryRun = true
  ): ServerResponse {
    const base = baseBranch?.trim() || "main";
    const merged = this.gitBranches
      .map((b) => b.name)
      .filter((name) => name !== base && this.mergedBranchesPreview.has(name));
    const active = this.gitBranches
      .map((b) => b.name)
      .filter((name) => !merged.includes(name));
    let prunedBranches: string[] = [];
    let prunedWorktrees: string[] = [];
    if (!dryRun && merged.length > 0) {
      const mergedSet = new Set(merged);
      prunedWorktrees = this.gitWorktrees
        .filter((w) => !w.is_main && w.branch && mergedSet.has(w.branch))
        .map((w) => w.path);
      this.gitWorktrees = this.gitWorktrees.filter(
        (w) => w.is_main || !w.branch || !mergedSet.has(w.branch)
      );
      this.gitBranches = this.gitBranches.filter((b) => !mergedSet.has(b.name));
      prunedBranches = [...merged];
      for (const name of merged) this.mergedBranchesPreview.delete(name);
    }
    const statusResp = this.gitStatus(repoPath);
    const status =
      statusResp.kind === "git_status_result"
        ? statusResp.status
        : {
            workspace_root: repoPath,
            is_git_repo: true,
            branch: base,
            head_short: "0000000",
            is_dirty: false,
            staged_count: 0,
            unstaged_count: 0,
            untracked_count: 0,
            branches: structuredClone(this.gitBranches),
            worktrees: structuredClone(this.gitWorktrees),
            changed_files: [],
          };
    return {
      kind: "git_prune_merged_result",
      base_branch: base,
      active_branches: active,
      merged_branches: dryRun ? merged : [],
      pruned_branches: prunedBranches,
      pruned_worktrees: prunedWorktrees,
      dry_run: dryRun,
      status,
    };
  }

  gitPushBranch(repoPath: string, branch?: string | null): ServerResponse {
    const target = branch?.trim() || this.gitBranches.find((b) => b.is_current)?.name || "main";
    const statusResp = this.gitStatus(repoPath);
    const status =
      statusResp.kind === "git_status_result"
        ? statusResp.status
        : {
            workspace_root: repoPath,
            is_git_repo: true,
            branch: target,
            head_short: "0000000",
            is_dirty: false,
            staged_count: 0,
            unstaged_count: 0,
            untracked_count: 0,
            branches: structuredClone(this.gitBranches),
            worktrees: structuredClone(this.gitWorktrees),
            changed_files: [],
          };
    return {
      kind: "git_action_result",
      ok: true,
      summary: `Pushed ${target} to origin`,
      status,
    };
  }

  prList(repoPath: string, stateFilter?: string | null, limit?: number | null): ServerResponse {
    const slug = repoPath.split("/").filter(Boolean).slice(-2).join("/") || "nexus-dev/nexus";
    const wanted = (stateFilter ?? "open").toLowerCase();
    let list = this.previewPrs.filter((pr) =>
      wanted === "all" ? true : pr.state.toLowerCase() === wanted
    );
    if (limit && limit > 0) list = list.slice(0, limit);
    return {
      kind: "pr_list_result",
      repo_slug: slug,
      cli_available: true,
      prs: structuredClone(list),
      error: null,
    };
  }

  prDetail(number: number): ServerResponse {
    const existing = this.previewPrDetails.get(number);
    if (existing) {
      return { kind: "pr_detail_result", detail: structuredClone(existing) };
    }
    const summary = this.previewPrs.find((p) => p.number === number);
    if (!summary) {
      return { kind: "error", code: "ERR_PR_NOT_FOUND", message: `PR #${number} not found` };
    }
    const detail: PullRequestDetail = {
      summary: structuredClone(summary),
      body: "",
      additions: 0,
      deletions: 0,
      changed_files: 0,
      mergeable: "MERGEABLE",
      checks: [],
      comments: [],
      diff_preview: null,
    };
    this.previewPrDetails.set(number, detail);
    return { kind: "pr_detail_result", detail: structuredClone(detail) };
  }

  prCreate(
    repoPath: string,
    title: string,
    body: string,
    base?: string | null,
    head?: string | null,
    draft = false
  ): ServerResponse {
    const slug = repoPath.split("/").filter(Boolean).slice(-2).join("/") || "nexus-dev/nexus";
    const num = this.previewNextPrNumber++;
    const pr: PullRequestSummary = {
      number: num,
      title,
      state: "OPEN",
      url: `https://github.com/${slug}/pull/${num}`,
      author: "nexus-dev",
      head_branch: head || this.gitBranches.find((b) => b.is_current)?.name || "feat/new-pr",
      base_branch: base || "main",
      is_draft: draft,
      review_decision: "REVIEW_REQUIRED",
      checks_summary: "1 passed",
      updated_at: new Date().toISOString(),
      linked_session_id: null,
    };
    this.previewPrs = [pr, ...this.previewPrs];
    this.previewPrDetails.set(num, {
      summary: structuredClone(pr),
      body,
      additions: 12,
      deletions: 3,
      changed_files: 2,
      mergeable: "MERGEABLE",
      checks: [{ name: "CI / build", status: "COMPLETED", conclusion: "SUCCESS", details_url: null }],
      comments: [],
      diff_preview: null,
    });
    return { kind: "pr_created_result", pr: structuredClone(pr) };
  }

  prComment(number: number, body: string): ServerResponse {
    const detail = this.previewPrDetails.get(number);
    if (detail) {
      detail.comments.push({
        author: "nexus-dev",
        body,
        created_at: new Date().toISOString(),
        state: "COMMENTED",
      });
    }
    return { kind: "pr_action_result", ok: true, summary: `Commented on PR #${number}` };
  }

  prLinkSession(sessionId: string, prNumber: number): ServerResponse {
    this.previewPrs = this.previewPrs.map((p) =>
      p.number === prNumber ? { ...p, linked_session_id: sessionId } : p
    );
    const detail = this.previewPrDetails.get(prNumber);
    if (detail) {
      detail.summary.linked_session_id = sessionId;
    }
    return { kind: "pr_action_result", ok: true, summary: `Linked PR #${prNumber} to ${sessionId}` };
  }

  prCheckoutWorktree(repoPath: string, number: number, projectId?: string | null): ServerResponse {
    const pr = this.previewPrs.find((p) => p.number === number);
    const branch = pr?.head_branch || `pr-${number}`;
    const cleanRoot = repoPath.replace(/\/+$/, "") || "/workspace/nexus";
    const worktreePath = `${cleanRoot}/.nexus-worktrees/pr-${number}`;
    this.gitCreateWorktree(worktreePath, branch);
    const pid = projectId || this.projects[0]?.project_id || "prj_01JNXS0000COREHARNESS00001";
    const title = `Review PR #${number}${pr?.title ? `: ${pr.title}` : ""}`;
    const created = this.createSession(pid, title, worktreePath, branch);
    const sid = created.kind === "session_created" ? created.summary.session_id : null;
    if (sid) {
      this.prLinkSession(sid, number);
    }
    const info: PrCheckoutWorktreeInfo = {
      pr_number: number,
      branch,
      worktree_path: worktreePath,
      session_id: sid,
      pr_url: pr?.url ?? null,
      pr_title: pr?.title ?? null,
    };
    return { kind: "pr_checkout_worktree_result", info };
  }

  issueList(
    repoPath: string,
    stateFilter?: string | null,
    query?: string | null,
    limit?: number | null
  ): ServerResponse {
    const slug = repoPath.split("/").filter(Boolean).slice(-2).join("/") || "nexus-dev/nexus";
    const wanted = (stateFilter ?? "open").toLowerCase();
    const q = (query ?? "").trim().toLowerCase();
    let list = this.previewIssues.filter((iss) => {
      if (wanted !== "all" && iss.state.toLowerCase() !== wanted) return false;
      if (q && !`${iss.number} ${iss.title} ${iss.body} ${iss.labels.join(" ")}`.toLowerCase().includes(q)) {
        return false;
      }
      return true;
    });
    if (limit && limit > 0) list = list.slice(0, limit);
    return {
      kind: "issue_list_result",
      repo_slug: slug,
      cli_available: true,
      issues: structuredClone(list),
      error: null,
    };
  }

  issueCreate(repoPath: string, title: string, body: string, labels: string[] = []): ServerResponse {
    const slug = repoPath.split("/").filter(Boolean).slice(-2).join("/") || "nexus-dev/nexus";
    const num = this.previewNextIssueNumber++;
    const issue: GitHubIssueSummary = {
      number: num,
      title,
      state: "OPEN",
      url: `https://github.com/${slug}/issues/${num}`,
      author: "nexus-dev",
      body,
      labels: [...labels],
      assignees: [],
      comments_count: 0,
      updated_at: new Date().toISOString(),
      linked_session_id: null,
    };
    this.previewIssues = [issue, ...this.previewIssues];
    return { kind: "issue_created_result", issue: structuredClone(issue) };
  }

  issueComment(number: number): ServerResponse {
    this.previewIssues = this.previewIssues.map((iss) =>
      iss.number === number
        ? { ...iss, comments_count: iss.comments_count + 1, updated_at: new Date().toISOString() }
        : iss
    );
    return { kind: "issue_action_result", ok: true, summary: `Commented on Issue #${number}` };
  }

  issueSetState(number: number, targetState: string): ServerResponse {
    const normalized = targetState.toUpperCase() === "CLOSED" ? "CLOSED" : "OPEN";
    this.previewIssues = this.previewIssues.map((iss) =>
      iss.number === number
        ? { ...iss, state: normalized, updated_at: new Date().toISOString() }
        : iss
    );
    return { kind: "issue_action_result", ok: true, summary: `Issue #${number} -> ${normalized}` };
  }

  issueOpenWorktreeSession(
    repoPath: string,
    projectId: string,
    number: number,
    title: string
  ): ServerResponse {
    const branch = `issue-${number}`;
    const cleanRoot = repoPath.replace(/\/+$/, "") || "/workspace/nexus";
    const worktreePath = `${cleanRoot}/.nexus-worktrees/${branch}`;
    this.gitCreateWorktree(worktreePath, branch);
    const sessionTitle = `Issue #${number}: ${title}`;
    const created = this.createSession(projectId, sessionTitle, worktreePath, branch);
    const sid = created.kind === "session_created" ? created.summary.session_id : `ses_issue_${number}`;
    this.previewIssues = this.previewIssues.map((iss) =>
      iss.number === number ? { ...iss, linked_session_id: sid } : iss
    );
    const info: IssueWorktreeSessionInfo = {
      issue_number: number,
      branch,
      worktree_path: worktreePath,
      session_id: sid,
      project_id: projectId,
      title: sessionTitle,
    };
    return { kind: "issue_worktree_session_result", info };
  }

  usageLeaderboard(days?: number | null): ServerResponse {
    const windowDays = days && days > 0 ? days : 30;
    const rows: ProjectUsageRow[] = this.projects.map((proj) => {
      const projSessions = this.sessions.filter((s) => s.project_id === proj.project_id);
      let inputTokens = 0;
      let outputTokens = 0;
      let cacheReadTokens = 0;
      let cacheCreateTokens = 0;
      let costUsd = 0;
      const byModel: Record<string, number> = {};
      for (const s of projSessions) {
        const c = this.sessionCostBySession.get(s.session_id);
        if (!c) continue;
        inputTokens += c.total_input_tokens;
        outputTokens += c.total_output_tokens;
        cacheReadTokens += c.total_cache_read_tokens;
        cacheCreateTokens += c.total_cache_creation_tokens;
        costUsd += c.estimated_cost_usd;
        for (const [m, tok] of Object.entries(c.by_model_tokens)) {
          byModel[m] = (byModel[m] ?? 0) + tok;
        }
      }
      const denom = inputTokens + cacheReadTokens;
      const cacheHitPct = denom > 0 ? Math.min(100, Math.max(0, (cacheReadTokens / denom) * 100)) : 0;
      const topModel =
        Object.entries(byModel).sort((a, b) => b[1] - a[1])[0]?.[0] ??
        (this.configState["routing.session_primary"] as string | undefined) ??
        null;
      return {
        project_id: proj.project_id,
        project_name: proj.name,
        workspace_path: proj.root_path,
        session_count: projSessions.length,
        input_tokens: inputTokens,
        output_tokens: outputTokens,
        cache_read_tokens: cacheReadTokens,
        cache_creation_tokens: cacheCreateTokens,
        cache_hit_pct: cacheHitPct,
        estimated_cost_usd: costUsd,
        estimated_cache_savings_usd: Number(((cacheReadTokens / 1_000_000) * 1.8).toFixed(4)),
        top_model: topModel,
        by_model_tokens: byModel,
      };
    });
    rows.sort((a, b) => b.estimated_cost_usd - a.estimated_cost_usd);
    const totalIn = rows.reduce((acc, r) => acc + r.input_tokens, 0);
    const totalOut = rows.reduce((acc, r) => acc + r.output_tokens, 0);
    const totalCacheRead = rows.reduce((acc, r) => acc + r.cache_read_tokens, 0);
    const totalCacheCreate = rows.reduce((acc, r) => acc + r.cache_creation_tokens, 0);
    const totalCost = rows.reduce((acc, r) => acc + r.estimated_cost_usd, 0);
    const totalSavings = rows.reduce((acc, r) => acc + r.estimated_cache_savings_usd, 0);
    const globalDenom = totalIn + totalCacheRead;
    const globalHit =
      globalDenom > 0 ? Math.min(100, Math.max(0, (totalCacheRead / globalDenom) * 100)) : 0;
    const today = new Date().toISOString().slice(0, 10);
    const dailyTrend: ProtocolUsageDailyPoint[] =
      totalIn + totalOut + totalCacheRead > 0
        ? [
            {
              date: today,
              input_tokens: totalIn,
              output_tokens: totalOut,
              cache_read_tokens: totalCacheRead,
              total_tokens: totalIn + totalOut + totalCacheRead,
              estimated_cost_usd: totalCost,
            },
          ]
        : [];
    const leaderboard: UsageLeaderboardSnapshot = {
      window_days: windowDays,
      total_sessions: this.sessions.length,
      total_input_tokens: totalIn,
      total_output_tokens: totalOut,
      total_cache_read_tokens: totalCacheRead,
      total_cache_creation_tokens: totalCacheCreate,
      cache_hit_pct: globalHit,
      estimated_cost_usd: totalCost,
      estimated_cache_savings_usd: totalSavings,
      projects: rows,
      daily_trend: dailyTrend,
    };
    return { kind: "usage_leaderboard_result", leaderboard };
  }

  upsertIcon(toolName: string, icon: ToolIconSpec): void {
    this.toolIcons.set(toolName, structuredClone(icon));
  }

  seedGitChangedFiles(files: { path: string; status: string; staged: boolean }[]): void {
    this.gitChangedFiles = structuredClone(files);
  }

  listIcons(): [string, ToolIconSpec][] {
    return [...this.toolIcons.entries()].map(([name, icon]) => [name, structuredClone(icon)]);
  }

  resolveToolIcon(
    toolName: string,
    argumentsPreview?: string | null,
    outputPreview?: string | null
  ): ToolIconRuntimeMeta {
    return resolveToolIconFallback(toolName, argumentsPreview, outputPreview);
  }

  readWorkspaceFilePreview(
    workspaceRoot: string,
    relPath: string,
    maxBytes?: number | null
  ): ServerResponse {
    return readWorkspaceFilePreviewFallback(workspaceRoot, relPath, maxBytes);
  }

  collectDiagnostics(clientContext?: string, recentClientErrors?: string[]): ServerResponse {
    const githubRepo = normalizeRepoSlug(
      typeof this.configState["feedback.github_repo"] === "string"
        ? this.configState["feedback.github_repo"]
        : DEFAULT_GITHUB_REPO_SLUG
    );
    const autoPromptOnCrash =
      typeof this.configState["feedback.auto_prompt_on_crash"] === "boolean"
        ? this.configState["feedback.auto_prompt_on_crash"]
        : true;
    const recentErrors = (recentClientErrors ?? [])
      .map((item) => sanitizeDiagnosticText(String(item)).trim())
      .filter(Boolean)
      .slice(-30);
    const cleanContext = clientContext ? sanitizeDiagnosticText(clientContext).trim() : "";
    const baseMarkdown = buildClientFallbackDiagnosticsMarkdown({
      appVersion: "0.2.7",
      daemonVersion: "0.2.7",
      transportMode: "loopback_wire",
      daemonBootId: this.daemonBootId,
      repoSlug: githubRepo,
      recentErrors,
    });
    const markdownSummary = cleanContext
      ? `${baseMarkdown}\n\n- **Client Context**: \`${cleanContext}\``
      : baseMarkdown;
    const bundle: DiagnosticBundle = {
      app_version: "0.2.7",
      daemon_version: "0.2.7",
      protocol_version: "1",
      os: "macos",
      arch: "aarch64",
      daemon_boot_id: this.daemonBootId,
      active_sessions: this.sessions.length,
      pending_restart_keys: Array.from(this.pendingRestartKeys),
      github_repo: githubRepo,
      auto_prompt_on_crash: autoPromptOnCrash,
      recent_errors: recentErrors,
      generated_at_ms: Date.now(),
      markdown_summary: sanitizeDiagnosticText(markdownSummary),
    };
    return { kind: "diagnostic_bundle_result", bundle };
  }

  submitFeedbackIssue(payload: {
    title: string;
    body: string;
    category: string;
    repoSlug?: string;
    includeDiagnostics?: boolean;
    recentClientErrors?: string[];
    dryRun?: boolean;
  }): ServerResponse {
    const repoSlug = normalizeRepoSlug(
      payload.repoSlug ||
        (typeof this.configState["feedback.github_repo"] === "string"
          ? this.configState["feedback.github_repo"]
          : DEFAULT_GITHUB_REPO_SLUG)
    );
    const category = (payload.category || "bug").trim().toLowerCase() || "bug";
    const cleanTitle = sanitizeDiagnosticText(payload.title || "Nexus Desktop Feedback").trim();
    const cleanBody = sanitizeDiagnosticText(payload.body || "").trim();
    const includeDiagnostics = payload.includeDiagnostics !== false;

    let redactedBody = cleanBody;
    if (includeDiagnostics && !cleanBody.includes("### Nexus Desktop Diagnostics")) {
      const diagResp = this.collectDiagnostics("feedback-submit", payload.recentClientErrors);
      if (diagResp.kind === "diagnostic_bundle_result") {
        redactedBody = [cleanBody, "---", diagResp.bundle.markdown_summary]
          .filter(Boolean)
          .join("\n\n");
      }
    }
    redactedBody = sanitizeDiagnosticText(redactedBody);

    const labels =
      category === "crash"
        ? ["bug", "crash"]
        : category === "feature"
          ? ["enhancement"]
          : category === "performance"
            ? ["performance"]
            : ["bug"];
    const fallbackUrl = buildPrefilledGitHubIssueUrl({
      repoSlug,
      title: cleanTitle,
      body: redactedBody,
      labels,
    });
    const isDryRun = Boolean(payload.dryRun);
    const result: FeedbackIssueResult = {
      submitted: false,
      method: isDryRun ? "dry_run" : "browser_fallback",
      repo_slug: repoSlug,
      issue_url: "",
      issue_number: null,
      fallback_url: fallbackUrl,
      redacted_body: redactedBody,
      message: isDryRun
        ? "Dry-run verified: diagnostics sanitized and prefilled GitHub Issue URL generated."
        : "Browser preview fallback active: open the prefilled GitHub Issue link in your browser to submit.",
    };
    return { kind: "feedback_issue_submitted", result };
  }
}

function inferPreviewLanguageClient(relPath: string): string {
  const lower = relPath.toLowerCase();
  const base = lower.split("/").pop() ?? "";
  if (base === "dockerfile" || base.startsWith("dockerfile.") || base === "makefile") {
    return "bash";
  }
  const ext = base.includes(".") ? base.split(".").pop() ?? "" : "";
  switch (ext) {
    case "rs":
      return "rust";
    case "ts":
    case "tsx":
    case "mts":
    case "cts":
    case "js":
    case "jsx":
    case "mjs":
    case "cjs":
      return "typescript";
    case "py":
    case "pyi":
      return "python";
    case "json":
    case "jsonc":
    case "jsonl":
      return "json";
    case "md":
    case "mdx":
    case "markdown":
      return "markdown";
    case "css":
    case "scss":
    case "less":
      return "css";
    case "sh":
    case "bash":
    case "zsh":
    case "fish":
      return "bash";
    case "yml":
    case "yaml":
      return "yaml";
    case "toml":
      return "toml";
    default:
      return "text";
  }
}

function isSensitivePreviewPathClient(relPath: string): boolean {
  const segments = relPath.replace(/\\/g, "/").split("/");
  for (const seg of segments) {
    const low = seg.trim().toLowerCase();
    if (!low) continue;
    if (
      low === ".env" ||
      low.startsWith(".env.") ||
      low === ".ssh" ||
      low === ".aws" ||
      low === ".gnupg" ||
      low === ".netrc" ||
      low === ".npmrc" ||
      low === ".pypirc" ||
      low === ".git-credentials" ||
      low === "id_rsa" ||
      low.startsWith("id_rsa.") ||
      low === "id_ed25519" ||
      low.startsWith("id_ed25519.") ||
      low === "credentials.json" ||
      low === "secrets.json" ||
      low === "secrets.toml" ||
      low === "secrets.yaml" ||
      low === "secrets.yml" ||
      low === "vault.enc" ||
      low.endsWith(".pem") ||
      low.endsWith(".key") ||
      low.endsWith(".p12") ||
      low.endsWith(".pfx") ||
      low.endsWith(".jks")
    ) {
      return true;
    }
  }
  return false;
}

const PREVIEW_FILE_FIXTURES: Record<string, string> = {
  "README.md": [
    "# Nexus AI Harness",
    "",
    "Local-first multi-surface AI workbench (`nexusd` + `nexus-cli` + macOS `Nexus.app`).",
    "",
    "## Highlights",
    "- 9-byte multiplexed UDS wire protocol (`ControlRpc` / `SemanticEvent` / `TokenDelta` / `PtyStream`)",
    "- Optimistic-CAS 2PC workspace edits with instant rollback",
    "- Native Computer Use (RWI) with L2 self-tamper lock",
  ].join("\n"),
  "Cargo.toml": [
    "[workspace]",
    'resolver = "2"',
    "members = [",
    '  "crates/nexus-types",',
    '  "crates/nexus-protocol",',
    '  "crates/nexus-session",',
    '  "crates/nexusd",',
    '  "crates/nexus-cli",',
    "]",
  ].join("\n"),
  "apps/desktop/src/App.tsx": [
    'import React, { useEffect, useState } from "react";',
    'import { nexusBridge } from "./lib/tauriBridge";',
    "",
    "export const App: React.FC = () => {",
    "  // Thin React 19 view wired to nexusd over Tauri IPC + 9-byte UDS stream",
    '  return <div className="nx-app-shell" />;',
    "};",
  ].join("\n"),
  "crates/nexus-protocol/src/lib.rs": [
    "//! 9-byte binary multiplexed UDS framing and RPC protocol.",
    "pub const FRAME_HEADER_LEN: usize = 9;",
    "pub const MAX_FRAME_PAYLOAD_LEN: usize = 16 * 1024 * 1024;",
  ].join("\n"),
  "crates/nexus-types/src/lib.rs": [
    "//! Frozen canonical domain types shared across nexusd, CLI, and macOS Desktop.",
    'pub const APP_NAMESPACE: &str = "dev.nexus.harness";',
    "pub const PROTOCOL_VERSION: u32 = 1;",
  ].join("\n"),
};

function readWorkspaceFilePreviewFallback(
  _workspaceRoot: string,
  relPath: string,
  maxBytes?: number | null
): ServerResponse {
  const trimmed = relPath.trim().replace(/\\/g, "/");
  if (!trimmed || trimmed.includes("\0")) {
    return {
      kind: "error",
      code: "ERR_INVALID_PREVIEW_PATH",
      message: "rel_path must be a non-empty workspace-relative path",
    };
  }
  if (trimmed.startsWith("/") || trimmed.split("/").some((seg) => seg === "..")) {
    return {
      kind: "error",
      code: "ERR_WORKSPACE_ESCAPE",
      message: `path escapes workspace boundary: ${trimmed}`,
    };
  }
  if (isSensitivePreviewPathClient(trimmed)) {
    return {
      kind: "error",
      code: "ERR_L2_SENSITIVE_FILE_BLOCKED",
      message: `read-only preview blocked for L2 sensitive file: ${trimmed}`,
    };
  }
  const normalized = trimmed.replace(/^\.\//, "");
  const language = inferPreviewLanguageClient(normalized);
  const fullContent =
    PREVIEW_FILE_FIXTURES[normalized] ??
    [
      `// Read-only preview fixture for ${normalized}`,
      `// Language: ${language}`,
      "// Connect to live nexusd to inspect full on-disk workspace contents.",
    ].join("\n");
  const cap = Math.min(Math.max(maxBytes ?? 256 * 1024, 1024), 512 * 1024);
  const truncated = fullContent.length > cap;
  const content = truncated ? fullContent.slice(0, cap) : fullContent;
  const total_lines = fullContent ? fullContent.split(/\r?\n/).length : 0;
  return {
    kind: "workspace_file_preview",
    path: normalized,
    language,
    content,
    total_lines,
    truncated,
  };
}

function buildInlineSvgBadge(code: string, bg: string, fg: string): string {
  const safe = code.replace(/[^A-Za-z0-9]/g, "").slice(0, 2).toUpperCase() || "NX";
  const svg = `<svg xmlns="http://www.w3.org/2000/svg" width="32" height="32" viewBox="0 0 32 32"><rect width="32" height="32" rx="8" fill="${bg}"/><text x="16" y="21" text-anchor="middle" font-family="-apple-system,BlinkMacSystemFont,sans-serif" font-size="12" font-weight="700" fill="${fg}">${safe}</text></svg>`;
  return `data:image/svg+xml;utf8,${encodeURIComponent(svg)}`;
}

export function resolveToolIconFallback(
  toolName: string,
  argumentsPreview?: string | null,
  outputPreview?: string | null
): ToolIconRuntimeMeta {
  const trimmed = toolName.trim();
  const lower = trimmed.toLowerCase();

  if (
    lower.startsWith("computer.") ||
    lower.startsWith("computer_") ||
    lower.startsWith("browser.") ||
    lower.startsWith("browser_") ||
    lower.startsWith("rwi_") ||
    lower.includes("nexus-computer-use") ||
    lower.includes("real_world_interaction")
  ) {
    const combined = `${argumentsPreview ?? ""} ${outputPreview ?? ""}`.toLowerCase();
    const knownApps: ReadonlyArray<[string, string, string, string, string, string]> = [
      ["safari", "Safari", "SF", "#0284c7", "#ffffff", "globe"],
      ["google chrome", "Google Chrome", "CH", "#2563eb", "#ffffff", "globe"],
      ["chrome", "Google Chrome", "CH", "#2563eb", "#ffffff", "globe"],
      ["arc", "Arc", "AR", "#4f46e5", "#ffffff", "globe"],
      ["finder", "Finder", "FN", "#0ea5e9", "#ffffff", "folder"],
      ["xcode", "Xcode", "XC", "#1d4ed8", "#ffffff", "hammer"],
      ["iterm", "iTerm2", "TM", "#18181b", "#4ade80", "terminal"],
      ["terminal", "Terminal", "TM", "#18181b", "#4ade80", "terminal"],
      ["slack", "Slack", "SL", "#7c3aed", "#ffffff", "message-square"],
      ["wechat", "WeChat", "WX", "#16a34a", "#ffffff", "message-circle"],
      ["figma", "Figma", "FG", "#ec4899", "#ffffff", "pen-tool"],
      ["linear", "Linear", "LN", "#4338ca", "#ffffff", "layers"],
      ["cursor", "Cursor", "VS", "#0284c7", "#ffffff", "code-2"],
    ];
    const hit = knownApps.find(([needle]) => combined.includes(needle));
    if (hit) {
      const [, label, code, bg, fg, semantic] = hit;
      return {
        tool_name: trimmed,
        source: "rwi_dynamic_app",
        icon_url: buildInlineSvgBadge(code, bg, fg),
        semantic_icon: semantic,
        target_label: label,
        accent_color: bg,
      };
    }
    return {
      tool_name: trimmed,
      source: "rwi_dynamic_app",
      icon_url: null,
      semantic_icon: lower.includes("browser") ? "globe" : "monitor",
      target_label: "macOS Desktop",
      accent_color: "#38bdf8",
    };
  }

  if (lower.startsWith("skill:") || lower.startsWith("skill__") || lower === "invoke_skill") {
    return {
      tool_name: trimmed,
      source: "skill_metadata",
      icon_url: null,
      semantic_icon: "sparkles",
      target_label: trimmed.replace(/^skill[:_]+/i, "") || "skill",
      accent_color: "#a78bfa",
    };
  }

  if (
    lower.startsWith("mcp__") ||
    (lower.startsWith("mcp_") && trimmed.slice(4).includes("_")) ||
    trimmed.includes("__")
  ) {
    let server = "mcp";
    if (lower.startsWith("mcp__")) {
      server = trimmed.slice(5).split("__")[0] || "mcp";
    } else if (lower.startsWith("mcp_") && trimmed.slice(4).includes("_")) {
      server = trimmed.slice(4).split("_")[0] || "mcp";
    } else {
      server = trimmed.split("__")[0] || "mcp";
    }
    const semantic = server.includes("rag")
      ? "database"
      : server.includes("web")
        ? "globe"
        : server.includes("fs")
          ? "file-code"
          : server.includes("pty")
            ? "terminal"
            : "plug";
    return {
      tool_name: trimmed,
      source: "mcp_service",
      icon_url: null,
      semantic_icon: semantic,
      target_label: server,
      accent_color: "#2dd4bf",
    };
  }

  const bare = lower.split("__").pop() ?? lower;
  let semantic = "wrench";
  let accent = "#94a3b8";
  if (bare === "fs_read" || bare === "fs_write" || bare === "fs_edit_cas") {
    semantic = "file-code";
    accent = "#60a5fa";
  } else if (bare === "grep" || bare === "glob") {
    semantic = "search";
    accent = "#34d399";
  } else if (bare.startsWith("pty_")) {
    semantic = "terminal";
    accent = "#f59e0b";
  } else if (bare === "web_search" || bare === "web_fetch") {
    semantic = "globe";
    accent = "#38bdf8";
  } else if (bare.startsWith("rag_")) {
    semantic = "database";
    accent = "#c084fc";
  } else if (bare === "dispatch_subagent") {
    semantic = "git-branch";
    accent = "#f472b6";
  } else if (bare === "ask_user_question") {
    semantic = "help-circle";
    accent = "#fbbf24";
  }

  return {
    tool_name: trimmed,
    source: "builtin_semantic",
    icon_url: null,
    semantic_icon: semantic,
    target_label: null,
    accent_color: accent,
  };
}

let previewFallback = new BrowserPreviewFallbackDaemon();
let previewGlobalShortcutEnabled = false;

export function __resetPreviewFallbackForTests(): void {
  previewFallback = new BrowserPreviewFallbackDaemon();
  previewGlobalShortcutEnabled = false;
}

export function __seedPreviewGitChangedFilesForTests(
  files: { path: string; status: string; staged: boolean }[]
): void {
  previewFallback.seedGitChangedFiles(files);
}

export const nexusBridge = {
  async getBootstrap(): Promise<ShellBootstrapInfo> {
    if (isTauriRuntime()) {
      return invoke<ShellBootstrapInfo>("get_shell_bootstrap");
    }
    return {
      protocolVersion: 1,
      transportMode: "loopback_wire",
      socketPath: "~/Library/Application Support/dev.nexus.harness/run/nexusd-ui.sock",
      daemonBootId: "loopback_preview_01JNXS",
      e2eModeActive: false,
      windowTitle: "Nexus",
      biometrics: {
        biometricsAvailable: false,
        deviceOwnerAuthAvailable: true,
        devFallbackPermitted: true,
        detail: "Preview fallback mode (Touch ID active in Nexus.app)",
      },
    };
  },

  async setNativeWindowAppearance(mode: "auto" | "dark" | "light"): Promise<string> {
    if (isTauriRuntime()) {
      return invoke<string>("set_native_window_appearance", { mode });
    }
    return mode;
  },

  async listenNativeThemeChange(onTheme: (theme: "dark" | "light") => void): Promise<() => void> {
    if (isTauriRuntime()) {
      try {
        const win = getCurrentWindow();
        const unlisten = await win.onThemeChanged(({ payload }) => {
          onTheme(payload === "light" ? "light" : "dark");
        });
        return unlisten;
      } catch {
        return () => {};
      }
    }
    return () => {};
  },

  async subscribeWireFrames(onFrame: (frame: DecodedWireFrame) => void): Promise<() => void> {
    const decoder = new WireFrameStreamDecoder();
    if (isTauriRuntime()) {
      let active = true;
      const channel = new Channel<ArrayBuffer>();
      channel.onmessage = (rawBuffer) => {
        if (!active) return;
        try {
          for (const decoded of decoder.push(rawBuffer)) {
            onFrame(decoded);
          }
        } catch {
          // Guard stream callback against corrupt wire bytes
        }
      };
      await invoke("subscribe_wire_stream", { onFrame: channel });
      return () => {
        active = false;
      };
    }

    return previewFallback.subscribe((rawBytes) => {
      try {
        for (const decoded of decoder.push(rawBytes)) {
          onFrame(decoded);
        }
      } catch {
        // Ignore malformed preview frame
      }
    });
  },

  async listenSemanticEvents(onEvent: (ev: SemanticEvent) => void): Promise<() => void> {
    if (isTauriRuntime()) {
      try {
        const unlisten = await getCurrentWindow().listen<SemanticEvent>(
          "nexus://semantic-event",
          (ev) => {
            onEvent(ev.payload);
          }
        );
        return unlisten;
      } catch {
        return () => {};
      }
    }
    return () => {};
  },

  async listenGlobalShortcuts(onAction: (action: string) => void): Promise<() => void> {
    if (isTauriRuntime()) {
      const unlisten = await getCurrentWindow().listen<string>("nx://shortcut", (ev) => {
        onAction(ev.payload);
      });
      return unlisten;
    }
    return () => {};
  },

  async getGlobalShortcutEnabled(): Promise<boolean> {
    if (isTauriRuntime()) {
      return invoke<boolean>("get_global_shortcut_enabled");
    }
    return previewGlobalShortcutEnabled;
  },

  async setGlobalShortcutEnabled(enabled: boolean): Promise<boolean> {
    if (isTauriRuntime()) {
      return invoke<boolean>("set_global_shortcut_enabled", { enabled });
    }
    previewGlobalShortcutEnabled = Boolean(enabled);
    return previewGlobalShortcutEnabled;
  },

  // --- Projects / Sections / Sessions / Forks ---
  async listProjects(): Promise<ServerResponse> {
    if (isTauriRuntime()) return invoke<ServerResponse>("list_projects");
    return previewFallback.listProjects();
  },

  async registerProject(name: string, rootPath: string): Promise<ServerResponse> {
    if (isTauriRuntime()) return invoke<ServerResponse>("register_project", { name, rootPath });
    return previewFallback.registerProject(name, rootPath);
  },

  async initWorkspaceProject(params: {
    kind: ProjectInitKind;
    name: string;
    localPath: string;
    remoteUrl?: string | null;
    defaultBranch?: string | null;
    worktreeByDefault?: boolean;
    initScript?: string | null;
  }): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_init_workspace_project", {
        kind: params.kind,
        name: params.name,
        localPath: params.localPath,
        remoteUrl: params.remoteUrl ?? null,
        defaultBranch: params.defaultBranch ?? null,
        worktreeByDefault: params.worktreeByDefault ?? false,
        initScript: params.initScript ?? null,
      });
    }
    return previewFallback.initWorkspaceProject(params);
  },

  async listSections(projectId?: string): Promise<ServerResponse> {
    if (isTauriRuntime()) return invoke<ServerResponse>("list_sections", { projectId: projectId ?? null });
    return previewFallback.listSections(projectId);
  },

  async upsertSection(
    sectionId: string | null,
    projectId: string,
    name: string,
    sortOrder: number,
    collapsed: boolean
  ): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("upsert_section", {
        sectionId,
        projectId,
        name,
        sortOrder,
        collapsed,
      });
    }
    return previewFallback.upsertSection(sectionId, projectId, name, sortOrder, collapsed);
  },

  async listSessionMeta(projectId?: string): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("list_session_meta", { projectId: projectId ?? null });
    }
    return previewFallback.listSessionMeta(projectId);
  },

  async moveSessionToSection(
    sessionId: string,
    sectionId: string | null,
    pinned?: boolean | null,
    targetProjectId?: string | null
  ): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("move_session_to_section", {
        sessionId,
        sectionId,
        pinned: pinned ?? null,
        targetProjectId: targetProjectId ?? null,
      });
    }
    return previewFallback.moveSessionToSection(sessionId, sectionId, pinned, targetProjectId);
  },

  async moveSession(
    sessionId: string,
    opts: { targetProjectId?: string; sectionId?: string | null; pinned?: boolean }
  ): Promise<ServerResponse> {
    return this.moveSessionToSection(
      sessionId,
      opts.sectionId ?? null,
      opts.pinned ?? null,
      opts.targetProjectId ?? null
    );
  },

  async deleteSession(sessionId: string): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_delete_session", { sessionId });
    }
    return previewFallback.deleteSession(sessionId);
  },

  async archiveSession(sessionId: string, archived: boolean): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_archive_session", { sessionId, archived });
    }
    return previewFallback.archiveSession(sessionId, archived);
  },

  async forkSession(
    parentSessionId: string,
    atLedgerSeq?: number | null,
    title?: string | null,
    opts?: { targetProjectId?: string; targetSectionId?: string | null }
  ): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("fork_session", {
        parentSessionId,
        atLedgerSeq: atLedgerSeq ?? null,
        title: title ?? null,
        targetProjectId: opts?.targetProjectId ?? null,
        targetSectionId: opts?.targetSectionId ?? null,
      });
    }
    return previewFallback.forkSession(parentSessionId, atLedgerSeq, title, opts);
  },

  async gitStatus(workspaceRoot: string): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_git_status", { workspaceRoot });
    }
    return previewFallback.gitStatus(workspaceRoot);
  },

  async gitCheckoutBranch(
    workspaceRoot: string,
    branch: string,
    create = false
  ): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_git_checkout_branch", { workspaceRoot, branch, create });
    }
    return previewFallback.gitCheckoutBranch(branch, create);
  },

  async gitCreateWorktree(
    workspaceRoot: string,
    worktreePath: string,
    branch: string,
    baseRef?: string
  ): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_git_create_worktree", {
        workspaceRoot,
        worktreePath,
        branch,
        baseRef: baseRef ?? null,
      });
    }
    return previewFallback.gitCreateWorktree(worktreePath, branch);
  },

  async gitRemoveWorktree(
    workspaceRoot: string,
    worktreePath: string,
    force = false
  ): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_git_remove_worktree", {
        workspaceRoot,
        worktreePath,
        force,
      });
    }
    return previewFallback.gitRemoveWorktree(worktreePath);
  },

  async gitStageAndCommit(
    workspaceRoot: string,
    paths: string[],
    message: string
  ): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_git_stage_and_commit", {
        workspaceRoot,
        paths,
        message,
      });
    }
    return previewFallback.gitStageAndCommit(paths, message);
  },

  async listSessions(): Promise<ServerResponse> {
    if (isTauriRuntime()) return invoke<ServerResponse>("rpc_list_sessions");
    return previewFallback.listSessions();
  },

  async createSession(
    projectId: string,
    title: string,
    workspaceRoot?: string | null,
    branch?: string | null
  ): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_create_session", {
        projectId,
        title,
        workspaceRoot: workspaceRoot ?? null,
      });
    }
    return previewFallback.createSession(projectId, title, workspaceRoot, branch);
  },

  async attachSession(
    sessionId: string,
    lastLedgerSeq: number,
    lastStreamSeq: number
  ): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_attach_session", {
        sessionId,
        lastLedgerSeq,
        lastStreamSeq,
      });
    }
    return previewFallback.attachSession(sessionId);
  },

  async getSessionTimelineMeta(
    sessionId: string,
    afterLedgerSeq = 0
  ): Promise<Extract<ServerResponse, { kind: "session_timeline_meta" }> | null> {
    if (!sessionId) return null;
    if (isTauriRuntime()) {
      try {
        const resp = await invoke<ServerResponse>("rpc_get_session_timeline_meta", {
          sessionId,
          afterLedgerSeq,
        });
        return resp?.kind === "session_timeline_meta" ? resp : null;
      } catch {
        return null;
      }
    }
    const resp = previewFallback.getSessionTimelineMeta(sessionId, afterLedgerSeq);
    return resp.kind === "session_timeline_meta" ? resp : null;
  },

  async submitPrompt(
    sessionId: string,
    expectedStateRev: number,
    prompt: string
  ): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_submit_prompt", {
        sessionId,
        expectedStateRev,
        prompt,
      });
    }
    return previewFallback.submitPrompt(sessionId, expectedStateRev, prompt);
  },

  async applyDiffHunkDecision(decision: ApplyDiffHunkDecision): Promise<ServerResponse> {
    if (isTauriRuntime()) return invoke("rpc_apply_diff_hunk_decision", { decision });
    return { kind: "diff_hunk_decision_applied", persisted: decision.persist_to_disk } as ServerResponse;
  },

  async spawnSessionPty(sessionId: string): Promise<ServerResponse> {
    if (isTauriRuntime()) return invoke("spawn_session_pty", { sessionId });
    return previewFallback.spawnPty(sessionId);
  },

  async closeSessionPty(sessionId: string, ptyId: number): Promise<ServerResponse> {
    if (isTauriRuntime()) return invoke("close_session_pty", { sessionId, ptyId });
    return { kind: "command_applied", command_id: `pty_close_${ptyId}`, new_state_rev: 0 } as ServerResponse;
  },

  async writeSessionPtyStdin(sessionId: string, ptyId: number, data: string): Promise<void> {
    if (isTauriRuntime()) {
      await invoke("write_session_pty_stdin", { sessionId, ptyId, data });
      return;
    }
    previewFallback.writePty(data, ptyId);
  },

  async listModelCapabilities(): Promise<ModelOptionSchema[]> {
    if (isTauriRuntime()) {
      const response = await invoke<ServerResponse>("list_model_capabilities");
      return response.kind === "model_capabilities" ? response.items : [];
    }
    return [
      { model_id: "auto/deepseek-v4-pro", provider: "Magpie", context_window: 128000, max_output_tokens: 8192, reasoning_efforts: ["low", "medium", "high"], service_tiers: ["default", "priority"], verbosities: ["low", "medium", "high"], supports_thinking_budget: true, supports_vision: true, supports_pdf: true, supports_prompt_caching: true },
      { model_id: "auto/deepseek-v4.1-flash", provider: "Magpie", context_window: 128000, max_output_tokens: 8192, reasoning_efforts: ["low", "medium", "high"], service_tiers: ["default", "priority"], verbosities: ["low", "medium", "high"], supports_thinking_budget: true, supports_vision: true, supports_pdf: true, supports_prompt_caching: true },
      { model_id: "group/chatgpt-auto", provider: "OpenAI", context_window: 200000, max_output_tokens: 16384, reasoning_efforts: ["low", "medium", "high"], service_tiers: ["default", "priority"], verbosities: ["low", "medium", "high"], supports_thinking_budget: true, supports_vision: true, supports_pdf: true, supports_prompt_caching: true },
      { model_id: "codex/gpt-6-luna", provider: "OpenAI", context_window: 200000, max_output_tokens: 16384, reasoning_efforts: ["low", "medium", "high"], service_tiers: ["default", "priority"], verbosities: ["low", "medium", "high"], supports_thinking_budget: true, supports_vision: true, supports_pdf: true, supports_prompt_caching: true },
    ];
  },

  async listAvailableModels(forceRefresh = false): Promise<{
    items: ModelOptionSchema[];
    source: "live" | "fallback";
    gatewayUrl?: string | null;
    etag?: string | null;
    fetchedAtMs: number;
  }> {
    const fallback = MODEL_OPTIONS.map((opt) => ({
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
      supports_vision: false,
      supports_pdf: false,
      supports_prompt_caching: false,
      catalog_source: "fallback" as const,
    }));
    if (!isTauriRuntime()) {
      return { items: fallback, source: "fallback", fetchedAtMs: Date.now() };
    }
    try {
      const response = await invoke<ServerResponse>("list_available_models", {
        forceRefresh,
      });
      if (response.kind === "available_models") {
        return {
          items: response.items,
          source: response.source === "live" ? "live" : "fallback",
          gatewayUrl: response.gateway_url,
          etag: response.etag,
          fetchedAtMs: response.fetched_at_ms,
        };
      }
      const legacyItems = response.kind === "model_capabilities" ? response.items : await this.listModelCapabilities();
      return { items: legacyItems, source: "fallback", fetchedAtMs: Date.now() };
    } catch {
      return { items: fallback, source: "fallback", fetchedAtMs: Date.now() };
    }
  },

  async setSessionModelOptions(sessionId: string, options: ModelRuntimeOptions): Promise<ServerResponse> {
    if (isTauriRuntime()) return invoke("set_session_model_options", { sessionId, options });
    return { kind: "session_model_options_set", session_id: sessionId } as ServerResponse;
  },

  async setOutputDisclosure(level: "compact" | "balanced" | "verbose"): Promise<ServerResponse> {
    if (isTauriRuntime()) return invoke("set_output_disclosure", { level });
    return { kind: "output_disclosure_set", level } as ServerResponse;
  },

  async upsertToolIcon(toolName: string, icon: ToolIconSpec): Promise<ServerResponse> {
    if (isTauriRuntime()) return invoke("upsert_tool_icon", { toolName, icon });
    previewFallback.upsertIcon(toolName, icon);
    return { kind: "tool_icon_upserted", tool_name: toolName } as ServerResponse;
  },

  async listToolIcons(): Promise<[string, ToolIconSpec][]> {
    if (isTauriRuntime()) {
      const response = await invoke<ServerResponse>("list_tool_icons");
      return response.kind === "tool_icon_list" ? response.items : [];
    }
    return previewFallback.listIcons();
  },

  async resolveToolIcon(
    toolName: string,
    options?: {
      argumentsPreview?: string | null;
      outputPreview?: string | null;
      workspaceRoot?: string | null;
    }
  ): Promise<ToolIconRuntimeMeta> {
    if (isTauriRuntime()) {
      try {
        const response = await invoke<ServerResponse>("rpc_resolve_tool_icon", {
          toolName,
          argumentsPreview: options?.argumentsPreview ?? null,
          outputPreview: options?.outputPreview ?? null,
          workspaceRoot: options?.workspaceRoot ?? null,
        });
        if (response.kind === "resolved_tool_icon") {
          return response.meta;
        }
      } catch {
        // Fall through to deterministic client resolution
      }
    }
    return previewFallback.resolveToolIcon(
      toolName,
      options?.argumentsPreview,
      options?.outputPreview
    );
  },

  async readWorkspaceFilePreview(
    workspaceRoot: string,
    relPath: string,
    maxBytes?: number | null
  ): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_read_workspace_file_preview", {
        workspaceRoot,
        relPath,
        maxBytes: maxBytes ?? null,
      });
    }
    return previewFallback.readWorkspaceFilePreview(workspaceRoot, relPath, maxBytes);
  },

  async getPromptXRay(sessionId: string): Promise<ServerResponse> {
    if (isTauriRuntime()) return invoke("get_prompt_x_ray", { sessionId });
    return { kind: "prompt_x_ray", report: { segments: [], truncation_warnings: [] } } as ServerResponse;
  },

  async previewHtmlCard(card: HtmlCardSpec): Promise<ServerResponse> {
    if (isTauriRuntime()) return invoke("preview_html_card", { card });
    return { kind: "html_card_previewed", title: card.title, accepted: true } as ServerResponse;
  },

  async renderHtmlCard(sessionId: string, card: HtmlCardSpec): Promise<ServerResponse> {
    if (isTauriRuntime()) return invoke("render_html_card", { sessionId, card });
    return { kind: "html_card_rendered", title: card.title } as ServerResponse;
  },

  async upsertScheduledTask(task: ScheduledTaskRecord): Promise<ServerResponse> {
    if (isTauriRuntime()) return invoke("upsert_scheduled_task", { task });
    previewFallback.upsertTask(task);
    return { kind: "scheduled_tasks", tasks: previewFallback.listTasks() } as ServerResponse;
  },

  async listScheduledTasks(): Promise<ScheduledTaskRecord[]> {
    if (isTauriRuntime()) {
      const response = await invoke<ServerResponse>("list_scheduled_tasks");
      return response.kind === "scheduled_tasks" ? response.tasks : [];
    }
    return previewFallback.listTasks();
  },

  async deleteScheduledTask(taskId: string): Promise<ServerResponse> {
    if (isTauriRuntime()) return invoke("delete_scheduled_task", { taskId });
    previewFallback.deleteTask(taskId);
    return { kind: "scheduled_task_deleted", task_id: taskId } as ServerResponse;
  },

  async runScheduledTaskNow(taskId: string): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_run_scheduled_task_now", { taskId });
    }
    return previewFallback.runTaskNowEx(taskId);
  },

  async getProjectWorkspaceConfig(projectId: string): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_get_project_workspace_config", { projectId });
    }
    return previewFallback.getProjectWorkspaceConfig(projectId);
  },

  async listScheduledTasksEx(
    projectId?: string | null,
    sessionId?: string | null
  ): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_list_scheduled_tasks_ex", {
        projectId: projectId ?? null,
        sessionId: sessionId ?? null,
      });
    }
    return previewFallback.listTasksEx(projectId, sessionId);
  },

  async upsertScheduledTaskEx(
    task: ScheduledTaskRecord,
    prompt: string,
    projectId?: string | null,
    sessionId?: string | null
  ): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_upsert_scheduled_task_ex", {
        task,
        prompt,
        projectId: projectId ?? null,
        sessionId: sessionId ?? null,
      });
    }
    await this.upsertScheduledTask(task);
    return previewFallback.upsertTaskEx(task, prompt, projectId, sessionId);
  },

  async gitMergeWorktree(
    repoPath: string,
    sourceBranch: string,
    targetBranch: string,
    deleteSourceWorktree = false
  ): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_git_merge_worktree", {
        repoPath,
        sourceBranch,
        targetBranch,
        deleteSourceWorktree,
      });
    }
    return previewFallback.gitMergeWorktree(
      repoPath,
      sourceBranch,
      targetBranch,
      deleteSourceWorktree
    );
  },

  async gitPruneMergedBranches(
    repoPath: string,
    baseBranch?: string | null,
    dryRun = true
  ): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_git_prune_merged_branches", {
        repoPath,
        baseBranch: baseBranch ?? null,
        dryRun,
      });
    }
    return previewFallback.gitPruneMergedBranches(repoPath, baseBranch, dryRun);
  },

  async gitPushBranch(
    repoPath: string,
    branch?: string | null,
    setUpstream = false
  ): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_git_push_branch", {
        repoPath,
        branch: branch ?? null,
        setUpstream,
      });
    }
    return previewFallback.gitPushBranch(repoPath, branch);
  },

  async prList(
    repoPath: string,
    stateFilter?: string | null,
    limit?: number | null
  ): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_pr_list", {
        repoPath,
        stateFilter: stateFilter ?? null,
        limit: limit ?? null,
      });
    }
    return previewFallback.prList(repoPath, stateFilter, limit);
  },

  async prDetail(repoPath: string, number: number): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_pr_detail", { repoPath, number });
    }
    return previewFallback.prDetail(number);
  },

  async prCreate(
    repoPath: string,
    title: string,
    body: string,
    base?: string | null,
    head?: string | null,
    draft = false
  ): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_pr_create", {
        repoPath,
        title,
        body,
        base: base ?? null,
        head: head ?? null,
        draft,
      });
    }
    return previewFallback.prCreate(repoPath, title, body, base, head, draft);
  },

  async prComment(repoPath: string, number: number, body: string): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_pr_comment", { repoPath, number, body });
    }
    return previewFallback.prComment(number, body);
  },

  async prLinkSession(
    sessionId: string,
    repoPath: string,
    prNumber: number,
    prUrl: string,
    prTitle: string
  ): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_pr_link_session", {
        sessionId,
        repoPath,
        prNumber,
        prUrl,
        prTitle,
      });
    }
    return previewFallback.prLinkSession(sessionId, prNumber);
  },

  async prCheckoutWorktree(
    repoPath: string,
    number: number,
    projectId?: string | null
  ): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_pr_checkout_worktree", {
        repoPath,
        number,
        projectId: projectId ?? null,
      });
    }
    return previewFallback.prCheckoutWorktree(repoPath, number, projectId);
  },

  async issueList(
    repoPath: string,
    stateFilter?: string | null,
    query?: string | null,
    limit?: number | null
  ): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_issue_list", {
        repoPath,
        stateFilter: stateFilter ?? null,
        query: query ?? null,
        limit: limit ?? null,
      });
    }
    return previewFallback.issueList(repoPath, stateFilter, query, limit);
  },

  async issueCreate(
    repoPath: string,
    title: string,
    body: string,
    labels: string[] = []
  ): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_issue_create", {
        repoPath,
        title,
        body,
        labels,
      });
    }
    return previewFallback.issueCreate(repoPath, title, body, labels);
  },

  async issueComment(repoPath: string, number: number, body: string): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_issue_comment", { repoPath, number, body });
    }
    return previewFallback.issueComment(number);
  },

  async issueSetState(
    repoPath: string,
    number: number,
    targetState: string
  ): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_issue_set_state", { repoPath, number, targetState });
    }
    return previewFallback.issueSetState(number, targetState);
  },

  async issueOpenWorktreeSession(
    repoPath: string,
    projectId: string,
    number: number,
    title: string,
    body?: string | null
  ): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_issue_open_worktree_session", {
        repoPath,
        projectId,
        number,
        title,
        body: body ?? null,
      });
    }
    return previewFallback.issueOpenWorktreeSession(repoPath, projectId, number, title);
  },

  async usageLeaderboard(days?: number | null): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_usage_leaderboard", { days: days ?? null });
    }
    return previewFallback.usageLeaderboard(days);
  },

  async searchPublicMarketplace(query: string): Promise<ServerResponse> {
    if (isTauriRuntime()) return invoke("search_public_marketplace", { query: { query, limit: 30 } });
    return { kind: "marketplace_search_results", package_ids: [] } as ServerResponse;
  },

  async installMarketplacePackage(packageId: string, localSourcePath?: string): Promise<ServerResponse> {
    if (isTauriRuntime()) return invoke("install_marketplace_package", { packageId, localSourcePath: localSourcePath ?? null });
    return { kind: "marketplace_package_installed", package_id: packageId, installed: true, audit: {
      passed: true,
      risk_score: 0,
      findings: [],
      unicode_tag_injection_stripped: false,
      sha256: computeShortFingerprint(packageId),
    } };
  },

  async uninstallMarketplacePackage(packageId: string): Promise<ServerResponse> {
    if (isTauriRuntime()) return invoke("uninstall_marketplace_package", { packageId });
    return { kind: "marketplace_package_uninstalled", package_id: packageId } as ServerResponse;
  },

  async setSessionBudget(sessionId: string, budget: { max_tokens?: number | null; max_cost_usd?: number | null }): Promise<ServerResponse> {
    if (isTauriRuntime()) return invoke("set_session_budget", { sessionId, budget });
    return { kind: "session_budget_set", session_id: sessionId } as ServerResponse;
  },

  async setSessionSsePolicy(sessionId: string, policy: { idle_timeout_ms: number; max_retries: number }): Promise<ServerResponse> {
    if (isTauriRuntime()) return invoke("set_session_sse_policy", { sessionId, policy });
    return { kind: "session_sse_policy_set", session_id: sessionId } as ServerResponse;
  },

  // --- Permissions & Interactive User Questions ---
  async setSessionPermissionMode(sessionId: string, mode: PermissionMode): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("set_session_permission_mode", { sessionId, mode });
    }
    return previewFallback.setSessionPermissionMode(sessionId, mode);
  },

  async listPermissionRules(): Promise<ServerResponse> {
    if (isTauriRuntime()) return invoke<ServerResponse>("list_permission_rules");
    return previewFallback.listPermissionRules();
  },

  async upsertPermissionRule(rule: ToolPermissionRule): Promise<ServerResponse> {
    if (isTauriRuntime()) return invoke<ServerResponse>("upsert_permission_rule", { rule });
    return previewFallback.upsertPermissionRule(rule);
  },

  async deletePermissionRule(ruleId: string): Promise<ServerResponse> {
    if (isTauriRuntime()) return invoke<ServerResponse>("delete_permission_rule", { ruleId });
    return previewFallback.deletePermissionRule(ruleId);
  },

  async answerUserQuestion(
    sessionId: string,
    questionId: string,
    answers: UserQuestionAnswer[]
  ): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("answer_user_question", { sessionId, questionId, answers });
    }
    return previewFallback.answerUserQuestion(sessionId, questionId, answers);
  },

  // --- Artifacts & 2PC Diff Rollback ---
  async listArtifacts(sessionId?: string): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("list_artifacts", { sessionId: sessionId ?? null });
    }
    return previewFallback.listArtifacts(sessionId);
  },

  async createArtifact(
    sessionId: string,
    title: string,
    kind: ArtifactKind,
    language: string | null,
    content: string
  ): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("create_artifact", {
        sessionId,
        title,
        kind,
        language,
        content,
      });
    }
    return previewFallback.createArtifact(sessionId, title, kind, language, content);
  },

  async rollbackDiffBatch(sessionId: string, batchId: string): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rollback_diff_batch", { sessionId, batchId });
    }
    return previewFallback.rollbackDiffBatch(sessionId, batchId);
  },

  // --- Provider Health / RAG / Web / Plugins / SubAgent / Workspace Files ---
  async providerHealthStatus(): Promise<ServerResponse> {
    if (isTauriRuntime()) return invoke<ServerResponse>("provider_health_status");
    return previewFallback.providerHealthStatus();
  },

  async ragIndexPaths(paths: string[]): Promise<ServerResponse> {
    if (isTauriRuntime()) return invoke<ServerResponse>("rag_index_paths", { paths });
    return previewFallback.ragIndexPaths(paths);
  },

  async ragQuery(query: string, topK = 8, projectId?: string): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rag_query", {
        query,
        topK,
        projectId: projectId ?? null,
      });
    }
    return previewFallback.ragQuery(query, topK);
  },

  async ragStatus(): Promise<ServerResponse> {
    if (isTauriRuntime()) return invoke<ServerResponse>("rag_status");
    return previewFallback.ragStatus();
  },

  async webSearch(query: string, limit = 5): Promise<ServerResponse> {
    if (isTauriRuntime()) return invoke<ServerResponse>("web_search", { query, limit });
    return previewFallback.webSearch(query, limit);
  },

  async webFetch(url: string, maxBytes?: number): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("web_fetch", { url, maxBytes: maxBytes ?? null });
    }
    return previewFallback.webFetch(url);
  },

  async togglePlugin(pluginId: string, enabled: boolean): Promise<ServerResponse> {
    if (isTauriRuntime()) return invoke<ServerResponse>("toggle_plugin", { pluginId, enabled });
    return previewFallback.togglePlugin(pluginId, enabled);
  },

  async dispatchSubagent(request: SubAgentRequest): Promise<ServerResponse> {
    if (isTauriRuntime()) return invoke<ServerResponse>("dispatch_subagent", { request });
    return previewFallback.dispatchSubagent(request);
  },

  async listWorkspaceFiles(rootPath?: string | null, query?: string | null): Promise<string[]> {
    if (isTauriRuntime()) {
      return invoke<string[]>("list_workspace_files", {
        rootPath: rootPath ?? null,
        query: query ?? null,
      });
    }
    return previewFallback.listWorkspaceFiles(query ?? undefined);
  },

  // --- Approvals / Vault / Config / RWI / PTY / L2 Security ---
  async resolveApproval(
    sessionId: string,
    approvalId: string,
    expectedStateRev: number,
    decision: ApprovalDecision
  ): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_resolve_approval", {
        sessionId,
        approvalId,
        expectedStateRev,
        decision,
      });
    }
    return previewFallback.resolveApproval(sessionId, approvalId, expectedStateRev, decision);
  },

  async injectL1Approval(
    sessionId: string,
    title: string,
    summary: string,
    diffPreview: string | null
  ): Promise<ApprovalRequest> {
    if (isTauriRuntime()) {
      return invoke<ApprovalRequest>("dev_inject_l1_approval", {
        sessionId,
        title,
        summary,
        diffPreview,
      });
    }
    return previewFallback.injectApproval(sessionId, title, summary, diffPreview);
  },

  injectPreviewUserQuestion(request: UserQuestionRequest): void {
    previewFallback.injectUserQuestion(request);
  },

  injectPreviewStagedDiffBatch(batch: StagedDiffBatchSummary): void {
    previewFallback.injectStagedDiffBatch(batch);
  },

  injectPreviewToolCall(sessionId: string, trace: ToolCallTrace): void {
    previewFallback.injectToolCall(sessionId, trace);
  },

  injectPreviewGraphTransition(
    sessionId: string,
    node: string,
    status: GraphNodeStatus,
    attempt: number,
    detail: string | null
  ): void {
    previewFallback.injectGraphTransition(sessionId, node, status, attempt, detail);
  },

  injectPreviewSubAgentSpawned(
    sessionId: string,
    runId: string,
    role: ModelRole,
    objective: string
  ): void {
    previewFallback.injectSubAgentSpawned(sessionId, runId, role, objective);
  },

  async getConfig(key: string): Promise<ServerResponse> {
    if (isTauriRuntime()) return invoke<ServerResponse>("rpc_get_config", { key });
    return previewFallback.getConfig(key);
  },

  async setConfig(
    key: string,
    value: unknown,
    expectedRevision?: number
  ): Promise<ServerResponse> {
    const resp = isTauriRuntime()
      ? await invoke<ServerResponse>("rpc_set_config", {
          key,
          value,
          expectedRevision: expectedRevision ?? null,
        })
      : previewFallback.setConfig(key, value);
    emitConfigMutated(key);
    return resp;
  },

  subscribeConfigMutation(listener: (key?: string) => void): () => void {
    configMutationListeners.add(listener);
    return () => {
      configMutationListeners.delete(listener);
    };
  },

  async getConfigCatalog(): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_get_config_catalog");
    }
    return previewFallback.getConfigCatalog();
  },

  async getDaemonRestartStatus(): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_get_daemon_restart_status");
    }
    return previewFallback.getDaemonRestartStatus();
  },

  async listSettingsPresets(): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_list_settings_presets");
    }
    return previewFallback.listSettingsPresets();
  },

  async applySettingsPreset(presetId: string): Promise<ServerResponse> {
    const resp = isTauriRuntime()
      ? await invoke<ServerResponse>("rpc_apply_settings_preset", { presetId })
      : previewFallback.applySettingsPreset(presetId);
    emitConfigMutated("ui.performance_profile");
    return resp;
  },

  async restartDaemon(): Promise<DaemonRestartActionResult> {
    const resp = isTauriRuntime()
      ? await invoke<DaemonRestartActionResult>("rpc_restart_daemon")
      : previewFallback.restartDaemon();
    emitConfigMutated("__daemon_restart__");
    return resp;
  },

  async explainConfig(key: string): Promise<ServerResponse> {
    if (isTauriRuntime()) return invoke<ServerResponse>("rpc_explain_config", { key });
    return previewFallback.explainConfig(key);
  },

  async configHistory(limit = 20): Promise<ServerResponse> {
    if (isTauriRuntime()) return invoke<ServerResponse>("rpc_config_history", { limit });
    return previewFallback.configHistory(limit);
  },

  async rollbackConfig(
    targetRevision: number,
    expectedRevision?: number
  ): Promise<ServerResponse> {
    const resp = isTauriRuntime()
      ? await invoke<ServerResponse>("rpc_rollback_config", {
          targetRevision,
          expectedRevision: expectedRevision ?? null,
        })
      : previewFallback.rollbackConfig(targetRevision);
    emitConfigMutated("__rollback__");
    return resp;
  },

  async sealSecret(
    credId: string,
    providerScope: string,
    secretValue: string
  ): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_seal_secret", { credId, providerScope, secretValue });
    }
    return previewFallback.sealSecretRpc(credId, providerScope, secretValue);
  },

  async listSecretSidecars(): Promise<ServerResponse> {
    if (isTauriRuntime()) return invoke<ServerResponse>("rpc_list_secret_sidecars");
    return previewFallback.listSecretSidecars();
  },

  async rwiStatus(): Promise<ServerResponse> {
    if (isTauriRuntime()) return invoke<ServerResponse>("rpc_rwi_status");
    return previewFallback.rwiStatus();
  },

  async rwiTargets(deviceId?: string): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_rwi_targets", { deviceId: deviceId ?? null });
    }
    return previewFallback.rwiTargets();
  },

  async rwiRoute(prompt: string): Promise<ServerResponse> {
    if (isTauriRuntime()) return invoke<ServerResponse>("rpc_rwi_route", { prompt });
    return previewFallback.rwiRoute(prompt);
  },

  async rwiEmergencyStop(reason: string): Promise<ServerResponse> {
    if (isTauriRuntime()) return invoke<ServerResponse>("rpc_rwi_emergency_stop", { reason });
    return previewFallback.rwiEmergencyStop(reason);
  },

  async listMcpServers(): Promise<ServerResponse> {
    if (isTauriRuntime()) return invoke<ServerResponse>("rpc_list_mcp_servers");
    return previewFallback.listMcpServers();
  },

  async listPlugins(query?: string): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_list_plugins", { query: query ?? null });
    }
    return previewFallback.listPlugins(query);
  },

  async writePtyStdin(paneChannelId: number, data: string): Promise<void> {
    if (isTauriRuntime()) {
      await invoke("write_pty_stdin", { paneChannelId, data });
      return;
    }
    previewFallback.writePty(data);
  },

  async authenticateTouchId(
    reason: string,
    preferDevFallback = false
  ): Promise<TouchIdUnlockReceipt> {
    if (isTauriRuntime()) {
      return invoke<TouchIdUnlockReceipt>("authenticate_l2_touch_id", {
        reason,
        preferDevFallback,
      });
    }
    return previewFallback.unlockTouchId(reason);
  },

  async getL2PolicyState(): Promise<L2SecurityPolicyState> {
    if (isTauriRuntime()) return invoke<L2SecurityPolicyState>("get_l2_policy_state");
    return previewFallback.getPolicy();
  },

  async listL2SecretPresence(): Promise<SecretPresenceRecord[]> {
    if (isTauriRuntime()) return invoke<SecretPresenceRecord[]>("list_l2_secret_presence");
    const list = previewFallback.listSecretSidecars();
    if (list.kind !== "secret_sidecar_list") return [];
    return list.sidecars.map((sc) => ({
      credId: sc.cred_id,
      providerLabel: sc.provider_scope,
      envKey: sc.cred_id.toUpperCase().replace(/\./g, "_"),
      configured: true,
      vaultGeneration: 1,
      lastRotatedMs: sc.updated_at_ms,
      fingerprintPrefix: sc.fingerprint_prefix,
    }));
  },

  async toggleL2Policy(
    ticketNonce: string,
    field: string,
    enabled: boolean
  ): Promise<L2SecurityPolicyState> {
    if (isTauriRuntime()) {
      return invoke<L2SecurityPolicyState>("toggle_l2_security_policy", {
        ticketNonce,
        field,
        enabled,
      });
    }
    return previewFallback.togglePolicy(ticketNonce, field, enabled);
  },

  async reportTelemetry(report: UiTelemetryPayload): Promise<void> {
    if (isTauriRuntime()) {
      await invoke("report_ui_telemetry", { report });
    }
  },

  // --- V3 Flagship Parity Bridge Methods ---

  async submitPromptRich(
    sessionId: string,
    expectedStateRev: number,
    prompt: string,
    attachments: PromptAttachment[] = [],
    outputSchema?: unknown
  ): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_submit_prompt_rich", {
        sessionId,
        expectedStateRev,
        prompt,
        attachments,
        outputSchema: outputSchema ?? null,
      });
    }
    return previewFallback.submitPromptRich(sessionId, expectedStateRev, prompt, attachments);
  },

  async cancelTurn(sessionId: string, reason?: string | null): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_cancel_turn", { sessionId, reason: reason ?? null });
    }
    return previewFallback.cancelTurn(sessionId, reason);
  },

  async steerTurn(
    sessionId: string,
    guidance: string,
    weight?: number | null
  ): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_steer_turn", {
        sessionId,
        guidance,
        weight: weight ?? null,
      });
    }
    return previewFallback.steerTurn(sessionId, guidance, weight ?? 1.5);
  },

  async queuePrompt(
    sessionId: string,
    prompt: string,
    attachments: PromptAttachment[] = []
  ): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_queue_prompt", { sessionId, prompt, attachments });
    }
    return previewFallback.queuePrompt(sessionId, prompt, attachments);
  },

  async listQueuedPrompts(sessionId: string): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_list_queued_prompts", { sessionId });
    }
    return previewFallback.listQueuedPrompts(sessionId);
  },

  async editQueuedPrompt(
    sessionId: string,
    queueId: string,
    prompt: string
  ): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_edit_queued_prompt", { sessionId, queueId, prompt });
    }
    return previewFallback.editQueuedPrompt(sessionId, queueId, prompt);
  },

  async cancelQueuedPrompt(sessionId: string, queueId: string): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_cancel_queued_prompt", { sessionId, queueId });
    }
    return previewFallback.cancelQueuedPrompt(sessionId, queueId);
  },

  async reorderQueuedPrompt(
    sessionId: string,
    queueId: string,
    beforeQueueId?: string | null
  ): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_reorder_queued_prompt", {
        sessionId,
        queueId,
        beforeQueueId: beforeQueueId ?? null,
      });
    }
    return previewFallback.reorderQueuedPrompt(sessionId, queueId, beforeQueueId);
  },

  async promoteQueuedPromptToSteer(sessionId: string, queueId: string): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_promote_queued_to_steer", { sessionId, queueId });
    }
    return previewFallback.promoteQueuedPromptToSteer(sessionId, queueId);
  },

  async askSideQuestion(sessionId: string, question: string): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_ask_side_question", { sessionId, question });
    }
    return previewFallback.askSideQuestion(sessionId, question);
  },

  async getContextBudget(sessionId: string): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_get_context_budget", { sessionId });
    }
    return previewFallback.getContextBudget(sessionId);
  },

  async getSessionCost(sessionId: string): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_get_session_cost", { sessionId });
    }
    return previewFallback.getSessionCost(sessionId);
  },

  async compactSession(
    sessionId: string,
    focusInstructions?: string | null
  ): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_compact_session", {
        sessionId,
        focusInstructions: focusInstructions ?? null,
      });
    }
    return previewFallback.compactSession(sessionId, focusInstructions);
  },

  async switchSessionModel(
    sessionId: string,
    modelId: string,
    reasoningEffort?: string | null
  ): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_switch_session_model", {
        sessionId,
        modelId,
        reasoningEffort: reasoningEffort ?? null,
      });
    }
    return previewFallback.switchSessionModel(sessionId, modelId, reasoningEffort);
  },

  async upsertAnnotation(
    sessionId: string,
    text: string,
    weight = 1.5,
    pinned = true,
    scope = "session",
    annotationId?: string | null
  ): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_upsert_annotation", {
        sessionId,
        annotationId: annotationId ?? null,
        text,
        weight,
        pinned,
        scope,
      });
    }
    return previewFallback.upsertAnnotation(sessionId, text, weight, pinned, scope, annotationId);
  },

  async deleteAnnotation(sessionId: string, annotationId: string): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_delete_annotation", { sessionId, annotationId });
    }
    return previewFallback.deleteAnnotation(sessionId, annotationId);
  },

  async listAnnotations(sessionId: string): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_list_annotations", { sessionId });
    }
    return previewFallback.listAnnotations(sessionId);
  },

  async getSessionPlan(sessionId: string): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_get_session_plan", { sessionId });
    }
    return previewFallback.getSessionPlan(sessionId);
  },

  async getSessionTodos(sessionId: string): Promise<TodoStepItem[]> {
    const resp = await this.getSessionPlan(sessionId);
    if (resp.kind === "session_plan_report") {
      return resp.steps;
    }
    return [];
  },

  async approvePlan(
    sessionId: string,
    planId: string,
    targetMode?: PermissionMode | null
  ): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_approve_plan", {
        sessionId,
        planId,
        targetMode: targetMode ?? null,
      });
    }
    return previewFallback.approvePlan(sessionId, planId, targetMode);
  },

  async rejectPlan(
    sessionId: string,
    planId: string,
    feedback: string
  ): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_reject_plan", { sessionId, planId, feedback });
    }
    return previewFallback.rejectPlan(sessionId, planId, feedback);
  },

  async startGoalLoop(
    sessionId: string,
    objective: string,
    verificationCommand?: string | null,
    maxIterations = 8
  ): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_set_session_goal", {
        sessionId,
        objective,
        verificationCommand: verificationCommand ?? null,
        maxIterations,
      });
    }
    return previewFallback.startGoalLoop(sessionId, objective, verificationCommand, maxIterations);
  },

  async stopGoalLoop(sessionId: string): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_stop_session_goal", { sessionId });
    }
    return previewFallback.stopGoalLoop(sessionId);
  },

  async undoLastTurn(
    sessionId: string,
    targetLedgerSeq?: number | null,
    scope: RewindScope = "code_and_conversation"
  ): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_undo_last_turn", {
        sessionId,
        targetLedgerSeq: targetLedgerSeq ?? null,
        scope,
      });
    }
    return previewFallback.undoLastTurn(sessionId, targetLedgerSeq, scope);
  },

  async listSkills(): Promise<ServerResponse> {
    if (isTauriRuntime()) return invoke<ServerResponse>("rpc_list_skills");
    return previewFallback.listSkills();
  },

  async invokeSkill(
    sessionId: string,
    skillId: string,
    argumentsText?: string | null
  ): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_invoke_skill", {
        sessionId,
        skillId,
        arguments: argumentsText ?? null,
      });
    }
    return previewFallback.invokeSkill(sessionId, skillId);
  },

  async listExternalMcpServers(): Promise<ServerResponse> {
    return this.listMcpServers();
  },

  async upsertExternalMcpServer(config: ExternalMcpServerConfig): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_upsert_external_mcp_server", { config });
    }
    return previewFallback.upsertExternalMcpServer(config);
  },

  async removeExternalMcpServer(serverId: string): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_remove_external_mcp_server", { serverId });
    }
    return previewFallback.removeExternalMcpServer(serverId);
  },

  async restartExternalMcpServer(serverId: string): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_restart_external_mcp_server", { serverId });
    }
    return previewFallback.restartExternalMcpServer(serverId);
  },

  async listExternalMcpResources(serverId?: string | null): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_mcp_list_resources", { serverId: serverId ?? null });
    }
    return previewFallback.listExternalMcpResources(serverId);
  },

  async readExternalMcpResource(serverId: string, uri: string): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_mcp_read_resource", { serverId, uri });
    }
    return previewFallback.readExternalMcpResource(serverId, uri);
  },

  async listExternalMcpPrompts(serverId?: string | null): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_mcp_list_prompts", { serverId: serverId ?? null });
    }
    return previewFallback.listExternalMcpPrompts(serverId);
  },

  async getExternalMcpPrompt(
    serverId: string,
    name: string,
    argumentsMap?: Record<string, string>
  ): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_mcp_get_prompt", {
        serverId,
        name,
        arguments: argumentsMap ?? null,
      });
    }
    return previewFallback.getExternalMcpPrompt(serverId, name);
  },

  async listBackgroundTasks(sessionId?: string | null): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_list_background_tasks", { sessionId: sessionId ?? null });
    }
    return previewFallback.listBackgroundTasks(sessionId);
  },

  async readBackgroundTask(taskId: string, tailLines?: number | null): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_read_background_task", {
        taskId,
        tailLines: tailLines ?? null,
      });
    }
    return previewFallback.readBackgroundTask(taskId);
  },

  async sendBackgroundTaskInput(taskId: string, input: string): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_send_background_task_input", { taskId, input });
    }
    return previewFallback.sendBackgroundTaskInput(taskId, input);
  },

  async killBackgroundTask(taskId: string): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_kill_background_task", { taskId });
    }
    return previewFallback.killBackgroundTask(taskId);
  },

  async listSubAgents(parentSessionId?: string | null): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_list_sub_agents", {
        parentSessionId: parentSessionId ?? null,
      });
    }
    return previewFallback.listSubAgents(parentSessionId);
  },

  async messageSubAgent(runId: string, message: string): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_message_sub_agent", { runId, message });
    }
    return previewFallback.messageSubAgent(runId, message);
  },

  async killSubAgent(runId: string): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_kill_sub_agent", { runId });
    }
    return previewFallback.killSubAgent(runId);
  },

  async getSubAgentGovernance(): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_get_sub_agent_governance");
    }
    return previewFallback.getSubAgentGovernance();
  },

  async setSubAgentGovernance(config: SubAgentGovernanceConfig): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_set_sub_agent_governance", { config });
    }
    return previewFallback.setSubAgentGovernance(config);
  },

  async listSubAgentTree(sessionId: string): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_list_sub_agent_tree", { sessionId });
    }
    return previewFallback.listSubAgentTree(sessionId);
  },

  async killSubAgentTree(
    sessionId: string,
    runId: string,
    cascade = true
  ): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_kill_sub_agent_tree", { sessionId, runId, cascade });
    }
    return previewFallback.killSubAgentTree(sessionId, runId, cascade);
  },

  async dispatchChildSubAgent(
    request: SubAgentRequest,
    parentRunId?: string | null
  ): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_dispatch_child_sub_agent", {
        request,
        parentRunId: parentRunId ?? null,
      });
    }
    return previewFallback.dispatchChildSubAgent(request, parentRunId);
  },

  async searchSessions(query: string, limit = 20): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_search_sessions", { query, limit });
    }
    return previewFallback.searchSessions(query, limit);
  },

  async renameSession(sessionId: string, title: string): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_rename_session", { sessionId, title });
    }
    return previewFallback.renameSession(sessionId, title);
  },

  async exportSession(sessionId: string, format = "markdown"): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_export_session", { sessionId, format });
    }
    return previewFallback.exportSession(sessionId, format);
  },

  async collectDiagnostics(
    clientContext?: string,
    recentClientErrors?: string[]
  ): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_collect_diagnostics", {
        clientContext: clientContext ?? null,
        recentClientErrors: recentClientErrors ?? null,
      });
    }
    return previewFallback.collectDiagnostics(clientContext, recentClientErrors);
  },

  async submitFeedbackIssue(payload: {
    title: string;
    body: string;
    category: string;
    repoSlug?: string;
    includeDiagnostics?: boolean;
    recentClientErrors?: string[];
    dryRun?: boolean;
  }): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_submit_feedback_issue", {
        title: payload.title,
        body: payload.body,
        category: payload.category ?? "bug",
        repoSlug: payload.repoSlug ?? null,
        includeDiagnostics: payload.includeDiagnostics ?? true,
        recentClientErrors: payload.recentClientErrors ?? [],
        dryRun: payload.dryRun ?? false,
      });
    }
    return previewFallback.submitFeedbackIssue(payload);
  },
};
