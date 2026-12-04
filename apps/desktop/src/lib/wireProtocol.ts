/**
 * Mirror of `crates/nexus-types` & `crates/nexus-protocol`:
 * 9-byte binary multiplexed framing `[payload_len: u32 BE (4B)][frame_tag: u8 (1B)][channel_id: u32 BE (4B)]`
 */

export const FRAME_HEADER_LEN = 9;
export const MAX_FRAME_PAYLOAD_LEN = 16 * 1024 * 1024;

export enum FrameTag {
  ControlRpc = 0x01,
  SemanticEvent = 0x02,
  TokenDelta = 0x03,
  PtyStream = 0x04,
}

export interface DecodedWireFrame {
  tag: FrameTag;
  channelId: number;
  payload: Uint8Array;
}

export type SessionStatus =
  | "idle"
  | "running"
  | "interrupted_awaiting_approval"
  | "paused"
  | "completed"
  | "failed";

export type ConfigRiskLevel = "l0_safe" | "l1_sensitive" | "l2_forbidden";

export type ApprovalDecision = "approve_once" | "approve_for_session" | "deny";

export interface SessionSummary {
  session_id: string;
  project_id: string;
  title: string;
  worktree_path: string | null;
  branch: string | null;
  status: SessionStatus;
  state_rev: number;
  last_ledger_seq: number;
  last_stream_seq: number;
  updated_at_ms: number;
}

export interface ApprovalRequest {
  approval_id: string;
  session_id: string;
  expected_state_rev: number;
  risk_level: ConfigRiskLevel;
  title: string;
  summary: string;
  diff_preview: string | null;
  created_at_ms: number;
  expires_at_ms: number | null;
}

export type SemanticEventPayload =
  | { event: "session_created"; title: string }
  | { event: "user_prompt_committed"; prompt: string }
  | { event: "approval_pending"; request: ApprovalRequest }
  | {
      event: "approval_resolved";
      approval_id: string;
      decision: ApprovalDecision;
      resolved_by: string;
    }
  | { event: "turn_completed"; summary: string };

export interface SemanticEvent {
  session_id: string;
  ledger_seq: number;
  state_rev: number;
  payload: SemanticEventPayload;
}

export interface TokenDeltaPacket {
  sessionId: string;
  streamSeq: number;
  superstep: number;
  lane: "thinking" | "assistant" | "subagent";
  delta: string;
}

interface FlexibleTokenDeltaWire {
  sessionId?: string;
  session_id?: string;
  streamSeq?: number;
  stream_seq?: number;
  superstep?: number;
  state_rev?: number;
  lane?: string;
  reasoning?: boolean;
  delta?: string;
  text?: string;
}

/**
 * Decodes both camelCase Desktop loopback packets and snake_case live `nexusd`
 * (`session_id`, `lane: "reasoning" | "assistant"`, optional `superstep`) or raw UTF-8
 * `FrameTag::TokenDelta` payloads so live tokens never fall into `messagesBySession["undefined"]`.
 */
export function parseFlexibleTokenDelta(
  payload: Uint8Array,
  fallbackSessionId: string,
  fallbackStateRev: number
): TokenDeltaPacket | null {
  const rawText = decodeUtf8Payload(payload);
  if (!rawText) return null;

  try {
    const parsed = JSON.parse(rawText) as FlexibleTokenDeltaWire;
    if (parsed && typeof parsed === "object") {
      const sessionId = parsed.sessionId ?? parsed.session_id ?? fallbackSessionId;
      const delta = parsed.delta ?? parsed.text ?? "";
      if (!sessionId || !delta) return null;
      const rawLane = (parsed.lane ?? "").toLowerCase();
      const lane: TokenDeltaPacket["lane"] =
        parsed.reasoning === true || rawLane === "thinking" || rawLane === "reasoning"
          ? "thinking"
          : rawLane === "subagent"
            ? "subagent"
            : "assistant";
      return {
        sessionId,
        streamSeq: parsed.streamSeq ?? parsed.stream_seq ?? 0,
        superstep: parsed.superstep ?? parsed.state_rev ?? fallbackStateRev,
        lane,
        delta,
      };
    }
  } catch {
    // Live `nexus-session` may emit raw UTF-8 delta frames on lane 0x03.
  }

  if (!fallbackSessionId) return null;
  return {
    sessionId: fallbackSessionId,
    streamSeq: 0,
    superstep: fallbackStateRev,
    lane: "assistant",
    delta: rawText,
  };
}

