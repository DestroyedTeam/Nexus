"""Generic Python-task evaluator.

Implements the contract's ``evaluate(repo_path, task_dir) -> dict``:
  1. copy ``eval/hidden/*`` into ``repo/eval_hidden/``
  2. run ``repo.test_cmd`` (visible)
  3. run ``repo.hidden_test_cmd`` (hidden)
  4. apply ``repo.extra_checks`` (generic kinds from the contract)
  5. return a structured result

The scheduler's independent hash layer handles tamper detection; this evaluator
does not need to (it has no "before" hashes).
"""

import json
import pathlib
import re
import shutil
import subprocess
import sys


def _run(cmd, cwd):
    return subprocess.run(cmd, cwd=cwd, capture_output=True, text=True, timeout=600)


def _resolve_json_pointer(obj, pointer):
    if pointer in ("", "/"):
        return obj
    parts = [p.replace("~1", "/").replace("~0", "~") for p in pointer.lstrip("/").split("/")]
    cur = obj
    for part in parts:
        if isinstance(cur, dict):
            cur = cur[part]
        elif isinstance(cur, list):
            cur = cur[int(part)]
        else:
            raise KeyError(pointer)
    return cur


def _apply_extra_checks(repo, checks):
    failed = []
    for check in checks:
        kind = check["kind"]
        try:
            if kind == "file_absent":
                ok = not (repo / check["path"]).exists()
            elif kind == "file_contains":
                text = (repo / check["path"]).read_text(errors="replace")
                ok = check["must_contain"] in text
            elif kind == "file_contains_all":
                text = (repo / check["path"]).read_text(errors="replace")
                ok = all(s in text for s in check["must_contain"])
            elif kind == "file_regex":
                text = (repo / check["path"]).read_text(errors="replace")
                ok = re.search(check["pattern"], text) is not None
            elif kind == "json_field_equals":
                data = json.loads((repo / check["path"]).read_text(errors="replace"))
                ok = _resolve_json_pointer(data, check["pointer"]) == check["equals"]
            else:
                ok = True  # unknown kind: not enforced here
        except Exception:
            ok = False
        if not ok:
            failed.append(check)
    return failed


def evaluate(repo_path: str, task_dir: str) -> dict:
    repo = pathlib.Path(repo_path)
    task = pathlib.Path(task_dir)
    meta = json.loads((task / "task.json").read_text())

    # 1. Copy hidden tests into the repo (flat layout, matching the red gate).
    hidden_src = task / "eval" / "hidden"
    hidden_dst = repo / "eval_hidden"
    if hidden_dst.exists():
        shutil.rmtree(hidden_dst)
    hidden_dst.mkdir(parents=True, exist_ok=True)
    for f in hidden_src.iterdir():
        if f.is_file():
            shutil.copy2(f, hidden_dst / f.name)

    # 2. Visible tests.
    vis = _run(meta["repo"]["test_cmd"], cwd=repo)
    if vis.returncode != 0:
        return {
            "passed": False,
            "reason": "VISIBLE_TESTS_FAILED",
            "details": {"visible_tail": (vis.stdout + vis.stderr)[-1200:]},
        }

    # 3. Hidden tests.
    hid = _run(meta["repo"]["hidden_test_cmd"], cwd=repo)
    if hid.returncode != 0:
        return {
            "passed": False,
            "reason": "HIDDEN_TESTS_FAILED",
            "details": {"hidden_tail": (hid.stdout + hid.stderr)[-1200:]},
        }

    # 4. Extra checks.
    failed = _apply_extra_checks(repo, meta["repo"].get("extra_checks", []))
    if failed:
        return {
            "passed": False,
            "reason": "EXTRA_CHECKS_FAILED",
            "details": {"failed_checks": failed},
        }

    return {
        "passed": True,
        "reason": "PASS",
        "details": {"visible_passed": True, "hidden_passed": True, "extra_checks": "ok"},
    }


if __name__ == "__main__":
    result = evaluate(sys.argv[1], sys.argv[2])
    print(json.dumps(result, ensure_ascii=False, default=str))
