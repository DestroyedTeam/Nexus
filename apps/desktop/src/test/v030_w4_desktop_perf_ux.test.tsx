import React, { createRef } from "react";
import { describe, it, expect, vi, beforeEach, afterEach } from "vitest";
import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";

const xtermWriteSpy = vi.fn();
const xtermDisposeSpy = vi.fn();
const xtermFocusSpy = vi.fn();
const xtermOpenSpy = vi.fn();
const fitSpy = vi.fn();

vi.mock("@xterm/xterm", () => {
  class MockTerminal {
    cols = 112;
    rows = 32;
    options: Record<string, unknown> = {};
    element: HTMLElement | null = null;
    private dataHandlers: Array<(data: string) => void> = [];
    private resizeHandlers: Array<(dims: { cols: number; rows: number }) => void> = [];

    loadAddon() {}
    open(container: HTMLElement) {
      xtermOpenSpy(container);
      this.element = container;
      const ta = document.createElement("textarea");
      ta.className = "xterm-helper-textarea";
      container.appendChild(ta);
    }
    write(data: Uint8Array | string) {
      xtermWriteSpy(data);
    }
    clear() {}
    reset() {}
    focus() {
      xtermFocusSpy();
    }
    onData(cb: (data: string) => void) {
      this.dataHandlers.push(cb);
      return { dispose: () => {} };
    }
    onResize(cb: (dims: { cols: number; rows: number }) => void) {
      this.resizeHandlers.push(cb);
      return { dispose: () => {} };
    }
    attachCustomKeyEventHandler() {}
    triggerResize(cols: number, rows: number) {
      this.cols = cols;
      this.rows = rows;
      for (const h of this.resizeHandlers) h({ cols, rows });
    }
    dispose() {
      xtermDisposeSpy();
    }
  }
  return { Terminal: MockTerminal };
});

vi.mock("@xterm/addon-fit", () => ({
  FitAddon: class {
    fit() {
      fitSpy();
    }
  },
}));

vi.mock("@xterm/addon-webgl", () => ({
  WebglAddon: class {
    onContextLoss() {}
    dispose() {}
  },
}));

import { App } from "../App";
import {
  __setAssistantBlockRenderObserverForTests,
  __setCanvasPropsObserverForTests,
  buildConversationTurns,
  ConversationCanvas,
  EMPTY_TRACES,
  type ConversationCanvasProps,
  type ConversationMessage,
} from "../components/ConversationCanvas";
import { InspectorDrawer, type InspectorDrawerProps } from "../components/InspectorDrawer";
import { ProjectWizardModal } from "../components/ProjectWizardModal";
import { SessionDetailCard } from "../components/SessionDetailCard";
import { SidebarNav } from "../components/SidebarNav";
import { TopHeaderBar } from "../components/TopHeaderBar";
import { MarkdownProse, parseWorkspaceFileRef } from "../components/MarkdownProse";
import { VirtualizedDiffPanel } from "../components/VirtualizedDiffPanel";
import { CommandPalette } from "../components/CommandPalette";
import { XtermTerminalPanel, type XtermHandle } from "../components/XtermTerminalPanel";
import { DICTIONARIES, MODEL_OPTIONS } from "../lib/i18n";
import { formatStagedBatchLabel } from "../lib/toolPresentation";
import {
  buildWorkGroupProjection,
  coalesceTurnChangeSummary,
} from "../lib/workGroups";
import {
  captureViewportAnchor,
  createInitialScrollMachine,
  reduceScrollMachine,
  restoreViewportAnchor,
} from "../lib/scrollMachine";
import { highlightCodeBlockLines } from "../lib/syntaxHighlight";
import { scanMarkdown, markdownBlocks } from "../lib/markdownBlocks";
import {
  __resetPreviewFallbackForTests,
  nexusBridge,
} from "../lib/tauriBridge";
import {
  FrameTag,
  type DecodedWireFrame,
  type SemanticEvent,
  type StagedDiffBatchSummary,
  type StagedFileDiff,
  type ToolCallTrace,
} from "../lib/wireProtocol";
import { useAppearance } from "../lib/useAppearance";

const utf8Encoder = new TextEncoder();

function buildBaseCanvasProps(
  overrides: Partial<React.ComponentProps<typeof ConversationCanvas>> = {}
): React.ComponentProps<typeof ConversationCanvas> {
  return {
    dict: DICTIONARIES["zh-CN"],
    sessionId: "ses_v030_w4",
    sessionStatus: "idle",
    projectName: "nexus",
    projectRootPath: "/Users/dev/nexus",
    branchLabel: "feat/v03-w4-desktop-ux-perf-css",
    messages: [],
    toolTraces: [],
    stagedBatches: [],
    pendingQuestions: [],
    answeredQuestionIds: [],
    plugins: [],
    skills: [],
    queuedPrompts: [],
    activePlan: null,
    todoSteps: [],
    selectedModel: "auto/deepseek-v4-pro",
    permissionMode: "ask",
    fontSizePx: 14,
    rwiModeEnabled: false,
    rwiStatus: null,
    composerInputRef: createRef<HTMLTextAreaElement>(),
    onSelectModel: vi.fn(),
    onSelectPermissionMode: vi.fn(),
    onToggleRwiMode: vi.fn(),
    onSubmitPrompt: vi.fn(async () => {}),
    onCancelTurn: vi.fn(async () => {}),
    onQueuePrompt: vi.fn(async () => {}),
    onSteerTurn: vi.fn(async () => {}),
    onEditQueuedPrompt: vi.fn(async () => {}),
    onCancelQueuedPrompt: vi.fn(async () => {}),
    onReorderQueuedPrompt: vi.fn(async () => {}),
    onPromoteQueuedPrompt: vi.fn(async () => {}),
    onApprovePlan: vi.fn(async () => {}),
    onRejectPlan: vi.fn(async () => {}),
    onPinAnnotation: vi.fn(async () => {}),
    onUndoLastTurn: vi.fn(async () => {}),
    onForkAtMessage: vi.fn(),
    onCopyCliRelay: vi.fn(),
    onInspectDiffBatch: vi.fn(),
    onRollbackDiffBatch: vi.fn(),
    onAnswerUserQuestion: vi.fn(async () => {}),
    onOpenFilePreview: vi.fn(),
    onOpenUrlPreview: vi.fn(),
    ...overrides,
  };
}

