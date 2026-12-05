"""Calendar helpers."""

import datetime


def next_weekday(day: int, after: datetime.date | None = None) -> datetime.date:
    """Return the next occurrence of ``day`` (0=Mon .. 6=Sun)."""
    if not (0 <= day <= 6):
        raise ValueError("day must be 0..6")
    base = after or datetime.date.today()
    delta = (day - base.weekday()) % 7
    if delta == 0:
        delta = 7
    return base + datetime.timedelta(days=delta)


def days_between(a: datetime.date, b: datetime.date) -> int:
    return (b - a).days


def add_months(d: datetime.date, months: int) -> datetime.date:
    month = d.month - 1 + months
    year = d.year + month // 12
    month = month % 12 + 1
    day = min(d.day, _days_in_month(year, month))
    return datetime.date(year, month, day)


def _days_in_month(year: int, month: int) -> int:
    if month == 12:
        nxt = datetime.date(year + 1, 1, 1)
    else:
        nxt = datetime.date(year, month + 1, 1)
    return (nxt - datetime.date(year, month, 1)).days
