//! W1 Regression & Soak Tests:
//! 1. 1,000 short PTY spawns with zero `/dev/ptmx` FD growth and zero retained `sessions`.
//! 2. Idempotent `kill` after exit, double `kill`, and unknown `pty_id` kill.
//! 3. `PtyShimServer::drop` terminates all live child process trees cleanly.

use nexus_pty_shim::{PtySessionManager, PtyShimServer, PtySpawnOutcome, PtySpawnSpec};
use std::collections::BTreeMap;
use std::time::Duration;

fn count_open_fds() -> usize {
    #[cfg(target_os = "macos")]
    let dir = "/dev/fd";
    #[cfg(not(target_os = "macos"))]
    let dir = "/proc/self/fd";
    std::fs::read_dir(dir)
        .map(|it| it.count())
        .unwrap_or(0)
}

fn true_spec(id: Option<String>, yield_time_ms: u64) -> PtySpawnSpec {
    PtySpawnSpec {
        pty_id: id,
        program: "/usr/bin/true".to_string(),
        args: Vec::new(),
        cwd: None,
        env: BTreeMap::new(),
        rows: 24,
        cols: 80,
        yield_time_ms,
        buffer_capacity: Some(4096),
        seatbelt: None,
        resource_guard: None,
    }
}

#[tokio::test]
async fn w1_pty_1000_short_spawns_zero_fd_leak() {
    let mgr = PtySessionManager::new();
    // Warm up one spawn so any lazy OS/Tokio runtime FDs are already initialized.
    let _ = mgr.spawn(true_spec(None, 2000)).await.unwrap();
    tokio::time::sleep(Duration::from_millis(50)).await;
    let baseline_fds = count_open_fds();

    for i in 0..1000usize {
        let outcome = mgr
            .spawn(true_spec(Some(format!("soak_{i}")), 2000))
            .await
            .unwrap_or_else(|e| panic!("spawn #{i} failed (FD leak?): {e}"));
        match outcome {
            PtySpawnOutcome::ExitedInline { exit_code, .. } => {
                assert_eq!(exit_code, 0);
            }
            PtySpawnOutcome::Running { pty_id, .. } => {
                // Rare scheduler delay: wait briefly and reap.
                tokio::time::sleep(Duration::from_millis(20)).await;
                let _ = mgr.kill(&pty_id);
            }
        }
    }

    // Give background reader threads a brief moment to drop their cloned read FDs.
    tokio::time::sleep(Duration::from_millis(100)).await;
    mgr.reap_exited();
    let final_fds = count_open_fds();

    assert_eq!(
        mgr.active_session_count(),
        0,
        "all 1,000 exited PTYs must be evicted from active sessions map"
    );
    assert!(
        final_fds <= baseline_fds + 8,
        "FD leak detected after 1,000 PTY spawns: baseline={baseline_fds}, final={final_fds}"
    );
}

#[tokio::test]
async fn w1_pty_kill_is_idempotent_after_exit_and_double_kill() {
    let mgr = PtySessionManager::new();
    let outcome = mgr
        .spawn(true_spec(Some("idempotent_exited".into()), 2000))
        .await
        .unwrap();
    assert!(matches!(outcome, PtySpawnOutcome::ExitedInline { exit_code: 0, .. }));

    // Killing an already-exited PTY must succeed idempotently (no ESRCH / SessionNotFound).
    mgr.kill("idempotent_exited").unwrap();
    mgr.kill("idempotent_exited").unwrap();
    // Killing an unknown PTY ID must also be idempotent.
    mgr.kill("never_existed_pty").unwrap();

    // Spawn a sleeping process, kill it twice, verify clean eviction and zero active sessions.
    let running = mgr
        .spawn(PtySpawnSpec {
            pty_id: Some("idempotent_running".into()),
            program: "/bin/sleep".to_string(),
            args: vec!["30".to_string()],
            cwd: None,
            env: BTreeMap::new(),
            rows: 24,
            cols: 80,
            yield_time_ms: 50,
            buffer_capacity: Some(4096),
            seatbelt: None,
            resource_guard: None,
        })
        .await
        .unwrap();
    let child_pid = match running {
        PtySpawnOutcome::Running { child_pid, .. } => child_pid,
        other => panic!("expected Running, got {other:?}"),
    };
    mgr.kill("idempotent_running").unwrap();
    mgr.kill("idempotent_running").unwrap();
    assert_eq!(mgr.active_session_count(), 0);

    tokio::time::sleep(Duration::from_millis(150)).await;
    let alive = unsafe { libc::kill(child_pid as i32, 0) == 0 };
    assert!(!alive, "killed child PID {child_pid} must not survive");
}

#[tokio::test]
async fn w1_pty_shim_server_drop_kills_child_trees() {
    let server = PtyShimServer::new();
    let running = server
        .manager()
        .spawn(PtySpawnSpec {
            pty_id: Some("drop_cleanup_pty".into()),
            program: "/bin/sleep".to_string(),
            args: vec!["60".to_string()],
            cwd: None,
            env: BTreeMap::new(),
            rows: 24,
            cols: 80,
            yield_time_ms: 50,
            buffer_capacity: Some(4096),
            seatbelt: None,
            resource_guard: None,
        })
        .await
        .unwrap();
    let child_pid = match running {
        PtySpawnOutcome::Running { child_pid, .. } => child_pid,
        other => panic!("expected Running, got {other:?}"),
    };
    assert!(unsafe { libc::kill(child_pid as i32, 0) == 0 });
    drop(server);

    tokio::time::sleep(Duration::from_millis(200)).await;
    let still_alive = unsafe { libc::kill(child_pid as i32, 0) == 0 };
    assert!(
        !still_alive,
        "PtyShimServer::drop must kill active child PID {child_pid}"
    );
}
