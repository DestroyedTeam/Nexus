"""Offset pagination helper.

``paginate(items, page, per_page)``: ``page`` is **1-based**. Returns the slice
of ``items`` for that page together with ``page``, ``per_page``, ``total``
(number of all items) and ``has_more`` (True iff at least one item exists after
the returned page).
"""

from __future__ import annotations


def paginate(items: list, page: int, per_page: int) -> dict:
    total = len(items)
    offset = page * per_page
    chunk = items[offset : offset + per_page]
    has_more = offset + per_page <= total
    return {
        "items": chunk,
        "page": page,
        "perPage": per_page,
        "total": total,
        "hasMore": has_more,
    }
