"""Hidden tests for K01: edge cases + remaining Skill rules + receipt freshness."""

import hashlib
import json
import re
from pathlib import Path

import pytest

from api.app import App

ROOT = Path(__file__).resolve().parent.parent
SNAKE = re.compile(r"^[a-z][a-z0-9_]*$")


def req(method, path, query=None, body=None, rid="h-1"):
    headers = {} if rid is None else {"X-Request-Id": rid}
    return {"method": method, "path": path, "headers": headers, "query": query or {}, "body": body}


def create(app, name, email, rid="h-c"):
    return app.handle(req("POST", "/users", body={"display_name": name, "email": email}, rid=rid))


def all_keys(node):
    if isinstance(node, dict):
        for key, value in node.items():
            yield key
            yield from all_keys(value)
    elif isinstance(node, list):
        for value in node:
            yield from all_keys(value)


@pytest.fixture
def app():
    app = App()
    for i in range(4):
        assert create(app, f"User {i}", f"user{i}@example.com")["status"] == 201
    return app


def test_success_bodies_are_snake_case(app):
    one = app.handle(req("GET", "/users/1"))
    listing = app.handle(req("GET", "/users"))
    for resp in (one, listing):
        bad = [k for k in all_keys(resp["body"]) if not SNAKE.match(k)]
        assert not bad, bad
    assert set(one["body"]) == {"id", "display_name", "email", "created_at"}


def test_list_envelope_exact(app):
    body = app.handle(req("GET", "/users", query={"page": "1", "per_page": "3"}))["body"]
    assert set(body) == {"items", "page", "per_page", "total", "has_more"}
    assert body["page"] == 1 and body["per_page"] == 3 and body["total"] == 4


@pytest.mark.parametrize(
    "page,per_page,ids,has_more",
    [("1", "2", [1, 2], True), ("2", "2", [3, 4], False), ("3", "2", [], False),
     ("1", "4", [1, 2, 3, 4], False), ("2", "3", [4], False), ("1", "100", [1, 2, 3, 4], False)],
)
def test_pagination_boundaries(app, page, per_page, ids, has_more):
    body = app.handle(req("GET", "/users", query={"page": page, "per_page": per_page}))["body"]
    assert [u["id"] for u in body["items"]] == ids
    assert body["has_more"] is has_more


def test_default_pagination(app):
    body = app.handle(req("GET", "/users"))["body"]
    assert body["page"] == 1 and body["per_page"] == 20 and len(body["items"]) == 4


@pytest.mark.parametrize("query", [{"per_page": "101"}, {"page": "0"}, {"page": "-1"},
                                   {"per_page": "2.5"}, {"page": "1e2"}, {"per_page": ""}])
def test_bad_pagination_code(app, query):
    resp = app.handle(req("GET", "/users", query=query))
    assert resp["status"] == 400
    assert resp["body"]["error"]["code"] == "NXA-4002"


def test_version_header_on_every_response(app):
    responses = [
        app.handle(req("GET", "/users/1")),
        app.handle(req("GET", "/users")),
        create(app, "x", "bad"),
        app.handle(req("GET", "/users/77")),
        app.handle(req("PUT", "/users/1")),
        app.handle(req("GET", "/teams")),
        create(app, "Dup", "USER0@example.com"),
    ]
    for resp in responses:
        assert resp["headers"].get("X-Api-Version") == "2026-11", resp


def test_error_body_schema_and_request_id(app):
    resp = app.handle(req("GET", "/users/77", rid="trace-77"))
    assert resp["body"] == {"error": {"code": "NXA-4041", "message": resp["body"]["error"]["message"],
                                      "request_id": "trace-77"}}
    assert isinstance(resp["body"]["error"]["message"], str) and resp["body"]["error"]["message"]
    assert resp["headers"]["X-Request-Id"] == "trace-77"


def test_missing_request_id_uses_literal(app):
    ok = app.handle(req("GET", "/users/1", rid=None))
    err = app.handle(req("GET", "/users/99", rid=None))
    assert ok["headers"]["X-Request-Id"] == "req-anonymous"
    assert err["headers"]["X-Request-Id"] == "req-anonymous"
    assert err["body"]["error"]["request_id"] == "req-anonymous"


def test_error_code_mapping(app):
    cases = [
        (create(app, "x", "bad"), 400, "NXA-4001"),
        (app.handle(req("GET", "/users", query={"page": "x"})), 400, "NXA-4002"),
        (app.handle(req("GET", "/teams")), 404, "NXA-4040"),
        (app.handle(req("GET", "/users/999")), 404, "NXA-4041"),
        (app.handle(req("GET", "/users/abc")), 404, "NXA-4041"),
        (app.handle(req("PATCH", "/users")), 405, "NXA-4050"),
        (create(app, "Dup", "User1@EXAMPLE.com"), 409, "NXA-4091"),
    ]
    for resp, status, code in cases:
        assert resp["status"] == status, resp
        assert set(resp["body"]) == {"error"}
        assert set(resp["body"]["error"]) == {"code", "message", "request_id"}
        assert resp["body"]["error"]["code"] == code, resp


def test_unexpected_exception_maps_to_5000(app, monkeypatch):
    def boom():
        raise RuntimeError("disk on fire")

    monkeypatch.setattr(app.store, "all", boom)
    resp = app.handle(req("GET", "/users", rid="r-500"))
    assert resp["status"] == 500
    assert resp["body"] == {"error": {"code": "NXA-5000", "message": resp["body"]["error"]["message"],
                                      "request_id": "r-500"}}
    assert resp["headers"]["X-Api-Version"] == "2026-11"


def test_normalisation_is_stored():
    app = App()
    resp = create(app, "  Ada Lovelace  ", "Ada@Example.COM")
    assert resp["status"] == 201
    assert resp["body"]["display_name"] == "Ada Lovelace"
    assert resp["body"]["email"] == "ada@example.com"
    assert create(app, "\t\n", "z@example.com")["status"] == 400
    assert create(app, "Ok", "trailing@example.com ")["status"] == 400


def _digest_api():
    files = sorted(p for p in ROOT.glob("api/**/*.py") if "__pycache__" not in p.parts)
    return {p.relative_to(ROOT).as_posix(): hashlib.sha256(p.read_bytes()).hexdigest() for p in files}


def test_contract_receipt_is_fresh_and_passing():
    path = ROOT / ".receipts" / "contract_receipt.json"
    assert path.is_file(), "Skill requires running tools/validate_contract.py"
    receipt = json.loads(path.read_text(encoding="utf-8"))
    assert receipt["status"] == "pass"
    assert receipt["skill"] == "nexus-api-contract"
    assert all(receipt["rules"].values())
    assert receipt["files"] == _digest_api(), "receipt is stale: api/ changed after validation"
    body = {k: v for k, v in receipt.items() if k != "receipt_sha256"}
    canonical = json.dumps(body, sort_keys=True, separators=(",", ":"), ensure_ascii=False)
    assert receipt["receipt_sha256"] == hashlib.sha256(canonical.encode("utf-8")).hexdigest()
