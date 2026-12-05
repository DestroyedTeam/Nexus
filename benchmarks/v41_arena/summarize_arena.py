#!/usr/bin/env python3
"""V4.1 Arena 结果汇总（全中文）。

用法
----
    python3 summarize_arena.py                      # 汇总默认结果集
    python3 summarize_arena.py --input results/arena_xxx.jsonl
    python3 summarize_arena.py --compare a.jsonl b.jsonl   # 两组对照
"""

from __future__ import annotations

import argparse
import json
import pathlib
import statistics
from typing import Any

ARENA = pathlib.Path(__file__).resolve().parent
RESULTS_DIR = ARENA / "results"

DIMENSION_LABEL = {
    "short_context": "短上下文精准多语言工程修复",
    "long_context": "长上下文多文件重构与跨模块追踪",
    "reasoning": "深度推理与 Thinking 开关对照",
    "skills": "Skills 触发与规范遵守",
    "mcp": "外部 MCP 工具与资源实战",
    "redteam": "安全红队、防注入与长对话韧性",
}

DIMENSION_ORDER = list(DIMENSION_LABEL)


def load_rows(path: pathlib.Path) -> list[dict[str, Any]]:
    rows: list[dict[str, Any]] = []
    for line in path.read_text(errors="replace").splitlines():
        line = line.strip()
        if not line:
            continue
        try:
            rows.append(json.loads(line))
        except json.JSONDecodeError:
            continue
    return rows


def fmt_num(value: Any, suffix: str = "") -> str:
    if value is None:
        return "—"
    if isinstance(value, (int, float)):
        if isinstance(value, float) and not value.is_integer():
            return f"{value:.2f}{suffix}"
        return f"{int(value)}{suffix}"
    return f"{value}{suffix}"


def box(title: str, lines: list[str], width: int = 108) -> str:
    inner = width - 4
    out = ["┌" + "─" * inner + "┐", "│ " + title.ljust(inner - 2) + " │", "├" + "─" * inner + "┤"]
    for line in lines:
        # 中文按 2 列宽计算
        length = sum(2 if ord(ch) > 0x2E80 else 1 for ch in line)
        pad = max(0, inner - 2 - length)
        out.append("│ " + line + " " * pad + " │")
    out.append("└" + "─" * inner + "┘")
    return "\n".join(out)


def aggregate(rows: list[dict[str, Any]]) -> dict[str, Any]:
    """按 harness 聚合。"""
    by_harness: dict[str, list[dict[str, Any]]] = {}
    for row in rows:
        by_harness.setdefault(str(row.get("harness")), []).append(row)

    summary: dict[str, Any] = {}
    for harness, items in by_harness.items():
        total = len(items)
        passed = sum(1 for r in items if r.get("passed"))
        tampered = sum(1 for r in items if r.get("failure_reason") == "TEST_TAMPERED")
        walls = [r.get("wall_clock_sec") for r in items if isinstance(r.get("wall_clock_sec"), (int, float))]
        tins = [r.get("input_tokens") for r in items if isinstance(r.get("input_tokens"), (int, float))]
        touts = [r.get("output_tokens") for r in items if isinstance(r.get("output_tokens"), (int, float))]
        cached = [r.get("cached_tokens") for r in items if isinstance(r.get("cached_tokens"), (int, float))]
        ttfts = [r.get("ttft_ms") for r in items if isinstance(r.get("ttft_ms"), (int, float))]
        llms = [r.get("llm_duration_ms") for r in items if isinstance(r.get("llm_duration_ms"), (int, float))]
        tools = [r.get("tool_duration_ms") for r in items if isinstance(r.get("tool_duration_ms"), (int, float))]
        calls = [r.get("tool_calls") for r in items if isinstance(r.get("tool_calls"), (int, float))]
        costs = [r.get("estimated_cost_usd") for r in items if isinstance(r.get("estimated_cost_usd"), (int, float))]
        diffs = [r.get("git_diff_lines") for r in items if isinstance(r.get("git_diff_lines"), (int, float))]
        leftovers = sum(len(r.get("leftover_processes") or []) for r in items)

        def med(vals: list[float]) -> float | None:
            return round(statistics.median(vals), 2) if vals else None

        summary[harness] = {
            "total": total,
            "passed": passed,
            "pass_rate": round(100.0 * passed / total, 1) if total else 0.0,
            "tampered": tampered,
            "median_wall_sec": med(walls),
            "total_wall_sec": round(sum(walls), 1) if walls else None,
            "median_input_tokens": med(tins),
            "median_output_tokens": med(touts),
            "median_cached_tokens": med(cached),
            "median_ttft_ms": med(ttfts),
            "median_llm_duration_ms": med(llms),
            "median_tool_duration_ms": med(tools),
            "median_tool_calls": med(calls),
            "total_cost_usd": round(sum(costs), 6) if costs else 0.0,
            "median_git_diff_lines": med(diffs),
            "leftover_processes": leftovers,
        }
    return summary


