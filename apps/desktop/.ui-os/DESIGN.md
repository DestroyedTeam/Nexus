# Nexus macOS Desktop — UI Quality OS Design & Craft Specification (`liquid-glass` + `ambient-hud`)

- **Project ID**: `nexus-desktop` (`apps/desktop`)
- **Route**: `Express Studio` (`studio_express_verified`; T3 Code / Codex-inspired calm macOS desktop architecture)
- **Dominant StylePack**: `liquid-glass` (*Selective macOS optical translucency on the left navigation sidebar and floating modals ONLY, while keeping the primary conversation canvas calm, solid, and high-contrast `>= 4.5:1` with continuous squircle geometry `12px–16px`, `1px` hairlines, and native SF Pro + PingFang SC typography*)
- **Secondary Native Influence**: `ambient-hud` (*Ultra-compact `30px` top-bar pill for RWI Native Computer Use lease status & 1-click Emergency Stop — rendered ONLY when RWI mode is active or leases exist*)
- **Target Profile**: `macos` (`Tauri v2` + `WKWebView` + `React 19` + `NSVisualEffectMaterial::Sidebar` + `objc2-local-authentication` Touch ID + `AXUIElement`)

---

## 1. Pre-Design Purge & Simplification Ledger

| Eliminated Anti-Pattern | Replacement in Ground-Up Rebuild | User Benefit |
| :--- | :--- | :--- |
| Overcrowded 12-pill header, 2-row `StateGraph` jargon banner, static `Subagent` capsules | Quiet `44px` drag-region top bar (sidebar toggle + full session title + subtle branch badge + drawer toggles) | Calm, content-first reading focus matching flagship AI harnesses |
| Fake demo artifacts (`SEED_MESSAGES`, `92.6% KV Cache Hit`, `84.0% Pool Quota`, `PR #48`, `Test L1 Gate`, `+1500-Line`) | Honest centered empty state with 4 clickable starter cards and live `nexusd` session/vault/RWI data | Zero deceptive telemetry; immediate clarity on real system state |
| Broken `Auto` theme (`dataset.theme` only, no `NSWindow::set_theme`) | True 3-mode `useAppearance` hook (`auto` / `dark` / `light`) calling `set_native_window_appearance` + `matchMedia` + Tauri `onThemeChanged` + CSS `color-scheme` + `nexusd` `ui.theme` sync | Native macOS vibrancy tracks OS Light/Dark cleanly with zero bleed-through |
| Mixed 95% English jargon & scattered Chinese fragments | Complete `zh-CN` (default) / `en-US` dictionary (`src/lib/i18n.ts`) synced with `nexusd` `ui.language` | Zero mixed Chinglish across every button, modal, empty state, and `aria-label` |
| Always-open split Diff/Terminal dock with colliding `WebGL2 + AX Reader` badges | Collapsible `380px` Right Inspector Drawer (**closed by default**) with clean 3-tab switcher (`Diff` / `Terminal` / `RWI`) and non-overlapping `28px` terminal bar | Maximum horizontal breathing room for prose and code |
| Standalone in-memory secret map in `touch_id.rs` | Live `nexusd` `vault.nxcfg` sealing (`rpc_seal_secret` / `rpc_list_secret_sidecars`) with BLAKE3 fingerprint sidecars and automatic `nexusd --serve` discovery/auto-spawn | Real encrypted persistence across CLI and Desktop |

---

## 2. Locked Surfaces & Critical States Matrix

