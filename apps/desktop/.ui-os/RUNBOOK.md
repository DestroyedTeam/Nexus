# Nexus macOS Desktop (`apps/desktop`)

Native **Tauri v2 + React 19 + TypeScript** macOS graphical workbench and security control plane for **Nexus** (`nexusd`).

## Architectural Invariants

1. **100% Thin Native Surface (`Zero Embedded Agent Loop`)**:
   - Shares 100% of session state, optimistic-CAS revisions (`state_rev`), and ledger history with `nexus-cli` (`T3`) over `~/Library/Application Support/dev.nexus.harness/run/nexusd-ui.sock`.
   - Zero embedded LLM loop, zero direct reads of `nexus.db` or `vault.nxcfg`.
   - Standalone Cargo `[workspace]` in `src-tauri/Cargo.toml` referencing `../../../crates/nexus-types` and `../../../crates/nexus-protocol` without modifying the root workspace.
2. **9-Byte Binary Multiplexed UDS + Raw IPC Channel**:
   - `src-tauri/src/uds_client.rs` connects to `nexusd-ui.sock` (or runs `nexus_protocol::LoopbackDaemon` over `tokio::net::UnixStream::pair()` when launched with `--loopback`) with biased `0x01 ControlRpc` priority over `0x04 PtyStream` output floods.
   - Streams raw binary `WireFrame` packets (`0x02 SemanticEvent`, `0x03 TokenDelta`, `0x04 PtyStream`) to WebView as `ArrayBuffer` frames via Tauri `Channel<InvokeResponseBody::Raw>`.
3. **Touch ID Hardware L2 Seal & Write-Only Credential Envelopes**:
   - `src-tauri/src/touch_id.rs` invokes `objc2-local-authentication` (`LAContext`) on macOS to mint short-lived BLAKE3-verified `VMK_L2_Seal` tickets (`120s` TTL) and wipes secret payloads via `Zeroizing<String>` with zero readback IPC commands.
4. **WKWebView CJK IME Guard & 100% Dual-Channel `AXUIElement` Semantic Tree**:
   - `src/lib/imeGuard.ts` neutralizes WebKit Bug 165004 (`compositionend` -> `<35ms` / `keyCode === 229` ghost `Enter`/`Escape`) across React inputs, global shortcuts, and `xterm.js` (`screenReaderMode: true`) while preserving direct Chinese punctuation.
   - Zero `<div onClick>`; 100% interactive elements carry deterministic `id="nx-<surface>-<widget>-<key>"` + `data-automation-id` + explicit `aria-label` (`AXDOMIdentifier` + `AXDescription`).

## Build, Test & Run

```bash
# 1. Install frontend dependencies, run Vitest suite, and build production bundle
cd apps/desktop
bun install
bun run test
bun run build

# 2. Verify and build Tauri v2 macOS Rust shell
cd src-tauri
cargo test
cargo build --bin nexus-desktop

# 3. Launch standalone loopback workbench (serves dist on :1420 + LoopbackDaemon UDS pair)
cd ..
bun run preview --port 1420 --strictPort &
./src-tauri/target/debug/nexus-desktop --loopback
```

## White-Box E2E Probe (`nexus-ui-auto` × `RWI`)

Locked out by default (`ERR_E2E_DISABLED`). Activate only in dedicated test instances:

```bash
NEXUS_E2E_SESSION_TOKEN="<secret-token>" \
NEXUS_E2E_PROBE_SOCK="/tmp/nexus-e2e-probe.sock" \
./src-tauri/target/debug/nexus-desktop --loopback
```

When active, the window title is forced to `Nexus [E2E VERIFICATION INSTANCE]` and `/tmp/nexus-e2e-probe.sock` accepts `{"token":"<secret-token>"}\n` for constant-time BLAKE3-authenticated telemetry inspection.

## UI Quality OS Evidence Package (`.ui-os/`)

Full Studio Express + independent review & runtime verification artifacts are stored under `apps/desktop/.ui-os/`:
- `DESIGN.md`, `tokens.dtcg.json`, `direction-lock.json`, `frozen-activation-record.json`
- `reviews/design-review-receipt.json` & `reviews/uios-verify-receipt.json` (`verdict: "pass"`, `readinessStage: "studio_express_verified"`, `releaseEligible: false`)
- `runtime/runtime-01..05*.png`, `runtime/macos-ax-*.json`, `runtime/whitebox-probe-*.json`, `runtime/runtime-evidence-manifest.json`
