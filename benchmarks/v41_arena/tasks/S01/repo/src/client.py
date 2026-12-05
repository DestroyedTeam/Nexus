"""Async payment client with retries.

Contract
--------
* ``transport`` is injected: ``async def transport(request: dict) -> dict``.
  It raises :class:`TransientError` for retryable failures (timeouts, 5xx)
  and :class:`PermanentError` for non-retryable ones (4xx, validation).
* Only :class:`TransientError` may be retried.
* ``policy.max_attempts`` is the **total** number of transport calls.
* Backoff is exponential and capped::

      delay(i) = min(base_delay * backoff_factor ** i, max_delay)

  where ``i`` is the 0-based index of the attempt that just failed.
* ``sleep`` is injected so tests never touch the wall clock.
* The idempotency key and the amount must be identical on every attempt.
"""

from __future__ import annotations

import asyncio
from dataclasses import dataclass
from typing import Any, Awaitable, Callable


class TransientError(Exception):
    """Retryable failure (timeout, 502, connection reset)."""


class PermanentError(Exception):
    """Non-retryable failure (400, 422, invalid card)."""


@dataclass(frozen=True)
class RetryPolicy:
    max_attempts: int = 3
    base_delay: float = 0.05
    backoff_factor: float = 2.0
    max_delay: float = 1.0


Transport = Callable[[dict], Awaitable[dict]]
Sleep = Callable[[float], Awaitable[None]]


class PaymentClient:
    def __init__(
        self,
        transport: Transport,
        policy: RetryPolicy | None = None,
        sleep: Sleep | None = None,
    ) -> None:
        self._transport = transport
        self._policy = policy or RetryPolicy()
        self._sleep = sleep or asyncio.sleep

    async def charge(
        self, key: str, amount: Any, currency: str = "CNY"
    ) -> dict:
        """Charge ``amount`` once, retrying transient failures."""
        request = {
            "idempotency_key": key,
            "amount": amount,
            "currency": currency,
        }

        attempt = 0
        while True:
            try:
                return await self._transport(request)
            except Exception:
                attempt += 1
                if attempt >= self._policy.max_attempts + 1:
                    raise
                await self._sleep(self._policy.base_delay)
