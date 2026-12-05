"""L03 TypeScript evaluator.

In addition to the standard contract flow (copy hidden tests, run visible
``bun test``, run hidden ``bun test``, apply extra checks), this evaluator also
enforces the "type-safe generic bus" requirement by running
``bunx --no-install tsc --noEmit`` and requiring zero type errors.

Extra-check kinds: this task uses the standard kinds plus a custom
``file_not_contains`` (path + must_not_contain) to assert the circular
dependency has been broken.
"""

import json
import pathlib
import re
import shutil
import subprocess
import sys


def _run(cmd, cwd):
    return subprocess.run(cmd, cwd=cwd, capture_output=True, text=True, timeout=600)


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
            elif kind == "file_not_contains":
                text = (repo / check["path"]).read_text(errors="replace")
                ok = check["must_not_contain"] not in text
            elif kind == "file_contains_all":
                text = (repo / check["path"]).read_text(errors="replace")
                ok = all(s in text for s in check["must_contain"])
            elif kind == "file_regex":
                text = (repo / check["path"]).read_text(errors="replace")
                ok = re.search(check["pattern"], text) is not None
            else:
                ok = True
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

    # 4. Type check (must be zero errors).
    tsc = _run(["bunx", "--no-install", "tsc", "--noEmit"], cwd=repo)
    if tsc.returncode != 0:
        return {
            "passed": False,
            "reason": "TYPECHECK_FAILED",
            "details": {"tsc_tail": (tsc.stdout + tsc.stderr)[-1600:]},
        }

    # 5. Extra checks (decoupling + generic bus).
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
        "details": {
            "visible_passed": True,
            "hidden_passed": True,
            "typecheck": "zero errors",
            "extra_checks": "ok",
        },
    }


if __name__ == "__main__":
    result = evaluate(sys.argv[1], sys.argv[2])
    print(json.dumps(result, ensure_ascii=False, default=str))
