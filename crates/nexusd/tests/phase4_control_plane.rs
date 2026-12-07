//! Phase 4 (`v0.2.0-M4`) backend control-plane integration tests:
//! 1. Unified config catalog (`GetConfigCatalog`) `apply_mode` classification across UI, wallpaper,
//!    Git defaults, daemon/telemetry startup keys, and L1/L2 security keys.
//! 2. `pending_restart_keys` & `GetDaemonRestartStatus`: `HotReload` patches keep `restart_required=false`,
//!    while `RestartRequired` patches (`telemetry.otlp_endpoint`, L1-approved `network.proxy_url`)
//!    immediately populate `pending_restart_keys`, and rebooting `nexusd` clears them with a new `daemon_boot_id`.
//! 3. One-click game-style settings presets (`ListSettingsPresets` / `ApplySettingsPreset`):
//!    `eco_battery`, `balanced_flagship`, `geek_max` atomically update Vault config + `SubAgentGovernanceConfig`.
//! 4. M3-F1-BE: Failed SubAgents preserve accumulated non-zero `token_usage_in` / `token_usage_out`.
//! 5. M3-F4: `GitCreateWorktree` / `GitRemoveWorktree` reject leading `-` option injection.

mod v3_tdd_common;

use async_trait::async_trait;
use futures_util::stream;
use nexus_protocol::{ClientKind, ClientRequest, FrameTag, ServerResponse, WireFrame};
use nexus_providers::{
    CanonicalRequest, CanonicalStreamChunk, FinishReason, ModelProvider, ProviderError,
    ProviderLocality, ProviderStream, ProviderTrack, TokenUsage,
};
use nexus_types::{
    ApprovalDecision, CallerOrigin, CommandId, ConfigApplyMode, ConfigPatchOp, ContextSlice,
    ModelRole, SubAgentGovernanceConfig, SubAgentRequest, SubAgentRunId,
};
use parking_lot::Mutex;
use serde_json::json;
use std::collections::{BTreeMap, VecDeque};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use v3_tdd_common::boot_v3;

enum FailAfterUsageStep {
    NonJsonTextWithUsage {
        text: String,
        usage: TokenUsage,
    },
}

struct FailingSubAgentProvider {
    id: String,
    family: String,
    steps: Mutex<VecDeque<FailAfterUsageStep>>,
}

impl FailingSubAgentProvider {
    fn new(steps: Vec<FailAfterUsageStep>) -> Arc<Self> {
        Arc::new(Self {
            id: "auto/deepseek-v4-pro".into(),
            family: "deepseek".into(),
            steps: Mutex::new(steps.into()),
        })
    }
}

#[async_trait]
impl ModelProvider for FailingSubAgentProvider {
    fn id(&self) -> &str {
        &self.id
    }
    fn model_id(&self) -> &str {
        &self.id
    }
    fn model_family(&self) -> &str {
        &self.family
    }
    fn track(&self) -> ProviderTrack {
        ProviderTrack::TrackADirectHttp
    }
    fn locality(&self) -> ProviderLocality {
        ProviderLocality::RemoteCloud
    }

    async fn stream_completion(
        &self,
        _req: CanonicalRequest,
    ) -> Result<ProviderStream, ProviderError> {
        let step = self
            .steps
            .lock()
            .pop_front()
            .unwrap_or(FailAfterUsageStep::NonJsonTextWithUsage {
                text: "NOT_JSON".into(),
                usage: TokenUsage {
                    input_tokens: 10,
                    output_tokens: 5,
                    ..TokenUsage::default()
                },
            });
        match step {
            FailAfterUsageStep::NonJsonTextWithUsage { text, usage } => {
                Ok(Box::pin(stream::iter(vec![
                    Ok(CanonicalStreamChunk::TextDelta { index: 0, text }),
                    Ok(CanonicalStreamChunk::UsageDelta { usage }),
                    Ok(CanonicalStreamChunk::Finish {
                        reason: FinishReason::Stop,
                    }),
                ])))
            }
        }
    }

