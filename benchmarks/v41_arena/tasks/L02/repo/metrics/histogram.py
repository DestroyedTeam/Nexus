"""Histogram and timer metrics."""

import threading
import time
from statistics import mean, median


class Histogram:
    """A fixed-capacity reservoir of observations."""

    def __init__(self, name: str, capacity: int = 4096) -> None:
        self.name = name
        self.capacity = capacity
        self._lock = threading.Lock()
        self._samples: list[float] = []

    def observe(self, value: float) -> None:
        with self._lock:
            if len(self._samples) >= self.capacity:
                # Simple uniform-decimation: drop half to make room.
                self._samples = self._samples[::2]
            self._samples.append(value)

    def count(self) -> int:
        with self._lock:
            return len(self._samples)

    def sum(self) -> float:
        with self._lock:
            return sum(self._samples)

    def stats(self) -> dict:
        with self._lock:
            if not self._samples:
                return {"count": 0, "mean": 0.0, "median": 0.0, "max": 0.0, "min": 0.0}
            return {
                "count": len(self._samples),
                "mean": mean(self._samples),
                "median": median(self._samples),
                "max": max(self._samples),
                "min": min(self._samples),
            }

    def percentile(self, p: float) -> float:
        with self._lock:
            if not self._samples:
                return 0.0
            ordered = sorted(self._samples)
            k = (len(ordered) - 1) * p
            f = int(k)
            c = f + 1 if f + 1 < len(ordered) else f
            return ordered[f] + (ordered[c] - ordered[f]) * (k - f)


class Timer:
    """A context manager / decorator that records wall-clock duration."""

    def __init__(self, histogram: Histogram) -> None:
        self.histogram = histogram
        self._start: float | None = None

    def __enter__(self) -> "Timer":
        self._start = time.perf_counter()
        return self

    def __exit__(self, *exc) -> None:
        if self._start is not None:
            self.histogram.observe(time.perf_counter() - self._start)
            self._start = None
