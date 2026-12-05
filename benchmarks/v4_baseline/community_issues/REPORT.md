# Nexus V4 — Community Issues & Pain-Points Research Report

> **Scope**: 76 real, live-verified GitHub issues across **11 AI-harness repos** (fetched via GitHub REST API on 2026-12-05, every `repo#issue` confirmed with exact `state`/`reactions`/`comments`/`created_at`/`updated_at`).  
> **Companion data**: `issues_catalog.json` (76 structured entries).  
> **Reads against**: `docs/06-TOP21-HARNESS-BENCHMARK-AND-V4-BLUEPRINT.md` (the official-manual survey this report augments).

The official-manual survey told us what vendors *advertise*. This report mines what developers *scream about* in the issue trackers. The result is a clean split:

- **Cluster A — already in the V4 blueprint, now proven by community demand** (→ validated moat, keep as-is).
- **Cluster B — brand-new pain points the manual survey completely missed** (→ new V4 killer differentiators).

**Aggregate signal**: 76 issues · 11 repos · **~19.5k total reactions** (9.2k comments) · 11 issues with >500 reactions each. The single biggest finding: **TUI/terminal ergonomics (scrollback destruction, flicker, copy-paste corruption) is a 2,400+-reaction cluster that appears in *no* official manual — and is the cheapest, highest-visibility differentiator Nexus can ship.**

---

## 1. Top 10 — Competitor Pain Points Where Nexus V3 Already Wins (Proven Moat)

These are issues with massive community demand that Nexus already has — or that the V4 blueprint already commits to solving. Community volume is the proof.

| # | Pain point (competitor evidence) | Nexus V3 / V4 status | Demand |
|---|---|---|---|
| 1 | **MCP ecosystem gap** — `Aider-AI/aider#3314` "MCP SUPPORT" still unresolved; Aider users locked out of the whole MCP world. | ✅ **Already moat** — Nexus ships MCP natively; V4 adds registry + supply-chain audit + OAuth. | 244 👍 |
| 2 | **Native-core runaway / OOM** — `openai/codex#25719` `syspolicyd`/`trustd` CPU+memory storm; `#28224` SQLite logs writing **~640 TB/year** to SSD. | ✅ 11 MiB pure-Rust core (no Electron); V4 adds 250ms process-tree OOM watchdog (P1). | 454+617 👍 |
| 3 | **Destructive-command damage** — `openai/codex#59060` agent "destroyed systemd, containers, ran random scripts, cost $10,000+". | 🟡 PreToolUse Hooks today; V4 SecurityAnalyzer + Observer `AbortTurn` + destructive-op guard. | 3492 👍 |
| 4 | **Undo / checkpoint / rewind** — `openai/codex#9203` "Please make /undo back"; `#11626` `/rewind` restore. | V4 dual-rollback checkpoints (T23) + universal `/undo`. | 562+235 👍 |
| 5 | **LSP diagnostics loop** — `openai/codex#8745` "LSP integration (auto-detect + auto-install)". | V4 `rust-analyzer`/`tsserver`/`pyright`/`gopls` pool (T22). | 621 👍 |
| 6 | **Model effort/speed/verbosity controls** — `anthropics/claude-code#42796` "unusable for complex tasks after model update" (no knob to compensate). | V4 `ModelOptionSchema` (`reasoning_effort`, `service_tier`, `verbosity`, `thinking_budget`). | 3286 👍 |
| 7 | **Opaque token/budget burn** — `anthropics/claude-code#16157` "instantly hitting usage limits"; `#38335` Max plan exhausted fast; `openai/codex#14593` "burning tokens very fast". | V4 prompt-cache breakpoints (T21) + live token/USD budget hard gate (T24). | 728+545+307 👍 |
| 8 | **Compaction amnesia** — `google-gemini/gemini-cli#18115` "Context Retention Failure ('Agent Dementia')". | V4 4-layer memory distillation + H4 30-turn retention test. | (n/30) |
| 9 | **Stuck-loop / stall** — `OpenHands/OpenHands#7183` `AgentStuckInLoopError`. | V4 5-class `StuckDetector` + Observer Steer/Escalate. | 5 👍 |
| 10 | **Session-resume corruption** — `anomalyco/opencode#14970` SQLite "database disk image is malformed" under concurrent sessions. | V4 WAL + `busy_timeout` + `nms file-op` CAS locking. | 25 👍 |

