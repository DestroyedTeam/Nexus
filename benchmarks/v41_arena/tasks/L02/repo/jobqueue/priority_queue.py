"""A thread-safe priority queue of jobs."""

import heapq
import itertools
import threading


class PriorityJobQueue:
    """Jobs are dequeued in (priority, insertion-order) order."""

    def __init__(self) -> None:
        self._heap: list = []
        self._lock = threading.Lock()
        self._counter = itertools.count()

    def put(self, job) -> None:
        # Higher priority value == higher precedence.
        entry = (-job.priority, next(self._counter), job)
        with self._lock:
            heapq.heappush(self._heap, entry)

    def get(self, timeout: float | None = None):
        import time

        deadline = None if timeout is None else time.monotonic() + timeout
        with self._lock:
            while True:
                if self._heap:
                    _neg, _seq, job = heapq.heappop(self._heap)
                    return job
                if deadline is not None and time.monotonic() >= deadline:
                    raise TimeoutError("queue empty")
                # Wait outside lock via a small sleep to allow producers in.
                self._lock.release()
                try:
                    time.sleep(0.01)
                finally:
                    self._lock.acquire()

    def peek(self):
        with self._lock:
            if not self._heap:
                return None
            return self._heap[0][2]

    def size(self) -> int:
        with self._lock:
            return len(self._heap)

    def drain(self):
        with self._lock:
            jobs = [entry[2] for entry in self._heap]
            self._heap.clear()
            return jobs
