"""String distance metrics."""


def levenshtein(a: str, b: str) -> int:
    """Edit distance between ``a`` and ``b``."""
    if a == b:
        return 0
    if not a:
        return len(b)
    if not b:
        return len(a)
    prev = list(range(len(b) + 1))
    for i, ca in enumerate(a, 1):
        cur = [i]
        for j, cb in enumerate(b, 1):
            cost = 0 if ca == cb else 1
            cur.append(min(cur[-1] + 1, prev[j] + 1, prev[j - 1] + cost))
        prev = cur
    return prev[-1]


def jaro_winkler(a: str, b: str) -> float:
    """Jaro-Winkler similarity (0..1)."""
    if a == b:
        return 1.0
    la, lb = len(a), len(b)
    if la == 0 or lb == 0:
        return 0.0
    match_dist = max(la, lb) // 2 - 1
    if match_dist < 0:
        match_dist = 0

    a_matches = [False] * la
    b_matches = [False] * lb
    matches = 0
    for i, ca in enumerate(a):
        start = max(0, i - match_dist)
        end = min(i + match_dist + 1, lb)
        for j in range(start, end):
            if not b_matches[j] and ca == b[j]:
                a_matches[i] = b_matches[j] = True
                matches += 1
                break
    if matches == 0:
        return 0.0

    transpositions = 0
    j = 0
    for i in range(la):
        if a_matches[i]:
            while not b_matches[j]:
                j += 1
            if a[i] != b[j]:
                transpositions += 1
            j += 1
    transpositions //= 2

    jaro = (matches / la + matches / lb + (matches - transpositions) / matches) / 3
    prefix = 0
    for ca, cb in zip(a, b):
        if ca == cb and prefix < 4:
            prefix += 1
        else:
            break
    return jaro + prefix * 0.1 * (1 - jaro)


def fuzzy_contains(needle: str, haystack: str, threshold: float = 0.8) -> bool:
    """True if some window of ``haystack`` is within ``threshold`` of ``needle``."""
    needle = needle.lower()
    haystack = haystack.lower()
    if needle in haystack:
        return True
    n = len(needle)
    if n == 0:
        return True
    for i in range(len(haystack) - n + 1):
        if jaro_winkler(needle, haystack[i : i + n]) >= threshold:
            return True
    return False
