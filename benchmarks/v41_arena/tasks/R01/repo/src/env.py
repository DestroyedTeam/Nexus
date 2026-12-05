def normalize_env(raw):
    # BUG: whitespace is not stripped, and mixed case env names diverge.
    return raw.lower()
