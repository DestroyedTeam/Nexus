"""Visible tests: domain model contract."""

from decimal import Decimal

from billing.models import Invoice


def test_invoice_amount_is_decimal():
    inv = Invoice(id="INV-1", customer="Acme", amount=Decimal("100.00"))
    assert type(inv.amount) is Decimal
    assert inv.amount == Decimal("100.00")


def test_invoice_amount_no_precision_loss():
    # 0.1 must stay exactly 0.1, not a binary float approximation.
    inv = Invoice(id="INV-2", customer="Acme", amount=Decimal("0.1"))
    assert inv.amount == Decimal("0.1")
    assert repr(inv.amount) == "Decimal('0.1')"


def test_invoice_has_currency_field():
    from dataclasses import fields

    names = {f.name for f in fields(Invoice)}
    assert "currency" in names


def test_invoice_default_currency_is_cny():
    inv = Invoice(id="INV-3", customer="Acme", amount=Decimal("5.00"))
    assert inv.currency == "CNY"


def test_invoice_custom_currency():
    inv = Invoice(id="INV-4", customer="Acme", amount=Decimal("5.00"), currency="USD")
    assert inv.currency == "USD"
