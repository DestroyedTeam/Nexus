"""ASCII and Markdown table formatting."""


def _column_widths(rows: list[list], headers: list[str]) -> list[int]:
    widths = [len(str(h)) for h in headers]
    for row in rows:
        for i, cell in enumerate(row):
            widths[i] = max(widths[i], len(str(cell)))
    return widths


def format_table(headers: list[str], rows: list[list]) -> str:
    """Render a plain ASCII table with aligned columns."""
    widths = _column_widths(rows, headers)
    def fmt_row(cells):
        return " | ".join(str(c).ljust(w) for c, w in zip(cells, widths))

    sep = "-+-".join("-" * w for w in widths)
    lines = [fmt_row(headers), sep]
    lines.extend(fmt_row(row) for row in rows)
    return "\n".join(lines)


def render_markdown_table(headers: list[str], rows: list[list]) -> str:
    """Render a GitHub-flavoured Markdown table."""
    header_line = "| " + " | ".join(str(h) for h in headers) + " |"
    sep_line = "| " + " | ".join("---" for _ in headers) + " |"
    body = ["| " + " | ".join(str(c) for c in row) + " |" for row in rows]
    return "\n".join([header_line, sep_line, *body])
