import json
def decode_index(text):
    # BUG: silently accepts non-object JSON and malformed rows.
    return json.loads(text)
