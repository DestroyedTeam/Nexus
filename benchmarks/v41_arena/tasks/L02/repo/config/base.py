"""Base (default) configuration for every environment.

These are the safe defaults. Environment-specific files may override a subset
of these keys; anything not overridden keeps its base value.
"""

BASE_CONFIG = {
    # Network
    "host": "localhost",
    "port": 8080,
    "timeout": 30,
    "max_connections": 50,
    # Reliability
    "retries": 3,
    "queue_capacity": 1000,
    "graceful_shutdown_sec": 10,
    # Observability
    "log_level": "info",
    "metrics_enabled": True,
    "tracing_sample_rate": 0.1,
    # Processing
    "batch_size": 100,
    "shard_count": 4,
    "enable_caching": True,
    "cache_ttl": 300,
    # Feature toggles
    "feature_flags": {
        "beta": False,
        "new_parser": True,
    },
}
