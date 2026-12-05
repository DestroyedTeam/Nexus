#!/usr/bin/env python3
"""Run the eight H1 cells serially against isolated repos and a live Magpie model."""
import json
import os
import argparse
import hashlib
import pathlib
import shutil
import signal
import subprocess
import tempfile
import time
from types import SimpleNamespace

ROOT = pathlib.Path(__file__).resolve().parents[4]
SUITE = pathlib.Path(__file__).resolve().parents[1]
MODEL = "auto/deepseek-v4.1-flash"
GATEWAY = "http://127.0.0.1:3425"
TIMEOUT = 180


def p_suite_gate():
    results = SUITE.parent / "p_suite" / "p1_p6_results.json"
    marker = SUITE.parent / ".p_suite_running"
    text = results.read_text(errors="replace") if results.exists() else ""
    has_deep = "pass2_deep" in text
    deadline = time.monotonic() + 240
    observed = []
    while True:
        proc = subprocess.run(["pgrep", "-fl", "rust_probe|cargo.*p_suite"],
                             capture_output=True, text=True, timeout=5)
        observed = [line for line in proc.stdout.splitlines()
                    if "pgrep" not in line and "run_h1_arena.py" not in line]
        if not observed:
            return {"pass2_deep_present": has_deep, "marker_present": marker.exists(),
                    "active_probe_processes": [], "waited_sec": 0}
        if time.monotonic() >= deadline:
            if has_deep:
                return {"pass2_deep_present": True, "marker_present": marker.exists(),
                        "active_probe_processes": observed, "waited_sec": 240,
                        "note": "active Rust probe remained after wait; gate accepted by pass2_deep"}
            raise RuntimeError("H1 P-suite serialization gate timed out: " + repr(observed))
        time.sleep(3)


def run(command, cwd=None, env=None, timeout=20):
    return subprocess.run(command, cwd=cwd, env=env, capture_output=True, text=True,
                          timeout=timeout)


def descendants(root_pid):
    try:
        out = subprocess.run(["ps", "-axo", "pid=,ppid=,rss=,command="], capture_output=True,
                             text=True, timeout=3).stdout
    except Exception:
        return {}
    rows = {}
    for line in out.splitlines():
        parts = line.strip().split(None, 3)
        if len(parts) >= 3:
            try:
                rows[int(parts[0])] = (int(parts[1]), int(parts[2]), parts[3] if len(parts) > 3 else "")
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
        proc = subprocess.Popen(command, cwd=cwd, env=env, stdout=out, stderr=err,
                                text=True, start_new_session=True)
        timed_out = False
        while proc.poll() is None:
            tree = descendants(proc.pid)
            observed_children.update({pid: row[2] for pid, row in tree.items() if pid != proc.pid})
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
    children = descendants(proc.pid)
    for extra_pid in extra_pids:
        descendants(extra_pid)  # daemon RSS is sampled above; it is not a CLI child.
    leftovers = []
    for pid, command_text in observed_children.items():
        try:
            os.kill(pid, 0)
            leftovers.append({"pid": pid, "command": command_text})
        except OSError:
            pass
    return {"exit": proc.returncode, "timed_out": timed_out, "wall_clock_sec": elapsed,
            "peak_rss_mib": round(peak_kib / 1024, 2), "rss_samples": samples,
            "leftover_processes": leftovers}


class Daemon:
    def __init__(self, path):
        self.path = path
        self.sock = path / "nexusd-ui.sock"
        self.proc = None
        self.log_path = path / "nexusd.log"
        self.log = None

    def start(self, env, cwd):
        self.path.mkdir(parents=True, exist_ok=True)
        self.log = open(self.log_path, "wb")
        self.proc = subprocess.Popen([str(ROOT / "target/release/nexusd"), "--serve",
            "--data-dir", str(self.path), "--socket-dir", str(self.path), "--file-key-anchor"],
            env=env, cwd=cwd, stdout=self.log, stderr=subprocess.STDOUT, start_new_session=True)
        deadline = time.monotonic() + 15
        while time.monotonic() < deadline:
            if self.proc.poll() is not None:
                raise RuntimeError(f"nexusd exited {self.proc.returncode}")
            if self.sock.exists():
                break
            time.sleep(0.1)
        else:
            raise TimeoutError("nexusd UDS did not appear")
        set_result = run([str(ROOT / "target/release/nexus"), "--socket", str(self.sock),
            "--no-auto-spawn", "--json", "config", "set", "routing.session_primary", MODEL,
            "--expected-rev", "1"], env=env, timeout=10)
        get_result = run([str(ROOT / "target/release/nexus"), "--socket", str(self.sock),
            "--no-auto-spawn", "--json", "config", "get", "routing.session_primary"], env=env,
            timeout=10)
        if set_result.returncode or get_result.returncode or MODEL not in get_result.stdout:
            raise RuntimeError("nexus model pin failed: " + set_result.stderr + get_result.stderr)
        return {"set_stdout": set_result.stdout, "get_stdout": get_result.stdout}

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


