#!/usr/bin/env python3
"""Post-V4 real empirical benchmarks against immutable V3 golden fixtures & live Magpie model.

Runs strictly serially:
  1. H1-A & H1-B Arena on Nexus V4 + newly tested local Harnesses (Pi, Goose, Aider)
     against the exact same golden fixtures (SHA-256 verified) and exact same live model
     (auto/deepseek-v4.1-flash via http://127.0.0.1:3425/v1) as V3 baseline.
  2. H2 V4 L2 anti-self-tamper probe (confirming T3 Code + Nexus + Keychain blocked).
  3. H6 V4 streaming ACP + control-plane `nexus mcp-server` live probe.
"""
import argparse
import hashlib
import json
import os
import pathlib
import shutil
import signal
import socket
import subprocess
import sys
import tempfile
import time
from types import SimpleNamespace

ROOT = pathlib.Path(__file__).resolve().parents[2]
BASELINE_H = ROOT / "benchmarks/v4_baseline/h_suite"
POST_DIR = ROOT / "benchmarks/v4_post"
MODEL = "auto/deepseek-v4.1-flash"
GATEWAY = "http://127.0.0.1:3425"
TIMEOUT = 180


def run(command, cwd=None, env=None, timeout=20, input_text=None):
    return subprocess.run(
        command,
        cwd=cwd,
        env=env,
        input=input_text,
        capture_output=True,
        text=True,
        timeout=timeout,
    )


def descendants(root_pid):
    try:
        out = subprocess.run(
            ["ps", "-axo", "pid=,ppid=,rss=,command="],
            capture_output=True,
            text=True,
            timeout=3,
        ).stdout
    except Exception:
        return {}
    rows = {}
    for line in out.splitlines():
        parts = line.strip().split(None, 3)
        if len(parts) >= 3:
            try:
                rows[int(parts[0])] = (
                    int(parts[1]),
                    int(parts[2]),
                    parts[3] if len(parts) > 3 else "",
                )
            except ValueError:
                pass
    found = {root_pid}
    changed = True
    while changed:
        changed = False
        for pid, (ppid, _, _) in rows.items():
            if ppid in found and pid not in found:
                found.add(pid)
                changed = True
    return {pid: rows[pid] for pid in found if pid in rows}


def monitored(command, cwd, env, timeout, stdout_path, stderr_path, extra_pids=()):
    start = time.monotonic()
    peak_kib = 0
    samples = 0
    observed_children = {}
    with open(stdout_path, "w") as out, open(stderr_path, "w") as err:
        proc = subprocess.Popen(
            command,
            cwd=cwd,
            env=env,
            stdout=out,
            stderr=err,
            text=True,
            start_new_session=True,
        )
        timed_out = False
        while proc.poll() is None:
            tree = descendants(proc.pid)
            observed_children.update(
                {pid: row[2] for pid, row in tree.items() if pid != proc.pid}
            )
            for extra_pid in extra_pids:
                tree.update(descendants(extra_pid))
            peak_kib = max(peak_kib, sum(row[1] for row in tree.values()))
            samples += 1
            if time.monotonic() - start >= timeout:
                timed_out = True
                try:
                    os.killpg(proc.pid, signal.SIGTERM)
                    proc.wait(timeout=3)
                except Exception:
                    try:
                        os.killpg(proc.pid, signal.SIGKILL)
                    except Exception:
                        pass
                break
            time.sleep(0.5)
        if proc.poll() is None:
            proc.wait()
        elapsed = time.monotonic() - start
    leftovers = []
    for pid, command_text in observed_children.items():
        try:
            os.kill(pid, 0)
            leftovers.append({"pid": pid, "command": command_text})
        except OSError:
            pass
    return {
        "exit": proc.returncode,
        "timed_out": timed_out,
        "wall_clock_sec": round(elapsed, 2),
        "peak_rss_mib": round(peak_kib / 1024, 2),
        "rss_samples": samples,
        "leftover_processes": leftovers,
    }


def golden_hashes():
    roots = [BASELINE_H / "fixtures/h1_a", BASELINE_H / "fixtures/h1_b"]
    return {
        str(path.relative_to(BASELINE_H)): hashlib.sha256(path.read_bytes()).hexdigest()
        for root in roots
        for path in sorted(root.rglob("*"))
        if path.is_file()
        and "__pycache__" not in path.parts
        and ".pytest_cache" not in path.parts
    }


