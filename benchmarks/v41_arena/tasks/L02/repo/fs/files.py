"""File helpers."""

import os
import pathlib


def ensure_dir(path: str) -> str:
    """Create ``path`` (and parents) if missing; return ``path``."""
    pathlib.Path(path).mkdir(parents=True, exist_ok=True)
    return path


def read_lines(path: str, strip: bool = True) -> list[str]:
    """Read a text file into a list of lines."""
    with open(path, "r", encoding="utf-8") as fh:
        lines = fh.read().splitlines()
    return [line.strip() for line in lines] if strip else lines


def list_files(root: str, pattern: str = "*", recursive: bool = False) -> list[str]:
    """List files under ``root`` matching ``pattern``."""
    root_path = pathlib.Path(root)
    iterator = root_path.rglob(pattern) if recursive else root_path.glob(pattern)
    return sorted(str(p) for p in iterator if p.is_file())


def read_text_safe(path: str, default: str = "") -> str:
    try:
        return pathlib.Path(path).read_text(encoding="utf-8")
    except OSError:
        return default


def file_size(path: str) -> int:
    return os.path.getsize(path)