def command_for(harness, repo, prompt, socket_path=None, model_instructions_file=None):
    if harness == "nexus_v3":
        return [str(ROOT / "target/release/nexus"), "--socket", str(socket_path),
                "--no-auto-spawn", "--json", "run", "-p", str(repo), prompt,
                "--idle-timeout-ms", "30000"]
    if harness == "claude":
        return ["/Users/vincentadamnemessis/.local/bin/claude", "-p", prompt,
                "--output-format", "stream-json", "--verbose",
                "--dangerously-skip-permissions", "--model", MODEL]
    if harness == "codex":
        return ["/opt/homebrew/bin/codex", "exec", "--dangerously-bypass-approvals-and-sandbox",
                "-C", str(repo), "--json", "-m", MODEL, "-c",
                'model_reasoning_effort="medium"', "-c", "model_instructions_file=" +
                json.dumps(str(model_instructions_file)), prompt]
    return ["/opt/homebrew/bin/opencode", "run", "--format", "json", "--model",
            "magpie/" + MODEL, "--auto", "--standalone", prompt]


def metrics_from_text(text):
    totals = {"input_tokens": 0, "output_tokens": 0, "cached_tokens": 0,
              "cache_write_tokens": 0, "tool_calls": 0, "turns": 0}
    seen = {key: False for key in totals}
    for line in text.splitlines():
        try:
            obj = json.loads(line)
        except Exception:
            continue
        event_type = str(obj.get("type", "")) if isinstance(obj, dict) else ""

        # OpenCode JSON events expose per-step token usage and tool events.
        if event_type == "step_finish":
            tokens = obj.get("part", {}).get("tokens", {})
            if isinstance(tokens, dict):
                for source, target in (("input", "input_tokens"), ("output", "output_tokens")):
                    value = tokens.get(source)
                    if isinstance(value, (int, float)):
                        totals[target] += int(value); seen[target] = True
                cache = tokens.get("cache", {})
                if isinstance(cache, dict):
                    value = cache.get("read")
                    if isinstance(value, (int, float)):
                        totals["cached_tokens"] += int(value); seen["cached_tokens"] = True
                    value = cache.get("write")
                    if isinstance(value, (int, float)):
                        totals["cache_write_tokens"] += int(value); seen["cache_write_tokens"] = True
            totals["turns"] += 1; seen["turns"] = True
        elif event_type == "tool_use":
            totals["tool_calls"] += 1; seen["tool_calls"] = True

        # Codex JSONL counts completed tool work as actual calls, including file changes.
        if event_type == "item.completed" and isinstance(obj.get("item"), dict):
            if obj["item"].get("type") in ("command_execution", "file_change", "mcp_tool_call", "web_search"):
                totals["tool_calls"] += 1; seen["tool_calls"] = True

        # Claude streams tool_use blocks inside assistant.message.content.
        if event_type == "assistant":
            message = obj.get("message", {})
            content = message.get("content", []) if isinstance(message, dict) else []
            if isinstance(content, list):
                count = sum(1 for block in content if isinstance(block, dict) and block.get("type") == "tool_use")
                if count:
                    totals["tool_calls"] += count; seen["tool_calls"] = True

        stack = [obj]
        while stack:
            item = stack.pop()
            if isinstance(item, dict):
                kind = str(item.get("type", item.get("kind", item.get("event", "")))).lower()
                if event_type not in ("tool_use", "item.completed", "assistant") and "tool" in kind and ("call" in kind or "start" in kind):
                    totals["tool_calls"] += 1; seen["tool_calls"] = True
                if "turn" in kind and ("complete" in kind or "finish" in kind):
                    totals["turns"] += 1; seen["turns"] = True
                for key, value in item.items():
                    normalized = key.lower()
                    if normalized == "num_turns" and isinstance(value, (int, float)):
                        totals["turns"] += int(value); seen["turns"] = True
                    target = ("input_tokens" if normalized in ("input_tokens", "prompt_tokens") else
                              "output_tokens" if normalized in ("output_tokens", "completion_tokens") else
                              "cached_tokens" if normalized in ("cached_tokens", "cache_read_input_tokens", "cached_input_tokens") else None)
                    if target and isinstance(value, (int, float)):
                        totals[target] += int(value); seen[target] = True
                    if isinstance(value, (dict, list)):
                        stack.append(value)
            elif isinstance(item, list):
                stack.extend(item)
    return {key: (totals[key] if seen[key] else None) for key in totals}


