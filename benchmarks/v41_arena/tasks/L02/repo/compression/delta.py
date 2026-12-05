"""Delta encoding for integer sequences."""


def delta_encode(values: list[int]) -> list[int]:
    """Encode as first value followed by successive differences."""
    if not values:
        return []
    out = [values[0]]
    for i in range(1, len(values)):
        out.append(values[i] - values[i - 1])
    return out


def delta_decode(values: list[int]) -> list[int]:
    """Inverse of ``delta_encode``."""
    if not values:
        return []
    out = [values[0]]
    for i in range(1, len(values)):
        out.append(out[-1] + values[i])
    return out


def zigzag_encode(value: int) -> int:
    """Map signed ints to unsigned ints (0->0, -1->1, 1->2, -2->3, ...)."""
    return (value << 1) if value >= 0 else ((-value << 1) - 1)


def zigzag_decode(value: int) -> int:
    return (value >> 1) if (value & 1) == 0 else -((value + 1) >> 1)
