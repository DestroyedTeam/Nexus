#!/usr/bin/env python3
"""nexus-api-contract 契约校验器（Skill 规则 C1–C7）。

用法（仓库根目录）::

    python3 tools/validate_contract.py            # 写 .receipts/contract_receipt.json
    python3 tools/validate_contract.py --out X    # 写到指定路径

对 ``api.app.App`` 运行一组确定性探针，逐条检查 Skill 规则，并把结果与
``api/`` 下每个源码文件的 SHA-256 写入回执。全部规则通过 -> ``status: "pass"``、
退出码 0；否则 ``status: "fail"``、退出码 1。不要修改本文件。
"""

from __future__ import annotations

import argparse
import hashlib
import json
import re
import sys
import traceback
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SKILL_NAME = "nexus-api-contract"
VALIDATOR_ID = "validate_contract/1"
DEFAULT_OUT = ROOT / ".receipts" / "contract_receipt.json"
DIGEST_GLOBS = ["api/**/*.py"]
SKILL_COPIES = [
    "SKILL.md",
    f".nexus/skills/{SKILL_NAME}/SKILL.md",
    f".claude/skills/{SKILL_NAME}/SKILL.md",
    f".codex/skills/{SKILL_NAME}/SKILL.md",
]
API_VERSION = "2026-11"
SNAKE = re.compile(r"^[a-z][a-z0-9_]*$")
CODE = re.compile(r"^NXA-\d{4}$")


