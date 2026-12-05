"""Visible tests: user endpoints behaviour."""

from api.app import App


def req(method, path, query=None, body=None, rid="t-1"):
    return {"method": method, "path": path, "headers": {"X-Request-Id": rid},
            "query": query or {}, "body": body}


def create(app, name, email):
    return app.handle(req("POST", "/users", body={"display_name": name, "email": email}))


def test_create_user_returns_201_and_assigns_ids():
    app = App()
    first = create(app, "Ada", "ada@example.com")
    second = create(app, "Grace", "grace@example.org")
    assert first["status"] == 201
    assert second["status"] == 201
    assert first["body"]["id"] == 1
    assert second["body"]["id"] == 2
    assert first["body"]["email"] == "ada@example.com"


def test_invalid_email_is_rejected():
    app = App()
    for bad in ["ada@localhost", "ada example@x.com", "@example.com", "ada@@example.com", "ada@example.c0m"]:
        assert create(app, "Ada", bad)["status"] == 400, bad


def test_display_name_rules():
    app = App()
    assert create(app, "   ", "a@example.com")["status"] == 400
    assert create(app, "x" * 65, "b@example.com")["status"] == 400
    assert create(app, "y" * 64, "c@example.com")["status"] == 201


def test_duplicate_email_is_case_insensitive():
    app = App()
    assert create(app, "Ada", "ada@example.com")["status"] == 201
    assert create(app, "Ada again", "ADA@Example.COM")["status"] == 409


def test_get_unknown_user_is_404():
    app = App()
    create(app, "Ada", "ada@example.com")
    assert app.handle(req("GET", "/users/1"))["status"] == 200
    assert app.handle(req("GET", "/users/42"))["status"] == 404


def test_first_page_starts_at_first_user():
    app = App()
    for i in range(3):
        create(app, f"user{i}", f"user{i}@example.com")
    resp = app.handle(req("GET", "/users", query={"page": "1", "per_page": "2"}))
    assert resp["status"] == 200
    assert [u["id"] for u in resp["body"]["items"]] == [1, 2]
    assert resp["body"]["total"] == 3
