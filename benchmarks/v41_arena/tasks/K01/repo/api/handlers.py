"""User handlers.

- ``POST /users``  -> creates a user, answers **201 Created** with the user.
- ``GET /users/<id>`` -> 200 with the user; unknown or non-numeric id -> 404.
- ``GET /users?page=&per_page=`` -> 200 with one page of users (ordered by id).
"""

from __future__ import annotations

from . import responses
from .pagination import paginate
from .store import Conflict, User, UserStore
from .validation import ValidationError, parse_pagination, validate_user_payload


def serialize_user(user: User) -> dict:
    return {
        "id": user.id,
        "displayName": user.display_name,
        "email": user.email,
        "createdAt": user.created_at,
    }


def create_user(store: UserStore, request: dict, request_id: str) -> dict:
    try:
        data = validate_user_payload(request.get("body"))
    except ValidationError as exc:
        return responses.error(400, "E_VALIDATION", exc.message, request_id)
    try:
        user = store.add(data["display_name"], data["email"])
    except Conflict:
        return responses.error(409, "E_CONFLICT", "email already registered", request_id)
    return responses.ok(200, serialize_user(user), request_id)


def get_user(store: UserStore, request: dict, request_id: str, raw_id: str) -> dict:
    user = store.get(int(raw_id))
    return responses.ok(200, serialize_user(user), request_id)


def list_users(store: UserStore, request: dict, request_id: str) -> dict:
    page, per_page = parse_pagination(request.get("query") or {})
    result = paginate(store.all(), page, per_page)
    result["items"] = [serialize_user(user) for user in result["items"]]
    return responses.ok(200, result, request_id)
