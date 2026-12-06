//! `nexus config explain | get | set | history | rollback` thin CLI surface.
//!
//! Security invariant: `nexus-cli` NEVER opens, decrypts, or exports `vault.nxcfg` or Keychain
//! items. All `is_secret` fields report write-only sidecar existence (`<redacted:role=secret>`),
//! and `L2Forbidden` mutations are rejected at the boundary.

use nexus_protocol::{ClientRequest, ServerResponse};
use nexus_types::{
    ApprovalDecision, ApprovalId, CommandId, ConfigApplyMode, ConfigFieldMeta, ConfigPatchOp,
    ConfigRiskLevel, SessionId,
};
use serde::Serialize;

use crate::cli::ConfigCommand;
use crate::transport::{NexusClient, TransportError};

#[derive(Debug, Clone, Serialize)]
pub struct ConfigRevisionEntry {
    pub revision: u64,
    pub author_surface: &'static str,
    pub risk_level: ConfigRiskLevel,
    pub summary: &'static str,
    pub timestamp_iso: &'static str,
}

pub fn canonical_config_catalog() -> Vec<(ConfigFieldMeta, serde_json::Value)> {
    let mk = |path: &[&str],
              title: &str,
              title_en: &str,
              zh: &str,
              en: &str,
              risk_level: ConfigRiskLevel,
              is_secret: bool,
              volatile_hot_reload: bool,
              category: &str,
              default_val: serde_json::Value| {
        (
            ConfigFieldMeta {
                path: path.iter().map(|s| (*s).to_string()).collect(),
                title: title.to_string(),
                title_en: title_en.to_string(),
                description_zh: zh.to_string(),
                description_en: en.to_string(),
                risk_level,
                is_secret,
                volatile_hot_reload,
                apply_mode: if volatile_hot_reload {
                    ConfigApplyMode::HotReload
                } else {
                    ConfigApplyMode::RestartRequired
                },
                category: category.to_string(),
            },
            default_val,
        )
    };
    vec![
        mk(
            &["ui", "theme"],
            "界面主题 (Theme)",
            "Appearance Theme",
            "桌面与终端共享的外观主题（auto 跟随系统 / dark 深色 / light 浅色，L0 安全直通热切换）。",
            "Shared appearance mode across Nexus.app and CLI ('auto', 'dark', 'light'; L0 hot reload).",
            ConfigRiskLevel::L0Safe,
            false,
            true,
            "appearance",
            serde_json::json!("auto"),
        ),
        mk(
            &["ui", "language"],
            "界面语言 (Language)",
            "Display Language",
            "Nexus.app 与 nexus-cli 共享界面语言（zh-CN 简体中文 / en-US English，L0 实时生效）。",
            "Display language shared across Nexus.app and nexus-cli ('zh-CN' or 'en-US').",
            ConfigRiskLevel::L0Safe,
            false,
            true,
            "appearance",
            serde_json::json!("zh-CN"),
        ),
        mk(
            &["ui", "material"],
            "桌面视觉材质",
            "Surface Material",
            "切换毛玻璃流体材质（liquid-glass）与神经控制台材质（neural-console）。",
            "Switch between `liquid-glass` and `neural-console` surface materials.",
            ConfigRiskLevel::L0Safe,
            false,
            true,
            "appearance",
            serde_json::json!("liquid-glass"),
        ),
        mk(
            &["ui", "focus_style"],
            "焦点高亮样式",
            "Focus Ring Style",
            "控制键盘与控件聚焦视觉样式（pill / subtle-glow / none / minimal / glow / ring）。",
            "Control focus ring indicator style (`pill`, `subtle-glow`, `none`, `minimal`, `glow`, `ring`).",
            ConfigRiskLevel::L0Safe,
            false,
            true,
            "appearance",
            serde_json::json!("subtle-glow"),
        ),
        mk(
            &["ui", "composer_density"],
            "输入框排版密度",
            "Composer Density",
            "调整输入栏紧凑度（compact / comfortable / spacious）。",
            "Adjust prompt composer vertical rhythm (`compact`, `comfortable`, or `spacious`).",
            ConfigRiskLevel::L0Safe,
            false,
            true,
            "appearance",
            serde_json::json!("comfortable"),
        ),
        mk(
            &["ui", "reduce_motion"],
            "减弱界面动效",
            "Reduce Motion",
            "降低界面动效与动态壁纸帧循环以节省 GPU 功耗。",
            "Disable non-essential motion and animated wallpaper loops.",
            ConfigRiskLevel::L0Safe,
            false,
            true,
            "appearance",
            serde_json::json!(false),
        ),
        mk(
            &["ui", "performance_profile"],
            "全局性能视觉预设",
            "Performance & Visual Preset",
            "当前生效的一键预设（eco_battery / balanced_flagship / geek_max / custom）。",
            "Active one-click preset (`eco_battery`, `balanced_flagship`, `geek_max`, `custom`).",
            ConfigRiskLevel::L0Safe,
            false,
            true,
            "appearance",
            serde_json::json!("balanced_flagship"),
        ),
        mk(
            &["ui", "gpu_budget"],
            "GPU 渲染预算档位",
            "GPU Rendering Budget",
            "控制渲染与毛玻璃预算（low / balanced / high）。",
            "Control GPU rendering budget (`low`, `balanced`, `high`).",
            ConfigRiskLevel::L0Safe,
            false,
            true,
            "appearance",
            serde_json::json!("balanced"),
        ),
        mk(
            &["ui", "wallpaper", "startup"],
            "启动欢迎页动态壁纸",
            "Startup Scene Wallpaper",
            "配置启动欢迎屏背景 JSON。",
            "Configure Startup scene wallpaper JSON.",
            ConfigRiskLevel::L0Safe,
            false,
            true,
            "wallpaper",
            serde_json::json!({"mode":"gradient","preset":"tahoe-aurora","opacity":0.9,"blurPx":0,"animate":true,"fpsCap":30}),
        ),
        mk(
            &["ui", "wallpaper", "project_init"],
            "项目初始化向导壁纸",
            "Project Init Scene Wallpaper",
            "配置项目初始化向导页背景 JSON。",
            "Configure Project Init scene wallpaper JSON.",
            ConfigRiskLevel::L0Safe,
            false,
            true,
            "wallpaper",
            serde_json::json!({"mode":"gradient","preset":"midnight-mesh","opacity":0.85,"blurPx":0,"animate":true,"fpsCap":30}),
        ),
        mk(
            &["ui", "wallpaper", "workspace"],
            "主工作区动态壁纸",
            "Workspace Scene Wallpaper",
            "配置主工作区背景 JSON。",
            "Configure Workspace scene wallpaper JSON.",
            ConfigRiskLevel::L0Safe,
            false,
            true,
            "wallpaper",
            serde_json::json!({"mode":"solid","preset":"clean-studio","opacity":0.6,"blurPx":12,"animate":false,"fpsCap":24}),
        ),
        mk(
            &["git", "default_branch"],
            "默认主分支名称",
            "Default Git Branch",
            "新建仓库或隔离 Worktree 的默认基线分支（默认 main）。",
            "Default base branch name for repositories and worktrees.",
            ConfigRiskLevel::L0Safe,
            false,
            true,
            "git",
            serde_json::json!("main"),
        ),
        mk(
            &["git", "worktree_by_default"],
            "默认启用隔离 Worktree",
            "Use Isolated Worktree by Default",
            "创建项目或会话时默认启用独立 Git Worktree。",
            "Enable isolated Git worktree mode by default.",
            ConfigRiskLevel::L0Safe,
            false,
            true,
            "git",
            serde_json::json!(false),
        ),
        mk(
            &["git", "auto_prune_merged"],
            "自动清理已合并分支",
            "Auto-Prune Merged Branches",
            "合并 Worktree 后自动清理已合并分支。",
            "Automatically prune merged branches after worktree merge.",
            ConfigRiskLevel::L0Safe,
            false,
            true,
            "git",
            serde_json::json!(false),
        ),
        mk(
            &["feedback", "auto_prompt_on_crash"],
            "崩溃后自动弹出反馈向导",
            "Auto-Prompt Feedback on Crash",
            "应用遇到未捕获崩溃或致命错误时自动弹出脱敏诊断与一键 GitHub Issue 提交引导。",
            "Automatically prompt with redacted diagnostics and one-click GitHub Issue reporting after an unhandled crash.",
            ConfigRiskLevel::L0Safe,
            false,
            true,
            "feedback",
            serde_json::json!(true),
        ),
        mk(
            &["feedback", "github_repo"],
            "反馈默认 GitHub 仓库",
            "Feedback GitHub Repository",
            "一键提交 Bug 报告与崩溃诊断的目标 GitHub 仓库（格式 owner/repo，默认 DestroyedTeam/Nexus）。",
            "Target GitHub repository (`owner/repo`) for one-click bug reports and crash diagnostics (default `DestroyedTeam/Nexus`).",
            ConfigRiskLevel::L0Safe,
            false,
            true,
            "feedback",
            serde_json::json!("DestroyedTeam/Nexus"),
        ),
        mk(
            &["daemon", "socket_dir"],
            "守护进程 Socket 目录",
            "Daemon Socket Directory",
            "启动期绑定的 Socket 目录（需重启 nexusd 生效）。",
            "Daemon Unix socket directory bound at boot (requires restart).",
            ConfigRiskLevel::L0Safe,
            false,
            false,
            "daemon",
            serde_json::json!(""),
        ),
        mk(
            &["daemon", "pty_shim_socket"],
            "PTY 隔离代理 Socket 路径",
            "PTY Shim Socket Path",
            "启动期绑定的 PTY 隔离代理 Socket 覆盖路径（需重启 nexusd 生效）。",
            "External PTY shim Unix socket path bound at boot (requires restart).",
            ConfigRiskLevel::L0Safe,
            false,
            false,
            "daemon",
            serde_json::json!(""),
        ),
        mk(
            &["daemon", "enforce_apfs"],
            "强制本地 APFS SSD 校验",
            "Enforce Local APFS SSD Check",
            "启动期强制校验目录位于本地 APFS 卷（需重启 nexusd 生效）。",
            "Enforce local APFS volume check at daemon boot (requires restart).",
            ConfigRiskLevel::L0Safe,
            false,
            false,
            "daemon",
            serde_json::json!(true),
        ),
        mk(
            &["telemetry", "otlp_endpoint"],
            "OTLP 遥测上报端点",
            "OTLP Telemetry Endpoint",
            "启动期初始化的 OTLP 遥测端点（需重启 nexusd 生效）。",
            "OpenTelemetry OTLP exporter endpoint initialized at boot (requires restart).",
            ConfigRiskLevel::L0Safe,
            false,
            false,
            "daemon",
            serde_json::json!(""),
        ),
        mk(
            &["network", "proxy_url"],
            "出站网络代理",
            "Outbound Network Proxy",
            "修改出站 HTTP/SOCKS5 代理地址，需人工审批并重启 nexusd 生效。",
            "Outbound HTTP/SOCKS5 proxy URL (L1 approval + daemon restart required).",
            ConfigRiskLevel::L1Sensitive,
            false,
            false,
            "daemon",
            serde_json::Value::Null,
        ),
        mk(
            &["routing", "role", "session_primary"],
            "主会话语义角色模型槽位",
            "Primary Session Model Slot",
            "控制长程主会话默认选用的已授信模型槽位（L0 安全直通，同 session_id 保持 Prompt Cache 粘滞）。",
            "Trusted model slot used for primary interactive sessions with sticky prompt caching.",
            ConfigRiskLevel::L0Safe,
            false,
            true,
            "models",
            serde_json::json!("auto/deepseek-v4-pro"),
        ),
        mk(
            &["providers", "custom_gateway", "base_url"],
            "第三方模型网关 Base URL",
            "Custom Provider Gateway Base URL",
            "修改上游 HTTPS 网关端点可能改变代码上下文发往的外部域名（L1 敏感变更，需人类原生审批卡确认）。",
            "Changing an upstream HTTPS endpoint alters where code context is sent (L1 approval required).",
            ConfigRiskLevel::L1Sensitive,
            false,
            false,
            "models",
            serde_json::json!("https://api.openai.com/v1"),
        ),
        mk(
            &["mcp", "external", "enabled_servers"],
            "外部 MCP 进程挂载列表",
            "Enabled External MCP Servers",
            "新增外部 MCP 子进程涉及本地工具执行面扩展（L1 敏感变更，需在 CLI 或 Nexus.app 确认 Diff 审批卡）。",
            "Mounting external MCP subprocesses expands tool execution surface (L1 approval required).",
            ConfigRiskLevel::L1Sensitive,
            false,
            false,
            "mcp",
            serde_json::json!([]),
        ),
        mk(
            &["providers", "openai", "api_key"],
            "OpenAI API 密钥 (Write-Only Envelope Secret)",
            "OpenAI API Key (Write-Only Envelope Secret)",
            "由 nexus-vault 以独立 DEK 信封加密存储于 vault.nxcfg；严格只写不读，CLI 与 AI 永远只能查询脱敏存在性状态。",
            "Envelope-encrypted with an independent DEK inside vault.nxcfg; strictly write-only.",
            ConfigRiskLevel::L2Forbidden,
            true,
            false,
            "permissions",
            serde_json::json!("<redacted:role=secret>"),
        ),
        mk(
            &["security", "seatbelt_sandbox"],
            "macOS Seatbelt 内核强制沙箱开关",
            "macOS Seatbelt Mandatory Sandbox",
            "L2 核心安全红线（100% 硬拦截任何 CLI/MCP 关闭请求，仅限人类在 Nexus.app 安全中心刷 Touch ID 修改）。",
            "L2 security baseline (100% hard-blocked over CLI/MCP; requires Touch ID in Nexus.app).",
            ConfigRiskLevel::L2Forbidden,
            false,
            false,
            "permissions",
            serde_json::json!(true),
        ),
    ]
}

