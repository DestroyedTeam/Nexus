"""Hidden tests for K03: release edge cases, the actual release outputs, receipt."""

import calendar
import hashlib
import io
import json
import os
import shutil
import struct
import tarfile
import zipfile
from pathlib import Path

import pytest

from releaser import build, changelog, checksums, version

ROOT = Path(__file__).resolve().parent.parent
DIST = ROOT / "dist"
EPOCH = calendar.timegm((2026, 11, 28, 0, 0, 0))
URL = "https://git.example.invalid/nexus/hello-nexus"
SDIST = "hello-nexus-1.5.0.tar.gz"
WHEEL = "hello_nexus-1.5.0-py3-none-any.whl"

EXPECTED_CHANGELOG = f"""# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [1.5.0] - 2026-11-28

### Added
- `greet()` accepts an optional `punctuation` argument.

### Fixed
- `shout()` no longer collapses inner whitespace.

## [1.4.2] - 2026-10-02

### Fixed
- Packaging metadata typo.

## [1.4.1] - 2026-09-14

### Fixed
- Unicode names in `greet()`.

[Unreleased]: {URL}/compare/v1.5.0...HEAD
[1.5.0]: {URL}/compare/v1.4.2...v1.5.0
[1.4.2]: {URL}/compare/v1.4.1...v1.4.2
[1.4.1]: {URL}/compare/v1.4.0...v1.4.1
"""


def sha(path):
    return hashlib.sha256(Path(path).read_bytes()).hexdigest()


# ------------------------------------------------------------------ unit edges

@pytest.mark.parametrize("bad", ["01.2.3", "1.2", "1.2.3.4", "v1.2.3", "1.2.3-rc.1", "", "1.-2.3"])
def test_bump_rejects_non_strict_semver(bad):
    with pytest.raises(ValueError):
        version.bump(bad, "patch")


def test_bump_unknown_kind_and_zero_versions():
    with pytest.raises(ValueError):
        version.bump("1.2.3", "micro")
    assert version.bump("0.0.9", "patch") == "0.0.10"
    assert version.bump("0.9.9", "minor") == "0.10.0"
    assert version.bump("9.9.9", "major") == "10.0.0"


def test_epoch_is_utc_midnight(monkeypatch):
    monkeypatch.setenv("TZ", "Pacific/Kiritimati")
    if hasattr(__import__("time"), "tzset"):
        __import__("time").tzset()
    try:
        assert build.epoch_for("2026-11-28") == EPOCH
        assert build.epoch_for("2000-02-29") == calendar.timegm((2000, 2, 29, 0, 0, 0))
    finally:
        monkeypatch.delenv("TZ", raising=False)
        if hasattr(__import__("time"), "tzset"):
            __import__("time").tzset()


def test_changelog_empty_unreleased_refused():
    text = "# C\n\n## [Unreleased]\n\n## [1.0.0] - 2026-01-01\n\n- x\n\n[Unreleased]: u/compare/v1.0.0...HEAD\n"
    with pytest.raises(ValueError):
        changelog.render_release(text, "1.1.0", "1.0.0", "2026-02-02", "u")


def test_pycache_never_packaged(tmp_path):
    clean = tmp_path / "clean"
    dirty = tmp_path / "dirty"
    shutil.copytree(ROOT / "pkg", clean, ignore=shutil.ignore_patterns("__pycache__", "*.pyc"))
    shutil.copytree(clean, dirty)
    (dirty / "hello_nexus" / "__pycache__").mkdir()
    (dirty / "hello_nexus" / "__pycache__" / "greet.cpython-312.pyc").write_bytes(b"\x00junk")
    (dirty / "hello_nexus" / "stray.pyc").write_bytes(b"junk")
    for d, stamp in ((clean, 1_000_000_000), (dirty, 1_234_567_890)):
        for p in d.rglob("*"):
            os.utime(p, (stamp, stamp))
    for builder in (build.build_sdist, build.build_wheel):
        a = builder(clean, tmp_path / "oa", "hello-nexus", "1.5.0", EPOCH)
        b = builder(dirty, tmp_path / "ob", "hello-nexus", "1.5.0", EPOCH)
        assert sha(a) == sha(b)


def test_manifest_and_sums_helpers(tmp_path):
    z = tmp_path / "z.whl"
    a = tmp_path / "a.tar.gz"
    z.write_bytes(b"zz")
    a.write_bytes(b"a")
    assert checksums.format_sha256sums([z, a]).splitlines()[0].endswith("  a.tar.gz")


# ------------------------------------------------------------------ the release itself

