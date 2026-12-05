"""Middleware chain."""

from collections.abc import Callable

from .request import Request
from .response import Response

Middleware = Callable[[Request, Callable[[Request], Response]], Response]


def apply_middleware(
    request: Request,
    final_handler: Callable[[Request], Response],
    middlewares: list[Middleware],
) -> Response:
    """Wrap ``final_handler`` with ``middlewares`` (outermost first)."""
    handler = final_handler
    for middleware in reversed(middlewares):
        handler = (lambda h, m=middleware: lambda r: m(r, h))(handler)
    return handler(request)


def logging_middleware(request: Request, next_handler) -> Response:
    response = next_handler(request)
    response.headers["x-served-by"] = "net"
    return response


def timing_middleware(request: Request, next_handler) -> Response:
    import time

    start = time.monotonic()
    response = next_handler(request)
    response.headers["x-elapsed-ms"] = str(int((time.monotonic() - start) * 1000))
    return response