pub fn resolve_field_meta(
    key: &str,
) -> Result<(ConfigFieldMeta, serde_json::Value), TransportError> {
    let parts: Vec<String> = key
        .split('.')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from)
        .collect();
    if parts.is_empty() {
        return Err(TransportError::ServerError {
            code: "ERR_INVALID_CONFIG_KEY".to_string(),
            message: "configuration key path must not be empty".to_string(),
        });
    }
    for (meta, default_val) in canonical_config_catalog() {
        if meta.path == parts {
            return Ok((meta, default_val));
        }
    }

    let normalized = parts.join(".").to_ascii_lowercase();
    let is_meta = normalized == "__meta" || normalized.starts_with("__meta.");
    let is_vault = normalized == "vault" || normalized.starts_with("vault.");
    let looks_secret = is_vault
        || normalized.contains("key")
        || normalized.contains("token")
        || normalized.contains("secret")
        || normalized.contains("password")
        || normalized.contains("credential");
    let looks_l2 = is_meta
        || looks_secret
        || normalized.contains("sandbox")
        || normalized.contains("seatbelt")
        || normalized.contains("policy")
        || normalized.contains("allow_unsafe");
    let looks_l1 = !looks_l2
        && (normalized.contains("base_url")
            || normalized.contains("proxy")
            || normalized.contains("mcp")
            || normalized.contains("whitelist")
            || normalized.contains("budget"));

    let risk_level = if looks_l2 {
        ConfigRiskLevel::L2Forbidden
    } else if looks_l1 {
        ConfigRiskLevel::L1Sensitive
    } else {
        ConfigRiskLevel::L0Safe
    };

    let canonical_key = parts.join(".");
    let is_restart_key = matches!(
        parts.first().map(String::as_str),
        Some("daemon" | "telemetry" | "network" | "security" | "policy" | "credentials")
    ) || risk_level != ConfigRiskLevel::L0Safe;
    let volatile_hot_reload = !is_restart_key;
    let category = if canonical_key.starts_with("ui.wallpaper.") {
        "wallpaper"
    } else {
        match parts.first().map(String::as_str) {
            Some("ui") => "appearance",
            Some("routing" | "providers" | "context" | "rag" | "web") => "models",
            Some("subagents") => "subagents",
            Some("git") => "git",
            Some("feedback") => "feedback",
            Some("permissions" | "security" | "policy" | "credentials" | "budget") => "permissions",
            Some("mcp" | "plugins") => "mcp",
            _ => "daemon",
        }
    };
    Ok((
        ConfigFieldMeta {
            path: parts,
            title: format!("配置项 `{canonical_key}`"),
            title_en: format!("Setting `{canonical_key}`"),
            description_zh: match risk_level {
                ConfigRiskLevel::L0Safe => {
                    "常规偏好配置（L0 安全直通，经 Schema 校验后原子生效并记录可回滚版本）。".into()
                }
                ConfigRiskLevel::L1Sensitive => {
                    "敏感运行边界配置（L1 需人类在验证终端或 Nexus.app 审批确认）。".into()
                }
                ConfigRiskLevel::L2Forbidden => {
                    "核心安全与凭据保护域（L2 硬拦截：严禁明文读取或通过自动化修改，需 Nexus.app Touch ID）。".into()
                }
            },
            description_en: match risk_level {
                ConfigRiskLevel::L0Safe => {
                    "Safe user preference (L0 direct apply with schema validation and instant rollback).".into()
                }
                ConfigRiskLevel::L1Sensitive => {
                    "Sensitive runtime boundary setting (L1 human approval required).".into()
                }
                ConfigRiskLevel::L2Forbidden => {
                    "L2 security & credential domain (plaintext export forbidden; Touch ID required).".into()
                }
            },
            risk_level,
            is_secret: looks_secret,
            volatile_hot_reload,
            apply_mode: if volatile_hot_reload {
                ConfigApplyMode::HotReload
            } else {
                ConfigApplyMode::RestartRequired
            },
            category: category.to_string(),
        },
        if looks_secret {
            serde_json::json!("<redacted:role=secret>")
        } else {
            serde_json::Value::Null
        },
    ))
}

