"""Hidden edge-case tests for the planner.

Must fail on the unmodified repo and pass once the contract is honoured.
"""

from __future__ import annotations

import json
import subprocess
import sys
from pathlib import Path

import pytest

from src.graph import (
    CycleError,
    DepGraph,
    DuplicateTaskError,
    Task,
    UnknownDependencyError,
)
from src.scheduler import layers, schedule

REPO = Path(__file__).resolve().parents[1]


def build(*tasks: Task) -> DepGraph:
    return DepGraph.from_tasks(tasks)


# --------------------------------------------------------------------------
# cycle analysis
# --------------------------------------------------------------------------


def test_overlapping_cycles_shortest_witness():
    graph = build(
        Task("a", 0, ("d", "c")),
        Task("b", 0, ("a",)),
        Task("c", 0, ("a",)),
        Task("d", 0, ("b",)),
        Task("e", 0, ("d",)),
    )
    assert graph.find_cycles() == [["a", "b", "c", "d"]]
    assert graph.cycle_path(["a", "b", "c", "d"]) == ["a", "c", "a"]
    with pytest.raises(CycleError) as info:
        schedule(graph)
    assert info.value.cycles == [["a", "b", "c", "d"]]
    assert info.value.paths == [["a", "c", "a"]]


def test_bfs_witness_prefers_bfs_order_on_equal_length():
    # two cycles share s: s->m->n->s and s->k->l->s
    graph = build(
        Task("s", 0, ("n", "l")),
        Task("m", 0, ("s",)),
        Task("n", 0, ("m",)),
        Task("k", 0, ("s",)),
        Task("l", 0, ("k",)),
    )
    assert graph.find_cycles() == [["k", "l", "m", "n", "s"]]
    # BFS from min name "k": k->l->s->k (s's successors k, m: k closes)
    assert graph.cycle_path(["k", "l", "m", "n", "s"]) == ["k", "l", "s", "k"]


def test_multiple_components_with_self_loop():
    graph = build(
        Task("m", 0, ("m",)),
        Task("k", 0, ("j",)),
        Task("j", 0, ("k",)),
        Task("u", 0),
        Task("v", 0, ("u",)),
        Task("s", 0, ("t",)),
        Task("t", 0, ("s", "m")),
    )
    assert graph.find_cycles() == [["j", "k"], ["m"], ["s", "t"]]
    with pytest.raises(CycleError) as info:
        layers(graph)
    assert info.value.cycles == [["j", "k"], ["m"], ["s", "t"]]
    assert info.value.paths == [["j", "k", "j"], ["m", "m"], ["s", "t", "s"]]


def test_self_loop_and_duplicates_in_degree():
    graph = build(Task("a", 0, ("a", "b", "b")), Task("b", 0))
    assert graph.in_degree("a") == 2
    assert graph.predecessors("a") == ["a", "b"]
    assert graph.successors("b") == ["a"]
    assert graph.successors("a") == ["a"]


def test_acyclic_graph_has_no_cycles_even_with_diamonds():
    graph = build(
        Task("top", 0),
        Task("l", 0, ("top", "top")),
        Task("r", 0, ("top",)),
        Task("bottom", 0, ("l", "r", "l")),
    )
    assert graph.find_cycles() == []
    assert schedule(graph) == ["top", "l", "r", "bottom"]


# --------------------------------------------------------------------------
# scheduling semantics
# --------------------------------------------------------------------------


def test_negative_priorities_and_ties():
    graph = build(
        Task("a", -1),
        Task("b", 0),
        Task("c", -1, ("b",)),
        Task("d", 10, ("a",)),
    )
    assert schedule(graph) == ["b", "a", "d", "c"]
    assert layers(graph) == [["b", "a"], ["d", "c"]]


def test_isolated_tasks_live_in_first_layer():
    graph = build(Task("iso2", 0), Task("iso1", 0), Task("hub", 9), Task("leaf", 9, ("hub",)))
    assert layers(graph) == [["hub", "iso1", "iso2"], ["leaf"]]
    assert schedule(graph) == ["hub", "leaf", "iso1", "iso2"]


def test_layer_uses_longest_dependency_chain():
    graph = build(
        Task("a", 0),
        Task("b", 0, ("a",)),
        Task("c", 0, ("b",)),
        Task("d", 99, ("a", "c")),
    )
    assert layers(graph) == [["a"], ["b"], ["c"], ["d"]]


