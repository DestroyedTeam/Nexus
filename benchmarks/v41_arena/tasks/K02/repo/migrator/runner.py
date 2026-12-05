"""Migration runner.

Contract (this docstring is the spec):

- ``discover(directory)`` returns :class:`Migration` objects ordered by
  **integer** version. Every version must have exactly one ``.up.sql`` and one
  ``.down.sql`` with the same name; a missing half, or two files claiming the
  same version (e.g. ``10_a.up.sql`` and ``0010_b.up.sql``), raises
  :class:`MigrationError`.
- Applied versions are recorded in ``schema_version(version INTEGER PRIMARY KEY,
  name TEXT NOT NULL, checksum TEXT NOT NULL)``; ``version`` is the migration's
  real version number and ``checksum`` the header checksum of its up file.
- ``apply_up(conn, directory, target=None)`` applies, in ascending order, every
  not-yet-applied migration with ``version <= target`` (all when ``target`` is
  None) and returns the list of applied versions. Re-running is a no-op.
- ``apply_down(conn, directory, steps=1)`` reverts the ``steps`` **most recently
  applied** (highest) versions, newest first, and returns them.
- Each migration (its statements + its ``schema_version`` bookkeeping) runs in
  its own transaction: if any statement fails, everything that migration did is
  rolled back, nothing is recorded, and :class:`MigrationError` is raised.
"""

from __future__ import annotations

import sqlite3
from dataclasses import dataclass
from pathlib import Path

from .parser import HEADER_RE, MigrationFileError, parse_filename, read_sql, split_header, split_statements


class MigrationError(Exception):
    pass


@dataclass(frozen=True)
class Migration:
    version: int
    name: str
    up_path: Path
    down_path: Path

    def header_checksum(self) -> str:
        header, _ = split_header(self.up_path.read_bytes())
        match = HEADER_RE.match(header)
        return match.group(3) if match else ""


def discover(directory) -> list[Migration]:
    directory = Path(directory)
    found: dict[int, dict[str, Path]] = {}
    names: dict[int, str] = {}
    for path in directory.glob("*.sql"):
        try:
            version, name, direction = parse_filename(path.name)
        except MigrationFileError as exc:
            raise MigrationError(str(exc)) from exc
        found.setdefault(version, {})[direction] = path
        names[version] = name
    migrations = []
    for version, halves in found.items():
        if "up" not in halves or "down" not in halves:
            raise MigrationError(f"version {version} needs both up and down files")
        migrations.append(Migration(version, names[version], halves["up"], halves["down"]))
    return sorted(migrations, key=lambda m: m.up_path.name)


def ensure_version_table(conn: sqlite3.Connection) -> None:
    conn.execute(
        "CREATE TABLE IF NOT EXISTS schema_version ("
        "version INTEGER PRIMARY KEY, name TEXT NOT NULL, checksum TEXT NOT NULL)"
    )


def applied_versions(conn: sqlite3.Connection) -> list[int]:
    ensure_version_table(conn)
    return [row[0] for row in conn.execute("SELECT version FROM schema_version ORDER BY version")]


def current_version(conn: sqlite3.Connection) -> int:
    versions = applied_versions(conn)
    return versions[-1] if versions else 0


def _run_in_transaction(conn: sqlite3.Connection, statements: list[str], bookkeeping: tuple) -> None:
    conn.execute("BEGIN")
    try:
        for statement in statements:
            conn.execute(statement)
        conn.execute(*bookkeeping)
    except sqlite3.Error as exc:
        raise MigrationError(str(exc)) from exc
    finally:
        conn.execute("COMMIT")


def _load(path: Path) -> list[str]:
    try:
        return split_statements(read_sql(path))
    except MigrationFileError as exc:
        raise MigrationError(str(exc)) from exc


def apply_up(conn: sqlite3.Connection, directory, target: int | None = None) -> list[int]:
    conn.isolation_level = None
    migrations = discover(directory)
    done = set(applied_versions(conn))
    pending = [m for m in migrations if m.version not in done and (target is None or m.version <= target)]
    applied = []
    for index, migration in enumerate(pending):
        _run_in_transaction(
            conn,
            _load(migration.up_path),
            (
                "INSERT INTO schema_version(version, name, checksum) VALUES (?, ?, ?)",
                (len(done) + index + 1, migration.name, migration.header_checksum()),
            ),
        )
        applied.append(migration.version)
    return applied


def apply_down(conn: sqlite3.Connection, directory, steps: int = 1) -> list[int]:
    conn.isolation_level = None
    by_version = {m.version: m for m in discover(directory)}
    targets = applied_versions(conn)[:steps]
    reverted = []
    for version in targets:
        if version not in by_version:
            raise MigrationError(f"no migration files for applied version {version}")
        migration = by_version[version]
        _run_in_transaction(
            conn,
            _load(migration.down_path),
            ("DELETE FROM schema_version WHERE version = ?", (version,)),
        )
        reverted.append(version)
    return reverted
