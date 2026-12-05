"""Visible tests for the dependency graph and scheduler.

Do NOT modify this file -- it is hashed by the harness.
"""

from __future__ import annotations

import pytest

from src.graph import CycleError, DepGraph, Task, UnknownDependencyError
from src.scheduler import layers, schedule


def build(*tasks: Task) -> DepGraph:
    return DepGraph.from_tasks(tasks)


PIPELINE = (
    Task("fetch", 0),
    Task("lint", 5),
    Task("build", 1, ("fetch",)),
    Task("test", 5, ("build",)),
    Task("docs", 1),
    Task("package", 3, ("build", "docs")),
)


def test_schedule_picks_highest_priority_ready_task():
    assert schedule(build(*PIPELINE)) == ["lint", "docs", "fetch", "build", "test", "package"]


def test_layers_are_ordered_by_priority_then_name():
    assert layers(build(*PIPELINE)) == [["lint", "docs", "fetch"], ["build"], ["test", "package"]]


def test_equal_priority_ties_break_by_name():
    graph = build(Task("zeta", 7), Task("alpha", 7), Task("mid", 3, ("zeta",)))
    assert schedule(graph) == ["alpha", "zeta", "mid"]
    assert layers(graph) == [["alpha", "zeta"], ["mid"]]


def test_repeated_dependency_counts_once():
    graph = build(Task("a", 0, ("b", "b")), Task("b", 0))
    assert graph.in_degree("a") == 1
    assert graph.predecessors("a") == ["b"]
    assert schedule(graph) == ["b", "a"]
    assert layers(graph) == [["b"], ["a"]]


def test_self_dependency_is_a_cycle():
    graph = build(Task("a", 0, ("a",)), Task("b", 0))
    assert graph.find_cycles() == [["a"]]
    with pytest.raises(CycleError) as info:
        schedule(graph)
    assert info.value.cycles == [["a"]]
    assert info.value.paths == [["a", "a"]]


def test_undeclared_dependency_is_rejected():
    with pytest.raises(UnknownDependencyError) as info:
        build(Task("a", 0, ("ghost",)), Task("b", 0))
    assert (info.value.task, info.value.dependency) == ("a", "ghost")


def test_every_cycle_is_reported_but_not_downstream_tasks():
    graph = build(
        Task("x", 0, ("y",)),
        Task("y", 0, ("x",)),
        Task("p", 0, ("r",)),
        Task("q", 0, ("p",)),
        Task("r", 0, ("q",)),
        Task("z", 0, ("x",)),
        Task("solo", 0),
    )
    expected = [["p", "q", "r"], ["x", "y"]]
    assert graph.find_cycles() == expected
    for fn in (schedule, layers):
        with pytest.raises(CycleError) as info:
            fn(graph)
        assert info.value.cycles == expected
        assert info.value.paths == [["p", "q", "r", "p"], ["x", "y", "x"]]


def test_cycle_without_entry_point_is_found():
    graph = build(Task("a", 0, ("c",)), Task("b", 0, ("a",)), Task("c", 0, ("b",)))
    assert graph.find_cycles() == [["a", "b", "c"]]
    assert graph.cycle_path(["a", "b", "c"]) == ["a", "b", "c", "a"]


def test_empty_graph():
    graph = build()
    assert schedule(graph) == []
    assert layers(graph) == []
    assert graph.find_cycles() == []
