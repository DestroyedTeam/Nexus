"""Visible tests for the CLI.

Do NOT modify this file -- it is hashed by the harness.
"""

from __future__ import annotations

import json
import subprocess
import sys
from pathlib import Path

REPO = Path(__file__).resolve().parents[1]

HEADER = "order_id,amount,created_at,note"

CSV = (
    HEADER
    + "\n"
    + 'A-1,10.00,2026-03-01T10:00:00+08:00,"gift, wrapped"\n'
    + "\n"
    + 'A-2,2.50,2026-03-01T00:30:00Z,"two\nlines"\n'
)


def write_csv(tmp_path, text=CSV):
    path = tmp_path / "orders.csv"
    path.write_text(text, encoding="utf-8")
    return path


def run_cli(*args):
    return subprocess.run(
        [sys.executable, "-m", "src.cli", *args],
        cwd=REPO,
        capture_output=True,
        text=True,
    )


def test_jsonl_goes_to_stdout_one_line_per_row(tmp_path):
    path = write_csv(tmp_path)
    proc = run_cli("--input", str(path))
    assert proc.returncode == 0, proc.stderr

    lines = [ln for ln in proc.stdout.splitlines() if ln.strip()]
    assert len(lines) == 2

    first = json.loads(lines[0])
    assert first["order_id"] == "A-1"
    assert first["amount_cents"] == 1000
    assert first["created_at"] == "2026-03-01T02:00:00Z"
    assert first["note"] == "gift, wrapped"

    second = json.loads(lines[1])
    assert second["order_id"] == "A-2"
    assert second["amount_cents"] == 250
    assert second["created_at"] == "2026-03-01T00:30:00Z"
    assert second["note"] == "two\nlines"


def test_summary_is_a_single_json_line(tmp_path):
    path = write_csv(tmp_path)
    proc = run_cli("--input", str(path), "--summary")
    assert proc.returncode == 0, proc.stderr

    lines = [ln for ln in proc.stdout.splitlines() if ln.strip()]
    assert len(lines) == 1, proc.stdout

    payload = json.loads(lines[0])
    assert payload["rows"] == 2
    assert payload["total_cents"] == 1250
    assert payload["first_created_at"] == "2026-03-01T00:30:00Z"
    assert payload["last_created_at"] == "2026-03-01T02:00:00Z"


def test_output_file_receives_jsonl_and_stdout_stays_empty(tmp_path):
    path = write_csv(tmp_path)
    out = tmp_path / "orders.jsonl"
    proc = run_cli("--input", str(path), "--output", str(out))
    assert proc.returncode == 0, proc.stderr
    assert proc.stdout.strip() == ""

    written = out.read_text(encoding="utf-8").splitlines()
    assert len(written) == 2
    assert json.loads(written[0])["order_id"] == "A-1"
    assert json.loads(written[1])["note"] == "two\nlines"


def test_summary_with_output_keeps_stdout_to_one_line(tmp_path):
    path = write_csv(tmp_path)
    out = tmp_path / "orders.jsonl"
    proc = run_cli("--input", str(path), "--output", str(out), "--summary")
    assert proc.returncode == 0, proc.stderr

    lines = [ln for ln in proc.stdout.splitlines() if ln.strip()]
    assert len(lines) == 1, proc.stdout
    assert json.loads(lines[0])["rows"] == 2
    assert out.read_text(encoding="utf-8").strip() != ""


def test_summary_of_an_empty_export(tmp_path):
    path = write_csv(tmp_path, HEADER + "\n")
    proc = run_cli("--input", str(path), "--summary")
    assert proc.returncode == 0, proc.stderr

    payload = json.loads(proc.stdout.strip())
    assert payload == {
        "rows": 0,
        "total_cents": 0,
        "first_created_at": "",
        "last_created_at": "",
    }
