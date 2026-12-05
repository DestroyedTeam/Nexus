//! Track V3-C1 comprehensive parity suite:
//! 1. Real UDS `WireFrame` RPC inspection for all new/fixed V3 CLI subcommands
//!    (`session fork/delegate/search/rename/export`, `mcp add/list/restart/remove`,
//!    `skill list/run`, and `run --output-schema` + piped stdin `SubmitPromptRich`).
//! 2. Interactive TUI mid-turn controls (`Esc`, `Ctrl+C`, `Ctrl+X`, `Enter` queue, `Alt+Enter` steer)
//!    and all V3 slash commands (`/btw`, `/compact`, `/context`, `/cost`, `/plan`, `/goal`,
//!    `/skill`, `/tasks`, `/undo`, `/steer`, `/queue`, `/pin`, `/annotate`, `/model`).
//! 3. All 15 new V3 `SemanticEventPayload` variants + live footer status badges (`ctx%`, `[Q:N]`,
//!    `[✓ done/total]`, `● RWI`) + strict zero-box-corner & `NO_COLOR` invariants.

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use nexus_cli::transport::framing::{encode_control_response, encode_semantic_event};
use nexus_cli::transport::{NexusClient, SpawnOptions, UdsClientConfig, UdsTransportClient};
use nexus_cli::tui::{
    TuiAction, TuiLocale, TuiPalette, TuiState, TuiThemeMode, dispatch_tui_action,
    handle_key_event, render_tui, render_tui_with_palette,
};
use nexus_protocol::{
    ClientKind, ClientRequest, FrameTag, SemanticEvent, SemanticEventPayload, ServerResponse,
    WireFrame,
};
use nexus_types::{
    AnnotationId, ArtifactId, ArtifactKind, ArtifactRecord, BackgroundTaskSummary, CommandId,
    ContextWindowBreakdown, ExternalMcpTransport, GoalId, GoalSpec, McpServerStatusSummary,
    ModelRole, PROTOCOL_VERSION, PermissionMode, PlanDraftRecord, PlanId, PlanStatus, ProjectId,
    QueuedPromptId, QueuedPromptRecord, RewindScope, SessionAnnotation, SessionCostSummary,
    SessionId, SessionOrganizationMeta, SessionSearchHit, SessionStatus, SessionSummary,
    SkillSummary, SubAgentRunId, SubAgentRunSummary, TodoStepItem, TodoStepStatus,
};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::style::Color;
use std::collections::BTreeMap;
use std::io::Write;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::UnixListener;

const FORBIDDEN_BOX_CORNERS: &[char] = &[
    '┌', '┐', '└', '┘', '╭', '╮', '╰', '╯', '┏', '┓', '┗', '┛', '╔', '╗', '╚', '╝',
];

fn short_tmp_dir(prefix: &str) -> tempfile::TempDir {
    tempfile::Builder::new()
        .prefix(prefix)
        .tempdir_in("/tmp")
        .expect("short /tmp dir for macOS UDS SUN_LEN")
}

fn render_text_and_buf(
    state: &TuiState,
    width: u16,
    height: u16,
) -> (String, ratatui::buffer::Buffer) {
    let backend = TestBackend::new(width, height);
    let mut terminal = Terminal::new(backend).unwrap();
    terminal.draw(|f| render_tui(f, state)).unwrap();
    let buf = terminal.backend().buffer().clone();
    let txt = nexus_cli::tui::text_width::buffer_to_text(&buf);
    (txt, buf)
}

