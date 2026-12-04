# Nexus macOS Desktop — UI Quality OS Design & Craft Specification (`uios-studio` + `DirectionLock`)

- **Project ID**: `nexus-desktop` (`apps/desktop`)
- **Route**: `Express Studio` + Formal Independent `uios-design-review` (`DirectionLock`) + Independent `uios-verify` Runtime & AX Audit (`studio_express_verified`; formal cryptographic OS capture broker `release_eligible: false`)
- **Dominant StylePack**: `neural-console` (*Approved Overlay — Tech-forward obsidian-anchored AI harness console with symmetric card clarity and restrained radial ambient mesh `<= 10%` alpha*)
- **Secondary Native Influence**: `liquid-glass` (*Approved Overlay — macOS `NSVisualEffectMaterial::Sidebar` translucency, continuous squircle geometry, `>= 74%` backing scrim floor, and `1px` top-edge specular rim*)
- **Experience Template**: `master-detail-inspector` + Guided Linear Stage/Approve/Rollback Flow
- **Target Profile**: `macos` (`Tauri v2` + `WKWebView` + `React 19` + `objc2-local-authentication` Touch ID + `AXUIElement`)

---

## 1. Pre-Design Delete / Merge Simplification Ledger (`uios-orchestrate`)

| Eliminated / Merged Anti-Pattern | Replacement in `DirectionLock` | User / Operational Benefit |
| :--- | :--- | :--- |
| Separate disconnected tabs for Code Diff vs PTY Terminal | Unified **Dual Engineering Dock** (`Diff` top + `Shared PTY` bottom) with hover-reveal pointer-captured resizable splitter | Developers inspect `2PC CAS` hunks and live `cargo test` PTY output simultaneously without context-switching |
| Duplicate scattered status bars across top and bottom | Single top **9B Mux Live Header Rail** (`rev #N`, `[E2E VERIFICATION INSTANCE]`, 3-Mode Theme Switcher, `⌘K`) + Sidebar **Subscription Pool & KV Cache Capsule** | Zero chrome clutter; 1 primary navigation tree and 1 primary CTA per task surface |
| Plain text / asymmetric provider & plugin rows | **100% Symmetric `32×32px` Geometric Monogram Tiles** across all L2 Credential Envelopes and Marketplace Packages | Uniform visual weight and scannability with zero missing/blank brand placeholders |
| Silent disabled buttons in L2 Security Vault | Cohesive dimmed icon+label + **Inline Lock Reason Pill** (`Locked — Authenticate Touch ID above`) | Immediate wayfinding and zero mystery disabled states |

---

## 2. Seven Locked Surfaces & Critical States Matrix

| Cell ID | Surface | Primary User Job | Required Critical States | Key `AXDOMIdentifier` Anchors |
| :--- | :--- | :--- | :--- | :--- |
| `cell-01-sidebar` | Multi-Project & Worktree Sidebar | Switch long-lived sessions, monitor Git worktree branches, L1 queue & KV cache hit rate | `running`, `interrupted_awaiting_approval`, `idle`, `l1_urgent_queue` | `nx-sidebar-tree-sessions`, `nx-sidebar-btn-new-session`, `nx-sidebar-region-quota` |
| `cell-02-stream-graph` | Elastic `StateGraph` + Session Stream | Inspect `ReasonNode ⇄ ActNode` / `FanOut` `EffectIntent`, audit Clean-Room SubAgent slices, send CJK-safe prompts | `fast_loop`, `node_inspected`, `subagent_expanded`, `ime_composing_guarded` | `nx-graph-region-topology`, `nx-stream-group-subagents`, `nx-composer-input-prompt` |
| `cell-03-diff-dock` | Virtualized 2PC CAS Diff Viewer | Review `blake3`-anchored hunks at 120Hz (1,500+ rows virtualized), Accept/Reject per hunk, check PR status | `pending_hunk`, `accepted_hunk`, `rejected_hunk`, `virtual_stress_1500` | `nx-diff-tablist-files`, `nx-diff-btn-accept-*`, `nx-diff-btn-reject-*` |
| `cell-04-pty-dock` | Embedded WebGL2 `xterm.js` PTY | Live shared `nexus-pty-shim` terminal with `screenReaderMode: true` & CJK `.xterm-helper-textarea` guard | `webgl_active`, `dom_fallback`, `quick_cmd_exec` | `nx-terminal-region-main`, `nx-terminal-input-main`, `nx-terminal-toolbar-quick` |
| `cell-05-l1-modal` | Anti-Spoofing Native L1 Approval `<dialog>` | Compare Before/After scope diff, enforce `VerifiedHumanSurface`, resolve or auto-dismiss `<2ms` on CLI CAS race | `modal_open_bg_inert`, `approved_once`, `cli_race_idempotent_dismiss` | `nx-approval-dialog-card`, `nx-approval-btn-approve-once`, `nx-approval-btn-deny` |
| `cell-06-l2-vault` | Touch ID L2 Security Center | Unlock `VMK_L2_Seal` via Touch ID, seal Write-Only (`role="secret"`) API keys, toggle Seatbelt/Lineage switches, browse explainable L0/L1/L2 schema | `locked_with_reason`, `touchid_unlocked`, `secret_sealed_wiped`, `l0_instant_rollback` | `nx-security-btn-touchid-unlock`, `nx-security-input-secret-*`, `nx-security-switch-*` |
| `cell-07-marketplace` | MCP Registry & `.claude-plugin` Market | Search packages, audit static Seatbelt/network/secret permissions before install, toggle or rollback versions | `catalog_filtered`, `static_audit_inspected`, `l1_install_triggered`, `version_rolled_back` | `nx-market-input-search`, `nx-market-tablist-formats`, `nx-market-region-audit` |

