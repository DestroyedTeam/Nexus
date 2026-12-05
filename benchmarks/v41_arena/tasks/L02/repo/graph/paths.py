"""Dijkstra shortest path over a weighted adjacency-list graph."""

import heapq


def dijkstra(graph, source):
    """Return a dict of shortest distances from ``source`` to every node."""
    distances = {source: 0.0}
    queue = [(0.0, source)]
    while queue:
        dist, node = heapq.heappop(queue)
        if dist > distances.get(node, float("inf")):
            continue
        for nxt, weight in graph.neighbors(node):
            candidate = dist + weight
            if candidate < distances.get(nxt, float("inf")):
                distances[nxt] = candidate
                heapq.heappush(queue, (candidate, nxt))
    return distances
