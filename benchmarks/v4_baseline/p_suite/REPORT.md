# P1–P6 live performance/concurrency probe report

**Run:** `nx_p_q6jvztfc` · **Target:** real `target/release/nexusd` · **Wire protocol:** inspected `nexus-protocol` 9-byte frame header (4-byte payload length, 1-byte tag, 4-byte channel). The run used short `/tmp/nx_p_*` paths and the `.p_suite_running` coordination lock; the runner removed both its temporary directory and lock in `finally`.

## Pass 1 — control-plane-only baseline

## Results

| Probe | Status | Empirical result |
|---|---|---|
| P1 controlled allocator/OOM | **GAP_CONFIRMED** | Not run. The inspected live `ClientRequest` enum has no `ExecuteTool`, PTY spawn, or PTY stdin request. No allocator process was launched, so OOM warning/signal, tree RSS, and cancellation/orphan outcomes are intentionally null (512 MiB cap retained in machine record). |
| P2 concurrency/CAS | **GAP_CONFIRMED** | 1,000 live `ListSessions` RPCs at 64 workers: 1,000/1,000 succeeded; 9,862.30 ops/s; P50/P95/P99 4.419/9.538/12.456 ms; zero errors; 50 fixture files retained matching SHA-256. Filesystem CAS/tool RPCs are not in this wire request enum, so the specified 100 CAS writes/conflict outcomes were not claimed or emulated. |
| P3 FD soak | **GAP_CONFIRMED** | For the supported subset (200 live RPCs + 20 UDS connect/disconnect cycles), daemon `lsof` count was 23 baseline, 23 peak, 23 after 2 s; exact delta 0. Post-soak types: 1 DIR, 10 REG, 2 CHR, 1 PIPE, 3 KQUEUE, 6 unix. PTY cycles and MCP child-server lifecycle were not run because there is no PTY RPC and MCP lifecycle may spawn processes. |
| P4 process tree escapee | **GAP_CONFIRMED** | Not run: no PTY spawn/cancel/close interface in the inspected wire protocol. Spawned count 0; no sleepers launched; no orphan claim. V4 should expose a bounded PTY lifecycle test seam before measuring process-tree cancellation. |
| P5 RSS + framed throughput | **PASS (protocol/RPC scope)** | 25,000 live `ListSessions` request/response round trips = 50,000 actual encoded UDS frames; 100,443.22 frames/s. RSS baseline/peak/final 13.78/13.78/13.78 MiB, sampled every 0.5 s; measured slope 0.000 MiB/min (rounded); SQLite WAL 635.73 KiB. No run error. This measures control-RPC frames, not PTY output streaming or 200 session turns. |
| P6 subscriptions/backpressure | **GAP_CONFIRMED** | Eight simultaneous UDS clients each created and attached to a distinct live session (8/8 attach replies); 100 additional live control RPCs succeeded. P50/P95/P99 0.881/1.724/1.946 ms; daemon remained alive. There was no safe PTY stream producer through the exposed protocol, so same-socket multi-attach fanout, saturation latency, frame loss, and lag were not measured. |

## V4 fix/test implications

1. Provide a testable, bounded PTY lifecycle/control surface (spawn, stdin/output, cancel/close) and a deterministic process-tree cleanup contract; then repeat P1/P4/P6 with the prescribed hard caps and tagged-PID cleanup.
2. Expose the filesystem tool/CAS surface as a direct harness RPC (or provide a supported integration harness) so P2 can exercise stale-hash conflicts and verify all 50 files under concurrent writes rather than substituting unrelated calls.
3. Provide a safely scoped external-MCP process fixture/lifecycle hook for the missing P3 register/status/restart/remove FD cycles.
4. For P6, support multiple subscriptions on one connection or document/enforce one-subscription-per-connection, and expose a bounded output producer plus drop/lag counters for empirical fanout/backpressure checks.

The partial live measurements are not evidence for the unexecuted PTY, filesystem-CAS, MCP, or output-backpressure cases. Full machine-readable observations are in `p1_p6_results.json`; `run_p_suite.py` reproduces the bounded protocol measurements.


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
