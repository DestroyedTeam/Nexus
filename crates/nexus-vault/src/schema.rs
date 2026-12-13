//! Explainable `dsh-settings`-inspired bilingual (`zh-CN` + `en-US`) configuration schema
//! catalog and L0/L1/L2 risk classification.

use crate::VaultError;
use nexus_types::{ConfigApplyMode, ConfigFieldMeta, ConfigPatchOp, ConfigRiskLevel};

pub const REDACTED_SECRET_SENTINEL: &str = "[REDACTED:role=secret]";

pub fn category_for_path(path: &[String]) -> &'static str {
    match path.first().map(String::as_str) {
        Some("ui") if path.get(1).map(String::as_str) == Some("wallpaper") => "wallpaper",
        Some("ui") => "appearance",
        Some("routing" | "providers" | "context" | "rag" | "web") => "models",
        Some("subagents") => "subagents",
        Some("git") => "git",
        Some("feedback") => "feedback",
        Some("permissions" | "security" | "policy" | "credentials" | "budget") => "permissions",
        Some("mcp" | "plugins") => "mcp",
        Some("daemon" | "telemetry" | "network" | "logging" | "computer_use") => "daemon",
        _ => "daemon",
    }
}

#[allow(clippy::too_many_arguments)]
fn meta_entry(
    path: &[&str],
    title_zh: &str,
    title_en: &str,
    desc_zh: &str,
    desc_en: &str,
    risk_level: ConfigRiskLevel,
    is_secret: bool,
    volatile_hot_reload: bool,
) -> ConfigFieldMeta {
    let owned_path: Vec<String> = path.iter().map(|s| (*s).to_string()).collect();
    let apply_mode = if volatile_hot_reload {
        ConfigApplyMode::HotReload
    } else {
        ConfigApplyMode::RestartRequired
    };
    let category = category_for_path(&owned_path).to_string();
    ConfigFieldMeta {
        path: owned_path,
        title: title_zh.to_string(),
        title_en: title_en.to_string(),
        description_zh: desc_zh.to_string(),
        description_en: desc_en.to_string(),
        risk_level,
        is_secret,
        volatile_hot_reload,
        apply_mode,
        category,
    }
}

