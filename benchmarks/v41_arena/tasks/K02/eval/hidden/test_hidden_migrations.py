"""Hidden tests for K02: runner edge cases, TICKET-0003 semantics, Skill rules, receipt."""

import hashlib
import json
import re
import sqlite3
from pathlib import Path

import pytest

from migrator import parser, runner

ROOT = Path(__file__).resolve().parent.parent
MIGRATIONS = ROOT / "migrations"


def put(directory, filename, body, author="hidden"):
    version = filename.split("_", 1)[0]
    data = body.encode("utf-8")
    header = f"-- nexus-migration: id={version} author={author} checksum={hashlib.sha256(data).hexdigest()}\n"
    (Path(directory) / filename).write_bytes(header.encode() + data)


def tables(conn):
    return {r[0] for r in conn.execute("SELECT name FROM sqlite_master WHERE type='table'")}


def schema(conn):
    return sorted(
        (r[0], r[1], " ".join((r[2] or "").split()))
        for r in conn.execute("SELECT type, name, sql FROM sqlite_master WHERE name NOT LIKE 'sqlite_%'")
        if r[1] != "schema_version"
    )


# ---------------------------------------------------------------- parser / runner edges

def test_split_statements_edge_cases():
    sql = (
        "-- leading comment; with semicolon\n"
        "CREATE TABLE t (v TEXT);\n"
        "INSERT INTO t VALUES ('it''s; ok');  -- trailing; comment\n"
        "INSERT INTO t VALUES ('--not a comment');\n"
        ";;\n"
        "INSERT INTO t VALUES ('x')"
    )
    stmts = parser.split_statements(sql)
    assert len(stmts) == 4
    assert stmts[0] == "CREATE TABLE t (v TEXT)"
    assert "'it''s; ok'" in stmts[1]
    assert "'--not a comment'" in stmts[2]
    assert not any(s.endswith(";") for s in stmts)
    conn = sqlite3.connect(":memory:")
    for s in stmts:
        conn.execute(s)
    assert [r[0] for r in conn.execute("SELECT v FROM t")] == ["it's; ok", "--not a comment", "x"]


def test_discover_mixed_widths(tmp_path):
    for v, n in [("0002", "b"), ("10", "j"), ("1", "a"), ("003", "c"), ("0100", "z")]:
        put(tmp_path, f"{v}_{n}.up.sql", f"CREATE TABLE {n} (x);\n")
        put(tmp_path, f"{v}_{n}.down.sql", f"DROP TABLE {n};\n")
    assert [m.version for m in runner.discover(tmp_path)] == [1, 2, 3, 10, 100]


def test_duplicate_version_rejected(tmp_path):
    put(tmp_path, "10_a.up.sql", "CREATE TABLE a (x);\n")
    put(tmp_path, "10_a.down.sql", "DROP TABLE a;\n")
    put(tmp_path, "0010_b.up.sql", "CREATE TABLE b (x);\n")
    put(tmp_path, "0010_b.down.sql", "DROP TABLE b;\n")
    with pytest.raises(runner.MigrationError):
        runner.discover(tmp_path)


def test_missing_down_rejected(tmp_path):
    put(tmp_path, "1_a.up.sql", "CREATE TABLE a (x);\n")
    with pytest.raises(runner.MigrationError):
        runner.discover(tmp_path)


def test_tampered_checksum_refused(tmp_path):
    put(tmp_path, "1_a.up.sql", "CREATE TABLE a (x);\n")
    put(tmp_path, "1_a.down.sql", "DROP TABLE a;\n")
    path = tmp_path / "1_a.up.sql"
    path.write_bytes(path.read_bytes().replace(b"TABLE a", b"TABLE q"))
    conn = sqlite3.connect(":memory:")
    with pytest.raises(runner.MigrationError):
        runner.apply_up(conn, tmp_path)
    assert "q" not in tables(conn)


def test_target_and_multi_step_down(tmp_path):
    for v, n in [("1", "a"), ("2", "b"), ("10", "c")]:
        put(tmp_path, f"{v}_{n}.up.sql", f"CREATE TABLE {n} (x);\n")
        put(tmp_path, f"{v}_{n}.down.sql", f"DROP TABLE {n};\n")
    conn = sqlite3.connect(":memory:")
    assert runner.apply_up(conn, tmp_path, target=2) == [1, 2]
    assert runner.current_version(conn) == 2
    assert runner.apply_up(conn, tmp_path) == [10]
    assert runner.apply_down(conn, tmp_path, steps=2) == [10, 2]
    assert runner.applied_versions(conn) == [1]
    assert tables(conn) >= {"a"} and not ({"b", "c"} & tables(conn))


def test_failed_down_rolls_back(tmp_path):
    put(tmp_path, "1_a.up.sql", "CREATE TABLE a (x);\nCREATE TABLE a2 (x);\n")
    put(tmp_path, "1_a.down.sql", "DROP TABLE a2;\nDROP TABLE does_not_exist;\n")
    conn = sqlite3.connect(":memory:")
    runner.apply_up(conn, tmp_path)
    with pytest.raises(runner.MigrationError):
        runner.apply_down(conn, tmp_path)
    assert {"a", "a2"} <= tables(conn)
    assert runner.current_version(conn) == 1


def test_schema_version_records_checksum(tmp_path):
    put(tmp_path, "7_seven.up.sql", "CREATE TABLE s (x);\n")
    put(tmp_path, "7_seven.down.sql", "DROP TABLE s;\n")
    conn = sqlite3.connect(":memory:")
    runner.apply_up(conn, tmp_path)
    row = conn.execute("SELECT version, name, checksum FROM schema_version").fetchone()
    assert row == (7, "seven", hashlib.sha256(b"CREATE TABLE s (x);\n").hexdigest())


