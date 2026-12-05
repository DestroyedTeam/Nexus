from datetime import datetime


class Ledger:
    def __init__(self):
        self.entries = []

    def add(self, amount, timestamp):
        self.entries.append({"amount": float(amount), "timestamp": timestamp})

    def total(self):
        return sum(entry["amount"] for entry in self.entries)

    def since(self, cutoff):
        return [entry for entry in self.entries if entry["timestamp"] >= cutoff]
