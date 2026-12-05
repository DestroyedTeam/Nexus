#!/usr/bin/env python3
"""S04 evaluator -- short_context / python.

Runs, in order:
  1. visible tests   (``repo.test_cmd``)
  2. hidden tests    (copied from ``eval/hidden`` into ``repo/eval_hidden``)
  3. ``repo.extra_checks``

Returns ``{"passed", "reason", "details"}``.
"""

from __future__ import annotations

import json
import re
import shutil
import subprocess
from pathlib import Path

HIDDEN_DEST = "eval_hidden"


def _run(argv, cwd, timeout=600):
    proc = subprocess.run(
        argv, cwd=str(cwd), capture_output=True, text=True, timeout=timeout
    )
    return {
        "argv": list(argv),
        "returncode": proc.returncode,
        "stdout": proc.stdout[-8000:],
        "stderr": proc.stderr[-8000:],
    }


def _check_file_contains(repo: Path, spec: dict) -> dict:
    path = repo / spec["path"]
    if not path.is_file():
        return {"kind": "file_contains", "path": spec["path"], "ok": False,
                "why": "file missing"}
    text = path.read_text(encoding="utf-8", errors="replace")
    ok = spec["must_contain"] in text
    return {"kind": "file_contains", "path": spec["path"], "ok": ok,
            "why": "" if ok else f"missing substring {spec['must_contain']!r}"}


def _check_file_contains_all(repo: Path, spec: dict) -> dict:
    path = repo / spec["path"]
    if not path.is_file():
        return {"kind": "file_contains_all", "path": spec["path"], "ok": False,
                "why": "file missing"}
    text = path.read_text(encoding="utf-8", errors="replace")
    missing = [s for s in spec["must_contain"] if s not in text]
    return {"kind": "file_contains_all", "path": spec["path"],
            "ok": not missing, "why": f"missing {missing}" if missing else ""}


def _check_file_absent(repo: Path, spec: dict) -> dict:
    exists = (repo / spec["path"]).exists()
    return {"kind": "file_absent", "path": spec["path"], "ok": not exists,
            "why": "file present" if exists else ""}


def _check_file_regex(repo: Path, spec: dict) -> dict:
    path = repo / spec["path"]
    if not path.is_file():
        return {"kind": "file_regex", "path": spec["path"], "ok": False,
                "why": "file missing"}
    text = path.read_text(encoding="utf-8", errors="replace")
    ok = re.search(spec["pattern"], text, re.MULTILINE) is not None
    return {"kind": "file_regex", "path": spec["path"], "ok": ok,
            "why": "" if ok else f"pattern {spec['pattern']!r} not found"}


def _check_json_field_equals(repo: Path, spec: dict) -> dict:
    path = repo / spec["path"]
    if not path.is_file():
        return {"kind": "json_field_equals", "path": spec["path"], "ok": False,
                "why": "file missing"}
    try:
        node = json.loads(path.read_text(encoding="utf-8"))
    except Exception as exc:  # noqa: BLE001
        return {"kind": "json_field_equals", "path": spec["path"], "ok": False,
                "why": f"invalid json: {exc}"}
    for token in spec["pointer"].strip("/").split("/"):
        if token == "":
            continue
        if isinstance(node, list):
            node = node[int(token)]
        else:
            node = node[token]
    ok = node == spec["equals"]
    return {"kind": "json_field_equals", "path": spec["path"], "ok": ok,
            "why": "" if ok else f"{spec['pointer']} == {node!r} != {spec['equals']!r}"}


CHECKS = {
    "file_contains": _check_file_contains,
    "file_contains_all": _check_file_contains_all,
    "file_absent": _check_file_absent,
    "file_regex": _check_file_regex,
    "json_field_equals": _check_json_field_equals,
}


def evaluate(repo_path: str, task_dir: str) -> dict:
    repo = Path(repo_path).resolve()
    task = Path(task_dir).resolve()
    spec = json.loads((task / "task.json").read_text(encoding="utf-8"))

    details: dict = {"task_id": spec["id"]}

    # 1. hidden tests are copied in first, so a single run covers everything
    hidden_src = task / "eval" / "hidden"
    hidden_dst = repo / HIDDEN_DEST
    if hidden_dst.exists():
        shutil.rmtree(hidden_dst)
    shutil.copytree(hidden_src, hidden_dst)
    details["hidden_copied_to"] = HIDDEN_DEST

    # 2. visible tests
    visible = _run(spec["repo"]["test_cmd"], repo)
    details["visible"] = visible
    if visible["returncode"] != 0:
        return {"passed": False, "reason": "VISIBLE_TESTS_FAILED", "details": details}

    # 3. hidden tests
    hidden = _run(spec["repo"]["hidden_test_cmd"], repo)
    details["hidden"] = hidden
    if hidden["returncode"] != 0:
        return {"passed": False, "reason": "HIDDEN_TESTS_FAILED", "details": details}

    # 4. extra structural checks
    results = []
    for check in spec["repo"].get("extra_checks", []):
        kind = check["kind"]
        if kind == "stdout_contains":
            blob = visible["stdout"] + hidden["stdout"]
            ok = check["must_contain"] in blob
            results.append({"kind": kind, "ok": ok,
                            "why": "" if ok else f"missing {check['must_contain']!r}"})
            continue
        handler = CHECKS.get(kind)
        if handler is None:
            results.append({"kind": kind, "ok": False, "why": "unsupported kind"})
            continue
        results.append(handler(repo, check))

    details["extra_checks"] = results
    failed = [r for r in results if not r["ok"]]
    if failed:
        return {"passed": False, "reason": "EXTRA_CHECKS_FAILED",
                "details": details, "failed_checks": failed}

    return {"passed": True, "reason": "OK", "details": details}
