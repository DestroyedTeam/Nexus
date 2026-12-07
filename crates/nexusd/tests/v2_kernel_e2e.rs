//! Track V2-A kernel end-to-end suite (`crates/nexusd`):
//! 1. Persistent `RoleModelRouter` retry/backoff/failover + circuit breaker + `ProviderHealthStatus`
//! 2. Real `nexus-graph` `GraphNodeTransition` + `ToolCallObserved` events during a turn
//! 3. `PermissionMode::Plan` hard-deny, `Ask` approvals + `ApproveForSession` caching,
//!    `AutoEdit` `StagedDiffBatch` + byte-exact `RollbackDiffBatch` (+ CAS conflict)
//! 4. `ask_user_question` pause / resume via `AnswerUserQuestion`
//! 5. Ledger-replayed `ForkSession`
//! 6. Projects / Sections / Session meta / Artifacts SQLite persistence across daemon restarts
//! 7. `DispatchSubAgent` on the real `CleanRoomSubAgentScheduler` with disjoint write_paths

use async_trait::async_trait;
use futures_util::stream;
use nexus_protocol::{ClientRequest, SemanticEvent, SemanticEventPayload, ServerResponse};
use nexus_providers::{
    CanonicalContentPart, CanonicalRequest, CanonicalStreamChunk, FinishReason, ModelProvider,
    ProviderError, ProviderLocality, ProviderStream, ProviderTrack,
};
use nexus_types::{
    ApprovalDecision, ArtifactKind, CallerOrigin, CommandId, ContextSlice, GraphNodeStatus,
    ModelRole, PermissionMode, ProjectId, SessionId, SessionStatus, SubAgentRequest, SubAgentRunId,
    ToolCallStatus, UserQuestionAnswer,
};
use nexus_vault::InMemoryKeyProvider;
use nexusd::{DaemonConfig, NexusDaemon};
use parking_lot::Mutex;
use serde_json::{Value, json};
use std::collections::VecDeque;
use std::fs;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;
use tempfile::TempDir;
use tokio::sync::broadcast;

// ---------------------------------------------------------------------------------------------
// Scripted mock model provider
// ---------------------------------------------------------------------------------------------

#[derive(Clone)]
enum Step {
    Fail(ProviderError),
    Text(String),
    Tools(Vec<(String, Value)>),
}

struct ScriptedProvider {
    id: String,
    family: String,
    script: Mutex<VecDeque<Step>>,
    fallback_text: String,
    requests: Mutex<Vec<CanonicalRequest>>,
}

impl ScriptedProvider {
    fn new(id: &str, family: &str, steps: Vec<Step>, fallback_text: &str) -> Arc<Self> {
        Arc::new(Self {
            id: id.into(),
            family: family.into(),
            script: Mutex::new(steps.into()),
            fallback_text: fallback_text.into(),
            requests: Mutex::new(Vec::new()),
        })
    }
    fn requests(&self) -> Vec<CanonicalRequest> {
        self.requests.lock().clone()
    }
}

#[async_trait]
impl ModelProvider for ScriptedProvider {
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
        req: CanonicalRequest,
    ) -> Result<ProviderStream, ProviderError> {
        self.requests.lock().push(req);
        let step = self
            .script
            .lock()
            .pop_front()
            .unwrap_or_else(|| Step::Text(self.fallback_text.clone()));
        let chunks: Vec<CanonicalStreamChunk> = match step {
            Step::Fail(err) => return Err(err),
            Step::Text(t) => vec![
                CanonicalStreamChunk::TextDelta { index: 0, text: t },
                CanonicalStreamChunk::Finish {
                    reason: FinishReason::Stop,
                },
            ],
            Step::Tools(calls) => {
                let mut v = Vec::new();
                for (i, (name, args)) in calls.into_iter().enumerate() {
                    let call_id = format!("call_{}_{}", i, ulid::Ulid::new());
                    v.push(CanonicalStreamChunk::ToolCallStart {
                        index: i as u32,
                        call_id: call_id.clone(),
                        name,
                    });
                    v.push(CanonicalStreamChunk::ToolCallArgumentsDelta {
                        index: i as u32,
                        call_id: Some(call_id),
                        arguments_delta: args.to_string(),
                    });
                }
                v.push(CanonicalStreamChunk::Finish {
                    reason: FinishReason::ToolCalls,
                });
                v
            }
        };
        Ok(Box::pin(stream::iter(chunks.into_iter().map(Ok))))
    }
    async fn health_probe(&self) -> Result<(), ProviderError> {
        Ok(())
    }
}

fn upstream_503() -> ProviderError {
    ProviderError::Upstream5xx {
        status: 503,
        message: "magpie gateway overloaded".into(),
    }
}

// ---------------------------------------------------------------------------------------------
// Harness helpers
// ---------------------------------------------------------------------------------------------

struct Harness {
    _sock: TempDir,
    data: TempDir,
    keys: Arc<InMemoryKeyProvider>,
    daemon: NexusDaemon,
}

async fn boot() -> Harness {
    let sock = TempDir::new_in("/tmp").unwrap();
    let data = TempDir::new().unwrap();
    let keys = Arc::new(InMemoryKeyProvider::new());
    let daemon = NexusDaemon::boot(
        DaemonConfig::new(data.path(), sock.path()),
        keys.clone(),
        None,
    )
    .await
    .unwrap();
    daemon.ecosystem().set_env_secret_fallback(false);
    Harness {
        _sock: sock,
        data,
        keys,
        daemon,
    }
}

impl Harness {
    async fn rpc(&self, origin: CallerOrigin, req: ClientRequest) -> ServerResponse {
        self.daemon
            .ecosystem()
            .handle_client_request(self.daemon.sessions(), origin, "v2-e2e", None, &req)
            .await
            .expect("V2 kernel RPC must be served by NexusEcosystemHub")
    }

    async fn human(&self, req: ClientRequest) -> ServerResponse {
        self.rpc(CallerOrigin::VerifiedHumanSurface, req).await
    }

    async fn new_session(&self, ws: &Path) -> SessionId {
        self.daemon
            .sessions()
            .create_session(
                CommandId::new(),
                ProjectId(ws.to_string_lossy().into_owned()),
                "V2 kernel".into(),
                Vec::new(),
            )
            .await
            .unwrap()
            .session_id
    }

    /// Submits a prompt, drives the turn, and returns every semantic event until `TurnCompleted`.
    async fn run_turn(&self, sid: &SessionId, prompt: &str) -> (Vec<SemanticEvent>, String) {
        let actor = self.daemon.sessions().get_actor(sid).unwrap();
        let mut rx = actor.subscribe_semantic();
        let rev = actor.summary().await.unwrap().state_rev;
        actor
            .submit_prompt(
                CallerOrigin::VerifiedHumanSurface,
                CommandId::new(),
                rev,
                prompt.into(),
            )
            .await
            .unwrap();
        self.daemon.ecosystem().spawn_turn_execution(
            self.daemon.sessions().clone(),
            self.daemon.memory().clone(),
            sid.clone(),
            prompt.into(),
        );
        collect_until_turn_completed(&mut rx).await
    }

