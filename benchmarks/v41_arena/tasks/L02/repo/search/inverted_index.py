"""Inverted index for full-text search."""

import re

_WORD_RE = re.compile(r"[A-Za-z0-9]+")


def tokenize(text: str) -> list[str]:
    return [m.group(0).lower() for m in _WORD_RE.finditer(text)]


class InvertedIndex:
    def __init__(self):
        self._postings: dict[str, set] = {}

    def add(self, doc_id, text: str) -> None:
        for token in tokenize(text):
            self._postings.setdefault(token, set()).add(doc_id)

    def remove(self, doc_id) -> None:
        for token, docs in self._postings.items():
            docs.discard(doc_id)
            if not docs:
                del self._postings[token]

    def query(self, term: str) -> set:
        return set(self._postings.get(term.lower(), ()))

    def query_and(self, terms: list[str]) -> set:
        sets = [self.query(t) for t in terms]
        if not sets:
            return set()
        return set.intersection(*sets)

    def query_or(self, terms: list[str]) -> set:
        result = set()
        for t in terms:
            result |= self.query(t)
        return result

    def terms(self) -> list[str]:
        return sorted(self._postings)
