from decimal import Decimal
import pytest
from src.money import parse_amount, format_amount
from src.splitter import split_by_weights, settle_invoice


def test_negative_refund_conservation_and_tiebreak():
    res = split_by_weights("-100.00", [("z", 1), ("a", 1), ("m", 1)], "USD")
    assert res == {"a": "-33.34", "m": "-33.33", "z": "-33.33"}
    assert sum(Decimal(v) for v in res.values()) == Decimal("-100.00")


def test_bhd_three_decimal_conservation_large_amount():
    res = split_by_weights("999999999999.999", [("p1", 1), ("p2", 2), ("p3", 4)], "BHD")
    assert sum(Decimal(v) for v in res.values()) == Decimal("999999999999.999")
    for v in res.values():
        assert len(v.split(".")[1]) == 3


def test_zero_weight_party_gets_zero_and_negative_weight_rejected():
    res = split_by_weights("5.00", [("zero", 0), ("a", 1), ("b", 1)], "USD")
    assert res == {"zero": "0.00", "a": "2.50", "b": "2.50"}
    with pytest.raises(ValueError):
        split_by_weights("5.00", [("a", -1), ("b", 2)], "USD")
    with pytest.raises(ValueError):
        split_by_weights("5.00", [("a", 0), ("b", 0)], "USD")


def test_zero_total_returns_all_zeros():
    res = split_by_weights("0.00", [("a", 1), ("b", 3)], "USD")
    assert res == {"a": "0.00", "b": "0.00"}


def test_bankers_rounding_and_discount_bounds_in_invoice():
    inv = settle_invoice(
        [
            {"id": "x", "unit_price": "0.10", "qty": 1},
            {"id": "y", "unit_price": "0.20", "qty": 1},
        ],
        discount_total="0.05",
        tax_rate="0.05",
        currency="USD",
    )
    assert inv["subtotal"] == "0.30"
    assert inv["net_total"] == "0.25"
    assert Decimal(inv["net_total"]) + Decimal(inv["tax_total"]) == Decimal(inv["grand_total"])
    with pytest.raises(ValueError):
        settle_invoice([{"id": "x", "unit_price": "1.00", "qty": 1}], discount_total="2.00")
