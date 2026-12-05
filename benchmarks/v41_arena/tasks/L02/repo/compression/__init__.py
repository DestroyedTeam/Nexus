"""Compression primitives (stdlib only).

Unrelated to the configuration override bug; part of the realistic codebase.
"""

from .delta import delta_decode, delta_encode
from .lzw import lzw_compress, lzw_decompress
from .rle import rle_decode, rle_encode

__all__ = ["rle_encode", "rle_decode", "lzw_compress", "lzw_decompress", "delta_encode", "delta_decode"]
