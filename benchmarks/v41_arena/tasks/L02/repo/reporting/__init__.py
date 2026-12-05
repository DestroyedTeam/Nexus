"""Reporting and table formatting.

Unrelated to the configuration override bug; part of the realistic codebase.
"""

from .table import format_table, render_markdown_table
from .aggregate import aggregate, summarize

__all__ = ["format_table", "render_markdown_table", "aggregate", "summarize"]
