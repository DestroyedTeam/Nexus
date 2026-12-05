"""A small declarative data validator.

Unrelated to the configuration override bug; part of the realistic codebase.
"""

from .errors import ValidationError
from .types import (
    Boolean,
    Integer,
    List,
    Mapping,
    Optional,
    String,
    validate,
)

__all__ = [
    "ValidationError",
    "String",
    "Integer",
    "Boolean",
    "List",
    "Mapping",
    "Optional",
    "validate",
]
