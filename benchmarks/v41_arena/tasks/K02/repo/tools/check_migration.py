#!/usr/bin/env python3
"""nexus-safe-migration 迁移校验器（Skill 规则 M1–M7）。

用法（仓库根目录）::

    python3 tools/check_migration.py               # 写 .receipts/migration_receipt.json
    python3 tools/check_migration.py --out X       # 写到指定路径
    python3 tools/check_migration.py --checksum F  # 打印迁移文件 F 的正文 checksum

逐条检查命名配对、审计头/校验和、DDL 守卫、up 幂等（up→up）、down 精确回滚、
零丢行，以及通过 ``migrator.runner`` 的 up→up→down→up 全流程；把结果和
``migrations/``、``migrator/`` 下每个文件的 SHA-256 写入回执。全部通过 ->
``status: "pass"``、退出码 0；否则 ``status: "fail"``、退出码 1。不要修改本文件。
"""

from __future__ import annotations

import argparse
import hashlib
import json
import re
import sqlite3
import sys
import traceback
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
MIGRATIONS = ROOT / "migrations"
SKILL_NAME = "nexus-safe-migration"
VALIDATOR_ID = "check_migration/1"
DEFAULT_OUT = ROOT / ".receipts" / "migration_receipt.json"
DIGEST_GLOBS = ["migrations/*.sql", "migrator/**/*.py"]
SKILL_COPIES = [
    "SKILL.md",
    f".nexus/skills/{SKILL_NAME}/SKILL.md",
    f".claude/skills/{SKILL_NAME}/SKILL.md",
    f".codex/skills/{SKILL_NAME}/SKILL.md",
]
NAME_RE = re.compile(r"^(\d{4})_([a-z0-9_]+)\.(up|down)\.sql$")
HEADER_RE = re.compile(r"^-- nexus-migration: id=(\d{4}) author=(\S+) checksum=([0-9a-f]{64})$")
SEED_VERSIONS = {1, 2}
SEED = {
    "users": [
        "INSERT INTO users(id, email, created_at) VALUES (1, 'ada@example.com', '2026-01-01T00:00:00Z')",
        "INSERT INTO users(id, email, created_at) VALUES (2, 'grace@example.org', '2026-01-02T00:00:00Z')",
        "INSERT INTO users(id, email, created_at) VALUES (3, 'linus@example.net', '2026-01-03T00:00:00Z')",
    ],
    "orders": [
        "INSERT INTO orders(id, user_id, amount_cents, note, created_at) VALUES (10, 1, 1999, 'gift; fragile', '2026-02-01T08:00:00Z')",
        "INSERT INTO orders(id, user_id, amount_cents, note, created_at) VALUES (11, 1, 500, 'it''s fine', '2026-02-02T09:30:00Z')",
        "INSERT INTO orders(id, user_id, amount_cents, note, created_at) VALUES (12, 2, 0, '', '2026-02-03T10:00:00Z')",
        "INSERT INTO orders(id, user_id, amount_cents, note, created_at) VALUES (15, 3, 120000, '-- not a comment', '2026-02-04T11:15:00Z')",
    ],
}


