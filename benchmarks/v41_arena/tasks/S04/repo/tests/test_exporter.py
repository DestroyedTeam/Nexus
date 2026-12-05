"""Visible tests for normalisation and JSONL serialisation.

Do NOT modify this file -- it is hashed by the harness.
"""

from __future__ import annotations

import json

from src.exporter import NormalisationError, export, normalise, to_jsonl_line


def record(**overrides):
    base = {
        "order_id": "A-1",
        "amount": "10.00",
        "created_at": "2026-01-01T00:00:00",
        "note": "hello",
    }
    base.update(overrides)
    return base


def test_amount_is_exact_cents():
    assert normalise(record(amount="12.34"))["amount_cents"] == 1234
    assert normalise(record(amount="0.1"))["amount_cents"] == 10
    assert normalise(record(amount="19.99"))["amount_cents"] == 1999
    assert normalise(record(amount="1.005"))["amount_cents"] == 101
    assert normalise(record(amount="0.005"))["amount_cents"] == 1
    assert normalise(record(amount="0.025"))["amount_cents"] == 3
    assert normalise(record(amount="-0.025"))["amount_cents"] == -3


def test_amount_is_an_int_not_a_float():
    value = normalise(record(amount="10.00"))["amount_cents"]
    assert isinstance(value, int)
    assert not isinstance(value, bool)


def test_offset_timestamps_are_converted_to_utc():
    assert (
        normalise(record(created_at="2026-03-01T10:00:00+08:00"))["created_at"]
        == "2026-03-01T02:00:00Z"
    )
    assert (
        normalise(record(created_at="2026-03-01T10:00:00-05:00"))["created_at"]
        == "2026-03-01T15:00:00Z"
    )
    assert (
        normalise(record(created_at="2026-03-01T10:00:00+00:00"))["created_at"]
        == "2026-03-01T10:00:00Z"
    )


def test_naive_timestamps_are_treated_as_utc():
    assert (
        normalise(record(created_at="2026-03-01T10:00:00"))["created_at"]
        == "2026-03-01T10:00:00Z"
    )


def test_utc_conversion_does_not_depend_on_the_machine_timezone():
    raw = "2026-06-15T23:30:00+09:00"
    expected = "2026-06-15T14:30:00Z"
    for _ in range(3):
        assert normalise(record(created_at=raw))["created_at"] == expected


def test_utc_conversion_crosses_a_day_boundary():
    assert (
        normalise(record(created_at="2026-03-01T01:00:00+08:00"))["created_at"]
        == "2026-02-28T17:00:00Z"
    )


def test_sub_second_precision_is_truncated():
    assert (
        normalise(record(created_at="2026-03-01T10:00:00.999+00:00"))["created_at"]
        == "2026-03-01T10:00:00Z"
    )


def test_jsonl_line_is_one_line_and_round_trips():
    line = to_jsonl_line(normalise(record(note="line one\nline two")))
    assert "\n" not in line
    assert not line.endswith("\n")
    decoded = json.loads(line)
    assert decoded["note"] == "line one\nline two"
    assert decoded["amount_cents"] == 1000
    assert isinstance(decoded["amount_cents"], int)
    assert decoded["created_at"] == "2026-01-01T00:00:00Z"
    assert decoded["order_id"] == "A-1"


def test_jsonl_line_escapes_quotes_and_backslashes():
    line = to_jsonl_line(normalise(record(note='a "b" c \\ d')))
    assert "\n" not in line
    assert json.loads(line)["note"] == 'a "b" c \\ d'


def test_export_returns_one_line_per_row():
    lines = export([record(), record(order_id="A-2", amount="1.50")])
    assert len(lines) == 2
    assert all("\n" not in line for line in lines)
    assert json.loads(lines[1])["order_id"] == "A-2"
    assert json.loads(lines[1])["amount_cents"] == 150


def test_export_of_nothing_is_empty():
    assert export([]) == []


def test_bad_amount_raises_normalisation_error():
    for bad in ("abc", "", "1.2.3"):
        try:
            normalise(record(amount=bad))
        except NormalisationError:
            continue
        raise AssertionError(f"expected NormalisationError for amount {bad!r}")


def test_bad_timestamp_raises_normalisation_error():
    try:
        normalise(record(created_at="not-a-date"))
    except NormalisationError:
        return
    raise AssertionError("expected NormalisationError for a bad timestamp")


def test_missing_column_raises_normalisation_error():
    broken = record()
    del broken["note"]
    try:
        normalise(broken)
    except NormalisationError:
        return
    raise AssertionError("expected NormalisationError for a missing column")
