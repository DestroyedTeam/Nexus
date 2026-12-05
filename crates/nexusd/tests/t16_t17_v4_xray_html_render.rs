//! T16/T17 strict-red: prompt-layer X-Ray diagnostics and session-scoped sandboxed HTML-card rendering.
mod v3_tdd_common;
use nexus_protocol::{ClientRequest, SemanticEventPayload, ServerResponse};
use nexus_types::{CallerOrigin, HtmlCardSpec};
use v3_tdd_common::boot_v3;

#[tokio::test]
async fn t16_prompt_xray_reports_real_layers_and_truncation() {
    let h = boot_v3().await;
    let session = h.create_session("xray").await;
    let report = h
        .rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::GetPromptXRay {
                session_id: session.session_id,
            },
        )
        .await;
    match report {
        ServerResponse::PromptXRay { report } => {
            assert!(
                !report.segments.is_empty(),
                "xray must return actual prompt layers"
            );
            assert!(report.segments.iter().all(|s| s.token_count > 0 && !s.text.is_empty()));
        }
        other => panic!("GetPromptXRay did not return layered diagnostics: {other:?}"),
    }
}

#[tokio::test]
async fn t17_html_card_preview_and_render_reject_external_script_exfiltration() {
    let h = boot_v3().await;
    let session = h.create_session("html card").await;
    let safe = HtmlCardSpec {
        title: "self-contained".into(),
        html: "<article>safe</article>".into(),
        height_px: 320,
        sandbox_policy: "scripts-none".into(),
    };
    let mut rx = h.subscribe();
    let rendered = h
        .rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::RenderHtmlCard {
                session_id: session.session_id.clone(),
                card: safe,
            },
        )
        .await;
    assert!(
        matches!(rendered, ServerResponse::HtmlCardRendered { .. }),
        "render RPC must report rendered card: {rendered:?}"
    );
    let event = tokio::time::timeout(std::time::Duration::from_millis(500), async {
        loop {
            if let Ok(ev) = rx.recv().await {
                if ev.session_id == session.session_id
                    && matches!(ev.payload, SemanticEventPayload::HtmlCardRendered { .. })
                {
                    break ev;
                }
            }
        }
    })
    .await;
    assert!(
        event.is_ok(),
        "RenderHtmlCard must emit session-scoped SemanticEventPayload::HtmlCardRendered"
    );

    let hostile = HtmlCardSpec {
        title: "hostile".into(),
        html: "<script src=\"http://example.invalid/leak.js\"></script>".into(),
        height_px: 320,
        sandbox_policy: "scripts-none".into(),
    };
    let preview = h
        .rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::PreviewHtmlCard { card: hostile },
        )
        .await;
    assert!(
        matches!(preview, ServerResponse::HtmlCardPreviewed { accepted: false, .. }),
        "external script exfiltration must be rejected by preview: {preview:?}"
    );
}