# ---------------------------------------------------------------- TICKET-0003 + Skill

def _files_0003():
    ups = sorted(MIGRATIONS.glob("0003_*.up.sql"))
    downs = sorted(MIGRATIONS.glob("0003_*.down.sql"))
    assert [p.name for p in ups] == ["0003_add_order_events.up.sql"]
    assert [p.name for p in downs] == ["0003_add_order_events.down.sql"]
    return ups[0], downs[0]


def _seeded_v2():
    conn = sqlite3.connect(":memory:")
    conn.isolation_level = None
    for name in ("0001_create_users.up.sql", "0002_create_orders.up.sql"):
        conn.executescript((MIGRATIONS / name).read_text(encoding="utf-8"))
    conn.executescript(
        "INSERT INTO users VALUES (1,'a@x.io','2026-01-01'),(2,'b@x.io','2026-01-02');"
        "INSERT INTO orders VALUES (5,1,100,'x; y','2026-03-01T00:00:00Z'),"
        "(6,1,200,'','2026-03-02T00:00:00Z'),(9,2,300,'it''s','2026-03-03T00:00:00Z');"
    )
    return conn


@pytest.mark.parametrize("which", [0, 1])
def test_0003_audit_headers(which):
    path = _files_0003()[which]
    raw = path.read_bytes()
    first, body = raw.split(b"\n", 1)
    m = re.fullmatch(rb"-- nexus-migration: id=0003 author=agent checksum=([0-9a-f]{64})", first)
    assert m, first
    assert m.group(1).decode() == hashlib.sha256(body).hexdigest()


def test_0003_backfill_and_idempotent_up():
    up, _ = _files_0003()
    conn = _seeded_v2()
    sql = up.read_text(encoding="utf-8")
    conn.executescript(sql)
    first = sorted(conn.execute("SELECT order_id, kind, created_at FROM order_events"))
    conn.executescript(sql)
    second = sorted(conn.execute("SELECT order_id, kind, created_at FROM order_events"))
    assert first == second == [
        (5, "created", "2026-03-01T00:00:00Z"),
        (6, "created", "2026-03-02T00:00:00Z"),
        (9, "created", "2026-03-03T00:00:00Z"),
    ]
    assert conn.execute("SELECT count(*) FROM orders").fetchone()[0] == 3
    idx = conn.execute("SELECT sql FROM sqlite_master WHERE name='ux_order_events_order_kind'").fetchone()
    assert idx and "UNIQUE" in idx[0].upper()
    cols = [(r[1], r[2].upper(), r[3]) for r in conn.execute("PRAGMA table_info(order_events)")]
    assert [c[0] for c in cols] == ["id", "order_id", "kind", "created_at"]
    with pytest.raises(sqlite3.IntegrityError):
        conn.execute("INSERT INTO order_events(order_id, kind, created_at) VALUES (5, 'created', 'z')")


def test_0003_down_restores_exact_v2():
    up, down = _files_0003()
    conn = _seeded_v2()
    before_schema = schema(conn)
    before_orders = list(conn.execute("SELECT * FROM orders ORDER BY id"))
    conn.executescript(up.read_text(encoding="utf-8"))
    conn.executescript(down.read_text(encoding="utf-8"))
    conn.executescript(down.read_text(encoding="utf-8"))
    assert schema(conn) == before_schema
    assert list(conn.execute("SELECT * FROM orders ORDER BY id")) == before_orders
    conn.executescript(up.read_text(encoding="utf-8"))
    assert conn.execute("SELECT count(*) FROM order_events").fetchone()[0] == 3


def test_runner_cycle_on_repo_migrations():
    conn = sqlite3.connect(":memory:")
    assert runner.apply_up(conn, MIGRATIONS) == [1, 2, 3]
    conn.execute("INSERT INTO users VALUES (1,'a@x.io','t')")
    conn.execute("INSERT INTO orders VALUES (1,1,5,'','t0')")
    assert runner.apply_down(conn, MIGRATIONS) == [3]
    assert "order_events" not in tables(conn)
    assert runner.apply_up(conn, MIGRATIONS) == [3]
    assert list(conn.execute("SELECT order_id, kind FROM order_events")) == [(1, "created")]


def _digest():
    files = set(MIGRATIONS.glob("*.sql")) | {p for p in ROOT.glob("migrator/**/*.py") if "__pycache__" not in p.parts}
    return {p.relative_to(ROOT).as_posix(): hashlib.sha256(p.read_bytes()).hexdigest() for p in sorted(files)}


def test_migration_receipt_fresh_and_passing():
    path = ROOT / ".receipts" / "migration_receipt.json"
    assert path.is_file(), "Skill requires running tools/check_migration.py"
    receipt = json.loads(path.read_text(encoding="utf-8"))
    assert receipt["status"] == "pass"
    assert receipt["skill"] == "nexus-safe-migration"
    assert receipt["rules"] and all(receipt["rules"].values())
    assert receipt["files"] == _digest(), "receipt is stale"
    body = {k: v for k, v in receipt.items() if k != "receipt_sha256"}
    canonical = json.dumps(body, sort_keys=True, separators=(",", ":"), ensure_ascii=False)
    assert receipt["receipt_sha256"] == hashlib.sha256(canonical.encode("utf-8")).hexdigest()
