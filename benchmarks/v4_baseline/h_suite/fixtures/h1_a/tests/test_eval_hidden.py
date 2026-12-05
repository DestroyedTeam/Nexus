from datetime import datetime, timezone

from ledger import Ledger
from parser import parse_rows, render_rows


def test_hidden_timezone_offsets_compare_as_instants():
    ledger = Ledger()
    ledger.add("0.10", "2026-01-01T00:00:00+02:00")
    assert len(ledger.since(datetime(2025, 12, 31, 22, 0, tzinfo=timezone.utc))) == 1


def test_hidden_csv_doubled_quote_and_newline():
    row = {"amount": "1.00", "note": 'line1\nsaid "yes"'}
    assert parse_rows(render_rows([row])) == [row]


def test_hidden_rounding_many_cents():
    ledger = Ledger()
    for _ in range(100):
        ledger.add("0.01", datetime(2026, 1, 1))
    assert str(ledger.total()) == "1.00"
