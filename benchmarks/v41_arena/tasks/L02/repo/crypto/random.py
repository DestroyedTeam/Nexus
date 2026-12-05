"""Random generation helpers (seeded PRNG for determinism, plus OS entropy)."""

import os
import random
import secrets


def random_bytes(n: int) -> bytes:
    """Cryptographically secure random bytes (from the OS)."""
    return secrets.token_bytes(n)


def random_hex(n_bytes: int) -> str:
    return secrets.token_hex(n_bytes)


def random_token(n_bytes: int = 32) -> str:
    return secrets.token_urlsafe(n_bytes)


def deterministic_bytes(n: int, seed: int) -> bytes:
    """Deterministic bytes from a seeded PRNG (for tests only)."""
    rng = random.Random(seed)
    return bytes(rng.getrandbits(8) for _ in range(n))


def shuffle_deterministic(items: list, seed: int) -> list:
    """Return a deterministic shuffled copy of ``items``."""
    rng = random.Random(seed)
    out = list(items)
    rng.shuffle(out)
    return out
