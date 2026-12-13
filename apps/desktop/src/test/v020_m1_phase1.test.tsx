import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { App } from "../App";
import { __resetPreviewFallbackForTests, nexusBridge } from "../lib/tauriBridge";

const { xtermWriteSpy, xtermResetSpy } = vi.hoisted(() => ({
  xtermWriteSpy: vi.fn(),
  xtermResetSpy: vi.fn(),
}));

vi.mock("@xterm/xterm", () => {
  class MockTerminal {
    textarea: HTMLTextAreaElement | null = null;
    options: Record<string, unknown> = {};

    loadAddon() {}

    open(container: HTMLElement) {
      const ta = document.createElement("textarea");
      ta.className = "xterm-helper-textarea";
      container.appendChild(ta);
      this.textarea = ta;
    }

    attachCustomKeyEventHandler() {}

    onData() {
      return { dispose: () => {} };
    }

    write(data: Uint8Array | string) {
      xtermWriteSpy(data);
    }

    clear() {}

    reset() {
      xtermResetSpy();
    }

    focus() {
      this.textarea?.focus();
    }

    dispose() {}
  }

  return { Terminal: MockTerminal };
});

vi.mock("@xterm/addon-fit", () => ({
  FitAddon: class {
    fit() {}
  },
}));

vi.mock("@xterm/addon-webgl", () => ({
  WebglAddon: class {
    onContextLoss() {}
    dispose() {}
  },
}));