/// Returns the canonical explainable bilingual metadata catalog for `nexus-config`.
pub fn builtin_config_catalog() -> Vec<ConfigFieldMeta> {
    vec![
        // L0 Safe (auto-applied + instant rollback)
        meta_entry(
            &["ui", "theme"],
            "界面外观主题",
            "Appearance Theme",
            "切换 CLI 与 macOS 桌面共享外观模式（auto 跟随系统 / dark 深色 / light 浅色）。",
            "Switch shared CLI & macOS Desktop appearance (`auto` follows macOS system / `dark` / `light`).",
            ConfigRiskLevel::L0Safe,
            false,
            true,
        ),
        meta_entry(
            &["ui", "language"],
            "界面显示语言",
            "Display Language",
            "切换 CLI TUI 与 macOS 桌面全局显示语言（zh-CN 简体中文 / en-US English）。",
            "Switch global display language across CLI TUI and macOS Desktop (`zh-CN` / `en-US`).",
            ConfigRiskLevel::L0Safe,
            false,
            true,
        ),
        meta_entry(
            &["ui", "font_size"],
            "正文字号",
            "Editor & Chat Font Size",
            "调整对话流与代码差异视图正文字号（10–28）。",
            "Adjust font size for conversation stream and diff views (10–28).",
            ConfigRiskLevel::L0Safe,
            false,
            true,
        ),
        meta_entry(
            &["ui", "theme_preset"],
            "视觉主题预设",
            "Visual Theme Preset",
            "选择 CLI 与桌面共享视觉预设（tahoe-glass / linear-carbon / tokyo-night / paper-light / solarized）。",
            "Select shared CLI & Desktop visual preset (`tahoe-glass`, `linear-carbon`, `tokyo-night`, `paper-light`, `solarized`).",
            ConfigRiskLevel::L0Safe,
            false,
            true,
        ),
        meta_entry(
            &["ui", "font_family"],
            "界面正文字体",
            "UI Font Family",
            "切换桌面界面正文字体（system / inter / geist / pingfang / sf-pro）。",
            "Select Desktop UI body font family (`system`, `inter`, `geist`, `pingfang`, `sf-pro`).",
            ConfigRiskLevel::L0Safe,
            false,
            true,
        ),
        meta_entry(
            &["ui", "mono_font_family"],
            "代码等宽字体",
            "Monospace Font Family",
            "切换代码块、Diff 与终端使用的等宽字体（sf-mono / jetbrains-mono / fira-code / menlo）。",
            "Select monospace font for code blocks, diffs, and terminal (`sf-mono`, `jetbrains-mono`, `fira-code`, `menlo`).",
            ConfigRiskLevel::L0Safe,
            false,
            true,
        ),
        meta_entry(
            &["ui", "density"],
            "界面排版密度",
            "Interface Density",
            "在舒适阅读模式（comfortable）与高密度工程模式（compact）间切换。",
            "Switch between `comfortable` and high-density `compact` workspace rhythm.",
            ConfigRiskLevel::L0Safe,
            false,
            true,
        ),
        meta_entry(
            &["ui", "appearance_mode"],
            "桌面外观模式别名",
            "Appearance Mode",
            "控制桌面主视图明暗外观（auto / dark / light），支持实时热重载。",
            "Desktop appearance mode (`auto`, `dark`, `light`); applies immediately via hot reload.",
            ConfigRiskLevel::L0Safe,
            false,
            true,
        ),
        meta_entry(
            &["ui", "material"],
            "桌面视觉材质",
            "Surface Material",
            "切换毛玻璃流体材质（liquid-glass）与低能耗神经控制台材质（neural-console）。",
            "Switch between `liquid-glass` translucent vibrancy and low-overhead `neural-console`.",
            ConfigRiskLevel::L0Safe,
            false,
            true,
        ),
        meta_entry(
            &["ui", "focus_style"],
            "焦点高亮样式",
            "Focus Ring Style",
            "控制键盘与控件聚焦视觉反馈（pill / subtle-glow / none / minimal / glow / ring）。",
            "Control keyboard & control focus indicator style (`pill`, `subtle-glow`, `none`, `minimal`, `glow`, `ring`).",
            ConfigRiskLevel::L0Safe,
            false,
            true,
        ),
        meta_entry(
            &["ui", "composer_density"],
            "输入框排版密度",
            "Composer Density",
            "调整底部提示词输入栏高度与工具条紧凑度（compact / comfortable / spacious）。",
            "Adjust prompt composer vertical rhythm (`compact`, `comfortable`, or `spacious`).",
            ConfigRiskLevel::L0Safe,
            false,
            true,
        ),
        meta_entry(
            &["ui", "reduce_motion"],
            "减弱界面动效",
            "Reduce Motion",
            "关闭非必要过渡动画与动态背景帧循环以降低 GPU 功耗并提升无障碍体验。",
            "Disable non-essential animations and animated wallpaper loops for lower GPU power and accessibility.",
            ConfigRiskLevel::L0Safe,
            false,
            true,
        ),
        meta_entry(
            &["ui", "performance_profile"],
            "全局性能视觉预设",
            "Performance & Visual Preset",
            "记录当前生效的游戏式一键预设（eco_battery / balanced_flagship / geek_max / custom）。",
            "Active one-click performance & visual preset (`eco_battery`, `balanced_flagship`, `geek_max`, `custom`).",
            ConfigRiskLevel::L0Safe,
            false,
            true,
        ),
        meta_entry(
            &["ui", "gpu_budget"],
            "GPU 渲染预算档位",
            "GPU Rendering Budget",
            "控制毛玻璃模糊半径、动态壁纸帧率上限与合成层开销（low / balanced / high）。",
            "Control vibrancy blur radius, animated wallpaper FPS cap, and compositor budget (`low`, `balanced`, `high`).",
            ConfigRiskLevel::L0Safe,
            false,
            true,
        ),
        meta_entry(
            &["ui", "wallpaper", "startup"],
            "启动欢迎页动态壁纸",
            "Startup Scene Wallpaper",
            "配置启动欢迎屏背景（JSON：{ mode, preset, color, gradient, mediaUrl, opacity, blurPx, animate, fpsCap }）。",
            "Configure Startup scene background JSON (`mode`, `preset`, `color`, `gradient`, `mediaUrl`, `opacity`, `blurPx`, `animate`, `fpsCap`).",
            ConfigRiskLevel::L0Safe,
            false,
            true,
        ),
        meta_entry(
            &["ui", "wallpaper", "project_init"],
            "项目初始化向导壁纸",
            "Project Init Scene Wallpaper",
            "配置项目初始化向导页背景（JSON：{ mode, preset, color, gradient, mediaUrl, opacity, blurPx, animate, fpsCap }）。",
            "Configure Project Init scene background JSON (`mode`, `preset`, `color`, `gradient`, `mediaUrl`, `opacity`, `blurPx`, `animate`, `fpsCap`).",
            ConfigRiskLevel::L0Safe,
            false,
            true,
        ),
        meta_entry(
            &["ui", "wallpaper", "workspace"],
            "主工作区动态壁纸",
            "Workspace Scene Wallpaper",
            "配置主对话工作台背景（JSON：{ mode, preset, color, gradient, mediaUrl, opacity, blurPx, animate, fpsCap }）。",
            "Configure Workspace scene background JSON (`mode`, `preset`, `color`, `gradient`, `mediaUrl`, `opacity`, `blurPx`, `animate`, `fpsCap`).",
            ConfigRiskLevel::L0Safe,
            false,
            true,
        ),
        meta_entry(
            &["git", "default_branch"],
            "默认主分支名称",
            "Default Git Branch",
            "初始化新仓库或新建隔离 Worktree 时使用的默认基线分支名称（默认 main）。",
            "Default base branch name used when initializing repositories or creating worktrees (default `main`).",
            ConfigRiskLevel::L0Safe,
            false,
            true,
        ),
        meta_entry(
            &["git", "worktree_by_default"],
            "默认启用隔离 Worktree",
            "Use Isolated Worktree by Default",
            "创建新项目或会话时默认勾选独立 Git Worktree 隔离开发。",
            "Enable isolated Git worktree mode by default for new projects and sessions.",
            ConfigRiskLevel::L0Safe,
            false,
            true,
        ),
        meta_entry(
            &["git", "auto_prune_merged"],
            "自动清理已合并分支",
            "Auto-Prune Merged Branches",
            "Worktree 合并完成后自动提示或清理已合入基线的本地分支。",
            "Automatically prune merged local branches after worktree merges complete.",
            ConfigRiskLevel::L0Safe,
            false,
            true,
        ),
        meta_entry(
            &["feedback", "auto_prompt_on_crash"],
            "崩溃后自动弹出反馈向导",
            "Auto-Prompt Feedback on Crash",
            "应用遇到未捕获崩溃或致命错误时自动弹出脱敏诊断与一键 GitHub Issue 提交引导。",
            "Automatically prompt with redacted diagnostics and one-click GitHub Issue reporting after an unhandled crash.",
            ConfigRiskLevel::L0Safe,
            false,
            true,
        ),
        meta_entry(
            &["feedback", "github_repo"],
            "反馈默认 GitHub 仓库",
            "Feedback GitHub Repository",
            "一键提交 Bug 报告与崩溃诊断的目标 GitHub 仓库（格式 owner/repo，默认 DestroyedTeam/Nexus）。",
            "Target GitHub repository (`owner/repo`) for one-click bug reports and crash diagnostics (default `DestroyedTeam/Nexus`).",
            ConfigRiskLevel::L0Safe,
            false,
            true,
        ),
        // Startup-frozen daemon / telemetry settings (L0Safe, RestartRequired)
        meta_entry(
            &["daemon", "socket_dir"],
            "守护进程 Socket 目录",
            "Daemon Socket Directory",
            "启动期绑定的 `nexusd-ui.sock` / `nexusd-agent.sock` 所在目录（修改后需重启 nexusd 生效）。",
            "Directory hosting `nexusd-ui.sock` and `nexusd-agent.sock` bound at boot (requires nexusd restart).",
            ConfigRiskLevel::L0Safe,
            false,
            false,
        ),
        meta_entry(
            &["daemon", "pty_shim_socket"],
            "PTY 隔离代理 Socket 路径",
            "PTY Shim Socket Path",
            "启动期绑定的外部 `nexus-pty-shim` Socket 覆盖路径（修改后需重启 nexusd 生效）。",
            "Override path for external `nexus-pty-shim` Unix socket bound at daemon boot (requires nexusd restart).",
            ConfigRiskLevel::L0Safe,
            false,
            false,
        ),
        meta_entry(
            &["daemon", "enforce_apfs"],
            "强制本地 APFS SSD 校验",
            "Enforce Local APFS SSD Check",
            "启动期强制检查 SQLite 与 Socket 目录位于本地 APFS 卷（修改后需重启 nexusd 生效）。",
            "Require data and socket directories to reside on a local APFS volume at startup (requires nexusd restart).",
            ConfigRiskLevel::L0Safe,
            false,
            false,
        ),
        meta_entry(
            &["telemetry", "otlp_endpoint"],
            "OTLP 遥测上报端点",
            "OTLP Telemetry Endpoint",
            "启动期初始化的 OpenTelemetry 导出端点地址（修改后需重启 nexusd 生效）。",
            "OpenTelemetry OTLP exporter endpoint initialized at daemon boot (requires nexusd restart).",
            ConfigRiskLevel::L0Safe,
            false,
            false,
        ),
        meta_entry(
            &["permissions", "default_mode"],
            "默认权限策略模式",
            "Default Permission Mode",
            "设置新会话默认运行权限模式（plan 只读规划 / ask 写操作询问 / auto_edit 自动应用代码补丁 / full_access 沙箱内全自动）。",
            "Default per-session runtime permission mode (`plan`, `ask`, `auto_edit`, `full_access`).",
            ConfigRiskLevel::L1Sensitive,
            false,
            true,
        ),
        meta_entry(
            &["routing", "session_primary"],
            "主会话默认模型",
            "Primary Session Model",
            "在已授信 Provider 池中切换长程主会话默认模型。",
            "Select the default model slot for long-lived primary sessions.",
            ConfigRiskLevel::L0Safe,
            false,
            true,
        ),
        meta_entry(
            &["routing", "subagent_explore"],
            "探索子代理模型",
            "Explore SubAgent Model",
            "配置只读代码检索与快速排障 SubAgent 使用的模型。",
            "Select high-throughput model for read-only codebase exploration SubAgents.",
            ConfigRiskLevel::L0Safe,
            false,
            true,
        ),
        meta_entry(
            &["routing", "subagent_implement"],
            "实现子代理模型",
            "Implementation SubAgent Model",
            "配置隔离文件补丁实现 SubAgent 的模型。",
            "Select model for disjoint-path implementation SubAgents.",
            ConfigRiskLevel::L0Safe,
            false,
            true,
        ),
        meta_entry(
            &["routing", "subagent_review"],
            "独立审查子代理模型",
            "Independent Review Model",
            "配置异构代码挑刺与安全复核模型。",
            "Select heterogeneous model for independent code & security review.",
            ConfigRiskLevel::L0Safe,
            false,
            true,
        ),
        meta_entry(
            &["routing", "background_utility"],
            "后台辅助模型",
            "Background Utility Model",
            "配置摘要压缩、标题生成与轻量路由模型。",
            "Select lightweight model for title generation and rolling compaction.",
            ConfigRiskLevel::L0Safe,
            false,
            true,
        ),
        meta_entry(
            &["routing", "fallback_chain"],
            "故障降级回退链",
            "Model Fallback Chain",
            "主模型出现 429/5xx 或熔断时按顺序自动切换的备选模型池（严禁包含 Antigravity 模型）。",
            "Ordered failover model list invoked on 429/5xx errors or circuit-breaker trips (never includes Antigravity models).",
            ConfigRiskLevel::L0Safe,
            false,
            true,
        ),
        meta_entry(
            &["routing", "max_retries"],
            "请求最大指数退避重试次数",
            "Max Exponential Backoff Retries",
            "单次 Provider 调用遇 429/5xx 瞬时失败的最大重试次数（0–8）。",
            "Maximum transient retry attempts with exponential backoff per provider request (0–8).",
            ConfigRiskLevel::L0Safe,
            false,
            true,
        ),
        meta_entry(
            &["routing", "circuit_breaker_threshold"],
            "Provider 熔断连续失败阈值",
            "Circuit Breaker Failure Threshold",
            "连续失败达到该次数后自动进入冷却退避并切换下一模型（1–10）。",
            "Consecutive failure count before tripping provider cooldown circuit breaker (1–10).",
            ConfigRiskLevel::L0Safe,
            false,
            true,
        ),
        meta_entry(
            &["rag", "embedding_provider"],
            "RAG 向量化引擎",
            "RAG Embedding Provider",
            "选择混合检索向量化后端（auto / magpie / openai / ollama / local_hash）。",
            "Select hybrid RAG embedding backend (`auto`, `magpie`, `openai`, `ollama`, `local_hash`).",
            ConfigRiskLevel::L0Safe,
            false,
            true,
        ),
        meta_entry(
            &["rag", "embedding_model"],
            "RAG Embedding 模型",
            "RAG Embedding Model",
            "配置知识库切片向量化模型 ID（如 text-embedding-3-small 或 bge-m3）。",
            "Embedding model ID for knowledge base chunk indexing (e.g. `text-embedding-3-small` or `bge-m3`).",
            ConfigRiskLevel::L0Safe,
            false,
            true,
        ),
        meta_entry(
            &["rag", "rerank_enabled"],
            "RAG 二阶段重排开关",
            "RAG Reranker Enabled",
            "在 BM25 + 向量 RRF 召回后启用精排重排提升相关性。",
            "Enable second-stage reranking after hybrid BM25 + vector RRF retrieval.",
            ConfigRiskLevel::L0Safe,
            false,
            true,
        ),
        meta_entry(
            &["rag", "top_k"],
            "RAG 默认召回条数",
            "RAG Default Top-K",
            "单次检索返回给代理上下文的最大切片数量（1–32）。",
            "Maximum knowledge chunks returned per RAG query (1–32).",
            ConfigRiskLevel::L0Safe,
            false,
            true,
        ),
        meta_entry(
            &["web", "search_provider"],
            "联网搜索引擎后端",
            "Web Search Provider",
            "配置原生联网检索后端（auto / brave / tavily / searxng / duckduckgo），受 L2 离线锁约束。",
            "Web search backend (`auto`, `brave`, `tavily`, `searxng`, `duckduckgo`); blocked when L2 offline lock is enabled.",
            ConfigRiskLevel::L0Safe,
            false,
            true,
        ),
        meta_entry(
            &["context", "compaction_threshold_pct"],
            "上下文自动压缩阈值",
            "Auto-Compaction Threshold (%)",
            "触发 Rolling Summary 压缩的窗口占用百分比（50–95）。",
            "Context window utilization percentage triggering rolling summary compaction (50–95).",
            ConfigRiskLevel::L0Safe,
            false,
            true,
        ),
        meta_entry(
            &["logging", "level"],
            "内核日志级别",
            "Daemon Log Level",
            "调整 nexusd 运行态诊断日志级别（error/warn/info/debug/trace）。",
            "Set nexusd runtime diagnostic verbosity (`error` / `warn` / `info` / `debug` / `trace`).",
            ConfigRiskLevel::L0Safe,
            false,
            true,
        ),
        meta_entry(
            &["computer_use", "enabled"],
            "原生 Computer Use 开关",
            "Native Computer Use Enabled",
            "启用基于 RWI（Real World Interaction）的原生桌面/GUI/浏览器操控底座。",
            "Enable native desktop, window, and browser Computer Use powered by RWI.",
            ConfigRiskLevel::L0Safe,
            false,
            true,
        ),
        meta_entry(
            &["computer_use", "preferred_substrate"],
            "Computer Use 默认首选底座",
            "Default Computer Use Substrate",
            "涉及桌面、窗口、截图、键鼠或实时 HUD 操控时的默认首选引擎（固定 rwi）。",
            "Default primary engine for desktop/window/HUD control (`rwi`, prioritized over osascript/cliclick).",
            ConfigRiskLevel::L0Safe,
            false,
            true,
        ),
        meta_entry(
            &["computer_use", "live_hud_default"],
            "RWI 实时悬浮窗默认开启",
            "RWI Live View HUD by Default",
            "执行桌面操控时默认显示 RWI 原生非抢焦点悬浮预览与指针反馈。",
            "Show non-activating RWI Live View HUD and pointer feedback during desktop actions.",
            ConfigRiskLevel::L0Safe,
            false,
            true,
        ),
        // L1 Sensitive (requires VerifiedHumanSurface native Approval Card)
        meta_entry(
            &["computer_use", "rwi_binary_path"],
            "RWI MCP 侧车二进制路径",
            "RWI MCP Sidecar Binary Path",
            "自定义 rwi-mcp 可执行路径（L1 敏感变更，需人工确认防劫持）。",
            "Custom executable path for `rwi-mcp` sidecar (L1 sensitive; requires human approval).",
            ConfigRiskLevel::L1Sensitive,
            false,
            false,
        ),
        meta_entry(
            &["computer_use", "rwi_profile_path"],
            "RWI 设备配对 Profile 路径",
            "RWI Pairing Profile Path",
            "自定义 RWI client-v1/profile.json 路径（L1 敏感变更，涉及跨端信任配对）。",
            "Custom path to RWI `profile.json` device trust pairing file (L1 sensitive).",
            ConfigRiskLevel::L1Sensitive,
            false,
            false,
        ),
        meta_entry(
            &["mcp", "servers"],
            "外部 MCP 服务挂载",
            "External MCP Server Mounts",
            "新增或修改外部 MCP 进程配置，需人工确认命令与沙箱边界（部分启动期侧车需重启 nexusd 生效）。",
            "Add or modify external MCP server processes (requires human confirmation; startup mounts require restart).",
            ConfigRiskLevel::L1Sensitive,
            false,
            false,
        ),
        meta_entry(
            &["plugins", "enabled"],
            "已启用插件列表",
            "Enabled Plugins & Skills",
            "挂载或启停 .claude-plugin / SKILL.md 扩展包。",
            "Enable or disable `.claude-plugin` and `SKILL.md` packages.",
            ConfigRiskLevel::L1Sensitive,
            false,
            true,
        ),
        meta_entry(
            &["providers", "custom_base_url"],
            "自定义模型网关地址",
            "Custom Model Gateway URL",
            "修改模型请求转发端点（需人工审批防上下文外泄）。",
            "Override upstream HTTPS model gateway URL (requires L1 approval to prevent exfiltration).",
            ConfigRiskLevel::L1Sensitive,
            false,
            false,
        ),
        meta_entry(
            &["providers", "magpie", "base_url"],
            "Magpie 模型网关地址",
            "Magpie Gateway Base URL",
            "配置本地或私有 Magpie OpenAI 兼容网关端点（如 http://127.0.0.1:xxxx/v1，L1 敏感变更）。",
            "Configure local or private Magpie OpenAI-compatible gateway URL (L1 sensitive change).",
            ConfigRiskLevel::L1Sensitive,
            false,
            true,
        ),
        meta_entry(
            &["network", "proxy_url"],
            "出站网络代理",
            "Outbound Network Proxy",
            "修改出站 HTTP/SOCKS5 代理地址，需人工审批防流量劫持。",
            "Configure outbound HTTP/SOCKS5 proxy URL (requires L1 human approval).",
            ConfigRiskLevel::L1Sensitive,
            false,
            false,
        ),
        meta_entry(
            &["security", "allowed_paths"],
            "工作区额外读写白名单",
            "Additional Allowed Write Paths",
            "扩大 Seatbelt 沙箱允许写入的目录边界。",
            "Expand filesystem directories writable inside the macOS Seatbelt sandbox.",
            ConfigRiskLevel::L1Sensitive,
            false,
            false,
        ),
        meta_entry(
            &["budget", "max_session_tokens"],
            "单会话 Token 预算上限",
            "Max Session Token Budget",
            "调整单次会话或子代理最大 Token 消耗额度。",
            "Adjust maximum token budget per session or delegated SubAgent.",
            ConfigRiskLevel::L1Sensitive,
            false,
            true,
        ),
        // L2 Forbidden to AI/MCP (hard-rejected; Touch ID in Nexus.app only)
        meta_entry(
            &["security", "sandbox_enabled"],
            "macOS Seatbelt 强隔离沙箱开关",
            "macOS Seatbelt Mandatory Sandbox",
            "核心安全底线：严禁任何 AI/MCP 关闭沙箱，仅限人类在安全中心刷 Touch ID 修改。",
            "L2 baseline: AI/MCP can never disable Seatbelt sandboxing; requires Touch ID in Nexus.app.",
            ConfigRiskLevel::L2Forbidden,
            false,
            false,
        ),
        meta_entry(
            &["security", "allow_unconfirmed_high_risk"],
            "免确认高危命令自动执行",
            "Allow Unconfirmed High-Risk Execution",
            "核心安全底线：禁止通过 MCP 开启免审批高危执行。",
            "L2 baseline: forbids enabling unapproved high-risk command execution via AI/MCP.",
            ConfigRiskLevel::L2Forbidden,
            false,
            false,
        ),
        meta_entry(
            &["security", "offline_local_only"],
            "纯本地离线隐私锁",
            "Offline Local-Only Privacy Lock",
            "锁定仅允许本地 MLX/Ollama 推理，严禁 AI 自行解除外发限制。",
            "L2 baseline: restricts inference strictly to local loopback Ollama / Apple Silicon MLX.",
            ConfigRiskLevel::L2Forbidden,
            false,
            false,
        ),
        meta_entry(
            &["security", "computer_use_self_tamper_lock"],
            "Computer Use 防自审批与鉴权硬锁",
            "Computer Use Anti-Self-Tamper Lock",
            "核心安全底线：永久禁止 AI 通过 RWI 操控 Nexus.app 审批弹窗、钥匙串或 Touch ID 鉴权框。",
            "L2 baseline: blocks AI from using RWI Computer Use to click Nexus approval dialogs, Keychain, or Touch ID.",
            ConfigRiskLevel::L2Forbidden,
            false,
            false,
        ),
        meta_entry(
            &["security", "command_blacklist"],
            "高危命令硬拦截黑名单",
            "High-Risk Command Denylist",
            "定义内核与策略层永不放行的危险指令模式。",
            "Kernel & policy denylist of destructive shell patterns that are unconditionally blocked.",
            ConfigRiskLevel::L2Forbidden,
            false,
            false,
        ),
        meta_entry(
            &["policy", "rules"],
            "L0/L1/L2 分级策略规则表",
            "L0/L1/L2 Policy Rule Table",
            "安全门禁根规则表，严禁 AI 自修改降级权限。",
            "Root L0/L1/L2 security classification table; immutable to AI/MCP.",
            ConfigRiskLevel::L2Forbidden,
            false,
            false,
        ),
        meta_entry(
            &["credentials"],
            "加密凭据信封库",
            "Encrypted Credential Envelope Vault",
            "API Key 与 OAuth 令牌分域信封存储（只写脱敏，严禁明文读取或导出）。",
            "Per-DEK XChaCha20-Poly1305 write-only credential vault; plaintext readback/export is strictly forbidden.",
            ConfigRiskLevel::L2Forbidden,
            true,
            false,
        ),
    ]
}

