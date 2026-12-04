# Nexus Frozen Contracts & Generated Schemas

All wire contracts (`nexus-protocol`), configuration metadata (`nexus-types`), and plugin/skill manifests originate from Rust types with `schemars::JsonSchema` (and `ts-rs` once Desktop bindings are generated).

- Runtime application namespace: `dev.nexus.harness`
- Default macOS data directory: `~/Library/Application Support/dev.nexus.harness/`
- Privileged human UI/CLI socket: `run/nexusd-ui.sock` (`0600`, Seatbelt-blocked from all Agent subprocesses)
- Restricted agent callback socket: `run/nexusd-agent.sock` (`0600`)
