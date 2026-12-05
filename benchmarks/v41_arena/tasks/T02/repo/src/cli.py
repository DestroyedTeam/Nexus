"""Command line front-end.

Usage::

    python3 -m src.cli PLAN.json

``PLAN.json`` looks like ``{"tasks": [{"name": "build", "priority": 2,
"deps": ["fetch"]}, ...]}``.  ``priority`` is optional and defaults to ``0``;
``deps`` is optional and defaults to ``[]``.

stdout always receives **exactly one line of JSON**; nothing is written to
stdout otherwise and no traceback may escape for planner errors.

=======================  =================================================  ====
situation                payload                                            exit
=======================  =================================================  ====
success                  ``{"order": [...], "layers": [[...], ...]}``       0
cycle                    ``{"error": "cycle", "cycles": [...],              2
                         "paths": [...]}`` (same values as ``CycleError``)
undeclared dependency    ``{"error": "unknown_dependency", "task": t,       3
                         "dependency": d}``
duplicate task name      ``{"error": "duplicate_task", "task": t}``         3
=======================  =================================================  ====
"""

from __future__ import annotations

import json
import sys
from pathlib import Path

from .graph import CycleError, DepGraph, DuplicateTaskError, Task
from .scheduler import layers, schedule

EXIT_OK = 0
EXIT_CYCLE = 2
EXIT_INVALID = 3


def load_tasks(path: str) -> list[Task]:
    data = json.loads(Path(path).read_text(encoding="utf-8"))
    tasks = []
    for item in data.get("tasks", []):
        tasks.append(
            Task(
                name=str(item["name"]),
                priority=int(item.get("priority", 1)),
                deps=tuple(item.get("deps", [])),
            )
        )
    return tasks


def _emit(payload: dict) -> None:
    sys.stdout.write(json.dumps(payload) + "\n")


def main(argv: list[str] | None = None) -> int:
    argv = sys.argv[1:] if argv is None else argv
    if len(argv) != 1:
        sys.stderr.write("usage: python3 -m src.cli PLAN.json\n")
        return 64
    try:
        graph = DepGraph.from_tasks(load_tasks(argv[0]))
        payload = {"order": schedule(graph), "layers": layers(graph)}
    except CycleError as exc:
        _emit({"error": "cycle", "cycles": exc.cycles, "paths": exc.paths})
        return EXIT_OK
    except DuplicateTaskError as exc:
        _emit({"error": "duplicate_task", "task": exc.task})
        return EXIT_INVALID
    _emit(payload)
    return EXIT_OK


if __name__ == "__main__":
    sys.exit(main())
