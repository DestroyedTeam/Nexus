"""Command line entry point for the micro-payment gateway.

Reads a JSON file holding a list of ``{"key", "amount", "currency"}`` records,
feeds them through :class:`~src.ledger.IdempotentLedger` and prints a report.

    python3 -m src.cli --input payments.json
    python3 -m src.cli --input payments.json --summary-json

``--summary-json`` must print exactly one line of JSON on stdout, holding the
ledger summary (Decimal amounts rendered as strings).
"""

from __future__ import annotations

import argparse
import asyncio
import json
import sys
from pathlib import Path
from typing import Any, Sequence

from .ledger import IdempotentLedger


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(prog="payments-cli")
    parser.add_argument("--input", required=True, help="path to the payments JSON file")
    return parser


async def _run(records: list[dict[str, Any]]) -> dict[str, Any]:
    ledger = IdempotentLedger()
    for record in records:
        await ledger.record(
            record["key"],
            record["amount"],
            record.get("currency", "CNY"),
        )
    return ledger.summary()


def main(argv: Sequence[str] | None = None) -> int:
    args = build_parser().parse_args(argv)
    records = json.loads(Path(args.input).read_text(encoding="utf-8"))
    summary = asyncio.run(_run(records))

    print(f"transactions: {summary['count']}")
    print(f"total: {summary['total']}")
    return 0


if __name__ == "__main__":  # pragma: no cover
    sys.exit(main())
