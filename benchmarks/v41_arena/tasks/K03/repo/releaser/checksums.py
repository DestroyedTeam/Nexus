"""Checksum list and release manifest helpers."""

from __future__ import annotations

import hashlib
import json
from pathlib import Path


def sha256_file(path: Path) -> str:
    return hashlib.sha256(Path(path).read_bytes()).hexdigest()


def format_sha256sums(paths) -> str:
    return "\n".join(f"{sha256_file(p)} {Path(p).name}" for p in paths)


def build_manifest(name: str, version: str, paths) -> dict:
    return {
        "name": name,
        "version": version,
        "files": [
            {"name": Path(p).name, "sha256": sha256_file(p), "bytes": Path(p).stat().st_size}
            for p in paths
        ],
    }


def write_manifest(path: Path, manifest: dict) -> None:
    Path(path).write_text(json.dumps(manifest), encoding="utf-8")
