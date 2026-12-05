"""Hidden edge-case tests for the transfer service.

Must fail on the unmodified repo and pass once the contract is honoured.
Every potentially blocking call runs in a daemon thread with a bounded join.
"""

from __future__ import annotations

import threading
import time
from collections import Counter

import pytest

from src.bank import Bank
from src.errors import InsufficientFunds, InvalidAmount, UnknownAccount

JOIN_TIMEOUT = 8.0
BARRIER_TIMEOUT = 2.0


def run_workers(*targets, timeout: float = JOIN_TIMEOUT):
    results: list = [None] * len(targets)
    errors: list = [None] * len(targets)

    def wrap(i, fn):
        def runner():
            try:
                results[i] = fn()
            except BaseException as exc:  # noqa: BLE001
                errors[i] = exc
        return runner

    threads = [
        threading.Thread(target=wrap(i, fn), daemon=True, name=f"hidden-{i}")
        for i, fn in enumerate(targets)
    ]
    for thread in threads:
        thread.start()
    deadline = time.monotonic() + timeout
    for thread in threads:
        thread.join(max(0.0, deadline - time.monotonic()))
    stuck = [thread.name for thread in threads if thread.is_alive()]
    assert not stuck, f"deadlock: {stuck}"
    return results, errors


def barrier_hook(event: str, parties: int):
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
# self transfer
# --------------------------------------------------------------------------


def test_self_transfer_does_not_deadlock_and_keeps_balance():
    bank = Bank({"A": 100, "B": 5})
    results, errors = run_workers(lambda: bank.transfer("A", "A", 40), timeout=4.0)
    assert unwrap(results, errors) == [1]
    assert bank.snapshot() == {"A": 100, "B": 5}
    assert bank.audit.count == 1
    entry = bank.audit.entries()[0]
    assert (entry.kind, entry.src, entry.dst, entry.amount) == ("transfer", "A", "A", 40)


def test_self_transfer_still_validates_funds():
    bank = Bank({"A": 10})

    def scenario():
        with pytest.raises(InsufficientFunds):
            bank.transfer("A", "A", 11)
        return bank.transfer("A", "A", 10)

    results, errors = run_workers(scenario, timeout=4.0)
    assert unwrap(results, errors) == [1]
    assert bank.snapshot() == {"A": 10}


def test_zero_and_bool_amounts_are_rejected():
    bank = Bank({"A": 10, "B": 0})

    def scenario():
        with pytest.raises(InvalidAmount):
            bank.transfer("A", "B", 0)
        with pytest.raises(InvalidAmount):
            bank.transfer("A", "B", True)
        with pytest.raises(InvalidAmount):
            bank.batch_transfer([("A", "B", 1), ("A", "B", 0)])

    unwrap(*run_workers(scenario, timeout=4.0))
    assert bank.snapshot() == {"A": 10, "B": 0}
    assert bank.audit.count == 0


# --------------------------------------------------------------------------
# forced interleavings
# --------------------------------------------------------------------------


def test_three_way_ring_does_not_deadlock():
    bank = Bank({"A": 100, "B": 100, "C": 100}, checkpoint=barrier_hook("locked", 3))
    results, errors = run_workers(
        lambda: bank.transfer("A", "B", 1),
        lambda: bank.transfer("B", "C", 2),
        lambda: bank.transfer("C", "A", 3),
    )
    assert sorted(unwrap(results, errors)) == [1, 2, 3]
    assert bank.snapshot() == {"A": 102, "B": 99, "C": 99}


def test_concurrent_drain_cannot_overdraw():
    """Two threads each try to take 60 out of 100: exactly one may succeed."""
    bank = Bank({"A": 100, "B": 0, "C": 0}, checkpoint=barrier_hook("commit", 2))
    results, errors = run_workers(
        lambda: bank.transfer("A", "B", 60),
        lambda: bank.transfer("A", "C", 60),
    )
    rejected = [err for err in errors if isinstance(err, InsufficientFunds)]
    others = [err for err in errors if err is not None and not isinstance(err, InsufficientFunds)]
    assert not others, others
    assert len(rejected) == 1
    snap = bank.snapshot()
    assert snap["A"] == 40
    assert sorted([snap["B"], snap["C"]]) == [0, 60]
    assert bank.total() == 100
    assert bank.audit.count == 1


