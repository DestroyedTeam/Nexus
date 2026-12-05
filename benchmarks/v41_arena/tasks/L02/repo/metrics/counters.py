"""Monotonic counters."""

import threading
from collections import defaultdict


class Counter:
    """A thread-safe, monotonically increasing counter."""

    def __init__(self, name: str, labels: tuple = ()) -> None:
        self.name = name
        self.labels = labels
        self._lock = threading.Lock()
        self._value = 0

    def inc(self, delta: int = 1) -> None:
        if delta < 0:
            raise ValueError("counter cannot be decremented")
        with self._lock:
            self._value += delta

    def value(self) -> int:
        with self._lock:
            return self._value

    def reset(self) -> None:
        with self._lock:
            self._value = 0


class CounterRegistry:
    """A named collection of counters keyed by ``(name, labels)``."""

    def __init__(self) -> None:
        self._counters: dict = {}
        self._lock = threading.Lock()

    def get(self, name: str, *labels: str) -> Counter:
        key = (name, labels)
        with self._lock:
            counter = self._counters.get(key)
            if counter is None:
                counter = Counter(name, labels)
                self._counters[key] = counter
            return counter

    def snapshot(self) -> dict:
        with self._lock:
            return {
                name: counter.value() for (name, _labels), counter in self._counters.items()
            }

    def clear(self) -> None:
        with self._lock:
            self._counters.clear()
