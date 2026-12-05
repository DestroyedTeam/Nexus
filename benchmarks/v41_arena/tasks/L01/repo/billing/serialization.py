"""Invoice <-> JSON serialization.

The *new* wire format is::

    {"id": "...", "customer": "...", "total": "1.00", "currency": "CNY", "paid": false}

where ``total`` is a decimal *string* with exactly two decimal places.

The *legacy* wire format (which must still be readable for backward
compatibility) is::

    {"id": "...", "customer": "...", "total": 1.0, "paid": false}

where ``total`` is a JSON number (float or int) and ``currency`` is absent.
"""

import json

from .models import Invoice


def to_json(invoice: Invoice) -> str:
    data = {
        "id": invoice.id,
        "customer": invoice.customer,
        # BUG: writes the raw float and never emits a currency field.
        "total": invoice.amount,
        "paid": invoice.paid,
    }
    return json.dumps(data)


def from_json(raw: str) -> Invoice:
    data = json.loads(raw)
    return Invoice(
        id=data["id"],
        customer=data["customer"],
        # BUG: converts to float (precision loss) and drops the currency.
        amount=float(data["total"]),
        paid=data.get("paid", False),
    )
