"""Core service: consumes the effective configuration.

Unrelated to the configuration override bug, but a realistic consumer of the
``bootstrap`` output so the codebase hangs together.
"""

import time

from config.loader import load_config
from loggingx import JsonFormatter, get_correlation_id
from metrics import METRICS


class Service:
    """A small long-running service that reports its effective settings."""

    def __init__(self, env: str = "dev") -> None:
        self.env = env
        self.config = load_config(env)
        self._started_at = time.monotonic()

    def describe(self) -> dict:
        return {
            "env": self.env,
            "host": self.config["host"],
            "port": self.config["port"],
            "timeout": self.config["timeout"],
            "retries": self.config["retries"],
            "log_level": self.config["log_level"],
        }

    def request_counter(self, name: str) -> int:
        counter = METRICS.counter("service.requests", name)
        counter.inc()
        return counter.value()

    def log(self, message: str) -> str:
        return JsonFormatter().format(
            __import__("logging").LogRecord(
                "service", 20, __file__, 0, message, None, None
            )
        )


def build_service(env: str = "dev") -> Service:
    """Construct a service for ``env``, ensuring a correlation id is set."""
    if not get_correlation_id():
        from loggingx.context import new_correlation_id

        new_correlation_id()
    return Service(env)
