"""Aggregation helpers for reports."""

from collections import defaultdict


def aggregate(rows: list[dict], group_by: str, value_key: str, op: str = "sum"):
    """Group ``rows`` by ``group_by`` and aggregate ``value_key``."""
    ops = {
        "sum": sum,
        "count": len,
        "max": max,
        "min": min,
        "avg": lambda xs: sum(xs) / len(xs) if xs else 0,
    }
    if op not in ops:
        raise ValueError(f"unknown op: {op}")
    groups = defaultdict(list)
    for row in rows:
        groups[row[group_by]].append(row[value_key])
    return {k: ops[op](v) for k, v in groups.items()}


def summarize(numbers: list) -> dict:
    """Return summary statistics for a list of numbers."""
    if not numbers:
        return {"count": 0, "sum": 0, "min": None, "max": None, "avg": None}
    return {
        "count": len(numbers),
        "sum": sum(numbers),
        "min": min(numbers),
        "max": max(numbers),
        "avg": sum(numbers) / len(numbers),
    }
