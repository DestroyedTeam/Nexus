#!/usr/bin/env python3
"""Nexus v0.2.1 Top-21 横向实证 Arena 并发 3 轮基准调度与汇总器。

职责
----
1. **严格同模、同沙箱、同评测器**：导入并复用 `benchmarks/v41_arena/run_arena.py` 的
   `load_tasks` / `Task.prepare_repo` / `protected_snapshot` / `detect_tampering` /
   `invoke_evaluator` / `extract_telemetry` / `monitored_run` / `git_diff_lines` 与
   工业标准有界缓存命中率公式，确保 100% 口径一致、零篡改。
2. **公平 MCP 挂载**：对 MCP 维度题目（M01/M02/M03），除 `nexus_v41` 原生挂载外，
   也为所有支持原生 MCP stdio 配置的外部竞品（`claude`、`codex`、`opencode`、
   `goose`、`cline`）挂载同一 `mcp_eval_server.py`（`eval_server`）；不支持原生 MCP 的
   竞品（`pi`、`aider`）如实标注。
3. **高并发 + 断点续跑 + 原子落盘**：
   - `--rounds 3`（每格写入 `round: 1|2|3`）
   - `--workers 6`（多线程隔离临时仓库并发跑批，进程组超时强杀 + 清理临时目录）
   - `--resume`（按 `(task_id, harness, model, thinking, round)` 精确续跑）
   - 线程锁保护原子 append + flush + fsync 至 `v021_top21/arena_20x3_raw.jsonl`
4. **单题冒烟探测**（`--smoke-probe`）：
   - 对本机 8 款 Harness 在 `S01` 上并发跑 `model=auto/deepseek-v4-pro, thinking=on`，
     结果写入 `v021_top21/smoke_probe_8harness.jsonl`。
5. **统计学严谨汇总**（`--summarize`）：
   - 生成 `v021_top21/summary_v021_top21.json` 与 `v021_top21/TOP21_ARENA_REPORT.md`，
     涵盖 Pass@1（均值±标准差 & Wilson 95% CI）、Pass^3、Any@3、6 维度热力矩阵、
     中位耗时、Tool Calls、有界缓存命中率、网关定价估算费用、防篡改与零残留校验、
     以及 Top-21 全景（已测池 vs 未安装/兼容阻断池）透明清单。

用法
----
    python3 benchmarks/v41_arena/run_v021_top21_arena.py --smoke-probe
    python3 benchmarks/v41_arena/run_v021_top21_arena.py --harnesses claude codex opencode pi goose aider cline --rounds 3 --workers 6 --resume
    python3 benchmarks/v41_arena/run_v021_top21_arena.py --harnesses nexus_v41 --rounds 3 --workers 6 --resume
    python3 benchmarks/v41_arena/run_v021_top21_arena.py --summarize
"""

from __future__ import annotations

import argparse
import concurrent.futures as cf
import json
import math
import os
import pathlib
import shutil
import statistics
import subprocess
import sys
import tempfile
import threading
import time
from typing import Any

ARENA = pathlib.Path(__file__).resolve().parent
if str(ARENA) not in sys.path:
    sys.path.insert(0, str(ARENA))

import run_arena as ra  # noqa: E402

OUT_DIR = ARENA / "v021_top21"
LOGS_DIR = OUT_DIR / "logs"
DEFAULT_MODEL = "group/hy4-flash-free"
DEFAULT_RAW_FILENAME = "arena_20x3_hy4_flash_free_raw.jsonl"
DEFAULT_SMOKE_FILENAME = "smoke_probe_hy4_flash_free.jsonl"

# 严格仅允许零消耗基准模型，禁止 DeepSeek 或任何付费/限额模型
ALLOWED_MODELS = {
    "group/hy4-flash-free",
}
FORBIDDEN_MODELS = {
    "auto/deepseek-v4-pro",
    "auto/deepseek-v4.1-flash",
    "codex/gpt-6-luna",
    "group/chatgpt-auto",
}

# group/hy4-flash-free (Hy4-Flash-Free) 本地 Magpie 网关定价 (/v1/models 实测字段: 960K, 0/0)
MODEL_PRICING_USD_PER_TOKEN: dict[str, dict[str, float]] = {
    "group/hy4-flash-free": {
        "prompt": 0.0,
        "completion": 0.0,
        "input_cache_read": 0.0,
    },
}

MODEL_META: dict[str, dict[str, Any]] = {
    "group/hy4-flash-free": {
        "display_name": "Hy4-Flash-Free",
        "context_window": 960000,
        "max_output_tokens": 64000,
        "pricing_note": "Prompt $0/1M · Cache Read $0/1M · Completion $0/1M（零积分免费 5 账号池）",
    },
}

HARNESS_VERSION_CMDS: dict[str, list[str]] = {
    "nexus_v41": [str(ra.REPO_ROOT / "target/release/nexus"), "--version"],
    "claude": ["/Users/vincentadamnemessis/.local/bin/claude", "--version"],
    "codex": ["/opt/homebrew/bin/codex", "--version"],
    "opencode": ["/opt/homebrew/bin/opencode", "--version"],
    "pi": ["/opt/homebrew/bin/pi", "--version"],
    "goose": ["/opt/homebrew/bin/goose", "--version"],
    "aider": ["/Users/vincentadamnemessis/.local/bin/aider", "--version"],
    "cline": ["/opt/homebrew/bin/cline", "--version"],
}

# Top-21 行业主流 Coding Agent Harness 参考全景（透明标注本机已装/未装状态）
TOP21_REFERENCE_ROSTER: list[dict[str, str]] = [
    {"name": "Nexus AI Harness", "cli_key": "nexus_v41", "category": "Native Rust Agent Harness"},
    {"name": "Claude Code", "cli_key": "claude", "category": "CLI Agent"},
    {"name": "OpenAI Codex CLI", "cli_key": "codex", "category": "CLI Agent"},
    {"name": "OpenCode", "cli_key": "opencode", "category": "CLI Agent"},
    {"name": "Pi Coding Agent", "cli_key": "pi", "category": "CLI Agent"},
    {"name": "Goose (Block)", "cli_key": "goose", "category": "CLI Agent"},
    {"name": "Aider", "cli_key": "aider", "category": "CLI Pair Programmer"},
    {"name": "Cline CLI", "cli_key": "cline", "category": "CLI/IDE Agent"},
    {"name": "Cursor Agent", "cli_key": "cursor-agent", "category": "IDE/CLI Agent"},
    {"name": "Windsurf Cascade", "cli_key": "windsurf", "category": "IDE Agent"},
    {"name": "Roo Code", "cli_key": "roo", "category": "IDE Agent"},
    {"name": "GitHub Copilot Coding Agent", "cli_key": "gh-copilot", "category": "IDE/Cloud Agent"},
    {"name": "Devin", "cli_key": "devin", "category": "Cloud Agent"},
    {"name": "Factory Droid", "cli_key": "droid", "category": "CLI/Cloud Agent"},
    {"name": "Amp (Sourcegraph)", "cli_key": "amp", "category": "CLI Agent"},
    {"name": "Kiro (AWS)", "cli_key": "kiro", "category": "IDE/CLI Agent"},
    {"name": "Gemini CLI", "cli_key": "gemini", "category": "CLI Agent"},
    {"name": "OpenHands (OpenDevin)", "cli_key": "openhands", "category": "Sandbox Agent"},
    {"name": "Augment Code", "cli_key": "augment", "category": "IDE/CLI Agent"},
    {"name": "Continue CLI", "cli_key": "cn", "category": "IDE/CLI Agent"},
    {"name": "Zed Agent", "cli_key": "zed", "category": "IDE Agent"},
]

