"""A minimal cron-like scheduler."""

import heapq
import threading
import time


class Scheduler:
    """Schedule one-shot or recurring callbacks by absolute epoch time."""

    def __init__(self) -> None:
        self._heap: list = []
        self._lock = threading.Lock()
        self._running = False

    def schedule_at(self, when: float, fn, args=(), interval: float | None = None) -> int:
        """Schedule ``fn(*args)`` to run at ``when``; optional ``interval`` for recurrence."""
        ident = id((fn, args, when))
        with self._lock:
            heapq.heappush(self._heap, (when, ident, fn, args, interval))
        return ident

    def tick(self) -> int:
        """Run every due callback; return how many ran."""
        now = time.time()
        due = []
        with self._lock:
            while self._heap and self._heap[0][0] <= now:
                due.append(heapq.heappop(self._heap))
        ran = 0
        for _when, _ident, fn, args, interval in due:
            fn(*args)
            ran += 1
            if interval is not None:
                self.schedule_at(now + interval, fn, args, interval)
        return ran

    def pending(self) -> int:
        with self._lock:
            return len(self._heap)
