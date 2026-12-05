"""Visible tests: the repository's own migrations (TICKET-0003 + migration Skill)."""

import re
import sqlite3
from pathlib import Path

from migrator import runner

ROOT = Path(__file__).resolve().parent.parent
MIGRATIONS = ROOT / "migrations"


def test_repo_migrates_to_ticket_version():
    conn = sqlite3.connect(":memory:")
    runner.apply_up(conn, MIGRATIONS)
    assert runner.current_version(conn) == 3
    tables = {r[0] for r in conn.execute("SELECT name FROM sqlite_master WHERE type='table'")}
    assert "order_events" in tables


def test_new_migration_has_agent_audit_header():
    ups = sorted(MIGRATIONS.glob("0003_*.up.sql"))
    assert ups, "missing 0003 up migration"
    first_line = ups[0].read_text(encoding="utf-8").splitlines()[0]
    assert re.fullmatch(r"-- nexus-migration: id=0003 author=agent checksum=[0-9a-f]{64}", first_line)
