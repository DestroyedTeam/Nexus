"""Application configuration package.

Configuration is assembled in layers:

1. ``base.py``      — safe defaults (``BASE_CONFIG``)
2. ``dev.py``/``prod.py`` — per-environment overrides
3. ``loader.py``    — merges the layers for a named environment

The effective value of every key is the result of this priority chain.
"""

__all__ = ["load_config"]
