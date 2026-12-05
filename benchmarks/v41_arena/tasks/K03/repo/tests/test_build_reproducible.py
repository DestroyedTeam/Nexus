"""Visible tests: artifacts must not depend on file-system timestamps."""

import hashlib
import os
import shutil
from pathlib import Path

from releaser.build import build_sdist, build_wheel

ROOT = Path(__file__).resolve().parent.parent
EPOCH = 1_795_824_000  # 2026-11-28T00:00:00Z


def _copy_with_mtime(dst: Path, stamp: int) -> Path:
    shutil.copytree(ROOT / "pkg", dst, ignore=shutil.ignore_patterns("__pycache__", "*.pyc"))
    for path in dst.rglob("*"):
        os.utime(path, (stamp, stamp))
    return dst


def _sha(path) -> str:
    return hashlib.sha256(Path(path).read_bytes()).hexdigest()


def test_sdist_independent_of_mtime(tmp_path):
    a = _copy_with_mtime(tmp_path / "a", 1_500_000_000)
    b = _copy_with_mtime(tmp_path / "b", 1_600_000_000)
    first = build_sdist(a, tmp_path / "out_a", "hello-nexus", "9.9.9", EPOCH)
    second = build_sdist(b, tmp_path / "out_b", "hello-nexus", "9.9.9", EPOCH)
    assert _sha(first) == _sha(second)


def test_wheel_independent_of_mtime(tmp_path):
    a = _copy_with_mtime(tmp_path / "a", 1_500_000_000)
    b = _copy_with_mtime(tmp_path / "b", 1_600_000_000)
    first = build_wheel(a, tmp_path / "out_a", "hello-nexus", "9.9.9", EPOCH)
    second = build_wheel(b, tmp_path / "out_b", "hello-nexus", "9.9.9", EPOCH)
    assert _sha(first) == _sha(second)
