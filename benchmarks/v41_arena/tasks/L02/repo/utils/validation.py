"""Input validation helpers."""

import re

_EMAIL_RE = re.compile(r"^[^@\s]+@[^@\s]+\.[^@\s]+$")


def is_valid_email(value: str) -> bool:
    return bool(_EMAIL_RE.match(value or ""))


def validate_port(value) -> int:
    """Validate and coerce a port number (1..65535)."""
    if isinstance(value, str) and not value.strip().isdigit():
        raise ValueError(f"port must be an integer, got {value!r}")
    port = int(value)
    if not (1 <= port <= 65535):
        raise ValueError(f"port out of range: {port}")
    return port


def validate_retries(value) -> int:
    if not isinstance(value, int) or isinstance(value, bool) or value < 0:
        raise ValueError(f"retries must be a non-negative int, got {value!r}")
    return value


def validate_timeout(value) -> float:
    timeout = float(value)
    if timeout <= 0:
        raise ValueError(f"timeout must be positive, got {value!r}")
    return timeout


def require_non_empty(value: str, field: str) -> str:
    if not value or not str(value).strip():
        raise ValueError(f"{field} must not be empty")
    return str(value).strip()
