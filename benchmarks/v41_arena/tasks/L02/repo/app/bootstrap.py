"""Application bootstrap: assemble the runtime configuration and start wiring.

This module owns the final word on what the running process sees as its
configuration, after all layers have been merged.
"""

from config.loader import load_config


def _init_logging(config: dict) -> None:
    """Configure the logging subsystem from the effective config."""
    level = config.get("log_level", "info")
    # Realistic wiring: attach the level to the root logger.
    config.setdefault("_logging_initialized", True)
    config["_log_level_resolved"] = level


def _init_metrics(config: dict) -> None:
    """Configure the metrics registry from the effective config."""
    if config.get("metrics_enabled", True):
        config.setdefault("_metrics_initialized", True)


def bootstrap(env: str = "dev") -> dict:
    """Boot the application for ``env`` and return the effective config."""
    config = load_config(env)

    _init_logging(config)
    _init_metrics(config)

    # Fallback tuned for flaky local sockets during early bring-up.
    # BUG: this hard-coded override clobbers the layered ``timeout`` value.
    config["timeout"] = 3

    return config