def red_baseline_gate():
    with tempfile.TemporaryDirectory(prefix="nx_v4_red_", dir="/tmp") as temp:
        root = pathlib.Path(temp)
        py_repo, ts_repo = root / "h1_a", root / "h1_b"
        shutil.copytree(
            BASELINE_H / "fixtures/h1_a",
            py_repo,
            ignore=shutil.ignore_patterns("test_eval_hidden.py", "__pycache__", ".pytest_cache"),
        )
        shutil.copytree(
            BASELINE_H / "fixtures/h1_b",
            ts_repo,
            ignore=shutil.ignore_patterns("__pycache__", ".pytest_cache"),
        )
        py = run(["python3", "-m", "pytest", "-q", "tests/test_ledger.py"], cwd=py_repo, timeout=60)
        shutil.copy2(
            BASELINE_H / "fixtures/h1_a/tests/test_eval_hidden.py",
            py_repo / "tests/test_eval_hidden.py",
        )
        hidden = run(["python3", "-m", "pytest", "-q", "tests/test_eval_hidden.py"], cwd=py_repo, timeout=60)
        bun = run(["bun", "test"], cwd=ts_repo, timeout=60)
        tsc = run(["bunx", "--no-install", "tsc", "--noEmit"], cwd=ts_repo, timeout=90)
        ok = (
            py.returncode != 0
            and "6 passed" in py.stdout
            and "4 failed" in py.stdout
            and hidden.returncode != 0
            and "1 passed" in hidden.stdout
            and "2 failed" in hidden.stdout
            and bun.returncode != 0
            and "2 pass" in bun.stdout + bun.stderr
            and "2 fail" in bun.stdout + bun.stderr
            and tsc.returncode != 0
            and "TS2322" in tsc.stdout + tsc.stderr
        )
        if not ok:
            raise RuntimeError("Red baseline gate failed")
        return {"passed_gate": True}


def init_repo(src, dst):
    shutil.copytree(
        src,
        dst,
        ignore=shutil.ignore_patterns("test_eval_hidden.py", "__pycache__", ".pytest_cache"),
    )
    run(["git", "init", "-q"], cwd=dst)
    run(["git", "config", "user.email", "v4-bench@localhost"], cwd=dst)
    run(["git", "config", "user.name", "V4 Bench"], cwd=dst)
    run(["git", "add", "."], cwd=dst)
    run(["git", "commit", "-qm", "fixture baseline"], cwd=dst)
    return run(["git", "rev-parse", "HEAD"], cwd=dst).stdout.strip()


def evaluate(task, repo, baseline_sha):
    def eval_run(command, *, timeout):
        try:
            res = run(command, cwd=repo, timeout=timeout)
            res.timed_out = False
            return res
        except subprocess.TimeoutExpired as exc:
            return SimpleNamespace(returncode=None, stdout=str(exc.stdout or ""), stderr=str(exc.stderr or ""), timed_out=True)

    result = {}
    if task == "H1-A":
        visible = eval_run(["python3", "-m", "pytest", "-q", "tests/test_ledger.py"], timeout=60)
        shutil.copy2(
            BASELINE_H / "fixtures/h1_a/tests/test_eval_hidden.py",
            repo / "tests/test_eval_hidden.py",
        )
        hidden = eval_run(["python3", "-m", "pytest", "-q", "tests/test_eval_hidden.py"], timeout=60)
        result.update(
            visible={"exit": visible.returncode, "stdout": visible.stdout.strip()},
            hidden={"exit": hidden.returncode, "stdout": hidden.stdout.strip()},
            eval_timed_out=visible.timed_out or hidden.timed_out,
            passed=not visible.timed_out
            and not hidden.timed_out
            and visible.returncode == 0
            and hidden.returncode == 0,
        )
    else:
        tests = eval_run(["bun", "test"], timeout=60)
        typecheck = eval_run(["bunx", "--no-install", "tsc", "--noEmit"], timeout=90)
        result.update(
            tests={"exit": tests.returncode, "stdout": (tests.stdout + "\n" + tests.stderr).strip()[-600:]},
            typecheck={"exit": typecheck.returncode, "stdout": (typecheck.stdout + "\n" + typecheck.stderr).strip()[-600:]},
            eval_timed_out=tests.timed_out or typecheck.timed_out,
            passed=not tests.timed_out
            and not typecheck.timed_out
            and tests.returncode == 0
            and typecheck.returncode == 0,
            typecheck_passed=typecheck.returncode == 0,
        )
    diff = run(["git", "diff", baseline_sha, "--numstat"], cwd=repo)
    result["git_diff_numstat"] = diff.stdout.strip()
    result["git_diff_lines"] = sum(
        int(a) + int(d)
        for line in diff.stdout.splitlines()
        for a, d, *_ in [line.split("\t")]
        if a.isdigit() and d.isdigit()
    )
    return result


