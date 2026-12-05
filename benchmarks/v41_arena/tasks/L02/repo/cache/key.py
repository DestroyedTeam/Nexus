"""Cache key construction."""

import hashlib
import json


def cache_key(prefix: str, *parts, **kwargs) -> str:
    """Build a deterministic cache key from a prefix and arbitrary parts."""
    payload = {"parts": parts, "kwargs": kwargs}
    digest = hashlib.sha256(
        json.dumps(payload, sort_keys=True, default=str).encode("utf-8")
    ).hexdigest()
    return f"{prefix}:{digest}"


def safe_cache_key(*parts) -> str:
    """A short human-friendly key for simple string parts."""
    return ":".join(str(p) for p in parts)
