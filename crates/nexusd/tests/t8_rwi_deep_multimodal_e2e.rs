//! TDD Suite T8: RWI wrapper & direct `computer.*` dispatch fix (zero `"computer.use_call"`
//! mangling, read-only L0 classification, L2 anti-self-tamper), plus real multimodal
//! `CanonicalContentPart::Image` forwarding for `SubmitPromptRich` attachments and `fs_read` PNGs.

mod v3_tdd_common;

use nexus_protocol::{ClientRequest, SemanticEventPayload, ServerResponse};
use nexus_providers::CanonicalContentPart;
use nexus_types::{CallerOrigin, CommandId, PermissionMode, PromptAttachment, ToolCallStatus};
use serde_json::json;
use v3_tdd_common::{
    ScriptStep, ScriptedV3Provider, TINY_VALID_PNG_B64, V3Harness, boot_v3, tiny_valid_png_bytes,
};

#[tokio::test]
async fn t8_rwi_wrapper_dispatch_does_not_mangle_name_and_read_only_skips_l1_prompt() {
    let h = boot_v3().await;
    let provider = ScriptedV3Provider::new(
        "auto/deepseek-v4-pro",
        "deepseek",
        vec![
            ScriptStep::Tools(vec![(
                "tool_search".into(),
                json!({ "query": "computer_use_status computer_use_call", "limit": 6 }),
            )]),
            ScriptStep::Tools(vec![
                (
                    "mcp__nexus-computer-use__computer_use_status".into(),
                    json!({}),
                ),
                (
                    "mcp__nexus-computer-use__computer_use_call".into(),
                    json!({
                        "tool_name": "computer.click",
                        "arguments": { "target_app": "Nexus.app", "x": 10, "y": 10 }
                    }),
                ),
            ]),
            ScriptStep::Text("RWI status read and self-tamper click blocked cleanly.".into()),
        ],
        "ok",
    );
    h.install_primary(provider.clone());
    let session = h.create_session("T8 RWI Dispatch").await;
    let mut rx = h.subscribe();

    // Even in strict Ask mode, read-only `computer_use_status` must NOT stall on L1 approval,
    // and `computer_use_call` targeting `Nexus.app` MUST be L2-blocked (NOT mangled into `computer.use_call`)!
    let _ = h
        .rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::SetSessionPermissionMode {
                command_id: CommandId::new(),
                session_id: session.session_id.clone(),
                mode: PermissionMode::Ask,
            },
        )
        .await;

    h.start_turn(&session.session_id, "Check RWI status and test self-tamper")
        .await;
    let (_ans, events) = V3Harness::wait_turn_completed(&mut rx, &session.session_id, 10).await;

    // Zero spurious ApprovalPending for read-only computer_use_status!
    assert!(
        !events
            .iter()
            .any(|e| matches!(e.payload, SemanticEventPayload::ApprovalPending { .. })),
        "read-only computer_use_status and L2-blocked self-tamper must NOT trigger L1 approval"
    );

    let traces: Vec<_> = events
        .iter()
        .filter_map(|e| match &e.payload {
            SemanticEventPayload::ToolCallObserved { trace } => Some(trace),
            _ => None,
        })
        .collect();
    assert!(
        traces
            .iter()
            .any(|t| t.tool_name.contains("computer_use_status") && t.status == ToolCallStatus::Succeeded),
        "computer_use_status must succeed via NexusComputerUseServer: {traces:?}"
    );
    let step3 = V3Harness::request_all_text(&provider.requests()[2]);
    assert!(
        !step3.contains("computer.use_status") && !step3.contains("computer.use_call"),
        "wrapper tool names must NEVER be mangled into computer.use_*:\n{step3}"
    );
    assert!(
        step3.to_ascii_lowercase().contains("self_tamper")
            || step3.to_ascii_lowercase().contains("forbidden")
            || step3.to_ascii_lowercase().contains("l2"),
        "Nexus.app click via computer_use_call must hit L2 anti-self-tamper:\n{step3}"
    );
}

#[tokio::test]
async fn t8_multimodal_png_attachment_and_fs_read_png_forward_as_canonical_image_parts() {
    let h = boot_v3().await;
    let png_path = h.data.path().join("sample_ui.png");
    std::fs::write(&png_path, tiny_valid_png_bytes()).unwrap();

    let provider = ScriptedV3Provider::new(
        "auto/deepseek-v4-pro",
        "deepseek",
        vec![
            ScriptStep::Tools(vec![(
                "fs_read".into(),
                json!({ "path": png_path.to_string_lossy() }),
            )]),
            ScriptStep::Text("Inspected both attached and read PNG images.".into()),
        ],
        "ok",
    );
    h.install_primary(provider.clone());
    let session = h.create_session("T8 Multimodal").await;
    let mut rx = h.subscribe();

    let rev = h
        .daemon
        .sessions()
        .get_actor(&session.session_id)
        .unwrap()
        .summary()
        .await
        .unwrap()
        .state_rev;

    let resp = h
        .rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::SubmitPromptRich {
                command_id: CommandId::new(),
                session_id: session.session_id.clone(),
                expected_state_rev: rev,
                prompt: "Inspect this attached screenshot and also fs_read sample_ui.png".into(),
                attachments: vec![PromptAttachment {
                    kind: "image".into(),
                    name: "attached.png".into(),
                    mime_type: "image/png".into(),
                    data_base64: Some(TINY_VALID_PNG_B64.into()),
                    file_path: None,
                }],
                output_schema: None,
            },
        )
        .await;
    assert!(matches!(resp, ServerResponse::CommandApplied { .. }), "SubmitPromptRich failed: {resp:?}");

    let _ = V3Harness::wait_turn_completed(&mut rx, &session.session_id, 10).await;
    let reqs = provider.requests();
    assert!(reqs.len() >= 2, "expected >=2 provider requests");

    // Step 1 MUST carry the attached PNG as a real CanonicalContentPart::Image!
    let has_attached_image = reqs[0].messages.iter().any(|m| {
        m.parts
            .iter()
            .any(|p| matches!(p, CanonicalContentPart::Image { media_type, .. } if media_type == "image/png"))
    });
    assert!(
        has_attached_image,
        "SubmitPromptRich PNG attachment MUST be forwarded as CanonicalContentPart::Image!"
    );

    // Step 2 MUST carry the fs_read PNG as a real CanonicalContentPart::Image (not raw base64 JSON string only)!
    let step2_images = reqs[1]
        .messages
        .iter()
        .flat_map(|m| m.parts.iter())
        .filter(|p| matches!(p, CanonicalContentPart::Image { .. }))
        .count();
    assert!(
        step2_images >= 2,
        "fs_read PNG result MUST also be attached as CanonicalContentPart::Image (found {step2_images})"
    );
}
