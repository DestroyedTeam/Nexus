//! Shared real-`nexusd` harness & flexible scripted provider for V3 TDD Acceptance Matrix (`T1..T12`).
#![allow(dead_code)]

use async_trait::async_trait;
use futures_util::stream;
use nexus_protocol::{ClientRequest, SemanticEvent, SemanticEventPayload, ServerResponse};
use nexus_providers::{
    CanonicalContentPart, CanonicalRequest, CanonicalStreamChunk, FinishReason, ModelProvider,
    ProviderError, ProviderLocality, ProviderStream, ProviderTrack, TokenUsage,
};
use nexus_types::{CallerOrigin, CommandId, ModelRole, ProjectId, SessionId, SessionSummary};
use nexus_vault::InMemoryKeyProvider;
use nexusd::{DaemonConfig, NexusDaemon};
use parking_lot::Mutex;
use serde_json::Value;
use std::collections::VecDeque;
use std::sync::Arc;
use std::time::Duration;
use tempfile::TempDir;
use tokio::sync::broadcast;

/// Minimal valid 1x1 red PNG image bytes (passes PNG header, IHDR, IDAT, IEND & Pillow verification).
pub const TINY_VALID_PNG_B64: &str =
    "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==";

pub fn tiny_valid_png_bytes() -> Vec<u8> {
    // 1x1 RGBA PNG matching TINY_VALID_PNG_B64 (verified valid CRC 0x84a98c21 & PNG decoder).
    vec![
        0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44,
        0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1F,
        0x15, 0xC4, 0x89, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x44, 0x41, 0x54, 0x78, 0xDA, 0x63, 0xFC,
        0xCF, 0xC0, 0x50, 0x0F, 0x00, 0x04, 0x85, 0x01, 0x80, 0x84, 0xA9, 0x8C, 0x21, 0x00, 0x00,
        0x00, 0x00, 0x49, 0x45, 0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
    ]
}

#[derive(Clone)]
pub enum ScriptStep {
    Text(String),
    UsageText(TokenUsage, String),
    ReasoningAndText {
        reasoning: String,
        signature: Option<String>,
        provider_origin: Option<String>,
        text: String,
    },
    /// Emits `first_chunk`, sleeps `delay_ms` between chunks, then emits `second_chunk`.
    /// Used to verify mid-stream cancellation (<150ms) and zero post-cancel provider invocations.
    SlowStream {
        first_chunk: String,
        delay_ms: u64,
        second_chunk: String,
    },
    Tools(Vec<(String, Value)>),
    DelayedTools {
        delay_ms: u64,
        calls: Vec<(String, Value)>,
    },
    Fail(ProviderError),
}

pub struct ScriptedV3Provider {
    pub id: String,
    pub family: String,
    script: Mutex<VecDeque<ScriptStep>>,
    fallback: String,
    requests: Mutex<Vec<CanonicalRequest>>,
}

impl ScriptedV3Provider {
    pub fn new(id: &str, family: &str, steps: Vec<ScriptStep>, fallback: &str) -> Arc<Self> {
        Arc::new(Self {
            id: id.into(),
            family: family.into(),
            script: Mutex::new(steps.into()),
            fallback: fallback.into(),
            requests: Mutex::new(Vec::new()),
        })
    }

    pub fn requests(&self) -> Vec<CanonicalRequest> {
        self.requests.lock().clone()
    }

    pub fn request_count(&self) -> usize {
        self.requests.lock().len()
    }
}

#[async_trait]
impl ModelProvider for ScriptedV3Provider {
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
            .unwrap_or_else(|| ScriptStep::Text(self.fallback.clone()));

