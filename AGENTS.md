# Nexus AI Harness — Project Engineering & Governance Rules (`AGENTS.md`)

All AI agents, harnesses, and contributors working in this repository MUST follow these permanent engineering mandates without waiting for the user to repeat them:

## 1. Mandatory Independent Reviewer Sign-Off on Every Material Change
- After completing ANY user-requested feature, fix, UX overhaul, or architectural upgrade (tests passing + packaged/verified), **ALWAYS** submit the commit range, diff summary, test counts, and live verification evidence to the long-lived independent Top-21 Reviewer thread (`thread:mcp:c428caf3-e6fe-42f0-8ca6-563649e5a859:79281f76-7b51-488f-bfab-d8c720a55a8c:0` — `[Nexus Top-21 独立冷峻终审官（长期常驻）]`) without waiting to be asked.
- The independent Reviewer MUST continuously evolve its evaluation rubric alongside the product (covering real cold-launch G1–G5 gates, long-session persistence & anti-early-stop rigor, verifiable acceptance gates, Desktop ↔ CLI parity, and flagship open-source harness depth).

## 2. Strict Desktop ↔ CLI / TUI Feature Parity
- Nexus is a dual-surface harness (`apps/desktop` + `crates/nexus-cli` backed by unified `crates/nexusd`).
- Whenever a capability, interaction flow, safety guard, or presentation upgrade is added or changed on Desktop (e.g., non-interrupting BTW/annotation steering, Full Access confirmation guard, clarification questions, human-readable tool presentation, continuation & persistence controls), audit and bring `crates/nexus-cli` (CLI subcommands + TUI) into parity in the same iteration or immediately after.

## 3. Lightweight Dogfooding & Self-Iteration via Nexus Itself
- During testing and iterative development, proactively delegate real **lightweight, appropriately scoped** engineering tasks (code reading, targeted audits, focused checks matched to Nexus's Magpie model tier such as `group/chatgpt-auto` / `auto/deepseek-v4.1-flash` / `group/hy4-flash-free`) to `~/.local/bin/nexus run` so we empirically observe Nexus's real-world behavior, tool friction, and early-stop tendencies firsthand and turn every real snag into concrete Nexus improvements.
- Keep dogfooded task difficulty calibrated to the model pool configured in Nexus; do not judge the harness solely on tasks requiring frontier-only reasoning beyond the configured model's tier.

## 4. Continuous Source-Code Study of Flagship Open-Source Harnesses
- Never design harness orchestration, prompts, context assembly, loop governance, or UX from READMEs or guesswork.
- Continuously excavate **real upstream source code** (pinned commits & exact files) of flagship open-source harnesses (`openai/codex`, `anomalyco/opencode`, `google-gemini/gemini-cli`, `pingdotgg/t3code`, Claude Code ecosystem, etc.) and systematically port proven structural invariants (persistence, acceptance verification, soft-steer loop recovery, spill-to-disk truncation, context diffing, CLI/Desktop ergonomics) into Nexus.

## 5. Non-Negotiable Release & Packaging Guardrails
- **0 bytes diff** on frozen parity/red-team test suites (`t1_*..t10_*`, `redteam_and_resilience.rs`, `workbench.test.tsx`, `t10_v3_parity.test.tsx`, `t25_v4_desktop_parity.test.tsx`).
- **0 native `<select>`** in production desktop UI; **0 Antigravity model IDs** in Nexus source or `dist/`.
- **Real-app verification required** for UI/runtime fixes: atomically install `/Applications/Nexus.app` via `./scripts/package-macos.sh && ./scripts/install-local.sh` (strictly never touching `/Applications/Nexus Memory System.app`, `/Applications/Nexus Memory Migrate.app`, `/Applications/Nexus Menu Bar.app`, `nms*`, or `nmm*`), cold-launch with zero env vars, and visually verify PIL-validated Retina screenshots.
- **Minimalist Icon + Hover Tips UI Grammar**: Prefer clean borderless-at-rest monochrome icons + hover micro-tooltips + clear active/warning states (and secondary confirmation for high-risk modes like Full Access) over verbose icon+text button walls.