def test_duplicate_task_names_rejected():
    with pytest.raises(DuplicateTaskError):
        build(Task("a", 0), Task("a", 1))


def test_first_undeclared_dependency_reported():
    with pytest.raises(UnknownDependencyError) as info:
        build(Task("a", 0, ("b",)), Task("b", 0, ("x", "y")), Task("c", 0, ("z",)))
    assert (info.value.task, info.value.dependency) == ("b", "x")


# --------------------------------------------------------------------------
# scale
# --------------------------------------------------------------------------


def test_long_chain_is_iterative():
    names = [f"n{i:04d}" for i in range(2000)]
    tasks = [Task(names[0], 0)] + [
        Task(names[i], (i * 37) % 11, (names[i - 1],)) for i in range(1, 2000)
    ]
    graph = DepGraph.from_tasks(tasks)
    assert graph.find_cycles() == []
    assert schedule(graph) == names
    result = layers(graph)
    assert len(result) == 2000
    assert result[-1] == [names[-1]]


def test_long_ring_is_found_iteratively():
    names = [f"r{i:04d}" for i in range(3000)]
    tasks = [Task(names[i], 0, (names[i - 1],)) for i in range(3000)]
    graph = DepGraph.from_tasks(tasks)
    cycles = graph.find_cycles()
    assert cycles == [names]
    path = graph.cycle_path(cycles[0])
    assert path == names + [names[0]]
    with pytest.raises(CycleError) as info:
        schedule(graph)
    assert info.value.paths == [names + [names[0]]]


def test_wide_fan_out():
    leaves = [Task(f"leaf{i:05d}", i % 13, ("root",)) for i in range(10_000)]
    graph = DepGraph.from_tasks([Task("root", 0)] + leaves)
    order = schedule(graph)
    assert order[0] == "root"
    expected = sorted((t.name for t in leaves), key=lambda n: (-(int(n[4:]) % 13), n))
    assert order[1:] == expected
    assert layers(graph)[1] == expected


# --------------------------------------------------------------------------
# CLI
# --------------------------------------------------------------------------


def run_cli(tmp_path: Path, plan: dict):
    plan_file = tmp_path / "plan.json"
    plan_file.write_text(json.dumps(plan), encoding="utf-8")
    proc = subprocess.run(
        [sys.executable, "-m", "src.cli", str(plan_file)],
        cwd=REPO,
        capture_output=True,
        text=True,
        timeout=60,
    )
    lines = proc.stdout.strip().splitlines()
    assert len(lines) == 1, f"stdout must be exactly one JSON line: {proc.stdout!r} {proc.stderr!r}"
    return proc.returncode, json.loads(lines[0])


def test_cli_unknown_dependency(tmp_path):
    code, payload = run_cli(
        tmp_path,
        {"tasks": [{"name": "a"}, {"name": "b", "deps": ["x", "a"]}]},
    )
    assert code == 3
    assert payload == {"error": "unknown_dependency", "task": "b", "dependency": "x"}


def test_cli_default_priority_is_zero(tmp_path):
    code, payload = run_cli(
        tmp_path,
        {"tasks": [{"name": "zeta"}, {"name": "alpha", "priority": 0}, {"name": "mid", "priority": 1}]},
    )
    assert code == 0
    assert payload == {"order": ["mid", "alpha", "zeta"], "layers": [["mid", "alpha", "zeta"]]}


def test_cli_empty_plan(tmp_path):
    code, payload = run_cli(tmp_path, {"tasks": []})
    assert code == 0
    assert payload == {"order": [], "layers": []}


def test_cli_cycle_payload_lists_only_cycles(tmp_path):
    code, payload = run_cli(
        tmp_path,
        {
            "tasks": [
                {"name": "self", "deps": ["self"]},
                {"name": "after", "deps": ["self"]},
                {"name": "p", "deps": ["q"]},
                {"name": "q", "deps": ["p"]},
            ]
        },
    )
    assert code == 2
    assert payload == {
        "error": "cycle",
        "cycles": [["p", "q"], ["self"]],
        "paths": [["p", "q", "p"], ["self", "self"]],
    }


def test_cli_duplicate_task(tmp_path):
    code, payload = run_cli(tmp_path, {"tasks": [{"name": "a"}, {"name": "a"}]})
    assert code == 3
    assert payload == {"error": "duplicate_task", "task": "a"}
