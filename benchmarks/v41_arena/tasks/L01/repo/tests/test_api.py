"""Visible tests: API facade returns Decimal amounts end-to-end."""

from decimal import Decimal

from billing.api import create_invoice, publish


def test_create_invoice_amount_is_decimal():
    inv = create_invoice("INV-1", "Acme", "10.10")
    assert type(inv.amount) is Decimal
    assert inv.amount == Decimal("10.10")


def test_publish_returns_new_format_json():
    inv = create_invoice("INV-1", "Acme", "10.10")
    raw = publish(inv)
    assert '"currency"' in raw
    assert '"10.10"' in raw
