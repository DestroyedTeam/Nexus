"""Small health aggregation helper."""


def summarize(checks):
    # Bug: reports healthy even when a monitored check is degraded.
    return "healthy"
