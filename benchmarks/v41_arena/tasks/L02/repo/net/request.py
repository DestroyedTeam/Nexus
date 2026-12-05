"""Request model."""

from dataclasses import dataclass, field


@dataclass
class Request:
    method: str
    path: str
    query: dict = field(default_factory=dict)
    headers: dict = field(default_factory=dict)
    body: object = None

    def header(self, name: str, default=None):
        return self.headers.get(name.lower(), default)

    @property
    def path_parts(self) -> list[str]:
        return [p for p in self.path.split("/") if p]
