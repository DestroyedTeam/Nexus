"""Opaque cursor encoding for pagination."""

import base64
import json
from dataclasses import dataclass


@dataclass
class Cursor:
    offset: int = 0
    sort_key: str = ""

    def to_dict(self) -> dict:
        return {"o": self.offset, "k": self.sort_key}


def encode_cursor(cursor: Cursor) -> str:
    raw = json.dumps(cursor.to_dict(), separators=(",", ":")).encode("utf-8")
    return base64.urlsafe_b64encode(raw).decode("ascii").rstrip("=")


def decode_cursor(token: str) -> Cursor:
    padding = "=" * (-len(token) % 4)
    raw = base64.urlsafe_b64decode(token + padding).decode("utf-8")
    data = json.loads(raw)
    return Cursor(offset=data.get("o", 0), sort_key=data.get("k", ""))
