"""Multi-account transfer service (thread based).

Modules
-------
``errors`` -- exception hierarchy shared by every module.
``locks``  -- :class:`LockManager`, per-account mutual exclusion.
``audit``  -- :class:`AuditLog`, append-only audit trail with sequence numbers.
``bank``   -- :class:`Bank`, transfers and atomic batch transfers.

Concurrency contract (applies to the whole package)
---------------------------------------------------
Every public mutating operation may be called from many threads at the same
time.  Under *any* interleaving:

* no operation may deadlock (including self transfers, reversed account
  order, rings such as A->B, B->C, C->A, and batches touching the same
  account several times);
* no update may be lost: the sum of all balances is invariant, and every
  successful transfer leg is audited exactly once;
* a rejected operation leaves no trace (no balance change, no audit entry,
  no lock left held).

``checkpoint(name)`` callbacks are part of the public contract: tests inject
a hook to force specific thread interleavings deterministically.  The names
and the moments they fire are documented in each module and must be kept.
"""

__all__ = ["errors", "locks", "audit", "bank"]
