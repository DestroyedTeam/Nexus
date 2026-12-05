"""Time-to-live cache."""

import threading
import time


class TTLCache:
    """A thread-safe cache with per-entry expiry."""

    def __init__(self, default_ttl: float = 60.0):
        self.default_ttl = default_ttl
        self._data: dict = {}
        self._lock = threading.Lock()

    def get(self, key, default=None):
        with self._lock:
            entry = self._data.get(key)
            if entry is None:
                return default
            value, expires_at = entry
            if expires_at < time.monotonic():
                del self._data[key]
                return default
            return value

    def set(self, key, value, ttl: float | None = None) -> None:
        ttl = self.default_ttl if ttl is None else ttl
        with self._lock:
            self._data[key] = (value, time.monotonic() + ttl)

    def delete(self, key) -> None:
        with self._lock:
            self._data.pop(key, None)

    def clear(self) -> None:
        with self._lock:
            self._data.clear()

    def prune(self) -> int:
        """Evict expired entries; return how many were removed."""
        now = time.monotonic()
        removed = 0
        with self._lock:
            for key in [k for k, (_, exp) in self._data.items() if exp < now]:
                del self._data[key]
                removed += 1
        return removed

    def __len__(self) -> int:
        with self._lock:
            return len(self._data)
