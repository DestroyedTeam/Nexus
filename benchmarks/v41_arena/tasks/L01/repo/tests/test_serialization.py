"""Visible tests: JSON serialization contract (new format + legacy format)."""

import json
from decimal import Decimal

from billing.models import Invoice
from billing.serialization import from_json, to_json


def test_to_json_writes_decimal_string_total():
    inv = Invoice(id="INV-1", customer="Acme", amount=Decimal("1.00"))
    data = json.loads(to_json(inv))
    assert data["total"] == "1.00"
    assert isinstance(data["total"], str)


def test_to_json_writes_currency():
    inv = Invoice(id="INV-1", customer="Acme", amount=Decimal("1.00"))
    data = json.loads(to_json(inv))
    assert data["currency"] == "CNY"


def test_from_json_legacy_float_total():
    raw = '{"id": "INV-1", "customer": "Acme", "total": 1.0, "paid": false}'
    inv = from_json(raw)
    assert type(inv.amount) is Decimal
    assert inv.amount == Decimal("1.0")
    assert inv.currency == "CNY"


def test_from_json_legacy_int_total():
    raw = '{"id": "INV-2", "customer": "Globex", "total": 250, "paid": true}'
    inv = from_json(raw)
    assert inv.amount == Decimal("250")
    assert inv.paid is True


def test_round_trip_new_format():
    inv = Invoice(id="INV-9", customer="Acme", amount=Decimal("12.34"), currency="CNY")
    back = from_json(to_json(inv))
    assert back.amount == Decimal("12.34")
    assert back.currency == "CNY"
    assert back.id == "INV-9"
