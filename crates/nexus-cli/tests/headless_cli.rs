//! Integration tests for Headless JSON streaming (`nexus run --json`) and CLI subcommands.

use nexus_cli::transport::{
    LoopbackUdsServer, TokenDeltaEvent, TokenLane,
};
use nexus_protocol::{
    LoopbackDaemon, SemanticEvent, SemanticEventPayload,
};
use std::io::Write;
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::Duration;

fn short_tmp_dir(prefix: &str) -> tempfile::TempDir {
    tempfile::Builder::new()
        .prefix(prefix)
        .tempdir_in("/tmp")
        .expect("short /tmp dir for macOS UDS SUN_LEN")
}

#[tokio::test]
async fn headless_run_streams_ordered_ndjson_over_uds_and_loopback() {
    let nexus_bin = env!("CARGO_BIN_EXE_nexus");

    // 1. Standalone `--loopback` mode
    let loopback_out = Command::new(nexus_bin)
        .args([
            "--loopback",
            "run",
            "Verify standalone loopback NDJSON stream",
            "--json",
            "--project",
            "/tmp/nexus-demo",
        ])
        .output()
        .expect("spawn nexus --loopback run");
    assert!(
        loopback_out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&loopback_out.stderr)
    );

    let lines: Vec<serde_json::Value> = String::from_utf8_lossy(&loopback_out.stdout)
        .lines()
        .map(|l| serde_json::from_str(l).expect("valid JSONL line"))
        .collect();
    assert!(lines.len() >= 3);
    for (idx, line) in lines.iter().enumerate() {
        assert_eq!(line["seq"].as_u64(), Some((idx + 1) as u64));
    }
    assert_eq!(lines[0]["kind"], "run_started");
    assert!(lines.iter().any(|l| l["kind"] == "user_prompt_committed"));

    // 2. Real UDS mode with TokenDelta + PtyStream + TurnCompleted
    let dir = short_tmp_dir("nx-hd-");
    let sock_path = dir.path().join("ui.sock");
    let daemon = Arc::new(LoopbackDaemon::new());
    let mut daemon_rx = daemon.subscribe();
    let server = Arc::new(LoopbackUdsServer::bind(&sock_path, daemon.clone()).unwrap());
    let server_bg = server.clone();

    tokio::spawn(async move {
        while let Ok(ev) = daemon_rx.recv().await {
            if let SemanticEventPayload::UserPromptCommitted { .. } = ev.payload {
                tokio::time::sleep(Duration::from_millis(15)).await;
                server_bg.broadcast_token_delta(
                    1,
                    &TokenDeltaEvent {
                        session_id: Some(ev.session_id.clone()),
                        stream_seq: 1,
                        lane: TokenLane::Reasoning,
                        delta: "分析 9 字节多路复用分帧...".into(),
                    },
                );
                server_bg.broadcast_token_delta(
                    0,
                    &TokenDeltaEvent {
                        session_id: Some(ev.session_id.clone()),
                        stream_seq: 2,
                        lane: TokenLane::Assistant,
                        delta: "已完成分帧校验。".into(),
                    },
                );
                server_bg.broadcast_pty_bytes(2, &b"\x1b[32mcargo test ok\x1b[0m\r\n"[..]);
                // Emit TurnCompleted via semantic lane so `nexus run` exits immediately
                let done = SemanticEvent {
                    session_id: ev.session_id,
                    ledger_seq: ev.ledger_seq + 1,
                    state_rev: ev.state_rev + 1,
                    payload: SemanticEventPayload::TurnCompleted {
                        summary: "All checks green".into(),
                        usage: None,
                    },
                };
                server_bg.broadcast_semantic_event(0, &done);
                break;
            }
        }
    });

    let sock_clone = sock_path.clone();
    let uds_out = tokio::task::spawn_blocking(move || {
        Command::new(nexus_bin)
            .args([
                "--socket",
                sock_clone.to_str().unwrap(),
                "--no-auto-spawn",
                "run",
                "Run UDS stream test",
                "--json",
                "--idle-timeout-ms",
                "120",
            ])
            .output()
            .expect("spawn nexus uds run")
    })
    .await
    .unwrap();

    assert!(
        uds_out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&uds_out.stderr)
    );
    let uds_events: Vec<serde_json::Value> = String::from_utf8_lossy(&uds_out.stdout)
        .lines()
        .map(|l| serde_json::from_str(l).expect("valid JSON line"))
        .collect();
    assert!(uds_events.iter().any(|e| e["kind"] == "token_delta"));
    assert!(uds_events.iter().any(|e| e["kind"] == "pty_output"));
}

