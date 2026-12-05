"""Build-pipeline planner: dependency graph, deterministic scheduler, CLI.

Modules
-------
``graph``     -- :class:`DepGraph` (construction, validation, cycle analysis)
                 and the exception hierarchy.
``scheduler`` -- :func:`schedule` (total order) and :func:`layers`
                 (parallel stages).
``cli``       -- ``python3 -m src.cli PLAN.json`` JSON front-end.
"""

__all__ = ["graph", "scheduler", "cli"]
