//! `nexus-pty-shim`: Lightweight PTY master holder, `1 MiB HeadTailBuffer`, Seatbelt execution runner,
//! and `SCM_RIGHTS` file-descriptor passer enabling zero-downtime `nexusd` hot upgrades.

pub mod buffer;
pub mod scm_rights;
pub mod shim;

pub use buffer::{DEFAULT_HEAD_TAIL_CAPACITY, HeadTailBuffer};
pub use scm_rights::{MAX_PASSED_FDS, recv_fds_with_payload, send_fds_with_payload};
pub use shim::{
    PtySessionManager, PtyShimClient, PtyShimServer, PtySpawnOutcome, PtySpawnSpec,
    PtyStatusSnapshot, SeatbeltSpawnSpec, ShimRpcRequest, ShimRpcResponse,
};

use nexus_policy::PolicyError;
use thiserror::Error;

pub const CRATE_NAME: &str = "nexus-pty-shim";

#[derive(Debug, Error)]
pub enum PtyShimError {
    #[error("PTY session not found: {0}")]
    SessionNotFound(String),

    #[error("PTY backend error: {0}")]
    PtyBackend(String),

    #[error("Seatbelt policy error: {0}")]
    Policy(#[from] PolicyError),

    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("JSON serialization error: {0}")]
    Serde(#[from] serde_json::Error),
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;
    use std::sync::Arc;
    use std::fs;
    use std::io::Read;
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::PermissionsExt;
    use tempfile::TempDir;
    use tokio::net::UnixListener;

    #[test]
    fn head_tail_buffer_caps_at_1mib_and_tracks_exact_omitted_bytes() {
        let mut buf = HeadTailBuffer::with_capacity(1024); // 512B head + 512B tail
        let head_marker = b"HEAD_START_MARKER_0123456789\n";
        buf.push(head_marker);
        // Push 10 KiB of noisy middle output
        buf.push(&vec![b'x'; 10_240]);
        let tail_marker = b"\nTAIL_EXIT_SUMMARY_OK_9876543210";
        buf.push(tail_marker);

        assert_eq!(
            buf.total_bytes_pushed(),
            (head_marker.len() + 10_240 + tail_marker.len()) as u64
        );
        assert_eq!(buf.stored_bytes(), 1024);
        assert_eq!(
            buf.omitted_bytes(),
            buf.total_bytes_pushed() - 1024
        );

        let text = buf.snapshot_lossy_utf8();
        assert!(text.starts_with("HEAD_START_MARKER_0123456789\n"));
        assert!(text.ends_with("TAIL_EXIT_SUMMARY_OK_9876543210"));
        assert!(text.contains("bytes omitted by Nexus 1MiB HeadTailBuffer"));
    }

    #[test]
    fn macos_scm_rights_passes_multiple_fds_across_unix_sockets() {
        let (sock_a, sock_b) = std::os::unix::net::UnixStream::pair().unwrap();
        let tmp = TempDir::new_in("/tmp").unwrap();
        let f1_path = tmp.path().join("fd1.txt");
        let f2_path = tmp.path().join("fd2.txt");
        fs::write(&f1_path, b"alpha_fd_payload").unwrap();
        fs::write(&f2_path, b"omega_fd_payload").unwrap();

        let f1 = fs::File::open(&f1_path).unwrap();
        let f2 = fs::File::open(&f2_path).unwrap();

        send_fds_with_payload(
            sock_a.as_raw_fd(),
            b"HOT_UPGRADE_HANDOFF_V1",
            &[f1.as_raw_fd(), f2.as_raw_fd()],
        )
        .unwrap();
        // Close sender copies BEFORE receiver reads to prove kernel duplicated independent open file descriptions!
        drop(f1);
        drop(f2);

        let (payload, mut fds) = recv_fds_with_payload(sock_b.as_raw_fd(), 256).unwrap();
        assert_eq!(payload, b"HOT_UPGRADE_HANDOFF_V1");
        assert_eq!(fds.len(), 2);

        let mut f2_recv = fs::File::from(fds.pop().unwrap());
        let mut f1_recv = fs::File::from(fds.pop().unwrap());
        let mut s1 = String::new();
        let mut s2 = String::new();
        f1_recv.read_to_string(&mut s1).unwrap();
        f2_recv.read_to_string(&mut s2).unwrap();
        assert_eq!(s1, "alpha_fd_payload");
        assert_eq!(s2, "omega_fd_payload");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn pty_shim_survives_client_reconnect_and_exports_live_master_fd_via_scm_rights() {
        let tmp = TempDir::new_in("/tmp").unwrap();
        let shim_sock = tmp.path().join("pty-shim.sock");
        let listener = UnixListener::bind(&shim_sock).unwrap();
        fs::set_permissions(&shim_sock, fs::Permissions::from_mode(0o600)).unwrap();

        let server = Arc::new(PtyShimServer::new());
        let srv_clone = server.clone();
        let srv_task = tokio::spawn(async move {
            let _ = srv_clone.serve_unix_listener(listener).await;
        });

        let client_before_upgrade = PtyShimClient::new(&shim_sock);
        // Spawn a background command that sleeps briefly then prints completion token
        let spawned = client_before_upgrade
            .call(&ShimRpcRequest::Spawn {
                spec: Box::new(PtySpawnSpec {
                    pty_id: Some("pty_hot_upgrade_test".into()),
                    program: "/bin/sh".into(),
                    args: vec![
                        "-c".into(),
                        "printf 'PHASE1_RUNNING\\n'; sleep 0.25; printf 'PHASE2_SURVIVED_UPGRADE\\n'"
                            .into(),
                    ],
                    cwd: None,
                    env: BTreeMap::new(),
                    rows: 24,
                    cols: 80,
                    yield_time_ms: 40, // Returns while still running!
                    buffer_capacity: Some(65536),
                    seatbelt: None,
                    resource_guard: None,
                }),
            })
            .await
            .unwrap();

        let pty_id = match spawned {
            ShimRpcResponse::Spawned {
                outcome: PtySpawnOutcome::Running { pty_id, child_pid, .. },
            } => {
                assert!(child_pid > 0);
                pty_id
            }
            other => panic!("expected Running PTY outcome, got {other:?}"),
        };

        // Export live PTY master FD via SCM_RIGHTS!
        let exported_fd = tokio::task::spawn_blocking({
            let c = client_before_upgrade.clone();
            let id = pty_id.clone();
            move || c.export_master_fd_blocking(&id)
        })
        .await
        .unwrap()
        .unwrap();
        assert!(exported_fd.as_raw_fd() >= 0);

        // Drop old client (simulating old nexusd shutting down during hot upgrade)
        drop(client_before_upgrade);

        // New nexusd instance connects after job finishes and harvests exact buffered output + exit code 0!
        use std::time::{Duration, Instant};
        let client_after_upgrade = PtyShimClient::new(&shim_sock);
        let deadline = Instant::now() + Duration::from_secs(5);
        let snapshot = loop {
            let polled = client_after_upgrade
                .call(&ShimRpcRequest::Poll {
                    pty_id: pty_id.clone(),
                })
                .await
                .unwrap();
            match polled {
                ShimRpcResponse::Status { snapshot } => {
                    if snapshot.exited || Instant::now() >= deadline {
                        break snapshot;
                    }
                    tokio::time::sleep(Duration::from_millis(50)).await;
                }
                other => panic!("unexpected poll reply: {other:?}"),
            }
        };

        assert!(snapshot.exited, "expected PTY child to exit within 5s");
        assert_eq!(snapshot.exit_code, Some(0));
        let out = String::from_utf8_lossy(&snapshot.output);
        assert!(out.contains("PHASE1_RUNNING"), "missing phase1: {out}");
        assert!(
            out.contains("PHASE2_SURVIVED_UPGRADE"),
            "missing phase2: {out}"
        );

        srv_task.abort();
    }
}
