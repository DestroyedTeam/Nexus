"""Visible concurrency tests for the transfer service.

Do NOT modify this file -- it is hashed by the harness.

Every operation that could block runs in a *daemon* worker thread joined
with a bounded timeout, so a deadlock is reported as a test failure instead
of hanging the suite.  Interleavings are forced deterministically through the
public ``checkpoint`` hook (a ``threading.Barrier``): on correct code the
barrier simply times out and is ignored.
"""

from __future__ import annotations

import threading
import time

import pytest

from src.bank import Bank
from src.errors import InsufficientFunds, InvalidAmount, UnknownAccount

JOIN_TIMEOUT = 8.0
BARRIER_TIMEOUT = 2.0


def run_workers(*targets, timeout: float = JOIN_TIMEOUT):
    """Run each target in a daemon thread; fail on deadlock, re-raise errors."""
    results: list = [None] * len(targets)
    errors: list = [None] * len(targets)

    def wrap(i, fn):
        def runner():
            try:
                results[i] = fn()
            except BaseException as exc:  # noqa: BLE001 - reported below
                errors[i] = exc
        return runner

    threads = [
        threading.Thread(target=wrap(i, fn), daemon=True, name=f"worker-{i}")
        for i, fn in enumerate(targets)
    ]
    for thread in threads:
        thread.start()
    deadline = time.monotonic() + timeout
    for thread in threads:
        thread.join(max(0.0, deadline - time.monotonic()))
    stuck = [thread.name for thread in threads if thread.is_alive()]
    assert not stuck, f"deadlock: {len(stuck)} worker(s) never finished: {stuck}"
    return results, errors


def barrier_hook(event: str, parties: int):
    """Checkpoint hook: the first ``parties`` threads reaching ``event`` meet."""
    barrier = threading.Barrier(parties, timeout=BARRIER_TIMEOUT)

    def hook(name: str) -> None:
        if name == event:
            try:
                barrier.wait()
            except threading.BrokenBarrierError:
                pass

    return hook


def unwrap(results, errors):
    for err in errors:
        if err is not None:
            raise err
    return results


# --------------------------------------------------------------------------
# single-threaded sanity (still run in a worker so nothing can hang)
# --------------------------------------------------------------------------


def test_simple_transfer_moves_funds_and_audits():
    bank = Bank({"A": 100, "B": 0})
    results, errors = run_workers(lambda: bank.transfer("A", "B", 30))
    assert unwrap(results, errors) == [1]
    assert bank.snapshot() == {"A": 70, "B": 30}
    assert bank.audit.count == 1
    entry = bank.audit.entries()[0]
    assert (entry.kind, entry.src, entry.dst, entry.amount) == ("transfer", "A", "B", 30)


def test_validation_errors():
    bank = Bank({"A": 100, "B": 0})

    def scenario():
        with pytest.raises(InvalidAmount):
            bank.transfer("A", "B", -5)
        with pytest.raises(InvalidAmount):
            bank.transfer("A", "B", 1.5)
        with pytest.raises(UnknownAccount):
            bank.transfer("A", "Z", 1)

    unwrap(*run_workers(scenario))
    assert bank.snapshot() == {"A": 100, "B": 0}
    assert bank.audit.count == 0


def test_rejected_transfer_releases_its_locks():
    """A failed transfer must not leave locks held: the next one must finish."""
    bank = Bank({"A": 10, "B": 0})

    def rejected():
        with pytest.raises(InsufficientFunds):
            bank.transfer("A", "B", 1_000)

    unwrap(*run_workers(rejected))
    assert bank.snapshot() == {"A": 10, "B": 0}

    results, errors = run_workers(lambda: bank.transfer("A", "B", 4), timeout=4.0)
    assert unwrap(results, errors) == [1]
    assert bank.snapshot() == {"A": 6, "B": 4}


# --------------------------------------------------------------------------
# forced interleavings
# --------------------------------------------------------------------------


def test_opposite_direction_transfers_do_not_deadlock():
    """A->B and B->A, each thread parked right after taking its first lock."""
    bank = Bank({"A": 100, "B": 100}, checkpoint=barrier_hook("locked", 2))
    results, errors = run_workers(
        lambda: bank.transfer("A", "B", 10),
        lambda: bank.transfer("B", "A", 25),
    )
    assert sorted(unwrap(results, errors)) == [1, 2]
    assert bank.snapshot() == {"A": 115, "B": 85}


def test_concurrent_credits_are_not_lost():
    """A->B and C->B: both threads pause right before writing balances."""
    bank = Bank({"A": 50, "B": 0, "C": 50}, checkpoint=barrier_hook("commit", 2))
    results, errors = run_workers(
        lambda: bank.transfer("A", "B", 10),
        lambda: bank.transfer("C", "B", 20),
    )
    unwrap(results, errors)
    assert bank.snapshot() == {"A": 40, "B": 30, "C": 30}
    assert bank.total() == 100


def test_audit_sequence_numbers_are_unique():
    """Two unrelated transfers audited at the same time get seq 1 and 2."""
    bank = Bank({"A": 10, "B": 0, "C": 10, "D": 0}, checkpoint=barrier_hook("audit", 2))
    results, errors = run_workers(
        lambda: bank.transfer("A", "B", 1),
        lambda: bank.transfer("C", "D", 1),
    )
    assert sorted(unwrap(results, errors)) == [1, 2]
    assert bank.audit.count == 2
    assert [entry.seq for entry in bank.audit.entries()] == [1, 2]


# --------------------------------------------------------------------------
# stress
# --------------------------------------------------------------------------


def test_fifty_threads_bidirectional_stress():
    accounts = ["acc-0", "acc-1", "acc-2", "acc-3"]
    bank = Bank({account: 100_000 for account in accounts})
    rounds = 40

    def make_worker(k: int):
        def work():
            done = 0
            for r in range(rounds):
                a = accounts[(k + r) % 4]
                b = accounts[(k + r + 1 + (k % 3)) % 4]
                if a == b:
                    b = accounts[(accounts.index(a) + 1) % 4]
                src, dst = (a, b) if (k + r) % 2 == 0 else (b, a)
                bank.transfer(src, dst, 1 + (k + r) % 7)
                done += 1
            return done

        return work

    results, errors = run_workers(*[make_worker(k) for k in range(50)], timeout=20.0)
    done = sum(unwrap(results, errors))
    assert done == 50 * rounds
    assert bank.total() == 400_000
    assert all(value >= 0 for value in bank.snapshot().values())
    assert bank.audit.count == done
    assert [entry.seq for entry in bank.audit.entries()] == list(range(1, done + 1))
