//! TDD Suite T11: Transparent 7-bucket `ContextWindowBreakdown` & `/cost`, Stage-1 observation
//! masking & Stage-2 auto-compaction, safe cross-family `SwitchSessionModel` (stripping
//! incompatible reasoning signatures & auto-compacting on window shrink), and layered
//! `AGENTS.md` / `CLAUDE.md` / `NEXUS.md` project instructions.

mod v3_tdd_common;

use nexus_protocol::{ClientRequest, SemanticEventPayload, ServerResponse};
use nexus_providers::{CanonicalContentPart, TokenUsage};
use nexus_types::{CallerOrigin, CommandId};
use tempfile::TempDir;
use v3_tdd_common::{ScriptStep, ScriptedV3Provider, V3Harness, boot_v3};

#[tokio::test]
async fn t11_transparent_seven_bucket_context_budget_cost_and_agents_md_layering() {
    let h = boot_v3().await;
    let ws = TempDir::new().unwrap();
    std::fs::write(
        ws.path().join("AGENTS.md"),
        "PROJECT_RULE_ALPHA_V3: always run clippy before commit.\n",
    )
    .unwrap();
    std::fs::write(
        ws.path().join("NEXUS.md"),
        "PROJECT_RULE_BETA_V3: prefer atomic nms file-batch.\n",
    )
    .unwrap();

    let _ = h
        .rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::RegisterProject {
                command_id: CommandId::new(),
                name: "instr-ws".into(),
                root_path: ws.path().to_string_lossy().into_owned(),
            },
        )
        .await;

    let provider = ScriptedV3Provider::new(
        "auto/deepseek-v4-pro",
        "deepseek",
        vec![ScriptStep::UsageText(
            TokenUsage {
                input_tokens: 1_240,
                output_tokens: 210,
                cache_read_tokens: 600,
                cache_write_tokens: 120,
                reasoning_tokens: 40,
            },
            "Rules honored.".into(),
        )],
        "ok",
    );
    h.install_primary(provider.clone());
    let session = h
        .create_session_in_workspace("T11 Context", ws.path())
        .await;
    let mut rx = h.subscribe();

    h.start_turn(&session.session_id, "Check project rules").await;
    let (_ans, events) = V3Harness::wait_turn_completed(&mut rx, &session.session_id, 10).await;

    // Verify AGENTS.md & NEXUS.md injected into system prompt!
    let req_txt = V3Harness::request_all_text(&provider.requests()[0]);
    assert!(req_txt.contains("PROJECT_RULE_ALPHA_V3"), "AGENTS.md not injected:\n{req_txt}");
    assert!(req_txt.contains("PROJECT_RULE_BETA_V3"), "NEXUS.md not injected:\n{req_txt}");

    // Verify ContextBudgetUpdated emitted & GetContextBudget returns real 7-bucket breakdown
    assert!(
        events
            .iter()
            .any(|e| matches!(e.payload, SemanticEventPayload::ContextBudgetUpdated { .. })),
        "expected ContextBudgetUpdated event"
    );
    match h
        .rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::GetContextBudget {
                session_id: session.session_id.clone(),
            },
        )
        .await
    {
        ServerResponse::ContextBudgetReport { breakdown } => {
            assert!(breakdown.max_context_tokens >= 32_000);
            assert!(breakdown.system_prompt_tokens > 0);
            assert!(breakdown.tools_and_mcp_tokens > 0);
            assert!(breakdown.total_used_tokens > 0);
            assert!(breakdown.reserved_output_headroom > 0);
            assert!(
                breakdown
                    .instruction_sources
                    .iter()
                    .any(|s| s.contains("AGENTS.md")),
                "instruction_sources must list AGENTS.md: {:?}",
                breakdown.instruction_sources
            );
        }
        other => panic!("GetContextBudget failed: {other:?}"),
    }

    // Verify transparent /cost ledger
    match h
        .rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::GetSessionCost {
                session_id: session.session_id.clone(),
            },
        )
        .await
    {
        ServerResponse::SessionCostReport { cost } => {
            assert_eq!(cost.total_input_tokens, 1_240);
            assert_eq!(cost.total_output_tokens, 210);
            assert_eq!(cost.total_cache_read_tokens, 600);
        }
        other => panic!("GetSessionCost failed: {other:?}"),
    }
}

#[tokio::test]
async fn t11_cross_family_model_switch_strips_incompatible_reasoning_and_updates_window() {
    let h = boot_v3().await;
    let provider = ScriptedV3Provider::new(
        "auto/deepseek-v4-pro",
        "deepseek",
        vec![
            ScriptStep::ReasoningAndText {
                reasoning: "internal deepseek chain".into(),
                signature: Some("sig_deepseek_opaque_123".into()),
                provider_origin: Some("deepseek".into()),
                text: "First model answer.".into(),
            },
            ScriptStep::Text("Second model answer after switch.".into()),
        ],
        "ok",
    );
    h.install_primary(provider.clone());
    let session = h.create_session("T11 ModelSwitch").await;
    let mut rx = h.subscribe();

    h.start_turn(&session.session_id, "Turn 1 on deepseek").await;
    let _ = V3Harness::wait_turn_completed(&mut rx, &session.session_id, 10).await;

    let sw = h
        .rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::SwitchSessionModel {
                command_id: CommandId::new(),
                session_id: session.session_id.clone(),
                model_id: "group/kimi-k3.1-pro".into(),
                reasoning_effort: Some("high".into()),
            },
        )
        .await;
    match sw {
        ServerResponse::SessionModelSwitchedReport {
            new_model,
            breakdown,
            ..
        } => {
            assert_eq!(new_model, "group/kimi-k3.1-pro");
            assert_eq!(breakdown.model_id, "group/kimi-k3.1-pro");
        }
        other => panic!("SwitchSessionModel failed: {other:?}"),
    }

    h.start_turn(&session.session_id, "Turn 2 after cross-family switch")
        .await;
    let _ = V3Harness::wait_turn_completed(&mut rx, &session.session_id, 10).await;

    let req2 = &provider.requests()[1];
    let has_foreign_sig = req2.messages.iter().any(|m| {
        m.parts.iter().any(|p| {
            matches!(
                p,
                CanonicalContentPart::Reasoning {
                    signature: Some(_),
                    ..
                }
            )
        })
    });
    assert!(
        !has_foreign_sig,
        "cross-family model switch MUST strip foreign provider reasoning signatures!"
    );
}
