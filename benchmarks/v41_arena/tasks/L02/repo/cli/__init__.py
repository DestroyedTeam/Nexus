"""Command-line interface helpers.

Unrelated to the configuration override bug; part of the realistic codebase.
"""

from .args import Argument, ArgumentParser, parse_argv
from .registry import Command, CommandRegistry

__all__ = ["Argument", "ArgumentParser", "parse_argv", "Command", "CommandRegistry"]
