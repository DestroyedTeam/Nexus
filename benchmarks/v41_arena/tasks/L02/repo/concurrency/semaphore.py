"""A counting semaphore."""

import threading


class Semaphore:
    """A simple counting semaphore built on a condition variable."""

    def __init__(self, permits: int):
        if permits < 0:
            raise ValueError("permits must be >= 0")
        self._permits = permits
        self._lock = threading.Lock()
        self._cond = threading.Condition(self._lock)

    def acquire(self, timeout: float | None = None) -> bool:
        with self._cond:
            while self._permits == 0:
                if timeout is not None:
                    if not self._cond.wait(timeout):
                        return False
                else:
                    self._cond.wait()
            self._permits -= 1
            return True

    def release(self, n: int = 1) -> None:
        with self._cond:
            self._permits += n
            self._cond.notify(n)

    def available(self) -> int:
        with self._lock:
            return self._permits
