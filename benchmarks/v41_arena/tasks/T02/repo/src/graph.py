"""Dependency graph with validation and cycle analysis.

Contract
--------
``Task(name, priority=0, deps=())`` -- one unit of work.  ``deps`` lists the
names of tasks that must run *before* this one.

``DepGraph.from_tasks(tasks)``
    * Two tasks with the same name -> :class:`DuplicateTaskError`.
    * Every dependency must name a declared task; otherwise
      :class:`UnknownDependencyError` is raised (``.task`` = the dependent,
      ``.dependency`` = the missing name) for the first offender in task
      order, then dependency order.  Undeclared names are never added
      implicitly.
    * Repeated entries in ``deps`` describe the *same* dependency: they are
      counted once everywhere (edges, in-degree, predecessors).
    * A task listing itself in ``deps`` is a *self-loop*.  Building the graph
      succeeds, but the self-loop is a cycle (see below) and the task can
      never be scheduled.

    Edges point from dependency to dependent: ``b in a.deps`` gives the edge
    ``b -> a`` ("b runs before a").

Queries
    ``nodes`` (names, ascending), ``priority(name)``, ``successors(name)``
    (dependents, ascending), ``predecessors(name)`` (distinct dependencies,
    ascending), ``in_degree(name)`` (number of distinct dependencies,
    a self-loop counts as one).

``find_cycles() -> list[list[str]]``
    Every strongly connected component that contains a cycle -- size >= 2, or
    size 1 with a self-loop -- as an ascending list of names.  The outer list
    is sorted by each component's first name.  All such components must be
    reported, whether or not they are reachable from a node without
    dependencies.  Acyclic graph -> ``[]``.  Must work on graphs with tens of
    thousands of nodes and arbitrarily long chains (no recursion-depth
    limits).

``cycle_path(component) -> list[str]``
    Canonical witness cycle for one component returned by ``find_cycles``:
    breadth-first search from ``s = min(component)`` following edges whose
    both ends lie in the component, visiting successors in ascending name
    order; the first examined edge ``u -> s`` closes the cycle and the result
    is the BFS-tree path ``[s, ..., u, s]`` (i.e. a *shortest* cycle through
    ``s``, ties broken by BFS order).  A self-loop gives ``[s, s]``.
"""

from __future__ import annotations

from dataclasses import dataclass
from typing import Iterable


class GraphError(Exception):
    """Base class for planner errors."""


class DuplicateTaskError(GraphError):
    def __init__(self, task: str) -> None:
        super().__init__(f"duplicate task: {task}")
        self.task = task


class UnknownDependencyError(GraphError):
    def __init__(self, task: str, dependency: str) -> None:
        super().__init__(f"{task} depends on undeclared task {dependency}")
        self.task = task
        self.dependency = dependency


class CycleError(GraphError):
    """Raised by the scheduler; ``cycles``/``paths`` mirror ``find_cycles``."""

    def __init__(self, cycles: list[list[str]], paths: list[list[str]]) -> None:
        super().__init__(f"dependency cycle(s): {cycles}")
        self.cycles = cycles
        self.paths = paths


@dataclass(frozen=True)
class Task:
    name: str
    priority: int = 0
    deps: tuple[str, ...] = ()


class DepGraph:
    def __init__(self) -> None:
        self._priority: dict[str, int] = {}
        self._succ: dict[str, set[str]] = {}
        self._pred: dict[str, set[str]] = {}
        self._indeg: dict[str, int] = {}

    # ----------------------------------------------------------- construction
    @classmethod
    def from_tasks(cls, tasks: Iterable[Task]) -> "DepGraph":
        tasks = list(tasks)
        graph = cls()
        for task in tasks:
            if task.name in graph._priority:
                raise DuplicateTaskError(task.name)
            graph._add_node(task.name, task.priority)
        for task in tasks:
            for dep in task.deps:
                if dep == task.name:
                    continue
                if dep not in graph._priority:
                    graph._add_node(dep, 0)
                graph._add_edge(dep, task.name)
        return graph

    def _add_node(self, name: str, priority: int) -> None:
        self._priority[name] = int(priority)
        self._succ[name] = set()
        self._pred[name] = set()
        self._indeg[name] = 0

    def _add_edge(self, src: str, dst: str) -> None:
        self._succ[src].add(dst)
        self._pred[dst].add(src)
        self._indeg[dst] += 1

    # ---------------------------------------------------------------- queries
    @property
    def nodes(self) -> list[str]:
        return sorted(self._priority)

    def priority(self, name: str) -> int:
        return self._priority[name]

    def successors(self, name: str) -> list[str]:
        return sorted(self._succ[name])

    def predecessors(self, name: str) -> list[str]:
        return sorted(self._pred[name])

    def in_degree(self, name: str) -> int:
        return self._indeg[name]

    # --------------------------------------------------------- cycle analysis
    def find_cycles(self) -> list[list[str]]:
        index: dict[str, int] = {}
        low: dict[str, int] = {}
        on_stack: set[str] = set()
        stack: list[str] = []
        components: list[list[str]] = []
        counter = [0]

        def strongconnect(v: str) -> None:
            index[v] = low[v] = counter[0]
            counter[0] += 1
            stack.append(v)
            on_stack.add(v)
            for w in self.successors(v):
                if w not in index:
                    strongconnect(w)
                    low[v] = min(low[v], low[w])
                elif w in on_stack:
                    low[v] = min(low[v], index[w])
            if low[v] == index[v]:
                component = []
                while True:
                    w = stack.pop()
                    on_stack.discard(w)
                    component.append(w)
                    if w == v:
                        break
                if len(component) > 1:
                    components.append(sorted(component))

        roots = [name for name in self.nodes if self._indeg[name] == 0]
        for root in roots:
            if root not in index:
                strongconnect(root)
        return sorted(components, key=lambda comp: comp[0])

    def cycle_path(self, component: Iterable[str]) -> list[str]:
        members = set(component)
        start = min(members)
        path = [start]
        seen = {start}
        node = start
        while True:
            nxt = [v for v in self.successors(node) if v in members]
            if start in nxt:
                return path + [start]
            fresh = [v for v in nxt if v not in seen]
            node = fresh[0]
            seen.add(node)
            path.append(node)
