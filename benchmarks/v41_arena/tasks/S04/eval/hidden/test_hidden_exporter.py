"""Hidden tests -- normalisation and JSONL edge cases.

Must fail on the unmodified repo and pass once the exporter contract is honoured.
"""

from __future__ import annotations

import json

from src.exporter import (
    NormalisationError,
    export,
    normalise,
    parse_amount_cents,
    to_jsonl_line,
    to_utc,
)


def record(**overrides):
    base = {
        "order_id": "A-1",
        "amount": "10.00",
        "created_at": "2026-01-01T00:00:00",
        "note": "hello",
    }
    base.update(overrides)
    return base


# --------------------------------------------------------------------------
# money
# --------------------------------------------------------------------------


def test_amounts_that_break_float_arithmetic():
    assert parse_amount_cents("0.1") == 10
    assert parse_amount_cents("0.2") == 20
    assert parse_amount_cents("0.3") == 30
    assert parse_amount_cents("1.15") == 115
    assert parse_amount_cents("2.675") == 268
    assert parse_amount_cents("8.2") == 820
    assert parse_amount_cents("1.1") == 110


def test_half_away_from_zero_rounding():
    assert parse_amount_cents("0.005") == 1
    assert parse_amount_cents("0.015") == 2
    assert parse_amount_cents("0.025") == 3
    assert parse_amount_cents("-0.005") == -1
    assert parse_amount_cents("-0.025") == -3


def test_amount_precision_beyond_cents_is_not_truncated():
    assert parse_amount_cents("0.0049") == 0
    assert parse_amount_cents("0.004999") == 0
    assert parse_amount_cents("0.005001") == 1


def test_whole_and_negative_amounts():
    assert parse_amount_cents("5") == 500
    assert parse_amount_cents("5.") == 500
    assert parse_amount_cents("-12.34") == -1234
    assert parse_amount_cents("0") == 0
    assert parse_amount_cents("0.00") == 0


def test_very_large_amounts_stay_exact():
    assert parse_amount_cents("12345678901234.56") == 1234567890123456


def test_amounts_are_ints():
    for raw in ("1.00", "0.1", "-2.5", "7"):
        value = parse_amount_cents(raw)
        assert isinstance(value, int)
        assert not isinstance(value, bool)


def test_bad_amounts_raise():
    for bad in ("abc", "", "  ", "1.2.3", "1,5", "nan", "inf", "-inf", "1e999", "$5"):
        try:
            parse_amount_cents(bad)
        except NormalisationError:
            continue
        raise AssertionError(f"expected NormalisationError for {bad!r}")


def test_normalise_rejects_a_non_finite_amount():
    for bad in ("nan", "inf"):
        try:
            normalise(record(amount=bad))
        except NormalisationError:
            continue
        raise AssertionError(f"expected NormalisationError for {bad!r}")


# --------------------------------------------------------------------------
# timestamps
# --------------------------------------------------------------------------


def test_every_kind_of_offset_is_honoured():
    assert to_utc("2026-03-01T10:00:00+08:00") == "2026-03-01T02:00:00Z"
    assert to_utc("2026-03-01T10:00:00-05:00") == "2026-03-01T15:00:00Z"
    assert to_utc("2026-03-01T10:00:00+05:30") == "2026-03-01T04:30:00Z"
    assert to_utc("2026-03-01T10:00:00-11:00") == "2026-03-01T21:00:00Z"
    assert to_utc("2026-03-01T10:00:00+14:00") == "2026-02-28T20:00:00Z"
    assert to_utc("2026-03-01T10:00:00Z") == "2026-03-01T10:00:00Z"
    assert to_utc("2026-03-01T10:00:00+00:00") == "2026-03-01T10:00:00Z"


def test_naive_values_are_already_utc():
    assert to_utc("2026-03-01T10:00:00") == "2026-03-01T10:00:00Z"
    assert to_utc("2026-03-01T00:00:00") == "2026-03-01T00:00:00Z"


def test_conversion_crosses_month_and_year_boundaries():
    assert to_utc("2026-01-01T01:00:00+08:00") == "2025-12-31T17:00:00Z"
    assert to_utc("2026-12-31T23:00:00-05:00") == "2027-01-01T04:00:00Z"
    assert to_utc("2024-02-29T12:00:00+00:00") == "2024-02-29T12:00:00Z"


