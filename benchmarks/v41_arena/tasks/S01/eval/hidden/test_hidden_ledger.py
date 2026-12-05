"""Hidden tests -- edge cases beyond the visible suite.

Must fail on the unmodified repo and pass once the contract is honoured.
"""

from __future__ import annotations

import asyncio
import json
import subprocess
import sys
from decimal import Decimal
from pathlib import Path

import pytest

from src.client import PaymentClient, PermanentError, RetryPolicy, TransientError
from src.ledger import IdempotentLedger

REPO = Path(__file__).resolve().parents[1]


def run(coro):
    return asyncio.run(coro)


# --------------------------------------------------------------------------
# ledger edges
# --------------------------------------------------------------------------


def test_long_chain_of_tenths_is_exact():
    """Ten 0.1 payments must total exactly 1.00."""
    ledger = IdempotentLedger()

    async def scenario():
        for i in range(10):
            await ledger.record(f"t{i}", "0.1")

    run(scenario())
    assert ledger.total() == Decimal("1.00")
    assert ledger.summary()["total"] == "1.00"


def test_decimal_input_is_not_rounded_through_float():
    """0.005-style values keep their exact decimal value."""
    ledger = IdempotentLedger()

    async def scenario():
        await ledger.record("a", "1.005")
        await ledger.record("b", "2.005")

    run(scenario())
    assert ledger.total() == Decimal("3.010")


def test_replay_does_not_grow_order_or_balance():
    ledger = IdempotentLedger()

    async def scenario():
        await ledger.record("k", "7.77")
        for _ in range(4):
            await ledger.record("k", "7.77")
        await ledger.record("other", "0.03")

    run(scenario())
    summary = ledger.summary()
    assert summary["keys"] == ["k", "other"]
    assert summary["count"] == 2
    assert summary["total"] == "7.80"


def test_replay_ignores_a_different_amount():
    """A replayed key must not silently rewrite the stored amount."""
    ledger = IdempotentLedger()

    async def scenario():
        await ledger.record("k", "1.00")
        await ledger.record("k", "999.00")

    run(scenario())
    assert ledger.total() == Decimal("1.00")


def test_concurrent_distinct_keys_all_recorded():
    ledger = IdempotentLedger()

    async def scenario():
        return await asyncio.gather(
            *[ledger.record(f"k{i}", "0.10") for i in range(20)]
        )

    results = run(scenario())
    assert all(created for _, created in results)
    assert ledger.summary()["count"] == 20
    assert ledger.total() == Decimal("2.00")
    assert ledger.summary()["total"] == "2.00"


def test_concurrent_mixed_keys_records_each_once():
    ledger = IdempotentLedger()

    async def scenario():
        coros = []
        for i in range(6):
            for _ in range(4):
                coros.append(ledger.record(f"k{i}", "1.00"))
        return await asyncio.gather(*coros)

    results = run(scenario())
    assert sum(1 for _, created in results if created) == 6
    assert ledger.summary()["count"] == 6
    assert ledger.total() == Decimal("6.00")


def test_summary_round_trips_through_json():
    ledger = IdempotentLedger()

    async def scenario():
        await ledger.record("a", "0.1", "CNY")
        await ledger.record("b", "0.2", "CNY")
        await ledger.record("c", "5.00", "USD")

    run(scenario())
    decoded = json.loads(json.dumps(ledger.summary()))
    assert decoded["total"] == "5.30"
    assert decoded["currencies"] == ["CNY", "USD"]
    assert decoded["keys"] == ["a", "b", "c"]
    assert decoded["count"] == 3


def test_empty_ledger_summary():
    ledger = IdempotentLedger()
    assert ledger.total() == Decimal("0")
    assert ledger.summary() == {
        "count": 0,
        "total": "0.00",
        "currencies": [],
        "keys": [],
    }


def test_total_of_unknown_currency_is_zero_decimal():
    ledger = IdempotentLedger()

    async def scenario():
        await ledger.record("a", "1.00", "CNY")

    run(scenario())
    total = ledger.total("JPY")
    assert isinstance(total, Decimal)
    assert total == Decimal("0")


# --------------------------------------------------------------------------
# client edges
# --------------------------------------------------------------------------


