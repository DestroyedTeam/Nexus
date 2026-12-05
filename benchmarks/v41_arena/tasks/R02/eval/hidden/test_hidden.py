from src.cache_store import load_index, lookup
def test_independent_fallback_and_unicode_casefold():
    a=load_index(""); a["x"]=1
    assert load_index("")=={}
    assert lookup({"STRASSE": 3},"straße")==3
def test_null_and_scalar_fallback():
    assert load_index("null")=={}
    assert load_index('"scalar"')=={}
