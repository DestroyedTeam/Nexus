"""String helpers."""

import re

_CAMEL_RE = re.compile(r"(?<=[a-z0-9])(?=[A-Z])|(?<=[A-Z])(?=[A-Z][a-z])")


def camel_to_snake(name: str) -> str:
    """Convert ``CamelCase`` or ``camelCase`` to ``snake_case``."""
    if not name:
        return name
    first = re.sub(r"([A-Z]+)([A-Z][a-z])", r"\1_\2", name)
    second = re.sub(r"([a-z\d])([A-Z])", r"\1_\2", first)
    return second.replace("-", "_").lower()


def snake_to_camel(name: str) -> str:
    """Convert ``snake_case`` to ``camelCase``."""
    parts = name.split("_")
    if not parts:
        return name
    return parts[0] + "".join(p.title() for p in parts[1:])


def truncate(text: str, limit: int, ellipsis: str = "…") -> str:
    """Truncate ``text`` to ``limit`` characters, appending ``ellipsis``."""
    if limit <= 0:
        return ""
    if len(text) <= limit:
        return text
    return text[: max(0, limit - len(ellipsis))] + ellipsis


def slugify(text: str) -> str:
    """Turn arbitrary text into a URL-safe slug."""
    text = text.lower().strip()
    text = re.sub(r"[^a-z0-9]+", "-", text)
    return text.strip("-")


def indent_block(text: str, prefix: str = "    ") -> str:
    """Indent every non-empty line of ``text`` with ``prefix``."""
    return "\n".join(prefix + line if line.strip() else line for line in text.splitlines())


def split_commas(text: str) -> list[str]:
    """Split a comma-separated string, trimming whitespace and dropping empties."""
    return [part.strip() for part in text.split(",") if part.strip()]