#[tokio::test]
async fn session_subcommands_create_list_fork_and_clean_room_delegate() {
    let nexus_bin = env!("CARGO_BIN_EXE_nexus");
    let dir = short_tmp_dir("nx-ses-");
    let sock_path = dir.path().join("ui.sock");
    let daemon = Arc::new(LoopbackDaemon::new());
    let _server = LoopbackUdsServer::bind(&sock_path, daemon).unwrap();
    let sock_s = sock_path.to_str().unwrap().to_string();

    let run_cmd = |args: Vec<&str>| -> (bool, String, String) {
        let mut full = vec!["--socket", sock_s.as_str(), "--no-auto-spawn", "--json"];
        full.extend(args);
        let out = Command::new(nexus_bin).args(full).output().unwrap();
        (
            out.status.success(),
            String::from_utf8_lossy(&out.stdout).into_owned(),
            String::from_utf8_lossy(&out.stderr).into_owned(),
        )
    };

    let s1 = sock_s.clone();
    let created_json: serde_json::Value = tokio::task::spawn_blocking(move || {
        let out = Command::new(nexus_bin)
            .args([
                "--socket",
                &s1,
                "--no-auto-spawn",
                "--json",
                "session",
                "create",
                "--title",
                "M1 Core Session",
            ])
            .output()
            .unwrap();
        assert!(out.status.success());
        serde_json::from_slice(&out.stdout).unwrap()
    })
    .await
    .unwrap();
    let sid = created_json["session_id"].as_str().unwrap().to_string();

    // List sessions
    let s2 = sock_s.clone();
    let listed: serde_json::Value = tokio::task::spawn_blocking(move || {
        let out = Command::new(nexus_bin)
            .args(["--socket", &s2, "--no-auto-spawn", "--json", "session", "list"])
            .output()
            .unwrap();
        assert!(out.status.success());
        serde_json::from_slice(&out.stdout).unwrap()
    })
    .await
    .unwrap();
    assert_eq!(listed["sessions"].as_array().unwrap().len(), 1);

    // Fork session
    let s3 = sock_s.clone();
    let sid_fork = sid.clone();
    let forked: serde_json::Value = tokio::task::spawn_blocking(move || {
        let out = Command::new(nexus_bin)
            .args([
                "--socket",
                &s3,
                "--no-auto-spawn",
                "--json",
                "session",
                "fork",
                &sid_fork,
                "--at-ledger-seq",
                "1",
            ])
            .output()
            .unwrap();
        assert!(out.status.success());
        serde_json::from_slice(&out.stdout).unwrap()
    })
    .await
    .unwrap();
    assert_eq!(forked["forked_from"], sid);
    assert!(forked["new_session"]["session_id"].as_str().unwrap().starts_with("ses_"));

    // Clean-Room ContextSlice delegate within <= 4000 token cap
    let s4 = sock_s.clone();
    let sid_del = sid.clone();
    let delegated: serde_json::Value = tokio::task::spawn_blocking(move || {
        let out = Command::new(nexus_bin)
            .args([
                "--socket",
                &s4,
                "--no-auto-spawn",
                "--json",
                "session",
                "delegate",
                &sid_del,
                "--objective",
                "Audit CJK wrapping boundaries",
                "--fact",
                "Wide chars occupy 2 cells",
                "--file",
                "crates/nexus-cli/src/tui/text_width.rs:1-60",
                "--max-tokens",
                "2400",
            ])
            .output()
            .unwrap();
        assert!(out.status.success());
        serde_json::from_slice(&out.stdout).unwrap()
    })
    .await
    .unwrap();
    assert_eq!(delegated["status"], "dispatched");
    assert_eq!(
        delegated["subagent_request"]["context_slice"]["file_refs"][0]["start_line"],
        1
    );

    // Over-budget ContextSlice (> 4000 tokens) must be rejected
    let s5 = sock_s.clone();
    let sid_over = sid.clone();
    let over_ok = tokio::task::spawn_blocking(move || {
        let out = Command::new(nexus_bin)
            .args([
                "--socket",
                &s5,
                "--no-auto-spawn",
                "session",
                "delegate",
                &sid_over,
                "--objective",
                "Too big",
                "--max-tokens",
                "8000",
            ])
            .output()
            .unwrap();
        (out.status.success(), String::from_utf8_lossy(&out.stderr).into_owned())
    })
    .await
    .unwrap();
    assert!(!over_ok.0);
    assert!(over_ok.1.contains("ERR_CONTEXT_SLICE_BUDGET_EXCEEDED"));
    let _ = run_cmd;
}

