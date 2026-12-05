from decimal import Decimal
import pytest
from src.money import minor_unit_exponent, parse_amount, format_amount
from src.splitter import split_by_weights, settle_invoice


def test_currency_minor_units():
    assert minor_unit_exponent("USD") == 2
    assert minor_unit_exponent("JPY") == 0
    assert minor_unit_exponent("BHD") == 3
    assert format_amount(parse_amount("1234", "JPY"), "JPY") == "1234"
    assert format_amount(parse_amount("1.234", "BHD"), "BHD") == "1.234"


def test_equal_three_way_split_conserves_total_with_tie_break():
    res = split_by_weights("100.00", [("charlie", 1), ("alice", 1), ("bob", 1)], "USD")
    assert res == {"alice": "33.34", "bob": "33.33", "charlie": "33.33"}
    assert sum(Decimal(v) for v in res.values()) == Decimal("100.00")


def test_largest_remainder_priority():
    # 10.00 across weights 1, 2, 3 -> exact 1.666..., 3.333..., 5.000
    # remainders: a=0.666..., b=0.333..., c=0 -> a gets extra cent
    res = split_by_weights("10.00", [("b", 2), ("a", 1), ("c", 3)], "USD")
    assert res == {"a": "1.67", "b": "3.33", "c": "5.00"}
    assert sum(Decimal(v) for v in res.values()) == Decimal("10.00")


def test_jpy_zero_decimal_conservation():
    res = split_by_weights("100", [("p2", 1), ("p1", 1), ("p3", 1)], "JPY")
    assert res == {"p1": "34", "p2": "33", "p3": "33"}
    assert sum(Decimal(v) for v in res.values()) == Decimal("100")


def test_settle_invoice_conserves_discount_and_totals():
    inv = settle_invoice(
        [
            {"id": "item-a", "unit_price": "10.00", "qty": 1},
            {"id": "item-b", "unit_price": "10.00", "qty": 1},
            {"id": "item-c", "unit_price": "10.00", "qty": 1},
        ],
        discount_total="1.00",
        tax_rate="0.10",
        currency="USD",
    )
    assert inv["subtotal"] == "30.00"
    assert inv["discount_total"] == "1.00"
    assert inv["net_total"] == "29.00"
    lines = inv["lines"]
    assert sum(Decimal(l["discount"]) for l in lines) == Decimal("1.00")
    assert sum(Decimal(l["net"]) for l in lines) == Decimal("29.00")
    assert sum(Decimal(l["tax"]) for l in lines) == Decimal(inv["tax_total"])
    assert sum(Decimal(l["total"]) for l in lines) == Decimal(inv["grand_total"])
    for l in lines:
        assert Decimal(l["net"]) + Decimal(l["tax"]) == Decimal(l["total"])
