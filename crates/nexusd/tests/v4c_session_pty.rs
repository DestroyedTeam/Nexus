mod v3_tdd_common;

use nexus_protocol::{ClientRequest, ServerResponse};
use nexus_types::CallerOrigin;
use v3_tdd_common::boot_v3;

#[tokio::test]
async fn session_ptys_are_monotonic_scoped_and_writable() {
    let h = boot_v3().await;
    let session = h.create_session("multi tab PTY").await;
    let actor = h.daemon.sessions().get_actor(&session.session_id).unwrap();
    let mut hot = actor.subscribe_hot();
    let spawn = |session_id: nexus_types::SessionId| ClientRequest::SpawnSessionPty { session_id };
    let first = match h.rpc(CallerOrigin::VerifiedHumanSurface, spawn(session.session_id.clone())).await {
        ServerResponse::SessionPtySpawned { pty_id, .. } => pty_id,
        other => panic!("session PTY spawn failed: {other:?}"),
    };
    assert!(matches!(h.rpc(CallerOrigin::VerifiedHumanSurface, ClientRequest::WriteSessionPtyStdin {
        session_id: session.session_id.clone(), pty_id: first, data: "printf 'NEXUS_PTY_OUTPUT_OK\\n'\r".into()
    }).await, ServerResponse::CommandApplied { .. }));
    let mut output = Vec::new();
    tokio::time::timeout(std::time::Duration::from_secs(3), async {
        while !String::from_utf8_lossy(&output).contains("NEXUS_PTY_OUTPUT_OK") {
            let chunk = hot.recv().await.unwrap();
            if chunk.channel_id == first as u32 { output.extend_from_slice(&chunk.payload); }
        }
    }).await.expect("session PTY output must be forwarded to the hot stream");
    assert!(matches!(h.rpc(CallerOrigin::VerifiedHumanSurface, ClientRequest::CloseSessionPty {
        session_id: session.session_id.clone(), pty_id: first
    }).await, ServerResponse::CommandApplied { .. }));
    let second = match h.rpc(CallerOrigin::VerifiedHumanSurface, spawn(session.session_id.clone())).await {
        ServerResponse::SessionPtySpawned { pty_id, .. } => pty_id,
        other => panic!("second session PTY spawn failed: {other:?}"),
    };
    assert!(second > first, "PTY identifiers must be monotonically increasing");
    let _ = h.rpc(CallerOrigin::VerifiedHumanSurface, ClientRequest::CloseSessionPty {
        session_id: session.session_id, pty_id: second
    }).await;
}
