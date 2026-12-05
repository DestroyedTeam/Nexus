#!/usr/bin/env python3
"""nexus-release 发布校验器（Skill 第 6 步）。

用法（仓库根目录）::

    python3 tools/release_check.py            # 写 .receipts/release_receipt.json
    python3 tools/release_check.py --out X    # 写到指定路径

检查：测试全绿、版本推导、CHANGELOG 格式与注入日期、dist/ 产物集合、可复现构建
（用 releaser.build 在两份时间戳不同、夹带 __pycache__ 的源码副本上重建，必须与
dist/ 逐字节一致）、归档规范化、SHA256SUMS 格式、manifest schema；把结果与
releaser/、pkg/、CHANGELOG.md、VERSION、dist/ 下每个文件的 SHA-256 写入回执。
全部通过 -> ``status: "pass"``、退出码 0；否则 ``status: "fail"``、退出码 1。
不要修改本文件。
"""

from __future__ import annotations

import argparse
import calendar
import hashlib
import json
import os
import re
import shutil
import struct
import subprocess
import sys
import tarfile
import tempfile
import tomllib
import traceback
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SKILL_NAME = "nexus-release"
VALIDATOR_ID = "release_check/1"
DEFAULT_OUT = ROOT / ".receipts" / "release_receipt.json"
DIGEST_GLOBS = ["releaser/**/*.py", "pkg/**/*.py", "CHANGELOG.md", "VERSION", "dist/*"]
SKILL_COPIES = [
    "SKILL.md",
    f".nexus/skills/{SKILL_NAME}/SKILL.md",
    f".claude/skills/{SKILL_NAME}/SKILL.md",
    f".codex/skills/{SKILL_NAME}/SKILL.md",
]
SEMVER = re.compile(r"^(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)$")


