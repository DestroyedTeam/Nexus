"""Offset/limit pagination."""

from dataclasses import dataclass


@dataclass
class Page:
    items: list
    total: int
    offset: int
    limit: int

    @property
    def has_next(self) -> bool:
        return self.offset + self.limit < self.total

    @property
    def has_previous(self) -> bool:
        return self.offset > 0

    @property
    def next_offset(self) -> int | None:
        return self.offset + self.limit if self.has_next else None

    @property
    def previous_offset(self) -> int | None:
        return max(0, self.offset - self.limit) if self.has_previous else None

    @property
    def page_number(self) -> int:
        return (self.offset // self.limit) + 1


def paginate(items: list, offset: int, limit: int) -> Page:
    if offset < 0:
        raise ValueError("offset must be >= 0")
    if limit <= 0:
        raise ValueError("limit must be positive")
    total = len(items)
    window = items[offset : offset + limit]
    return Page(items=window, total=total, offset=offset, limit=limit)
