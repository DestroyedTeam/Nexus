"""Text processing utilities.

Unrelated to the configuration override bug; part of the realistic codebase.
"""

from .diff import diff_lines
from .template import render_template
from .tokenize import tokenize

__all__ = ["diff_lines", "render_template", "tokenize"]
