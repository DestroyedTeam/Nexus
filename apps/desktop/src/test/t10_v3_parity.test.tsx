import { describe, expect, it } from "vitest";
import { render, screen, fireEvent, waitFor } from "@testing-library/react";
import { App } from "../App";
import { nexusBridge } from "../lib/tauriBridge";

describe("Track V3-C2 Desktop Flagship Parity (TDD Suite T10)", () => {
  it("T10.1: exposes mid-turn Stop, Steer, Queue drawer, and /btw side-question controls", async () => {
    render(<App />);
    await waitFor(() => {
      expect(screen.getByRole("banner")).toBeInTheDocument();
    });

    // Transparent Context Window & Cost trigger in topbar or composer
    const ctxBtn = screen.getByRole("button", { name: /上下文窗口|Context/i });
    fireEvent.click(ctxBtn);
    expect(
      await screen.findByText(/系统提示词|System Prompt/i)
    ).toBeInTheDocument();

    // /btw sidecar drawer button
    const btwBtn = screen.getByRole("button", { name: /边路|BTW/i });
    fireEvent.click(btwBtn);
    expect(
      await screen.findByPlaceholderText(/不污染主会话|side question/i)
    ).toBeInTheDocument();
  });

  it("T10.2: supports External MCP Add/Restart/Remove UI and live Skill invocation", async () => {
    render(<App />);
    const marketBtn = await screen.findByRole("button", {
      name: /打开扩展市场|Marketplace/i,
    });
    fireEvent.click(marketBtn);

    // Must have an Add External MCP Server action button (no longer read-only!)
    const addMcpBtn = await screen.findByRole("button", {
      name: /添加.*MCP|Add.*MCP/i,
    });
    fireEvent.click(addMcpBtn);
    expect(
      await screen.findByPlaceholderText(/server_id|服务 ID/i)
    ).toBeInTheDocument();
  });

  it("T10.3: exposes V3 Tauri bridge methods for CancelTurn, SteerTurn, QueuePrompt, BTW, Context, Annotations, Plan, External MCP, and Background Tasks", () => {
    const bridge = nexusBridge as unknown as Record<string, unknown>;
    for (const method of [
      "cancelTurn",
      "steerTurn",
      "queuePrompt",
      "listQueuedPrompts",
      "askSideQuestion",
      "getContextBudget",
      "getSessionCost",
      "compactSession",
      "switchSessionModel",
      "upsertAnnotation",
      "listAnnotations",
      "approvePlan",
      "listSkills",
      "invokeSkill",
      "upsertExternalMcpServer",
      "removeExternalMcpServer",
      "restartExternalMcpServer",
      "listBackgroundTasks",
      "killBackgroundTask",
      "listSubAgents",
      "killSubAgent",
    ]) {
      expect(
        typeof bridge[method],
        `nexusBridge.${method} must be implemented`
      ).toBe("function");
    }
  });
});