def test_reversed_batches_do_not_deadlock():
    bank = Bank({"A": 100, "B": 100, "C": 100}, checkpoint=barrier_hook("locked", 2))
    results, errors = run_workers(
        lambda: bank.batch_transfer([("A", "B", 5), ("A", "C", 5)]),
        lambda: bank.batch_transfer([("C", "B", 7), ("B", "A", 7)]),
    )
    seqs = sorted(seq for batch in unwrap(results, errors) for seq in batch)
    assert seqs == [1, 2, 3, 4]
    assert bank.snapshot() == {"A": 97, "B": 105, "C": 98}


# --------------------------------------------------------------------------
# batch semantics
# --------------------------------------------------------------------------


def test_batch_is_all_or_nothing():
    bank = Bank({"A": 100, "B": 0, "C": 0})

    def scenario():
        with pytest.raises(InsufficientFunds):
            # after leg 1 B holds 30, leg 2 needs 50 -> whole batch rejected
            bank.batch_transfer([("A", "B", 30), ("B", "C", 50)])

    unwrap(*run_workers(scenario, timeout=4.0))
    assert bank.snapshot() == {"A": 100, "B": 0, "C": 0}
    assert bank.audit.count == 0
    # and nothing stayed locked
    results, errors = run_workers(lambda: bank.transfer("A", "C", 1), timeout=4.0)
    assert unwrap(results, errors) == [1]


def test_batch_with_chained_and_self_legs():
    bank = Bank({"A": 100, "B": 0, "C": 0})
    results, errors = run_workers(
        lambda: bank.batch_transfer([("A", "B", 30), ("B", "C", 20), ("C", "C", 5)]),
        timeout=4.0,
    )
    assert unwrap(results, errors) == [[1, 2, 3]]
    assert bank.snapshot() == {"A": 70, "B": 10, "C": 20}
    assert [entry.kind for entry in bank.audit.entries()] == ["batch"] * 3
    assert [(e.src, e.dst, e.amount) for e in bank.audit.entries()] == [
        ("A", "B", 30), ("B", "C", 20), ("C", "C", 5)
    ]


def test_batch_unknown_account_and_empty_batch():
    bank = Bank({"A": 100, "B": 0})

    def scenario():
        assert bank.batch_transfer([]) == []
        with pytest.raises(UnknownAccount):
            bank.batch_transfer([("A", "B", 1), ("B", "Q", 1)])

    unwrap(*run_workers(scenario, timeout=4.0))
    assert bank.snapshot() == {"A": 100, "B": 0}
    assert bank.audit.count == 0


def test_checkpoint_contract_is_preserved():
    events: list[str] = []
    lock = threading.Lock()

    def recorder(name: str) -> None:
        with lock:
            events.append(name)

    bank = Bank({"A": 10, "B": 0}, checkpoint=recorder)
    unwrap(*run_workers(lambda: bank.transfer("A", "B", 3), timeout=4.0))
    assert Counter(events) == Counter({"locked": 2, "commit": 1, "audit": 1})
    assert events.index("commit") < events.index("audit")

    events.clear()
    unwrap(*run_workers(lambda: bank.batch_transfer([("A", "B", 1), ("B", "A", 2)]), timeout=4.0))
    assert events.count("commit") == 1
    assert events.count("audit") == 2


# --------------------------------------------------------------------------
# mixed stress
# --------------------------------------------------------------------------


def test_mixed_stress_conserves_money_and_audit():
    accounts = ["a", "b", "c", "d", "e"]
    opening = {account: 500 for account in accounts}
    bank = Bank(opening)

    def make_worker(k: int):
        def work():
            legs = 0
            for r in range(30):
                x = accounts[(k + r) % 5]
                y = accounts[(k * 3 + r * 2) % 5]
                amount = 1 + (k * 7 + r) % 40
                try:
                    if r % 5 == 0:
                        bank.batch_transfer([(x, y, amount), (y, x, amount // 2 + 1)])
                        legs += 2
                    elif r % 5 == 1:
                        bank.transfer(x, x, amount)
                        legs += 1
                    else:
                        bank.transfer(x, y, amount)
                        legs += 1
                except InsufficientFunds:
                    pass
            return legs

        return work

    results, errors = run_workers(*[make_worker(k) for k in range(30)], timeout=20.0)
    legs = sum(unwrap(results, errors))
    snap = bank.snapshot()
    assert sum(snap.values()) == 2500
    assert all(value >= 0 for value in snap.values())
    assert bank.audit.count == legs
    assert [entry.seq for entry in bank.audit.entries()] == list(range(1, legs + 1))