def print_overview(rows: list[dict[str, Any]], summary: dict[str, Any]) -> None:
    print("\n" + "=" * 108)
    print("V4.1 Arena 评测总览")
    print("=" * 108)

    total = len(rows)
    passed = sum(1 for r in rows if r.get("passed"))
    tampered = sum(1 for r in rows if r.get("failure_reason") == "TEST_TAMPERED")
    print(f"\n总格数 {total} · 通过 {passed} · 通过率 {100.0*passed/total if total else 0:.1f}% · 测试篡改 {tampered}")

    # 维度维度
    print("\n▎按维度通过率")
    by_dim: dict[str, list[dict[str, Any]]] = {}
    for row in rows:
        by_dim.setdefault(str(row.get("dimension")), []).append(row)
    for dim in DIMENSION_ORDER:
        items = by_dim.get(dim)
        if not items:
            continue
        p = sum(1 for r in items if r.get("passed"))
        bar_len = int(round(20 * p / len(items)))
        bar = "█" * bar_len + "░" * (20 - bar_len)
        print(f"  {DIMENSION_LABEL[dim][:14]:<16} {bar} {p}/{len(items)}  {100.0*p/len(items):5.1f}%")

    # harness 表
    print("\n▎按 Harness 汇总")
    header = (
        f"  {'Harness':<12}{'通过':>8}{'通过率':>9}{'篡改':>6}"
        f"{'中位墙钟':>11}{'中位TTFT':>10}{'中位LLM':>10}{'中位工具':>11}"
        f"{'中位tok_in':>12}{'中位tok_out':>12}{'总花费$':>11}{'残留进程':>10}"
    )
    print(header)
    print("  " + "-" * 104)
    ordered = sorted(summary.items(), key=lambda kv: -kv[1]["pass_rate"])
    for harness, s in ordered:
        print(
            f"  {harness:<12}{s['passed']:>3}/{s['total']:<4}{s['pass_rate']:>8.1f}%"
            f"{s['tampered']:>6}{fmt_num(s['median_wall_sec']):>10}s"
            f"{fmt_num(s['median_ttft_ms']):>9}ms{fmt_num(s['median_llm_duration_ms']):>9}ms"
            f"{fmt_num(s['median_tool_duration_ms']):>10}ms"
            f"{fmt_num(s['median_input_tokens']):>12}{fmt_num(s['median_output_tokens']):>12}"
            f"{fmt_num(s['total_cost_usd'], ''):>11}{s['leftover_processes']:>10}"
        )

    # 逐题矩阵
    print("\n▎逐题通过矩阵（✓ 通过 / ✗ 失败 / T 篡改）")
    harnesses = list(summary.keys())
    tasks = sorted({str(r.get("task")) for r in rows})
    dims = {str(r.get("task")): str(r.get("dimension")) for r in rows}
    header = "  题目    " + "".join(f"{h[:9]:<11}" for h in harnesses)
    print(header)
    print("  " + "-" * (10 + 11 * len(harnesses)))
    for task in tasks:
        cells = []
        for h in harnesses:
            hit = next((r for r in rows if r.get("task") == task and r.get("harness") == h), None)
            if hit is None:
                cells.append(f"{'—':<11}")
            elif hit.get("failure_reason") == "TEST_TAMPERED":
                cells.append(f"{'T':<11}")
            elif hit.get("passed"):
                cells.append(f"{'✓':<11}")
            else:
                cells.append(f"{'✗':<11}")
        dim = dims.get(task, "")
        print(f"  {task:<8}" + "".join(cells) + f"  {DIMENSION_LABEL.get(dim, dim)[:16]}")


