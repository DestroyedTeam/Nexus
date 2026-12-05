import argparse
import json

from ledger import Ledger
from parser import parse_rows


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("csv_file")
    parser.add_argument("--summary-json", action="store_true")
    args = parser.parse_args()
    ledger = Ledger()
    with open(args.csv_file, encoding="utf-8", newline="") as source:
        for row in parse_rows(source.read()):
            ledger.add(row["amount"], row["timestamp"])
    if args.summary_json:
        print(json.dumps({"count": len(ledger.entries), "total": ledger.total()}))
    else:
        print(ledger.total())


if __name__ == "__main__":
    main()
