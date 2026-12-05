"""Statistics helpers (stdlib only)."""

import math


def mean(values) -> float:
    if not values:
        raise ValueError("mean of empty sequence")
    return sum(values) / len(values)


def variance(values, sample: bool = False) -> float:
    if len(values) < 2:
        return 0.0
    m = mean(values)
    denom = len(values) - 1 if sample else len(values)
    return sum((v - m) ** 2 for v in values) / denom


def stddev(values, sample: bool = False) -> float:
    return math.sqrt(variance(values, sample))


def percentile(values, p: float) -> float:
    """Return the ``p``-th percentile (0..100) using linear interpolation."""
    if not values:
        raise ValueError("percentile of empty sequence")
    if not (0 <= p <= 100):
        raise ValueError("p must be in [0, 100]")
    ordered = sorted(values)
    if p == 0:
        return ordered[0]
    if p == 100:
        return ordered[-1]
    k = (len(ordered) - 1) * (p / 100.0)
    f = int(k)
    c = f + 1 if f + 1 < len(ordered) else f
    return ordered[f] + (ordered[c] - ordered[f]) * (k - f)


def median(values) -> float:
    return percentile(values, 50.0)
