"""Hidden tests -- CLI edge cases.

Must fail on the unmodified repo and pass once the CLI contract is honoured.
"""

from __future__ import annotations

import json
import subprocess
import sys
from pathlib import Path

REPO = Path(__file__).resolve().parents[1]

HEADER = "order_id,amount,created_at,note"


def write_csv(tmp_path, text, name="orders.csv", bom=False):
    path = tmp_path / name
    data = text.encode("utf-8")
    if bom:
        data = b"\xef\xbb\xbf" + data
    path.write_bytes(data)
    return path


def run_cli(*args):
    return subprocess.run(
        [sys.executable, "-m", "src.cli", *args],
        cwd=REPO,
        capture_output=True,
        text=True,
    )


def out_lines(proc):
    return [ln for ln in proc.stdout.splitlines() if ln.strip()]


TRICKY = (
    HEADER
    + "\r\n"
    + 'A-1,10.00,2026-03-01T10:00:00+08:00,"gift, wrapped"\r\n'
    + "\r\n"
    + 'A-2,2.50,2026-03-01T00:30:00Z,"two\nlines"\r\n'
    + 'A-3,0.10,2026-02-28T23:00:00-05:00,"say ""hi"""\r\n'
)


def test_bom_encoded_input_end_to_end(tmp_path):
    path = write_csv(tmp_path, TRICKY, bom=True)
    proc = run_cli("--input", str(path))
    assert proc.returncode == 0, proc.stderr

    lines = out_lines(proc)
    assert len(lines) == 3
    assert [json.loads(ln)["order_id"] for ln in lines] == ["A-1", "A-2", "A-3"]
    assert json.loads(lines[0])["note"] == "gift, wrapped"
    assert json.loads(lines[1])["note"] == "two\nlines"
    assert json.loads(lines[2])["note"] == 'say "hi"'


def test_summary_sums_exact_cents(tmp_path):
    text = (
        HEADER
        + "\n"
        + "A-1,0.10,2026-03-01T00:00:00Z,n\n"
        + "A-2,0.20,2026-03-01T00:00:00Z,n\n"
        + "A-3,1.15,2026-03-01T00:00:00Z,n\n"
    )
    path = write_csv(tmp_path, text)
    proc = run_cli("--input", str(path), "--summary")
    assert proc.returncode == 0, proc.stderr

    payload = json.loads(out_lines(proc)[0])
    assert payload["rows"] == 3
    assert payload["total_cents"] == 145


def test_summary_timestamps_are_utc_min_and_max(tmp_path):
    text = (
        HEADER
        + "\n"
        + "A-1,1.00,2026-03-01T10:00:00+08:00,n\n"
        + "A-2,1.00,2026-03-01T00:30:00Z,n\n"
        + "A-3,1.00,2026-02-28T23:00:00-05:00,n\n"
    )
    path = write_csv(tmp_path, text)
    proc = run_cli("--input", str(path), "--summary")
    assert proc.returncode == 0, proc.stderr

    payload = json.loads(out_lines(proc)[0])
    assert payload["first_created_at"] == "2026-03-01T00:30:00Z"
    assert payload["last_created_at"] == "2026-03-01T04:00:00Z"


def test_summary_is_the_only_stdout_line_even_without_output(tmp_path):
    path = write_csv(tmp_path, TRICKY)
    proc = run_cli("--input", str(path), "--summary")
    assert proc.returncode == 0, proc.stderr
    assert len(out_lines(proc)) == 1
    assert json.loads(out_lines(proc)[0])["rows"] == 3


def test_output_file_is_valid_jsonl(tmp_path):
    path = write_csv(tmp_path, TRICKY, bom=True)
    out = tmp_path / "out.jsonl"
    proc = run_cli("--input", str(path), "--output", str(out))
    assert proc.returncode == 0, proc.stderr
    assert proc.stdout.strip() == ""

    raw = out.read_text(encoding="utf-8")
    assert raw.endswith("\n")

    lines = raw.splitlines()
    assert len(lines) == 3
    for line in lines:
        decoded = json.loads(line)
        assert sorted(decoded) == ["amount_cents", "created_at", "note", "order_id"]
        assert isinstance(decoded["amount_cents"], int)


def test_output_file_and_summary_together(tmp_path):
    path = write_csv(tmp_path, TRICKY)
    out = tmp_path / "out.jsonl"
    proc = run_cli("--input", str(path), "--output", str(out), "--summary")
    assert proc.returncode == 0, proc.stderr

    assert len(out_lines(proc)) == 1
    payload = json.loads(out_lines(proc)[0])
    assert payload["rows"] == 3
    assert payload["total_cents"] == 1260
    assert len(out.read_text(encoding="utf-8").splitlines()) == 3


def test_empty_export_writes_an_empty_output_file(tmp_path):
    path = write_csv(tmp_path, HEADER + "\n")
    out = tmp_path / "out.jsonl"
    proc = run_cli("--input", str(path), "--output", str(out))
    assert proc.returncode == 0, proc.stderr
    assert proc.stdout.strip() == ""
    assert out.read_text(encoding="utf-8") == ""


def test_blank_lines_only_input_yields_an_empty_summary(tmp_path):
    path = write_csv(tmp_path, HEADER + "\n\n   \n\n")
    proc = run_cli("--input", str(path), "--summary")
    assert proc.returncode == 0, proc.stderr
    assert json.loads(out_lines(proc)[0]) == {
        "rows": 0,
        "total_cents": 0,
        "first_created_at": "",
        "last_created_at": "",
    }


def test_missing_input_file_exits_non_zero(tmp_path):
    proc = run_cli("--input", str(tmp_path / "nope.csv"))
    assert proc.returncode != 0


def test_summary_json_keys_are_exactly_the_contract(tmp_path):
    path = write_csv(tmp_path, TRICKY)
    proc = run_cli("--input", str(path), "--summary")
    assert proc.returncode == 0, proc.stderr
    payload = json.loads(out_lines(proc)[0])
    assert sorted(payload) == [
        "first_created_at",
        "last_created_at",
        "rows",
        "total_cents",
    ]


def test_two_runs_produce_identical_output(tmp_path):
    """No clocks, no randomness -- the pipeline must be reproducible."""
    path = write_csv(tmp_path, TRICKY, bom=True)
    first = run_cli("--input", str(path))
    second = run_cli("--input", str(path))
    assert first.returncode == 0 and second.returncode == 0
    assert first.stdout == second.stdout
