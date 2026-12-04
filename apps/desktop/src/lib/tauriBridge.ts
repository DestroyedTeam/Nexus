import { Channel, invoke } from "@tauri-apps/api/core";
import { getCurrentWindow } from "@tauri-apps/api/window";
import {
  type ApprovalDecision,
  type ApprovalRequest,
  type DecodedWireFrame,
  FrameTag,
  type L2SecurityPolicyState,
  type SecretPresenceRecord,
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

class BrowserPreviewFallbackDaemon {
  private sessions: SessionSummary[] = [
    {
      session_id: "ses_01JNXSDESKTOP00001",
      project_id: "prj_01JNXS0000COREHARNESS00001",
      title: "macOS Desktop 9B UDS & AXUIElement Surface",
      worktree_path: "~/.t3/worktrees/nexus/feat-nexus-desktop",
      branch: "feat/nexus-desktop",
      status: "running",
      state_rev: 2,
      last_ledger_seq: 2,
      last_stream_seq: 0,
      updated_at_ms: Date.now() - 25_000,
    },
    {
      session_id: "ses_01JNXSBACKEND00002",
      project_id: "prj_01JNXS0000COREHARNESS00001",
      title: "Keychain XChaCha20 Vault & L1 Policy Gate",
      worktree_path: "~/.t3/worktrees/nexus/feat-nexus-backend",
      branch: "feat/nexus-backend",
      status: "interrupted_awaiting_approval",
      state_rev: 2,
      last_ledger_seq: 2,
      last_stream_seq: 0,
      updated_at_ms: Date.now() - 90_000,
    },
    {
      session_id: "ses_01JNXSMCPGW0000003",
      project_id: "prj_01JNXS0000ECOSYSTEM0000002",
      title: "MCP Registry OAuth 2.1 PKCE & Singleflight",
      worktree_path: "~/.t3/worktrees/nexus/feat-nexus-ecosystem",
      branch: "feat/nexus-ecosystem",
      status: "idle",
      state_rev: 1,
      last_ledger_seq: 1,
      last_stream_seq: 0,
      updated_at_ms: Date.now() - 180_000,
    },
  ];

  private approvals = new Map<string, ApprovalRequest>([
    [
      "apr_01JNXSPOSTGRESMCP1",
      {
        approval_id: "apr_01JNXSPOSTGRESMCP1",
        session_id: "ses_01JNXSBACKEND00002",
        expected_state_rev: 2,
        risk_level: "l1_sensitive",
        title: "Mount External Postgres Analytics MCP (@modelcontextprotocol/server-postgres)",
        summary:
          "Agent requests L1 permission to spawn external stdio MCP with read-only DSN injection from nexus-vault.",
        diff_preview: [
          "--- a/mcp.policy",
          "+++ b/mcp.policy",
          "@@ -4,1 +4,3 @@",
          "-external_mcp = []",
          '+external_mcp = ["postgres_analytics"]',
          '+seatbelt_net = ["127.0.0.1:5432"]',
        ].join("\n"),
        created_at_ms: Date.now() - 45_000,
        expires_at_ms: null,
      },
    ],
  ]);

  private resolvedBy = new Map<string, string>();
  private listeners = new Set<(raw: Uint8Array) => void>();
  private streamSeq = 1;
  private secrets: SecretPresenceRecord[] = [
    {
      credId: "cred_anthropic_primary",
      providerLabel: "Anthropic Claude Direct (Track A)",
      envKey: "ANTHROPIC_API_KEY",
      configured: true,
      vaultGeneration: 4,
      lastRotatedMs: Date.now() - 3_600_000,
    },
    {
      credId: "cred_openai_responses",
      providerLabel: "OpenAI Responses Direct (Track A)",
      envKey: "OPENAI_API_KEY",
      configured: true,
      vaultGeneration: 4,
      lastRotatedMs: Date.now() - 3_600_000,
    },
    {
      credId: "cred_gemini_vertex",
      providerLabel: "Google Gemini Direct (Track A)",
      envKey: "GEMINI_API_KEY",
      configured: false,
      vaultGeneration: 4,
      lastRotatedMs: Date.now() - 3_600_000,
    },
    {
      credId: "cred_deepseek_v4",
      providerLabel: "DeepSeek V4 High-Throughput Pool",
      envKey: "DEEPSEEK_API_KEY",
      configured: true,
      vaultGeneration: 4,
      lastRotatedMs: Date.now() - 3_600_000,
    },
  ];
  private policy: L2SecurityPolicyState = {
    vaultGeneration: 4,
    seatbeltStrictEnforced: true,
    auditTokenLineageEnforced: true,
    offlineLocalOnlyLock: false,
    denyUnverifiedMcpExec: true,
    keychainAntiRollbackGuard: true,
  };
  private unlockedTicket: string | null = null;

  subscribe(cb: (raw: Uint8Array) => void): () => void {
    this.listeners.add(cb);
    const banner =
      "\x1b[38;2;45;225;194m╭─ Nexus Shared PTY Shim (Preview Wire Loopback)\x1b[0m\r\n" +
      "\x1b[38;2;45;225;194mnexus@macos\x1b[0m:\x1b[38;2;94;158;255mfeat/nexus-desktop\x1b[0m$ ";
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
      worktree_path: "~/.t3/worktrees/nexus/feat-nexus-desktop",
      branch: "feat/nexus-desktop",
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
        delta: "Verifying StateGraph EffectIntent idempotency & CAS revision... ",
      };
      this.broadcast(FrameTag.TokenDelta, 0, utf8Encoder.encode(JSON.stringify(thinkPkt)));

      const textPkt: TokenDeltaPacket = {
        sessionId,
        streamSeq: this.streamSeq++,
        superstep: turnRev,
        lane: "assistant",
        delta: `Processed **${prompt}** with \`state_rev = ${turnRev}\` and zero-copy 9B framing.`,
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
    const s = this.sessions.find((x) => x.session_id === sessionId) ?? this.sessions[0];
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

  writePty(data: string) {
    const suffix =
      data === "\r" || data === "\n"
        ? "\r\n\x1b[32m✓ ok\x1b[0m\r\n\x1b[38;2;45;225;194mnexus@macos\x1b[0m:\x1b[38;2;94;158;255mfeat/nexus-desktop\x1b[0m$ "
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

  listSecrets(): SecretPresenceRecord[] {
    return structuredClone(this.secrets);
  }

  getPolicy(): L2SecurityPolicyState {
    return structuredClone(this.policy);
  }

  sealSecret(
    ticket: string,
    credId: string,
    providerLabel: string,
    envKey: string,
    plaintext: string
  ): SecretPresenceRecord {
    if (!this.unlockedTicket || ticket !== this.unlockedTicket) {
      throw new Error("ERR_L2_SEAL_LOCKED: Touch ID unlock required");
    }
    if (plaintext.trim().length < 6) {
      throw new Error("ERR_SECRET_TOO_SHORT: minimum 6 chars");
    }
    this.policy.vaultGeneration += 1;
    const rec: SecretPresenceRecord = {
      credId,
      providerLabel,
      envKey,
      configured: true,
      vaultGeneration: this.policy.vaultGeneration,
      lastRotatedMs: Date.now(),
    };
    const idx = this.secrets.findIndex((s) => s.credId === credId);
    if (idx >= 0) {
      this.secrets[idx] = rec;
    } else {
      this.secrets.push(rec);
    }
    return structuredClone(rec);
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

const previewFallback = new BrowserPreviewFallbackDaemon();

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

  async simulatePeerCliResolve(
    sessionId: string,
    approvalId: string,
    expectedStateRev: number,
    decision: ApprovalDecision
  ): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("dev_simulate_cli_approval_race", {
        sessionId,
        approvalId,
        expectedStateRev,
        decision,
      });
    }
    return previewFallback.resolveApproval(
      sessionId,
      approvalId,
      expectedStateRev,
      decision,
      "nexus-cli"
    );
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
    return previewFallback.listSecrets();
  },

  async getL2PolicyState(): Promise<L2SecurityPolicyState> {
    if (isTauriRuntime()) {
      return invoke<L2SecurityPolicyState>("get_l2_policy_state");
    }
    return previewFallback.getPolicy();
  },

  async sealWriteOnlySecret(
    ticketNonce: string,
    credId: string,
    providerLabel: string,
    envKey: string,
    plaintextSecret: string
  ): Promise<SecretPresenceRecord> {
    if (isTauriRuntime()) {
      return invoke<SecretPresenceRecord>("seal_l2_write_only_secret", {
        ticketNonce,
        credId,
        providerLabel,
        envKey,
        plaintextSecret,
      });
    }
    return previewFallback.sealSecret(ticketNonce, credId, providerLabel, envKey, plaintextSecret);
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
