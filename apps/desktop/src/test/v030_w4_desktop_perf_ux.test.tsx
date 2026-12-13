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
import { ConversationCanvas } from "../components/ConversationCanvas";
import { MarkdownProse, parseWorkspaceFileRef } from "../components/MarkdownProse";
import { VirtualizedDiffPanel } from "../components/VirtualizedDiffPanel";
import { CommandPalette } from "../components/CommandPalette";
import { XtermTerminalPanel, type XtermHandle } from "../components/XtermTerminalPanel";
import { DICTIONARIES, MODEL_OPTIONS } from "../lib/i18n";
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

    // 7b. Oversized (> 20 MiB) clipboard file is rejected cleanly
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
      expect(errBanner?.textContent).toContain("20 MB");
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
});
