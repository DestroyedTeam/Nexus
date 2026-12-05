//! T18/T19/T21 strict-red: model capabilities/options, daemon auto cache breakpoints, and tool icon/disclosure RPCs.
mod v3_tdd_common;
use nexus_protocol::{ClientRequest, ServerResponse};
use nexus_types::{CallerOrigin, ModelRuntimeOptions, OutputDisclosureLevel, ToolIconKind, ToolIconSpec};
use v3_tdd_common::{boot_v3, ScriptStep, ScriptedV3Provider, V3Harness};

#[tokio::test]
async fn t21_daemon_automatically_advances_cache_breakpoints_and_openai_emits_cache_key() {
    use nexus_providers::{
        CanonicalContentPart, CanonicalMessageIR, CanonicalRequest, CanonicalRole,
        OpenAiCompatibleConfig, OpenAiCompatibleProvider, OpenAiVendor, OpenAiWireMode,
    };
    use nexus_types::ModelRole;

    // Part 1: Real daemon multi-turn tool loop MUST automatically inject cache_control breakpoints
    // onto the system prompt AND advance the breakpoint onto the latest tool result on Turn 2.
    let h = boot_v3().await;
    let provider = ScriptedV3Provider::new(
        "auto/deepseek-v4-pro",
        "deepseek",
        vec![
            ScriptStep::Tools(vec![("fs_read".into(), serde_json::json!({"path": "Cargo.toml"}))]),
            ScriptStep::Text("done".into()),
        ],
        "done",
    );
    h.install_primary(provider.clone());
    let session = h.create_session("auto cache breakpoints").await;
    let mut rx = h.subscribe();
    h.start_turn(&session.session_id, "read Cargo.toml and summarize").await;
    let _ = V3Harness::wait_turn_completed(&mut rx, &session.session_id, 5).await;

    let requests = provider.requests();
    assert!(requests.len() >= 2, "expected multi-turn tool loop requests, got {}", requests.len());
    let turn2 = requests.last().unwrap();
    let has_system_bp = turn2.messages.iter().any(|m| {
        m.role == CanonicalRole::System
            && m.parts.iter().any(|p| matches!(p, CanonicalContentPart::Text { cache_control: Some(_), .. }))
    });
    let has_tool_bp = turn2.messages.iter().any(|m| {
        m.role == CanonicalRole::Tool
            && m.parts.iter().any(|p| matches!(p, CanonicalContentPart::ToolResult { cache_control: Some(_), .. }))
    });
    assert!(
        has_system_bp && has_tool_bp,
        "daemon must automatically attach cache_control breakpoints to system prompt and latest tool result (system={has_system_bp}, tool={has_tool_bp})"
    );

    // Part 2: OpenAI Responses wire payload must carry deterministic `prompt_cache_key` for an active session.
    let mut req = CanonicalRequest::new(
        ModelRole::SessionPrimary,
        vec![CanonicalMessageIR::user_text("ping")],
    );
    req.session_id = Some(nexus_types::SessionId::new());
    let openai = OpenAiCompatibleProvider::new(OpenAiCompatibleConfig {
        id: "openai-cache-fixture".into(),
        model_id: "codex/gpt-6-luna".into(),
        model_family: "openai-gpt".into(),
        base_url: "http://127.0.0.1:1".into(),
        wire_mode: OpenAiWireMode::Responses,
        vendor: OpenAiVendor::OpenAi,
        cred_id: None,
        secret_resolver: None,
    })
    .unwrap();
    let wire = openai.build_wire_payload(&req);
    assert!(
        wire.get("prompt_cache_key").is_some(),
        "OpenAI Responses wire payload must emit prompt_cache_key: {wire}"
    );
}

#[tokio::test]
async fn t18_model_capabilities_and_priority_options_are_available() {
    let h = boot_v3().await;
    let models = h
        .rpc(CallerOrigin::VerifiedHumanSurface, ClientRequest::ListModelCapabilities)
        .await;
    match models {
        ServerResponse::ModelCapabilities { items } => assert!(
            items
                .iter()
                .any(|m| !m.reasoning_efforts.is_empty() && m.service_tiers.iter().any(|s| s == "priority")),
            "model metadata must expose reasoning_efforts and priority service_tier"
        ),
        other => panic!("ListModelCapabilities unavailable: {other:?}"),
    }
    let session = h.create_session("model options").await;
    let response = h
        .rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::SetSessionModelOptions {
                session_id: session.session_id,
                options: ModelRuntimeOptions {
                    reasoning_effort: Some("high".into()),
                    service_tier: Some("priority".into()),
                    verbosity: Some("low".into()),
                    thinking_budget_tokens: Some(4096),
                    temperature: None,
                },
            },
        )
        .await;
    assert!(
        matches!(response, ServerResponse::SessionModelOptionsSet { .. }),
        "validated model options must persist: {response:?}"
    );
}

#[tokio::test]
async fn t19_disclosure_and_custom_tool_icons_round_trip() {
    let h = boot_v3().await;
    let disclosure = h
        .rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::SetOutputDisclosure {
                level: OutputDisclosureLevel::Compact,
            },
        )
        .await;
    assert!(
        matches!(disclosure, ServerResponse::OutputDisclosureSet { level: OutputDisclosureLevel::Compact }),
        "disclosure setting must persist: {disclosure:?}"
    );
    let icon = ToolIconSpec {
        kind: ToolIconKind::Lucide,
        value: "shield-check".into(),
        accent_color: Some("#13b981".into()),
    };
    let saved = h
        .rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::UpsertToolIcon {
                tool_name: "fs_read".into(),
                icon,
            },
        )
        .await;
    assert!(
        matches!(saved, ServerResponse::ToolIconUpserted { ref tool_name } if tool_name == "fs_read"),
        "icon upsert must persist: {saved:?}"
    );
    let listed = h
        .rpc(CallerOrigin::VerifiedHumanSurface, ClientRequest::ListToolIcons)
        .await;
    match listed {
        ServerResponse::ToolIconList { items } => assert!(
            items
                .iter()
                .any(|(name, spec)| name == "fs_read" && spec.value == "shield-check"),
            "tool icon registry must return exact icon: {items:?}"
        ),
        other => panic!("tool icon registry must return exact icon: {other:?}"),
    }
}
