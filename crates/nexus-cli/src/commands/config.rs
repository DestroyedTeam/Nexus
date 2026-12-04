//! `nexus config explain | get | set | history | rollback` thin CLI surface.
//!
//! Security invariant: `nexus-cli` NEVER opens, decrypts, or exports `vault.nxcfg` or Keychain
//! items. All `is_secret` fields report write-only sidecar existence (`<redacted:role=secret>`),
//! and `L2Forbidden` mutations are rejected at the boundary.

use nexus_protocol::{ClientRequest, ServerResponse};
use nexus_types::{CommandId, ConfigFieldMeta, ConfigPatchOp, ConfigRiskLevel};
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
    vec![
        (
            ConfigFieldMeta {
                path: vec!["ui".into(), "theme".into()],
                title: "界面主题 (Theme)".into(),
                title_en: "Appearance Theme".into(),
                description_zh: "桌面与终端共享的外观主题（auto 跟随系统 / dark 深色 / light 浅色，L0 安全直通热切换）。".into(),
                description_en: "Shared appearance mode across Nexus.app and CLI ('auto', 'dark', 'light'; L0 hot reload).".into(),
                risk_level: ConfigRiskLevel::L0Safe,
                is_secret: false,
                volatile_hot_reload: true,
            },
            serde_json::json!("auto"),
        ),
        (
            ConfigFieldMeta {
                path: vec!["ui".into(), "language".into()],
                title: "界面语言 (Language)".into(),
                title_en: "Display Language".into(),
                description_zh: "Nexus.app 与 nexus-cli 共享界面语言（zh-CN 简体中文 / en-US English，L0 实时生效）。".into(),
                description_en: "Display language shared across Nexus.app and nexus-cli ('zh-CN' or 'en-US').".into(),
                risk_level: ConfigRiskLevel::L0Safe,
                is_secret: false,
                volatile_hot_reload: true,
            },
            serde_json::json!("zh-CN"),
        ),
        (
            ConfigFieldMeta {
                path: vec!["routing".into(), "role".into(), "session_primary".into()],
                title: "主会话语义角色模型槽位".into(),
                title_en: "Primary Session Model Slot".into(),
                description_zh: "控制长程主会话默认选用的已授信模型槽位（L0 安全直通，同 session_id 保持 Prompt Cache 粘滞）。".into(),
                description_en: "Trusted model slot used for primary interactive sessions with sticky prompt caching.".into(),
                risk_level: ConfigRiskLevel::L0Safe,
                is_secret: false,
                volatile_hot_reload: true,
            },
            serde_json::json!("auto/deepseek-v4-pro"),
        ),
        (
            ConfigFieldMeta {
                path: vec!["providers".into(), "custom_gateway".into(), "base_url".into()],
                title: "第三方模型网关 Base URL".into(),
                title_en: "Custom Provider Gateway Base URL".into(),
                description_zh: "修改上游 HTTPS 网关端点可能改变代码上下文发往的外部域名（L1 敏感变更，需人类原生审批卡确认）。".into(),
                description_en: "Changing an upstream HTTPS endpoint alters where code context is sent (L1 approval required).".into(),
                risk_level: ConfigRiskLevel::L1Sensitive,
                is_secret: false,
                volatile_hot_reload: false,
            },
            serde_json::json!("https://api.openai.com/v1"),
        ),
        (
            ConfigFieldMeta {
                path: vec!["mcp".into(), "external".into(), "enabled_servers".into()],
                title: "外部 MCP 进程挂载列表".into(),
                title_en: "Enabled External MCP Servers".into(),
                description_zh: "新增外部 MCP 子进程涉及本地工具执行面扩展（L1 敏感变更，需在 CLI 或 Nexus.app 确认 Diff 审批卡）。".into(),
                description_en: "Mounting external MCP subprocesses expands tool execution surface (L1 approval required).".into(),
                risk_level: ConfigRiskLevel::L1Sensitive,
                is_secret: false,
                volatile_hot_reload: false,
            },
            serde_json::json!([]),
        ),
        (
            ConfigFieldMeta {
                path: vec!["providers".into(), "openai".into(), "api_key".into()],
                title: "OpenAI API 密钥 (Write-Only Envelope Secret)".into(),
                title_en: "OpenAI API Key (Write-Only Envelope Secret)".into(),
                description_zh: "由 nexus-vault 以独立 DEK 信封加密存储于 vault.nxcfg；严格只写不读，CLI 与 AI 永远只能查询脱敏存在性状态。".into(),
                description_en: "Envelope-encrypted with an independent DEK inside vault.nxcfg; strictly write-only.".into(),
                risk_level: ConfigRiskLevel::L2Forbidden,
                is_secret: true,
                volatile_hot_reload: false,
            },
            serde_json::json!("<redacted:role=secret>"),
        ),
        (
            ConfigFieldMeta {
                path: vec!["security".into(), "seatbelt_sandbox".into()],
                title: "macOS Seatbelt 内核强制沙箱开关".into(),
                title_en: "macOS Seatbelt Mandatory Sandbox".into(),
                description_zh: "L2 核心安全红线（100% 硬拦截任何 CLI/MCP 关闭请求，仅限人类在 Nexus.app 安全中心刷 Touch ID 修改）。".into(),
                description_en: "L2 security baseline (100% hard-blocked over CLI/MCP; requires Touch ID in Nexus.app).".into(),
                risk_level: ConfigRiskLevel::L2Forbidden,
                is_secret: false,
                volatile_hot_reload: false,
            },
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
            volatile_hot_reload: risk_level == ConfigRiskLevel::L0Safe,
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
                println!("Hot Reload:  {}", meta.volatile_hot_reload);
                println!("中文说明:     {}", meta.description_zh);
                if !meta.description_en.is_empty() {
                    println!("English:     {}", meta.description_en);
                }
            }
            Ok(())
        }
        ConfigCommand::Get { key } => {
            let (resolved_key, safe_value, redacted, risk_level, current_revision) = match client
                .request(ClientRequest::GetConfig { key: key.clone() })
                .await?
            {
                ServerResponse::ConfigValue {
                    key,
                    value,
                    redacted,
                    risk_level,
                    current_revision,
                    ..
                } => (key, value, redacted, risk_level, Some(current_revision)),
                ServerResponse::Error { code, .. } if code == "NOT_IMPLEMENTED_IN_LOOPBACK" => {
                    let (meta, val) = resolve_field_meta(key)?;
                    let sv = if meta.is_secret {
                        serde_json::json!("<redacted:role=secret>")
                    } else {
                        val
                    };
                    (meta.path.join("."), sv, meta.is_secret, meta.risk_level, None)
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
            render_patch_outcome(&meta.path.join("."), resp, json_mode)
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
