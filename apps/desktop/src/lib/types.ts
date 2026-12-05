/**
 * Canonical TypeScript domain & protocol types for Nexus macOS Desktop Workbench (V1 + V2 + V3).
 * Re-exported from `./wireProtocol` to preserve a single source of truth aligned with
 * `crates/nexus-types` and `crates/nexus-protocol`.
 */

export * from "./wireProtocol";

export type InspectorTab =
  | "git"
  | "diff"
  | "terminal"
  | "subagents"
  | "artifacts"
  | "preview"
  | "rwi"
  | "trace";