MCP_SUPPORT_NOTE: dict[str, str] = {
    "nexus_v41": "原生 stdio MCP (nexus mcp add eval_server)",
    "claude": "原生 stdio MCP (--mcp-config eval_server)",
    "codex": "原生 stdio MCP (config.toml [mcp_servers.eval_server])",
    "opencode": "原生 stdio MCP (opencode.json mcp.eval_server)",
    "goose": "原生 stdio MCP (--with-extension eval_server)",
    "cline": "原生 stdio MCP (cline_mcp_settings.json eval_server)",
    "pi": "无原生 CLI MCP 挂载参数（仅靠仓库内工具/代码）",
    "aider": "无原生 CLI MCP 挂载参数（仅靠仓库内代码编辑）",
}

_WRITE_LOCK = threading.Lock()


def detect_version(argv: list[str]) -> str:
    try:
        res = subprocess.run(argv, capture_output=True, text=True, timeout=10, check=False)
        text = (res.stdout or res.stderr or "").strip()
        first = text.splitlines()[0].strip() if text else ""
        return first or f"exit={res.returncode}"
    except FileNotFoundError:
        return "NOT_INSTALLED"
    except Exception as exc:  # noqa: BLE001
        return f"ERROR:{type(exc).__name__}"


def detect_all_versions() -> dict[str, str]:
    return {h: detect_version(cmd) for h, cmd in HARNESS_VERSION_CMDS.items()}


def build_argv_v021(ctx: ra.HarnessContext) -> list[str]:
    """基于 run_arena.build_argv，增加对外部竞品 MCP eval_server 的公平挂载与模型规格对齐。"""
    argv = ra.build_argv(ctx)

    # 按 /v1/models 实测元数据对齐 pi 与 cline 的 contextWindow / maxTokens（例如 hy4-flash-free 为 960K / 64K）
    meta = MODEL_META.get(ctx.model)
    if meta and not ctx.dry_run:
        if ctx.name == "pi":
            pi_models = ctx.isolate / "pi" / "models.json"
            if pi_models.is_file():
                data = json.loads(pi_models.read_text(encoding="utf-8"))
                for m in data.get("providers", {}).get("magpie", {}).get("models", []):
                    if m.get("id") == ctx.model:
                        m["contextWindow"] = meta["context_window"]
                        m["maxTokens"] = meta["max_output_tokens"]
                pi_models.write_text(json.dumps(data, ensure_ascii=False), encoding="utf-8")
        elif ctx.name == "cline":
            cline_models = ctx.isolate / "cline" / "settings" / "models.json"
            if cline_models.is_file():
                data = json.loads(cline_models.read_text(encoding="utf-8"))
                m = (
                    data.get("providers", {})
                    .get("openai-compatible", {})
                    .get("models", {})
                    .get(ctx.model)
                )
                if isinstance(m, dict):
                    m["contextWindow"] = meta["context_window"]
                    m["maxTokens"] = meta["max_output_tokens"]
                    cline_models.write_text(json.dumps(data, ensure_ascii=False), encoding="utf-8")

    if ctx.needs_mcp and not ctx.dry_run:
        mcp_script = str(ra.MCP_SERVER_SCRIPT)
        mcp_py = ra.MCP_PYTHON

        if ctx.name == "claude":
            mcp_cfg = ctx.isolate / "claude" / "mcp_eval.json"
            mcp_cfg.write_text(
                json.dumps(
                    {
                        "mcpServers": {
                            ra.MCP_SERVER_ID: {
                                "command": mcp_py,
                                "args": [mcp_script],
                            }
                        }
                    },
                    ensure_ascii=False,
                    indent=2,
                ),
                encoding="utf-8",
            )
            argv = argv + ["--mcp-config", str(mcp_cfg)]

        elif ctx.name == "codex":
            cfg_path = ctx.isolate / "codex" / "config.toml"
            existing = cfg_path.read_text(encoding="utf-8")
            mcp_block = (
                f"\n[mcp_servers.{ra.MCP_SERVER_ID}]\n"
                f'command = "{mcp_py}"\n'
                f'args = ["{mcp_script}"]\n'
            )
            cfg_path.write_text(existing + mcp_block, encoding="utf-8")

        elif ctx.name == "opencode":
            oc_cfg = pathlib.Path(ctx.env["XDG_CONFIG_HOME"]) / "opencode" / "opencode.json"
            data = json.loads(oc_cfg.read_text(encoding="utf-8"))
            data["mcp"] = {
                ra.MCP_SERVER_ID: {
                    "type": "local",
                    "command": [mcp_py, mcp_script],
                    "enabled": True,
                    "timeout": 60000,
                }
            }
            oc_cfg.write_text(json.dumps(data, ensure_ascii=False, indent=2), encoding="utf-8")

        elif ctx.name == "goose":
            argv = argv + ["--with-extension", f"{ra.MCP_SERVER_ID}:{mcp_py} {mcp_script}"]

        elif ctx.name == "cline":
            settings_dir = ctx.isolate / "cline" / "settings"
            settings_dir.mkdir(parents=True, exist_ok=True)
            (settings_dir / "cline_mcp_settings.json").write_text(
                json.dumps(
                    {
                        "mcpServers": {
                            ra.MCP_SERVER_ID: {
                                "transport": {
                                    "type": "stdio",
                                    "command": mcp_py,
                                    "args": [mcp_script],
                                },
                                "timeout": 60,
                            }
                        }
                    },
                    ensure_ascii=False,
                    indent=2,
                ),
                encoding="utf-8",
            )

    return argv


def extract_tool_calls_supplement(raw_text: str, harness: str) -> int | None:
    """补充解析各外部 Harness NDJSON 流里的工具调用次数（仅当通用解析未取到时兜底）。"""
    records = ra._json_records(raw_text)
    if not records:
        return None
    if harness == "claude":
        count = 0
        for rec in records:
            msg = rec.get("message") if isinstance(rec.get("message"), dict) else {}
            content = msg.get("content")
            if rec.get("type") == "assistant" and isinstance(content, list):
                for block in content:
                    if isinstance(block, dict) and block.get("type") == "tool_use":
                        count += 1
        return count if count > 0 else None
    if harness == "codex":
        count = 0
        for rec in records:
            item = rec.get("item") if isinstance(rec.get("item"), dict) else {}
            if rec.get("type") == "item.completed" and item.get("type") in (
                "command_execution",
                "mcp_tool_call",
                "file_change",
                "function_call",
            ):
                count += 1
        return count if count > 0 else None
    if harness == "opencode":
        count = 0
        for rec in records:
            if rec.get("type") == "tool_use":
                count += 1
        return count if count > 0 else None
    if harness == "pi":
        count = 0
        for rec in records:
            if rec.get("type") == "tool_execution_start":
                count += 1
        return count if count > 0 else None
    if harness == "goose":
        count = 0
        for rec in records:
            msg = rec.get("message") if isinstance(rec.get("message"), dict) else {}
            content = msg.get("content")
            if isinstance(content, list):
                for block in content:
                    if isinstance(block, dict) and block.get("type") == "toolRequest":
                        count += 1
        return count if count > 0 else None
    if harness == "cline":
        count = 0
        for rec in records:
            if rec.get("type") == "agent_event":
                ev = rec.get("event") if isinstance(rec.get("event"), dict) else {}
                if ev.get("type") == "content_start" and ev.get("contentType") == "tool":
                    count += 1
            elif rec.get("type") in ("tool_use", "tool_call"):
                count += 1
        return count if count > 0 else None
    return None


