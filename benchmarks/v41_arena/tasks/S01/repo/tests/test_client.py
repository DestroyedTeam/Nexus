"""Visible tests for the retrying client.

Do NOT modify this file -- it is hashed by the harness.
"""

from __future__ import annotations

import asyncio

import pytest

from src.client import (
    PaymentClient,
    PermanentError,
    RetryPolicy,
    TransientError,
)


class Recorder:
    """Fake transport + fake sleep, both fully deterministic."""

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
        return {"status": "ok", "id": len(self.requests)}

    async def sleep(self, delay):
        self.delays.append(delay)


def run(coro):
    return asyncio.run(coro)


def test_success_first_attempt_no_sleep():
    rec = Recorder([])
    client = PaymentClient(rec.transport, RetryPolicy(), rec.sleep)
    assert run(client.charge("k", "1.00"))["status"] == "ok"
    assert len(rec.requests) == 1
    assert rec.delays == []


def test_permanent_error_is_not_retried():
    """A 4xx must propagate after exactly one transport call."""
    rec = Recorder([PermanentError("card declined"), None])
    client = PaymentClient(rec.transport, RetryPolicy(max_attempts=3), rec.sleep)
    with pytest.raises(PermanentError):
        run(client.charge("k", "1.00"))
    assert len(rec.requests) == 1
    assert rec.delays == []


def test_transient_error_is_retried():
    rec = Recorder([TransientError("timeout"), TransientError("502"), None])
    client = PaymentClient(rec.transport, RetryPolicy(max_attempts=3), rec.sleep)
    assert run(client.charge("k", "1.00"))["status"] == "ok"
    assert len(rec.requests) == 3


def test_backoff_is_exponential():
    """Delays must grow: base * factor**i, capped at max_delay."""
    policy = RetryPolicy(
        max_attempts=4, base_delay=0.05, backoff_factor=2.0, max_delay=1.0
    )
    rec = Recorder([TransientError("t")] * 4)
    client = PaymentClient(rec.transport, policy, rec.sleep)
    with pytest.raises(TransientError):
        run(client.charge("k", "1.00"))
    assert len(rec.requests) == 4
    assert rec.delays == pytest.approx([0.05, 0.1, 0.2])


def test_max_attempts_is_the_total_call_budget():
    policy = RetryPolicy(max_attempts=3)
    rec = Recorder([TransientError("t")] * 10)
    client = PaymentClient(rec.transport, policy, rec.sleep)
    with pytest.raises(TransientError):
        run(client.charge("k", "1.00"))
    assert len(rec.requests) == 3
    assert len(rec.delays) == 2


def test_request_is_stable_across_attempts():
    rec = Recorder([TransientError("t"), None])
    client = PaymentClient(rec.transport, RetryPolicy(max_attempts=2), rec.sleep)
    run(client.charge("stable-key", "3.50", "USD"))
    assert len(rec.requests) == 2
    assert rec.requests[0] == rec.requests[1]
    assert rec.requests[0]["idempotency_key"] == "stable-key"
    assert rec.requests[0]["amount"] == "3.50"
    assert rec.requests[0]["currency"] == "USD"
