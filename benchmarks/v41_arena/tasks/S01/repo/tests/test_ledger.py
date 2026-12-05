"""Visible tests for the ledger.

Do NOT modify this file -- it is hashed by the harness.
"""

from __future__ import annotations

import asyncio
import json
from decimal import Decimal

import pytest

from src.ledger import IdempotentLedger, LedgerError


def run(coro):
    return asyncio.run(coro)


def test_total_is_exact_decimal():
    """0.1 + 0.2 must be exactly 0.3, not 0.30000000000000004."""
    ledger = IdempotentLedger()

    async def scenario():
        await ledger.record("k1", "0.1")
        await ledger.record("k2", "0.2")

    run(scenario())
    assert ledger.total() == Decimal("0.3")
    assert isinstance(ledger.total(), Decimal)


def test_replay_is_idempotent():
    """Submitting the same key twice records exactly one entry."""
    ledger = IdempotentLedger()

    async def scenario():
        first = await ledger.record("dup", "10.00")
        second = await ledger.record("dup", "10.00")
        return first, second

    first, second = run(scenario())
    assert first[1] is True
    assert second[1] is False
    assert second[0] is first[0]
    assert ledger.summary()["count"] == 1
    assert ledger.total() == Decimal("10.00")


def test_concurrent_same_key_records_once():
    """Five concurrent submissions of one key create a single entry."""
    ledger = IdempotentLedger()

    async def scenario():
        return await asyncio.gather(
            *[ledger.record("race", "5.00") for _ in range(5)]
        )

    results = run(scenario())
    assert sum(1 for _, created in results if created) == 1
    assert ledger.summary()["count"] == 1
    assert ledger.total() == Decimal("5.00")


def test_summary_is_json_serialisable():
    """summary() must survive json.dumps and render total as a 2dp string."""
    ledger = IdempotentLedger()

    async def scenario():
        await ledger.record("a", "0.1")
        await ledger.record("b", "0.2")

    run(scenario())
    summary = ledger.summary()
    encoded = json.dumps(summary)  # must not raise
    assert isinstance(encoded, str)
    assert summary["total"] == "0.30"
    assert summary["keys"] == ["a", "b"]
    assert summary["currencies"] == ["CNY"]


def test_empty_key_rejected():
    ledger = IdempotentLedger()
    with pytest.raises(LedgerError):
        run(ledger.record("", "1.00"))
    assert ledger.summary()["count"] == 0


def test_total_filters_by_currency():
    ledger = IdempotentLedger()

    async def scenario():
        await ledger.record("c1", "1.50", "CNY")
        await ledger.record("c2", "2.25", "USD")
        await ledger.record("c3", "0.25", "CNY")

    run(scenario())
    assert ledger.total("CNY") == Decimal("1.75")
    assert ledger.total("USD") == Decimal("2.25")
    assert ledger.total("EUR") == Decimal("0")
