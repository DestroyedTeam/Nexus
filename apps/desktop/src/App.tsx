import React, { useCallback, useEffect, useMemo, useRef, useState } from "react";
import {
  Command,
  GitBranch,
  Layers,
  Monitor,
  Moon,
  Package,
  Radio,
  Shield,
  ShieldAlert,
  Sun,
} from "lucide-react";
import { axProps } from "./lib/axContract";
import { createImeGuardController, useWkWebViewImeGuard } from "./lib/imeGuard";
import { nexusBridge } from "./lib/tauriBridge";
import {
  type ApprovalDecision,
  type ApprovalRequest,
  type ConfigFieldMeta,
  type DecodedWireFrame,
  FrameTag,
  type L2SecurityPolicyState,
  type SecretPresenceRecord,
  type SemanticEvent,
  type SessionSummary,
  type ShellBootstrapInfo,
  type TouchIdUnlockReceipt,
  decodeUtf8Payload,
  parseFlexibleTokenDelta,
} from "./lib/wireProtocol";
import {
  EXPLAINABLE_CONFIG_SCHEMA,
  INITIAL_MARKETPLACE_PACKAGES,
  INITIAL_STAGED_DIFFS,
  INITIAL_STATE_GRAPH_NODES,
  INITIAL_SUBAGENT_CAPSULES,
  INITIAL_WORKTREE_MAP,
  type MarketplacePackage,
  type StagedFileDiff,
} from "./data/workbenchCatalog";
import { SidebarNav } from "./components/SidebarNav";
import { StateGraphBar } from "./components/StateGraphBar";
import {
  type ConversationMessage,
  SessionStreamPane,
} from "./components/SessionStreamPane";
import { VirtualizedDiffPanel } from "./components/VirtualizedDiffPanel";
import { type XtermHandle, XtermTerminalPanel } from "./components/XtermTerminalPanel";
import { L1ApprovalModal } from "./components/L1ApprovalModal";
import { L2SecurityCenter } from "./components/L2SecurityCenter";
import { MarketplaceCenter } from "./components/MarketplaceCenter";

type ActiveSurface = "workbench" | "security" | "marketplace";
type ThemeMode = "system" | "dark" | "light";

const SURFACE_ORDER: ReadonlyArray<ActiveSurface> = ["workbench", "security", "marketplace"];
const THEME_ORDER: ReadonlyArray<ThemeMode> = ["system", "dark", "light"];

const SEED_MESSAGES: ConversationMessage[] = [
  {
    id: "msg-seed-user",
    role: "user",
    content:
      "Audit 2PC CAS rollback safety across `nexus-protocol` and wire the 9-byte binary Raw Channel + `WKWebView` CJK IME guard in `apps/desktop`.",
    stateRev: 1,
    timestampLabel: "Just now",
  },
  {
    id: "msg-seed-assistant",
    role: "assistant",
    thinking:
      "1. Checked UdsMultiplexClient biased priority select (0x01 ControlRpc > 0x04 PtyStream).\n" +
      "2. Verified WebKit Bug 165004 compositionend -> trailing keyCode 229 / <35ms Enter guard.\n" +
      "3. Validated 100% AXDOMIdentifier + AXDescription coverage for RWI zero-coordinate control.",
    content:
      "Completed **9-byte binary multiplexed UDS integration** and verified **2PC CAS staging**:\n" +
      "- `0x01 ControlRpc` priority lane prevents PTY output floods from delaying L1 approvals\n" +
      "- `Channel<InvokeResponseBody::Raw>` streams `SemanticEvent`, `TokenDelta`, and `PtyStream` directly as `ArrayBuffer` frames\n" +
      "- `screenReaderMode: true` and explicit `nx-*` `AXDOMIdentifier` + `AXDescription` bindings are live.",
    stateRev: 2,
    timestampLabel: "Live · <2ms sync",
  },
];

function readInitialThemeMode(): ThemeMode {
  try {
    if (typeof window !== "undefined" && typeof window.localStorage?.getItem === "function") {
      const saved = window.localStorage.getItem("nx-theme-mode");
      if (saved === "system" || saved === "dark" || saved === "light") {
        return saved;
      }
    }
  } catch {
    // ignore storage errors
  }
  return "system";
}

