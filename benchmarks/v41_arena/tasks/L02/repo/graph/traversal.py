"""Graph traversal helpers."""

from collections import deque


def bfs(graph, start):
    order = []
    visited = {start}
    queue = deque([start])
    while queue:
        node = queue.popleft()
        order.append(node)
        for nxt, _ in graph.neighbors(node):
            if nxt not in visited:
                visited.add(nxt)
                queue.append(nxt)
    return order


def dfs(graph, start):
    order = []
    visited = set()

    def visit(node):
        visited.add(node)
        order.append(node)
        for nxt, _ in graph.neighbors(node):
            if nxt not in visited:
                visit(nxt)

    visit(start)
    return order
