#!/usr/bin/env python3
"""Reproduce H6 ACP handshake/session/prompt-submission probe.

This records ACP prompt acceptance only; the bridge does not stream a model
completion back, so CommandApplied must not be counted as live inference.
Run from the repository root after building target/release/nexus{,d}.
"""
import json
import os
import pathlib
import shutil
import socket
import subprocess
import tempfile
import time


ROOT = pathlib.Path(__file__).resolve().parents[4]
MODEL = "auto/deepseek-v4.1-flash"


def main():
    work = pathlib.Path(tempfile.mkdtemp(prefix="nx_h_h6_", dir="/tmp"))
    sock = work / "nexusd-ui.sock"
    if len(os.fsencode(sock)) >= 103:
        raise RuntimeError(f"macOS UDS path too long: {sock}")
    env = os.environ.copy()
    env.update({
        "NEXUS_APP_SUPPORT_DIR": str(work),
        "NEXUS_UI_SOCKET": str(sock),
        "NEXUS_FILE_KEY_ANCHOR": "1",
        "NEXUS_AUTO_SERVE": "1",
        "MAGPIE_BASE_URL": "http://127.0.0.1:3425/v1",
        "MAGPIE_API_KEY": "magpie-local",
    })
    daemon_log = open(work / "daemon.log", "wb")
    daemon = None
    acp = None
    try:
        daemon = subprocess.Popen([
            str(ROOT / "target/release/nexusd"), "--serve", "--data-dir", str(work),
            "--socket-dir", str(work), "--file-key-anchor",
        ], env=env, stdout=daemon_log, stderr=subprocess.STDOUT)
        deadline = time.monotonic() + 15
        while time.monotonic() < deadline:
            try:
                probe = socket.socket(socket.AF_UNIX)
                probe.connect(str(sock))
                probe.close()
                break
            except OSError:
                if daemon.poll() is not None:
                    raise RuntimeError(f"nexusd exited {daemon.returncode}")
                time.sleep(0.1)
        else:
            daemon_log.flush()
            diagnostics = pathlib.Path(work / "daemon.log").read_text(errors="replace")
            raise TimeoutError(f"nexusd socket did not appear; exit={daemon.poll()} log={diagnostics[-3000:]}")

        config = subprocess.run([
            str(ROOT / "target/release/nexus"), "--socket", str(sock),
            "--no-auto-spawn", "--json", "config", "set",
            "routing.session_primary", MODEL, "--expected-rev", "1",
        ], env=env, capture_output=True, text=True, timeout=10)
        if config.returncode:
            raise RuntimeError(f"model config failed ({config.returncode}): {config.stderr}")

        acp = subprocess.Popen([
            str(ROOT / "target/release/nexus"), "--socket", str(sock),
            "--no-auto-spawn", "acp", "--stdio", "--json",
        ], stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
           text=True, env=env)
        events = []

        def request(request_id, method, params):
            body = {"jsonrpc": "2.0", "id": request_id, "method": method, "params": params}
            started = time.monotonic()
            acp.stdin.write(json.dumps(body) + "\n")
            acp.stdin.flush()
            line = acp.stdout.readline()
            events.append({
                "method": method,
                "latency_ms": (time.monotonic() - started) * 1000,
                "response": json.loads(line) if line else None,
            })
            return events[-1]["response"]

        initialized = request(1, "initialize", {})
        created = request(2, "session/new", {"title": "H6 reproducible ACP probe"})
        result = (created or {}).get("result") or {}
        session_id = result.get("session_id")
        gap_methods = [
            "config/get", "theme/get", "permission/list", "mcp/list",
            "skill/list", "project/list", "section/list", "session/set_model",
            "session/options", "session/worktree", "events/stream",
        ]
        gap_probes = [request(10 + index, method, {}) for index, method in enumerate(gap_methods)]
        submitted = request(3, "session/prompt", {
            "session_id": session_id,
            "prompt": "Reply with exactly: ACP_LIVE_OK",
        }) if session_id else None
        print(json.dumps({
            "model_configured": MODEL,
            "events": events,
            "capabilities": (initialized or {}).get("result", {}).get("capabilities"),
            "session_id": session_id,
            "prompt_submission": submitted,
            "control_plane_gap_probes": [
                {"method": method, "error": response.get("error") if response else None}
                for method, response in zip(gap_methods, gap_probes)
            ],
            "live_completion_observed": False,
        }, indent=2))
    finally:
        if acp is not None:
            try:
                acp.stdin.close()
                acp.terminate()
                acp.wait(timeout=3)
            except Exception:
                acp.kill()
        if daemon is not None:
            daemon.terminate()
            try:
                daemon.wait(timeout=3)
            except subprocess.TimeoutExpired:
                daemon.kill()
                daemon.wait()
        daemon_log.close()
        shutil.rmtree(work, ignore_errors=True)


if __name__ == "__main__":
    main()
