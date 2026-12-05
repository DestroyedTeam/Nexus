"""Checksum helpers."""

import zlib


def crc32_hex(data: bytes) -> str:
    return format(zlib.crc32(data) & 0xFFFFFFFF, "08x")


def adler32_hex(data: bytes) -> str:
    return format(zlib.adler32(data) & 0xFFFFFFFF, "08x")


def xor_checksum(data: bytes) -> int:
    result = 0
    for byte in data:
        result ^= byte
    return result


def rolling_hash(data: bytes, base: int = 257, mod: int = 1_000_000_007) -> int:
    h = 0
    for byte in data:
        h = (h * base + byte) % mod
    return h


def modulo_sum(data: bytes, mod: int = 256) -> int:
    return sum(data) % mod
