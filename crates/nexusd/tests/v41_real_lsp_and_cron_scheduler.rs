//! V41 (Track A2): real external LSP subprocess diagnostics + real background cron/interval
//! unattended scheduler. No stubs — this test really spawns a local `pylsp` and really lets the
//! background scheduler auto-fire an `interval:1` task without ever calling `RunScheduledTaskNow`.

mod v3_tdd_common;

use nexus_protocol::{ClientRequest, ServerResponse};
use nexus_tools::{detect_language_server, DiagnosticSeverity, RealStdioLspClient};
use nexus_types::{CallerOrigin, ScheduleTrigger, ScheduledTaskRecord};
use std::time::Duration;
use v3_tdd_common::boot_v3;

/// Returns the `ps` state string (`S`, `R`, `Z`, …) for `pid`, or `None` when the PID is fully
/// reaped (i.e. no live *or* zombie process remains).
fn ps_state(pid: u32) -> Option<String> {
    let out = std::process::Command::new("ps")
        .args(["-p", &pid.to_string(), "-o", "stat="])
        .output()
        .ok()?;
    let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if s.is_empty() { None } else { Some(s) }
}

#[tokio::test]
async fn v41_real_pylsp_diagnostics_and_zero_zombies() {
    let Some(det) = detect_language_server("py") else {
        eprintln!("pylsp/pyright not installed — skipping real LSP subprocess test");
        return;
    };
    let workspace = tempfile::tempdir().unwrap();
    // Deliberately-broken Python: unclosed `(` on both lines is a real syntax error.
    let content = "def broken(:\n    x = (1 +\n";
    std::fs::write(workspace.path().join("broken.py"), content).unwrap();

    let client = RealStdioLspClient::spawn(det, workspace.path().to_path_buf())
        .await
        .expect("failed to spawn real pylsp subprocess");
    let pid = client.pid().expect("live client must expose a PID");

    let diags = client
        .collect_diagnostics("broken.py", content, Duration::from_secs(8))
        .await
        .expect("pylsp must return publishDiagnostics");

    assert!(
        !diags.is_empty(),
        "real pylsp must emit non-empty publishDiagnostics for broken code"
    );
    assert!(
        diags
            .iter()
            .any(|d| matches!(d.severity, DiagnosticSeverity::Error)),
        "broken code must yield at least one Error diagnostic: {diags:?}"
    );
    for d in &diags {
        assert!(
            d.source.starts_with("real_process:"),
            "diagnostic source must label a real process, got {d:?}"
        );
    }

    // Dropping the client must kill + reap the subprocess: zero zombies/orphans.
    drop(client);
    tokio::time::sleep(Duration::from_millis(400)).await;
    let state = ps_state(pid);
    assert!(
        state.is_none(),
        "LSP subprocess pid {pid} must be fully reaped after drop (0 zombies), got state {state:?}"
    );
}

#[tokio::test]
async fn v41_scheduler_auto_fires_interval_task_without_runnow() {
    let h = boot_v3().await;
    let task_id = "v41-auto-fire".to_string();
    let task = ScheduledTaskRecord {
        task_id: task_id.clone(),
        title: "V41 auto fire".into(),
        trigger: ScheduleTrigger::Interval { every_ms: 1000 },
        enabled: true,
    };
    let upserted = h
        .rpc(
            CallerOrigin::VerifiedHumanSurface,
            ClientRequest::UpsertScheduledTask { task },
        )
        .await;
    assert!(
        matches!(upserted, ServerResponse::ScheduledTasks { .. }),
        "scheduler upsert must persist and return records: {upserted:?}"
    );

    // Spawn the REAL background scheduler ticker. We never call `RunScheduledTaskNow`.
    let _guard = h
        .daemon
        .ecosystem()
        .spawn_scheduler_loop(h.daemon.sessions().clone(), h.daemon.memory().clone());

    tokio::time::sleep(Duration::from_secs(3)).await;

    // Read the durable scheduler store to verify `run_count >= 1` and a real session id.
    let store_path = h.data.path().join("v4-scheduled-tasks.json");
    let raw = std::fs::read_to_string(&store_path)
        .expect("scheduler store must exist after an auto-fire");
    let v: serde_json::Value =
        serde_json::from_str(&raw).expect("scheduler store must be valid JSON");
    let run_count = v["runtime"][&task_id]["run_count"].as_u64().unwrap_or(0);
    assert!(
        run_count >= 1,
        "background scheduler must auto-fire ≥1 time without RunScheduledTaskNow, got run_count={run_count}"
    );
    let last_session = v["runtime"][&task_id]["last_run_session_id"]
        .as_str()
        .map(str::to_string)
        .expect("last_run_session_id must be persisted after an auto-fire");
    assert!(
        !last_session.is_empty(),
        "persisted last_run_session_id must be non-empty"
    );

    // The persisted session id must correspond to a real, listed session (not an empty stub).
    let listed = h
        .rpc(CallerOrigin::VerifiedHumanSurface, ClientRequest::ListSessions)
        .await;
    let session_ids: Vec<String> = match listed {
        ServerResponse::SessionList { sessions } => {
            sessions.into_iter().map(|s| s.session_id.to_string()).collect()
        }
        other => panic!("ListSessions failed: {other:?}"),
    };
    assert!(
        session_ids.iter().any(|s| s == &last_session),
        "auto-fired session {last_session} must appear in the real session list"
    );
}