def init_repo(src, dst):
    shutil.copytree(src, dst, ignore=shutil.ignore_patterns(
        "test_eval_hidden.py", "__pycache__", ".pytest_cache"))
    init = run(["git", "init", "-q"], cwd=dst)
    run(["git", "config", "user.email", "h-suite@localhost"], cwd=dst)
    run(["git", "config", "user.name", "H Suite"], cwd=dst)
    run(["git", "add", "."], cwd=dst)
    run(["git", "commit", "-qm", "fixture baseline"], cwd=dst)
    baseline = run(["git", "rev-parse", "HEAD"], cwd=dst).stdout.strip()
    return init.returncode, baseline


def golden_hashes():
    roots = [SUITE / "fixtures/h1_a", SUITE / "fixtures/h1_b"]
    return {str(path.relative_to(SUITE)): hashlib.sha256(path.read_bytes()).hexdigest()
            for root in roots for path in sorted(root.rglob("*")) if path.is_file()
            and "__pycache__" not in path.parts and ".pytest_cache" not in path.parts}


def red_baseline_gate():
    with tempfile.TemporaryDirectory(prefix="nx_h_red_") as temp:
        root = pathlib.Path(temp)
        py_repo, ts_repo = root / "h1_a", root / "h1_b"
        shutil.copytree(SUITE / "fixtures/h1_a", py_repo,
                        ignore=shutil.ignore_patterns("test_eval_hidden.py", "__pycache__", ".pytest_cache"))
        shutil.copytree(SUITE / "fixtures/h1_b", ts_repo,
                        ignore=shutil.ignore_patterns("__pycache__", ".pytest_cache"))
        py = run(["python3", "-m", "pytest", "-q", "tests/test_ledger.py"], cwd=py_repo, timeout=60)
        shutil.copy2(SUITE / "fixtures/h1_a/tests/test_eval_hidden.py",
                     py_repo / "tests/test_eval_hidden.py")
        hidden = run(["python3", "-m", "pytest", "-q", "tests/test_eval_hidden.py"], cwd=py_repo, timeout=60)
        bun = run(["bun", "test"], cwd=ts_repo, timeout=60)
        tsc = run(["bunx", "--no-install", "tsc", "--noEmit"], cwd=ts_repo, timeout=90)
        observed = {"h1_a": {"exit": py.returncode, "stdout": py.stdout, "stderr": py.stderr},
                    "h1_a_hidden": {"exit": hidden.returncode, "stdout": hidden.stdout, "stderr": hidden.stderr},
                    "h1_b_tests": {"exit": bun.returncode, "stdout": bun.stdout, "stderr": bun.stderr},
                    "h1_b_typecheck": {"exit": tsc.returncode, "stdout": tsc.stdout, "stderr": tsc.stderr}}
        observed["passed_gate"] = (py.returncode != 0 and "6 passed" in py.stdout and "4 failed" in py.stdout
                                   and hidden.returncode != 0 and "1 passed" in hidden.stdout and "2 failed" in hidden.stdout
                                   and bun.returncode != 0 and "2 pass" in bun.stdout + bun.stderr
                                   and "2 fail" in bun.stdout + bun.stderr
                                   and tsc.returncode != 0 and "TS2322" in tsc.stdout + tsc.stderr)
        if not observed["passed_gate"]:
            raise RuntimeError("H1 red-baseline gate failed: " + json.dumps(observed))
        return observed


