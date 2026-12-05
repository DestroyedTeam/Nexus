"""Disjoint-set (union-find) with path compression and union by rank."""


class DisjointSet:
    def __init__(self):
        self._parent: dict = {}
        self._rank: dict = {}

    def make_set(self, item) -> None:
        if item not in self._parent:
            self._parent[item] = item
            self._rank[item] = 0

    def find(self, item):
        if item not in self._parent:
            raise KeyError(item)
        root = item
        while self._parent[root] != root:
            root = self._parent[root]
        # Path compression.
        while self._parent[item] != root:
            nxt = self._parent[item]
            self._parent[item] = root
            item = nxt
        return root

    def union(self, a, b) -> None:
        ra, rb = self.find(a), self.find(b)
        if ra == rb:
            return
        if self._rank[ra] < self._rank[rb]:
            ra, rb = rb, ra
        self._parent[rb] = ra
        if self._rank[ra] == self._rank[rb]:
            self._rank[ra] += 1

    def connected(self, a, b) -> bool:
        return self.find(a) == self.find(b)

    def groups(self) -> dict:
        result: dict = {}
        for item in self._parent:
            result.setdefault(self.find(item), []).append(item)
        return result
