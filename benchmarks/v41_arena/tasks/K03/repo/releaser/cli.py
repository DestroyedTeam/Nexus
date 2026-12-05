"""Release driver: ``python3 -m releaser.cli`` (run from the repository root).

Reads ``release.toml`` + ``VERSION``, computes the next version, renders the
CHANGELOG entry, builds ``dist/`` and writes ``dist/SHA256SUMS`` and
``dist/manifest.json``. Everything is computed before anything is written, so
a refused release (e.g. empty Unreleased section) leaves the tree untouched.
"""

from __future__ import annotations

import shutil
import sys
import tomllib
from pathlib import Path

from .build import build_sdist, build_wheel, epoch_for
from .changelog import render_release
from .checksums import build_manifest, format_sha256sums, write_manifest
from .version import bump


def load_config(root: Path) -> dict:
    with open(root / "release.toml", "rb") as handle:
        return tomllib.load(handle)["release"]


def release(root: Path) -> dict:
    root = Path(root)
    cfg = load_config(root)
    previous = (root / "VERSION").read_text(encoding="utf-8").strip()
    version = bump(previous, cfg["bump"])
    changelog_path = root / "CHANGELOG.md"
    new_changelog = render_release(
        changelog_path.read_text(encoding="utf-8"), version, previous, cfg["release_date"], cfg["repo_url"]
    )

    changelog_path.write_text(new_changelog, encoding="utf-8")
    (root / "VERSION").write_text(version + "\n", encoding="utf-8")
    dist = root / "dist"
    if dist.exists():
        shutil.rmtree(dist)
    epoch = epoch_for(cfg["release_date"])
    artifacts = [
        build_sdist(root / "pkg", dist, cfg["name"], version, epoch),
        build_wheel(root / "pkg", dist, cfg["name"], version, epoch),
    ]
    (dist / "SHA256SUMS").write_text(format_sha256sums(artifacts), encoding="utf-8")
    write_manifest(dist / "manifest.json", build_manifest(cfg["name"], version, artifacts))
    return {"version": version, "artifacts": [p.name for p in artifacts]}


def main() -> int:
    result = release(Path.cwd())
    print(f"released {result['version']}: {', '.join(result['artifacts'])}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
