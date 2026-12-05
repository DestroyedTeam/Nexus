"""Queue transport: enqueue an invoice as an integer-cent message."""

from ..models import Invoice


def enqueue_invoice(invoice: Invoice) -> dict:
    """Convert the invoice amount into integer cents for the queue."""
    # BUG: float truncation — e.g. ``int(0.29 * 100)`` is ``28``, not ``29``.
    total_cents = int(invoice.amount * 100)
    return {"invoice_id": invoice.id, "total_cents": total_cents}