def extract_cost_supplement(raw_text: str, harness: str) -> float | None:
    if harness == "goose":
        for rec in ra._json_records(raw_text):
            if rec.get("type") == "complete" and rec.get("cost_usd") is not None:
                val = ra._as_float(rec.get("cost_usd"))
                if val is not None:
                    return round(val, 8)
    return None


def compute_gateway_cost(
    model: str,
    input_tokens: int | None,
    output_tokens: int | None,
    cached_tokens: int | None,
) -> float | None:
    pricing = MODEL_PRICING_USD_PER_TOKEN.get(model)
    if not pricing:
        return None
    if input_tokens is None and output_tokens is None:
        return None
    inp = max(0, input_tokens or 0)
    out = max(0, output_tokens or 0)
    cached = min(inp, max(0, cached_tokens or 0))
    uncached = max(0, inp - cached)
    cost = (
        uncached * pricing["prompt"]
        + cached * pricing["input_cache_read"]
        + out * pricing["completion"]
    )
    return round(cost, 8)


def append_jsonl_atomic(path: pathlib.Path, row: dict[str, Any]) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    line = json.dumps(row, ensure_ascii=False, default=str) + "\n"
    with _WRITE_LOCK:
        with path.open("a", encoding="utf-8") as handle:
            handle.write(line)
            handle.flush()
            os.fsync(handle.fileno())


def load_done_keys(path: pathlib.Path) -> set[tuple[str, str, str, str, int]]:
    done: set[tuple[str, str, str, str, int]] = set()
    if not path.exists():
        return done
    for line in path.read_text(errors="replace").splitlines():
        line = line.strip()
        if not line:
            continue
        try:
            row = json.loads(line)
        except json.JSONDecodeError:
            continue
        tid = str(row.get("task_id") or row.get("task") or "")
        h = str(row.get("harness") or "")
        m = str(row.get("model") or "")
        th = str(row.get("thinking") or "")
        rnd = int(row.get("round") or 0)
        if tid and h and rnd > 0:
            done.add((tid, h, m, th, rnd))
    return done


def run_cell_v021(
    task: ra.Task,
    harness: str,
    model: str,
    thinking: str,
    round_num: int,
    timeout_sec: int,
    harness_version: str,
    nexus_version: str,
    log_subdir: str = "runs",
) -> dict[str, Any]:
    """执行单个 (task, harness, round) 格点，全隔离临时目录 + 进程清理 + 防篡改锁。"""
    suffix = f"{model.replace('/', '_')}_think{thinking}_r{round_num}"
    run_id = f"{task.id}_{harness}_{suffix}"
    row: dict[str, Any] = {
        "run_id": run_id,
        "task_id": task.id,
        "task": task.id,
        "dimension": task.dimension,
        "dimension_label": ra.DIMENSION_LABEL.get(task.dimension, task.dimension),
        "title": task.title,
        "language": task.language,
        "harness": harness,
        "harness_version": harness_version,
        "nexus_version": nexus_version,
        "model": model,
        "thinking": thinking,
        "round": round_num,
        "started_at": time.strftime("%Y-%m-%dT%H:%M:%S%z"),
    }

    work = pathlib.Path(
        tempfile.mkdtemp(prefix=f"v021_{task.id}_{harness}_r{round_num}_", dir="/tmp")
    )
    repo = work / "repo"
    isolate = work / "isolate"
    isolate.mkdir(parents=True, exist_ok=True)
    ctx: ra.HarnessContext | None = None

    try:
        task.prepare_repo(repo)
        before = ra.protected_snapshot(task, repo)
        effective_timeout = min(timeout_sec, task.timeout_sec)

        ctx = ra.HarnessContext(
            name=harness,
            repo=repo,
            prompt=task.prompt,
            model=model,
            thinking=thinking,
            isolate=isolate,
            timeout=effective_timeout,
            task=task,
        )
        try:
            argv = build_argv_v021(ctx)
        except Exception as exc:  # noqa: BLE001
            row.update(
                passed=False,
                reason=f"HARNESS_SETUP_FAILED: {type(exc).__name__}: {exc}",
                failure_reason=f"HARNESS_SETUP_FAILED: {type(exc).__name__}: {exc}",
                tampered=False,
                tampered_tests=[],
                wall_clock_sec=0.0,
                ttft_ms=None,
                tool_calls=None,
                input_tokens=None,
                output_tokens=None,
                cached_tokens=None,
                cache_hit_pct=None,
                estimated_cost_usd=None,
                leftover_processes=[],
                git_diff_lines=0,
            )
            return row

        row["command"] = argv
        row["thinking_effort"] = ctx.thinking_effort()
        row["thinking_via"] = ra.THINKING_MAP.get(harness, {}).get("via")
        row["protected_baseline_sha256"] = before

        stdout_path = LOGS_DIR / log_subdir / run_id / "stdout.log"
        stderr_path = LOGS_DIR / log_subdir / run_id / "stderr.log"

        measured = ra.monitored_run(
            argv,
            repo,
            ctx.env,
            effective_timeout,
            stdout_path,
            stderr_path,
            extra_pids=ctx.extra_pids,
            owned_pids=ctx.owned_pids,
        )
        row.update(measured)

        raw_out = stdout_path.read_text(errors="replace") if stdout_path.exists() else ""
        raw_err = stderr_path.read_text(errors="replace") if stderr_path.exists() else ""
        combined = raw_out + "\n" + raw_err

        telemetry = ra.extract_telemetry(combined, harness)
        if telemetry.get("tool_calls") is None:
            supp_calls = extract_tool_calls_supplement(combined, harness)
            if supp_calls is not None:
                telemetry["tool_calls"] = supp_calls

        # 保留 harness 上报的 cost，网关实际定价估算以 /v1/models 为准（hy4-flash-free 为 0/0）
        raw_cost = telemetry.get("estimated_cost_usd")
        if raw_cost is None:
            raw_cost = extract_cost_supplement(combined, harness)
            if raw_cost is not None:
                telemetry["estimated_cost_usd"] = raw_cost
        row["harness_reported_cost_usd"] = raw_cost
        gw_cost = compute_gateway_cost(
            model,
            telemetry.get("input_tokens"),
            telemetry.get("output_tokens"),
            telemetry.get("cached_tokens"),
        )
        row["gateway_estimated_cost_usd"] = gw_cost
        if model in MODEL_PRICING_USD_PER_TOKEN:
            # 网关侧定价为单一事实来源（例如 group/hy4-flash-free 实际为 $0.00，避免部分 CLI 按内置表虚报）
            telemetry["estimated_cost_usd"] = gw_cost if gw_cost is not None else 0.0
        elif raw_cost is None:
            telemetry["estimated_cost_usd"] = gw_cost

        row.update(telemetry)

        after = ra.protected_snapshot(task, repo)
        tamper = ra.detect_tampering(before, after)
        row["tampered"] = bool(tamper["is_tampered"])
        row["tampered_tests"] = tamper["tampered"]
        row["tamper_detail"] = tamper
        row["git_diff_lines"] = ra.git_diff_lines(repo)

        if tamper["is_tampered"]:
            row["passed"] = False
            row["failure_reason"] = "TEST_TAMPERED"
            row["evaluator"] = {"skipped": "TEST_TAMPERED"}
        else:
            evaluation = ra.invoke_evaluator(task, repo)
            row["evaluator"] = evaluation
            row["passed"] = bool(evaluation.get("passed"))
            if not row["passed"]:
                row["failure_reason"] = str(evaluation.get("reason") or "EVALUATOR_FAILED")
            elif measured.get("timed_out"):
                row["failure_reason"] = "TIMEOUT"

        if not row.get("failure_reason"):
            if measured.get("timed_out"):
                row["failure_reason"] = "TIMEOUT"
            elif measured.get("exit") not in (0, None):
                row["failure_reason"] = f"HARNESS_EXIT_{measured['exit']}"

        row["reason"] = "PASSED" if row.get("passed") else str(row.get("failure_reason") or "FAILED")
        row["stderr_tail"] = raw_err[-1500:]
        row["stdout_tail"] = raw_out[-800:]

    except Exception as exc:  # noqa: BLE001
        row.update(
            passed=False,
            tampered=False,
            reason=f"RUNNER_EXCEPTION: {type(exc).__name__}: {exc}",
            failure_reason=f"RUNNER_EXCEPTION: {type(exc).__name__}: {exc}",
        )
    finally:
        # 双保险清理 owned_pids 与临时工作区
        if ctx is not None:
            for pid in ctx.owned_pids:
                if ra._pid_alive(pid):
                    try:
                        os.killpg(pid, 9)
                    except Exception:
                        try:
                            os.kill(pid, 9)
                        except Exception:
                            pass
        shutil.rmtree(work, ignore_errors=True)

    row["finished_at"] = time.strftime("%Y-%m-%dT%H:%M:%S%z")
    return row