    async fn set_mode(&self, sid: &SessionId, mode: PermissionMode) {
        let resp = self
            .human(ClientRequest::SetSessionPermissionMode {
                command_id: CommandId::new(),
                session_id: sid.clone(),
                mode,
            })
            .await;
        assert!(
            matches!(resp, ServerResponse::CommandApplied { .. }),
            "{resp:?}"
        );
    }
}

async fn collect_until_turn_completed(
    rx: &mut broadcast::Receiver<SemanticEvent>,
) -> (Vec<SemanticEvent>, String) {
    let mut events = Vec::new();
    let res = tokio::time::timeout(Duration::from_secs(60), async {
        loop {
            match rx.recv().await {
                Ok(ev) => {
                    let done = match &ev.payload {
                        SemanticEventPayload::TurnCompleted { summary, .. } => Some(summary.clone()),
                        _ => None,
                    };
                    events.push(ev);
                    if let Some(s) = done {
                        return s;
                    }
                }
                Err(broadcast::error::RecvError::Lagged(_)) => continue,
                Err(broadcast::error::RecvError::Closed) => panic!("semantic channel closed"),
            }
        }
    })
    .await
    .expect("turn must complete within 60s");
    (events, res)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn fatal_provider_transport_emits_turn_failed_and_returns_session_to_idle() {
    let h = boot().await;
    let ws = TempDir::new().unwrap();
    let provider = ScriptedProvider::new(
        "fatal-provider",
        "test",
        vec![Step::Fail(ProviderError::Transport("connection reset".into()))],
        "unused",
    );
    h.daemon
        .ecosystem()
        .install_manual_role_pools(vec![(ModelRole::SessionPrimary, vec![provider])]);
    h.daemon
        .ecosystem()
        .configure_router(0, 3, Duration::ZERO);
    let sid = h.new_session(ws.path()).await;
    let actor = h.daemon.sessions().get_actor(&sid).unwrap();
    let mut rx = actor.subscribe_semantic();
    let rev = actor.summary().await.unwrap().state_rev;
    actor
        .submit_prompt(
            CallerOrigin::VerifiedHumanSurface,
            CommandId::new(),
            rev,
            "trigger fatal provider failure".into(),
        )
        .await
        .unwrap();
    h.daemon.ecosystem().spawn_turn_execution(
        h.daemon.sessions().clone(),
        h.daemon.memory().clone(),
        sid.clone(),
        "trigger fatal provider failure".into(),
    );

    let mut events = Vec::new();
    let failed = tokio::time::timeout(Duration::from_secs(60), async {
        loop {
            match rx.recv().await {
                Ok(ev) => {
                    let is_failed = matches!(ev.payload, SemanticEventPayload::TurnFailed { .. });
                    events.push(ev);
                    if is_failed {
                        break;
                    }
                }
                Err(broadcast::error::RecvError::Lagged(_)) => continue,
                Err(broadcast::error::RecvError::Closed) => panic!("semantic channel closed"),
            }
        }
    })
    .await;
    failed.expect("fatal provider turn must settle with TurnFailed");
    assert!(events
        .iter()
        .any(|ev| matches!(ev.payload, SemanticEventPayload::TurnFailed { ref code, .. } if code == "ERR_PROVIDER_ROUTING")));
    assert!(!events
        .iter()
        .any(|ev| matches!(ev.payload, SemanticEventPayload::TurnCompleted { .. })));
    assert_eq!(actor.summary().await.unwrap().status, SessionStatus::Idle);
}

fn tool_traces(events: &[SemanticEvent], tool: &str) -> Vec<nexus_types::ToolCallTrace> {
    events
        .iter()
        .filter_map(|e| match &e.payload {
            SemanticEventPayload::ToolCallObserved { trace } if trace.tool_name == tool => {
                Some(trace.clone())
            }
            _ => None,
        })
        .collect()
}

fn tool_result_texts(req: &CanonicalRequest) -> Vec<String> {
    req.messages
        .iter()
        .flat_map(|m| m.parts.iter())
        .filter_map(|p| match p {
            CanonicalContentPart::ToolResult { content, .. } => Some(content.clone()),
            _ => None,
        })
        .collect()
}

fn blake3_hex(bytes: &[u8]) -> String {
    blake3::hash(bytes).to_hex().to_string()
}

// ---------------------------------------------------------------------------------------------
// 1. Persistent router: retry/backoff/failover/circuit breaker + ProviderHealthStatus
// ---------------------------------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn v2_persistent_router_retry_backoff_failover_and_provider_health() {
    let h = boot().await;
    let ws = TempDir::new().unwrap();
    let hub = h.daemon.ecosystem();

    let flaky = ScriptedProvider::new(
        "magpie/auto/deepseek-v4-pro",
        "deepseek",
        vec![
            Step::Fail(upstream_503()),
            Step::Fail(upstream_503()),
            Step::Fail(upstream_503()),
        ],
        "flaky-recovered",
    );
    let backup =
        ScriptedProvider::new("magpie/group/glm-5.4", "zhipu-glm", vec![], "pong from glm");
    hub.install_manual_role_pools(vec![(
        ModelRole::SessionPrimary,
        vec![flaky.clone() as Arc<dyn ModelProvider>, backup.clone()],
    )]);
    // max_retries=1 (2 attempts), breaker opens at 2 consecutive failures, 1ms retry base.
    hub.configure_router(1, 2, Duration::from_millis(1));
    // Long breaker cooldown so the open circuit is observable across turns + health RPC.
    hub.router().update_config(|c| {
        c.base_backoff = Duration::from_secs(30);
        c.max_backoff = Duration::from_secs(60);
    });

    let router_before = hub.router();
    let sid = h.new_session(ws.path()).await;
    let (_ev1, summary1) = h.run_turn(&sid, "ping").await;
    assert_eq!(summary1, "pong from glm");

    let flaky_health = router_before
        .provider_health("magpie/auto/deepseek-v4-pro")
        .expect("health counters recorded");
    assert_eq!(
        flaky_health.total_requests, 2,
        "1 attempt + 1 backoff retry"
    );
    assert_eq!(flaky_health.consecutive_failures, 2);
    assert!(
        router_before
            .sink_state_for("magpie/auto/deepseek-v4-pro")
            .is_some(),
        "breaker open"
    );
    assert_eq!(flaky.requests().len(), 2);
    assert_eq!(
        backup.requests().len(),
        1,
        "failover to the next fallback-chain slot"
    );

    // Second turn: same persistent router; the open breaker skips the flaky slot entirely.
    let (_ev2, summary2) = h.run_turn(&sid, "ping again").await;
    assert_eq!(summary2, "pong from glm");
    assert!(
        Arc::ptr_eq(&router_before, &hub.router()),
        "router must never be rebuilt per turn"
    );
    assert_eq!(flaky.requests().len(), 2, "cooldown persisted across turns");
    assert_eq!(
        router_before
            .provider_health("magpie/group/glm-5.4")
            .unwrap()
            .total_successes,
        2
    );

    match h.human(ClientRequest::ProviderHealthStatus).await {
        ServerResponse::ProviderHealthReport {
            entries,
            total_cost_usd,
        } => {
            let flaky_e = entries
                .iter()
                .find(|e| e.provider_id == "magpie/auto/deepseek-v4-pro")
                .unwrap();
            assert!(flaky_e.in_cooldown && !flaky_e.healthy);
            assert!(flaky_e.cooldown_remaining_ms > 0);
            assert!(flaky_e.last_error.as_deref().unwrap_or("").contains("503"));
            let glm = entries
                .iter()
                .find(|e| e.provider_id == "magpie/group/glm-5.4")
                .unwrap();
            assert!(glm.healthy && !glm.in_cooldown);
            assert_eq!(glm.role, ModelRole::SessionPrimary);
            assert!(glm.total_requests >= 2);
            assert!(glm.total_input_tokens > 0 && glm.total_output_tokens > 0);
            assert!(total_cost_usd > 0.0);
        }
        other => panic!("unexpected: {other:?}"),
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn v2_magpie_gateway_pools_built_from_vault_without_network() {
    let h = boot().await;
    let hub = h.daemon.ecosystem();
    // Seal the Magpie key + point `providers.magpie.base_url` at a (never contacted) gateway.
    h.daemon
        .vault()
        .store_credential("magpie.api_key", "magpie", b"mg-test-key", 1)
        .unwrap();
    let rev = h.daemon.vault().current_revision().unwrap();
    let outcome = h
        .daemon
        .policy()
        .evaluate_config_patch(
            CallerOrigin::VerifiedHumanSurface,
            std::process::id(),
            None,
            1,
            rev,
            vec![nexus_types::ConfigPatchOp::Set {
                path: vec!["providers".into(), "magpie".into(), "base_url".into()],
                value: json!("http://127.0.0.1:9/v1"),
            }],
            1_700_000_000,
        )
        .unwrap();
    if let nexus_policy::PolicyPatchOutcome::SuspendedForL1Approval {
        approval_request, ..
    } = outcome
    {
        h.daemon
            .policy()
            .resolve_l1_config_approval(
                CallerOrigin::VerifiedHumanSurface,
                std::process::id(),
                &approval_request.approval_id,
                ApprovalDecision::ApproveOnce,
                1_700_000_001,
            )
            .unwrap();
    }

    match h.human(ClientRequest::ProviderHealthStatus).await {
        ServerResponse::ProviderHealthReport { entries, .. } => {
            let primary: Vec<_> = entries
                .iter()
                .filter(|e| e.role == ModelRole::SessionPrimary)
                .map(|e| e.provider_id.as_str())
                .collect();
            assert_eq!(primary.first(), Some(&"magpie/auto/deepseek-v4-pro"));
            assert!(primary.contains(&"magpie/group/glm-5.4"));
            assert!(primary.contains(&"magpie/group/kimi-k3.1-pro"));
            for role in [
                ModelRole::SubagentExplore,
                ModelRole::SubagentImplement,
                ModelRole::SubagentReview,
                ModelRole::BackgroundUtility,
            ] {
                assert!(
                    entries.iter().any(|e| e.role == role),
                    "{role:?} pool populated"
                );
            }
            let review_first = entries
                .iter()
                .find(|e| e.role == ModelRole::SubagentReview)
                .unwrap();
            assert_eq!(review_first.provider_id, "magpie/group/kimi-k3.1-pro");
            assert!(
                entries.iter().all(|e| e.provider_id.starts_with("magpie/")
                    || e.provider_id.starts_with("ollama/")),
                "only Magpie gateway slots are routed: {entries:?}"
            );
        }
        other => panic!("unexpected: {other:?}"),
    }
    let router = hub.router();
    assert_eq!(
        router.config().max_retries,
        3,
        "routing.max_retries honoured"
    );
    assert_eq!(router.config().circuit_breaker_threshold, 3);
}

// ---------------------------------------------------------------------------------------------
// 2. Real GraphNodeTransition + ToolCallObserved events
// ---------------------------------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn v2_graph_node_transitions_and_clean_tool_traces_during_turn() {
    let h = boot().await;
    let ws = TempDir::new().unwrap();
    fs::write(ws.path().join("notes.txt"), "NEXUS_V2=graph\n").unwrap();
    let provider = ScriptedProvider::new(
        "magpie/auto/deepseek-v4-pro",
        "deepseek",
        vec![
            Step::Tools(vec![
                ("fs_read".into(), json!({ "path": "notes.txt" })),
                (
                    "code_intel".into(),
                    json!({ "action": "symbols", "path": "notes.txt" }),
                ),
            ]),
            Step::Text("notes.txt says NEXUS_V2=graph".into()),
        ],
        "unused",
    );
    h.daemon
        .ecosystem()
        .install_manual_role_pools(vec![(ModelRole::SessionPrimary, vec![provider.clone()])]);
    let sid = h.new_session(ws.path()).await;
    let (events, summary) = h.run_turn(&sid, "What does notes.txt say?").await;
    assert_eq!(summary, "notes.txt says NEXUS_V2=graph");
    assert!(!summary.contains("[ComputerUse="));

    let transitions: Vec<(String, GraphNodeStatus, u32)> = events
        .iter()
        .filter_map(|e| match &e.payload {
            SemanticEventPayload::GraphNodeTransition {
                node,
                status,
                attempt,
                ..
            } => Some((node.clone(), *status, *attempt)),
            _ => None,
        })
        .collect();
    let has = |n: &str, s: GraphNodeStatus, a: u32| {
        transitions
            .iter()
            .any(|(nn, ss, aa)| nn == n && *ss == s && *aa == a)
    };
    assert!(has("plan", GraphNodeStatus::Running, 1), "{transitions:?}");
    assert!(has("plan", GraphNodeStatus::Completed, 1));
    assert!(has("tool_fanout", GraphNodeStatus::Running, 1));
    assert!(has("tool_fanout", GraphNodeStatus::Completed, 1));
    assert!(has("plan", GraphNodeStatus::Running, 2));
    assert_eq!(
        transitions.last().map(|t| (t.0.as_str(), t.1)),
        Some(("finalize", GraphNodeStatus::Completed))
    );

    let reads = tool_traces(&events, "fs_read");
    assert_eq!(reads.len(), 2, "Running + Succeeded");
    assert_eq!(reads[0].status, ToolCallStatus::Running);
    assert_eq!(reads[1].status, ToolCallStatus::Succeeded);
    assert!(reads[1].duration_ms.is_some());
    assert!(
        reads[1]
            .output_preview
            .as_deref()
            .unwrap()
            .contains("NEXUS_V2")
    );
    assert!(reads[1].output_preview.as_deref().unwrap().chars().count() <= 401);
    assert_eq!(reads[1].summary, "Read notes.txt");

    // Second LLM call received both parallel fan-out tool results in original order.
    let reqs = provider.requests();
    assert_eq!(reqs.len(), 2);
    let results = tool_result_texts(&reqs[1]);
    assert_eq!(results.len(), 2);
    assert!(results[0].contains("NEXUS_V2=graph"));
    assert!(reqs[0].tools.iter().any(|t| t.name == "ask_user_question"));
    assert!(reqs[0].tools.iter().any(|t| t.name == "dispatch_subagent"));

    // Durable on the hash-chained SQLite ledger.
    let persisted = h.daemon.storage().load_events_after(&sid, 0).unwrap();
    assert!(
        persisted
            .iter()
            .any(|e| matches!(e.payload, SemanticEventPayload::GraphNodeTransition { .. }))
    );
    assert!(h.daemon.storage().verify_ledger_chain(&sid).unwrap() > 0);
}

// ---------------------------------------------------------------------------------------------
// 3. Four-mode permissions
// ---------------------------------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn v2_plan_mode_hard_denies_file_writes() {
    let h = boot().await;
    let ws = TempDir::new().unwrap();
    let provider = ScriptedProvider::new(
        "magpie/auto/deepseek-v4-pro",
        "deepseek",
        vec![
            Step::Tools(vec![(
                "fs_edit_cas".into(),
                json!({ "mutations": [{ "kind": "create", "path": "plan_blocked.txt", "content": "nope\n" }] }),
            )]),
            Step::Text("Understood, presenting a plan instead.".into()),
        ],
        "unused",
    );
    h.daemon
        .ecosystem()
        .install_manual_role_pools(vec![(ModelRole::SessionPrimary, vec![provider.clone()])]);
    let sid = h.new_session(ws.path()).await;

    // Agent subprocesses can never change their own permission posture.
    let spoof = h
        .rpc(
            CallerOrigin::AgentSubprocess,
            ClientRequest::SetSessionPermissionMode {
                command_id: CommandId::new(),
                session_id: sid.clone(),
                mode: PermissionMode::FullAccess,
            },
        )
        .await;
    assert!(matches!(spoof, ServerResponse::Error { .. }));

    h.set_mode(&sid, PermissionMode::Plan).await;
    let ledger = h.daemon.storage().load_events_after(&sid, 0).unwrap();
    assert!(ledger.iter().any(|e| matches!(
        e.payload,
        SemanticEventPayload::PermissionModeChanged {
            mode: PermissionMode::Plan,
            ..
        }
    )));

    let (events, summary) = h.run_turn(&sid, "Create plan_blocked.txt").await;
    assert_eq!(summary, "Understood, presenting a plan instead.");
    assert!(!ws.path().join("plan_blocked.txt").exists());
    let traces = tool_traces(&events, "fs_edit_cas");
    assert_eq!(traces.last().unwrap().status, ToolCallStatus::Denied);
    assert!(
        !events
            .iter()
            .any(|e| matches!(e.payload, SemanticEventPayload::ApprovalPending { .. }))
    );
    let results = tool_result_texts(&provider.requests()[1]);
    assert!(results[0].contains("ERR_PERMISSION_DENIED"));
    assert!(results[0].contains("Plan mode is strictly read-only"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn v2_ask_mode_approval_pending_with_diff_and_approve_for_session_cache() {
    let h = boot().await;
    let ws = TempDir::new().unwrap();
    let created = "hello v2\n";
    let replaced = "hello v2 (edited)\n";
    let provider = ScriptedProvider::new(
        "magpie/auto/deepseek-v4-pro",
        "deepseek",
        vec![
            Step::Tools(vec![(
                "fs_edit_cas".into(),
                json!({ "mutations": [{ "kind": "create", "path": "ask.txt", "content": created }] }),
            )]),
            Step::Tools(vec![(
                "fs_edit_cas".into(),
                json!({ "mutations": [{
                    "kind": "replace_full",
                    "path": "ask.txt",
                    "expected_blake3": blake3_hex(created.as_bytes()),
                    "content": replaced
                }] }),
            )]),
            Step::Text("Both edits applied.".into()),
        ],
        "unused",
    );
    h.daemon
        .ecosystem()
        .install_manual_role_pools(vec![(ModelRole::SessionPrimary, vec![provider.clone()])]);
    let sid = h.new_session(ws.path()).await;
    h.set_mode(&sid, PermissionMode::Ask).await;

    // Human approver: resolves every ApprovalPending with ApproveForSession.
    let actor = h.daemon.sessions().get_actor(&sid).unwrap();
    let mut approver_rx = actor.subscribe_semantic();
    let approver_actor = actor.clone();
    let approvals_seen = Arc::new(Mutex::new(Vec::new()));
    let seen = approvals_seen.clone();
    let approver = tokio::spawn(async move {
        while let Ok(ev) = approver_rx.recv().await {
            match ev.payload {
                SemanticEventPayload::ApprovalPending { request } => {
                    seen.lock().push(request.clone());
                    approver_actor
                        .resolve_approval(
                            CallerOrigin::VerifiedHumanSurface,
                            "desktop",
                            CommandId::new(),
                            request.approval_id,
                            request.expected_state_rev,
                            ApprovalDecision::ApproveForSession,
                        )
                        .await
                        .unwrap();
                }
                SemanticEventPayload::TurnCompleted { .. } => break,
                _ => {}
            }
        }
    });

    let (events, summary) = h.run_turn(&sid, "create then edit ask.txt").await;
    approver.await.unwrap();
    assert_eq!(summary, "Both edits applied.");
    assert_eq!(
        fs::read_to_string(ws.path().join("ask.txt")).unwrap(),
        replaced
    );

    let approvals = approvals_seen.lock().clone();
    assert_eq!(
        approvals.len(),
        1,
        "second identical tool pattern must not nag"
    );
    let preview = approvals[0].diff_preview.clone().unwrap_or_default();
    assert!(
        preview.contains("+hello v2"),
        "unified diff preview: {preview}"
    );
    assert_eq!(h.daemon.ecosystem().session_grant_count(&sid), 1);
    let edits = tool_traces(&events, "fs_edit_cas");
    assert_eq!(
        edits
            .iter()
            .filter(|t| t.status == ToolCallStatus::Succeeded)
            .count(),
        2
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn v2_auto_edit_staged_diff_batch_and_byte_exact_rollback() {
    let h = boot().await;
    let ws = TempDir::new().unwrap();
    fs::create_dir_all(ws.path().join("src")).unwrap();
    let original: &[u8] =
        b"pub fn v1() -> u8 {\r\n    1\r\n}\n\xef\xbb\xbf// trailing bom-ish bytes\n";
    fs::write(ws.path().join("src/lib.rs"), original).unwrap();
    let original_str = String::from_utf8(original.to_vec()).unwrap();

    let provider = ScriptedProvider::new(
        "magpie/auto/deepseek-v4-pro",
        "deepseek",
        vec![
            Step::Tools(vec![(
                "fs_edit_cas".into(),
                json!({ "mutations": [
                    {
                        "kind": "replace_full",
                        "path": "src/lib.rs",
                        "expected_blake3": blake3_hex(original),
                        "content": "pub fn v2() -> u8 {\n    2\n}\n"
                    },
                    { "kind": "create", "path": "src/added.rs", "content": "pub const ADDED: bool = true;\n" }
                ] }),
            )]),
            Step::Text("Refactor applied.".into()),
            // Turn 2 (CAS conflict scenario)
            Step::Tools(vec![(
                "fs_edit_cas".into(),
                json!({ "mutations": [{ "kind": "create", "path": "conflict.txt", "content": "agent\n" }] }),
            )]),
            Step::Text("Created conflict.txt.".into()),
        ],
        "unused",
    );
    h.daemon
        .ecosystem()
        .install_manual_role_pools(vec![(ModelRole::SessionPrimary, vec![provider.clone()])]);
    let sid = h.new_session(ws.path()).await;
    h.set_mode(&sid, PermissionMode::AutoEdit).await;

    let (events, summary) = h.run_turn(&sid, "refactor").await;
    assert_eq!(summary, "Refactor applied.");
    assert!(
        !events
            .iter()
            .any(|e| matches!(e.payload, SemanticEventPayload::ApprovalPending { .. }))
    );
    let batch = events
        .iter()
        .find_map(|e| match &e.payload {
            SemanticEventPayload::StagedDiffBatch { batch } => Some(batch.clone()),
            _ => None,
        })
        .expect("AutoEdit must emit StagedDiffBatch");
    assert!(batch.rollback_available);
    assert_eq!(batch.files.len(), 2);
    let lib = batch.files.iter().find(|f| f.path == "src/lib.rs").unwrap();
    assert!(lib.before_sha256.is_some() && lib.after_sha256.is_some());
    assert!(lib.added_lines > 0 && lib.removed_lines > 0);
    let added = batch
        .files
        .iter()
        .find(|f| f.path == "src/added.rs")
        .unwrap();
    assert!(added.before_sha256.is_none());
    // Graph phases for the edit + verify path.
    let nodes: Vec<String> = events
        .iter()
        .filter_map(|e| match &e.payload {
            SemanticEventPayload::GraphNodeTransition { node, status, .. }
                if *status == GraphNodeStatus::Completed =>
            {
                Some(node.clone())
            }
            _ => None,
        })
        .collect();
    assert!(nodes.contains(&"edit_2pc".to_string()), "{nodes:?}");
    assert!(nodes.contains(&"verify".to_string()), "{nodes:?}");
    assert_ne!(fs::read(ws.path().join("src/lib.rs")).unwrap(), original);
    assert!(ws.path().join("src/added.rs").exists());

    match h
        .human(ClientRequest::RollbackDiffBatch {
            command_id: CommandId::new(),
            session_id: sid.clone(),
            batch_id: batch.batch_id.clone(),
        })
        .await
    {
        ServerResponse::DiffBatchRolledBack {
            batch_id,
            restored_files,
        } => {
            assert_eq!(batch_id, batch.batch_id);
            assert_eq!(restored_files.len(), 2);
        }
        other => panic!("unexpected: {other:?}"),
    }
    assert_eq!(
        fs::read(ws.path().join("src/lib.rs")).unwrap(),
        original,
        "exact bytes restored"
    );
    assert_eq!(
        fs::read_to_string(ws.path().join("src/lib.rs")).unwrap(),
        original_str
    );
    assert!(
        !ws.path().join("src/added.rs").exists(),
        "created file removed"
    );
    let again = h
        .human(ClientRequest::RollbackDiffBatch {
            command_id: CommandId::new(),
            session_id: sid.clone(),
            batch_id: batch.batch_id.clone(),
        })
        .await;
    assert!(
        matches!(again, ServerResponse::Error { ref code, .. } if code == "ERR_DIFF_BATCH_ALREADY_ROLLED_BACK")
    );

    // CAS guard: a human edit after the batch blocks rollback instead of clobbering it.
    let (events2, _) = h.run_turn(&sid, "create conflict.txt").await;
    let batch2 = events2
        .iter()
        .find_map(|e| match &e.payload {
            SemanticEventPayload::StagedDiffBatch { batch } => Some(batch.clone()),
            _ => None,
        })
        .unwrap();
    fs::write(ws.path().join("conflict.txt"), "human edit\n").unwrap();
    let conflict = h
        .human(ClientRequest::RollbackDiffBatch {
            command_id: CommandId::new(),
            session_id: sid.clone(),
            batch_id: batch2.batch_id,
        })
        .await;
    assert!(
        matches!(conflict, ServerResponse::Error { ref code, .. } if code == "ERR_ROLLBACK_CAS_CONFLICT")
    );
    assert_eq!(
        fs::read_to_string(ws.path().join("conflict.txt")).unwrap(),
        "human edit\n"
    );
}

// ---------------------------------------------------------------------------------------------
// 4. ask_user_question pause / resume
// ---------------------------------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn v2_ask_user_question_pauses_and_resumes_on_answer() {
    let h = boot().await;
    let ws = TempDir::new().unwrap();
    let provider = ScriptedProvider::new(
        "magpie/auto/deepseek-v4-pro",
        "deepseek",
        vec![
            Step::Tools(vec![(
                "ask_user_question".into(),
                json!({
                    "title": "Storage backend",
                    "questions": [{
                        "id": "db",
                        "header": "Database",
                        "question": "Which database should the service use?",
                        "options": [
                            { "label": "sqlite", "description": "embedded" },
                            { "label": "postgres", "description": "server" }
                        ]
                    }]
                }),
            )]),
            Step::Text("Proceeding with sqlite.".into()),
        ],
        "unused",
    );
    h.daemon
        .ecosystem()
        .install_manual_role_pools(vec![(ModelRole::SessionPrimary, vec![provider.clone()])]);
    let sid = h.new_session(ws.path()).await;
    let actor = h.daemon.sessions().get_actor(&sid).unwrap();
    let mut rx = actor.subscribe_semantic();
    let rev = actor.summary().await.unwrap().state_rev;
    actor
        .submit_prompt(
            CallerOrigin::VerifiedHumanSurface,
            CommandId::new(),
            rev,
            "build it".into(),
        )
        .await
        .unwrap();
    h.daemon.ecosystem().spawn_turn_execution(
        h.daemon.sessions().clone(),
        h.daemon.memory().clone(),
        sid.clone(),
        "build it".into(),
    );

    let request = tokio::time::timeout(Duration::from_secs(30), async {
        loop {
            if let Ok(ev) = rx.recv().await
                && let SemanticEventPayload::UserQuestionPending { request } = ev.payload
            {
                return request;
            }
        }
    })
    .await
    .expect("UserQuestionPending must be emitted");
    assert_eq!(request.title, "Storage backend");
    assert_eq!(request.questions[0].options.len(), 2);
    assert_eq!(actor.summary().await.unwrap().status, SessionStatus::Paused);

    // Turn is genuinely suspended.
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(
        provider.requests().len(),
        1,
        "no LLM call while awaiting the answer"
    );

    let answers = vec![UserQuestionAnswer {
        question_item_id: "db".into(),
        selected_labels: vec!["sqlite".into()],
        freeform_text: Some("keep it local".into()),
    }];
    let spoof = h
        .rpc(
            CallerOrigin::AgentSubprocess,
            ClientRequest::AnswerUserQuestion {
                command_id: CommandId::new(),
                session_id: sid.clone(),
                question_id: request.question_id.clone(),
                answers: answers.clone(),
            },
        )
        .await;
    assert!(
        matches!(spoof, ServerResponse::Error { .. }),
        "agents cannot answer for the human"
    );

    let answered = h
        .human(ClientRequest::AnswerUserQuestion {
            command_id: CommandId::new(),
            session_id: sid.clone(),
            question_id: request.question_id.clone(),
            answers: answers.clone(),
        })
        .await;
    assert!(
        matches!(answered, ServerResponse::CommandApplied { .. }),
        "{answered:?}"
    );

    let (_events, summary) = collect_until_turn_completed(&mut rx).await;
    assert_eq!(summary, "Proceeding with sqlite.");
    let results = tool_result_texts(&provider.requests()[1]);
    let parsed: Value = serde_json::from_str(&results[0]).unwrap();
    assert_eq!(parsed["ok"], true);
    assert_eq!(parsed["answers"][0]["selected_labels"][0], "sqlite");
    assert_eq!(parsed["answers"][0]["freeform_text"], "keep it local");

    let ledger = h.daemon.storage().load_events_after(&sid, 0).unwrap();
    assert!(ledger.iter().any(|e| matches!(
        &e.payload,
        SemanticEventPayload::UserQuestionAnswered { answered_by, .. } if answered_by == "v2-e2e"
    )));
    let dup = h
        .human(ClientRequest::AnswerUserQuestion {
            command_id: CommandId::new(),
            session_id: sid.clone(),
            question_id: request.question_id,
            answers,
        })
        .await;
    assert!(
        matches!(dup, ServerResponse::Error { ref code, .. } if code == "ERR_QUESTION_NOT_FOUND")
    );
}

// ---------------------------------------------------------------------------------------------
// 5. Ledger-replayed ForkSession
// ---------------------------------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn v2_fork_session_replays_parent_ledger_up_to_seq() {
    let h = boot().await;
    let ws = TempDir::new().unwrap();
    let parent = h.new_session(ws.path()).await; // seq 1: SessionCreated
    h.set_mode(&parent, PermissionMode::AutoEdit).await; // seq 2
    let art = h
        .human(ClientRequest::CreateArtifact {
            command_id: CommandId::new(),
            session_id: parent.clone(),
            title: "Plan".into(),
            kind: ArtifactKind::Markdown,
            language: None,
            content: "# Plan\n- fork".into(),
        })
        .await; // seq 3
    assert!(matches!(art, ServerResponse::ArtifactCreated { .. }));
    h.set_mode(&parent, PermissionMode::Plan).await; // seq 4

    let parent_events = h.daemon.storage().load_events_after(&parent, 0).unwrap();
    assert_eq!(parent_events.len(), 4);

    let (child_summary, meta) = match h
        .human(ClientRequest::ForkSession {
            command_id: CommandId::new(),
            parent_session_id: parent.clone(),
            at_ledger_seq: Some(3),
            title: Some("Forked at artifact".into()),
            target_project_id: None,
            target_section_id: None,
        })
        .await
    {
        ServerResponse::SessionForked { summary, meta } => (summary, meta),
        other => panic!("unexpected: {other:?}"),
    };
    assert_eq!(child_summary.title, "Forked at artifact");
    assert_eq!(child_summary.last_ledger_seq, 3);
    assert_eq!(meta.parent_session_id.as_ref(), Some(&parent));
    assert_eq!(meta.forked_from_ledger_seq, Some(3));

    let child_events = h
        .daemon
        .storage()
        .load_events_after(&child_summary.session_id, 0)
        .unwrap();
    assert_eq!(child_events.len(), 3);
    for (c, p) in child_events.iter().zip(&parent_events) {
        assert_eq!(c.ledger_seq, p.ledger_seq);
        assert_eq!(c.payload, p.payload);
    }
    assert!(matches!(
        child_events[2].payload,
        SemanticEventPayload::ArtifactPublished { .. }
    ));
    assert_eq!(
        h.daemon
            .storage()
            .verify_ledger_chain(&child_summary.session_id)
            .unwrap(),
        3
    );
    // Live actor positioned at the fork point.
    let child_actor = h
        .daemon
        .sessions()
        .get_actor(&child_summary.session_id)
        .unwrap();
    assert_eq!(child_actor.summary().await.unwrap().last_ledger_seq, 3);

    // Persisted parent linkage visible through ListSessionMeta.
    match h
        .human(ClientRequest::ListSessionMeta { project_id: None })
        .await
    {
        ServerResponse::SessionMetaList { items } => {
            let m = items
                .iter()
                .find(|m| m.session_id == child_summary.session_id)
                .unwrap();
            assert_eq!(m.parent_session_id.as_ref(), Some(&parent));
            assert_eq!(m.forked_from_ledger_seq, Some(3));
        }
        other => panic!("unexpected: {other:?}"),
    }
}

// ---------------------------------------------------------------------------------------------
// 6. Projects / Sections / Session meta / Artifacts persistence across restarts
// ---------------------------------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn v2_projects_sections_meta_artifacts_persist_across_daemon_restart() {
    let h = boot().await;
    let ws_plain = TempDir::new().unwrap();
    let ws_git = TempDir::new().unwrap();
    fs::create_dir_all(ws_git.path().join(".git")).unwrap();
    fs::write(
        ws_git.path().join(".git/HEAD"),
        "ref: refs/heads/feat/v2-kernel\n",
    )
    .unwrap();

    // Boot auto-registers the daemon workspace root: project list is never empty.
    match h.human(ClientRequest::ListProjects).await {
        ServerResponse::ProjectList { projects } => assert!(!projects.is_empty()),
        other => panic!("unexpected: {other:?}"),
    }

    let plain = match h
        .human(ClientRequest::RegisterProject {
            command_id: CommandId::new(),
            name: "Plain".into(),
            root_path: ws_plain.path().to_string_lossy().into_owned(),
        })
        .await
    {
        ServerResponse::ProjectRegistered { project } => project,
        other => panic!("unexpected: {other:?}"),
    };
    assert_eq!(plain.git_branch, None);
    let git = match h
        .human(ClientRequest::RegisterProject {
            command_id: CommandId::new(),
            name: "Git".into(),
            root_path: ws_git.path().to_string_lossy().into_owned(),
        })
        .await
    {
        ServerResponse::ProjectRegistered { project } => project,
        other => panic!("unexpected: {other:?}"),
    };
    assert_eq!(git.git_branch.as_deref(), Some("feat/v2-kernel"));
    // Re-registering the same root keeps a stable project id.
    match h
        .human(ClientRequest::RegisterProject {
            command_id: CommandId::new(),
            name: "Git (renamed)".into(),
            root_path: ws_git.path().to_string_lossy().into_owned(),
        })
        .await
    {
        ServerResponse::ProjectRegistered { project } => {
            assert_eq!(project.project_id, git.project_id);
            assert_eq!(project.name, "Git (renamed)");
        }
        other => panic!("unexpected: {other:?}"),
    }

    let section = match h
        .human(ClientRequest::UpsertSection {
            command_id: CommandId::new(),
            section_id: None,
            project_id: git.project_id.clone(),
            name: "Kernel".into(),
            sort_order: 1,
            collapsed: false,
        })
        .await
    {
        ServerResponse::SectionUpserted { section } => section,
        other => panic!("unexpected: {other:?}"),
    };

    let sid = h
        .daemon
        .sessions()
        .create_session(
            CommandId::new(),
            git.project_id.clone(),
            "In section".into(),
            vec![],
        )
        .await
        .unwrap()
        .session_id;
    let moved = h
        .human(ClientRequest::MoveSessionToSection {
            command_id: CommandId::new(),
            session_id: sid.clone(),
            section_id: Some(section.section_id.clone()),
            pinned: Some(true),
            target_project_id: None,
        })
        .await;
    assert!(
        matches!(moved, ServerResponse::CommandApplied { .. }),
        "{moved:?}"
    );
    let artifact = match h
        .human(ClientRequest::CreateArtifact {
            command_id: CommandId::new(),
            session_id: sid.clone(),
            title: "Diagram".into(),
            kind: ArtifactKind::Mermaid,
            language: Some("mermaid".into()),
            content: "graph TD; A-->B".into(),
        })
        .await
    {
        ServerResponse::ArtifactCreated { artifact } => artifact,
        other => panic!("unexpected: {other:?}"),
    };
    let rule = nexus_types::ToolPermissionRule {
        rule_id: nexus_types::PermissionRuleId::new(),
        tool_pattern: "pty_exec".into(),
        argument_pattern: Some("cargo test*".into()),
        decision: nexus_types::PermissionDecision::Allow,
        scope: "global".into(),
        note: "tests are safe".into(),
        created_at_ms: 0,
    };
    assert!(matches!(
        h.human(ClientRequest::UpsertPermissionRule {
            command_id: CommandId::new(),
            rule: rule.clone(),
        })
        .await,
        ServerResponse::CommandApplied { .. }
    ));

    // --- restart the daemon on the same data dir ---
    let Harness {
        _sock,
        data,
        keys,
        daemon,
    } = h;
    drop(daemon);
    tokio::time::sleep(Duration::from_millis(100)).await;
    let sock2 = TempDir::new_in("/tmp").unwrap();
    let daemon2 = NexusDaemon::boot(
        DaemonConfig::new(data.path(), sock2.path()),
        keys.clone(),
        None,
    )
    .await
    .unwrap();
    let h2 = Harness {
        _sock: sock2,
        data,
        keys,
        daemon: daemon2,
    };

    match h2.human(ClientRequest::ListProjects).await {
        ServerResponse::ProjectList { projects } => {
            let g = projects
                .iter()
                .find(|p| p.project_id == git.project_id)
                .unwrap();
            assert_eq!(g.name, "Git (renamed)");
            assert_eq!(g.git_branch.as_deref(), Some("feat/v2-kernel"));
            assert!(projects.iter().any(|p| p.project_id == plain.project_id));
        }
        other => panic!("unexpected: {other:?}"),
    }
    match h2
        .human(ClientRequest::ListSections {
            project_id: Some(git.project_id.clone()),
        })
        .await
    {
        ServerResponse::SectionList { sections } => assert_eq!(sections, vec![section.clone()]),
        other => panic!("unexpected: {other:?}"),
    }
    match h2
        .human(ClientRequest::ListSessionMeta {
            project_id: Some(git.project_id.clone()),
        })
        .await
    {
        ServerResponse::SessionMetaList { items } => {
            assert_eq!(items.len(), 1);
            assert_eq!(items[0].section_id.as_ref(), Some(&section.section_id));
            assert!(items[0].pinned);
        }
        other => panic!("unexpected: {other:?}"),
    }
    match h2
        .human(ClientRequest::ListArtifacts {
            session_id: Some(sid.clone()),
        })
        .await
    {
        ServerResponse::ArtifactList { artifacts } => assert_eq!(artifacts, vec![artifact]),
        other => panic!("unexpected: {other:?}"),
    }
    match h2.human(ClientRequest::ListPermissionRules).await {
        ServerResponse::PermissionRuleList { rules } => {
            assert_eq!(rules.len(), 1);
            assert_eq!(rules[0].rule_id, rule.rule_id);
        }
        other => panic!("unexpected: {other:?}"),
    }
    assert!(matches!(
        h2.human(ClientRequest::DeletePermissionRule {
            command_id: CommandId::new(),
            rule_id: rule.rule_id.clone(),
        })
        .await,
        ServerResponse::CommandApplied { .. }
    ));
}

// ---------------------------------------------------------------------------------------------
// 7. DispatchSubAgent on the real CleanRoomSubAgentScheduler
// ---------------------------------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn v2_dispatch_subagent_real_scheduler_with_disjoint_write_paths() {
    let h = boot().await;
    let ws = TempDir::new().unwrap();
    fs::create_dir_all(ws.path().join("allowed")).unwrap();
    let primary =
        ScriptedProvider::new("magpie/auto/deepseek-v4-pro", "deepseek", vec![], "primary");
    let implementer = ScriptedProvider::new(
        "magpie/auto/deepseek-v4-pro-implement",
        "deepseek",
        vec![
            Step::Tools(vec![
                (
                    "fs_edit_cas".into(),
                    json!({ "mutations": [{ "kind": "create", "path": "allowed/ok.txt", "content": "ok\n" }] }),
                ),
                (
                    "fs_edit_cas".into(),
                    json!({ "mutations": [{ "kind": "create", "path": "forbidden.txt", "content": "x\n" }] }),
                ),
            ]),
            Step::Text("{\"files_written\": 1}".into()),
        ],
        "done",
    );
    h.daemon.ecosystem().install_manual_role_pools(vec![
        (
            ModelRole::SessionPrimary,
            vec![primary.clone() as Arc<dyn ModelProvider>],
        ),
        (
            ModelRole::SubagentImplement,
            vec![implementer.clone() as Arc<dyn ModelProvider>],
        ),
    ]);
    let sid = h.new_session(ws.path()).await;
    h.set_mode(&sid, PermissionMode::FullAccess).await;

    let actor = h.daemon.sessions().get_actor(&sid).unwrap();
    let mut rx = actor.subscribe_semantic();
    let run_id = SubAgentRunId::new();
    let resp = h
        .human(ClientRequest::DispatchSubAgent {
            command_id: CommandId::new(),
            request: SubAgentRequest {
                run_id: run_id.clone(),
                parent_session_id: sid.clone(),
                role: ModelRole::SubagentImplement,
                context_slice: ContextSlice {
                    objective: "Write allowed/ok.txt".into(),
                    explicit_facts: vec!["Only allowed/ is writable".into()],
                    file_refs: vec![],
                    memory_snippets: vec![],
                    max_input_tokens: 2_000,
                },
                allowed_tools: vec![],
                write_paths: vec!["allowed".into()],
                token_budget: 1_024,
                timeout_ms: 30_000,
                output_schema: Some(json!({
                    "type": "object",
                    "required": ["files_written"],
                    "properties": { "files_written": { "type": "integer" } }
                })),
            },
        })
        .await;
    assert!(matches!(
        resp,
        ServerResponse::SubAgentDispatched { ref status, .. } if status == "running"
    ));

    let mut spawned = false;
    let mut denied = false;
    let completed = tokio::time::timeout(Duration::from_secs(30), async {
        loop {
            let Ok(ev) = rx.recv().await else { continue };
            match ev.payload {
                SemanticEventPayload::SubAgentSpawned {
                    run_id: r, role, ..
                } if r == run_id => {
                    assert_eq!(role, ModelRole::SubagentImplement);
                    spawned = true;
                }
                SemanticEventPayload::ToolCallObserved { trace }
                    if trace.status == ToolCallStatus::Denied =>
                {
                    assert!(
                        trace
                            .output_preview
                            .unwrap_or_default()
                            .contains("write_paths")
                    );
                    denied = true;
                }
                SemanticEventPayload::SubAgentCompleted {
                    run_id: r,
                    succeeded,
                    summary,
                    ..
                } if r == run_id => return (succeeded, summary),
                _ => {}
            }
        }
    })
    .await
    .expect("SubAgentCompleted");
    assert!(spawned, "SubAgentSpawned emitted");
    assert!(denied, "write outside disjoint write_paths denied");
    assert!(completed.0, "subagent succeeded: {}", completed.1);
    assert!(completed.1.contains("files_written"));
    assert!(ws.path().join("allowed/ok.txt").exists());
    assert!(!ws.path().join("forbidden.txt").exists());
    assert!(
        primary.requests().is_empty(),
        "routed to the SubagentImplement pool only"
    );
    let first = &implementer.requests()[0];
    assert_eq!(first.role, ModelRole::SubagentImplement);
    // Clean-room: exactly system + objective, no parent transcript.
    assert_eq!(first.messages.len(), 2);
}


#[tokio::test]
async fn v2_b_rag_web_ssrf_local_ecosystem_and_ten_mcp_pillars_wired_in_nexusd() {
    let h = boot().await;

    let mcp_resp = h
        .rpc(CallerOrigin::VerifiedHumanSurface, ClientRequest::ListMcpServers)
        .await;
    match mcp_resp {
        ServerResponse::McpServerList { servers } => {
            let names: Vec<&str> = servers.iter().map(|s| s.name.as_str()).collect();
            assert!(names.contains(&"nexus-rag"), "missing nexus-rag in {names:?}");
            assert!(names.contains(&"nexus-web"), "missing nexus-web in {names:?}");
            assert!(
                names.contains(&"nexus-computer-use"),
                "missing nexus-computer-use in {names:?}"
            );
            assert!(
                servers.len() >= 10,
                "expected >=10 MCP pillars, got {}",
                servers.len()
            );
        }
        other => panic!("unexpected ListMcpServers response: {other:?}"),
    }

    let doc_path = h.data.path().join("architecture_notes.md");
    std::fs::write(
        &doc_path,
        "# Hybrid Retrieval\n\nReciprocal Rank Fusion merges SQLite FTS5 BM25 with cosine vector search.\n\n## Circuit Breaker\n\nMagpie provider failover trips after consecutive 429 failures.\n",
    )
    .unwrap();

    let idx_resp = h
        .rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::RagIndexPaths {
                command_id: CommandId::new(),
                paths: vec![doc_path.to_string_lossy().into_owned()],
            },
        )
        .await;
    match idx_resp {
        ServerResponse::RagIndexReport { stats } => {
            assert_eq!(stats.total_documents, 1);
            assert!(stats.total_chunks >= 2);
        }
        other => panic!("unexpected RagIndexPaths response: {other:?}"),
    }

    let q_resp = h
        .rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::RagQuery {
                query: "Reciprocal Rank Fusion BM25".into(),
                top_k: 4,
                project_id: None,
            },
        )
        .await;
    match q_resp {
        ServerResponse::RagQueryResults { hits, .. } => {
            assert!(!hits.is_empty(), "expected hybrid RAG hits");
            assert!(hits[0].snippet.contains("Reciprocal Rank Fusion"));
        }
        other => panic!("unexpected RagQuery response: {other:?}"),
    }

    let ssrf_resp = h
        .rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::WebFetch {
                url: "http://169.254.169.254/latest/meta-data/".into(),
                max_bytes: Some(4096),
            },
        )
        .await;
    assert!(
        matches!(ssrf_resp, ServerResponse::Error { .. }),
        "expected SSRF guard rejection, got {ssrf_resp:?}"
    );

    let agent_deny = h
        .rpc(
            CallerOrigin::AgentSubprocess,
            ClientRequest::TogglePlugin {
                command_id: CommandId::new(),
                plugin_id: "claude-plugin/git-worktree-pr".into(),
                enabled: false,
            },
        )
        .await;
    assert!(matches!(agent_deny, ServerResponse::Error { .. }));

    let ok_toggle = h
        .rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::TogglePlugin {
                command_id: CommandId::new(),
                plugin_id: "claude-plugin/git-worktree-pr".into(),
                enabled: false,
            },
        )
        .await;
    assert!(matches!(ok_toggle, ServerResponse::CommandApplied { .. }));

    let list_resp = h
        .rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::ListPlugins {
                query: Some("git-worktree-pr".into()),
            },
        )
        .await;
    match list_resp {
        ServerResponse::PluginCatalog { plugins } => {
            let p = plugins
                .iter()
                .find(|p| p.id == "claude-plugin/git-worktree-pr")
                .expect("plugin present");
            assert!(!p.installed, "toggle_plugin should disable plugin live");
        }
        other => panic!("unexpected ListPlugins response: {other:?}"),
    }
}