export const App: React.FC = () => {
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
      detail: "Checking LocalAuthentication...",
    },
  });

  // UIOS `WO-01` 3-Mode System Appearance Engine (`system` / `dark` / `light`)
  const [themeMode, setThemeMode] = useState<ThemeMode>(readInitialThemeMode);
  const [osPrefersLight, setOsPrefersLight] = useState<boolean>(() =>
    typeof window !== "undefined" && window.matchMedia
      ? window.matchMedia("(prefers-color-scheme: light)").matches
      : false
  );
  const resolvedTheme: "dark" | "light" =
    themeMode === "system" ? (osPrefersLight ? "light" : "dark") : themeMode;

  useEffect(() => {
    if (typeof window === "undefined" || !window.matchMedia) return;
    const mq = window.matchMedia("(prefers-color-scheme: light)");
    const onChange = (ev: MediaQueryListEvent) => setOsPrefersLight(ev.matches);
    mq.addEventListener("change", onChange);
    return () => mq.removeEventListener("change", onChange);
  }, []);

  useEffect(() => {
    document.documentElement.dataset.theme = resolvedTheme;
    document.documentElement.dataset.themeMode = themeMode;
    try {
      if (typeof window !== "undefined" && typeof window.localStorage?.setItem === "function") {
        window.localStorage.setItem("nx-theme-mode", themeMode);
      }
    } catch {
      // ignore storage errors
    }
  }, [resolvedTheme, themeMode]);

  const [activeSurface, setActiveSurface] = useState<ActiveSurface>("workbench");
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
  const [pendingApprovals, setPendingApprovals] = useState<ApprovalRequest[]>([]);
  const [pendingPkgByApprovalId, setPendingPkgByApprovalId] = useState<Record<string, string>>({});
  const [openApprovalId, setOpenApprovalId] = useState<string | null>(null);
  const [messagesBySession, setMessagesBySession] = useState<
    Record<string, ConversationMessage[]>
  >({});
  const [graphNodes] = useState(INITIAL_STATE_GRAPH_NODES);
  const [selectedGraphNode, setSelectedGraphNode] = useState<string | null>("act-cas");
  const [stagedDiffs, setStagedDiffs] = useState<StagedFileDiff[]>(INITIAL_STAGED_DIFFS);
  const [schemaFields, setSchemaFields] = useState<ConfigFieldMeta[]>(EXPLAINABLE_CONFIG_SCHEMA);
  const [packages, setPackages] = useState<MarketplacePackage[]>(INITIAL_MARKETPLACE_PACKAGES);

  // UIOS `WO-04` Resizable Split-Pane Percentages (clamped & keyboard accessible)
  const [streamSplitPct, setStreamSplitPct] = useState<number>(53);
  const [dockSplitPct, setDockSplitPct] = useState<number>(52);

  const [unlockReceipt, setUnlockReceipt] = useState<TouchIdUnlockReceipt | null>(null);
  const [secrets, setSecrets] = useState<SecretPresenceRecord[]>([]);
  const [policyState, setPolicyState] = useState<L2SecurityPolicyState>({
    vaultGeneration: 4,
    seatbeltStrictEnforced: true,
    auditTokenLineageEnforced: true,
    offlineLocalOnlyLock: false,
    denyUnverifiedMcpExec: true,
    keychainAntiRollbackGuard: true,
  });

  const [appliedStreamSeq, setAppliedStreamSeq] = useState(0);
  const [appliedLedgerSeq, setAppliedLedgerSeq] = useState(0);
  const [toastBanner, setToastBanner] = useState<string | null>(null);
  const [toastPaused, setToastPaused] = useState(false);
  const [paletteOpen, setPaletteOpen] = useState(false);
  const [paletteQuery, setPaletteQuery] = useState("");
  const [imeComposing, setImeComposing] = useState(false);

  const consoleErrorCountRef = useRef(0);
  const terminalRef = useRef<XtermHandle | null>(null);
  const composerInputRef = useRef<HTMLTextAreaElement | null>(null);
  const shellRootRef = useRef<HTMLDivElement | null>(null);
  const workbenchSplitRef = useRef<HTMLDivElement | null>(null);
  const dockSplitRef = useRef<HTMLDivElement | null>(null);
  const globalImeRef = useRef(createImeGuardController());
  const paletteIme = useWkWebViewImeGuard();

  const showToast = useCallback((msg: string) => {
    setToastBanner(msg);
  }, []);

  // Bounded auto-dismiss for transient synchronization toasts (pauses on hover/focus)
  useEffect(() => {
    if (!toastBanner || toastPaused) return;
    const timer = window.setTimeout(() => {
      setToastBanner(null);
    }, 3600);
    return () => window.clearTimeout(timer);
  }, [toastBanner, toastPaused]);

  // Auto-expire L2 Touch ID ticket on exact `expiresAtMs` boundary (Auditor 2.10 & Red-Team L1)
  useEffect(() => {
    if (!unlockReceipt) return;
    const remainingMs = unlockReceipt.expiresAtMs - Date.now();
    if (remainingMs <= 0) {
      setUnlockReceipt(null);
      return;
    }
    const timer = window.setTimeout(() => {
      setUnlockReceipt(null);
      showToast("L2 Touch ID ephemeral session expired; vault re-locked.");
    }, remainingMs);
    return () => window.clearTimeout(timer);
  }, [unlockReceipt, showToast]);

  // Refit xterm whenever switching back to Workbench (`hidden` toggled off)
  useEffect(() => {
    if (activeSurface === "workbench") {
      requestAnimationFrame(() => terminalRef.current?.fit());
    }
  }, [activeSurface]);

  // Track console.error count for zero-tolerance E2E white-box verification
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
        setPendingApprovals((prev) => {
          const existing = prev.find((a) => a.approval_id === req.approval_id);
          const merged: ApprovalRequest =
            existing && !req.diff_preview && existing.diff_preview
              ? { ...req, diff_preview: existing.diff_preview }
              : req;
          return [merged, ...prev.filter((a) => a.approval_id !== req.approval_id)];
        });
      } else if (ev.payload.event === "approval_resolved") {
        const { approval_id, decision, resolved_by } = ev.payload;
        setPendingApprovals((prev) => prev.filter((a) => a.approval_id !== approval_id));
        setOpenApprovalId((curr) => (curr === approval_id ? null : curr));

        // Security invariant (Auditor 2.3): L1 Marketplace packages ONLY install AFTER human approves!
        setPendingPkgByApprovalId((prevMap) => {
          const pkgId = prevMap[approval_id];
          if (!pkgId) return prevMap;
          const nextMap = { ...prevMap };
          delete nextMap[approval_id];
          if (decision !== "deny") {
            setPackages((pkgs) =>
              pkgs.map((p) => (p.pkgId === pkgId ? { ...p, installed: true, enabled: true } : p))
            );
          }
          return nextMap;
        });

        showToast(
          `L1 Approval ${decision} synchronized in <2ms (resolved by ${resolved_by} · rev #${ev.state_rev})`
        );
      } else if (ev.payload.event === "user_prompt_committed") {
        const promptText = ev.payload.prompt;
        setMessagesBySession((prev) => {
          const list = prev[ev.session_id] ?? SEED_MESSAGES;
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
                timestampLabel: "Committed",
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
            [ev.session_id]: list.map((m) =>
              m.streaming ? { ...m, streaming: false, timestampLabel: "Verified · <2ms" } : m
            ),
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
          const list = [...(prev[pkt.sessionId] ?? SEED_MESSAGES)];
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
              timestampLabel: `Streaming · seq #${pkt.streamSeq}`,
              streaming: true,
            });
          }
          return { ...prev, [pkt.sessionId]: list };
        });
      }
    },
    [applySemanticEvent]
  );

  // Initial daemon bootstrap + 9-byte binary channel subscription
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

      const listResp = await nexusBridge.listSessions();
      if (cancelled) return;
      if (listResp.kind === "session_list" && listResp.sessions.length > 0) {
        setSessions(listResp.sessions);
        const firstId = listResp.sessions[0].session_id;
        setActiveSessionId(firstId);

        for (const ses of listResp.sessions) {
          const attached = await nexusBridge.attachSession(ses.session_id, 0, 0);
          if (attached.kind === "attached") {
            for (const ev of attached.missed_events) {
              applySemanticEvent(ev);
            }
          }
        }
      }

      const [secList, polState] = await Promise.all([
        nexusBridge.listSecretPresence(),
        nexusBridge.getL2PolicyState(),
      ]);
      if (!cancelled) {
        setSecrets(secList);
        setPolicyState(polState);
      }

      unsubShortcuts = await nexusBridge.listenGlobalShortcuts((action) => {
        if (action === "focus_composer") {
          setOpenApprovalId((currApr) => {
            if (!currApr) {
              setActiveSurface("workbench");
              composerInputRef.current?.focus();
            }
            return currApr;
          });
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
  }, [applySemanticEvent, handleIncomingWireFrame]);

  // Window-level capture IME tracking + 0ms keyboard shortcuts (Red-Team H1, M1, M5)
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
      // Suppress shortcuts & Escape during active composition AND <35ms post-compositionend window!
      if (globalIme.shouldSuppressKeyAction(e, performance.now())) {
        return;
      }

      if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === "k") {
        e.preventDefault();
        // Do not stack Command Palette on top of an active L1 Security Gate!
        setOpenApprovalId((currApr) => {
          if (!currApr) {
            setPaletteOpen((v) => {
              if (!v) setPaletteQuery("");
              return !v;
            });
          }
          return currApr;
        });
      } else if ((e.metaKey || e.ctrlKey) && (e.key === "1" || e.key === "2" || e.key === "3")) {
        if (openApprovalId) return;
        e.preventDefault();
        if (e.key === "1") setActiveSurface("workbench");
        if (e.key === "2") setActiveSurface("security");
        if (e.key === "3") setActiveSurface("marketplace");
      } else if (e.key === "Escape") {
        // Close topmost dialog only (never double-dismiss!)
        if (paletteOpen) {
          e.preventDefault();
          setPaletteOpen(false);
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
  }, [openApprovalId, paletteOpen]);

  const activeSession = useMemo(
    () => sessions.find((s) => s.session_id === activeSessionId) ?? sessions[0] ?? null,
    [sessions, activeSessionId]
  );

  const activeModalRequest = useMemo(
    () => pendingApprovals.find((a) => a.approval_id === openApprovalId) ?? null,
    [pendingApprovals, openApprovalId]
  );

  // Sync white-box UI telemetry for `nexus-ui-auto` E2E gate (Red-Team L2 accurate interactive selector)
  useEffect(() => {
    const axCount = document.querySelectorAll(
      'button:not([hidden]), input:not([hidden]), textarea:not([hidden]), [role="treeitem"], [role="tab"], [role="switch"], [role="separator"]'
    ).length;
    void nexusBridge.reportTelemetry({
      appliedStreamSeq,
      appliedLedgerSeq,
      activeSessionId: activeSession?.session_id ?? null,
      stateRev: activeSession?.state_rev ?? 0,
      consoleErrorCount: consoleErrorCountRef.current,
      axInteractiveCount: axCount,
      pendingApprovalIds: pendingApprovals.map((a) => a.approval_id),
      activeSurface,
      imeComposing,
      xtermScreenReaderMode: true,
    });
  }, [
    appliedStreamSeq,
    appliedLedgerSeq,
    activeSession,
    pendingApprovals,
    activeSurface,
    imeComposing,
    paletteOpen,
    openApprovalId,
    themeMode,
  ]);

  const isAnyModalOpen = Boolean(activeModalRequest || paletteOpen);
  useEffect(() => {
    const el = shellRootRef.current;
    if (!el) return;
    if (isAnyModalOpen) {
      el.setAttribute("inert", "");
    } else {
      el.removeAttribute("inert");
    }
  }, [isAnyModalOpen]);

  const handleCreateSession = useCallback(async () => {
    const title = `Worktree Task #${sessions.length + 1} · CAS Verified`;
    const resp = await nexusBridge.createSession("prj_01JNXS0000COREHARNESS00001", title);
    if (resp.kind === "session_created") {
      setSessions((prev) => [resp.summary, ...prev]);
      setActiveSessionId(resp.summary.session_id);
      setActiveSurface("workbench");
      showToast(`Created session "${title}" (rev #1)`);
    }
  }, [sessions.length, showToast]);

  const handleSubmitPrompt = async (prompt: string) => {
    if (!activeSession) return;
    const resp = await nexusBridge.submitPrompt(
      activeSession.session_id,
      activeSession.state_rev,
      prompt
    );
    if (resp.kind === "command_applied") {
      setSessions((prev) =>
        prev.map((s) =>
          s.session_id === activeSession.session_id
            ? { ...s, state_rev: resp.new_state_rev, status: "running" }
            : s
        )
      );
    } else if (resp.kind === "error") {
      showToast(`CAS / RPC Notice (${resp.code}): ${resp.message}`);
    }
  };

  const upsertPendingApproval = useCallback((req: ApprovalRequest) => {
    setPendingApprovals((prev) => [req, ...prev.filter((x) => x.approval_id !== req.approval_id)]);
  }, []);

  const handleInjectDemoApproval = async () => {
    if (!activeSession) return;
    const req = await nexusBridge.injectL1Approval(
      activeSession.session_id,
      "Expand Seatbelt Write Scope for Custom MCP",
      "Agent proposes L1 directory allowlist addition; StateGraph paused awaiting VerifiedHumanSurface confirmation.",
      '--- a/policy.toml\n+++ b/policy.toml\n@@ -2,1 +2,2 @@\n allow_read = ["crates/**"]\n+allow_write = ["apps/desktop/dist/**"]'
    );
    upsertPendingApproval(req);
    setOpenApprovalId(req.approval_id);
  };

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
      setPendingPkgByApprovalId((prevMap) => {
        const pkgId = prevMap[approvalId];
        if (!pkgId) return prevMap;
        const nextMap = { ...prevMap };
        delete nextMap[approvalId];
        if (decision !== "deny") {
          setPackages((pkgs) =>
            pkgs.map((p) => (p.pkgId === pkgId ? { ...p, installed: true, enabled: true } : p))
          );
        }
        return nextMap;
      });
      if (resp.kind === "command_applied") {
        showToast(`Resolved L1 approval (${decision}) -> state_rev #${resp.new_state_rev}`);
      } else {
        showToast(
          `Already resolved idempotently by ${resp.resolved_by} (rev #${resp.current_state_rev})`
        );
      }
    } else if (resp.kind === "error") {
      showToast(`Approval error (${resp.code}): ${resp.message}`);
    }
  };

  const handleSimulateCliRace = async (approvalId: string) => {
    const target = pendingApprovals.find((a) => a.approval_id === approvalId);
    if (!target) return;
    await nexusBridge.simulatePeerCliResolve(
      target.session_id,
      target.approval_id,
      target.expected_state_rev,
      "approve_once"
    );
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
    showToast(`Marked hunk ${hunkId} as ${disposition} in 2PC staging buffer`);
  };

  const handleAuthenticateTouchId = async (preferDevFallback: boolean) => {
    try {
      const receipt = await nexusBridge.authenticateTouchId(
        "Unlock Nexus L2 Security Center & Resign VMK_L2_Seal",
        preferDevFallback
      );
      setUnlockReceipt(receipt);
      showToast(`L2 Security Center unlocked (${receipt.method})`);
    } catch (err) {
      showToast(String(err));
    }
  };

  const handleSealSecret = async (
    credId: string,
    providerLabel: string,
    envKey: string,
    plaintext: string
  ): Promise<SecretPresenceRecord> => {
    if (!unlockReceipt) throw new Error("Touch ID unlock required");
    const updated = await nexusBridge.sealWriteOnlySecret(
      unlockReceipt.sealTicketNonce,
      credId,
      providerLabel,
      envKey,
      plaintext
    );
    setSecrets((prev) => prev.map((s) => (s.credId === credId ? updated : s)));
    setPolicyState((prev) => ({ ...prev, vaultGeneration: updated.vaultGeneration }));
    return updated;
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
      showToast(`Updated L2 guardrail "${field}" -> ${enabled} (Gen #${next.vaultGeneration})`);
    } catch (err) {
      showToast(String(err));
    }
  };

  const handleRollbackL0Field = (pathKey: string) => {
    setSchemaFields((prev) =>
      prev.map((f) =>
        f.path.join(".") === pathKey && f.previousValueDisplay
          ? {
              ...f,
              currentValueDisplay: f.previousValueDisplay,
              previousValueDisplay: f.currentValueDisplay,
            }
          : f
      )
    );
    showToast(`Instant L0 rollback applied for ${pathKey}`);
  };

  // Security invariant (Auditor 2.3): L1 packages strictly await human approval before installing!
  const handleInstallPackage = (pkg: MarketplacePackage) => {
    if (pkg.riskTier === "l1_sensitive") {
      if (!activeSession) {
        showToast("Select an active session before proposing an L1 external MCP mount.");
        return;
      }
      void nexusBridge
        .injectL1Approval(
          activeSession.session_id,
          `Install & Mount ${pkg.name} v${pkg.version}`,
          `Static Audit: network=${
            pkg.permissions.networkHosts.join(",") || "none"
          }, secrets=${pkg.permissions.vaultSecrets.join(",") || "none"}`,
          `--- a/marketplace.lock\n+++ b/marketplace.lock\n@@ -1 +1,2 @@\n-enable_package = "none"\n+enable_package = "${pkg.name}@${pkg.version}"\n+seatbelt = "${pkg.permissions.seatbeltProfile}"`
        )
        .then((req) => {
          setPendingPkgByApprovalId((prev) => ({ ...prev, [req.approval_id]: pkg.pkgId }));
          upsertPendingApproval(req);
          setOpenApprovalId(req.approval_id);
        });
      return;
    }

    setPackages((prev) =>
      prev.map((p) => (p.pkgId === pkg.pkgId ? { ...p, installed: true, enabled: true } : p))
    );
    showToast(`Installed L0 read-only skill ${pkg.name} v${pkg.version}`);
  };

  // Pointer-captured 1:1 dragging for vertical Stream/Dock splitter (`WO-04`)
  const handleMainSplitterPointerDown = (e: React.PointerEvent<HTMLDivElement>) => {
    const host = workbenchSplitRef.current;
    if (!host) return;
    e.currentTarget.setPointerCapture(e.pointerId);
    const onMove = (ev: PointerEvent) => {
      const rect = host.getBoundingClientRect();
      if (rect.width <= 0) return;
      const pct = ((ev.clientX - rect.left) / rect.width) * 100;
      setStreamSplitPct(Math.round(Math.min(68, Math.max(34, pct))));
    };
    const onUp = () => {
      window.removeEventListener("pointermove", onMove);
      window.removeEventListener("pointerup", onUp);
      terminalRef.current?.fit();
    };
    window.addEventListener("pointermove", onMove);
    window.addEventListener("pointerup", onUp);
  };

  // Pointer-captured 1:1 dragging for horizontal Diff/PTY splitter (`WO-04`)
  const handleDockSplitterPointerDown = (e: React.PointerEvent<HTMLDivElement>) => {
    const host = dockSplitRef.current;
    if (!host) return;
    e.currentTarget.setPointerCapture(e.pointerId);
    const onMove = (ev: PointerEvent) => {
      const rect = host.getBoundingClientRect();
      if (rect.height <= 0) return;
      const pct = ((ev.clientY - rect.top) / rect.height) * 100;
      setDockSplitPct(Math.round(Math.min(72, Math.max(28, pct))));
    };
    const onUp = () => {
      window.removeEventListener("pointermove", onMove);
      window.removeEventListener("pointerup", onUp);
      terminalRef.current?.fit();
    };
    window.addEventListener("pointermove", onMove);
    window.addEventListener("pointerup", onUp);
  };

  const paletteActions = useMemo(() => {
    const base = [
      {
        id: "nx-palette-btn-go-workbench" as const,
        label: "Go to Workbench (Stream + Diff + PTY)",
        shortcut: "⌘1",
        run: () => setActiveSurface("workbench"),
      },
      {
        id: "nx-palette-btn-go-security" as const,
        label: "Go to Touch ID L2 Security Vault",
        shortcut: "⌘2",
        run: () => setActiveSurface("security"),
      },
      {
        id: "nx-palette-btn-go-marketplace" as const,
        label: "Go to MCP & Plugin Marketplace",
        shortcut: "⌘3",
        run: () => setActiveSurface("marketplace"),
      },
      {
        id: "nx-palette-btn-create-session" as const,
        label: "Create New Worktree Session",
        shortcut: "New",
        run: () => void handleCreateSession(),
      },
      {
        id: "nx-palette-btn-theme-light" as const,
        label: "Switch Appearance to Light Mode",
        shortcut: "Light",
        run: () => setThemeMode("light"),
      },
      {
        id: "nx-palette-btn-theme-dark" as const,
        label: "Switch Appearance to Dark Mode",
        shortcut: "Dark",
        run: () => setThemeMode("dark"),
      },
    ];
    const q = paletteQuery.trim().toLowerCase();
    if (!q) return base;
    return base.filter(
      (item) =>
        item.label.toLowerCase().includes(q) || item.shortcut.toLowerCase().includes(q)
    );
  }, [paletteQuery, handleCreateSession]);

  const currentMessages =
    (activeSession && messagesBySession[activeSession.session_id]) ?? SEED_MESSAGES;
  const wtInfo =
    (activeSession && INITIAL_WORKTREE_MAP[activeSession.title]) ?? {
      branch: activeSession?.branch ?? "feat/nexus-desktop",
      worktreePath: "~/.t3/worktrees/nexus/feat-nexus-desktop",
      prNumber: 48,
      prChecks: "passing" as const,
    };
  const sessionApprovals = pendingApprovals.filter(
    (a) => a.session_id === activeSession?.session_id
  );
  const awaitingL1PkgIds = Object.values(pendingPkgByApprovalId);

  const handleSurfaceTabKeyDown = (e: React.KeyboardEvent<HTMLButtonElement>, idx: number) => {
    if (e.key !== "ArrowRight" && e.key !== "ArrowLeft") return;
    e.preventDefault();
    const nextIdx =
      e.key === "ArrowRight"
        ? (idx + 1) % SURFACE_ORDER.length
        : (idx - 1 + SURFACE_ORDER.length) % SURFACE_ORDER.length;
    setActiveSurface(SURFACE_ORDER[nextIdx]);
    const btn = e.currentTarget.parentElement?.children.item(nextIdx) as HTMLElement | null;
    btn?.focus();
  };

  const handleThemeTabKeyDown = (e: React.KeyboardEvent<HTMLButtonElement>, idx: number) => {
    if (e.key !== "ArrowRight" && e.key !== "ArrowLeft") return;
    e.preventDefault();
    const nextIdx =
      e.key === "ArrowRight"
        ? (idx + 1) % THEME_ORDER.length
        : (idx - 1 + THEME_ORDER.length) % THEME_ORDER.length;
    setThemeMode(THEME_ORDER[nextIdx]);
    const btn = e.currentTarget.parentElement?.children.item(nextIdx) as HTMLElement | null;
    btn?.focus();
  };

  return (
    <div className="nx-window-frame">
      <div className="nx-grain-overlay" aria-hidden="true" />

      <div ref={shellRootRef} className="nx-app-shell">
        <SidebarNav
          sessions={sessions}
          activeSessionId={activeSession?.session_id ?? ""}
          pendingApprovals={pendingApprovals}
          transportMode={bootstrap.transportMode}
          appliedStreamSeq={appliedStreamSeq}
          onSelectSession={(sid) => {
            setActiveSessionId(sid);
            setActiveSurface("workbench");
          }}
          onCreateSession={() => void handleCreateSession()}
          onOpenApprovalModal={(aid) => setOpenApprovalId(aid)}
        />

        <div className="nx-workspace-column">
          {/* Native macOS Overlay Header + Surface Tabs + 3-Mode Appearance Engine (`WO-01`) */}
          <header
            className="nx-topbar"
            data-tauri-drag-region
            {...axProps("nx-header-region-topbar", "Nexus macOS Workbench Header")}
          >
            <div className="nx-topbar-left" data-tauri-drag-region>
              {bootstrap.e2eModeActive && (
                <span
                  role="status"
                  className="nx-e2e-banner-pill nx-drag-passthrough"
                  {...axProps(
                    "nx-header-status-e2e-instance",
                    "E2E Verification Instance Active"
                  )}
                >
                  E2E VERIFIED
                </span>
              )}
              <h1 className="nx-active-session-heading nx-drag-passthrough">
                {activeSession?.title ?? "Nexus macOS Workbench"}
              </h1>
              <span className="nx-worktree-pill nx-drag-passthrough">
                <GitBranch size={11} aria-hidden="true" focusable="false" />
                <span className="nx-worktree-branch-text">{wtInfo.branch}</span>
              </span>
            </div>

            <div
              role="tablist"
              className="nx-surface-tablist"
              {...axProps("nx-header-tablist-surfaces", "Primary Workbench Surfaces")}
            >
              <button
                type="button"
                role="tab"
                aria-selected={activeSurface === "workbench"}
                tabIndex={activeSurface === "workbench" ? 0 : -1}
                aria-controls="nx-workbench-panel-main"
                className={`nx-surface-tab ${activeSurface === "workbench" ? "is-selected" : ""}`}
                onClick={() => setActiveSurface("workbench")}
                onKeyDown={(e) => handleSurfaceTabKeyDown(e, 0)}
                {...axProps("nx-header-tab-workbench", "Workbench Session, Diff and Terminal")}
              >
                <Layers size={13} aria-hidden="true" focusable="false" />
                <span>Workbench</span>
              </button>

              <button
                type="button"
                role="tab"
                aria-selected={activeSurface === "security"}
                tabIndex={activeSurface === "security" ? 0 : -1}
                aria-controls="nx-security-panel-root"
                className={`nx-surface-tab ${activeSurface === "security" ? "is-selected" : ""}`}
                onClick={() => setActiveSurface("security")}
                onKeyDown={(e) => handleSurfaceTabKeyDown(e, 1)}
                {...axProps("nx-header-tab-security", "Touch ID L2 Security Vault")}
              >
                <Shield size={13} aria-hidden="true" focusable="false" />
                <span>L2 Security</span>
              </button>

              <button
                type="button"
                role="tab"
                aria-selected={activeSurface === "marketplace"}
                tabIndex={activeSurface === "marketplace" ? 0 : -1}
                aria-controls="nx-market-panel-root"
                className={`nx-surface-tab ${
                  activeSurface === "marketplace" ? "is-selected" : ""
                }`}
                onClick={() => setActiveSurface("marketplace")}
                onKeyDown={(e) => handleSurfaceTabKeyDown(e, 2)}
                {...axProps("nx-header-tab-marketplace", "MCP and Plugin Marketplace")}
              >
                <Package size={13} aria-hidden="true" focusable="false" />
                <span>Marketplace</span>
              </button>
            </div>

            <div className="nx-topbar-right">
              {pendingApprovals.length > 0 && (
                <button
                  type="button"
                  className="nx-l1-top-pill"
                  onClick={() => setOpenApprovalId(pendingApprovals[0].approval_id)}
                  {...axProps(
                    "nx-header-btn-pending-l1",
                    `Topbar Alert: Open ${pendingApprovals.length} L1 Approval Card`
                  )}
                >
                  <ShieldAlert size={13} aria-hidden="true" focusable="false" />
                  <span>{pendingApprovals.length} L1 Gate</span>
                </button>
              )}

              {/* 3-Mode System / Dark / Light Segmented Switcher (`WO-01`) */}
              <div
                role="tablist"
                className="nx-theme-tablist"
                {...axProps("nx-header-tablist-theme", "Workspace Appearance Mode")}
              >
                <button
                  type="button"
                  role="tab"
                  aria-selected={themeMode === "system"}
                  tabIndex={themeMode === "system" ? 0 : -1}
                  className={`nx-theme-tab ${themeMode === "system" ? "is-selected" : ""}`}
                  onClick={() => setThemeMode("system")}
                  onKeyDown={(e) => handleThemeTabKeyDown(e, 0)}
                  {...axProps("nx-header-tab-theme-system", "Follow macOS System Appearance")}
                >
                  <Monitor size={12} aria-hidden="true" focusable="false" />
                  <span>Sys</span>
                </button>
                <button
                  type="button"
                  role="tab"
                  aria-selected={themeMode === "dark"}
                  tabIndex={themeMode === "dark" ? 0 : -1}
                  className={`nx-theme-tab ${themeMode === "dark" ? "is-selected" : ""}`}
                  onClick={() => setThemeMode("dark")}
                  onKeyDown={(e) => handleThemeTabKeyDown(e, 1)}
                  {...axProps("nx-header-tab-theme-dark", "Use Precision Obsidian Dark Appearance")}
                >
                  <Moon size={12} aria-hidden="true" focusable="false" />
                  <span>Dark</span>
                </button>
                <button
                  type="button"
                  role="tab"
                  aria-selected={themeMode === "light"}
                  tabIndex={themeMode === "light" ? 0 : -1}
                  className={`nx-theme-tab ${themeMode === "light" ? "is-selected" : ""}`}
                  onClick={() => setThemeMode("light")}
                  onKeyDown={(e) => handleThemeTabKeyDown(e, 2)}
                  {...axProps("nx-header-tab-theme-light", "Use Crisp Daylight Appearance")}
                >
                  <Sun size={12} aria-hidden="true" focusable="false" />
                  <span>Light</span>
                </button>
              </div>

              <button
                type="button"
                className="nx-ghost-btn"
                onClick={() => {
                  setPaletteQuery("");
                  setPaletteOpen(true);
                }}
                {...axProps("nx-header-btn-command-palette", "Open Quick Command Palette (Cmd+K)")}
              >
                <Command size={12} aria-hidden="true" focusable="false" />
                <span>⌘K</span>
              </button>

              <span className="nx-live-sync-pill">
                <Radio size={11} aria-hidden="true" focusable="false" />
                9B · rev #{activeSession?.state_rev ?? 1}
              </span>
            </div>
          </header>

          {toastBanner && (
            <div
              role="status"
              aria-live="polite"
              className="nx-global-toast"
              onMouseEnter={() => setToastPaused(true)}
              onMouseLeave={() => setToastPaused(false)}
              onFocus={() => setToastPaused(true)}
              onBlur={() => setToastPaused(false)}
              {...axProps("nx-header-status-toast", "System Synchronization Notice")}
            >
              <span>{toastBanner}</span>
              <button
                type="button"
                className="nx-ghost-btn"
                onClick={() => setToastBanner(null)}
                {...axProps("nx-header-btn-dismiss-toast", "Dismiss Synchronization Notice")}
              >
                Dismiss
              </button>
            </div>
          )}

          {/* Keep all 3 primary tabpanels mounted with `hidden` so xterm never loses PTY scrollback
              and `aria-controls` IDREFs never dangle! */}
          <main
            hidden={activeSurface !== "workbench"}
            id="nx-workbench-panel-main"
            data-automation-id="nx-workbench-panel-main"
            aria-label="Main Workbench Split View"
            aria-labelledby="nx-header-tab-workbench"
            role="tabpanel"
            tabIndex={0}
            className="nx-workbench-main"
          >
            <StateGraphBar
              nodes={graphNodes}
              selectedNodeKey={selectedGraphNode}
              onSelectNode={setSelectedGraphNode}
              onForkCheckpoint={(step) =>
                showToast(
                  `Forked Time-Travel branch from Superstep S${step} with CoW Arc<im::Vector> state`
                )
              }
            />

            <div
              ref={workbenchSplitRef}
              className="nx-workbench-split"
              style={
                {
                  "--nx-stream-split-pct": `${streamSplitPct}%`,
                } as React.CSSProperties
              }
            >
              <SessionStreamPane
                sessionId={activeSession?.session_id ?? "ses_default"}
                sessionTitle={activeSession?.title ?? "Session"}
                stateRev={activeSession?.state_rev ?? 1}
                messages={currentMessages}
                subagentCapsules={INITIAL_SUBAGENT_CAPSULES}
                pendingSessionApprovals={sessionApprovals}
                composerInputRef={composerInputRef}
                onSubmitPrompt={handleSubmitPrompt}
                onOpenApproval={(aid) => setOpenApprovalId(aid)}
                onInjectDemoApproval={() => void handleInjectDemoApproval()}
                onImeComposeChange={setImeComposing}
              />

              <div
                role="separator"
                aria-orientation="vertical"
                tabIndex={0}
                aria-valuenow={streamSplitPct}
                aria-valuemin={34}
                aria-valuemax={68}
                className="nx-splitter nx-splitter-vertical"
                onPointerDown={handleMainSplitterPointerDown}
                onKeyDown={(e) => {
                  if (e.key === "ArrowLeft") {
                    e.preventDefault();
                    setStreamSplitPct((p) => Math.max(34, p - 3));
                  } else if (e.key === "ArrowRight") {
                    e.preventDefault();
                    setStreamSplitPct((p) => Math.min(68, p + 3));
                  }
                }}
                {...axProps(
                  "nx-workbench-sep-main-split",
                  "Resize Conversation Stream and Engineering Dock"
                )}
              />

              <div
                ref={dockSplitRef}
                role="region"
                className="nx-engineering-dock"
                style={
                  {
                    "--nx-dock-split-pct": `${dockSplitPct}%`,
                  } as React.CSSProperties
                }
                {...axProps(
                  "nx-workbench-region-dock",
                  "Code Diff Review and Embedded PTY Dual Engineering Dock"
                )}
              >
                <VirtualizedDiffPanel
                  files={stagedDiffs}
                  prNumber={wtInfo.prNumber}
                  prChecks={wtInfo.prChecks}
                  onHunkDecision={handleHunkDecision}
                />

                <div
                  role="separator"
                  aria-orientation="horizontal"
                  tabIndex={0}
                  aria-valuenow={dockSplitPct}
                  aria-valuemin={28}
                  aria-valuemax={72}
                  className="nx-splitter nx-splitter-horizontal"
                  onPointerDown={handleDockSplitterPointerDown}
                  onKeyDown={(e) => {
                    if (e.key === "ArrowUp") {
                      e.preventDefault();
                      setDockSplitPct((p) => Math.max(28, p - 4));
                    } else if (e.key === "ArrowDown") {
                      e.preventDefault();
                      setDockSplitPct((p) => Math.min(72, p + 4));
                    }
                  }}
                  {...axProps(
                    "nx-workbench-sep-dock-split",
                    "Resize Diff Viewer and Shared PTY Terminal"
                  )}
                />

                <XtermTerminalPanel
                  terminalRef={terminalRef}
                  resolvedTheme={resolvedTheme}
                  onPtyStdin={(data) => void nexusBridge.writePtyStdin(1, data)}
                />
              </div>
            </div>
          </main>

          <L2SecurityCenter
            hidden={activeSurface !== "security"}
            biometrics={bootstrap.biometrics}
            unlockReceipt={unlockReceipt}
            secrets={secrets}
            policyState={policyState}
            schemaFields={schemaFields}
            onAuthenticateTouchId={handleAuthenticateTouchId}
            onSealWriteOnlySecret={handleSealSecret}
            onToggleL2Policy={handleToggleL2Policy}
            onRollbackL0Field={handleRollbackL0Field}
            onTriggerL1Escalation={(field) => {
              if (!activeSession) return;
              void nexusBridge
                .injectL1Approval(
                  activeSession.session_id,
                  `Mutate L1 Config: ${field.path.join(".")}`,
                  field.description_zh,
                  `--- a/config\n+++ b/config\n@@ -1 +1 @@\n-${field.path.join(".")} = ${field.currentValueDisplay}\n+${field.path.join(".")} = "enabled_verified"`
                )
                .then((req) => {
                  upsertPendingApproval(req);
                  setOpenApprovalId(req.approval_id);
                });
            }}
          />

          <MarketplaceCenter
            hidden={activeSurface !== "marketplace"}
            packages={packages}
            awaitingL1PkgIds={awaitingL1PkgIds}
            onInstallPackage={handleInstallPackage}
            onTogglePackageEnabled={(pkgId, enabled) => {
              setPackages((prev) =>
                prev.map((p) => (p.pkgId === pkgId ? { ...p, enabled } : p))
              );
              showToast(`Package ${pkgId} ${enabled ? "enabled" : "disabled"}`);
            }}
            onRollbackPackage={(pkgId) => {
              setPackages((prev) =>
                prev.map((p) =>
                  p.pkgId === pkgId ? { ...p, version: p.previousVersion } : p
                )
              );
              showToast(`Rolled back ${pkgId} to previous verified lockfile version`);
            }}
          />
        </div>
      </div>

      <L1ApprovalModal
        request={activeModalRequest}
        occludedByPalette={paletteOpen}
        onResolve={handleResolveApproval}
        onSimulateCliRace={handleSimulateCliRace}
        onDismissModal={() => setOpenApprovalId(null)}
      />

      {/* Instant 0ms Command Palette Dialog with real filtering & Enter execution */}
      {paletteOpen && (
        <div className="nx-modal-scrim is-instant">
          <dialog
            open
            role="dialog"
            aria-modal="true"
            className="nx-palette-dialog"
            {...axProps("nx-palette-dialog-root", "Quick Command Palette")}
          >
            <input
              type="search"
              autoFocus
              className="nx-palette-input"
              placeholder="Jump to surface, theme, or create worktree session..."
              value={paletteQuery}
              autoCorrect="off"
              autoCapitalize="off"
              autoComplete="off"
              spellCheck={false}
              onCompositionStart={paletteIme.onCompositionStart}
              onCompositionUpdate={paletteIme.onCompositionUpdate}
              onCompositionEnd={paletteIme.onCompositionEnd}
              onChange={(e) => setPaletteQuery(e.target.value)}
              onKeyDown={(e) => {
                if (paletteIme.shouldSuppressKeyDown(e)) return;
                if (e.key === "Escape") {
                  e.preventDefault();
                  e.stopPropagation();
                  setPaletteOpen(false);
                } else if (e.key === "Enter" && paletteActions.length > 0) {
                  e.preventDefault();
                  paletteActions[0].run();
                  setPaletteOpen(false);
                }
              }}
              {...axProps("nx-palette-input-query", "Command Palette Search Input")}
            />
            <div
              role="group"
              className="nx-palette-actions"
              {...axProps("nx-palette-group-actions", "Command Palette Actions")}
            >
              {paletteActions.map((act) => (
                <button
                  key={act.id}
                  type="button"
                  className="nx-palette-item-btn"
                  onClick={() => {
                    act.run();
                    setPaletteOpen(false);
                  }}
                  {...axProps(act.id, act.label)}
                >
                  <span>{act.label}</span>
                  <kbd aria-hidden="true">{act.shortcut}</kbd>
                </button>
              ))}
            </div>
          </dialog>
        </div>
      )}
    </div>
  );
};
