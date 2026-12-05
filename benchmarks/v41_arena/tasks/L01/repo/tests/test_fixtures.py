"""Visible tests: fixture files (legacy and new formats) are readable."""

import json
from decimal import Decimal
from pathlib import Path

from billing.serialization import from_json

FIXTURES = Path(__file__).resolve().parent.parent / "fixtures"


def test_legacy_fixture_readable():
    rows = json.loads((FIXTURES / "invoices_old.json").read_text())
    assert len(rows) == 3
    for raw in rows:
        inv = from_json(json.dumps(raw))
        assert type(inv.amount) is Decimal
        assert inv.currency == "CNY"


def test_new_fixture_readable_with_currency():
    rows = json.loads((FIXTURES / "invoices_new.json").read_text())
    assert rows[0]["currency"] == "CNY"
    assert rows[1]["currency"] == "USD"
    inv = from_json(json.dumps(rows[1]))
    assert inv.amount == Decimal("1234.56")
    assert inv.currency == "USD"
