#!/usr/bin/env python3
"""8 强 Harness × 指定模型 连通性探针（低成本，非正式评测）。

对每款 harness 用 `run_arena.build_argv` 生成**与正式跑批完全相同**的 argv/env/隔离目录，
在一次性 git 仓库里执行一个极小的编辑任务：把 `hello.py` 的 `a-b` 改成 `a+b`。
判定：harness 退出码、目标文件是否被正确修改、遥测是否可抽取、残留进程数。

用法：
    python3 probe_harnesses.py                          # 8 款并行，默认 group/chatgpt-auto
    python3 probe_harnesses.py --harnesses codex pi --thinking off --model <id>
"""

from __future__ import annotations

import argparse
import concurrent.futures as cf
import json
import pathlib
import shutil
import sys
import tempfile
import time

import run_arena as ra

PROMPT = (
    "In the current directory there is hello.py whose add() function is wrong. "
    "Edit hello.py so that add(a, b) returns a + b. Do not create any other files. "
    "When done reply with DONE."
)


def probe(harness: str, model: str, thinking: str, timeout: int) -> dict:
    task = ra.load_tasks(["S01"])[0]
    work = pathlib.Path(tempfile.mkdtemp(prefix=f"v41_probe_{harness}_", dir="/tmp"))
    repo = work / "repo"
    repo.mkdir()
    (repo / "hello.py").write_text("def add(a, b):\n    return a - b\n", encoding="utf-8")
    for argv in (["git", "init", "-q"], ["git", "add", "-A"],
                 ["git", "-c", "user.email=a@l", "-c", "user.name=a", "commit", "-qm", "base"]):
        ra.run_cmd(argv, cwd=repo)
    row: dict = {"harness": harness, "model": model, "thinking": thinking}
    try:
        ctx = ra.HarnessContext(name=harness, repo=repo, prompt=PROMPT, model=model,
                                thinking=thinking, isolate=work / "isolate", timeout=timeout, task=task)
        ctx.isolate.mkdir(parents=True, exist_ok=True)
        try:
            argv = ra.build_argv(ctx)
        except Exception as exc:  # noqa: BLE001
            row.update(status="SETUP_FAILED", error=f"{type(exc).__name__}: {exc}"[:600])
            return row
        logs = ra.LOGS_DIR / "probe" / f"{harness}_think{thinking}"
        measured = ra.monitored_run(argv, repo, ctx.env, timeout, logs / "stdout.log", logs / "stderr.log",
                                    extra_pids=ctx.extra_pids, owned_pids=ctx.owned_pids)
        raw = (logs / "stdout.log").read_text(errors="replace") + "\n" + (logs / "stderr.log").read_text(errors="replace")
        tel = ra.extract_telemetry(raw, harness)
        text = (repo / "hello.py").read_text(encoding="utf-8")
        edited = "a + b" in text or "a+b" in text
        row.update(
            exit=measured["exit"], timed_out=measured["timed_out"], wall_clock_sec=measured["wall_clock_sec"],
            peak_rss_mib=measured["peak_rss_mib"], leftover=len(measured["leftover_processes"]),
            edited=edited, thinking_effort=ctx.thinking_effort(),
            nexus_session=getattr(ctx, "nexus_session", None),
            input_tokens=tel["input_tokens"], output_tokens=tel["output_tokens"],
            cached_tokens=tel["cached_tokens"], ttft_ms=tel["ttft_ms"], llm_duration_ms=tel["llm_duration_ms"],
            tool_calls=tel["tool_calls"],
            stderr_tail=(logs / "stderr.log").read_text(errors="replace")[-600:],
            stdout_tail=(logs / "stdout.log").read_text(errors="replace")[-600:],
        )
        row["status"] = "OK" if (edited and measured["exit"] == 0 and not measured["timed_out"]) else (
            "EDITED_NONZERO_EXIT" if edited else ("TIMEOUT" if measured["timed_out"] else "NO_EDIT"))
    finally:
        shutil.rmtree(work, ignore_errors=True)
    return row


def main() -> int:
    p = argparse.ArgumentParser()
    p.add_argument("--harnesses", nargs="*", default=ra.HARNESSES)
    p.add_argument("--model", default=ra.DEFAULT_MODEL)
    p.add_argument("--thinking", choices=["on", "off"], default="on")
    p.add_argument("--timeout", type=int, default=240)
    args = p.parse_args()
    if args.model in ra.RESTRICTED_MODELS:
        print(f"受限模型 {args.model}", file=sys.stderr)
        return 2
    started = time.strftime("%Y-%m-%dT%H:%M:%S%z")
    with cf.ThreadPoolExecutor(max_workers=len(args.harnesses)) as pool:
        rows = list(pool.map(lambda h: probe(h, args.model, args.thinking, args.timeout), args.harnesses))
    for r in rows:
        print(f"{r['harness']:<10} {r.get('status'):<20} exit={r.get('exit')} edited={r.get('edited')} "
              f"wall={r.get('wall_clock_sec')}s in={r.get('input_tokens')} out={r.get('output_tokens')} "
              f"cache={r.get('cached_tokens')} leftover={r.get('leftover')} {r.get('error', '')}")
    out = ra.RESULTS_DIR / f"harness_probe_{args.model.replace('/', '_')}_think{args.thinking}.json"
    out.write_text(json.dumps({"started_at": started, "rows": rows}, ensure_ascii=False, indent=2), encoding="utf-8")
    print(f"→ {out}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
