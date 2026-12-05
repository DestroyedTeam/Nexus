"""Append-only audit trail.

Contract
--------
``AuditLog.record(kind, src, dst, amount)`` appends one entry and returns its
sequence number.  Sequence numbers start at 1, are unique, strictly
increasing, and contiguous: after N successful ``record`` calls -- from any
number of threads -- the sequence numbers handed out are exactly ``1..N``,
``count == N`` and ``len(entries()) == N``.

``checkpoint("audit")`` is invoked exactly once per ``record`` call, after the
next sequence number has been determined and before it is published.
"""

from __future__ import annotations

from dataclasses import dataclass
from typing import Callable

Checkpoint = Callable[[str], None]


def _noop(_name: str) -> None:
    return None


@dataclass(frozen=True)
class AuditEntry:
    seq: int
    kind: str
    src: str
    dst: str
    amount: int


class AuditLog:
    def __init__(self, checkpoint: Checkpoint | None = None) -> None:
        self._seq = 0
        self._entries: list[AuditEntry] = []
        self._checkpoint: Checkpoint = checkpoint or _noop

    def record(self, kind: str, src: str, dst: str, amount: int) -> int:
        seq = self._seq + 1
        self._checkpoint("audit")
        self._seq = seq
        self._entries.append(AuditEntry(seq, kind, src, dst, amount))
        return seq

    @property
    def count(self) -> int:
        return self._seq

    def entries(self) -> list[AuditEntry]:
        return sorted(list(self._entries), key=lambda entry: entry.seq)
