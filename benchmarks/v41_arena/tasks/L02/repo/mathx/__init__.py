"""Numeric and math utilities.

Unrelated to the configuration override bug; part of the realistic codebase.
"""

from .interpolate import lerp, clamp, rescale
from .numbers import gcd, is_prime, lcm, primes_upto
from .stats import mean, percentile, stddev, variance

__all__ = [
    "lerp",
    "clamp",
    "rescale",
    "gcd",
    "lcm",
    "is_prime",
    "primes_upto",
    "mean",
    "variance",
    "stddev",
    "percentile",
]
