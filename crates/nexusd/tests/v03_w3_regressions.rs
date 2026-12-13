mod v3_tdd_common;

use nexus_protocol::{AttachCursor, ClientRequest, ServerResponse};
use nexus_types::CallerOrigin;
use v3_tdd_common::boot_v3;

#[tokio::test]
async fn resize_session_pty_enforces_origin_bounds_and_resizes_real_pty() {
    let h = boot_v3().await;
    let session = h.create_session("w3 resize PTY").await;
    let actor = h.daemon.sessions().get_actor(&session.session_id).unwrap();
    let mut hot = actor.subscribe_hot();

    let pty_id = match h
        .rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::SpawnSessionPty {
                session_id: session.session_id.clone(),
            },
        )
        .await
    {
        ServerResponse::SessionPtySpawned { pty_id, .. } => pty_id,
        other => panic!("SpawnSessionPty failed: {other:?}"),
    };

    // 1. AgentSubprocess must be forbidden from resizing a human PTY.
    let denied = h
        .rpc(
            CallerOrigin::AgentSubprocess,
            ClientRequest::ResizeSessionPty {
                session_id: session.session_id.clone(),
                pty_id,
                rows: 37,
                cols: 111,
            },
        )
        .await;
    match denied {
        ServerResponse::Error { code, .. } => {
            assert_eq!(
                code, "ERR_AGENT_PRIVILEGE_DENIED",
                "AgentSubprocess must be denied ResizeSessionPty"
            );
        }
        other => panic!("expected ERR_AGENT_PRIVILEGE_DENIED, got {other:?}"),
    }

    // 2. Zero dimensions must be rejected.
    let invalid = h
        .rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::ResizeSessionPty {
                session_id: session.session_id.clone(),
                pty_id,
                rows: 0,
                cols: 111,
            },
        )
        .await;
    match invalid {
        ServerResponse::Error { code, .. } => {
            assert_eq!(code, "ERR_PTY_INVALID_SIZE");
        }
        other => panic!("expected ERR_PTY_INVALID_SIZE, got {other:?}"),
    }

    // 3. Unknown PTY must return ERR_PTY_NOT_FOUND.
    let missing = h
        .rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::ResizeSessionPty {
                session_id: session.session_id.clone(),
                pty_id: pty_id + 999,
                rows: 37,
                cols: 111,
            },
        )
        .await;
    match missing {
        ServerResponse::Error { code, .. } => {
            assert_eq!(code, "ERR_PTY_NOT_FOUND");
        }
        other => panic!("expected ERR_PTY_NOT_FOUND, got {other:?}"),
    }

    // 4. Valid human resize returns CommandApplied and actually updates TIOCSWINSZ in the PTY.
    let resized = h
        .rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::ResizeSessionPty {
                session_id: session.session_id.clone(),
                pty_id,
                rows: 37,
                cols: 111,
            },
        )
        .await;
    assert!(
        matches!(resized, ServerResponse::CommandApplied { .. }),
        "expected CommandApplied, got {resized:?}"
    );

    assert!(matches!(
        h.rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::WriteSessionPtyStdin {
                session_id: session.session_id.clone(),
                pty_id,
                data: "printf 'SZ:'; stty size\r".into(),
            },
        )
        .await,
        ServerResponse::CommandApplied { .. }
    ));

    let mut output = Vec::new();
    tokio::time::timeout(std::time::Duration::from_secs(4), async {
        while !String::from_utf8_lossy(&output).contains("37 111") {
            let chunk = hot.recv().await.unwrap();
            if chunk.channel_id == pty_id as u32 {
                output.extend_from_slice(&chunk.payload);
            }
        }
    })
    .await
    .expect("stty size inside resized PTY must report 37 111");

    let _ = h
        .rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::CloseSessionPty {
                session_id: session.session_id,
                pty_id,
            },
        )
        .await;
}