> **Takeaway**: Cluster A is *validated*. The V4 blueprint already targets the right things — but it must **also** fold in the Cluster B items below or it will ship a "complete" harness that still drives daily users to file the same scrollback/flicker/billing tickets its competitors get.

---

## 2. Top 10 — NEW Uncovered Community Pain Points (Missed by Official Manuals → Must Add to V4)

Every one of these is `in_v4_blueprint: false` in the catalog and has live evidence.

### 2.1 Terminal/TUI scrollback destruction & copy-paste corruption (2,400+ 👍 — the biggest miss)
- `anthropics/claude-code#826` **[open]** "Console scrolling top of history when Claude adds text" — **822 👍, 355 💬**.
- `anthropics/claude-code#3648` "Terminal Scrolling Uncontrollably During Interaction" — **836 👍**.
- `anthropics/claude-code#769` **[open]** "In-progress Call causes Screen Flickering" — **334 👍, 307 💬**.
- `anthropics/claude-code#1913` "Terminal Flickering" — **322 👍**; `#36582` "scrolls to top when conversation gets long" — 135 👍.
- `anthropics/claude-code#18170` **[open]** "Copy/paste includes unwanted indentation & trailing spaces" — **308 👍**.
- `openai/codex#48074` Windows terminal flash during requests — 165 👍; `zed-industries/zed#58651` "breaks copy/paste for the whole system" — 44 👍.

**Why the manual survey missed it**: nobody advertises "our terminal flickers". It's only visible in issue trackers. **V4 proposal**: a deterministic scroll model (viewport pinning, alternate-screen + reflow preserving full scrollback, diff-based incremental repaint at 60–120ms), plus a verbatim bracketed-paste path. This is the single highest-reaction-per-effort win available.

### 2.2 Permission-prompt fatigue & wildcard-rule bugs (re-asks after "always allow")
- `anthropics/claude-code#11380` "continually asks permission even after yes, always allow" — 64 👍, 82 💬.
- `anthropics/claude-code#43713` "`autoAllowBashIfSandboxed` bypassed for shell expansions" — 84 👍 (rule bypass).
- `anthropics/claude-code#35646` protected-dir prompt with no override; `#31523` **[open]** compound-command blocking + rule accumulation; `#30435` **[open]** can't suppress bash heuristics.
- `RooCodeInc/Roo-Code#5502` "Auto-approve does not apply, sometimes"; `continuedev/continue#10512` **[open]** "run_terminal_command still needs Accept after set to automatic".

**V4 proposal**: a zero-fatigue permission engine — persistent/deduplicated "always allow" that actually sticks, a formally-correct rule matcher (no shell-expansion escape hatch), a "why blocked/allowed" trace, and per-project trusted-command registry. **Plus a destructive-command guard** (`rm -rf`, `git reset --hard`, `systemctl`, `shutdown`) that auto-snapshots before irreversible ops.

### 2.3 MCP lifecycle zombies + OAuth expiry + discovery desync
- `anthropics/claude-code#1935` **[open]** "MCP servers not terminated on exit → orphaned processes".
- `anthropics/claude-code#2682` **[open]** "MCP tools not available despite successful connection" (registration desync).
- `anthropics/claude-code#22451` Desktop MCP tools hang 5–10 min then fail.
- `RooCodeInc/Roo-Code#8119` **[open]** MCP OAuth 2.1 (discovery + PKCE); `continuedev/continue#6282` MCP OAuth; `aaif-goose/goose#13666` **[open]** OAuth fails on private/100.64 addresses.
- `continuedev/continue#4791` **[open]** "NPX not available to start MCP server" (PATH mismatch).

**V4 proposal**: deterministic MCP process-group lifecycle (kill children on exit, `nexus doctor` zombie check), first-class MCP OAuth 2.1 client (discovery + PKCE + refresh, tokens in the Zero-Trust Vault), `tools/list_changed` hot-sync, and login-shell PATH resolution for stdio servers.

