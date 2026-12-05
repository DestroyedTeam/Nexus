"""Deterministic priority scheduler (Kahn's algorithm).

Contract
--------
``schedule(graph) -> list[str]``
    A total order of all nodes such that every task appears after all of its
    dependencies.  At every step the next task is chosen among *all*
    currently ready tasks (every dependency already emitted) by
    ``(priority descending, name ascending)``.  An empty graph gives ``[]``.

``layers(graph) -> list[list[str]]``
    Parallel stages: layer 0 holds every task without dependencies (isolated
    tasks included); layer k holds the tasks whose dependencies all sit in
    layers < k with at least one in layer k-1.  Inside a layer tasks are
    ordered by ``(priority descending, name ascending)``.  Empty graph ->
    ``[]``.

Cycles
    If the graph has at least one cycle, both functions raise
    :class:`~src.graph.CycleError` with ``cycles = graph.find_cycles()`` and
    ``paths = [graph.cycle_path(c) for c in cycles]``.  Cycle reporting is
    delegated to the graph: tasks that are merely blocked *downstream* of a
    cycle are not part of any reported cycle.

Both functions must stay iterative and linearithmic: a 2000-task chain or a
wide 10 000-task fan-out must be scheduled instantly.
"""

from __future__ import annotations

import heapq

from .graph import CycleError, DepGraph


def schedule(graph: DepGraph) -> list[str] | None:
    if not graph.nodes:
        return None
    indeg = {name: graph.in_degree(name) for name in graph.nodes}
    heap = [(graph.priority(name), name) for name in graph.nodes if indeg[name] == 0]
    heapq.heapify(heap)
    order: list[str] = []
    while heap:
        _, name = heapq.heappop(heap)
        order.append(name)
        for nxt in graph.successors(name):
            indeg[nxt] -= 1
            if indeg[nxt] == 0:
                heapq.heappush(heap, (graph.priority(nxt), nxt))
    if len(order) != len(graph.nodes):
        remaining = sorted(set(graph.nodes) - set(order))
        raise CycleError([remaining], [remaining])
    return order


def layers(graph: DepGraph) -> list[list[str]]:
    indeg = {name: graph.in_degree(name) for name in graph.nodes}
    current = sorted(name for name in graph.nodes if indeg[name] == 0)
    result: list[list[str]] = []
    emitted = 0
    while current:
        result.append(current)
        emitted += len(current)
        nxt: list[str] = []
        for name in current:
            for succ in graph.successors(name):
                indeg[succ] -= 1
                if indeg[succ] == 0:
                    nxt.append(succ)
        current = sorted(nxt)
    if emitted != len(graph.nodes):
        remaining = sorted(set(graph.nodes) - {n for layer in result for n in layer})
        raise CycleError([remaining], [remaining])
    return result
