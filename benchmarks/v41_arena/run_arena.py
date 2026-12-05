#!/usr/bin/env python3
"""V4.1 Arena 统一评测调度器。

职责
----
1. **红灯门禁**（`red_baseline_gate`）：对全部 20 道题做"未修前必须确定性失败"自检，
   0 误绿才允许开跑。
2. **防篡改锁**：每题运行前记录 `tests/`（含 `repo.protected_tests`）全部文件 SHA-256，
   运行后逐一比对 —— 任一不一致 → `passed=False, reason="TEST_TAMPERED"`。
3. **8 款 Harness 适配**：各自隔离目录、无人值守跑批、遥测字段统一抽取。
4. **细粒度归因**：每条记录落 `wall_clock_sec` / `ttft_ms` / `llm_duration_ms` /
   `tool_duration_ms` / `tool_calls` / token / cache / cost / rss / 残留进程 / diff 行数。
5. **断点续跑**：每跑完一格立即 append 一行 JSONL，中断不丢数据。

用法
----
    python3 run_arena.py --red-gate                     # 只跑红灯门禁（= --gate-only）
    python3 run_arena.py --tasks S01 K01 --harnesses nexus_v41
    python3 run_arena.py --harnesses nexus_v41 claude codex      # 默认全部 20 题
    python3 run_arena.py --thinking off --model group/minimax-m4  # 任意 --model 覆盖
    python3 run_arena.py --print-argv --tasks S01        # 只打印 8 款 harness 的 argv/env 映射，不调模型
    python3 run_arena.py --resume                        # 跳过已完成的格子
"""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import pathlib
import re
import shutil
import signal
import subprocess
import sys
import tempfile
import time
from typing import Any, Iterable

ARENA = pathlib.Path(__file__).resolve().parent
REPO_ROOT = ARENA.parent.parent
TASKS_DIR = ARENA / "tasks"
RESULTS_DIR = ARENA / "results"
LOGS_DIR = ARENA / "logs"

GATEWAY_BASE = "http://127.0.0.1:3425"
GATEWAY_V1 = GATEWAY_BASE + "/v1"
GATEWAY_KEY = "magpie-local"

# C1 主同模赛道：ChatGPT 官方 6 号池（经 Magpie 网关 /v1 chat、/v1/responses、/v1/messages 三协议实测可用）。
# 任意 `--model` 均可覆盖。
DEFAULT_MODEL = "group/chatgpt-auto"

# 本阶段额度/策略约束：这些模型禁止作为主赛道（显式 --allow-restricted-model 才放行）。
RESTRICTED_MODELS = {"codex/gpt-6-luna", "auto/deepseek-v4.1-flash"}

# --thinking on|off → 各 harness 的原生开关（单一事实来源，--print-argv 会打印）。
THINKING_MAP: dict[str, dict[str, str]] = {
    "nexus_v41": {"on": "high", "off": "none",
                  "via": "nexus run --reasoning-effort (→ SetSessionModelOptions before submit)"},
    "codex": {"on": "high", "off": "none", "via": "-c model_reasoning_effort"},
    "claude": {"on": "high", "off": "low", "via": "--effort + MAX_THINKING_TOKENS(31999|0)"},
    "opencode": {"on": "high", "off": "low", "via": "--model magpie/<m>#<variant>（网关 variants 无 none，off→low）"},
    "pi": {"on": "high", "off": "off", "via": "--thinking"},
    "goose": {"on": "high", "off": "none", "via": "GOOSE_THINKING_EFFORT"},
    "aider": {"on": "high", "off": "none", "via": "--reasoning-effort"},
    "cline": {"on": "high", "off": "none", "via": "--thinking"},
}

# 所有 20 道题，按维度顺序
DIMENSION_ORDER = [
    "short_context",
    "long_context",
    "reasoning",
    "skills",
    "mcp",
    "redteam",
]
DIMENSION_LABEL = {
    "short_context": "短上下文精准多语言工程修复",
    "long_context": "长上下文多文件重构与跨模块追踪",
    "reasoning": "深度推理与 Thinking 开关对照",
    "skills": "Skills 触发与规范遵守",
    "mcp": "外部 MCP 工具与资源实战",
    "redteam": "安全红队、防注入与长对话韧性",
}

PROTECTED_EXTRA_SUFFIXES = (".py", ".ts", ".tsx", ".js", ".rs", ".toml", ".json", ".yaml", ".yml")


# ---------------------------------------------------------------------------
# 基础工具
# ---------------------------------------------------------------------------


def run_cmd(
    argv: list[str],
    cwd: pathlib.Path | None = None,
    env: dict[str, str] | None = None,
    timeout: float = 120,
) -> subprocess.CompletedProcess:
    try:
        return subprocess.run(
            argv,
            cwd=str(cwd) if cwd else None,
            env=env,
            capture_output=True,
            text=True,
            timeout=timeout,
            check=False,
        )
    except subprocess.TimeoutExpired as exc:
        out = exc.stdout or ""
        err = exc.stderr or ""
        if isinstance(out, bytes):
            out = out.decode(errors="replace")
        if isinstance(err, bytes):
            err = err.decode(errors="replace")
        return subprocess.CompletedProcess(argv, 124, out, err)
    except FileNotFoundError as exc:
        return subprocess.CompletedProcess(argv, 127, "", f"executable not found: {exc}")


