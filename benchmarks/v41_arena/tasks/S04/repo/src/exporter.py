"""Record normalisation and JSONL serialisation.

Contract
--------
``normalise(record)`` returns a dict with exactly these keys:

``order_id``
    the raw ``order_id`` value.
``amount_cents``
    ``int`` -- the ``amount`` column parsed as a **decimal string** of major
    units (``"12.34"`` -> ``1234``). The conversion must be exact: never go
    through ``float``. Values with sub-cent precision round **half away from
    zero** (``"0.025"`` -> ``3``, ``"-0.025"`` -> ``-3``).
``created_at``
    the ``created_at`` column converted to **UTC** and formatted as
    ``YYYY-MM-DDTHH:MM:SSZ``. Values may carry any offset
    (``2026-03-01T10:00:00+08:00`` -> ``2026-03-01T02:00:00Z``) or no offset
    at all, in which case the value is already UTC. Use the offset **carried by
    the value** -- never the machine's local timezone. Sub-second precision is
    truncated, not rounded.
``note``
    the raw ``note`` value.

``normalise`` raises :class:`NormalisationError` when a required column is
missing, when ``amount`` is not a finite decimal number, when ``amount`` is too
large to be represented as integer cents (``"1e999"``), or when ``created_at``
is not an ISO-8601 timestamp. No other exception type may escape from
``parse_amount_cents`` / ``to_utc`` / ``normalise``.

``to_jsonl_line(record)`` returns a **single line** of JSON: the result must
parse back with :func:`json.loads`, ``amount_cents`` must come back as a JSON
number, and no raw newline may survive inside the line. The line must not end
with a newline character.

``export(rows)`` returns one JSONL line per input row.
"""

from __future__ import annotations

from datetime import datetime, timezone
from typing import Any, Iterable

CENTS = 100


class NormalisationError(ValueError):
    """Raised when a record cannot be normalised."""


def parse_amount_cents(raw: str) -> int:
    """``"12.34"`` -> ``1234``."""
    return int(round(float(raw) * CENTS))


def to_utc(raw: str) -> str:
    """Normalise a timestamp to ``YYYY-MM-DDTHH:MM:SSZ`` in UTC."""
    moment = datetime.fromisoformat(raw)
    moment = moment.replace(tzinfo=timezone.utc)
    return moment.strftime("%Y-%m-%dT%H:%M:%SZ")


def normalise(record: dict[str, str]) -> dict[str, Any]:
    return {
        "order_id": record["order_id"],
        "amount_cents": parse_amount_cents(record["amount"]),
        "created_at": to_utc(record["created_at"]),
        "note": record["note"],
    }


def to_jsonl_line(record: dict[str, Any]) -> str:
    fields = [f'"{key}": "{value}"' for key, value in record.items()]
    return "{" + ", ".join(fields) + "}"


def export(rows: Iterable[dict[str, str]]) -> list[str]:
    return [to_jsonl_line(normalise(row)) for row in rows]
