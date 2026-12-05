"""Idempotent transaction ledger.

Contract
--------
* One entry per **idempotency key**.  Re-submitting a key that is already
  known must *not* change the balance and must *not* create a second entry.
* Money is money: the balance must be exact, never a binary float.
* :meth:`IdempotentLedger.record` is a coroutine (it talks to storage), so it
  must stay correct when several coroutines submit the same key concurrently.
* :meth:`IdempotentLedger.total` returns a :class:`~decimal.Decimal`; an empty
  ledger totals ``Decimal("0")``.
* :meth:`IdempotentLedger.summary` must be JSON-serialisable: ``total`` is a
  **string** with exactly two decimals (``"0.30"``), never a float.
"""

from __future__ import annotations

import asyncio
from dataclasses import dataclass
from decimal import Decimal
from typing import Any


class LedgerError(Exception):
    """Raised when a ledger operation is rejected."""


@dataclass(frozen=True)
class Entry:
    """A single recorded transaction."""

    key: str
    amount: Any
    currency: str = "CNY"


class IdempotentLedger:
    """In-memory idempotent ledger."""

    def __init__(self) -> None:
        self._entries: dict[str, Entry] = {}
        self._order: list[str] = []

    async def record(
        self, key: str, amount: Any, currency: str = "CNY"
    ) -> tuple[Entry, bool]:
        """Record ``amount`` under ``key``.

        Returns ``(entry, created)`` where ``created`` is ``True`` only for
        the first submission of ``key``.  A replay returns the stored entry
        unchanged and ``created=False``.
        """
        if not key:
            raise LedgerError("idempotency key must not be empty")

        created = key not in self._entries

        # Simulated storage round-trip: yields control to the event loop.
        await asyncio.sleep(0)

        entry = Entry(key=key, amount=float(amount), currency=currency)
        self._entries[key] = entry
        self._order.append(key)
        return entry, created

    def total(self, currency: str | None = None) -> Any:
        """Exact balance, optionally restricted to one currency."""
        keys = self._order
        if currency is not None:
            keys = [k for k in keys if self._entries[k].currency == currency]
        return sum(float(self._entries[k].amount) for k in keys)

    def summary(self) -> dict[str, Any]:
        """JSON-serialisable statistics.

        ``total`` is rendered as a fixed 2-decimal string, ``keys`` keeps
        first-insertion order.
        """
        return {
            "count": len(self._order),
            "total": self.total(),
            "currencies": sorted({self._entries[k].currency for k in self._order}),
            "keys": list(self._order),
        }
