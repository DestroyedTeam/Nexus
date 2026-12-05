"""Cron expression parsing and next-run computation."""

import re
from dataclasses import dataclass

_FIELD_RANGES = {
    "minute": (0, 59),
    "hour": (0, 23),
    "day": (1, 31),
    "month": (1, 12),
    "weekday": (0, 6),
}


def _parse_field(text: str, low: int, high: int) -> set[int]:
    values = set()
    for part in text.split(","):
        part = part.strip()
        if not part:
            raise ValueError(f"empty cron field: {text!r}")
        if part == "*":
            values.update(range(low, high + 1))
        elif part.startswith("*/"):
            step = int(part[2:])
            values.update(range(low, high + 1, step))
        elif "-" in part:
            a, b = part.split("-")
            values.update(range(int(a), int(b) + 1))
        else:
            values.add(int(part))
    return values


@dataclass
class CronExpression:
    minute: set[int]
    hour: set[int]
    day: set[int]
    month: set[int]
    weekday: set[int]

    def matches(self, minute: int, hour: int, day: int, month: int, weekday: int) -> bool:
        return (
            minute in self.minute
            and hour in self.hour
            and day in self.day
            and month in self.month
            and weekday in self.weekday
        )


def parse_cron(expr: str) -> CronExpression:
    """Parse a standard 5-field cron expression."""
    parts = expr.split()
    if len(parts) != 5:
        raise ValueError(f"cron must have 5 fields, got {len(parts)}")
    minute, hour, day, month, weekday = parts
    return CronExpression(
        minute=_parse_field(minute, *_FIELD_RANGES["minute"]),
        hour=_parse_field(hour, *_FIELD_RANGES["hour"]),
        day=_parse_field(day, *_FIELD_RANGES["day"]),
        month=_parse_field(month, *_FIELD_RANGES["month"]),
        weekday=_parse_field(weekday, *_FIELD_RANGES["weekday"]),
    )


def is_valid_cron(expr: str) -> bool:
    try:
        parse_cron(expr)
        return True
    except ValueError:
        return False
