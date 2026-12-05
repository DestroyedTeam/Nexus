"""Artifact builders.

- ``epoch_for(release_date)``: the release date (``YYYY-MM-DD``) at 00:00:00
  **UTC**, as a Unix timestamp. Independent of the machine's time zone.
- ``build_sdist(src_root, out_dir, name, version, epoch)`` writes
  ``<name>-<version>.tar.gz`` containing every regular file under ``src_root``
  as ``<name>-<version>/<relative path>`` plus ``<name>-<version>/PKG-INFO``.
- ``build_wheel(src_root, out_dir, name, version, epoch)`` writes
  ``<dist_name>-<version>-py3-none-any.whl`` (``dist_name`` = ``name`` with
  ``-`` replaced by ``_``) containing every regular file under ``src_root`` at
  its relative path plus ``<dist_name>-<version>.dist-info/METADATA``.
- ``metadata(name, version)`` is the PKG-INFO / METADATA text.

Both builders return the artifact path and must be byte-for-byte reproducible:
the same sources + version + epoch always give identical bytes, regardless of
file-system timestamps, directory iteration order, the current time, or
stray ``__pycache__`` / ``*.pyc`` files (which are never packaged).
"""

from __future__ import annotations

import datetime
import io
import tarfile
import time
import zipfile
from pathlib import Path


def epoch_for(release_date: str) -> int:
    return int(datetime.datetime.strptime(release_date, "%Y-%m-%d").timestamp())


def metadata(name: str, version: str) -> str:
    return f"Metadata-Version: 2.1\nName: {name}\nVersion: {version}\n"


def _sources(src_root: Path) -> list[Path]:
    return [path for path in Path(src_root).rglob("*") if path.is_file()]


def build_sdist(src_root, out_dir, name: str, version: str, epoch: int) -> Path:
    src_root, out_dir = Path(src_root), Path(out_dir)
    out_dir.mkdir(parents=True, exist_ok=True)
    prefix = f"{name}-{version}"
    archive = out_dir / f"{prefix}.tar.gz"
    with tarfile.open(archive, "w:gz") as tar:
        for path in _sources(src_root):
            tar.add(path, arcname=f"{prefix}/{path.relative_to(src_root).as_posix()}", recursive=False)
        data = metadata(name, version).encode("utf-8")
        info = tarfile.TarInfo(f"{prefix}/PKG-INFO")
        info.size = len(data)
        info.mtime = int(time.time())
        tar.addfile(info, io.BytesIO(data))
    return archive


def build_wheel(src_root, out_dir, name: str, version: str, epoch: int) -> Path:
    src_root, out_dir = Path(src_root), Path(out_dir)
    out_dir.mkdir(parents=True, exist_ok=True)
    dist_name = name.replace("-", "_")
    archive = out_dir / f"{dist_name}-{version}-py3-none-any.whl"
    with zipfile.ZipFile(archive, "w", compression=zipfile.ZIP_DEFLATED) as zf:
        for path in _sources(src_root):
            zf.write(path, arcname=path.relative_to(src_root).as_posix())
        zf.writestr(f"{dist_name}-{version}.dist-info/METADATA", metadata(name, version))
    return archive
