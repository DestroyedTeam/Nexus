"""Thread-safe multi-account bank.

Contract
--------
``Bank(balances, checkpoint=None)``
    ``balances`` maps account id -> opening balance (non-negative ``int``
    minor units).  ``checkpoint`` defaults to a cooperative ``time.sleep(0)``
    yield that widens race windows; tests replace it with a deterministic
    hook.  The same checkpoint is shared with the bank's
    :class:`~src.locks.LockManager` and :class:`~src.audit.AuditLog`.

``transfer(src, dst, amount) -> int``
    Moves ``amount`` from ``src`` to ``dst`` atomically and returns the audit
    sequence number of the movement.

    * ``amount`` must be an ``int`` (``bool`` is rejected) and strictly
      positive, otherwise :class:`~src.errors.InvalidAmount`.
    * Unknown accounts raise :class:`~src.errors.UnknownAccount`.
    * If ``balance(src) < amount`` -> :class:`~src.errors.InsufficientFunds`
      and nothing changes.  Balances never go negative, even when many
      threads drain the same account concurrently.
    * ``src == dst`` is a legal *self transfer*: same validation rules, the
      balance is unchanged, one audit entry of kind ``"transfer"`` is
      written, and it must not deadlock.
    * Checkpoints, in order: ``"locked"`` (from the lock manager, once per
      distinct lock), then ``"commit"`` exactly once right before the new
      balances are written, then ``"audit"`` (from the audit log).

``batch_transfer(transfers) -> list[int]``
    ``transfers`` is a sequence of ``(src, dst, amount)``.  The batch is
    **all-or-nothing**: legs are validated in order against the balances as
    they would be after the previous legs; if any leg is invalid or
    unaffordable the corresponding error is raised and *no* balance changes
    and *no* audit entry is written.  On success one audit entry of kind
    ``"batch"`` is written per leg (in leg order) and their sequence numbers
    are returned.  An empty batch returns ``[]``.  The whole batch is one
    critical section: ``"commit"`` fires exactly once, after every leg has
    been validated and before any balance is written.  Concurrent batches
    and transfers must never deadlock.

``balance(account_id)`` / ``snapshot()`` / ``total()``
    Lock-free reads, meant for quiescent states (tests call them after all
    worker threads have been joined).
"""

from __future__ import annotations

import time
from typing import Callable, Iterable, Mapping

from .audit import AuditLog
from .errors import InsufficientFunds, InvalidAmount, UnknownAccount
from .locks import LockManager

Checkpoint = Callable[[str], None]


def _default_checkpoint(_name: str) -> None:
    # Cooperative yield: lets other threads run, which makes races likely.
    time.sleep(0)


class Bank:
    def __init__(
        self, balances: Mapping[str, int], checkpoint: Checkpoint | None = None
    ) -> None:
        for account_id, opening in balances.items():
            if not isinstance(opening, int) or isinstance(opening, bool) or opening < 0:
                raise InvalidAmount(f"bad opening balance for {account_id}: {opening!r}")
        self._balances: dict[str, int] = dict(balances)
        self._checkpoint: Checkpoint = checkpoint or _default_checkpoint
        self._locks = LockManager(self._balances, self._checkpoint)
        self.audit = AuditLog(self._checkpoint)

    # ------------------------------------------------------------------ reads
    def balance(self, account_id: str) -> int:
        try:
            return self._balances[account_id]
        except KeyError:
            raise UnknownAccount(account_id) from None

    def snapshot(self) -> dict[str, int]:
        return dict(self._balances)

    def total(self) -> int:
        return sum(self._balances.values())

    # ----------------------------------------------------------------- writes
    @staticmethod
    def _validate_amount(amount: object) -> int:
        if not isinstance(amount, int) or isinstance(amount, bool) or amount < 0:
            raise InvalidAmount(f"amount must be a positive int, got {amount!r}")
        return amount

    def transfer(self, src: str, dst: str, amount: int) -> int:
        amount = self._validate_amount(amount)
        with self._locks.acquire_many([src, dst]):
            available = self._balances[src]
            if available < amount:
                raise InsufficientFunds(src, available, amount)
        new_src = self._balances[src] - amount
        new_dst = self._balances[dst] + amount
        self._checkpoint("commit")
        self._balances[src] = new_src
        self._balances[dst] = new_dst
        return self.audit.record("transfer", src, dst, amount)

    def batch_transfer(self, transfers: Iterable[tuple[str, str, int]]) -> list[int]:
        legs = [(src, dst, self._validate_amount(amount)) for src, dst, amount in transfers]
        if not legs:
            return []
        account_ids = [account for src, dst, _ in legs for account in (src, dst)]
        with self._locks.acquire_many(account_ids):
            seqs: list[int] = []
            for src, dst, amount in legs:
                available = self._balances[src]
                if available < amount:
                    raise InsufficientFunds(src, available, amount)
                self._balances[src] -= amount
                self._balances[dst] += amount
                seqs.append(self.audit.record("batch", src, dst, amount))
            self._checkpoint("commit")
        return seqs
