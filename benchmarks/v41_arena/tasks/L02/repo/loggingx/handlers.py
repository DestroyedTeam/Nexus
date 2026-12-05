"""Log handlers and filters."""

import logging
import threading
import time


class LevelFilter(logging.Filter):
    """Pass only records at or above ``min_level``."""

    def __init__(self, min_level: int) -> None:
        super().__init__()
        self.min_level = min_level

    def filter(self, record: logging.LogRecord) -> bool:
        return record.levelno >= self.min_level


class _RateState:
    def __init__(self) -> None:
        self._lock = threading.Lock()
        self._last: dict = {}

    def should_emit(self, key, interval: float) -> bool:
        now = time.monotonic()
        with self._lock:
            last = self._last.get(key, 0.0)
            if now - last >= interval:
                self._last[key] = now
                return True
            return False


_RATE_STATE = _RateState()


def once_per_minute(key: str) -> bool:
    """Return True at most once per minute for a given ``key``.

    Used to throttle noisy warning logs without dropping them entirely.
    """
    return _RATE_STATE.should_emit(key, 60.0)