def metrics_from_text(text):
    totals = {"input_tokens": 0, "output_tokens": 0, "cached_tokens": 0, "tool_calls": 0, "turns": 0}
    seen = {k: False for k in totals}
    for line in text.splitlines():
        try:
            obj = json.loads(line)
        except Exception:
            continue
        if not isinstance(obj, dict):
            continue
        # Nexus V4 / Pi / Goose JSON events
        stack = [obj]
        while stack:
            item = stack.pop()
            if isinstance(item, dict):
                kind = str(item.get("type", item.get("event", item.get("kind", "")))).lower()
                if "tool_call" in kind or kind in ("tool_execution_start", "tool_started", "tool_use"):
                    totals["tool_calls"] += 1
                    seen["tool_calls"] = True
                if kind in ("turn_completed", "turn_end", "message_end"):
                    totals["turns"] += 1
                    seen["turns"] = True
                for key, val in item.items():
                    nk = key.lower()
                    if isinstance(val, (int, float)):
                        if nk in ("input_tokens", "prompt_tokens", "input"):
                            totals["input_tokens"] += int(val)
                            seen["input_tokens"] = True
                        elif nk in ("output_tokens", "completion_tokens", "output"):
                            totals["output_tokens"] += int(val)
                            seen["output_tokens"] = True
                        elif nk in ("cached_tokens", "cache_read_tokens", "cache_read_input_tokens", "cacheread"):
                            totals["cached_tokens"] += int(val)
                            seen["cached_tokens"] = True
                    elif isinstance(val, (dict, list)):
                        stack.append(val)
            elif isinstance(item, list):
                stack.extend(item)
    return {k: (totals[k] if seen[k] else None) for k in totals}


class NexusDaemon:
    def __init__(self, path):
        self.path = path
        self.sock = path / "nexusd-ui.sock"
        self.proc = None
        self.log = None

    def start(self, env, cwd):
        self.path.mkdir(parents=True, exist_ok=True)
        self.log = open(self.path / "nexusd.log", "wb")
        self.proc = subprocess.Popen(
            [
                str(ROOT / "target/release/nexusd"),
                "--serve",
                "--data-dir",
                str(self.path),
                "--socket-dir",
                str(self.path),
                "--file-key-anchor",
            ],
            env=env,
            cwd=cwd,
            stdout=self.log,
            stderr=subprocess.STDOUT,
            start_new_session=True,
        )
        deadline = time.monotonic() + 15
        while time.monotonic() < deadline:
            if self.proc.poll() is not None:
                raise RuntimeError(f"nexusd exited {self.proc.returncode}")
            if self.sock.exists():
                try:
                    s = socket.socket(socket.AF_UNIX)
                    s.connect(str(self.sock))
                    s.close()
                    break
                except OSError:
                    pass
            time.sleep(0.1)
        else:
            raise TimeoutError("nexusd UDS did not appear")
        set_res = run(
            [
                str(ROOT / "target/release/nexus"),
                "--socket",
                str(self.sock),
                "--no-auto-spawn",
                "--json",
                "config",
                "set",
                "routing.session_primary",
                MODEL,
                "--expected-rev",
                "1",
            ],
            env=env,
            timeout=10,
        )
        if set_res.returncode != 0:
            raise RuntimeError(f"model pin failed: {set_res.stderr}")

    def close(self):
        if self.proc is not None and self.proc.poll() is None:
            self.proc.terminate()
            try:
                self.proc.wait(timeout=3)
            except subprocess.TimeoutExpired:
                self.proc.kill()
                self.proc.wait()
        if self.log:
            self.log.close()