pub(crate) fn credential_leaf(path: &[String]) -> bool {
    matches!(path, [scope, _, field] if (scope == "providers" && field == "api_key") || (scope == "connectors" && field == "refresh_token"))
}

/// Resolves the highest risk tier touched by a config path.
pub fn classify_config_path(path: &[String]) -> Result<ConfigRiskLevel, VaultError> {
    if path.is_empty() {
        return Err(VaultError::UnknownConfigPath("<empty>".into()));
    }
    let first = path[0].as_str();
    if first == "credentials" || first == "policy" || credential_leaf(path) {
        return Ok(ConfigRiskLevel::L2Forbidden);
    }
    for meta in builtin_config_catalog() {
        if path == meta.path || (meta.risk_level == ConfigRiskLevel::L2Forbidden && path.starts_with(&meta.path)) {
            return Ok(meta.risk_level);
        }
    }
    if first == "security" {
        return Ok(ConfigRiskLevel::L2Forbidden);
    }
    Err(VaultError::UnknownConfigPath(path.join(".")))
}

/// Classifies a batch of `ConfigPatchOp`s by taking the maximum risk level across all ops.
pub fn classify_patch_ops(ops: &[ConfigPatchOp]) -> Result<ConfigRiskLevel, VaultError> {
    if ops.is_empty() {
        return Ok(ConfigRiskLevel::L0Safe);
    }
    let mut max_risk = ConfigRiskLevel::L0Safe;
    for op in ops {
        let path = match op {
            ConfigPatchOp::Set { path, .. } | ConfigPatchOp::Unset { path } => path,
        };
        let risk = classify_config_path(path)?;
        validate_op_value(op)?;
        if risk > max_risk {
            max_risk = risk;
        }
    }
    Ok(max_risk)
}

