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
use nexus_protocol::{ClientRequest, ServerResponse};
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
            70u64,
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
            80u64,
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
