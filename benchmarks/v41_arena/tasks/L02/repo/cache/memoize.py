"""Function memoization."""

import functools


def memoize(fn):
    """Memoize a function's return value by its (hashable) arguments."""
    cache = {}

    @functools.wraps(fn)
    def wrapper(*args, **kwargs):
        key = (args, tuple(sorted(kwargs.items())))
        if key not in cache:
            cache[key] = fn(*args, **kwargs)
        return cache[key]

    wrapper.cache = cache
    wrapper.clear = cache.clear
    return wrapper


def memoize_with_capacity(capacity: int):
    """Memoize, bounding the cache size (drops oldest on overflow)."""

    def decorator(fn):
        cache = {}

        @functools.wraps(fn)
        def wrapper(*args, **kwargs):
            key = (args, tuple(sorted(kwargs.items())))
            if key not in cache:
                if len(cache) >= capacity:
                    cache.pop(next(iter(cache)))
                cache[key] = fn(*args, **kwargs)
            return cache[key]

        wrapper.cache = cache
        return wrapper

    return decorator
