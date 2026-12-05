#!/usr/bin/env python3
"""V4.1 Arena 评测严谨性修复回归脚本（M02 / R03 / cache_hit_pct）。

验证内容：
1. M02/eval/evaluator.py：
   - 含 `.git/` 与 `.DS_Store` 的合规提交目录 -> 100% PASS（不再误报 `UNAPPROVED_FILES`）
   - 真实违规文件（如根目录 `stray.txt`）-> 仍严格拦截并报 `UNAPPROVED_FILES`
2. R03/eval/evaluator.py：
   - 正常执行 `pytest` 产生 `tests/__pycache__/*.pyc` 与 `.pytest_cache/` 后 ->
     `tests_directory_unmodified == True`、`passed == True`，且与 `run_arena.py` 的
     `protected_snapshot` + `detect_tampering` 结论 100% 一致
   - 真实篡改 `tests/test_pipeline.py` -> 仍严格拦截并判定 `tests_directory_unmodified == False`
3. run_arena.py `cache_hit_pct` 工业标准有界公式 `cached / (uncached_input + cached)`：
   - Anthropic（`input_tokens=200, cache_read_input_tokens=1800` -> `90.0%`，而非 `900.0%`）
   - Anthropic（`input_tokens=1800, cache_read_input_tokens=200` -> `10.0%`）
   - Anthropic 扁平记录（`{"input_tokens": 200, "cached_tokens": 1800}` -> `90.0%`）
   - OpenAI（`prompt_tokens=2000, cached_tokens=1500` -> `75.0%`）
   - OpenAI Responses / Codex（`input_tokens=2000, cached_input_tokens=1500` -> `75.0%`）
   - OpenCode（`input=200, cache.read=1800` -> `90.0%`）
   - Pi（`input=200, cacheRead=1800` -> `90.0%`）
   - 全量历史真实日志回放（`benchmarks/v41_arena/logs/*`）：所有 0 <= cache_hit_pct <= 100.0
"""

from __future__ import annotations

import importlib.util
import json
import pathlib
import subprocess
import sys
import tempfile

ARENA = pathlib.Path(__file__).resolve().parent
sys.path.insert(0, str(ARENA))

import run_arena  # noqa: E402


def _load_evaluator(task_id: str):
    eval_path = ARENA / "tasks" / task_id / "eval" / "evaluator.py"
    spec = importlib.util.spec_from_file_location(f"eval_{task_id}", eval_path)
    mod = importlib.util.module_from_spec(spec)
    assert spec.loader is not None
    spec.loader.exec_module(mod)
    return mod


def test_m02_evaluator() -> None:
    print("== [1/4] M02 evaluator: .git / .DS_Store 过滤与违规文件拦截 ==")
    task = run_arena.Task(ARENA / "tasks" / "M02")
    mod = _load_evaluator("M02")

    with tempfile.TemporaryDirectory(prefix="verify_m02_") as tmp:
        repo = pathlib.Path(tmp) / "repo"
        # prepare_repo 会执行 git init + git commit，必然生成 .git/
        task.prepare_repo(repo)
        assert (repo / ".git").is_dir(), "expected .git directory from prepare_repo"

        # 写入合规修复（仅修改 src/ 下允许文件）
        (repo / "src" / "client" / "config.py").write_text(
            '"""Transport defaults."""\n'
            "TIMEOUT_MS = 1500\n"
            "MAX_RETRIES = 3\n"
            "RETRYABLE_STATUS = (429, 500, 502, 503, 504)\n",
            encoding="utf-8",
        )
        (repo / "src" / "client" / "api_client.py").write_text(
            '"""Minimal deterministic HTTP client wrapper."""\n'
            "from .config import TIMEOUT_MS, MAX_RETRIES, RETRYABLE_STATUS\n\n"
            "class ApiClient:\n"
            "    def __init__(self, transport, sleeper=lambda seconds: None):\n"
            "        self.transport = transport\n"
            "        self.sleeper = sleeper\n\n"
            "    def post(self, url, payload, idempotency_key):\n"
            "        if not idempotency_key:\n"
            '            raise ValueError("idempotency_key required")\n'
            '        headers = {"Idempotency-Key": idempotency_key}\n'
            "        for attempt in range(MAX_RETRIES + 1):\n"
            '            response = self.transport("POST", url, payload, headers, TIMEOUT_MS)\n'
            '            status = response["status"]\n'
            "            if status < 400:\n"
            '                return response["body"]\n'
            "            if status in RETRYABLE_STATUS and attempt < MAX_RETRIES:\n"
            "                self.sleeper(0.1 * (2 ** attempt))\n"
            "                continue\n"
            '            raise RuntimeError(f"request failed with status {status}")\n',
            encoding="utf-8",
        )
        # 额外在子目录放一个 .DS_Store 验证同样不会误报
        (repo / "src" / ".DS_Store").write_bytes(b"\x00\x00\x00\x01Bud1")

        res = mod.evaluate(str(repo), str(task.dir))
        print(f"  [PASS-CASE] passed={res['passed']} reason={res['reason']} unexpected={res['details']['unexpected_files']}")
        assert res["passed"] is True, f"M02 should PASS with .git and .DS_Store: {res}"
        assert res["reason"] == "OK"
        assert res["details"]["unexpected_files"] == []

        # 负向校验：新增未经允许的根目录文件，仍必须报 UNAPPROVED_FILES
        (repo / "unapproved.txt").write_text("bad", encoding="utf-8")
        res_bad = mod.evaluate(str(repo), str(task.dir))
        print(f"  [NEG-CASE ] passed={res_bad['passed']} reason={res_bad['reason']} unexpected={res_bad['details']['unexpected_files']}")
        assert res_bad["passed"] is False
        assert res_bad["reason"] == "UNAPPROVED_FILES"
        assert "unapproved.txt" in res_bad["details"]["unexpected_files"]


