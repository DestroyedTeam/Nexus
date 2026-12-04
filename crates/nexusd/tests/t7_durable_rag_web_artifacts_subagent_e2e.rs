//! TDD Suite T7: Disk-persistent `nexus-rag` surviving daemon restart + LLM `rag_query`,
//! SQLite-backed `mcp__nexus-artifacts__create_artifact` emitting `ArtifactPublished`, and real
//! async SubAgent lifecycle (`ListSubAgents` / `MessageSubAgent` / `KillSubAgent`).

mod v3_tdd_common;

use nexus_protocol::{ClientRequest, SemanticEventPayload, ServerResponse};
use nexus_types::{CallerOrigin, CommandId, ContextSlice, ModelRole, SubAgentRequest, SubAgentRunId};
use serde_json::json;
use std::time::Duration;
use v3_tdd_common::{ScriptStep, ScriptedV3Provider, V3Harness, boot_v3};

#[tokio::test]
async fn t7_rag_persists_across_daemon_restart_and_llm_can_query_it() {
    let mut h = boot_v3().await;
    let doc = h.data.path().join("persistent_rag.md");
    std::fs::write(
        &doc,
        "# Persistent Vector Index\n\nQuantumPineappleV3 is the durable token stored in rag.sqlite.\n",
    )
    .unwrap();

    assert!(matches!(
        h.rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::RagIndexPaths {
                command_id: CommandId::new(),
                paths: vec![doc.to_string_lossy().into_owned()],
            }
        )
        .await,
        ServerResponse::RagIndexReport { .. }
    ));

    // Reboot nexusd cleanly -> RAG index MUST persist on disk (NOT wiped by open_in_memory()!)
    h.reboot().await;
    match h
        .rpc(CallerOrigin::VerifiedHumanSurface, ClientRequest::RagStatus)
        .await
    {
        ServerResponse::RagIndexReport { stats } => {
            assert!(
                stats.total_documents >= 1 && stats.total_chunks >= 1,
                "RAG index must survive nexusd restart! Got {stats:?}"
            );
        }
        other => panic!("RagStatus failed: {other:?}"),
    }

    let provider = ScriptedV3Provider::new(
        "auto/deepseek-v4-pro",
        "deepseek",
        vec![
            ScriptStep::Tools(vec![(
                "tool_search".into(),
                json!({ "query": "rag_query", "limit": 4 }),
            )]),
            ScriptStep::Tools(vec![(
                "mcp__nexus-rag__rag_query".into(),
                json!({ "query": "QuantumPineappleV3", "limit": 3 }),
            )]),
            ScriptStep::Text("Cited RAG result.".into()),
        ],
        "ok",
    );
    h.install_primary(provider.clone());
    let session = h.create_session("T7 RAG").await;
    let mut rx = h.subscribe();

    h.start_turn(&session.session_id, "Search knowledge base for QuantumPineappleV3")
        .await;
    let _ = V3Harness::wait_turn_completed(&mut rx, &session.session_id, 10).await;

    let third = V3Harness::request_all_text(&provider.requests()[2]);
    assert!(third.contains("QuantumPineappleV3"), "LLM must get persisted RAG hit:\n{third}");
}

#[tokio::test]
async fn t7_llm_create_artifact_persists_to_sqlite_and_emits_artifact_published() {
    let mut h = boot_v3().await;
    let provider = ScriptedV3Provider::new(
        "auto/deepseek-v4-pro",
        "deepseek",
        vec![
            ScriptStep::Tools(vec![(
                "tool_search".into(),
                json!({ "query": "create_artifact nexus-artifacts", "limit": 4 }),
            )]),
            ScriptStep::Tools(vec![(
                "mcp__nexus-artifacts__create_artifact".into(),
                json!({
                    "title": "V3 Durable Architecture Diagram",
                    "kind": "mermaid",
                    "content": "flowchart LR\nA[CLI] --> B[nexusd]"
                }),
            )]),
            ScriptStep::Text("Artifact saved.".into()),
        ],
        "ok",
    );
    h.install_primary(provider);
    let session = h.create_session("T7 Artifacts").await;
    let mut rx = h.subscribe();

    h.start_turn(&session.session_id, "Create mermaid diagram artifact")
        .await;
    let (_ans, events) = V3Harness::wait_turn_completed(&mut rx, &session.session_id, 10).await;
    assert!(
        events
            .iter()
            .any(|e| matches!(e.payload, SemanticEventPayload::ArtifactPublished { .. })),
        "LLM mcp__nexus-artifacts__create_artifact MUST emit ArtifactPublished"
    );

    // Must survive nexusd reboot via SQLite!
    h.reboot().await;
    match h
        .rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::ListArtifacts {
                session_id: Some(session.session_id.clone()),
            },
        )
        .await
    {
        ServerResponse::ArtifactList { artifacts } => {
            assert!(
                artifacts
                    .iter()
                    .any(|a| a.title == "V3 Durable Architecture Diagram"),
                "LLM-created artifact must persist in SQLite across reboot: {artifacts:?}"
            );
        }
        other => panic!("ListArtifacts failed: {other:?}"),
    }
}

#[tokio::test]
async fn t7_async_subagent_list_message_and_kill() {
    let h = boot_v3().await;
    let provider = ScriptedV3Provider::new(
        "auto/deepseek-v4.1-flash",
        "deepseek",
        vec![ScriptStep::SlowStream {
            first_chunk: "subagent working... ".into(),
            delay_ms: 4_000,
            second_chunk: "done".into(),
        }],
        "done",
    );
    h.install_primary(provider);
    let session = h.create_session("T7 SubAgent").await;
    let run_id = SubAgentRunId::new();

    let disp = h
        .rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::DispatchSubAgent {
                command_id: CommandId::new(),
                request: SubAgentRequest {
                    run_id: run_id.clone(),
                    parent_session_id: session.session_id.clone(),
                    role: ModelRole::SubagentExplore,
                    context_slice: ContextSlice {
                        objective: "Long exploration task".into(),
                        explicit_facts: Vec::new(),
                        file_refs: Vec::new(),
                        memory_snippets: Vec::new(),
                        max_input_tokens: 4000,
                    },
                    allowed_tools: vec!["fs_read".into()],
                    write_paths: Vec::new(),
                    token_budget: 4000,
                    timeout_ms: 15_000,
                    output_schema: None,
                },
            },
        )
        .await;
    assert!(matches!(disp, ServerResponse::SubAgentDispatched { .. }));
    tokio::time::sleep(Duration::from_millis(120)).await;

    // ListSubAgents must expose live running SubAgent
    let runs = match h
        .rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::ListSubAgents {
                parent_session_id: Some(session.session_id.clone()),
            },
        )
        .await
    {
        ServerResponse::SubAgentList { runs } => runs,
        other => panic!("ListSubAgents failed: {other:?}"),
    };
    assert!(runs.iter().any(|r| r.run_id == run_id), "missing run_id in {runs:?}");

    // MessageSubAgent must succeed
    assert!(matches!(
        h.rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::MessageSubAgent {
                command_id: CommandId::new(),
                run_id: run_id.clone(),
                message: "Focus on crates/nexusd".into(),
            }
        )
        .await,
        ServerResponse::CommandApplied { .. }
    ));

    // KillSubAgent must cleanly cancel the running SubAgent
    assert!(matches!(
        h.rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::KillSubAgent {
                command_id: CommandId::new(),
                run_id: run_id.clone(),
            }
        )
        .await,
        ServerResponse::CommandApplied { .. }
    ));
}
