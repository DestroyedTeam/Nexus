//! T13 strict-red: daemon control-plane RPCs exposed to MCP server & streaming ACP.
//! Binary ACP & MCP-server stdio tests live in `crates/nexus-cli/tests/v4_p0_cli_red.rs`.
mod v3_tdd_common;
use nexus_protocol::{ClientRequest, ServerResponse};
use nexus_types::CallerOrigin;
use v3_tdd_common::boot_v3;

#[tokio::test]
async fn t13_control_plane_exposes_model_and_session_configuration_tools() {
    let h = boot_v3().await;
    let models = h
        .rpc(CallerOrigin::VerifiedHumanSurface, ClientRequest::ListModelCapabilities)
        .await;
    assert!(
        matches!(models, ServerResponse::ModelCapabilities { .. }),
        "models/list must return capability schema: {models:?}"
    );
    let icons = h
        .rpc(CallerOrigin::VerifiedHumanSurface, ClientRequest::ListToolIcons)
        .await;
    assert!(
        matches!(icons, ServerResponse::ToolIconList { .. }),
        "tool icon registry must be exposed: {icons:?}"
    );
    let tasks = h
        .rpc(CallerOrigin::VerifiedHumanSurface, ClientRequest::ListScheduledTasks)
        .await;
    assert!(
        matches!(tasks, ServerResponse::ScheduledTasks { .. }),
        "scheduler must be exposed to control-plane MCP: {tasks:?}"
    );
}
