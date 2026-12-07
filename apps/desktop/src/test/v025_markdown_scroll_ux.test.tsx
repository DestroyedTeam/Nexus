import { createRef } from "react";
import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { act, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  ConversationCanvas,
  type ConversationCanvasProps,
} from "../components/ConversationCanvas";
import { closeUnclosedCodeFences, MarkdownProse } from "../components/MarkdownProse";
import { DICTIONARIES } from "../lib/i18n";
import { nexusBridge } from "../lib/tauriBridge";

function buildCanvasProps(overrides: Partial<ConversationCanvasProps> = {}): ConversationCanvasProps {
  return {
    dict: DICTIONARIES["zh-CN"],
    sessionId: "ses_track_b_ux",
    sessionStatus: "idle",
    projectName: "nexus",
    projectRootPath: "/Users/dev/nexus",
    branchLabel: "main",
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
    selectedModel: "group/chatgpt-auto",
    permissionMode: "ask",
    fontSizePx: 14,
    rwiModeEnabled: false,
    rwiStatus: null,
    composerInputRef: createRef<HTMLTextAreaElement>(),
    onSelectModel: () => {},
    onSelectPermissionMode: () => {},
    onToggleRwiMode: () => {},
    onSubmitPrompt: async () => {},
    onCancelTurn: async () => {},
    onSteerTurn: async () => {},
    onQueuePrompt: async () => {},
    onEditQueuedPrompt: async () => {},
    onCancelQueuedPrompt: async () => {},
    onReorderQueuedPrompt: async () => {},
    onPromoteQueuedPrompt: async () => {},
    onApprovePlan: async () => {},
    onRejectPlan: async () => {},
    onPinAnnotation: async () => {},
    onUndoLastTurn: async () => {},
    onForkAtMessage: () => {},
    onSaveMessageAsArtifact: () => {},
    onCopyCliRelay: () => {},
    onInspectDiffBatch: () => {},
    onRollbackDiffBatch: async () => {},
    onAnswerUserQuestion: async () => {},
    ...overrides,
  };
}

interface MockScrollMetrics {
  scrollHeight: number;
  clientHeight: number;
  scrollTop: number;
}

function attachMockScrollMetrics(el: HTMLElement, initial: MockScrollMetrics): MockScrollMetrics {
  const state = { ...initial };
  Object.defineProperty(el, "scrollHeight", {
    configurable: true,
    get: () => state.scrollHeight,
  });
  Object.defineProperty(el, "clientHeight", {
    configurable: true,
    get: () => state.clientHeight,
  });
  Object.defineProperty(el, "scrollTop", {
    configurable: true,
    get: () => state.scrollTop,
    set: (val: number) => {
      const maxTop = Math.max(0, state.scrollHeight - state.clientHeight);
      state.scrollTop = Math.max(0, Math.min(val, maxTop));
    },
  });
  return state;
}

