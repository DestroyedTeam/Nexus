"""Visible tests for the CSV parser.

Do NOT modify this file -- it is hashed by the harness.
"""

from __future__ import annotations

from src.parser import CsvFormatError, parse_rows

HEADER = "order_id,amount,created_at,note"


def rows(text):
    return list(parse_rows(text))


def test_plain_rows_are_parsed():
    text = HEADER + "\nA-1,10.00,2026-01-01T00:00:00,hello\n"
    assert rows(text) == [
        {
            "order_id": "A-1",
            "amount": "10.00",
            "created_at": "2026-01-01T00:00:00",
            "note": "hello",
        }
    ]


def test_utf8_bom_is_stripped():
    text = "﻿" + HEADER + "\nA-1,1.00,2026-01-01T00:00:00,n\n"
    parsed = rows(text)
    assert parsed[0]["order_id"] == "A-1"
    assert "order_id" in parsed[0]


def test_quoted_field_with_embedded_comma():
    text = HEADER + '\nA-1,10.00,2026-01-01T00:00:00,"gift, wrapped"\n'
    parsed = rows(text)
    assert len(parsed) == 1
    assert parsed[0]["note"] == "gift, wrapped"
    assert parsed[0]["order_id"] == "A-1"


def test_quoted_field_with_doubled_quotes():
    text = HEADER + '\nA-1,10.00,2026-01-01T00:00:00,"say ""hi"""\n'
    assert rows(text)[0]["note"] == 'say "hi"'


def test_quoted_field_with_embedded_newline_stays_one_record():
    text = HEADER + '\nA-1,10.00,2026-01-01T00:00:00,"line one\nline two"\n'
    parsed = rows(text)
    assert len(parsed) == 1
    assert parsed[0]["note"] == "line one\nline two"


def test_blank_lines_are_skipped():
    text = HEADER + "\n\nA-1,1.00,2026-01-01T00:00:00,n\n   \n\n"
    parsed = rows(text)
    assert len(parsed) == 1
    assert parsed[0]["order_id"] == "A-1"


def test_header_is_case_insensitive_and_stripped():
    text = " Order_ID , AMOUNT ,Created_At,Note\nA-1,1.00,2026-01-01T00:00:00,n\n"
    parsed = rows(text)
    assert parsed[0] == {
        "order_id": "A-1",
        "amount": "1.00",
        "created_at": "2026-01-01T00:00:00",
        "note": "n",
    }


def test_short_rows_are_padded_and_long_rows_truncated():
    text = HEADER + "\nA-1,1.00\nA-2,2.00,2026-01-01T00:00:00,n,extra,more\n"
    parsed = rows(text)
    assert parsed[0] == {
        "order_id": "A-1",
        "amount": "1.00",
        "created_at": "",
        "note": "",
    }
    assert parsed[1] == {
        "order_id": "A-2",
        "amount": "2.00",
        "created_at": "2026-01-01T00:00:00",
        "note": "n",
    }


def test_header_only_yields_nothing():
    assert rows(HEADER + "\n") == []


def test_missing_required_column_raises():
    text = "order_id,amount,note\nA-1,1.00,n\n"
    try:
        rows(text)
    except CsvFormatError:
        return
    raise AssertionError("expected CsvFormatError for a missing column")


def test_empty_input_raises():
    for text in ("", "   \n  \n"):
        try:
            rows(text)
        except CsvFormatError:
            continue
        raise AssertionError("expected CsvFormatError for empty input")
