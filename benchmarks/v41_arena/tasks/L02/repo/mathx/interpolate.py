"""Interpolation and mapping helpers."""


def clamp(value, low, high):
    return max(low, min(high, value))


def lerp(a: float, b: float, t: float) -> float:
    """Linear interpolation between ``a`` and ``b`` at ``t`` in [0, 1]."""
    return a + (b - a) * t


def rescale(value, in_low, in_high, out_low, out_high) -> float:
    """Map ``value`` from [in_low, in_high] to [out_low, out_high]."""
    if in_high == in_low:
        raise ValueError("input range is degenerate")
    t = (value - in_low) / (in_high - in_low)
    return lerp(out_low, out_high, t)


def smoothstep(edge0: float, edge1: float, x: float) -> float:
    """Hermite smoothstep interpolation."""
    t = clamp((x - edge0) / (edge1 - edge0), 0.0, 1.0)
    return t * t * (3 - 2 * t)


def normalize(values: list[float]) -> list[float]:
    """Scale ``values`` so they sum to 1."""
    total = sum(values)
    if total == 0:
        return [0.0] * len(values)
    return [v / total for v in values]
