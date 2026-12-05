"""Aging / outstanding-balance reports."""

from ..models import Invoice


def outstanding(invoice: Invoice) -> float:
    """Return the outstanding balance of an invoice (0 for paid ones).

    Must return a ``decimal.Decimal``.
    """
    if invoice.paid:
        # BUG: a float zero instead of ``Decimal("0.00")``.
        return 0.0
    return invoice.amount
