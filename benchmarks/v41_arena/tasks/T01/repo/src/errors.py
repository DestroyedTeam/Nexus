"""Exception hierarchy for the transfer service."""

from __future__ import annotations


class BankError(Exception):
    """Base class of every error raised by this package."""


class UnknownAccount(BankError, KeyError):
    """The account id is not registered in the bank."""

    def __init__(self, account_id: str) -> None:
        super().__init__(account_id)
        self.account_id = account_id

    def __str__(self) -> str:  # KeyError would add quotes
        return f"unknown account: {self.account_id}"


class InvalidAmount(BankError, ValueError):
    """Amounts are integer minor units (cents) and must be strictly positive."""


class InsufficientFunds(BankError):
    """The source account cannot cover the requested amount."""

    def __init__(self, account_id: str, available: int, requested: int) -> None:
        super().__init__(
            f"{account_id}: available={available} requested={requested}"
        )
        self.account_id = account_id
        self.available = available
        self.requested = requested
