import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { App } from "../App";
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

describe("Nexus macOS Desktop — Calm Liquid-Glass Rebuild", () => {
  beforeEach(() => {
    window.localStorage?.clear?.();
    __resetPreviewFallbackForTests();
    vi.restoreAllMocks();
  });

  it("1. renders default zh-CN cleanly and switches instantly to en-US with zero mixed chrome", async () => {
    createControllableMatchMedia(true);
    const { container } = render(<App />);

    await waitFor(() => {
      expect(document.documentElement.lang).toBe("zh-CN");
      expect(screen.getByText("有什么我可以帮你的？")).toBeInTheDocument();
      expect(screen.getByRole("button", { name: "新建对话会话" })).toBeInTheDocument();
    });

    // Zero untranslated English chrome in zh-CN default state
    expect(container.textContent).not.toContain("What would you like to build?");
    expect(container.textContent).not.toContain("New Thread");

    // Toggle to en-US via sidebar language button
    fireEvent.click(screen.getByRole("button", { name: "切换界面显示语言" }));

    await waitFor(() => {
      expect(document.documentElement.lang).toBe("en-US");
      expect(screen.getByText("What would you like to build?")).toBeInTheDocument();
      expect(screen.getByRole("button", { name: "Create a new thread" })).toBeInTheDocument();
    });

    // Zero untranslated Chinese chrome in en-US mode (aside from the explicit 中 toggle label)
    expect(container.textContent).not.toContain("有什么我可以帮你的？");
    expect(container.textContent).not.toContain("新建会话");
    expect(container.textContent).not.toContain("设置");
  });

  it("2. supports 3-mode Auto/Dark/Light theme sync invoking native appearance and tracking OS matchMedia", async () => {
    const media = createControllableMatchMedia(true);
    const nativeThemeSpy = vi.spyOn(nexusBridge, "setNativeWindowAppearance");

    render(<App />);

    await waitFor(() => {
      expect(document.documentElement.dataset.themeMode).toBe("auto");
      expect(document.documentElement.dataset.theme).toBe("dark");
      expect(nativeThemeSpy).toHaveBeenCalledWith("auto");
    });

    // Simulate macOS switching to Light while in Auto mode -> dataset.theme updates live!
    act(() => {
      media.setOsDark(false);
    });
    await waitFor(() => {
      expect(document.documentElement.dataset.themeMode).toBe("auto");
      expect(document.documentElement.dataset.theme).toBe("light");
    });

    // Explicit Dark override
    fireEvent.click(screen.getByRole("tab", { name: "外观设为深色模式" }));
    await waitFor(() => {
      expect(document.documentElement.dataset.themeMode).toBe("dark");
      expect(document.documentElement.dataset.theme).toBe("dark");
      expect(nativeThemeSpy).toHaveBeenCalledWith("dark");
    });

    // Explicit Light override
    fireEvent.click(screen.getByRole("tab", { name: "外观设为浅色模式" }));
    await waitFor(() => {
      expect(document.documentElement.dataset.themeMode).toBe("light");
      expect(document.documentElement.dataset.theme).toBe("light");
      expect(nativeThemeSpy).toHaveBeenCalledWith("light");
    });
  });

  it("3. starts with clean centered empty state (zero fake telemetry) and streams live prompts", async () => {
    createControllableMatchMedia(true);
    const { container } = render(<App />);

    await waitFor(() => {
      expect(screen.getByText("有什么我可以帮你的？")).toBeInTheDocument();
    });

    // Purge verification: zero fake telemetry or SEED_MESSAGES
    expect(container.textContent).not.toContain("92.6%");
    expect(container.textContent).not.toContain("84.0%");
    expect(container.textContent).not.toContain("PR #48");
    expect(container.textContent).not.toContain("Audit 2PC CAS rollback safety");

    // Submit a live prompt from composer and verify TokenDelta streaming renders response
    const composer = screen.getByRole("textbox", { name: "对话输入框" });
    fireEvent.change(composer, { target: { value: "检查当前工作区健康状态" } });
    fireEvent.keyDown(composer, { key: "Enter", keyCode: 13 });

    await waitFor(() => {
      const bubble = container.querySelector(".nx-user-bubble");
      expect(bubble?.textContent).toBe("检查当前工作区健康状态");
      expect(
        screen.getByText(/Completed request: 检查当前工作区健康状态/)
      ).toBeInTheDocument();
    });
  });

  it("4. opens Settings via Cmd+, and seals a write-only API key into redacted sidecar", async () => {
    createControllableMatchMedia(true);
    const { container } = render(<App />);

    await waitFor(() => {
      expect(screen.getByText("有什么我可以帮你的？")).toBeInTheDocument();
    });

    // Open Settings via Cmd+,
    fireEvent.keyDown(window, { key: ",", metaKey: true });

    const settingsDialog = await screen.findByRole("dialog", { name: "设置与安全中心" });
    expect(settingsDialog).toBeInTheDocument();

    // Navigate to Models & Credentials tab
    fireEvent.click(screen.getByRole("tab", { name: "模型与凭据" }));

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

  it("5. keeps Inspector Drawer closed by default, opens Diff/Terminal/RWI tabs on click, and handles L1 Approval flow", async () => {
    createControllableMatchMedia(true);
    const { container } = render(<App />);

    await waitFor(() => {
      expect(screen.getByText("有什么我可以帮你的？")).toBeInTheDocument();
    });

    // Inspector Drawer MUST be closed by default
    expect(screen.queryByRole("complementary", { name: "右侧检查器抽屉" })).toBeNull();

    // Open Diff tab
    fireEvent.click(screen.getByRole("button", { name: "展开或收起代码变更抽屉" }));
    expect(await screen.findByText("当前会话暂无待审文件变更")).toBeInTheDocument();

    // Switch to Terminal tab
    fireEvent.click(screen.getByRole("tab", { name: "终端" }));
    expect(container.querySelector("#nx-terminal-input-main")).not.toBeNull();

    // Switch to RWI tab
    fireEvent.click(screen.getByRole("tab", { name: "电脑操控" }));
    expect(await screen.findByText("RWI 原生桌面操控底座")).toBeInTheDocument();
    expect(
      screen.getByRole("button", { name: "立即停止所有 RWI 操控并释放租约" })
    ).toBeInTheDocument();

    // Close drawer
    fireEvent.click(screen.getByRole("button", { name: "关闭右侧抽屉" }));
    await waitFor(() => {
      expect(screen.queryByRole("complementary", { name: "右侧检查器抽屉" })).toBeNull();
    });

    // Inject an L1 approval event and verify the L1 badge + modal flow works end-to-end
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

    const approvalDialog = await screen.findByRole("dialog", { name: /敏感操作人工确认：挂载外部 MCP 服务/ });
    expect(approvalDialog).toBeInTheDocument();
    expect(container.querySelector(".nx-app-shell")?.hasAttribute("inert")).toBe(true);

    fireEvent.click(screen.getByRole("button", { name: /仅批准本次/ }));
    await waitFor(() => {
      expect(screen.queryByRole("dialog")).toBeNull();
      expect(container.querySelector(".nx-app-shell")?.hasAttribute("inert")).toBe(false);
    });
  });
});
