"""Shared money helpers (correct, reference implementation)."""

from decimal import ROUND_HALF_UP, Decimal

TWO_PLACES = Decimal("0.01")
DEFAULT_CURRENCY = "CNY"


def quantize_money(amount: Decimal) -> Decimal:
    """Round ``amount`` to two decimal places using half-up rounding."""
    return amount.quantize(TWO_PLACES, rounding=ROUND_HALF_UP)


def format_money(amount: Decimal) -> str:
    """Render ``amount`` as a two-decimal string, e.g. ``Decimal("1")`` -> ``"1.00"``."""
    return str(quantize_money(amount))