export interface ConfigFieldMeta {
  path: string[];
  title: string;
  title_en?: string;
  description_zh: string;
  description_en?: string;
  risk_level: ConfigRiskLevel;
  is_secret: boolean;
  volatile_hot_reload: boolean;
}

export interface ConfigRevisionSummary {
  revision: number;
  generation: number;
  risk_level: ConfigRiskLevel;
  author_surface: string;
  summary: string;
}

export interface SecretSidecarSummary {
  cred_id: string;
  provider_scope: string;
  created_by: string;
  updated_at_ms: number;
  fingerprint_prefix: string;
}

export interface McpServerStatusSummary {
  name: string;
  transport: string;
  lazy_tier: string;
  status: string;
  tool_count: number;
  summary: string;
}

export interface PluginStatusSummary {
  id: string;
  format: string;
  installed: boolean;
  hooks_count: number;
  description: string;
}

export interface ComputerUseSubstrateStatus {
  enabled: boolean;
  preferred_substrate: string;
  rwi_binary_path: string;
  rwi_profile_path: string;
  rwi_binary_found: boolean;
  rwi_profile_found: boolean;
  rwi_agent_running: boolean;
  rwi_version: string | null;
  tool_count: number;
  paired_devices: string[];
  active_leases: string[];
  self_tamper_lock: boolean;
  live_hud_default: boolean;
  notes: string[];
}

export interface ComputerUseRouteDecision {
  computer_use_required: boolean;
  preferred_substrate: string;
  server_id: string;
  matched_signals: string[];
  recommended_tools: string[];
  deprioritized_fallbacks: string[];
  policy_summary: string;
}

export type ServerResponse =
  | {
      kind: "hello_ack";
      protocol_version: number;
      daemon_boot_id: string;
      daemon_version: string;
    }
  | { kind: "session_list"; sessions: SessionSummary[] }
  | { kind: "session_created"; summary: SessionSummary }
  | { kind: "attached"; summary: SessionSummary; missed_events: SemanticEvent[] }
  | { kind: "command_applied"; command_id: string; new_state_rev: number }
  | {
      kind: "already_resolved_idempotent";
      command_id: string;
      current_state_rev: number;
      resolved_by: string;
    }
  | {
      kind: "config_value";
      key: string;
      value: unknown;
      redacted: boolean;
      risk_level: ConfigRiskLevel;
      current_revision: number;
      meta: ConfigFieldMeta | null;
    }
  | { kind: "config_explained"; meta: ConfigFieldMeta }
  | {
      kind: "config_history_list";
      current_revision: number;
      entries: ConfigRevisionSummary[];
    }
  | { kind: "secret_sealed"; cred_id: string; sidecar: SecretSidecarSummary }
  | { kind: "secret_sidecar_list"; sidecars: SecretSidecarSummary[] }
  | { kind: "mcp_server_list"; servers: McpServerStatusSummary[] }
  | { kind: "plugin_catalog"; plugins: PluginStatusSummary[] }
  | { kind: "computer_use_status_report"; status: ComputerUseSubstrateStatus }
  | { kind: "computer_use_targets_report"; substrate: string; targets: unknown }
  | { kind: "computer_use_route_report"; decision: ComputerUseRouteDecision }
  | {
      kind: "computer_use_stopped";
      released_leases: number;
      canceled_ops: number;
      note: string;
    }
  | { kind: "error"; code: string; message: string };

export interface BiometricCapabilityInfo {
  biometricsAvailable: boolean;
  deviceOwnerAuthAvailable: boolean;
  devFallbackPermitted: boolean;
  detail: string;
}

export interface ShellBootstrapInfo {
  protocolVersion: number;
  transportMode: "live_uds" | "loopback_wire";
  socketPath: string;
  daemonBootId: string;
  e2eModeActive: boolean;
  windowTitle: string;
  biometrics: BiometricCapabilityInfo;
}

export interface TouchIdUnlockReceipt {
  unlocked: boolean;
  method: "biometrics" | "device_passcode" | "dev_fallback";
  sealTicketNonce: string;
  expiresAtMs: number;
  reasonEcho: string;
}

