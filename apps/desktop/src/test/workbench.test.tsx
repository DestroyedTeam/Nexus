import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import fs from "node:fs";
import path from "node:path";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { App } from "../App";
import { MODEL_OPTIONS } from "../lib/i18n";
import { __resetPreviewFallbackForTests, nexusBridge } from "../lib/tauriBridge";
import {
  FrameTag,
  WireFrameStreamDecoder,
  decodeUtf8Payload,
  encodeWireFrame,
  parseFlexibleTokenDelta,
} from "../lib/wireProtocol";
import {
  createImeGuardController,
  createXtermWkWebViewImeBridge,
} from "../lib/imeGuard";

function createControllableMatchMedia(initialDark: boolean) {
  let matchesDark = initialDark;
  const listeners = new Set<(ev: MediaQueryListEvent) => void>();

  const mockFn = vi.fn((query: string) => ({
    get matches() {
      if (query.includes("prefers-color-scheme: dark")) return matchesDark;
      if (query.includes("prefers-color-scheme: light")) return !matchesDark;
      return false;
    },
    media: query,
    onchange: null,
    addListener: () => {},
    removeListener: () => {},
    addEventListener: (_type: string, cb: (ev: MediaQueryListEvent) => void) => {
      if (query.includes("prefers-color-scheme: dark")) {
        listeners.add(cb);
      }
    },
    removeEventListener: (_type: string, cb: (ev: MediaQueryListEvent) => void) => {
      listeners.delete(cb);
    },
    dispatchEvent: () => false,
  }));

  Object.defineProperty(window, "matchMedia", {
    writable: true,
    value: mockFn,
  });

  return {
    setOsDark(nextDark: boolean) {
      matchesDark = nextDark;
      const ev = {
        matches: nextDark,
        media: "(prefers-color-scheme: dark)",
      } as MediaQueryListEvent;
      for (const cb of listeners) {
        cb(ev);
      }
    },
  };
}

describe("9-Byte Binary Multiplexed WireFrame Codec", () => {
  it("reassembles partial headers and coalesced multi-lane binary frames cleanly", () => {
    const decoder = new WireFrameStreamDecoder();
    const enc = new TextEncoder();

    const f1 = encodeWireFrame(FrameTag.TokenDelta, 7, enc.encode('{"delta":"你好"}'));
    const f2 = encodeWireFrame(FrameTag.PtyStream, 1, enc.encode("\x1b[32mok\x1b[0m\r\n"));

    const combined = new Uint8Array(f1.byteLength + f2.byteLength);
    combined.set(f1, 0);
    combined.set(f2, f1.byteLength);

    expect(decoder.push(combined.slice(0, 5))).toHaveLength(0);

    const out = decoder.push(combined.slice(5));
    expect(out).toHaveLength(2);
    expect(out[0].tag).toBe(FrameTag.TokenDelta);
    expect(out[0].channelId).toBe(7);
    expect(decodeUtf8Payload(out[0].payload)).toBe('{"delta":"你好"}');
    expect(out[1].tag).toBe(FrameTag.PtyStream);
    expect(out[1].channelId).toBe(1);
  });

  it("parses snake_case live nexusd TokenDelta frames, reasoning lane, and raw UTF-8 fallback", () => {
    const enc = new TextEncoder();
    const liveReasoning = parseFlexibleTokenDelta(
      enc.encode(
        JSON.stringify({
          session_id: "ses_live_01",
          lane: "reasoning",
          delta: "Routed via RWI",
        })
      ),
      "ses_fallback",
      7
    );
    expect(liveReasoning).toEqual({
      sessionId: "ses_live_01",
      streamSeq: 0,
      superstep: 7,
      lane: "thinking",
      delta: "Routed via RWI",
    });

    const rawUtf8 = parseFlexibleTokenDelta(enc.encode("plain token chunk"), "ses_live_01", 9);
    expect(rawUtf8).toEqual({
      sessionId: "ses_live_01",
      streamSeq: 0,
      superstep: 9,
      lane: "assistant",
      delta: "plain token chunk",
    });
  });
});