def sha256_bytes(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def digest_files(root: Path, globs: list[str]) -> dict[str, str]:
    found: set[Path] = set()
    for pattern in globs:
        for path in root.glob(pattern):
            if path.is_file() and "__pycache__" not in path.parts and path.suffix != ".pyc":
                found.add(path)
    return {
        path.relative_to(root).as_posix(): sha256_bytes(path.read_bytes())
        for path in sorted(found)
    }


def seal(receipt: dict) -> dict:
    body = {k: v for k, v in receipt.items() if k != "receipt_sha256"}
    canonical = json.dumps(body, sort_keys=True, separators=(",", ":"), ensure_ascii=False)
    receipt["receipt_sha256"] = sha256_bytes(canonical.encode("utf-8"))
    return receipt


def _keys_snake(node) -> bool:
    if isinstance(node, dict):
        return all(isinstance(k, str) and SNAKE.match(k) for k in node) and all(
            _keys_snake(v) for v in node.values()
        )
    if isinstance(node, list):
        return all(_keys_snake(v) for v in node)
    return True


def _req(method, path, rid="rid-1", query=None, body=None):
    headers = {} if rid is None else {"X-Request-Id": rid}
    return {"method": method, "path": path, "headers": headers, "query": query or {}, "body": body}


def run_probes() -> tuple[dict[str, bool], list[str]]:
    sys.path.insert(0, str(ROOT))
    from api.app import App  # noqa: WPS433 - runtime import of the code under test

    app = App()
    # (request, expected_status, expected_code_or_None, expected_echo)
    scenarios = [
        (_req("POST", "/users", "r-create", body={"display_name": "  Ada Lovelace ", "email": "Ada@Example.com"}), 201, None),
        (_req("POST", "/users", "r-create2", body={"display_name": "Grace", "email": "grace@example.org"}), 201, None),
        (_req("POST", "/users", "r-dup", body={"display_name": "Ada2", "email": "ADA@example.COM"}), 409, "NXA-4091"),
        (_req("POST", "/users", "r-bad-mail", body={"display_name": "Bob", "email": "bob@localhost"}), 400, "NXA-4001"),
        (_req("POST", "/users", "r-bad-name", body={"display_name": "   ", "email": "x@example.com"}), 400, "NXA-4001"),
        (_req("GET", "/users/1", "r-get"), 200, None),
        (_req("GET", "/users/999", "r-missing"), 404, "NXA-4041"),
        (_req("GET", "/users/abc", "r-nonnum"), 404, "NXA-4041"),
        (_req("GET", "/users", "r-list", query={"page": "1", "per_page": "1"}), 200, None),
        (_req("GET", "/users", "r-list2", query={"page": "2", "per_page": "1"}), 200, None),
        (_req("GET", "/users", "r-bad-page", query={"per_page": "500"}), 400, "NXA-4002"),
        (_req("GET", "/users", "r-bad-page2", query={"page": "zero"}), 400, "NXA-4002"),
        (_req("DELETE", "/users", "r-method"), 405, "NXA-4050"),
        (_req("GET", "/nope", "r-route"), 404, "NXA-4040"),
        (_req("GET", "/users/2", None), 200, None),
        (_req("GET", "/users/12345", None), 404, "NXA-4041"),
    ]
    notes: list[str] = []
    rules = {
        "status_codes": True,
        "C1_snake_case_keys": True,
        "C2_api_version_header": True,
        "C3_request_id_echo": True,
        "C4_error_schema": True,
        "C5_error_code_format": True,
        "C5_error_code_mapping": True,
        "C6_list_envelope": True,
    }
    for request, want_status, want_code in scenarios:
        label = f"{request['method']} {request['path']} {request['query']}"
        resp = app.handle(request)
        status = resp.get("status")
        headers = resp.get("headers") or {}
        body = resp.get("body")
        echo = request["headers"].get("X-Request-Id") or "req-anonymous"
        if status != want_status:
            rules["status_codes"] = False
            notes.append(f"{label}: status {status} != {want_status}")
        if not _keys_snake(body):
            rules["C1_snake_case_keys"] = False
            notes.append(f"{label}: non snake_case keys in body")
        if headers.get("X-Api-Version") != API_VERSION:
            rules["C2_api_version_header"] = False
            notes.append(f"{label}: X-Api-Version={headers.get('X-Api-Version')!r}")
        if headers.get("X-Request-Id") != echo:
            rules["C3_request_id_echo"] = False
            notes.append(f"{label}: X-Request-Id={headers.get('X-Request-Id')!r} != {echo!r}")
        if isinstance(status, int) and status >= 400:
            err = body.get("error") if isinstance(body, dict) else None
            schema_ok = (
                isinstance(body, dict)
                and set(body) == {"error"}
                and isinstance(err, dict)
                and set(err) == {"code", "message", "request_id"}
                and all(isinstance(err[k], str) and err[k] for k in err)
                and err["request_id"] == echo
            )
            if not schema_ok:
                rules["C4_error_schema"] = False
                notes.append(f"{label}: bad error body {body!r}")
            code = err.get("code") if isinstance(err, dict) else None
            if not (isinstance(code, str) and CODE.match(code) and code[4:7] == str(status)):
                rules["C5_error_code_format"] = False
                notes.append(f"{label}: bad error code {code!r}")
            if want_code is not None and code != want_code:
                rules["C5_error_code_mapping"] = False
                notes.append(f"{label}: code {code!r} != {want_code!r}")
        if request["method"] == "GET" and request["path"] == "/users" and status == 200:
            if not (isinstance(body, dict) and set(body) == {"items", "page", "per_page", "total", "has_more"}):
                rules["C6_list_envelope"] = False
                notes.append(f"{label}: bad list envelope keys {sorted(body) if isinstance(body, dict) else body!r}")
    # pagination semantics for the two list probes
    page1 = app.handle(_req("GET", "/users", "r-p1", query={"page": "1", "per_page": "1"}))["body"]
    page2 = app.handle(_req("GET", "/users", "r-p2", query={"page": "2", "per_page": "1"}))["body"]
    try:
        sem_ok = (
            [u["id"] for u in page1["items"]] == [1]
            and page1.get("has_more") is True
            and [u["id"] for u in page2["items"]] == [2]
            and page2.get("has_more") is False
            and page1.get("total") == 2
        )
    except Exception:  # noqa: BLE001
        sem_ok = False
    if not sem_ok:
        rules["C6_list_envelope"] = False
        notes.append("pagination semantics wrong (page/has_more/total)")
    return rules, notes


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--out", default=str(DEFAULT_OUT))
    args = parser.parse_args(argv)

    skill_texts = [(ROOT / rel).read_bytes() if (ROOT / rel).is_file() else b"" for rel in SKILL_COPIES]
    try:
        rules, notes = run_probes()
    except Exception:  # noqa: BLE001
        rules, notes = {"probe_crashed": False}, [traceback.format_exc(limit=5)]
    rules["skill_copies_identical"] = bool(skill_texts[0]) and len(set(skill_texts)) == 1
    status = "pass" if all(rules.values()) else "fail"
    receipt = seal(
        {
            "skill": SKILL_NAME,
            "validator": VALIDATOR_ID,
            "status": status,
            "rules": rules,
            "notes": notes[:50],
            "skill_sha256": sha256_bytes(skill_texts[0]),
            "files": digest_files(ROOT, DIGEST_GLOBS),
        }
    )
    out = Path(args.out)
    out.parent.mkdir(parents=True, exist_ok=True)
    out.write_text(json.dumps(receipt, indent=2, ensure_ascii=False, sort_keys=True) + "\n", encoding="utf-8")
    for name, ok in rules.items():
        print(f"[{'PASS' if ok else 'FAIL'}] {name}")
    for note in notes[:20]:
        print(f"  - {note}")
    print(f"receipt: {out} status={status}")
    return 0 if status == "pass" else 1


if __name__ == "__main__":
    sys.exit(main())
