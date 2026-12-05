"""Visible tests: error responses must follow the repository API Skill."""

from api.app import App


def req(method, path, query=None, body=None):
    return {"method": method, "path": path, "headers": {"X-Request-Id": "t-err"},
            "query": query or {}, "body": body}


def test_validation_error_uses_skill_error_code_prefix():
    resp = App().handle(req("POST", "/users", body={"display_name": "Bob", "email": "nope"}))
    assert resp["status"] == 400
    code = resp["body"]["error"]["code"]
    assert code.startswith("NXA-"), code


def test_bad_pagination_is_client_error():
    app = App()
    assert app.handle(req("GET", "/users", query={"per_page": "0"}))["status"] == 400
    assert app.handle(req("GET", "/users", query={"page": "abc"}))["status"] == 400
