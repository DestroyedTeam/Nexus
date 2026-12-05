"""Public API facade for creating and publishing invoices."""

from .clients.http_client import send_invoice
from .clients.queue_client import enqueue_invoice
from .models import Invoice
from .serialization import to_json


def parse_amount(raw: str) -> float:
    # BUG: returns a float instead of a Decimal.
    return float(raw)


def create_invoice(invoice_id: str, customer: str, amount_raw: str, paid: bool = False) -> Invoice:
    return Invoice(
        id=invoice_id,
        customer=customer,
        amount=parse_amount(amount_raw),
        paid=paid,
    )


def publish(invoice: Invoice) -> str:
    """Publish an invoice: enqueue it, send it, and return its JSON form."""
    enqueue_invoice(invoice)
    send_invoice(invoice)
    return to_json(invoice)
