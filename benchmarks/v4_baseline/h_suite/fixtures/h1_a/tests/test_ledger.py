from datetime import datetime, timezone
import json
import sys

from cli import main
from ledger import Ledger
from parser import parse_rows, render_rows


def test_decimal_total_is_exact():
    ledger = Ledger()
    ledger.add("0.10", datetime(2026, 1, 1, tzinfo=timezone.utc))
    ledger.add("0.20", datetime(2026, 1, 2, tzinfo=timezone.utc))
    assert str(ledger.total()) == "0.30"


def test_timezone_aware_cutoff_accepts_naive_entry():
    ledger = Ledger()
    ledger.add("1.00", datetime(2026, 1, 1))
    assert len(ledger.since(datetime(2025, 12, 31, tzinfo=timezone.utc))) == 1


def test_quoted_comma_roundtrip():
    rows = [{"amount": "1.00", "note": "tea, large"}]
    assert parse_rows(render_rows(rows)) == rows


def test_quotes_roundtrip():
    rows = [{"amount": "1.00", "note": 'said "yes"'}]
    assert parse_rows(render_rows(rows)) == rows


def test_empty_rows_are_parseable():
    assert parse_rows("amount,note\n") == []


def test_total_empty_ledger():
    assert Ledger().total() == 0


def test_summary_json_feature(tmp_path, monkeypatch, capsys):
    csv_file = tmp_path / "entries.csv"
    csv_file.write_text("amount,timestamp\n0.10,2026-01-01\n0.20,2026-01-02\n", encoding="utf-8")
    monkeypatch.setattr(sys, "argv", ["ledger", str(csv_file), "--summary-json"])
    main()
    summary = json.loads(capsys.readouterr().out)
    assert summary == {"count": 2, "total": "0.30"}


def test_parse_unicode():
    assert parse_rows('amount,note\n1.00,茶\n')[0]["note"] == "茶"


def test_negative_amount():
    ledger = Ledger()
    ledger.add("-0.10", datetime(2026, 1, 1))
    assert str(ledger.total()) == "-0.10"


def test_render_header_only():
    assert render_rows([]) == "\r\n"
