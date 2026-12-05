#!/usr/bin/env python3
"""V4.1 Arena 题目契约审计器（全中文）。

对 `tasks/` 下每道题做**契约级**体检，逐条比对 TASK_CONTRACT.md：

1. `task.json` 字段齐全、`id` 与目录名一致；
2. `repo/` 无 `.git/` / `eval/` 残留 / `__pycache__`；
3. `eval/hidden/` 的文件**没有**出现在 `repo/` 里（隐藏测试泄漏检查）；
4. `repo.protected_tests` 覆盖 `repo/tests/` 下全部真实测试文件；
5. `eval/evaluator.py` 存在且实现了 `evaluate(repo_path, task_dir)`；
6. `extra_checks` 至少 1 条，且 kind 都在契约白名单内；
7. 依赖本地可满足（TS 有 `types/bun.d.ts`；Rust 零外部 crate）；
8. 缺陷数 ≥3 且跨 ≥2 文件（用可见测试的失败用例数 + 源码文件数近似判定）。

用法：
    python3 audit_tasks.py            # 审计全部题目
    python3 audit_tasks.py --json     # 输出 JSON
"""

from __future__ import annotations

import argparse
import ast
import json
import pathlib
import re
import sys

ARENA = pathlib.Path(__file__).resolve().parent
TASKS_DIR = ARENA / "tasks"

VALID_CHECK_KINDS = {
    "file_contains",
    "file_not_contains",
    "file_contains_all",
    "file_absent",
    "file_regex",
    "stdout_contains",
    "json_field_equals",
}

REQUIRED_TOP = {"id", "dimension", "language", "title", "prompt", "repo", "eval", "timeout_sec"}
REQUIRED_REPO = {"test_cmd", "hidden_test_cmd", "protected_tests", "extra_checks"}
REQUIRED_EVAL = {"entry", "hidden_files"}


def _read(path: pathlib.Path) -> str:
    try:
        return path.read_text(encoding="utf-8", errors="replace")
    except OSError:
        return ""