#[test]
fn config_guardrails_redact_secrets_reject_l2_and_forbid_export() {
    let nexus_bin = env!("CARGO_BIN_EXE_nexus");

    // Verify `nexus config --help` has NO secret export / dump subcommand
    let help = Command::new(nexus_bin)
        .args(["config", "--help"])
        .output()
        .unwrap();
    let help_txt = String::from_utf8_lossy(&help.stdout).to_ascii_lowercase();
    assert!(!help_txt.contains("export-secret"));
    assert!(!help_txt.contains("decrypt"));
    assert!(!help_txt.contains("dump-vault"));

    // Explain secret field
    let explain = Command::new(nexus_bin)
        .args([
            "--loopback",
            "--json",
            "config",
            "explain",
            "providers.openai.api_key",
        ])
        .output()
        .unwrap();
    assert!(explain.status.success());
    let exp_v: serde_json::Value = serde_json::from_slice(&explain.stdout).unwrap();
    assert_eq!(exp_v["is_secret"], true);
    assert_eq!(exp_v["risk_level"], "l2_forbidden");

    // Get secret field -> strictly redacted
    let get_sec = Command::new(nexus_bin)
        .args([
            "--loopback",
            "--json",
            "config",
            "get",
            "providers.openai.api_key",
        ])
        .output()
        .unwrap();
    assert!(get_sec.status.success());
    let get_v: serde_json::Value = serde_json::from_slice(&get_sec.stdout).unwrap();
    assert_eq!(get_v["value"], "<redacted:role=secret>");
    assert_eq!(get_v["redacted"], true);

    // Attempt to disable Seatbelt sandbox or bypass via `.vault.dek` / `__meta.x` -> L2 hard intercept!
    for forbidden_key in ["security.seatbelt_sandbox", ".vault.dek", "__meta.rollback_target_rev"] {
        let set_l2 = Command::new(nexus_bin)
            .args([
                "--loopback",
                "--json",
                "config",
                "set",
                forbidden_key,
                "false",
            ])
            .output()
            .unwrap();
        assert!(!set_l2.status.success(), "key {forbidden_key} must fail");
        let err_json: serde_json::Value = serde_json::from_slice(&set_l2.stdout)
            .expect("structured single-line JSON error envelope on --json failure");
        assert_eq!(err_json["ok"], false);
        assert_eq!(err_json["error"]["code"], "ERR_L2_FORBIDDEN_HARD_INTERCEPT");
    }

    // Security check: passing a regular file to `--socket` MUST NOT delete the file!
    let guard_dir = short_tmp_dir("nx-guard-");
    let precious_file = guard_dir.path().join("precious.toml");
    std::fs::write(&precious_file, "important = true\n").unwrap();
    let bad_sock = Command::new(nexus_bin)
        .args([
            "--socket",
            precious_file.to_str().unwrap(),
            "session",
            "list",
        ])
        .output()
        .unwrap();
    assert!(!bad_sock.status.success());
    assert!(
        precious_file.exists(),
        "non-socket file passed to --socket must NEVER be deleted"
    );

    // History & rollback
    let hist = Command::new(nexus_bin)
        .args(["--loopback", "--json", "config", "history"])
        .output()
        .unwrap();
    assert!(hist.status.success());
    let rb = Command::new(nexus_bin)
        .args(["--loopback", "--json", "config", "rollback", "1"])
        .output()
        .unwrap();
    assert!(rb.status.success());
}

