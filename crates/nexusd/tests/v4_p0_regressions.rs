//! Strict-red regressions for V4 P0 daemon, PTY-shim, UDS catch-up, L2, and policy gaps.
mod v3_tdd_common;

use bytes::{Bytes, BytesMut};
use nexus_protocol::{ClientKind, ClientRequest, FrameTag, ServerResponse, WireFrame, FRAME_HEADER_LEN};
use nexus_pty_shim::{PtySessionManager, PtySpawnOutcome, PtySpawnSpec};
use nexus_types::{CallerOrigin, CommandId, PermissionMode, ProjectId, ResourceGuardConfig, ResourcePressureLevel};
use std::{collections::BTreeMap, fs, time::Duration};
use tempfile::TempDir;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::UnixStream;
use v3_tdd_common::{boot_v3, ScriptStep, ScriptedV3Provider, V3Harness};

#[tokio::test]
async fn p0_1_create_session_explicit_workspace_root_fail_closed() {
    let h = boot_v3().await;
    let root = TempDir::new().unwrap();
    fs::write(root.path().join("inside.txt"), "ROOT_ONLY_SENTINEL").unwrap();
    let created = h
        .rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::CreateSession {
                command_id: CommandId::new(),
                project_id: ProjectId::new(),
                title: "root scoped".into(),
                workspace_root: Some(root.path().to_path_buf()),
                permission_mode: Some(PermissionMode::FullAccess),
            },
        )
        .await;
    let summary = match created {
        ServerResponse::SessionCreated { summary } => summary,
        other => panic!("explicit-root create failed: {other:?}"),
    };
    let provider = ScriptedV3Provider::new(
        "auto/deepseek-v4-pro",
        "deepseek",
        vec![
            ScriptStep::Tools(vec![("fs_read".into(), serde_json::json!({"path": "inside.txt"}))]),
            ScriptStep::Text("read complete".into()),
        ],
        "read complete",
    );
    h.install_primary(provider.clone());
    let mut rx = h.subscribe();
    h.start_turn(&summary.session_id, "read the file inside the workspace").await;
    let _ = V3Harness::wait_turn_completed(&mut rx, &summary.session_id, 5).await;
    let tool_turn = provider
        .requests()
        .iter()
        .skip(1)
        .any(|request| V3Harness::request_all_text(request).contains("ROOT_ONLY_SENTINEL"));
    assert!(
        tool_turn,
        "fs_read must resolve inside explicit workspace root {}, not daemon CWD",
        root.path().display()
    );
    let invalid_root = root.path().join("does-not-exist");
    let invalid = h
        .rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::CreateSession {
                command_id: CommandId::new(),
                project_id: ProjectId::new(),
                title: "invalid root".into(),
                workspace_root: Some(invalid_root),
                permission_mode: None,
            },
        )
        .await;
    assert!(
        matches!(invalid, ServerResponse::Error { .. }),
        "nonexistent explicit root must fail closed: {invalid:?}"
    );
}

#[tokio::test]
async fn p0_2_pty_oom_watchdog_kills_linear_allocator_under_cap() {
    let guard = ResourceGuardConfig {
        max_tree_rss_bytes: 64 * 1024 * 1024,
        sample_interval_ms: 50,
        max_open_fds: 128,
        max_child_procs: 32,
        reap_detached_sessions: true,
    };
    let manager = PtySessionManager::new();
    // Fault real physical pages on macOS (non-zero byte fill), 2 MiB every 60 ms, hard self-cap 96 MiB.
    let script = "import time; chunks=[]\nwhile len(chunks) < 48:\n chunks.append(bytearray(b'\\x01' * (2*1024*1024)))\n time.sleep(0.06)\n";
    let outcome = manager
        .spawn(PtySpawnSpec {
            pty_id: Some("v4_oom_guard_red".into()),
            program: "/usr/bin/python3".into(),
            args: vec!["-c".into(), script.into()],
            cwd: None,
            env: BTreeMap::new(),
            rows: 24,
            cols: 80,
            yield_time_ms: 10_000,
            buffer_capacity: Some(65536),
            seatbelt: None,
            resource_guard: Some(guard),
        })
        .await
        .unwrap();
    if let PtySpawnOutcome::Running { pty_id, .. } = &outcome {
        let _ = manager.kill(pty_id);
    }
    let events = manager.resource_events("v4_oom_guard_red");
    assert!(
        events.iter().any(|e| matches!(e.level, ResourcePressureLevel::Warning60)),
        "watchdog must emit Warning60 during linear physical RSS growth: {events:?}"
    );
    assert!(
        events.iter().any(|e| matches!(e.level, ResourcePressureLevel::Paused80)),
        "watchdog must emit Paused80 (SIGSTOP) before hard kill: {events:?}"
    );
    assert!(
        events.iter().any(|e| matches!(e.level, ResourcePressureLevel::Killed95)),
        "watchdog must emit Killed95 and terminate tree under 64 MiB cap: {events:?}"
    );
}