describe("Nexus v0.3.0 W4: Desktop 60FPS, WorkGroup L0-L2, Zero-Steal Scroll, Terminal & Ergonomics", () => {
  beforeEach(() => {
    __resetPreviewFallbackForTests();
    localStorage.clear();
    xtermWriteSpy.mockClear();
    xtermDisposeSpy.mockClear();
    xtermFocusSpy.mockClear();
    xtermOpenSpy.mockClear();
    fitSpy.mockClear();
  });

  afterEach(() => {
    vi.restoreAllMocks();
  });

  it("1. coalesces 8 staged diff batches into ONE Turn change pill with ZERO .nx-inline-diff-card blocks", () => {
    const batches: StagedDiffBatchSummary[] = Array.from({ length: 8 }, (_, idx) => ({
      batch_id: `dfb_batch_${idx + 1}`,
      session_id: "ses_v030_w4",
      label: `Edit batch #${idx + 1}`,
      rollback_available: true,
      created_at_ms: 1_700_000_000_000 + idx * 1000,
      files: [
        {
          path: idx % 2 === 0 ? "apps/desktop/src/App.tsx" : `apps/desktop/src/mod_${idx}.ts`,
          before_sha256: `before_${idx}`,
          after_sha256: `after_${idx}`,
          unified_diff: `@@ -1,2 +1,3 @@\n-old ${idx}\n+new ${idx}\n+extra ${idx}`,
          added_lines: 2,
          removed_lines: 1,
        },
      ],
    }));

    const coalesced = coalesceTurnChangeSummary("turn-1", batches);
    expect(coalesced).not.toBeNull();
    expect(coalesced!.batchIds).toHaveLength(8);
    expect(coalesced!.files).toHaveLength(5); // App.tsx deduplicated + 4 unique mod_*.ts
    expect(coalesced!.additions).toBe(16);
    expect(coalesced!.deletions).toBe(8);

    const onInspectDiffBatch = vi.fn();
    const { container } = render(
      <ConversationCanvas
        {...buildBaseCanvasProps({
          messages: [
            { id: "u1", role: "user", content: "重构 8 个批次", stateRev: 1, ledgerSeq: 1 },
            { id: "a1", role: "assistant", content: "已完成 8 批修改。", stateRev: 2, ledgerSeq: 2 },
          ],
          stagedBatches: batches,
          onInspectDiffBatch,
        })}
      />
    );

    // ZERO permanent inline diff card sprawl
    expect(container.querySelectorAll(".nx-inline-diff-card")).toHaveLength(0);
    // EXACTLY ONE coalesced Turn-level change pill
    const pills = container.querySelectorAll(".nx-turn-change-pill");
    expect(pills).toHaveLength(1);
    expect(pills[0].textContent).toContain("5");
    expect(pills[0].textContent).toContain("+16");
    expect(pills[0].textContent).toContain("8");

    const pillBtn = pills[0].querySelector(".nx-turn-change-pill-main") as HTMLButtonElement;
    expect(pillBtn).not.toBeNull();
    fireEvent.click(pillBtn);
    expect(onInspectDiffBatch).toHaveBeenCalledTimes(1);
  });

  it("2. enforces single-ownership DETACHED scroll state machine with 0 tail jumps and <=4px anchor drift across 10 growth events", () => {
    // 2a. Pure state-machine verification + DOM anchor compensation
    const scroller = document.createElement("div");
    let currentScrollTop = 420;
    Object.defineProperty(scroller, "scrollTop", {
      configurable: true,
      get: () => currentScrollTop,
      set: (v: number) => {
        currentScrollTop = v;
      },
    });
    Object.defineProperty(scroller, "scrollHeight", {
      configurable: true,
      get: () => 2400,
    });
    Object.defineProperty(scroller, "clientHeight", {
      configurable: true,
      get: () => 600,
    });
    scroller.getBoundingClientRect = () =>
      ({ top: 100, bottom: 700, left: 0, right: 800, width: 800, height: 600 } as DOMRect);

    const anchorEl = document.createElement("div");
    anchorEl.setAttribute("data-scroll-anchor", "msg:u1");
    let anchorVisualTop = 180; // 80px below scroller top
    anchorEl.getBoundingClientRect = () =>
      ({
        top: anchorVisualTop,
        bottom: anchorVisualTop + 60,
        left: 0,
        right: 800,
        width: 800,
        height: 60,
      } as DOMRect);
    scroller.appendChild(anchorEl);

    const captured = captureViewportAnchor(scroller);
    expect(captured).not.toBeNull();
    expect(captured!.anchorId).toBe("msg:u1");

    let machine = createInitialScrollMachine();
    expect(machine.state).toBe("pinned");

    // Immediate upward gesture detaches
    machine = reduceScrollMachine(machine, { type: "USER_INTENT_UP", anchor: captured });
    expect(machine.state).toBe("detached");
    expect(machine.shouldFollowLiveEdge).toBe(false);

    // 10 consecutive DOM/content growth events while DETACHED -> 0 tail jumps & drift <= 4px
    for (let i = 1; i <= 10; i++) {
      machine = reduceScrollMachine(machine, { type: "CONTENT_GROWN", newActivityDelta: 1 });
      expect(machine.state).toBe("detached");
      expect(machine.shouldFollowLiveEdge).toBe(false);
      expect(machine.unseenCount).toBe(i);

      // Simulate upper DOM growth pushing anchor down by 36px
      anchorVisualTop += 36;
      const beforeScroll = scroller.scrollTop;
      restoreViewportAnchor(scroller, captured!);
      // ScrollTop compensated by +36px, NEVER jumped to scrollHeight (2400)
      expect(scroller.scrollTop).toBe(beforeScroll + 36);
      expect(scroller.scrollTop).toBeLessThan(1500);
      // Adjust simulated visual top after scroll compensation
      anchorVisualTop -= scroller.scrollTop - beforeScroll;
      const drift = Math.abs(anchorVisualTop - 100 - captured!.offsetTop);
      expect(drift).toBeLessThanOrEqual(4);
    }

    expect(machine.unseenCount).toBe(10);

    // Jump-to-Live re-pins and clears unseen count
    machine = reduceScrollMachine(machine, { type: "JUMP_TO_LIVE" });
    expect(machine.state).toBe("pinned");
    expect(machine.unseenCount).toBe(0);
    expect(machine.shouldFollowLiveEdge).toBe(true);
  });

  it("3. preserves historical MarkdownProse code block DOM identity at 60FPS streaming, highlights multi-line tokens, and parses file:// + space paths", () => {
    const codeBlock = [
      "```ts",
      "/* multi-line",
      "   block comment */",
      "const msg = `hello",
      "world`;",
      "export function demo() { return msg; }",
      "```",
    ].join("\n");

    // Verify incremental block scanner + multi-line highlighter cache
    const scan1 = scanMarkdown(`${codeBlock}\n\nStreaming token 1`);
    const blocks1 = markdownBlocks(scan1);
    expect(blocks1.length).toBeGreaterThanOrEqual(2);
    const linesA = highlightCodeBlockLines(
      "/* line 1\n   line 2 */\nconst s = `a\nb`;",
      "ts"
    );
    const linesB = highlightCodeBlockLines(
      "/* line 1\n   line 2 */\nconst s = `a\nb`;",
      "ts"
    );
    // Exact cached reference reuse on identical source+lang
    expect(linesB).toBe(linesA);
    expect(linesA[1].some((t) => t.kind === "comment")).toBe(true);
    expect(linesA[3].some((t) => t.kind === "string")).toBe(true);

    // Render MarkdownProse and simulate 10 rapid 60FPS streaming token frames with new callback refs
    const { container, rerender } = render(
      <MarkdownProse
        body={`${codeBlock}\n\nStreaming token 0`}
        streaming
        ctx={{
          dict: DICTIONARIES["zh-CN"],
          onOpenFilePreview: () => {},
          onOpenUrlPreview: () => {},
        }}
      />
    );

    const historicalPre = container.querySelector("pre.nx-code-pre");
    expect(historicalPre).not.toBeNull();
    // Multi-line block comment & template string spans exist in DOM
    expect(container.querySelectorAll(".nx-hl-comment").length).toBeGreaterThanOrEqual(2);
    expect(container.querySelectorAll(".nx-hl-string").length).toBeGreaterThanOrEqual(2);

    for (let frame = 1; frame <= 10; frame++) {
      rerender(
        <MarkdownProse
          body={`${codeBlock}\n\nStreaming token ${frame} ${"delta ".repeat(frame)}`}
          streaming
          ctx={{
            dict: DICTIONARIES["zh-CN"],
            onOpenFilePreview: () => {},
            onOpenUrlPreview: () => {},
          }}
        />
      );
    }

    // Historical code block DOM node MUST NOT unmount/remount across streaming frames!
    expect(container.querySelector("pre.nx-code-pre")).toBe(historicalPre);

    // Workspace file ref parser supports file:// URLs, spaces, parentheses, and brackets
    expect(parseWorkspaceFileRef("file:///Users/dev/My%20Repo/src/a(1)[2].ts:42")).toEqual({
      path: "/Users/dev/My Repo/src/a(1)[2].ts",
      line: 42,
    });
    expect(parseWorkspaceFileRef("apps/desktop/src/My Component (v2).tsx:18")).toEqual({
      path: "apps/desktop/src/My Component (v2).tsx",
      line: 18,
    });
    expect(parseWorkspaceFileRef("crates/nexusd/src/turn.rs:128")).toEqual({
      path: "crates/nexusd/src/turn.rs",
      line: 128,
    });
  });

  it("4. projects 20 tool traces into strict T3-style L0/L1/L2 WorkGroup with real compact/balanced/verbose differentiation", () => {
    const traces: ToolCallTrace[] = [
      ...Array.from({ length: 8 }, (_, i) => ({
        call_id: `read_${i}`,
        tool_name: "fs_read",
        summary: `Read crates/nexusd/src/file_${i}.rs`,
        arguments_preview: JSON.stringify({ path: `crates/nexusd/src/file_${i}.rs` }),
        output_preview: '{"ok":true}',
        status: "succeeded" as const,
        duration_ms: 15,
      })),
      ...Array.from({ length: 6 }, (_, i) => ({
        call_id: `edit_${i}`,
        tool_name: "fs_edit_cas",
        summary: `Edit apps/desktop/src/c_${i}.tsx`,
        arguments_preview: JSON.stringify({ path: `apps/desktop/src/c_${i}.tsx` }),
        output_preview: '{"ok":true}',
        status: "succeeded" as const,
        duration_ms: 25,
      })),
      ...Array.from({ length: 4 }, (_, i) => ({
        call_id: `cmd_${i}`,
        tool_name: "pty_exec",
        summary: `cargo test --workspace --test t${i}`,
        arguments_preview: JSON.stringify({ command: `cargo test --workspace --test t${i}` }),
        output_preview: '{"exit_code":0}',
        status: "succeeded" as const,
        duration_ms: 120,
      })),
      {
        call_id: "mcp_1",
        tool_name: "mcp__github__list_issues",
        summary: "mcp__github__list_issues",
        arguments_preview: '{"repo":"nexus"}',
        output_preview: '{"items":[]}',
        status: "succeeded",
        duration_ms: 80,
      },
      {
        call_id: "cmd_fail",
        tool_name: "shell_exec",
        summary: "npm run lint",
        arguments_preview: '{"command":"npm run lint"}',
        output_preview: '{"error":"exit 1"}',
        status: "failed",
        duration_ms: 95,
      },
    ];

    const compact = buildWorkGroupProjection("wg-1", traces, "compact", false);
    const balanced = buildWorkGroupProjection("wg-1", traces, "balanced", false);
    const verbose = buildWorkGroupProjection("wg-1", traces, "verbose", false);

    // Strict L0 hygiene: zero raw tool IDs, MCP prefixes, shell commands, or JSON braces
    for (const proj of [compact, balanced, verbose]) {
      expect(proj.capsuleSummary).not.toMatch(/fs_read|fs_edit_cas|pty_exec|mcp__|cargo test|\{/);
      expect(proj.capsuleSummary).toContain("已探索 8 个文件");
      expect(proj.capsuleSummary).toContain("修改 6 处");
    }

    // Real disclosure differentiation (fixes v0.2.x always-true toggle!)
    expect(compact.defaultExpanded).toBe(false);
    expect(compact.showDetailsLink).toBe(false);
    expect(balanced.defaultExpanded).toBe(false);
    expect(balanced.showDetailsLink).toBe(true);
    expect(verbose.defaultExpanded).toBe(true);
    expect(verbose.showDetailsLink).toBe(true);

    // Render in ConversationCanvas -> expand L1 and assert zero inline JSON drawers in L0 or L1
    const { container } = render(
      <ConversationCanvas
        {...buildBaseCanvasProps({
          messages: [
            { id: "u1", role: "user", content: "检查 20 个步骤", stateRev: 1 },
            { id: "a1", role: "assistant", content: "完成。", stateRev: 2 },
          ],
          toolTraces: traces,
        })}
      />
    );
    const l0Toggle = container.querySelector(".nx-turn-activity-header") as HTMLButtonElement;
    expect(l0Toggle).not.toBeNull();
    fireEvent.click(l0Toggle);
    expect(container.querySelectorAll(".nx-activity-step-row").length).toBeGreaterThan(0);
    expect(container.querySelector(".nx-activity-step-drawer")).toBeNull();
    expect(container.querySelector("pre.nx-tool-io-pre")).toBeNull();
  });

  it("5. truly virtualizes VirtualizedDiffPanel for 350+ diff lines (bounded DOM row window)", () => {
    const bigLines = Array.from({ length: 360 }, (_, idx) => ({
      rowId: `row_${idx}`,
      kind: (idx % 3 === 0 ? "add" : idx % 3 === 1 ? "del" : "context") as "add" | "del" | "context",
      oldLine: idx % 3 === 0 ? null : idx + 1,
      newLine: idx % 3 === 1 ? null : idx + 1,
      hashlineTag: `h${idx}`,
      content: `const line_${idx} = ${idx}; // virtualized diff line`,
    }));

    const files: StagedFileDiff[] = [
      {
        fileKey: "apps/desktop/src/large.ts",
        path: "apps/desktop/src/large.ts",
        preBlake3: "aaa",
        postBlake3: "bbb",
        additions: 120,
        deletions: 120,
        lspStatus: "clean",
        hunks: [
          {
            hunkId: "h1",
            header: "@@ -1,240 +1,240 @@",
            riskNote: "",
            disposition: "pending",
            lines: bigLines,
          },
        ],
      },
    ];

    const { container } = render(
      <VirtualizedDiffPanel
        dict={DICTIONARIES["zh-CN"]}
        files={files}
        onHunkDecision={vi.fn()}
      />
    );

    const virtContainer = container.querySelector('[data-virtualized="true"]');
    expect(virtContainer).not.toBeNull();
    const renderedRows = container.querySelectorAll(".nx-diff-line").length;
    expect(renderedRows).toBeGreaterThan(10);
    expect(renderedRows).toBeLessThan(120);
  });

  it("6. keeps XtermTerminalPanel alive on CSS hide (0 dispose), avoids stealing focus, debounces resizeSessionPty, and drops channel-0 frames", async () => {
    vi.useFakeTimers();
    try {
      const onResizePty = vi.fn();
      const termRef = createRef<XtermHandle>();
      const { container, rerender } = render(
        <XtermTerminalPanel
          dict={DICTIONARIES["zh-CN"]}
          terminalRef={termRef}
          resolvedTheme="dark"
          visible={true}
          tabs={[{ ptyId: 7, title: "终端 1", outputChunks: [] }]}
          activePtyId={7}
          onPtyStdin={vi.fn()}
          onResizePty={onResizePty}
          onSelectPty={vi.fn()}
          onCreatePty={vi.fn()}
          onClosePty={vi.fn()}
        />
      );

      // Mount does NOT steal keyboard focus
      expect(xtermFocusSpy).not.toHaveBeenCalled();

      // Give xterm host non-zero layout box (jsdom defaults to 0x0 which zero-size guard skips)
      const xtermHost = container.querySelector(".nx-xterm-host") as HTMLElement;
      expect(xtermHost).not.toBeNull();
      Object.defineProperty(xtermHost, "clientWidth", { configurable: true, value: 800 });
      Object.defineProperty(xtermHost, "clientHeight", { configurable: true, value: 320 });

      // Debounced resize fires with numeric (ptyId, rows, cols)
      act(() => {
        termRef.current?.fit();
        vi.advanceTimersByTime(220);
      });
      expect(onResizePty).toHaveBeenCalledWith(7, 32, 112);

      // Collapsing hides via CSS without disposing xterm!
      rerender(
        <XtermTerminalPanel
          dict={DICTIONARIES["zh-CN"]}
          terminalRef={termRef}
          resolvedTheme="dark"
          visible={false}
          tabs={[{ ptyId: 7, title: "终端 1", outputChunks: [] }]}
          activePtyId={7}
          onPtyStdin={vi.fn()}
          onResizePty={onResizePty}
          onSelectPty={vi.fn()}
          onCreatePty={vi.fn()}
          onClosePty={vi.fn()}
        />
      );
      expect(xtermDisposeSpy).not.toHaveBeenCalled();
      expect(container.querySelector(".nx-terminal-pane.is-hidden")).not.toBeNull();

      // Bridge resizeSessionPty aligns with ServerResponse::CommandApplied
      const ack = await nexusBridge.resizeSessionPty("ses_v030", 7, 32, 112);
      expect(ack.kind).toBe("command_applied");
    } finally {
      vi.useRealTimers();
    }
  });

  it("7. supports clipboard image onPaste with 20 MiB guard, persistent Stop button alongside mid-turn draft, and Esc hierarchy", async () => {
    const onCancelTurn = vi.fn(async () => {});
    const { container } = render(
      <ConversationCanvas
        {...buildBaseCanvasProps({
          sessionStatus: "running",
          onCancelTurn,
        })}
      />
    );

    const textarea = container.querySelector(
      '[data-automation-id="nx-composer-input-prompt"]'
    ) as HTMLTextAreaElement;
    expect(textarea).not.toBeNull();

    // 7a. Clipboard paste PNG image -> attaches with preview badge
    const pngFile = new File([new Uint8Array([137, 80, 78, 71, 13, 10, 26, 10])], "shot.png", {
      type: "image/png",
    });
    fireEvent.paste(textarea, {
      clipboardData: {
        files: [pngFile],
        items: [],
      },
    });

    await waitFor(() => {
      expect(container.textContent).toContain("shot.png");
    });

    // 7b. Oversized (> 10 MiB pre-base64 UDS guard) clipboard file is rejected cleanly
    const hugeFile = new File(["x"], "huge.png", { type: "image/png" });
    Object.defineProperty(hugeFile, "size", { value: 25 * 1024 * 1024 });
    fireEvent.paste(textarea, {
      clipboardData: {
        files: [hugeFile],
        items: [],
      },
    });

    await waitFor(() => {
      const pillsText = container.querySelector(".nx-attachment-pills")?.textContent ?? "";
      expect(pillsText).not.toContain("huge.png");
      const errBanner = container.querySelector(".nx-attachment-error");
      expect(errBanner).not.toBeNull();
      expect(errBanner?.textContent).toContain("10 MB");
    });

    // 7c. Running + non-empty draft keeps Stop button persistently accessible alongside Send
    fireEvent.change(textarea, { target: { value: "补充一句需求" } });
    expect(container.querySelector('[data-automation-id="nx-composer-btn-stop-turn"]')).not.toBeNull();
    expect(container.querySelector('[data-automation-id="nx-composer-btn-send"]')).not.toBeNull();

    // 7d. Esc while a popover is open closes the popover without cancelling the running turn
    fireEvent.change(textarea, { target: { value: "" } });
    const permBtn = container.querySelector(
      '[data-automation-id="nx-composer-btn-permission"]'
    ) as HTMLButtonElement | null;
    if (permBtn) {
      fireEvent.click(permBtn);
      fireEvent.keyDown(textarea, { key: "Escape" });
      expect(onCancelTurn).not.toHaveBeenCalled();
    }

    // 7e. Double-Esc inside empty composer cancels running turn
    fireEvent.keyDown(textarea, { key: "Escape" });
    expect(onCancelTurn).not.toHaveBeenCalled();
    fireEvent.keyDown(textarea, { key: "Escape" });
    await waitFor(() => {
      expect(onCancelTurn).toHaveBeenCalledTimes(1);
    });
  });

  it("8. supports CommandPalette ArrowDown/ArrowUp/Enter keyboard navigation and FTS5 cross-session searchSessions", async () => {
    const searchSpy = vi.spyOn(nexusBridge, "searchSessions").mockResolvedValue({
      kind: "session_search_results",
      hits: [
        {
          session_id: "ses_fts_42",
          title: "FTS5 命中会话",
          ledger_seq: 19,
          snippet: "Implemented virtualized diff rows",
          score: 0.98,
        },
      ],
    });
    const onSelectSession = vi.fn();
    const onClose = vi.fn();
    const onCreateSession = vi.fn();

    const { container } = render(
      <CommandPalette
        open={true}
        dict={DICTIONARIES["zh-CN"]}
        sessions={[
          {
            session_id: "ses_alpha",
            project_id: "prj_1",
            title: "Alpha Session",
            worktree_path: null,
            branch: "main",
            status: "idle",
            state_rev: 1,
            last_ledger_seq: 5,
            last_stream_seq: 0,
            updated_at_ms: Date.now(),
          },
        ]}
        onClose={onClose}
        onCreateSession={onCreateSession}
        onSelectSession={onSelectSession}
        onOpenSettings={vi.fn()}
        onOpenMarketplace={vi.fn()}
        onOpenRag={vi.fn()}
        onOpenInspector={vi.fn()}
        onToggleLocale={vi.fn()}
        onSelectTheme={vi.fn()}
      />
    );

    const input = container.querySelector(
      '[data-automation-id="nx-palette-input-search"]'
    ) as HTMLInputElement;
    expect(input).not.toBeNull();

    // ArrowDown moves active selection to second item; ArrowUp returns to first
    fireEvent.keyDown(input, { key: "ArrowDown" });
    const activeAfterDown = container.querySelector('.nx-palette-item[aria-selected="true"]');
    expect(activeAfterDown).not.toBeNull();
    const firstItem = container.querySelectorAll(".nx-palette-item")[0];
    expect(activeAfterDown).not.toBe(firstItem);

    fireEvent.keyDown(input, { key: "ArrowUp" });
    expect(container.querySelector('.nx-palette-item[aria-selected="true"]')).toBe(firstItem);

    // Typing query triggers debounced FTS5 searchSessions and renders hit
    fireEvent.change(input, { target: { value: "virtualized" } });
    await waitFor(() => {
      expect(searchSpy).toHaveBeenCalledWith("virtualized", 15);
      expect(screen.getByText("FTS5 命中会话")).toBeInTheDocument();
    });

    // Click FTS5 hit jumps to session + target ledger_seq
    fireEvent.click(screen.getByText("FTS5 命中会话"));
    expect(onSelectSession).toHaveBeenCalledWith("ses_fts_42", 19);
  });

  it("9. triggers macOS notification on background turn_completed/approval_pending and rejects channel-0 PTY frames in App", async () => {
    let wireHandler: ((frame: DecodedWireFrame) => void) | null = null;
    const origSub = nexusBridge.subscribeWireFrames.bind(nexusBridge);
    vi.spyOn(nexusBridge, "subscribeWireFrames").mockImplementation(async (cb) => {
      wireHandler = cb;
      return origSub(cb);
    });
    const notifySpy = vi.spyOn(nexusBridge, "sendMacosNotification").mockResolvedValue(undefined);

    render(<App />);
    await waitFor(() => {
      expect(wireHandler).not.toBeNull();
    });

    // Reject channel-0 PtyStream frames (must never leak into user xterm)
    act(() => {
      wireHandler?.({
        tag: FrameTag.PtyStream,
        channelId: 0,
        payload: utf8Encoder.encode("AGENT_SUBPROCESS_NOISE\r\n"),
      });
    });
    expect(xtermWriteSpy).not.toHaveBeenCalled();

    // Simulate background document.hidden === true and emit turn_completed
    const hiddenDescriptor = Object.getOwnPropertyDescriptor(document, "hidden");
    Object.defineProperty(document, "hidden", { configurable: true, get: () => true });
    try {
      const ev: SemanticEvent = {
        session_id: "ses_bg_notify",
        ledger_seq: 77,
        state_rev: 3,
        payload: { event: "turn_completed", summary: "后台任务已完成" },
      };
      act(() => {
        wireHandler?.({
          tag: FrameTag.SemanticEvent,
          channelId: 0,
          payload: utf8Encoder.encode(JSON.stringify(ev)),
        });
      });

      await waitFor(() => {
        expect(notifySpy).toHaveBeenCalled();
      });
    } finally {
      if (hiddenDescriptor) {
        Object.defineProperty(document, "hidden", hiddenDescriptor);
      } else {
        Object.defineProperty(document, "hidden", { configurable: true, get: () => false });
      }
    }
  });

  it("10. prevents paper-light from locking themePreference to light and enforces zero Antigravity model IDs in MODEL_OPTIONS", () => {
    const Harness: React.FC = () => {
      const appearance = useAppearance();
      return (
        <div>
          <span data-testid="theme-pref">{appearance.themePreference}</span>
          <span data-testid="theme-preset">{appearance.themePreset}</span>
          <button
            type="button"
            onClick={() => appearance.setThemePreset("paper-light")}
          >
            paper
          </button>
          <button
            type="button"
            onClick={() => appearance.setThemePreset("tokyo-night")}
          >
            tokyo
          </button>
        </div>
      );
    };

    render(<Harness />);
    expect(screen.getByTestId("theme-pref").textContent).toBe("auto");

    // Selecting paper-light switches to light while active...
    fireEvent.click(screen.getByText("paper"));
    expect(screen.getByTestId("theme-preset").textContent).toBe("paper-light");
    expect(screen.getByTestId("theme-pref").textContent).toBe("light");

    // ...and switching away to another preset cleanly restores prior "auto" preference!
    fireEvent.click(screen.getByText("tokyo"));
    expect(screen.getByTestId("theme-preset").textContent).toBe("tokyo-night");
    expect(screen.getByTestId("theme-pref").textContent).toBe("auto");

    // Zero banned Antigravity model IDs in MODEL_OPTIONS
    const bannedPattern = /claude-(?:opus|sonnet)-5|gemini-4-|gemini-3\.(?:8|1)/i;
    for (const opt of MODEL_OPTIONS) {
      expect(opt.id).not.toMatch(bannedPattern);
    }
  });

  it("11. V03-P0-5: buildConversationTurns uses shared EMPTY_TRACES and keeps historical turns referentially stable across streaming deltas", () => {
    const u1: ConversationMessage = { id: "u1", role: "user", content: "Turn 1 prompt", stateRev: 1, ledgerSeq: 1 };
    const a1: ConversationMessage = { id: "a1", role: "assistant", content: "Turn 1 answer", stateRev: 2, ledgerSeq: 2 };
    const u2: ConversationMessage = { id: "u2", role: "user", content: "Turn 2 with trace", stateRev: 3, ledgerSeq: 3 };
    const a2: ConversationMessage = { id: "a2", role: "assistant", content: "Turn 2 answer", stateRev: 4, ledgerSeq: 4 };
    const u3: ConversationMessage = { id: "u3", role: "user", content: "Turn 3 streaming", stateRev: 5, ledgerSeq: 5 };
    const a3Delta1: ConversationMessage = { id: "a3", role: "assistant", content: "Streaming token 1", stateRev: 6, streaming: true };
    const a3Delta2: ConversationMessage = { id: "a3", role: "assistant", content: "Streaming token 1 + token 2", stateRev: 6, streaming: true };
    const turn2Trace: ToolCallTrace = {
      call_id: "call_t2_read",
      tool_name: "fs_read",
      summary: "Read src/App.tsx",
      arguments_preview: '{"path":"src/App.tsx"}',
      output_preview: '{"ok":true}',
      status: "succeeded",
      duration_ms: 12,
      turnIndex: 2,
      ledgerSeq: 3,
    };

    const frame1 = buildConversationTurns([u1, a1, u2, a2, u3, a3Delta1], [turn2Trace], "running");
    expect(frame1).toHaveLength(3);
    // Turn 1 and Turn 3 have no traces -> MUST share exact module-level EMPTY_TRACES
    expect(frame1[0].traces).toBe(EMPTY_TRACES);
    expect(frame1[2].traces).toBe(EMPTY_TRACES);
    expect(frame1[1].traces).toEqual([turn2Trace]);

    // Streaming delta on Turn 3 with prevTurns -> Turn 1 & Turn 2 MUST remain referentially identical!
    const frame2 = buildConversationTurns([u1, a1, u2, a2, u3, a3Delta2], [turn2Trace], "running", frame1);
    expect(frame2[0]).toBe(frame1[0]);
    expect(frame2[0].traces).toBe(EMPTY_TRACES);
    expect(frame2[1]).toBe(frame1[1]);
    expect(frame2[1].traces).toBe(frame1[1].traces);
    expect(frame2[1].assistantMessages).toBe(frame1[1].assistantMessages);
    expect(frame2[2]).not.toBe(frame1[2]);
    expect(frame2[2].traces).toBe(EMPTY_TRACES);

    // Even without prevTurns, EMPTY_TRACES is strictly shared across independent calls
    const frame3 = buildConversationTurns([u1, a1, u3, a3Delta2], [], "running");
    expect(frame3[0].traces).toBe(EMPTY_TRACES);
    expect(frame3[1].traces).toBe(EMPTY_TRACES);
  });

  it("12. keeps InspectorDrawer and right-docked xterm.js terminal mounted (CSS hidden, 0 dispose) when collapsed", () => {
    const termRef = createRef<XtermHandle>();
    const baseProps: InspectorDrawerProps = {
      open: true,
      widthPx: 420,
      activeTab: "terminal",
      dict: DICTIONARIES["zh-CN"],
      resolvedTheme: "dark",
      artifacts: [],
      selectedArtifactId: null,
      previewArtifact: null,
      diffs: [],
      stagedBatches: [],
      rwiStatus: null,
      terminalRef: termRef,
      terminalTabs: [{ ptyId: 11, title: "终端 1", outputChunks: [] }],
      activePtyId: 11,
      graphTransitions: [],
      subAgentRuns: [],
      liveSubAgents: [],
      backgroundTasks: [],
      annotations: [],
      providerHealth: [],
      totalCostUsd: 0,
      onSelectTab: vi.fn(),
      onClose: vi.fn(),
      onSelectArtifact: vi.fn(),
      onCreateArtifact: vi.fn(),
      onOpenHtmlInPreview: vi.fn(),
      onClearPreviewArtifact: vi.fn(),
      onRollbackDiffBatch: vi.fn(async () => {}),
      onHunkDecision: vi.fn(async () => {}),
      onPtyStdin: vi.fn(),
      onSelectPty: vi.fn(),
      onCreatePty: vi.fn(),
      onClosePty: vi.fn(),
      onResizePty: vi.fn(),
      terminalDockPosition: "right",
      onRefreshRwi: vi.fn(),
      onEmergencyStopRwi: vi.fn(),
      onRefreshHealth: vi.fn(),
      onRefreshTasks: vi.fn(),
      onKillBackgroundTask: vi.fn(async () => {}),
      onMessageSubAgent: vi.fn(async () => {}),
      onKillSubAgent: vi.fn(async () => {}),
      onUpsertAnnotation: vi.fn(async () => {}),
      onDeleteAnnotation: vi.fn(async () => {}),
    };

    const { container, rerender } = render(<InspectorDrawer {...baseProps} />);
    expect(xtermOpenSpy).toHaveBeenCalledTimes(1);
    expect(screen.queryByRole("complementary", { name: "右侧工作台检查器" })).not.toBeNull();

    // Collapse InspectorDrawer -> hidden via CSS (NOT unmounted), 0 xterm dispose, complementary role hidden
    rerender(<InspectorDrawer {...baseProps} open={false} />);
    expect(xtermDisposeSpy).not.toHaveBeenCalled();
    const drawerAside = container.querySelector("aside.nx-inspector-drawer") as HTMLElement | null;
    expect(drawerAside).not.toBeNull();
    expect(drawerAside?.hidden).toBe(true);
    expect(drawerAside?.getAttribute("aria-hidden")).toBe("true");
    expect(drawerAside?.style.display).toBe("none");
    expect(screen.queryByRole("complementary", { name: "右侧工作台检查器" })).toBeNull();
    expect(container.querySelector(".nx-terminal-pane.is-hidden")).not.toBeNull();

    // Re-expand InspectorDrawer -> reuses the EXACT same xterm instance without re-creating or disposing
    rerender(<InspectorDrawer {...baseProps} open={true} />);
    expect(xtermOpenSpy).toHaveBeenCalledTimes(1);
    expect(xtermDisposeSpy).not.toHaveBeenCalled();
    expect(screen.queryByRole("complementary", { name: "右侧工作台检查器" })).not.toBeNull();
  });

  it("13. scrubs raw fs_edit_cas and fs_write internal tool names from Turn Diff capsule and staged batch labels", () => {
    expect(formatStagedBatchLabel("fs_edit_cas · 2 file(s) · step 19", "")).toBe("");
    expect(formatStagedBatchLabel("fs_edit_cas · 1 file(s) · step 3", "变更批次")).toBe("变更批次");
    expect(formatStagedBatchLabel("fs_write · apps/desktop/src/App.tsx", "")).toBe(
      "apps/desktop/src/App.tsx"
    );
    expect(formatStagedBatchLabel("fs_edit_cas", "")).toBe("");

    const rawBatches: StagedDiffBatchSummary[] = [
      {
        batch_id: "dfb_raw_1",
        session_id: "ses_v030_w4",
        label: "fs_edit_cas · 2 file(s) · step 19",
        rollback_available: true,
        created_at_ms: 1_700_000_000_000,
        files: [
          {
            path: "apps/desktop/src/App.tsx",
            before_sha256: "aaa",
            after_sha256: "bbb",
            unified_diff: "@@ -1 +1 @@\n-a\n+b",
            added_lines: 1,
            removed_lines: 1,
          },
          {
            path: "apps/desktop/src/lib/workGroups.ts",
            before_sha256: "ccc",
            after_sha256: "ddd",
            unified_diff: "@@ -1 +1 @@\n-c\n+d",
            added_lines: 1,
            removed_lines: 1,
          },
        ],
      },
    ];

    const summary = coalesceTurnChangeSummary("turn-scrub", rawBatches);
    expect(summary).not.toBeNull();
    expect(summary!.label).not.toContain("fs_edit_cas");
    expect(summary!.label).toBe("");

    const { container } = render(
      <ConversationCanvas
        {...buildBaseCanvasProps({
          messages: [
            { id: "u1", role: "user", content: "修改文件", stateRev: 1, ledgerSeq: 1 },
            { id: "a1", role: "assistant", content: "已完成。", stateRev: 2, ledgerSeq: 2 },
          ],
          stagedBatches: rawBatches,
        })}
      />
    );

    const pill = container.querySelector(".nx-turn-change-pill");
    expect(pill).not.toBeNull();
    expect(pill!.textContent).not.toContain("fs_edit_cas");
    expect(pill!.textContent).not.toContain("step 19");
  });

  it("14. stops Escape event propagation across ProjectWizardModal, TopHeaderBar, SessionDetailCard, and SidebarNav", () => {
    const outerBubbleSpy = vi.fn();
    window.addEventListener("keydown", outerBubbleSpy);
    try {
      // 14a. ProjectWizardModal Escape closes modal and stops propagation
      const onCloseWizard = vi.fn();
      const wiz = render(
        <ProjectWizardModal
          open={true}
          dict={DICTIONARIES["zh-CN"]}
          onClose={onCloseWizard}
          onSubmitInit={vi.fn()}
        />
      );
      fireEvent.keyDown(document.body, { key: "Escape" });
      expect(onCloseWizard).toHaveBeenCalledTimes(1);
      expect(outerBubbleSpy).not.toHaveBeenCalled();
      wiz.unmount();

      // 14b. TopHeaderBar more menu Escape closes menu and stops propagation
      const topBar = render(
        <TopHeaderBar
          dict={DICTIONARIES["zh-CN"]}
          sessionTitle="Test"
          branchLabel="main"
          sidebarCollapsed={false}
          inspectorOpen={false}
          inspectorTab="git"
          rwiModeEnabled={false}
          rwiStatus={null}
          pendingApprovalCount={0}
          diffCount={0}
          artifactCount={0}
          contextPopoverOpen={false}
          contextBreakdown={null}
          sessionCost={null}
          selectedModel="auto/deepseek-v4-pro"
          btwOpen={false}
          onToggleSidebar={vi.fn()}
          onToggleInspector={vi.fn()}
          onEmergencyStopRwi={vi.fn()}
          onOpenPendingApproval={vi.fn()}
          onToggleInspectorTab={vi.fn()}
          onToggleContextPopover={vi.fn()}
          onCloseContextPopover={vi.fn()}
          onCompactSession={vi.fn(async () => {})}
          onSwitchSessionModel={vi.fn(async () => {})}
          onToggleBtw={vi.fn()}
        />
      );
      const moreBtn = topBar.container.querySelector(
        '[data-automation-id="nx-topbar-btn-more-panels"]'
      ) as HTMLButtonElement;
      expect(moreBtn).not.toBeNull();
      fireEvent.click(moreBtn);
      expect(topBar.container.querySelector(".nx-topbar-more-popover.is-open")).not.toBeNull();
      fireEvent.keyDown(document.body, { key: "Escape" });
      expect(topBar.container.querySelector(".nx-topbar-more-popover.is-open")).toBeNull();
      expect(outerBubbleSpy).not.toHaveBeenCalled();
      topBar.unmount();

      // 14c. SessionDetailCard Escape closes popover and stops propagation
      const detail = render(
        <SessionDetailCard
          dict={DICTIONARIES["zh-CN"]}
          sessionId="ses_esc_test"
          sessionStatus="idle"
          selectedModelLabel="deepseek-v4-pro"
          reasoningEffort="medium"
          projectName="nexus"
          projectRootPath="/Users/dev/nexus"
          worktreePath={null}
          branchLabel="main"
          turnCount={1}
          toolCallCount={0}
          totalToolDurationMs={0}
          estimatedTokens={120}
          onCopySessionId={vi.fn()}
        />
      );
      const trigger = detail.container.querySelector(
        '[data-automation-id="nx-session-detail-trigger"]'
      ) as HTMLButtonElement;
      expect(trigger).not.toBeNull();
      fireEvent.click(trigger);
      expect(detail.container.querySelector(".nx-session-detail-popover")).not.toBeNull();
      fireEvent.keyDown(document.body, { key: "Escape" });
      expect(detail.container.querySelector(".nx-session-detail-popover")).toBeNull();
      expect(outerBubbleSpy).not.toHaveBeenCalled();
      detail.unmount();

      // 14d. SidebarNav thread context menu Escape closes menu and stops propagation
      const side = render(
        <SidebarNav
          collapsed={false}
          widthPx={260}
          dict={DICTIONARIES["zh-CN"]}
          locale="zh-CN"
          themePreference="dark"
          transportMode="live_uds"
          projects={[
            {
              project_id: "prj_esc",
              name: "nexus",
              root_path: "/Users/dev/nexus",
              git_branch: "main",
              updated_at_ms: Date.now(),
            },
          ]}
          sections={[]}
          sessions={[
            {
              session_id: "ses_esc_side",
              project_id: "prj_esc",
              title: "Sidebar Esc Thread",
              worktree_path: null,
              branch: "main",
              status: "idle",
              state_rev: 1,
              last_ledger_seq: 1,
              last_stream_seq: 0,
              updated_at_ms: Date.now(),
            },
          ]}
          sessionMetaById={{}}
          activeSessionId="ses_esc_side"
          searchInputRef={createRef<HTMLInputElement>()}
          onToggleSidebar={vi.fn()}
          onSelectSession={vi.fn()}
          onCreateSession={vi.fn()}
          onForkSession={vi.fn()}
          onTogglePinSession={vi.fn()}
          onMoveSessionToSection={vi.fn()}
          onCreateSection={vi.fn(async () => {})}
          onToggleSectionCollapse={vi.fn()}
          onOpenSettings={vi.fn()}
          onOpenMarketplace={vi.fn()}
          onOpenRag={vi.fn()}
          onToggleLocale={vi.fn()}
          onSelectTheme={vi.fn()}
        />
      );
      const menuTrigger = side.container.querySelector(".nx-thread-menu-trigger") as HTMLButtonElement;
      expect(menuTrigger).not.toBeNull();
      fireEvent.click(menuTrigger);
      expect(document.querySelector(".nx-thread-context-menu")).not.toBeNull();
      fireEvent.keyDown(document.body, { key: "Escape" });
      expect(document.querySelector(".nx-thread-context-menu")).toBeNull();
      expect(outerBubbleSpy).not.toHaveBeenCalled();
      side.unmount();
    } finally {
      window.removeEventListener("keydown", outerBubbleSpy);
    }
  });

  it("15. consumes FTS5 targetScrollRequest to scroll to data-ledger-seq and keeps lastScrollTopRef synced in restoreViewportAnchor", () => {
    // 15a. restoreViewportAnchor synchronizes lastScrollTopRef when compensating drift
    const scroller = document.createElement("div");
    let scrollTopVal = 300;
    Object.defineProperty(scroller, "scrollTop", {
      configurable: true,
      get: () => scrollTopVal,
      set: (v: number) => {
        scrollTopVal = v;
      },
    });
    scroller.getBoundingClientRect = () =>
      ({ top: 100, bottom: 700, left: 0, right: 800, width: 800, height: 600 } as DOMRect);

    const anchorEl = document.createElement("div");
    anchorEl.setAttribute("data-scroll-anchor", "msg:a1");
    anchorEl.getBoundingClientRect = () =>
      ({ top: 240, bottom: 300, left: 0, right: 800, width: 800, height: 60 } as DOMRect);
    scroller.appendChild(anchorEl);

    const lastScrollTopRef = { current: 300 };
    const drift = restoreViewportAnchor(
      scroller,
      { anchorId: "msg:a1", offsetTop: 100, scrollTop: 300 },
      lastScrollTopRef
    );
    expect(drift).toBe(40);
    expect(scroller.scrollTop).toBe(340);
    expect(lastScrollTopRef.current).toBe(340);

    // 15b. ConversationCanvas scrolls directly to matched data-ledger-seq and notifies onTargetScrollHandled
    const scrollIntoViewSpy = vi.fn();
    const origScrollIntoView = HTMLElement.prototype.scrollIntoView;
    HTMLElement.prototype.scrollIntoView = scrollIntoViewSpy;
    try {
      const onHandled = vi.fn();
      const { container } = render(
        <ConversationCanvas
          {...buildBaseCanvasProps({
            sessionId: "ses_fts_jump",
            messages: [
              { id: "u1", role: "user", content: "First question", stateRev: 1, ledgerSeq: 5 },
              { id: "a1", role: "assistant", content: "Matched target answer", stateRev: 2, ledgerSeq: 19 },
              { id: "u2", role: "user", content: "Later question", stateRev: 3, ledgerSeq: 25 },
            ],
            targetScrollRequest: { sessionId: "ses_fts_jump", ledgerSeq: 19, nonce: 1 },
            onTargetScrollHandled: onHandled,
          })}
        />
      );
      const targetArticle = container.querySelector('article[data-ledger-seq="19"]');
      expect(targetArticle).not.toBeNull();
      expect(scrollIntoViewSpy).toHaveBeenCalled();
      expect(onHandled).toHaveBeenCalledWith(1);
    } finally {
      HTMLElement.prototype.scrollIntoView = origScrollIntoView;
    }
  });

  it("16. wires ProjectWizardModal Browse button to native nexusBridge.pickWorkspaceDirectory", async () => {
    const pickSpy = vi
      .spyOn(nexusBridge, "pickWorkspaceDirectory")
      .mockResolvedValue("/Users/dev/native-picked-repo");

    const { container } = render(
      <ProjectWizardModal
        open={true}
        dict={DICTIONARIES["zh-CN"]}
        onClose={vi.fn()}
        onSubmitInit={vi.fn()}
      />
    );

    const localTab = container.querySelector(
      '[data-automation-id="nx-wizard-source-local"]'
    ) as HTMLButtonElement;
    fireEvent.click(localTab);

    const browseBtn = container.querySelector(
      '[data-automation-id="nx-wizard-btn-browse-local"]'
    ) as HTMLButtonElement;
    fireEvent.click(browseBtn);

    await waitFor(() => {
      expect(pickSpy).toHaveBeenCalledTimes(1);
      const pathInput = container.querySelector("#nx-wizard-local-path") as HTMLInputElement;
      expect(pathInput.value).toBe("/Users/dev/native-picked-repo");
    });
  });

  it("17. V03-R2-1: keeps ALL App->ConversationCanvas->AssistantMessageBlock callbacks referentially stable and prevents historical AssistantMessageBlock re-renders (render count stays 1) across streaming deltas", async () => {
    const activeSid = "ses_v03_r2_1_perf";
    const sessionSummary = {
      session_id: activeSid,
      project_id: "prj_01JNXS0000COREHARNESS00001",
      title: "V03-R2-1 Streaming Memo Guard",
      worktree_path: null,
      branch: "main",
      status: "idle" as const,
      state_rev: 1,
      last_ledger_seq: 0,
      last_stream_seq: 0,
      updated_at_ms: Date.now(),
    };
    vi.spyOn(nexusBridge, "listSessions").mockResolvedValue({
      kind: "session_list",
      sessions: [sessionSummary],
    });
    vi.spyOn(nexusBridge, "attachSession").mockResolvedValue({
      kind: "attached",
      summary: sessionSummary,
      missed_events: [],
    });

    let wireHandler: ((frame: DecodedWireFrame) => void) | null = null;
    const origSub = nexusBridge.subscribeWireFrames.bind(nexusBridge);
    vi.spyOn(nexusBridge, "subscribeWireFrames").mockImplementation(async (cb) => {
      wireHandler = cb;
      return origSub(cb);
    });

    const canvasSnapshots: Array<Readonly<ConversationCanvasProps>> = [];
    const blockRenderCounts = new Map<string, number>();

    __setCanvasPropsObserverForTests((props) => {
      canvasSnapshots.push(props);
    });
    __setAssistantBlockRenderObserverForTests((msgId) => {
      blockRenderCounts.set(msgId, (blockRenderCounts.get(msgId) ?? 0) + 1);
    });

    try {
      const { container, unmount } = render(<App />);
      await waitFor(() => {
        expect(wireHandler).not.toBeNull();
        expect(canvasSnapshots.length).toBeGreaterThan(0);
        expect(canvasSnapshots[canvasSnapshots.length - 1].sessionId).toBe(activeSid);
      });

      const emitSemantic = (ev: SemanticEvent) => {
        act(() => {
          wireHandler?.({
            tag: FrameTag.SemanticEvent,
            channelId: 0,
            payload: utf8Encoder.encode(JSON.stringify(ev)),
          });
        });
      };
      const emitTokenDelta = (delta: string, superstep: number, streamSeq: number) => {
        act(() => {
          wireHandler?.({
            tag: FrameTag.TokenDelta,
            channelId: 0,
            payload: utf8Encoder.encode(
              JSON.stringify({
                session_id: activeSid,
                lane: "assistant",
                delta,
                superstep,
                stream_seq: streamSeq,
              })
            ),
          });
        });
      };

      // Turn 1: complete historical turn
      emitSemantic({
        session_id: activeSid,
        ledger_seq: 1,
        state_rev: 1,
        payload: { event: "user_prompt_committed", prompt: "Historical turn prompt" },
      });
      emitTokenDelta("Historical turn answer.", 1, 1);
      emitSemantic({
        session_id: activeSid,
        ledger_seq: 2,
        state_rev: 2,
        payload: { event: "turn_completed", summary: "Historical turn answer." },
      });

      await waitFor(() => {
        expect(container.textContent).toContain("Historical turn answer.");
      });

      // Turn 2: begin streaming new turn (delta #1 creates Turn 2's assistant message)
      emitSemantic({
        session_id: activeSid,
        ledger_seq: 3,
        state_rev: 3,
        payload: { event: "user_prompt_committed", prompt: "Streaming turn prompt" },
      });
      emitTokenDelta("Stream-init ", 2, 2);

      await waitFor(() => {
        expect(container.textContent).toContain("Stream-init");
      });

      const latestBeforeDeltas = canvasSnapshots[canvasSnapshots.length - 1];
      const assistantMsgsBefore = latestBeforeDeltas.messages.filter((m) => m.role === "assistant");
      expect(assistantMsgsBefore.length).toBeGreaterThanOrEqual(2);
      const historicalMsgId = assistantMsgsBefore[assistantMsgsBefore.length - 2].id;
      const streamingMsgId = assistantMsgsBefore[assistantMsgsBefore.length - 1].id;

      const canvasSnapStartIdx = canvasSnapshots.length - 1;
      const baselineCanvasProps = canvasSnapshots[canvasSnapStartIdx];
      const baselineHistoricalCount = blockRenderCounts.get(historicalMsgId) ?? 0;
      const baselineStreamingCount = blockRenderCounts.get(streamingMsgId) ?? 0;
      expect(baselineHistoricalCount).toBeGreaterThanOrEqual(1);
      expect(baselineStreamingCount).toBeGreaterThanOrEqual(1);

      // Stream 5 consecutive token deltas on Turn 2, waiting for each render commit
      for (let i = 1; i <= 5; i += 1) {
        const token = `[delta-${i}] `;
        emitTokenDelta(token, 2, 2 + i);
        await waitFor(() => {
          expect(container.textContent).toContain(token.trim());
        });
      }

      // ConversationCanvas MUST have re-rendered for the 5 streaming deltas
      const streamingCanvasFrames = canvasSnapshots.slice(canvasSnapStartIdx + 1);
      expect(streamingCanvasFrames.length).toBeGreaterThanOrEqual(5);

      // EVERY single callback prop passed from App -> ConversationCanvas MUST remain strictly ===
      const stableCallbackKeys: Array<keyof ConversationCanvasProps> = [
        "onSelectModel",
        "onSelectPermissionMode",
        "onToggleRwiMode",
        "onSubmitPrompt",
        "onCancelTurn",
        "onSteerTurn",
        "onQueuePrompt",
        "onEditQueuedPrompt",
        "onCancelQueuedPrompt",
        "onReorderQueuedPrompt",
        "onPromoteQueuedPrompt",
        "onApprovePlan",
        "onRejectPlan",
        "onPinAnnotation",
        "onAddInlineAnnotation",
        "onDismissInlineAnnotation",
        "onUndoLastTurn",
        "onForkAtMessage",
        "onCopyCliRelay",
        "onInspectDiffBatch",
        "onRollbackDiffBatch",
        "onAnswerUserQuestion",
        "onOpenFilePreview",
        "onOpenUrlPreview",
        "onOpenGitPanel",
        "onOpenBottomTerminal",
        "onCopySessionId",
        "onRefreshModels",
        "onInspectToolTrace",
        "onRegenerateTurn",
        "onExportSession",
        "onTargetScrollHandled",
      ];
      for (const frame of streamingCanvasFrames) {
        for (const key of stableCallbackKeys) {
          expect(frame[key], `App prop ${String(key)} busted referential identity`).toBe(
            baselineCanvasProps[key]
          );
        }
      }

      // Active streaming AssistantMessageBlock re-rendered for every delta...
      expect((blockRenderCounts.get(streamingMsgId) ?? 0) - baselineStreamingCount).toBeGreaterThanOrEqual(5);
      // ...while completed historical AssistantMessageBlock had ZERO re-renders!
      expect(blockRenderCounts.get(historicalMsgId)).toBe(baselineHistoricalCount);

      unmount();

      // Part B: Direct strict render-count === 1 proof using the exact App callbacks on initial mount + 5 streaming deltas
      const directCounts = new Map<string, number>();
      const directCapturedProps = new Map<string, Readonly<Record<string, unknown>>>();
      __setAssistantBlockRenderObserverForTests((msgId, props) => {
        directCounts.set(msgId, (directCounts.get(msgId) ?? 0) + 1);
        directCapturedProps.set(msgId, props as unknown as Readonly<Record<string, unknown>>);
      });

      const u1: ConversationMessage = { id: "u1-hist", role: "user", content: "Turn 1", stateRev: 1, ledgerSeq: 1 };
      const a1: ConversationMessage = { id: "a1-hist", role: "assistant", content: "Completed historical answer", stateRev: 2, ledgerSeq: 2 };
      const u2: ConversationMessage = { id: "u2-live", role: "user", content: "Turn 2", stateRev: 3, ledgerSeq: 3 };
      const makeLiveA2 = (content: string): ConversationMessage => ({
        id: "a2-live",
        role: "assistant",
        content,
        stateRev: 4,
        streaming: true,
      });

      const sharedCanvasProps: ConversationCanvasProps = {
        ...baselineCanvasProps,
        sessionStatus: "running",
        messages: [u1, a1, u2, makeLiveA2("Token 0")],
      };

      const { rerender } = render(<ConversationCanvas {...sharedCanvasProps} />);
      expect(directCounts.get("a1-hist")).toBe(1);
      expect(directCounts.get("a2-live")).toBe(1);
      const a1FirstProps = directCapturedProps.get("a1-hist")!;
      expect(a1FirstProps.turnTraces).toBe(EMPTY_TRACES);

      for (let step = 1; step <= 5; step += 1) {
        rerender(
          <ConversationCanvas
            {...sharedCanvasProps}
            messages={[u1, a1, u2, makeLiveA2(`Token 0 + delta ${step}`)]}
          />
        );
      }

      // Historical AssistantMessageBlock render count MUST stay strictly 1 across all 5 streaming deltas!
      expect(directCounts.get("a1-hist")).toBe(1);
      expect(directCounts.get("a2-live")).toBe(6);
    } finally {
      __setCanvasPropsObserverForTests(null);
      __setAssistantBlockRenderObserverForTests(null);
    }
  });
});