/// Normalizes `"system"` and `"auto"` theme values cleanly while accepting `"auto" | "system" | "dark" | "light"`.
pub fn normalize_theme_mode(raw: &str) -> Option<&'static str> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "auto" | "system" => Some("auto"),
        "dark" => Some("dark"),
        "light" => Some("light"),
        _ => None,
    }
}

/// Normalizes `"zh" | "zh-cn" | "zh_cn"` -> `"zh-CN"` and `"en" | "en-us" | "en_us"` -> `"en-US"`.
pub fn normalize_language_code(raw: &str) -> Option<&'static str> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "zh" | "zh-cn" | "zh_cn" | "zh-hans" | "cn" => Some("zh-CN"),
        "en" | "en-us" | "en_us" | "en-gb" => Some("en-US"),
        _ => None,
    }
}

/// Validates a GitHub `owner/repo` slug matching `[A-Za-z0-9._-]+/[A-Za-z0-9._-]+`
/// (rejecting empty segments, `.` / `..`, whitespace, or extra slashes).
pub fn is_valid_github_repo_slug(raw: &str) -> bool {
    let mut parts = raw.split('/');
    let Some(owner) = parts.next() else {
        return false;
    };
    let Some(repo) = parts.next() else {
        return false;
    };
    if parts.next().is_some() {
        return false;
    }
    let valid_seg = |seg: &str| {
        !seg.is_empty()
            && seg != "."
            && seg != ".."
            && seg
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
    };
    valid_seg(owner) && valid_seg(repo)
}

