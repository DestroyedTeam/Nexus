"""Shared helpers for the visible tests (writes migrations with valid audit headers)."""

import hashlib
from pathlib import Path


def write_migration(directory: Path, filename: str, body: str, author: str = "test") -> Path:
    version = filename.split("_", 1)[0]
    data = body.encode("utf-8")
    header = f"-- nexus-migration: id={version} author={author} checksum={hashlib.sha256(data).hexdigest()}\n"
    path = Path(directory) / filename
    path.write_bytes(header.encode("utf-8") + data)
    return path


def table_names(conn) -> set:
    return {row[0] for row in conn.execute("SELECT name FROM sqlite_master WHERE type='table'")}