/// Spawns a real Unix Domain Socket server speaking the 9-byte `WireFrame` protocol, recording
/// every `ClientRequest` received so tests can prove exact V3 RPC variants on the wire.
fn spawn_v3_recording_uds_server(
    sock_path: &std::path::Path,
) -> Arc<Mutex<Vec<ClientRequest>>> {
    let listener = UnixListener::bind(sock_path).expect("bind recording UDS");
    let recorded: Arc<Mutex<Vec<ClientRequest>>> = Arc::new(Mutex::new(Vec::new()));
    let rec_bg = recorded.clone();

    tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            let rec_conn = rec_bg.clone();
            tokio::spawn(async move {
                let (mut reader, mut writer) = stream.into_split();
                let mut buf = bytes::BytesMut::with_capacity(16 * 1024);
                loop {
                    while let Ok(Some(frame)) = WireFrame::try_decode(&mut buf) {
                        if frame.tag != FrameTag::ControlRpc {
                            continue;
                        }
                        let Ok(req) = serde_json::from_slice::<ClientRequest>(&frame.payload)
                        else {
                            continue;
                        };
                        rec_conn.lock().unwrap().push(req.clone());

                        let mut post_event: Option<SemanticEvent> = None;
                        let resp = match req {
                            ClientRequest::Hello { .. } => ServerResponse::HelloAck {
                                protocol_version: PROTOCOL_VERSION,
                                daemon_boot_id: "boot_v3_rec".into(),
                                daemon_version: "0.3.0".into(),
                            },
                            ClientRequest::CreateSession {
                                project_id, title, ..
                            } => ServerResponse::SessionCreated {
                                summary: SessionSummary {
                                    session_id: SessionId("ses_v3_created".into()),
                                    project_id,
                                    title,
                                    worktree_path: None,
                                    branch: Some("feat/v3-c1-cli-parity".into()),
                                    status: SessionStatus::Idle,
                                    state_rev: 1,
                                    last_ledger_seq: 1,
                                    last_stream_seq: 0,
                                    updated_at_ms: 0,
                                },
                            },
                            ClientRequest::AttachSession { session_id, .. } => {
                                ServerResponse::Attached {
                                    summary: SessionSummary {
                                        session_id: session_id.clone(),
                                        project_id: ProjectId("prj_v3".into()),
                                        title: "Attached Session".into(),
                                        worktree_path: None,
                                        branch: Some("feat/v3-c1-cli-parity".into()),
                                        status: SessionStatus::Idle,
                                        state_rev: 2,
                                        last_ledger_seq: 2,
                                        last_stream_seq: 0,
                                        updated_at_ms: 0,
                                    },
                                    missed_events: vec![
                                        SemanticEvent {
                                            session_id: session_id.clone(),
                                            ledger_seq: 1,
                                            state_rev: 1,
                                            payload: SemanticEventPayload::SessionCreated {
                                                title: "Parent".into(),
                                            },
                                        },
                                        SemanticEvent {
                                            session_id,
                                            ledger_seq: 2,
                                            state_rev: 2,
                                            payload: SemanticEventPayload::UserPromptCommitted {
                                                prompt: "Remember SecretTokenV3".into(),
                                            },
                                        },
                                    ],
                                }
                            }
                            ClientRequest::ForkSession {
                                parent_session_id,
                                at_ledger_seq,
                                title,
                                ..
                            } => {
                                let new_sid = SessionId("ses_v3_forked".into());
                                ServerResponse::SessionForked {
                                    summary: SessionSummary {
                                        session_id: new_sid.clone(),
                                        project_id: ProjectId("prj_v3".into()),
                                        title: title.unwrap_or_else(|| "Forked V3".into()),
                                        worktree_path: None,
                                        branch: Some("feat/v3-c1-cli-parity".into()),
                                        status: SessionStatus::Idle,
                                        state_rev: 2,
                                        last_ledger_seq: 2,
                                        last_stream_seq: 0,
                                        updated_at_ms: 0,
                                    },
                                    meta: SessionOrganizationMeta {
                                        session_id: new_sid,
                                        section_id: None,
                                        parent_session_id: Some(parent_session_id),
                                        forked_from_ledger_seq: Some(at_ledger_seq.unwrap_or(2)),
                                        permission_mode: PermissionMode::Ask,
                                        pinned: false,
                                        archived: false,
                                        active_subagents: Vec::new(),
                                    },
                                }
                            }
                            ClientRequest::DispatchSubAgent { request, .. } => {
                                ServerResponse::SubAgentDispatched {
                                    run_id: request.run_id,
                                    status: "running".into(),
                                }
                            }
                            ClientRequest::SearchSessions { query, .. } => {
                                ServerResponse::SessionSearchResults {
                                    hits: vec![SessionSearchHit {
                                        session_id: SessionId("ses_hit_01".into()),
                                        title: "FTS Hit Session".into(),
                                        ledger_seq: 3,
                                        snippet: format!("matched {query}"),
                                        score: 9.5,
                                    }],
                                }
                            }
                            ClientRequest::RenameSession { command_id, .. } => {
                                ServerResponse::CommandApplied {
                                    command_id,
                                    new_state_rev: 3,
                                }
                            }
                            ClientRequest::ExportSession { session_id, format } => {
                                ServerResponse::SessionExported {
                                    session_id,
                                    format,
                                    content: "# Exported V3 Session\n\nAll green.".into(),
                                }
                            }
                            ClientRequest::ListMcpServers => ServerResponse::McpServerList {
                                servers: vec![McpServerStatusSummary {
                                    name: "ext-py-echo".into(),
                                    transport: "stdio".into(),
                                    lazy_tier: "external-broker".into(),
                                    status: "healthy".into(),
                                    tool_count: 2,
                                    summary: "External stdio MCP server".into(),
                                }],
                            },
                            ClientRequest::UpsertExternalMcpServer { config, .. } => {
                                ServerResponse::ExternalMcpServerSaved {
                                    config,
                                    tool_count: 2,
                                    status: "healthy".into(),
                                }
                            }
                            ClientRequest::RestartExternalMcpServer { server_id, .. } => {
                                ServerResponse::ExternalMcpServerSaved {
                                    config: nexus_types::ExternalMcpServerConfig {
                                        server_id,
                                        transport: ExternalMcpTransport::Stdio {
                                            command: "python3".into(),
                                            args: Vec::new(),
                                            env: BTreeMap::new(),
                                        },
                                        enabled: true,
                                        auto_start: true,
                                        description: String::new(),
                                    },
                                    tool_count: 2,
                                    status: "restarted".into(),
                                }
                            }
                            ClientRequest::RemoveExternalMcpServer { command_id, .. } => {
                                ServerResponse::CommandApplied {
                                    command_id,
                                    new_state_rev: 4,
                                }
                            }
                            ClientRequest::ListSkills => ServerResponse::SkillCatalog {
                                skills: vec![SkillSummary {
                                    id: "strict-audit".into(),
                                    name: "Strict Audit".into(),
                                    description: "Zero-trust code audit skill".into(),
                                    source_format: "SKILL.md".into(),
                                    source_path: ".claude/skills/strict-audit/SKILL.md".into(),
                                    allowed_tools: vec!["fs_read".into(), "grep".into()],
                                    enabled: true,
                                }],
                            },
                            ClientRequest::InvokeSkill { skill_id, .. } => {
                                ServerResponse::SkillInvoked {
                                    skill_id: skill_id.clone(),
                                    name: format!("Skill {skill_id}"),
                                    allowed_tools: vec!["fs_read".into(), "grep".into()],
                                }
                            }
                            ClientRequest::SubmitPromptRich {
                                command_id,
                                session_id,
                                expected_state_rev,
                                ..
                            } => {
                                post_event = Some(SemanticEvent {
                                    session_id,
                                    ledger_seq: 3,
                                    state_rev: expected_state_rev + 1,
                                    payload: SemanticEventPayload::TurnCompleted {
                                        summary: "{\"verdict\":\"pass\"}".into(),
                                        usage: None,
                                    },
                                });
                                ServerResponse::CommandApplied {
                                    command_id,
                                    new_state_rev: expected_state_rev + 1,
                                }
                            }
                            ClientRequest::CancelTurn { command_id, .. } => {
                                ServerResponse::TurnCancelAck {
                                    command_id,
                                    cancelled: true,
                                    new_state_rev: 5,
                                }
                            }
                            ClientRequest::ComputerUseEmergencyStop { .. } => {
                                ServerResponse::ComputerUseStopped {
                                    released_leases: 2,
                                    canceled_ops: 1,
                                    note: "halted".into(),
                                }
                            }
                            ClientRequest::AskSideQuestion {
                                session_id,
                                question,
                                ..
                            } => ServerResponse::SideQuestionAnswer {
                                session_id,
                                question,
                                answer: "Side answer without mutating ledger.".into(),
                                model_id: "auto/deepseek-v4.1-flash".into(),
                                ledger_mutated: false,
                            },
                            ClientRequest::CompactSession { .. } => {
                                ServerResponse::SessionCompactedReport {
                                    epoch: 2,
                                    compacted_through_ledger_seq: 12,
                                    summary_preview: "Compacted earlier turns.".into(),
                                    tokens_before: 92_000,
                                    tokens_after: 18_500,
                                }
                            }
                            ClientRequest::GetContextBudget { .. } => {
                                ServerResponse::ContextBudgetReport {
                                    breakdown: ContextWindowBreakdown {
                                        model_id: "auto/deepseek-v4-pro".into(),
                                        max_context_tokens: 128_000,
                                        system_prompt_tokens: 4_000,
                                        pinned_and_annotations_tokens: 1_200,
                                        skills_and_memory_tokens: 2_800,
                                        tools_and_mcp_tokens: 6_000,
                                        conversation_history_tokens: 20_000,
                                        tool_outputs_tokens: 10_000,
                                        reserved_output_headroom: 8_000,
                                        total_used_tokens: 52_000,
                                        utilization_pct: 40.6,
                                        compaction_threshold_pct: 80,
                                        compaction_epoch: 1,
                                        compacted_through_ledger_seq: 4,
                                        instruction_sources: vec!["AGENTS.md".into()],
                                    },
                                }
                            }
                            ClientRequest::GetSessionCost { session_id } => {
                                ServerResponse::SessionCostReport {
                                    cost: SessionCostSummary {
                                        session_id,
                                        total_input_tokens: 42_000,
                                        total_output_tokens: 8_500,
                                        total_cache_read_tokens: 30_000,
                                        total_cache_creation_tokens: 5_000,
                                        estimated_cost_usd: 0.0842,
                                        by_model_tokens: BTreeMap::from([(
                                            "auto/deepseek-v4-pro".to_string(),
                                            50_500u64,
                                        )]),
                                    },
                                }
                            }
                            ClientRequest::GetSessionPlan { session_id } => {
                                ServerResponse::SessionPlanReport {
                                    plan: Some(PlanDraftRecord {
                                        plan_id: PlanId("pln_v3_01".into()),
                                        session_id,
                                        title: "V3 Execution Plan".into(),
                                        markdown: "1. Wire CancelTurn\n2. Verify E2E".into(),
                                        steps: vec![TodoStepItem {
                                            id: "s1".into(),
                                            title: "Wire CancelTurn".into(),
                                            status: TodoStepStatus::Pending,
                                            detail: None,
                                        }],
                                        target_execution_mode: PermissionMode::AutoEdit,
                                        status: PlanStatus::AwaitingApproval,
                                        created_at_ms: 0,
                                        updated_at_ms: 0,
                                    }),
                                    steps: Vec::new(),
                                }
                            }
                            ClientRequest::SetSessionGoal {
                                session_id,
                                objective,
                                verification_command,
                                max_iterations,
                                ..
                            } => ServerResponse::GoalStatusReport {
                                goal: Some(GoalSpec {
                                    goal_id: GoalId("gol_v3_01".into()),
                                    session_id,
                                    objective,
                                    verification_command,
                                    max_iterations,
                                    current_iteration: 1,
                                    active: true,
                                    achieved: false,
                                    last_evidence: None,
                                }),
                            },
                            ClientRequest::StopSessionGoal { .. } => {
                                ServerResponse::GoalStatusReport { goal: None }
                            }
                            ClientRequest::UndoLastTurn { scope, .. } => {
                                ServerResponse::TurnRewoundReport {
                                    target_ledger_seq: 4,
                                    scope,
                                    restored_files: vec!["src/lib.rs".into()],
                                }
                            }
                            ClientRequest::ListBackgroundTasks { .. } => {
                                ServerResponse::BackgroundTaskList {
                                    tasks: vec![BackgroundTaskSummary {
                                        task_id: "bgt_01".into(),
                                        session_id: None,
                                        command: "cargo watch -x check".into(),
                                        running: true,
                                        exit_code: None,
                                        started_at_ms: 0,
                                        output_tail: "Finished dev target".into(),
                                    }],
                                }
                            }
                            ClientRequest::ListSubAgents { .. } => ServerResponse::SubAgentList {
                                runs: vec![SubAgentRunSummary {
                                    run_id: SubAgentRunId("sub_01".into()),
                                    parent_session_id: SessionId("ses_v3_created".into()),
                                    role: ModelRole::SubagentExplore,
                                    objective: "Audit protocol types".into(),
                                    status: "running".into(),
                                    write_paths: Vec::new(),
                                    started_at_ms: 0,
                                    finished_at_ms: None,
                                    summary: None,
                                }],
                            },
                            ClientRequest::ListQueuedPrompts { .. } => {
                                ServerResponse::QueuedPromptList { items: Vec::new() }
                            }
                            ClientRequest::UpsertAnnotation {
                                session_id,
                                text,
                                weight,
                                pinned,
                                scope,
                                ..
                            } => ServerResponse::AnnotationUpserted {
                                annotation: SessionAnnotation {
                                    annotation_id: AnnotationId("ann_01".into()),
                                    session_id,
                                    text,
                                    weight,
                                    pinned,
                                    scope,
                                    created_at_ms: 0,
                                    updated_at_ms: 0,
                                },
                                new_state_rev: 2,
                            },
                            ClientRequest::SwitchSessionModel {
                                model_id,
                                reasoning_effort,
                                ..
                            } => ServerResponse::SessionModelSwitchedReport {
                                previous_model: Some("auto/deepseek-v4-pro".into()),
                                new_model: model_id.clone(),
                                reasoning_effort,
                                auto_compacted: false,
                                breakdown: ContextWindowBreakdown {
                                    model_id,
                                    max_context_tokens: 256_000,
                                    ..ContextWindowBreakdown::default()
                                },
                            },
                            _ => ServerResponse::CommandApplied {
                                command_id: CommandId::new(),
                                new_state_rev: 9,
                            },
                        };

                        if let Ok(resp_frame) = encode_control_response(frame.channel_id, &resp)
                            && let Ok(bytes) = resp_frame.encode()
                            && writer.write_all(&bytes).await.is_err()
                        {
                            return;
                        }
                        if let Some(ev) = post_event
                            && let Ok(ev_frame) = encode_semantic_event(0, &ev)
                            && let Ok(bytes) = ev_frame.encode()
                        {
                            let _ = writer.write_all(&bytes).await;
                        }
                    }

                    match reader.read_buf(&mut buf).await {
                        Ok(0) | Err(_) => return,
                        Ok(_) => {}
                    }
                }
            });
        }
    });

    recorded
}