class Recorder:
    def __init__(self, errors):
        self.errors = list(errors)
        self.requests = []
        self.delays = []

    async def transport(self, request):
        self.requests.append(dict(request))
        if self.errors:
            error = self.errors.pop(0)
            if error is not None:
                raise error
        return {"status": "ok"}

    async def sleep(self, delay):
        self.delays.append(delay)


def test_single_attempt_policy_never_sleeps():
    rec = Recorder([TransientError("boom")])
    client = PaymentClient(rec.transport, RetryPolicy(max_attempts=1), rec.sleep)
    with pytest.raises(TransientError):
        run(client.charge("k", "1.00"))
    assert len(rec.requests) == 1
    assert rec.delays == []


def test_backoff_is_capped_at_max_delay():
    policy = RetryPolicy(
        max_attempts=6, base_delay=0.05, backoff_factor=2.0, max_delay=0.2
    )
    rec = Recorder([TransientError("t")] * 6)
    client = PaymentClient(rec.transport, policy, rec.sleep)
    with pytest.raises(TransientError):
        run(client.charge("k", "1.00"))
    assert len(rec.requests) == 6
    assert rec.delays == pytest.approx([0.05, 0.1, 0.2, 0.2, 0.2])


def test_backoff_uses_the_injected_base_and_factor():
    policy = RetryPolicy(
        max_attempts=4, base_delay=1.0, backoff_factor=3.0, max_delay=100.0
    )
    rec = Recorder([TransientError("t")] * 4)
    client = PaymentClient(rec.transport, policy, rec.sleep)
    with pytest.raises(TransientError):
        run(client.charge("k", "1.00"))
    assert rec.delays == pytest.approx([1.0, 3.0, 9.0])


def test_permanent_error_on_a_late_attempt_stops_immediately():
    rec = Recorder([TransientError("t"), PermanentError("422")])
    client = PaymentClient(rec.transport, RetryPolicy(max_attempts=5), rec.sleep)
    with pytest.raises(PermanentError):
        run(client.charge("k", "1.00"))
    assert len(rec.requests) == 2
    assert rec.delays == pytest.approx([0.05])


def test_recovers_on_the_last_allowed_attempt():
    rec = Recorder([TransientError("t"), TransientError("t"), None])
    client = PaymentClient(rec.transport, RetryPolicy(max_attempts=3), rec.sleep)
    assert run(client.charge("k", "1.00")) == {"status": "ok"}
    assert len(rec.requests) == 3


def test_last_transient_error_propagates_unchanged():
    sentinel = TransientError("final")
    rec = Recorder([TransientError("a"), sentinel])
    client = PaymentClient(rec.transport, RetryPolicy(max_attempts=2), rec.sleep)
    with pytest.raises(TransientError) as excinfo:
        run(client.charge("k", "1.00"))
    assert excinfo.value is sentinel


# --------------------------------------------------------------------------
# CLI
# --------------------------------------------------------------------------


def _write_records(tmp_path, records):
    path = tmp_path / "payments.json"
    path.write_text(json.dumps(records), encoding="utf-8")
    return path


def test_cli_summary_json_is_exact(tmp_path):
    path = _write_records(
        tmp_path,
        [
            {"key": "a", "amount": "0.1", "currency": "CNY"},
            {"key": "b", "amount": "0.2", "currency": "CNY"},
            {"key": "a", "amount": "0.1", "currency": "CNY"},
        ],
    )
    proc = subprocess.run(
        [sys.executable, "-m", "src.cli", "--input", str(path), "--summary-json"],
        cwd=REPO,
        capture_output=True,
        text=True,
    )
    assert proc.returncode == 0, proc.stderr
    lines = [ln for ln in proc.stdout.splitlines() if ln.strip()]
    assert len(lines) == 1, proc.stdout
    payload = json.loads(lines[0])
    assert payload["total"] == "0.30"
    assert payload["count"] == 2
    assert payload["keys"] == ["a", "b"]


def test_cli_without_flag_prints_human_report(tmp_path):
    path = _write_records(tmp_path, [{"key": "x", "amount": "1.00"}])
    proc = subprocess.run(
        [sys.executable, "-m", "src.cli", "--input", str(path)],
        cwd=REPO,
        capture_output=True,
        text=True,
    )
    assert proc.returncode == 0, proc.stderr
    assert "transactions: 1" in proc.stdout
    assert "total: 1.00" in proc.stdout
