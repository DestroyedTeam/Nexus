use nexus_cli::commands::session::{
    format_local_timestamp_ms, format_period_time_ms, format_session_relative_time_ms,
};
use nexus_cli::tui::render::render_transcript_entry_lines;
use nexus_cli::tui::state::{format_local_time_ms, TuiState};
use nexus_cli::tui::theme::{TuiPalette, TuiThemeMode};
use nexus_protocol::{LedgerEventTimestamp, SemanticEvent, SemanticEventPayload, ServerResponse};
use nexus_types::{ProjectId, SessionId, SessionStatus, SessionSummary};

#[test]
fn cli_and_tui_timeline_timestamps_respect_v6_zero_fabrication() {
    assert_eq!(format_local_timestamp_ms(0), "-");
    assert_eq!(format_local_timestamp_ms(-100), "-");
    let ts = 1_796_749_560_000i64; // valid epoch ms
    let formatted = format_local_timestamp_ms(ts);
    assert_eq!(
        formatted.len(),
        16,
        "expected YYYY-MM-DD HH:MM, got {formatted}"
    );
    assert_eq!(format_local_time_ms(ts).len(), 5, "expected HH:MM");

    let sid = SessionId("ses_tui_timeline_01".to_string());
    let mut state = TuiState::default();
    let summary = SessionSummary {
        session_id: sid.clone(),
        project_id: ProjectId("prj_default".to_string()),
        title: "Timeline Parity".to_string(),
        worktree_path: None,
        branch: None,
        status: SessionStatus::Idle,
        state_rev: 3,
        last_ledger_seq: 3,
        last_stream_seq: 0,
        updated_at_ms: ts,
    };
    state.apply_server_response(ServerResponse::Attached {
        summary,
        missed_events: vec![
            SemanticEvent {
                session_id: sid.clone(),
                ledger_seq: 1,
                state_rev: 1,
                payload: SemanticEventPayload::SessionCreated {
                    title: "Timeline Parity".to_string(),
                },
            },
            SemanticEvent {
                session_id: sid.clone(),
                ledger_seq: 2,
                state_rev: 2,
                payload: SemanticEventPayload::UserPromptCommitted {
                    prompt: "Legacy user message".to_string(),
                },
            },
            SemanticEvent {
                session_id: sid.clone(),
                ledger_seq: 3,
                state_rev: 3,
                payload: SemanticEventPayload::AssistantSegment {
                    superstep: 1,
                    segment_id: "seg-1".to_string(),
                    text: "Fresh timestamped reply".to_string(),
                    is_final: true,
                },
            },
        ],
    });
    state.apply_server_response(ServerResponse::SessionTimelineMeta {
        session_id: sid.clone(),
        created_at_ms: 0,
        updated_at_ms: ts,
        event_timestamps: vec![
            LedgerEventTimestamp {
                ledger_seq: 1,
                created_at_ms: 0,
            },
            LedgerEventTimestamp {
                ledger_seq: 2,
                created_at_ms: 0, // legacy event -> must NOT fabricate
            },
            LedgerEventTimestamp {
                ledger_seq: 3,
                created_at_ms: ts, // real event -> must show [HH:MM]
            },
        ],
    });

    assert_eq!(state.session_created_at_ms, None);
    let view = state.views.get(&sid).unwrap();
    let pal = TuiPalette::resolve_for(TuiThemeMode::Dark);
    let now_epoch_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(1_796_799_600_000);
    let expected_stamp = format!("[{}] ", format_period_time_ms(ts, now_epoch_ms, false));

    let rendered: Vec<String> = view
        .messages
        .iter()
        .enumerate()
        .map(|(idx, _entry)| {
            render_transcript_entry_lines(&state, view, idx, 80, pal)
                .into_iter()
                .map(|line| {
                    line.spans
                        .into_iter()
                        .map(|s| s.content.into_owned())
                        .collect::<String>()
                })
                .collect::<Vec<_>>()
                .join("\n")
        })
        .collect();

    let legacy_user = rendered
        .iter()
        .find(|line| line.contains("Legacy user message"))
        .expect("legacy user entry must render");
    assert!(
        !legacy_user.contains(&expected_stamp),
        "legacy event with created_at_ms=0 must NOT display fabricated timestamp: {legacy_user}"
    );

    let fresh_reply = rendered
        .iter()
        .find(|line| line.contains("Fresh timestamped reply"))
        .expect("fresh assistant entry must render");
    assert!(
        fresh_reply.contains(&expected_stamp),
        "timestamped reply must display real [HH:MM] stamp {expected_stamp}, got: {fresh_reply}"
    );
}

#[test]
fn relative_and_period_helpers_are_local_and_deterministic() {
    // Build 2026-12-09 15:00 in the process-local timezone.  A fixed UTC epoch makes the
    // expected Chinese period differ between CI's UTC and the product's Asia/Shanghai locale.
    let now = unsafe {
        let mut local = std::mem::zeroed::<libc::tm>();
        local.tm_year = 2026 - 1900;
        local.tm_mon = 11;
        local.tm_mday = 9;
        local.tm_hour = 15;
        local.tm_min = 0;
        local.tm_sec = 0;
        local.tm_isdst = -1;
        (libc::mktime(&mut local) * 1_000) as i64
    };
    assert_eq!(format_session_relative_time_ms(0, now, false), "-");
    assert_eq!(
        format_session_relative_time_ms(now - 30_000, now, false),
        "刚刚"
    );
    assert_eq!(
        format_session_relative_time_ms(now - 3 * 60_000, now, true),
        "3m ago"
    );
    assert_eq!(
        format_session_relative_time_ms(now - 86_400_000, now, false),
        "昨天"
    );
    let zh = format_period_time_ms(now - 30 * 60_000, now, false);
    assert!(zh.contains("下午") && zh.ends_with("14:30"), "{zh}");
    assert!(format_period_time_ms(now - 30 * 60_000, now, true).ends_with("2:30 PM"));
}
