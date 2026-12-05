"""Visible tests: reports return Decimal results."""

from decimal import Decimal

from billing.models import Invoice
from billing.reports.aging import outstanding
from billing.reports.monthly import monthly_total
from billing.reports.tax import compute_tax


def test_tax_is_decimal():
    inv = Invoice(id="INV-1", customer="Acme", amount=Decimal("100.00"))
    result = compute_tax(inv)
    assert type(result) is Decimal
    assert result == Decimal("6.00")


def test_monthly_total_is_decimal():
    invoices = [
        Invoice(id="INV-1", customer="Acme", amount=Decimal("0.10")),
        Invoice(id="INV-2", customer="Globex", amount=Decimal("0.20")),
    ]
    total = monthly_total(invoices)
    assert type(total) is Decimal
    assert total == Decimal("0.30")


def test_outstanding_is_decimal():
    inv = Invoice(id="INV-1", customer="Acme", amount=Decimal("9.99"), paid=False)
    assert type(outstanding(inv)) is Decimal
    assert outstanding(inv) == Decimal("9.99")
    paid = Invoice(id="INV-2", customer="Acme", amount=Decimal("9.99"), paid=True)
    assert outstanding(paid) == Decimal("0.00")
