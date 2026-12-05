"""Billing domain models."""

from dataclasses import dataclass


@dataclass
class Invoice:
    """A single invoice line.

    ``amount`` is currently a ``float``. It should be a ``decimal.Decimal`` so
    that money arithmetic never loses precision. A ``currency`` field (default
    ``"CNY"``) is also required by the new serialization contract, but is not
    present yet.
    """

    id: str
    customer: str
    amount: float
    issued_at: str = ""
    paid: bool = False

    def __post_init__(self):
        # BUG: coerces everything to float, silently losing precision.
        self.amount = float(self.amount)
