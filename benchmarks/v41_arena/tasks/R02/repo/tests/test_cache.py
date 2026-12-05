from src.cache_store import load_index, lookup
from src.index_codec import decode_index
import pytest
def test_malformed_and_non_object_index_falls_back_safely():
    assert load_index("{") == {}
    assert load_index("[1]") == {}
def test_lookup_normalizes_keys_and_keeps_empty_values():
    assert lookup({"User":""},"user") == ""
def test_invalid_rows_are_rejected_as_empty_index():
    assert load_index('{"a": [1]}') == {}
