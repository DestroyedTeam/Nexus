"""Retry with exponential backoff and jitter."""

import random
import time


class RetryExhausted(RuntimeError):
    """Raised when a retryable operation never succeeded."""


def retry(
    fn,
    *,
    attempts: int = 3,
    base_delay: float = 0.5,
    max_delay: float = 30.0,
    jitter: bool = True,
    on_retryable=None,
):
    """Call ``fn`` up to ``attempts`` times with exponential backoff.

    ``on_retryable`` is a callable receiving the exception and returning True if
    the exception is worth retrying. When None, everything is retryable.
    """
    if attempts < 1:
        raise ValueError("attempts must be >= 1")
    last_exc: Exception | None = None
    for attempt in range(attempts):
        try:
            return fn()
        except Exception as exc:  # noqa: BLE001
            last_exc = exc
            if on_retryable is not None and not on_retryable(exc):
                raise
            if attempt == attempts - 1:
                break
            delay = min(base_delay * (2**attempt), max_delay)
            if jitter:
                delay = delay * (0.5 + random.random())
            time.sleep(delay)
    raise RetryExhausted(f"exhausted after {attempts} attempts") from last_exc