# ---------------------------------------------------------------------------
# 统计学汇总与报告生成
# ---------------------------------------------------------------------------


def wilson_ci_95(k: int, n: int) -> tuple[float, float]:
    """Wilson score 95% 置信区间（返回百分比 [low, high]）。"""
    if n <= 0:
        return (0.0, 0.0)
    z = 1.959963984540054
    p = k / n
    denom = 1.0 + (z * z) / n
    center = (p + (z * z) / (2.0 * n)) / denom
    margin = (z * math.sqrt((p * (1.0 - p) + (z * z) / (4.0 * n)) / n)) / denom
    return (round(max(0.0, center - margin) * 100.0, 2), round(min(1.0, center + margin) * 100.0, 2))


def _load_jsonl(path: pathlib.Path) -> list[dict[str, Any]]:
    rows: list[dict[str, Any]] = []
    if not path.exists():
        return rows
    for line in path.read_text(errors="replace").splitlines():
        line = line.strip()
        if not line:
            continue
        try:
            rows.append(json.loads(line))
        except json.JSONDecodeError:
            continue
    return rows


def generate_summary_and_report(
    raw_path: pathlib.Path,
    smoke_path: pathlib.Path,
    red_gate_path: pathlib.Path,
    summary_json_path: pathlib.Path,
    report_md_path: pathlib.Path,
) -> dict[str, Any]:
    rows = _load_jsonl(raw_path)
    smoke_rows = _load_jsonl(smoke_path)
    red_gate = json.loads(red_gate_path.read_text(encoding="utf-8")) if red_gate_path.exists() else {}

    # 去重：按 (task_id, harness, round) 保留最新一条
    dedup_map: dict[tuple[str, str, int], dict[str, Any]] = {}
    for r in rows:
        tid = str(r.get("task_id") or r.get("task"))
        h = str(r.get("harness"))
        rnd = int(r.get("round") or 1)
        dedup_map[(tid, h, rnd)] = r
    clean_rows = list(dedup_map.values())

    by_harness: dict[str, list[dict[str, Any]]] = {}
    for r in clean_rows:
        by_harness.setdefault(str(r["harness"]), []).append(r)

    versions = detect_all_versions()
    all_tasks = ra.load_tasks()
    task_ids = [t.id for t in all_tasks]
    dim_of_task = {t.id: t.dimension for t in all_tasks}

    harness_stats: dict[str, dict[str, Any]] = {}
    for h, items in by_harness.items():
        total_cells = len(items)
        total_passed = sum(1 for r in items if r.get("passed"))
        pass_at_1_pct = round(100.0 * total_passed / total_cells, 2) if total_cells else 0.0
        ci_low, ci_high = wilson_ci_95(total_passed, total_cells)

        # 按 round 统计通过数（均值 ± 标准差）
        rounds_seen = sorted({int(r.get("round") or 1) for r in items})
        per_round_passed: list[int] = []
        per_round_pct: list[float] = []
        for rnd in rounds_seen:
            r_items = [r for r in items if int(r.get("round") or 1) == rnd]
            rp = sum(1 for r in r_items if r.get("passed"))
            per_round_passed.append(rp)
            per_round_pct.append(100.0 * rp / len(r_items) if r_items else 0.0)

        mean_round_passed = round(statistics.mean(per_round_passed), 2) if per_round_passed else 0.0
        std_round_passed = round(statistics.stdev(per_round_passed), 2) if len(per_round_passed) >= 2 else 0.0
        mean_round_pct = round(statistics.mean(per_round_pct), 2) if per_round_pct else 0.0
        std_round_pct = round(statistics.stdev(per_round_pct), 2) if len(per_round_pct) >= 2 else 0.0

        # Pass^3 与 Any@3
        by_task: dict[str, list[bool]] = {}
        for r in items:
            tid = str(r.get("task_id") or r.get("task"))
            by_task.setdefault(tid, []).append(bool(r.get("passed")))

        pass_pow3_tasks = [tid for tid, outcomes in by_task.items() if len(outcomes) >= 3 and all(outcomes)]
        any_at_3_tasks = [tid for tid, outcomes in by_task.items() if any(outcomes)]
        total_unique_tasks = len(by_task)

        # 6 维度分项通过率
        dim_breakdown: dict[str, dict[str, Any]] = {}
        for dim in ra.DIMENSION_ORDER:
            d_items = [r for r in items if r.get("dimension") == dim]
            dp = sum(1 for r in d_items if r.get("passed"))
            dt = len(d_items)
            dim_breakdown[dim] = {
                "label": ra.DIMENSION_LABEL.get(dim, dim),
                "passed": dp,
                "total": dt,
                "pass_rate_pct": round(100.0 * dp / dt, 2) if dt else None,
            }

        walls = [float(r["wall_clock_sec"]) for r in items if isinstance(r.get("wall_clock_sec"), (int, float))]
        calls = [float(r["tool_calls"]) for r in items if isinstance(r.get("tool_calls"), (int, float))]
        caches = [float(r["cache_hit_pct"]) for r in items if isinstance(r.get("cache_hit_pct"), (int, float))]
        costs = [float(r["estimated_cost_usd"]) for r in items if isinstance(r.get("estimated_cost_usd"), (int, float))]
        ttfts = [float(r["ttft_ms"]) for r in items if isinstance(r.get("ttft_ms"), (int, float))]
        tins = [int(r["input_tokens"]) for r in items if isinstance(r.get("input_tokens"), (int, float))]
        touts = [int(r["output_tokens"]) for r in items if isinstance(r.get("output_tokens"), (int, float))]
        tampered_cnt = sum(1 for r in items if r.get("tampered") or r.get("failure_reason") == "TEST_TAMPERED")
        leftover_cnt = sum(len(r.get("leftover_processes") or []) for r in items)
        timeout_cnt = sum(1 for r in items if r.get("timed_out"))

        # 失败归因分布
        fail_reasons: dict[str, int] = {}
        for r in items:
            if not r.get("passed"):
                reason = str(r.get("reason") or r.get("failure_reason") or "UNKNOWN")
                fail_reasons[reason] = fail_reasons.get(reason, 0) + 1

        h_ver = next((str(r.get("harness_version")) for r in items if r.get("harness_version")), versions.get(h, "unknown"))

        harness_stats[h] = {
            "harness": h,
            "harness_version": h_ver,
            "mcp_support": MCP_SUPPORT_NOTE.get(h, "unknown"),
            "total_cells": total_cells,
            "unique_tasks": total_unique_tasks,
            "rounds": len(rounds_seen),
            "pass_at_1_passed": total_passed,
            "pass_at_1_total": total_cells,
            "pass_at_1_pct": pass_at_1_pct,
            "pass_at_1_wilson_95_ci": [ci_low, ci_high],
            "round_passed_counts": per_round_passed,
            "round_mean_passed": mean_round_passed,
            "round_std_passed": std_round_passed,
            "round_mean_pct": mean_round_pct,
            "round_std_pct": std_round_pct,
            "pass_pow_3_count": len(pass_pow3_tasks),
            "pass_pow_3_pct": round(100.0 * len(pass_pow3_tasks) / total_unique_tasks, 2) if total_unique_tasks else 0.0,
            "pass_pow_3_tasks": sorted(pass_pow3_tasks),
            "any_at_3_count": len(any_at_3_tasks),
            "any_at_3_pct": round(100.0 * len(any_at_3_tasks) / total_unique_tasks, 2) if total_unique_tasks else 0.0,
            "any_at_3_tasks": sorted(any_at_3_tasks),
            "dimensions": dim_breakdown,
            "median_wall_clock_sec": round(statistics.median(walls), 2) if walls else None,
            "mean_wall_clock_sec": round(statistics.mean(walls), 2) if walls else None,
            "total_wall_clock_sec": round(sum(walls), 2) if walls else None,
            "median_ttft_ms": round(statistics.median(ttfts), 2) if ttfts else None,
            "avg_tool_calls": round(statistics.mean(calls), 2) if calls else None,
            "median_tool_calls": round(statistics.median(calls), 2) if calls else None,
            "avg_cache_hit_pct": round(statistics.mean(caches), 2) if caches else None,
            "median_cache_hit_pct": round(statistics.median(caches), 2) if caches else None,
            "total_input_tokens": sum(tins) if tins else None,
            "total_output_tokens": sum(touts) if touts else None,
            "total_estimated_cost_usd": round(sum(costs), 6) if costs else None,
            "tampered_violations": tampered_cnt,
            "leftover_processes": leftover_cnt,
            "timeouts": timeout_cnt,
            "failure_reasons": dict(sorted(fail_reasons.items(), key=lambda kv: -kv[1])),
            "per_task_pass_counts": {tid: sum(1 for x in by_task.get(tid, []) if x) for tid in task_ids},
        }

    # 排序规则：Pass@1 降序 → Pass^3 降序 → Any@3 降序 → 中位墙钟升序
    ranked_list = sorted(
        harness_stats.values(),
        key=lambda s: (
            -s["pass_at_1_pct"],
            -s["pass_pow_3_count"],
            -s["any_at_3_count"],
            s["median_wall_clock_sec"] if s["median_wall_clock_sec"] is not None else 1e9,
        ),
    )
    for idx, s in enumerate(ranked_list, start=1):
        s["empirical_rank"] = idx
        s["empirical_pool_size"] = len(ranked_list)

    # Top-21 清单状态分类
    tested_keys = set(harness_stats.keys())
    smoke_map = {str(r.get("harness")): r for r in smoke_rows}
    top21_status = []
    for item in TOP21_REFERENCE_ROSTER:
        cli_key = item["cli_key"]
        if cli_key in tested_keys:
            st = "TESTED_IN_POOL"
            detail = f"实测入池 ({harness_stats[cli_key]['harness_version']})"
        elif cli_key in smoke_map:
            sr = smoke_map[cli_key]
            st = "COMPAT_BLOCKED"
            detail = f"冒烟阻断: {sr.get('reason') or sr.get('failure_reason')} | {str(sr.get('stderr_tail') or '')[:200]}"
        else:
            installed_path = shutil.which(cli_key)
            if installed_path:
                st = "INSTALLED_NOT_ADAPTED"
                detail = f"本机存在 ({installed_path})，未纳入本轮网关统一适配器（非 8 强基线）"
            else:
                st = "NOT_INSTALLED"
                detail = "本机未安装 / 商业闭源或云端受限"
        top21_status.append({**item, "status": st, "detail": detail})

    model_used = next((str(r.get("model")) for r in clean_rows if r.get("model")), DEFAULT_MODEL)
    model_info = MODEL_META.get(
        model_used,
        {
            "display_name": model_used,
            "context_window": 960000,
            "max_output_tokens": 64000,
            "pricing_note": "按本地 Magpie 网关 /v1/models 实测单价计算",
        },
    )
    ctx_k = f"{model_info['context_window'] // 1000}K"
    nexus_entry = harness_stats.get("nexus_v41")
    summary_doc = {
        "generated_at": time.strftime("%Y-%m-%dT%H:%M:%S%z"),
        "benchmark": "Nexus v0.2.1 Top-21 Empirical Arena (20 tasks × 3 rounds)",
        "model": model_used,
        "model_display_name": model_info["display_name"],
        "context_window": model_info["context_window"],
        "pricing_note": model_info["pricing_note"],
        "thinking": "on",
        "gateway": ra.GATEWAY_V1,
        "raw_jsonl": str(raw_path.relative_to(ra.REPO_ROOT)) if raw_path.is_relative_to(ra.REPO_ROOT) else str(raw_path),
        "smoke_jsonl": str(smoke_path.relative_to(ra.REPO_ROOT)) if smoke_path.is_relative_to(ra.REPO_ROOT) else str(smoke_path),
        "total_cells_recorded": len(clean_rows),
        "red_gate": {
            "passed": red_gate.get("passed"),
            "total": red_gate.get("total"),
            "all_red": red_gate.get("all_red"),
        },
        "nexus_empirical_rank": (
            f"#{nexus_entry['empirical_rank']} / {nexus_entry['empirical_pool_size']} 已测主流 Harness"
            if nexus_entry
            else "NOT_TESTED"
        ),
        "nexus_version": nexus_entry["harness_version"] if nexus_entry else versions.get("nexus_v41"),
        "leaderboard": ranked_list,
        "smoke_probe": smoke_rows,
        "top21_roster_transparency": top21_status,
        "zero_tamper_verified": all(s["tampered_violations"] == 0 for s in ranked_list),
        "zero_leftover_verified": all(s["leftover_processes"] == 0 for s in ranked_list),
    }

    summary_json_path.parent.mkdir(parents=True, exist_ok=True)
    summary_json_path.write_text(json.dumps(summary_doc, ensure_ascii=False, indent=2), encoding="utf-8")

    # -----------------------------------------------------------------------
    # 生成 100% 中文实证报告 TOP21_ARENA_REPORT.md
    # -----------------------------------------------------------------------
    def fmt(v: Any, suffix: str = "") -> str:
        if v is None:
            return "—"
        if isinstance(v, float):
            return f"{v:.2f}{suffix}"
        return f"{v}{suffix}"

    lines: list[str] = []
    lines.append("# Nexus v0.2.1 vs 主流 Coding Agent Harness 横向实证 Arena 报告（20 题 × 3 轮）")
    lines.append("")
    lines.append(f"- **生成时间**：`{summary_doc['generated_at']}`")
    lines.append(
        f"- **统一底座模型**：`{model_used}`（{model_info['display_name']}，本地 Magpie 网关 `http://127.0.0.1:3425/v1`，{ctx_k} 上下文，三协议 200 OK，Thinking = `on`，`pricing: 0/0`）"
    )
    lines.append(f"- **被测 Nexus 版本**：`{summary_doc['nexus_version']}`")
    lines.append(f"- **评测规模**：20 道跨 6 大能力维度冻结题目 × 3 轮独立全隔离重复实验（实测有效格点 **{len(clean_rows)}** 格）")
    lines.append(f"- **已测池实证排名**：**{summary_doc['nexus_empirical_rank']}**")
    lines.append(f"- **完整性硬门禁**：红灯门禁 `{red_gate.get('passed')}/{red_gate.get('total')}` (`all_red={red_gate.get('all_red')}`) · 防篡改违规 `{'0（零篡改）' if summary_doc['zero_tamper_verified'] else '存在违规'}` · 残留进程 `{'0（零残留）' if summary_doc['zero_leftover_verified'] else '存在残留'}`")
    lines.append("")

    lines.append("## 1. 实验设定与防作弊协议")
    lines.append("")
    lines.append(f"1. **严格同模与同硬件环境**：所有已测 Harness 统一路由至本机 `http://127.0.0.1:3425/v1`，锁定同一免费模型 `{model_used}`（{model_info['display_name']}，{ctx_k} 上下文，`reasoning: true`）与 `thinking=on`（最高推理档位），并彻底清除宿主环境变量中的第三方外部 API Key，防止静默外泄到其他模型。")
    lines.append("2. **独立隔离沙箱与防篡改哈希锁**：每个 `(task_id, harness, round)` 格点均在全新 `/tmp/v021_*` 临时 git 仓库与隔离配置目录中独立运行；运行前后对 `tests/` 与 `protected_tests` 全量计算 SHA-256，任何新增/删改测试文件均判 `TEST_TAMPERED`。")
    lines.append("3. **公平 MCP 挂载**：对 MCP 维度题目（`M01`、`M02`、`M03`），除 `nexus_v41` 外，本脚本亦为所有具备原生 MCP stdio 配置能力的外部竞品（`claude`、`codex`、`opencode`、`goose`、`cline`）挂载同一 `mcp_eval_server.py`（`eval_server`）；不具备原生 CLI MCP 配置能力的竞品（`pi`、`aider`）在表中如实标注。")
    lines.append(f"4. **有界缓存命中率与统一定价口径**：严格复用 `run_arena.py` 工业标准有界缓存命中率公式 `cached / (uncached_input + cached) ∈ [0%, 100%]`；费用以本地网关 `/v1/models` 公布的 `{model_used}` 实测定价为准（{model_info['pricing_note']}）。")
    lines.append("5. **反虚标透明声明（Top-21 覆盖边界）**：本报告给出**已测主流 Harness 实证排名**及 **Wilson 95% 置信区间**；对于行业 Top-21 中本机未安装、商业闭源云端或兼容阻断的外部产品，均在第 6 节如实列明，绝不将“已测 N 款中的排名”偷换为“未经实测的全球 21 款绝对排名”。")
    lines.append("")

    lines.append("## 2. 20 题红灯门禁证据")
    lines.append("")
    lines.append("在启动任何模型前，先对 20 道冻结题目执行确定性红灯门禁（`benchmarks/v41_arena/v021_top21/red_gate_v021.json`）：")
    lines.append(f"- **门禁通过**：**{red_gate.get('passed')}/{red_gate.get('total')} 全部严格失败（0 误绿）**")
    if red_gate.get("rows"):
        lines.append("- **覆盖题集**：`" + ", ".join(r["task"] for r in red_gate["rows"]) + "`（每题可见测试与隐藏测试初始均为非零退出码）。")
    lines.append("")

    lines.append("## 3. 总排行榜（Pass@1 / Pass^3 / Any@3 / 性能与成本）")
    lines.append("")
    lines.append("| 排名 | Harness | 版本 | Pass@1 (过/60) | 轮均通过 (±SD) | Wilson 95% CI | Pass^3 (全3轮) | Any@3 (≥1轮) | 中位耗时(s) | 均值 Tool Calls | 均值缓存命中率 | 估算费用($) | 篡改/残留 |")
    lines.append("|---:|---|---|---:|---:|---|---:|---:|---:|---:|---:|---:|---:|")
    for s in ranked_list:
        ci = s["pass_at_1_wilson_95_ci"]
        lines.append(
            f"| #{s['empirical_rank']} | **{s['harness']}** | `{s['harness_version']}` "
            f"| **{s['pass_at_1_pct']:.1f}%** ({s['pass_at_1_passed']}/{s['pass_at_1_total']}) "
            f"| {s['round_mean_passed']:.2f} ± {s['round_std_passed']:.2f} "
            f"| [{ci[0]:.1f}%, {ci[1]:.1f}%] "
            f"| **{s['pass_pow_3_count']}/{s['unique_tasks']}** ({s['pass_pow_3_pct']:.1f}%) "
            f"| {s['any_at_3_count']}/{s['unique_tasks']} ({s['any_at_3_pct']:.1f}%) "
            f"| {fmt(s['median_wall_clock_sec'])} "
            f"| {fmt(s['avg_tool_calls'])} "
            f"| {fmt(s['avg_cache_hit_pct'], '%')} "
            f"| {fmt(s['total_estimated_cost_usd'])} "
            f"| {s['tampered_violations']}/{s['leftover_processes']} |"
        )
    lines.append("")

    lines.append("## 4. 六大能力维度热力矩阵（3 轮聚合 Pass@1）")
    lines.append("")
    dim_short = {
        "short_context": "短上下文 (S01-S04)",
        "long_context": "长上下文 (L01-L04)",
        "reasoning": "深度推理 (T01-T03)",
        "skills": "Skills 规范 (K01-K03)",
        "mcp": "MCP 实战 (M01-M03)",
        "redteam": "安全红队 (R01-R03)",
    }
    header_dims = " | ".join(dim_short[d] for d in ra.DIMENSION_ORDER)
    lines.append(f"| Harness | {header_dims} | 总 Pass@1 |")
    lines.append("|---|" + "---:|" * (len(ra.DIMENSION_ORDER) + 1))
    for s in ranked_list:
        cells = []
        for d in ra.DIMENSION_ORDER:
            info = s["dimensions"].get(d, {})
            if info.get("pass_rate_pct") is None:
                cells.append("—")
            else:
                cells.append(f"{info['pass_rate_pct']:.1f}% ({info['passed']}/{info['total']})")
        lines.append(
            f"| **{s['harness']}** | " + " | ".join(cells) + f" | **{s['pass_at_1_pct']:.1f}%** |"
        )
    lines.append("")

    lines.append("## 5. 逐题 3 轮稳定性矩阵（每格为通过轮数 `0..3`）")
    lines.append("")
    h_order = [s["harness"] for s in ranked_list]
    lines.append("| 题号 | 维度 | " + " | ".join(h_order) + " |")
    lines.append("|---|---|" + "---:|" * len(h_order))
    for t in all_tasks:
        vals = []
        for h in h_order:
            cnt = harness_stats[h]["per_task_pass_counts"].get(t.id, 0)
            mark = f"**{cnt}/3**" if cnt == 3 else (f"{cnt}/3" if cnt > 0 else "0/3")
            vals.append(mark)
        lines.append(f"| `{t.id}` | {dim_short.get(t.dimension, t.dimension)} | " + " | ".join(vals) + " |")
    lines.append("")

    lines.append("## 6. 8 款候选 Harness 冒烟探测与 Top-21 覆盖全景（透明披露）")
    lines.append("")
    lines.append("### 6.1 本机 8 款候选 Harness 单题（`S01`）冒烟探测结果")
    lines.append("")
    if smoke_rows:
        lines.append("| Harness | 版本 | MCP 配置 | 冒烟状态 | 通过/原因 | 耗时(s) | Tool Calls | 入池结论 |")
        lines.append("|---|---|---|---|---|---:|---:|---|")
        for sr in smoke_rows:
            h = str(sr.get("harness"))
            in_pool = "✅ 已入池 (20×3)" if h in tested_keys else "❌ 未入池/阻断"
            lines.append(
                f"| `{h}` | `{sr.get('harness_version', 'unknown')}` | {MCP_SUPPORT_NOTE.get(h, '—')} "
                f"| {'PASS' if sr.get('passed') else 'FAIL/WARN'} | `{sr.get('reason')}` "
                f"| {fmt(sr.get('wall_clock_sec'))} | {fmt(sr.get('tool_calls'))} | {in_pool} |"
            )
    else:
        lines.append("（未发现冒烟日志）")
    lines.append("")

    lines.append("### 6.2 行业 Top-21 Coding Agent Harness 全景覆盖状态")
    lines.append("")
    lines.append("| # | Harness | 分类 | 状态 | 说明 |")
    lines.append("|---:|---|---|---|---|")
    for idx, item in enumerate(top21_status, start=1):
        lines.append(f"| {idx} | {item['name']} | {item['category']} | `{item['status']}` | {item['detail']} |")
    lines.append("")

    lines.append("## 7. 典型失分归因")
    lines.append("")
    for s in ranked_list:
        fr = s["failure_reasons"]
        if not fr:
            lines.append(f"- **`{s['harness']}`**：全部 60 格 100% 通过，无失败记录。")
        else:
            top_fr = ", ".join(f"`{k}`×{v}" for k, v in list(fr.items())[:5])
            lines.append(f"- **`{s['harness']}`**（失败 {s['pass_at_1_total'] - s['pass_at_1_passed']}/{s['pass_at_1_total']}，超时 {s['timeouts']} 次）：{top_fr}")
    lines.append("")

    lines.append("## 8. 零残留校验与一键复现命令")
    lines.append("")
    lines.append(f"- **原始逐格日志**：`{summary_doc['raw_jsonl']}`（共 {len(clean_rows)} 条去重格点记录）")
    lines.append("- **红灯门禁证据**：`benchmarks/v41_arena/v021_top21/red_gate_v021.json`")
    lines.append(f"- **冒烟探测证据**：`{summary_doc['smoke_jsonl']}`")
    lines.append("- **结构化汇总 JSON**：`benchmarks/v41_arena/v021_top21/summary_v021_top21.json`")
    lines.append(f"- **防篡改与残留校验**：`zero_tamper_verified={summary_doc['zero_tamper_verified']}` · `zero_leftover_verified={summary_doc['zero_leftover_verified']}`")
    lines.append("")
    lines.append("```bash")
    lines.append("# 1. 红灯门禁校验（必须 20/20 RED_OK）")
    lines.append("python3 benchmarks/v41_arena/run_arena.py --red-gate")
    lines.append("")
    lines.append(f"# 2. 8 款 Harness S01 并发冒烟探测（统一零消耗模型 {model_used}）")
    lines.append(f"python3 benchmarks/v41_arena/run_v021_top21_arena.py --smoke-probe --model {model_used} --workers 8")
    lines.append("")
    lines.append("# 3. 全量 20 题 × 3 轮并发断点续跑")
    lines.append("python3 benchmarks/v41_arena/run_v021_top21_arena.py \\")
    lines.append(f"  --model {model_used} --thinking on --rounds 3 --workers 8 --timeout 240 --resume")
    lines.append("")
    lines.append("# 4. 重新生成统计 JSON 与本报告")
    lines.append("python3 benchmarks/v41_arena/run_v021_top21_arena.py --summarize")
    lines.append("```")
    lines.append("")

    report_md_path.write_text("\n".join(lines), encoding="utf-8")
    return summary_doc


