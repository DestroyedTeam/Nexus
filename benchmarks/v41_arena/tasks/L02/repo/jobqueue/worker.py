"""A simple thread-based worker pool."""

import threading
import time


class WorkerPool:
    """Run a fixed number of worker threads consuming from a job queue."""

    def __init__(self, queue, handler, size: int = 4) -> None:
        self._queue = queue
        self._handler = handler
        self._size = size
        self._stop = threading.Event()
        self._threads: list[threading.Thread] = []

    def start(self) -> None:
        for i in range(self._size):
            t = threading.Thread(target=self._run, name=f"worker-{i}", daemon=True)
            t.start()
            self._threads.append(t)

    def _run(self) -> None:
        while not self._stop.is_set():
            try:
                job = self._queue.get(timeout=0.2)
            except TimeoutError:
                continue
            if job is None:
                continue
            job.mark_running()
            try:
                result = self._handler(job)
                job.mark_succeeded(result)
            except Exception as exc:  # noqa: BLE001
                job.mark_failed(str(exc))

    def stop(self, graceful: bool = True) -> None:
        self._stop.set()
        if graceful:
            for t in self._threads:
                t.join(timeout=5.0)

    def alive(self) -> int:
        return sum(1 for t in self._threads if t.is_alive())
