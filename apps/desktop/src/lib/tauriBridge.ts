import { Channel, invoke } from "@tauri-apps/api/core";
import { getCurrentWindow } from "@tauri-apps/api/window";
import {
  type ApprovalDecision,
  type ApprovalRequest,
  type ApplyDiffHunkDecision,
  type ArtifactKind,
  type ConnectionStateEvent,
  type DaemonRestartActionResult,
  type DecodedWireFrame,
  type ExternalMcpServerConfig,
  type HtmlCardSpec,
  type ModelOptionSchema,
  type ModelRuntimeOptions,
  type GraphNodeStatus,
  type L2SecurityPolicyState,
  type ModelRole,
  type PermissionMode,
  type ProjectInitKind,
  type PromptAttachment,
  type RewindScope,
  type SecretPresenceRecord,
  type SemanticEvent,
  type ServerResponse,
  type ScheduledTaskRecord,
  type ShellBootstrapInfo,
  type StagedDiffBatchSummary,
  type SubAgentGovernanceConfig,
  type SubAgentRequest,
  type TodoStepItem,
  type ToolCallTrace,
  type ToolIconRuntimeMeta,
  type ToolIconSpec,
  type ToolPermissionRule,
  type TouchIdUnlockReceipt,
  type UserQuestionAnswer,
  type UserQuestionRequest,
  WireFrameStreamDecoder,
} from "./wireProtocol";
import { MODEL_OPTIONS } from "./i18n";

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

import { APP_VERSION } from "./appVersion";
import { resolveToolIconFallback } from "./toolIconFallback";
import type { BrowserPreviewFallbackDaemon } from "./previewFallbackDaemon";
export { resolveToolIconFallback } from "./toolIconFallback";

const PREVIEW_FALLBACK_ALLOWED = Boolean(import.meta.env.DEV || import.meta.env.MODE === "test");

let cachedPreviewDaemon: BrowserPreviewFallbackDaemon | null = null;
let previewDaemonPromise: Promise<BrowserPreviewFallbackDaemon> | null = null;
let pendingResetPreview = false;
let pendingSeedGitFiles: { path: string; status: string; staged: boolean }[] | null = null;
let previewGlobalShortcutEnabled = false;
let resizeCommandMissingWarned = false;

async function getPreviewFallback(): Promise<BrowserPreviewFallbackDaemon> {
  if (import.meta.env.DEV || import.meta.env.MODE === "test") {
    if (cachedPreviewDaemon && !pendingResetPreview) {
      if (pendingSeedGitFiles) {
        cachedPreviewDaemon.seedGitChangedFiles(pendingSeedGitFiles);
        pendingSeedGitFiles = null;
      }
      return cachedPreviewDaemon;
    }
    if (!previewDaemonPromise || pendingResetPreview) {
      const shouldReset = pendingResetPreview;
      pendingResetPreview = false;
      previewDaemonPromise = import("./previewFallbackDaemon").then((mod) => {
        const daemon = shouldReset
          ? mod.resetPreviewFallbackDaemon()
          : mod.getPreviewFallbackDaemon();
        cachedPreviewDaemon = daemon;
        if (pendingSeedGitFiles) {
          daemon.seedGitChangedFiles(pendingSeedGitFiles);
          pendingSeedGitFiles = null;
        }
        return daemon;
      });
    }
    return previewDaemonPromise;
  }
  throw new Error(
    "Nexus Desktop requires the native Tauri runtime (production preview fallback is disabled)."
  );
}

function runPreviewSyncOrQueue(fn: (daemon: BrowserPreviewFallbackDaemon) => void): void {
  if (!PREVIEW_FALLBACK_ALLOWED) return;
  if (cachedPreviewDaemon && !pendingResetPreview) {
    fn(cachedPreviewDaemon);
    return;
  }
  void getPreviewFallback().then(fn).catch((err) => {
    console.error("[nexusBridge] preview fallback action failed:", err);
  });
}

const configMutationListeners = new Set<(key?: string) => void>();
function emitConfigMutated(key?: string): void {
  for (const listener of configMutationListeners) {
    try {
      listener(key);
    } catch (err) {
      console.error("[nexusBridge] config mutation listener threw:", err);
    }
  }
}

export function __resetPreviewFallbackForTests(): void {
  pendingResetPreview = true;
  pendingSeedGitFiles = null;
  previewGlobalShortcutEnabled = false;
  if (cachedPreviewDaemon && PREVIEW_FALLBACK_ALLOWED) {
    // Re-instantiate eagerly when module is already loaded so sync callers see fresh state immediately
    cachedPreviewDaemon = new (cachedPreviewDaemon.constructor as new () => BrowserPreviewFallbackDaemon)();
    pendingResetPreview = false;
    previewDaemonPromise = Promise.resolve(cachedPreviewDaemon);
  } else {
    cachedPreviewDaemon = null;
    previewDaemonPromise = null;
  }
}

export function __seedPreviewGitChangedFilesForTests(
  files: { path: string; status: string; staged: boolean }[]
): void {
  if (cachedPreviewDaemon && !pendingResetPreview) {
    cachedPreviewDaemon.seedGitChangedFiles(files);
  } else {
    pendingSeedGitFiles = files;
  }
}