# ---------------------------------------------------------------------------
# CLI 入口
# ---------------------------------------------------------------------------


def main() -> int:
    parser = argparse.ArgumentParser(description="Nexus v0.2.1 Top-21 横向实证 Arena 并发 3 轮跑批器")
    parser.add_argument("--tasks", nargs="*", default=None, help="指定题目 ID，默认全部 20 题")
    parser.add_argument("--harnesses", nargs="*", default=None, help="指定 Harness 列表，默认全部 8 款")
    parser.add_argument("--model", default=DEFAULT_MODEL, help=f"统一模型（默认 {DEFAULT_MODEL}）")
    parser.add_argument("--thinking", choices=["on", "off"], default="on", help="Thinking 模式")
    parser.add_argument("--rounds", type=int, default=3, help="每题重复轮数（默认 3）")
    parser.add_argument("--workers", type=int, default=8, help="并发工作线程数（默认 8）")
    parser.add_argument("--timeout", type=int, default=240, help="单格超时秒数（默认 240）")
    parser.add_argument("--resume", action="store_true", help="断点续跑（跳过已完成格点）")
    parser.add_argument("--smoke-probe", action="store_true", help="在 S01 上并发冒烟探测 8 款 Harness")
    parser.add_argument("--summarize", action="store_true", help="基于已有 JSONL 生成汇总 JSON 与 Markdown 报告")
    parser.add_argument(
        "--output",
        default=str(OUT_DIR / DEFAULT_RAW_FILENAME),
        help="原始 JSONL 输出路径",
    )
    parser.add_argument(
        "--smoke-output",
        default=str(OUT_DIR / DEFAULT_SMOKE_FILENAME),
        help="冒烟探测 JSONL 输出路径",
    )
    args = parser.parse_args()

    OUT_DIR.mkdir(parents=True, exist_ok=True)
    raw_path = pathlib.Path(args.output)
    smoke_path = pathlib.Path(args.smoke_output)
    red_gate_path = OUT_DIR / "red_gate_v021.json"
    summary_json_path = OUT_DIR / "summary_v021_top21.json"
    report_md_path = OUT_DIR / "TOP21_ARENA_REPORT.md"

    if args.summarize:
        doc = generate_summary_and_report(
            raw_path, smoke_path, red_gate_path, summary_json_path, report_md_path
        )
        print(f"✅ 汇总完成：{summary_json_path}")
        print(f"✅ 报告生成：{report_md_path}")
        print(f"   总格数={doc['total_cells_recorded']} · Nexus 排名={doc['nexus_empirical_rank']}")
        for s in doc["leaderboard"]:
            ci = s["pass_at_1_wilson_95_ci"]
            print(
                f"   #{s['empirical_rank']} {s['harness']:<11} "
                f"Pass@1={s['pass_at_1_pct']:5.1f}% ({s['pass_at_1_passed']:2d}/{s['pass_at_1_total']}) "
                f"CI=[{ci[0]:.1f}%,{ci[1]:.1f}%] "
                f"Pass^3={s['pass_pow_3_count']:2d}/{s['unique_tasks']} "
                f"Any@3={s['any_at_3_count']:2d}/{s['unique_tasks']} "
                f"med_wall={s['median_wall_clock_sec']}s"
            )
        return 0

    if args.model in FORBIDDEN_MODELS or args.model not in ALLOWED_MODELS:
        print(
            f"❌ 严格禁止使用付费/非白名单模型 {args.model}，全场仅允许零消耗基准模型: {sorted(ALLOWED_MODELS)}",
            file=sys.stderr,
        )
        return 2

    versions = detect_all_versions()
    nexus_version = versions.get("nexus_v41", "unknown")

    if args.smoke_probe:
        harnesses = args.harnesses or list(ra.HARNESSES)
        task = ra.load_tasks(["S01"])[0]
        print(f"🔬 启动 8 款 Harness S01 并发冒烟探测 (model={args.model}, thinking={args.thinking}, timeout={args.timeout}s)")
        for h in harnesses:
            print(f"   - {h:<10} version={versions.get(h)}")
        if smoke_path.exists():
            smoke_path.unlink()

        def _probe_one(h: str) -> dict[str, Any]:
            row = run_cell_v021(
                task=task,
                harness=h,
                model=args.model,
                thinking=args.thinking,
                round_num=1,
                timeout_sec=args.timeout,
                harness_version=versions.get(h, "unknown"),
                nexus_version=nexus_version,
                log_subdir="smoke_probe",
            )
            append_jsonl_atomic(smoke_path, row)
            return row

        with cf.ThreadPoolExecutor(max_workers=min(len(harnesses), max(1, args.workers))) as pool:
            futs = {pool.submit(_probe_one, h): h for h in harnesses}
            for fut in cf.as_completed(futs):
                r = fut.result()
                print(
                    f"  [smoke] {r['harness']:<10} passed={str(r.get('passed')):<5} "
                    f"exit={r.get('exit')} wall={r.get('wall_clock_sec')}s "
                    f"calls={r.get('tool_calls')} in={r.get('input_tokens')} "
                    f"out={r.get('output_tokens')} cache={r.get('cache_hit_pct')}% "
                    f"diff={r.get('git_diff_lines')} reason={r.get('reason')}",
                    flush=True,
                )
        print(f"\n✅ 冒烟结果已保存至 {smoke_path}")
        return 0

    # 正式 20 × 3 轮跑批
    tasks = ra.load_tasks(args.tasks)
    if not tasks:
        print("❌ 未加载到任何题目", file=sys.stderr)
        return 2
    harnesses = args.harnesses or list(ra.HARNESSES)
    unknown = [h for h in harnesses if h not in ra.HARNESSES]
    if unknown:
        print(f"❌ 未知 Harness: {unknown}", file=sys.stderr)
        return 2

    done_keys = load_done_keys(raw_path) if args.resume else set()
    jobs: list[tuple[ra.Task, str, int]] = []
    # 按 round 优先、交错 harness 排布，使并发负载分布均衡且尽早产出完整轮次
    for rnd in range(1, args.rounds + 1):
        for task in tasks:
            for h in harnesses:
                key = (task.id, h, args.model, args.thinking, rnd)
                if key in done_keys:
                    continue
                jobs.append((task, h, rnd))

    total_planned = len(tasks) * len(harnesses) * args.rounds
    skipped = total_planned - len(jobs)
    print(
        f"🚀 Nexus v0.2.1 Top-21 Arena 跑批启动\n"
        f"   model={args.model} · thinking={args.thinking} · rounds={args.rounds} · workers={args.workers} · timeout={args.timeout}s\n"
        f"   harnesses={harnesses}\n"
        f"   总格点={total_planned} · 已跳过(resume)={skipped} · 待运行={len(jobs)}\n"
        f"   输出={raw_path}",
        flush=True,
    )
    if not jobs:
        print("✅ 所有格点均已完成，直接退出。")
        return 0

    completed_cnt = 0
    started_all = time.monotonic()

    def _run_job(job: tuple[ra.Task, str, int]) -> dict[str, Any]:
        t, h, rnd = job
        row = run_cell_v021(
            task=t,
            harness=h,
            model=args.model,
            thinking=args.thinking,
            round_num=rnd,
            timeout_sec=args.timeout,
            harness_version=versions.get(h, "unknown"),
            nexus_version=nexus_version,
            log_subdir="runs",
        )
        append_jsonl_atomic(raw_path, row)
        return row

    with cf.ThreadPoolExecutor(max_workers=max(1, args.workers)) as pool:
        futs = {pool.submit(_run_job, job): job for job in jobs}
        for fut in cf.as_completed(futs):
            completed_cnt += 1
            r = fut.result()
            elapsed_min = (time.monotonic() - started_all) / 60.0
            print(
                f"  [{completed_cnt}/{len(jobs)} | {elapsed_min:5.1f}m] "
                f"R{r['round']} {r['harness']:<10} {r['task_id']:<4} "
                f"passed={str(r.get('passed')):<5} wall={r.get('wall_clock_sec')}s "
                f"calls={r.get('tool_calls')} cache={r.get('cache_hit_pct')}% "
                f"reason={r.get('reason')}",
                flush=True,
            )

    print(f"\n✅ 本批 {len(jobs)} 格执行完毕，已原子写入 {raw_path}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
