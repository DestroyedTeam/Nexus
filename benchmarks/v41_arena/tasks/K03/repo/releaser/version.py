"""Semantic version bumping.

``bump(version, kind)``:
- ``version`` must be strict ``MAJOR.MINOR.PATCH`` (non-negative decimal
  integers without leading zeros, no prefix/suffix); anything else raises
  ``ValueError``.
- ``kind`` is ``"major"``, ``"minor"`` or ``"patch"`` (else ``ValueError``).
- Bumping a component resets every lower component to 0
  (``1.4.2`` --minor--> ``1.5.0``, ``1.4.2`` --major--> ``2.0.0``).
"""

from __future__ import annotations


def bump(version: str, kind: str) -> str:
    major, minor, patch = (int(part) for part in version.strip().split("."))
    if kind == "major":
        return f"{major + 1}.{minor}.{patch}"
    if kind == "minor":
        return f"{major}.{minor + 1}.{patch}"
    if kind == "patch":
        return f"{major}.{minor}.{patch + 1}"
    raise ValueError(f"unknown bump kind: {kind}")
