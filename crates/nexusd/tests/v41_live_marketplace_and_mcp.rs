//! V4.1 live marketplace and expanded RPC control-plane integration coverage.
mod v3_tdd_common;

use nexus_protocol::{ClientRequest, ServerResponse};
use nexus_types::{
    CallerOrigin, CommandId, HtmlCardSpec, MarketplaceSearchQuery, ScheduleTrigger,
    ScheduledTaskRecord,
};
use v3_tdd_common::boot_v3;

#[tokio::test]
async fn marketplace_reports_live_and_explicit_offline_sources() {
    let h = boot_v3().await;
    if std::env::var("NEXUS_MARKETPLACE_OFFLINE").as_deref() != Ok("1") {
        let live = h
            .rpc(
                CallerOrigin::VerifiedHumanSurface,
                ClientRequest::SearchMarketplaceDetailed {
                    query: MarketplaceSearchQuery {
                        query: "filesystem".into(),
                        limit: Some(20),
                    },
                },
            )
            .await;
        match live {
            ServerResponse::MarketplaceSearchDetailedResults { source, items, .. } => {
                if source == "live_registry" {
                    assert!(
                        !items.is_empty(),
                        "live registry search must return real entries"
                    );
                    assert!(
                        items
                            .iter()
                            .any(|item| item.source == "registry.modelcontextprotocol.io")
                    );
                } else {
                    assert!(
                        source == "offline_fallback" || source == "cached_registry",
                        "unexpected source attribution: {source}"
                    );
                }
            }
            other => panic!("detailed live marketplace search failed: {other:?}"),
        }
    }

    // Use a query absent from the live cache to prove offline mode does not claim a live source.
    let prior_offline = std::env::var_os("NEXUS_MARKETPLACE_OFFLINE");
    unsafe {
        std::env::set_var("NEXUS_MARKETPLACE_OFFLINE", "1");
    }
    let offline = h
        .rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::SearchMarketplaceDetailed {
                query: MarketplaceSearchQuery {
                    query: "v41-offline-unseeded-probe".into(),
                    limit: Some(20),
                },
            },
        )
        .await;
    unsafe {
        if let Some(value) = prior_offline {
            std::env::set_var("NEXUS_MARKETPLACE_OFFLINE", value);
        } else {
            std::env::remove_var("NEXUS_MARKETPLACE_OFFLINE");
        }
    }
    assert!(
        matches!(offline, ServerResponse::MarketplaceSearchDetailedResults { source, .. } if source == "offline_fallback")
    );
}

#[tokio::test]
async fn new_control_plane_rpc_operations_reach_live_handlers() {
    let h = boot_v3().await;
    assert!(matches!(
        h.rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::ListModelCapabilities
        )
        .await,
        ServerResponse::ModelCapabilities { .. }
    ));
    let project = h
        .rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::RegisterProject {
                command_id: CommandId::new(),
                name: "v41 integration project".into(),
                root_path: std::env::temp_dir().display().to_string(),
            },
        )
        .await;
    let project_id = match project {
        ServerResponse::ProjectRegistered { project } => project.project_id,
        other => panic!("project create failed: {other:?}"),
    };
    let session = h.create_session("v41 control plane session").await;
    assert!(matches!(
        h.rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::ForkSession {
                command_id: CommandId::new(),
                parent_session_id: session.session_id.clone(),
                at_ledger_seq: None,
                title: Some("forked".into()),
                target_project_id: None,
                target_section_id: None,
            }
        )
        .await,
        ServerResponse::SessionForked { .. }
    ));
    assert!(matches!(
        h.rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::GetPromptXRay {
                session_id: session.session_id.clone()
            }
        )
        .await,
        ServerResponse::PromptXRay { .. }
    ));
    assert!(matches!(
        h.rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::RenderHtmlCard {
                session_id: session.session_id,
                card: HtmlCardSpec {
                    title: "safe card".into(),
                    html: "<p>ok</p>".into(),
                    height_px: 240,
                    sandbox_policy: "no-scripts".into()
                },
            }
        )
        .await,
        ServerResponse::HtmlCardRendered { .. }
    ));
    assert!(matches!(
        h.rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::CreateSession {
                command_id: CommandId::new(),
                project_id,
                title: "project-bound".into(),
                workspace_root: None,
                permission_mode: None,
            }
        )
        .await,
        ServerResponse::SessionCreated { .. }
    ));

    let task = ScheduledTaskRecord {
        task_id: "v41-test-task".into(),
        title: "integration task".into(),
        trigger: ScheduleTrigger::Once { run_at_ms: 1 },
        enabled: true,
    };
    assert!(matches!(
        h.rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::UpsertScheduledTask { task }
        )
        .await,
        ServerResponse::ScheduledTasks { .. }
    ));
    assert!(matches!(
        h.rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::RunScheduledTaskNow {
                task_id: "v41-test-task".into()
            }
        )
        .await,
        ServerResponse::ScheduledTaskRan { started: true, .. }
    ));
    assert!(matches!(
        h.rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::DeleteScheduledTask {
                task_id: "v41-test-task".into()
            }
        )
        .await,
        ServerResponse::ScheduledTaskDeleted { .. }
    ));
}