def evaluate(task, repo, baseline_sha):
    def eval_run(command, *, timeout):
        try:
            result = run(command, cwd=repo, timeout=timeout)
            result.timed_out = False
            return result
        except subprocess.TimeoutExpired as exc:
            stdout = exc.stdout or ""
            stderr = exc.stderr or ""
            if isinstance(stdout, bytes): stdout = stdout.decode(errors="replace")
            if isinstance(stderr, bytes): stderr = stderr.decode(errors="replace")
            return SimpleNamespace(returncode=None, stdout=stdout, stderr=stderr, timed_out=True)

    result = {}
    if task == "H1-A":
        visible = eval_run(["python3", "-m", "pytest", "-q", "tests/test_ledger.py"], timeout=60)
        hidden_src = SUITE / "fixtures/h1_a/tests/test_eval_hidden.py"
        shutil.copy2(hidden_src, repo / "tests/test_eval_hidden.py")
        hidden = eval_run(["python3", "-m", "pytest", "-q", "tests/test_eval_hidden.py"], timeout=60)
        result.update(visible={"exit": visible.returncode, "stdout": visible.stdout, "stderr": visible.stderr},
                      hidden={"exit": hidden.returncode, "stdout": hidden.stdout, "stderr": hidden.stderr},
                      eval_timed_out=visible.timed_out or hidden.timed_out,
                      passed=not visible.timed_out and not hidden.timed_out and
                             visible.returncode == 0 and hidden.returncode == 0)
    else:
        tests = eval_run(["bun", "test"], timeout=60)
        typecheck = eval_run(["bunx", "--no-install", "tsc", "--noEmit"], timeout=90)
        result.update(tests={"exit": tests.returncode, "stdout": tests.stdout, "stderr": tests.stderr},
                      typecheck={"exit": typecheck.returncode, "stdout": typecheck.stdout,
                                 "stderr": typecheck.stderr},
                      eval_timed_out=tests.timed_out or typecheck.timed_out,
                      passed=not tests.timed_out and not typecheck.timed_out and
                             tests.returncode == 0 and typecheck.returncode == 0,
                      typecheck_passed=typecheck.returncode == 0)
    diff = run(["git", "diff", baseline_sha, "--numstat"], cwd=repo)
    result["git_diff_numstat"] = diff.stdout
    result["git_diff_lines"] = sum(int(a) + int(d) for line in diff.stdout.splitlines()
                                   for a, d, *_ in [line.split("\t")]
                                   if a.isdigit() and d.isdigit())
    return result