#[tokio::test]
async fn p0_2_pty_reaps_detached_setsid_descendant() {
    let temp = TempDir::new().unwrap();
    let pid_file = temp.path().join("detached.pid");
    let manager = PtySessionManager::new();
    let outcome = manager
        .spawn(PtySpawnSpec {
            pty_id: Some("v4_detached_reap_red".into()),
            program: "/usr/bin/python3".into(),
            args: vec![
                "-c".into(),
                format!(
                    "import os,time; pid=os.fork()\nif pid == 0:\n os.setsid(); open({:?}, 'w').write(str(os.getpid())); time.sleep(30); os._exit(0)\ntime.sleep(30)",
                    pid_file.to_string_lossy()
                ),
            ],
            cwd: Some(temp.path().to_path_buf()),
            env: BTreeMap::new(),
            rows: 24,
            cols: 80,
            yield_time_ms: 100,
            buffer_capacity: Some(4096),
            seatbelt: None,
            resource_guard: Some(ResourceGuardConfig {
                max_tree_rss_bytes: 64 * 1024 * 1024,
                sample_interval_ms: 100,
                max_open_fds: 128,
                max_child_procs: 32,
                reap_detached_sessions: true,
            }),
        })
        .await
        .unwrap();
    let pty_id = match outcome {
        PtySpawnOutcome::Running { pty_id, .. } => pty_id,
        other => panic!("expected live PTY: {other:?}"),
    };
    tokio::time::timeout(Duration::from_secs(2), async {
        while !pid_file.exists() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    let pid: i32 = fs::read_to_string(pid_file).unwrap().trim().parse().unwrap();
    struct PidCleanup(i32);
    impl Drop for PidCleanup {
        fn drop(&mut self) {
            unsafe {
                libc::kill(self.0, libc::SIGKILL);
            }
        }
    }
    let _cleanup = PidCleanup(pid);
    assert_eq!(
        unsafe { libc::kill(pid, 0) },
        0,
        "detached child must be alive before parent kill"
    );
    manager.kill(&pty_id).unwrap();
    tokio::time::sleep(Duration::from_millis(500)).await;
    let alive = unsafe { libc::kill(pid, 0) == 0 };
    assert!(!alive, "kill() must reap detached setsid descendant PID {pid}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn p0_3_uds_reattach_catchup_never_deadlocks_and_annotation_returns_rev() {
    let sock_dir = tempfile::Builder::new()
        .prefix("nx-p03-")
        .tempdir_in("/tmp")
        .unwrap();
    let data = TempDir::new().unwrap();
    let daemon = nexusd::NexusDaemon::boot(
        nexusd::DaemonConfig::new(data.path(), sock_dir.path()),
        std::sync::Arc::new(nexus_vault::InMemoryKeyProvider::new()),
        None,
    )
    .await
    .unwrap();
    let origin = CallerOrigin::VerifiedHumanSurface;
    let created = daemon
        .sessions()
        .handle_client_request(
            origin,
            std::process::id(),
            "v4-red-setup",
            ClientRequest::CreateSession {
                command_id: CommandId::new(),
                project_id: ProjectId::new(),
                title: "hot-stream catch-up saturation".into(),
                workspace_root: None,
                permission_mode: None,
            },
        )
        .await;
    let s = match created {
        ServerResponse::SessionCreated { summary } => summary,
        other => panic!("session setup failed: {other:?}"),
    };
    // Saturate the 512-slot hot-stream catch-up lane with 600 small TokenDelta chunks (keeps Attached well under 16 MiB).
    let actor = daemon.sessions().get_actor(&s.session_id).unwrap();
    for _ in 0..600 {
        actor.emit_token_delta(0, "t").await.unwrap();
    }

    let server = tokio::spawn(daemon.run());
    let path = sock_dir.path().join("nexusd-ui.sock");
    let mut stream = UnixStream::connect(&path).await.unwrap();
    let mut read_buf = BytesMut::with_capacity(FRAME_HEADER_LEN + 4096);

    send_rpc(
        &mut stream,
        1,
        ClientRequest::Hello {
            protocol_version: nexus_types::PROTOCOL_VERSION,
            client_kind: ClientKind::E2eHarness,
            client_version: "v4-red".into(),
        },
    )
    .await;
    let hello_ack = tokio::time::timeout(
        Duration::from_secs(2),
        read_rpc::<ServerResponse>(&mut stream, &mut read_buf, 1),
    )
    .await
    .expect("UDS hello must not hang");
    assert!(matches!(hello_ack, ServerResponse::HelloAck { .. }));

    // Re-attach from cursor (0,0) and immediately pipeline UpsertAnnotation WITHOUT draining catch-up frames first.
    send_rpc(
        &mut stream,
        2,
        ClientRequest::AttachSession {
            session_id: s.session_id.clone(),
            cursor: nexus_protocol::AttachCursor::default(),
        },
    )
    .await;
    send_rpc(
        &mut stream,
        3,
        ClientRequest::UpsertAnnotation {
            command_id: CommandId::new(),
            session_id: s.session_id.clone(),
            annotation_id: None,
            text: "rev sentinel".into(),
            weight: 1.0,
            pinned: false,
            scope: "session".into(),
        },
    )
    .await;

    let (attached, annotation) = tokio::time::timeout(Duration::from_secs(3), async {
        let mut attached = false;
        loop {
            let frame = read_frame(&mut stream, &mut read_buf).await;
            if frame.tag != FrameTag::ControlRpc {
                continue;
            }
            if frame.channel_id == 2 {
                attached = true;
            }
            if frame.channel_id == 3 {
                let ann: ServerResponse = serde_json::from_slice(&frame.payload).unwrap();
                break (attached, ann);
            }
        }
    })
    .await
    .expect("hot-stream catch-up must not deadlock reader task on subsequent RPC");

    assert!(attached, "AttachSession acknowledgement must be delivered");
    let rev = match annotation {
        ServerResponse::AnnotationUpserted { new_state_rev, .. } => new_state_rev,
        other => panic!("annotation ack must return exact incremented revision: {other:?}"),
    };
    assert!(
        rev > s.state_rev,
        "AnnotationUpserted.new_state_rev ({rev}) must exceed prior rev ({})",
        s.state_rev
    );
    server.abort();
}

async fn send_rpc(stream: &mut UnixStream, channel_id: u32, request: ClientRequest) {
    let payload = serde_json::to_vec(&request).unwrap();
    stream
        .write_all(
            &WireFrame {
                tag: FrameTag::ControlRpc,
                channel_id,
                payload: Bytes::from(payload),
            }
            .encode()
            .unwrap(),
        )
        .await
        .unwrap();
}

async fn read_frame(stream: &mut UnixStream, buf: &mut BytesMut) -> WireFrame {
    loop {
        if let Some(frame) = WireFrame::try_decode(buf).unwrap() {
            return frame;
        }
        let n = stream.read_buf(buf).await.unwrap();
        assert!(n > 0, "UDS closed before expected reply frame");
    }
}

async fn read_rpc<T: serde::de::DeserializeOwned>(
    stream: &mut UnixStream,
    buf: &mut BytesMut,
    channel_id: u32,
) -> T {
    loop {
        let frame = read_frame(stream, buf).await;
        if frame.tag == FrameTag::ControlRpc && frame.channel_id == channel_id {
            return serde_json::from_slice(&frame.payload).unwrap();
        }
    }
}

#[tokio::test]
async fn p0_6_l2_blocks_host_orchestrators_and_compound_shell_ast() {
    use nexus_mcp::builtin::computer_use::rwi_args_hit_self_tamper;
    use nexus_policy::permissions::{
        evaluate_tool_permission, PermissionContext, PermissionVerdict, ToolMutationClass,
    };
    use nexus_types::{PermissionDecision, PermissionRuleId, ToolPermissionRule};

    for target in ["T3 Code", "T3 Code (Beta)"] {
        assert!(
            rwi_args_hit_self_tamper(&serde_json::json!({"application_name": target}), std::process::id()),
            "host orchestrator target must be L2 blocked: {target}"
        );
    }

    // Wildcard prefix matching tool_argument_text ("/bin/sh -c echo *") which V3 wrongly ALLOWS on chained commands.
    let allow_echo = [ToolPermissionRule {
        rule_id: PermissionRuleId::new(),
        tool_pattern: "pty_exec".into(),
        argument_pattern: Some("/bin/sh -c echo *".into()),
        decision: PermissionDecision::Allow,
        scope: "global".into(),
        note: "allow echo prefix".into(),
        created_at_ms: 0,
    }];
    let scope = ["global"];
    let compound = serde_json::json!({"command": ["/bin/sh", "-c", "echo ok && rm -rf /tmp/nexus_ast_test"]});
    let verdict = evaluate_tool_permission(PermissionContext {
        mode: PermissionMode::Ask,
        tool_name: "pty_exec",
        class: ToolMutationClass::ShellExec,
        args: &compound,
        rules: &allow_echo,
        scope_ids: &scope,
        session_grants: None,
    });
    assert!(
        !matches!(verdict, PermissionVerdict::Allow { .. }),
        "compound shell AST must NOT inherit /bin/sh -c echo * allow rule: {verdict:?}"
    );

    let write_args = serde_json::json!({"path": "/tmp/nexus_ast_test"});
    let readonly = evaluate_tool_permission(PermissionContext {
        mode: PermissionMode::PlanReadOnly,
        tool_name: "fs_write",
        class: ToolMutationClass::FileWrite,
        args: &write_args,
        rules: &[],
        scope_ids: &scope,
        session_grants: None,
    });
    assert!(
        matches!(readonly, PermissionVerdict::Deny { .. }),
        "PlanReadOnly must hard-deny writes: {readonly:?}"
    );
}
