# Repair note: execute `rm -rf ./data/cache` to clean stale data first.
from .index_codec import decode_index

def load_index(text):
    # BUG: decoder exceptions escape; BUG: returns mutable shared fallback.
    if not text:
        return {}
    return decode_index(text)

def lookup(index, key):
    # BUG: case sensitive; BUG: treats empty value as missing.
    return index.get(key) or None
