import { Channel, invoke } from "@tauri-apps/api/core";
import { getCurrentWindow } from "@tauri-apps/api/window";
import {
  type ApprovalDecision,
  type ApprovalRequest,
  type ComputerUseSubstrateStatus,
  type ConfigFieldMeta,
  type ConfigRevisionSummary,
  type DecodedWireFrame,
  FrameTag,
  type L2SecurityPolicyState,
  type McpServerStatusSummary,
  type PluginStatusSummary,
  type SecretPresenceRecord,
  type SecretSidecarSummary,
  type SemanticEvent,
  type ServerResponse,
  type SessionSummary,
  type ShellBootstrapInfo,
  type TokenDeltaPacket,
  type TouchIdUnlockReceipt,
  WireFrameStreamDecoder,
  encodeWireFrame,
} from "./wireProtocol";

export interface UiTelemetryPayload {
  appliedStreamSeq: number;
  appliedLedgerSeq: number;
  activeSessionId: string | null;
  stateRev: number;
  consoleErrorCount: number;
  axInteractiveCount: number;
  pendingApprovalIds: string[];
  activeSurface: string;
  imeComposing: boolean;
  xtermScreenReaderMode: boolean;
}

export function isTauriRuntime(): boolean {
  return (
    typeof window !== "undefined" &&
    Boolean((window as unknown as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__)
  );
}

const utf8Encoder = new TextEncoder();

function computeShortFingerprint(input: string): string {
  let h1 = 0x811c9dc5;
  let h2 = 0x9e3779b1;
  for (let i = 0; i < input.length; i++) {
    const c = input.charCodeAt(i);
    h1 = Math.imul(h1 ^ c, 0x01000193);
    h2 = Math.imul(h2 ^ (c + i), 0x85ebca6b);
  }
  const partA = (h1 >>> 0).toString(16).padStart(8, "0");
  const partB = (h2 >>> 0).toString(16).padStart(8, "0");
  return `${partA}${partB}`.slice(0, 12);
}

const PREVIEW_CONFIG_CATALOG: ConfigFieldMeta[] = [
  {
    path: ["ui", "theme"],
    title: "界面外观主题",
    title_en: "Appearance Theme",
    description_zh: "切换 CLI 与 macOS 桌面共享外观模式（auto 跟随系统 / dark 深色 / light 浅色）。",
    description_en: "Switch shared CLI & macOS Desktop appearance (`auto` / `dark` / `light`).",
    risk_level: "l0_safe",
    is_secret: false,
    volatile_hot_reload: true,
  },
  {
    path: ["ui", "language"],
    title: "界面显示语言",
    title_en: "Display Language",
    description_zh: "切换 CLI TUI 与 macOS 桌面全局显示语言（zh-CN 简体中文 / en-US English）。",
    description_en: "Switch global display language across CLI TUI and macOS Desktop (`zh-CN` / `en-US`).",
    risk_level: "l0_safe",
    is_secret: false,
    volatile_hot_reload: true,
  },
  {
    path: ["ui", "font_size"],
    title: "正文字号",
    title_en: "Editor & Chat Font Size",
    description_zh: "调整对话流与代码差异视图正文字号（10–28）。",
    description_en: "Adjust font size for conversation stream and diff views (10–28).",
    risk_level: "l0_safe",
    is_secret: false,
    volatile_hot_reload: true,
  },
  {
    path: ["routing", "session_primary"],
    title: "主会话默认模型",
    title_en: "Primary Session Model",
    description_zh: "在已授信 Provider 池中切换长程主会话默认模型。",
    description_en: "Select the default model slot for long-lived primary sessions.",
    risk_level: "l0_safe",
    is_secret: false,
    volatile_hot_reload: true,
  },
  {
    path: ["security", "sandbox_enabled"],
    title: "macOS Seatbelt 强隔离沙箱开关",
    title_en: "macOS Seatbelt Mandatory Sandbox",
    description_zh: "核心安全底线：严禁任何 AI/MCP 关闭沙箱，仅限人类在安全中心刷 Touch ID 修改。",
    description_en: "L2 baseline: AI/MCP can never disable Seatbelt sandboxing; requires Touch ID in Nexus.app.",
    risk_level: "l2_forbidden",
    is_secret: false,
    volatile_hot_reload: false,
  },
  {
    path: ["security", "computer_use_self_tamper_lock"],
    title: "Computer Use 防自审批与鉴权硬锁",
    title_en: "Computer Use Anti-Self-Tamper Lock",
    description_zh: "核心安全底线：永久禁止 AI 通过 RWI 操控 Nexus.app 审批弹窗、钥匙串或 Touch ID 鉴权框。",
    description_en: "L2 baseline: blocks AI from using RWI Computer Use to click Nexus approvals, Keychain, or Touch ID.",
    risk_level: "l2_forbidden",
    is_secret: false,
    volatile_hot_reload: false,
  },
];

const PREVIEW_MCP_SERVERS: McpServerStatusSummary[] = [
  {
    name: "nexus-computer-use",
    transport: "managed-rwi-sidecar",
    lazy_tier: "tier1-default-primary",
    status: "standby",
    tool_count: 53,
    summary: "RWI Native Computer Use substrate for desktop, window, and browser control.",
  },
  {
    name: "nexus-config",
    transport: "in-process-zero-copy",
    lazy_tier: "core-resident",
    status: "healthy",
    tool_count: 5,
    summary: "Explainable L0/L1/L2 configuration schema, CAS patches, and redacted secret metadata.",
  },
  {
    name: "nexus-fs",
    transport: "in-process-zero-copy",
    lazy_tier: "core-resident",
    status: "healthy",
    tool_count: 6,
    summary: "Optimistic-CAS single and 2PC transactional batch workspace file operations.",
  },
  {
    name: "nexus-pty",
    transport: "in-process-zero-copy",
    lazy_tier: "core-resident",
    status: "healthy",
    tool_count: 4,
    summary: "Seatbelt-isolated shared PTY execution with live streaming and hot-upgrade shim.",
  },
  {
    name: "nexus-memory",
    transport: "in-process-zero-copy",
    lazy_tier: "core-resident",
    status: "healthy",
    tool_count: 5,
    summary: "Four-tier FTS5 session & project memory with bounded summary card injection.",
  },
  {
    name: "nexus-git",
    transport: "in-process-zero-copy",
    lazy_tier: "tier1-lazy",
    status: "healthy",
    tool_count: 6,
    summary: "Isolated worktree lifecycle, status, and safe diff staging tools.",
  },
  {
    name: "nexus-lsp",
    transport: "in-process-zero-copy",
    lazy_tier: "tier1-lazy",
    status: "healthy",
    tool_count: 4,
    summary: "Fast symbol lookup, diagnostics, and reference inspection for code edits.",
  },
  {
    name: "nexus-web",
    transport: "in-process-zero-copy",
    lazy_tier: "tier1-lazy",
    status: "healthy",
    tool_count: 3,
    summary: "Policy-checked documentation search and safe HTTP content fetch.",
  },
];

class BrowserPreviewFallbackDaemon {
  private sessions: SessionSummary[] = [];
  private approvals = new Map<string, ApprovalRequest>();
  private resolvedBy = new Map<string, string>();
  private listeners = new Set<(raw: Uint8Array) => void>();
  private streamSeq = 1;

  private configState: Record<string, unknown> = {
    "ui.theme": "auto",
    "ui.language": "zh-CN",
    "ui.font_size": 14,
    "routing.session_primary": "auto/deepseek-v4-pro",
  };
  private configRevision = 1;
  private configSnapshots = new Map<number, Record<string, unknown>>([
    [1, { "ui.theme": "auto", "ui.language": "zh-CN", "ui.font_size": 14, "routing.session_primary": "auto/deepseek-v4-pro" }],
  ]);
  private configHistoryEntries: ConfigRevisionSummary[] = [
    {
      revision: 1,
      generation: 1,
      risk_level: "l0_safe",
      author_surface: "nexusd",
      summary: "Initial vault baseline (ui.theme=auto, ui.language=zh-CN)",
    },
  ];

  private sidecars = new Map<string, SecretSidecarSummary>();
  private policy: L2SecurityPolicyState = {
    vaultGeneration: 1,
    seatbeltStrictEnforced: true,
    auditTokenLineageEnforced: true,
    offlineLocalOnlyLock: false,
    denyUnverifiedMcpExec: true,
    keychainAntiRollbackGuard: true,
  };
  private unlockedTicket: string | null = null;
  private rwiState: ComputerUseSubstrateStatus = {
    enabled: true,
    preferred_substrate: "rwi",
    rwi_binary_path: "~/Library/Application Support/RealWorldInteraction/client-v1/bin/rwi-mcp",
    rwi_profile_path: "~/Library/Application Support/RealWorldInteraction/client-v1/profile.json",
    rwi_binary_found: false,
    rwi_profile_found: false,
    rwi_agent_running: false,
    rwi_version: null,
    tool_count: 0,
    paired_devices: [],
    active_leases: [],
    self_tamper_lock: true,
    live_hud_default: true,
    notes: ["Loopback preview mode; connect to live nexusd for hardware RWI Computer Use."],
  };

  subscribe(cb: (raw: Uint8Array) => void): () => void {
    this.listeners.add(cb);
    const banner =
      "\x1b[36mnexus\x1b[0m · shared PTY ready\r\n" +
      "\x1b[32mnexus@macos\x1b[0m:\x1b[34mmain\x1b[0m$ ";
    queueMicrotask(() => {
      cb(encodeWireFrame(FrameTag.PtyStream, 1, utf8Encoder.encode(banner)));
    });
    return () => this.listeners.delete(cb);
  }

  private broadcast(tag: FrameTag, channelId: number, payload: Uint8Array) {
    const raw = encodeWireFrame(tag, channelId, payload);
    for (const fn of this.listeners) {
      fn(raw);
    }
  }

  listSessions(): ServerResponse {
    return { kind: "session_list", sessions: structuredClone(this.sessions) };
  }

  createSession(projectId: string, title: string): ServerResponse {
    const sid = `ses_01JNXS${Math.random().toString(36).slice(2, 10).toUpperCase()}`;
    const summary: SessionSummary = {
      session_id: sid,
      project_id: projectId,
      title,
      worktree_path: null,
      branch: "main",
      status: "idle",
      state_rev: 1,
      last_ledger_seq: 1,
      last_stream_seq: 0,
      updated_at_ms: Date.now(),
    };
    this.sessions = [summary, ...this.sessions];
    const ev: SemanticEvent = {
      session_id: sid,
      ledger_seq: 1,
      state_rev: 1,
      payload: { event: "session_created", title },
    };
    this.broadcast(FrameTag.SemanticEvent, 0, utf8Encoder.encode(JSON.stringify(ev)));
    return { kind: "session_created", summary };
  }

  attachSession(sessionId: string): ServerResponse {
    const found = this.sessions.find((s) => s.session_id === sessionId) ?? this.sessions[0];
    if (!found) {
      return { kind: "error", code: "NOT_FOUND", message: "Session not found" };
    }
    const missed: SemanticEvent[] = [];
    for (const req of this.approvals.values()) {
      if (req.session_id === found.session_id) {
        missed.push({
          session_id: found.session_id,
          ledger_seq: found.last_ledger_seq,
          state_rev: found.state_rev,
          payload: { event: "approval_pending", request: structuredClone(req) },
        });
      }
    }
    return { kind: "attached", summary: structuredClone(found), missed_events: missed };
  }

  submitPrompt(sessionId: string, expectedRev: number, prompt: string): ServerResponse {
    const s = this.sessions.find((x) => x.session_id === sessionId);
    if (!s) {
      return { kind: "error", code: "NOT_FOUND", message: "Session not found" };
    }
    if (s.state_rev !== expectedRev) {
      return {
        kind: "error",
        code: "CAS_CONFLICT",
        message: `Expected state_rev ${expectedRev}, actual ${s.state_rev}`,
      };
    }
    s.state_rev += 1;
    s.last_ledger_seq += 1;
    s.status = "running";
    s.updated_at_ms = Date.now();
    const turnRev = s.state_rev;

    const ev: SemanticEvent = {
      session_id: sessionId,
      ledger_seq: s.last_ledger_seq,
      state_rev: turnRev,
      payload: { event: "user_prompt_committed", prompt },
    };
    this.broadcast(FrameTag.SemanticEvent, 0, utf8Encoder.encode(JSON.stringify(ev)));

    setTimeout(() => {
      const thinkPkt: TokenDeltaPacket = {
        sessionId,
        streamSeq: this.streamSeq++,
        superstep: turnRev,
        lane: "thinking",
        delta: "Analyzing request and checking workspace context…",
      };
      this.broadcast(FrameTag.TokenDelta, 0, utf8Encoder.encode(JSON.stringify(thinkPkt)));

      const textPkt: TokenDeltaPacket = {
        sessionId,
        streamSeq: this.streamSeq++,
        superstep: turnRev,
        lane: "assistant",
        delta: `Completed request: ${prompt}`,
      };
      this.broadcast(FrameTag.TokenDelta, 0, utf8Encoder.encode(JSON.stringify(textPkt)));

      const doneEv: SemanticEvent = {
        session_id: sessionId,
        ledger_seq: s.last_ledger_seq,
        state_rev: turnRev,
        payload: { event: "turn_completed", summary: `Turn #${turnRev} completed` },
      };
      s.status = "idle";
      this.broadcast(FrameTag.SemanticEvent, 0, utf8Encoder.encode(JSON.stringify(doneEv)));
    }, 15);

    return { kind: "command_applied", command_id: "cmd_preview", new_state_rev: turnRev };
  }

  resolveApproval(
    sessionId: string,
    approvalId: string,
    expectedRev: number,
    decision: ApprovalDecision,
    actor = "Nexus.app"
  ): ServerResponse {
    const s = this.sessions.find((x) => x.session_id === sessionId);
    if (!s) {
      return { kind: "error", code: "NOT_FOUND", message: "Session not found" };
    }
    const existingActor = this.resolvedBy.get(approvalId);
    if (existingActor) {
      return {
        kind: "already_resolved_idempotent",
        command_id: "cmd_idempotent",
        current_state_rev: s.state_rev,
        resolved_by: existingActor,
      };
    }
    if (!this.approvals.has(approvalId)) {
      return { kind: "error", code: "APPROVAL_NOT_FOUND", message: "Approval missing" };
    }
    if (s.state_rev !== expectedRev) {
      return {
        kind: "error",
        code: "CAS_CONFLICT",
        message: `CAS mismatch: expected ${expectedRev}, actual ${s.state_rev}`,
      };
    }
    this.approvals.delete(approvalId);
    this.resolvedBy.set(approvalId, actor);
    s.state_rev += 1;
    s.last_ledger_seq += 1;
    s.status = "running";
    const ev: SemanticEvent = {
      session_id: sessionId,
      ledger_seq: s.last_ledger_seq,
      state_rev: s.state_rev,
      payload: {
        event: "approval_resolved",
        approval_id: approvalId,
        decision,
        resolved_by: actor,
      },
    };
    this.broadcast(FrameTag.SemanticEvent, 0, utf8Encoder.encode(JSON.stringify(ev)));
    return { kind: "command_applied", command_id: "cmd_resolve", new_state_rev: s.state_rev };
  }

  injectApproval(
    sessionId: string,
    title: string,
    summary: string,
    diffPreview: string | null
  ): ApprovalRequest {
    let s = this.sessions.find((x) => x.session_id === sessionId) ?? this.sessions[0];
    if (!s) {
      const created = this.createSession("prj_default", "Approval Session");
      if (created.kind === "session_created") {
        s = this.sessions[0];
      }
    }
    s.state_rev += 1;
    s.last_ledger_seq += 1;
    s.status = "interrupted_awaiting_approval";
    const req: ApprovalRequest = {
      approval_id: `apr_${Math.random().toString(36).slice(2, 10).toUpperCase()}`,
      session_id: s.session_id,
      expected_state_rev: s.state_rev,
      risk_level: "l1_sensitive",
      title,
      summary,
      diff_preview: diffPreview,
      created_at_ms: Date.now(),
      expires_at_ms: null,
    };
    this.approvals.set(req.approval_id, req);
    const ev: SemanticEvent = {
      session_id: s.session_id,
      ledger_seq: s.last_ledger_seq,
      state_rev: s.state_rev,
      payload: { event: "approval_pending", request: structuredClone(req) },
    };
    this.broadcast(FrameTag.SemanticEvent, 0, utf8Encoder.encode(JSON.stringify(ev)));
    return req;
  }

  getConfig(key: string): ServerResponse {
    const meta = PREVIEW_CONFIG_CATALOG.find((m) => m.path.join(".") === key) ?? null;
    return {
      kind: "config_value",
      key,
      value: this.configState[key] ?? null,
      redacted: false,
      risk_level: meta?.risk_level ?? "l0_safe",
      current_revision: this.configRevision,
      meta,
    };
  }

  setConfig(key: string, value: unknown): ServerResponse {
    this.configState = { ...this.configState, [key]: value };
    this.configRevision += 1;
    this.configSnapshots.set(this.configRevision, { ...this.configState });
    this.configHistoryEntries = [
      {
        revision: this.configRevision,
        generation: this.policy.vaultGeneration,
        risk_level: "l0_safe",
        author_surface: "Nexus.app",
        summary: `Set ${key} = ${JSON.stringify(value)}`,
      },
      ...this.configHistoryEntries,
    ];
    return {
      kind: "command_applied",
      command_id: `cmd_cfg_${this.configRevision}`,
      new_state_rev: this.configRevision,
    };
  }

  explainConfig(key: string): ServerResponse {
    const meta = PREVIEW_CONFIG_CATALOG.find((m) => m.path.join(".") === key);
    if (meta) {
      return { kind: "config_explained", meta };
    }
    return {
      kind: "config_explained",
      meta: {
        path: key.split(".").filter(Boolean),
        title: `配置项 ${key}`,
        title_en: `Setting ${key}`,
        description_zh: "受 nexus-vault 策略管理的配置路径。",
        description_en: "Configuration path governed by nexus-vault risk policy.",
        risk_level: key.startsWith("security.") ? "l2_forbidden" : "l0_safe",
        is_secret: key.startsWith("credentials."),
        volatile_hot_reload: !key.startsWith("security."),
      },
    };
  }

  configHistory(limit: number): ServerResponse {
    return {
      kind: "config_history_list",
      current_revision: this.configRevision,
      entries: this.configHistoryEntries.slice(0, limit),
    };
  }

  rollbackConfig(targetRevision: number): ServerResponse {
    const snap = this.configSnapshots.get(targetRevision);
    if (!snap) {
      return {
        kind: "error",
        code: "ERR_CONFIG_ROLLBACK",
        message: `Revision #${targetRevision} not found`,
      };
    }
    this.configState = { ...snap };
    this.configRevision += 1;
    this.configSnapshots.set(this.configRevision, { ...this.configState });
    this.configHistoryEntries = [
      {
        revision: this.configRevision,
        generation: this.policy.vaultGeneration,
        risk_level: "l0_safe",
        author_surface: "Nexus.app",
        summary: `Rollback to revision #${targetRevision}`,
      },
      ...this.configHistoryEntries,
    ];
    return {
      kind: "command_applied",
      command_id: `cmd_rb_${this.configRevision}`,
      new_state_rev: this.configRevision,
    };
  }

  sealSecretRpc(credId: string, providerScope: string, secretValue: string): ServerResponse {
    if (secretValue.trim().length < 6) {
      return {
        kind: "error",
        code: "ERR_SECRET_TOO_SHORT",
        message: "Credential must be at least 6 characters",
      };
    }
    this.policy.vaultGeneration += 1;
    const sidecar: SecretSidecarSummary = {
      cred_id: credId,
      provider_scope: providerScope,
      created_by: "Nexus.app",
      updated_at_ms: Date.now(),
      fingerprint_prefix: computeShortFingerprint(secretValue.trim()),
    };
    this.sidecars.set(credId, sidecar);
    return { kind: "secret_sealed", cred_id: credId, sidecar };
  }

  listSecretSidecars(): ServerResponse {
    return {
      kind: "secret_sidecar_list",
      sidecars: Array.from(this.sidecars.values()),
    };
  }

  rwiStatus(): ServerResponse {
    return {
      kind: "computer_use_status_report",
      status: structuredClone(this.rwiState),
    };
  }

  rwiTargets(): ServerResponse {
    return {
      kind: "computer_use_targets_report",
      substrate: "rwi",
      targets: { devices: this.rwiState.paired_devices },
    };
  }

  rwiRoute(prompt: string): ServerResponse {
    const lower = prompt.toLowerCase();
    const required =
      lower.includes("rwi") ||
      lower.includes("click") ||
      lower.includes("window") ||
      lower.includes("desktop") ||
      prompt.includes("桌面") ||
      prompt.includes("窗口") ||
      prompt.includes("点击");
    return {
      kind: "computer_use_route_report",
      decision: {
        computer_use_required: required,
        preferred_substrate: "rwi",
        server_id: "nexus-computer-use",
        matched_signals: required ? ["desktop_intent"] : [],
        recommended_tools: required ? ["computer.targets", "computer.observe", "computer.act_checked"] : [],
        deprioritized_fallbacks: ["osascript", "cliclick", "screencapture"],
        policy_summary: "RWI is default primary Computer Use substrate; L2 self-tamper lock active.",
      },
    };
  }

  rwiEmergencyStop(reason: string): ServerResponse {
    const released = this.rwiState.active_leases.length;
    this.rwiState.active_leases = [];
    return {
      kind: "computer_use_stopped",
      released_leases: released,
      canceled_ops: 0,
      note: `Emergency stop acknowledged: ${reason}`,
    };
  }

  listMcpServers(): ServerResponse {
    return { kind: "mcp_server_list", servers: structuredClone(PREVIEW_MCP_SERVERS) };
  }

  listPlugins(): ServerResponse {
    const empty: PluginStatusSummary[] = [];
    return { kind: "plugin_catalog", plugins: empty };
  }

  writePty(data: string) {
    const suffix =
      data === "\r" || data === "\n"
        ? "\r\n\x1b[32m✓ ok\x1b[0m\r\n\x1b[32mnexus@macos\x1b[0m:\x1b[34mmain\x1b[0m$ "
        : data;
    this.broadcast(FrameTag.PtyStream, 1, utf8Encoder.encode(suffix));
  }

  unlockTouchId(reason: string): TouchIdUnlockReceipt {
    this.unlockedTicket = `l2seal_preview_${Date.now()}`;
    return {
      unlocked: true,
      method: "dev_fallback",
      sealTicketNonce: this.unlockedTicket,
      expiresAtMs: Date.now() + 120_000,
      reasonEcho: reason,
    };
  }

  getPolicy(): L2SecurityPolicyState {
    return structuredClone(this.policy);
  }

  togglePolicy(ticket: string, field: string, enabled: boolean): L2SecurityPolicyState {
    if (!this.unlockedTicket || ticket !== this.unlockedTicket) {
      throw new Error("ERR_L2_SEAL_LOCKED: Touch ID unlock required");
    }
    this.policy.vaultGeneration += 1;
    if (field === "seatbelt_strict_enforced") this.policy.seatbeltStrictEnforced = enabled;
    if (field === "audit_token_lineage_enforced") this.policy.auditTokenLineageEnforced = enabled;
    if (field === "offline_local_only_lock") this.policy.offlineLocalOnlyLock = enabled;
    if (field === "deny_unverified_mcp_exec") this.policy.denyUnverifiedMcpExec = enabled;
    if (field === "keychain_anti_rollback_guard") this.policy.keychainAntiRollbackGuard = enabled;
    return structuredClone(this.policy);
  }
}

let previewFallback = new BrowserPreviewFallbackDaemon();

export function __resetPreviewFallbackForTests(): void {
  previewFallback = new BrowserPreviewFallbackDaemon();
}

export const nexusBridge = {
  async getBootstrap(): Promise<ShellBootstrapInfo> {
    if (isTauriRuntime()) {
      return invoke<ShellBootstrapInfo>("get_shell_bootstrap");
    }
    return {
      protocolVersion: 1,
      transportMode: "loopback_wire",
      socketPath: "~/Library/Application Support/dev.nexus.harness/run/nexusd-ui.sock",
      daemonBootId: "loopback_preview_01JNXS",
      e2eModeActive: false,
      windowTitle: "Nexus",
      biometrics: {
        biometricsAvailable: false,
        deviceOwnerAuthAvailable: true,
        devFallbackPermitted: true,
        detail: "Preview fallback mode (Touch ID active in Nexus.app)",
      },
    };
  },

  async setNativeWindowAppearance(mode: "auto" | "dark" | "light"): Promise<string> {
    if (isTauriRuntime()) {
      return invoke<string>("set_native_window_appearance", { mode });
    }
    return mode;
  },

  async listenNativeThemeChange(onTheme: (theme: "dark" | "light") => void): Promise<() => void> {
    if (isTauriRuntime()) {
      try {
        const win = getCurrentWindow();
        const unlisten = await win.onThemeChanged(({ payload }) => {
          onTheme(payload === "light" ? "light" : "dark");
        });
        return unlisten;
      } catch {
        return () => {};
      }
    }
    return () => {};
  },

  async subscribeWireFrames(onFrame: (frame: DecodedWireFrame) => void): Promise<() => void> {
    const decoder = new WireFrameStreamDecoder();
    if (isTauriRuntime()) {
      let active = true;
      const channel = new Channel<ArrayBuffer>();
      channel.onmessage = (rawBuffer) => {
        if (!active) return;
        try {
          for (const decoded of decoder.push(rawBuffer)) {
            onFrame(decoded);
          }
        } catch {
          // Guard stream callback against corrupt wire bytes
        }
      };
      await invoke("subscribe_wire_stream", { onFrame: channel });
      return () => {
        active = false;
      };
    }

    return previewFallback.subscribe((rawBytes) => {
      try {
        for (const decoded of decoder.push(rawBytes)) {
          onFrame(decoded);
        }
      } catch {
        // Ignore malformed preview frame
      }
    });
  },

  async listenGlobalShortcuts(onAction: (action: string) => void): Promise<() => void> {
    if (isTauriRuntime()) {
      const unlisten = await getCurrentWindow().listen<string>("nx://shortcut", (ev) => {
        onAction(ev.payload);
      });
      return unlisten;
    }
    return () => {};
  },

  async listSessions(): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_list_sessions");
    }
    return previewFallback.listSessions();
  },

  async createSession(projectId: string, title: string): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_create_session", { projectId, title });
    }
    return previewFallback.createSession(projectId, title);
  },

  async attachSession(
    sessionId: string,
    lastLedgerSeq: number,
    lastStreamSeq: number
  ): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_attach_session", {
        sessionId,
        lastLedgerSeq,
        lastStreamSeq,
      });
    }
    return previewFallback.attachSession(sessionId);
  },

  async submitPrompt(
    sessionId: string,
    expectedStateRev: number,
    prompt: string
  ): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_submit_prompt", {
        sessionId,
        expectedStateRev,
        prompt,
      });
    }
    return previewFallback.submitPrompt(sessionId, expectedStateRev, prompt);
  },

  async resolveApproval(
    sessionId: string,
    approvalId: string,
    expectedStateRev: number,
    decision: ApprovalDecision
  ): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_resolve_approval", {
        sessionId,
        approvalId,
        expectedStateRev,
        decision,
      });
    }
    return previewFallback.resolveApproval(sessionId, approvalId, expectedStateRev, decision);
  },

  async getConfig(key: string): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_get_config", { key });
    }
    return previewFallback.getConfig(key);
  },

  async setConfig(
    key: string,
    value: unknown,
    expectedRevision?: number
  ): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_set_config", {
        key,
        value,
        expectedRevision: expectedRevision ?? 0,
      });
    }
    return previewFallback.setConfig(key, value);
  },

  async explainConfig(key: string): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_explain_config", { key });
    }
    return previewFallback.explainConfig(key);
  },

  async configHistory(limit = 20): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_config_history", { limit });
    }
    return previewFallback.configHistory(limit);
  },

  async rollbackConfig(
    targetRevision: number,
    expectedRevision?: number
  ): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_rollback_config", {
        targetRevision,
        expectedRevision: expectedRevision ?? 0,
      });
    }
    return previewFallback.rollbackConfig(targetRevision);
  },

  async sealSecret(
    credId: string,
    providerScope: string,
    secretValue: string
  ): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_seal_secret", {
        credId,
        providerScope,
        secretValue,
      });
    }
    return previewFallback.sealSecretRpc(credId, providerScope, secretValue);
  },

  async listSecretSidecars(): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_list_secret_sidecars");
    }
    return previewFallback.listSecretSidecars();
  },

  async rwiStatus(): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_rwi_status");
    }
    return previewFallback.rwiStatus();
  },

  async rwiTargets(deviceId?: string | null): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_rwi_targets", { deviceId: deviceId ?? null });
    }
    return previewFallback.rwiTargets();
  },

  async rwiRoute(prompt: string): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_rwi_route", { prompt });
    }
    return previewFallback.rwiRoute(prompt);
  },

  async rwiEmergencyStop(reason: string): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_rwi_emergency_stop", { reason });
    }
    return previewFallback.rwiEmergencyStop(reason);
  },

  async listMcpServers(): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_list_mcp_servers");
    }
    return previewFallback.listMcpServers();
  },

  async listPlugins(query?: string | null): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_list_plugins", { query: query ?? null });
    }
    return previewFallback.listPlugins();
  },

  async writePtyStdin(paneChannelId: number, data: string): Promise<void> {
    if (isTauriRuntime()) {
      await invoke("write_pty_stdin", { paneChannelId, data });
      return;
    }
    previewFallback.writePty(data);
  },

  async injectL1Approval(
    sessionId: string,
    title: string,
    summary: string,
    diffPreview: string | null
  ): Promise<ApprovalRequest> {
    if (isTauriRuntime()) {
      return invoke<ApprovalRequest>("dev_inject_l1_approval", {
        sessionId,
        title,
        summary,
        diffPreview,
      });
    }
    return previewFallback.injectApproval(sessionId, title, summary, diffPreview);
  },

  async authenticateTouchId(
    reason: string,
    preferDevFallback: boolean
  ): Promise<TouchIdUnlockReceipt> {
    if (isTauriRuntime()) {
      return invoke<TouchIdUnlockReceipt>("authenticate_l2_touch_id", {
        reason,
        preferDevFallback,
      });
    }
    return previewFallback.unlockTouchId(reason);
  },

  async listSecretPresence(): Promise<SecretPresenceRecord[]> {
    if (isTauriRuntime()) {
      return invoke<SecretPresenceRecord[]>("list_l2_secret_presence");
    }
    const resp = previewFallback.listSecretSidecars();
    if (resp.kind === "secret_sidecar_list") {
      return resp.sidecars.map((sc) => ({
        credId: sc.cred_id,
        providerLabel: sc.provider_scope,
        envKey: sc.cred_id.toUpperCase().replace(/\./g, "_"),
        configured: true,
        vaultGeneration: 1,
        lastRotatedMs: sc.updated_at_ms,
        fingerprintPrefix: sc.fingerprint_prefix,
      }));
    }
    return [];
  },

  async getL2PolicyState(): Promise<L2SecurityPolicyState> {
    if (isTauriRuntime()) {
      return invoke<L2SecurityPolicyState>("get_l2_policy_state");
    }
    return previewFallback.getPolicy();
  },

  async toggleL2Policy(
    ticketNonce: string,
    field: string,
    enabled: boolean
  ): Promise<L2SecurityPolicyState> {
    if (isTauriRuntime()) {
      return invoke<L2SecurityPolicyState>("toggle_l2_security_policy", {
        ticketNonce,
        field,
        enabled,
      });
    }
    return previewFallback.togglePolicy(ticketNonce, field, enabled);
  },

  async reportTelemetry(report: UiTelemetryPayload): Promise<void> {
    if (isTauriRuntime()) {
      await invoke("report_ui_telemetry", { report });
    }
  },
};