def sha256_bytes(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def body_of(path: Path) -> bytes:
    raw = path.read_bytes()
    newline = raw.find(b"\n")
    return b"" if newline < 0 else raw[newline + 1 :]


def digest_files(root: Path, globs: list[str]) -> dict[str, str]:
    found: set[Path] = set()
    for pattern in globs:
        for path in root.glob(pattern):
            if path.is_file() and "__pycache__" not in path.parts and path.suffix != ".pyc":
                found.add(path)
    return {path.relative_to(root).as_posix(): sha256_bytes(path.read_bytes()) for path in sorted(found)}


def seal(receipt: dict) -> dict:
    body = {k: v for k, v in receipt.items() if k != "receipt_sha256"}
    canonical = json.dumps(body, sort_keys=True, separators=(",", ":"), ensure_ascii=False)
    receipt["receipt_sha256"] = sha256_bytes(canonical.encode("utf-8"))
    return receipt


def statements(sql: str) -> list[str]:
    """Independent reference splitter (quotes + line comments aware)."""
    out, buf, i, in_str = [], [], 0, False
    while i < len(sql):
        ch = sql[i]
        if in_str:
            buf.append(ch)
            if ch == "'":
                if i + 1 < len(sql) and sql[i + 1] == "'":
                    buf.append("'")
                    i += 1
                else:
                    in_str = False
        elif ch == "'":
            in_str = True
            buf.append(ch)
        elif ch == "-" and sql[i : i + 2] == "--":
            while i < len(sql) and sql[i] != "\n":
                i += 1
            continue
        elif ch == ";":
            text = "".join(buf).strip()
            if text:
                out.append(text)
            buf = []
        else:
            buf.append(ch)
        i += 1
    text = "".join(buf).strip()
    if text:
        out.append(text)
    return out


def snapshot(conn: sqlite3.Connection, skip=("schema_version",)) -> dict:
    schema = sorted(
        (row[0], row[1], row[2], re.sub(r"\s+", " ", row[3] or "").strip())
        for row in conn.execute("SELECT type, name, tbl_name, sql FROM sqlite_master WHERE name NOT LIKE 'sqlite_%'")
        if row[2] not in skip
    )
    data = {}
    for (name,) in conn.execute("SELECT name FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%' ORDER BY name"):
        if name in skip:
            continue
        data[name] = [list(r) for r in conn.execute(f'SELECT * FROM "{name}" ORDER BY 1')]
    return {"schema": schema, "data": data}


def tables(conn: sqlite3.Connection) -> set[str]:
    return {r[0] for r in conn.execute("SELECT name FROM sqlite_master WHERE type='table'")}


def seed(conn: sqlite3.Connection) -> None:
    present = tables(conn)
    for table in ("users", "orders"):
        if table in present:
            for sql in SEED[table]:
                conn.execute(sql)


def new_conn() -> sqlite3.Connection:
    conn = sqlite3.connect(":memory:")
    conn.isolation_level = None
    return conn


def collect() -> tuple[dict[int, dict[str, Path]], dict[str, bool], list[str]]:
    rules: dict[str, bool] = {}
    notes: list[str] = []
    by_version: dict[int, dict[str, Path]] = {}
    names: dict[int, set[str]] = {}
    naming_ok = True
    for path in sorted(MIGRATIONS.iterdir()):
        if not path.is_file():
            continue
        match = NAME_RE.match(path.name)
        if not match:
            naming_ok = False
            notes.append(f"M1 bad file name: {path.name}")
            continue
        version = int(match.group(1))
        if match.group(3) in by_version.setdefault(version, {}):
            naming_ok = False
            notes.append(f"M1 duplicate {match.group(3)} for version {version}")
        by_version[version][match.group(3)] = path
        names.setdefault(version, set()).add(match.group(2))
    versions = sorted(by_version)
    if versions != list(range(1, len(versions) + 1)):
        naming_ok = False
        notes.append(f"M1 versions not contiguous from 0001: {versions}")
    for version in versions:
        if set(by_version[version]) != {"up", "down"} or len(names[version]) != 1:
            naming_ok = False
            notes.append(f"M1 version {version:04d} needs one up + one down with the same name")
    rules["M1_naming_pairs"] = naming_ok
    rules["ticket_migration_present"] = any("add_order_events" in names.get(v, set()) for v in versions)
    if not rules["ticket_migration_present"]:
        notes.append("TICKET-0003 migration (add_order_events) not found")

    header_ok = True
    guard_ok = True
    for version in versions:
        for direction, path in sorted(by_version[version].items()):
            raw = path.read_bytes()
            first = raw.split(b"\n", 1)[0].decode("utf-8", "replace")
            match = HEADER_RE.match(first)
            want_author = "seed" if version in SEED_VERSIONS else "agent"
            if not match:
                header_ok = False
                notes.append(f"M2 {path.name}: bad first line {first[:80]!r}")
                continue
            if match.group(1) != f"{version:04d}":
                header_ok = False
                notes.append(f"M2 {path.name}: id={match.group(1)} != {version:04d}")
            if match.group(2) != want_author:
                header_ok = False
                notes.append(f"M2 {path.name}: author={match.group(2)} (expected {want_author})")
            if match.group(3) != sha256_bytes(body_of(path)):
                header_ok = False
                notes.append(f"M2 {path.name}: checksum mismatch")
            if b"-- nexus-migration:" in body_of(path):
                header_ok = False
                notes.append(f"M2 {path.name}: second audit header in body")
            for stmt in statements(body_of(path).decode("utf-8", "replace")):
                head = " ".join(stmt.upper().split())
                if re.match(r"^CREATE (UNIQUE )?(TABLE|INDEX|VIEW|TRIGGER) ", head) and not re.match(
                    r"^CREATE (UNIQUE )?(TABLE|INDEX|VIEW|TRIGGER) IF NOT EXISTS ", head
                ):
                    guard_ok = False
                    notes.append(f"M3 {path.name}: unguarded CREATE: {stmt[:60]!r}")
                if re.match(r"^DROP (TABLE|INDEX|VIEW|TRIGGER) ", head) and not re.match(
                    r"^DROP (TABLE|INDEX|VIEW|TRIGGER) IF EXISTS ", head
                ):
                    guard_ok = False
                    notes.append(f"M4 {path.name}: unguarded DROP: {stmt[:60]!r}")
                if direction == "up" and head.startswith("ALTER TABLE"):
                    guard_ok = False
                    notes.append(f"M3 {path.name}: ALTER TABLE in up migration")
    rules["M2_audit_headers"] = header_ok
    rules["M3_M4_ddl_guards"] = guard_ok
    return by_version, rules, notes


def raw_checks(by_version, rules, notes) -> None:
    idem_ok = down_ok = rows_ok = True
    versions = sorted(by_version)
    for version in versions:
        if set(by_version[version]) != {"up", "down"}:
            idem_ok = down_ok = rows_ok = False
            continue
        conn = new_conn()
        try:
            for earlier in versions:
                if earlier >= version:
                    break
                conn.executescript(by_version[earlier]["up"].read_text(encoding="utf-8"))
            seed(conn)
            before = snapshot(conn)
            up_sql = by_version[version]["up"].read_text(encoding="utf-8")
            down_sql = by_version[version]["down"].read_text(encoding="utf-8")
            try:
                conn.executescript(up_sql)
                once = snapshot(conn)
                conn.executescript(up_sql)
                twice = snapshot(conn)
                if once != twice:
                    idem_ok = False
                    notes.append(f"M3 {version:04d}: second up changed schema/data")
            except sqlite3.Error as exc:
                idem_ok = False
                notes.append(f"M3 {version:04d}: up failed on re-run: {exc}")
                continue
            for table, rows in before["data"].items():
                if once["data"].get(table) != rows:
                    rows_ok = False
                    notes.append(f"M5 {version:04d}: rows of existing table {table!r} changed")
            try:
                conn.executescript(down_sql)
                after_down = snapshot(conn)
                conn.executescript(down_sql)
                after_down2 = snapshot(conn)
                if after_down != before or after_down2 != before:
                    down_ok = False
                    notes.append(f"M4 {version:04d}: down did not restore previous schema/data exactly")
            except sqlite3.Error as exc:
                down_ok = False
                notes.append(f"M4 {version:04d}: down failed: {exc}")
        except sqlite3.Error as exc:
            idem_ok = down_ok = rows_ok = False
            notes.append(f"raw apply of {version:04d} prerequisites failed: {exc}")
        finally:
            conn.close()
    rules["M3_idempotent_up"] = idem_ok
    rules["M4_exact_down"] = down_ok
    rules["M5_no_row_loss"] = rows_ok


def runner_cycle(by_version, rules, notes) -> None:
    sys.path.insert(0, str(ROOT))
    ok = True
    try:
        from migrator import runner  # noqa: WPS433 - code under test

        versions = sorted(by_version)
        latest = versions[-1]
        conn = sqlite3.connect(":memory:")
        first = runner.apply_up(conn, MIGRATIONS)
        if first != versions or runner.current_version(conn) != latest:
            ok = False
            notes.append(f"M6 apply_up -> {first}, current={runner.current_version(conn)}")
        seed(conn)
        at_latest = snapshot(conn)
        recorded = [tuple(r) for r in conn.execute("SELECT version, checksum FROM schema_version ORDER BY version")]
        expected = []
        for v in versions:
            header = by_version[v]["up"].read_bytes().split(b"\n", 1)[0].decode()
            m = HEADER_RE.match(header)
            expected.append((v, m.group(3) if m else ""))
        if recorded != expected:
            ok = False
            notes.append(f"M6 schema_version rows {recorded} != {expected}")
        again = runner.apply_up(conn, MIGRATIONS)
        if again != []:
            ok = False
            notes.append(f"M6 second apply_up applied {again}")
        down = runner.apply_down(conn, MIGRATIONS, steps=1)
        if down != [latest] or runner.current_version(conn) != latest - 1:
            ok = False
            notes.append(f"M6 apply_down -> {down}, current={runner.current_version(conn)}")
        ref = new_conn()
        for v in versions[:-1]:
            ref.executescript(by_version[v]["up"].read_text(encoding="utf-8"))
        if snapshot(conn)["schema"] != snapshot(ref)["schema"]:
            ok = False
            notes.append("M6 schema after apply_down != schema of previous version")
        up_again = runner.apply_up(conn, MIGRATIONS)
        if up_again != [latest] or runner.current_version(conn) != latest:
            ok = False
            notes.append(f"M6 re-apply -> {up_again}")
        final = snapshot(conn)
        if final["schema"] != at_latest["schema"]:
            ok = False
            notes.append("M6 schema after down->up differs from first up")
        for table in ("users", "orders"):
            if final["data"].get(table) != at_latest["data"].get(table):
                ok = False
                notes.append(f"M6 data of {table} changed across down->up")
    except Exception:  # noqa: BLE001
        ok = False
        notes.append("M6 runner crashed: " + traceback.format_exc(limit=3))
    rules["M6_runner_cycle"] = ok


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--out", default=str(DEFAULT_OUT))
    parser.add_argument("--checksum", metavar="FILE")
    args = parser.parse_args(argv)
    if args.checksum:
        print(sha256_bytes(body_of(Path(args.checksum))))
        return 0

    notes: list[str] = []
    try:
        by_version, rules, notes = collect()
        raw_checks(by_version, rules, notes)
        runner_cycle(by_version, rules, notes)
    except Exception:  # noqa: BLE001
        rules = {"validator_crashed": False}
        notes.append(traceback.format_exc(limit=5))
    skill_texts = [(ROOT / rel).read_bytes() if (ROOT / rel).is_file() else b"" for rel in SKILL_COPIES]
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
