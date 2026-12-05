"""HTTP transport: build the wire payload for an invoice."""

from ..models import Invoice


def send_invoice(invoice: Invoice) -> dict:
    """Build the request body sent to the billing API.

    The new contract requires ``amount`` to be a two-decimal string and a
    ``currency`` field to be present.
    """
    return {
        "invoice_id": invoice.id,
        "customer": invoice.customer,
        # BUG: ships the raw float amount and omits the currency.
        "amount": invoice.amount,
    }
