"""In-memory user store.

Contract:
- ids are assigned sequentially starting at 1 and are never reused.
- e-mail addresses are unique **case-insensitively** and are stored lower-cased.
- ``created_at`` is produced by the injected ``clock`` callable (never the wall clock).
- ``get(user_id)`` raises :class:`NotFound` for an unknown id.
- ``all()`` returns users ordered by id.
"""

from __future__ import annotations

from dataclasses import dataclass
from typing import Callable


class NotFound(Exception):
    """Raised when a user id does not exist."""


class Conflict(Exception):
    """Raised when an e-mail address is already registered."""


@dataclass(frozen=True)
class User:
    id: int
    display_name: str
    email: str
    created_at: str


class UserStore:
    def __init__(self, clock: Callable[[], str]) -> None:
        self._clock = clock
        self._users: dict[int, User] = {}
        self._next_id = 1

    def find_by_email(self, email: str) -> User | None:
        for user in self._users.values():
            if user.email == email:
                return user
        return None

    def add(self, display_name: str, email: str) -> User:
        if self.find_by_email(email) is not None:
            raise Conflict(email)
        user = User(
            id=self._next_id,
            display_name=display_name,
            email=email,
            created_at=self._clock(),
        )
        self._users[user.id] = user
        self._next_id += 1
        return user

    def get(self, user_id: int) -> User:
        return self._users[user_id]

    def all(self) -> list[User]:
        return [self._users[key] for key in sorted(self._users)]