| Surface | Primary User Job | Critical States | Key `AXDOMIdentifier` Anchors |
| :--- | :--- | :--- | :--- |
| **Left `liquid-glass` Sidebar (`248px`)** | Create/switch/fork live `nexusd` threads, open `⌘K` palette, switch `中 / EN`, switch `Auto / Dark / Light`, open Gear Settings (`⌘,`) | `empty_threads`, `active_thread`, `running`, `waiting_approval`, `collapsed_cmd_b` | `nx-sidebar-region-main`, `nx-sidebar-btn-new-thread`, `nx-sidebar-btn-locale`, `nx-sidebar-tablist-theme`, `nx-sidebar-btn-settings` |
| **Quiet Top Header Bar (`44px`)** | Read full session title & branch, toggle Inspector Drawer, monitor active RWI leases or L1 approvals | `quiet_default`, `rwi_ambient_hud_active`, `pending_l1_badge`, `sidebar_collapsed_traffic_clearance` | `nx-topbar-banner-main`, `nx-topbar-hud-rwi`, `nx-topbar-btn-rwi-stop`, `nx-topbar-btn-inspector-diff`, `nx-topbar-btn-inspector-terminal`, `nx-topbar-btn-inspector-rwi` |
| **Centered Conversation Canvas (`780px`)** | Read spacious conversation prose & syntax code blocks, expand 1-line reasoning trace, compose CJK-safe prompts with model & RWI toggle | `welcome_starters`, `streaming_tokens`, `thinking_disclosure`, `rwi_mode_enabled`, `ime_composing` | `nx-canvas-main-conversation`, `nx-composer-input-prompt`, `nx-composer-select-model`, `nx-composer-btn-rwi-toggle`, `nx-composer-btn-send` |
| **Collapsible Right Inspector Drawer (`380px`)** | Inspect session diffs, interact with shared PTY terminal, check live RWI substrate / targets / leases & trigger Emergency Stop | `closed_default`, `tab_diff_empty`, `tab_terminal_xterm`, `tab_rwi_live` | `nx-inspector-region-drawer`, `nx-inspector-tab-diff`, `nx-inspector-tab-terminal`, `nx-inspector-tab-rwi`, `nx-rwi-btn-emergency-stop` |
| **macOS Settings Modal (`820×560px`)** | Configure Appearance/Language/Font + Vault History Rollback, Models & Write-Only API Key Vault, RWI status, Touch ID L2 Security & Schema Explorer, MCP & Plugins | `tab_general`, `tab_models_sealed`, `tab_rwi`, `tab_security_touchid`, `tab_mcp_pillars` | `nx-settings-dialog-main`, `nx-settings-tab-general`, `nx-settings-tab-models`, `nx-settings-tab-rwi`, `nx-settings-tab-security`, `nx-settings-tab-mcp` |
| **L1 Human Confirmation Modal** | Review Before/After policy diff and resolve sensitive actions from `VerifiedHumanSurface` | `modal_open_bg_inert`, `deny_focused`, `resolved` | `nx-approval-dialog-card`, `nx-approval-btn-deny`, `nx-approval-btn-approve-once`, `nx-approval-btn-approve-session` |
| **Command Palette (`⌘K`)** | Fast keyboard search across threads, actions, appearance modes, and language | `open_0ms`, `filtered`, `ime_escape_guarded` | `nx-palette-dialog-main`, `nx-palette-input-search` |

---

## 3. Binding-Preservation Matrix

| Capability / RPC Binding | Native Tauri Command | Protocol RPC | UI Control Binding |
| :--- | :--- | :--- | :--- |
| Native macOS Window Theme | `set_native_window_appearance` | `ProposeConfigPatch` (`ui.theme`) | Sidebar theme tabs, Settings General, `⌘K` Palette |
| Bilingual Locale | `rpc_get_config` / `rpc_set_config` | `GetConfig` / `ProposeConfigPatch` (`ui.language`) | Sidebar `中 / EN`, Settings General, `⌘K` Palette |
| Session Lifecycle & Streaming | `rpc_list_sessions`, `rpc_create_session`, `rpc_attach_session`, `rpc_submit_prompt`, `subscribe_wire_stream` | `ListSessions`, `CreateSession`, `AttachSession`, `SubmitPrompt`, 9B `WireFrame` | Sidebar thread list, Composer, Welcome starters |
| Write-Only API Key Vault | `rpc_seal_secret`, `rpc_list_secret_sidecars` | `SealSecret`, `ListSecretSidecars` | Settings → Models & Credentials |
| Vault History & Rollback | `rpc_config_history`, `rpc_rollback_config`, `rpc_explain_config` | `ConfigHistory`, `RollbackConfig`, `ExplainConfig` | Settings → General & Security tabs |
| RWI Native Computer Use | `rpc_rwi_status`, `rpc_rwi_targets`, `rpc_rwi_route`, `rpc_rwi_emergency_stop` | `ComputerUseStatus`, `ComputerUseTargets`, `ComputerUseRoute`, `ComputerUseEmergencyStop` | Composer RWI toggle, Topbar Ambient HUD, Inspector RWI tab, Settings RWI tab |
| Built-in MCP Pillars & Plugins | `rpc_list_mcp_servers`, `rpc_list_plugins` | `ListMcpServers`, `ListPlugins` | Settings → MCP & Plugins |
| Touch ID L2 Security & L1 Gate | `authenticate_l2_touch_id`, `toggle_l2_security_policy`, `rpc_resolve_approval` | `ResolveApproval` + `objc2-local-authentication` | Settings → Security, L1 Approval Modal |

---

## 4. Typography, Icon Symmetry & Accessibility Fallbacks

- **Icons**: Consistent Lucide `1.75px` stroke bound to `currentColor` (`aria-hidden="true" focusable="false"`). Settings strictly uses the Gear (`Settings`) icon — zero hamburger icons.
- **Monogram Symmetry**: Every provider credential slot and MCP server uses `32×32px` squircle monogram tiles (`EntityMonogramTile`).
- **Accessibility**: Explicit `@media (prefers-reduced-motion: reduce)`, `@media (prefers-reduced-transparency: reduce)`, and `@media (prefers-contrast: more)` / `@media (forced-colors: active)` fallbacks plus full `WKWebView` Bug 165004 CJK IME composition guards.
