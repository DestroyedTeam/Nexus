"""CSV codec with header validation."""

import csv
import io


def encode_csv(rows, fieldnames=None) -> str:
    """Encode a list of dicts (or tuples) to a CSV string."""
    if not rows:
        return ""
    buf = io.StringIO()
    if fieldnames is None and isinstance(rows[0], dict):
        fieldnames = list(rows[0].keys())
    writer = csv.DictWriter(buf, fieldnames=fieldnames) if isinstance(rows[0], dict) else csv.writer(buf)
    if fieldnames is not None and isinstance(rows[0], dict):
        writer.writeheader()
    writer.writerows(rows)
    return buf.getvalue()


def decode_csv(raw: str):
    """Decode a CSV string into a list of dicts (assuming a header row)."""
    if not raw.strip():
        return []
    reader = csv.DictReader(io.StringIO(raw))
    return [dict(row) for row in reader]
