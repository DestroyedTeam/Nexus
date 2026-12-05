"""Dense matrix helpers (pure Python)."""


def identity(n: int) -> list[list[float]]:
    return [[1.0 if i == j else 0.0 for j in range(n)] for i in range(n)]


def zeros(rows: int, cols: int) -> list[list[float]]:
    return [[0.0] * cols for _ in range(rows)]


def matmul(a: list[list[float]], b: list[list[float]]) -> list[list[float]]:
    """Multiply matrices ``a`` (m x k) and ``b`` (k x n)."""
    if not a or not b:
        raise ValueError("empty matrix")
    m, k = len(a), len(a[0])
    k2, n = len(b), len(b[0])
    if k != k2:
        raise ValueError(f"inner dimensions mismatch: {k} != {k2}")
    result = zeros(m, n)
    for i in range(m):
        ai = a[i]
        ri = result[i]
        for j in range(n):
            ri[j] = sum(ai[t] * b[t][j] for t in range(k))
    return result


def transpose(a: list[list[float]]) -> list[list[float]]:
    if not a:
        return []
    return [[row[j] for row in a] for j in range(len(a[0]))]


def add(a: list[list[float]], b: list[list[float]]) -> list[list[float]]:
    return [[x + y for x, y in zip(ra, rb)] for ra, rb in zip(a, b)]


def scale(a: list[list[float]], factor: float) -> list[list[float]]:
    return [[x * factor for x in row] for row in a]
