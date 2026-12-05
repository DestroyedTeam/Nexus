"""HMAC-signed opaque tokens (no external crypto dependency)."""

import base64
import hashlib
import hmac
import json
import time


def _b64encode(data: bytes) -> str:
    return base64.urlsafe_b64encode(data).rstrip(b"=").decode("ascii")


def _b64decode(data: str) -> bytes:
    padding = "=" * (-len(data) % 4)
    return base64.urlsafe_b64decode(data + padding)


def encode_token(payload: dict, secret: str, ttl: int = 3600) -> str:
    """Return a signed token embedding ``payload`` plus an expiry."""
    body = dict(payload)
    body["exp"] = int(time.time()) + ttl
    encoded = _b64encode(json.dumps(body, separators=(",", ":")).encode("utf-8"))
    sig = hmac.new(secret.encode("utf-8"), encoded.encode("ascii"), hashlib.sha256).hexdigest()
    return f"{encoded}.{sig}"


def decode_token(token: str) -> dict:
    """Decode a token's payload WITHOUT verifying the signature."""
    encoded, _sig = token.split(".", 1)
    return json.loads(_b64decode(encoded).decode("utf-8"))


def verify_token(token: str, secret: str) -> dict | None:
    """Verify signature and expiry; return the payload or None."""
    try:
        encoded, sig = token.split(".", 1)
        expected = hmac.new(secret.encode("utf-8"), encoded.encode("ascii"), hashlib.sha256).hexdigest()
        if not hmac.compare_digest(sig, expected):
            return None
        payload = json.loads(_b64decode(encoded).decode("utf-8"))
        if payload.get("exp", 0) < int(time.time()):
            return None
        return payload
    except Exception:  # noqa: BLE001
        return None
