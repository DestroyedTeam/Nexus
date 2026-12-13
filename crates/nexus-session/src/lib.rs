//! `nexus-session`: Single-writer `SessionActor`, optimistic CAS (`command_id`, `expected_state_rev`),
//! dual-layer event stream (`16 MiB` `HotStreamRingBuffer` + `vt100` shadow screen + durable SQLite `Ledger`),
//! and persistent cross-session `SessionMailbox`.

pub mod actor;
pub mod mailbox;
pub mod manager;
pub mod stream;

pub use actor::{AttachSnapshot, SessionActorHandle};
pub use mailbox::{MailboxKind, SessionMailbox};
pub use manager::SessionManager;
pub use stream::{
    DEFAULT_HOT_RING_BYTES, HotStreamCatchUp, HotStreamChunk, HotStreamRingBuffer, VtShadowScreen,
};

use nexus_graph::GraphError;
use nexus_policy::{ERR_AGENT_PRIVILEGE_DENIED, PolicyError};
use nexus_protocol::{ProtocolError, ServerResponse};
use nexus_storage::StorageError;
use nexus_types::{CallerOrigin, SessionId};
use thiserror::Error;

pub const CRATE_NAME: &str = "nexus-session";

#[derive(Debug, Error)]
pub enum SessionError {
    #[error("invalid workspace root: {0}")]
    InvalidWorkspaceRoot(String),
    #[error("session actor stopped: {0}")]
    ActorStopped(SessionId),

    #[error("privilege denied: {origin:?} cannot execute '{action}'")]
    PrivilegeDenied {
        origin: CallerOrigin,
        action: String,
    },

