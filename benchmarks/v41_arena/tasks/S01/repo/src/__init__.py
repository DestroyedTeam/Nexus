"""Micro-payment gateway: idempotent ledger + retrying client.

Modules
-------
``ledger``  -- :class:`IdempotentLedger`, one entry per idempotency key.
``client``  -- :class:`PaymentClient`, async HTTP client with retry/backoff.
``cli``     -- command line entry point.
"""

__all__ = ["ledger", "client", "cli"]
