//! Track V2-C1 comprehensive render, state, protocol, autocomplete, paste-collapsing,
//! multi-theme, and borderless visual grammar integration suite.

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use nexus_cli::tui::{
    TuiAction, TuiPalette, TuiState, TuiThemeMode, dispatch_tui_action,
    handle_key_event, handle_paste_event, render_tui, render_tui_with_palette,
};
use nexus_cli::transport::NexusClient;
use nexus_protocol::{
    AttachCursor, ClientKind, ClientRequest, LoopbackDaemon, SemanticEvent, SemanticEventPayload,
};
use nexus_types::{
    ArtifactId, ArtifactKind, ArtifactRecord, CommandId, DiffBatchId, GraphNodeStatus, ModelRole,
    PermissionMode, ProjectId, QuestionId, SessionId, StagedDiffBatchSummary, StagedFileDiff,
    SubAgentRunId, ToolCallStatus, ToolCallTrace, UserQuestionItem, UserQuestionOption,
    UserQuestionRequest,
};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::style::Color;
use std::sync::Arc;

const FORBIDDEN_BOX_CORNERS: &[char] = &[
    '┌', '┐', '└', '┘', '╭', '╮', '╰', '╯', '┏', '┓', '┗', '┛', '╔', '╗', '╚', '╝',
];

fn render_buffer_and_text(state: &TuiState, width: u16, height: u16) -> (ratatui::buffer::Buffer, String) {
    let backend = TestBackend::new(width, height);
    let mut terminal = Terminal::new(backend).unwrap();
    terminal.draw(|f| render_tui(f, state)).unwrap();
    let buf = terminal.backend().buffer().clone();
    let txt = nexus_cli::tui::text_width::buffer_to_text(&buf);
    (buf, txt)
}

fn assert_zero_box_corners(screen: &str, context: &str) {
    for &ch in FORBIDDEN_BOX_CORNERS {
        assert!(
            !screen.contains(ch),
            "4-sided box corner `{ch}` MUST NOT appear in {context}:\n{screen}"
        );
    }
}

