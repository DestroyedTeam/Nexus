"""Monthly aggregation reports."""

from ..models import Invoice


def monthly_total(invoices) -> float:
    """Sum of all invoice amounts for a month.

    Must return a ``decimal.Decimal`` so downstream consumers never mix
    float and Decimal arithmetic.
    """
    # BUG: ``sum`` starts from the int ``0`` and returns a float for float
    # amounts; the result type is unstable and precision is lost.
    return sum(inv.amount for inv in invoices)
