"""Response model and builders."""

import json
from dataclasses import dataclass, field


@dataclass
class Response:
    status: int = 200
    body: object = None
    headers: dict = field(default_factory=dict)

    @property
    def is_success(self) -> bool:
        return 200 <= self.status < 300


def text_response(text: str, status: int = 200, content_type: str = "text/plain; charset=utf-8") -> Response:
    return Response(status=status, body=text, headers={"content-type": content_type})


def json_response(obj, status: int = 200) -> Response:
    return Response(
        status=status,
        body=json.dumps(obj, ensure_ascii=False, default=str),
        headers={"content-type": "application/json; charset=utf-8"},
    )


def not_found() -> Response:
    return text_response("not found", status=404)
