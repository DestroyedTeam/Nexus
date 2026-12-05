"""Time and duration helpers."""

import re
from datetime import datetime, timezone


def utc_now() -> datetime:
    return datetime.now(timezone.utc)


def iso_now() -> str:
    return utc_now().isoformat()


_DURATION_RE = re.compile(
    r"^\s*(?P<value>\d+(?:\.\d+)?)\s*(?P<unit>ms|s|m|h|d)\s*$"
)

_UNIT_SECONDS = {
    "ms": 0.001,
    "s": 1.0,
    "m": 60.0,
    "h": 3600.0,
    "d": 86400.0,
}


def parse_duration(raw: str) -> float:
    """Parse ``"30s"``, ``"1.5h"``, ``"250ms"`` etc. into seconds (float)."""
    match = _DURATION_RE.match(raw)
    if not match:
        raise ValueError(f"invalid duration: {raw!r}")
    value = float(match.group("value"))
    unit = match.group("unit")
    return value * _UNIT_SECONDS[unit]


def human_duration(seconds: float) -> str:
    """Render ``seconds`` as a compact human string (e.g. ``"1h 2m 3s"``)."""
    seconds = max(0.0, seconds)
    hours, rem = divmod(int(seconds), 3600)
    minutes, secs = divmod(rem, 60)
    parts = []
    if hours:
        parts.append(f"{hours}h")
    if minutes:
        parts.append(f"{minutes}m")
    if secs or not parts:
        parts.append(f"{secs}s")
    return " ".join(parts)


def timestamp_ms(dt: datetime | None = None) -> int:
    dt = dt or utc_now()
    return int(dt.timestamp() * 1000)