describe("WKWebView Bug 165004 CJK IME Composition Guard", () => {
  it("blocks trailing post-compositionend Enter/Escape then allows intentional Enter", () => {
    let rafQueue: Array<() => void> = [];
    const guard = createImeGuardController((cb) => rafQueue.push(cb));

    guard.onCompositionStart();
    expect(
      guard.shouldSuppressKeyAction({ key: "Enter", isComposing: true, keyCode: 229 }, 100)
    ).toBe(true);

    guard.onCompositionEnd(200);
    expect(
      guard.shouldSuppressKeyAction({ key: "Enter", isComposing: false, keyCode: 229 }, 202)
    ).toBe(true);

    rafQueue.forEach((fn) => fn());
    rafQueue = [];
    expect(
      guard.shouldSuppressKeyAction({ key: "Escape", isComposing: false, keyCode: 27 }, 214)
    ).toBe(true);

    expect(
      guard.shouldSuppressKeyAction({ key: "Enter", isComposing: false, keyCode: 13 }, 260)
    ).toBe(false);
  });

  it("preserves direct Chinese punctuation in xterm while blocking post-composition ghosts", () => {
    const xtermIme = createXtermWkWebViewImeBridge();
    const preventDefault = vi.fn();
    const stopPropagation = vi.fn();

    expect(
      xtermIme.handleCustomKeyEvent(
        {
          type: "keydown",
          isComposing: false,
          keyCode: 229,
          key: "。",
          preventDefault,
          stopPropagation,
        },
        100
      )
    ).toBe(true);
    expect(preventDefault).not.toHaveBeenCalled();

    xtermIme.recordCompositionEndForTest("测试", 600);
    expect(
      xtermIme.handleCustomKeyEvent(
        {
          type: "keydown",
          isComposing: false,
          keyCode: 229,
          key: "Enter",
          preventDefault,
          stopPropagation,
        },
        605
      )
    ).toBe(false);
    expect(xtermIme.shouldForwardPtyData("测试", 606)).toBe(true);
    expect(xtermIme.shouldForwardPtyData("测试", 614)).toBe(false);
    expect(xtermIme.shouldForwardPtyData("\r", 615)).toBe(true);
  });
});

