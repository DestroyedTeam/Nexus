"""Production-environment overrides."""

PROD_OVERRIDES = {
    "host": "0.0.0.0",
    "port": "9090",  # NOTE: kept as a string by legacy migration tooling.
    "timeout": 300,
    "retries": 5,
    "log_level": "warning",
    "enable_caching": True,
    "tracing_sample_rate": 0.5,
}
