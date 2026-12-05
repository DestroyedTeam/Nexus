"""Monetary parsing and currency minor-unit helpers (BUGGY baseline)."""

CURRENCY_DECIMALS = {
    "USD": 2,
    "CNY": 2,
    "EUR": 2,
    "JPY": 0,
    "BHD": 3,
}


def minor_unit_exponent(currency: str) -> int:
    # BUG: always returns 2 regardless of currency
    return 2


def parse_amount(value: str | int | float, currency: str = "USD"):
    # BUG: converts via binary float, introducing representation drift
    return round(float(value), minor_unit_exponent(currency))


def format_amount(amount, currency: str = "USD") -> str:
    exp = minor_unit_exponent(currency)
    return f"{float(amount):.{exp}f}"