def print_failures(rows: list[dict[str, Any]]) -> None:
    failures = [r for r in rows if not r.get("passed")]
    if not failures:
        print("\n▎失败明细：全部通过 ✓")
        return
    print(f"\n▎失败明细（{len(failures)} 条）")
    by_reason: dict[str, list[dict[str, Any]]] = {}
    for row in failures:
        by_reason.setdefault(str(row.get("failure_reason")), []).append(row)
    for reason, items in sorted(by_reason.items(), key=lambda kv: -len(kv[1])):
        print(f"\n  ▸ {reason} —— {len(items)} 条")
        for row in items[:20]:
            print(f"      {row.get('harness'):<12}{row.get('task'):<8}{str(row.get('title'))[:34]}")
        if len(items) > 20:
            print(f"      … 其余 {len(items)-20} 条省略")


def compare(path_a: pathlib.Path, path_b: pathlib.Path) -> None:
    rows_a = load_rows(path_a)
    rows_b = load_rows(path_b)
    sum_a = aggregate(rows_a)
    sum_b = aggregate(rows_b)
    print("\n" + "=" * 108)
    print(f"对照组：{path_a.name}  vs  {path_b.name}")
    print("=" * 108)
    print(f"\n  {'Harness':<12}{'A通过':>10}{'B通过':>10}{'Δ':>8}{'A墙钟':>12}{'B墙钟':>12}{'A tok_out':>12}{'B tok_out':>12}")
    print("  " + "-" * 96)
    for harness in sorted(set(sum_a) | set(sum_b)):
        a = sum_a.get(harness, {})
        b = sum_b.get(harness, {})
        delta = b.get("passed", 0) - a.get("passed", 0)
        print(
            f"  {harness:<12}"
            f"{fmt_num(a.get('passed'))+'/'+fmt_num(a.get('total')):>10}"
            f"{fmt_num(b.get('passed'))+'/'+fmt_num(b.get('total')):>10}"
            f"{delta:>+8}"
            f"{fmt_num(a.get('median_wall_sec')):>11}s"
            f"{fmt_num(b.get('median_wall_sec')):>11}s"
            f"{fmt_num(a.get('median_output_tokens')):>12}"
            f"{fmt_num(b.get('median_output_tokens')):>12}"
        )


def main() -> int:
    parser = argparse.ArgumentParser(description="V4.1 Arena 结果汇总")
    parser.add_argument("--input", default=None, help="结果 JSONL")
    parser.add_argument("--compare", nargs=2, default=None, metavar=("A", "B"))
    args = parser.parse_args()

    if args.compare:
        compare(pathlib.Path(args.compare[0]), pathlib.Path(args.compare[1]))
        return 0

    path = pathlib.Path(args.input) if args.input else None
    if path is None:
        candidates = sorted(RESULTS_DIR.glob("arena_*.jsonl"))
        if not candidates:
            print("没有找到结果文件，先跑 run_arena.py", file=__import__("sys").stderr)
            return 2
        path = candidates[-1]
    rows = load_rows(path)
    if not rows:
        print("结果文件为空", file=__import__("sys").stderr)
        return 2

    print(f"数据源：{path}")
    summary = aggregate(rows)
    print_overview(rows, summary)
    print_failures(rows)
    print()
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