export interface SecretPresenceRecord {
  credId: string;
  providerLabel: string;
  envKey: string;
  configured: boolean;
  vaultGeneration: number;
  lastRotatedMs: number;
  fingerprintPrefix?: string;
}

export interface L2SecurityPolicyState {
  vaultGeneration: number;
  seatbeltStrictEnforced: boolean;
  auditTokenLineageEnforced: boolean;
  offlineLocalOnlyLock: boolean;
  denyUnverifiedMcpExec: boolean;
  keychainAntiRollbackGuard: boolean;
}

export interface DiffLineRow {
  rowId: string;
  kind: "context" | "add" | "del";
  oldLine: number | null;
  newLine: number | null;
  hashlineTag: string;
  content: string;
}

export interface DiffHunk {
  hunkId: string;
  header: string;
  riskNote: string;
  disposition: "pending" | "accepted" | "rejected";
  lines: DiffLineRow[];
}

export interface StagedFileDiff {
  fileKey: string;
  path: string;
  preBlake3: string;
  postBlake3: string;
  additions: number;
  deletions: number;
  lspStatus: string;
  hunks: DiffHunk[];
}

export function encodeWireFrame(
  tag: FrameTag,
  channelId: number,
  payload: Uint8Array
): Uint8Array {
  if (payload.byteLength > MAX_FRAME_PAYLOAD_LEN) {
    throw new RangeError(`WireFrame payload ${payload.byteLength} exceeds 16 MiB cap`);
  }
  const out = new Uint8Array(FRAME_HEADER_LEN + payload.byteLength);
  const view = new DataView(out.buffer, out.byteOffset, out.byteLength);
  view.setUint32(0, payload.byteLength, false);
  view.setUint8(4, tag);
  view.setUint32(5, channelId >>> 0, false);
  out.set(payload, FRAME_HEADER_LEN);
  return out;
}

export class WireFrameStreamDecoder {
  private pending = new Uint8Array(0);

  push(chunk: ArrayBuffer | Uint8Array): DecodedWireFrame[] {
    const incoming = chunk instanceof Uint8Array ? chunk : new Uint8Array(chunk);
    if (incoming.byteLength === 0) {
      return [];
    }

    let buffer: Uint8Array;
    if (this.pending.byteLength === 0) {
      buffer = incoming;
    } else {
      buffer = new Uint8Array(this.pending.byteLength + incoming.byteLength);
      buffer.set(this.pending, 0);
      buffer.set(incoming, this.pending.byteLength);
    }

    const frames: DecodedWireFrame[] = [];
    let offset = 0;

    while (buffer.byteLength - offset >= FRAME_HEADER_LEN) {
      const view = new DataView(buffer.buffer, buffer.byteOffset + offset, FRAME_HEADER_LEN);
      const payloadLen = view.getUint32(0, false);
      if (payloadLen > MAX_FRAME_PAYLOAD_LEN) {
        this.pending = new Uint8Array(0);
        throw new RangeError(`WireFrame payload ${payloadLen} exceeds max ${MAX_FRAME_PAYLOAD_LEN}`);
      }
      const totalLen = FRAME_HEADER_LEN + payloadLen;
      if (buffer.byteLength - offset < totalLen) {
        break;
      }
      const rawTag = view.getUint8(4);
      if (
        rawTag !== FrameTag.ControlRpc &&
        rawTag !== FrameTag.SemanticEvent &&
        rawTag !== FrameTag.TokenDelta &&
        rawTag !== FrameTag.PtyStream
      ) {
        this.pending = new Uint8Array(0);
        throw new Error(`Unknown WireFrame tag: 0x${rawTag.toString(16)}`);
      }
      const channelId = view.getUint32(5, false);
      const payload = buffer.slice(offset + FRAME_HEADER_LEN, offset + totalLen);
      frames.push({
        tag: rawTag as FrameTag,
        channelId,
        payload,
      });
      offset += totalLen;
    }

    this.pending = offset < buffer.byteLength ? buffer.slice(offset) : new Uint8Array(0);
    return frames;
  }
}

const utf8Decoder = new TextDecoder("utf-8");

export function decodeUtf8Payload(payload: Uint8Array): string {
  return utf8Decoder.decode(payload);
}
