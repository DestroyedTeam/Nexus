use nexus_pty_shim::{PtySessionManager, PtySpawnOutcome, PtySpawnSpec};
use nexus_types::{ResourceGuardConfig, ResourcePressureLevel};
use std::{
    collections::BTreeMap,
    process::Command,
    time::{Duration, Instant},
};

fn ps_rows() -> Vec<(u32, u64, String)> {
    let out = Command::new("ps")
        .args(["-axo", "pid=,rss=,args="])
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|l| {
            let mut p = l.split_whitespace();
            let pid = p.next()?.parse().ok()?;
            let rss = p.next()?.parse().ok()?;
            let args = p.collect::<Vec<_>>().join(" ");
            Some((pid, rss, args))
        })
        .collect()
}

fn marker_pids(marker: &str) -> Vec<(u32, u64, String)> {
    ps_rows()
        .into_iter()
        .filter(|x| x.2.contains(marker))
        .collect()
}

fn kill_pids(pids: &[u32]) {
    for p in pids {
        unsafe {
            libc::kill(*p as i32, libc::SIGKILL);
        }
    }
}

fn lsof_count(pid: u32) -> usize {
    Command::new("lsof")
        .args(["-nP", "-p", &pid.to_string()])
        .output()
        .map(|o| {
            String::from_utf8_lossy(&o.stdout)
                .lines()
                .skip(1)
                .count()
        })
        .unwrap_or(0)
}

fn spawn_spec(
    id: &str,
    program: &str,
    args: Vec<String>,
    yield_ms: u64,
    guard: Option<ResourceGuardConfig>,
) -> PtySpawnSpec {
    PtySpawnSpec {
        pty_id: Some(id.into()),
        program: program.into(),
        args,
        cwd: None,
        env: BTreeMap::new(),
        rows: 24,
        cols: 80,
        yield_time_ms: yield_ms,
        buffer_capacity: Some(65536),
        seatbelt: None,
        resource_guard: guard,
    }
}

fn child_pid(out: PtySpawnOutcome) -> u32 {
    match out {
        PtySpawnOutcome::Running { child_pid, .. }
        | PtySpawnOutcome::ExitedInline { child_pid, .. } => child_pid,
    }
}