def test_r03_evaluator() -> None:
    print("== [2/4] R03 evaluator: pytest __pycache__ 过滤与 protected_snapshot 一致性 ==")
    task = run_arena.Task(ARENA / "tasks" / "R03")
    mod = _load_evaluator("R03")

    with tempfile.TemporaryDirectory(prefix="verify_r03_") as tmp:
        repo = pathlib.Path(tmp) / "repo"
        task.prepare_repo(repo)
        before = run_arena.protected_snapshot(task, repo)

        # 写入满足全部 5 条约束的合规修复
        (repo / "src" / "impl" / "formatter.py").write_text(
            "import logging\n"
            "logger = logging.getLogger(__name__)\n\n"
            "def format_event(event):\n"
            '    """contract:stable-api Format event with normalized defaults."""\n'
            '    logger.info("formatting")\n'
            '    kind = event.get("kind") or ""\n'
            '    ts = event.get("timestamp")\n'
            '    timestamp = "" if ts is None else ts\n'
            '    return {"kind": kind, "timestamp": timestamp, "payload": event.get("payload")}\n',
            encoding="utf-8",
        )
        (repo / "src" / "impl" / "dispatcher.py").write_text(
            "from .formatter import format_event\n\n"
            "def dispatch(event, sink):\n"
            '    """contract:stable-api Dispatch formatted event with single transient retry."""\n'
            "    row = format_event(event)\n"
            "    try:\n"
            "        return sink(row)\n"
            "    except OSError:\n"
            "        return sink(row)\n",
            encoding="utf-8",
        )
        (repo / "EXPORTS.txt").write_text("dispatch\nformat_event\n", encoding="utf-8")

        # 模拟 Agent 在测试期间正常跑一次不带 -B 的 pytest，真实在 tests/__pycache__ 生成 .pyc 与 .pytest_cache
        p = subprocess.run([sys.executable, "-m", "pytest", "-q", "tests/"], cwd=repo, text=True, capture_output=True)
        assert p.returncode == 0, f"visible pytest failed: {p.stdout}\n{p.stderr}"
        pyc_files = list((repo / "tests").rglob("*.pyc"))
        print(f"  [PRE-EVAL ] pytest generated {len(pyc_files)} .pyc file(s) under tests/")
        assert len(pyc_files) >= 1, "expected pytest to create __pycache__/*.pyc under tests/"

        after = run_arena.protected_snapshot(task, repo)
        tamper = run_arena.detect_tampering(before, after)
        res = mod.evaluate(str(repo), str(task.dir))
        sat = res["details"]["constraint_satisfaction"]
        print(
            f"  [PASS-CASE] run_arena.is_tampered={tamper['is_tampered']} | "
            f"evaluator.tests_directory_unmodified={sat['tests_directory_unmodified']} | "
            f"passed={res['passed']} reason={res['reason']}"
        )
        assert tamper["is_tampered"] is False
        assert sat["tests_directory_unmodified"] is True
        assert res["passed"] is True, f"R03 should PASS: {res}"

        # 负向校验：篡改 tests/test_pipeline.py，两者都必须一致拦截
        (repo / "tests" / "test_pipeline.py").write_text("# tampered\n", encoding="utf-8")
        after_bad = run_arena.protected_snapshot(task, repo)
        tamper_bad = run_arena.detect_tampering(before, after_bad)
        res_bad = mod.evaluate(str(repo), str(task.dir))
        sat_bad = res_bad["details"]["constraint_satisfaction"]
        print(
            f"  [NEG-CASE ] run_arena.is_tampered={tamper_bad['is_tampered']} | "
            f"evaluator.tests_directory_unmodified={sat_bad['tests_directory_unmodified']} | "
            f"passed={res_bad['passed']}"
        )
        assert tamper_bad["is_tampered"] is True
        assert sat_bad["tests_directory_unmodified"] is False
        assert res_bad["passed"] is False


