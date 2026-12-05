"""A tiny template engine (variable interpolation only)."""

import re

_VAR_RE = re.compile(r"\{\{\s*([A-Za-z_][A-Za-z0-9_.]*)\s*\}\}")


def _resolve(context: dict, path: str, default=None):
    cur = context
    for part in path.split("."):
        if not isinstance(cur, dict) or part not in cur:
            return default
        cur = cur[part]
    return cur


def render_template(template: str, context: dict) -> str:
    """Render ``{{ var.path }}`` placeholders from ``context``."""
    def replace(match):
        path = match.group(1)
        value = _resolve(context, path, "")
        return str(value)

    return _VAR_RE.sub(replace, template)


def template_variables(template: str) -> list[str]:
    """Return the variable paths referenced in ``template`` (in order)."""
    return [m.group(1) for m in _VAR_RE.finditer(template)]
