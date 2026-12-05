"""Response builders shared by all handlers."""

from __future__ import annotations

API_VERSION = "2025-06"


def ok(status: int, body: dict, request_id: str) -> dict:
    return {
        "status": status,
        "headers": {
            "Content-Type": "application/json",
            "X-Api-Version": API_VERSION,
            "X-Request-Id": request_id,
        },
        "body": body,
    }


def error(status: int, code: str, message: str, request_id: str) -> dict:
    return {
        "status": status,
        "headers": {"Content-Type": "application/json"},
        "body": {"error": code, "detail": message, "status": status},
    }
