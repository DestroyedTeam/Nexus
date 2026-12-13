//! Durable control-plane settings and safe HTML-card handling.
use crate::ecosystem::NexusEcosystemHub;
use crate::kernel::is_human_origin;
use nexus_protocol::{ClientRequest, SemanticEventPayload, ServerResponse};
use nexus_session::SessionManager;
use nexus_types::{
    CallerOrigin, ConfigApplyMode, ConfigPatchOp, ModelRuntimeOptions,
    OutputDisclosureLevel, PromptXRayReport, PromptXRaySegment, builtin_settings_presets,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    path::PathBuf,
    sync::{Mutex as StdMutex, OnceLock},
};

#[derive(Default, Serialize, Deserialize)]
struct State {
    #[serde(default)]
    options: BTreeMap<String, ModelRuntimeOptions>,
    #[serde(default)]
    disclosure: Option<OutputDisclosureLevel>,
    #[serde(default)]
    icons: BTreeMap<String, nexus_types::ToolIconSpec>,
}
static LOCK: OnceLock<StdMutex<()>> = OnceLock::new();
fn state_path(h: &NexusEcosystemHub) -> PathBuf {
    h.vault
        .vault_path()
        .parent()
        .unwrap_or_else(|| std::path::Path::new("."))
        .join("v4-control-state.json")
}
pub(crate) fn durable_write(path: &std::path::Path, bytes: &[u8]) -> Result<(), String> {
    use std::io::Write;
    let parent = path.parent().unwrap_or_else(|| std::path::Path::new("."));
    std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    let tmp = parent.join(format!(".nexus-atomic-{}.tmp", ulid::Ulid::new()));
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&tmp)
        .or_else(|_| {
            let _ = std::fs::remove_file(&tmp);
            std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&tmp)
        })
        .map_err(|e| e.to_string())?;
    f.write_all(bytes).map_err(|e| e.to_string())?;
    f.sync_all().map_err(|e| e.to_string())?;
    drop(f);
    std::fs::rename(&tmp, path).map_err(|e| e.to_string())?;
    if let Ok(d) = std::fs::File::open(parent) {
        let _ = d.sync_all();
    }
    Ok(())
}
fn read_state(p: &PathBuf) -> State {
    std::fs::read(p)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}
pub(crate) fn options_for(
    h: &NexusEcosystemHub,
    id: &nexus_types::SessionId,
) -> Option<ModelRuntimeOptions> {
    let p = state_path(h);
    let _guard = LOCK
        .get_or_init(|| StdMutex::new(()))
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    read_state(&p).options.remove(&id.to_string())
}
fn write_state(p: &std::path::Path, s: &State) -> Result<(), String> {
    let b = serde_json::to_vec(s).map_err(|e| e.to_string())?;
    durable_write(p, &b)
}
fn token_count(s: &str) -> u64 {
    s.chars().count().div_ceil(4).max(1) as u64
}
fn rejected_html(s: &str) -> bool {
    let h = s.to_ascii_lowercase();
    let compact: String = h.chars().filter(|c| !c.is_whitespace()).collect();
    [
        "<script",
        "<iframe",
        "<object",
        "<embed",
        "<link",
        "onload=",
        "onerror=",
        "onclick=",
        "onfocus=",
        "onmouseover=",
        "javascript:",
        "fetch(",
        "import(",
        "sendbeacon(",
        "xmlhttprequest",
        "websocket",
        "http://",
        "https://",
        "data:text/html",
        "src=\"//",
        "src='//",
        "src=//",
        "href=\"//",
        "href='//",
        "href=//",
        "url(//",
        "<base",
        "http-equiv='refresh'",
        "http-equiv=\"refresh\"",
        "http-equiv=refresh",
        "srcdoc=",
        "<form",
        "<metahttp-equiv=\"refresh\"",
    ]
    .iter()
    .any(|x| compact.contains(x))
}

