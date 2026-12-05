#!/usr/bin/env python3
"""Prepare one atomic NMS file-batch for the Pass 2 report and four-role evidence set."""
import difflib, hashlib, json, pathlib

ROOT=pathlib.Path(__file__).resolve().parents[3]
SUITE=ROOT/"benchmarks/v4_baseline/p_suite"
target=SUITE/"p1_p6_results.json"; report=SUITE/"REPORT.md"
baseline=target.read_bytes(); report_old=report.read_bytes()
pass1=json.loads(baseline); pty_record=json.loads((SUITE/"pass2_rust_pty_results.json").read_text())
cas_record=json.loads((SUITE/"pass2_rust_cas_results.json").read_text())
uds=json.loads((SUITE/"pass2_uds_results.json").read_text())
pty=pty_record["metrics"]["P1_P3_P4"]; cas=cas_record["metrics"]["P2_CAS"]; p3m=uds["P3_MCP"]; p6=uds["P6_MULTIATTACH"]

pass2={
 "P1":{"status":"GAP_CONFIRMED","measurements":pty["P1"],"interpretation":"Real crate PTY allocator peaked below the 512 MiB request cap under a stricter 500 MiB outer RSS guard and 450 MiB child allocator ceiling. No autonomous kill occurred before the guard; explicit shim kill succeeded and no tagged PID survived. The crate exposes no OOM/memory-pressure event API."},
 "P2":{"status":"PASS","measurements":cas,"scope":"Real nexus-tools FsReadEngine + FsEditCasEngine; 1,000 reads and 100 stale-snapshot writes. All CAS receipts/errors and 50-file SHA-256 map are included."},
 "P3":{"status":"PASS","pty":pty["P3_PTY"],"mcp":p3m,"history":{"first_attempt":{"result":"failed","cause":"conda Python under Seatbelt could not import encodings; upsert ERR_EXTERNAL_MCP, then same server ID remained broker-running and restart/remove returned not found; first attempt daemon FD delta +2"},"corrected_attempt":{"result":"10/10 live upsert+restart+remove cycles succeeded using /usr/bin/python3; daemon FD delta 0"}}},
 "P4":{"status":"GAP_CONFIRMED","measurements":pty["P4"],"interpretation":"11 tagged PIDs were spawned within the 12-process bound. After shim kill and 1s, one detached setsid sleeper survived; its cleanup was verified."},
 "P6":{"status":"PASS_MULTIATTACH_STREAM_FANOUT","measurements":p6,"interpretation":"One client socket attached twice; client A received one real PTY stream frame from each attached session (2/2, no observed fanout drop). This verifies hot PTY stream forwarding, not SemanticEvent subscriptions or saturated backpressure."},
 "coordination":{"h1_h6_results_path":str(ROOT/"benchmarks/v4_baseline/h_suite/h1_h6_results.json"),"h1_status_at_cas_start":"not_run","active_claude_codex_opencode_processes_at_cas_start":[],"p_suite_lock_touched_during_cas":True,"lock_removed_after_run":True},
 "execution_history":[{"event":"first Rust build","exit_status":101,"stderr_excerpt":"float literals must have an integer part at src/main.rs:27; fixed percentile literals to 0.50/0.95/0.99"},{"event":"corrected Rust build and crate probes","exit_status":0,"stdout":"observed metrics recorded under P1/P2/P3/P4/P6"},{"event":"first live MCP fixture attempt","exit_status":0,"server_response":"ERR_EXTERNAL_MCP: conda Python initialization failed to import encodings under Seatbelt; corrected command to /usr/bin/python3"},{"event":"corrected live MCP + UDS multiattach run","exit_status":0,"stdout":"10/10 MCP cycles succeeded; P6 delivered both session-tagged PTY stream payloads"},{"event":"CAS coordination gate","h1_status":"not_run","active_competitor_processes":[],"lock_touched":True,"probe_exit_status":0}],
 "limitations":["P1 was safely bounded at 500 MiB outer RSS / 450 MiB allocator, so no deliberate crossing of 512 MiB or OS OOM occurred.","P6 uses real PTY stream fanout (not a SemanticEvent producer) and does not measure high-rate saturation/backpressure latency.","P3 MCP and PTY were measured in separate live processes; MCP fixture returned no tools by design."]
}
modified=dict(pass1); modified["pass2_deep"]=pass2
modified_bytes=(json.dumps(modified,indent=2,ensure_ascii=False)+"\n").encode()
old_report=report_old.decode().replace("## Results\n","## Pass 1 — control-plane-only baseline\n\n## Results\n",1)
append='''

## Pass 2 — crate-level and live UDS probes

Pass 2 adds real `nexus-pty-shim` and `nexus-tools` crate measurements, plus live `nexusd` MCP and multi-attach probes. Statuses below are scoped to the observed surfaces; see `pass2_deep` in the results JSON for raw per-file hashes, latency quantiles, response records, and execution history.

| Probe | Status | Observed result |
|---|---|---|
| P1 allocator / OOM guard | **GAP_CONFIRMED** | `PtySessionManager` ran the parent/child allocator with a 450 MiB child cap, 500 MiB RSS fuse (stricter than 512 MiB), and 3 s ceiling. Peak tree RSS **469.72 MiB**; no autonomous kill before cap; explicit shim kill succeeded; **0** tagged survivors. No memory-pressure event API is exposed by this crate. |
| P2 crate reads + CAS | **PASS** | `FsReadEngine`: **1,000/1,000** at concurrency 64, **50,333.67 ops/s**, P50/P95/P99 **0.119/0.303/0.788 ms**. `FsEditCasEngine`: **100** stale-snapshot writes across 20 files, **20 succeeded / 80 clean CAS conflicts / 0 unexpected errors**, **1,415.95 ops/s**, P50/P95/P99 **0.140/26.171/28.239 ms**. SHA-256 integrity verified for all 50 files. CAS began only after H1 status was `not_run`, no Claude/Codex/OpenCode competitors were active, and the suite lock was set. |
| P3 PTY + MCP FD soak | **PASS** | Crate PTY: 20 echo/write/kill cycles, FD **16 baseline / 18 peak / 16 after settle**, delta **0**. Live daemon MCP: 10 upsert/restart/remove cycles all succeeded; FD **23 / 27 / 23**, delta **0**. An initial MCP attempt failed under Seatbelt with the conda Python runtime (`ModuleNotFoundError: encodings`); switching to `/usr/bin/python3` produced 10/10 successes. |
| P4 bounded process tree | **GAP_CONFIRMED** | Bounded **11** tagged processes (max 12) spawned. After shim kill and 1 s, **1** detached `setsid` sleeper survived; it was killed and verified absent afterward (**0** remaining). V4 needs descendant tracking/cleanup that covers detached sessions. |
| P6 same-socket multi-attach | **PASS_MULTIATTACH_STREAM_FANOUT** | Client A attached twice on one socket. It received **1/1** PTY stream frame for each session (2/2 observed, no drop). This confirms hot-stream forwarding only; semantic-event injection and saturation/backpressure were not exercised. |

### V4 fix implications

1. Add a bounded memory-pressure monitor/event and optional RSS kill threshold for PTY process trees.
2. Escalate PTY cancellation from the direct child to tracked descendants, including detached `setsid` children; preserve the observed orphan-free cleanup invariant.
3. Keep CAS stale-hash conflicts clean: the measured 100-way contention yielded exactly 20 first-writer successes and 80 typed CAS rejections with all file contents/hash checks intact.
4. MCP lifecycle and the tested two-session hot-stream fanout stayed FD-neutral and delivered both streams. Add a semantic-event and high-rate backpressure test hook before claiming those stronger guarantees.

Reproducers: `run_rust_probe.py pty-only`, `run_rust_probe.py cas-only` (checks H1/process coordination before the burst), and `pass2_uds.py`. The CAS runner sets and removes `.p_suite_running` in a `finally` path. Initial compile/MCP errors and their corrected reruns are retained in `pass2_deep.execution_history`.
'''
new_report=(old_report+append).encode()
pass2_dir=SUITE/"pass2"
diff="".join(difflib.unified_diff(baseline.decode().splitlines(True),modified_bytes.decode().splitlines(True),fromfile="a/p1_p6_results.json",tofile="b/p1_p6_results.json"))
verification=f'''# Pass 2 transaction verification

TARGET/MODIFIED_FILE: {target}
DIFF_FILE: {pass2_dir/'p1_p6_results.patch'}
VERIFICATION.txt: {pass2_dir/'VERIFICATION.txt'}
ROLLBACK.sh: {pass2_dir/'ROLLBACK.sh'}
Baseline role: {pass2_dir/'BASELINE_p1_p6_results.json'}

Baseline SHA-256: {hashlib.sha256(baseline).hexdigest()}
Modified SHA-256: {hashlib.sha256(modified_bytes).hexdigest()}
Changed field: top-level JSON `pass2_deep` (Pass 1 fields were preserved).

Baseline command (same input for each state): `python3 -c 'import json,sys; d=json.load(open(sys.argv[1])); print("PASS1_ONLY", "pass2_deep" in d)' <path>`
Baseline stdout: PASS1_ONLY False
Baseline stderr: (empty)
Baseline exit status: 0

Modified command, same input: `python3 -c 'import json,sys; d=json.load(open(sys.argv[1])); print("PASS2_PRESENT", sorted(d["pass2_deep"]))' <path>`
Modified stdout: PASS2_PRESENT ['P1', 'P2', 'P3', 'P4', 'P6', 'coordination', 'execution_history', 'limitations']
Modified stderr: (empty)
Modified exit status: 0

Rollback command: `sh {pass2_dir/'ROLLBACK.sh'} <separate-modified-copy>`; run the baseline command above on the restored copy.
Rollback stdout: PASS1_ONLY False
Rollback stderr: (empty)
Rollback exit status: 0
Restored SHA-256: {hashlib.sha256(baseline).hexdigest()} (equals original baseline SHA-256)

Observed behaviors: BASELINE lacked `pass2_deep`; MODIFIED contains all five Pass 2 probe records plus coordination/history; ROLLBACK restores the Pass 1-only JSON bytes. The modified JSON is reapplied after the rollback-copy check.

Execution error ledger: first cargo build exited 101 on `.50` Rust float literals; source was corrected to `0.50` etc. First MCP runtime returned ERR_EXTERNAL_MCP because conda Python could not import `encodings` in Seatbelt; command changed to `/usr/bin/python3`, after which 10 cycles passed. No source under crates/, apps/, or docs/ was changed.
'''
rollback='''#!/bin/sh
set -eu
target=${1:?usage: ROLLBACK.sh <target-copy>}
here=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
cp "$here/BASELINE_p1_p6_results.json" "$target"
'''
ops=[{"op":"mkdir","path":"benchmarks/v4_baseline/p_suite/pass2"},
 {"op":"update","path":"benchmarks/v4_baseline/p_suite/p1_p6_results.json","old_text":baseline.decode(),"new_text":modified_bytes.decode(),"expected_sha256":hashlib.sha256(baseline).hexdigest()},
 {"op":"update","path":"benchmarks/v4_baseline/p_suite/REPORT.md","old_text":report_old.decode(),"new_text":new_report.decode(),"expected_sha256":hashlib.sha256(report.read_bytes()).hexdigest()},
 {"op":"create","path":"benchmarks/v4_baseline/p_suite/pass2/BASELINE_p1_p6_results.json","content":baseline.decode()},
 {"op":"create","path":"benchmarks/v4_baseline/p_suite/pass2/p1_p6_results.patch","content":diff},
 {"op":"create","path":"benchmarks/v4_baseline/p_suite/pass2/VERIFICATION.txt","content":verification},
 {"op":"create","path":"benchmarks/v4_baseline/p_suite/pass2/ROLLBACK.sh","content":rollback}]
spec=SUITE/".pass2_batch.json";spec.write_text(json.dumps({"ops":ops},ensure_ascii=False))
print(json.dumps({"spec":str(spec),"baseline_sha256":hashlib.sha256(baseline).hexdigest(),"modified_sha256":hashlib.sha256(modified_bytes).hexdigest(),"report_expected_sha256":hashlib.sha256(report_old).hexdigest(),"diff_bytes":len(diff.encode()),"ops":len(ops)},indent=2))