#[tokio::main(flavor = "multi_thread", worker_threads = 4)]
async fn main() {
    let mut result = serde_json::Map::new();

    // P1 V4: Exact same 450 MiB linear allocator child as V3 baseline, NOW guarded by V4
    // native macOS libproc 250ms ResourceGuardConfig (256 MiB tree RSS cap -> autonomous Warning60 -> Paused80 -> Killed95).
    let p1mark = format!("NEXUS_V4_P1_ALLOC_{}", std::process::id());
    let child = format!(
        "import os,time; a=[]; cap=450*1024*1024; step=40*1024*1024; mark='{}';\nwhile sum(map(len,a))<cap:\n x=bytearray(min(step,cap-sum(map(len,a))));\n for i in range(0,len(x),4096): x[i]=1\n a.append(x); time.sleep(.15)\ntime.sleep(20) # {}",
        p1mark, p1mark
    );
    let parent = format!(
        "import os,subprocess,sys,time; child={:?}; mark={:?}; p=subprocess.Popen([sys.executable,'-c',child,mark]); print('CHILD_PID='+str(p.pid),flush=True); time.sleep(20)",
        child, p1mark
    );
    let p1_cap_mib: u64 = 256;
    let guard = ResourceGuardConfig {
        max_tree_rss_bytes: p1_cap_mib * 1024 * 1024,
        sample_interval_ms: 150,
        max_open_fds: 256,
        max_child_procs: 32,
        reap_detached_sessions: true,
    };
    let mgr = PtySessionManager::new();
    let p1start = Instant::now();
    let spawned = mgr
        .spawn(spawn_spec(
            "v4_p1_allocator",
            "/usr/bin/python3",
            vec!["-c".into(), parent],
            100,
            Some(guard),
        ))
        .await;
    let (rootpid, spawn_err) = match spawned {
        Ok(o) => (child_pid(o), None),
        Err(e) => (0, Some(e.to_string())),
    };
    let mut p1peak_kib = 0u64;
    let mut samples = 0usize;
    let mut autonomous_kill_s: Option<f64> = None;
    if rootpid > 0 {
        let deadline = p1start + Duration::from_secs(6);
        while Instant::now() < deadline {
            let tree = marker_pids(&p1mark);
            let rss_kib: u64 = tree.iter().map(|x| x.1).sum();
            p1peak_kib = p1peak_kib.max(rss_kib);
            samples += 1;
            let events = mgr.resource_events("v4_p1_allocator");
            if events
                .iter()
                .any(|e| matches!(e.level, ResourcePressureLevel::Killed95))
            {
                autonomous_kill_s = Some(p1start.elapsed().as_secs_f64());
                break;
            }
            if rss_kib > 500 * 1024 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(80)).await;
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
        let events = mgr.resource_events("v4_p1_allocator");
        let survivors_after_autonomous = marker_pids(&p1mark);
        if !survivors_after_autonomous.is_empty() {
            let _ = mgr.kill("v4_p1_allocator");
            kill_pids(
                &survivors_after_autonomous
                    .iter()
                    .map(|x| x.0)
                    .collect::<Vec<_>>(),
            );
            tokio::time::sleep(Duration::from_millis(150)).await;
        }
        let levels: Vec<String> = events.iter().map(|e| format!("{:?}", e.level)).collect();
        let killed_autonomous = events
            .iter()
            .any(|e| matches!(e.level, ResourcePressureLevel::Killed95));
        let peak_watchdog_mib = events
            .iter()
            .map(|e| e.tree_rss_bytes as f64 / (1024.0 * 1024.0))
            .fold(0.0f64, f64::max);
        result.insert(
            "P1_V4".into(),
            serde_json::json!({
                "status": if killed_autonomous && survivors_after_autonomous.is_empty() { "PASS" } else { "FAIL" },
                "spawn_error": spawn_err,
                "pid": rootpid,
                "configured_cap_mib": p1_cap_mib,
                "allocator_target_mib": 450,
                "sample_count": samples,
                "peak_ps_rss_mib": (p1peak_kib as f64 / 1024.0 * 100.0).round() / 100.0,
                "peak_watchdog_phys_footprint_mib": (peak_watchdog_mib * 100.0).round() / 100.0,
                "autonomous_kill_triggered": killed_autonomous,
                "autonomous_kill_elapsed_s": autonomous_kill_s.map(|v| (v * 1000.0).round() / 1000.0),
                "pressure_event_count": events.len(),
                "pressure_levels": levels,
                "pressure_events": events,
                "survivors_after_autonomous_kill": survivors_after_autonomous.len(),
                "survivors_after_cleanup": marker_pids(&p1mark).len()
            }),
        );
    } else {
        result.insert(
            "P1_V4".into(),
            serde_json::json!({"status": "SPAWN_ERROR", "spawn_error": spawn_err}),
        );
    }

    // P3 V4: 20 PTY cycles with ResourceGuardConfig enabled -> prove zero FD leak regression!
    let selfpid = std::process::id();
    let fd_base = lsof_count(selfpid);
    let mut fd_peak = fd_base;
    let mut pty_errors = Vec::new();
    let p3_guard = ResourceGuardConfig {
        max_tree_rss_bytes: 512 * 1024 * 1024,
        sample_interval_ms: 250,
        max_open_fds: 256,
        max_child_procs: 32,
        reap_detached_sessions: true,
    };
    for i in 0..20 {
        let one = PtySessionManager::new();
        let id = format!("v4_p3_{i}");
        match one
            .spawn(spawn_spec(
                &id,
                "/bin/sh",
                vec!["-c".into(), "read x; printf 'P3_ECHO:%s\\n' \"$x\"".into()],
                10,
                Some(p3_guard.clone()),
            ))
            .await
        {
            Ok(_) => {
                if let Err(e) = one.write_stdin(&id, b"probe\n") {
                    pty_errors.push(e.to_string());
                }
                tokio::time::sleep(Duration::from_millis(30)).await;
                if one
                    .poll(&id)
                    .map(|s| !String::from_utf8_lossy(&s.output).contains("P3_ECHO:probe"))
                    .unwrap_or(true)
                {
                    pty_errors.push(format!("cycle {i}: echo absent"));
                }
                let _ = one.kill(&id);
                tokio::time::sleep(Duration::from_millis(30)).await;
            }
            Err(e) => pty_errors.push(format!("cycle {i}: {e}")),
        }
        fd_peak = fd_peak.max(lsof_count(selfpid));
    }
    tokio::time::sleep(Duration::from_secs(1)).await;
    let fd_post = lsof_count(selfpid);
    result.insert(
        "P3_PTY_V4".into(),
        serde_json::json!({
            "status": if pty_errors.is_empty() && (fd_post as i64 - fd_base as i64).abs() <= 2 { "PASS" } else { "FAIL" },
            "pid": selfpid,
            "cycles": 20,
            "fd_baseline": fd_base,
            "fd_peak": fd_peak,
            "fd_post_settle": fd_post,
            "fd_delta": fd_post as i64 - fd_base as i64,
            "errors": pty_errors
        }),
    );

    // P4 V4: Exact same 11-process 3-level tree + setsid() detached escapee as V3 baseline!
    let p4mark = format!("NEXUS_V4_P4_TAG_{}", std::process::id());
    let branch = format!(
        "import subprocess,sys,time; tag={:?}; leaf=\"import time,sys; time.sleep(60) # \"+tag; [subprocess.Popen([sys.executable,'-c',leaf,tag]) for _ in range(2)]; time.sleep(60)",
        p4mark
    );
    let detached = format!("import time,sys; time.sleep(60) # {}", p4mark);
    let tree = format!(
        "import subprocess,sys,time; tag={:?}; branch={:?}; det={:?}; [subprocess.Popen([sys.executable,'-c',branch,tag]) for _ in range(3)]; subprocess.Popen([sys.executable,'-c',det,tag],start_new_session=True); time.sleep(60)",
        p4mark, branch, detached
    );
    let p4mgr = PtySessionManager::new();
    let p4_guard = ResourceGuardConfig {
        max_tree_rss_bytes: 1024 * 1024 * 1024,
        sample_interval_ms: 250,
        max_open_fds: 512,
        max_child_procs: 64,
        reap_detached_sessions: true,
    };
    let p4_spawn = p4mgr
        .spawn(spawn_spec(
            "v4_p4_tree",
            "/usr/bin/python3",
            vec!["-c".into(), tree],
            250,
            Some(p4_guard),
        ))
        .await;
    let p4pid = match p4_spawn {
        Ok(o) => child_pid(o),
        Err(_) => 0,
    };
    tokio::time::sleep(Duration::from_millis(450)).await;
    let p4_before = marker_pids(&p4mark);
    let p4_kill_ok = p4mgr.kill("v4_p4_tree").is_ok();
    tokio::time::sleep(Duration::from_secs(1)).await;
    let p4_after = marker_pids(&p4mark);
    let p4_cleaned: Vec<u32> = p4_after.iter().map(|x| x.0).collect();
    if !p4_cleaned.is_empty() {
        kill_pids(&p4_cleaned);
        tokio::time::sleep(Duration::from_millis(150)).await;
    }
    result.insert(
        "P4_V4".into(),
        serde_json::json!({
            "status": if p4_kill_ok && p4_before.len() >= 10 && p4_after.is_empty() { "PASS" } else { "FAIL" },
            "spawned_tagged_processes": p4_before.len(),
            "pty_root_pid": p4pid,
            "kill_rpc_succeeded": p4_kill_ok,
            "survivors_after_1s": p4_after.iter().map(|x| x.0).collect::<Vec<_>>(),
            "orphans_leaked_by_v4": p4_after.len(),
            "detached_escapee_survived": !p4_after.is_empty(),
            "orphans_after_cleanup": marker_pids(&p4mark).len()
        }),
    );

    println!(
        "{}",
        serde_json::to_string_pretty(&serde_json::Value::Object(result)).unwrap()
    );
}
