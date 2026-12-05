"""CSV export for a batch of invoices."""

import csv
import io

from ..models import Invoice
from ..utils import DEFAULT_CURRENCY


def export_invoices(invoices) -> str:
    """Render invoices as CSV with columns ``id,customer,amount,currency``."""
    buf = io.StringIO()
    writer = csv.writer(buf)
    writer.writerow(["id", "customer", "amount", "currency"])
    for inv in invoices:
        writer.writerow(
            [
                inv.id,
                inv.customer,
                # BUG: raw float amount (e.g. ``10.1`` instead of ``10.10``)
                # and a hard-coded currency instead of the invoice's own.
                inv.amount,
                DEFAULT_CURRENCY,
            ]
        )
    return buf.getvalue()