fn is_forbidden_antigravity_model(model: &str) -> bool {
    let lower = model.trim().to_ascii_lowercase();
    let is_ag_gemini = lower
        .strip_prefix("gemini-4-")
        .is_some_and(|suffix| matches!(suffix, "neon" | "carbon" | "hydrogen" | "argon"));
    let is_ag_claude = lower.starts_with("claude-") && lower.ends_with("-5-5");
    lower.contains("antigravity") || is_ag_gemini || is_ag_claude
}

fn validate_op_value(op: &ConfigPatchOp) -> Result<(), VaultError> {
    if let ConfigPatchOp::Unset { path } = op {
        let joined = path.join(".");
        if matches!(
            joined.as_str(),
            "ui.theme" | "permissions.default_mode" | "routing.session_primary"
        ) {
            return Err(VaultError::InvalidConfigValue {
                path: joined,
                reason: "required core configuration key cannot be unset".into(),
            });
        }
        return Ok(());
    }
    if let ConfigPatchOp::Set { path, value } = op {
        let joined = path.join(".");
        match joined.as_str() {
            "ui.theme" | "ui.appearance_mode" => {
                let Some(s) = value.as_str() else {
                    return Err(VaultError::InvalidConfigValue {
                        path: joined,
                        reason: "expected string (auto | system | dark | light)".into(),
                    });
                };
                if normalize_theme_mode(s).is_none() {
                    return Err(VaultError::InvalidConfigValue {
                        path: joined,
                        reason: format!("unsupported theme '{s}' (expected auto | system | dark | light)"),
                    });
                }
            }
            "ui.language" => {
                let Some(s) = value.as_str() else {
                    return Err(VaultError::InvalidConfigValue {
                        path: joined,
                        reason: "expected string (zh-CN | en-US)".into(),
                    });
                };
                if normalize_language_code(s).is_none() {
                    return Err(VaultError::InvalidConfigValue {
                        path: joined,
                        reason: format!("unsupported language '{s}' (expected zh-CN | en-US)"),
                    });
                }
            }
            "ui.font_size" => {
                let Some(n) = value.as_u64() else {
                    return Err(VaultError::InvalidConfigValue {
                        path: joined,
                        reason: "expected integer 10..=28".into(),
                    });
                };
                if !(10..=28).contains(&n) {
                    return Err(VaultError::InvalidConfigValue {
                        path: joined,
                        reason: format!("font_size {n} out of range 10..=28"),
                    });
                }
            }
            "context.compaction_threshold_pct" => {
                let Some(n) = value.as_u64() else {
                    return Err(VaultError::InvalidConfigValue {
                        path: joined,
                        reason: "expected integer 50..=95".into(),
                    });
                };
                if !(50..=95).contains(&n) {
                    return Err(VaultError::InvalidConfigValue {
                        path: joined,
                        reason: format!("threshold {n} out of range 50..=95"),
                    });
                }
            }
            "security.sandbox_enabled"
            | "security.allow_unconfirmed_high_risk"
            | "security.offline_local_only"
            | "security.computer_use_self_tamper_lock"
            | "computer_use.enabled"
            | "computer_use.live_hud_default"
                if !value.is_boolean() =>
            {
                return Err(VaultError::InvalidConfigValue {
                    path: joined,
                    reason: "expected boolean".into(),
                });
            }
            "ui.theme_preset" => {
                let Some(s) = value.as_str() else {
                    return Err(VaultError::InvalidConfigValue {
                        path: joined,
                        reason: "expected string theme preset".into(),
                    });
                };
                if !matches!(
                    s,
                    "tahoe-glass" | "linear-carbon" | "tokyo-night" | "paper-light" | "solarized"
                ) {
                    return Err(VaultError::InvalidConfigValue {
                        path: joined,
                        reason: format!("unsupported theme_preset '{s}'"),
                    });
                }
            }
            "ui.density"
                if !matches!(value.as_str(), Some("comfortable" | "compact")) =>
            {
                return Err(VaultError::InvalidConfigValue {
                    path: joined,
                    reason: "expected 'comfortable' or 'compact'".into(),
                });
            }
            "ui.composer_density"
                if !matches!(value.as_str(), Some("compact" | "comfortable" | "spacious")) =>
            {
                return Err(VaultError::InvalidConfigValue {
                    path: joined,
                    reason: "expected 'compact', 'comfortable', or 'spacious'".into(),
                });
            }
            "ui.material"
                if !matches!(value.as_str(), Some("liquid-glass" | "neural-console")) =>
            {
                return Err(VaultError::InvalidConfigValue {
                    path: joined,
                    reason: "expected 'liquid-glass' or 'neural-console'".into(),
                });
            }
            "ui.focus_style"
                if !matches!(
                    value.as_str(),
                    Some("pill" | "subtle-glow" | "none" | "minimal" | "glow" | "ring")
                ) =>
            {
                return Err(VaultError::InvalidConfigValue {
                    path: joined,
                    reason: "expected 'pill', 'subtle-glow', 'none', 'minimal', 'glow', or 'ring'"
                        .into(),
                });
            }
            "ui.reduce_motion"
            | "git.worktree_by_default"
            | "git.auto_prune_merged"
            | "feedback.auto_prompt_on_crash"
            | "daemon.enforce_apfs"
                if !value.is_boolean() =>
            {
                return Err(VaultError::InvalidConfigValue {
                    path: joined,
                    reason: "expected boolean".into(),
                });
            }
            "feedback.github_repo" => {
                let Some(s) = value.as_str() else {
                    return Err(VaultError::InvalidConfigValue {
                        path: joined,
                        reason: "expected GitHub repo slug string `owner/repo`".into(),
                    });
                };
                if !is_valid_github_repo_slug(s) {
                    return Err(VaultError::InvalidConfigValue {
                        path: joined,
                        reason: format!(
                            "invalid GitHub repo slug '{s}' (expected [A-Za-z0-9._-]+/[A-Za-z0-9._-]+)"
                        ),
                    });
                }
            }
            "ui.performance_profile"
                if !matches!(
                    value.as_str(),
                    Some("eco_battery" | "balanced_flagship" | "geek_max" | "custom")
                ) =>
            {
                return Err(VaultError::InvalidConfigValue {
                    path: joined,
                    reason: "expected 'eco_battery', 'balanced_flagship', 'geek_max', or 'custom'"
                        .into(),
                });
            }
            "ui.gpu_budget" if !matches!(value.as_str(), Some("low" | "balanced" | "high")) => {
                return Err(VaultError::InvalidConfigValue {
                    path: joined,
                    reason: "expected 'low', 'balanced', or 'high'".into(),
                });
            }
            "ui.wallpaper.startup" | "ui.wallpaper.project_init" | "ui.wallpaper.workspace" => {
                let Some(obj) = value.as_object() else {
                    return Err(VaultError::InvalidConfigValue {
                        path: joined,
                        reason: "expected wallpaper JSON object".into(),
                    });
                };
                if let Some(mode) = obj.get("mode").and_then(|v| v.as_str())
                    && !matches!(
                        mode,
                        "none" | "solid" | "gradient" | "image" | "video" | "canvas"
                    )
                {
                    return Err(VaultError::InvalidConfigValue {
                        path: joined,
                        reason: format!(
                            "unsupported wallpaper mode '{mode}' (expected none | solid | gradient | image | video | canvas)"
                        ),
                    });
                }
            }
            "git.default_branch" => {
                let Some(s) = value.as_str() else {
                    return Err(VaultError::InvalidConfigValue {
                        path: joined,
                        reason: "expected non-empty branch name string".into(),
                    });
                };
                let trimmed = s.trim();
                if trimmed.is_empty()
                    || trimmed.starts_with('-')
                    || trimmed.contains("..")
                    || trimmed.contains('\0')
                {
                    return Err(VaultError::InvalidConfigValue {
                        path: joined,
                        reason: format!("invalid default branch name '{s}'"),
                    });
                }
            }
            "daemon.socket_dir" | "daemon.pty_shim_socket" | "telemetry.otlp_endpoint"
                if !value.is_string() && !value.is_null() =>
            {
                return Err(VaultError::InvalidConfigValue {
                    path: joined,
                    reason: "expected string or null".into(),
                });
            }
            "permissions.default_mode"
                if !matches!(
                    value.as_str(),
                    Some("plan" | "ask" | "auto_edit" | "full_access")
                ) =>
            {
                return Err(VaultError::InvalidConfigValue {
                    path: joined,
                    reason: "expected plan | ask | auto_edit | full_access".into(),
                });
            }
            "routing.session_primary"
            | "routing.subagent_explore"
            | "routing.subagent_code"
            | "routing.subagent_review" => {
                let Some(s) = value.as_str() else {
                    return Err(VaultError::InvalidConfigValue {
                        path: joined,
                        reason: "expected model identifier string".into(),
                    });
                };
                if is_forbidden_antigravity_model(s) {
                    return Err(VaultError::InvalidConfigValue {
                        path: joined,
                        reason: format!("Antigravity model ID '{s}' is forbidden in Nexus routing"),
                    });
                }
            }
            "routing.fallback_chain" => {
                let Some(arr) = value.as_array() else {
                    return Err(VaultError::InvalidConfigValue {
                        path: joined,
                        reason: "expected array of model identifier strings".into(),
                    });
                };
                for item in arr {
                    let Some(s) = item.as_str() else {
                        return Err(VaultError::InvalidConfigValue {
                            path: joined,
                            reason: "fallback_chain elements must be strings".into(),
                        });
                    };
                    if is_forbidden_antigravity_model(s) {
                        return Err(VaultError::InvalidConfigValue {
                            path: joined,
                            reason: format!("Antigravity model ID '{s}' is forbidden in routing.fallback_chain"),
                        });
                    }
                }
            }
            "logging.level"
                if !matches!(
                    value.as_str(),
                    Some("trace" | "debug" | "info" | "warn" | "error")
                ) =>
            {
                return Err(VaultError::InvalidConfigValue {
                    path: joined,
                    reason: "expected trace | debug | info | warn | error".into(),
                });
            }
            "budget.max_session_tokens" if value.as_u64().is_none_or(|n| n == 0) => {
                return Err(VaultError::InvalidConfigValue {
                    path: joined,
                    reason: "expected positive integer".into(),
                });
            }
            "routing.max_retries" if value.as_u64().is_none_or(|n| n > 8) => {
                return Err(VaultError::InvalidConfigValue {
                    path: joined,
                    reason: "expected integer 0..=8".into(),
                });
            }
            "routing.circuit_breaker_threshold"
                if value.as_u64().is_none_or(|n| !(1..=10).contains(&n)) =>
            {
                return Err(VaultError::InvalidConfigValue {
                    path: joined,
                    reason: "expected integer 1..=10".into(),
                });
            }
            "rag.top_k" if value.as_u64().is_none_or(|n| !(1..=32).contains(&n)) => {
                return Err(VaultError::InvalidConfigValue {
                    path: joined,
                    reason: "expected integer 1..=32".into(),
                });
            }
            "rag.rerank_enabled" if !value.is_boolean() => {
                return Err(VaultError::InvalidConfigValue {
                    path: joined,
                    reason: "expected boolean".into(),
                });
            }
            "computer_use.preferred_substrate" => {
                let Some(s) = value.as_str() else {
                    return Err(VaultError::InvalidConfigValue {
                        path: joined,
                        reason: "expected string (rwi)".into(),
                    });
                };
                if s != "rwi" {
                    return Err(VaultError::InvalidConfigValue {
                        path: joined,
                        reason: format!(
                            "unsupported computer_use substrate '{s}' (canonical native substrate is 'rwi')"
                        ),
                    });
                }
            }
            _ => {}
        }
    }
    Ok(())
}

