"""TF-IDF ranking helpers."""

import math

from .inverted_index import tokenize


def idf(term: str, docs: list[str]) -> float:
    """Inverse document frequency for ``term`` across ``docs``."""
    n = len(docs)
    if n == 0:
        return 0.0
    containing = sum(1 for d in docs if term in set(tokenize(d)))
    if containing == 0:
        return 0.0
    return math.log(n / containing)


def tf(term: str, doc: str) -> float:
    tokens = tokenize(doc)
    if not tokens:
        return 0.0
    return tokens.count(term) / len(tokens)


def tf_idf(term: str, doc: str, docs: list[str]) -> float:
    return tf(term, doc) * idf(term, docs)


def rank(query: str, docs: list[str]) -> list[tuple[int, float]]:
    """Return ``(index, score)`` pairs sorted by relevance to ``query``."""
    terms = set(tokenize(query))
    scored = []
    for i, doc in enumerate(docs):
        score = sum(tf_idf(t, doc, docs) for t in terms)
        scored.append((i, score))
    return sorted(scored, key=lambda pair: (-pair[1], pair[0]))