        match step {
            ScriptStep::Fail(err) => Err(err),
            ScriptStep::Text(t) => Ok(Box::pin(stream::iter(vec![
                Ok(CanonicalStreamChunk::TextDelta { index: 0, text: t }),
                Ok(CanonicalStreamChunk::Finish {
                    reason: FinishReason::Stop,
                }),
            ]))),
            ScriptStep::UsageText(usage, t) => Ok(Box::pin(stream::iter(vec![
                Ok(CanonicalStreamChunk::TextDelta { index: 0, text: t }),
                Ok(CanonicalStreamChunk::UsageDelta { usage }),
                Ok(CanonicalStreamChunk::Finish {
                    reason: FinishReason::Stop,
                }),
            ]))),
            ScriptStep::ReasoningAndText {
                reasoning,
                signature,
                provider_origin,
                text,
            } => Ok(Box::pin(stream::iter(vec![
                Ok(CanonicalStreamChunk::ReasoningDelta {
                    index: 0,
                    text: reasoning,
                    signature_delta: signature,
                    redacted_payload: None,
                    provider_origin,
                }),
                Ok(CanonicalStreamChunk::TextDelta { index: 1, text }),
                Ok(CanonicalStreamChunk::Finish {
                    reason: FinishReason::Stop,
                }),
            ]))),
            ScriptStep::SlowStream {
                first_chunk,
                delay_ms,
                second_chunk,
            } => {
                let st = stream::unfold(
                    (0u8, first_chunk, delay_ms, second_chunk),
                    |(phase, first, delay, second)| async move {
                        match phase {
                            0 => Some((
                                Ok(CanonicalStreamChunk::TextDelta {
                                    index: 0,
                                    text: first,
                                }),
                                (1, String::new(), delay, second),
                            )),
                            1 => {
                                tokio::time::sleep(Duration::from_millis(delay)).await;
                                Some((
                                    Ok(CanonicalStreamChunk::TextDelta {
                                        index: 0,
                                        text: second,
                                    }),
                                    (2, String::new(), 0, String::new()),
                                ))
                            }
                            2 => Some((
                                Ok(CanonicalStreamChunk::Finish {
                                    reason: FinishReason::Stop,
                                }),
                                (3, String::new(), 0, String::new()),
                            )),
                            _ => None,
                        }
                    },
                );
                Ok(Box::pin(st))
            }
            ScriptStep::Tools(calls) => Ok(build_tools_stream(calls)),
            ScriptStep::DelayedTools { delay_ms, calls } => {
                tokio::time::sleep(Duration::from_millis(delay_ms)).await;
                Ok(build_tools_stream(calls))
            }
        }
    }

    async fn health_probe(&self) -> Result<(), ProviderError> {
        Ok(())
    }
}

fn build_tools_stream(calls: Vec<(String, Value)>) -> ProviderStream {
    let mut chunks = Vec::new();
    for (i, (name, args)) in calls.into_iter().enumerate() {
        let call_id = format!("call_{}_{}", i, ulid::Ulid::new());
        chunks.push(Ok(CanonicalStreamChunk::ToolCallStart {
            index: i as u32,
            call_id: call_id.clone(),
            name,
        }));
        chunks.push(Ok(CanonicalStreamChunk::ToolCallArgumentsDelta {
            index: i as u32,
            call_id: Some(call_id),
            arguments_delta: args.to_string(),
        }));
    }
    chunks.push(Ok(CanonicalStreamChunk::Finish {
        reason: FinishReason::ToolCalls,
    }));
    Box::pin(stream::iter(chunks))
}

/// Holds the active `NexusDaemon` inside an `Option` while dereferencing transparently to
/// `&NexusDaemon`, so `V3Harness::reboot()` can drop the previous daemon (releasing its
/// `SingleInstanceLock` `flock`) BEFORE booting the fresh replacement instance.
pub struct DaemonSlot(Option<NexusDaemon>);

impl std::ops::Deref for DaemonSlot {
    type Target = NexusDaemon;
    fn deref(&self) -> &Self::Target {
        self.0.as_ref().expect("V3Harness daemon booted")
    }
}

pub struct V3Harness {
    pub sock: TempDir,
    pub data: TempDir,
    pub keys: Arc<InMemoryKeyProvider>,
    pub daemon: DaemonSlot,
}

pub async fn boot_v3() -> V3Harness {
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
    let harness = V3Harness {
        sock,
        data,
        keys,
        daemon: DaemonSlot(Some(daemon)),
    };
    // Explicit opt-in ONLY for the frozen T5 hook fixture (`v3-hook-guard`) so default-deny
    // on `plugins.enabled = []` remains strictly enforced for all other plugins.
    let _ = harness
        .rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::TogglePlugin {
                command_id: CommandId::new(),
                plugin_id: "v3-hook-guard".into(),
                enabled: true,
            },
        )
        .await;
    harness
}

impl V3Harness {
    pub async fn reboot(&mut self) {
        // Drop the existing daemon BEFORE booting the new instance so `SingleInstanceLock`
        // (`flock`) is released cleanly — matching a real OS daemon restart without weakening
        // `SingleInstanceLock`!
        drop(self.daemon.0.take());
        tokio::task::yield_now().await;
        let fresh = NexusDaemon::boot(
            DaemonConfig::new(self.data.path(), self.sock.path()),
            self.keys.clone(),
            None,
        )
        .await
        .unwrap();
        fresh.ecosystem().set_env_secret_fallback(false);
        self.daemon = DaemonSlot(Some(fresh));
    }

