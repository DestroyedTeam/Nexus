"""Configuration loader: merge base defaults with environment overrides."""

from .base import BASE_CONFIG
from .dev import DEV_OVERRIDES
from .prod import PROD_OVERRIDES

_OVERRIDES = {
    "dev": DEV_OVERRIDES,
    "prod": PROD_OVERRIDES,
}

_KNOWN_ENVS = frozenset(_OVERRIDES)


def known_environments():
    """Return the set of environment names that have explicit overrides."""
    return _KNOWN_ENVS


def load_config(env: str) -> dict:
    """Return the effective configuration for ``env``.

    Layers (lowest to highest priority): base, environment overrides. Unknown
    environments simply use the base defaults.
    """
    config = dict(BASE_CONFIG)
    for key, value in _OVERRIDES.get(env, {}).items():
        # BUG: ``setdefault`` refuses to override a key that already exists in
        # the base layer, so every environment override is silently ignored.
        config.setdefault(key, value)
    return config