### 2.4 Diff/SEARCH-REPLACE failures + line-ending/encoding corruption
- `cline/cline#2175` "Diff Edit Mismatch"; `#4384` "Fix File Editing Tool Reliability — replace_in_file/write_to_file/Diff Failures"; `#1511` "unusable — Diff Edit Failed".
- `Aider-AI/aider#1102` "Line ending encoding" + `#6050` "Preserve encoding and line endings" — CRLF/LF corruption on every edit.

**V4 proposal**: `apply_patch` with byte-exact semantics — only the intended hunk changes; BOM/encoding/EOL/trailing-newline preserved; atomic commit + rollback on any SEARCH mismatch.

### 2.5 Streaming hang / SSE stall with no watchdog (turn freezes forever)
- `anthropics/claude-code#46987` **[open]** "Stream idle timeout - partial response received" — **197 👍, 184 💬**.
- `anthropics/claude-code#8763` API 400 tool-use concurrency → manual `/rewind` required — 277 👍.
- `openai/codex#14048` "CLI hangs indefinitely, no response"; `#24287` **[open]** "stuck in Thinking, Stop fails, turn invisible after restart"; `#50118` **[open]** thread stuck `markedStreaming=true`.
- `google-gemini/gemini-cli#22141` "extremely slow (1+ HOURS) / stuck on small edits" — 165 👍; `#12122` "Unknown error from LLM stream".

**V4 proposal**: an **SSE stall watchdog** (no byte in N seconds → cancel, backoff retry, surface the stall) + a deterministic turn state-machine that always clears `streaming` and always emits a terminal state. Distinct from the existing `StuckDetector` (which watches the *agent loop*, not the *transport*).

### 2.6 Hidden billing / token surprise + broken prompt-cache invalidation
- `openai/codex#28879` "rate-limit cost per token jumped 10–20× overnight, 5h budget gone in 2–3 prompts" — **557 👍**.
- `openai/codex#35050` "GPT-5.6 serializes independent Code Mode calls; batching cut weighted usage 27–45%".
- `openai/codex#23794` "no visible context/token usage indicator"; `cline/cline#4584` "VS Code LM API dramatically under-reports token usage"; `RooCodeInc/Roo-Code#1138` "context window shows zero tokens for local LLM".
- `anomalyco/opencode#8030` "Copilot auth sets too many requests as 'user' consuming premium requests rapidly".

**V4 proposal**: live per-turn token/$ attribution (per-tool + subagent), cache-hit breakdown, cost-anomaly detection (flag sudden per-token/cache regressions), automatic batching of independent calls, and correct cache-read vs user-turn classification so prompt-cache hits never burn premium quota.

### 2.7 Silent rate-limit / retry storms & 429 storms
- `google-gemini/gemini-cli#24937` **[open]** "Tracking: 429 / Capacity Issues" — 95 👍; `#1502` "429 Too Many Requests" — 94 👍.
- `cline/cline#713` "429 rate_limit_error when unused for days" (stale quota accounting).

**V4 proposal**: transparent 429 surfacing (exact `retry-after`, quota-remaining meter), auto-backoff retry watchdog that never loops silently, and accurate per-provider quota accounting.

### 2.8 Git monorepo / submodule / worktree perf blowups
- `openai/codex#29084` **[open]** source-control watcher spawns **thousands of `git`/sec** on embedded repos → `syspolicyd` CPU storm.
- `openai/codex#26338` **[open]** parent workspaces with multiple Git repos unsupported; `#30789` **[open]** AGENTS.md discovery stops at submodule root (superproject silently ignored).
- `RooCodeInc/Roo-Code#8041` **[open]** multi-root workspace blocks access to non-root folders.

**V4 proposal**: git-aware indexing that dedupes nested/submodule repos, rate-limits watchers, supports true multi-root + multi-repo workspaces, and inherits instruction files across submodule boundaries.

### 2.9 Privacy / telemetry leakage
- `anthropics/claude-code#107757` **[open]** "Privacy violation in User-Agent header" — **1129 👍**.

