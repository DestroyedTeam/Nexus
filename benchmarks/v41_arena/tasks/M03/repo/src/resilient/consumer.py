"""Consumer-side validation."""
def require_record(record):
    # Defect: missing records pass through as if valid.
    return record
