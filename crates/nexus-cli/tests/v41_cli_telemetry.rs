use nexus_cli::transport::LoopbackUdsServer;
use nexus_protocol::{LoopbackDaemon, SemanticEvent, SemanticEventPayload};
use nexus_types::TurnUsageSummary;
use std::process::Command;
use std::sync::Arc;
use tempfile::TempDir;

#[tokio::test]
async fn json_run_projects_turn_usage_into_completed_and_settled_events() {
    let dir = tempfile::Builder::new()
        .prefix("nx-v41-")
        .tempdir_in("/tmp")
        .expect("short temporary directory");
    let socket = dir.path().join("ui.sock");
    let daemon = Arc::new(LoopbackDaemon::new());
    let mut rx = daemon.subscribe();
    let server = Arc::new(LoopbackUdsServer::bind(&socket, daemon).unwrap());
    let server_bg = server.clone();
    tokio::spawn(async move {
        while let Ok(ev) = rx.recv().await {
            if matches!(ev.payload, SemanticEventPayload::UserPromptCommitted { .. }) {
                server_bg.broadcast_semantic_event(
                    0,
                    &SemanticEvent {
                        session_id: ev.session_id,
                        ledger_seq: ev.ledger_seq + 1,
                        state_rev: ev.state_rev + 1,
                        payload: SemanticEventPayload::TurnCompleted {
                            summary: "telemetry complete".into(),
                            usage: Some(TurnUsageSummary {
                                input_tokens: 123,
                                output_tokens: 45,
                                cache_read_tokens: 67,
                                cached_tokens: 67,
                                cache_creation_tokens: 8,
                                cache_write_tokens: 8,
                                estimated_cost_usd: 0.0001,
                                model_id: "mock-model".into(),
                                ttft_ms: 2,
                                llm_duration_ms: 12,
                                tool_duration_ms: 5,
                                tool_calls_count: 1,
                                supersteps: 2,
                            }),
                        },
                    },
                );
                break;
            }
        }
    });

    let bin = env!("CARGO_BIN_EXE_nexus");
    let socket_string = socket.to_string_lossy().into_owned();
    let output = tokio::task::spawn_blocking(move || {
        Command::new(bin)
            .args([
                "--socket",
                &socket_string,
                "--no-auto-spawn",
                "run",
                "Exercise v4.1 telemetry projection",
                "--json",
                "--idle-timeout-ms",
                "500",
            ])
            .output()
            .expect("launch nexus --json run")
    })
    .await
    .unwrap();
    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let events: Vec<serde_json::Value> = String::from_utf8_lossy(&output.stdout)
        .lines()
        .map(|line| serde_json::from_str(line).expect("NDJSON output"))
        .collect();
    let completed = events
        .iter()
        .find(|ev| ev["kind"] == "turn_completed")
        .expect("turn_completed event");
    let settled = events
        .iter()
        .find(|ev| ev["kind"] == "stream_settled")
        .expect("stream_settled event");
    for ev in [completed, settled] {
        let data = &ev["data"];
        for field in [
            "input_tokens",
            "output_tokens",
            "cached_tokens",
            "llm_duration_ms",
            "tool_duration_ms",
            "tool_calls_count",
            "supersteps",
        ] {
            assert!(
                data[field].as_u64().unwrap_or_default() > 0,
                "{field}: {ev}"
            );
        }
    }
}
