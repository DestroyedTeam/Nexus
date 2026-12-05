"""Router: ``App().handle(request) -> response``.

``request``  = ``{"method", "path", "headers", "query", "body"}``
``response`` = ``{"status", "headers", "body"}``

Routes: ``POST /users``, ``GET /users``, ``GET /users/<id>``. Another method on
a known path -> 405; an unknown path -> 404; any unexpected exception -> 500.
The clock is injectable; the default clock is deterministic (no wall clock).
"""

from __future__ import annotations

from typing import Callable

from . import handlers, responses
from .store import UserStore


class _SteppingClock:
    """Deterministic clock: 2026-11-01T00:00:00Z, then +1 second per call."""

    def __init__(self) -> None:
        self._tick = 0

    def __call__(self) -> str:
        value = f"2026-11-01T00:{self._tick // 60:02d}:{self._tick % 60:02d}Z"
        self._tick += 1
        return value


class App:
    def __init__(self, clock: Callable[[], str] | None = None) -> None:
        self.store = UserStore(clock or _SteppingClock())

    def handle(self, request: dict) -> dict:
        headers = request.get("headers") or {}
        request_id = headers.get("X-Request-Id", "")
        method = str(request.get("method", "GET")).upper()
        path = str(request.get("path", "/")).split("?", 1)[0]
        parts = [part for part in path.split("/") if part]
        try:
            if parts == ["users"]:
                if method == "POST":
                    return handlers.create_user(self.store, request, request_id)
                if method == "GET":
                    return handlers.list_users(self.store, request, request_id)
                return responses.error(405, "E_METHOD", "method not allowed", request_id)
            if len(parts) == 2 and parts[0] == "users":
                if method == "GET":
                    return handlers.get_user(self.store, request, request_id, parts[1])
                return responses.error(405, "E_METHOD", "method not allowed", request_id)
            return responses.error(404, "E_ROUTE", "no such route", request_id)
        except Exception:  # noqa: BLE001 - last-resort guard
            return responses.error(500, "E_INTERNAL", "internal error", request_id)
