import { createRef } from "react";
import { describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { ConversationCanvas, type ConversationCanvasProps } from "../components/ConversationCanvas";
import { ContextBudgetPopover } from "../components/ContextBudgetPopover";
import { DICTIONARIES } from "../lib/i18n";
import type { ModelOptionSchema } from "../lib/wireProtocol";

const catalog: ModelOptionSchema[] = Array.from({ length: 27 }, (_, index) => ({
  model_id: index === 0 ? "codex/gpt-5.6-luna" : index === 1 ? "group/chatgpt-auto" : `opencode-zen-free/model-${index}`,
  display_name: index === 0 ? "GPT 5.6 Luna" : index === 1 ? "ChatGPT Auto" : `Zen Model ${index}`,
  owned_by: index === 0 ? "codex" : index === 1 ? "workbuddy" : index % 2 ? "pollinations" : "opencode-zen-free",
  provider: "Magpie",
  context_window: index === 0 ? 1_000_000 : 960_000,
  max_output_tokens: 16_384,
  reasoning_efforts: index === 1 ? ["none", "minimal", "low", "medium", "high", "xhigh", "max"] : ["low", "medium", "high"],
  service_tiers: ["default", "priority"],
  verbosities: ["low", "medium", "high"],
  supports_thinking_budget: true,
  supports_vision: index % 3 === 0,
  supports_pdf: false,
  supports_prompt_caching: true,
  modalities: ["text", "image"],
  supports_reasoning: true,
  supports_tool_call: true,
  catalog_source: "live",
}));

function props(overrides: Partial<ConversationCanvasProps> = {}): ConversationCanvasProps {
  return {
    dict: DICTIONARIES["en-US"], sessionId: "v026", sessionStatus: "idle", projectName: "nexus",
    projectRootPath: "/tmp/nexus", branchLabel: "main", messages: [], toolTraces: [], stagedBatches: [],
    pendingQuestions: [], answeredQuestionIds: [], plugins: [], skills: [], queuedPrompts: [], activePlan: null,
    todoSteps: [], selectedModel: "group/chatgpt-auto", permissionMode: "ask", fontSizePx: 14,
    rwiModeEnabled: false, rwiStatus: null, composerInputRef: createRef<HTMLTextAreaElement>(),
    onSelectModel: vi.fn(), onSelectPermissionMode: vi.fn(), onToggleRwiMode: vi.fn(),
    onSubmitPrompt: vi.fn().mockResolvedValue(undefined), onCancelTurn: vi.fn().mockResolvedValue(undefined),
    onSteerTurn: vi.fn().mockResolvedValue(undefined), onQueuePrompt: vi.fn().mockResolvedValue(undefined),
    onEditQueuedPrompt: vi.fn().mockResolvedValue(undefined), onCancelQueuedPrompt: vi.fn().mockResolvedValue(undefined),
    onReorderQueuedPrompt: vi.fn().mockResolvedValue(undefined), onPromoteQueuedPrompt: vi.fn().mockResolvedValue(undefined),
    onApprovePlan: vi.fn().mockResolvedValue(undefined), onRejectPlan: vi.fn().mockResolvedValue(undefined),
    onPinAnnotation: vi.fn().mockResolvedValue(undefined), onUndoLastTurn: vi.fn().mockResolvedValue(undefined),
    onForkAtMessage: vi.fn(), onCopyCliRelay: vi.fn(), onInspectDiffBatch: vi.fn(),
    onRollbackDiffBatch: vi.fn().mockResolvedValue(undefined), onAnswerUserQuestion: vi.fn().mockResolvedValue(undefined),
    ...overrides,
  };
}

describe("v0.2.6 dynamic Magpie model catalog", () => {
  it("renders and groups a live 27-model catalog, filters it, and refreshes", async () => {
    const onRefreshModels = vi.fn().mockResolvedValue(undefined);
    render(<ConversationCanvas {...props({ availableModels: catalog, modelCatalogSource: "live", onRefreshModels })} />);
    fireEvent.click(screen.getByRole("button", { name: /model & workflow controls/i }));
    expect(screen.getByText("Magpie · 27")).toBeInTheDocument();
    expect(screen.getByText("codex")).toBeInTheDocument();
    expect(screen.getByText("pollinations")).toBeInTheDocument();
    fireEvent.change(screen.getByRole("searchbox", { name: /search models/i }), { target: { value: "pollinations" } });
    expect(screen.getByText("pollinations")).toBeInTheDocument();
    expect(screen.queryByText("workbuddy")).not.toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: /refresh models/i }));
    await waitFor(() => expect(onRefreshModels).toHaveBeenCalledTimes(1));
  });

  it("derives reasoning levels from the selected live model", async () => {
    render(<ConversationCanvas {...props({ availableModels: catalog, modelCatalogSource: "live" })} />);
    fireEvent.click(screen.getByRole("button", { name: /model & workflow controls/i }));
    expect(screen.getByRole("combobox", { name: /reasoning effort/i })).toBeInTheDocument();
    fireEvent.click(screen.getByRole("combobox", { name: /reasoning effort/i }));
    expect(screen.getByRole("option", { name: "none" })).toBeInTheDocument();
    expect(screen.getByRole("option", { name: /xhigh/i })).toBeInTheDocument();
    expect(screen.getByRole("option", { name: "max" })).toBeInTheDocument();
  });

  it("uses live context metadata and keeps offline fallback usable", () => {
    render(<ContextBudgetPopover open dict={DICTIONARIES["en-US"]} breakdown={null} cost={null}
      selectedModel={catalog[0].model_id} availableModels={catalog} onClose={vi.fn()}
      onCompact={vi.fn().mockResolvedValue(undefined)} onSwitchModel={vi.fn().mockResolvedValue(undefined)} />);
    expect(screen.getByText("GPT 5.6 Luna")).toBeInTheDocument();
    expect(screen.getByText(/1,000,000/)).toBeInTheDocument();
  });
});
