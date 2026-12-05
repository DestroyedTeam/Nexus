"""Weighted money splitting and invoice settlement (BUGGY baseline)."""

from typing import Dict, List, Sequence, Tuple
from .money import parse_amount, format_amount


def split_by_weights(
    total: str | int | float,
    weights: Sequence[Tuple[str, str | int | float]],
    currency: str = "USD",
) -> Dict[str, str]:
    """Split `total` across `(party_id, weight)` pairs with exact conservation.

    Contract:
    - Weights must be non-empty, all non-negative, and sum to > 0 (else raise ValueError).
    - Uses exact Decimal math and Largest Remainder Method (Hamilton) at the currency's
      minor unit: floor toward zero for each share, distribute remaining minor units by
      largest fractional remainder descending, tie-breaking by `party_id` lexicographically
      ascending.
    - Supports negative totals (refunds) symmetrically so `sum(shares) == total`.
    - Returns `{party_id: formatted_decimal_string}` with exact currency decimal places.
    """
    if not weights:
        raise ValueError("weights must not be empty")
    total_f = float(parse_amount(total, currency))
    w_sum = sum(float(w) for _, w in weights)
    if w_sum <= 0:
        raise ValueError("weight sum must be positive")
    # BUG: naive float rounding breaks conservation (sum != total)
    return {pid: format_amount(round(total_f * float(w) / w_sum, 2), currency) for pid, w in weights}


def settle_invoice(
    items: Sequence[Dict[str, str | int | float]],
    discount_total: str | int | float = "0",
    tax_rate: str | int | float = "0",
    currency: str = "USD",
) -> Dict[str, object]:
    """Settle multi-line invoice with exact discount allocation and per-line tax.

    Each item has `id`, `unit_price`, `qty`.
    - Line subtotal = exact Decimal(unit_price) * Decimal(qty), quantized HALF_EVEN.
    - `discount_total` is allocated across lines proportional to line subtotals using
      `split_by_weights` (conserving exact discount total; cannot exceed subtotal sum).
    - Line net = subtotal - allocated_discount.
    - Line tax = (line_net * Decimal(tax_rate)) quantized HALF_EVEN to currency minor unit.
    - Line total = line_net + line_tax.
    - Returns dict with formatted strings:
      `currency`, `subtotal`, `discount_total`, `net_total`, `tax_total`, `grand_total`,
      and `lines` list of `{id, subtotal, discount, net, tax, total}`.
    """
    # BUG: uses float math and ignores conservation
    lines: List[Dict[str, str]] = []
    sub_sum = 0.0
    for it in items:
        sub = float(it["unit_price"]) * float(it["qty"])
        sub_sum += sub
        lines.append({
            "id": str(it["id"]),
            "subtotal": format_amount(sub, currency),
            "discount": format_amount(0.0, currency),
            "net": format_amount(sub, currency),
            "tax": format_amount(sub * float(tax_rate), currency),
            "total": format_amount(sub * (1.0 + float(tax_rate)), currency),
        })
    tax_sum = sub_sum * float(tax_rate)
    return {
        "currency": currency,
        "subtotal": format_amount(sub_sum, currency),
        "discount_total": format_amount(discount_total, currency),
        "net_total": format_amount(sub_sum - float(discount_total), currency),
        "tax_total": format_amount(tax_sum, currency),
        "grand_total": format_amount(sub_sum - float(discount_total) + tax_sum, currency),
        "lines": lines,
    }