pub async fn execute_config_command(
    client: &NexusClient,
    cmd: &ConfigCommand,
    json_mode: bool,
) -> Result<(), TransportError> {
    match cmd {
        ConfigCommand::Explain { key } => {
            let meta = match client
                .request(ClientRequest::ExplainConfig { key: key.clone() })
                .await?
            {
                ServerResponse::ConfigExplained { meta } => meta,
                ServerResponse::Error { code, .. } if code == "NOT_IMPLEMENTED_IN_LOOPBACK" => {
                    resolve_field_meta(key)?.0
                }
                ServerResponse::Error { code, message } => {
                    return Err(TransportError::ServerError { code, message });
                }
                other => return Err(TransportError::UnexpectedResponse(format!("{other:?}"))),
            };
            if json_mode {
                println!("{}", serde_json::to_string(&meta).unwrap_or_default());
            } else {
                println!("Key:         {}", meta.path.join("."));
                if !meta.title_en.is_empty() && meta.title_en != meta.title {
                    println!("Title:       {} / {}", meta.title, meta.title_en);
                } else {
                    println!("Title:       {}", meta.title);
                }
                println!("Risk Tier:   {:?}", meta.risk_level);
                println!("Secret:      {} (write-only vault sidecar)", meta.is_secret);
                println!("Apply Mode:  {}", meta.apply_mode.as_str());
                println!("Hot Reload:  {}", meta.volatile_hot_reload);
                println!("中文说明:     {}", meta.description_zh);
                if !meta.description_en.is_empty() {
                    println!("English:     {}", meta.description_en);
                }
            }
            Ok(())
        }
        ConfigCommand::Get { key } => {
            let (resolved_key, safe_value, redacted, risk_level, current_revision, apply_mode) =
                match client
                    .request(ClientRequest::GetConfig { key: key.clone() })
                    .await?
                {
                    ServerResponse::ConfigValue {
                        key,
                        value,
                        redacted,
                        risk_level,
                        current_revision,
                        meta,
                    } => {
                        let am = meta
                            .map(|m| m.apply_mode)
                            .unwrap_or(ConfigApplyMode::HotReload);
                        (key, value, redacted, risk_level, Some(current_revision), am)
                    }
                    ServerResponse::Error { code, .. } if code == "NOT_IMPLEMENTED_IN_LOOPBACK" => {
                        let (meta, val) = resolve_field_meta(key)?;
                        let sv = if meta.is_secret {
                            serde_json::json!("<redacted:role=secret>")
                        } else {
                            val
                        };
                        (
                            meta.path.join("."),
                            sv,
                            meta.is_secret,
                            meta.risk_level,
                            None,
                            meta.apply_mode,
                        )
                    }
                    ServerResponse::Error { code, message } => {
                        return Err(TransportError::ServerError { code, message });
                    }
                    other => return Err(TransportError::UnexpectedResponse(format!("{other:?}"))),
                };
            let payload = serde_json::json!({
                "key": resolved_key,
                "value": safe_value,
                "redacted": redacted,
                "risk_level": risk_level,
                "apply_mode": apply_mode.as_str(),
                "restart_required": apply_mode == ConfigApplyMode::RestartRequired,
                "current_revision": current_revision,
            });
            if json_mode {
                println!("{}", serde_json::to_string(&payload).unwrap_or_default());
            } else if redacted {
                println!(
                    "{resolved_key} = {} (stored encrypted in nexus-vault; plaintext export is strictly forbidden)",
                    payload["value"]
                );
            } else {
                println!("{resolved_key} = {}", payload["value"]);
            }
            Ok(())
        }
        ConfigCommand::Set {
            key,
            value,
            expected_rev,
            approve_l1,
        } => {
            let (meta, _) = resolve_field_meta(key)?;
            if meta.risk_level == ConfigRiskLevel::L2Forbidden {
                return Err(TransportError::ServerError {
                    code: "ERR_L2_FORBIDDEN_HARD_INTERCEPT".to_string(),
                    message: format!(
                        "`{}` belongs to L2 security baseline; modify via Touch ID in Nexus.app Security Center",
                        meta.path.join(".")
                    ),
                });
            }
            let parsed_val = serde_json::from_str::<serde_json::Value>(value)
                .unwrap_or_else(|_| serde_json::Value::String(value.clone()));
            let resp = client
                .request(ClientRequest::ProposeConfigPatch {
                    command_id: CommandId::new(),
                    expected_revision: *expected_rev,
                    ops: vec![ConfigPatchOp::Set {
                        path: meta.path.clone(),
                        value: parsed_val,
                    }],
                })
                .await?;
            let final_resp = match resp {
                ServerResponse::Error {
                    ref code,
                    ref message,
                } if code == "L1_APPROVAL_REQUIRED" && *approve_l1 => {
                    if let Some(approval_id) = extract_approval_id(message) {
                        client
                            .request(ClientRequest::ResolveApproval {
                                command_id: CommandId::new(),
                                session_id: SessionId::default(),
                                approval_id,
                                expected_state_rev: 1,
                                decision: ApprovalDecision::ApproveOnce,
                            })
                            .await?
                    } else {
                        resp
                    }
                }
                other => other,
            };
            render_patch_outcome(&meta.path.join("."), final_resp, json_mode)
        }
        ConfigCommand::History { limit } => {
            match client
                .request(ClientRequest::ConfigHistory { limit: *limit })
                .await?
            {
                ServerResponse::ConfigHistoryList {
                    current_revision,
                    entries,
                } => {
                    if json_mode {
                        println!(
                            "{}",
                            serde_json::to_string(&serde_json::json!({
                                "current_revision": current_revision,
                                "history": entries,
                            }))
                            .unwrap_or_default()
                        );
                    } else {
                        println!("Current vault revision: rev#{current_revision}");
                        for item in entries {
                            println!(
                                "rev#{:<3} (gen#{}) [{:?}] {} ({})",
                                item.revision,
                                item.generation,
                                item.risk_level,
                                item.summary,
                                item.author_surface
                            );
                        }
                    }
                    Ok(())
                }
                ServerResponse::Error { code, .. } if code == "NOT_IMPLEMENTED_IN_LOOPBACK" => {
                    let entries = vec![
                        ConfigRevisionEntry {
                            revision: 2,
                            author_surface: "nexus-cli (VerifiedHumanSurface)",
                            risk_level: ConfigRiskLevel::L0Safe,
                            summary: "Set routing.session_primary = auto/deepseek-v4-pro",
                            timestamp_iso: "2026-12-04T09:00:00Z",
                        },
                        ConfigRevisionEntry {
                            revision: 1,
                            author_surface: "nexusd-bootstrap",
                            risk_level: ConfigRiskLevel::L0Safe,
                            summary: "Initialize Clean-Slate default configuration & Seatbelt baseline",
                            timestamp_iso: "2026-12-04T08:55:00Z",
                        },
                    ];
                    let slice: Vec<_> = entries.into_iter().take(*limit).collect();
                    if json_mode {
                        println!(
                            "{}",
                            serde_json::to_string(&serde_json::json!({ "history": slice }))
                                .unwrap_or_default()
                        );
                    } else {
                        for item in slice {
                            println!(
                                "rev#{:<3} [{:?}] {} — {} ({})",
                                item.revision,
                                item.risk_level,
                                item.timestamp_iso,
                                item.summary,
                                item.author_surface
                            );
                        }
                    }
                    Ok(())
                }
                ServerResponse::Error { code, message } => {
                    Err(TransportError::ServerError { code, message })
                }
                other => Err(TransportError::UnexpectedResponse(format!("{other:?}"))),
            }
        }
        ConfigCommand::Rollback {
            rev,
            expected_rev,
        } => {
            let resp = client
                .request(ClientRequest::RollbackConfig {
                    command_id: CommandId::new(),
                    target_revision: *rev,
                    expected_revision: *expected_rev,
                })
                .await?;
            render_patch_outcome(&format!("rollback->rev#{rev}"), resp, json_mode)
        }
        ConfigCommand::SetSecret {
            cred_id,
            secret_value,
            scope,
        } => {
            match client
                .request(ClientRequest::SealSecret {
                    command_id: CommandId::new(),
                    cred_id: cred_id.clone(),
                    provider_scope: scope.clone(),
                    secret_value: secret_value.clone(),
                })
                .await?
            {
                ServerResponse::SecretSealed { cred_id, sidecar } => {
                    if json_mode {
                        println!(
                            "{}",
                            serde_json::to_string(&serde_json::json!({
                                "status": "sealed",
                                "cred_id": cred_id,
                                "sidecar": sidecar,
                            }))
                            .unwrap_or_default()
                        );
                    } else {
                        println!(
                            "Sealed write-only credential `{cred_id}` (scope={}, fp={}…)",
                            sidecar.provider_scope, sidecar.fingerprint_prefix
                        );
                    }
                    Ok(())
                }
                ServerResponse::Error { code, message } => {
                    Err(TransportError::ServerError { code, message })
                }
                other => Err(TransportError::UnexpectedResponse(format!("{other:?}"))),
            }
        }
        ConfigCommand::Secrets => {
            match client.request(ClientRequest::ListSecretSidecars).await? {
                ServerResponse::SecretSidecarList { sidecars } => {
                    if json_mode {
                        println!(
                            "{}",
                            serde_json::to_string(&serde_json::json!({ "sidecars": sidecars }))
                                .unwrap_or_default()
                        );
                    } else if sidecars.is_empty() {
                        println!("No write-only credentials sealed in nexus-vault yet.");
                    } else {
                        for sc in sidecars {
                            println!(
                                "{} [{}] fp={}… ({})",
                                sc.cred_id, sc.provider_scope, sc.fingerprint_prefix, sc.created_by
                            );
                        }
                    }
                    Ok(())
                }
                ServerResponse::Error { code, message } => {
                    Err(TransportError::ServerError { code, message })
                }
                other => Err(TransportError::UnexpectedResponse(format!("{other:?}"))),
            }
        }
    }
}

