//! Explainable `dsh-settings`-inspired bilingual (`zh-CN` + `en-US`) configuration schema
//! catalog and L0/L1/L2 risk classification.

use crate::VaultError;
use nexus_types::{ConfigFieldMeta, ConfigPatchOp, ConfigRiskLevel};

pub const REDACTED_SECRET_SENTINEL: &str = "[REDACTED:role=secret]";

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
    ConfigFieldMeta {
        path: path.iter().map(|s| (*s).to_string()).collect(),
        title: title_zh.to_string(),
        title_en: title_en.to_string(),
        description_zh: desc_zh.to_string(),
        description_en: desc_en.to_string(),
        risk_level,
        is_secret,
        volatile_hot_reload,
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
            "新增或修改外部 MCP 进程配置，需人工确认命令与沙箱边界。",
            "Add or modify external MCP server processes (requires human confirmation of command & sandbox).",
            ConfigRiskLevel::L1Sensitive,
            false,
            true,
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

/// Resolves the highest risk tier touched by a config path.
pub fn classify_config_path(path: &[String]) -> Result<ConfigRiskLevel, VaultError> {
    if path.is_empty() {
        return Err(VaultError::UnknownConfigPath("<empty>".into()));
    }
    let first = path[0].as_str();
    if first == "credentials" || first == "policy" {
        return Ok(ConfigRiskLevel::L2Forbidden);
    }
    for meta in builtin_config_catalog() {
        if path == meta.path || (path.len() > meta.path.len() && path.starts_with(&meta.path)) {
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

fn validate_op_value(op: &ConfigPatchOp) -> Result<(), VaultError> {
    if let ConfigPatchOp::Set { path, value } = op {
        let joined = path.join(".");
        match joined.as_str() {
            "ui.theme" => {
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
