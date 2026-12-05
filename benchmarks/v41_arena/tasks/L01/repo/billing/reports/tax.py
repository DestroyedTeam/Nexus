"""Tax computation on invoices."""

from ..models import Invoice


def compute_tax(invoice: Invoice, rate: str = "0.06") -> float:
    """Compute tax for an invoice at ``rate`` (a decimal string).

    Must return a ``decimal.Decimal`` quantized to two decimal places.
    """
    # BUG: float arithmetic — ``float(rate)`` mixes floats into money math.
    return invoice.amount * float(rate)
