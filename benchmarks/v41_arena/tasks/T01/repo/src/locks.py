"""Per-account lock manager.

Contract
--------
``LockManager(account_ids, checkpoint=None)`` owns exactly one
``threading.Lock`` per account id (created up-front, never lazily).

``acquire_many(account_ids)`` is a context manager that holds the locks of
all the given accounts for the duration of the ``with`` block:

* It must never deadlock, whatever the combination of concurrent callers:
  callers may pass the same accounts in opposite orders (``[A, B]`` vs
  ``[B, A]``), form rings (``[A, B]``, ``[B, C]``, ``[C, A]``), or repeat an
  account id inside one call (``[A, A]`` or ``[A, B, B, C]``).  The locks are
  plain non re-entrant ``threading.Lock`` objects.
* Every lock acquired by the call is released when the block exits --
  *including* when the body raises.  A failing operation must never leave a
  lock held.
* Unknown account ids raise :class:`~src.errors.UnknownAccount` before any
  lock is taken.
* ``checkpoint("locked")`` is invoked right after **each** lock is actually
  acquired (so a call that ends up holding two distinct locks fires it twice).
"""

from __future__ import annotations

import threading
from contextlib import contextmanager
from typing import Callable, Iterable, Iterator

from .errors import UnknownAccount

Checkpoint = Callable[[str], None]


def _noop(_name: str) -> None:
    return None


class LockManager:
    def __init__(
        self, account_ids: Iterable[str], checkpoint: Checkpoint | None = None
    ) -> None:
        self._locks: dict[str, threading.Lock] = {
            account_id: threading.Lock() for account_id in account_ids
        }
        self._checkpoint: Checkpoint = checkpoint or _noop

    def lock_for(self, account_id: str) -> threading.Lock:
        try:
            return self._locks[account_id]
        except KeyError:
            raise UnknownAccount(account_id) from None

    @contextmanager
    def acquire_many(self, account_ids: Iterable[str]) -> Iterator[None]:
        locks = [self.lock_for(account_id) for account_id in account_ids]
        for lock in locks:
            lock.acquire()
            self._checkpoint("locked")
        yield
        for lock in reversed(locks):
            lock.release()