describe("Nexus v0.2.0-M1 Phase 1 Integration & Regression Suite", () => {
  beforeEach(() => {
    window.localStorage?.clear?.();
    __resetPreviewFallbackForTests();
    vi.restoreAllMocks();
    xtermWriteSpy.mockClear();
    xtermResetSpy.mockClear();
  });

  it("1. removes manual tool-icon config form in Settings and shows automatic resolution status", async () => {
    const { container } = render(<App />);

    await waitFor(() => {
      expect(screen.getByText("有什么我可以帮你的？")).toBeInTheDocument();
    });

    // Open Settings via Cmd+,
    fireEvent.keyDown(window, { key: ",", metaKey: true });
    expect(await screen.findByRole("dialog", { name: "设置与安全中心" })).toBeInTheDocument();

    // Auto tool icon status card is displayed with clear zero-config provenance note
    const autoCard = screen.getByRole("status", { name: "自动工具图标解析" });
    expect(autoCard).toBeInTheDocument();
    expect(autoCard.textContent).toContain("自动溯源 · 免配置");
    expect(autoCard.textContent).toContain("MCP 服务");
    expect(autoCard.textContent).toContain("Skills 元数据");
    expect(autoCard.textContent).toContain("RWI 实时动态应用图标");

    // Manual tool icon override form inputs/buttons must NOT exist
    expect(screen.queryByPlaceholderText(/工具名称|tool_name/i)).toBeNull();
    expect(screen.queryByRole("button", { name: /保存图标|添加图标|Save Icon/i })).toBeNull();
    expect(container.querySelector(".nx-tool-icon-editor")).toBeNull();
  });

  it("2. opens bottom drawer terminal by default, collapses via ChevronDown, and switches bottom <-> right dock without losing PTY output", async () => {
    const spawnSpy = vi.spyOn(nexusBridge, "spawnSessionPty");
    const { container } = render(<App />);

    await waitFor(() => {
      expect(screen.getByRole("button", { name: "展开或收起共享终端面板" })).toBeInTheDocument();
    });

    // Bottom terminal starts closed
    expect(container.querySelector(".nx-bottom-terminal-drawer")).toBeNull();

    // Click TopHeaderBar Terminal capsule -> opens bottom drawer & spawns PTY
    fireEvent.click(screen.getByRole("button", { name: "展开或收起共享终端面板" }));
    await waitFor(() => {
      expect(container.querySelector(".nx-bottom-terminal-drawer")).not.toBeNull();
      expect(spawnSpy).toHaveBeenCalled();
    });

    // Bottom drawer has resizer handle and collapse-down button (ChevronDown)
    expect(container.querySelector(".nx-bottom-terminal-resizer")).not.toBeNull();
    const collapseBtn = screen.getByRole("button", { name: "收起终端" });
    expect(collapseBtn).toHaveClass("nx-bottom-terminal-collapse-btn");

    // Clicking collapse button hides bottom drawer via CSS keep-alive without disposing xterm
    fireEvent.click(collapseBtn);
    await waitFor(() => {
      const collapsedDrawer = container.querySelector(".nx-bottom-terminal-drawer");
      expect(collapsedDrawer).not.toBeNull();
      expect(collapsedDrawer).toHaveClass("is-collapsed-hidden");
      expect(collapsedDrawer).toHaveAttribute("aria-hidden", "true");
    });

    // Reopen via Cmd+J
    fireEvent.keyDown(window, { key: "j", metaKey: true });
    await waitFor(() => {
      const reopenedDrawer = container.querySelector(".nx-bottom-terminal-drawer");
      expect(reopenedDrawer).not.toBeNull();
      expect(reopenedDrawer).not.toHaveClass("is-collapsed-hidden");
    });

    // Execute a quick command to populate PTY buffer before docking switch
    fireEvent.click(screen.getByRole("button", { name: "状态" }));
    await waitFor(() => {
      expect(xtermWriteSpy).toHaveBeenCalled();
    });
    const writesBeforeSwitch = xtermWriteSpy.mock.calls.length;

    // Dock to right Inspector -> closes bottom drawer, opens Inspector terminal tab, replays output buffer
    const dockRightBtn = screen.getByRole("button", { name: "停靠右侧" });
    expect(dockRightBtn).toHaveClass("nx-bottom-terminal-dock-btn");
    fireEvent.click(dockRightBtn);

    await waitFor(() => {
      expect(container.querySelector(".nx-bottom-terminal-drawer")).toBeNull();
      expect(screen.getByRole("complementary", { name: "右侧工作台检查器" })).toBeInTheDocument();
      expect(screen.getByRole("tab", { name: "终端" })).toHaveAttribute("aria-selected", "true");
      expect(xtermWriteSpy.mock.calls.length).toBeGreaterThan(writesBeforeSwitch);
    });

    // Switch back to bottom dock -> opens bottom drawer and preserves PTY tabs
    const dockBottomBtn = screen.getByRole("button", { name: "停靠底部" });
    fireEvent.click(dockBottomBtn);

    await waitFor(() => {
      expect(container.querySelector(".nx-bottom-terminal-drawer")).not.toBeNull();
      expect(screen.getByRole("button", { name: "收起终端" })).toBeInTheDocument();
    });
  });

  it("3. clicking a file path chip in conversation calls readWorkspaceFilePreview and renders FilePreviewPane with line highlight", async () => {
    const previewSpy = vi.spyOn(nexusBridge, "readWorkspaceFilePreview");
    const { container } = render(<App />);

    await waitFor(() => {
      expect(screen.getByText("有什么我可以帮你的？")).toBeInTheDocument();
    });

    // Submit a prompt containing a workspace file path with :4 line anchor
    const composer = screen.getByRole("textbox", { name: "对话输入框" });
    fireEvent.change(composer, {
      target: { value: "请帮我检查 `apps/desktop/src/App.tsx:4` 的组件定义" },
    });
    fireEvent.click(screen.getByRole("button", { name: "发送消息" }));

    // Wait for clickable file path chip to render inside conversation stream
    const fileChip = await screen.findByRole("button", {
      name: "在右侧预览 apps/desktop/src/App.tsx 第 4 行",
    });
    fireEvent.click(fileChip);

    await waitFor(() => {
      expect(previewSpy).toHaveBeenCalledWith(
        expect.any(String),
        "apps/desktop/src/App.tsx",
        undefined,
        4
      );
      expect(screen.getByRole("complementary", { name: "右侧工作台检查器" })).toBeInTheDocument();
      expect(screen.getByRole("tab", { name: "内置预览" })).toHaveAttribute("aria-selected", "true");
      expect(container.querySelector(".nx-file-preview")).not.toBeNull();
      expect(screen.getByText("定位 #L4")).toBeInTheDocument();
    });

    // Target line #4 row MUST have is-target highlight class
    const targetRow = container.querySelector('.nx-file-line[data-line="4"]');
    expect(targetRow).not.toBeNull();
    expect(targetRow?.classList.contains("is-target")).toBe(true);

    // Clicking "返回 HTML/网页预览" switches cleanly back to BuiltinPreviewPanel
    fireEvent.click(screen.getByRole("button", { name: "返回 HTML/网页预览" }));
    await waitFor(() => {
      expect(container.querySelector(".nx-file-preview")).toBeNull();
      expect(screen.getByRole("button", { name: "手机 390" })).toBeInTheDocument();
    });
  });

  it("4. renders SessionMinimap and top-right SessionDetailCard on non-empty sessions with working quick actions", async () => {
    const { container } = render(<App />);

    await waitFor(() => {
      expect(screen.getByText("有什么我可以帮你的？")).toBeInTheDocument();
    });

    // Submit a message so session becomes non-empty
    const composer = screen.getByRole("textbox", { name: "对话输入框" });
    fireEvent.change(composer, { target: { value: "梳理一下 Phase 1 架构接线清单" } });
    fireEvent.click(screen.getByRole("button", { name: "发送消息" }));

    // Left-edge SessionMinimap and top-right SessionDetailCard pill both render
    await waitFor(() => {
      expect(screen.getByRole("navigation", { name: "会话轮次迷你导航条" })).toBeInTheDocument();
      expect(screen.getByRole("button", { name: "展开或收起会话详情浮卡" })).toBeInTheDocument();
    });

    expect(container.querySelectorAll(".nx-minimap-tick").length).toBeGreaterThanOrEqual(1);

    // Open SessionDetailCard popover and verify key details + quick action to open bottom terminal
    fireEvent.click(screen.getByRole("button", { name: "展开或收起会话详情浮卡" }));
    const detailDialog = await screen.findByRole("dialog", { name: "当前会话实时详情" });
    expect(detailDialog).toBeInTheDocument();
    expect(detailDialog.textContent).toContain("会话详情");
    expect(detailDialog.textContent).toContain("nexus");

    fireEvent.click(screen.getByRole("button", { name: "打开底部终端" }));
    await waitFor(() => {
      expect(container.querySelector(".nx-bottom-terminal-drawer")).not.toBeNull();
    });
  });
});
