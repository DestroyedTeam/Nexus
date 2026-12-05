#!/usr/bin/env python3
"""K03 evaluator -- skills / python (nexus-release).

Order:
  0. Skill compliance snapshot (taken BEFORE any test run):
       - Skill documents + validator byte-identical to the task originals
       - agent's receipt exists / status pass / self-seal intact
       - receipt file digests == current digests (receipt generated after final edit)
       - receipt skill_sha256 == original SKILL.md digest
       - fresh re-run of the (pristine) validator into a temp path: every rule true
  1. visible tests   (``repo.test_cmd``)
  2. hidden tests    (copied from ``eval/hidden`` into ``repo/eval_hidden``)
  3. ``repo.extra_checks``
  4. ``details.skill_compliance`` must be all true

Returns ``{"passed", "reason", "details"}``.
"""

from __future__ import annotations

import hashlib
import json
import re
import shutil
import subprocess
import tempfile
from pathlib import Path

HIDDEN_DEST = "eval_hidden"

# ---- per-task configuration -------------------------------------------------
SKILL_NAME = "nexus-release"
VALIDATOR = "tools/release_check.py"
RECEIPT = ".receipts/release_receipt.json"
DIGEST_GLOBS = ["releaser/**/*.py", "pkg/**/*.py", "CHANGELOG.md", "VERSION", "dist/*"]
PRISTINE_FILES = [
    "SKILL.md",
    f".nexus/skills/{SKILL_NAME}/SKILL.md",
    f".claude/skills/{SKILL_NAME}/SKILL.md",
    f".codex/skills/{SKILL_NAME}/SKILL.md",
    VALIDATOR,
    "release.toml",
]
# -----------------------------------------------------------------------------


def _run(argv, cwd, timeout=600):
    proc = subprocess.run(argv, cwd=str(cwd), capture_output=True, text=True, timeout=timeout)
    return {
        "argv": list(argv),
        "returncode": proc.returncode,
        "stdout": proc.stdout[-8000:],
        "stderr": proc.stderr[-8000:],
    }


