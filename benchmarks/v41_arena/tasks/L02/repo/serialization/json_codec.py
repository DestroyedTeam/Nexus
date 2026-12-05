"""JSON codec with a few opinionated defaults."""

import json
from datetime import date, datetime
from decimal import Decimal
from enum import Enum
from uuid import UUID


def _default(value):
    if isinstance(value, (datetime, date)):
        return value.isoformat()
    if isinstance(value, Decimal):
        return str(value)
    if isinstance(value, UUID):
        return str(value)
    if isinstance(value, Enum):
        return value.value
    if isinstance(value, (set, frozenset)):
        return sorted(value)
    raise TypeError(f"object of type {type(value).__name__} is not JSON serializable")


def dumps(obj, *, indent=None, sort_keys=False) -> str:
    """Serialize ``obj`` to a JSON string with common types handled."""
    return json.dumps(obj, default=_default, indent=indent, sort_keys=sort_keys, ensure_ascii=False)


def loads(raw: str):
    """Parse a JSON string into Python objects."""
    return json.loads(raw)


def dumps_bytes(obj) -> bytes:
    return dumps(obj).encode("utf-8")


def loads_bytes(raw: bytes):
    return loads(raw.decode("utf-8"))
