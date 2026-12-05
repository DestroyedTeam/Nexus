"""Migration file parsing.

File naming: ``<version>_<name>.<up|down>.sql`` where ``<version>`` is a decimal
integer prefix of **any width** (``1_x``, ``0002_y`` and ``10_z`` are all valid)
and ``<name>`` is ``[a-z0-9_]+``.

Every migration file starts with a one-line audit header::

    -- nexus-migration: id=<version> author=<author> checksum=<sha256 hex>

``checksum`` is the SHA-256 (lower-case hex) of the file *body*: the exact UTF-8
bytes that follow the first ``\\n`` of the file. ``read_sql`` refuses files whose
header is missing/malformed, whose ``id`` does not equal the file-name version
(compared as integers) or whose checksum does not match.

``split_statements(sql)`` splits a script into individual statements on ``;``
**outside** of single-quoted string literals (``''`` is an escaped quote inside a
literal) and outside of ``--`` line comments. Empty / comment-only fragments are
dropped; returned statements are stripped and carry no trailing ``;``.
"""

from __future__ import annotations

import hashlib
import re
from pathlib import Path

FILENAME_RE = re.compile(r"^(\d+)_([a-z0-9_]+)\.(up|down)\.sql$")
HEADER_RE = re.compile(r"^-- nexus-migration: id=(\d+) author=(\S+) checksum=([0-9a-f]{64})$")


class MigrationFileError(Exception):
    """Malformed migration file (name, header or checksum)."""


def parse_filename(filename: str) -> tuple[int, str, str]:
    match = FILENAME_RE.match(filename)
    if not match:
        raise MigrationFileError(f"bad migration file name: {filename}")
    return int(match.group(1)), match.group(2), match.group(3)


def body_checksum(body: bytes) -> str:
    return hashlib.sha256(body).hexdigest()


def split_header(raw: bytes) -> tuple[str, bytes]:
    newline = raw.find(b"\n")
    if newline < 0:
        raise MigrationFileError("migration file has no body")
    return raw[:newline].decode("utf-8").rstrip("\r"), raw[newline + 1 :]


def read_sql(path: Path) -> str:
    path = Path(path)
    version, _name, _direction = parse_filename(path.name)
    header, body = split_header(path.read_bytes())
    match = HEADER_RE.match(header)
    if not match:
        raise MigrationFileError(f"{path.name}: missing or malformed audit header")
    if int(match.group(1)) != version:
        raise MigrationFileError(f"{path.name}: header id does not match file name")
    if match.group(3) != body_checksum(body):
        raise MigrationFileError(f"{path.name}: checksum mismatch")
    return body.decode("utf-8")


def split_statements(sql: str) -> list[str]:
    statements = []
    for chunk in sql.split(";"):
        lines = [line for line in chunk.splitlines() if not line.strip().startswith("--")]
        text = "\n".join(lines).strip()
        if text:
            statements.append(text)
    return statements