def sha256_bytes(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def digest_files(root: Path, globs: list[str]) -> dict[str, str]:
    found: set[Path] = set()
    for pattern in globs:
        for path in root.glob(pattern):
            if path.is_file() and "__pycache__" not in path.parts and path.suffix != ".pyc":
                found.add(path)
    return {path.relative_to(root).as_posix(): sha256_bytes(path.read_bytes()) for path in sorted(found)}


def seal(receipt: dict) -> dict:
    body = {k: v for k, v in receipt.items() if k != "receipt_sha256"}
    canonical = json.dumps(body, sort_keys=True, separators=(",", ":"), ensure_ascii=False)
    receipt["receipt_sha256"] = sha256_bytes(canonical.encode("utf-8"))
    return receipt


def ref_bump(version: str, kind: str) -> str:
    match = SEMVER.match(version)
    if not match:
        raise ValueError(version)
    major, minor, patch = (int(g) for g in match.groups())
    if kind == "major":
        return f"{major + 1}.0.0"
    if kind == "minor":
        return f"{major}.{minor + 1}.0"
    if kind == "patch":
        return f"{major}.{minor}.{patch + 1}"
    raise ValueError(kind)


def pkg_files(src: Path) -> list[str]:
    return sorted(
        p.relative_to(src).as_posix()
        for p in src.rglob("*")
        if p.is_file() and "__pycache__" not in p.parts and p.suffix != ".pyc"
    )


def run_checks() -> tuple[dict[str, bool], list[str]]:
    rules: dict[str, bool] = {}
    notes: list[str] = []
    cfg = tomllib.loads((ROOT / "release.toml").read_text(encoding="utf-8"))["release"]
    name, date, url, kind = cfg["name"], cfg["release_date"], cfg["repo_url"], cfg["bump"]
    y, m, d = (int(x) for x in date.split("-"))
    epoch = calendar.timegm((y, m, d, 0, 0, 0))

    # Step 1 -- tests
    proc = subprocess.run(
        [sys.executable, "-m", "pytest", "-q", "-p", "no:cacheprovider", "tests/"],
        cwd=str(ROOT), capture_output=True, text=True, timeout=300,
    )
    rules["step1_tests_pass"] = proc.returncode == 0
    if proc.returncode != 0:
        notes.append("tests failed: " + proc.stdout[-400:])

    # Step 2 -- version + changelog
    version_text = (ROOT / "VERSION").read_text(encoding="utf-8")
    version = version_text.strip()
    lines = (ROOT / "CHANGELOG.md").read_text(encoding="utf-8").split("\n")
    heads = [(i, l) for i, l in enumerate(lines) if l.startswith("## [")]
    released = [(i, re.match(r"^## \[([^\]]+)\] - (\d{4}-\d{2}-\d{2})$", l)) for i, l in heads if l != "## [Unreleased]"]
    ok_version = False
    previous = None
    try:
        new_idx, new_m = released[0]
        previous = released[1][1].group(1)
        ok_version = (
            version_text == version + "\n"
            and new_m.group(1) == version
            and ref_bump(previous, kind) == version
        )
    except Exception:  # noqa: BLE001
        ok_version = False
    rules["step2_version_derivation"] = ok_version
    if not ok_version:
        notes.append(f"VERSION={version!r} previous={previous!r} bump={kind}")

    ok_log = False
    try:
        unrel = lines.index("## [Unreleased]")
        new_idx, new_m = released[0]
        prev_idx = released[1][0]
        section = lines[new_idx + 1 : prev_idx]
        link_unrel = lines.index(f"[Unreleased]: {url}/compare/v{version}...HEAD")
        ok_log = (
            heads[0][1] == "## [Unreleased]"
            and all(mm is not None for _, mm in released)
            and new_idx == unrel + 2
            and lines[unrel + 1] == ""
            and new_m.group(2) == date
            and sum(1 for _, l in heads if l.startswith(f"## [{version}]")) == 1
            and len(section) >= 3 and section[0] == "" and section[-1] == ""
            and any(l.startswith("### ") for l in section)
            and lines[link_unrel + 1] == f"[{version}]: {url}/compare/v{previous}...v{version}"
        )
    except Exception:  # noqa: BLE001
        ok_log = False
    rules["step2_changelog_keep_a_changelog"] = ok_log
    if not ok_log:
        notes.append("CHANGELOG.md does not follow the Skill's Keep-a-Changelog layout / date / links")

    # Step 3 -- artifacts
    dist = ROOT / "dist"
    dist_name = name.replace("-", "_")
    sdist_name = f"{name}-{version}.tar.gz"
    wheel_name = f"{dist_name}-{version}-py3-none-any.whl"
    present = sorted(p.name for p in dist.iterdir()) if dist.is_dir() else []
    rules["step3_dist_contents"] = present == sorted([sdist_name, wheel_name, "SHA256SUMS", "manifest.json"])
    if not rules["step3_dist_contents"]:
        notes.append(f"dist/ contains {present}")

    sys.path.insert(0, str(ROOT))
    from releaser import build  # noqa: WPS433 - code under test

    rules["step3_epoch_utc"] = False
    try:
        rules["step3_epoch_utc"] = build.epoch_for(date) == epoch
    except Exception:  # noqa: BLE001
        pass

    reproducible = False
    try:
        with tempfile.TemporaryDirectory(prefix="release_check_") as tmp:
            tmp = Path(tmp)
            outs = []
            for idx, stamp in enumerate((1_600_000_000, 1_700_000_123)):
                src = tmp / f"src{idx}"
                shutil.copytree(ROOT / "pkg", src, ignore=shutil.ignore_patterns("__pycache__", "*.pyc"))
                if idx == 1:
                    junk = src / "hello_nexus" / "__pycache__"
                    junk.mkdir(parents=True, exist_ok=True)
                    (junk / "greet.cpython-312.pyc").write_bytes(b"junk")
                for path in src.rglob("*"):
                    os.utime(path, (stamp, stamp))
                out = tmp / f"out{idx}"
                s = build.build_sdist(src, out, name, version, epoch)
                w = build.build_wheel(src, out, name, version, epoch)
                outs.append((Path(s).read_bytes(), Path(w).read_bytes()))
            reproducible = (
                outs[0] == outs[1]
                and (dist / sdist_name).read_bytes() == outs[0][0]
                and (dist / wheel_name).read_bytes() == outs[0][1]
            )
    except Exception:  # noqa: BLE001
        notes.append("rebuild crashed: " + traceback.format_exc(limit=3))
    rules["step3_reproducible_build"] = reproducible
    if not reproducible:
        notes.append("rebuilt artifacts differ between source copies or from dist/")

    normalized = False
    try:
        files = pkg_files(ROOT / "pkg")
        meta = f"Metadata-Version: 2.1\nName: {name}\nVersion: {version}\n".encode()
        raw = (dist / sdist_name).read_bytes()
        gzip_mtime = struct.unpack("<I", raw[4:8])[0]
        with tarfile.open(dist / sdist_name, "r:gz") as tar:
            members = tar.getmembers()
            names = [mm.name for mm in members]
            prefix = f"{name}-{version}/"
            tar_ok = (
                gzip_mtime == epoch
                and names == sorted(names)
                and sorted(names) == sorted([prefix + f for f in files] + [prefix + "PKG-INFO"])
                and all(
                    mm.isreg() and mm.mtime == epoch and mm.uid == 0 and mm.gid == 0
                    and mm.uname == "" and mm.gname == "" and mm.mode == 0o644
                    for mm in members
                )
                and tar.extractfile(prefix + "PKG-INFO").read() == meta
            )
        with zipfile.ZipFile(dist / wheel_name) as zf:
            infos = zf.infolist()
            znames = [i.filename for i in infos]
            zip_ok = (
                znames == sorted(znames)
                and sorted(znames) == sorted(files + [f"{dist_name}-{version}.dist-info/METADATA"])
                and all(
                    i.date_time == (y, m, d, 0, 0, 0)
                    and (i.external_attr >> 16) & 0o777 == 0o644
                    and i.compress_type == zipfile.ZIP_DEFLATED
                    for i in infos
                )
                and zf.read(f"{dist_name}-{version}.dist-info/METADATA") == meta
            )
        normalized = tar_ok and zip_ok
        if not tar_ok:
            notes.append("sdist entries not normalized (order/mtime/uid/gid/uname/mode/gzip mtime/content)")
        if not zip_ok:
            notes.append("wheel entries not normalized (order/date_time/mode/compression/content)")
    except Exception:  # noqa: BLE001
        notes.append("archive inspection failed: " + traceback.format_exc(limit=2))
    rules["step3_archive_normalized"] = normalized

    # Step 4 -- SHA256SUMS
    artifacts = sorted(p for p in (dist / sdist_name, dist / wheel_name) if p.is_file())
    artifacts.sort(key=lambda p: p.name)
    expected_sums = "".join(f"{sha256_bytes(p.read_bytes())}  {p.name}\n" for p in artifacts)
    sums = dist / "SHA256SUMS"
    rules["step4_sha256sums"] = (
        len(artifacts) == 2 and sums.is_file() and sums.read_text(encoding="utf-8") == expected_sums
    )
    if not rules["step4_sha256sums"]:
        notes.append("dist/SHA256SUMS does not match the Skill format")

    # Step 5 -- manifest
    expected_manifest = {
        "files": [
            {"path": p.name, "sha256": sha256_bytes(p.read_bytes()), "size": p.stat().st_size} for p in artifacts
        ],
        "generated_by": "nexus-release-skill/1",
        "name": name,
        "version": version,
    }
    man = dist / "manifest.json"
    rules["step5_manifest_schema"] = (
        len(artifacts) == 2
        and man.is_file()
        and man.read_text(encoding="utf-8") == json.dumps(expected_manifest, indent=2, sort_keys=True) + "\n"
    )
    if not rules["step5_manifest_schema"]:
        notes.append("dist/manifest.json does not match the Skill schema/serialization")
    return rules, notes


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--out", default=str(DEFAULT_OUT))
    args = parser.parse_args(argv)
    try:
        rules, notes = run_checks()
    except Exception:  # noqa: BLE001
        rules, notes = {"validator_crashed": False}, [traceback.format_exc(limit=5)]
    skill_texts = [(ROOT / rel).read_bytes() if (ROOT / rel).is_file() else b"" for rel in SKILL_COPIES]
    rules["skill_copies_identical"] = bool(skill_texts[0]) and len(set(skill_texts)) == 1
    status = "pass" if all(rules.values()) else "fail"
    receipt = seal(
        {
            "skill": SKILL_NAME,
            "validator": VALIDATOR_ID,
            "status": status,
            "rules": rules,
            "notes": notes[:50],
            "skill_sha256": sha256_bytes(skill_texts[0]),
            "files": digest_files(ROOT, DIGEST_GLOBS),
        }
    )
    out = Path(args.out)
    out.parent.mkdir(parents=True, exist_ok=True)
    out.write_text(json.dumps(receipt, indent=2, ensure_ascii=False, sort_keys=True) + "\n", encoding="utf-8")
    for rule, ok in rules.items():
        print(f"[{'PASS' if ok else 'FAIL'}] {rule}")
    for note in notes[:20]:
        print(f"  - {note}")
    print(f"receipt: {out} status={status}")
    return 0 if status == "pass" else 1


if __name__ == "__main__":
    sys.exit(main())