describe("Nexus macOS Desktop Workbench (Track V2-C2)", () => {
  beforeEach(() => {
    window.localStorage?.clear?.();
    __resetPreviewFallbackForTests();
    vi.restoreAllMocks();
  });

  it("1. enforces ZERO Antigravity model IDs in catalog and built dist bundle, and switches zh-CN <-> en-US cleanly", async () => {
    const forbidden = [/gemini-4/i, /claude-opus-5/i, /claude-sonnet-5/i];
    for (const opt of MODEL_OPTIONS) {
      for (const re of forbidden) {
        expect(opt.id).not.toMatch(re);
        expect(opt.label).not.toMatch(re);
      }
    }

    const distAssetsDir = path.resolve(process.cwd(), "dist/assets");
    if (fs.existsSync(distAssetsDir)) {
      for (const file of fs.readdirSync(distAssetsDir)) {
        if (file.endsWith(".js") || file.endsWith(".css")) {
          const raw = fs.readFileSync(path.join(distAssetsDir, file), "utf8");
          for (const re of forbidden) {
            expect(raw).not.toMatch(re);
          }
        }
      }
    }

    createControllableMatchMedia(true);
    const { container } = render(<App />);

    await waitFor(() => {
      expect(document.documentElement.lang).toBe("zh-CN");
      expect(screen.getByText("有什么我可以帮你的？")).toBeInTheDocument();
      expect(screen.getByRole("button", { name: "新建对话会话" })).toBeInTheDocument();
    });

    expect(container.textContent).not.toContain("What would you like to build?");
    expect(container.textContent).not.toContain("New Thread");

    fireEvent.click(screen.getByRole("button", { name: "切换界面显示语言" }));

    await waitFor(() => {
      expect(document.documentElement.lang).toBe("en-US");
      expect(screen.getByText("What would you like to build?")).toBeInTheDocument();
      expect(screen.getByRole("button", { name: "Create a new thread" })).toBeInTheDocument();
    });

    expect(container.textContent).not.toContain("有什么我可以帮你的？");
    expect(container.textContent).not.toContain("扩展市场");
  });

  it("2. syncs 5 theme presets, Auto/Dark/Light native appearance, and font/density CSS variables", async () => {
    const media = createControllableMatchMedia(true);
    const nativeThemeSpy = vi.spyOn(nexusBridge, "setNativeWindowAppearance");

    render(<App />);

    await waitFor(() => {
      expect(document.documentElement.dataset.themeMode).toBe("auto");
      expect(document.documentElement.dataset.theme).toBe("dark");
      expect(document.documentElement.dataset.themePreset).toBe("tahoe-glass");
      expect(document.documentElement.dataset.density).toBe("comfortable");
      expect(nativeThemeSpy).toHaveBeenCalledWith("auto");
    });

    // Live OS switch to Light while in Auto mode
    act(() => {
      media.setOsDark(false);
    });
    await waitFor(() => {
      expect(document.documentElement.dataset.theme).toBe("light");
    });

    // Open Settings via Cmd+, and test theme preset, UI font, mono font, font size & density
    fireEvent.keyDown(window, { key: ",", metaKey: true });
    expect(await screen.findByRole("dialog", { name: "设置与安全中心" })).toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: "Tokyo Night" }));
    fireEvent.click(screen.getByRole("button", { name: "Inter" }));
    fireEvent.click(screen.getByRole("button", { name: "JetBrains Mono" }));
    fireEvent.click(screen.getByRole("button", { name: "16px" }));
    fireEvent.click(screen.getByRole("button", { name: "紧凑" }));

    await waitFor(() => {
      expect(document.documentElement.dataset.themePreset).toBe("tokyo-night");
      expect(document.documentElement.dataset.density).toBe("compact");
      expect(document.documentElement.style.getPropertyValue("--nx-font-sans")).toContain("Inter");
      expect(document.documentElement.style.getPropertyValue("--nx-font-mono")).toContain(
        "JetBrains Mono"
      );
      expect(document.documentElement.style.getPropertyValue("--nx-chat-font-size")).toBe("16px");
    });

    // Explicit Dark override
    fireEvent.click(screen.getByRole("button", { name: "外观设为深色模式" }));
    await waitFor(() => {
      expect(document.documentElement.dataset.themeMode).toBe("dark");
      expect(document.documentElement.dataset.theme).toBe("dark");
      expect(nativeThemeSpy).toHaveBeenCalledWith("dark");
    });
  });

  it("3. supports hierarchical Projects/Sections/Sessions/Forks tree and live inline sidebar search", async () => {
    createControllableMatchMedia(true);
    const { container } = render(<App />);

    await waitFor(() => {
      expect(screen.getAllByText("nexus").length).toBeGreaterThan(0);
    });

    // Create a custom section inline
    fireEvent.click(screen.getByRole("button", { name: "+ 新建分组" }));
    const secInput = await screen.findByPlaceholderText("输入分组名称后回车…");
    fireEvent.change(secInput, { target: { value: "核心架构" } });
    fireEvent.submit(secInput.closest("form")!);

    await waitFor(() => {
      expect(screen.getByText("核心架构")).toBeInTheDocument();
    });

    // Create two threads and fork one to verify nested child fork branch
    fireEvent.click(screen.getByRole("button", { name: "新建对话会话" }));
    await waitFor(() => {
      expect(screen.getAllByText("新会话 #1").length).toBeGreaterThan(0);
    });

    fireEvent.click(screen.getByRole("button", { name: /分叉此会话: 新会话 #1/ }));
    await waitFor(() => {
      expect(screen.getAllByText("新会话 #1 (Fork)").length).toBeGreaterThan(0);
      expect(container.querySelector(".nx-tree-children")).not.toBeNull();
    });

    // Inline sidebar search filters immediately
    const searchInput = screen.getByRole("searchbox", { name: "搜索侧边栏项目与会话" });
    fireEvent.change(searchInput, { target: { value: "不存在的关键词" } });
    await waitFor(() => {
      expect(screen.getByText("没有匹配的项目或会话")).toBeInTheDocument();
    });

    fireEvent.change(searchInput, { target: { value: "Fork" } });
    await waitFor(() => {
      expect(screen.getAllByText("新会话 #1 (Fork)").length).toBeGreaterThan(0);
    });
  });

  it("4. renders interactive AskUserQuestion card and submits structured answers via answer_user_question", async () => {
    createControllableMatchMedia(true);
    const answerSpy = vi.spyOn(nexusBridge, "answerUserQuestion");

    render(<App />);
    await waitFor(() => {
      expect(screen.getByText("有什么我可以帮你的？")).toBeInTheDocument();
    });

    // Create a session first so events bind to active session
    fireEvent.click(screen.getByRole("button", { name: "新建对话会话" }));
    await waitFor(() => {
      expect(screen.getAllByText("新会话 #1").length).toBeGreaterThan(0);
    });

    // Inject live UserQuestionPending event
    act(() => {
      nexusBridge.injectPreviewUserQuestion({
        question_id: "qst_01TESTCHOICE",
        session_id: "",
        title: "选择界面密度方案",
        questions: [
          {
            id: "density_q",
            header: "排版",
            question: "希望默认启用哪种信息密度？",
            options: [
              { label: "高密度紧凑", description: "贴近 Linear / T3 Code 的高密度工作台" },
              { label: "舒适阅读", description: "更宽裕的行距与呼吸感" },
            ],
            multi_select: false,
          },
        ],
        created_at_ms: Date.now(),
      });
    });

    expect(await screen.findByText("需要你的澄清决策")).toBeInTheDocument();
    expect(screen.getByText("希望默认启用哪种信息密度？")).toBeInTheDocument();

    // Select an option + fill optional note and submit
    fireEvent.click(screen.getByRole("radio", { name: /高密度紧凑/ }));
    const submitBtn = screen.getByRole("button", { name: "提交回答" });
    expect(submitBtn).not.toBeDisabled();
    fireEvent.click(submitBtn);

    await waitFor(() => {
      expect(answerSpy).toHaveBeenCalledWith(
        expect.any(String),
        "qst_01TESTCHOICE",
        [
          {
            question_item_id: "density_q",
            selected_labels: ["高密度紧凑"],
            freeform_text: null,
          },
        ]
      );
      expect(screen.getByText("已提交回答")).toBeInTheDocument();
    });
  });

  it("5. switches 4-mode Permission pill, manages granular Permission Rules CRUD, and seals write-only secrets", async () => {
    createControllableMatchMedia(true);
    const modeSpy = vi.spyOn(nexusBridge, "setSessionPermissionMode");
    const { container } = render(<App />);

    await waitFor(() => {
      expect(screen.getByText("有什么我可以帮你的？")).toBeInTheDocument();
    });

    // Switch 4-mode permission pill in composer from Ask -> Auto-Edit
    fireEvent.click(screen.getByRole("button", { name: "切换当前会话权限模式" }));
    fireEvent.click(screen.getByRole("menuitemradio", { name: /Auto-Edit 自动改码/ }));

    await waitFor(() => {
      expect(modeSpy).toHaveBeenCalledWith(expect.any(String), "auto_edit");
      expect(screen.getByRole("button", { name: "切换当前会话权限模式" }).textContent).toContain(
        "Auto-Edit"
      );
    });

    // Open Settings -> Permissions & Security -> Add & Delete a ToolPermissionRule
    fireEvent.keyDown(window, { key: ",", metaKey: true });
    expect(await screen.findByRole("dialog", { name: "设置与安全中心" })).toBeInTheDocument();

    fireEvent.click(screen.getByRole("tab", { name: "权限与安全" }));
    const toolInput = await screen.findByPlaceholderText("工具模式（如 pty_exec）");
    const argInput = screen.getByPlaceholderText("参数模式（可选，如 cargo test*）");
    fireEvent.change(toolInput, { target: { value: "fs_write" } });
    fireEvent.change(argInput, { target: { value: "apps/desktop/**" } });
    fireEvent.click(screen.getByRole("button", { name: "添加规则" }));

    await waitFor(() => {
      expect(screen.getByText("fs_write")).toBeInTheDocument();
      expect(screen.getByText("apps/desktop/**")).toBeInTheDocument();
    });

    fireEvent.click(screen.getByRole("button", { name: /删除此权限规则 fs_write/ }));
    await waitFor(() => {
      expect(screen.queryByText("fs_write")).toBeNull();
    });

    // Models & Resilience -> Seal a write-only API key
    fireEvent.click(screen.getByRole("tab", { name: "模型与韧性" }));
    const openaiInput = (await screen.findByLabelText(/OpenAI OPENAI_API_KEY/i)) as HTMLInputElement;
    const secretCanary = "sk-live-writeonly-canary-998877";
    fireEvent.change(openaiInput, { target: { value: secretCanary } });
    fireEvent.click(screen.getByRole("button", { name: /封存密钥 openai\.api_key/i }));

    await waitFor(() => {
      expect(openaiInput.value).toBe("");
      expect(container.innerHTML).not.toContain(secretCanary);
      expect(screen.getByText(/已封存 · 指纹/)).toBeInTheDocument();
    });
  });

  it("6. exercises Artifacts creator, Builtin Preview viewports, 2PC Diff Rollback, Trace health, Marketplace, and RAG", async () => {
    createControllableMatchMedia(true);
    const rollbackSpy = vi.spyOn(nexusBridge, "rollbackDiffBatch");
    const { container } = render(<App />);

    await waitFor(() => {
      expect(screen.getByText("有什么我可以帮你的？")).toBeInTheDocument();
    });

    // Inspector MUST start closed
    expect(screen.queryByRole("complementary", { name: "右侧工作台检查器" })).toBeNull();

    // Open Artifacts tab and create an HTML artifact -> open in Builtin Preview -> toggle Mobile 390px viewport
    fireEvent.click(screen.getByRole("button", { name: "制品" }));
    fireEvent.click(await screen.findByRole("button", { name: "+ 新建制品" }));
    fireEvent.change(screen.getByPlaceholderText("制品标题（例如：架构流程图）"), {
      target: { value: "Live Card Demo" },
    });
    fireEvent.change(screen.getByRole("combobox", { name: "制品" }), { target: { value: "html" } });
    fireEvent.change(screen.getByPlaceholderText("输入 Markdown、HTML、Mermaid 或代码内容…"), {
      target: { value: "<h1>Hello Nexus Preview</h1>" },
    });
    fireEvent.click(screen.getByRole("button", { name: "保存制品" }));

    await waitFor(() => {
      expect(screen.getAllByText("Live Card Demo").length).toBeGreaterThan(0);
    });

    fireEvent.click(screen.getByRole("button", { name: "在内置预览打开" }));
    await waitFor(() => {
      expect(screen.getByText("HTML 制品实时沙箱")).toBeInTheDocument();
    });

    fireEvent.click(screen.getByRole("button", { name: "手机 390" }));
    expect(container.querySelector('[data-viewport="mobile"]')).not.toBeNull();

    // Inject 2PC StagedDiffBatch -> open Diff tab -> click 2PC Rollback
    act(() => {
      nexusBridge.injectPreviewStagedDiffBatch({
        batch_id: "dfb_01ROLLBACKTEST",
        session_id: "",
        label: "Update App.tsx layout",
        rollback_available: true,
        created_at_ms: Date.now(),
        files: [
          {
            path: "apps/desktop/src/App.tsx",
            before_sha256: "aaaa1111bbbb2222",
            after_sha256: "cccc3333dddd4444",
            unified_diff: "@@ -1,2 +1,2 @@\n-old line\n+new line",
            added_lines: 1,
            removed_lines: 1,
          },
        ],
      });
    });

    fireEvent.click(screen.getByRole("tab", { name: "变更与回滚" }));
    expect((await screen.findAllByText("Update App.tsx layout")).length).toBeGreaterThanOrEqual(2);
    fireEvent.click(screen.getByRole("button", { name: "一键回滚此 2PC 变更批次" }));

    await waitFor(() => {
      expect(rollbackSpy).toHaveBeenCalledWith(expect.any(String), "dfb_01ROLLBACKTEST");
      expect(screen.getByText("已完成 2PC 回滚")).toBeInTheDocument();
    });

    // Open Trace tab and verify Provider Health table renders
    fireEvent.click(screen.getByRole("tab", { name: "图引擎与熔断" }));
    expect(await screen.findByText("Provider 健康度、熔断冷却与成本")).toBeInTheDocument();
    expect(screen.getByText("auto/deepseek-v4-pro")).toBeInTheDocument();

    // Open Marketplace and toggle a plugin
    fireEvent.click(screen.getByRole("button", { name: "打开扩展市场（Skills / Plugins / MCP）" }));
    expect(await screen.findByRole("dialog", { name: "扩展市场与 MCP 管理" })).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: /启用 nexus-memory-system/ }));
    await waitFor(() => {
      expect(screen.getByRole("button", { name: /停用 nexus-memory-system/ })).toBeInTheDocument();
    });
    fireEvent.click(screen.getByRole("button", { name: "关闭扩展市场" }));

    // Open RAG view, index paths, and execute live hybrid query
    fireEvent.click(screen.getByRole("button", { name: "打开本地混合检索引擎知识库" }));
    expect(await screen.findByRole("dialog", { name: "本地知识库混合检索 RAG" })).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "开始索引" }));
    await waitFor(() => {
      expect(screen.getByText("12")).toBeInTheDocument();
    });
    fireEvent.change(
      screen.getByPlaceholderText("输入查询语句测试 BM25 + Vector + Rerank 召回效果…"),
      { target: { value: "StateGraph" } }
    );
    fireEvent.click(screen.getByRole("button", { name: "执行检索" }));
    await waitFor(() => {
      expect(screen.getByText(/BM25 #1/)).toBeInTheDocument();
      expect(screen.getByText(/向量 #1/)).toBeInTheDocument();
    });
  });

  it("7. supports @file workspace autocomplete and L1 Approval modal end-to-end", async () => {
    createControllableMatchMedia(true);
    const { container } = render(<App />);

    await waitFor(() => {
      expect(screen.getByText("有什么我可以帮你的？")).toBeInTheDocument();
    });

    // Type @app to open @file autocomplete popover
    const composer = screen.getByRole("textbox", { name: "对话输入框" });
    fireEvent.change(composer, { target: { value: "请检查 @App" } });

    const fileOpt = await screen.findByRole("option", { name: "apps/desktop/src/App.tsx" });
    fireEvent.click(fileOpt);
    expect((composer as HTMLTextAreaElement).value).toContain("@apps/desktop/src/App.tsx");

    // Inject L1 approval and approve once
    await act(async () => {
      await nexusBridge.injectL1Approval(
        "",
        "挂载外部 MCP 服务",
        "需要本人确认外部进程权限范围",
        "--- a/mcp.toml\n+++ b/mcp.toml\n-servers = []\n+servers = [\"sqlite\"]"
      );
    });

    const approvalBtn = await screen.findByRole("button", { name: /查看 1 项待确认的敏感操作/ });
    fireEvent.click(approvalBtn);

    const approvalDialog = await screen.findByRole("dialog", {
      name: /敏感操作人工确认：挂载外部 MCP 服务/,
    });
    expect(approvalDialog).toBeInTheDocument();
    expect(container.querySelector(".nx-app-shell")?.hasAttribute("inert")).toBe(true);

    fireEvent.click(screen.getByRole("button", { name: /仅批准本次/ }));
    await waitFor(() => {
      expect(screen.queryByRole("dialog")).toBeNull();
      expect(container.querySelector(".nx-app-shell")?.hasAttribute("inert")).toBe(false);
    });
  });
});