#[tokio::test]
async fn multi_pty_vt_shadows_stay_isolated_and_drop_on_close() {
    let h = boot_v3().await;
    let session = h.create_session("w3 isolated PTYs").await;
    let actor = h.daemon.sessions().get_actor(&session.session_id).unwrap();
    let mut hot = actor.subscribe_hot();

    let pty_a = match h
        .rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::SpawnSessionPty {
                session_id: session.session_id.clone(),
            },
        )
        .await
    {
        ServerResponse::SessionPtySpawned { pty_id, .. } => pty_id,
        other => panic!("SpawnSessionPty A failed: {other:?}"),
    };
    let pty_b = match h
        .rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::SpawnSessionPty {
                session_id: session.session_id.clone(),
            },
        )
        .await
    {
        ServerResponse::SessionPtySpawned { pty_id, .. } => pty_id,
        other => panic!("SpawnSessionPty B failed: {other:?}"),
    };

    assert!(matches!(
        h.rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::WriteSessionPtyStdin {
                session_id: session.session_id.clone(),
                pty_id: pty_a,
                data: "printf 'ALPHA_ISOLATED_MARK\\n'\r".into(),
            },
        )
        .await,
        ServerResponse::CommandApplied { .. }
    ));
    assert!(matches!(
        h.rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::WriteSessionPtyStdin {
                session_id: session.session_id.clone(),
                pty_id: pty_b,
                data: "printf 'BETA_ISOLATED_MARK\\n'\r".into(),
            },
        )
        .await,
        ServerResponse::CommandApplied { .. }
    ));

    let mut out_a = Vec::new();
    let mut out_b = Vec::new();
    tokio::time::timeout(std::time::Duration::from_secs(4), async {
        while !(String::from_utf8_lossy(&out_a).contains("ALPHA_ISOLATED_MARK")
            && String::from_utf8_lossy(&out_b).contains("BETA_ISOLATED_MARK"))
        {
            let chunk = hot.recv().await.unwrap();
            assert_ne!(chunk.channel_id, 0, "channel 0 must never be emitted");
            if chunk.channel_id == pty_a as u32 {
                out_a.extend_from_slice(&chunk.payload);
            } else if chunk.channel_id == pty_b as u32 {
                out_b.extend_from_slice(&chunk.payload);
            }
        }
    })
    .await
    .expect("both PTYs must emit isolated output");

    let attach = actor.attach(AttachCursor::default()).await.unwrap();
    let catchup = attach.hot_catch_up;
    assert!(
        catchup.vt_ansi_snapshot.is_none(),
        "legacy channel-0 vt_ansi_snapshot must remain None"
    );
    let snap_a = String::from_utf8_lossy(
        catchup
            .pty_vt_snapshots
            .get(&(pty_a as u32))
            .expect("PTY A snapshot missing"),
    )
    .into_owned();
    let snap_b = String::from_utf8_lossy(
        catchup
            .pty_vt_snapshots
            .get(&(pty_b as u32))
            .expect("PTY B snapshot missing"),
    )
    .into_owned();
    assert!(snap_a.contains("ALPHA_ISOLATED_MARK"));
    assert!(!snap_a.contains("BETA_ISOLATED_MARK"));
    assert!(snap_b.contains("BETA_ISOLATED_MARK"));
    assert!(!snap_b.contains("ALPHA_ISOLATED_MARK"));

    // Close PTY A and verify only PTY B remains in VT shadows.
    assert!(matches!(
        h.rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::CloseSessionPty {
                session_id: session.session_id.clone(),
                pty_id: pty_a,
            },
        )
        .await,
        ServerResponse::CommandApplied { .. }
    ));
    let after_close = actor
        .attach(AttachCursor::default())
        .await
        .unwrap()
        .hot_catch_up;
    assert!(
        !after_close.pty_vt_snapshots.contains_key(&(pty_a as u32)),
        "closed PTY A must be evicted from VT shadows"
    );
    assert!(
        after_close.pty_vt_snapshots.contains_key(&(pty_b as u32)),
        "open PTY B must retain its VT shadow"
    );

    let _ = h
        .rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::CloseSessionPty {
                session_id: session.session_id,
                pty_id: pty_b,
            },
        )
        .await;
}
