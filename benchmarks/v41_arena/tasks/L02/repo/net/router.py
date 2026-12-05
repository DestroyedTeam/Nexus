"""Route matching."""

from dataclasses import dataclass
from typing import Callable

from .request import Request
from .response import Response, not_found


@dataclass
class Route:
    method: str
    pattern: str
    handler: Callable[[Request], Response]

    def matches(self, request: Request) -> bool:
        if request.method.upper() != self.method.upper():
            return False
        return _match_path(self.pattern, request.path)


def _match_path(pattern: str, path: str) -> bool:
    if pattern == "*":
        return True
    pattern_parts = [p for p in pattern.split("/") if p]
    path_parts = [p for p in path.split("/") if p]
    if len(pattern_parts) != len(path_parts):
        return False
    for pp, sp in zip(pattern_parts, path_parts):
        if pp.startswith(":") or pp == "*":
            continue
        if pp != sp:
            return False
    return True


class Router:
    def __init__(self) -> None:
        self._routes: list[Route] = []

    def add(self, method: str, pattern: str, handler) -> "Router":
        self._routes.append(Route(method, pattern, handler))
        return self

    def get(self, pattern: str, handler):
        return self.add("GET", pattern, handler)

    def post(self, pattern: str, handler):
        return self.add("POST", pattern, handler)

    def dispatch(self, request: Request) -> Response:
        for route in self._routes:
            if route.matches(request):
                return route.handler(request)
        return not_found()
