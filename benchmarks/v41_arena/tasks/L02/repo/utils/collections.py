"""Collection helpers."""

from collections import defaultdict
from itertools import islice


def chunked(iterable, size: int):
    """Yield ``size``-sized chunks from ``iterable``."""
    if size <= 0:
        raise ValueError("size must be positive")
    it = iter(iterable)
    while True:
        chunk = list(islice(it, size))
        if not chunk:
            return
        yield chunk


def flatten(nested):
    """Flatten one level of nesting."""
    return [item for sublist in nested for item in sublist]


def deep_flatten(nested):
    """Recursively flatten arbitrarily nested iterables."""
    for item in nested:
        if isinstance(item, (list, tuple)):
            yield from deep_flatten(item)
        else:
            yield item


def group_by(iterable, key):
    """Group items by ``key`` (a callable or index)."""
    groups = defaultdict(list)
    keyfunc = key if callable(key) else (lambda item: item[key])
    for item in iterable:
        groups[keyfunc(item)].append(item)
    return dict(groups)


def deep_get(mapping, path, default=None):
    """Traverse nested dicts/lists via a dotted/slashed path."""
    if isinstance(path, str):
        parts = path.replace("/", ".").split(".")
    else:
        parts = list(path)
    cur = mapping
    for part in parts:
        if isinstance(cur, dict):
            cur = cur.get(part)
        elif isinstance(cur, list):
            try:
                cur = cur[int(part)]
            except (ValueError, IndexError):
                return default
        else:
            return default
        if cur is None:
            return default
    return cur


def unique(iterable, key=None):
    """Yield unique items preserving order."""
    seen = set()
    for item in iterable:
        marker = key(item) if key else item
        if marker in seen:
            continue
        seen.add(marker)
        yield item
