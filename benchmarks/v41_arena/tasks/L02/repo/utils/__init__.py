"""General-purpose utilities.

Unrelated to the configuration override bug; part of the realistic codebase.
"""

from .collections import chunked, deep_get, flatten, group_by
from .hashing import blake2_hex, sha256_hex
from .ratelimit import TokenBucket
from .retry import retry, RetryExhausted
from .strings import camel_to_snake, snake_to_camel, truncate
from .timeutil import iso_now, parse_duration, utc_now
from .validation import is_valid_email, validate_port

__all__ = [
    "chunked",
    "deep_get",
    "flatten",
    "group_by",
    "blake2_hex",
    "sha256_hex",
    "TokenBucket",
    "retry",
    "RetryExhausted",
    "camel_to_snake",
    "snake_to_camel",
    "truncate",
    "iso_now",
    "parse_duration",
    "utc_now",
    "is_valid_email",
    "validate_port",
]