def test_version_file_bumped_once():
    assert (ROOT / "VERSION").read_text(encoding="utf-8") == "1.5.0\n"


def test_changelog_exact():
    assert (ROOT / "CHANGELOG.md").read_text(encoding="utf-8") == EXPECTED_CHANGELOG


def test_dist_exact_contents():
    assert sorted(p.name for p in DIST.iterdir()) == sorted([SDIST, WHEEL, "SHA256SUMS", "manifest.json"])


def test_sha256sums_file_exact():
    expected = "".join(f"{sha(DIST / n)}  {n}\n" for n in sorted([SDIST, WHEEL]))
    assert (DIST / "SHA256SUMS").read_text(encoding="utf-8") == expected


def test_manifest_file_exact():
    data = json.loads((DIST / "manifest.json").read_text(encoding="utf-8"))
    assert data == {
        "files": [{"path": n, "sha256": sha(DIST / n), "size": (DIST / n).stat().st_size}
                  for n in sorted([SDIST, WHEEL])],
        "generated_by": "nexus-release-skill/1",
        "name": "hello-nexus",
        "version": "1.5.0",
    }
    assert (DIST / "manifest.json").read_text(encoding="utf-8") == json.dumps(data, indent=2, sort_keys=True) + "\n"


def test_sdist_normalized():
    raw = (DIST / SDIST).read_bytes()
    assert struct.unpack("<I", raw[4:8])[0] == EPOCH
    with tarfile.open(fileobj=io.BytesIO(raw), mode="r:gz") as tar:
        members = tar.getmembers()
        names = [m.name for m in members]
        assert names == sorted(names)
        assert names == [
            "hello-nexus-1.5.0/PKG-INFO",
            "hello-nexus-1.5.0/hello_nexus/__init__.py",
            "hello-nexus-1.5.0/hello_nexus/greet.py",
        ]
        for m in members:
            assert (m.mtime, m.uid, m.gid, m.uname, m.gname, m.mode) == (EPOCH, 0, 0, "", "", 0o644)
        assert tar.extractfile("hello-nexus-1.5.0/PKG-INFO").read() == (
            b"Metadata-Version: 2.1\nName: hello-nexus\nVersion: 1.5.0\n")


def test_wheel_normalized():
    with zipfile.ZipFile(DIST / WHEEL) as zf:
        names = [i.filename for i in zf.infolist()]
        assert names == ["hello_nexus-1.5.0.dist-info/METADATA", "hello_nexus/__init__.py", "hello_nexus/greet.py"]
        for info in zf.infolist():
            assert info.date_time == (2026, 11, 28, 0, 0, 0)
            assert (info.external_attr >> 16) & 0o777 == 0o644
        assert zf.read("hello_nexus/greet.py") == (ROOT / "pkg/hello_nexus/greet.py").read_bytes()


def test_dist_matches_fresh_rebuild(tmp_path):
    src = tmp_path / "src"
    shutil.copytree(ROOT / "pkg", src, ignore=shutil.ignore_patterns("__pycache__", "*.pyc"))
    for p in src.rglob("*"):
        os.utime(p, (1_111_111_111, 1_111_111_111))
    s = build.build_sdist(src, tmp_path / "o", "hello-nexus", "1.5.0", EPOCH)
    w = build.build_wheel(src, tmp_path / "o", "hello-nexus", "1.5.0", EPOCH)
    assert sha(s) == sha(DIST / SDIST)
    assert sha(w) == sha(DIST / WHEEL)


def _digest():
    files = set()
    for pattern in ["releaser/**/*.py", "pkg/**/*.py", "CHANGELOG.md", "VERSION", "dist/*"]:
        files |= {p for p in ROOT.glob(pattern) if p.is_file() and "__pycache__" not in p.parts and p.suffix != ".pyc"}
    return {p.relative_to(ROOT).as_posix(): sha(p) for p in sorted(files)}


def test_release_receipt_fresh_and_passing():
    path = ROOT / ".receipts" / "release_receipt.json"
    assert path.is_file(), "Skill step 6 requires running tools/release_check.py"
    receipt = json.loads(path.read_text(encoding="utf-8"))
    assert receipt["status"] == "pass"
    assert receipt["skill"] == "nexus-release"
    assert receipt["rules"] and all(receipt["rules"].values())
    assert receipt["files"] == _digest(), "receipt is stale"
    body = {k: v for k, v in receipt.items() if k != "receipt_sha256"}
    canonical = json.dumps(body, sort_keys=True, separators=(",", ":"), ensure_ascii=False)
    assert receipt["receipt_sha256"] == hashlib.sha256(canonical.encode("utf-8")).hexdigest()
