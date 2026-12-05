"""Request validation.

Contract (this docstring is the spec):

- ``display_name``: required string. Surrounding whitespace is stripped; after
  stripping it must be 1..64 characters long (exactly 64 is allowed). The
  stripped value is what gets stored.
- ``email``: required string of the form ``local@domain.tld`` (matched
  case-insensitively): ``local`` and ``domain`` contain no whitespace and no
  ``@``, and ``tld`` is 2 or more ASCII letters. The value is normalised to
  lower case before it is stored or compared.
- Pagination query: ``page`` (default ``1``, must be >= 1) and ``per_page``
  (default ``20``, must be within 1..100). Values arrive as decimal strings;
  anything that is not a plain decimal integer, or is out of range, is a
  *pagination* error (``ValidationError.kind == "pagination"``).
"""

from __future__ import annotations

import re


class ValidationError(Exception):
    def __init__(self, message: str, kind: str = "body") -> None:
        super().__init__(message)
        self.message = message
        self.kind = kind


_EMAIL = re.compile(r"[^@]+@[^@]+")


def validate_user_payload(body: object) -> dict:
    if not isinstance(body, dict):
        raise ValidationError("request body must be a JSON object")
    name = body.get("displayName")
    email = body.get("email")
    if not isinstance(name, str) or len(name) == 0 or len(name) >= 64:
        raise ValidationError("display_name must be 1..64 characters")
    if not isinstance(email, str) or not _EMAIL.match(email):
        raise ValidationError("email is not a valid address")
    return {"display_name": name, "email": email}


def parse_pagination(query: dict) -> tuple[int, int]:
    page = int(query.get("page", 1))
    per_page = int(query.get("per_page", 20))
    return page, per_page
