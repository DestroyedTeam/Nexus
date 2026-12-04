import React, { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { createImeGuardController } from "./lib/imeGuard";
import {
  DICTIONARIES,
  LOCALE_STORAGE_KEY,
  type Locale,
  normalizeLocale,
  readInitialLocale,
} from "./lib/i18n";
import { nexusBridge } from "./lib/tauriBridge";
import { useAppearance } from "./lib/useAppearance";
import {
  type ApprovalDecision,
  type ApprovalRequest,
  type ComputerUseSubstrateStatus,
  type ConfigRevisionSummary,
  type DecodedWireFrame,
  FrameTag,
  type L2SecurityPolicyState,
  type McpServerStatusSummary,
  type PluginStatusSummary,
  type SecretSidecarSummary,
  type SemanticEvent,
  type SessionSummary,
  type ShellBootstrapInfo,
  type StagedFileDiff,
  type TouchIdUnlockReceipt,
  decodeUtf8Payload,
  parseFlexibleTokenDelta,
} from "./lib/wireProtocol";
import { SidebarNav } from "./components/SidebarNav";
import { type InspectorTab, TopHeaderBar } from "./components/TopHeaderBar";
import {
  type ConversationMessage,
  ConversationCanvas,
} from "./components/ConversationCanvas";
import { InspectorDrawer } from "./components/InspectorDrawer";
import { SettingsModal } from "./components/SettingsModal";
import { L1ApprovalModal } from "./components/L1ApprovalModal";
import { CommandPalette } from "./components/CommandPalette";
import type { XtermHandle } from "./components/XtermTerminalPanel";

const DEFAULT_PROJECT_ID = "prj_01JNXS0000COREHARNESS00001";

export const App: React.FC = () => {
  const { themePreference, resolvedTheme, setThemePreference } = useAppearance();

  const [locale, setLocaleState] = useState<Locale>(readInitialLocale);
  const dict = DICTIONARIES[locale];

  useEffect(() => {
    document.documentElement.lang = locale;
    try {
      if (typeof window !== "undefined" && typeof window.localStorage?.setItem === "function") {
        window.localStorage.setItem(LOCALE_STORAGE_KEY, locale);
      }
    } catch {
      // ignore storage errors
    }
  }, [locale]);

  const setLocale = useCallback((next: Locale) => {
    setLocaleState(next);
    void nexusBridge.setConfig("ui.language", next).catch(() => {});
  }, []);

  const toggleLocale = useCallback(() => {
    setLocaleState((prev) => {
      const next: Locale = prev === "zh-CN" ? "en-US" : "zh-CN";
      void nexusBridge.setConfig("ui.language", next).catch(() => {});
      return next;
    });
  }, []);

  const [bootstrap, setBootstrap] = useState<ShellBootstrapInfo>({
    protocolVersion: 1,
    transportMode: "loopback_wire",
    socketPath: "~/Library/Application Support/dev.nexus.harness/run/nexusd-ui.sock",
    daemonBootId: "initializing",
    e2eModeActive: false,
    windowTitle: "Nexus",
    biometrics: {
      biometricsAvailable: false,
      deviceOwnerAuthAvailable: true,
      devFallbackPermitted: true,
      detail: "Checking LocalAuthentication…",
    },
  });

  const [sidebarCollapsed, setSidebarCollapsed] = useState(false);
  const [inspectorOpen, setInspectorOpen] = useState(false);
  const [inspectorTab, setInspectorTab] = useState<InspectorTab>("diff");
  const [settingsOpen, setSettingsOpen] = useState(false);
  const [paletteOpen, setPaletteOpen] = useState(false);

  const [sessions, setSessions] = useState<SessionSummary[]>([]);
  const [activeSessionId, setActiveSessionId] = useState<string>("");
  const activeSessionRef = useRef<{ id: string; stateRev: number }>({ id: "", stateRev: 1 });
  useEffect(() => {
    const cur = sessions.find((s) => s.session_id === activeSessionId);
    activeSessionRef.current = {
      id: activeSessionId,
      stateRev: cur?.state_rev ?? 1,
    };
  }, [activeSessionId, sessions]);

  const [messagesBySession, setMessagesBySession] = useState<
    Record<string, ConversationMessage[]>
  >({});
  const [stagedDiffs, setStagedDiffs] = useState<StagedFileDiff[]>([]);
  const [pendingApprovals, setPendingApprovals] = useState<ApprovalRequest[]>([]);
  const [openApprovalId, setOpenApprovalId] = useState<string | null>(null);

  const [selectedModel, setSelectedModel] = useState<string>("auto/deepseek-v4-pro");
  const [fontSizePx, setFontSizePx] = useState<number>(14);
  const [rwiModeEnabled, setRwiModeEnabled] = useState<boolean>(false);
  const [rwiStatus, setRwiStatus] = useState<ComputerUseSubstrateStatus | null>(null);

  const [sidecars, setSidecars] = useState<SecretSidecarSummary[]>([]);
  const [configHistory, setConfigHistory] = useState<ConfigRevisionSummary[]>([]);
  const [currentConfigRev, setCurrentConfigRev] = useState<number>(1);
  const [mcpServers, setMcpServers] = useState<McpServerStatusSummary[]>([]);
  const [plugins, setPlugins] = useState<PluginStatusSummary[]>([]);

  const [unlockReceipt, setUnlockReceipt] = useState<TouchIdUnlockReceipt | null>(null);
  const [policyState, setPolicyState] = useState<L2SecurityPolicyState>({
    vaultGeneration: 1,
    seatbeltStrictEnforced: true,
    auditTokenLineageEnforced: true,
    offlineLocalOnlyLock: false,
    denyUnverifiedMcpExec: true,
    keychainAntiRollbackGuard: true,
  });

  const [appliedStreamSeq, setAppliedStreamSeq] = useState(0);
  const [appliedLedgerSeq, setAppliedLedgerSeq] = useState(0);
  const [toastMessage, setToastMessage] = useState<string | null>(null);
  const [imeComposing, setImeComposing] = useState(false);

  const consoleErrorCountRef = useRef(0);
  const terminalRef = useRef<XtermHandle | null>(null);
  const composerInputRef = useRef<HTMLTextAreaElement | null>(null);
  const shellRootRef = useRef<HTMLDivElement | null>(null);
  const globalImeRef = useRef(createImeGuardController());
  const dictRef = useRef(dict);
  dictRef.current = dict;

  const showToast = useCallback((msg: string) => {
    setToastMessage(msg);
  }, []);

  useEffect(() => {
    if (!toastMessage) return;
    const timer = window.setTimeout(() => setToastMessage(null), 3200);
    return () => window.clearTimeout(timer);
  }, [toastMessage]);

  useEffect(() => {
    if (!unlockReceipt) return;
    const remaining = unlockReceipt.expiresAtMs - Date.now();
    if (remaining <= 0) {
      setUnlockReceipt(null);
      return;
    }
    const timer = window.setTimeout(() => {
      setUnlockReceipt(null);
      showToast(dictRef.current.toasts.touchIdExpired);
    }, remaining);
    return () => window.clearTimeout(timer);
  }, [unlockReceipt, showToast]);

  useEffect(() => {
    if (inspectorOpen && inspectorTab === "terminal") {
      requestAnimationFrame(() => terminalRef.current?.fit());
    }
  }, [inspectorOpen, inspectorTab]);

  useEffect(() => {
    const origError = console.error;
    console.error = (...args: unknown[]) => {
      consoleErrorCountRef.current += 1;
      origError.apply(console, args);
    };
    return () => {
      console.error = origError;
    };
  }, []);

  const refreshVaultAndEcosystem = useCallback(async () => {
    const [histResp, sidecarResp, rwiResp, mcpResp, pluginResp, polState] = await Promise.all([
      nexusBridge.configHistory(20).catch(() => null),
      nexusBridge.listSecretSidecars().catch(() => null),
      nexusBridge.rwiStatus().catch(() => null),
      nexusBridge.listMcpServers().catch(() => null),
      nexusBridge.listPlugins().catch(() => null),
      nexusBridge.getL2PolicyState().catch(() => null),
    ]);

    if (histResp && histResp.kind === "config_history_list") {
      setCurrentConfigRev(histResp.current_revision);
      setConfigHistory(histResp.entries);
    }
    if (sidecarResp && sidecarResp.kind === "secret_sidecar_list") {
      setSidecars(sidecarResp.sidecars);
    }
    if (rwiResp && rwiResp.kind === "computer_use_status_report") {
      setRwiStatus(rwiResp.status);
    }
    if (mcpResp && mcpResp.kind === "mcp_server_list") {
      setMcpServers(mcpResp.servers);
    }
    if (pluginResp && pluginResp.kind === "plugin_catalog") {
      setPlugins(pluginResp.plugins);
    }
    if (polState) {
      setPolicyState(polState);
    }
  }, []);

  const refreshRwiStatus = useCallback(() => {
    void nexusBridge.rwiStatus().then((resp) => {
      if (resp.kind === "computer_use_status_report") {
        setRwiStatus(resp.status);
      }
    });
  }, []);

  const applySemanticEvent = useCallback(
    (ev: SemanticEvent) => {
      setAppliedLedgerSeq((prev) => Math.max(prev, ev.ledger_seq));
      setSessions((prev) =>
        prev.map((s) =>
          s.session_id === ev.session_id
            ? {
                ...s,
                state_rev: Math.max(s.state_rev, ev.state_rev),
                last_ledger_seq: Math.max(s.last_ledger_seq, ev.ledger_seq),
                status:
                  ev.payload.event === "approval_pending"
                    ? "interrupted_awaiting_approval"
                    : ev.payload.event === "approval_resolved" ||
                        ev.payload.event === "user_prompt_committed"
                      ? "running"
                      : ev.payload.event === "turn_completed"
                        ? "idle"
                        : s.status,
              }
            : s
        )
      );

      if (ev.payload.event === "approval_pending") {
        const req = ev.payload.request;
        setPendingApprovals((prev) => [
          req,
          ...prev.filter((a) => a.approval_id !== req.approval_id),
        ]);
      } else if (ev.payload.event === "approval_resolved") {
        const { approval_id, decision } = ev.payload;
        setPendingApprovals((prev) => prev.filter((a) => a.approval_id !== approval_id));
        setOpenApprovalId((curr) => (curr === approval_id ? null : curr));
        showToast(dictRef.current.toasts.approvalResolved(decision, ev.state_rev));
      } else if (ev.payload.event === "user_prompt_committed") {
        const promptText = ev.payload.prompt;
        setMessagesBySession((prev) => {
          const list = prev[ev.session_id] ?? [];
          if (
            list.some(
              (m) => m.role === "user" && m.content === promptText && m.stateRev === ev.state_rev
            )
          ) {
            return prev;
          }
          return {
            ...prev,
            [ev.session_id]: [
              ...list,
              {
                id: `msg-u-${ev.ledger_seq}-${ev.state_rev}`,
                role: "user",
                content: promptText,
                stateRev: ev.state_rev,
              },
            ],
          };
        });
      } else if (ev.payload.event === "turn_completed") {
        setMessagesBySession((prev) => {
          const list = prev[ev.session_id];
          if (!list) return prev;
          return {
            ...prev,
            [ev.session_id]: list.map((m) => (m.streaming ? { ...m, streaming: false } : m)),
          };
        });
      }
    },
    [showToast]
  );

  const handleIncomingWireFrame = useCallback(
    (frame: DecodedWireFrame) => {
      setAppliedStreamSeq((prev) => prev + 1);
      if (frame.tag === FrameTag.PtyStream) {
        terminalRef.current?.writeRawBytes(frame.payload);
        return;
      }
      if (frame.tag === FrameTag.SemanticEvent) {
        try {
          const ev = JSON.parse(decodeUtf8Payload(frame.payload)) as SemanticEvent;
          applySemanticEvent(ev);
        } catch {
          // Ignore malformed frame
        }
        return;
      }
      if (frame.tag === FrameTag.TokenDelta) {
        const pkt = parseFlexibleTokenDelta(
          frame.payload,
          activeSessionRef.current.id,
          activeSessionRef.current.stateRev
        );
        if (!pkt) return;
        setMessagesBySession((prev) => {
          const list = [...(prev[pkt.sessionId] ?? [])];
          const streamId = `msg-stream-${pkt.sessionId}-${pkt.superstep}`;
          const idx = list.findIndex((m) => m.id === streamId);
          if (idx >= 0) {
            const existing = list[idx];
            list[idx] = {
              ...existing,
              thinking:
                pkt.lane === "thinking"
                  ? `${existing.thinking ?? ""}${pkt.delta}`
                  : existing.thinking,
              content:
                pkt.lane === "assistant" || pkt.lane === "subagent"
                  ? `${existing.content}${pkt.delta}`
                  : existing.content,
            };
          } else {
            list.push({
              id: streamId,
              role: "assistant",
              thinking: pkt.lane === "thinking" ? pkt.delta : undefined,
              content: pkt.lane === "assistant" || pkt.lane === "subagent" ? pkt.delta : "",
              stateRev: pkt.superstep,
              streaming: true,
            });
          }
          return { ...prev, [pkt.sessionId]: list };
        });
      }
    },
    [applySemanticEvent]
  );

  // Bootstrap daemon connection, wire channel, config sync, and sessions
  useEffect(() => {
    let unsubWire = () => {};
    let unsubShortcuts = () => {};
    let cancelled = false;

    const init = async () => {
      const boot = await nexusBridge.getBootstrap();
      if (cancelled) return;
      setBootstrap(boot);
      if (boot.e2eModeActive) {
        document.title = boot.windowTitle;
      }

      unsubWire = await nexusBridge.subscribeWireFrames(handleIncomingWireFrame);

      const [listResp, langResp, modelResp, fontResp] = await Promise.all([
        nexusBridge.listSessions(),
        nexusBridge.getConfig("ui.language").catch(() => null),
        nexusBridge.getConfig("routing.session_primary").catch(() => null),
        nexusBridge.getConfig("ui.font_size").catch(() => null),
      ]);
      if (cancelled) return;

      if (langResp && langResp.kind === "config_value") {
        const syncedLocale = normalizeLocale(langResp.value);
        if (syncedLocale) setLocaleState(syncedLocale);
      }
      if (modelResp && modelResp.kind === "config_value" && typeof modelResp.value === "string") {
        setSelectedModel(modelResp.value);
      }
      if (fontResp && fontResp.kind === "config_value" && typeof fontResp.value === "number") {
        setFontSizePx(Math.min(20, Math.max(12, fontResp.value)));
      }

      if (listResp.kind === "session_list" && listResp.sessions.length > 0) {
        setSessions(listResp.sessions);
        setActiveSessionId(listResp.sessions[0].session_id);
        for (const ses of [...listResp.sessions].reverse()) {
          const attached = await nexusBridge.attachSession(ses.session_id, 0, 0);
          if (attached.kind === "attached") {
            for (const ev of attached.missed_events) {
              applySemanticEvent(ev);
            }
          }
        }
      }

      await refreshVaultAndEcosystem();

      unsubShortcuts = await nexusBridge.listenGlobalShortcuts((action) => {
        if (action === "focus_composer") {
          setSettingsOpen(false);
          setPaletteOpen(false);
          composerInputRef.current?.focus();
        } else if (action === "jump_approval") {
          setPendingApprovals((curr) => {
            if (curr.length > 0) setOpenApprovalId(curr[0].approval_id);
            return curr;
          });
        }
      });
    };

    void init();
    return () => {
      cancelled = true;
      unsubWire();
      unsubShortcuts();
    };
  }, [applySemanticEvent, handleIncomingWireFrame, refreshVaultAndEcosystem]);

  // Refresh settings data whenever Settings modal opens
  useEffect(() => {
    if (settingsOpen) {
      void refreshVaultAndEcosystem();
    }
  }, [settingsOpen, refreshVaultAndEcosystem]);

  // Global keyboard shortcuts with full CJK IME guard
  useEffect(() => {
    const globalIme = globalImeRef.current;

    const onCompStart = () => {
      globalIme.onCompositionStart();
      setImeComposing(true);
    };
    const onCompUpdate = () => {
      globalIme.onCompositionUpdate();
    };
    const onCompEnd = () => {
      globalIme.onCompositionEnd(performance.now());
      setImeComposing(false);
    };
    const onWindowBlur = () => {
      globalIme.reset();
      setImeComposing(false);
    };

    const onKeyDown = (e: KeyboardEvent) => {
      if (globalIme.shouldSuppressKeyAction(e, performance.now())) {
        return;
      }

      if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === "k") {
        e.preventDefault();
        if (!openApprovalId) {
          setSettingsOpen(false);
          setPaletteOpen((v) => !v);
        }
      } else if ((e.metaKey || e.ctrlKey) && e.key === ",") {
        e.preventDefault();
        if (!openApprovalId) {
          setPaletteOpen(false);
          setSettingsOpen((v) => !v);
        }
      } else if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === "b") {
        e.preventDefault();
        setSidebarCollapsed((v) => !v);
      } else if (e.key === "Escape") {
        if (paletteOpen) {
          e.preventDefault();
          setPaletteOpen(false);
        } else if (settingsOpen) {
          e.preventDefault();
          setSettingsOpen(false);
        } else if (openApprovalId) {
          e.preventDefault();
          setOpenApprovalId(null);
        }
      }
    };

    window.addEventListener("compositionstart", onCompStart, true);
    window.addEventListener("compositionupdate", onCompUpdate, true);
    window.addEventListener("compositionend", onCompEnd, true);
    window.addEventListener("blur", onWindowBlur);
    window.addEventListener("keydown", onKeyDown);
    return () => {
      window.removeEventListener("compositionstart", onCompStart, true);
      window.removeEventListener("compositionupdate", onCompUpdate, true);
      window.removeEventListener("compositionend", onCompEnd, true);
      window.removeEventListener("blur", onWindowBlur);
      window.removeEventListener("keydown", onKeyDown);
    };
  }, [openApprovalId, paletteOpen, settingsOpen]);

  const activeSession = useMemo(
    () => sessions.find((s) => s.session_id === activeSessionId) ?? sessions[0] ?? null,
    [sessions, activeSessionId]
  );

  const activeModalRequest = useMemo(
    () => pendingApprovals.find((a) => a.approval_id === openApprovalId) ?? null,
    [pendingApprovals, openApprovalId]
  );

  const isAnyModalOpen = Boolean(activeModalRequest || paletteOpen || settingsOpen);
  useEffect(() => {
    const el = shellRootRef.current;
    if (!el) return;
    if (isAnyModalOpen) {
      el.setAttribute("inert", "");
    } else {
      el.removeAttribute("inert");
    }
  }, [isAnyModalOpen]);

  useEffect(() => {
    const axCount = document.querySelectorAll(
      'button:not([hidden]), input:not([hidden]), textarea:not([hidden]), select:not([hidden]), [role="tab"], [role="switch"]'
    ).length;
    void nexusBridge.reportTelemetry({
      appliedStreamSeq,
      appliedLedgerSeq,
      activeSessionId: activeSession?.session_id ?? null,
      stateRev: activeSession?.state_rev ?? 0,
      consoleErrorCount: consoleErrorCountRef.current,
      axInteractiveCount: axCount,
      pendingApprovalIds: pendingApprovals.map((a) => a.approval_id),
      activeSurface: settingsOpen ? "settings" : "workbench",
      imeComposing,
      xtermScreenReaderMode: true,
    });
  }, [
    appliedStreamSeq,
    appliedLedgerSeq,
    activeSession,
    pendingApprovals,
    settingsOpen,
    imeComposing,
    inspectorOpen,
    themePreference,
    locale,
  ]);

  const handleCreateSession = useCallback(async () => {
    const title = `${dictRef.current.app.newThreadTitlePrefix} #${sessions.length + 1}`;
    const resp = await nexusBridge.createSession(DEFAULT_PROJECT_ID, title);
    if (resp.kind === "session_created") {
      setSessions((prev) => [resp.summary, ...prev]);
      setActiveSessionId(resp.summary.session_id);
      showToast(dictRef.current.toasts.threadCreated(title));
      requestAnimationFrame(() => composerInputRef.current?.focus());
    }
  }, [sessions.length, showToast]);

  const handleForkSession = useCallback(
    async (source: SessionSummary) => {
      const title = `${source.title} (Fork)`;
      const resp = await nexusBridge.createSession(source.project_id, title);
      if (resp.kind === "session_created") {
        const sourceMsgs = messagesBySession[source.session_id] ?? [];
        setSessions((prev) => [resp.summary, ...prev]);
        setActiveSessionId(resp.summary.session_id);
        if (sourceMsgs.length > 0) {
          setMessagesBySession((prev) => ({
            ...prev,
            [resp.summary.session_id]: sourceMsgs.map((m, i) => ({
              ...m,
              id: `fork-${resp.summary.session_id}-${i}`,
            })),
          }));
        }
        showToast(dictRef.current.toasts.threadForked(title));
      }
    },
    [messagesBySession, showToast]
  );

  const handleSubmitPrompt = async (
    prompt: string,
    opts?: { enableRwi?: boolean }
  ) => {
    if (opts?.enableRwi) {
      setRwiModeEnabled(true);
    }

    let target = activeSession;
    if (!target) {
      const snippet = prompt.trim().slice(0, 32);
      const created = await nexusBridge.createSession(
        DEFAULT_PROJECT_ID,
        snippet || dict.app.newThreadTitlePrefix
      );
      if (created.kind !== "session_created") return;
      target = created.summary;
      setSessions((prev) => [created.summary, ...prev]);
      setActiveSessionId(created.summary.session_id);
      activeSessionRef.current = {
        id: created.summary.session_id,
        stateRev: created.summary.state_rev,
      };
    }

    if (rwiModeEnabled || opts?.enableRwi) {
      void nexusBridge.rwiRoute(prompt).catch(() => {});
    }

    const resp = await nexusBridge.submitPrompt(target.session_id, target.state_rev, prompt);
    if (resp.kind === "command_applied") {
      setSessions((prev) =>
        prev.map((s) =>
          s.session_id === target!.session_id
            ? { ...s, state_rev: resp.new_state_rev, status: "running" }
            : s
        )
      );
    } else if (resp.kind === "error") {
      showToast(`${resp.code}: ${resp.message}`);
    }
  };

  const handleSelectModel = useCallback(
    (modelId: string) => {
      setSelectedModel(modelId);
      void nexusBridge.setConfig("routing.session_primary", modelId).then(() => {
        showToast(dictRef.current.toasts.modelUpdated(modelId));
      });
    },
    [showToast]
  );

  const handleChangeFontSize = useCallback((size: number) => {
    setFontSizePx(size);
    void nexusBridge.setConfig("ui.font_size", size).catch(() => {});
  }, []);

  const handleToggleInspectorTab = useCallback(
    (tab: InspectorTab) => {
      if (inspectorOpen && inspectorTab === tab) {
        setInspectorOpen(false);
      } else {
        setInspectorTab(tab);
        setInspectorOpen(true);
        if (tab === "rwi") {
          refreshRwiStatus();
        }
      }
    },
    [inspectorOpen, inspectorTab, refreshRwiStatus]
  );

  const handleOpenInspectorTab = useCallback(
    (tab: InspectorTab) => {
      setInspectorTab(tab);
      setInspectorOpen(true);
      if (tab === "rwi") {
        refreshRwiStatus();
      }
    },
    [refreshRwiStatus]
  );

  const handleEmergencyStopRwi = useCallback(() => {
    setRwiModeEnabled(false);
    void nexusBridge.rwiEmergencyStop("User clicked Emergency Stop in Nexus Desktop").then((resp) => {
      if (resp.kind === "computer_use_stopped") {
        showToast(dictRef.current.toasts.rwiStopped(resp.released_leases, resp.canceled_ops));
        refreshRwiStatus();
      }
    });
  }, [refreshRwiStatus, showToast]);

  const handleResolveApproval = async (approvalId: string, decision: ApprovalDecision) => {
    const target = pendingApprovals.find((a) => a.approval_id === approvalId);
    if (!target) return;
    const resp = await nexusBridge.resolveApproval(
      target.session_id,
      target.approval_id,
      target.expected_state_rev,
      decision
    );
    if (resp.kind === "command_applied" || resp.kind === "already_resolved_idempotent") {
      setPendingApprovals((prev) => prev.filter((a) => a.approval_id !== approvalId));
      setOpenApprovalId(null);
      if (resp.kind === "command_applied") {
        showToast(dict.toasts.approvalResolved(decision, resp.new_state_rev));
      } else {
        showToast(dict.toasts.approvalIdempotent(resp.resolved_by, resp.current_state_rev));
      }
    } else if (resp.kind === "error") {
      showToast(`${resp.code}: ${resp.message}`);
    }
  };

  const handleHunkDecision = (
    fileKey: string,
    hunkId: string,
    disposition: "accepted" | "rejected"
  ) => {
    setStagedDiffs((prev) =>
      prev.map((f) =>
        f.fileKey !== fileKey
          ? f
          : {
              ...f,
              hunks: f.hunks.map((h) => (h.hunkId === hunkId ? { ...h, disposition } : h)),
            }
      )
    );
  };

  const handleRollbackConfig = async (targetRev: number) => {
    const resp = await nexusBridge.rollbackConfig(targetRev, currentConfigRev);
    if (resp.kind === "command_applied") {
      showToast(dict.toasts.configRolledBack(targetRev));
      await refreshVaultAndEcosystem();
      const [themeResp, langResp] = await Promise.all([
        nexusBridge.getConfig("ui.theme").catch(() => null),
        nexusBridge.getConfig("ui.language").catch(() => null),
      ]);
      if (themeResp && themeResp.kind === "config_value" && typeof themeResp.value === "string") {
        if (themeResp.value === "auto" || themeResp.value === "dark" || themeResp.value === "light") {
          setThemePreference(themeResp.value);
        }
      }
      if (langResp && langResp.kind === "config_value") {
        const nextLoc = normalizeLocale(langResp.value);
        if (nextLoc) setLocaleState(nextLoc);
      }
    } else if (resp.kind === "error") {
      showToast(`${resp.code}: ${resp.message}`);
    }
  };

  const handleSealSecret = async (
    credId: string,
    providerScope: string,
    secretValue: string
  ) => {
    const resp = await nexusBridge.sealSecret(credId, providerScope, secretValue);
    if (resp.kind === "secret_sealed") {
      setSidecars((prev) => [
        resp.sidecar,
        ...prev.filter((sc) => sc.cred_id !== resp.sidecar.cred_id),
      ]);
    } else if (resp.kind === "error") {
      throw new Error(`${resp.code}: ${resp.message}`);
    }
  };

  const handleAuthenticateTouchId = async (preferDevFallback: boolean) => {
    try {
      const receipt = await nexusBridge.authenticateTouchId(
        dict.settings.securityTouchIdSub,
        preferDevFallback
      );
      setUnlockReceipt(receipt);
      showToast(dict.toasts.touchIdUnlocked(receipt.method));
    } catch (err) {
      showToast(String(err));
    }
  };

  const handleToggleL2Policy = async (field: string, enabled: boolean) => {
    if (!unlockReceipt) return;
    try {
      const next = await nexusBridge.toggleL2Policy(
        unlockReceipt.sealTicketNonce,
        field,
        enabled
      );
      setPolicyState(next);
    } catch (err) {
      showToast(String(err));
    }
  };

  const activeMessages = activeSession ? (messagesBySession[activeSession.session_id] ?? []) : [];
  const branchLabel = activeSession?.branch ? `nexus · ${activeSession.branch}` : "nexus · main";

  return (
    <div className="nx-root">
      <div ref={shellRootRef} className="nx-app-shell">
        <SidebarNav
          collapsed={sidebarCollapsed}
          dict={dict}
          locale={locale}
          themePreference={themePreference}
          transportMode={bootstrap.transportMode}
          sessions={sessions}
          activeSessionId={activeSession?.session_id ?? ""}
          onSelectSession={(sid) => setActiveSessionId(sid)}
          onCreateSession={() => void handleCreateSession()}
          onForkSession={(ses) => void handleForkSession(ses)}
          onOpenPalette={() => setPaletteOpen(true)}
          onOpenSettings={() => setSettingsOpen(true)}
          onToggleLocale={toggleLocale}
          onSelectTheme={setThemePreference}
        />

        <div className="nx-main-column">
          <TopHeaderBar
            dict={dict}
            sidebarCollapsed={sidebarCollapsed}
            sessionTitle={activeSession?.title ?? dict.topbar.untitledThread}
            branchLabel={branchLabel}
            rwiModeEnabled={rwiModeEnabled}
            rwiStatus={rwiStatus}
            pendingApprovalCount={pendingApprovals.length}
            inspectorOpen={inspectorOpen}
            inspectorTab={inspectorTab}
            diffCount={stagedDiffs.length}
            onToggleSidebar={() => setSidebarCollapsed((v) => !v)}
            onEmergencyStopRwi={handleEmergencyStopRwi}
            onOpenPendingApproval={() => {
              if (pendingApprovals.length > 0) {
                setOpenApprovalId(pendingApprovals[0].approval_id);
              }
            }}
            onToggleInspectorTab={handleToggleInspectorTab}
          />

          <div className="nx-workspace-body">
            <ConversationCanvas
              dict={dict}
              messages={activeMessages}
              selectedModel={selectedModel}
              fontSizePx={fontSizePx}
              rwiModeEnabled={rwiModeEnabled}
              rwiStatus={rwiStatus}
              composerInputRef={composerInputRef}
              onSelectModel={handleSelectModel}
              onToggleRwiMode={() => {
                setRwiModeEnabled((prev) => {
                  const next = !prev;
                  if (next) refreshRwiStatus();
                  return next;
                });
              }}
              onSubmitPrompt={handleSubmitPrompt}
            />

            <InspectorDrawer
              open={inspectorOpen}
              activeTab={inspectorTab}
              dict={dict}
              resolvedTheme={resolvedTheme}
              diffs={stagedDiffs}
              rwiStatus={rwiStatus}
              terminalRef={terminalRef}
              onSelectTab={(tab) => {
                setInspectorTab(tab);
                if (tab === "rwi") refreshRwiStatus();
              }}
              onClose={() => setInspectorOpen(false)}
              onHunkDecision={handleHunkDecision}
              onPtyStdin={(data) => void nexusBridge.writePtyStdin(1, data)}
              onRefreshRwi={refreshRwiStatus}
              onEmergencyStopRwi={handleEmergencyStopRwi}
            />
          </div>
        </div>
      </div>

      {toastMessage && (
        <div role="status" aria-live="polite" className="nx-toast">
          {toastMessage}
        </div>
      )}

      <SettingsModal
        open={settingsOpen}
        dict={dict}
        locale={locale}
        themePreference={themePreference}
        fontSizePx={fontSizePx}
        selectedModel={selectedModel}
        rwiStatus={rwiStatus}
        biometrics={bootstrap.biometrics}
        unlockReceipt={unlockReceipt}
        policyState={policyState}
        sidecars={sidecars}
        configHistory={configHistory}
        currentConfigRev={currentConfigRev}
        mcpServers={mcpServers}
        plugins={plugins}
        onClose={() => setSettingsOpen(false)}
        onSelectTheme={setThemePreference}
        onSelectLocale={setLocale}
        onChangeFontSize={handleChangeFontSize}
        onSelectModel={handleSelectModel}
        onRollbackConfig={handleRollbackConfig}
        onSealSecret={handleSealSecret}
        onRefreshRwi={refreshRwiStatus}
        onEmergencyStopRwi={handleEmergencyStopRwi}
        onAuthenticateTouchId={handleAuthenticateTouchId}
        onToggleL2Policy={handleToggleL2Policy}
      />

      <L1ApprovalModal
        dict={dict}
        request={activeModalRequest}
        onResolve={handleResolveApproval}
        onDismissModal={() => setOpenApprovalId(null)}
      />

      <CommandPalette
        open={paletteOpen}
        dict={dict}
        sessions={sessions}
        onClose={() => setPaletteOpen(false)}
        onCreateSession={() => void handleCreateSession()}
        onSelectSession={(sid) => setActiveSessionId(sid)}
        onOpenSettings={() => setSettingsOpen(true)}
        onOpenInspector={handleOpenInspectorTab}
        onToggleLocale={toggleLocale}
        onSelectTheme={setThemePreference}
      />
    </div>
  );
};
