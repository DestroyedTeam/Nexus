"""Visible tests: migration runner behaviour."""

import sqlite3
import sys
from pathlib import Path

import pytest

sys.path.insert(0, str(Path(__file__).resolve().parent))

from helpers_migrations import table_names, write_migration  # noqa: E402
from migrator import runner  # noqa: E402


@pytest.fixture
def mig_dir(tmp_path):
    write_migration(tmp_path, "1_a.up.sql", "CREATE TABLE a (x INTEGER);\n")
    write_migration(tmp_path, "1_a.down.sql", "DROP TABLE a;\n")
    write_migration(tmp_path, "2_b.up.sql", "CREATE TABLE b (x INTEGER);\n")
    write_migration(tmp_path, "2_b.down.sql", "DROP TABLE b;\n")
    write_migration(tmp_path, "10_c.up.sql", "CREATE TABLE c (x INTEGER);\n")
    write_migration(tmp_path, "10_c.down.sql", "DROP TABLE c;\n")
    return tmp_path


def test_discover_orders_by_integer_version(mig_dir):
    assert [m.version for m in runner.discover(mig_dir)] == [1, 2, 10]


def test_apply_up_records_real_versions(mig_dir):
    conn = sqlite3.connect(":memory:")
    assert runner.apply_up(conn, mig_dir) == [1, 2, 10]
    assert runner.applied_versions(conn) == [1, 2, 10]
    assert runner.current_version(conn) == 10
    assert runner.apply_up(conn, mig_dir) == []


def test_failed_migration_is_rolled_back(tmp_path):
    write_migration(tmp_path, "1_ok.up.sql", "CREATE TABLE ok (x INTEGER);\n")
    write_migration(tmp_path, "1_ok.down.sql", "DROP TABLE ok;\n")
    write_migration(tmp_path, "2_bad.up.sql", "CREATE TABLE half (x INTEGER);\nINSERT INTO missing VALUES (1);\n")
    write_migration(tmp_path, "2_bad.down.sql", "DROP TABLE half;\n")
    conn = sqlite3.connect(":memory:")
    with pytest.raises(runner.MigrationError):
        runner.apply_up(conn, tmp_path)
    assert "half" not in table_names(conn)
    assert runner.current_version(conn) == 1


def test_semicolon_inside_string_literal(tmp_path):
    write_migration(tmp_path, "1_notes.up.sql",
                    "CREATE TABLE notes (body TEXT);\nINSERT INTO notes VALUES ('a;b');\n")
    write_migration(tmp_path, "1_notes.down.sql", "DROP TABLE notes;\n")
    conn = sqlite3.connect(":memory:")
    runner.apply_up(conn, tmp_path)
    assert [r[0] for r in conn.execute("SELECT body FROM notes")] == ["a;b"]


def test_apply_down_reverts_most_recent(mig_dir):
    conn = sqlite3.connect(":memory:")
    runner.apply_up(conn, mig_dir)
    assert runner.apply_down(conn, mig_dir) == [10]
    assert runner.current_version(conn) == 2
    assert "c" not in table_names(conn)
    assert {"a", "b"} <= table_names(conn)