pub(crate) async fn handle(
    h: &NexusEcosystemHub,
    sessions: &SessionManager,
    origin: CallerOrigin,
    req: &ClientRequest,
) -> Option<ServerResponse> {
    let path = state_path(h);
    let lock = LOCK.get_or_init(|| StdMutex::new(()));
    match req {
        ClientRequest::ListModelCapabilities => {
            let result = super::model_catalog::list(h, false).await;
            let mut items = result.items;
            if items.is_empty() {
                let view = h
                    .vault
                    .redacted_config_view()
                    .unwrap_or_else(|_| serde_json::json!({}));
                let primary_model = view
                    .pointer("/routing/session_primary/model")
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty() && nexus_providers::is_magpie_model_slot(s))
                    .unwrap_or("auto/deepseek-v4-pro")
                    .to_string();
                items.push(nexus_types::ModelOptionSchema {
                    model_id: primary_model.clone(),
                    provider: "magpie".into(),
                    context_window: 128_000,
                    max_output_tokens: 16_384,
                    reasoning_efforts: vec!["low".into(), "medium".into(), "high".into()],
                    service_tiers: vec!["priority".into()],
                    verbosities: vec!["low".into(), "medium".into(), "high".into()],
                    supports_thinking_budget: true,
                    supports_vision: true,
                    supports_pdf: true,
                    supports_prompt_caching: true,
                    display_name: None,
                    owned_by: Some(nexus_providers::magpie_model_family(&primary_model).into()),
                    modalities: None,
                    supports_reasoning: Some(true),
                    supports_tool_call: Some(true),
                    pricing_prompt: None,
                    pricing_completion: None,
                    pricing_cache_read: None,
                    catalog_source: Some("schema_default".into()),
                });
            }
            for item in &mut items {
                if item.reasoning_efforts.is_empty() { item.reasoning_efforts = vec!["low".into(), "medium".into(), "high".into()]; }
                if item.service_tiers.is_empty() { item.service_tiers = vec!["priority".into()]; }
            }
            Some(ServerResponse::ModelCapabilities { items })
        }
        ClientRequest::ListAvailableModels { force_refresh } => {
            let result = super::model_catalog::list(h, *force_refresh).await;
            Some(ServerResponse::AvailableModels { items: result.items, source: result.source, gateway_url: result.gateway_url, etag: result.etag, fetched_at_ms: result.fetched_at_ms })
        }
        ClientRequest::SetSessionModelOptions {
            session_id,
            options,
        } => {
            if !is_human_origin(origin) {
                return Some(ServerResponse::Error {
                    code: "ERR_ORIGIN_FORBIDDEN".into(),
                    message: "verified human required".into(),
                });
            }
            let _guard = lock.lock().unwrap_or_else(|e| e.into_inner());
            let mut s = read_state(&path);
            s.options.insert(session_id.to_string(), options.clone());
            match write_state(&path, &s) {
                Ok(()) => Some(ServerResponse::SessionModelOptionsSet {
                    session_id: session_id.clone(),
                }),
                Err(e) => Some(ServerResponse::Error {
                    code: "ERR_CONTROL_STATE".into(),
                    message: e,
                }),
            }
        }
        ClientRequest::SetOutputDisclosure { level } => {
            if !is_human_origin(origin) {
                return Some(ServerResponse::Error {
                    code: "ERR_ORIGIN_FORBIDDEN".into(),
                    message: "verified human required".into(),
                });
            }
            let _guard = lock.lock().unwrap_or_else(|e| e.into_inner());
            let mut s = read_state(&path);
            s.disclosure = Some(*level);
            if let Err(e) = write_state(&path, &s) {
                return Some(ServerResponse::Error {
                    code: "ERR_CONTROL_STATE".into(),
                    message: e,
                });
            }
            Some(ServerResponse::OutputDisclosureSet { level: *level })
        }
        ClientRequest::UpsertToolIcon { tool_name, icon } => {
            if !is_human_origin(origin) {
                return Some(ServerResponse::Error {
                    code: "ERR_ORIGIN_FORBIDDEN".into(),
                    message: "verified human required".into(),
                });
            }
            let _guard = lock.lock().unwrap_or_else(|e| e.into_inner());
            let mut s = read_state(&path);
            s.icons.insert(tool_name.clone(), icon.clone());
            let result = write_state(&path, &s);
            if let Err(e) = result {
                return Some(ServerResponse::Error {
                    code: "ERR_CONTROL_STATE".into(),
                    message: e,
                });
            }
            Some(ServerResponse::ToolIconUpserted {
                tool_name: tool_name.clone(),
            })
        }
        ClientRequest::ListToolIcons => {
            let _guard = lock.lock().unwrap_or_else(|e| e.into_inner());
            Some(ServerResponse::ToolIconList {
                items: read_state(&path).icons.into_iter().collect(),
            })
        }
        ClientRequest::GetPromptXRay { session_id } => {
            let Ok(actor) = sessions.get_actor(session_id) else {
                return Some(ServerResponse::Error {
                    code: "SESSION_NOT_FOUND".into(),
                    message: format!("session not found: {session_id}"),
                });
            };
            let summary = match actor.summary().await {
                Ok(s) => s,
                Err(e) => return Some(e.to_server_error_response()),
            };
            let root = h.session_workspace_root(&summary);
            let route = nexus_types::ComputerUseRouteDecision {
                computer_use_required: false,
                preferred_substrate: "none".into(),
                server_id: "none".into(),
                matched_signals: vec![],
                recommended_tools: vec![],
                deprioritized_fallbacks: vec![],
                policy_summary: "Prompt diagnostics only".into(),
            };
            let base =
                crate::ecosystem::build_agent_system_prompt(&root, "", "", &[], &route, None);
            let sections = h.build_prompt_sections(&summary, &root, base, String::new());
            let mut segments = Vec::new();
            for (layer, text) in [
                ("base_instructions", sections.base),
                ("project_rules", sections.instructions),
                ("pinned_annotations", sections.annotations),
                ("skills", sections.skills_and_memory),
                ("compaction", sections.compaction),
                ("extra", sections.extra),
            ] {
                if !text.trim().is_empty() {
                    segments.push(PromptXRaySegment {
                        layer: layer.into(),
                        token_count: token_count(&text),
                        text,
                        truncated: false,
                    })
                }
            }
            let tools = h.lazy_tools.lock().tier1_directory_prompt().to_string();
            if !tools.trim().is_empty() {
                segments.push(PromptXRaySegment {
                    layer: "tools_catalog".into(),
                    token_count: token_count(&tools),
                    text: tools,
                    truncated: false,
                })
            }
            Some(ServerResponse::PromptXRay {
                report: PromptXRayReport {
                    segments,
                    truncation_warnings: vec![],
                },
            })
        }
        ClientRequest::PreviewHtmlCard { card } => Some(ServerResponse::HtmlCardPreviewed {
            title: card.title.clone(),
            accepted: !rejected_html(&card.html),
        }),
        ClientRequest::RenderHtmlCard { session_id, card } => {
            if rejected_html(&card.html) {
                return Some(ServerResponse::Error {
                    code: "ERR_HTML_SANDBOX_REJECTED".into(),
                    message: "active or external HTML content is forbidden".into(),
                });
            }
            let Ok(actor) = sessions.get_actor(session_id) else {
                return Some(ServerResponse::Error {
                    code: "SESSION_NOT_FOUND".into(),
                    message: session_id.to_string(),
                });
            };
            match actor
                .commit_event(
                    SemanticEventPayload::HtmlCardRendered {
                        title: card.title.clone(),
                        html: card.html.clone(),
                    },
                    None,
                )
                .await
            {
                Ok(_) => Some(ServerResponse::HtmlCardRendered {
                    title: card.title.clone(),
                }),
                Err(e) => Some(e.to_server_error_response()),
            }
        }
        ClientRequest::ListSettingsPresets => {
            let active_preset = h
                .vault
                .get_redacted_field(&["ui".to_string(), "performance_profile".to_string()])
                .ok()
                .and_then(|(val, _, _, _)| val.as_str().map(str::to_string))
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| "balanced_flagship".to_string());
            Some(ServerResponse::SettingsPresetsResult {
                presets: builtin_settings_presets(),
                active_preset,
            })
        }
        ClientRequest::ApplySettingsPreset { preset_id } => {
            if !is_human_origin(origin) {
                return Some(ServerResponse::Error {
                    code: "ERR_ORIGIN_FORBIDDEN".into(),
                    message: "verified human required".into(),
                });
            }
            let Some(preset) = builtin_settings_presets()
                .into_iter()
                .find(|p| p.id == preset_id.as_str())
            else {
                return Some(ServerResponse::Error {
                    code: "ERR_UNKNOWN_SETTINGS_PRESET".into(),
                    message: format!(
                        "unknown settings preset '{preset_id}' (expected eco_battery | balanced_flagship | geek_max)"
                    ),
                });
            };
            let ops: Vec<ConfigPatchOp> = preset
                .patches
                .iter()
                .map(|(dot, value)| ConfigPatchOp::Set {
                    path: dot.split('.').map(String::from).collect(),
                    value: value.clone(),
                })
                .collect();
            let applied_keys: Vec<String> = preset.patches.iter().map(|(k, _)| k.clone()).collect();
            let mut last_err: Option<String> = None;
            let mut committed = false;
            for _attempt in 0..3 {
                let current_rev = match h.vault.current_revision() {
                    Ok(r) => r,
                    Err(e) => {
                        return Some(ServerResponse::Error {
                            code: "ERR_VAULT".into(),
                            message: e.to_string(),
                        });
                    }
                };
                match h.vault.apply_l0_patch(current_rev, &ops) {
                    Ok(_) => {
                        committed = true;
                        break;
                    }
                    Err(nexus_vault::VaultError::RevisionConflict { .. }) => {
                        last_err = Some("revision conflict while applying settings preset".into());
                        continue;
                    }
                    Err(e) => {
                        return Some(ServerResponse::Error {
                            code: "ERR_APPLY_SETTINGS_PRESET".into(),
                            message: e.to_string(),
                        });
                    }
                }
            }
            if !committed {
                return Some(ServerResponse::Error {
                    code: "ERR_APPLY_SETTINGS_PRESET".into(),
                    message: last_err.unwrap_or_else(|| "failed to commit settings preset".into()),
                });
            }
            let restart_required_keys = sessions.record_restart_required_paths(&ops);
            let saved_gov = match h.save_subagent_governance(preset.subagent_governance.clone()) {
                Ok(cfg) => cfg,
                Err(resp) => return Some(*resp),
            };
            let apply_mode = if restart_required_keys.is_empty() {
                ConfigApplyMode::HotReload
            } else {
                ConfigApplyMode::RestartRequired
            };
            Some(ServerResponse::SettingsPresetApplied {
                preset_id: preset.id,
                applied_keys,
                apply_mode,
                restart_required_keys,
                subagent_governance: saved_gov,
            })
        }
        _ => None,
    }
}