#[test]
fn mcp_plugin_doctor_and_acp_stdio_bridge_work_end_to_end() {
    let nexus_bin = env!("CARGO_BIN_EXE_nexus");
    let alias_bin = env!("CARGO_BIN_EXE_nexus-cli");

    // 8 built-in first-party MCP servers (including RWI Native Computer Use)
    let mcp = Command::new(nexus_bin)
        .args(["--loopback", "--json", "mcp", "list"])
        .output()
        .unwrap();
    assert!(mcp.status.success());
    let mcp_v: serde_json::Value = serde_json::from_slice(&mcp.stdout).unwrap();
    let servers = mcp_v["mcp_servers"].as_array().unwrap();
    assert_eq!(servers.len(), 8);
    assert!(servers.iter().any(|s| s["name"] == "nexus-computer-use"));

    // Native Computer Use default-preferred RWI routing
    let cu = Command::new(nexus_bin)
        .args(["--loopback", "--json", "computer", "route", "点击窗口并截图"])
        .output()
        .unwrap();
    assert!(cu.status.success());
    let cu_v: serde_json::Value = serde_json::from_slice(&cu.stdout).unwrap();
    assert_eq!(cu_v["computer_use_required"], true);
    assert_eq!(cu_v["preferred_substrate"], "rwi");
    assert_eq!(cu_v["server_id"], "nexus-computer-use");

    // Honest empty PluginCatalog reporting (zero fake catalog_plugins() injection!)
    let plug_list = Command::new(alias_bin)
        .args(["--loopback", "--json", "plugin", "list"])
        .output()
        .unwrap();
    assert!(plug_list.status.success());
    let plug_list_v: serde_json::Value = serde_json::from_slice(&plug_list.stdout).unwrap();
    assert_eq!(plug_list_v["installed_count"], 0);
    assert_eq!(plug_list_v["plugins"].as_array().unwrap().len(), 0);

    let plug_human = Command::new(alias_bin)
        .args(["--loopback", "plugin", "list"])
        .output()
        .unwrap();
    assert!(plug_human.status.success());
    assert!(String::from_utf8_lossy(&plug_human.stdout).contains("0 installed plugins"));

    // nucleo fuzzy plugin ranking unit check on catalog descriptors
    let ranked = nexus_cli::commands::ecosystem::fuzzy_rank_plugins(
        &nexus_cli::commands::ecosystem::catalog_plugins(),
        "sqlite",
    );
    assert_eq!(ranked[0].1.id, "mcp-registry/sqlite-readonly");

    // Bilingual `nexus config explain` outputs both `中文说明:` and `English:`
    let explain_human = Command::new(nexus_bin)
        .args(["--loopback", "config", "explain", "ui.language"])
        .output()
        .unwrap();
    assert!(explain_human.status.success());
    let explain_txt = String::from_utf8_lossy(&explain_human.stdout);
    assert!(explain_txt.contains("中文说明:"));
    assert!(explain_txt.contains("English:"));

    // Status subcommand (`nexus status --json`)
    let st_out = Command::new(nexus_bin)
        .args(["--loopback", "--json", "status"])
        .output()
        .unwrap();
    assert!(st_out.status.success());
    let st_v: serde_json::Value = serde_json::from_slice(&st_out.stdout).unwrap();
    assert_eq!(st_v["ok"], true);
    assert_eq!(st_v["tui_default_surface"], "primary_screen_inline");

    // Doctor report
    let doc = Command::new(nexus_bin)
        .args(["--loopback", "--json", "doctor"])
        .output()
        .unwrap();
    assert!(doc.status.success());
    let doc_v: serde_json::Value = serde_json::from_slice(&doc.stdout).unwrap();
    assert_eq!(doc_v["healthy"], true);
    assert_eq!(doc_v["zero_local_plaintext_secrets"], true);

    // ACP JSON-RPC 2.0 stdio bridge
    let mut child = Command::new(nexus_bin)
        .args(["--loopback", "acp"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    {
        let stdin = child.stdin.as_mut().unwrap();
        writeln!(
            stdin,
            r#"{{"jsonrpc":"2.0","id":1,"method":"initialize","params":{{}}}}"#
        )
        .unwrap();
        writeln!(
            stdin,
            r#"{{"jsonrpc":"2.0","id":2,"method":"session/new","params":{{"title":"Zed ACP"}}}}"#
        )
        .unwrap();
        writeln!(
            stdin,
            r#"{{"jsonrpc":"2.0","id":3,"method":"shutdown","params":{{}}}}"#
        )
        .unwrap();
    }
    let acp_out = child.wait_with_output().unwrap();
    assert!(acp_out.status.success());
    let rpc_lines: Vec<serde_json::Value> = String::from_utf8_lossy(&acp_out.stdout)
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(rpc_lines.len(), 3);
    assert_eq!(
        rpc_lines[0]["result"]["agentInfo"]["name"],
        "nexus-acp-bridge"
    );
    assert!(rpc_lines[1]["result"]["session_id"]
        .as_str()
        .unwrap()
        .starts_with("ses_"));
}
