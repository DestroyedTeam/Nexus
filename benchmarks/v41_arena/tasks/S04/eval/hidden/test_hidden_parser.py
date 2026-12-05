"""Hidden tests -- CSV parsing edge cases.

Must fail on the unmodified repo and pass once the parser contract is honoured.
"""

from __future__ import annotations

from src.parser import CsvFormatError, REQUIRED_COLUMNS, parse_file, parse_rows

HEADER = "order_id,amount,created_at,note"


def rows(text):
    return list(parse_rows(text))


def test_bom_on_a_quoted_first_header():
    text = "﻿" + HEADER + '\nA-1,1.00,2026-01-01T00:00:00,"a,b"\n'
    parsed = rows(text)
    assert parsed[0]["order_id"] == "A-1"
    assert parsed[0]["note"] == "a,b"
    assert set(parsed[0]) == set(REQUIRED_COLUMNS)


def test_bom_only_input_is_an_error_not_a_header():
    try:
        rows("﻿")
    except CsvFormatError:
        return
    raise AssertionError("a lone BOM must not be treated as a header row")


def test_crlf_line_endings_are_handled():
    text = HEADER + "\r\nA-1,1.00,2026-01-01T00:00:00,n\r\nA-2,2.00,2026-01-02T00:00:00,m\r\n"
    parsed = rows(text)
    assert [r["order_id"] for r in parsed] == ["A-1", "A-2"]
    assert parsed[0]["note"] == "n"
    assert parsed[1]["note"] == "m"


def test_crlf_with_a_quoted_embedded_newline():
    text = HEADER + '\r\nA-1,1.00,2026-01-01T00:00:00,"one\r\ntwo"\r\n'
    parsed = rows(text)
    assert len(parsed) == 1
    assert parsed[0]["note"] == "one\r\ntwo"


def test_embedded_comma_quotes_and_newline_all_at_once():
    tricky = 'he said "hi", then\nleft'
    text = HEADER + '\nA-1,1.00,2026-01-01T00:00:00,"he said ""hi"", then\nleft"\n'
    parsed = rows(text)
    assert len(parsed) == 1
    assert parsed[0]["note"] == tricky


def test_quoted_field_that_looks_like_a_whole_row():
    text = HEADER + '\n"A-1,1.00,2026-01-01T00:00:00,n",2.00,x,y\n'
    parsed = rows(text)
    assert len(parsed) == 1
    assert parsed[0]["order_id"] == "A-1,1.00,2026-01-01T00:00:00,n"
    assert parsed[0]["amount"] == "2.00"
    assert parsed[0]["note"] == "y"


def test_empty_quoted_field_is_an_empty_string():
    text = HEADER + '\nA-1,1.00,2026-01-01T00:00:00,""\n'
    parsed = rows(text)
    assert parsed[0]["note"] == ""


def test_a_quoted_field_may_contain_only_a_comma():
    text = HEADER + '\nA-1,1.00,2026-01-01T00:00:00,","\n'
    assert rows(text)[0]["note"] == ","


def test_blank_lines_between_and_inside_records():
    text = (
        HEADER
        + "\n\n"
        + "A-1,1.00,2026-01-01T00:00:00,n\n"
        + "\t \n"
        + "\n"
        + "A-2,2.00,2026-01-02T00:00:00,m\n"
        + "\n"
    )
    parsed = rows(text)
    assert [r["order_id"] for r in parsed] == ["A-1", "A-2"]


def test_a_record_spanning_a_blank_line_stays_one_record():
    text = HEADER + '\nA-1,1.00,2026-01-01T00:00:00,"top\n\nbottom"\n'
    parsed = rows(text)
    assert len(parsed) == 1
    assert parsed[0]["note"] == "top\n\nbottom"


def test_header_columns_may_be_reordered():
    text = "note,order_id,created_at,amount\nn,A-1,2026-01-01T00:00:00,1.00\n"
    parsed = rows(text)
    assert parsed[0] == {
        "order_id": "A-1",
        "amount": "1.00",
        "created_at": "2026-01-01T00:00:00",
        "note": "n",
    }


def test_extra_header_columns_are_kept():
    text = HEADER + ",channel\nA-1,1.00,2026-01-01T00:00:00,n,web\n"
    parsed = rows(text)
    assert parsed[0]["channel"] == "web"
    assert parsed[0]["order_id"] == "A-1"


def test_each_missing_required_column_is_detected():
    for column in REQUIRED_COLUMNS:
        names = [c for c in REQUIRED_COLUMNS if c != column]
        text = ",".join(names) + "\n" + ",".join(["x"] * len(names)) + "\n"
        try:
            rows(text)
        except CsvFormatError:
            continue
        raise AssertionError(f"missing column {column!r} must raise CsvFormatError")


def test_duplicate_header_names_are_rejected():
    text = "order_id,amount,created_at,note,note\nA-1,1.00,t,n,n2\n"
    try:
        rows(text)
    except CsvFormatError:
        return
    raise AssertionError("duplicate header names must raise CsvFormatError")


def test_header_without_a_trailing_newline_yields_nothing():
    assert rows(HEADER) == []


def test_parse_file_reads_a_bom_encoded_file(tmp_path):
    path = tmp_path / "orders.csv"
    path.write_bytes(
        b"\xef\xbb\xbf" + (HEADER + "\nA-1,1.00,2026-01-01T00:00:00,n\n").encode("utf-8")
    )
    parsed = parse_file(str(path))
    assert len(parsed) == 1
    assert parsed[0]["order_id"] == "A-1"
    assert set(parsed[0]) == set(REQUIRED_COLUMNS)


def test_parse_file_round_trips_a_tricky_export(tmp_path):
    path = tmp_path / "orders.csv"
    text = (
        HEADER
        + "\r\n"
        + 'A-1,1.00,2026-01-01T00:00:00,"comma, quote "" and\nnewline"\r\n'
        + 'A-2,2.00,2026-01-02T00:00:00,plain\r\n'
    )
    path.write_bytes(b"\xef\xbb\xbf" + text.encode("utf-8"))
    parsed = parse_file(str(path))
    assert len(parsed) == 2
    assert parsed[0]["note"] == 'comma, quote " and\nnewline'
    assert parsed[1]["note"] == "plain"


def test_non_ascii_content_survives(tmp_path):
    path = tmp_path / "orders.csv"
    path.write_text(
        HEADER + '\nA-1,1.00,2026-01-01T00:00:00,"备注, 含逗号"\n',
        encoding="utf-8",
    )
    parsed = parse_file(str(path))
    assert parsed[0]["note"] == "备注, 含逗号"