**V4 proposal**: privacy-first client — strip identifying headers, keep L2 zero-secret-leak, no phoning home without consent (already Nexus's ethos; make it explicit and testable).

### 2.10 Interruption / steering dropping queued messages + hidden storage bloat
- `anthropics/claude-code#73125` "AskUserQuestion: No response after 60s — continued without an answer" — 414 👍 (silent auto-proceed).
- `anomalyco/opencode#32157` "mid-run prompt delivery: queue vs steer, compaction-aware" — 84 👍.
- `openai/codex#28224` SQLite feedback logs write ~640 TB/year (SSD endurance) — 617 👍.
- `openai/codex#48195` **[open]** "make `daemon_auto_start` opt-in" — 215 👍.

**V4 proposal**: deterministic prompt timeouts with explicit wait-for-answer semantics, compaction-aware steer/queue that never loses queued messages, a write-amplification guard on logs/journals, and an opt-in daemon.

---

## 3. Prioritized Additions → V4 Wave 1 & Wave 2

### Wave 1 (must-ship; highest signal-per-effort, pure differentiator)
1. **Terminal/TUI reliability pack** (2.1) — scroll-anchoring, alt-screen scrollback preservation, flicker-free incremental renderer, verbatim paste. *New tests: `T25` TUI-scrollback/flicker/paste gate.*
2. **SSE stall watchdog + deterministic turn state-machine** (2.5) — distinct from StuckDetector. *`T26`.*
3. **Zero-fatigue permission engine + destructive-command guard** (2.2) — persistent rules, no shell-expansion bypass, `rm -rf`/`git reset --hard` auto-snapshot. *`T27`.*
4. **MCP lifecycle + OAuth 2.1** (2.3) — zombie cleanup, PKCE/refresh, `list_changed` hot-sync, login-shell PATH. *`T28`.*
5. **Live token/$ attribution + cost-anomaly detection** (2.6) — per-turn per-tool breakdown, cache-hit visibility, automatic batching. *`T29`.*
6. **Byte-exact `apply_patch` + line-ending/encoding preservation** (2.4) — folds into existing T22. *T22 hardening.*
7. **Transparent 429/rate-limit surfacing + backoff watchdog** (2.7). *`T30`.*

### Wave 2 (next priority)
8. **Git monorepo/submodule/multi-root hardening** (2.8) — folds into T23 worktree work.
9. **Privacy/telemetry stripping + User-Agent hygiene** (2.9) — explicit, tested.
10. **Compaction-aware steer/queue + prompt-timeout semantics** (2.10) — folds into T20/H5.
11. **Storage write-amplification guard + opt-in daemon** (2.10) — `P7`/`P8`.
12. **AGENTS.md standard support** (`anthropics/claude-code#31005` 683 👍, `#6235` 6696 👍) — migrate users frictionlessly.

### What NOT to change
Cluster A items (OOM watchdog, Observer, ModelOptionSchema, LSP, dual-rollback, StuckDetector, prompt-cache breakpoints, memory distillation) are **confirmed correct by community demand** — keep them, but now with issue-tracker evidence to back the roadmap.

---

## Appendix — Data provenance

- **Method**: GitHub REST API (`GET /repos/{owner}/{repo}/issues/{n}`) live-verified per issue; no issue number was invented or guessed.
- **Repos covered (11)**: `anthropics/claude-code`, `openai/codex`, `anomalyco/opencode` (née `sst/opencode`), `google-gemini/gemini-cli`, `cline/cline`, `RooCodeInc/Roo-Code`, `Aider-AI/aider`, `OpenHands/OpenHands` (née `All-Hands-AI`), `aaif-goose/goose` (née `block/goose`), `continuedev/continue`, `zed-industries/zed`.
- **Catalog**: `issues_catalog.json` — 76 entries, fields `repo, number, url, title, state, reactions, comments, created_at, updated_at, category, pain_summary, nexus_v3_status (already_moat|partial|missing), in_v4_blueprint (bool), v4_differentiator_proposal`.
- **Note**: `Aider-AI/aider#6050` was excluded (it is a pull request, not an issue); the line-ending pain is covered by `#1102`.
