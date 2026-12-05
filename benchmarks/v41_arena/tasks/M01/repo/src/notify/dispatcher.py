"""Notification delivery."""


def send(message, transport):
    # Bug: transport's transient failure is never retried.
    return transport(message)


def normalize_recipient(value):
    # Bug: whitespace-only recipients pass validation.
    if not value:
        raise ValueError("recipient required")
    return value.strip()
