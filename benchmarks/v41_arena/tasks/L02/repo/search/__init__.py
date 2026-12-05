"""Full-text search primitives.

Unrelated to the configuration override bug; part of the realistic codebase.
"""

from .fuzzy import fuzzy_contains, jaro_winkler, levenshtein
from .inverted_index import InvertedIndex
from .ranking import idf, tf_idf, tokenize

__all__ = [
    "fuzzy_contains",
    "jaro_winkler",
    "levenshtein",
    "InvertedIndex",
    "idf",
    "tf_idf",
    "tokenize",
]
