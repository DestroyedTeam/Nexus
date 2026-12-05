"""Hash helpers built on the standard library only."""

import hashlib


def sha256_hex(data: bytes | str) -> str:
    if isinstance(data, str):
        data = data.encode("utf-8")
    return hashlib.sha256(data).hexdigest()


def blake2_hex(data: bytes | str, digest_size: int = 32) -> str:
    if isinstance(data, str):
        data = data.encode("utf-8")
    return hashlib.blake2b(data, digest_size=digest_size).hexdigest()


def fnv1a_32(data: bytes | str) -> int:
    """Fowler-Noll-Vo 1a hash (32-bit), for cheap non-cryptographic hashing."""
    if isinstance(data, str):
        data = data.encode("utf-8")
    h = 0x811C9DC5
    for byte in data:
        h ^= byte
        h = (h * 0x01000193) & 0xFFFFFFFF
    return h


def consistent_hash(key: str, buckets: int) -> int:
    """Map ``key`` onto one of ``buckets`` shards deterministically."""
    if buckets <= 0:
        raise ValueError("buckets must be positive")
    digest = blake2_hex(key)
    return int(digest, 16) % buckets