#[test]
fn zero_box_borders_user_surface_tint_markdown_code_and_all_v2_semantic_cards() {
    let mut state = TuiState::new();
    state.theme_mode = TuiThemeMode::Dark;
    let sid = SessionId("ses_v2_cards".into());

    state.apply_semantic_event(SemanticEvent {
        session_id: sid.clone(),
        ledger_seq: 1,
        state_rev: 1,
        payload: SemanticEventPayload::SessionCreated {
            title: "V2 Inline Cards".into(),
        },
    });
    state.apply_semantic_event(SemanticEvent {
        session_id: sid.clone(),
        ledger_seq: 2,
        state_rev: 2,
        payload: SemanticEventPayload::UserPromptCommitted {
            prompt: "请重构 crates/nexus-cli 并使用内联无边框卡片展示全链路轨迹".into(),
        },
    });

    // 1. GraphNodeTransition (`plan -> fanout -> edit`)
    for (seq, node, st, att) in [
        (3, "plan", GraphNodeStatus::Completed, 1),
        (4, "fanout", GraphNodeStatus::Completed, 1),
        (5, "edit", GraphNodeStatus::Running, 2),
    ] {
        state.apply_semantic_event(SemanticEvent {
            session_id: sid.clone(),
            ledger_seq: seq,
            state_rev: seq,
            payload: SemanticEventPayload::GraphNodeTransition {
                node: node.into(),
                status: st,
                attempt: att,
                detail: Some("applying hairline layout".into()),
            },
        });
    }

    // 2. SubAgentSpawned -> SubAgentCompleted tree cards (`├─ ◈` & `└─ ◈`)
    let sub1 = SubAgentRunId("sub_explore_1".into());
    let sub2 = SubAgentRunId("sub_impl_2".into());
    state.apply_semantic_event(SemanticEvent {
        session_id: sid.clone(),
        ledger_seq: 6,
        state_rev: 6,
        payload: SemanticEventPayload::SubAgentSpawned {
            run_id: sub1.clone(),
            role: ModelRole::SubagentExplore,
            objective: "Scan workspace files for @file picker".into(),
        },
    });
    state.apply_semantic_event(SemanticEvent {
        session_id: sid.clone(),
        ledger_seq: 7,
        state_rev: 7,
        payload: SemanticEventPayload::SubAgentSpawned {
            run_id: sub2.clone(),
            role: ModelRole::SubagentImplement,
            objective: "Highlight Rust & TypeScript code blocks".into(),
        },
    });
    state.apply_semantic_event(SemanticEvent {
        session_id: sid.clone(),
        ledger_seq: 8,
        state_rev: 8,
        payload: SemanticEventPayload::SubAgentCompleted {
            run_id: sub1,
            succeeded: true,
            summary: "Indexed 42 source files cleanly".into(),
            duration_ms: 185,
        },
    });

    // 3. ToolCallObserved transitioning Pending (`#242632`) -> Succeeded (`#1d2a22`) + Failed (`#2f1f22`)
    state.apply_semantic_event(SemanticEvent {
        session_id: sid.clone(),
        ledger_seq: 9,
        state_rev: 9,
        payload: SemanticEventPayload::ToolCallObserved {
            trace: ToolCallTrace {
                call_id: "call_01".into(),
                tool_name: "fs_read".into(),
                summary: "crates/nexus-cli/src/tui/render.rs".into(),
                arguments_preview: Some("{\"path\":\"render.rs\"}".into()),
                output_preview: Some("Read 640 lines (UTF-8)".into()),
                status: ToolCallStatus::Running,
                duration_ms: None,
                superstep: None,
            },
        },
    });

    let (buf_pending, txt_pending) = render_buffer_and_text(&state, 128, 46);
    assert_zero_box_corners(&txt_pending, "pending tool + subagent + graph render");
    assert!(txt_pending.contains("plan ✓ → fanout ✓ → edit"));
    assert!(txt_pending.contains("├─ ◈ SubAgent [探索子任务] ✓"));
    assert!(txt_pending.contains("⎿ ◈ SubAgent [实现子任务]"));
    assert!(txt_pending.contains("● 读取文件"));
    assert!(txt_pending.contains("⎿ Read 640 lines"));

    // Verify UserPrompt row has `#262834` (`Rgb(38, 40, 52)`) surface tint and pending tool has `#242632` (`Rgb(36, 38, 50)`)
    let mut saw_user_bg = false;
    let mut saw_pending_bg = false;
    for c in &buf_pending.content {
        if c.bg == Color::Rgb(38, 40, 52) {
            saw_user_bg = true;
        }
        if c.bg == Color::Rgb(36, 38, 50) {
            saw_pending_bg = true;
        }
    }
    assert!(saw_user_bg, "expected #262834 user surface tint in buffer");
    assert!(saw_pending_bg, "expected #242632 toolPendingBg in buffer");

    // Transition `call_01` in-place to Succeeded (`#1d2a22`) and add a Denied tool (`#2f1f22`)
    state.apply_semantic_event(SemanticEvent {
        session_id: sid.clone(),
        ledger_seq: 10,
        state_rev: 10,
        payload: SemanticEventPayload::ToolCallObserved {
            trace: ToolCallTrace {
                call_id: "call_01".into(),
                tool_name: "fs_read".into(),
                summary: "crates/nexus-cli/src/tui/render.rs".into(),
                arguments_preview: None,
                output_preview: Some("Read 640 lines (UTF-8)".into()),
                status: ToolCallStatus::Succeeded,
                duration_ms: Some(12),
                superstep: None,
            },
        },
    });
    state.apply_semantic_event(SemanticEvent {
        session_id: sid.clone(),
        ledger_seq: 11,
        state_rev: 11,
        payload: SemanticEventPayload::ToolCallObserved {
            trace: ToolCallTrace {
                call_id: "call_02".into(),
                tool_name: "pty_exec".into(),
                summary: "rm -rf /outside".into(),
                arguments_preview: None,
                output_preview: Some("Blocked by Seatbelt L2 policy".into()),
                status: ToolCallStatus::Denied,
                duration_ms: Some(1),
                superstep: None,
            },
        },
    });

    // 4. StagedDiffBatch + ArtifactPublished + Markdown Assistant prose
    state.apply_semantic_event(SemanticEvent {
        session_id: sid.clone(),
        ledger_seq: 12,
        state_rev: 12,
        payload: SemanticEventPayload::StagedDiffBatch {
            batch: StagedDiffBatchSummary {
                batch_id: DiffBatchId("dfb_01JINLINE".into()),
                session_id: sid.clone(),
                label: "Inline Hairline Composer".into(),
                files: vec![StagedFileDiff {
                    path: "crates/nexus-cli/src/tui/render.rs".into(),
                    before_sha256: Some("aaa".into()),
                    after_sha256: Some("bbb".into()),
                    unified_diff: "--- a/render.rs\n+++ b/render.rs\n@@ -1,1 +1,1 @@\n-Borders::ALL\n+hairline_only\n".into(),
                    added_lines: 1,
                    removed_lines: 1,
                }],
                rollback_available: true,
                created_at_ms: 0,
            },
        },
    });
    state.apply_semantic_event(SemanticEvent {
        session_id: sid.clone(),
        ledger_seq: 13,
        state_rev: 13,
        payload: SemanticEventPayload::ArtifactPublished {
            artifact: ArtifactRecord {
                artifact_id: ArtifactId("art_01".into()),
                session_id: sid.clone(),
                title: "Inline Architecture Spec".into(),
                kind: ArtifactKind::Markdown,
                language: None,
                content: "# Spec".into(),
                created_at_ms: 0,
                updated_at_ms: 0,
            },
        },
    });
    state.apply_stream_item(nexus_cli::transport::ClientStreamItem::TokenDelta(
        nexus_cli::transport::TokenDeltaEvent {
            session_id: Some(sid.clone()),
            stream_seq: 1,
            lane: nexus_cli::transport::TokenLane::Assistant,
            delta: "## Summary\n\nUpdated `render.rs` cleanly:\n\n```rust\npub fn hairline() -> bool { true }\n```\n".into(),
        },
    ));

    let (buf_done, txt_done) = render_buffer_and_text(&state, 128, 64);
    assert_zero_box_corners(&txt_done, "full transcript with diff batch, artifact, markdown, code");
    assert!(txt_done.contains("● 读取文件 ✓"));
    assert!(txt_done.contains("● 执行终端命令 ⊘"));
    assert!(txt_done.contains("dfb_01JINLINE"));
    assert!(txt_done.contains("/rollback dfb_01JINLINE"));
    assert!(txt_done.contains("◆ Artifact: Inline Architecture Spec [markdown]"));
    assert!(txt_done.contains("## Summary"));
    assert!(txt_done.contains("pub fn hairline() -> bool { true }"));

    let saw_success_bg = buf_done
        .content
        .iter()
        .any(|c| c.bg == Color::Rgb(29, 42, 34));
    let saw_error_bg = buf_done
        .content
        .iter()
        .any(|c| c.bg == Color::Rgb(47, 31, 34));
    assert!(saw_success_bg, "expected #1d2a22 toolSuccessBg");
    assert!(saw_error_bg, "expected #2f1f22 toolErrorBg");
}