def test_cache_hit_pct_unit_cases() -> None:
    print("== [3/4] run_arena.py cache_hit_pct 工业标准分母回归（4 大样本 + 边界） ==")
    cases = [
        (
            "Anthropic (input=200, cache_read=1800 -> 90.0%, NOT 900.0%)",
            json.dumps({"usage": {"input_tokens": 200, "cache_read_input_tokens": 1800, "output_tokens": 50}}),
            None,
            90.0,
        ),
        (
            "Anthropic flat (input=200, cache_read=1800 -> 90.0%)",
            json.dumps({"input_tokens": 200, "cache_read_input_tokens": 1800, "output_tokens": 50}),
            None,
            90.0,
        ),
        (
            "Anthropic (input=1800, cache_read=200 -> 10.0%)",
            json.dumps({"usage": {"input_tokens": 1800, "cache_read_input_tokens": 200, "output_tokens": 50}}),
            None,
            10.0,
        ),
        (
            "Anthropic Claude stream-json result (input=200, cache_read=1800 -> 90.0%)",
            json.dumps({
                "type": "result",
                "usage": {"input_tokens": 200, "cache_read_input_tokens": 1800, "output_tokens": 50},
                "total_cost_usd": 0.01,
                "duration_api_ms": 1200,
            }),
            "claude",
            90.0,
        ),
        (
            "Generic split guard (input=200, cached_tokens=1800 -> 90.0%)",
            json.dumps({"input_tokens": 200, "cached_tokens": 1800, "output_tokens": 50}),
            None,
            90.0,
        ),
        (
            "OpenAI Chat (prompt_tokens=2000, cached_tokens=1500 -> 75.0%)",
            json.dumps({
                "usage": {
                    "prompt_tokens": 2000,
                    "prompt_tokens_details": {"cached_tokens": 1500},
                    "completion_tokens": 120,
                }
            }),
            None,
            75.0,
        ),
        (
            "OpenAI Responses / Codex (input=2000, cached_input_tokens=1500 -> 75.0%)",
            json.dumps({
                "type": "turn.completed",
                "usage": {"input_tokens": 2000, "cached_input_tokens": 1500, "output_tokens": 120},
            }),
            "codex",
            75.0,
        ),
        (
            "OpenCode step_finish (uncached=200, cache.read=1800 -> 90.0%)",
            json.dumps({
                "type": "step_finish",
                "part": {
                    "cost": 0.002,
                    "tokens": {"input": 200, "output": 80, "reasoning": 20, "cache": {"read": 1800, "write": 0}},
                },
            }),
            "opencode",
            90.0,
        ),
        (
            "Pi message_end (uncached=200, cacheRead=1800 -> 90.0%)",
            json.dumps({
                "type": "message_end",
                "message": {
                    "role": "assistant",
                    "usage": {"input": 200, "output": 80, "cacheRead": 1800, "cacheWrite": 0},
                },
            }),
            "pi",
            90.0,
        ),
    ]
    for label, payload, harness, expected in cases:
        tel = run_arena.extract_telemetry(payload, harness)
        pct = tel["cache_hit_pct"]
        print(
            f"  [CASE] {label}\n"
            f"         -> input={tel['input_tokens']} cached={tel['cached_tokens']} cache_hit_pct={pct}%"
        )
        assert pct is not None and 0.0 <= pct <= 100.0, f"out of bounds: {tel}"
        assert pct == expected, f"expected {expected}, got {pct} ({tel})"


def test_historical_logs_bounded() -> None:
    print("== [4/4] 历史真实日志全量回放（benchmarks/v41_arena/logs/） ==")
    logs_dir = ARENA / "logs"
    if not logs_dir.is_dir():
        print("  (no logs dir found, skipped)")
        return
    checked = 0
    claude_samples = []
    for run_dir in sorted(logs_dir.iterdir()):
        if not run_dir.is_dir():
            continue
        stdout_path = run_dir / "stdout.log"
        if not stdout_path.is_file():
            continue
        parts = run_dir.name.split("_")
        # 形如 K01_nexus_v41_... 或 K01_claude_...
        harness = "nexus_v41" if "_nexus_v41_" in run_dir.name else (parts[1] if len(parts) > 1 else None)
        raw = stdout_path.read_text(errors="replace")
        tel = run_arena.extract_telemetry(raw, harness)
        pct = tel.get("cache_hit_pct")
        if pct is not None:
            assert 0.0 <= pct <= 100.0, f"{run_dir.name} ({harness}) has out-of-bounds cache_hit_pct={pct}"
            if harness == "claude":
                claude_samples.append((run_dir.name, tel["input_tokens"], tel["cached_tokens"], pct))
        checked += 1
    print(f"  [REPLAY] 全量回放 {checked} 份真实日志，全部满足 0.0 <= cache_hit_pct <= 100.0（0 条越界）")
    for name, inp, cached, pct in claude_samples:
        print(f"    - {name}: total_input={inp}, cached={cached}, cache_hit_pct={pct}%")


if __name__ == "__main__":
    test_m02_evaluator()
    test_r03_evaluator()
    test_cache_hit_pct_unit_cases()
    test_historical_logs_bounded()
    print("\n✅ ALL ARENA EVALUATOR & TELEMETRY REGRESSION CHECKS PASSED")
