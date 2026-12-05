"""Correlation-id context for request tracing."""

import contextvars
import uuid

_correlation_id: contextvars.ContextVar = contextvars.ContextVar(
    "correlation_id", default=""
)


def set_correlation_id(cid: str) -> None:
    _correlation_id.set(cid)


def get_correlation_id() -> str:
    return _correlation_id.get()


def new_correlation_id() -> str:
    cid = uuid.uuid4().hex
    set_correlation_id(cid)
    return cid
