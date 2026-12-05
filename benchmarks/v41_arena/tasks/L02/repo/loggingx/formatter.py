"""Log formatters: plain line and structured JSON output."""

import json
import logging
import time
from datetime import datetime, timezone

from .context import get_correlation_id

_RESERVED = {
    "name",
    "msg",
    "args",
    "levelname",
    "levelno",
    "pathname",
    "filename",
    "module",
    "exc_info",
    "exc_text",
    "stack_info",
    "lineno",
    "funcName",
    "created",
    "msecs",
    "relativeCreated",
    "thread",
    "threadName",
    "processName",
    "process",
    "taskName",
}


def _as_iso8601(record: logging.LogRecord) -> str:
    dt = datetime.fromtimestamp(record.created, tz=timezone.utc)
    return dt.isoformat()


class LineFormatter(logging.Formatter):
    """Human-readable single-line formatter."""

    def __init__(self) -> None:
        super().__init__(
            "%(asctime)s %(levelname)-8s [%(name)s] %(message)s",
            datefmt="%Y-%m-%dT%H:%M:%S",
        )

    def format(self, record: logging.LogRecord) -> str:
        cid = get_correlation_id()
        base = super().format(record)
        if cid:
            return f"{base} cid={cid}"
        return base


class JsonFormatter(logging.Formatter):
    """Structured JSON-lines formatter for machine consumption.

    Extra attributes attached to a record (via ``logger.info(..., extra=...)``)
    are folded into the emitted object, minus the standard ``LogRecord`` fields.
    """

    def __init__(self) -> None:
        super().__init__()

    def _extra_fields(self, record: logging.LogRecord) -> dict:
        out = {}
        for key, value in record.__dict__.items():
            if key in _RESERVED:
                continue
            if key.startswith("_"):
                continue
            if not isinstance(value, (str, int, float, bool, type(None), list, dict)):
                value = str(value)
            out[key] = value
        return out

    def format(self, record: logging.LogRecord) -> str:
        payload = {
            "ts": _as_iso8601(record),
            "level": record.levelname,
            "logger": record.name,
            "message": record.getMessage(),
            "correlation_id": get_correlation_id(),
        }
        payload.update(self._extra_fields(record))
        if record.exc_info:
            payload["exception"] = self.formatException(record.exc_info)
        return json.dumps(payload, ensure_ascii=False, default=str)
