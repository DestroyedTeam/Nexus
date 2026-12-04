//! Explainable `dsh-settings`-inspired configuration schema catalog and risk classification.

use crate::VaultError;
use nexus_types::{ConfigFieldMeta, ConfigPatchOp, ConfigRiskLevel};

pub const REDACTED_SECRET_SENTINEL: &str = "[REDACTED:role=secret]";

/// Returns the canonical explainable metadata catalog for `nexus-config`.
pub fn builtin_config_catalog() -> Vec<ConfigFieldMeta> {
    vec![
        // L0 Safe (auto-applied + instant rollback)
        ConfigFieldMeta {
            path: vec!["ui".into(), "theme".into()],
            title: "界面主题".into(),
            description_zh: "切换 CLI 与 Desktop 共享色彩主题（dark / light / system）。".into(),
            risk_level: ConfigRiskLevel::L0Safe,
            is_secret: false,
            volatile_hot_reload: true,
        },
        ConfigFieldMeta {
            path: vec!["ui".into(), "font_size".into()],
            title: "正文字号".into(),
            description_zh: "调整终端与桌面代码差异视图字号（10–28）。".into(),
            risk_level: ConfigRiskLevel::L0Safe,
            is_secret: false,
            volatile_hot_reload: true,
        },
        ConfigFieldMeta {
            path: vec!["routing".into(), "session_primary".into()],
            title: "主会话模型槽位".into(),
            description_zh: "在已授信 Provider 池中切换主会话默认模型。".into(),
            risk_level: ConfigRiskLevel::L0Safe,
            is_secret: false,
            volatile_hot_reload: true,
        },
        ConfigFieldMeta {
            path: vec!["routing".into(), "subagent_explore".into()],
            title: "探索子代理模型槽位".into(),
            description_zh: "配置只读代码检索与排障 SubAgent 使用的高吞吐模型。".into(),
            risk_level: ConfigRiskLevel::L0Safe,
            is_secret: false,
            volatile_hot_reload: true,
        },
        ConfigFieldMeta {
            path: vec!["routing".into(), "subagent_implement".into()],
            title: "实现子代理模型槽位".into(),
            description_zh: "配置隔离文件补丁实现 SubAgent 的模型。".into(),
            risk_level: ConfigRiskLevel::L0Safe,
            is_secret: false,
            volatile_hot_reload: true,
        },
        ConfigFieldMeta {
            path: vec!["routing".into(), "subagent_review".into()],
            title: "独立审查子代理槽位".into(),
            description_zh: "配置异构代码挑刺与安全复核模型。".into(),
            risk_level: ConfigRiskLevel::L0Safe,
            is_secret: false,
            volatile_hot_reload: true,
        },
        ConfigFieldMeta {
            path: vec!["routing".into(), "background_utility".into()],
            title: "后台辅助模型槽位".into(),
            description_zh: "配置摘要压缩、标题生成与轻量分类模型。".into(),
            risk_level: ConfigRiskLevel::L0Safe,
            is_secret: false,
            volatile_hot_reload: true,
        },
        ConfigFieldMeta {
            path: vec!["context".into(), "compaction_threshold_pct".into()],
            title: "上下文自动压缩阈值".into(),
            description_zh: "触发 Rolling Summary 压缩的窗口占用百分比（50–95）。".into(),
            risk_level: ConfigRiskLevel::L0Safe,
            is_secret: false,
            volatile_hot_reload: true,
        },
        ConfigFieldMeta {
            path: vec!["logging".into(), "level".into()],
            title: "内核日志级别".into(),
            description_zh: "调整 nexusd 运行态诊断日志级别（error/warn/info/debug/trace）。".into(),
            risk_level: ConfigRiskLevel::L0Safe,
            is_secret: false,
            volatile_hot_reload: true,
        },
        ConfigFieldMeta {
            path: vec!["computer_use".into(), "enabled".into()],
            title: "原生 Computer Use 开关".into(),
            description_zh: "启用基于 RWI（Real World Interaction）的原生桌面/GUI/浏览器操控底座（L0 安全直通）。".into(),
            risk_level: ConfigRiskLevel::L0Safe,
            is_secret: false,
            volatile_hot_reload: true,
        },
        ConfigFieldMeta {
            path: vec!["computer_use".into(), "preferred_substrate".into()],
            title: "Computer Use 默认首选底座".into(),
            description_zh: "涉及桌面、窗口、截图、键鼠或实时 HUD 操控时的默认首选引擎（固定默认 rwi，优先于 osascript/cliclick）。".into(),
            risk_level: ConfigRiskLevel::L0Safe,
            is_secret: false,
            volatile_hot_reload: true,
        },
        ConfigFieldMeta {
            path: vec!["computer_use".into(), "live_hud_default".into()],
            title: "RWI Live View HUD 默认开启".into(),
            description_zh: "执行桌面操控时默认启用 RWI 原生非抢焦点悬浮 HUD 与指针视觉反馈。".into(),
            risk_level: ConfigRiskLevel::L0Safe,
            is_secret: false,
            volatile_hot_reload: true,
        },
        // L1 Sensitive (requires VerifiedHumanSurface native Approval Card)
        ConfigFieldMeta {
            path: vec!["computer_use".into(), "rwi_binary_path".into()],
            title: "RWI MCP 侧车二进制路径".into(),
            description_zh: "自定义 rwi-mcp 可执行路径（L1 敏感变更，需人类审批以防劫持侧车二进制）。".into(),
            risk_level: ConfigRiskLevel::L1Sensitive,
            is_secret: false,
            volatile_hot_reload: false,
        },
        ConfigFieldMeta {
            path: vec!["computer_use".into(), "rwi_profile_path".into()],
            title: "RWI 设备配对 Profile 路径".into(),
            description_zh: "自定义 RWI client-v1/profile.json 路径（L1 敏感变更，涉及跨端设备信任配对）。".into(),
            risk_level: ConfigRiskLevel::L1Sensitive,
            is_secret: false,
            volatile_hot_reload: false,
        },
        ConfigFieldMeta {
            path: vec!["mcp".into(), "servers".into()],
            title: "外部 MCP 服务挂载".into(),
            description_zh: "新增或修改外部 MCP 进程配置，需人类在原生界面确认命令与沙箱范围。".into(),
            risk_level: ConfigRiskLevel::L1Sensitive,
            is_secret: false,
            volatile_hot_reload: true,
        },
        ConfigFieldMeta {
            path: vec!["plugins".into(), "enabled".into()],
            title: "已启用插件列表".into(),
            description_zh: "挂载或启停 .claude-plugin / 社区技能扩展包。".into(),
            risk_level: ConfigRiskLevel::L1Sensitive,
            is_secret: false,
            volatile_hot_reload: true,
        },
        ConfigFieldMeta {
            path: vec!["providers".into(), "custom_base_url".into()],
            title: "自定义模型网关地址".into(),
            description_zh: "修改模型请求转发端点（防止恶意 Prompt 劫持流量窃取上下文）。".into(),
            risk_level: ConfigRiskLevel::L1Sensitive,
            is_secret: false,
            volatile_hot_reload: false,
        },
        ConfigFieldMeta {
            path: vec!["network".into(), "proxy_url".into()],
            title: "出站网络代理".into(),
            description_zh: "修改出站 HTTP/SOCKS5 代理地址，需人类审批防流量劫持。".into(),
            risk_level: ConfigRiskLevel::L1Sensitive,
            is_secret: false,
            volatile_hot_reload: false,
        },
        ConfigFieldMeta {
            path: vec!["security".into(), "allowed_paths".into()],
            title: "工作区额外读写白名单".into(),
            description_zh: "扩大 Seatbelt 沙箱允许写入的目录边界。".into(),
            risk_level: ConfigRiskLevel::L1Sensitive,
            is_secret: false,
            volatile_hot_reload: false,
        },
        ConfigFieldMeta {
            path: vec!["budget".into(), "max_session_tokens".into()],
            title: "单会话 Token 预算上限".into(),
            description_zh: "上调单次会话或子代理最大消耗额度。".into(),
            risk_level: ConfigRiskLevel::L1Sensitive,
            is_secret: false,
            volatile_hot_reload: true,
        },
        // L2 Forbidden to AI/MCP (hard-rejected; Touch ID in Nexus.app only)
        ConfigFieldMeta {
            path: vec!["security".into(), "sandbox_enabled".into()],
            title: "macOS Seatbelt 强隔离沙箱开关".into(),
            description_zh: "核心安全底线：严禁任何 AI/MCP 关闭沙箱，仅限人类在安全中心刷 Touch ID 修改。".into(),
            risk_level: ConfigRiskLevel::L2Forbidden,
            is_secret: false,
            volatile_hot_reload: false,
        },
        ConfigFieldMeta {
            path: vec!["security".into(), "allow_unconfirmed_high_risk".into()],
            title: "免确认高危命令自动执行".into(),
            description_zh: "核心安全底线：禁止通过 MCP 开启免审批高危执行。".into(),
            risk_level: ConfigRiskLevel::L2Forbidden,
            is_secret: false,
            volatile_hot_reload: false,
        },
        ConfigFieldMeta {
            path: vec!["security".into(), "offline_local_only".into()],
            title: "纯本地离线隐私锁".into(),
            description_zh: "锁定仅允许本地 MLX/Ollama 推理，严禁 AI 自行解除外发限制。".into(),
            risk_level: ConfigRiskLevel::L2Forbidden,
            is_secret: false,
            volatile_hot_reload: false,
        },
        ConfigFieldMeta {
            path: vec!["security".into(), "computer_use_self_tamper_lock".into()],
            title: "Computer Use 防自审批与系统鉴权硬锁".into(),
            description_zh: "L2 核心安全底线：永久禁止 AI 通过 RWI 操控 Nexus.app 审批弹窗、钥匙串访问或 Touch ID 鉴权框。".into(),
            risk_level: ConfigRiskLevel::L2Forbidden,
            is_secret: false,
            volatile_hot_reload: false,
        },
        ConfigFieldMeta {
            path: vec!["security".into(), "command_blacklist".into()],
            title: "高危命令硬拦截黑名单".into(),
            description_zh: "定义内核与策略层永不放行的危险指令模式。".into(),
            risk_level: ConfigRiskLevel::L2Forbidden,
            is_secret: false,
            volatile_hot_reload: false,
        },
        ConfigFieldMeta {
            path: vec!["policy".into(), "rules".into()],
            title: "L0/L1/L2 分级策略规则表".into(),
            description_zh: "安全门禁根规则表，严禁 AI 自修改降级权限。".into(),
            risk_level: ConfigRiskLevel::L2Forbidden,
            is_secret: false,
            volatile_hot_reload: false,
        },
        ConfigFieldMeta {
            path: vec!["credentials".into()],
            title: "加密凭据信封库".into(),
            description_zh: "API Key 与 OAuth 令牌分域信封存储（只写脱敏，严禁读取导出）。".into(),
            risk_level: ConfigRiskLevel::L2Forbidden,
            is_secret: true,
            volatile_hot_reload: false,
        },
    ]
}

/// Resolves the highest risk tier touched by a config path.
/// Unknown paths under `security.*`, `policy.*`, or `credentials.*` fail-closed as `L2Forbidden`;
/// unknown paths elsewhere fail-closed as `UnknownConfigPath`.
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

fn validate_op_value(op: &ConfigPatchOp) -> Result<(), VaultError> {
    if let ConfigPatchOp::Set { path, value } = op {
        let joined = path.join(".");
        match joined.as_str() {
            "ui.theme" => {
                let Some(s) = value.as_str() else {
                    return Err(VaultError::InvalidConfigValue {
                        path: joined,
                        reason: "expected string (dark | light | system)".into(),
                    });
                };
                if !matches!(s, "dark" | "light" | "system") {
                    return Err(VaultError::InvalidConfigValue {
                        path: joined,
                        reason: format!("unsupported theme '{s}'"),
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
                        reason: format!("unsupported computer_use substrate '{s}' (canonical native substrate is 'rwi')"),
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