#[tokio::test]
async fn v3_cli_subcommands_dispatch_real_fork_delegate_search_rename_export_mcp_skill_and_rich_run() {
    let nexus_bin = env!("CARGO_BIN_EXE_nexus");
    let dir = short_tmp_dir("nx-v3c-");
    let sock_path = dir.path().join("ui.sock");
    let recorded = spawn_v3_recording_uds_server(&sock_path);
    let sock = sock_path.to_str().unwrap().to_string();

    // 1. `nexus session fork` -> real ForkSession (with --at-seq) + replayed_events = 2
    let s = sock.clone();
    let fork_json: serde_json::Value = tokio::task::spawn_blocking(move || {
        let out = Command::new(nexus_bin)
            .args([
                "--socket",
                &s,
                "--no-auto-spawn",
                "--json",
                "session",
                "fork",
                "ses_parent_01",
                "--at-seq",
                "2",
                "--title",
                "Branch A",
            ])
            .output()
            .unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        serde_json::from_slice(&out.stdout).unwrap()
    })
    .await
    .unwrap();
    assert_eq!(fork_json["replayed_events"], 2);
    assert_eq!(fork_json["new_session"]["session_id"], "ses_v3_forked");

    // 2. `nexus session delegate` -> real DispatchSubAgent
    let s = sock.clone();
    let del_json: serde_json::Value = tokio::task::spawn_blocking(move || {
        let out = Command::new(nexus_bin)
            .args([
                "--socket",
                &s,
                "--no-auto-spawn",
                "--json",
                "session",
                "delegate",
                "ses_parent_01",
                "--objective",
                "Verify V3 RPCs",
            ])
            .output()
            .unwrap();
        assert!(out.status.success());
        serde_json::from_slice(&out.stdout).unwrap()
    })
    .await
    .unwrap();
    assert_eq!(del_json["status"], "dispatched");

    // 3. `nexus session search | rename | export`
    for sub_args in [
        vec!["session", "search", "HyperNova"],
        vec!["session", "rename", "ses_parent_01", "Updated V3 Title"],
        vec!["session", "export", "ses_parent_01", "--format", "markdown"],
    ] {
        let s = sock.clone();
        tokio::task::spawn_blocking(move || {
            let mut full = vec!["--socket", &s, "--no-auto-spawn", "--json"];
            full.extend(sub_args);
            let out = Command::new(nexus_bin).args(full).output().unwrap();
            assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        })
        .await
        .unwrap();
    }

    // 4. `nexus mcp add (stdio & url) | list | restart | remove`
    for mcp_args in [
        vec!["mcp", "add", "ext-py-echo", "--command", "python3", "--arg=-u", "--arg=srv.py"],
        vec!["mcp", "add", "ext-http", "--url", "http://127.0.0.1:8787/mcp"],
        vec!["mcp", "list"],
        vec!["mcp", "restart", "ext-py-echo"],
        vec!["mcp", "remove", "ext-py-echo"],
    ] {
        let s = sock.clone();
        tokio::task::spawn_blocking(move || {
            let mut full = vec!["--socket", &s, "--no-auto-spawn", "--json"];
            full.extend(mcp_args);
            let out = Command::new(nexus_bin).args(full).output().unwrap();
            assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        })
        .await
        .unwrap();
    }

    // 5. `nexus skill list | run`
    for sk_args in [
        vec!["skill", "list"],
        vec!["skill", "run", "strict-audit", "--session", "ses_parent_01", "--args", "--strict"],
    ] {
        let s = sock.clone();
        tokio::task::spawn_blocking(move || {
            let mut full = vec!["--socket", &s, "--no-auto-spawn", "--json"];
            full.extend(sk_args);
            let out = Command::new(nexus_bin).args(full).output().unwrap();
            assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        })
        .await
        .unwrap();
    }

    // 6. `nexus run --output-schema` + piped stdin -> `ClientRequest::SubmitPromptRich`!
    let s = sock.clone();
    tokio::task::spawn_blocking(move || {
        let mut child = Command::new(nexus_bin)
            .args([
                "--socket",
                &s,
                "--no-auto-spawn",
                "--json",
                "run",
                "--session",
                "ses_parent_01",
                "--output-schema",
                "{\"type\":\"object\",\"required\":[\"verdict\"]}",
                "Evaluate piped patch",
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(b"diff --git a/lib.rs b/lib.rs\n+pub const V3: bool = true;\n")
            .unwrap();
        let out = child.wait_with_output().unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    })
    .await
    .unwrap();

    // Assert exact wire ClientRequest variants recorded on UDS!
    let reqs = recorded.lock().unwrap().clone();
    assert!(reqs.iter().any(|r| matches!(r, ClientRequest::ForkSession { .. })));
    assert!(reqs.iter().any(|r| matches!(r, ClientRequest::DispatchSubAgent { .. })));
    assert!(reqs.iter().any(|r| matches!(r, ClientRequest::SearchSessions { .. })));
    assert!(reqs.iter().any(|r| matches!(r, ClientRequest::RenameSession { .. })));
    assert!(reqs.iter().any(|r| matches!(r, ClientRequest::ExportSession { .. })));
    assert!(reqs.iter().any(|r| matches!(
        r,
        ClientRequest::UpsertExternalMcpServer { config, .. }
            if matches!(config.transport, ExternalMcpTransport::Stdio { .. })
    )));
    assert!(reqs.iter().any(|r| matches!(
        r,
        ClientRequest::UpsertExternalMcpServer { config, .. }
            if matches!(config.transport, ExternalMcpTransport::StreamableHttp { .. })
    )));
    assert!(reqs.iter().any(|r| matches!(r, ClientRequest::RestartExternalMcpServer { .. })));
    assert!(reqs.iter().any(|r| matches!(r, ClientRequest::RemoveExternalMcpServer { .. })));
    assert!(reqs.iter().any(|r| matches!(r, ClientRequest::ListSkills)));
    assert!(reqs.iter().any(|r| matches!(r, ClientRequest::InvokeSkill { .. })));
    assert!(reqs.iter().any(|r| matches!(
        r,
        ClientRequest::SubmitPromptRich { prompt, output_schema: Some(_), .. }
            if prompt.contains("<stdin>") && prompt.contains("pub const V3: bool = true;")
    )));
}

#[tokio::test]
async fn v3_tui_mid_turn_controls_emergency_stop_and_slash_commands_wire_to_rpcs() {
    let dir = short_tmp_dir("nx-v3t-");
    let sock_path = dir.path().join("ui.sock");
    let recorded = spawn_v3_recording_uds_server(&sock_path);

    let uds = UdsTransportClient::connect(UdsClientConfig {
        socket_path: sock_path,
        client_kind: ClientKind::CliTui,
        client_label: "nexus-cli".into(),
        spawn: SpawnOptions {
            auto_spawn: false,
            ..SpawnOptions::default()
        },
        ..UdsClientConfig::default()
    })
    .await
    .unwrap();
    let client = NexusClient::Uds(uds);

    let mut state = TuiState::new();
    let sid = SessionId("ses_v3_live".into());
    state.upsert_session_summary(SessionSummary {
        session_id: sid.clone(),
        project_id: ProjectId("prj_v3".into()),
        title: "V3 Mid-Turn Control".into(),
        worktree_path: None,
        branch: Some("feat/v3-c1-cli-parity".into()),
        status: SessionStatus::Running,
        state_rev: 2,
        last_ledger_seq: 2,
        last_stream_seq: 0,
        updated_at_ms: 0,
    });

    // 1. Mid-turn `Enter` queues prompt (`QueuePrompt`) instead of racing SubmitPrompt!
    state.insert_input_str("Follow-up task while busy");
    let q_act = handle_key_event(&mut state, KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
    assert!(matches!(q_act, TuiAction::QueuePrompt { .. }));
    dispatch_tui_action(&client, &mut state, q_act).await.unwrap();

    // 2. Mid-turn `Alt+Enter` steers active turn live (`SteerTurn`)!
    state.insert_input_str("Focus on zero-copy framing");
    let st_act = handle_key_event(&mut state, KeyEvent::new(KeyCode::Enter, KeyModifiers::ALT));
    assert!(matches!(st_act, TuiAction::SteerTurn { .. }));
    dispatch_tui_action(&client, &mut state, st_act).await.unwrap();

    // 3. `Esc` while Running cancels turn without quitting; `Ctrl+C` while Running cancels on 1st press, quits when idle!
    let esc_act = handle_key_event(&mut state, KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    assert!(!state.should_quit);
    assert!(matches!(esc_act, TuiAction::CancelTurn { .. }));

    let ctrl_c_running = handle_key_event(
        &mut state,
        KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL),
    );
    assert!(!state.should_quit, "first Ctrl+C while Running must interrupt turn, not quit");
    assert!(matches!(ctrl_c_running, TuiAction::CancelTurn { .. }));
    dispatch_tui_action(&client, &mut state, ctrl_c_running)
        .await
        .unwrap();
    // ServerResponse::TurnCancelAck set session status to Idle -> next Ctrl+C quits cleanly!
    assert_eq!(state.active_summary().unwrap().status, SessionStatus::Idle);

    // 4. `Ctrl+X` triggers RwiEmergencyStop (`ComputerUseEmergencyStop`) and flashes danger banner!
    let rwi_act = handle_key_event(
        &mut state,
        KeyEvent::new(KeyCode::Char('x'), KeyModifiers::CONTROL),
    );
    assert!(matches!(rwi_act, TuiAction::RwiEmergencyStop));
    dispatch_tui_action(&client, &mut state, rwi_act).await.unwrap();
    assert!(state.toast.as_ref().unwrap().message.contains("RWI"));

    // 5. Execute all V3 slash commands through composer -> `dispatch_tui_action`
    for slash in [
        "/btw What crate owns WireFrame?",
        "/compact Focus on UDS framing",
        "/context",
        "/cost",
        "/plan",
        "/plan approve auto_edit",
        "/goal Pass T9 offline --verify \"cargo test --offline -p nexus-cli\"",
        "/goal stop",
        "/skill strict-audit --fast",
        "/tasks",
        "/tasks kill bgt_01",
        "/undo code",
        "/steer Keep functions concise",
        "/queue list",
        "/pin Never touch TDD test files",
        "/annotate high Preserve NO_COLOR invariant",
        "/model auto/deepseek-v4.1-flash high",
    ] {
        state.input.clear();
        state.input_cursor = 0;
        state.insert_input_str(slash);
        let act = handle_key_event(&mut state, KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        dispatch_tui_action(&client, &mut state, act).await.unwrap();
    }

    // Idle `Ctrl+C` now exits cleanly!
    let quit_act = handle_key_event(
        &mut state,
        KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL),
    );
    assert!(state.should_quit);
    assert!(matches!(quit_act, TuiAction::Quit));

    let reqs = recorded.lock().unwrap().clone();
    assert!(reqs.iter().any(|r| matches!(r, ClientRequest::QueuePrompt { .. })));
    assert!(reqs.iter().any(|r| matches!(r, ClientRequest::SteerTurn { .. })));
    assert!(reqs.iter().any(|r| matches!(r, ClientRequest::CancelTurn { .. })));
    assert!(reqs.iter().any(|r| matches!(r, ClientRequest::ComputerUseEmergencyStop { .. })));
    assert!(reqs.iter().any(|r| matches!(r, ClientRequest::AskSideQuestion { .. })));
    assert!(reqs.iter().any(|r| matches!(r, ClientRequest::CompactSession { .. })));
    assert!(reqs.iter().any(|r| matches!(r, ClientRequest::GetContextBudget { .. })));
    assert!(reqs.iter().any(|r| matches!(r, ClientRequest::GetSessionCost { .. })));
    assert!(reqs.iter().any(|r| matches!(r, ClientRequest::ApprovePlan { .. })));
    assert!(reqs.iter().any(|r| matches!(
        r,
        ClientRequest::SetSessionGoal { verification_command: Some(v), .. }
            if v == "cargo test --offline -p nexus-cli"
    )));
    assert!(reqs.iter().any(|r| matches!(r, ClientRequest::StopSessionGoal { .. })));
    assert!(reqs.iter().any(|r| matches!(r, ClientRequest::InvokeSkill { .. })));
    assert!(reqs.iter().any(|r| matches!(r, ClientRequest::ListBackgroundTasks { .. })));
    assert!(reqs.iter().any(|r| matches!(r, ClientRequest::ListSubAgents { .. })));
    assert!(reqs.iter().any(|r| matches!(r, ClientRequest::KillBackgroundTask { .. })));
    assert!(reqs.iter().any(|r| matches!(r, ClientRequest::UndoLastTurn { scope: RewindScope::CodeOnly, .. })));
    assert!(reqs.iter().any(|r| matches!(r, ClientRequest::UpsertAnnotation { .. })));
    assert!(reqs.iter().any(|r| matches!(r, ClientRequest::SwitchSessionModel { .. })));

    client.shutdown().await;
}

#[test]
fn all_15_v3_semantic_events_render_borderlessly_with_footer_badges_and_strict_no_color() {
    let mut state = TuiState::new();
    state.theme_mode = TuiThemeMode::Dark;
    let sid = SessionId("ses_v3_events".into());

    let payloads = vec![
        SemanticEventPayload::SessionCreated {
            title: "V3 All Events".into(),
        },
        SemanticEventPayload::TurnSteered {
            guidance: "Prioritize CAS safety".into(),
            weight: 2.0,
            steered_by: "nexus-cli".into(),
        },
        SemanticEventPayload::QueueUpdated {
            queued: vec![
                QueuedPromptRecord {
                    queue_id: QueuedPromptId("que_1".into()),
                    session_id: sid.clone(),
                    prompt: "Run clippy offline".into(),
                    attachments: Vec::new(),
                    position: 0,
                    created_at_ms: 0,
                },
                QueuedPromptRecord {
                    queue_id: QueuedPromptId("que_2".into()),
                    session_id: sid.clone(),
                    prompt: "Commit cleanly".into(),
                    attachments: Vec::new(),
                    position: 1,
                    created_at_ms: 0,
                },
            ],
        },
        SemanticEventPayload::AnnotationUpdated {
            annotations: vec![SessionAnnotation {
                annotation_id: AnnotationId("ann_pin_1".into()),
                session_id: sid.clone(),
                text: "Zero Antigravity models allowed".into(),
                weight: 3.0,
                pinned: true,
                scope: "session".into(),
                created_at_ms: 0,
                updated_at_ms: 0,
            }],
        },
        SemanticEventPayload::ContextBudgetUpdated {
            breakdown: ContextWindowBreakdown {
                model_id: "auto/deepseek-v4-pro".into(),
                max_context_tokens: 128_000,
                system_prompt_tokens: 6_000,
                pinned_and_annotations_tokens: 2_000,
                skills_and_memory_tokens: 4_000,
                tools_and_mcp_tokens: 8_000,
                conversation_history_tokens: 42_000,
                tool_outputs_tokens: 17_000,
                reserved_output_headroom: 8_000,
                total_used_tokens: 87_000,
                utilization_pct: 68.0,
                compaction_threshold_pct: 80,
                compaction_epoch: 1,
                compacted_through_ledger_seq: 3,
                instruction_sources: vec!["NEXUS.md".into(), "AGENTS.md".into()],
            },
        },
        SemanticEventPayload::SessionCompacted {
            epoch: 2,
            compacted_through_ledger_seq: 10,
            summary_preview: "Summarized initial architecture exploration.".into(),
            tokens_before: 104_000,
            tokens_after: 22_000,
        },
        SemanticEventPayload::SessionModelSwitched {
            previous_model: Some("auto/deepseek-v4-pro".into()),
            new_model: "group/glm-5.4".into(),
            reasoning_effort: Some("high".into()),
            auto_compacted: false,
        },
        SemanticEventPayload::PlanProposed {
            plan: PlanDraftRecord {
                plan_id: PlanId("pln_01".into()),
                session_id: sid.clone(),
                title: "Implement V3 TUI".into(),
                markdown: "## Steps\n- Add slash catalog".into(),
                steps: Vec::new(),
                target_execution_mode: PermissionMode::AutoEdit,
                status: PlanStatus::AwaitingApproval,
                created_at_ms: 0,
                updated_at_ms: 0,
            },
        },
        SemanticEventPayload::PlanDecisionRecorded {
            plan_id: PlanId("pln_01".into()),
            status: PlanStatus::Approved,
            feedback: Some("Looks solid".into()),
        },
        SemanticEventPayload::TodoChecklistUpdated {
            steps: vec![
                TodoStepItem {
                    id: "1".into(),
                    title: "Fix session fork RPC".into(),
                    status: TodoStepStatus::Completed,
                    detail: None,
                },
                TodoStepItem {
                    id: "2".into(),
                    title: "Wire Esc interrupt".into(),
                    status: TodoStepStatus::InProgress,
                    detail: Some("testing".into()),
                },
            ],
        },
        SemanticEventPayload::GoalProgressUpdated {
            goal: GoalSpec {
                goal_id: GoalId("gol_01".into()),
                session_id: sid.clone(),
                objective: "All CLI tests green".into(),
                verification_command: Some("cargo test --offline -p nexus-cli".into()),
                max_iterations: 5,
                current_iteration: 2,
                active: true,
                achieved: true,
                last_evidence: Some("exit 0".into()),
            },
        },
        SemanticEventPayload::TurnRewound {
            target_ledger_seq: 8,
            scope: RewindScope::CodeAndConversation,
            restored_files: vec!["crates/nexus-cli/src/cli.rs".into()],
        },
        SemanticEventPayload::SkillActivated {
            skill_id: "strict-audit".into(),
            name: "Strict Audit".into(),
            allowed_tools: vec!["fs_read".into(), "grep".into()],
        },
        SemanticEventPayload::McpCatalogChanged {
            server_id: "ext-py-echo".into(),
            tool_count: 3,
            status: "healthy".into(),
        },
        SemanticEventPayload::ComputerUseStatusChanged {
            active_leases: vec!["win_safari_01".into()],
            hud_active: true,
            last_action: Some("computer.observe".into()),
        },
        SemanticEventPayload::ArtifactPublished {
            artifact: ArtifactRecord {
                artifact_id: ArtifactId("art_v3".into()),
                session_id: sid.clone(),
                title: "V3 Verification Report".into(),
                kind: ArtifactKind::Markdown,
                language: None,
                content: "# Green".into(),
                created_at_ms: 0,
                updated_at_ms: 0,
            },
        },
        SemanticEventPayload::TurnCancelled {
            reason: "user_pressed_esc".into(),
            partial_summary: Some("Partial progress saved".into()),
        },
    ];

    for (idx, payload) in payloads.into_iter().enumerate() {
        let seq = (idx + 1) as u64;
        state.apply_semantic_event(SemanticEvent {
            session_id: sid.clone(),
            ledger_seq: seq,
            state_rev: seq,
            payload,
        });
    }

    for loc in [TuiLocale::ZhCn, TuiLocale::EnUs] {
        state.locale = loc;
        let (screen, _) = render_text_and_buf(&state, 132, 90);
        for &ch in FORBIDDEN_BOX_CORNERS {
            assert!(
                !screen.contains(ch),
                "Forbidden box corner `{ch}` leaked in V3 render ({loc:?}):\n{screen}"
            );
        }
        // Footer badges: 68% context utilization, [Q:2] queue, [✓ 1/2] todo, ● RWI(1)
        assert!(screen.contains("68%"), "expected live 68% context utilization:\n{screen}");
        assert!(screen.contains("[Q:2]"), "expected [Q:2] queue badge:\n{screen}");
        assert!(screen.contains("[✓ 1/2]"), "expected [✓ 1/2] todo progress badge:\n{screen}");
        assert!(screen.contains("● RWI(1)"), "expected ● RWI(1) lease badge:\n{screen}");
        // Transcript cards
        assert!(screen.contains("group/glm-5.4"));
        assert!(screen.contains("strict-audit"));
        assert!(screen.contains("ext-py-echo"));
        assert!(screen.contains("V3 Verification Report"));
        assert!(screen.contains("user_pressed_esc"));
    }

    // Strict NO_COLOR check across all V3 cards!
    let backend = TestBackend::new(132, 90);
    let mut terminal = Terminal::new(backend).unwrap();
    terminal
        .draw(|f| render_tui_with_palette(f, &state, TuiPalette::for_mode(true)))
        .unwrap();
    for cell in &terminal.backend().buffer().content {
        assert_eq!(cell.fg, Color::Reset);
        assert_eq!(cell.bg, Color::Reset);
    }
}
