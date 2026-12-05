"""Command line entry point for the report export pipeline.

    python3 -m src.cli --input orders.csv
    python3 -m src.cli --input orders.csv --output orders.jsonl
    python3 -m src.cli --input orders.csv --summary

* Without ``--output`` the JSONL lines are written to stdout, one per line.
* With ``--output FILE`` the JSONL lines go to ``FILE`` (one per line, each
  terminated by a newline) and stdout stays **empty**.
* ``--summary`` prints exactly one line of JSON to stdout holding
  ``{"rows", "total_cents", "first_created_at", "last_created_at"}`` where
  ``total_cents`` is the sum of ``amount_cents`` as an integer and
  ``first_created_at`` / ``last_created_at`` are the min / max of the
  normalised UTC timestamps (empty strings when there are no rows).
  When ``--summary`` is given, that single line is the **only** thing on
  stdout.
* ``--summary`` may be combined with ``--output``: the JSONL goes to the file
  and the summary is still the only thing on stdout.
"""

from __future__ import annotations

import argparse
import json
import sys
from typing import Any, Sequence

from .exporter import normalise, to_jsonl_line
from .parser import parse_file


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(prog="report-export")
    parser.add_argument("--input", required=True, help="path to the orders CSV")
    parser.add_argument("--output", help="write JSONL here instead of stdout")
    parser.add_argument("--summary", action="store_true", help="print a JSON summary")
    return parser


def summarise(records: Sequence[dict[str, Any]]) -> dict[str, Any]:
    stamps = [record["created_at"] for record in records]
    return {
        "rows": len(records),
        "total_cents": sum(record["amount_cents"] for record in records),
        "first_created_at": min(stamps) if stamps else "",
        "last_created_at": max(stamps) if stamps else "",
    }


def main(argv: Sequence[str] | None = None) -> int:
    args = build_parser().parse_args(argv)
    rows = parse_file(args.input)
    records = [normalise(row) for row in rows]
    lines = [to_jsonl_line(record) for record in records]

    if args.output:
        with open(args.output, "w", encoding="utf-8") as handle:
            for line in lines:
                handle.write(line + "\n")
    else:
        for line in lines:
            print(line)

    if args.summary:
        print(json.dumps(summarise(records)))

    return 0


if __name__ == "__main__":  # pragma: no cover
    sys.exit(main())