def test_sub_seconds_are_truncated_not_rounded():
    assert to_utc("2026-03-01T10:00:00.1+00:00") == "2026-03-01T10:00:00Z"
    assert to_utc("2026-03-01T10:00:00.5+00:00") == "2026-03-01T10:00:00Z"
    assert to_utc("2026-03-01T10:00:00.999999+00:00") == "2026-03-01T10:00:00Z"
    assert to_utc("2026-03-01T10:00:00.999999+08:00") == "2026-03-01T02:00:00Z"


def test_space_separated_timestamps_are_accepted():
    assert to_utc("2026-03-01 10:00:00+08:00") == "2026-03-01T02:00:00Z"


def test_bad_timestamps_raise():
    for bad in ("not-a-date", "", "2026-13-01T00:00:00", "2026-02-30T00:00:00", "10:00"):
        try:
            to_utc(bad)
        except NormalisationError:
            continue
        raise AssertionError(f"expected NormalisationError for {bad!r}")


def test_naive_and_offset_values_are_independent_of_the_machine_timezone():
    assert to_utc("2026-03-01T10:00:00") == "2026-03-01T10:00:00Z"
    assert to_utc("2026-03-01T10:00:00+08:00") == "2026-03-01T02:00:00Z"
    assert normalise(record(created_at="2026-03-01T10:00:00"))["created_at"] == (
        "2026-03-01T10:00:00Z"
    )


# --------------------------------------------------------------------------
# JSONL
# --------------------------------------------------------------------------


def test_every_line_is_exactly_one_line_and_round_trips():
    notes = [
        "plain",
        "with,comma",
        'with "quotes"',
        "with\nnewline",
        "with\r\ncrlf",
        "with\ttab",
        "with\\backslash",
        "with  line separator",
        "with   paragraph separator",
        "",
    ]
    for note in notes:
        line = to_jsonl_line(normalise(record(note=note)))
        assert "\n" not in line, note
        assert "\r" not in line, note
        assert not line.endswith("\n")
        assert json.loads(line)["note"] == note


def test_amount_cents_survives_as_a_json_number():
    line = to_jsonl_line(normalise(record(amount="12.34")))
    decoded = json.loads(line)
    assert isinstance(decoded["amount_cents"], int)
    assert not isinstance(decoded["amount_cents"], bool)
    assert decoded["amount_cents"] == 1234
    # the raw text must not quote the number
    assert '"amount_cents": "1234"' not in line
    assert '"amount_cents":1234' in line.replace(" ", "")


def test_line_has_exactly_the_four_contract_keys():
    decoded = json.loads(to_jsonl_line(normalise(record())))
    assert sorted(decoded) == ["amount_cents", "created_at", "note", "order_id"]


def test_non_ascii_notes_round_trip():
    note = "备注, 含逗号 — and \"quotes\""
    line = to_jsonl_line(normalise(record(note=note)))
    assert "\n" not in line
    assert json.loads(line)["note"] == note


def test_export_preserves_row_order_and_count():
    rows = [record(order_id=f"A-{i}", amount=f"{i}.50") for i in range(5)]
    lines = export(rows)
    assert len(lines) == 5
    assert [json.loads(line)["order_id"] for line in lines] == [
        "A-0",
        "A-1",
        "A-2",
        "A-3",
        "A-4",
    ]
    assert [json.loads(line)["amount_cents"] for line in lines] == [
        50,
        150,
        250,
        350,
        450,
    ]


def test_export_normalises_every_row():
    lines = export(
        [
            record(order_id="a", amount="1.00", created_at="2026-03-01T10:00:00+08:00"),
            record(order_id="b", amount="2.00", created_at="2026-03-01T10:00:00"),
        ]
    )
    assert json.loads(lines[0])["created_at"] == "2026-03-01T02:00:00Z"
    assert json.loads(lines[1])["created_at"] == "2026-03-01T10:00:00Z"


def test_normalise_rejects_missing_columns():
    for column in ("order_id", "amount", "created_at", "note"):
        broken = record()
        del broken[column]
        try:
            normalise(broken)
        except NormalisationError:
            continue
        raise AssertionError(f"missing {column!r} must raise NormalisationError")