export const nexusBridge = {
  async getBootstrap(): Promise<ShellBootstrapInfo> {
    if (isTauriRuntime()) {
      return invoke<ShellBootstrapInfo>("get_shell_bootstrap");
    }
    if (!PREVIEW_FALLBACK_ALLOWED) {
      throw new Error(
        "Nexus Desktop requires the native Tauri runtime (production preview fallback is disabled)."
      );
    }
    return {
      protocolVersion: 1,
      transportMode: "loopback_wire",
      socketPath: "~/Library/Application Support/dev.nexus.harness/run/nexusd-ui.sock",
      daemonBootId: "dev_preview_boot",
      daemonVersion: APP_VERSION,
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

  async reconnectDaemonSocket(forceLoopback = false): Promise<ShellBootstrapInfo> {
    if (isTauriRuntime()) {
      return invoke<ShellBootstrapInfo>("reconnect_daemon_socket", { forceLoopback });
    }
    return this.getBootstrap();
  },

  async listenConnectionState(
    onState: (ev: ConnectionStateEvent) => void
  ): Promise<() => void> {
    if (isTauriRuntime()) {
      try {
        const unlisten = await getCurrentWindow().listen<ConnectionStateEvent>(
          "nexus://connection-state",
          (ev) => {
            onState(ev.payload);
          }
        );
        return unlisten;
      } catch (err) {
        console.error("[nexusBridge] failed to subscribe to nexus://connection-state:", err);
        throw err;
      }
    }
    return () => {};
  },

  async sendMacosNotification(title: string, body: string): Promise<void> {
    if (isTauriRuntime()) {
      await invoke<void>("send_macos_notification", { title, body });
      return;
    }
    if (typeof Notification !== "undefined" && Notification.permission === "granted") {
      new Notification(title, { body });
    }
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
      } catch (err) {
        console.error("[nexusBridge] listenNativeThemeChange failed:", err);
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
        let frames: DecodedWireFrame[];
        try {
          frames = decoder.push(rawBuffer);
        } catch (decodeErr) {
          console.error("[nexusBridge] wire frame decode error:", decodeErr);
          return;
        }
        for (const decoded of frames) {
          try {
            onFrame(decoded);
          } catch (cbErr) {
            console.error("[nexusBridge] wire frame handler threw:", cbErr);
          }
        }
      };
      await invoke("subscribe_wire_stream", { onFrame: channel });
      return () => {
        active = false;
        channel.onmessage = () => {};
      };
    }

    return (await getPreviewFallback()).subscribe((rawBytes) => {
      let frames: DecodedWireFrame[];
      try {
        frames = decoder.push(rawBytes);
      } catch (decodeErr) {
        console.error("[nexusBridge] preview wire frame decode error:", decodeErr);
        return;
      }
      for (const decoded of frames) {
        try {
          onFrame(decoded);
        } catch (cbErr) {
          console.error("[nexusBridge] preview wire frame handler threw:", cbErr);
        }
      }
    });
  },

  async listenSemanticEvents(onEvent: (ev: SemanticEvent) => void): Promise<() => void> {
    if (isTauriRuntime()) {
      try {
        const unlisten = await getCurrentWindow().listen<SemanticEvent>(
          "nexus://semantic-event",
          (ev) => {
            onEvent(ev.payload);
          }
        );
        return unlisten;
      } catch (err) {
        console.error("[nexusBridge] listenSemanticEvents failed:", err);
        return () => {};
      }
    }
    return () => {};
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

  async getGlobalShortcutEnabled(): Promise<boolean> {
    if (isTauriRuntime()) {
      return invoke<boolean>("get_global_shortcut_enabled");
    }
    return previewGlobalShortcutEnabled;
  },

  async setGlobalShortcutEnabled(enabled: boolean): Promise<boolean> {
    if (isTauriRuntime()) {
      return invoke<boolean>("set_global_shortcut_enabled", { enabled });
    }
    previewGlobalShortcutEnabled = Boolean(enabled);
    return previewGlobalShortcutEnabled;
  },

  // --- Projects / Sections / Sessions / Forks ---
  async listProjects(): Promise<ServerResponse> {
    if (isTauriRuntime()) return invoke<ServerResponse>("list_projects");
    return (await getPreviewFallback()).listProjects();
  },

  async registerProject(name: string, rootPath: string): Promise<ServerResponse> {
    if (isTauriRuntime()) return invoke<ServerResponse>("register_project", { name, rootPath });
    return (await getPreviewFallback()).registerProject(name, rootPath);
  },

  async initWorkspaceProject(params: {
    kind: ProjectInitKind;
    name: string;
    localPath: string;
    remoteUrl?: string | null;
    defaultBranch?: string | null;
    worktreeByDefault?: boolean;
    initScript?: string | null;
  }): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_init_workspace_project", {
        kind: params.kind,
        name: params.name,
        localPath: params.localPath,
        remoteUrl: params.remoteUrl ?? null,
        defaultBranch: params.defaultBranch ?? null,
        worktreeByDefault: params.worktreeByDefault ?? false,
        initScript: params.initScript ?? null,
      });
    }
    return (await getPreviewFallback()).initWorkspaceProject(params);
  },

  async listSections(projectId?: string): Promise<ServerResponse> {
    if (isTauriRuntime()) return invoke<ServerResponse>("list_sections", { projectId: projectId ?? null });
    return (await getPreviewFallback()).listSections(projectId);
  },

  async upsertSection(
    sectionId: string | null,
    projectId: string,
    name: string,
    sortOrder: number,
    collapsed: boolean
  ): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("upsert_section", {
        sectionId,
        projectId,
        name,
        sortOrder,
        collapsed,
      });
    }
    return (await getPreviewFallback()).upsertSection(sectionId, projectId, name, sortOrder, collapsed);
  },

  async listSessionMeta(projectId?: string): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("list_session_meta", { projectId: projectId ?? null });
    }
    return (await getPreviewFallback()).listSessionMeta(projectId);
  },

  async moveSessionToSection(
    sessionId: string,
    sectionId: string | null,
    pinned?: boolean | null,
    targetProjectId?: string | null
  ): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("move_session_to_section", {
        sessionId,
        sectionId,
        pinned: pinned ?? null,
        targetProjectId: targetProjectId ?? null,
      });
    }
    return (await getPreviewFallback()).moveSessionToSection(sessionId, sectionId, pinned, targetProjectId);
  },

  async moveSession(
    sessionId: string,
    opts: { targetProjectId?: string; sectionId?: string | null; pinned?: boolean }
  ): Promise<ServerResponse> {
    return this.moveSessionToSection(
      sessionId,
      opts.sectionId ?? null,
      opts.pinned ?? null,
      opts.targetProjectId ?? null
    );
  },

  async deleteSession(sessionId: string): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_delete_session", { sessionId });
    }
    return (await getPreviewFallback()).deleteSession(sessionId);
  },

  async archiveSession(sessionId: string, archived: boolean): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_archive_session", { sessionId, archived });
    }
    return (await getPreviewFallback()).archiveSession(sessionId, archived);
  },

  async forkSession(
    parentSessionId: string,
    atLedgerSeq?: number | null,
    title?: string | null,
    opts?: { targetProjectId?: string; targetSectionId?: string | null }
  ): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("fork_session", {
        parentSessionId,
        atLedgerSeq: atLedgerSeq ?? null,
        title: title ?? null,
        targetProjectId: opts?.targetProjectId ?? null,
        targetSectionId: opts?.targetSectionId ?? null,
      });
    }
    return (await getPreviewFallback()).forkSession(parentSessionId, atLedgerSeq, title, opts);
  },

  async gitStatus(workspaceRoot: string): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_git_status", { workspaceRoot });
    }
    return (await getPreviewFallback()).gitStatus(workspaceRoot);
  },

  async gitCheckoutBranch(
    workspaceRoot: string,
    branch: string,
    create = false
  ): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_git_checkout_branch", { workspaceRoot, branch, create });
    }
    return (await getPreviewFallback()).gitCheckoutBranch(branch, create);
  },

  async gitCreateWorktree(
    workspaceRoot: string,
    worktreePath: string,
    branch: string,
    baseRef?: string
  ): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_git_create_worktree", {
        workspaceRoot,
        worktreePath,
        branch,
        baseRef: baseRef ?? null,
      });
    }
    return (await getPreviewFallback()).gitCreateWorktree(worktreePath, branch);
  },

  async gitRemoveWorktree(
    workspaceRoot: string,
    worktreePath: string,
    force = false
  ): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_git_remove_worktree", {
        workspaceRoot,
        worktreePath,
        force,
      });
    }
    return (await getPreviewFallback()).gitRemoveWorktree(worktreePath);
  },

  async gitStageAndCommit(
    workspaceRoot: string,
    paths: string[],
    message: string
  ): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_git_stage_and_commit", {
        workspaceRoot,
        paths,
        message,
      });
    }
    return (await getPreviewFallback()).gitStageAndCommit(paths, message);
  },

  async listSessions(): Promise<ServerResponse> {
    if (isTauriRuntime()) return invoke<ServerResponse>("rpc_list_sessions");
    return (await getPreviewFallback()).listSessions();
  },

  async pickWorkspaceDirectory(prompt?: string): Promise<string | null> {
    if (isTauriRuntime()) {
      const picked = await invoke<string | null>("pick_workspace_directory", {
        prompt: prompt ?? null,
      });
      return typeof picked === "string" && picked.trim().length > 0 ? picked.trim() : null;
    }
    return null;
  },

  async createSession(
    projectId: string,
    title: string,
    workspaceRoot?: string | null,
    branch?: string | null
  ): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_create_session", {
        projectId,
        title,
        workspaceRoot: workspaceRoot ?? null,
        branch: branch ?? null,
      });
    }
    return (await getPreviewFallback()).createSession(projectId, title, workspaceRoot, branch);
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
    return (await getPreviewFallback()).attachSession(sessionId);
  },

  async getSessionTimelineMeta(
    sessionId: string,
    afterLedgerSeq = 0
  ): Promise<Extract<ServerResponse, { kind: "session_timeline_meta" }> | null> {
    if (!sessionId) return null;
    if (isTauriRuntime()) {
      try {
        const resp = await invoke<ServerResponse>("rpc_get_session_timeline_meta", {
          sessionId,
          afterLedgerSeq,
        });
        if (resp?.kind === "session_timeline_meta") return resp;
        if (resp?.kind === "error") {
          console.warn(
            `[nexusBridge] getSessionTimelineMeta error (${resp.code}): ${resp.message}`
          );
        }
        return null;
      } catch (err) {
        console.warn("[nexusBridge] getSessionTimelineMeta failed:", err);
        return null;
      }
    }
    const resp = (await getPreviewFallback()).getSessionTimelineMeta(sessionId, afterLedgerSeq);
    return resp.kind === "session_timeline_meta" ? resp : null;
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
    return (await getPreviewFallback()).submitPrompt(sessionId, expectedStateRev, prompt);
  },

  async applyDiffHunkDecision(decision: ApplyDiffHunkDecision): Promise<ServerResponse> {
    if (isTauriRuntime()) return invoke("rpc_apply_diff_hunk_decision", { decision });
    return { kind: "diff_hunk_decision_applied", persisted: decision.persist_to_disk } as ServerResponse;
  },

  async spawnSessionPty(sessionId: string): Promise<ServerResponse> {
    if (isTauriRuntime()) return invoke("spawn_session_pty", { sessionId });
    return (await getPreviewFallback()).spawnPty(sessionId);
  },

  async closeSessionPty(sessionId: string, ptyId: number): Promise<ServerResponse> {
    if (isTauriRuntime()) return invoke("close_session_pty", { sessionId, ptyId });
    return { kind: "command_applied", command_id: `pty_close_${ptyId}`, new_state_rev: 0 } as ServerResponse;
  },

  async writeSessionPtyStdin(sessionId: string, ptyId: number, data: string): Promise<void> {
    if (isTauriRuntime()) {
      await invoke("write_session_pty_stdin", { sessionId, ptyId, data });
      return;
    }
    (await getPreviewFallback()).writePty(data, ptyId);
  },

  /**
   * Sends debounced terminal resize to `nexusd` via `ClientRequest::ResizeSessionPty`
   * (`{"method":"resize_session_pty","session_id":string,"pty_id":number,"rows":number,"cols":number}`)
   * returning `ServerResponse::CommandApplied` (aligned with W3 protocol contract).
   */
  async resizeSessionPty(
    sessionId: string,
    ptyId: number,
    rows: number,
    cols: number
  ): Promise<ServerResponse> {
    const safeRows = Math.max(1, Math.min(500, Math.round(rows)));
    const safeCols = Math.max(1, Math.min(500, Math.round(cols)));
    if (isTauriRuntime()) {
      try {
        return await invoke<ServerResponse>("rpc_resize_session_pty", {
          sessionId,
          ptyId,
          rows: safeRows,
          cols: safeCols,
        });
      } catch (err) {
        const msg = err instanceof Error ? err.message : String(err);
        if (!resizeCommandMissingWarned) {
          resizeCommandMissingWarned = true;
          console.warn(
            "[nexusBridge] rpc_resize_session_pty unavailable or failed (awaiting commands.rs wiring):",
            msg
          );
        }
        return { kind: "error", code: "RESIZE_UNAVAILABLE", message: msg };
      }
    }
    return (await getPreviewFallback()).resizePty(sessionId, ptyId, safeRows, safeCols);
  },

  async listModelCapabilities(): Promise<ModelOptionSchema[]> {
    if (isTauriRuntime()) {
      const response = await invoke<ServerResponse>("list_model_capabilities");
      if (response.kind === "model_capabilities") {
        return response.items;
      }
      if (response.kind === "error") {
        throw new Error(`listModelCapabilities failed (${response.code}): ${response.message}`);
      }
      return [];
    }
    return [
      { model_id: "auto/deepseek-v4-pro", provider: "Magpie", context_window: 128000, max_output_tokens: 8192, reasoning_efforts: ["low", "medium", "high"], service_tiers: ["default", "priority"], verbosities: ["low", "medium", "high"], supports_thinking_budget: true, supports_vision: true, supports_pdf: true, supports_prompt_caching: true },
      { model_id: "auto/deepseek-v4.1-flash", provider: "Magpie", context_window: 128000, max_output_tokens: 8192, reasoning_efforts: ["low", "medium", "high"], service_tiers: ["default", "priority"], verbosities: ["low", "medium", "high"], supports_thinking_budget: true, supports_vision: true, supports_pdf: true, supports_prompt_caching: true },
      { model_id: "group/chatgpt-auto", provider: "OpenAI", context_window: 200000, max_output_tokens: 16384, reasoning_efforts: ["low", "medium", "high"], service_tiers: ["default", "priority"], verbosities: ["low", "medium", "high"], supports_thinking_budget: true, supports_vision: true, supports_pdf: true, supports_prompt_caching: true },
      { model_id: "codex/gpt-6-luna", provider: "OpenAI", context_window: 200000, max_output_tokens: 16384, reasoning_efforts: ["low", "medium", "high"], service_tiers: ["default", "priority"], verbosities: ["low", "medium", "high"], supports_thinking_budget: true, supports_vision: true, supports_pdf: true, supports_prompt_caching: true },
    ];
  },

  async listAvailableModels(forceRefresh = false): Promise<{
    items: ModelOptionSchema[];
    source: "live" | "fallback";
    gatewayUrl?: string | null;
    etag?: string | null;
    fetchedAtMs: number;
    error?: string;
  }> {
    const fallback = MODEL_OPTIONS.map((opt) => ({
      model_id: opt.id,
      provider: opt.provider,
      display_name: opt.label,
      owned_by: opt.provider,
      context_window: 128000,
      max_output_tokens: 8192,
      reasoning_efforts: ["low", "medium", "high"],
      service_tiers: ["default", "priority"],
      verbosities: ["low", "medium", "high"],
      supports_thinking_budget: true,
      supports_vision: true,
      supports_pdf: true,
      supports_prompt_caching: true,
      catalog_source: "fallback" as const,
    }));
    if (!isTauriRuntime()) {
      return { items: fallback, source: "fallback", fetchedAtMs: Date.now() };
    }
    try {
      const response = await invoke<ServerResponse>("list_available_models", {
        forceRefresh,
      });
      if (response.kind === "available_models") {
        return {
          items: response.items,
          source: response.source === "live" ? "live" : "fallback",
          gatewayUrl: response.gateway_url,
          etag: response.etag,
          fetchedAtMs: response.fetched_at_ms,
        };
      }
      if (response.kind === "error") {
        console.warn(`[nexusBridge] listAvailableModels error (${response.code}): ${response.message}`);
        return {
          items: fallback,
          source: "fallback",
          fetchedAtMs: Date.now(),
          error: `${response.code}: ${response.message}`,
        };
      }
      const legacyItems = response.kind === "model_capabilities" ? response.items : await this.listModelCapabilities();
      return { items: legacyItems, source: "fallback", fetchedAtMs: Date.now() };
    } catch (err) {
      const msg = err instanceof Error ? err.message : String(err);
      console.warn("[nexusBridge] listAvailableModels IPC failed:", msg);
      return { items: fallback, source: "fallback", fetchedAtMs: Date.now(), error: msg };
    }
  },

  async setSessionModelOptions(sessionId: string, options: ModelRuntimeOptions): Promise<ServerResponse> {
    if (isTauriRuntime()) return invoke("set_session_model_options", { sessionId, options });
    return { kind: "session_model_options_set", session_id: sessionId } as ServerResponse;
  },

  async setOutputDisclosure(level: "compact" | "balanced" | "verbose"): Promise<ServerResponse> {
    if (isTauriRuntime()) return invoke("set_output_disclosure", { level });
    return { kind: "output_disclosure_set", level } as ServerResponse;
  },

  async upsertToolIcon(toolName: string, icon: ToolIconSpec): Promise<ServerResponse> {
    if (isTauriRuntime()) return invoke("upsert_tool_icon", { toolName, icon });
    (await getPreviewFallback()).upsertIcon(toolName, icon);
    return { kind: "tool_icon_upserted", tool_name: toolName } as ServerResponse;
  },

  async listToolIcons(): Promise<[string, ToolIconSpec][]> {
    if (isTauriRuntime()) {
      const response = await invoke<ServerResponse>("list_tool_icons");
      if (response.kind === "tool_icon_list") return response.items;
      if (response.kind === "error") {
        throw new Error(`listToolIcons failed (${response.code}): ${response.message}`);
      }
      return [];
    }
    return (await getPreviewFallback()).listIcons();
  },

  async resolveToolIcon(
    toolName: string,
    options?: {
      argumentsPreview?: string | null;
      outputPreview?: string | null;
      workspaceRoot?: string | null;
    }
  ): Promise<ToolIconRuntimeMeta> {
    if (isTauriRuntime()) {
      try {
        const response = await invoke<ServerResponse>("rpc_resolve_tool_icon", {
          toolName,
          argumentsPreview: options?.argumentsPreview ?? null,
          outputPreview: options?.outputPreview ?? null,
          workspaceRoot: options?.workspaceRoot ?? null,
        });
        if (response.kind === "resolved_tool_icon") {
          return response.meta;
        }
        if (response.kind === "error") {
          console.warn(
            `[nexusBridge] resolveToolIcon error (${response.code}): ${response.message}`
          );
        }
      } catch (err) {
        console.warn("[nexusBridge] resolveToolIcon IPC failed:", err);
      }
      return resolveToolIconFallback(
        toolName,
        options?.argumentsPreview,
        options?.outputPreview
      );
    }
    return (await getPreviewFallback()).resolveToolIcon(
      toolName,
      options?.argumentsPreview,
      options?.outputPreview
    );
  },

  async readWorkspaceFilePreview(
    workspaceRoot: string,
    relPath: string,
    maxBytes?: number | null,
    aroundLine?: number | null
  ): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_read_workspace_file_preview", {
        workspaceRoot,
        relPath,
        maxBytes: maxBytes ?? null,
        aroundLine: typeof aroundLine === "number" && Number.isFinite(aroundLine) ? aroundLine : null,
      });
    }
    return (await getPreviewFallback()).readWorkspaceFilePreview(workspaceRoot, relPath, maxBytes);
  },

  async getPromptXRay(sessionId: string): Promise<ServerResponse> {
    if (isTauriRuntime()) return invoke("get_prompt_x_ray", { sessionId });
    return { kind: "prompt_x_ray", report: { segments: [], truncation_warnings: [] } } as ServerResponse;
  },

  async previewHtmlCard(card: HtmlCardSpec): Promise<ServerResponse> {
    if (isTauriRuntime()) return invoke("preview_html_card", { card });
    return { kind: "html_card_previewed", title: card.title, accepted: true } as ServerResponse;
  },

  async renderHtmlCard(sessionId: string, card: HtmlCardSpec): Promise<ServerResponse> {
    if (isTauriRuntime()) return invoke("render_html_card", { sessionId, card });
    return { kind: "html_card_rendered", title: card.title } as ServerResponse;
  },

  async upsertScheduledTask(task: ScheduledTaskRecord): Promise<ServerResponse> {
    if (isTauriRuntime()) return invoke("upsert_scheduled_task", { task });
    (await getPreviewFallback()).upsertTask(task);
    return { kind: "scheduled_tasks", tasks: (await getPreviewFallback()).listTasks() } as ServerResponse;
  },

  async listScheduledTasks(): Promise<ScheduledTaskRecord[]> {
    if (isTauriRuntime()) {
      const response = await invoke<ServerResponse>("list_scheduled_tasks");
      if (response.kind === "scheduled_tasks") return response.tasks;
      if (response.kind === "error") {
        throw new Error(`listScheduledTasks failed (${response.code}): ${response.message}`);
      }
      return [];
    }
    return (await getPreviewFallback()).listTasks();
  },

  async deleteScheduledTask(taskId: string): Promise<ServerResponse> {
    if (isTauriRuntime()) return invoke("delete_scheduled_task", { taskId });
    (await getPreviewFallback()).deleteTask(taskId);
    return { kind: "scheduled_task_deleted", task_id: taskId } as ServerResponse;
  },

  async runScheduledTaskNow(taskId: string): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_run_scheduled_task_now", { taskId });
    }
    return (await getPreviewFallback()).runTaskNowEx(taskId);
  },

  async getProjectWorkspaceConfig(projectId: string): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_get_project_workspace_config", { projectId });
    }
    return (await getPreviewFallback()).getProjectWorkspaceConfig(projectId);
  },

  async listScheduledTasksEx(
    projectId?: string | null,
    sessionId?: string | null
  ): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_list_scheduled_tasks_ex", {
        projectId: projectId ?? null,
        sessionId: sessionId ?? null,
      });
    }
    return (await getPreviewFallback()).listTasksEx(projectId, sessionId);
  },

  async upsertScheduledTaskEx(
    task: ScheduledTaskRecord,
    prompt: string,
    projectId?: string | null,
    sessionId?: string | null
  ): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_upsert_scheduled_task_ex", {
        task,
        prompt,
        projectId: projectId ?? null,
        sessionId: sessionId ?? null,
      });
    }
    await this.upsertScheduledTask(task);
    return (await getPreviewFallback()).upsertTaskEx(task, prompt, projectId, sessionId);
  },

  async gitMergeWorktree(
    repoPath: string,
    sourceBranch: string,
    targetBranch: string,
    deleteSourceWorktree = false
  ): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_git_merge_worktree", {
        repoPath,
        sourceBranch,
        targetBranch,
        deleteSourceWorktree,
      });
    }
    return (await getPreviewFallback()).gitMergeWorktree(
      repoPath,
      sourceBranch,
      targetBranch,
      deleteSourceWorktree
    );
  },

  async gitPruneMergedBranches(
    repoPath: string,
    baseBranch?: string | null,
    dryRun = true
  ): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_git_prune_merged_branches", {
        repoPath,
        baseBranch: baseBranch ?? null,
        dryRun,
      });
    }
    return (await getPreviewFallback()).gitPruneMergedBranches(repoPath, baseBranch, dryRun);
  },

  async gitPushBranch(
    repoPath: string,
    branch?: string | null,
    setUpstream = false
  ): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_git_push_branch", {
        repoPath,
        branch: branch ?? null,
        setUpstream,
      });
    }
    return (await getPreviewFallback()).gitPushBranch(repoPath, branch);
  },

  async prList(
    repoPath: string,
    stateFilter?: string | null,
    limit?: number | null
  ): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_pr_list", {
        repoPath,
        stateFilter: stateFilter ?? null,
        limit: limit ?? null,
      });
    }
    return (await getPreviewFallback()).prList(repoPath, stateFilter, limit);
  },

  async prDetail(repoPath: string, number: number): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_pr_detail", { repoPath, number });
    }
    return (await getPreviewFallback()).prDetail(number);
  },

  async prCreate(
    repoPath: string,
    title: string,
    body: string,
    base?: string | null,
    head?: string | null,
    draft = false
  ): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_pr_create", {
        repoPath,
        title,
        body,
        base: base ?? null,
        head: head ?? null,
        draft,
      });
    }
    return (await getPreviewFallback()).prCreate(repoPath, title, body, base, head, draft);
  },

  async prComment(repoPath: string, number: number, body: string): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_pr_comment", { repoPath, number, body });
    }
    return (await getPreviewFallback()).prComment(number, body);
  },

  async prLinkSession(
    sessionId: string,
    repoPath: string,
    prNumber: number,
    prUrl: string,
    prTitle: string
  ): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_pr_link_session", {
        sessionId,
        repoPath,
        prNumber,
        prUrl,
        prTitle,
      });
    }
    return (await getPreviewFallback()).prLinkSession(sessionId, prNumber);
  },

  async prCheckoutWorktree(
    repoPath: string,
    number: number,
    projectId?: string | null
  ): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_pr_checkout_worktree", {
        repoPath,
        number,
        projectId: projectId ?? null,
      });
    }
    return (await getPreviewFallback()).prCheckoutWorktree(repoPath, number, projectId);
  },

  async issueList(
    repoPath: string,
    stateFilter?: string | null,
    query?: string | null,
    limit?: number | null
  ): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_issue_list", {
        repoPath,
        stateFilter: stateFilter ?? null,
        query: query ?? null,
        limit: limit ?? null,
      });
    }
    return (await getPreviewFallback()).issueList(repoPath, stateFilter, query, limit);
  },

  async issueCreate(
    repoPath: string,
    title: string,
    body: string,
    labels: string[] = []
  ): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_issue_create", {
        repoPath,
        title,
        body,
        labels,
      });
    }
    return (await getPreviewFallback()).issueCreate(repoPath, title, body, labels);
  },

  async issueComment(repoPath: string, number: number, body: string): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_issue_comment", { repoPath, number, body });
    }
    return (await getPreviewFallback()).issueComment(number);
  },

  async issueSetState(
    repoPath: string,
    number: number,
    targetState: string
  ): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_issue_set_state", { repoPath, number, targetState });
    }
    return (await getPreviewFallback()).issueSetState(number, targetState);
  },

  async issueOpenWorktreeSession(
    repoPath: string,
    projectId: string,
    number: number,
    title: string,
    body?: string | null
  ): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_issue_open_worktree_session", {
        repoPath,
        projectId,
        number,
        title,
        body: body ?? null,
      });
    }
    return (await getPreviewFallback()).issueOpenWorktreeSession(repoPath, projectId, number, title);
  },

  async usageLeaderboard(days?: number | null): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_usage_leaderboard", { days: days ?? null });
    }
    return (await getPreviewFallback()).usageLeaderboard(days);
  },

  async searchPublicMarketplace(query: string): Promise<ServerResponse> {
    if (isTauriRuntime()) return invoke("search_public_marketplace", { query: { query, limit: 30 } });
    return { kind: "marketplace_search_results", package_ids: [] } as ServerResponse;
  },

  async installMarketplacePackage(packageId: string, localSourcePath?: string): Promise<ServerResponse> {
    if (isTauriRuntime()) return invoke("install_marketplace_package", { packageId, localSourcePath: localSourcePath ?? null });
    return { kind: "marketplace_package_installed", package_id: packageId, installed: true, audit: {
      passed: true,
      risk_score: 0,
      findings: [],
      unicode_tag_injection_stripped: false,
      sha256: Array.from(packageId).reduce((h, c) => (Math.imul(h ^ c.charCodeAt(0), 0x01000193) >>> 0), 0x811c9dc5).toString(16).padStart(12, "0"),
    } };
  },

  async uninstallMarketplacePackage(packageId: string): Promise<ServerResponse> {
    if (isTauriRuntime()) return invoke("uninstall_marketplace_package", { packageId });
    return { kind: "marketplace_package_uninstalled", package_id: packageId } as ServerResponse;
  },

  async setSessionBudget(sessionId: string, budget: { max_tokens?: number | null; max_cost_usd?: number | null }): Promise<ServerResponse> {
    if (isTauriRuntime()) return invoke("set_session_budget", { sessionId, budget });
    return { kind: "session_budget_set", session_id: sessionId } as ServerResponse;
  },

  async setSessionSsePolicy(sessionId: string, policy: { idle_timeout_ms: number; max_retries: number }): Promise<ServerResponse> {
    if (isTauriRuntime()) return invoke("set_session_sse_policy", { sessionId, policy });
    return { kind: "session_sse_policy_set", session_id: sessionId } as ServerResponse;
  },

  // --- Permissions & Interactive User Questions ---
  async setSessionPermissionMode(sessionId: string, mode: PermissionMode): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("set_session_permission_mode", { sessionId, mode });
    }
    return (await getPreviewFallback()).setSessionPermissionMode(sessionId, mode);
  },

  async listPermissionRules(): Promise<ServerResponse> {
    if (isTauriRuntime()) return invoke<ServerResponse>("list_permission_rules");
    return (await getPreviewFallback()).listPermissionRules();
  },

  async upsertPermissionRule(rule: ToolPermissionRule): Promise<ServerResponse> {
    if (isTauriRuntime()) return invoke<ServerResponse>("upsert_permission_rule", { rule });
    return (await getPreviewFallback()).upsertPermissionRule(rule);
  },

  async deletePermissionRule(ruleId: string): Promise<ServerResponse> {
    if (isTauriRuntime()) return invoke<ServerResponse>("delete_permission_rule", { ruleId });
    return (await getPreviewFallback()).deletePermissionRule(ruleId);
  },

  async answerUserQuestion(
    sessionId: string,
    questionId: string,
    answers: UserQuestionAnswer[]
  ): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("answer_user_question", { sessionId, questionId, answers });
    }
    return (await getPreviewFallback()).answerUserQuestion(sessionId, questionId, answers);
  },

  // --- Artifacts & 2PC Diff Rollback ---
  async listArtifacts(sessionId?: string): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("list_artifacts", { sessionId: sessionId ?? null });
    }
    return (await getPreviewFallback()).listArtifacts(sessionId);
  },

  async createArtifact(
    sessionId: string,
    title: string,
    kind: ArtifactKind,
    language: string | null,
    content: string
  ): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("create_artifact", {
        sessionId,
        title,
        kind,
        language,
        content,
      });
    }
    return (await getPreviewFallback()).createArtifact(sessionId, title, kind, language, content);
  },

  async rollbackDiffBatch(sessionId: string, batchId: string): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rollback_diff_batch", { sessionId, batchId });
    }
    return (await getPreviewFallback()).rollbackDiffBatch(sessionId, batchId);
  },

  // --- Provider Health / RAG / Web / Plugins / SubAgent / Workspace Files ---
  async providerHealthStatus(): Promise<ServerResponse> {
    if (isTauriRuntime()) return invoke<ServerResponse>("provider_health_status");
    return (await getPreviewFallback()).providerHealthStatus();
  },

  async ragIndexPaths(paths: string[]): Promise<ServerResponse> {
    if (isTauriRuntime()) return invoke<ServerResponse>("rag_index_paths", { paths });
    return (await getPreviewFallback()).ragIndexPaths(paths);
  },

  async ragQuery(query: string, topK = 8, projectId?: string): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rag_query", {
        query,
        topK,
        projectId: projectId ?? null,
      });
    }
    return (await getPreviewFallback()).ragQuery(query, topK);
  },

  async ragStatus(): Promise<ServerResponse> {
    if (isTauriRuntime()) return invoke<ServerResponse>("rag_status");
    return (await getPreviewFallback()).ragStatus();
  },

  async webSearch(query: string, limit = 5): Promise<ServerResponse> {
    if (isTauriRuntime()) return invoke<ServerResponse>("web_search", { query, limit });
    return (await getPreviewFallback()).webSearch(query, limit);
  },

  async webFetch(url: string, maxBytes?: number): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("web_fetch", { url, maxBytes: maxBytes ?? null });
    }
    return (await getPreviewFallback()).webFetch(url);
  },

  async togglePlugin(pluginId: string, enabled: boolean): Promise<ServerResponse> {
    if (isTauriRuntime()) return invoke<ServerResponse>("toggle_plugin", { pluginId, enabled });
    return (await getPreviewFallback()).togglePlugin(pluginId, enabled);
  },

  async dispatchSubagent(request: SubAgentRequest): Promise<ServerResponse> {
    if (isTauriRuntime()) return invoke<ServerResponse>("dispatch_subagent", { request });
    return (await getPreviewFallback()).dispatchSubagent(request);
  },

  async listWorkspaceFiles(rootPath?: string | null, query?: string | null): Promise<string[]> {
    if (isTauriRuntime()) {
      return invoke<string[]>("list_workspace_files", {
        rootPath: rootPath ?? null,
        query: query ?? null,
      });
    }
    return (await getPreviewFallback()).listWorkspaceFiles(query ?? undefined);
  },

  // --- Approvals / Vault / Config / RWI / PTY / L2 Security ---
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
    return (await getPreviewFallback()).resolveApproval(sessionId, approvalId, expectedStateRev, decision);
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
    return (await getPreviewFallback()).injectApproval(sessionId, title, summary, diffPreview);
  },

  injectPreviewUserQuestion(request: UserQuestionRequest): void {
    runPreviewSyncOrQueue((daemon) => daemon.injectUserQuestion(request));
  },

  injectPreviewStagedDiffBatch(batch: StagedDiffBatchSummary): void {
    runPreviewSyncOrQueue((daemon) => daemon.injectStagedDiffBatch(batch));
  },

  injectPreviewToolCall(sessionId: string, trace: ToolCallTrace): void {
    runPreviewSyncOrQueue((daemon) => daemon.injectToolCall(sessionId, trace));
  },

  injectPreviewGraphTransition(
    sessionId: string,
    node: string,
    status: GraphNodeStatus,
    attempt: number,
    detail: string | null
  ): void {
    runPreviewSyncOrQueue((daemon) => daemon.injectGraphTransition(sessionId, node, status, attempt, detail));
  },

  injectPreviewSubAgentSpawned(
    sessionId: string,
    runId: string,
    role: ModelRole,
    objective: string
  ): void {
    runPreviewSyncOrQueue((daemon) => daemon.injectSubAgentSpawned(sessionId, runId, role, objective));
  },

  async getConfig(key: string): Promise<ServerResponse> {
    if (isTauriRuntime()) return invoke<ServerResponse>("rpc_get_config", { key });
    return (await getPreviewFallback()).getConfig(key);
  },

  async setConfig(
    key: string,
    value: unknown,
    expectedRevision?: number
  ): Promise<ServerResponse> {
    const resp = isTauriRuntime()
      ? await invoke<ServerResponse>("rpc_set_config", {
          key,
          value,
          expectedRevision: expectedRevision ?? null,
        })
      : (await getPreviewFallback()).setConfig(key, value);
    emitConfigMutated(key);
    return resp;
  },

  subscribeConfigMutation(listener: (key?: string) => void): () => void {
    configMutationListeners.add(listener);
    return () => {
      configMutationListeners.delete(listener);
    };
  },

  async getConfigCatalog(): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_get_config_catalog");
    }
    return (await getPreviewFallback()).getConfigCatalog();
  },

  async getDaemonRestartStatus(): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_get_daemon_restart_status");
    }
    return (await getPreviewFallback()).getDaemonRestartStatus();
  },

  async listSettingsPresets(): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_list_settings_presets");
    }
    return (await getPreviewFallback()).listSettingsPresets();
  },

  async applySettingsPreset(presetId: string): Promise<ServerResponse> {
    const resp = isTauriRuntime()
      ? await invoke<ServerResponse>("rpc_apply_settings_preset", { presetId })
      : (await getPreviewFallback()).applySettingsPreset(presetId);
    emitConfigMutated("ui.performance_profile");
    return resp;
  },

  async restartDaemon(): Promise<DaemonRestartActionResult> {
    const resp = isTauriRuntime()
      ? await invoke<DaemonRestartActionResult>("rpc_restart_daemon")
      : (await getPreviewFallback()).restartDaemon();
    emitConfigMutated("__daemon_restart__");
    return resp;
  },

  async explainConfig(key: string): Promise<ServerResponse> {
    if (isTauriRuntime()) return invoke<ServerResponse>("rpc_explain_config", { key });
    return (await getPreviewFallback()).explainConfig(key);
  },

  async configHistory(limit = 20): Promise<ServerResponse> {
    if (isTauriRuntime()) return invoke<ServerResponse>("rpc_config_history", { limit });
    return (await getPreviewFallback()).configHistory(limit);
  },

  async rollbackConfig(
    targetRevision: number,
    expectedRevision?: number
  ): Promise<ServerResponse> {
    const resp = isTauriRuntime()
      ? await invoke<ServerResponse>("rpc_rollback_config", {
          targetRevision,
          expectedRevision: expectedRevision ?? null,
        })
      : (await getPreviewFallback()).rollbackConfig(targetRevision);
    emitConfigMutated("__rollback__");
    return resp;
  },

  async sealSecret(
    credId: string,
    providerScope: string,
    secretValue: string
  ): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_seal_secret", { credId, providerScope, secretValue });
    }
    return (await getPreviewFallback()).sealSecretRpc(credId, providerScope, secretValue);
  },

  async listSecretSidecars(): Promise<ServerResponse> {
    if (isTauriRuntime()) return invoke<ServerResponse>("rpc_list_secret_sidecars");
    return (await getPreviewFallback()).listSecretSidecars();
  },

  async rwiStatus(): Promise<ServerResponse> {
    if (isTauriRuntime()) return invoke<ServerResponse>("rpc_rwi_status");
    return (await getPreviewFallback()).rwiStatus();
  },

  async rwiTargets(deviceId?: string): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_rwi_targets", { deviceId: deviceId ?? null });
    }
    return (await getPreviewFallback()).rwiTargets();
  },

  async rwiRoute(prompt: string): Promise<ServerResponse> {
    if (isTauriRuntime()) return invoke<ServerResponse>("rpc_rwi_route", { prompt });
    return (await getPreviewFallback()).rwiRoute(prompt);
  },

  async rwiEmergencyStop(reason: string): Promise<ServerResponse> {
    if (isTauriRuntime()) return invoke<ServerResponse>("rpc_rwi_emergency_stop", { reason });
    return (await getPreviewFallback()).rwiEmergencyStop(reason);
  },

  async listMcpServers(): Promise<ServerResponse> {
    if (isTauriRuntime()) return invoke<ServerResponse>("rpc_list_mcp_servers");
    return (await getPreviewFallback()).listMcpServers();
  },

  async listPlugins(query?: string): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_list_plugins", { query: query ?? null });
    }
    return (await getPreviewFallback()).listPlugins(query);
  },

  async writePtyStdin(paneChannelId: number, data: string): Promise<void> {
    if (isTauriRuntime()) {
      await invoke("write_pty_stdin", { paneChannelId, data });
      return;
    }
    (await getPreviewFallback()).writePty(data);
  },

  async authenticateTouchId(
    reason: string,
    preferDevFallback = false
  ): Promise<TouchIdUnlockReceipt> {
    if (isTauriRuntime()) {
      return invoke<TouchIdUnlockReceipt>("authenticate_l2_touch_id", {
        reason,
        preferDevFallback,
      });
    }
    return (await getPreviewFallback()).unlockTouchId(reason);
  },

  async getL2PolicyState(): Promise<L2SecurityPolicyState> {
    if (isTauriRuntime()) return invoke<L2SecurityPolicyState>("get_l2_policy_state");
    return (await getPreviewFallback()).getPolicy();
  },

  async listL2SecretPresence(): Promise<SecretPresenceRecord[]> {
    if (isTauriRuntime()) return invoke<SecretPresenceRecord[]>("list_l2_secret_presence");
    const list = (await getPreviewFallback()).listSecretSidecars();
    if (list.kind !== "secret_sidecar_list") return [];
    return list.sidecars.map((sc) => ({
      credId: sc.cred_id,
      providerLabel: sc.provider_scope,
      envKey: sc.cred_id.toUpperCase().replace(/\./g, "_"),
      configured: true,
      vaultGeneration: 1,
      lastRotatedMs: sc.updated_at_ms,
      fingerprintPrefix: sc.fingerprint_prefix,
    }));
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
    return (await getPreviewFallback()).togglePolicy(ticketNonce, field, enabled);
  },

  async reportTelemetry(report: UiTelemetryPayload): Promise<void> {
    if (isTauriRuntime()) {
      await invoke("report_ui_telemetry", { report });
    }
  },

  // --- V3 Flagship Parity Bridge Methods ---

  async submitPromptRich(
    sessionId: string,
    expectedStateRev: number,
    prompt: string,
    attachments: PromptAttachment[] = [],
    outputSchema?: unknown
  ): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_submit_prompt_rich", {
        sessionId,
        expectedStateRev,
        prompt,
        attachments,
        outputSchema: outputSchema ?? null,
      });
    }
    return (await getPreviewFallback()).submitPromptRich(sessionId, expectedStateRev, prompt, attachments);
  },

  async cancelTurn(sessionId: string, reason?: string | null): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_cancel_turn", { sessionId, reason: reason ?? null });
    }
    return (await getPreviewFallback()).cancelTurn(sessionId, reason);
  },

  async steerTurn(
    sessionId: string,
    guidance: string,
    weight?: number | null
  ): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_steer_turn", {
        sessionId,
        guidance,
        weight: weight ?? null,
      });
    }
    return (await getPreviewFallback()).steerTurn(sessionId, guidance, weight ?? 1.5);
  },

  async queuePrompt(
    sessionId: string,
    prompt: string,
    attachments: PromptAttachment[] = []
  ): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_queue_prompt", { sessionId, prompt, attachments });
    }
    return (await getPreviewFallback()).queuePrompt(sessionId, prompt, attachments);
  },

  async listQueuedPrompts(sessionId: string): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_list_queued_prompts", { sessionId });
    }
    return (await getPreviewFallback()).listQueuedPrompts(sessionId);
  },

  async editQueuedPrompt(
    sessionId: string,
    queueId: string,
    prompt: string
  ): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_edit_queued_prompt", { sessionId, queueId, prompt });
    }
    return (await getPreviewFallback()).editQueuedPrompt(sessionId, queueId, prompt);
  },

  async cancelQueuedPrompt(sessionId: string, queueId: string): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_cancel_queued_prompt", { sessionId, queueId });
    }
    return (await getPreviewFallback()).cancelQueuedPrompt(sessionId, queueId);
  },

  async reorderQueuedPrompt(
    sessionId: string,
    queueId: string,
    beforeQueueId?: string | null
  ): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_reorder_queued_prompt", {
        sessionId,
        queueId,
        beforeQueueId: beforeQueueId ?? null,
      });
    }
    return (await getPreviewFallback()).reorderQueuedPrompt(sessionId, queueId, beforeQueueId);
  },

  async promoteQueuedPromptToSteer(sessionId: string, queueId: string): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_promote_queued_to_steer", { sessionId, queueId });
    }
    return (await getPreviewFallback()).promoteQueuedPromptToSteer(sessionId, queueId);
  },

  async askSideQuestion(sessionId: string, question: string): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_ask_side_question", { sessionId, question });
    }
    return (await getPreviewFallback()).askSideQuestion(sessionId, question);
  },

  async getContextBudget(sessionId: string): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_get_context_budget", { sessionId });
    }
    return (await getPreviewFallback()).getContextBudget(sessionId);
  },

  async getSessionCost(sessionId: string): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_get_session_cost", { sessionId });
    }
    return (await getPreviewFallback()).getSessionCost(sessionId);
  },

  async compactSession(
    sessionId: string,
    focusInstructions?: string | null
  ): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_compact_session", {
        sessionId,
        focusInstructions: focusInstructions ?? null,
      });
    }
    return (await getPreviewFallback()).compactSession(sessionId, focusInstructions);
  },

  async switchSessionModel(
    sessionId: string,
    modelId: string,
    reasoningEffort?: string | null
  ): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_switch_session_model", {
        sessionId,
        modelId,
        reasoningEffort: reasoningEffort ?? null,
      });
    }
    return (await getPreviewFallback()).switchSessionModel(sessionId, modelId, reasoningEffort);
  },

  async upsertAnnotation(
    sessionId: string,
    text: string,
    weight = 1.5,
    pinned = true,
    scope = "session",
    annotationId?: string | null
  ): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_upsert_annotation", {
        sessionId,
        annotationId: annotationId ?? null,
        text,
        weight,
        pinned,
        scope,
      });
    }
    return (await getPreviewFallback()).upsertAnnotation(sessionId, text, weight, pinned, scope, annotationId);
  },

  async deleteAnnotation(sessionId: string, annotationId: string): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_delete_annotation", { sessionId, annotationId });
    }
    return (await getPreviewFallback()).deleteAnnotation(sessionId, annotationId);
  },

  async listAnnotations(sessionId: string): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_list_annotations", { sessionId });
    }
    return (await getPreviewFallback()).listAnnotations(sessionId);
  },

  async getSessionPlan(sessionId: string): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_get_session_plan", { sessionId });
    }
    return (await getPreviewFallback()).getSessionPlan(sessionId);
  },

  async getSessionTodos(sessionId: string): Promise<TodoStepItem[]> {
    const resp = await this.getSessionPlan(sessionId);
    if (resp.kind === "session_plan_report") {
      return resp.steps;
    }
    if (resp.kind === "error") {
      throw new Error(`getSessionTodos failed (${resp.code}): ${resp.message}`);
    }
    return [];
  },

  async approvePlan(
    sessionId: string,
    planId: string,
    targetMode?: PermissionMode | null
  ): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_approve_plan", {
        sessionId,
        planId,
        targetMode: targetMode ?? null,
      });
    }
    return (await getPreviewFallback()).approvePlan(sessionId, planId, targetMode);
  },

  async rejectPlan(
    sessionId: string,
    planId: string,
    feedback: string
  ): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_reject_plan", { sessionId, planId, feedback });
    }
    return (await getPreviewFallback()).rejectPlan(sessionId, planId, feedback);
  },

  async startGoalLoop(
    sessionId: string,
    objective: string,
    verificationCommand?: string | null,
    maxIterations = 8
  ): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_set_session_goal", {
        sessionId,
        objective,
        verificationCommand: verificationCommand ?? null,
        maxIterations,
      });
    }
    return (await getPreviewFallback()).startGoalLoop(sessionId, objective, verificationCommand, maxIterations);
  },

  async stopGoalLoop(sessionId: string): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_stop_session_goal", { sessionId });
    }
    return (await getPreviewFallback()).stopGoalLoop(sessionId);
  },

  async undoLastTurn(
    sessionId: string,
    targetLedgerSeq?: number | null,
    scope: RewindScope = "code_and_conversation"
  ): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_undo_last_turn", {
        sessionId,
        targetLedgerSeq: targetLedgerSeq ?? null,
        scope,
      });
    }
    return (await getPreviewFallback()).undoLastTurn(sessionId, targetLedgerSeq, scope);
  },

  async listSkills(): Promise<ServerResponse> {
    if (isTauriRuntime()) return invoke<ServerResponse>("rpc_list_skills");
    return (await getPreviewFallback()).listSkills();
  },

  async invokeSkill(
    sessionId: string,
    skillId: string,
    argumentsText?: string | null
  ): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_invoke_skill", {
        sessionId,
        skillId,
        arguments: argumentsText ?? null,
      });
    }
    return (await getPreviewFallback()).invokeSkill(sessionId, skillId);
  },

  async listExternalMcpServers(): Promise<ServerResponse> {
    return this.listMcpServers();
  },

  async upsertExternalMcpServer(config: ExternalMcpServerConfig): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_upsert_external_mcp_server", { config });
    }
    return (await getPreviewFallback()).upsertExternalMcpServer(config);
  },

  async removeExternalMcpServer(serverId: string): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_remove_external_mcp_server", { serverId });
    }
    return (await getPreviewFallback()).removeExternalMcpServer(serverId);
  },

  async restartExternalMcpServer(serverId: string): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_restart_external_mcp_server", { serverId });
    }
    return (await getPreviewFallback()).restartExternalMcpServer(serverId);
  },

  async listExternalMcpResources(serverId?: string | null): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_mcp_list_resources", { serverId: serverId ?? null });
    }
    return (await getPreviewFallback()).listExternalMcpResources(serverId);
  },

  async readExternalMcpResource(serverId: string, uri: string): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_mcp_read_resource", { serverId, uri });
    }
    return (await getPreviewFallback()).readExternalMcpResource(serverId, uri);
  },

  async listExternalMcpPrompts(serverId?: string | null): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_mcp_list_prompts", { serverId: serverId ?? null });
    }
    return (await getPreviewFallback()).listExternalMcpPrompts(serverId);
  },

  async getExternalMcpPrompt(
    serverId: string,
    name: string,
    argumentsMap?: Record<string, string>
  ): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_mcp_get_prompt", {
        serverId,
        name,
        arguments: argumentsMap ?? null,
      });
    }
    return (await getPreviewFallback()).getExternalMcpPrompt(serverId, name);
  },

  async listBackgroundTasks(sessionId?: string | null): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_list_background_tasks", { sessionId: sessionId ?? null });
    }
    return (await getPreviewFallback()).listBackgroundTasks(sessionId);
  },

  async readBackgroundTask(taskId: string, tailLines?: number | null): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_read_background_task", {
        taskId,
        tailLines: tailLines ?? null,
      });
    }
    return (await getPreviewFallback()).readBackgroundTask(taskId);
  },

  async sendBackgroundTaskInput(taskId: string, input: string): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_send_background_task_input", { taskId, input });
    }
    return (await getPreviewFallback()).sendBackgroundTaskInput(taskId, input);
  },

  async killBackgroundTask(taskId: string): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_kill_background_task", { taskId });
    }
    return (await getPreviewFallback()).killBackgroundTask(taskId);
  },

  async listSubAgents(parentSessionId?: string | null): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_list_sub_agents", {
        parentSessionId: parentSessionId ?? null,
      });
    }
    return (await getPreviewFallback()).listSubAgents(parentSessionId);
  },

  async messageSubAgent(runId: string, message: string): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_message_sub_agent", { runId, message });
    }
    return (await getPreviewFallback()).messageSubAgent(runId, message);
  },

  async killSubAgent(runId: string): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_kill_sub_agent", { runId });
    }
    return (await getPreviewFallback()).killSubAgent(runId);
  },

  async getSubAgentGovernance(): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_get_sub_agent_governance");
    }
    return (await getPreviewFallback()).getSubAgentGovernance();
  },

  async setSubAgentGovernance(config: SubAgentGovernanceConfig): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_set_sub_agent_governance", { config });
    }
    return (await getPreviewFallback()).setSubAgentGovernance(config);
  },

  async listSubAgentTree(sessionId: string): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_list_sub_agent_tree", { sessionId });
    }
    return (await getPreviewFallback()).listSubAgentTree(sessionId);
  },

  async killSubAgentTree(
    sessionId: string,
    runId: string,
    cascade = true
  ): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_kill_sub_agent_tree", { sessionId, runId, cascade });
    }
    return (await getPreviewFallback()).killSubAgentTree(sessionId, runId, cascade);
  },

  async dispatchChildSubAgent(
    request: SubAgentRequest,
    parentRunId?: string | null
  ): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_dispatch_child_sub_agent", {
        request,
        parentRunId: parentRunId ?? null,
      });
    }
    return (await getPreviewFallback()).dispatchChildSubAgent(request, parentRunId);
  },

  async searchSessions(query: string, limit = 20): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_search_sessions", { query, limit });
    }
    return (await getPreviewFallback()).searchSessions(query, limit);
  },

  async renameSession(sessionId: string, title: string): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_rename_session", { sessionId, title });
    }
    return (await getPreviewFallback()).renameSession(sessionId, title);
  },

  async exportSession(sessionId: string, format = "markdown"): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_export_session", { sessionId, format });
    }
    return (await getPreviewFallback()).exportSession(sessionId, format);
  },

  async collectDiagnostics(
    clientContext?: string,
    recentClientErrors?: string[]
  ): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_collect_diagnostics", {
        clientContext: clientContext ?? null,
        recentClientErrors: recentClientErrors ?? null,
      });
    }
    return (await getPreviewFallback()).collectDiagnostics(clientContext, recentClientErrors);
  },

  async submitFeedbackIssue(payload: {
    title: string;
    body: string;
    category: string;
    repoSlug?: string;
    includeDiagnostics?: boolean;
    recentClientErrors?: string[];
    dryRun?: boolean;
  }): Promise<ServerResponse> {
    if (isTauriRuntime()) {
      return invoke<ServerResponse>("rpc_submit_feedback_issue", {
        title: payload.title,
        body: payload.body,
        category: payload.category ?? "bug",
        repoSlug: payload.repoSlug ?? null,
        includeDiagnostics: payload.includeDiagnostics ?? true,
        recentClientErrors: payload.recentClientErrors ?? [],
        dryRun: payload.dryRun ?? false,
      });
    }
    return (await getPreviewFallback()).submitFeedbackIssue(payload);
  },
};