describe("Track B: Flagship MarkdownProse, Smart Auto-Follow, Calm Streaming & CSS Fixes", () => {
  const OriginalResizeObserver = globalThis.ResizeObserver;
  let resizeCallbacks: Array<{
    callback: ResizeObserverCallback;
    targets: Element[];
  }> = [];

  beforeEach(() => {
    vi.spyOn(nexusBridge, "listModelCapabilities").mockResolvedValue([]);
    vi.spyOn(nexusBridge, "listenSemanticEvents").mockResolvedValue(() => {});
    resizeCallbacks = [];

    class MockResizeObserver implements ResizeObserver {
      private entry: { callback: ResizeObserverCallback; targets: Element[] };
      constructor(callback: ResizeObserverCallback) {
        this.entry = { callback, targets: [] };
        resizeCallbacks.push(this.entry);
      }
      observe(target: Element) {
        this.entry.targets.push(target);
      }
      unobserve(target: Element) {
        this.entry.targets = this.entry.targets.filter((t) => t !== target);
      }
      disconnect() {
        this.entry.targets = [];
      }
    }
    globalThis.ResizeObserver = MockResizeObserver;
  });

  afterEach(() => {
    globalThis.ResizeObserver = OriginalResizeObserver;
    vi.restoreAllMocks();
  });

  function triggerStreamResize() {
    for (const entry of resizeCallbacks) {
      if (entry.targets.length > 0) {
        entry.callback([], {} as ResizeObserver);
      }
    }
  }

  // -------------------------------------------------------------------------
  // UX-2: Flagship CommonMark + GFM MarkdownProse
  // -------------------------------------------------------------------------
  it("UX-2.1: renders full CommonMark + GFM (h1-h6, nested ol/ul, blockquote, hr, task list, del, escaped pipe table)", () => {
    const onOpenFilePreview = vi.fn();
    const onOpenUrlPreview = vi.fn();
    const dict = DICTIONARIES["zh-CN"];

    const markdown = [
      "# Heading One",
      "## Heading Two",
      "### Heading Three",
      "#### Heading Four",
      "##### Heading Five",
      "###### Heading Six",
      "",
      "1. First ordered item",
      "   - Nested bullet child",
      "   - Second nested child",
      "2. Second ordered item with ~~deprecated~~ and `inlineVar`",
      "",
      "- [x] Completed task",
      "- [ ] Pending task",
      "",
      "> Quoted insight referencing `apps/desktop/src/App.tsx:42`",
      "",
      "---",
      "",
      "| Expression | Description | File |",
      "| --- | --- | --- |",
      "| `a \\| b` | Bitwise OR with escaped pipe | crates/nexusd/src/main.rs:18 |",
      "| `c && d` | Logical AND | [Cargo.toml](Cargo.toml:12) |",
      "",
      "Visit [Nexus Docs](https://example.com/nexus) or inspect apps/desktop/src/components/MarkdownProse.tsx#L10.",
    ].join("\n");

    const { container } = render(
      <MarkdownProse
        body={markdown}
        ctx={{ dict, onOpenFilePreview, onOpenUrlPreview }}
        blockPrefix="test-gfm"
      />
    );

    expect(container.querySelector("h1.nx-prose-h1")?.textContent).toBe("Heading One");
    expect(container.querySelector("h2.nx-prose-h2")?.textContent).toBe("Heading Two");
    expect(container.querySelector("h3.nx-prose-h3")?.textContent).toBe("Heading Three");
    expect(container.querySelector("h4.nx-prose-h4")?.textContent).toBe("Heading Four");
    expect(container.querySelector("h5.nx-prose-h5")?.textContent).toBe("Heading Five");
    expect(container.querySelector("h6.nx-prose-h6")?.textContent).toBe("Heading Six");

    // Semantic nested ordered + unordered lists
    expect(container.querySelector("ol.nx-prose-ol")).not.toBeNull();
    expect(container.querySelector("ol.nx-prose-ol ul.nx-prose-ul")).not.toBeNull();

    // Strikethrough, inline code, blockquote, horizontal rule, task checkboxes
    expect(container.querySelector("del.nx-prose-del")?.textContent).toBe("deprecated");
    expect(container.querySelector("code.nx-inline-code")?.textContent).toBe("inlineVar");
    expect(container.querySelector("blockquote.nx-prose-blockquote")).not.toBeNull();
    expect(container.querySelector("hr.nx-prose-hr")).not.toBeNull();
    const checkboxes = container.querySelectorAll<HTMLInputElement>("input.nx-prose-task-checkbox");
    expect(checkboxes.length).toBe(2);
    expect(checkboxes[0].checked).toBe(true);
    expect(checkboxes[1].checked).toBe(false);

    // GFM table with escaped pipe `\|` must keep exact 3 columns (not split into 4!)
    const bodyRows = container.querySelectorAll("table.nx-md-table tbody tr");
    expect(bodyRows.length).toBe(2);
    const firstRowCells = bodyRows[0].querySelectorAll("td");
    expect(firstRowCells.length).toBe(3);
    expect(firstRowCells[0].textContent).toBe("a | b");
    expect(firstRowCells[1].textContent).toBe("Bitwise OR with escaped pipe");

    // Clickable workspace file reference chips (inline code, table cell bare path, markdown link, prose bare path)
    fireEvent.click(screen.getByRole("button", { name: /App\.tsx.*42/ }));
    expect(onOpenFilePreview).toHaveBeenCalledWith("apps/desktop/src/App.tsx", 42);

    fireEvent.click(screen.getByRole("button", { name: /main\.rs.*18/ }));
    expect(onOpenFilePreview).toHaveBeenCalledWith("crates/nexusd/src/main.rs", 18);

    fireEvent.click(screen.getByRole("button", { name: /Cargo\.toml.*12/ }));
    expect(onOpenFilePreview).toHaveBeenCalledWith("Cargo.toml", 12);

    fireEvent.click(screen.getByRole("button", { name: /MarkdownProse\.tsx.*10/ }));
    expect(onOpenFilePreview).toHaveBeenCalledWith(
      "apps/desktop/src/components/MarkdownProse.tsx",
      10
    );

    // Clickable external link calls onOpenUrlPreview
    const link = screen.getByRole("link", { name: /https:\/\/example\.com\/nexus/ });
    expect(link).toHaveClass("nx-inline-link");
    fireEvent.click(link);
    expect(onOpenUrlPreview).toHaveBeenCalledWith("https://example.com/nexus");
  });

  it("UX-2.2: tolerates unclosed code fences mid-stream and supports optional highlightCode plug-in hook", () => {
    expect(closeUnclosedCodeFences("```ts\nconst x = 1;")).toBe("```ts\nconst x = 1;\n```");
    expect(closeUnclosedCodeFences("~~~rust\nfn main() {}")).toBe("~~~rust\nfn main() {}\n~~~");
    expect(closeUnclosedCodeFences("```ts\nconst ok = true;\n```")).toBe(
      "```ts\nconst ok = true;\n```"
    );

    const writeText = vi.fn().mockResolvedValue(undefined);
    Object.defineProperty(navigator, "clipboard", {
      configurable: true,
      value: { writeText },
    });

    const highlightCode = vi.fn(
      (code: string, lang?: string) =>
        `<span class="hljs-keyword" data-lang="${lang ?? ""}">${code}</span>`
    );

    const { container } = render(
      <MarkdownProse
        body={"Intro text\n\n```typescript\nconst answer = 42;"}
        streaming={true}
        blockPrefix="stream-code"
        highlightCode={highlightCode}
      />
    );

    // Unclosed code block renders cleanly inside .nx-code-block with language badge + copy button
    const codeBlock = container.querySelector(".nx-code-block");
    expect(codeBlock).not.toBeNull();
    expect(codeBlock?.querySelector(".nx-code-lang-badge")?.textContent).toBe("TypeScript");
    expect(highlightCode).toHaveBeenCalledWith("const answer = 42;", "typescript");
    expect(container.querySelector(".nx-code-highlighted .hljs-keyword")?.textContent).toBe(
      "const answer = 42;"
    );

    // Copy button copies exact code text
    const copyBtn = container.querySelector<HTMLButtonElement>(".nx-code-copy-btn");
    expect(copyBtn).not.toBeNull();
    fireEvent.click(copyBtn!);
    expect(writeText).toHaveBeenCalledWith("const answer = 42;");
  });

  // -------------------------------------------------------------------------
  // UX-5: Smart Sticky-Bottom Streaming Auto-Follow
  // -------------------------------------------------------------------------
  it("UX-5.1: sudden DOM height jump >=96px & ResizeObserver growth NEVER unpin auto-follow", () => {
    const { container, rerender } = render(
      <ConversationCanvas
        {...buildCanvasProps({
          sessionStatus: "running",
          messages: [
            { id: "u1", role: "user", content: "Generate a long report", stateRev: 1 },
            {
              id: "a1",
              role: "assistant",
              content: "Starting report...",
              stateRev: 2,
              streaming: true,
            },
          ],
        })}
      />
    );

    const scroller = container.querySelector(".nx-canvas-scroll") as HTMLDivElement;
    expect(scroller).not.toBeNull();
    const metrics = attachMockScrollMetrics(scroller, {
      scrollHeight: 900,
      clientHeight: 500,
      scrollTop: 400, // pinned at exact bottom (900 - 400 - 500 = 0)
    });

    // Simulate a sudden +320px DOM jump (e.g., code block / table expanding during streaming)
    // and an intervening scroll event before ResizeObserver runs
    metrics.scrollHeight = 1220;
    fireEvent.scroll(scroller);

    // Must NOT unpin or show "回到底部", and must snap straight to bottom (1220 - 500 = 720)
    expect(screen.queryByRole("button", { name: "回到底部" })).toBeNull();
    expect(metrics.scrollTop).toBe(720);

    // Simulate further ResizeObserver content growth while streaming
    metrics.scrollHeight = 1580;
    act(() => {
      triggerStreamResize();
    });
    expect(metrics.scrollTop).toBe(1080);
    expect(screen.queryByRole("button", { name: "回到底部" })).toBeNull();

    // Streaming token rerender also stays pinned at bottom
    metrics.scrollHeight = 1800;
    rerender(
      <ConversationCanvas
        {...buildCanvasProps({
          sessionStatus: "running",
          messages: [
            { id: "u1", role: "user", content: "Generate a long report", stateRev: 1 },
            {
              id: "a1",
              role: "assistant",
              content: "Starting report...\n\nMore streamed paragraphs...",
              stateRev: 3,
              streaming: true,
            },
          ],
        })}
      />
    );
    expect(metrics.scrollTop).toBe(1300);
  });

  it("UX-5.1a: a slow 20px upward scroll within 48px of bottom stays unpinned", async () => {
    const { container } = render(
      <ConversationCanvas
        {...buildCanvasProps({
          sessionStatus: "running",
          messages: [
            { id: "u1", role: "user", content: "Keep following", stateRev: 1 },
            { id: "a1", role: "assistant", content: "Streaming", stateRev: 2, streaming: true },
          ],
        })}
      />
    );
    const scroller = container.querySelector(".nx-canvas-scroll") as HTMLDivElement;
    const metrics = attachMockScrollMetrics(scroller, {
      scrollHeight: 1400,
      clientHeight: 500,
      scrollTop: 900,
    });
    fireEvent.scroll(scroller);

    fireEvent.wheel(scroller, { deltaY: -8 });
    metrics.scrollTop = 880; // 20px upward; distance from bottom is still 20px
    fireEvent.scroll(scroller);

    expect(await screen.findByRole("button", { name: "回到底部" })).toBeInTheDocument();
    expect(metrics.scrollTop).toBe(880);
  });

  it("UX-5.2: user scroll-up unpins cleanly, Jump-to-Bottom sticks during streaming, auto-resume works within 48px, and new prompt relocks", async () => {
    const onSubmitPrompt = vi.fn(async () => {});
    const { container, rerender } = render(
      <ConversationCanvas
        {...buildCanvasProps({
          sessionStatus: "running",
          onSubmitPrompt,
          messages: [
            { id: "u1", role: "user", content: "Question 1", stateRev: 1 },
            {
              id: "a1",
              role: "assistant",
              content: "Streaming response chunk 1",
              stateRev: 2,
              streaming: true,
            },
          ],
        })}
      />
    );

    const scroller = container.querySelector(".nx-canvas-scroll") as HTMLDivElement;
    const scrollToSpy = vi.fn();
    scroller.scrollTo = scrollToSpy;
    const metrics = attachMockScrollMetrics(scroller, {
      scrollHeight: 1400,
      clientHeight: 500,
      scrollTop: 900, // at bottom
    });

    // 1. User wheels upward -> unpins & shows "回到底部"
    fireEvent.wheel(scroller, { deltaY: -120 });
    metrics.scrollTop = 420;
    fireEvent.scroll(scroller);

    const jumpBtn = await screen.findByRole("button", { name: "回到底部" });
    expect(jumpBtn).toBeInTheDocument();

    // Content grows while user is reading history -> MUST NOT yank scrollTop back down!
    metrics.scrollHeight = 1650;
    act(() => {
      triggerStreamResize();
    });
    expect(metrics.scrollTop).toBe(420);

    // 2. Click "回到底部" during active streaming -> instant snap (NOT smooth), stays pinned even if mid-flight scroll fires
    fireEvent.click(jumpBtn);
    expect(scrollToSpy).not.toHaveBeenCalled();
    expect(metrics.scrollTop).toBe(1150);
    expect(screen.queryByRole("button", { name: "回到底部" })).toBeNull();

    // Even if a stray scroll event arrives immediately during programmatic window, it stays pinned
    fireEvent.scroll(scroller);
    expect(screen.queryByRole("button", { name: "回到底部" })).toBeNull();

    // 3. User scrolls up again via keyboard PageUp, then manually scrolls back within 48px -> smooth auto-resume!
    fireEvent.keyDown(scroller, { key: "PageUp" });
    metrics.scrollTop = 500;
    fireEvent.scroll(scroller);
    expect(await screen.findByRole("button", { name: "回到底部" })).toBeInTheDocument();

    // Manually scroll back to 30px from bottom (<= 48px threshold)
    metrics.scrollTop = 1120; // dist = 1650 - 1120 - 500 = 30
    fireEvent.scroll(scroller);
    expect(screen.queryByRole("button", { name: "回到底部" })).toBeNull();

    // Subsequent ResizeObserver growth resumes live auto-follow!
    metrics.scrollHeight = 1850;
    act(() => {
      triggerStreamResize();
    });
    expect(metrics.scrollTop).toBe(1350);

    // 4. User scrolls up while idle, then a new user prompt is added -> auto-relocks to bottom!
    fireEvent.wheel(scroller, { deltaY: -180 });
    metrics.scrollTop = 300;
    fireEvent.scroll(scroller);
    expect(await screen.findByRole("button", { name: "回到底部" })).toBeInTheDocument();

    metrics.scrollHeight = 2000;
    rerender(
      <ConversationCanvas
        {...buildCanvasProps({
          sessionStatus: "running",
          onSubmitPrompt,
          messages: [
            { id: "u1", role: "user", content: "Question 1", stateRev: 1 },
            { id: "a1", role: "assistant", content: "Done 1", stateRev: 2, streaming: false },
            { id: "u2", role: "user", content: "Follow-up question 2", stateRev: 3 },
          ],
        })}
      />
    );
    expect(screen.queryByRole("button", { name: "回到底部" })).toBeNull();
    expect(metrics.scrollTop).toBe(1500);
  });

  it("UX-5.3: Jump-to-Bottom smooth scroll when idle does NOT unpin mid-animation", async () => {
    const { container } = render(
      <ConversationCanvas
        {...buildCanvasProps({
          sessionStatus: "idle",
          messages: [
            { id: "u1", role: "user", content: "Long history", stateRev: 1 },
            { id: "a1", role: "assistant", content: "Complete answer", stateRev: 2 },
          ],
        })}
      />
    );

    const scroller = container.querySelector(".nx-canvas-scroll") as HTMLDivElement;
    const scrollToSpy = vi.fn();
    scroller.scrollTo = scrollToSpy;
    const metrics = attachMockScrollMetrics(scroller, {
      scrollHeight: 1600,
      clientHeight: 500,
      scrollTop: 1100,
    });

    // Scroll up while idle
    fireEvent.wheel(scroller, { deltaY: -200 });
    metrics.scrollTop = 300;
    fireEvent.scroll(scroller);
    const jumpBtn = await screen.findByRole("button", { name: "回到底部" });

    // Click Jump-to-Bottom -> uses smooth scroll with programmatic lock
    fireEvent.click(jumpBtn);
    expect(scrollToSpy).toHaveBeenCalledWith({ top: 1600, behavior: "smooth" });
    expect(screen.queryByRole("button", { name: "回到底部" })).toBeNull();

    // Simulate mid-animation scroll event where scrollTop is halfway (distFromBottom = 400px > 48px)
    metrics.scrollTop = 700;
    fireEvent.scroll(scroller);

    // Must NOT flip isPinned back to false or re-show the button!
    expect(screen.queryByRole("button", { name: "回到底部" })).toBeNull();
  });

  // -------------------------------------------------------------------------
  // UX-1: Calm, Cohesive Running Animation & Post-Completion Action Bar
  // -------------------------------------------------------------------------
  it("UX-1: eliminates orphan blinking caret, shows cohesive phase status pill during active turn, and replaces cleanly on completion", () => {
    const { container, rerender } = render(
      <ConversationCanvas
        {...buildCanvasProps({
          sessionStatus: "running",
          messages: [{ id: "u1", role: "user", content: "Analyze repo", stateRev: 1 }],
          toolTraces: [],
        })}
      />
    );

    // Phase 1: TTFT waiting (no assistant bubble yet) -> single calm status pill "思考中…"
    expect(container.querySelector(".nx-stream-caret")).toBeNull();
    let pills = container.querySelectorAll(".nx-stream-tail");
    expect(pills.length).toBe(1);
    expect(pills[0].getAttribute("data-stream-phase")).toBe("waiting");
    expect(pills[0].textContent).toContain("思考中…");

    // Phase 2: Tool execution running -> single calm status pill "执行工具中…"
    rerender(
      <ConversationCanvas
        {...buildCanvasProps({
          sessionStatus: "running",
          messages: [{ id: "u1", role: "user", content: "Analyze repo", stateRev: 1 }],
          toolTraces: [
            {
              call_id: "tc1",
              tool_name: "fs_read",
              summary: "Read src/App.tsx",
              status: "running",
              arguments_preview: '{"path":"src/App.tsx"}',
              output_preview: null,
              duration_ms: null,
              turnIndex: 1,
            },
          ],
        })}
      />
    );
    pills = container.querySelectorAll(".nx-stream-tail");
    expect(pills.length).toBe(1);
    expect(pills[0].getAttribute("data-stream-phase")).toBe("tool");
    expect(pills[0].textContent).toContain("执行工具中…");

    // Phase 3: Assistant prose streaming -> single calm status pill "正在生成…", zero orphan caret, Copy/CLI/Undo hidden until complete
    rerender(
      <ConversationCanvas
        {...buildCanvasProps({
          sessionStatus: "running",
          messages: [
            { id: "u1", role: "user", content: "Analyze repo", stateRev: 1 },
            {
              id: "a1",
              role: "assistant",
              content: "Here is the summary.",
              stateRev: 2,
              streaming: true,
            },
          ],
          toolTraces: [
            {
              call_id: "tc1",
              tool_name: "fs_read",
              summary: "Read src/App.tsx",
              status: "succeeded",
              arguments_preview: '{"path":"src/App.tsx"}',
              output_preview: "ok",
              duration_ms: 14,
              turnIndex: 1,
            },
          ],
        })}
      />
    );
    expect(container.querySelector(".nx-stream-caret")).toBeNull();
    pills = container.querySelectorAll(".nx-stream-tail");
    expect(pills.length).toBe(1);
    expect(pills[0].getAttribute("data-stream-phase")).toBe("generating");
    expect(pills[0].textContent).toContain("正在生成…");
    expect(container.querySelector('[data-automation-id="nx-msg-copy-a1"]')).toBeNull();
    expect(container.querySelector('[data-automation-id="nx-msg-cli-relay-a1"]')).toBeNull();
    expect(container.querySelector('[data-automation-id="nx-msg-undo-a1"]')).toBeNull();

    // Phase 4: Turn completed -> live status pill disappears, footer action bar (copy, cli relay, undo) appears cleanly!
    rerender(
      <ConversationCanvas
        {...buildCanvasProps({
          sessionStatus: "idle",
          messages: [
            { id: "u1", role: "user", content: "Analyze repo", stateRev: 1 },
            {
              id: "a1",
              role: "assistant",
              content: "Here is the summary.",
              stateRev: 3,
              streaming: false,
            },
          ],
        })}
      />
    );
    expect(container.querySelector(".nx-stream-tail")).toBeNull();
    expect(container.querySelector('[data-automation-id="nx-msg-copy-a1"]')).not.toBeNull();
    expect(container.querySelector('[data-automation-id="nx-msg-cli-relay-a1"]')).not.toBeNull();
    expect(container.querySelector('[data-automation-id="nx-msg-undo-a1"]')).not.toBeNull();
  });

  // -------------------------------------------------------------------------
  // CSS Contract Verification (Sidebar double-X, read-capsule wrap, baseline, reduced motion)
  // -------------------------------------------------------------------------
  it("CSS guardrails: hides WebKit search cancel double-x, fixes read-capsule wrap specificity, unifies inline baselines, and respects prefers-reduced-motion", () => {
    const css = readFileSync(resolve(__dirname, "../styles/workbench.css"), "utf8");
    expect(css).toMatch(/\.nx-sidebar-search-input::-webkit-search-cancel-button[\s\S]*?display:\s*none;/);
    expect(css).toMatch(/\.nx-read-capsule\s*>\s*summary\.nx-read-capsule-summary[\s\S]*?flex-wrap:\s*wrap;/);
    expect(css).toMatch(/\.nx-inline-code[\s\S]*?vertical-align:\s*baseline;/);
    expect(css).toMatch(/\.nx-file-ref-chip[\s\S]*?vertical-align:\s*baseline;/);
    expect(css).toMatch(/\.nx-inline-link[\s\S]*?vertical-align:\s*baseline;/);
    expect(css).toMatch(/@media\s*\(prefers-reduced-motion:\s*reduce\)[\s\S]*?\.nx-stream-dot[\s\S]*?\.nx-stream-status-text/);
  });

  it("UX-2 CJK emphasis: renders bold spans cleanly when CJK punctuation precedes closing ** before CJK text", () => {
    const md = [
      "- **纠偏 / 排队 / 中断：**运行中按 `⌘+Enter` 纠偏",
      "- **澄清提问：**收到问题时显示交互卡片",
      "- 查看**（完整说明）**以及行内代码 `**不要修改：**测试`",
    ].join("\n");
    const { container } = render(<MarkdownProse body={md} />);
    const strongs = Array.from(container.querySelectorAll("strong")).map((el) => el.textContent);
    expect(strongs).toEqual(["纠偏 / 排队 / 中断：", "澄清提问：", "（完整说明）"]);
    expect(container.querySelector("code")?.textContent).toContain("⌘+Enter");
    const codes = Array.from(container.querySelectorAll("code")).map((el) => el.textContent);
    expect(codes).toContain("**不要修改：**测试");
  });
});