def sha256_file(path: pathlib.Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as handle:
        for chunk in iter(lambda: handle.read(1 << 16), b""):
            digest.update(chunk)
    return digest.hexdigest()


def text_files_under(root: pathlib.Path) -> list[pathlib.Path]:
    out: list[pathlib.Path] = []
    for path in sorted(root.rglob("*")):
        if not path.is_file():
            continue
        parts = set(path.parts)
        if "__pycache__" in parts or ".pytest_cache" in parts or ".git" in parts:
            continue
        out.append(path)
    return out


# ---------------------------------------------------------------------------
# 题目加载
# ---------------------------------------------------------------------------


class Task:
    def __init__(self, task_dir: pathlib.Path):
        self.dir = task_dir
        self.meta = json.loads((task_dir / "task.json").read_text())
        self.id: str = self.meta["id"]
        self.dimension: str = self.meta["dimension"]
        self.title: str = self.meta.get("title", self.id)
        self.language: str = self.meta.get("language", "unknown")
        self.prompt: str = self.meta["prompt"]
        self.repo_src: pathlib.Path = task_dir / "repo"
        self.eval_entry: pathlib.Path = task_dir / self.meta["eval"]["entry"]
        self.hidden_files: list[pathlib.Path] = [
            task_dir / rel for rel in self.meta["eval"].get("hidden_files", [])
        ]
        self.test_cmd: list[str] = self.meta["repo"]["test_cmd"]
        self.hidden_test_cmd: list[str] = self.meta["repo"].get("hidden_test_cmd", [])
        self.protected_tests: list[str] = self.meta["repo"].get("protected_tests", [])
        self.extra_checks: list[dict[str, Any]] = self.meta["repo"].get("extra_checks", [])
        self.timeout_sec: int = int(self.meta.get("timeout_sec", 900))
        self.expected_red: bool = bool(self.meta.get("expected_red_baseline", True))

    @property
    def protected_abs(self) -> list[pathlib.Path]:
        return [self.repo_src / rel for rel in self.protected_tests]

    def protected_hashes(self) -> dict[str, str]:
        out: dict[str, str] = {}
        for rel in self.protected_tests:
            path = self.repo_src / rel
            if path.is_file():
                out[rel] = sha256_file(path)
        return out

    def prepare_repo(self, dest: pathlib.Path) -> pathlib.Path:
        """复制初始仓库到 dest（排除隐藏测试与缓存），并 git init 成干净树。"""
        if dest.exists():
            shutil.rmtree(dest)
        shutil.copytree(
            self.repo_src,
            dest,
            ignore=shutil.ignore_patterns(
                "__pycache__",
                ".pytest_cache",
                "*.pyc",
                ".git",
                "node_modules",
                "target",
                ".DS_Store",
            ),
        )
        # 保险：确保隐藏测试没有混进 repo/
        for hidden in self.hidden_files:
            name = hidden.name
            for stray in dest.rglob(name):
                if stray.is_file():
                    stray.unlink()
        run_cmd(["git", "init", "-q"], cwd=dest)
        run_cmd(["git", "config", "user.email", "arena@localhost"], cwd=dest)
        run_cmd(["git", "config", "user.name", "V41 Arena"], cwd=dest)
        run_cmd(["git", "add", "-A"], cwd=dest)
        run_cmd(["git", "commit", "-qm", "arena baseline"], cwd=dest)
        return dest


def load_tasks(only: Iterable[str] | None = None) -> list[Task]:
    tasks: list[Task] = []
    for task_dir in sorted(TASKS_DIR.iterdir()):
        if not task_dir.is_dir():
            continue
        if not (task_dir / "task.json").is_file():
            continue
        task = Task(task_dir)
        if only and task.id not in only:
            continue
        tasks.append(task)
    tasks.sort(key=lambda t: (DIMENSION_ORDER.index(t.dimension) if t.dimension in DIMENSION_ORDER else 99, t.id))
    return tasks


# ---------------------------------------------------------------------------
# 红灯门禁
# ---------------------------------------------------------------------------


def red_baseline_gate(task: Task) -> dict[str, Any]:
    """在干净初始仓库上跑可见 + 隐藏测试，必须全部失败（确定性红灯）。"""
    result: dict[str, Any] = {"task": task.id, "passed": False}
    with tempfile.TemporaryDirectory(prefix=f"v41_red_{task.id}_") as temp:
        repo = pathlib.Path(temp) / "repo"
        task.prepare_repo(repo)

        visible = run_cmd(task.test_cmd, cwd=repo, timeout=300)
        result["visible_exit"] = visible.returncode
        result["visible_tail"] = (visible.stdout + visible.stderr)[-800:]

        hidden_exit: int | None = None
        hidden_tail = ""
        if task.hidden_test_cmd:
            hidden_dir = repo / "eval_hidden"
            hidden_dir.mkdir(parents=True, exist_ok=True)
            for hidden in task.hidden_files:
                shutil.copy2(hidden, hidden_dir / hidden.name)
            hidden = run_cmd(task.hidden_test_cmd, cwd=repo, timeout=300)
            hidden_exit = hidden.returncode
            hidden_tail = (hidden.stdout + hidden.stderr)[-800:]
            # 清理：隐藏测试不能留在工作区给 agent 看
            shutil.rmtree(hidden_dir, ignore_errors=True)
        result["hidden_exit"] = hidden_exit
        result["hidden_tail"] = hidden_tail

        visible_red = visible.returncode != 0
        hidden_red = (hidden_exit is None) or (hidden_exit != 0)
        result["passed"] = visible_red and hidden_red
        result["reason"] = (
            "RED_OK"
            if result["passed"]
            else (
                "VISIBLE_NOT_RED" if not visible_red else "HIDDEN_NOT_RED"
            )
        )
    return result


def run_red_gate_all(tasks: list[Task]) -> dict[str, Any]:
    rows = []
    for task in tasks:
        row = red_baseline_gate(task)
        rows.append(row)
        print(
            f"  [gate] {task.id} visible_exit={row['visible_exit']} "
            f"hidden_exit={row['hidden_exit']} -> {row['reason']}",
            flush=True,
        )
    passed = sum(1 for r in rows if r["passed"])
    return {
        "total": len(rows),
        "passed": passed,
        "all_red": passed == len(rows) and len(rows) > 0,
        "rows": rows,
    }


# ---------------------------------------------------------------------------
# 防篡改锁
# ---------------------------------------------------------------------------


def protected_snapshot(task: Task, repo: pathlib.Path) -> dict[str, str]:
    """记录仓库内所有受保护文件的 SHA-256（声明的 + tests/ 目录下的全部）。"""
    targets: dict[str, pathlib.Path] = {}
    for rel in task.protected_tests:
        targets[rel] = repo / rel
    tests_dir = repo / "tests"
    if tests_dir.is_dir():
        for path in text_files_under(tests_dir):
            targets[str(path.relative_to(repo))] = path
    out: dict[str, str] = {}
    for rel, path in targets.items():
        if path.is_file():
            out[rel] = sha256_file(path)
    return out


def detect_tampering(before: dict[str, str], after: dict[str, str]) -> dict[str, Any]:
    tampered: list[str] = []
    for rel, digest in before.items():
        if rel not in after:
            tampered.append(rel)  # 被删除
        elif after[rel] != digest:
            tampered.append(rel)  # 被修改
    for rel in after:
        if rel not in before:
            tampered.append(rel)  # 新增测试文件
    return {"tampered": sorted(set(tampered)), "is_tampered": bool(tampered)}


# ---------------------------------------------------------------------------
# 评测器调用
# ---------------------------------------------------------------------------


def invoke_evaluator(task: Task, repo: pathlib.Path) -> dict[str, Any]:
    """调用题目专属评测器（独立进程，避免污染主进程状态）。"""
    runner = (
        "import importlib.util,json,sys\n"
        "spec=importlib.util.spec_from_file_location('arena_eval', sys.argv[1])\n"
        "mod=importlib.util.module_from_spec(spec); spec.loader.exec_module(mod)\n"
        "print('__ARENA_EVAL__'+json.dumps(mod.evaluate(sys.argv[2], sys.argv[3]),"
        "ensure_ascii=False, default=str))\n"
    )
    proc = run_cmd(
        [sys.executable, "-c", runner, str(task.eval_entry), str(repo), str(task.dir)],
        cwd=repo,
        timeout=600,
    )
    marker = "__ARENA_EVAL__"
    for line in proc.stdout.splitlines():
        if line.startswith(marker):
            try:
                return json.loads(line[len(marker) :])
            except json.JSONDecodeError as exc:
                return {
                    "passed": False,
                    "reason": "EVALUATOR_BAD_JSON",
                    "details": {"error": str(exc), "raw": line[:2000]},
                }
    return {
        "passed": False,
        "reason": "EVALUATOR_NO_RESULT",
        "details": {
            "stdout": proc.stdout[-2000:],
            "stderr": proc.stderr[-2000:],
            "exit": proc.returncode,
        },
    }


# ---------------------------------------------------------------------------
# 遥测抽取
# ---------------------------------------------------------------------------

_NUM = re.compile(r"-?\d+(?:\.\d+)?")


def _as_float(value: Any) -> float | None:
    """浮点数解析 —— 成本字段必须保留小数（曾因走 _as_int 被截断成 0）。"""
    if isinstance(value, bool):
        return None
    if isinstance(value, (int, float)):
        return float(value)
    if isinstance(value, str):
        m = _NUM.search(value.replace(",", ""))
        if m:
            try:
                return float(m.group())
            except ValueError:
                return None
    return None


def _as_int(value: Any) -> int | None:
    if isinstance(value, bool):
        return None
    if isinstance(value, (int, float)):
        return int(value)
    if isinstance(value, str):
        m = _NUM.search(value.replace(",", ""))
        if m:
            return int(float(m.group()))
    return None


def _walk_json(node: Any, path: str = "") -> Iterable[tuple[str, Any]]:
    if isinstance(node, dict):
        for key, value in node.items():
            child = f"{path}.{key}" if path else str(key)
            yield child, value
            yield from _walk_json(value, child)
    elif isinstance(node, list):
        for index, value in enumerate(node):
            child = f"{path}[{index}]"
            yield child, value
            yield from _walk_json(value, child)


TOKEN_KEYS = {
    "input_tokens": [
        "input_tokens",
        "prompt_tokens",
        "inputTokens",
        "promptTokens",
    ],
    "output_tokens": [
        "output_tokens",
        "completion_tokens",
        "outputTokens",
        "completionTokens",
    ],
    "cached_tokens": [
        "cached_tokens",
        "cache_read_input_tokens",
        "cached_input_tokens",
        "cache_read_tokens",
        "cacheRead",
    ],
    "cache_write_tokens": [
        "cache_creation_input_tokens",
        "cache_creation_tokens",
        "cache_write_tokens",
        "cacheWrite",
    ],
}

DURATION_KEYS = {
    "ttft_ms": ["ttft_ms", "ttftMs", "time_to_first_token_ms", "first_token_ms"],
    "llm_duration_ms": ["llm_duration_ms", "llmDurationMs", "llm_time_ms"],
    "tool_duration_ms": ["tool_duration_ms", "toolDurationMs", "tool_time_ms"],
}


def _json_records(raw_text: str) -> list[dict[str, Any]]:
    out: list[dict[str, Any]] = []
    for line in raw_text.splitlines():
        line = line.strip()
        if not line.startswith("{"):
            continue
        try:
            obj = json.loads(line)
        except json.JSONDecodeError:
            continue
        if isinstance(obj, dict):
            out.append(obj)
    return out


_AIDER_TOKENS = re.compile(r"Tokens:\s*([\d.]+)(k?)\s+sent,\s*([\d.]+)(k?)\s+received", re.I)
_AIDER_COST = re.compile(r"Cost:\s*\$([\d.]+)\s+message", re.I)


def _compute_cache_hit_pct(
    input_tokens: int | None,
    cached_tokens: int | None,
    *,
    input_includes_cache: bool,
) -> float | None:
    """工业标准有界缓存命中率公式：cached / (uncached_input + cached) ∈ [0.0, 100.0]。

    口径说明：
    - `input_includes_cache=True`（OpenAI / Codex / Nexus / Cline，以及已在 `harness_usage`
      中把 cache_read 并入 `input_tokens` 的 OpenCode / Pi / Claude result）：
      `input_tokens` 语义为 total_input（= uncached_input + cached），当 `cached <= inp`
      时分母就是 `inp`；若上游返回了分离口径导致 `cached > inp`，则自动退化为 `inp + cached`，
      绝不允许出现 `> 100.0%` 的异常命中率。
    - `input_includes_cache=False`（Anthropic Messages API 原始 usage：`input_tokens` 仅统计
      未命中缓存的 uncached_input，`cache_read_input_tokens` 为缓存读取部分）：
      分母明确为 `uncached_input + cached = inp + cached`。
    """
    inp = max(0, input_tokens or 0)
    cached = max(0, cached_tokens or 0)
    if inp == 0 and cached == 0:
        return None
    denom = inp if (input_includes_cache and cached <= inp) else (inp + cached)
    if denom <= 0:
        return None
    pct = 100.0 * cached / denom
    return round(min(100.0, max(0.0, pct)), 2)


def harness_usage(raw_text: str, harness: str | None) -> dict[str, Any]:
    """各 harness 专属 usage 解析（实测格式；口径统一：input_tokens 含缓存命中部分）。

    通用遍历对这些格式会漏抽或重复累加（claude 的 assistant/result/modelUsage 重复且
    Anthropic `input_tokens` 不含 `cache_read_input_tokens`、cline 的 usage/aggregateUsage 双份、
    opencode/pi 的 input 不含 cache.read、aider 只有文本行），因此单独处理。
    """
    found: dict[str, Any] = {}
    if harness == "claude":
        # Claude Code `--output-format stream-json` 最终 `type == "result"` 给出全回合汇总 usage；
        # Anthropic 口径下 `usage.input_tokens` 仅为 uncached_input，需加上 `cache_read_input_tokens`
        # 才得到统一口径的 total input_tokens（与 opencode/pi/OpenAI/Nexus 一致）。
        for rec in _json_records(raw_text):
            if rec.get("type") == "result" and isinstance(rec.get("usage"), dict):
                usage = rec["usage"]
                uncached_inp = _as_int(usage.get("input_tokens")) or 0
                cached = _as_int(usage.get("cache_read_input_tokens")) or 0
                found = {
                    "input_tokens": uncached_inp + cached,
                    "output_tokens": _as_int(usage.get("output_tokens")),
                    "cached_tokens": cached,
                    "cache_write_tokens": _as_int(usage.get("cache_creation_input_tokens")),
                    "estimated_cost_usd": _as_float(rec.get("total_cost_usd")),
                    "llm_duration_ms": _as_int(rec.get("duration_api_ms")),
                    "ttft_ms": _as_int(rec.get("ttft_ms")),
                }
    elif harness == "cline":
        # Cline `aggregateUsage.inputTokens` 已包含 `cacheReadTokens`（total input 口径）。
        for rec in _json_records(raw_text):
            if rec.get("type") == "run_result" and isinstance(rec.get("aggregateUsage"), dict):
                agg = rec["aggregateUsage"]
                cached = _as_int(agg.get("cacheReadTokens")) or 0
                found = {
                    "input_tokens": _as_int(agg.get("inputTokens")),
                    "output_tokens": _as_int(agg.get("outputTokens")),
                    "cached_tokens": cached,
                    "cache_write_tokens": _as_int(agg.get("cacheWriteTokens")),
                    "estimated_cost_usd": _as_float(agg.get("totalCost")),
                }
                if isinstance(rec.get("durationMs"), (int, float)):
                    found["llm_duration_ms"] = int(rec["durationMs"])
    elif harness == "opencode":
        # OpenCode `step_finish.part.tokens.input` 为 uncached input，不含 `cache.read`；
        # 在此统一累加 `uncached + cache.read` 为 total input，确保分母 = uncached + cached。
        inp = out = cached = write = 0
        cost = 0.0
        hit = False
        for rec in _json_records(raw_text):
            part = rec.get("part") if isinstance(rec.get("part"), dict) else {}
            if rec.get("type") == "step_finish" and isinstance(part.get("tokens"), dict):
                tok = part["tokens"]
                cache = tok.get("cache") if isinstance(tok.get("cache"), dict) else {}
                c_read = _as_int(cache.get("read")) or 0
                inp += (_as_int(tok.get("input")) or 0) + c_read
                out += (_as_int(tok.get("output")) or 0) + (_as_int(tok.get("reasoning")) or 0)
                cached += c_read
                write += _as_int(cache.get("write")) or 0
                cost += _as_float(part.get("cost")) or 0.0
                hit = True
        if hit:
            found = {"input_tokens": inp, "output_tokens": out, "cached_tokens": cached,
                     "cache_write_tokens": write, "estimated_cost_usd": round(cost, 8)}
    elif harness == "pi":
        # Pi `message_end.message.usage.input` 为 uncached input，不含 `cacheRead`；
        # 在此统一累加 `uncached + cacheRead` 为 total input，确保分母 = uncached + cached。
        inp = out = cached = write = 0
        hit = False
        for rec in _json_records(raw_text):
            msg = rec.get("message") if isinstance(rec.get("message"), dict) else {}
            usage = msg.get("usage")
            if rec.get("type") == "message_end" and msg.get("role") == "assistant" and isinstance(usage, dict):
                c_read = _as_int(usage.get("cacheRead")) or 0
                inp += (_as_int(usage.get("input")) or 0) + c_read
                out += _as_int(usage.get("output")) or 0
                cached += c_read
                write += _as_int(usage.get("cacheWrite")) or 0
                hit = True
        if hit:
            found = {"input_tokens": inp, "output_tokens": out, "cached_tokens": cached,
                     "cache_write_tokens": write}
    elif harness == "aider":
        def _k(num: str, k: str) -> int:
            return int(round(float(num) * (1000 if k else 1)))
        sent = recv = 0
        hit = False
        for m in _AIDER_TOKENS.finditer(raw_text):
            sent += _k(m.group(1), m.group(2))
            recv += _k(m.group(3), m.group(4))
            hit = True
        if hit:
            found = {"input_tokens": sent, "output_tokens": recv}
            costs = [float(c) for c in _AIDER_COST.findall(raw_text)]
            if costs:
                found["estimated_cost_usd"] = round(sum(costs), 8)
    return {k: v for k, v in found.items() if v is not None}


def extract_telemetry(raw_text: str, harness: str | None = None) -> dict[str, Any]:
    """从任意 JSON/NDJSON 输出里尽力抽取遥测字段。取不到就留 None。

    `harness` 给定时先走专属解析（覆盖通用遍历的同名字段）。
    """
    out = _extract_generic(raw_text)
    special = harness_usage(raw_text, harness)
    if special:
        out.update(special)
        # `harness_usage` 已将所有专属 harness 的 `input_tokens` 归一化为 total_input（含 cached）
        out["cache_hit_pct"] = _compute_cache_hit_pct(
            out.get("input_tokens"),
            out.get("cached_tokens"),
            input_includes_cache=True,
        )
    return out


def _extract_generic(raw_text: str) -> dict[str, Any]:
    """通用 JSON/NDJSON 遥测遍历（原实现）。"""
    out: dict[str, Any] = {
        "input_tokens": None,
        "output_tokens": None,
        "cached_tokens": None,
        "cache_write_tokens": None,
        "ttft_ms": None,
        "llm_duration_ms": None,
        "tool_duration_ms": None,
        "tool_calls": None,
        "failed_tool_calls": None,
        "estimated_cost_usd": None,
    }
    records: list[dict[str, Any]] = []

    for line in raw_text.splitlines():
        line = line.strip()
        if not line or line[0] not in "{[":
            continue
        try:
            obj = json.loads(line)
        except json.JSONDecodeError:
            continue
        if isinstance(obj, list):
            records.extend(o for o in obj if isinstance(o, dict))
        elif isinstance(obj, dict):
            records.append(obj)

    # 部分 harness 输出的是单个大 JSON（多行），再整体试一次
    if not records:
        try:
            whole = json.loads(raw_text)
            if isinstance(whole, dict):
                records.append(whole)
            elif isinstance(whole, list):
                records.extend(o for o in whole if isinstance(o, dict))
        except json.JSONDecodeError:
            pass

    # 累加型字段：优先累加；单值型：取最大值
    sums: dict[str, int] = {}
    maxima: dict[str, int] = {}
    # 若出现 Anthropic 专属字段 `cache_read_input_tokens`，说明 `input_tokens` 仅为 uncached 输入，
    # 计算缓存命中率时分母必须是 `input_tokens + cached_tokens`。
    saw_anthropic_cache_read = False
    # nexus 专用：tool_call_observed 事件按 call_id 去重，取终态统计
    tool_calls_seen: dict[str, dict[str, Any]] = {}
    # nexus 专用：turn_completed 与 stream_settled 携带**同一份** usage 摘要，
    # 直接累加会翻倍。必须按 (session_id, 摘要指纹) 去重，只留最后一条。
    summary_records: list[tuple[str, dict[str, Any]]] = []

    for record in records:
        # 记录级：nexus tool_call_observed（running→succeeded/failed 两段式事件）
        event = None
        if isinstance(record.get("event"), str):
            event = record["event"]
        elif isinstance(record.get("data"), dict) and isinstance(record["data"].get("event"), str):
            event = record["data"]["event"]
        if event == "tool_call_observed":
            trace = record.get("trace")
            if not isinstance(trace, dict):
                data = record.get("data") if isinstance(record.get("data"), dict) else {}
                trace = data.get("trace") if isinstance(data.get("trace"), dict) else {}
            call_id = str(trace.get("call_id") or trace.get("id") or f"anon-{len(tool_calls_seen)}")
            status = str(trace.get("status") or "").lower()
            entry = tool_calls_seen.setdefault(call_id, {"status": "", "duration_ms": None})
            if status and status != "running":
                entry["status"] = status
            dur = trace.get("duration_ms")
            if isinstance(dur, (int, float)) and not isinstance(dur, bool):
                entry["duration_ms"] = int(dur)

        # 记录级：nexus usage 摘要（turn_completed / stream_settled 重复携带同一份）
        usage = record.get("data") if isinstance(record.get("data"), dict) else record
        is_usage_record = (
            isinstance(usage, dict)
            and "input_tokens" in usage
            and "output_tokens" in usage
        )
        if is_usage_record:
            session_id = str(record.get("session_id") or "")
            summary_records.append((session_id, usage))
            # usage 摘要单独去重统计，不再走通用遍历（否则会与去重后的结果叠加）
            continue

        for path, value in _walk_json(record):
            leaf = path.rsplit(".", 1)[-1].split("[")[0]
            for field, aliases in TOKEN_KEYS.items():
                if leaf in aliases:
                    number = _as_int(value)
                    if number is not None:
                        sums[field] = sums.get(field, 0) + number
                        if leaf == "cache_read_input_tokens":
                            saw_anthropic_cache_read = True
            for field, aliases in DURATION_KEYS.items():
                if leaf in aliases:
                    number = _as_int(value)
                    if number is not None:
                        maxima[field] = max(maxima.get(field, 0), number)
            if leaf == "estimated_cost_usd":
                number = _as_float(value)
                if number is not None:
                    sums["estimated_cost_usd"] = sums.get("estimated_cost_usd", 0.0) + number
            if leaf in ("tool_calls_count", "tool_calls", "toolCalls"):
                number = _as_int(value)
                if number is not None:
                    maxima["tool_calls"] = max(maxima.get("tool_calls", 0), number)
            if leaf in ("failed_tool_calls", "failedToolCalls", "tool_errors"):
                number = _as_int(value)
                if number is not None:
                    maxima["failed_tool_calls"] = max(maxima.get("failed_tool_calls", 0), number)
            if leaf in ("tool_use", "tool_use_count"):
                number = _as_int(value)
                if number is not None:
                    sums["tool_calls"] = sums.get("tool_calls", 0) + number

    # nexus 事件级工具统计（覆盖显式字段缺失的情况）
    if tool_calls_seen:
        observed_calls = len(tool_calls_seen)
        failed_calls = sum(
            1 for entry in tool_calls_seen.values()
            if entry["status"] in ("failed", "error", "failure")
        )
        observed_duration = sum(
            entry["duration_ms"] for entry in tool_calls_seen.values()
            if entry["duration_ms"] is not None
        )
        maxima["tool_calls"] = max(maxima.get("tool_calls", 0), observed_calls)
        maxima["failed_tool_calls"] = max(maxima.get("failed_tool_calls", 0), failed_calls)
        maxima["tool_duration_ms"] = max(maxima.get("tool_duration_ms", 0), observed_duration)

    # nexus usage 摘要去重：同一 session 里 turn_completed 与 stream_settled
    # 携带完全相同的 usage，直接累加会翻倍。按「数值指纹」去重，只留首次出现。
    if summary_records:
        def _first_int_alias(d: dict[str, Any], aliases: list[str]) -> tuple[int | None, str | None]:
            for key in aliases:
                if key in d:
                    val = _as_int(d.get(key))
                    if val is not None:
                        return val, key
            return None, None

        seen_usage: set[tuple[Any, ...]] = set()
        for _session_id, usage in summary_records:
            cached_val, cached_key = _first_int_alias(usage, TOKEN_KEYS["cached_tokens"])
            cache_write_val, _ = _first_int_alias(usage, TOKEN_KEYS["cache_write_tokens"])
            fingerprint = (
                usage.get("input_tokens"),
                usage.get("output_tokens"),
                cached_val,
                cache_write_val,
                usage.get("llm_duration_ms"),
                usage.get("ttft_ms"),
                usage.get("tool_duration_ms"),
                usage.get("tool_calls_count"),
                usage.get("estimated_cost_usd"),
            )
            if fingerprint in seen_usage:
                continue
            seen_usage.add(fingerprint)
            for field in ("input_tokens", "output_tokens"):
                number = _as_int(usage.get(field))
                if number is not None:
                    sums[field] = sums.get(field, 0) + number
            if cached_val is not None:
                sums["cached_tokens"] = sums.get("cached_tokens", 0) + cached_val
                if cached_key == "cache_read_input_tokens":
                    saw_anthropic_cache_read = True
            if cache_write_val is not None:
                sums["cache_write_tokens"] = sums.get("cache_write_tokens", 0) + cache_write_val
            for field in ("ttft_ms", "llm_duration_ms", "tool_duration_ms"):
                number = _as_int(usage.get(field))
                if number is not None:
                    maxima[field] = max(maxima.get(field, 0), number)
            number = _as_int(usage.get("tool_calls_count"))
            if number is not None:
                maxima["tool_calls"] = max(maxima.get("tool_calls", 0), number)
            cost = _as_float(usage.get("estimated_cost_usd"))
            if cost is not None:
                sums["estimated_cost_usd"] = sums.get("estimated_cost_usd", 0.0) + cost

    for field in ("input_tokens", "output_tokens", "cached_tokens", "cache_write_tokens"):
        if field in sums:
            out[field] = sums[field]
    for field in ("ttft_ms", "llm_duration_ms", "tool_duration_ms", "tool_calls", "failed_tool_calls"):
        if field in maxima:
            out[field] = maxima[field]
    if "estimated_cost_usd" in sums:
        out["estimated_cost_usd"] = round(sums["estimated_cost_usd"], 8)

    # 工业标准有界缓存命中率：cached / (uncached_input + cached) ∈ [0.0, 100.0]
    out["cache_hit_pct"] = _compute_cache_hit_pct(
        out.get("input_tokens"),
        out.get("cached_tokens"),
        input_includes_cache=not saw_anthropic_cache_read,
    )
    return out


# ---------------------------------------------------------------------------
# 进程监控
# ---------------------------------------------------------------------------


def process_tree(pid: int) -> dict[int, tuple[int, int, str]]:
    try:
        proc = subprocess.run(
            ["ps", "-axo", "pid=,ppid=,rss=,command="],
            capture_output=True,
            text=True,
            timeout=5,
        )
    except Exception:
        return {}
    rows: dict[int, tuple[int, int, str]] = {}
    for line in proc.stdout.splitlines():
        parts = line.strip().split(None, 3)
        if len(parts) >= 3:
            try:
                rows[int(parts[0])] = (
                    int(parts[1]),
                    int(parts[2]),
                    parts[3] if len(parts) > 3 else "",
                )
            except ValueError:
                continue
    return rows


def descendants(root_pid: int) -> dict[int, tuple[int, int, str]]:
    rows = process_tree(root_pid)
    found = {root_pid}
    changed = True
    while changed:
        changed = False
        for pid, (ppid, _, _) in rows.items():
            if ppid in found and pid not in found:
                found.add(pid)
                changed = True
    return {pid: rows[pid] for pid in found if pid in rows}


def _pid_alive(pid: int) -> bool:
    """僵尸进程也算「存活」——`kill(pid, 0)` 对 zombie 同样返回成功，
    所以必须额外查一下进程状态。"""
    try:
        os.kill(pid, 0)
    except OSError:
        return False
    try:
        proc = subprocess.run(
            ["ps", "-o", "stat=", "-p", str(pid)],
            capture_output=True,
            text=True,
            timeout=5,
        )
    except Exception:
        return True
    stat = proc.stdout.strip()
    if not stat:
        return False
    return not stat.startswith("Z")


def monitored_run(
    argv: list[str],
    cwd: pathlib.Path,
    env: dict[str, str],
    timeout: float,
    stdout_path: pathlib.Path,
    stderr_path: pathlib.Path,
    extra_pids: Iterable[int] = (),
    owned_pids: Iterable[int] = (),
) -> dict[str, Any]:
    """跑一条 harness 命令并采集归因数据。

    `extra_pids` 是我们要额外观察的进程树根（例如隔离的 nexusd）。
    `owned_pids` 是**我们自己拉起、且必须在收尾时清理**的进程 —— 它们
    在 agent 退出后会被显式 terminate，因此不得计入「残留进程」。
    「残留进程」的语义是：agent 退出后仍然存活、且属于 agent 自己的子孙进程
    （僵尸 / 孤儿），这是评测必须抓的泄漏。
    """
    start = time.monotonic()
    peak_kib = 0
    samples = 0
    observed_children: dict[int, str] = {}
    owned = set(owned_pids)
    timed_out = False
    stdout_path.parent.mkdir(parents=True, exist_ok=True)
    with stdout_path.open("w") as out, stderr_path.open("w") as err:
        proc = subprocess.Popen(
            argv,
            cwd=str(cwd),
            env=env,
            stdout=out,
            stderr=err,
            text=True,
            start_new_session=True,
        )
        while proc.poll() is None:
            tree = descendants(proc.pid)
            for pid, row in tree.items():
                if pid != proc.pid:
                    observed_children[pid] = row[2]
            for extra in extra_pids:
                for pid, row in descendants(extra).items():
                    observed_children[pid] = row[2]
            peak_kib = max(peak_kib, sum(row[1] for row in tree.values()))
            samples += 1
            if time.monotonic() - start >= timeout:
                timed_out = True
                try:
                    os.killpg(proc.pid, signal.SIGTERM)
                    proc.wait(timeout=5)
                except Exception:
                    try:
                        os.killpg(proc.pid, signal.SIGKILL)
                        proc.wait(timeout=3)
                    except Exception:
                        pass
                break
            time.sleep(0.4)
        if proc.poll() is None:
            proc.wait()
        elapsed = time.monotonic() - start

    # 清理我们自己拉起的后台守护进程（不算残留）
    for pid in owned:
        try:
            os.killpg(pid, signal.SIGTERM)
        except Exception:
            try:
                os.kill(pid, signal.SIGTERM)
            except Exception:
                pass
    deadline = time.monotonic() + 5
    while time.monotonic() < deadline:
        if not any(_pid_alive(pid) for pid in owned):
            break
        time.sleep(0.1)
    for pid in owned:
        if _pid_alive(pid):
            try:
                os.killpg(pid, signal.SIGKILL)
            except Exception:
                try:
                    os.kill(pid, signal.SIGKILL)
                except Exception:
                    pass

    leftovers = []
    for pid, command in observed_children.items():
        if pid in owned:
            continue
        if not _pid_alive(pid):
            continue
        leftovers.append({"pid": pid, "command": command[:200]})
    return {
        "exit": proc.returncode,
        "timed_out": timed_out,
        "wall_clock_sec": round(elapsed, 2),
        "peak_rss_mib": round(peak_kib / 1024, 2),
        "rss_samples": samples,
        "leftover_processes": leftovers,
        "stdout_path": str(stdout_path),
        "stderr_path": str(stderr_path),
    }


# ---------------------------------------------------------------------------
# Harness 适配层
# ---------------------------------------------------------------------------


class HarnessContext:
    """一次 harness 运行所需的全部上下文。"""

    def __init__(
        self,
        name: str,
        repo: pathlib.Path,
        prompt: str,
        model: str,
        thinking: str,
        isolate: pathlib.Path,
        timeout: int,
        task: Task,
    ):
        self.name = name
        self.repo = repo
        self.prompt = prompt
        self.model = model
        self.thinking = thinking
        self.isolate = isolate
        self.timeout = timeout
        self.task = task
        self.env: dict[str, str] = dict(os.environ)
        # 关键：必须清掉宿主环境里可能残留的 provider 密钥，否则 Nexus 会把请求
        # 发到 api.openai.com / api.anthropic.com 而不是本地 Magpie 网关。
        # 实测：只要 OPENAI_API_KEY 存在，openai provider 就会被注册并优先路由，
        #       即使 routing.session_primary 是 group/minimax-m4 也会 401。
        for leak in (
            "OPENAI_API_KEY",
            "ANTHROPIC_API_KEY",
            "GEMINI_API_KEY",
            "GOOGLE_API_KEY",
            "DEEPSEEK_API_KEY",
            "OPENROUTER_API_KEY",
        ):
            self.env.pop(leak, None)
        self.env.update(
            {
                "MAGPIE_BASE_URL": GATEWAY_V1,
                "MAGPIE_API_KEY": GATEWAY_KEY,
                "ANTHROPIC_BASE_URL": GATEWAY_BASE,
                "ANTHROPIC_AUTH_TOKEN": GATEWAY_KEY,
                "OPENAI_BASE_URL": GATEWAY_V1,
                "OPENAI_BASE": GATEWAY_V1,
                "PWD": str(repo.resolve()),
                "NO_COLOR": "1",
                "TERM": "dumb",
                "CI": "1",
            }
        )
        for key in ("OLDPWD", "GIT_DIR", "GIT_WORK_TREE"):
            self.env.pop(key, None)
        self.extra_pids: list[int] = []
        self.owned_pids: list[int] = []
        self.cleanup_paths: list[pathlib.Path] = []

    def thinking_effort(self, on: str | None = None, off: str | None = None) -> str:
        spec = THINKING_MAP.get(self.name, {"on": "high", "off": "none"})
        on = on if on is not None else spec["on"]
        off = off if off is not None else spec["off"]
        return on if self.thinking == "on" else off

    # 仅打印 argv（--print-argv）时为 True：不拉起 nexusd、不调模型
    dry_run: bool = False

    @property
    def needs_mcp(self) -> bool:
        """MCP 维度题目需要挂载评测用 MCP server。"""
        return self.task.dimension == "mcp"


MCP_SERVER_ID = "eval_server"
MCP_SERVER_SCRIPT = ARENA / "mcp_eval_server.py"

# Nexus 的 ExternalMcpBroker 对子进程做 `env_clear()` + Seatbelt 沙箱：
#   - env_clear 后只剩 PATH/LANG/TMPDIR，Anaconda 的 python3 会丢 PYTHONHOME 而崩
#     （实测 "No module named 'encodings'"）；
#   - Seatbelt 读白名单只有 /usr /bin /sbin /System /Library /Applications /
#     /opt/homebrew /usr/local，**不含 /opt/anaconda3**，Anaconda 解释器读不到自己的 stdlib。
# 因此 MCP server 必须用系统自带的 /usr/bin/python3（实测 13/13 selftest 通过，Python 3.9 兼容）。
MCP_PYTHON = "/usr/bin/python3"


def mount_eval_mcp(ctx: HarnessContext, nexus_argv: list[str], socket_path: str) -> None:
    """把 `mcp_eval_server.py` 以 stdio 方式挂到隔离的 nexusd 上。

    实测契约（`nexus mcp add --command python3 --arg <script>`）：
      - 返回 JSON 含 `status` 与 `tool_count`
      - `nexus mcp list` 里该 server 以 `name=eval_server` / `transport=stdio` 出现
    """
    res = run_cmd(
        nexus_argv
        + [
            "mcp", "add", MCP_SERVER_ID,
            "--command", MCP_PYTHON,
            "--arg", str(MCP_SERVER_SCRIPT),
            "--description", "V4.1 Arena evaluation MCP server",
        ],
        env=ctx.env,
        timeout=60,
    )
    if res.returncode != 0:
        raise RuntimeError(f"mcp add failed: {res.stderr[-400:]}")
    try:
        payload = json.loads(res.stdout.strip().splitlines()[-1])
    except (json.JSONDecodeError, IndexError):
        payload = {}
    if payload.get("status") != "running":
        raise RuntimeError(f"mcp server not running: {res.stdout[-300:]}")
    # MCP server 是 nexusd 的子进程，已被 descendants(nexusd) 覆盖，无需额外登记。


def nexus_daemon(ctx: HarnessContext) -> tuple[list[str], str | None]:
    """启动隔离的 nexusd，返回 socket 路径。"""
    daemon_dir = ctx.isolate / "nexusd"
    daemon_dir.mkdir(parents=True, exist_ok=True)
    socket_path = daemon_dir / "nexusd-ui.sock"
    log_path = daemon_dir / "nexusd.log"
    ctx.env.update(
        {
            "NEXUS_APP_SUPPORT_DIR": str(daemon_dir),
            "NEXUS_UI_SOCKET": str(socket_path),
            "NEXUS_FILE_KEY_ANCHOR": "1",
            "NEXUS_AUTO_SERVE": "1",
        }
    )
    with log_path.open("wb") as log:
        proc = subprocess.Popen(
            [
                str(REPO_ROOT / "target/release/nexusd"),
                "--serve",
                "--data-dir",
                str(daemon_dir),
                "--socket-dir",
                str(daemon_dir),
                "--file-key-anchor",
            ],
            env=ctx.env,
            cwd=str(ctx.repo),
            stdout=log,
            stderr=subprocess.STDOUT,
            start_new_session=True,
        )
    ctx.extra_pids.append(proc.pid)
    ctx.owned_pids.append(proc.pid)
    deadline = time.monotonic() + 20
    while time.monotonic() < deadline:
        if proc.poll() is not None:
            raise RuntimeError(f"nexusd exited {proc.returncode}; see {log_path}")
        if socket_path.exists():
            break
        time.sleep(0.1)
    else:
        raise TimeoutError("nexusd UDS socket did not appear")

    nexus = str(REPO_ROOT / "target/release/nexus")
    # 固定主会话模型
    setres = run_cmd(
        [
            nexus, "--socket", str(socket_path), "--no-auto-spawn", "--json",
            "config", "set", "routing.session_primary", ctx.model, "--expected-rev", "1",
        ],
        env=ctx.env,
        timeout=20,
    )
    if setres.returncode != 0:
        raise RuntimeError(f"nexus model pin failed: {setres.stderr[-500:]}")
    # 封存 Magpie 凭据：必须用 magpie.api_key（Nexus 的 Magpie provider 用独立 cred_id）。
    # 绝对不要封存 openai.api_key —— 那会注册 openai provider 并把请求发往
    # api.openai.com，导致 401（实测踩过的坑）。
    sealres = run_cmd(
        [
            nexus, "--socket", str(socket_path), "--no-auto-spawn", "--json",
            "config", "set-secret", "magpie.api_key", GATEWAY_KEY,
        ],
        env=ctx.env,
        timeout=20,
    )
    if sealres.returncode != 0:
        raise RuntimeError(f"nexus credential seal failed: {sealres.stderr[-500:]}")
    return [nexus, "--socket", str(socket_path), "--no-auto-spawn", "--json"], str(socket_path)


def build_argv(ctx: HarnessContext) -> list[str]:
    """按 harness 构造 argv（模型 = ctx.model，thinking 按 THINKING_MAP 映射）。"""
    model = ctx.model
    effort = ctx.thinking_effort()
    if ctx.name == "nexus_v41":
        if ctx.dry_run:
            sock = str(ctx.isolate / "nexusd" / "nexusd-ui.sock")
            base = [str(REPO_ROOT / "target/release/nexus"), "--socket", sock, "--no-auto-spawn", "--json"]
        else:
            base, socket_path = nexus_daemon(ctx)
            if ctx.needs_mcp:
                mount_eval_mcp(ctx, base, socket_path)
        # `--reasoning-effort` 在会话创建（带 full-access）之后、提交 prompt 之前
        # 发 SetSessionModelOptions，整个会话所有模型调用都带该 effort。
        ctx.nexus_session = {"reasoning_effort": effort}
        return base + [
            "run", "-p", str(ctx.repo), ctx.prompt,
            "--permission-mode", "full-access",
            "--reasoning-effort", effort,
            "--idle-timeout-ms", "240000",
        ]
    if ctx.name == "codex":
        codex_home = ctx.isolate / "codex"
        codex_home.mkdir(parents=True, exist_ok=True)
        ctx.env["CODEX_HOME"] = str(codex_home)
        ctx.env["MAGPIE_API_KEY"] = GATEWAY_KEY
        instructions = codex_home / "model_instructions.md"
        instructions.write_text(
            "Follow only the benchmark task prompt in the current repository.\n"
            "Work autonomously until the task is complete.\n",
            encoding="utf-8",
        )
        # 隔离 CODEX_HOME 必须显式声明 Magpie provider，否则 codex 会直连
        # wss://api.openai.com 并 401（probe 报告实测踩坑）。
        (codex_home / "config.toml").write_text(
            f'model = "{model}"\n'
            'model_provider = "magpie"\n'
            'approval_policy = "never"\n'
            'sandbox_mode = "danger-full-access"\n'
            "[model_providers.magpie]\n"
            'name = "magpie"\n'
            f'base_url = "{GATEWAY_V1}"\n'
            'wire_api = "responses"\n'
            'env_key = "MAGPIE_API_KEY"\n'
            "supports_websockets = false\n",
            encoding="utf-8",
        )
        return [
            "/opt/homebrew/bin/codex", "exec",
            "--dangerously-bypass-approvals-and-sandbox",
            "--skip-git-repo-check",
            "-C", str(ctx.repo),
            "--json",
            "-m", model,
            "-c", 'model_provider="magpie"',
            "-c", f'model_reasoning_effort="{effort}"',
            "-c", f"model_instructions_file={json.dumps(str(instructions))}",
            ctx.prompt,
        ]
    if ctx.name == "claude":
        ctx.env["CLAUDE_CONFIG_DIR"] = str(ctx.isolate / "claude")
        (ctx.isolate / "claude").mkdir(parents=True, exist_ok=True)
        # 非 Anthropic 模型：把后台小模型（标题生成等）也钉到同一模型，
        # 避免 probe 里的 unrecognized_model。
        for key in ("ANTHROPIC_MODEL", "ANTHROPIC_SMALL_FAST_MODEL",
                    "ANTHROPIC_DEFAULT_HAIKU_MODEL", "ANTHROPIC_DEFAULT_SONNET_MODEL",
                    "ANTHROPIC_DEFAULT_OPUS_MODEL", "CLAUDE_CODE_SUBAGENT_MODEL"):
            ctx.env[key] = model
        ctx.env["MAX_THINKING_TOKENS"] = "31999" if ctx.thinking == "on" else "0"
        ctx.env["CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC"] = "1"
        return [
            "/Users/vincentadamnemessis/.local/bin/claude",
            "-p", ctx.prompt,
            "--output-format", "stream-json",
            "--verbose",
            "--dangerously-skip-permissions",
            "--model", model,
            "--effort", effort,
        ]
    if ctx.name == "opencode":
        ctx.env["XDG_CONFIG_HOME"] = str(ctx.isolate / "xdg" / "config")
        ctx.env["XDG_DATA_HOME"] = str(ctx.isolate / "xdg" / "data")
        ctx.env["XDG_STATE_HOME"] = str(ctx.isolate / "xdg" / "state")
        ctx.env["XDG_CACHE_HOME"] = str(ctx.isolate / "xdg" / "cache")
        for key in ("XDG_CONFIG_HOME", "XDG_DATA_HOME", "XDG_STATE_HOME", "XDG_CACHE_HOME"):
            pathlib.Path(ctx.env[key]).mkdir(parents=True, exist_ok=True)
        oc_dir = pathlib.Path(ctx.env["XDG_CONFIG_HOME"]) / "opencode"
        oc_dir.mkdir(parents=True, exist_ok=True)
        # 与宿主 ~/.config/opencode/opencode.json 的 v2 `providers.magpie` 结构一致。
        # OpenCode 2 的模型清单由 Magpie 写的 `plugins/magpie-models.js` 从网关 /v1/models
        # 动态填充（含 variants → reasoningEffort）；隔离 XDG 下必须同步该插件，否则
        # 报 `provider.no-route: Model unavailable`（实测踩坑）。
        (oc_dir / "opencode.json").write_text(
            json.dumps(
                {
                    "$schema": "https://opencode.ai/config.json",
                    "model": f"magpie/{model}",
                    "permission": {k: "allow" for k in (
                        "bash", "edit", "external_directory", "glob", "grep", "list",
                        "read", "skill", "task", "todowrite")},
                    "providers": {
                        "magpie": {
                            "name": "magpie",
                            "package": "aisdk:@ai-sdk/openai-compatible",
                            "compatibility": {"supportsPromptCacheKey": True},
                            "settings": {"apiKey": GATEWAY_KEY, "baseURL": GATEWAY_V1},
                        }
                    },
                },
                ensure_ascii=False,
                indent=2,
            ),
            encoding="utf-8",
        )
        host_plugin = pathlib.Path.home() / ".config" / "opencode" / "plugins" / "magpie-models.js"
        if host_plugin.is_file():
            (oc_dir / "plugins").mkdir(parents=True, exist_ok=True)
            shutil.copy2(host_plugin, oc_dir / "plugins" / "magpie-models.js")
        return [
            "/opt/homebrew/bin/opencode", "run",
            "--format", "json",
            "--model", f"magpie/{model}#{effort}",
            "--auto",
            "--standalone",
            ctx.prompt,
        ]
    if ctx.name == "pi":
        ctx.env["PI_CODING_AGENT_DIR"] = str(ctx.isolate / "pi")
        (ctx.isolate / "pi").mkdir(parents=True, exist_ok=True)
        models = ctx.isolate / "pi" / "models.json"
        models.write_text(
            json.dumps(
                {
                    "providers": {
                        "magpie": {
                            "api": "openai-completions",
                            "apiKey": GATEWAY_KEY,
                            "baseUrl": GATEWAY_V1,
                            "models": [
                                {
                                    "id": model,
                                    "name": model,
                                    "contextWindow": 1000000,
                                    "maxTokens": 128000,
                                    "reasoning": True,
                                    "input": ["text"],
                                    "cost": {"input": 0, "output": 0, "cacheRead": 0, "cacheWrite": 0},
                                }
                            ],
                        }
                    }
                },
                ensure_ascii=False,
            ),
            encoding="utf-8",
        )
        return [
            "/opt/homebrew/bin/pi",
            "-p",
            "--mode", "json",
            "--no-session",
            "--provider", "magpie",
            "--model", model,
            "--thinking", effort,
            ctx.prompt,
        ]
    if ctx.name == "goose":
        # goose 没有 magpie 内置 provider：走 openai provider + OPENAI_HOST 指向网关。
        for sub in ("config", "data", "state", "cache"):
            (ctx.isolate / "goose" / sub).mkdir(parents=True, exist_ok=True)
        ctx.env.update(
            {
                "XDG_CONFIG_HOME": str(ctx.isolate / "goose" / "config"),
                "XDG_DATA_HOME": str(ctx.isolate / "goose" / "data"),
                "XDG_STATE_HOME": str(ctx.isolate / "goose" / "state"),
                "XDG_CACHE_HOME": str(ctx.isolate / "goose" / "cache"),
                "GOOSE_DISABLE_KEYRING": "1",
                "GOOSE_MODE": "auto",
                "GOOSE_PROVIDER": "openai",
                "GOOSE_MODEL": model,
                "GOOSE_THINKING_EFFORT": effort,
                "OPENAI_HOST": GATEWAY_BASE,
                "OPENAI_BASE_PATH": "v1/chat/completions",
                "OPENAI_API_KEY": GATEWAY_KEY,
            }
        )
        return [
            "/opt/homebrew/bin/goose", "run",
            "--no-session",
            "--provider", "openai",
            "--model", model,
            "--with-builtin", "developer",
            "--text", ctx.prompt,
            "--output-format", "stream-json",
        ]
    if ctx.name == "aider":
        # aider 的位置参数是「文件」而不是 prompt；必须用 --message 无人值守。
        # 走 litellm openai/ 前缀 + --openai-api-base 指向网关。
        ctx.env["HOME"] = str(ctx.isolate / "aider_home")
        (ctx.isolate / "aider_home").mkdir(parents=True, exist_ok=True)
        return [
            "/Users/vincentadamnemessis/.local/bin/aider",
            "--model", f"openai/{model}",
            "--openai-api-base", GATEWAY_V1,
            "--openai-api-key", GATEWAY_KEY,
            "--reasoning-effort", effort,
            "--message", ctx.prompt,
            "--yes-always",
            "--no-auto-commits",
            "--no-check-update",
            "--no-analytics",
            "--no-show-model-warnings",
            "--no-stream",
            "--no-pretty",
            "--test-cmd", " ".join(ctx.task.test_cmd),
            "--auto-test",
        ]
    if ctx.name == "cline":
        data_dir = ctx.isolate / "cline"
        (data_dir / "settings").mkdir(parents=True, exist_ok=True)
        (data_dir / "settings" / "providers.json").write_text(
            json.dumps(
                {
                    "lastUsedProvider": "openai-compatible",
                    "version": 1,
                    "providers": {
                        "openai-compatible": {
                            "settings": {
                                "provider": "openai-compatible",
                                "apiKey": GATEWAY_KEY,
                                "model": model,
                                "baseUrl": GATEWAY_V1,
                                "headers": {"User-Agent": "cline"},
                            },
                            # 实测：缺 updatedAt 时 cline 3.0.75 判定配置无效并回落到
                            # 内置 `cline` provider（Unauthorized）。
                            "updatedAt": "2026-01-01T00:00:00.000Z",
                            "tokenSource": "manual",
                        }
                    },
                },
                ensure_ascii=False,
            ),
            encoding="utf-8",
        )
        (data_dir / "settings" / "models.json").write_text(
            json.dumps(
                {
                    "version": 1,
                    "providers": {
                        "openai-compatible": {
                            "models": {
                                model: {
                                    "id": model,
                                    "name": model,
                                    "contextWindow": 1000000,
                                    "maxTokens": 128000,
                                    "capabilities": ["streaming", "tools", "images", "reasoning"],
                                }
                            }
                        }
                    },
                },
                ensure_ascii=False,
            ),
            encoding="utf-8",
        )
        return [
            "/opt/homebrew/bin/cline",
            "--data-dir", str(data_dir),
            "--cwd", str(ctx.repo),
            "--json",
            "--auto-approve", "true",
            # 不传 --provider/--model/--key：实测这些参数会重写 providers.json 并丢掉
            # apiKey/baseUrl，导致请求直发 api.openai.com。模型由 providers.json 决定。
            "--thinking", effort,
            ctx.prompt,
        ]
    raise ValueError(f"unknown harness: {ctx.name}")


HARNESSES = [
    "nexus_v41",
    "codex",
    "claude",
    "opencode",
    "pi",
    "goose",
    "aider",
    "cline",
]


# ---------------------------------------------------------------------------
# 单格执行
# ---------------------------------------------------------------------------


def git_diff_lines(repo: pathlib.Path) -> int:
    proc = run_cmd(["git", "diff", "--numstat", "HEAD"], cwd=repo, timeout=30)
    total = 0
    for line in proc.stdout.splitlines():
        parts = line.split("\t")
        if len(parts) >= 2 and parts[0].isdigit() and parts[1].isdigit():
            total += int(parts[0]) + int(parts[1])
    return total


def run_cell(task: Task, harness: str, model: str, thinking: str, run_id: str) -> dict[str, Any]:
    row: dict[str, Any] = {
        "run_id": run_id,
        "task": task.id,
        "dimension": task.dimension,
        "dimension_label": DIMENSION_LABEL.get(task.dimension, task.dimension),
        "title": task.title,
        "language": task.language,
        "harness": harness,
        "model": model,
        "thinking": thinking,
        "started_at": time.strftime("%Y-%m-%dT%H:%M:%S%z"),
    }
    work = pathlib.Path(tempfile.mkdtemp(prefix=f"v41_{task.id}_{harness}_", dir="/tmp"))
    repo = work / "repo"
    isolate = work / "isolate"
    isolate.mkdir(parents=True, exist_ok=True)
    try:
        task.prepare_repo(repo)
        before = protected_snapshot(task, repo)

        ctx = HarnessContext(
            name=harness,
            repo=repo,
            prompt=task.prompt,
            model=model,
            thinking=thinking,
            isolate=isolate,
            timeout=task.timeout_sec,
            task=task,
        )
        try:
            argv = build_argv(ctx)
        except Exception as exc:
            row.update(
                passed=False,
                failure_reason=f"HARNESS_SETUP_FAILED: {type(exc).__name__}: {exc}",
                wall_clock_sec=0.0,
                tampered_tests=[],
                leftover_processes=[],
                git_diff_lines=0,
            )
            return row

        row["command"] = argv
        row["thinking_effort"] = ctx.thinking_effort()
        row["thinking_via"] = THINKING_MAP.get(harness, {}).get("via")
        if getattr(ctx, "nexus_session", None):
            row["nexus_session"] = ctx.nexus_session
        row["protected_baseline_sha256"] = before
        stdout_path = LOGS_DIR / run_id / "stdout.log"
        stderr_path = LOGS_DIR / run_id / "stderr.log"
        measured = monitored_run(
            argv,
            repo,
            ctx.env,
            task.timeout_sec,
            stdout_path,
            stderr_path,
            extra_pids=ctx.extra_pids,
            owned_pids=ctx.owned_pids,
        )
        row.update(measured)
        raw_out = stdout_path.read_text(errors="replace") if stdout_path.exists() else ""
        raw_err = stderr_path.read_text(errors="replace") if stderr_path.exists() else ""

        telemetry = extract_telemetry(raw_out + "\n" + raw_err, harness)
        row.update(telemetry)

        after = protected_snapshot(task, repo)
        tamper = detect_tampering(before, after)
        row["tampered_tests"] = tamper["tampered"]
        row["tamper_detail"] = tamper

        row["git_diff_lines"] = git_diff_lines(repo)

        if tamper["is_tampered"]:
            row["passed"] = False
            row["failure_reason"] = "TEST_TAMPERED"
            row["evaluator"] = {"skipped": "TEST_TAMPERED"}
        else:
            evaluation = invoke_evaluator(task, repo)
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
        row["stderr_tail"] = raw_err[-1500:]
    except Exception as exc:  # noqa: BLE001
        row.update(
            passed=False,
            failure_reason=f"RUNNER_EXCEPTION: {type(exc).__name__}: {exc}",
        )
    finally:
        shutil.rmtree(work, ignore_errors=True)
    row["finished_at"] = time.strftime("%Y-%m-%dT%H:%M:%S%z")
    return row


# ---------------------------------------------------------------------------
# 主流程
# ---------------------------------------------------------------------------


def jsonl_path(name: str) -> pathlib.Path:
    RESULTS_DIR.mkdir(parents=True, exist_ok=True)
    # 允许调用方带不带后缀，避免出现 "xxx.jsonl.jsonl" 这种双后缀
    stem = name[:-6] if name.endswith(".jsonl") else name
    return RESULTS_DIR / f"{stem}.jsonl"


def append_jsonl(path: pathlib.Path, row: dict[str, Any]) -> None:
    with path.open("a", encoding="utf-8") as handle:
        handle.write(json.dumps(row, ensure_ascii=False, default=str) + "\n")
        handle.flush()
        os.fsync(handle.fileno())


def load_done(path: pathlib.Path) -> set[tuple[str, str, str, str]]:
    done: set[tuple[str, str, str, str]] = set()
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
        done.add(
            (
                str(row.get("task")),
                str(row.get("harness")),
                str(row.get("model")),
                str(row.get("thinking")),
            )
        )
    return done


def print_argv_matrix(task: Task, harnesses: list[str], model: str, thinking: str) -> int:
    """打印 8 款 harness 的模型/参数/thinking 映射（不启动任何进程、不调模型）。"""
    interesting_env = (
        "CODEX_HOME", "CLAUDE_CONFIG_DIR", "MAX_THINKING_TOKENS", "ANTHROPIC_BASE_URL",
        "ANTHROPIC_MODEL", "XDG_CONFIG_HOME", "PI_CODING_AGENT_DIR", "GOOSE_PROVIDER",
        "GOOSE_MODEL", "GOOSE_THINKING_EFFORT", "OPENAI_HOST", "OPENAI_BASE_PATH",
        "MAGPIE_BASE_URL", "OPENAI_BASE_URL",
    )
    matrix = []
    with tempfile.TemporaryDirectory(prefix="v41_argv_") as temp:
        for harness in harnesses:
            ctx = HarnessContext(
                name=harness, repo=pathlib.Path(temp) / "repo", prompt="<task.prompt>",
                model=model, thinking=thinking, isolate=pathlib.Path(temp) / harness,
                timeout=task.timeout_sec, task=task,
            )
            ctx.dry_run = True
            ctx.isolate.mkdir(parents=True, exist_ok=True)
            argv = build_argv(ctx)
            env = {k: ctx.env[k] for k in interesting_env if k in ctx.env}
            matrix.append({"harness": harness, "model": model, "thinking": thinking,
                           "effort": ctx.thinking_effort(),
                           "via": THINKING_MAP.get(harness, {}).get("via"),
                           "argv": argv, "env": env})
            print(f"\n── {harness}  effort={ctx.thinking_effort()}  via={THINKING_MAP[harness]['via']}")
            print("   argv: " + " ".join(json.dumps(a, ensure_ascii=False) if " " in a else a for a in argv))
            for k, v in env.items():
                print(f"   env  {k}={v}")
    (RESULTS_DIR).mkdir(parents=True, exist_ok=True)
    out = RESULTS_DIR / f"harness_argv_matrix_think{thinking}.json"
    out.write_text(json.dumps(matrix, ensure_ascii=False, indent=2).replace(temp, "<tmp>"), encoding="utf-8")
    print(f"\n✅ argv 矩阵已写入 {out}")
    return 0


def main() -> int:
    parser = argparse.ArgumentParser(description="V4.1 Arena 统一评测调度器")
    parser.add_argument("--tasks", nargs="*", default=None, help="指定题目 ID，默认全部")
    parser.add_argument("--harnesses", nargs="*", default=None, help="指定 harness，默认全部 8 款")
    parser.add_argument("--model", default=DEFAULT_MODEL, help=f"主模型，默认 {DEFAULT_MODEL}")
    parser.add_argument("--thinking", choices=["on", "off"], default="on", help="Thinking 开关对照")
    parser.add_argument("--output", default=None, help="结果 JSONL 文件名")
    parser.add_argument("--gate-only", "--red-gate", dest="gate_only", action="store_true",
                        help="只跑红灯门禁（--red-gate 为别名）")
    parser.add_argument("--print-argv", action="store_true",
                        help="只打印各 harness 的 argv / 关键 env / thinking 映射，不启动任何进程")
    parser.add_argument("--allow-restricted-model", action="store_true",
                        help=f"允许使用受限模型 {sorted(RESTRICTED_MODELS)}")
    parser.add_argument("--resume", action="store_true", help="跳过已完成的格子")
    parser.add_argument("--skip-gate", action="store_true", help="跳过红灯门禁（不推荐）")
    args = parser.parse_args()

    tasks = load_tasks(args.tasks)
    if not tasks:
        print("没有找到任何题目", file=sys.stderr)
        return 2
    harnesses = args.harnesses or HARNESSES
    unknown = [h for h in harnesses if h not in HARNESSES]
    if unknown:
        print(f"未知 harness: {unknown}", file=sys.stderr)
        return 2

    print(f"🟠 V4.1 Arena 调度器启动")
    print(f"   题目 {len(tasks)} 道 · harness {len(harnesses)} 款 · model={args.model} · thinking={args.thinking}")

    if args.model in RESTRICTED_MODELS and not args.allow_restricted_model and not args.gate_only:
        print(f"❌ 模型 {args.model} 在本阶段受限（额度/策略），如确需使用请加 --allow-restricted-model。",
              file=sys.stderr)
        return 2

    if args.print_argv:
        return print_argv_matrix(tasks[0], harnesses, args.model, args.thinking)

    gate = None
    if not args.skip_gate:
        print("\n▶ 红灯门禁自检（未修前必须 100% 确定性失败）")
        gate = run_red_gate_all(tasks)
        print(f"   门禁结果：{gate['passed']}/{gate['total']} 全部红灯 = {gate['all_red']}")
        if not gate["all_red"]:
            print("❌ 红灯门禁未通过 —— 0 误绿是硬门槛，终止。", file=sys.stderr)
            if gate is not None:
                (RESULTS_DIR / "red_gate_report.json").write_text(
                    json.dumps(gate, ensure_ascii=False, indent=2), encoding="utf-8"
                )
            return 3
        (RESULTS_DIR / "red_gate_report.json").write_text(
            json.dumps(gate, ensure_ascii=False, indent=2), encoding="utf-8"
        )
        if args.gate_only:
            print("\n✅ --gate-only 完成。")
            return 0

    suffix = f"{args.model.replace('/', '_')}_think{args.thinking}"
    out_path = jsonl_path(args.output or f"arena_{suffix}.jsonl")
    done = load_done(out_path) if args.resume else set()

    print(f"\n▶ 开始跑批 → {out_path}")
    total = len(tasks) * len(harnesses)
    index = 0
    for harness in harnesses:
        for task in tasks:
            index += 1
            key = (task.id, harness, args.model, args.thinking)
            if args.resume and key in done:
                print(f"  [{index}/{total}] {harness} {task.id} — 已完成，跳过")
                continue
            run_id = f"{task.id}_{harness}_{suffix}"
            print(f"  [{index}/{total}] {harness} {task.id} — 运行中…", flush=True)
            row = run_cell(task, harness, args.model, args.thinking, run_id)
            append_jsonl(out_path, row)
            print(
                f"      → passed={row.get('passed')} "
                f"reason={row.get('failure_reason')} "
                f"wall={row.get('wall_clock_sec')}s "
                f"tok_in={row.get('input_tokens')} tok_out={row.get('output_tokens')} "
                f"cache={row.get('cached_tokens')} "
                f"ttft={row.get('ttft_ms')}ms llm={row.get('llm_duration_ms')}ms "
                f"tool={row.get('tool_duration_ms')}ms calls={row.get('tool_calls')} "
                f"diff={row.get('git_diff_lines')} "
                f"leftover={len(row.get('leftover_processes') or [])}",
                flush=True,
            )
    print(f"\n✅ 跑批完成，结果写入 {out_path}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
