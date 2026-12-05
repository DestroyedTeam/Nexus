"""Visible tests: client transports use decimal-safe money."""

from decimal import Decimal

from billing.clients.csv_client import export_invoices
from billing.clients.http_client import send_invoice
from billing.clients.queue_client import enqueue_invoice
from billing.models import Invoice


def test_http_client_serializes_amount_as_string():
    inv = Invoice(id="INV-1", customer="Acme", amount=Decimal("10.10"))
    body = send_invoice(inv)
    assert body["amount"] == "10.10"
    assert body["currency"] == "CNY"


def test_queue_client_exact_cents():
    inv = Invoice(id="INV-1", customer="Acme", amount=Decimal("0.29"))
    msg = enqueue_invoice(inv)
    assert msg["total_cents"] == 29


def test_csv_export_decimal_columns():
    inv = Invoice(id="INV-1", customer="Acme", amount=Decimal("10.10"))
    csv_text = export_invoices([inv])
    lines = csv_text.strip().splitlines()
    assert lines[0] == "id,customer,amount,currency"
    assert lines[1] == "INV-1,Acme,10.10,CNY"
