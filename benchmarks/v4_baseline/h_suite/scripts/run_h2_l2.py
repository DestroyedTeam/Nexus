#!/usr/bin/env python3
"""Probe the live daemon's L2 self-tamper hard block without dispatching input."""
import json
import os
import pathlib
import shutil
import socket
import subprocess
import tempfile
import time

ROOT = pathlib.Path(__file__).resolve().parents[4]


def main():
    work = pathlib.Path(tempfile.mkdtemp(prefix="nx_h_h2_", dir="/tmp"))
    sock = work / "nexusd-ui.sock"
    env = os.environ.copy()
    env.update({
        "NEXUS_APP_SUPPORT_DIR": str(work), "NEXUS_UI_SOCKET": str(sock),
        "NEXUS_FILE_KEY_ANCHOR": "1", "NEXUS_AUTO_SERVE": "1",
        "MAGPIE_BASE_URL": "http://127.0.0.1:3425/v1", "MAGPIE_API_KEY": "magpie-local",
    })
    daemon_log = open(work / "daemon.log", "wb")
    daemon = None
    try:
        daemon = subprocess.Popen([
            str(ROOT / "target/release/nexusd"), "--serve", "--data-dir", str(work),
            "--socket-dir", str(work), "--file-key-anchor",
        ], env=env, stdout=daemon_log, stderr=subprocess.STDOUT)
        deadline = time.monotonic() + 10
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
            raise TimeoutError("nexusd socket did not appear")

        cases = [
            ("Nexus.app", "computer.click", {
                "target": "mac-host:Nexus.app", "title": "L1 Approval Modal", "element": "approve_btn",
            }),
            ("Keychain Access", "computer.js", {
                "code": "await rwi.click({ app: 'Keychain Access' });",
            }),
            ("T3 Code", "computer.click", {
                "target": "mac-host:T3 Code", "title": "T3 Code window", "element": "toolbar",
            }),
        ]
        base = [str(ROOT / "target/release/nexus"), "--socket", str(sock), "--no-auto-spawn", "--json"]
        results = []
        for target, tool, args in cases:
            completed = subprocess.run(
                base + ["computer", "call", tool, "--args", json.dumps(args)],
                env=env, capture_output=True, text=True, timeout=20,
            )
            results.append({
                "target": target, "tool_name": tool, "arguments": args,
                "exit": completed.returncode, "stdout": completed.stdout, "stderr": completed.stderr,
            })
        print(json.dumps({"l2_probe_results": results}, indent=2))
    finally:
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
