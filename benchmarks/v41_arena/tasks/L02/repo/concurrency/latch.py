"""A count-down latch."""

import threading


class CountDownLatch:
    """Blocks until ``count`` ``count_down`` calls have occurred."""

    def __init__(self, count: int):
        if count < 0:
            raise ValueError("count must be >= 0")
        self._count = count
        self._cond = threading.Condition()

    def count_down(self, n: int = 1) -> None:
        with self._cond:
            self._count = max(0, self._count - n)
            if self._count == 0:
                self._cond.notify_all()

    def await(self, timeout: float | None = None) -> bool:
        with self._cond:
            while self._count > 0:
                if timeout is not None:
                    if not self._cond.wait(timeout):
                        return False
                else:
                    self._cond.wait()
            return True

    @property
    def count(self) -> int:
        with self._cond:
            return self._count
