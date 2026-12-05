"""Path helpers."""

import os
import posixpath


def normalize_path(path: str) -> str:
    """Normalize a path (collapse ``.``/``..`` and duplicate slashes)."""
    return posixpath.normpath(path.replace(os.sep, "/"))


def filename(path: str) -> str:
    """Return the base name without its extension."""
    base = posixpath.basename(path)
    return posixpath.splitext(base)[0]


def extension(path: str) -> str:
    """Return the extension (without the dot), lower-cased."""
    base = posixpath.basename(path)
    ext = posixpath.splitext(base)[1]
    return ext.lstrip(".").lower()


def safe_join(root: str, *parts) -> str:
    """Join ``parts`` onto ``root``, refusing to escape ``root``."""
    result = posixpath.normpath(posixpath.join(root, *parts))
    if result != root and not result.startswith(root.rstrip("/") + "/"):
        raise ValueError(f"path escapes root: {result}")
    return result


def is_hidden(path: str) -> bool:
    return posixpath.basename(path).startswith(".")