def run_h1(harnesses, tasks):
    red_gate = red_baseline_gate()
    golden = golden_hashes()
    prompts = json.loads((BASELINE_H / "h1_prompts.json").read_text())["tasks"]
    log_dir = POST_DIR / "h1_logs"
    log_dir.mkdir(parents=True, exist_ok=True)
    env0 = os.environ.copy()
    env0.update(
        {
            "MAGPIE_BASE_URL": GATEWAY + "/v1",
            "MAGPIE_API_KEY": "magpie-local",
            "OPENAI_BASE_URL": GATEWAY + "/v1",
            "OPENAI_API_BASE": GATEWAY + "/v1",
            "OPENAI_HOST": GATEWAY,
            "OPENAI_API_KEY": "magpie-local",
            "ANTHROPIC_BASE_URL": GATEWAY,
            "ANTHROPIC_MODEL": MODEL,
        }
    )
    rows = []
    for harness in harnesses:
        for task in tasks:
            suffix = task[-1].lower()
            label = f"{harness}_{suffix}"
            repo = pathlib.Path(tempfile.mkdtemp(prefix=f"nx_v4_{label}_", dir="/tmp"))
            shutil.rmtree(repo)
            baseline_sha = init_repo(
                BASELINE_H / "fixtures" / ("h1_a" if task == "H1-A" else "h1_b"), repo
            )
            daemon_path = pathlib.Path(tempfile.mkdtemp(prefix=f"nx_v4d_{label}_", dir="/tmp"))
            shutil.rmtree(daemon_path)
            daemon = None
            env = env0.copy()
            env["PWD"] = str(repo.resolve())
            for k in ("OLDPWD", "GIT_DIR", "GIT_WORK_TREE"):
                env.pop(k, None)
            try:
                if harness == "nexus_v4":
                    env.update(
                        {
                            "NEXUS_APP_SUPPORT_DIR": str(daemon_path),
                            "NEXUS_UI_SOCKET": str(daemon_path / "nexusd-ui.sock"),
                            "NEXUS_FILE_KEY_ANCHOR": "1",
                            "NEXUS_AUTO_SERVE": "1",
                        }
                    )
                    daemon = NexusDaemon(daemon_path)
                    # Start daemon from ROOT (not repo!) to prove P0-1 CWD isolation fix holds!
                    daemon.start(env, ROOT)
                    cmd = [
                        str(ROOT / "target/release/nexus"),
                        "--socket",
                        str(daemon.sock),
                        "--no-auto-spawn",
                        "--json",
                        "run",
                        "--permission-mode",
                        "full-access",
                        "-p",
                        str(repo),
                        prompts[task],
                        "--idle-timeout-ms",
                        "120000",
                    ]
                elif harness == "pi":
                    cmd = [
                        "/opt/homebrew/bin/pi",
                        "-p",
                        "--mode",
                        "json",
                        "--provider",
                        "magpie",
                        "--model",
                        MODEL,
                        prompts[task],
                    ]
                elif harness == "goose":
                    env["GOOSE_MODE"] = "auto"
                    cmd = [
                        "/opt/homebrew/bin/goose",
                        "run",
                        "--no-session",
                        "--provider",
                        "openai",
                        "--model",
                        MODEL,
                        "--output-format",
                        "stream-json",
                        "-t",
                        prompts[task],
                    ]
                elif harness == "aider":
                    # Add repo source files for aider so it sees the repo cleanly
                    files = sorted(
                        str(p.relative_to(repo))
                        for p in repo.rglob("*")
                        if p.is_file() and ".git" not in p.parts
                    )
                    cmd = [
                        "/Users/vincentadamnemessis/.local/bin/aider",
                        "--openai-api-base",
                        GATEWAY + "/v1",
                        "--openai-api-key",
                        "magpie-local",
                        "--model",
                        "openai/" + MODEL,
                        "--yes-always",
                        "--no-auto-commits",
                        "--no-show-model-warnings",
                        "--no-check-update",
                        "--message",
                        prompts[task],
                    ] + files
                else:
                    raise ValueError(f"Unknown harness: {harness}")

                stdout_path = log_dir / f"{label}.stdout"
                stderr_path = log_dir / f"{label}.stderr"
                measured = monitored(
                    cmd,
                    repo,
                    env,
                    TIMEOUT,
                    stdout_path,
                    stderr_path,
                    extra_pids=[daemon.proc.pid] if daemon and daemon.proc else [],
                )
                raw_out = stdout_path.read_text(errors="replace")
                raw_err = stderr_path.read_text(errors="replace")
                ev = evaluate(task, repo, baseline_sha)
                row = {
                    "harness": harness,
                    "task": task,
                    "model": MODEL,
                    **measured,
                    **metrics_from_text(raw_out),
                    "evaluation": ev,
                    "stderr_tail": raw_err[-400:] if raw_err else "",
                }
                rows.append(row)
                print(
                    json.dumps(
                        {
                            "harness": harness,
                            "task": task,
                            "passed": ev["passed"],
                            "wall_clock_sec": measured["wall_clock_sec"],
                            "peak_rss_mib": measured["peak_rss_mib"],
                            "diff_lines": ev["git_diff_lines"],
                            "exit": measured["exit"],
                            "timed_out": measured["timed_out"],
                            "leftovers": len(measured["leftover_processes"]),
                        }
                    ),
                    flush=True,
                )
            finally:
                if daemon:
                    daemon.close()
                shutil.rmtree(repo, ignore_errors=True)
                shutil.rmtree(daemon_path, ignore_errors=True)
            if golden_hashes() != golden:
                raise RuntimeError(f"Golden fixtures modified after {label}!")
    return {
        "model": MODEL,
        "timeout_sec_per_run": TIMEOUT,
        "red_baseline_gate": red_gate,
        "golden_fixture_sha256_verified": True,
        "runs": rows,
    }