    #[error("protocol error: {0}")]
    Protocol(#[from] ProtocolError),

    #[error("policy error: {0}")]
    Policy(#[from] PolicyError),

    #[error("storage error: {0}")]
    Storage(#[from] StorageError),

    #[error("graph error: {0}")]
    Graph(#[from] GraphError),

    #[error("JSON serialization error: {0}")]
    Serde(#[from] serde_json::Error),
}

impl SessionError {
    pub fn to_server_error_response(&self) -> ServerResponse {
        match self {
            Self::Protocol(ProtocolError::SessionNotFound(sid)) => ServerResponse::Error {
                code: "SESSION_NOT_FOUND".into(),
                message: format!("session not found: {sid}"),
            },
            Self::Protocol(ProtocolError::RevisionConflict { expected, actual }) => {
                ServerResponse::Error {
                    code: "CAS_REVISION_CONFLICT".into(),
                    message: format!(
                        "optimistic CAS revision conflict: expected {expected}, actual {actual}"
                    ),
                }
            }
            Self::Protocol(ProtocolError::ApprovalNotFound(aid)) => ServerResponse::Error {
                code: "APPROVAL_NOT_FOUND".into(),
                message: format!("approval not found: {aid}"),
            },
            Self::PrivilegeDenied { origin, action }
            | Self::Policy(PolicyError::PrivilegeViolation { origin, action }) => {
                ServerResponse::Error {
                    code: ERR_AGENT_PRIVILEGE_DENIED.into(),
                    message: format!("caller {origin:?} forbidden from '{action}'"),
                }
            }
            other => ServerResponse::Error {
                code: "INTERNAL_SESSION_ERROR".into(),
                message: other.to_string(),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bytes::Bytes;
    use nexus_policy::{AgentProcessRegistry, ERR_L2_FORBIDDEN_HARD_INTERCEPT, PolicyEngine};
    use nexus_protocol::{AttachCursor, ClientRequest, ServerResponse};
    use nexus_storage::{SqliteStorage, StorageConfig};
    use nexus_types::{
        ApprovalDecision, CallerOrigin, CommandId, ConfigPatchOp, ConfigRiskLevel, ProjectId,
    };
    use nexus_vault::{InMemoryKeyProvider, NexusVault};
    use serde_json::json;
    use std::sync::Arc;
    use tempfile::TempDir;

    fn make_manager(tmp: &TempDir, ring_cap: Option<usize>) -> SessionManager {
        let storage = SqliteStorage::open(StorageConfig {
            root_dir: tmp.path().join("db"),
            group_commit_interval_ms: 10,
            max_batch_size: 32,
            enforce_apfs: true,
        })
        .unwrap();
        let keys = Arc::new(InMemoryKeyProvider::new());
        let vault = Arc::new(NexusVault::open(tmp.path().join("vault.nxcfg"), keys).unwrap());
        let registry = Arc::new(AgentProcessRegistry::new());
        let policy = Arc::new(PolicyEngine::new(vault, registry, None).unwrap());
        SessionManager::with_hot_ring_size(storage, policy, None, ring_cap).unwrap()
    }

    #[tokio::test]
    async fn v2_commit_event_and_ledger_replayed_fork_session() {
        use nexus_protocol::SemanticEventPayload;
        use nexus_types::{GraphNodeStatus, PermissionMode, SessionStatus};

        let tmp = TempDir::new().unwrap();
        let mgr = make_manager(&tmp, None);
        let parent = mgr
            .create_session(CommandId::new(), ProjectId::new(), "Parent".into(), vec![
                "pin-a".into(),
            ])
            .await
            .unwrap();
        let actor = mgr.get_actor(&parent.session_id).unwrap();
        for attempt in 1..=3u32 {
            actor
                .commit_event(
                    SemanticEventPayload::GraphNodeTransition {
                        node: "plan".into(),
                        status: GraphNodeStatus::Running,
                        attempt,
                        detail: None,
                    },
                    Some(SessionStatus::Running),
                )
                .await
                .unwrap();
        }
        let last = actor
            .commit_event(
                SemanticEventPayload::PermissionModeChanged {
                    mode: PermissionMode::Plan,
                    changed_by: "test".into(),
                },
                None,
            )
            .await
            .unwrap();
        assert_eq!(last.ledger_seq, 5);
        assert_eq!(actor.summary().await.unwrap().status, SessionStatus::Running);

        let parent_events = mgr.storage().load_events_after(&parent.session_id, 0).unwrap();
        assert_eq!(parent_events.len(), 5);

        let cmd = CommandId::new();
        let (child, cutoff) = mgr
            .fork_session(cmd.clone(), &parent.session_id, Some(3), None)
            .await
            .unwrap();
        assert_eq!(cutoff, 3);
        assert_eq!(child.title, "Parent (Fork)");
        assert_eq!(child.last_ledger_seq, 3);
        assert_eq!(child.project_id, parent.project_id);
        let child_events = mgr.storage().load_events_after(&child.session_id, 0).unwrap();
        assert_eq!(child_events.len(), 3);
        for (c, p) in child_events.iter().zip(parent_events.iter()) {
            assert_eq!(c.ledger_seq, p.ledger_seq);
            assert_eq!(c.payload, p.payload);
            assert_eq!(c.session_id, child.session_id);
        }
        assert_eq!(mgr.storage().verify_ledger_chain(&child.session_id).unwrap(), 3);
        // Child actor continues from the fork point.
        let child_actor = mgr.get_actor(&child.session_id).unwrap();
        let next = child_actor
            .commit_event(
                SemanticEventPayload::TurnCompleted {
                    summary: "child".into(),
                    usage: None,
                },
                None,
            )
            .await
            .unwrap();
        assert_eq!(next.ledger_seq, 4);
        // Idempotent replay of the same command id.
        let (again, _) = mgr
            .fork_session(cmd, &parent.session_id, Some(1), None)
            .await
            .unwrap();
        assert_eq!(again.session_id, child.session_id);
        // Out-of-range cutoff clamps to the parent's last seq.
        let (full, full_cut) = mgr
            .fork_session(CommandId::new(), &parent.session_id, Some(99), Some("Full".into()))
            .await
            .unwrap();
        assert_eq!(full_cut, 5);
        assert_eq!(full.title, "Full");
    }

    #[tokio::test]
    async fn gt05_dual_surface_concurrent_cas_approval_and_agent_spoof_rejection() {
        let tmp = TempDir::new().unwrap();
        let mgr = make_manager(&tmp, None);

        let created = mgr
            .handle_client_request(
                CallerOrigin::VerifiedHumanSurface,
                1001,
                "nexus-cli",
                ClientRequest::CreateSession {
                    command_id: CommandId::new(),
                    project_id: ProjectId::new(),
                    title: "GT-05 Relay".into(),
                    workspace_root: None,
                    permission_mode: None,
                },
            )
            .await;
        let sid = match created {
            ServerResponse::SessionCreated { summary } => summary.session_id,
            other => panic!("unexpected: {other:?}"),
        };

        let actor = mgr.get_actor(&sid).unwrap();
        let apr = actor
            .inject_approval(
                ConfigRiskLevel::L1Sensitive,
                "Allow custom proxy",
                "Set HTTP proxy",
                Some("+ proxy = 127.0.0.1:9000".into()),
            )
            .await
            .unwrap();

        // 1. AgentSubprocess attempts to approve L1 -> MUST be blocked!
        let spoof_resp = mgr
            .handle_client_request(
                CallerOrigin::AgentSubprocess,
                9999,
                "spoofed-cli",
                ClientRequest::ResolveApproval {
                    command_id: CommandId::new(),
                    session_id: sid.clone(),
                    approval_id: apr.approval_id.clone(),
                    expected_state_rev: apr.expected_state_rev,
                    decision: ApprovalDecision::ApproveOnce,
                },
            )
            .await;
        assert!(matches!(
            spoof_resp,
            ServerResponse::Error { ref code, .. } if code == ERR_AGENT_PRIVILEGE_DENIED
        ));

        // 2. CLI and Desktop fire ResolveApproval simultaneously with same expected_state_rev!
        let mgr_cli = mgr.clone();
        let mgr_desk = mgr.clone();
        let sid_c = sid.clone();
        let sid_d = sid.clone();
        let aid_c = apr.approval_id.clone();
        let aid_d = apr.approval_id.clone();
        let exp_rev = apr.expected_state_rev;

        let (r_cli, r_desk) = tokio::join!(
            mgr_cli.handle_client_request(
                CallerOrigin::VerifiedHumanSurface,
                2001,
                "nexus-cli",
                ClientRequest::ResolveApproval {
                    command_id: CommandId::new(),
                    session_id: sid_c,
                    approval_id: aid_c,
                    expected_state_rev: exp_rev,
                    decision: ApprovalDecision::ApproveOnce,
                },
            ),
            mgr_desk.handle_client_request(
                CallerOrigin::VerifiedHumanSurface,
                2002,
                "Nexus.app",
                ClientRequest::ResolveApproval {
                    command_id: CommandId::new(),
                    session_id: sid_d,
                    approval_id: aid_d,
                    expected_state_rev: exp_rev,
                    decision: ApprovalDecision::ApproveOnce,
                },
            )
        );

        let outcomes = [r_cli, r_desk];
        let applied_count = outcomes
            .iter()
            .filter(|r| matches!(r, ServerResponse::CommandApplied { .. }))
            .count();
        let idempotent_count = outcomes
            .iter()
            .filter(|r| matches!(r, ServerResponse::AlreadyResolvedIdempotent { .. }))
            .count();
        assert_eq!(applied_count, 1, "exactly one surface must advance state_rev");
        assert_eq!(
            idempotent_count, 1,
            "second racing surface must get AlreadyResolvedIdempotent"
        );

        // 3. L2 patch over session manager -> ERR_L2_FORBIDDEN_HARD_INTERCEPT
        let l2_resp = mgr
            .handle_client_request(
                CallerOrigin::AgentSubprocess,
                9999,
                "mcp",
                ClientRequest::ProposeConfigPatch {
                    command_id: CommandId::new(),
                    expected_revision: 1,
                    ops: vec![ConfigPatchOp::Set {
                        path: vec!["security".into(), "sandbox_enabled".into()],
                        value: json!(false),
                    }],
                },
            )
            .await;
        assert!(matches!(
            l2_resp,
            ServerResponse::Error { ref code, .. } if code == ERR_L2_FORBIDDEN_HARD_INTERCEPT
        ));
    }

    #[tokio::test]
    async fn hot_ring_eviction_vt100_shadow_screen_and_durable_session_mailbox() {
        let tmp = TempDir::new().unwrap();
        // Use small 2 KiB hot ring to prove bounded eviction + vt100 screen recovery on gap!
        let mgr = make_manager(&tmp, Some(2048));

        let s1 = mgr
            .create_session(CommandId::new(), ProjectId::new(), "Primary".into(), vec![])
            .await
            .unwrap();
        let s2 = mgr
            .create_session(CommandId::new(), ProjectId::new(), "Worker".into(), vec![])
            .await
            .unwrap();

        let actor1 = mgr.get_actor(&s1.session_id).unwrap();
        // Stream > 4 KiB of ANSI PTY output to trigger ring eviction while updating vt100 screen!
        for i in 0..100 {
            actor1
                .emit_pty_bytes(
                    1,
                    Bytes::from(format!("\x1b[32mCompiling crate_{i:02}...\x1b[0m\r\n")),
                )
                .await
                .unwrap();
        }
        actor1
            .emit_pty_bytes(1, Bytes::from_static(b"BUILD_FINAL_BANNER_SUCCESS\r\n"))
            .await
            .unwrap();

        // Late-attaching Desktop with cursor (0, 0) detects hot-ring eviction gap AND receives vt100 ANSI snapshot!
        let snap = mgr
            .attach_full(
                &s1.session_id,
                AttachCursor {
                    last_ledger_seq: 0,
                    last_stream_seq: 0,
                },
            )
            .await
            .unwrap();
        assert_eq!(snap.missed_ledger_events.len(), 1);
        assert!(snap.hot_catch_up.evicted_gap);
        assert!(
            snap.hot_catch_up.vt_ansi_snapshot.is_none(),
            "channel-0 composite snapshot must stay disabled"
        );
        let ansi_repaint = snap
            .hot_catch_up
            .pty_vt_snapshots
            .get(&1)
            .expect("per-PTY vt100 ANSI snapshot must be provided on channel 1");
        assert!(
            snap.hot_catch_up
                .chunks
                .iter()
                .any(|c| c.channel_id == 1 && !c.payload.is_empty()),
            "late-attach chunks must carry channel-1 VT repaint frame"
        );
        let mut verify_vt = VtShadowScreen::new(24, 80);
        verify_vt.feed_pty_bytes(ansi_repaint);
        assert!(verify_vt.plain_contents().contains("BUILD_FINAL_BANNER_SUCCESS"));

        // Per-PTY isolation & channel-0 rejection + targeted resize/close
        actor1
            .emit_pty_bytes(0, Bytes::from_static(b"AGENT_CHANNEL_ZERO_LEAK\r\n"))
            .await
            .unwrap();
        actor1
            .emit_pty_bytes(2, Bytes::from_static(b"SECOND_USER_SHELL\r\n"))
            .await
            .unwrap();
        actor1.resize_pty(2, 40, 132).await.unwrap();
        let snap2 = mgr
            .attach_full(
                &s1.session_id,
                AttachCursor {
                    last_ledger_seq: 0,
                    last_stream_seq: 0,
                },
            )
            .await
            .unwrap();
        assert!(!snap2.hot_catch_up.pty_vt_snapshots.contains_key(&0));
        assert!(snap2.hot_catch_up.pty_vt_snapshots.contains_key(&1));
        assert!(snap2.hot_catch_up.pty_vt_snapshots.contains_key(&2));
        let mut vt1 = VtShadowScreen::new(24, 80);
        vt1.feed_pty_bytes(&snap2.hot_catch_up.pty_vt_snapshots[&1]);
        assert!(!vt1.plain_contents().contains("SECOND_USER_SHELL"));
        assert!(!vt1.plain_contents().contains("AGENT_CHANNEL_ZERO_LEAK"));
        let mut vt2 = VtShadowScreen::new(40, 132);
        vt2.feed_pty_bytes(&snap2.hot_catch_up.pty_vt_snapshots[&2]);
        assert!(vt2.plain_contents().contains("SECOND_USER_SHELL"));
        assert!(!vt2.plain_contents().contains("BUILD_FINAL_BANNER_SUCCESS"));

        actor1.close_pty(2).await.unwrap();
        let snap3 = mgr
            .attach_full(
                &s1.session_id,
                AttachCursor {
                    last_ledger_seq: 0,
                    last_stream_seq: 0,
                },
            )
            .await
            .unwrap();
        assert!(!snap3.hot_catch_up.pty_vt_snapshots.contains_key(&2));

        // Terminal TurnFailed with status=None must still reset Running -> Idle
        actor1
            .commit_event(
                nexus_protocol::SemanticEventPayload::TurnFailed {
                    code: "ERR_OFFLINE_MUTATION_UNSUPPORTED".into(),
                    message: "offline".into(),
                    partial_summary: None,
                },
                None,
            )
            .await
            .unwrap();
        assert_eq!(
            actor1.summary().await.unwrap().status,
            nexus_types::SessionStatus::Idle
        );

        // Durable cross-session SessionMailbox roundtrip + ack
        let mut rx_mail = mgr.mailbox().subscribe(&s2.session_id);
        let sent = mgr
            .mailbox()
            .send(
                s1.session_id.clone(),
                s2.session_id.clone(),
                MailboxKind::DelegateAsync,
                "Audit Policy Module",
                &json!({ "scope": "crates/nexus-policy" }),
                1_700_000_123,
            )
            .await
            .unwrap();

        let live = rx_mail.recv().await.unwrap();
        assert_eq!(live.message_id, sent.message_id);
        mgr.storage().flush().await.unwrap();

        let pending = mgr.mailbox().poll_pending(&s2.session_id).unwrap();
        assert_eq!(pending.len(), 1);
        mgr.mailbox().ack(&sent.message_id, 1_700_000_200).await.unwrap();
        mgr.storage().flush().await.unwrap();
        assert!(mgr.mailbox().poll_pending(&s2.session_id).unwrap().is_empty());
    }

    #[tokio::test]
    async fn global_l1_config_approval_lifecycle_and_agent_spoof_rejection() {
        use nexus_protocol::SemanticEventPayload;

        let tmp = TempDir::new().unwrap();
        let mgr = make_manager(&tmp, None);
        let mut events_rx = mgr.subscribe_all_semantic_events();

        // 1. Propose global L1Sensitive config patch (`providers.magpie.base_url`) with no active session.
        let propose_resp = mgr
            .handle_client_request(
                CallerOrigin::VerifiedHumanSurface,
                3001,
                "nexus-cli",
                ClientRequest::ProposeConfigPatch {
                    command_id: CommandId::new(),
                    expected_revision: 1,
                    ops: vec![ConfigPatchOp::Set {
                        path: vec!["providers".into(), "magpie".into(), "base_url".into()],
                        value: json!("http://127.0.0.1:8787/v1"),
                    }],
                },
            )
            .await;
        let msg = match propose_resp {
            ServerResponse::Error { code, message } => {
                assert_eq!(code, "L1_APPROVAL_REQUIRED");
                message
            }
            other => panic!("expected L1_APPROVAL_REQUIRED, got {other:?}"),
        };

        // 2. Verify ApprovalPending was broadcast on global_events_tx so Nexus.app pops L1ApprovalModal.
        let pending_ev = events_rx.try_recv().expect("ApprovalPending must be broadcast");
        let approval_req = match pending_ev.payload {
            SemanticEventPayload::ApprovalPending { request } => request,
            other => panic!("expected ApprovalPending, got {other:?}"),
        };
        assert!(
            mgr.get_actor(&approval_req.session_id).is_err(),
            "global L1 config approval has no active SessionActor"
        );
        assert!(
            msg.contains(&approval_req.approval_id.0),
            "error message should carry approval id: {msg}"
        );

        // 3. AgentSubprocess attempting to approve the global L1 config MUST be blocked with PrivilegeViolation!
        let spoof_resp = mgr
            .handle_client_request(
                CallerOrigin::AgentSubprocess,
                9999,
                "spoofed-agent",
                ClientRequest::ResolveApproval {
                    command_id: CommandId::new(),
                    session_id: SessionId::default(),
                    approval_id: approval_req.approval_id.clone(),
                    expected_state_rev: approval_req.expected_state_rev,
                    decision: ApprovalDecision::ApproveOnce,
                },
            )
            .await;
        assert!(
            matches!(
                spoof_resp,
                ServerResponse::Error { ref code, .. } if code == ERR_AGENT_PRIVILEGE_DENIED
            ),
            "AgentSubprocess MUST be denied: {spoof_resp:?}"
        );

        // 4. VerifiedHumanSurface resolves approval (using a fresh `SessionId::default()`, matching CLI `--approve-l1`)
        //    -> commits config & broadcasts ApprovalResolved.
        let approve_resp = mgr
            .handle_client_request(
                CallerOrigin::VerifiedHumanSurface,
                3001,
                "nexus-cli",
                ClientRequest::ResolveApproval {
                    command_id: CommandId::new(),
                    session_id: SessionId::default(),
                    approval_id: approval_req.approval_id.clone(),
                    expected_state_rev: approval_req.expected_state_rev,
                    decision: ApprovalDecision::ApproveOnce,
                },
            )
            .await;
        let new_rev = match approve_resp {
            ServerResponse::CommandApplied { new_state_rev, .. } => new_state_rev,
            other => panic!("expected CommandApplied for verified human approval, got {other:?}"),
        };
        assert!(new_rev >= 2, "vault revision must advance on L1 commit");

        let resolved_ev = events_rx.try_recv().expect("ApprovalResolved must be broadcast");
        match resolved_ev.payload {
            SemanticEventPayload::ApprovalResolved {
                approval_id,
                decision,
                resolved_by,
            } => {
                assert_eq!(approval_id, approval_req.approval_id);
                assert_eq!(decision, ApprovalDecision::ApproveOnce);
                assert_eq!(resolved_by, "nexus-cli");
            }
            other => panic!("expected ApprovalResolved, got {other:?}"),
        }

        // Verify the config value was actually persisted in NexusVault!
        let get_resp = mgr
            .handle_client_request(
                CallerOrigin::VerifiedHumanSurface,
                3001,
                "nexus-cli",
                ClientRequest::GetConfig {
                    key: "providers.magpie.base_url".into(),
                },
            )
            .await;
        match get_resp {
            ServerResponse::ConfigValue { value, .. } => {
                assert_eq!(value, json!("http://127.0.0.1:8787/v1"));
            }
            other => panic!("expected ConfigValue, got {other:?}"),
        }

        // 5. Denying a second global L1 config patch broadcasts ApprovalResolved(Deny) and leaves value unchanged.
        let deny_propose = mgr
            .handle_client_request(
                CallerOrigin::VerifiedHumanSurface,
                3001,
                "nexus-cli",
                ClientRequest::ProposeConfigPatch {
                    command_id: CommandId::new(),
                    expected_revision: new_rev,
                    ops: vec![ConfigPatchOp::Set {
                        path: vec!["providers".into(), "magpie".into(), "base_url".into()],
                        value: json!("http://127.0.0.1:9999/v1"),
                    }],
                },
            )
            .await;
        assert!(matches!(
            deny_propose,
            ServerResponse::Error { ref code, .. } if code == "L1_APPROVAL_REQUIRED"
        ));
        let deny_req = match events_rx.try_recv().unwrap().payload {
            SemanticEventPayload::ApprovalPending { request } => request,
            other => panic!("expected ApprovalPending, got {other:?}"),
        };
        let deny_resp = mgr
            .handle_client_request(
                CallerOrigin::VerifiedHumanSurface,
                3001,
                "Nexus.app",
                ClientRequest::ResolveApproval {
                    command_id: CommandId::new(),
                    session_id: deny_req.session_id.clone(),
                    approval_id: deny_req.approval_id.clone(),
                    expected_state_rev: deny_req.expected_state_rev,
                    decision: ApprovalDecision::Deny,
                },
            )
            .await;
        assert!(matches!(deny_resp, ServerResponse::CommandApplied { .. }));
        let denied_ev = events_rx.try_recv().unwrap();
        assert!(matches!(
            denied_ev.payload,
            SemanticEventPayload::ApprovalResolved {
                decision: ApprovalDecision::Deny,
                ..
            }
        ));
        let after_deny = mgr
            .handle_client_request(
                CallerOrigin::VerifiedHumanSurface,
                3001,
                "nexus-cli",
                ClientRequest::GetConfig {
                    key: "providers.magpie.base_url".into(),
                },
            )
            .await;
        match after_deny {
            ServerResponse::ConfigValue { value, .. } => {
                assert_eq!(value, json!("http://127.0.0.1:8787/v1"));
            }
            other => panic!("expected unchanged ConfigValue, got {other:?}"),
        }
    }
}