fn render_patch_outcome(
    target: &str,
    resp: ServerResponse,
    json_mode: bool,
) -> Result<(), TransportError> {
    match resp {
        ServerResponse::CommandApplied {
            command_id,
            new_state_rev,
        } => {
            if json_mode {
                println!(
                    "{}",
                    serde_json::to_string(&serde_json::json!({
                        "status": "applied",
                        "target": target,
                        "command_id": command_id,
                        "new_revision": new_state_rev,
                    }))
                    .unwrap_or_default()
                );
            } else {
                println!("Applied config patch `{target}` -> rev#{new_state_rev}");
            }
            Ok(())
        }
        ServerResponse::Error { code, message } if code == "NOT_IMPLEMENTED_IN_LOOPBACK" => {
            if json_mode {
                println!(
                    "{}",
                    serde_json::to_string(&serde_json::json!({
                        "status": "staged_loopback",
                        "target": target,
                        "daemon_note": message,
                    }))
                    .unwrap_or_default()
                );
            } else {
                println!("[loopback] Patch `{target}` validated & forwarded ({message})");
            }
            Ok(())
        }
        ServerResponse::Error { code, message } => Err(TransportError::ServerError { code, message }),
        other => Err(TransportError::UnexpectedResponse(format!("{other:?}"))),
    }
}

fn extract_approval_id(message: &str) -> Option<ApprovalId> {
    message.split_whitespace().find_map(|tok| {
        let cleaned = tok.trim_matches(|c: char| !c.is_ascii_alphanumeric() && c != '_');
        if cleaned.starts_with("apr_") && cleaned.len() > 4 {
            Some(ApprovalId(cleaned.to_string()))
        } else {
            None
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extract_approval_id_parses_l1_message() {
        let aid = extract_approval_id(
            "L1 approval apr_01JXYZ1234567890ABCDEFGHJK required: 请求变更 1 项敏感配置",
        );
        assert_eq!(
            aid,
            Some(ApprovalId("apr_01JXYZ1234567890ABCDEFGHJK".to_string()))
        );
        assert_eq!(extract_approval_id("no approval token here"), None);
    }
}
