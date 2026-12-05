"""Simple whitespace-aware tokenizer."""

import re

_WORD_RE = re.compile(r"[A-Za-z0-9_]+")


def tokenize(text: str) -> list[str]:
    """Split ``text`` into lower-cased word tokens, dropping punctuation."""
    return [m.group(0).lower() for m in _WORD_RE.finditer(text)]


def token_frequency(text: str) -> dict[str, int]:
    freq: dict[str, int] = {}
    for token in tokenize(text):
        freq[token] = freq.get(token, 0) + 1
    return freq


def ngrams(tokens: list[str], n: int = 2) -> list[tuple[str, ...]]:
    if n <= 0:
        raise ValueError("n must be positive")
    return [tuple(tokens[i : i + n]) for i in range(len(tokens) - n + 1)]


def stopwords_removed(tokens: list[str], stopwords: set[str]) -> list[str]:
    return [t for t in tokens if t not in stopwords]
