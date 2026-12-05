"""Adjacency-list graph."""

from collections import defaultdict, deque


class Graph:
    def __init__(self, directed: bool = False):
        self.directed = directed
        self._adj = defaultdict(list)

    def add_edge(self, src, dst, weight=1.0):
        self._adj[src].append((dst, weight))
        if not self.directed:
            self._adj[dst].append((src, weight))

    def nodes(self):
        seen = set(self._adj)
        for dst, _ in (d for edges in self._adj.values() for d in edges):
            seen.add(dst)
        return seen

    def neighbors(self, node):
        return list(self._adj.get(node, []))

    def edges(self):
        seen = set()
        for src, edges in self._adj.items():
            for dst, weight in edges:
                key = (min(src, dst), max(src, dst)) if not self.directed else (src, dst)
                if key in seen:
                    continue
                seen.add(key)
                yield src, dst, weight

    def has_path(self, src, dst) -> bool:
        return dst in self.reachable(src)

    def reachable(self, src):
        visited = {src}
        queue = deque([src])
        while queue:
            node = queue.popleft()
            for nxt, _ in self._adj[node]:
                if nxt not in visited:
                    visited.add(nxt)
                    queue.append(nxt)
        return visited
