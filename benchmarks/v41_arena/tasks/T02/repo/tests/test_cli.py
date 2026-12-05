"""Visible tests for the planner CLI.

Do NOT modify this file -- it is hashed by the harness.
"""

from __future__ import annotations

import json
import subprocess
import sys
from pathlib import Path

REPO = Path(__file__).resolve().parents[1]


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


def test_cli_success(tmp_path):
    plan = {
        "tasks": [
            {"name": "fetch", "priority": 0},
            {"name": "lint", "priority": 5},
            {"name": "build", "priority": 1, "deps": ["fetch"]},
            {"name": "test", "priority": 5, "deps": ["build"]},
            {"name": "docs", "priority": 1},
            {"name": "package", "priority": 3, "deps": ["build", "docs"]},
        ]
    }
    code, payload = run_cli(tmp_path, plan)
    assert code == 0
    assert payload == {
        "order": ["lint", "docs", "fetch", "build", "test", "package"],
        "layers": [["lint", "docs", "fetch"], ["build"], ["test", "package"]],
    }


def test_cli_cycle_exit_code(tmp_path):
    plan = {
        "tasks": [
            {"name": "a", "priority": 1, "deps": ["b"]},
            {"name": "b", "priority": 1, "deps": ["a"]},
            {"name": "c", "priority": 1, "deps": ["a"]},
        ]
    }
    code, payload = run_cli(tmp_path, plan)
    assert code == 2
    assert payload == {"error": "cycle", "cycles": [["a", "b"]], "paths": [["a", "b", "a"]]}