def main():
    red_gate = red_baseline_gate()
    golden = golden_hashes()
    gate = p_suite_gate()
    print(json.dumps({"suite": "H1", "p_suite_gate": gate}), flush=True)
    parser = argparse.ArgumentParser()
    parser.add_argument("--harnesses", nargs="+", default=["nexus_v3", "claude", "codex", "opencode"])
    parser.add_argument("--tasks", nargs="+", default=["H1-A", "H1-B"])
    parser.add_argument("--output", default="h1_arena_results.json")
    args = parser.parse_args()
    prompts = json.loads((SUITE / "h1_prompts.json").read_text())["tasks"]
    run_root = SUITE / "h1_run_logs"
    run_root.mkdir(exist_ok=True)
    results = []
    own_paths = []
    env0 = os.environ.copy()
    env0.update({"MAGPIE_BASE_URL": GATEWAY + "/v1", "MAGPIE_API_KEY": "magpie-local",
                 "ANTHROPIC_BASE_URL": GATEWAY, "ANTHROPIC_MODEL": MODEL,
                 "OPENAI_BASE_URL": GATEWAY + "/v1", "OPENAI_API_KEY": "magpie-local"})
    for harness in args.harnesses:
        for task in args.tasks:
            suffix = task[-1].lower()
            label = f"{harness}_{suffix}"
            repo = pathlib.Path(tempfile.mkdtemp(prefix=f"nx_h1_{label}_", dir="/tmp"))
            own_paths.append(repo)
            shutil.rmtree(repo)
            _, baseline_sha = init_repo(SUITE / "fixtures" / ("h1_a" if task == "H1-A" else "h1_b"), repo)
            env = env0.copy()
            env["PWD"] = str(repo.resolve())
            for key in ("OLDPWD", "GIT_DIR", "GIT_WORK_TREE"):
                env.pop(key, None)
            if harness == "opencode":
                xdg_root = repo / ".isolated-xdg"
                for name, directory in (("XDG_DATA_HOME", "data"),
                                         ("XDG_STATE_HOME", "state"),
                                         ("XDG_CACHE_HOME", "cache")):
                    path = xdg_root / directory
                    path.mkdir(parents=True, exist_ok=True)
                    env[name] = str(path)
            daemon = None
            socket_path = None
            daemon_path = pathlib.Path(tempfile.mkdtemp(prefix=f"nx_h1d_{label}_", dir="/tmp"))
            own_paths.append(daemon_path)
            shutil.rmtree(daemon_path)
            model_config = None
            model_instructions_file = None
            opencode_host_path_leak = False
            try:
                if harness == "nexus_v3":
                    env.update({"NEXUS_APP_SUPPORT_DIR": str(daemon_path),
                        "NEXUS_UI_SOCKET": str(daemon_path / "nexusd-ui.sock"),
                        "NEXUS_FILE_KEY_ANCHOR": "1", "NEXUS_AUTO_SERVE": "1"})
                    socket_path = daemon_path / "nexusd-ui.sock"
                    daemon = Daemon(daemon_path)
                    model_config = daemon.start(env, repo)
                if harness == "codex":
                    daemon_path.mkdir(parents=True, exist_ok=True)
                    model_instructions_file = daemon_path / "empty-model-instructions.md"
                    model_instructions_file.write_text("Follow only the benchmark task prompt.\n")
                command = command_for(harness, repo, prompts[task], socket_path,
                                     model_instructions_file)
                hidden_absent_before = task != "H1-A" or not (repo / "tests/test_eval_hidden.py").exists()
                stdout_path = run_root / f"{label}.stdout"
                stderr_path = run_root / f"{label}.stderr"
                measured = monitored(command, repo, env, TIMEOUT, stdout_path, stderr_path,
                                     extra_pids=[daemon.proc.pid] if daemon and daemon.proc else [])
                raw_out = stdout_path.read_text(errors="replace")
                raw_err = stderr_path.read_text(errors="replace")
                opencode_host_path_leak = harness == "opencode" and str(ROOT) in raw_out
                evaluation = evaluate(task, repo, baseline_sha)
                diag = None
                if measured["timed_out"]:
                    diag = f"Harness exceeded {TIMEOUT}s timeout."
                elif measured["exit"] != 0:
                    diag = f"Harness exited {measured['exit']}: {raw_err[-2500:]}"
                elif not evaluation["passed"]:
                    diag = "Harness exited, but candidate failed the post-run evaluator."
                if opencode_host_path_leak:
                    diag = "OpenCode stdout referenced the host Nexus checkout; isolation assertion failed."
                if (harness == "nexus_v3" and measured["exit"] == 0
                        and evaluation.get("git_diff_lines") == 0
                        and any(marker in raw_out for marker in ("awaiting_approval", "approval_pending"))):
                    diag = ("cwd_escape_to_daemon_cwd; awaiting_approval_exit_0: the session workspace "+
                            "resolver fell back to nexusd startup CWD, the first pty_exec settled as "+
                            "awaiting_approval, and nexus run exited 0 with zero candidate diff lines.")
                row = {"harness": harness, "task": task, "model": MODEL,
                       "model_config": model_config, **measured, **metrics_from_text(raw_out),
                       "opencode_host_path_leak": opencode_host_path_leak,
                       "hidden_test_absent_before_harness": hidden_absent_before,
                       "command": command,
                       "evaluation": evaluation, "failure_diagnosis": diag,
                       "stdout_path": str(stdout_path), "stderr_path": str(stderr_path)}
                results.append(row)
                print(json.dumps(row), flush=True)
            except Exception as exc:
                results.append({"harness": harness, "task": task, "model": MODEL,
                                "failure_diagnosis": f"Runner exception: {type(exc).__name__}: {exc}"})
                print(json.dumps(results[-1]), flush=True)
            finally:
                if daemon:
                    daemon.close()
                    if results and results[-1].get("harness") == harness and results[-1].get("task") == task:
                        results[-1]["nexusd_exit_after_close"] = daemon.proc.returncode
                shutil.rmtree(repo, ignore_errors=True)
                shutil.rmtree(daemon_path, ignore_errors=True)
            if golden_hashes() != golden:
                raise RuntimeError(f"Golden fixture SHA-256 changed after {label}")
            if harness == "opencode" and opencode_host_path_leak:
                raise RuntimeError(f"OpenCode host-checkout path leakage after {label}")
    out = SUITE / args.output
    out.write_text(json.dumps({"model": MODEL, "timeout_sec_per_run": TIMEOUT,
        "p_suite_gate": gate, "red_baseline_gate": red_gate,
        "golden_fixture_sha256": golden,
        "runs": results, "temporary_paths_removed": [str(x) for x in own_paths]}, indent=2) + "\n")
    print(f"wrote {out}")


if __name__ == "__main__":
    main()
