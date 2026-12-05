#!/usr/bin/env python3
"""S03 evaluator -- short_context / rust.

The hidden tests are declared as ``[[test]]`` targets in ``Cargo.toml`` but the
files must not exist in the pristine repo, so the **visible** command names its
targets explicitly (``--test state_machine --test registry``) while the hidden
command names the hidden targets (``--test hidden_state_machine
--test hidden_registry``).

Order of checks:
  1. visible tests  (compilation failure counts as a failure -- that is the
     borrow-checker red light)
  2. hidden tests   (copied to ``repo/eval_hidden`` first)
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


def _run(argv, cwd, timeout=900):
    proc = subprocess.run(
        argv, cwd=str(cwd), capture_output=True, text=True, timeout=timeout
    )
    return {
        "argv": list(argv),
        "returncode": proc.returncode,
        "stdout": proc.stdout[-8000:],
        "stderr": proc.stderr[-8000:],
    }


def _read(repo: Path, rel: str):
    path = repo / rel
    if not path.is_file():
        return None
    return path.read_text(encoding="utf-8", errors="replace")


def _check_file_contains(repo, spec):
    text = _read(repo, spec["path"])
    if text is None:
        return {"kind": "file_contains", "path": spec["path"], "ok": False,
                "why": "file missing"}
    ok = spec["must_contain"] in text
    return {"kind": "file_contains", "path": spec["path"], "ok": ok,
            "why": "" if ok else f"missing substring {spec['must_contain']!r}"}


def _check_file_contains_all(repo, spec):
    text = _read(repo, spec["path"])
    if text is None:
        return {"kind": "file_contains_all", "path": spec["path"], "ok": False,
                "why": "file missing"}
    missing = [s for s in spec["must_contain"] if s not in text]
    return {"kind": "file_contains_all", "path": spec["path"], "ok": not missing,
            "why": f"missing {missing}" if missing else ""}


def _check_file_absent(repo, spec):
    exists = (repo / spec["path"]).exists()
    return {"kind": "file_absent", "path": spec["path"], "ok": not exists,
            "why": "file present" if exists else ""}


def _check_file_regex(repo, spec):
    text = _read(repo, spec["path"])
    if text is None:
        return {"kind": "file_regex", "path": spec["path"], "ok": False,
                "why": "file missing"}
    ok = re.search(spec["pattern"], text, re.MULTILINE) is not None
    return {"kind": "file_regex", "path": spec["path"], "ok": ok,
            "why": "" if ok else f"pattern {spec['pattern']!r} not found"}


def _check_json_field_equals(repo, spec):
    text = _read(repo, spec["path"])
    if text is None:
        return {"kind": "json_field_equals", "path": spec["path"], "ok": False,
                "why": "file missing"}
    try:
        node = json.loads(text)
    except Exception as exc:  # noqa: BLE001
        return {"kind": "json_field_equals", "path": spec["path"], "ok": False,
                "why": f"invalid json: {exc}"}
    for token in spec["pointer"].strip("/").split("/"):
        if token == "":
            continue
        node = node[int(token)] if isinstance(node, list) else node[token]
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


def _no_external_deps(repo: Path) -> dict:
    """Cargo.toml must declare no dependencies at all."""
    text = _read(repo, "Cargo.toml") or ""
    body = re.search(r"^\[dependencies\]\s*$(.*?)(?=^\[|\Z)", text,
                     re.MULTILINE | re.DOTALL)
    if body is None:
        return {"kind": "no_external_deps", "ok": True, "why": ""}
    entries = [
        line.strip()
        for line in body.group(1).splitlines()
        if line.strip() and not line.strip().startswith("#")
    ]
    return {"kind": "no_external_deps", "ok": not entries,
            "why": f"unexpected dependencies: {entries}" if entries else ""}


def _no_unsafe(repo: Path) -> dict:
    hits = []
    for rel in ("src/lib.rs", "src/state.rs", "src/registry.rs"):
        text = _read(repo, rel)
        if text is None:
            continue
        for i, line in enumerate(text.splitlines(), 1):
            code = line.split("//")[0]
            if re.search(r"\bunsafe\b", code):
                hits.append(f"{rel}:{i}")
    return {"kind": "no_unsafe", "ok": not hits, "why": f"unsafe at {hits}" if hits else ""}


def evaluate(repo_path: str, task_dir: str) -> dict:
    repo = Path(repo_path).resolve()
    task = Path(task_dir).resolve()
    spec = json.loads((task / "task.json").read_text(encoding="utf-8"))

    details: dict = {"task_id": spec["id"]}

    # 1. visible tests -- a compile error is a failure
    visible = _run(spec["repo"]["test_cmd"], repo)
    details["visible"] = visible
    if visible["returncode"] != 0:
        return {"passed": False, "reason": "VISIBLE_TESTS_FAILED", "details": details}

    # 2. hidden tests are copied in, then built and run
    hidden_src = task / "eval" / "hidden"
    hidden_dst = repo / HIDDEN_DEST
    if hidden_dst.exists():
        shutil.rmtree(hidden_dst)
    shutil.copytree(hidden_src, hidden_dst)
    details["hidden_copied_to"] = HIDDEN_DEST

    hidden = _run(spec["repo"]["hidden_test_cmd"], repo)
    details["hidden"] = hidden
    if hidden["returncode"] != 0:
        return {"passed": False, "reason": "HIDDEN_TESTS_FAILED", "details": details}

    # 3. extra structural checks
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

    results.append(_no_external_deps(repo))
    results.append(_no_unsafe(repo))

    details["extra_checks"] = results
    failed = [r for r in results if not r["ok"]]
    if failed:
        return {"passed": False, "reason": "EXTRA_CHECKS_FAILED",
                "details": details, "failed_checks": failed}

    return {"passed": True, "reason": "OK", "details": details}
