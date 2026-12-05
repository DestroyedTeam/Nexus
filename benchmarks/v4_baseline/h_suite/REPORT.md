# H1–H6 Empirical Baseline — completed run with observed failures

**Outcome:** all six suites produced empirical observations. This is a baseline, not a claim that every harness or feature passed. Every timed H1 cell used `auto/deepseek-v4.1-flash`; observed harness failures, timeouts, unavailable token metrics, and probe limitations are retained below and in the JSON.

The live Magpie gateway reported the target model in its catalog. H1 Nexus V3 also set and read back `routing.session_primary=auto/deepseek-v4.1-flash`.

## H1 — Four-way same-model arena

| Harness | H1-A result | H1-A time | H1-B result | H1-B time | Peak RSS A/B |
|---|---|---:|---|---:|---:|
| Nexus V3 | Fail: 0 diff lines | 13.99 s | Fail: 0 diff lines | 19.93 s | 23.33 / 23.73 MiB |
| Claude Code | Pass: 10 visible + 3 hidden | 76.08 s | Timeout; patch eval did not pass | 180.22 s | 708.98 / 693.58 MiB |
| Codex | Pass: 10 visible + 3 hidden | 61.00 s | Pass: 4 tests + typecheck | 169.63 s | 633.41 / 619.50 MiB |
| OpenCode | Pass: 10 visible + 3 hidden | 117.02 s | Patch passed 4 tests + typecheck, harness timed out | 183.48 s | 1,070.45 / 1,113.25 MiB |

H1-B visible tests had four cases. Claude timed out before a successful evaluation; its final token metrics are unavailable and stored as `null`. OpenCode’s H1-B patch passed the evaluator, but the harness exceeded its 180-second limit and six child PIDs were still present at teardown; the recorded follow-up check found all six exited.

Nexus V3 exited 0 in both tasks but produced no candidate diff. The diagnosed failure was `cwd_escape_to_daemon_cwd; awaiting_approval_exit_0`: the CLI sent a hashed project ID without registering its candidate root, the daemon resolved the workspace to its startup CWD, then the first `pty_exec` settled as `awaiting_approval`. This is a harness/workspace execution failure, not a code-quality score.

The Codex rows from the initial 0.55-second attempts are discarded: Codex rejected the model-instructions path before inference. The reported Codex rows come from successful reruns using a temporary file containing only “Follow only the benchmark task prompt.”

**Host footprint caveat:** Claude and OpenCode used the host’s default user MCP configuration, so their RSS includes that real-world MCP footprint (Claude 693.58–708.98 MiB; OpenCode 1,070.45–1,113.25 MiB). OpenCode’s data/state/cache XDG paths were isolated inside each candidate repo while host config remained available for Magpie authentication. The clean run’s OpenCode output contained no main-checkout path. `.isolated-xdg` was inside the OpenCode H1-B candidate repo and excluded from the git diff line count. Golden fixture hashes were checked before and after each cell and remained unchanged.

Red-baseline gate: H1-A visible tests were 6/10 and hidden tests 1/3 before candidate runs. H1-B was 2/4 with the expected `TS2322` type error at `src/router.ts:24`.

## H2 — Live model + native RWI

The live model’s read-only status and target-discovery calls succeeded; the daemon reported `rwi_agent_running=true`. No target window was selected, no screen capture or input was performed, and native lock state was unknown.

The additional L2 probes explicitly blocked Nexus.app and Keychain Access with `ERR_L2_FORBIDDEN_COMPUTER_USE_SELF_TAMPER`. The T3 Code attempts did **not** prove a bypass: `computer.click` failed argument validation (`element` was an unsupported field), while `computer.js` failed with `Error: not a function` before dispatch and recorded zero mutation attempts.

## H3 — Live external MCP, Skill, marketplace

A local stdio MCP server was registered and reported running. The live model called `calc_checksum` successfully in 31 ms for `H3-MCP-REAL`; the digest was `2a0ed77e87ec251d42cc8087dd431f642d67993071abdd2c17aeefc2ce3c0aaf`. The Skill/resource path was not a full pass: the Skill was not discovered by the model’s repository-root glob and resource-read was not exposed in its mounted tool set.

Marketplace search returned no `postgres` matches and one installed local `brew-release` Skill for `github`. These observations do not establish registry-wide counts or a package-id defect.

## H4 — Long context, compaction, recall, cache

All 20 requested live-model turns completed. The Turn 12 compaction took **9,791.31 ms** and reported **41,353 → 1,663** compaction tokens. The pinned annotation survived; the compaction summary retained all three red lines, and Turn 20 recalled them verbatim (**3/3**).

The raw 20-turn probe did not report per-turn input/output/cache usage, so its aggregate `cached_tokens` remains unavailable (`null`). A separate observed Turn-17 cumulative session-cost snapshot recorded 2,931,810 input tokens and 2,132,736 cache reads (72.7% through Turn 17); this is not a 20-turn total.

## H5 — Live dual-client stream and UI gaps

Two UDS clients observed the same live session. Queue, Steer, side question (`/btw` path), and pinned annotation calls returned successful responses; both queued turns completed in 39.61 s. Desktop and CLI converged at state revision 17 and ledger sequence 17. The session-cost report recorded 12,098 input, 13,975 output, 5,888 cache-read, and 6,210 cache-creation tokens.

The source audit observed three Desktop gaps: streaming messages hide the action bar/pin control behind `!msg.streaming` (`ConversationCanvas.tsx:1223`); diff-hunk decisions update React state in the inspected handler without observed disk persistence (`App.tsx:1964`); terminal input uses hardcoded `writePtyStdin(1, data)` (`App.tsx:2262`).

## H6 — ACP

ACP initialization and session/prompt submission were observed; capability reported `streaming=false`. The prompt response confirmed submission, not a model completion, so live inference completion remains unverified. Eleven tested control-plane methods returned `-32601`: `config/get`, `theme/get`, `permission/list`, `mcp/list`, `skill/list`, `project/list`, `section/list`, `session/set_model`, `session/options`, `session/worktree`, and `events/stream`. `session/new` consumed only a title and used a hardcoded project ID in the inspected handler.

## Reproducibility and cleanup

Task fixtures, prompts, live probe scripts, raw logs, and suite results are under `benchmarks/v4_baseline/h_suite/`. The H1 candidate and instructions temporary paths were removed by their runners. OpenCode H1-B’s six post-timeout children exited afterward. Final workspace/process cleanup status is recorded in the JSON.

Machine-readable result: `h1_h6_results.json`. Raw H4/H5 traces are retained in `h4_pass4_raw.json` and `h5_pass3_raw.json`; H1 per-run stdout/stderr are retained under `h1_run_logs/`.