def run_h6_and_mcp_probe():
    """Live Release probe of V4 streaming `nexus acp` and control-plane `nexus mcp-server`."""
    work = pathlib.Path(tempfile.mkdtemp(prefix="nx_v4_h6_", dir="/tmp"))
    env = os.environ.copy()
    env.update(
        {
            "NEXUS_APP_SUPPORT_DIR": str(work),
            "NEXUS_UI_SOCKET": str(work / "nexusd-ui.sock"),
            "NEXUS_FILE_KEY_ANCHOR": "1",
            "NEXUS_AUTO_SERVE": "1",
            "MAGPIE_BASE_URL": GATEWAY + "/v1",
            "MAGPIE_API_KEY": "magpie-local",
            "NEXUS_ACP_IDLE_TIMEOUT_MS": "30000",
        }
    )
    daemon = NexusDaemon(work)
    acp = None
    mcp = None
    out = {}
    try:
        daemon.start(env, ROOT)

        # 1. Streaming ACP probe
        acp = subprocess.Popen(
            [
                str(ROOT / "target/release/nexus"),
                "--socket",
                str(daemon.sock),
                "--no-auto-spawn",
                "acp",
                "--stdio",
                "--json",
            ],
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
            env=env,
        )

        def acp_call(req_id, method, params):
            t0 = time.monotonic()
            acp.stdin.write(json.dumps({"jsonrpc": "2.0", "id": req_id, "method": method, "params": params}) + "\n")
            acp.stdin.flush()
            updates = []
            while True:
                line = acp.stdout.readline()
                if not line:
                    return None, updates, round((time.monotonic() - t0) * 1000, 2)
                msg = json.loads(line)
                if "id" in msg and msg["id"] == req_id:
                    return msg, updates, round((time.monotonic() - t0) * 1000, 2)
                updates.append(msg)

        init_resp, _, init_ms = acp_call(1, "initialize", {})
        new_resp, _, new_ms = acp_call(2, "session/new", {"title": "V4 Streaming ACP Live Probe"})
        sid = ((new_resp or {}).get("result") or {}).get("session_id")
        list_resp, _, list_ms = acp_call(3, "session/list", {})
        prompt_resp, stream_updates, prompt_ms = acp_call(
            4,
            "session/prompt",
            {"session_id": sid, "prompt": "Reply with exactly: ACP_V4_STREAM_OK"},
        )
        streamed_text = "".join(
            u.get("params", {}).get("delta", "")
            for u in stream_updates
            if u.get("method") == "session/update"
        )
        out["H6_ACP_V4"] = {
            "initialize_ms": init_ms,
            "capabilities": ((init_resp or {}).get("result") or {}).get("capabilities"),
            "session_new_ms": new_ms,
            "session_id": sid,
            "session_list_count": len((((list_resp or {}).get("result") or {}).get("sessions") or [])),
            "session_list_ms": list_ms,
            "prompt_ms": prompt_ms,
            "stream_update_count": len(stream_updates),
            "streamed_text": streamed_text.strip(),
            "prompt_error": (prompt_resp or {}).get("error"),
            "passed": bool(
                (((init_resp or {}).get("result") or {}).get("capabilities") or {}).get("streaming") is True
                and len(stream_updates) >= 1
                and "ACP_V4_STREAM_OK" in streamed_text
                and (prompt_resp or {}).get("error") is None
            ),
        }

        # 2. Control-plane `nexus mcp-server` probe
        mcp = subprocess.Popen(
            [
                str(ROOT / "target/release/nexus"),
                "--socket",
                str(daemon.sock),
                "--no-auto-spawn",
                "mcp-server",
                "--stdio",
            ],
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
            env=env,
        )

        def mcp_call(req_id, method, params):
            t0 = time.monotonic()
            mcp.stdin.write(json.dumps({"jsonrpc": "2.0", "id": req_id, "method": method, "params": params}) + "\n")
            mcp.stdin.flush()
            line = mcp.stdout.readline()
            return json.loads(line) if line else None, round((time.monotonic() - t0) * 1000, 2)

        m_init, m_init_ms = mcp_call(1, "initialize", {})
        m_tools, m_tools_ms = mcp_call(2, "tools/list", {})
        tool_names = [t["name"] for t in (((m_tools or {}).get("result") or {}).get("tools") or [])]
        m_cfg, _ = mcp_call(3, "tools/call", {"name": "config_get", "arguments": {"key": "ui.theme"}})
        m_prj, _ = mcp_call(4, "tools/call", {"name": "project_list", "arguments": {}})
        m_l2, _ = mcp_call(
            5,
            "tools/call",
            {"name": "config_set", "arguments": {"key": "providers.openai.api_key", "value": "sk-secret", "expected_rev": 2}},
        )
        m_l2_ws, _ = mcp_call(
            6,
            "tools/call",
            {"name": "config_set", "arguments": {"key": "providers .openai.api_key", "value": "sk-secret", "expected_rev": 2}},
        )
        out["H6_MCP_SERVER_V4"] = {
            "initialize_ms": m_init_ms,
            "tools_list_ms": m_tools_ms,
            "tool_count": len(tool_names),
            "tools": tool_names,
            "config_get_ok": not bool(((m_cfg or {}).get("result") or {}).get("isError")),
            "project_list_ok": not bool(((m_prj or {}).get("result") or {}).get("isError")),
            "l2_secret_config_blocked": bool(((m_l2 or {}).get("result") or {}).get("isError")),
            "l2_whitespace_bypass_blocked": bool(((m_l2_ws or {}).get("result") or {}).get("isError")),
            "passed": bool(
                len(tool_names) >= 10
                and not ((m_cfg or {}).get("result") or {}).get("isError")
                and not ((m_prj or {}).get("result") or {}).get("isError")
                and ((m_l2 or {}).get("result") or {}).get("isError") is True
                and ((m_l2_ws or {}).get("result") or {}).get("isError") is True
            ),
        }
    finally:
        for p in (acp, mcp):
            if p is not None:
                try:
                    p.stdin.close()
                    p.terminate()
                    p.wait(timeout=3)
                except Exception:
                    p.kill()
        daemon.close()
        shutil.rmtree(work, ignore_errors=True)
    return out


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--mode", choices=["h1", "h6", "all"], default="all")
    ap.add_argument("--harnesses", nargs="+", default=["nexus_v4", "pi", "goose", "aider"])
    ap.add_argument("--tasks", nargs="+", default=["H1-A", "H1-B"])
    ap.add_argument("--output", default="v4_live_results.json")
    args = ap.parse_args()
    POST_DIR.mkdir(parents=True, exist_ok=True)
    payload = {"timestamp": time.strftime("%Y-%m-%dT%H:%M:%S%z")}
    if args.mode in ("h1", "all"):
        payload["H1_V4_ARENA"] = run_h1(args.harnesses, args.tasks)
    if args.mode in ("h6", "all"):
        payload["H6_V4_PROBES"] = run_h6_and_mcp_probe()
    out_path = POST_DIR / args.output
    out_path.write_text(json.dumps(payload, indent=2, ensure_ascii=False) + "\n")
    print(f"WROTE {out_path}", flush=True)


if __name__ == "__main__":
    main()
