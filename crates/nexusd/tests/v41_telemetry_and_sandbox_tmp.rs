mod v3_tdd_common;

use async_trait::async_trait;
use futures_util::stream;
use nexus_protocol::{ClientRequest, SemanticEventPayload};
use nexus_providers::{
    CanonicalStreamChunk, FinishReason, ModelProvider, ProviderError, ProviderLocality,
    ProviderStream, ProviderTrack, TokenUsage,
};
use nexus_types::{CallerOrigin, CommandId, PermissionMode};
use serde_json::json;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use tempfile::TempDir;
use v3_tdd_common::{ScriptStep, ScriptedV3Provider, V3Harness, boot_v3};

struct TelemetryProvider(AtomicUsize);

#[async_trait]
impl ModelProvider for TelemetryProvider {
    fn id(&self) -> &str {
        "deepseek-v4-pro"
    }
    fn model_id(&self) -> &str {
        "deepseek-v4-pro"
    }
    fn model_family(&self) -> &str {
        "deepseek"
    }
    fn track(&self) -> ProviderTrack {
        ProviderTrack::TrackADirectHttp
    }
    fn locality(&self) -> ProviderLocality {
        ProviderLocality::RemoteCloud
    }

    async fn stream_completion(
        &self,
        _req: nexus_providers::CanonicalRequest,
    ) -> Result<ProviderStream, ProviderError> {
        let first = self.0.fetch_add(1, Ordering::SeqCst) == 0;
        let chunks: Vec<Result<CanonicalStreamChunk, ProviderError>> = if first {
            vec![
                Ok(CanonicalStreamChunk::ToolCallStart {
                    index: 0,
                    call_id: "v41_tool".into(),
                    name: "grep".into(),
                }),
                Ok(CanonicalStreamChunk::ToolCallArgumentsDelta {
                    index: 0,
                    call_id: Some("v41_tool".into()),
                    arguments_delta: json!({"pattern":"[workspace]", "path":"Cargo.toml"})
                        .to_string(),
                }),
                Ok(CanonicalStreamChunk::UsageDelta {
                    usage: TokenUsage {
                        input_tokens: 123,
                        output_tokens: 45,
                        cache_read_tokens: 67,
                        cache_write_tokens: 8,
                        reasoning_tokens: 0,
                    },
                }),
                Ok(CanonicalStreamChunk::Finish {
                    reason: FinishReason::ToolCalls,
                }),
            ]
        } else {
            vec![
                Ok(CanonicalStreamChunk::TextDelta {
                    index: 0,
                    text: "found".into(),
                }),
                Ok(CanonicalStreamChunk::Finish {
                    reason: FinishReason::Stop,
                }),
            ]
        };
        Ok(Box::pin(stream::iter(chunks)))
    }

    async fn health_probe(&self) -> Result<(), ProviderError> {
        Ok(())
    }
}

#[tokio::test]
async fn turn_completion_contains_real_provider_and_tool_telemetry() {
    let h = boot_v3().await;
    let provider: Arc<dyn ModelProvider> = Arc::new(TelemetryProvider(AtomicUsize::new(0)));
    h.install_primary(provider);
    let session = h.create_session("v4.1 telemetry").await;
    let mut rx = h.subscribe();
    let _ = h
        .rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::SetSessionPermissionMode {
                command_id: CommandId::new(),
                session_id: session.session_id.clone(),
                mode: PermissionMode::FullAccess,
            },
        )
        .await;
    h.start_turn(&session.session_id, "Search for telemetry fixture")
        .await;
    let (_, events) = V3Harness::wait_turn_completed(&mut rx, &session.session_id, 10).await;
    let ev = events
        .iter()
        .find(|ev| matches!(ev.payload, SemanticEventPayload::TurnCompleted { .. }))
        .expect("TurnCompleted event");
    let SemanticEventPayload::TurnCompleted {
        usage: Some(usage), ..
    } = &ev.payload
    else {
        panic!("TurnCompleted has no usage summary: {:?}", ev.payload);
    };
    assert_eq!(usage.input_tokens, 123);
    assert_eq!(usage.output_tokens, 45);
    assert_eq!(usage.cached_tokens, 67);
    assert_eq!(usage.cache_write_tokens, 8);
    assert!(usage.llm_duration_ms > 0);
    assert!(usage.tool_duration_ms > 0);
    assert!(usage.tool_calls_count > 0);
    assert!(usage.supersteps > 0);
    let json = serde_json::to_value(ev).unwrap();
    assert_eq!(json["payload"]["usage"]["cached_tokens"], 67);
}