#[tokio::test]
async fn interactive_ask_user_question_card_submits_answer_and_permission_mode_shift_tab_cycles() {
    let daemon = Arc::new(LoopbackDaemon::new());
    let client = NexusClient::from_loopback(daemon.clone(), ClientKind::CliTui)
        .await
        .unwrap();
    let mut rx = client.subscribe();
    let mut state = TuiState::new();
    state.theme_mode = TuiThemeMode::Dark;

    let created = client
        .request(ClientRequest::CreateSession {
            command_id: CommandId::new(),
            project_id: ProjectId("prj_qst".into()),
            title: "Interactive Question & Mode Test".into(),
            workspace_root: None,
            permission_mode: None,
        })
        .await
        .unwrap();
    state.apply_server_response(created);
    let sid = state.active_session_id.clone().unwrap();
    let att = client
        .request(ClientRequest::AttachSession {
            session_id: sid.clone(),
            cursor: AttachCursor::default(),
        })
        .await
        .unwrap();
    state.apply_server_response(att);

    // 1. Shift+Tab cycles Ask (#7aa2f7) -> AutoEdit (#e0af68) -> FullAccess (#f7768e) -> Plan (#56b6c2) -> Ask
    let expected_cycle = [
        (PermissionMode::AutoEdit, Color::Rgb(224, 175, 104), "[自动编辑]"),
        (PermissionMode::FullAccess, Color::Rgb(247, 118, 142), "[全访问]"),
        (PermissionMode::Plan, Color::Rgb(86, 182, 194), "[规划]"),
        (PermissionMode::Ask, Color::Rgb(122, 162, 247), "[询问]"),
    ];

    for (exp_mode, exp_color, exp_badge) in expected_cycle {
        let mut act = handle_key_event(
            &mut state,
            KeyEvent::new(KeyCode::BackTab, KeyModifiers::SHIFT),
        );
        if exp_mode == PermissionMode::FullAccess {
            assert!(
                state.pending_full_access_confirm,
                "Shift+Tab into FullAccess must require secondary confirmation"
            );
            act = handle_key_event(
                &mut state,
                KeyEvent::new(KeyCode::Char('y'), KeyModifiers::NONE),
            );
        }
        assert_eq!(state.permission_mode, exp_mode);
        dispatch_tui_action(&client, &mut state, act).await.unwrap();
        while let Ok(item) = rx.try_recv() {
            state.apply_stream_item(item);
        }
        let (buf, txt) = render_buffer_and_text(&state, 120, 28);
        assert_zero_box_corners(&txt, "permission mode cycle");
        assert!(txt.contains(exp_badge), "expected {exp_badge} in footer:\n{txt}");
        assert!(
            buf.content.iter().any(|c| c.symbol() == "─" && c.fg == exp_color),
            "expected composer hairline `─` in mode color {exp_color:?} for {exp_mode:?}"
        );
    }

    // 2. Inject `SemanticEventPayload::UserQuestionPending` with 2 question tabs (multi-select + freeform Other)
    let qid = QuestionId("qst_01JCLARIFY".into());
    state.apply_semantic_event(SemanticEvent {
        session_id: sid.clone(),
        ledger_seq: 20,
        state_rev: 20,
        payload: SemanticEventPayload::UserQuestionPending {
            request: UserQuestionRequest {
                question_id: qid.clone(),
                session_id: sid.clone(),
                title: "渲染架构确认".into(),
                questions: vec![
                    UserQuestionItem {
                        id: "q_screen".into(),
                        header: "屏幕模式".into(),
                        question: "默认使用哪种终端渲染表面？".into(),
                        options: vec![
                            UserQuestionOption {
                                label: "Primary Inline".into(),
                                description: "保留原生回滚与鼠标复制".into(),
                            },
                            UserQuestionOption {
                                label: "Fullscreen Alt".into(),
                                description: "仅在 --fullscreen 时开启".into(),
                            },
                        ],
                        multi_select: true,
                    },
                    UserQuestionItem {
                        id: "q_notes".into(),
                        header: "补充要求".into(),
                        question: "是否有额外快捷键偏好？".into(),
                        options: vec![UserQuestionOption {
                            label: "Kitty Protocol".into(),
                            description: "启用 Shift+Enter 换行".into(),
                        }],
                        multi_select: false,
                    },
                ],
                created_at_ms: 0,
            },
        },
    });

    assert!(state.active_question.is_some());
    let (_, q_txt) = render_buffer_and_text(&state, 120, 32);
    assert_zero_box_corners(&q_txt, "AskUserQuestion card");
    assert!(q_txt.contains("渲染架构确认"));
    assert!(q_txt.contains("[1. 屏幕模式]"));
    assert!(q_txt.contains("Primary Inline"));

    // Toggle option 0 with Space, press Enter to advance to Tab 2!
    let _ = handle_key_event(
        &mut state,
        KeyEvent::new(KeyCode::Char(' '), KeyModifiers::NONE),
    );
    let step1 = handle_key_event(&mut state, KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
    assert!(matches!(step1, TuiAction::None));
    assert_eq!(state.active_question.as_ref().unwrap().active_tab, 1);

    // On Tab 2, type freeform custom answer ("Ctrl+O toggle") directly onto `Other...` and press Enter!
    for ch in "Ctrl+O toggle".chars() {
        let _ = handle_key_event(&mut state, KeyEvent::new(KeyCode::Char(ch), KeyModifiers::NONE));
    }
    let submit_q = handle_key_event(&mut state, KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
    match &submit_q {
        TuiAction::AnswerUserQuestion {
            question_id,
            answers,
            ..
        } => {
            assert_eq!(question_id, &qid);
            assert_eq!(answers.len(), 2);
            assert_eq!(answers[0].selected_labels, vec!["Primary Inline".to_string()]);
            assert_eq!(answers[1].freeform_text.as_deref(), Some("Ctrl+O toggle"));
        }
        other => panic!("expected AnswerUserQuestion, got {other:?}"),
    }

    dispatch_tui_action(&client, &mut state, submit_q)
        .await
        .unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    while let Ok(item) = rx.try_recv() {
        state.apply_stream_item(item);
    }

    // Card MUST collapse and show `✓ 已回答` trace in transcript!
    assert!(state.active_question.is_none());
    let (_, collapsed_q_txt) = render_buffer_and_text(&state, 120, 32);
    assert!(
        collapsed_q_txt.contains("✓ 已回答"),
        "expected collapsed `✓ 已回答` trace:\n{collapsed_q_txt}"
    );
    assert!(collapsed_q_txt.contains("Primary Inline"));
    assert!(collapsed_q_txt.contains("Ctrl+O toggle"));

    client.shutdown().await;
}

#[test]
fn at_file_fuzzy_picker_slash_menu_paste_collapsing_and_five_themes_work_end_to_end() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("src/tui")).unwrap();
    std::fs::create_dir_all(dir.path().join("target/debug")).unwrap();
    std::fs::create_dir_all(dir.path().join("node_modules/pkg")).unwrap();
    std::fs::write(dir.path().join("src/tui/render.rs"), "// render").unwrap();
    std::fs::write(dir.path().join("src/tui/theme.rs"), "// theme").unwrap();
    std::fs::write(dir.path().join("target/debug/ignored.rs"), "// ignored").unwrap();
    std::fs::write(dir.path().join("node_modules/pkg/index.js"), "// ignored").unwrap();

    let mut state = TuiState::new();
    state.set_workspace_root(dir.path());
    assert!(state.workspace_files.contains(&"src/tui/render.rs".to_string()));
    assert!(!state.workspace_files.iter().any(|f| f.starts_with("target/")));
    assert!(!state.workspace_files.iter().any(|f| f.starts_with("node_modules/")));

    // 1. `@file` fuzzy autocomplete + Tab completion
    for ch in "请查看 @rend".chars() {
        let _ = handle_key_event(&mut state, KeyEvent::new(KeyCode::Char(ch), KeyModifiers::NONE));
    }
    let (_, at_screen) = render_buffer_and_text(&state, 120, 28);
    assert_zero_box_corners(&at_screen, "@file popup");
    assert!(at_screen.contains("@src/tui/render.rs"));
    let _ = handle_key_event(&mut state, KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE));
    assert_eq!(state.input, "请查看 @src/tui/render.rs ");

    // 2. Multi-line paste collapsing (> 6 lines -> `[paste #1 +8 lines]` pill in UI, full content on Enter!)
    let eight_lines = (1..=8)
        .map(|i| format!("line {i}: fn check_{i}() {{}}"))
        .collect::<Vec<_>>()
        .join("\n");
    let _ = handle_paste_event(&mut state, &eight_lines);
    assert!(
        state.input.contains("[paste #1 +8 lines]"),
        "expected collapsed paste pill in composer input, got: {}",
        state.input
    );
    let (_, paste_screen) = render_buffer_and_text(&state, 120, 28);
    assert!(paste_screen.contains("[paste #1 +8 lines]"));

    let submit_act = handle_key_event(&mut state, KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
    match submit_act {
        TuiAction::SubmitPrompt(full_submitted) => {
            assert!(full_submitted.contains("@src/tui/render.rs"));
            assert!(full_submitted.contains("line 1: fn check_1() {}"));
            assert!(full_submitted.contains("line 8: fn check_8() {}"));
            assert!(!full_submitted.contains("[paste #1"));
        }
        other => panic!("expected SubmitPrompt with expanded paste, got {other:?}"),
    }

    // 3. `/` slash autocomplete + all 5 curated theme presets (`auto`, `tokyo-night`, `codex-slate`, `paper-light`, `solarized-dark`)
    state.insert_input_str("/");
    let (_, slash_screen) = render_buffer_and_text(&state, 120, 28);
    assert_zero_box_corners(&slash_screen, "/slash menu");
    assert!(slash_screen.contains("/mode"));
    assert!(slash_screen.contains("/theme"));
    let _ = state.take_submitted_input();

    for (cmd, expected_mode, expected_tag) in [
        ("/theme tokyo-night", TuiThemeMode::Dark, "TokyoNight"),
        ("/theme codex-slate", TuiThemeMode::CodexSlate, "CodexSlate"),
        ("/theme paper-light", TuiThemeMode::Light, "PaperLight"),
        ("/theme solarized-dark", TuiThemeMode::SolarizedDark, "Solarized"),
        ("/theme auto", TuiThemeMode::Auto, "Auto"),
    ] {
        state.insert_input_str(cmd);
        let _ = handle_key_event(&mut state, KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert_eq!(state.theme_mode, expected_mode);
        let (_, th_txt) = render_buffer_and_text(&state, 120, 28);
        assert!(th_txt.contains(expected_tag), "expected {expected_tag} in footer:\n{th_txt}");
    }

    // 4. `/model` cycles strictly through compliant Magpie, Ollama, and MLX slots
    for _ in 0..8 {
        state.insert_input_str("/model");
        let _ = handle_key_event(&mut state, KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        let slot = state.model_slot.as_str();
        assert!(
            slot.starts_with("auto/deepseek-")
                || slot.starts_with("group/glm-")
                || slot.starts_with("group/kimi-")
                || slot.starts_with("ollama/")
                || slot.starts_with("mlx/"),
            "unexpected non-compliant model slot: {slot}"
        );
    }

    // 5. Strict `NO_COLOR` verification across full V2 UI
    let backend = TestBackend::new(110, 30);
    let mut terminal = Terminal::new(backend).unwrap();
    terminal
        .draw(|f| render_tui_with_palette(f, &state, TuiPalette::for_mode(true)))
        .unwrap();
    for cell in &terminal.backend().buffer().content {
        assert_eq!(cell.fg, Color::Reset);
        assert_eq!(cell.bg, Color::Reset);
    }
}