    pub fn install_primary(&self, provider: Arc<dyn ModelProvider>) {
        self.daemon.ecosystem().install_manual_role_pools(vec![
            (ModelRole::SessionPrimary, vec![provider.clone()]),
            (ModelRole::SubagentExplore, vec![provider.clone()]),
            (ModelRole::SubagentImplement, vec![provider.clone()]),
            (ModelRole::SubagentReview, vec![provider.clone()]),
            (ModelRole::BackgroundUtility, vec![provider]),
        ]);
    }

    pub async fn rpc(&self, origin: CallerOrigin, req: ClientRequest) -> ServerResponse {
        if let Some(resp) = self
            .daemon
            .ecosystem()
            .handle_client_request(self.daemon.sessions(), origin, "v3-tdd", None, &req)
            .await
        {
            return resp;
        }
        self.daemon
            .sessions()
            .handle_client_request(origin, std::process::id(), "v3-tdd", req)
            .await
    }

    pub async fn create_session(&self, title: &str) -> SessionSummary {
        match self
            .rpc(
                CallerOrigin::VerifiedHumanSurface,
                ClientRequest::CreateSession {
                    command_id: CommandId::new(),
                    project_id: ProjectId::new(),
                    title: title.into(),
                    workspace_root: None,
                    permission_mode: None,
                },
            )
            .await
        {
            ServerResponse::SessionCreated { summary } => summary,
            other => panic!("CreateSession failed: {other:?}"),
        }
    }

    pub async fn create_session_in_workspace(
        &self,
        title: &str,
        workspace_root: &std::path::Path,
    ) -> SessionSummary {
        match self
            .rpc(
                CallerOrigin::VerifiedHumanSurface,
                ClientRequest::CreateSession {
                    command_id: CommandId::new(),
                    project_id: ProjectId::new(),
                    title: title.into(),
                    workspace_root: Some(workspace_root.to_path_buf()),
                    permission_mode: None,
                },
            )
            .await
        {
            ServerResponse::SessionCreated { summary } => summary,
            other => panic!("CreateSession failed: {other:?}"),
        }
    }

    pub fn subscribe(&self) -> broadcast::Receiver<SemanticEvent> {
        self.daemon.sessions().subscribe_all_semantic_events()
    }

    pub async fn start_turn(&self, sid: &SessionId, prompt: &str) {
        let rev = self
            .daemon
            .sessions()
            .get_actor(sid)
            .unwrap()
            .summary()
            .await
            .unwrap()
            .state_rev;
        let resp = self
            .rpc(
                CallerOrigin::VerifiedHumanSurface,
                ClientRequest::SubmitPrompt {
                    command_id: CommandId::new(),
                    session_id: sid.clone(),
                    expected_state_rev: rev,
                    prompt: prompt.into(),
                },
            )
            .await;
        assert!(
            matches!(resp, ServerResponse::CommandApplied { .. }),
            "SubmitPrompt failed: {resp:?}"
        );
        self.daemon.ecosystem().spawn_turn_execution(
            self.daemon.sessions().clone(),
            self.daemon.memory().clone(),
            sid.clone(),
            prompt.into(),
        );
    }

    pub async fn wait_turn_completed(
        rx: &mut broadcast::Receiver<SemanticEvent>,
        sid: &SessionId,
        timeout_secs: u64,
    ) -> (String, Vec<SemanticEvent>) {
        let mut collected = Vec::new();
        let summary = tokio::time::timeout(Duration::from_secs(timeout_secs), async {
            loop {
                match rx.recv().await {
                    Ok(ev) if ev.session_id == *sid => {
                        collected.push(ev.clone());
                        if let SemanticEventPayload::TurnCompleted { summary, .. } = ev.payload {
                            return summary;
                        }
                    }
                    Ok(_) => {}
                    Err(broadcast::error::RecvError::Lagged(_)) => {}
                    Err(e) => panic!("semantic event stream closed: {e}"),
                }
            }
        })
        .await
        .expect("timed out waiting for TurnCompleted");
        (summary, collected)
    }

    pub fn request_all_text(req: &CanonicalRequest) -> String {
        let mut out = String::new();
        for m in &req.messages {
            for p in &m.parts {
                match p {
                    CanonicalContentPart::Text { text, .. } => {
                        out.push_str(text);
                        out.push('\n');
                    }
                    CanonicalContentPart::ToolResult { content, .. } => {
                        out.push_str(content);
                        out.push('\n');
                    }
                    _ => {}
                }
            }
        }
        out
    }
}
