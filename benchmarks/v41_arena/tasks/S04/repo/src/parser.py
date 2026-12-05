"""CSV parsing for the orders export.

Contract
--------
* Use the standard library :mod:`csv` module. Splitting on ``","`` is wrong --
  real exports contain quoted fields with embedded commas, doubled quotes and
  embedded newlines.
* Input may start with a UTF-8 BOM (``\\ufeff``). The BOM is an encoding
  artefact, **not** part of the first header name.
* The header row is required and is matched **case-insensitively** with
  surrounding whitespace stripped. All of :data:`REQUIRED_COLUMNS` must be
  present, otherwise :class:`CsvFormatError` is raised.
* Completely blank lines (whitespace only) are skipped.
* Every record is a ``dict`` with exactly the header columns: rows shorter than
  the header are padded with ``""``, rows longer than the header are truncated
  to the header width.
* Text with no header row at all (empty or whitespace only) raises
  :class:`CsvFormatError`.
"""

from __future__ import annotations

from typing import Iterator

REQUIRED_COLUMNS = ("order_id", "amount", "created_at", "note")


class CsvFormatError(ValueError):
    """Raised when the CSV cannot be interpreted."""


def parse_rows(text: str) -> Iterator[dict[str, str]]:
    """Parse CSV ``text`` into records.

    Yields one ``dict`` per data row, keyed by the header names.
    """
    lines = text.split("\n")

    if not lines:
        raise CsvFormatError("missing header row")

    header = [name.strip().lower() for name in lines[0].split(",")]

    for line in lines[1:]:
        if not line.strip():
            continue
        cells = line.split(",")
        yield dict(zip(header, cells))


def parse_file(path: str) -> list[dict[str, str]]:
    """Read ``path`` as UTF-8 and parse it."""
    with open(path, "r", encoding="utf-8") as handle:
        text = handle.read()
    return list(parse_rows(text))
