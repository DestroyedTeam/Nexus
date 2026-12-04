# Nexus Desktop (macOS · Tauri v2 + React 19)

Owned by Long-Lived Thread `T4` (`branch: feat/nexus-desktop`).

## Architectural Invariants
1. Pure presentation & interactive control surface connecting to `nexusd-ui.sock` via `nexus-protocol` 9-byte binary multiplexed framing. Zero embedded Agent loop or plaintext config decryption.
2. Implements `WKWebView` CJK IME composition guard, Touch ID (`objc2-local-authentication`) for `L2` security settings, and semantic macOS `AXUIElement` contracts (`id="nx-<surface>-<widget>-<key>"` -> `AXDOMIdentifier`, `aria-label` -> `AXDescription`, Monaco `accessibilitySupport: "on"`, `xterm.js` `screenReaderMode: true`) for parallel `nexus-ui-auto` MCP × external `RWI` verification.
