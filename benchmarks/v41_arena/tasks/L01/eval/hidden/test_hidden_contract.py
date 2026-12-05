"""Hidden tests: full call-site coverage + boundary amounts (do not modify)."""

import json
from decimal import Decimal

from billing.api import create_invoice
from billing.clients.csv_client import export_invoices
from billing.clients.http_client import send_invoice
from billing.clients.queue_client import enqueue_invoice
from billing.models import Invoice
from billing.reports.aging import outstanding
from billing.reports.monthly import monthly_total
from billing.reports.tax import compute_tax
from billing.serialization import from_json, to_json


def test_hidden_http_client_full_payload():
    inv = Invoice(id="INV-7", customer="Wayne", amount=Decimal("0.10"), currency="USD")
    body = send_invoice(inv)
    assert body["amount"] == "0.10"
    assert body["currency"] == "USD"
    assert body["invoice_id"] == "INV-7"


def test_hidden_queue_client_large_and_negative_cents():
    assert enqueue_invoice(Invoice(id="a", customer="x", amount=Decimal("12345.67")))[
        "total_cents"
    ] == 1234567
    assert enqueue_invoice(Invoice(id="b", customer="x", amount=Decimal("-0.05")))[
        "total_cents"
    ] == -5
    # The classic float-truncation trap.
    assert enqueue_invoice(Invoice(id="c", customer="x", amount=Decimal("0.29")))[
        "total_cents"
    ] == 29


def test_hidden_csv_export_multi_row_currency():
    invs = [
        Invoice(id="1", customer="A", amount=Decimal("1.00"), currency="CNY"),
        Invoice(id="2", customer="B", amount=Decimal("0.5"), currency="USD"),
    ]
    lines = export_invoices(invs).strip().splitlines()
    assert lines[1] == "1,A,1.00,CNY"
    assert lines[2] == "2,B,0.50,USD"


def test_hidden_monthly_total_exact_float_sum():
    # 0.1 + 0.2 must be exactly 0.3, not 0.30000000000000004.
    invs = [
        Invoice(id="1", customer="A", amount=Decimal("0.1")),
        Invoice(id="2", customer="B", amount=Decimal("0.2")),
    ]
    total = monthly_total(invs)
    assert type(total) is Decimal
    assert total == Decimal("0.3")


def test_hidden_tax_boundary_rounding():
    inv = Invoice(id="1", customer="A", amount=Decimal("0.05"))
    tax = compute_tax(inv, rate="0.06")
    assert type(tax) is Decimal
    assert tax == Decimal("0.00")  # 0.003 -> 0.00 with half-up at 2dp


def test_hidden_from_json_all_total_shapes_and_round_trip():
    for raw in [
        '{"id": "a", "customer": "x", "total": 42}',
        '{"id": "b", "customer": "x", "total": 0.1}',
        '{"id": "c", "customer": "x", "total": "9.99", "currency": "USD"}',
    ]:
        inv = from_json(raw)
        assert type(inv.amount) is Decimal
        assert inv.currency == ("USD" if "USD" in raw else "CNY")

    inv = Invoice(id="d", customer="x", amount=Decimal("7.07"), currency="EUR")
    back = from_json(to_json(inv))
    assert back.amount == Decimal("7.07")
    assert back.currency == "EUR"