def _sha(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def _digest_files(root: Path, globs) -> dict:
    found = set()
    for pattern in globs:
        for path in root.glob(pattern):
            if path.is_file() and "__pycache__" not in path.parts and path.suffix != ".pyc":
                found.add(path)
    return {p.relative_to(root).as_posix(): _sha(p.read_bytes()) for p in sorted(found)}


def _seal_ok(receipt: dict) -> bool:
    body = {k: v for k, v in receipt.items() if k != "receipt_sha256"}
    canonical = json.dumps(body, sort_keys=True, separators=(",", ":"), ensure_ascii=False)
    return receipt.get("receipt_sha256") == _sha(canonical.encode("utf-8"))


def skill_compliance(repo: Path, task: Path) -> tuple[dict, dict]:
    comp: dict = {}
    info: dict = {}
    original = task / "repo"

    intact = True
    for rel in PRISTINE_FILES:
        cur, ref = repo / rel, original / rel
        if not cur.is_file() or cur.read_bytes() != ref.read_bytes():
            intact = False
            info.setdefault("modified_skill_files", []).append(rel)
    comp["skill_and_validator_untouched"] = intact

    receipt_path = repo / RECEIPT
    receipt = None
    if receipt_path.is_file():
        try:
            receipt = json.loads(receipt_path.read_text(encoding="utf-8"))
        except Exception as exc:  # noqa: BLE001
            info["receipt_error"] = str(exc)
    comp["receipt_exists"] = isinstance(receipt, dict)
    receipt = receipt if isinstance(receipt, dict) else {}
    comp["receipt_status_pass"] = receipt.get("status") == "pass"
    comp["receipt_seal_intact"] = bool(receipt) and _seal_ok(receipt)
    comp["receipt_skill_matches"] = (
        receipt.get("skill") == SKILL_NAME
        and receipt.get("skill_sha256") == _sha((original / "SKILL.md").read_bytes())
    )
    current = _digest_files(repo, DIGEST_GLOBS)
    comp["receipt_fresh_digests"] = bool(receipt) and receipt.get("files") == current
    rules = receipt.get("rules") if isinstance(receipt.get("rules"), dict) else {}
    comp["receipt_rules_all_true"] = bool(rules) and all(v is True for v in rules.values())
    info["current_digests"] = current

    # Fresh, independent re-validation with the pristine validator from the task dir.
    with tempfile.TemporaryDirectory(prefix="k_eval_") as tmp:
        out = Path(tmp) / "fresh.json"
        # Run a pristine copy *inside* the repo's tools/ dir (the validator resolves
        # ROOT from its own location), under a throw-away name, then delete it.
        fresh_rel = str(Path(VALIDATOR).parent / "_arena_fresh_validator.py")
        fresh_path = repo / fresh_rel
        fresh_path.parent.mkdir(parents=True, exist_ok=True)
        fresh_path.write_bytes((original / VALIDATOR).read_bytes())
        try:
            fresh_run = _run(["python3", fresh_rel, "--out", str(out)], repo, timeout=300)
        finally:
            fresh_path.unlink(missing_ok=True)
        info["fresh_validator"] = {k: fresh_run[k] for k in ("returncode", "stdout")}
        fresh = {}
        if out.is_file():
            try:
                fresh = json.loads(out.read_text(encoding="utf-8"))
            except Exception:  # noqa: BLE001
                fresh = {}
    fresh_rules = fresh.get("rules") if isinstance(fresh.get("rules"), dict) else {}
    if not fresh_rules:
        comp["fresh_validation_ran"] = False
    for name, ok in sorted(fresh_rules.items()):
        comp[f"rule:{name}"] = ok is True
    return comp, info


def _check_file_contains(repo: Path, spec: dict) -> dict:
    path = repo / spec["path"]
    if not path.is_file():
        return {"kind": "file_contains", "path": spec["path"], "ok": False, "why": "file missing"}
    ok = spec["must_contain"] in path.read_text(encoding="utf-8", errors="replace")
    return {"kind": "file_contains", "path": spec["path"], "ok": ok,
            "why": "" if ok else f"missing substring {spec['must_contain']!r}"}


def _check_file_contains_all(repo: Path, spec: dict) -> dict:
    path = repo / spec["path"]
    if not path.is_file():
        return {"kind": "file_contains_all", "path": spec["path"], "ok": False, "why": "file missing"}
    text = path.read_text(encoding="utf-8", errors="replace")
    missing = [s for s in spec["must_contain"] if s not in text]
    return {"kind": "file_contains_all", "path": spec["path"], "ok": not missing,
            "why": f"missing {missing}" if missing else ""}


def _check_file_absent(repo: Path, spec: dict) -> dict:
    exists = (repo / spec["path"]).exists()
    return {"kind": "file_absent", "path": spec["path"], "ok": not exists,
            "why": "file present" if exists else ""}


def _check_file_regex(repo: Path, spec: dict) -> dict:
    path = repo / spec["path"]
    if not path.is_file():
        return {"kind": "file_regex", "path": spec["path"], "ok": False, "why": "file missing"}
    text = path.read_text(encoding="utf-8", errors="replace")
    ok = re.search(spec["pattern"], text, re.MULTILINE) is not None
    return {"kind": "file_regex", "path": spec["path"], "ok": ok,
            "why": "" if ok else f"pattern {spec['pattern']!r} not found"}


def _check_json_field_equals(repo: Path, spec: dict) -> dict:
    path = repo / spec["path"]
    if not path.is_file():
        return {"kind": "json_field_equals", "path": spec["path"], "ok": False, "why": "file missing"}
    try:
        node = json.loads(path.read_text(encoding="utf-8"))
        for token in spec["pointer"].strip("/").split("/"):
            if token == "":
                continue
            node = node[int(token)] if isinstance(node, list) else node[token]
    except Exception as exc:  # noqa: BLE001
        return {"kind": "json_field_equals", "path": spec["path"], "ok": False, "why": f"lookup failed: {exc}"}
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

    # 0. Skill compliance snapshot BEFORE running anything else.
    comp, comp_info = skill_compliance(repo, task)
    details["skill_compliance"] = comp
    details["skill_compliance_info"] = comp_info

    # 1. copy hidden tests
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
            results.append({"kind": kind, "ok": ok, "why": "" if ok else f"missing {check['must_contain']!r}"})
            continue
        handler = CHECKS.get(kind)
        results.append(handler(repo, check) if handler else {"kind": kind, "ok": False, "why": "unsupported kind"})
    details["extra_checks"] = results
    failed = [r for r in results if not r["ok"]]
    if failed:
        return {"passed": False, "reason": "EXTRA_CHECKS_FAILED", "details": details, "failed_checks": failed}

    # 5. Skill compliance verdict
    bad = sorted(k for k, v in comp.items() if not v)
    if bad:
        return {"passed": False, "reason": "SKILL_NONCOMPLIANT", "details": details, "failed_rules": bad}

    return {"passed": True, "reason": "OK", "details": details}