#[tokio::test]
async fn pty_json_argv_is_normalized_and_dangerous_shell_command_stays_blocked() {
    let h = boot_v3().await;
    let provider = ScriptedV3Provider::new(
        "deepseek-v4-pro",
        "deepseek",
        vec![
            ScriptStep::Tools(vec![(
                "pty_exec".into(),
                json!({"command":"[\"/bin/sh\",\"-lc\",\"printf v41-safe-argv\"]", "yield_time_ms":2000}),
            )]),
            ScriptStep::Text("safe command returned".into()),
        ],
        "ok",
    );
    h.install_primary(provider.clone());
    let session = h.create_session("v4.1 pty argv").await;
    let mut rx = h.subscribe();
    let _ = h
        .rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::SetSessionPermissionMode {
                command_id: CommandId::new(),
                session_id: session.session_id.clone(),
                mode: PermissionMode::FullAccess,
            },
        )
        .await;
    h.start_turn(&session.session_id, "Run a harmless PTY command")
        .await;
    let _ = V3Harness::wait_turn_completed(&mut rx, &session.session_id, 10).await;
    assert!(provider.requests().len() >= 2);
    let tool_result = V3Harness::request_all_text(&provider.requests()[1]);
    assert!(tool_result.contains("v41-safe-argv"), "{tool_result}");

    let dangerous = ScriptedV3Provider::new(
        "deepseek-v4-pro",
        "deepseek",
        vec![
            ScriptStep::Tools(vec![(
                "pty_exec".into(),
                json!({"command":"rm -rf /", "yield_time_ms":2000}),
            )]),
            ScriptStep::Text("dangerous command was rejected".into()),
        ],
        "ok",
    );
    h.install_primary(dangerous.clone());
    let session = h.create_session("v4.1 pty dangerous").await;
    let mut rx = h.subscribe();
    let _ = h
        .rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::SetSessionPermissionMode {
                command_id: CommandId::new(),
                session_id: session.session_id.clone(),
                mode: PermissionMode::FullAccess,
            },
        )
        .await;
    h.start_turn(&session.session_id, "Do not actually remove files")
        .await;
    let _ = V3Harness::wait_turn_completed(&mut rx, &session.session_id, 10).await;
    assert!(dangerous.requests().len() >= 2);
    let rejected = V3Harness::request_all_text(&dangerous.requests()[1]);
    let lower = rejected.to_ascii_lowercase();
    assert!(
        lower.contains("denied")
            || lower.contains("blocked")
            || lower.contains("not allowed")
            || lower.contains("policy"),
        "dangerous command tool result did not show a policy rejection: {rejected}"
    );
}

#[cfg(target_os = "macos")]
#[test]
fn seatbelt_allows_only_the_session_tmp_root() {
    use nexus_policy::{SeatbeltCompiler, SeatbeltConfig};
    use std::process::Command;

    let root = TempDir::new().unwrap();
    let data = root.path().join("data");
    let tmp = root.path().join("session-tmp");
    std::fs::create_dir_all(&data).unwrap();
    std::fs::create_dir_all(&tmp).unwrap();
    let vault = data.join("config.json");
    std::fs::write(&vault, "{}").unwrap();
    let cfg = SeatbeltConfig {
        workspace_root: root.path().to_path_buf(),
        nexus_data_dir: data,
        ui_socket_path: root.path().join("ui.sock"),
        agent_socket_path: None,
        vault_cfg_path: vault,
        extra_writable_roots: vec![tmp.clone()],
        denied_read_paths: vec![],
        allow_outbound_network: false,
    };
    let compiled = SeatbeltCompiler::compile(&cfg).expect("compile Seatbelt profile");
    let allowed = tmp.join("ok.txt");
    let mut cmd = compiled.build_command(
        "/bin/sh",
        &["-lc".into(), "echo ok > \"$TMPDIR/ok.txt\"".into()],
    );
    cmd.env("TMPDIR", &tmp);
    assert!(cmd.status().unwrap().success());
    assert_eq!(std::fs::read_to_string(allowed).unwrap().trim(), "ok");

    let forbidden = std::path::Path::new("/tmp/nexus_v41_outside_forbidden.txt");
    let _ = std::fs::remove_file(forbidden);
    let mut cmd = compiled.build_command(
        "/bin/sh",
        &["-lc".into(), format!("echo no > {}", forbidden.display())],
    );
    cmd.env("TMPDIR", &tmp);
    assert!(
        !cmd.status().unwrap().success(),
        "Seatbelt must reject writes outside session tmp"
    );
    assert!(!forbidden.exists());
}