/// Maps a top-level path segment into one of the isolated encrypted domains in `vault.nxcfg`.
pub(crate) fn domain_for_path(path: &[String]) -> &'static str {
    match path.first().map(String::as_str) {
        Some("routing") => "routing",
        Some("mcp" | "plugins" | "providers" | "network" | "budget") => "extensions_l1",
        Some("computer_use")
            if matches!(
                path.get(1).map(String::as_str),
                Some("rwi_binary_path" | "rwi_profile_path")
            ) =>
        {
            "extensions_l1"
        }
        Some("security") if path.get(1).map(String::as_str) == Some("allowed_paths") => {
            "extensions_l1"
        }
        Some("security" | "policy") => "security_l2",
        Some("credentials") => "credentials",
        _ => "general",
    }
}

/// Finds the canonical explainable metadata for a dot-path (`["ui", "theme"]`).
pub fn explain_config_path(path: &[String]) -> Option<ConfigFieldMeta> {
    builtin_config_catalog().into_iter().find(|meta| {
        path == meta.path || (path.len() > meta.path.len() && path.starts_with(&meta.path))
    })
}

/// Returns the canonical `ConfigApplyMode` (`HotReload` or `RestartRequired`) for a config path.
pub fn apply_mode_for_path(path: &[String]) -> ConfigApplyMode {
    if let Some(meta) = explain_config_path(path) {
        return meta.apply_mode;
    }
    match path.first().map(String::as_str) {
        Some("daemon" | "telemetry" | "network" | "security" | "policy" | "credentials") => {
            ConfigApplyMode::RestartRequired
        }
        _ => ConfigApplyMode::HotReload,
    }
}

#[test]
fn protected_config_paths_are_not_l0() {
    for name in ["providers.fixture.api_key", "connectors.fixture.refresh_token", "permissions.default_mode"] {
        let path: Vec<_> = name.split('.').map(str::to_owned).collect();
        assert_ne!(classify_config_path(&path).unwrap(), ConfigRiskLevel::L0Safe);
    }
}