    async fn health_probe(&self) -> Result<(), ProviderError> {
        Ok(())
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn phase4_config_catalog_apply_mode_and_pending_restart_tracking() {
    let mut h = boot_v3().await;

    // 1. Inspect canonical config catalog via RPC
    let (fields, initial_pending, boot_id) = match h
        .rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::GetConfigCatalog,
        )
        .await
    {
        ServerResponse::ConfigCatalogResult {
            fields,
            pending_restart_keys,
            daemon_boot_id,
        } => (fields, pending_restart_keys, daemon_boot_id),
        other => panic!("expected ConfigCatalogResult, got {other:?}"),
    };
    assert!(initial_pending.is_empty());
    assert!(!boot_id.is_empty());

    let by_key: BTreeMap<String, ConfigApplyMode> = fields
        .iter()
        .map(|f| (f.path.join("."), f.apply_mode))
        .collect();

    for hot_key in [
        "ui.material",
        "ui.focus_style",
        "ui.composer_density",
        "ui.reduce_motion",
        "ui.performance_profile",
        "ui.gpu_budget",
        "ui.wallpaper.startup",
        "ui.wallpaper.project_init",
        "ui.wallpaper.workspace",
        "git.default_branch",
        "git.worktree_by_default",
        "git.auto_prune_merged",
        "feedback.auto_prompt_on_crash",
        "feedback.github_repo",
    ] {
        assert_eq!(
            by_key.get(hot_key),
            Some(&ConfigApplyMode::HotReload),
            "expected {hot_key} to be HotReload"
        );
    }

    for restart_key in [
        "daemon.socket_dir",
        "daemon.pty_shim_socket",
        "daemon.enforce_apfs",
        "telemetry.otlp_endpoint",
        "network.proxy_url",
        "mcp.servers",
        "security.sandbox_enabled",
        "security.allowed_paths",
        "security.command_blacklist",
        "computer_use.rwi_binary_path",
        "computer_use.rwi_profile_path",
        "providers.custom_base_url",
    ] {
        assert_eq!(
            by_key.get(restart_key),
            Some(&ConfigApplyMode::RestartRequired),
            "expected {restart_key} to be RestartRequired"
        );
    }

    // 2. Patch a HotReload key (`ui.material`) -> must NOT mark restart_required
    let rev = match h
        .rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::GetConfig {
                key: "ui.material".into(),
            },
        )
        .await
    {
        ServerResponse::ConfigValue {
            current_revision, ..
        } => current_revision,
        other => panic!("expected ConfigValue, got {other:?}"),
    };
    let rev2 = match h
        .rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::ProposeConfigPatch {
                command_id: CommandId::new(),
                expected_revision: rev,
                ops: vec![ConfigPatchOp::Set {
                    path: vec!["ui".into(), "material".into()],
                    value: json!("neural-console"),
                }],
            },
        )
        .await
    {
        ServerResponse::CommandApplied { new_state_rev, .. } => new_state_rev,
        other => panic!("expected CommandApplied for ui.material, got {other:?}"),
    };

    match h
        .rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::GetDaemonRestartStatus,
        )
        .await
    {
        ServerResponse::DaemonRestartStatusResult { status } => {
            assert!(!status.restart_required);
            assert!(status.pending_keys.is_empty());
            assert_eq!(status.daemon_boot_id, boot_id);
        }
        other => panic!("expected DaemonRestartStatusResult, got {other:?}"),
    }

    // 3. Patch a RestartRequired key (`telemetry.otlp_endpoint`) -> immediately tracked
    let rev3 = match h
        .rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::ProposeConfigPatch {
                command_id: CommandId::new(),
                expected_revision: rev2,
                ops: vec![ConfigPatchOp::Set {
                    path: vec!["telemetry".into(), "otlp_endpoint".into()],
                    value: json!("http://127.0.0.1:4318"),
                }],
            },
        )
        .await
    {
        ServerResponse::CommandApplied { new_state_rev, .. } => new_state_rev,
        other => panic!("expected CommandApplied for telemetry.otlp_endpoint, got {other:?}"),
    };
    assert!(rev3 > rev2);

    match h
        .rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::GetDaemonRestartStatus,
        )
        .await
    {
        ServerResponse::DaemonRestartStatusResult { status } => {
            assert!(status.restart_required);
            assert!(
                status
                    .pending_keys
                    .contains(&"telemetry.otlp_endpoint".to_string()),
                "pending_keys={:?}",
                status.pending_keys
            );
            assert_eq!(status.daemon_boot_id, boot_id);
        }
        other => panic!("expected DaemonRestartStatusResult, got {other:?}"),
    }

    // 4. L1 RestartRequired key (`network.proxy_url`) enters pending_restart_keys once approved
    let l1_outcome = h
        .daemon
        .policy()
        .evaluate_config_patch(
            CallerOrigin::VerifiedHumanSurface,
            std::process::id(),
            None,
            1,
            rev3,
            vec![ConfigPatchOp::Set {
                path: vec!["network".into(), "proxy_url".into()],
                value: json!("http://127.0.0.1:7890"),
            }],
            1_700_000_000_000,
        )
        .expect("L1 evaluate_config_patch");
    let approval_id = match l1_outcome {
        nexus_policy::PolicyPatchOutcome::SuspendedForL1Approval {
            approval_request, ..
        } => approval_request.approval_id,
        other => panic!("expected SuspendedForL1Approval for network.proxy_url, got {other:?}"),
    };
    let l1_paths = h
        .daemon
        .policy()
        .pending_l1_paths(&approval_id)
        .expect("pending_l1_paths must exist");
    let approved_rev = h
        .daemon
        .policy()
        .resolve_l1_config_approval(
            CallerOrigin::VerifiedHumanSurface,
            std::process::id(),
            &approval_id,
            ApprovalDecision::ApproveOnce,
            1_700_000_000_100,
        )
        .expect("resolve L1 approval");
    assert!(approved_rev.is_some());
    let tracked = h
        .daemon
        .sessions()
        .record_restart_required_raw_paths(&l1_paths);
    assert_eq!(tracked, vec!["network.proxy_url".to_string()]);
    assert!(
        h.daemon
            .sessions()
            .pending_restart_keys()
            .contains(&"network.proxy_url".to_string())
    );

    // 5. Rebooting nexusd clears pending_restart_keys and rotates daemon_boot_id
    h.reboot().await;
    match h
        .rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::GetDaemonRestartStatus,
        )
        .await
    {
        ServerResponse::DaemonRestartStatusResult { status } => {
            assert!(!status.restart_required);
            assert!(status.pending_keys.is_empty());
            assert_ne!(status.daemon_boot_id, boot_id);
        }
        other => panic!("expected DaemonRestartStatusResult after reboot, got {other:?}"),
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn phase4_settings_presets_sync_vault_and_subagent_governance() {
    let h = boot_v3().await;

    let presets = match h
        .rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::ListSettingsPresets,
        )
        .await
    {
        ServerResponse::SettingsPresetsResult { presets, .. } => presets,
        other => panic!("expected SettingsPresetsResult, got {other:?}"),
    };
    let ids: Vec<&str> = presets.iter().map(|p| p.id.as_str()).collect();
    assert_eq!(ids, vec!["eco_battery", "balanced_flagship", "geek_max"]);

    let cases = [
        (
            "eco_battery",
            "neural-console",
            true,
            "low",
            "compact",
            75u64,
            SubAgentGovernanceConfig {
                max_depth: 2,
                max_concurrent_per_session: 2,
                max_total_per_session: 8,
            },
        ),
        (
            "geek_max",
            "liquid-glass",
            false,
            "high",
            "compact",
            90u64,
            SubAgentGovernanceConfig {
                max_depth: 5,
                max_concurrent_per_session: 10,
                max_total_per_session: 48,
            },
        ),
        (
            "balanced_flagship",
            "liquid-glass",
            false,
            "balanced",
            "comfortable",
            82u64,
            SubAgentGovernanceConfig {
                max_depth: 3,
                max_concurrent_per_session: 6,
                max_total_per_session: 24,
            },
        ),
    ];

    for (
        preset_id,
        material,
        reduce_motion,
        gpu_budget,
        composer_density,
        compaction_pct,
        expected_gov,
    ) in cases
    {
        match h
            .rpc(
                CallerOrigin::VerifiedHumanSurface,
                ClientRequest::ApplySettingsPreset {
                    preset_id: preset_id.to_string(),
                },
            )
            .await
        {
            ServerResponse::SettingsPresetApplied {
                preset_id: returned_id,
                apply_mode,
                restart_required_keys,
                subagent_governance,
                ..
            } => {
                assert_eq!(returned_id, preset_id);
                assert_eq!(apply_mode, ConfigApplyMode::HotReload);
                assert!(restart_required_keys.is_empty());
                assert_eq!(subagent_governance, expected_gov);
            }
            other => panic!("expected SettingsPresetApplied, got {other:?}"),
        }

        let get_val = |key: &str| {
            let parts: Vec<String> = key.split('.').map(String::from).collect();
            h.daemon.vault().get_redacted_field(&parts).unwrap().0
        };
        assert_eq!(get_val("ui.material"), json!(material));
        assert_eq!(get_val("ui.reduce_motion"), json!(reduce_motion));
        assert_eq!(get_val("ui.gpu_budget"), json!(gpu_budget));
        assert_eq!(get_val("ui.performance_profile"), json!(preset_id));
        assert_eq!(get_val("ui.composer_density"), json!(composer_density));
        assert_eq!(
            get_val("context.compaction_threshold_pct"),
            json!(compaction_pct)
        );

        match h
            .rpc(
                CallerOrigin::VerifiedHumanSurface,
                ClientRequest::GetSubAgentGovernance,
            )
            .await
        {
            ServerResponse::SubAgentGovernance { config } => assert_eq!(config, expected_gov),
            other => panic!("expected SubAgentGovernance, got {other:?}"),
        }
    }

    // Presets must NOT trigger daemon restart_required
    match h
        .rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::GetDaemonRestartStatus,
        )
        .await
    {
        ServerResponse::DaemonRestartStatusResult { status } => {
            assert!(!status.restart_required);
            assert!(status.pending_keys.is_empty());
        }
        other => panic!("expected DaemonRestartStatusResult, got {other:?}"),
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn m3_f1_failed_subagent_preserves_accumulated_tokens_and_m3_f4_blocks_git_option_injection() {
    let h = boot_v3().await;

    let session = h
        .create_session("SubAgent Failure Token Preservation")
        .await;
    let session_id = session.session_id;

    // Emit non-JSON text with non-zero token usage while `output_schema` is required ->
    // triggers OutputSchemaViolation failure after consuming tokens!
    let provider = FailingSubAgentProvider::new(vec![FailAfterUsageStep::NonJsonTextWithUsage {
        text: "NOT_VALID_JSON_SO_SCHEMA_FAILS".into(),
        usage: TokenUsage {
            input_tokens: 420,
            output_tokens: 135,
            ..TokenUsage::default()
        },
    }]);
    h.install_primary(provider);

    let run_id = SubAgentRunId::new();
    let dispatch_resp = h
        .rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::DispatchSubAgent {
                command_id: CommandId::new(),
                request: SubAgentRequest {
                    run_id: run_id.clone(),
                    parent_session_id: session_id.clone(),
                    role: ModelRole::SubagentExplore,
                    context_slice: ContextSlice {
                        objective: "Emit invalid JSON to test failed token preservation".into(),
                        explicit_facts: Vec::new(),
                        file_refs: Vec::new(),
                        memory_snippets: Vec::new(),
                        max_input_tokens: 2_000,
                    },
                    allowed_tools: vec!["fs_read".into()],
                    write_paths: Vec::new(),
                    token_budget: 512,
                    timeout_ms: 10_000,
                    output_schema: Some(json!({"type": "object", "required": ["answer"]})),
                },
            },
        )
        .await;
    assert!(
        matches!(dispatch_resp, ServerResponse::SubAgentDispatched { .. }),
        "unexpected dispatch response: {dispatch_resp:?}"
    );

    let mut observed_node = None;
    for _ in 0..40 {
        if let ServerResponse::SubAgentTree { nodes, .. } = h
            .rpc(
                CallerOrigin::VerifiedHumanSurface,
                ClientRequest::ListSubAgentTree {
                    session_id: session_id.clone(),
                },
            )
            .await
            && let Some(node) = nodes.into_iter().find(|n| n.run_id == run_id)
            && node.finished_at_ms.is_some()
        {
            observed_node = Some(node);
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let node = observed_node.expect("SubAgent run must finish");
    assert_eq!(node.status, "failed");
    assert_eq!(
        node.token_usage_in, 420,
        "failed SubAgent must preserve consumed input tokens"
    );
    assert_eq!(
        node.token_usage_out, 135,
        "failed SubAgent must preserve consumed output tokens"
    );

    // M3-F4: GitCreateWorktree & GitRemoveWorktree must reject leading `-` argument injection
    let bad_create = h
        .rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::GitCreateWorktree {
                command_id: CommandId::new(),
                workspace_root: h.data.path().to_path_buf(),
                worktree_path: PathBuf::from("--upload-pack=evil"),
                branch: "feature/safe".into(),
                base_ref: None,
            },
        )
        .await;
    assert!(
        matches!(bad_create, ServerResponse::Error { ref code, .. } if code == "ERR_INVALID_GIT_WORKTREE"),
        "expected ERR_INVALID_GIT_WORKTREE, got {bad_create:?}"
    );

    let bad_remove = h
        .rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::GitRemoveWorktree {
                command_id: CommandId::new(),
                workspace_root: h.data.path().to_path_buf(),
                worktree_path: PathBuf::from("-f"),
                force: false,
            },
        )
        .await;
    assert!(
        matches!(bad_remove, ServerResponse::Error { ref code, .. } if code == "ERR_INVALID_GIT_WORKTREE"),
        "expected ERR_INVALID_GIT_WORKTREE, got {bad_remove:?}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn m4_b1_cold_start_loads_persisted_vault_config_and_clears_pending_restart() {
    let mut h = boot_v3().await;

    // 1. Write `telemetry.otlp_endpoint` (L0 RestartRequired) and `daemon.enforce_apfs` = false
    let rev1 = h.daemon.vault().current_revision().unwrap();
    let rev2 = match h
        .rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::ProposeConfigPatch {
                command_id: CommandId::new(),
                expected_revision: rev1,
                ops: vec![
                    ConfigPatchOp::Set {
                        path: vec!["telemetry".into(), "otlp_endpoint".into()],
                        value: json!("http://127.0.0.1:4318"),
                    },
                    ConfigPatchOp::Set {
                        path: vec!["daemon".into(), "enforce_apfs".into()],
                        value: json!(false),
                    },
                ],
            },
        )
        .await
    {
        ServerResponse::CommandApplied { new_state_rev, .. } => new_state_rev,
        other => panic!("expected CommandApplied for cold-start L0 keys, got {other:?}"),
    };

    // 2. Write `network.proxy_url` (L1 RestartRequired) via human approval
    let l1_outcome = h
        .daemon
        .policy()
        .evaluate_config_patch(
            CallerOrigin::VerifiedHumanSurface,
            std::process::id(),
            None,
            1,
            rev2,
            vec![ConfigPatchOp::Set {
                path: vec!["network".into(), "proxy_url".into()],
                value: json!("http://127.0.0.1:7890"),
            }],
            1_700_000_001_000,
        )
        .expect("evaluate L1 network.proxy_url");
    let approval_id = match l1_outcome {
        nexus_policy::PolicyPatchOutcome::SuspendedForL1Approval {
            approval_request, ..
        } => approval_request.approval_id,
        other => panic!("expected SuspendedForL1Approval, got {other:?}"),
    };
    let l1_paths = h.daemon.policy().pending_l1_paths(&approval_id).unwrap();
    h.daemon
        .policy()
        .resolve_l1_config_approval(
            CallerOrigin::VerifiedHumanSurface,
            std::process::id(),
            &approval_id,
            ApprovalDecision::ApproveOnce,
            1_700_000_001_100,
        )
        .unwrap();
    h.daemon
        .sessions()
        .record_restart_required_raw_paths(&l1_paths);

    // Pre-restart: pending_restart_keys must list both keys
    match h
        .rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::GetDaemonRestartStatus,
        )
        .await
    {
        ServerResponse::DaemonRestartStatusResult { status } => {
            assert!(status.restart_required);
            assert!(
                status
                    .pending_keys
                    .contains(&"telemetry.otlp_endpoint".to_string())
            );
            assert!(
                status
                    .pending_keys
                    .contains(&"network.proxy_url".to_string())
            );
        }
        other => panic!("expected DaemonRestartStatusResult, got {other:?}"),
    }

    // 3. Cold-start a fresh nexusd instance against the persisted Vault
    h.reboot().await;
    let cold = h.daemon.cold_config();
    assert_eq!(
        cold.otlp_endpoint.as_deref(),
        Some("http://127.0.0.1:4318"),
        "cold-started nexusd must consume persisted telemetry.otlp_endpoint from vault"
    );
    assert_eq!(
        cold.proxy_url.as_deref(),
        Some("http://127.0.0.1:7890"),
        "cold-started nexusd must consume persisted network.proxy_url from vault"
    );
    assert!(
        !cold.enforce_apfs,
        "cold-started nexusd must consume persisted daemon.enforce_apfs=false from vault"
    );

    // 4. pending_restart_keys must be completely empty after cold restart
    match h
        .rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::GetDaemonRestartStatus,
        )
        .await
    {
        ServerResponse::DaemonRestartStatusResult { status } => {
            assert!(!status.restart_required);
            assert!(status.pending_keys.is_empty());
        }
        other => panic!("expected DaemonRestartStatusResult after cold start, got {other:?}"),
    }

    // 5. v0.2.1: RollbackConfig scans ALL `ConfigApplyMode::RestartRequired` keys in
    //    `builtin_config_catalog()` (17+ keys) and detects cold-start diffs on rollback.
    let restart_catalog_count = nexus_vault::builtin_config_catalog()
        .into_iter()
        .filter(|m| m.apply_mode == ConfigApplyMode::RestartRequired)
        .count();
    assert!(
        restart_catalog_count >= 17,
        "expected >= 17 RestartRequired keys in builtin_config_catalog, got {restart_catalog_count}"
    );
    let boot_rev = h.daemon.vault().current_revision().unwrap();
    // Apply an L0 cold-start mutation directly through the vault so `pending_restart_keys`
    // stays empty prior to `RollbackConfig`, isolating the rollback diff check.
    let patched_rev = h
        .daemon
        .vault()
        .apply_l0_patch(
            boot_rev,
            &[ConfigPatchOp::Set {
                path: vec!["daemon".into(), "enforce_apfs".into()],
                value: json!(true),
            }],
        )
        .expect("apply direct L0 cold-start patch");
    let rb = h
        .rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::RollbackConfig {
                command_id: CommandId::new(),
                target_revision: boot_rev,
                expected_revision: patched_rev,
            },
        )
        .await;
    assert!(
        matches!(rb, ServerResponse::CommandApplied { .. }),
        "expected CommandApplied for RollbackConfig, got {rb:?}"
    );
    match h
        .rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::GetDaemonRestartStatus,
        )
        .await
    {
        ServerResponse::DaemonRestartStatusResult { status } => {
            assert!(status.restart_required);
            assert!(
                status
                    .pending_keys
                    .contains(&"daemon.enforce_apfs".to_string()),
                "RollbackConfig must record changed RestartRequired catalog keys, got {:?}",
                status.pending_keys
            );
        }
        other => panic!("expected DaemonRestartStatusResult after rollback, got {other:?}"),
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn m4_b2_and_b4_external_mcp_origin_demotion_and_enum_alignment() {
    use bytes::{Bytes, BytesMut};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::UnixStream;

    let sock = tempfile::TempDir::new_in("/tmp").unwrap();
    let data = tempfile::TempDir::new().unwrap();
    let keys = Arc::new(nexus_vault::InMemoryKeyProvider::new());
    let mut cfg = nexusd::DaemonConfig::new(data.path(), sock.path());
    cfg.enforce_apfs = false;
    let ui_sock = cfg.ui_socket_path();

    let daemon = nexusd::NexusDaemon::boot(cfg, keys, None).await.unwrap();
    let shutdown = daemon.shutdown_handle();
    let server_task = tokio::spawn(async move {
        let _ = daemon.run().await;
    });

    async fn send_uds(
        stream: &mut UnixStream,
        buf: &mut BytesMut,
        channel_id: u32,
        req: &ClientRequest,
    ) -> ServerResponse {
        let frame = WireFrame {
            tag: FrameTag::ControlRpc,
            channel_id,
            payload: Bytes::from(serde_json::to_vec(req).unwrap()),
        };
        stream.write_all(&frame.encode().unwrap()).await.unwrap();
        let mut scratch = [0u8; 8192];
        loop {
            while let Some(f) = WireFrame::try_decode(buf).unwrap() {
                if f.tag == FrameTag::ControlRpc && f.channel_id == channel_id {
                    return serde_json::from_slice(&f.payload).unwrap();
                }
            }
            let n = stream.read(&mut scratch).await.unwrap();
            assert!(n > 0, "UDS closed unexpectedly");
            buf.extend_from_slice(&scratch[..n]);
        }
    }

    // 1. Default ExternalMcp connecting even to ui.sock MUST be demoted to AgentSubprocess!
    let mut ext_stream = UnixStream::connect(&ui_sock).await.unwrap();
    let mut ext_buf = BytesMut::with_capacity(8192);
    let hello = send_uds(
        &mut ext_stream,
        &mut ext_buf,
        1,
        &ClientRequest::Hello {
            protocol_version: nexus_types::PROTOCOL_VERSION,
            client_kind: ClientKind::ExternalMcp,
            client_version: env!("CARGO_PKG_VERSION").into(),
        },
    )
    .await;
    assert!(matches!(hello, ServerResponse::HelloAck { .. }));

    // Read-only RPCs succeed
    assert!(matches!(
        send_uds(&mut ext_stream, &mut ext_buf, 2, &ClientRequest::GetConfigCatalog).await,
        ServerResponse::ConfigCatalogResult { .. }
    ));
    assert!(matches!(
        send_uds(&mut ext_stream, &mut ext_buf, 3, &ClientRequest::ListSettingsPresets).await,
        ServerResponse::SettingsPresetsResult { .. }
    ));
    assert!(matches!(
        send_uds(&mut ext_stream, &mut ext_buf, 4, &ClientRequest::GetDaemonRestartStatus).await,
        ServerResponse::DaemonRestartStatusResult { .. }
    ));

    // Privileged writes MUST ALL be hard-blocked with ERR_ORIGIN_FORBIDDEN
    let protected_writes = vec![
        (
            "config_rollback",
            ClientRequest::RollbackConfig {
                command_id: CommandId::new(),
                target_revision: 1,
                expected_revision: 1,
            },
        ),
        (
            "preset_apply",
            ClientRequest::ApplySettingsPreset {
                preset_id: "geek_max".into(),
            },
        ),
        (
            "git_worktree_merge",
            ClientRequest::GitMergeWorktree {
                repo_path: data.path().to_string_lossy().into_owned(),
                source_branch: "feat/a".into(),
                target_branch: "main".into(),
                delete_source_worktree: false,
            },
        ),
        (
            "git_branch_prune",
            ClientRequest::GitPruneMergedBranches {
                repo_path: data.path().to_string_lossy().into_owned(),
                base_branch: Some("main".into()),
                dry_run: true,
            },
        ),
        (
            "pr_create",
            ClientRequest::PrCreate {
                repo_path: data.path().to_string_lossy().into_owned(),
                title: "Blocked PR".into(),
                body: String::new(),
                base: None,
                head: None,
                draft: true,
            },
        ),
        (
            "issue_create",
            ClientRequest::IssueCreate {
                repo_path: data.path().to_string_lossy().into_owned(),
                title: "Blocked Issue".into(),
                body: String::new(),
                labels: Vec::new(),
            },
        ),
        (
            "pr_comment",
            ClientRequest::PrComment {
                repo_path: data.path().to_string_lossy().into_owned(),
                number: 1,
                body: "Blocked comment".into(),
            },
        ),
        (
            "pr_link_session",
            ClientRequest::PrLinkSession {
                session_id: nexus_types::SessionId::new().to_string(),
                repo_path: data.path().to_string_lossy().into_owned(),
                pr_number: 1,
                pr_url: "https://example.invalid/pr/1".into(),
                pr_title: "Blocked PR link".into(),
            },
        ),
        (
            "pr_checkout_worktree",
            ClientRequest::PrCheckoutWorktree {
                repo_path: data.path().to_string_lossy().into_owned(),
                number: 1,
                project_id: None,
            },
        ),
        (
            "issue_comment",
            ClientRequest::IssueComment {
                repo_path: data.path().to_string_lossy().into_owned(),
                number: 1,
                body: "Blocked issue comment".into(),
            },
        ),
        (
            "issue_set_state",
            ClientRequest::IssueSetState {
                repo_path: data.path().to_string_lossy().into_owned(),
                number: 1,
                state: "closed".into(),
            },
        ),
        (
            "issue_open_worktree_session",
            ClientRequest::IssueOpenWorktreeSession {
                repo_path: data.path().to_string_lossy().into_owned(),
                project_id: "proj_blocked".into(),
                number: 1,
                title: "Blocked issue worktree".into(),
                body: None,
            },
        ),
        (
            "set_subagent_governance",
            ClientRequest::SetSubAgentGovernance {
                command_id: CommandId::new(),
                config: SubAgentGovernanceConfig::default(),
            },
        ),
        (
            "kill_subagent_tree",
            ClientRequest::KillSubAgentTree {
                command_id: CommandId::new(),
                session_id: nexus_types::SessionId::new(),
                run_id: SubAgentRunId::new(),
                cascade: true,
            },
        ),
        (
            "git_create_worktree",
            ClientRequest::GitCreateWorktree {
                command_id: CommandId::new(),
                workspace_root: data.path().to_path_buf(),
                worktree_path: data.path().join("wt-blocked"),
                branch: "feat/blocked".into(),
                base_ref: None,
            },
        ),
        (
            "git_push_branch",
            ClientRequest::GitPushBranch {
                repo_path: data.path().to_string_lossy().into_owned(),
                branch: Some("main".into()),
                set_upstream: false,
            },
        ),
        (
            "submit_feedback_issue_live",
            ClientRequest::SubmitFeedbackIssue {
                title: "Unauthorized external issue".into(),
                body: "Should be blocked when dry_run=false".into(),
                category: "bug".into(),
                repo_slug: None,
                include_diagnostics: true,
                recent_client_errors: Vec::new(),
                dry_run: false,
            },
        ),
    ];

    for (idx, (label, req)) in protected_writes.into_iter().enumerate() {
        let resp = send_uds(&mut ext_stream, &mut ext_buf, 10 + idx as u32, &req).await;
        assert!(
            matches!(resp, ServerResponse::Error { ref code, .. } if code == "ERR_ORIGIN_FORBIDDEN"),
            "ExternalMcp MUST be blocked with ERR_ORIGIN_FORBIDDEN for {label}, got {resp:?}"
        );
    }

    // 2. Privileged CliHeadless on ui.sock succeeds and accepts M4-B4 aligned enum values!
    let mut priv_stream = UnixStream::connect(&ui_sock).await.unwrap();
    let mut priv_buf = BytesMut::with_capacity(8192);
    let _ = send_uds(
        &mut priv_stream,
        &mut priv_buf,
        1,
        &ClientRequest::Hello {
            protocol_version: nexus_types::PROTOCOL_VERSION,
            client_kind: ClientKind::CliHeadless,
            client_version: env!("CARGO_PKG_VERSION").into(),
        },
    )
    .await;
    assert!(matches!(
        send_uds(
            &mut priv_stream,
            &mut priv_buf,
            2,
            &ClientRequest::ApplySettingsPreset {
                preset_id: "eco_battery".into(),
            },
        )
        .await,
        ServerResponse::SettingsPresetApplied { .. }
    ));

    let cur_rev = match send_uds(
        &mut priv_stream,
        &mut priv_buf,
        3,
        &ClientRequest::GetConfig {
            key: "ui.focus_style".into(),
        },
    )
    .await
    {
        ServerResponse::ConfigValue {
            current_revision, ..
        } => current_revision,
        other => panic!("unexpected: {other:?}"),
    };
    let enum_patch = send_uds(
        &mut priv_stream,
        &mut priv_buf,
        4,
        &ClientRequest::ProposeConfigPatch {
            command_id: CommandId::new(),
            expected_revision: cur_rev,
            ops: vec![
                ConfigPatchOp::Set {
                    path: vec!["ui".into(), "wallpaper".into(), "workspace".into()],
                    value: json!({"mode": "none", "animate": false}),
                },
                ConfigPatchOp::Set {
                    path: vec!["ui".into(), "focus_style".into()],
                    value: json!("ring"),
                },
                ConfigPatchOp::Set {
                    path: vec!["ui".into(), "composer_density".into()],
                    value: json!("spacious"),
                },
            ],
        },
    )
    .await;
    assert!(
        matches!(enum_patch, ServerResponse::CommandApplied { .. }),
        "M4-B4 wallpaper mode='none', focus_style='ring', composer_density='spacious' must succeed, got {enum_patch:?}"
    );

    let _ = shutdown.send(true);
    let _ = server_task.await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn feedback_diagnostics_and_dry_run_issue_redact_secrets_and_gate_external_mcp() {
    let h = boot_v3().await;

    // 1. Feedback config defaults and slug validation
    match h
        .rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::GetConfig {
                key: "feedback.github_repo".into(),
            },
        )
        .await
    {
        ServerResponse::ConfigValue { value, meta, .. } => {
            assert_eq!(value, json!("DestroyedTeam/Nexus"));
            let meta = meta.expect("feedback.github_repo metadata");
            assert_eq!(meta.category, "feedback");
            assert_eq!(meta.apply_mode, ConfigApplyMode::HotReload);
        }
        other => panic!("expected ConfigValue for feedback.github_repo, got {other:?}"),
    }
    match h
        .rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::GetConfig {
                key: "feedback.auto_prompt_on_crash".into(),
            },
        )
        .await
    {
        ServerResponse::ConfigValue {
            value,
            current_revision,
            meta,
            ..
        } => {
            assert_eq!(value, json!(true));
            let meta = meta.expect("feedback.auto_prompt_on_crash metadata");
            assert_eq!(meta.category, "feedback");
            assert_eq!(meta.apply_mode, ConfigApplyMode::HotReload);

            // Invalid repo slug MUST be rejected by vault schema validation
            let bad_repo = h
                .rpc(
                    CallerOrigin::VerifiedHumanSurface,
                    ClientRequest::ProposeConfigPatch {
                        command_id: CommandId::new(),
                        expected_revision: current_revision,
                        ops: vec![ConfigPatchOp::Set {
                            path: vec!["feedback".into(), "github_repo".into()],
                            value: json!("not a valid repo/slug/extra"),
                        }],
                    },
                )
                .await;
            assert!(
                matches!(bad_repo, ServerResponse::Error { .. }),
                "invalid feedback.github_repo must be rejected, got {bad_repo:?}"
            );
        }
        other => panic!("expected ConfigValue for feedback.auto_prompt_on_crash, got {other:?}"),
    }

    // 2. CollectDiagnostics scrubs all secret patterns & user paths and caps recent_errors at 30
    let mut dirty_errors: Vec<String> = (0..35)
        .map(|i| format!("err#{i}: failed at /Users/alice/workspace/nexus"))
        .collect();
    dirty_errors.push(
        "leaks: sk-proj_1234567890abcdef gho_OauthSecret999 ghp_PatSecret888 \
         github_pat_FineGrained777 AIzaSyFakeGoogleKey999 \
         Authorization: Bearer eyJhbGci.payload.sig \
         ?api_key=raw_api_secret_1&token=raw_tok_secret_2 \
         path=/home/bob/.nexus/config"
            .into(),
    );

    let bundle = match h
        .rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::CollectDiagnostics {
                client_context: Some(
                    "Renderer panic at /Users/alice/app with Bearer super.secret.jwt and sk-secret12345678"
                        .into(),
                ),
                recent_client_errors: dirty_errors.clone(),
            },
        )
        .await
    {
        ServerResponse::DiagnosticBundleResult { bundle } => bundle,
        other => panic!("expected DiagnosticBundleResult, got {other:?}"),
    };
    assert_eq!(bundle.app_version, env!("CARGO_PKG_VERSION"));
    assert_eq!(bundle.daemon_version, env!("CARGO_PKG_VERSION"));
    assert_eq!(bundle.github_repo, "DestroyedTeam/Nexus");
    assert!(bundle.auto_prompt_on_crash);
    assert_eq!(
        bundle.recent_errors.len(),
        30,
        "recent_errors must be capped at 30 entries"
    );
    let combined_diag = format!(
        "{}\n{}",
        bundle.markdown_summary,
        bundle.recent_errors.join("\n")
    );
    for forbidden in [
        "sk-proj_1234567890abcdef",
        "sk-secret12345678",
        "gho_OauthSecret999",
        "ghp_PatSecret888",
        "github_pat_FineGrained777",
        "AIzaSyFakeGoogleKey999",
        "eyJhbGci.payload.sig",
        "super.secret.jwt",
        "raw_api_secret_1",
        "raw_tok_secret_2",
        "/Users/alice",
        "/home/bob",
    ] {
        assert!(
            !combined_diag.contains(forbidden),
            "CollectDiagnostics leaked `{forbidden}` in: {combined_diag}"
        );
    }
    assert!(
        bundle.markdown_summary.contains("~/app")
            && bundle.markdown_summary.contains("~/workspace/nexus")
            && bundle.markdown_summary.contains("~/.nexus/config"),
        "expected home paths replaced with ~: {}",
        bundle.markdown_summary
    );

    // 3. SubmitFeedbackIssue(dry_run=true) redacts everything & returns valid prefilled URL
    let dry = match h
        .rpc(
            CallerOrigin::AgentSubprocess,
            ClientRequest::SubmitFeedbackIssue {
                title: "Crash in /Users/alice/app with sk-title12345678".into(),
                body: "Auth failed: Bearer tok.abc.def gho_BodySecret123 api_key=body_secret"
                    .into(),
                category: "crash".into(),
                repo_slug: None,
                include_diagnostics: true,
                recent_client_errors: dirty_errors,
                dry_run: true,
            },
        )
        .await
    {
        ServerResponse::FeedbackIssueSubmitted { result } => result,
        other => panic!("expected FeedbackIssueSubmitted for dry_run, got {other:?}"),
    };
    assert!(!dry.submitted);
    assert_eq!(dry.method, "dry_run");
    assert_eq!(dry.repo_slug, "DestroyedTeam/Nexus");
    assert_eq!(dry.issue_url, dry.fallback_url);
    assert!(
        dry.fallback_url
            .starts_with("https://github.com/DestroyedTeam/Nexus/issues/new?title="),
        "unexpected fallback_url: {}",
        dry.fallback_url
    );
    assert!(
        dry.fallback_url.len() <= 4000,
        "fallback_url must stay <= 4000 chars, got {}",
        dry.fallback_url.len()
    );
    let combined_submit = format!("{}\n{}", dry.redacted_body, dry.fallback_url);
    for forbidden in [
        "alice",
        "bob",
        "sk-title12345678",
        "sk-proj_1234567890abcdef",
        "gho_BodySecret123",
        "gho_OauthSecret999",
        "tok.abc.def",
        "body_secret",
    ] {
        assert!(
            !combined_submit.contains(forbidden),
            "SubmitFeedbackIssue(dry_run=true) leaked `{forbidden}`"
        );
    }

    // 4. Non-human origin (`AgentSubprocess` / `ExternalMcp`) MUST be hard-blocked when dry_run=false
    let blocked = h
        .rpc(
            CallerOrigin::AgentSubprocess,
            ClientRequest::SubmitFeedbackIssue {
                title: "Automated spam issue".into(),
                body: "Attempted live submission from non-human origin".into(),
                category: "bug".into(),
                repo_slug: None,
                include_diagnostics: false,
                recent_client_errors: Vec::new(),
                dry_run: false,
            },
        )
        .await;
    assert!(
        matches!(blocked, ServerResponse::Error { ref code, .. } if code == "ERR_ORIGIN_FORBIDDEN"),
        "expected ERR_ORIGIN_FORBIDDEN for non-human dry_run=false submit, got {blocked:?}"
    );
}