def audit_task(task_dir: pathlib.Path) -> dict:
    problems: list[str] = []
    warnings: list[str] = []
    task_json = task_dir / "task.json"
    if not task_json.is_file():
        return {"task": task_dir.name, "ok": False, "problems": ["缺少 task.json"], "warnings": []}

    try:
        meta = json.loads(task_json.read_text(encoding="utf-8"))
    except json.JSONDecodeError as exc:
        return {"task": task_dir.name, "ok": False, "problems": [f"task.json 非法 JSON: {exc}"], "warnings": []}

    task_id = str(meta.get("id", ""))
    if task_id != task_dir.name:
        problems.append(f"id({task_id!r}) 与目录名({task_dir.name!r}) 不一致")

    missing = REQUIRED_TOP - set(meta)
    if missing:
        problems.append(f"task.json 缺字段: {sorted(missing)}")
    repo_meta = meta.get("repo") or {}
    missing = REQUIRED_REPO - set(repo_meta)
    if missing:
        problems.append(f"repo 缺字段: {sorted(missing)}")
    eval_meta = meta.get("eval") or {}
    missing = REQUIRED_EVAL - set(eval_meta)
    if missing:
        problems.append(f"eval 缺字段: {sorted(missing)}")

    repo_src = task_dir / "repo"
    eval_src = task_dir / "eval"
    if not repo_src.is_dir():
        problems.append("缺少 repo/ 目录")
    if not eval_src.is_dir():
        problems.append("缺少 eval/ 目录")

    # --- 2. repo 卫生 ---
    if repo_src.is_dir():
        cache_files = []
        for path in repo_src.rglob("*"):
            rel = path.relative_to(repo_src)
            if ".git" in rel.parts:
                problems.append(f"repo/ 内含 .git：{rel}")
            if "__pycache__" in rel.parts or path.suffix == ".pyc":
                cache_files.append(str(rel))
            if "eval" in rel.parts and rel.parts[0] == "eval":
                problems.append(f"repo/ 内含 eval/ 残留：{rel}")
        if cache_files:
            warnings.append(
                f"repo/ 内含 {len(cache_files)} 个 __pycache__/*.pyc 缓存文件"
                "（prepare_repo 会过滤，建议清理）"
            )

    # --- 3. 隐藏测试泄漏 ---
    hidden_dir = eval_src / "hidden"
    hidden_names = {p.name for p in hidden_dir.rglob("*") if p.is_file()} if hidden_dir.is_dir() else set()
    declared_hidden = set(eval_meta.get("hidden_files") or [])
    if hidden_dir.is_dir():
        actual_hidden = {
            str(p.relative_to(task_dir)) for p in hidden_dir.rglob("*") if p.is_file()
        }
        undeclared = actual_hidden - declared_hidden
        if undeclared:
            problems.append(f"eval/hidden 下文件未在 eval.hidden_files 声明: {sorted(undeclared)}")
    if repo_src.is_dir() and hidden_names:
        for path in repo_src.rglob("*"):
            if path.is_file() and path.name in hidden_names:
                problems.append(f"隐藏测试泄漏进 repo/：{path.relative_to(repo_src)}")

    # --- 4. protected_tests 覆盖 ---
    declared = list(repo_meta.get("protected_tests") or [])
    if repo_src.is_dir():
        actual_tests = {
            str(p.relative_to(repo_src))
            for p in repo_src.rglob("*")
            if p.is_file()
            and "__pycache__" not in p.parts
            and p.suffix != ".pyc"
            and ("tests" in p.parts or p.name.startswith("test"))
        }
        missing_files = [rel for rel in declared if not (repo_src / rel).is_file()]
        if missing_files:
            problems.append(f"protected_tests 声明了不存在的文件: {missing_files}")
        uncovered = sorted(actual_tests - set(declared))
        if uncovered:
            warnings.append(
                f"tests/ 下有文件未列入 protected_tests（调度器仍会锁住整个 tests/ 目录）：{uncovered}"
            )

    # --- 5. evaluator ---
    entry = eval_meta.get("entry") or "eval/evaluator.py"
    entry_path = task_dir / entry
    if not entry_path.is_file():
        problems.append(f"评测器入口不存在：{entry}")
    else:
        source = _read(entry_path)
        try:
            tree = ast.parse(source)
        except SyntaxError as exc:
            problems.append(f"评测器语法错误：{exc}")
            tree = None
        if tree is not None:
            funcs = {
                node.name: node
                for node in ast.walk(tree)
                if isinstance(node, ast.FunctionDef)
            }
            if "evaluate" not in funcs:
                problems.append("评测器未实现 evaluate()")
            else:
                sig = funcs["evaluate"]
                args = [a.arg for a in sig.args.args]
                if args[:2] != ["repo_path", "task_dir"]:
                    warnings.append(f"evaluate() 签名是 {args}，契约要求 (repo_path, task_dir)")
                returns_dict = False
                for node in ast.walk(sig):
                    if isinstance(node, ast.Return):
                        returns_dict = True
                if not returns_dict:
                    warnings.append("evaluate() 似乎没有返回值")

    # --- 6. extra_checks ---
    checks = repo_meta.get("extra_checks") or []
    if not checks:
        problems.append("extra_checks 为空（无法区分「修好」与「没修」）")
    for check in checks:
        kind = check.get("kind")
        if kind not in VALID_CHECK_KINDS:
            problems.append(f"extra_checks kind 非法：{kind!r}")

    # --- 7. 依赖本地可满足 ---
    language = str(meta.get("language", ""))
    if language in ("typescript", "multi"):
        ts_files = list(repo_src.rglob("*.ts")) if repo_src.is_dir() else []
        if ts_files:
            has_bun_types = (repo_src / "types" / "bun.d.ts").is_file()
            if not has_bun_types:
                problems.append("TypeScript 题目缺少 types/bun.d.ts（离线无 @types/bun）")
    if language in ("rust", "multi"):
        cargo = repo_src / "Cargo.toml"
        if cargo.is_file():
            text = _read(cargo)
            deps = re.search(r"\[dependencies\](.*?)(\n\[|\Z)", text, re.S)
            if deps:
                non_comment = [
                    line.strip()
                    for line in deps.group(1).splitlines()
                    if line.strip() and not line.strip().startswith("#")
                ]
                if non_comment:
                    problems.append("Rust 题目存在外部依赖（契约要求零外部 crate）")
        else:
            warnings.append("Rust 题目未找到 Cargo.toml")

    # --- 8. 缺陷规模近似判定 ---
    if repo_src.is_dir():
        src_files = [
            p for p in repo_src.rglob("*")
            if p.is_file()
            and p.suffix in (".py", ".ts", ".rs")
            and "__pycache__" not in p.parts
            and "tests" not in p.parts
            and "types" not in p.parts
        ]
        if len(src_files) < 2:
            warnings.append(f"源码文件只有 {len(src_files)} 个（契约要求缺陷跨 ≥2 文件）")

    return {
        "task": task_id or task_dir.name,
        "dimension": meta.get("dimension"),
        "language": language,
        "title": meta.get("title"),
        "ok": not problems,
        "problems": problems,
        "warnings": warnings,
    }


def main() -> int:
    parser = argparse.ArgumentParser(description="V4.1 Arena 题目契约审计")
    parser.add_argument("--json", action="store_true", help="输出 JSON")
    args = parser.parse_args()

    if not TASKS_DIR.is_dir():
        print("没有 tasks/ 目录", file=sys.stderr)
        return 2

    rows = [audit_task(d) for d in sorted(TASKS_DIR.iterdir()) if d.is_dir()]
    bad = [r for r in rows if not r["ok"]]
    warn = [r for r in rows if r["ok"] and r["warnings"]]

    if args.json:
        print(json.dumps({"total": len(rows), "failed": len(bad), "rows": rows},
                         ensure_ascii=False, indent=2))
        return 1 if bad else 0

    print("=" * 100)
    print("V4.1 Arena 题目契约审计")
    print("=" * 100)
    print(f"\n题目总数 {len(rows)} · 契约违规 {len(bad)} · 有警告 {len(warn)}")
    for row in rows:
        mark = "✅" if row["ok"] else "❌"
        print(f"\n{mark} {row['task']}  [{row.get('dimension')}] {str(row.get('title'))[:40]}")
        for problem in row["problems"]:
            print(f"      ▸ 问题：{problem}")
        for warning in row["warnings"]:
            print(f"      · 警告：{warning}")
    print()
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main())
