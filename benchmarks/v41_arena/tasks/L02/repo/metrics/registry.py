"""Global metrics registry singleton."""

from .counters import CounterRegistry
from .histogram import Histogram


class Registry:
    def __init__(self) -> None:
        self.counters = CounterRegistry()
        self.histograms: dict[str, Histogram] = {}

    def histogram(self, name: str) -> Histogram:
        h = self.histograms.get(name)
        if h is None:
            h = Histogram(name)
            self.histograms[name] = h
        return h

    def counter(self, name: str, *labels: str):
        return self.counters.get(name, *labels)

    def reset(self) -> None:
        self.counters.clear()
        self.histograms.clear()


METRICS = Registry()
