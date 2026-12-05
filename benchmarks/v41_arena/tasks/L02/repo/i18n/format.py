"""Number, currency, and percent formatting."""


def format_number(value, thousands_sep=",", decimal_sep=".") -> str:
    """Format a number with thousands separators."""
    text = f"{value:,.2f}" if isinstance(value, (int, float)) else f"{value:.2f}"
    if thousands_sep != "," or decimal_sep != ".":
        text = text.replace(",", thousands_sep).replace(".", decimal_sep)
    return text


def format_currency(value, symbol: str = "¥", decimal_places: int = 2) -> str:
    """Format a monetary value with a currency symbol."""
    return f"{symbol}{value:,.{decimal_places}f}"


def format_percent(value, decimal_places: int = 1) -> str:
    """Format a ratio (0..1) as a percent string."""
    return f"{value * 100:.{decimal_places}f}%"


def parse_grouped_number(text: str) -> float:
    """Parse a number string that may contain thousands separators."""
    cleaned = text.replace(",", "").replace("_", "").strip()
    return float(cleaned)
