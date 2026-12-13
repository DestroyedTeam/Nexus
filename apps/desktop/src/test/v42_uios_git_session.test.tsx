import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { createRef } from "react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { App } from "../App";
import { GitWorktreePanel } from "../components/GitWorktreePanel";
import { type XtermHandle, XtermTerminalPanel } from "../components/XtermTerminalPanel";
import { DICTIONARIES } from "../lib/i18n";
import {
  __resetPreviewFallbackForTests,
  __seedPreviewGitChangedFilesForTests,
  nexusBridge,
} from "../lib/tauriBridge";

const { xtermWriteSpy, xtermResetSpy, xtermFocusSpy } = vi.hoisted(() => ({
  xtermWriteSpy: vi.fn(),
  xtermResetSpy: vi.fn(),
  xtermFocusSpy: vi.fn(),
}));

vi.mock("@xterm/xterm", () => {
  class MockTerminal {
    textarea: HTMLTextAreaElement | null = null;
    options: Record<string, unknown> = {};
    private dataListeners: Array<(data: string) => void> = [];

    loadAddon() {}

    open(container: HTMLElement) {
      const ta = document.createElement("textarea");
      ta.className = "xterm-helper-textarea";
      ta.style.left = "-9999em";
      ta.style.width = "0px";
      ta.style.height = "0px";
      container.appendChild(ta);
      this.textarea = ta;
    }

    attachCustomKeyEventHandler() {}

    onData(cb: (data: string) => void) {
      this.dataListeners.push(cb);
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
      xtermFocusSpy();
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

describe("Wave 2: Git & Worktree Panel, Session Context Actions & PTY Echo Fix", () => {
  beforeEach(() => {
    window.localStorage?.clear?.();
    __resetPreviewFallbackForTests();
    vi.restoreAllMocks();
    xtermWriteSpy.mockClear();
    xtermResetSpy.mockClear();
    xtermFocusSpy.mockClear();
  });

  it("1. exposes Git & Worktree as 1st-class Inspector tab with branch checkout, worktree lifecycle, commit, and Diff jump", async () => {
    __seedPreviewGitChangedFilesForTests([
      { path: "apps/desktop/src/App.tsx", status: "modified", staged: true },
      { path: "apps/desktop/src/components/GitWorktreePanel.tsx", status: "untracked", staged: false },
    ]);

    const checkoutSpy = vi.spyOn(nexusBridge, "gitCheckoutBranch");
    const createWtSpy = vi.spyOn(nexusBridge, "gitCreateWorktree");
    const removeWtSpy = vi.spyOn(nexusBridge, "gitRemoveWorktree");
    const commitSpy = vi.spyOn(nexusBridge, "gitStageAndCommit");
    const attachSpy = vi.spyOn(nexusBridge, "attachSession");

    render(<App />);

    await waitFor(() => {
      expect(screen.getByRole("button", { name: "查看当前分支与 Worktree" })).toBeInTheDocument();
    });

    // Open Git panel from unified TopHeaderBar left Branch pill (duplicate right capsule removed in Wave-A)
    fireEvent.click(screen.getByRole("button", { name: "查看当前分支与 Worktree" }));

    const tabs = await screen.findAllByRole("tab");
    const gitTab = screen.getByRole("tab", { name: "Git 与 Worktree" });
    expect(gitTab).toHaveAttribute("aria-selected", "true");
    // Must be 1st tab inside the Inspector tablist
    const inspectorTablist = screen.getByRole("tablist", { name: "右侧检查器视图切换" });
    const inspectorTabs = Array.from(inspectorTablist.querySelectorAll('[role="tab"]'));
    expect(inspectorTabs[0]).toBe(gitTab);
    expect(tabs.length).toBeGreaterThanOrEqual(7);

    // Verify changed files and badges render
    expect(await screen.findByText("apps/desktop/src/App.tsx")).toBeInTheDocument();
    expect(screen.getByText("apps/desktop/src/components/GitWorktreePanel.tsx")).toBeInTheDocument();

    // Create & checkout a new branch
    fireEvent.click(screen.getByRole("button", { name: "+ 新建分支" }));
    const branchInput = await screen.findByRole("textbox", { name: "新建分支名称" });
    fireEvent.change(branchInput, { target: { value: "feat/wave2-git" } });
    fireEvent.click(screen.getByRole("button", { name: "创建并签出" }));

    await waitFor(() => {
      expect(checkoutSpy).toHaveBeenCalledWith(expect.any(String), "feat/wave2-git", true);
      expect(screen.getByRole("combobox", { name: "切换本地 Git 分支" })).toHaveValue("feat/wave2-git");
    });

    // Create a linked worktree and auto-open a new session inside it
    fireEvent.click(screen.getByRole("button", { name: "+ 新建 Worktree" }));
    fireEvent.change(screen.getByRole("textbox", { name: "Worktree 分支名" }), {
      target: { value: "feat/wt-isolated" },
    });
    fireEvent.change(screen.getByRole("textbox", { name: "Worktree 路径" }), {
      target: { value: "/workspace/nexus-wt-isolated" },
    });
    fireEvent.click(screen.getByRole("button", { name: "创建 Worktree" }));

    await waitFor(() => {
      expect(createWtSpy).toHaveBeenCalledWith(
        expect.any(String),
        "/workspace/nexus-wt-isolated",
        "feat/wt-isolated"
      );
      expect(screen.getByText("/workspace/nexus-wt-isolated")).toBeInTheDocument();
      expect(attachSpy).toHaveBeenCalled();
    });

    // Stage & commit selected changed files
    const commitInput = screen.getByRole("textbox", { name: "Git 提交说明输入框" });
    fireEvent.change(commitInput, { target: { value: "feat: wire Git & Worktree panel" } });
    fireEvent.click(screen.getByRole("button", { name: "暂存并提交" }));

    await waitFor(() => {
      expect(commitSpy).toHaveBeenCalledWith(
        expect.any(String),
        [
          "apps/desktop/src/App.tsx",
          "apps/desktop/src/components/GitWorktreePanel.tsx",
        ],
        "feat: wire Git & Worktree panel"
      );
      expect(screen.getByText("当前没有未提交的改动")).toBeInTheDocument();
    });

    // Remove linked worktree
    fireEvent.click(
      screen.getByRole("button", { name: "移除 Worktree /workspace/nexus-wt-isolated" })
    );
    await waitFor(() => {
      expect(removeWtSpy).toHaveBeenCalledWith(
        expect.any(String),
        "/workspace/nexus-wt-isolated",
        false
      );
      expect(screen.queryByText("/workspace/nexus-wt-isolated")).toBeNull();
    });

    // Jump to Diff tab from Git panel
    fireEvent.click(screen.getByRole("button", { name: "前往 Diff 审阅" }));
    await waitFor(() => {
      expect(screen.getByRole("tab", { name: "变更与回滚" })).toHaveAttribute(
        "aria-selected",
        "true"
      );
    });
  }, 15_000);

  it("2. renders clear Chinese empty state when workspace is not a Git repository", () => {
    render(
      <GitWorktreePanel
        dict={DICTIONARIES["zh-CN"]}
        status={{
          workspace_root: "/tmp/plain-folder",
          is_git_repo: false,
          branch: null,
          head_short: null,
          is_dirty: false,
          staged_count: 0,
          unstaged_count: 0,
          untracked_count: 0,
          branches: [],
          worktrees: [],
          changed_files: [],
        }}
        onRefresh={() => {}}
        onCheckoutBranch={async () => {}}
        onCreateWorktree={async () => {}}
        onRemoveWorktree={async () => {}}
        onStageAndCommit={async () => {}}
        onCreateSessionInWorktree={async () => {}}
        onOpenDiffTab={() => {}}
      />
    );

    expect(screen.getByText("当前目录不是 Git 仓库")).toBeInTheDocument();
    expect(screen.getByText(/\/tmp\/plain-folder/)).toBeInTheDocument();
  });

  it("3. wires sidebar context menu Rename, Archive/Restore, Move across projects, CLI Relay, and Delete", async () => {
    // Register a second project before mount so App loads both projects
    await nexusBridge.registerProject("nexus-docs", "/workspace/nexus-docs");

    const renameSpy = vi.spyOn(nexusBridge, "renameSession");
    const archiveSpy = vi.spyOn(nexusBridge, "archiveSession");
    const moveSpy = vi.spyOn(nexusBridge, "moveSession");
    const deleteSpy = vi.spyOn(nexusBridge, "deleteSession");
    const writeTextSpy = vi.fn(async () => {});
    Object.defineProperty(navigator, "clipboard", {
      configurable: true,
      value: { writeText: writeTextSpy },
    });

    render(<App />);

    await waitFor(() => {
      expect(screen.getByText("nexus-docs")).toBeInTheDocument();
    });

    // Create two threads
    fireEvent.click(screen.getByRole("button", { name: "新建对话会话" }));
    await waitFor(() => {
      expect(screen.getAllByText("新会话 #1").length).toBeGreaterThan(0);
    });
    fireEvent.click(screen.getByRole("button", { name: "新建对话会话" }));
    await waitFor(() => {
      expect(screen.getAllByText("新会话 #2").length).toBeGreaterThan(0);
    });

    // 1. Rename "新会话 #2" -> "核心架构审阅"
    fireEvent.click(screen.getByRole("button", { name: /会话更多操作: 新会话 #2/ }));
    fireEvent.click(screen.getByRole("menuitem", { name: "重命名" }));
    const renameInput = screen.getByRole("textbox", { name: "会话名称" });
    fireEvent.change(renameInput, { target: { value: "核心架构审阅" } });
    fireEvent.click(screen.getByRole("button", { name: "保存" }));

    await waitFor(() => {
      expect(renameSpy).toHaveBeenCalledWith(expect.any(String), "核心架构审阅");
      expect(screen.getAllByText("核心架构审阅").length).toBeGreaterThan(0);
    });

    // 2. Copy CLI relay command (`nexus attach <id>`)
    fireEvent.click(screen.getByRole("button", { name: /会话更多操作: 核心架构审阅/ }));
    fireEvent.click(screen.getByRole("menuitem", { name: "复制 CLI 接力命令" }));
    await waitFor(() => {
      expect(writeTextSpy).toHaveBeenCalledWith(expect.stringMatching(/^nexus attach ses_/));
    });

    // 3. Move "核心架构审阅" to project "nexus-docs" root
    fireEvent.click(screen.getByRole("button", { name: /会话更多操作: 核心架构审阅/ }));
    fireEvent.click(screen.getByRole("menuitem", { name: "移动到…" }));
    const projectRootItems = screen.getAllByRole("menuitem", { name: "项目根目录" });
    fireEvent.click(projectRootItems[projectRootItems.length - 1]);

    await waitFor(() => {
      expect(moveSpy).toHaveBeenCalledWith(
        expect.any(String),
        expect.objectContaining({
          targetProjectId: expect.any(String),
          sectionId: null,
        })
      );
    });

    // 4. Archive & Restore "核心架构审阅"
    fireEvent.click(screen.getByRole("button", { name: /会话更多操作: 核心架构审阅/ }));
    fireEvent.click(screen.getByRole("menuitem", { name: "归档会话" }));

    await waitFor(() => {
      expect(archiveSpy).toHaveBeenCalledWith(expect.any(String), true);
      expect(screen.getByRole("button", { name: "已归档会话 (1)" })).toBeInTheDocument();
    });

    // Expand archived section and restore
    fireEvent.click(screen.getByRole("button", { name: "已归档会话 (1)" }));
    fireEvent.click(await screen.findByRole("button", { name: /恢复此会话: 核心架构审阅/ }));

    await waitFor(() => {
      expect(archiveSpy).toHaveBeenCalledWith(expect.any(String), false);
      expect(screen.queryByRole("button", { name: /已归档会话/ })).toBeNull();
    });

    // 5. Delete "核心架构审阅" with inline confirmation
    fireEvent.click(screen.getByRole("button", { name: /会话更多操作: 核心架构审阅/ }));
    fireEvent.click(screen.getByRole("menuitem", { name: "删除会话" }));
    fireEvent.click(screen.getByRole("menuitem", { name: "确认删除" }));

    await waitFor(() => {
      expect(deleteSpy).toHaveBeenCalledWith(expect.any(String));
      expect(screen.queryByRole("button", { name: /核心架构审阅/ })).toBeNull();
      // Active session falls back cleanly to remaining session
      expect(screen.getAllByText("新会话 #1").length).toBeGreaterThan(0);
    });
  }, 15_000);

  it("4. replays buffered PTY output immediately on mount, hardens WKWebView textarea, and forwards stdin cleanly", async () => {
    const enc = new TextEncoder();
    const banner = enc.encode("nexus@macos$ ");
    const echo = enc.encode("hello-wave2\r\n");
    const onPtyStdin = vi.fn();
    const termRef = createRef<XtermHandle>();

    const { container } = render(
      <XtermTerminalPanel
        dict={DICTIONARIES["zh-CN"]}
        terminalRef={termRef}
        resolvedTheme="dark"
        onPtyStdin={onPtyStdin}
        tabs={[{ ptyId: 1, title: "终端 1", outputChunks: [banner, echo] }]}
        activePtyId={1}
        onSelectPty={() => {}}
        onCreatePty={() => {}}
        onClosePty={() => {}}
      />
    );

    // Buffered chunks MUST be replayed immediately on initial mount (no blank terminal!)
    expect(xtermWriteSpy).toHaveBeenCalledTimes(2);
    expect(xtermWriteSpy).toHaveBeenNthCalledWith(1, banner);
    expect(xtermWriteSpy).toHaveBeenNthCalledWith(2, echo);

    // WKWebView helper textarea MUST have visible on-screen non-zero bounds
    const helperTextarea = container.querySelector(
      "#nx-terminal-input-main"
    ) as HTMLTextAreaElement | null;
    expect(helperTextarea).not.toBeNull();
    expect(helperTextarea?.style.left).toBe("8px");
    expect(helperTextarea?.style.top).toBe("8px");
    expect(helperTextarea?.style.width).toBe("24px");
    expect(helperTextarea?.style.height).toBe("24px");
    expect(helperTextarea?.style.opacity).toBe("0.01");

    // Clicking .nx-xterm-host focuses xterm
    const host = container.querySelector(".nx-xterm-host")!;
    fireEvent.mouseDown(host);
    expect(xtermFocusSpy).toHaveBeenCalled();

    // Clicking "状态" quick button forwards "nexus status\r"
    fireEvent.click(screen.getByRole("button", { name: "状态" }));
    expect(onPtyStdin).toHaveBeenCalledWith("nexus status\r");

    // End-to-end in App: opening Terminal on empty workspace and clicking "状态" routes to writeSessionPtyStdin
    const ptyWriteSpy = vi.spyOn(nexusBridge, "writeSessionPtyStdin");
    render(<App />);
    fireEvent.click(screen.getByRole("button", { name: "展开或收起共享终端面板" }));
    const statusButtons = await screen.findAllByRole("button", { name: "状态" });
    await act(async () => {
      fireEvent.click(statusButtons[statusButtons.length - 1]);
    });

    await waitFor(() => {
      expect(ptyWriteSpy).toHaveBeenCalledWith(
        expect.stringMatching(/^ses_/),
        expect.any(Number),
        "nexus status\r"
      );
    });
  });
});