---

## 3. Studio Craft, Typography, Icon Symmetry & Motion Rules

1. **3-Mode System Appearance Engine (`three-mode-system-appearance-engine`)**:
   - Defaults to `system` (live OS `prefers-color-scheme` listener) with explicit user-selectable `dark` and `light` modes in the header (`nx-header-tablist-theme` -> `System` / `Dark` / `Light`), plus `@media (prefers-contrast: more)` & `@media (forced-colors: active)` and `@media (prefers-reduced-transparency: reduce)` solid surface fallbacks.
   - Zero hardcoded dark-only rgba cards in Light mode: all sub-surfaces (`quota-capsule`, `diff-meta-strip`, `xterm-frame`) bind to semantic CSS custom properties (`--nx-bg-sunken`, `--nx-bg-elevated`, `--nx-fg-primary`).
2. **100% Symmetric Icon & Monogram Grammar**:
   - Primary glyph family: `lucide-react` (`stroke-width: 1.85`, `color: currentColor`, `aria-hidden="true" focusable="false"`).
   - Security / Settings surface uses `Shield` & `SlidersHorizontal` (strictly zero 3-line hamburger icons).
   - Every L2 Provider (`Anthropic`, `OpenAI`, `Gemini`, `DeepSeek`) and every Marketplace Package (`MCP`, `Plugin`, `Skill`) renders inside an optically uniform `32×32px` continuous-squircle monogram badge (`border-radius: 8px`, `1px` specular hairline).
3. **CJK + Tabular Typography**:
   - UI Sans: `-apple-system, BlinkMacSystemFont, "SF Pro Text", "Inter", "PingFang SC", "Hiragino Sans GB", "Noto Sans CJK SC", sans-serif` (`13px` / `1.45`).
   - Display: `"SF Pro Display", "PingFang SC", sans-serif` (`letter-spacing: -0.018em`).
   - Code / Hashes / Sequence Counters: `"JetBrains Mono", "SF Mono", Menlo, "PingFang SC", monospace` with mandatory `font-variant-numeric: tabular-nums` on every counter, latency, rev, and diff gutter.
4. **Ghost Rail Scrollbars & Draggable Split Handle (`ghost-rail-transient-scrollbar`)**:
   - Custom slim `6px -> 8px` translucent rounded scrollbar thumbs across session tree, stream, diff viewport, and surfaces; hover-reveal vertical & horizontal splitters with `setPointerCapture` 1:1 tracking and keyboard `ArrowLeft/Right` accessibility (`role="separator"`).
5. **Frequency-Gated Motion & Accessibility**:
   - `0ms` transition on `⌘K` Command Palette, `⌘1..3` surface tabs, and arrow-key session navigation.
   - `100ms cubic-bezier(0.22, 1, 0.36, 1)` `scale(0.975)` pointer-down tactile press feedback.
   - `175ms cubic-bezier(0.22, 1, 0.36, 1)` modal enter from `scale(0.96)` + `opacity: 0` (never `scale(0)`, never `ease-in`, never `transition: all`).
