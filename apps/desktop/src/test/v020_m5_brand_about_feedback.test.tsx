import React from "react";
import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { App } from "../App";
import { AboutModal } from "../components/AboutModal";
import { ErrorBoundary } from "../components/ErrorBoundary";
import {
  FeedbackModal,
  type SubmitFeedbackPayload,
  type SubmitFeedbackResult,
} from "../components/FeedbackModal";
import { NexusLogo } from "../components/NexusLogo";
import { L1ApprovalModal } from "../components/L1ApprovalModal";
import { DICTIONARIES } from "../lib/i18n";
import {
  clearDiagnosticErrors,
  clearUnackedCrash,
  getUnackedCrash,
  recordDiagnosticError,
  redactDiagnosticsText,
} from "../lib/feedbackDiagnostics";
import { __resetPreviewFallbackForTests, nexusBridge } from "../lib/tauriBridge";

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
    write() {}
    clear() {}
    reset() {}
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

function byAx(id: string): HTMLElement {
  const el = document.querySelector<HTMLElement>(`[data-automation-id="${id}"]`);
  if (!el) {
    throw new Error(`Element with data-automation-id="${id}" not found`);
  }
  return el;
}

function queryByAx(id: string): HTMLElement | null {
  return document.querySelector<HTMLElement>(`[data-automation-id="${id}"]`);
}

describe("v0.2.1 Phase 5 — Brand Identity, About, Crash Capture & Auto-Feedback", () => {
  beforeEach(() => {
    window.localStorage.clear();
    clearDiagnosticErrors();
    clearUnackedCrash();
    __resetPreviewFallbackForTests();
  });

  afterEach(() => {
    vi.restoreAllMocks();
    clearDiagnosticErrors();
    clearUnackedCrash();
  });

  it("1. <NexusLogo /> generates unique non-colliding SVG gradient IDs across instances and supports badge & mark variants", () => {
    const { container } = render(
      <div>
        <NexusLogo size={46} variant="badge" animated aria-label="Nexus Badge 1" />
        <NexusLogo size={32} variant="badge" aria-label="Nexus Badge 2" />
        <NexusLogo size={24} variant="mark" aria-label="Nexus Mark" />
      </div>
    );

    const wrappers = container.querySelectorAll<HTMLElement>(".nx-logo");
    expect(wrappers.length).toBe(3);
    expect(wrappers[0].dataset.logoVariant).toBe("badge");
    expect(wrappers[0].className).toContain("is-animated");
    expect(wrappers[2].dataset.logoVariant).toBe("mark");

    const svgs = container.querySelectorAll<SVGSVGElement>(".nx-logo-svg");
    expect(svgs[0].getAttribute("viewBox")).toBe("0 0 128 128");
    expect(svgs[2].getAttribute("viewBox")).toBe("24 23 80 82");

    // Collect every <linearGradient>, <radialGradient>, <clipPath> ID and ensure 0 collisions
    const defIds = Array.from(
      container.querySelectorAll("defs linearGradient[id], defs radialGradient[id], defs clipPath[id]")
    ).map((el) => el.getAttribute("id") || "");
    expect(defIds.length).toBeGreaterThan(20);
    expect(new Set(defIds).size).toBe(defIds.length);
  });

  it("2. <AboutModal /> displays v0.3.0, friendly transport mode, 65 MCP tools, DestroyedTeam/Nexus repo, and triggers onOpenFeedback", () => {
    const onClose = vi.fn();
    const onOpenFeedback = vi.fn();
    const onCopyDiagnostics = vi.fn();

    render(
      <AboutModal
        open
        onClose={onClose}
        locale="zh-CN"
        appVersion="0.3.0"
        daemonVersion="0.3.0"
        transportMode="live_uds"
        daemonBootId="boot_01JNXS_PHASE5"
        onOpenFeedback={onOpenFeedback}
        onCopyDiagnostics={onCopyDiagnostics}
      />
    );

    const dialog = byAx("nx-about-modal-dialog");
    expect(within(dialog).getAllByText("v0.3.0").length).toBeGreaterThanOrEqual(1);
    expect(within(dialog).getByText(/65 工具/)).toBeTruthy();
    expect(within(dialog).getByText("DestroyedTeam/Nexus")).toBeTruthy();
    expect(within(dialog).getByText("nexusd v0.3.0 · 实时 UDS")).toBeTruthy();
    expect(within(dialog).getByTitle("nexusd v0.3.0 · live_uds")).toBeTruthy();
    expect(within(dialog).getByTitle("boot_01JNXS_PHASE5")).toBeTruthy();

    fireEvent.click(byAx("nx-about-btn-feedback"));
    expect(onOpenFeedback).toHaveBeenCalledTimes(1);

    fireEvent.click(byAx("nx-about-btn-copy-diagnostics"));
    expect(onCopyDiagnostics).toHaveBeenCalledTimes(1);
  });

  it("3. <FeedbackModal /> uses zero native <select>, redacts secrets & user paths, and renders both created Issue & fallback links", async () => {
    const submittedPayloads: SubmitFeedbackPayload[] = [];
    const onSubmitFeedback = vi.fn(
      async (payload: SubmitFeedbackPayload): Promise<SubmitFeedbackResult> => {
        submittedPayloads.push(payload);
        if (submittedPayloads.length === 1) {
          return {
            submitted: true,
            method: "gh_cli",
            issue_url: "https://github.com/DestroyedTeam/Nexus/issues/420",
            issue_number: 420,
            fallback_url: "https://github.com/DestroyedTeam/Nexus/issues/new",
            message: "Created Issue #420 via gh CLI.",
          };
        }
        return {
          submitted: false,
          method: "browser_fallback",
          issue_url: "",
          issue_number: null,
          fallback_url:
            "https://github.com/DestroyedTeam/Nexus/issues/new?title=Fallback&labels=bug",
          message: "gh CLI unavailable; please submit in browser.",
        };
      }
    );

    const onCollectDiagnostics = vi.fn(async () => ({
      markdown_summary:
        "### Nexus Desktop Diagnostics\n- Key: sk-proj-secret1234567890\n- Token: gho_token9876543210\n- Home: /Users/alice/nexus/secret.ts",
      daemon_version: "0.2.1",
      os: "macos",
      arch: "aarch64",
      github_repo: "DestroyedTeam/Nexus",
    }));

    const { container } = render(
      <FeedbackModal
        open
        onClose={vi.fn()}
        locale="zh-CN"
        appVersion="0.2.1"
        onCollectDiagnostics={onCollectDiagnostics}
        onSubmitFeedback={onSubmitFeedback}
      />
    );

    // Zero native <select>
    expect(container.querySelectorAll("select").length).toBe(0);

    // Expand live diagnostics preview and verify redaction
    fireEvent.click(byAx("nx-feedback-btn-preview-diagnostics"));
    await waitFor(() => {
      const pre = container.querySelector(".nx-feedback-preview-pre");
      expect(pre?.textContent).toContain("[REDACTED_KEY]");
      expect(pre?.textContent).toContain("[REDACTED_GH_TOKEN]");
      expect(pre?.textContent).toContain("~/nexus/secret.ts");
      expect(pre?.textContent).not.toContain("sk-proj-secret1234567890");
      expect(pre?.textContent).not.toContain("gho_token9876543210");
      expect(pre?.textContent).not.toContain("/Users/alice");
    });

    // Enter sensitive data in title & details to verify redaction before submit
    fireEvent.change(byAx("nx-feedback-input-title"), {
      target: { value: "Crash with sk-live-abcdef123456 at /Users/alice/project" },
    });
    fireEvent.change(byAx("nx-feedback-input-details"), {
      target: { value: "Token gho_1234567890abcdef failed in /Users/alice/repo" },
    });

    const submitBtn = byAx("nx-feedback-btn-submit");
    fireEvent.click(submitBtn);

    await waitFor(() => {
      expect(onSubmitFeedback).toHaveBeenCalledTimes(1);
    });
    expect(submittedPayloads[0].title).toContain("[REDACTED_KEY]");
    expect(submittedPayloads[0].title).not.toContain("sk-live-abcdef123456");
    expect(submittedPayloads[0].title).not.toContain("/Users/alice");
    expect(submittedPayloads[0].body).toContain("[REDACTED_GH_TOKEN]");
    expect(submittedPayloads[0].body).not.toContain("gho_1234567890abcdef");
    expect(submittedPayloads[0].body).not.toContain("/Users/alice");

    // Success CTA renders Issue #420 link button
    await waitFor(() => {
      expect(byAx("nx-feedback-btn-open-created-issue")).toBeTruthy();
      expect(screen.getByText("#420")).toBeTruthy();
    });

    // Second submit triggers fallback URL path
    fireEvent.click(submitBtn);
    await waitFor(() => {
      expect(onSubmitFeedback).toHaveBeenCalledTimes(2);
      expect(byAx("nx-feedback-btn-open-fallback-issue")).toBeTruthy();
    });
  });

  it("4. <ErrorBoundary /> catches fatal child render crash, redacts secrets, and provides recovery + prefilled GitHub Issue link", () => {
    const consoleErrorSpy = vi.spyOn(console, "error").mockImplementation(() => {});
    const windowOpenSpy = vi.spyOn(window, "open").mockImplementation(() => null);
    const onReset = vi.fn();

    let shouldThrow = true;
    const BoomChild: React.FC = () => {
      if (shouldThrow) {
        throw new Error(
          "Fatal error for /Users/alice/workspace with key sk-ant-secret987654321 and gho_abc123456789"
        );
      }
      return <div data-testid="recovered-child">Recovered OK</div>;
    };

    render(
      <ErrorBoundary appVersion="0.2.1" locale="zh-CN" onReset={onReset}>
        <BoomChild />
      </ErrorBoundary>
    );

    const root = byAx("nx-error-boundary-root");
    expect(root.textContent).toContain("[REDACTED_KEY]");
    expect(root.textContent).toContain("[REDACTED_GH_TOKEN]");
    expect(root.textContent).toContain("~/workspace");
    expect(root.textContent).not.toContain("sk-ant-secret987654321");
    expect(root.textContent).not.toContain("gho_abc123456789");
    expect(root.textContent).not.toContain("/Users/alice");

    // Clicking "一键提 GitHub Issue 反馈" opens prefilled sanitized GitHub Issue URL
    fireEvent.click(byAx("nx-eb-btn-submit-issue"));
    expect(windowOpenSpy).toHaveBeenCalledTimes(1);
    const openedUrl = String(windowOpenSpy.mock.calls[0][0]);
    expect(openedUrl).toContain("https://github.com/DestroyedTeam/Nexus/issues/new?");
    expect(openedUrl).toContain("REDACTED_KEY");
    expect(openedUrl).not.toContain("sk-ant-secret987654321");
    expect(openedUrl).not.toContain("/Users/alice");

    // Clicking reload invokes onReset and recovers UI
    shouldThrow = false;
    fireEvent.click(byAx("nx-eb-btn-reload"));
    expect(onReset).toHaveBeenCalledTimes(1);
    expect(screen.getByTestId("recovered-child")).toBeTruthy();
    consoleErrorSpy.mockRestore();
  });

  it("5. nexusBridge preview fallback supports CollectDiagnostics & SubmitFeedbackIssue with redaction and dryRun", async () => {
    const diagResp = await nexusBridge.collectDiagnostics("unit-test /Users/alice/app", [
      "Unhandled rejection: Bearer eyJhbGciOiJIUzI1NiJ9.payload.sig in /Users/alice/repo",
    ]);
    expect(diagResp.kind).toBe("diagnostic_bundle_result");
    if (diagResp.kind === "diagnostic_bundle_result") {
      expect(diagResp.bundle.app_version).toBe("0.3.0");
      expect(diagResp.bundle.github_repo).toBe("DestroyedTeam/Nexus");
      expect(diagResp.bundle.markdown_summary).not.toContain("/Users/alice");
      expect(diagResp.bundle.markdown_summary).not.toContain("eyJhbGciOiJIUzI1NiJ9");
      expect(diagResp.bundle.recent_errors[0]).toContain("[REDACTED_TOKEN]");
    }

    const dryResp = await nexusBridge.submitFeedbackIssue({
      title: "Test sk-test-1234567890",
      body: "Repro at /Users/alice/work with ghp_1234567890abcdef",
      category: "bug",
      includeDiagnostics: true,
      dryRun: true,
    });
    expect(dryResp.kind).toBe("feedback_issue_submitted");
    if (dryResp.kind === "feedback_issue_submitted") {
      expect(dryResp.result.submitted).toBe(false);
      expect(dryResp.result.method).toBe("dry_run");
      expect(dryResp.result.fallback_url).toContain(
        "https://github.com/DestroyedTeam/Nexus/issues/new?"
      );
      expect(dryResp.result.redacted_body).not.toContain("/Users/alice");
      expect(dryResp.result.redacted_body).not.toContain("ghp_1234567890abcdef");
      expect(dryResp.result.fallback_url).not.toContain("sk-test-1234567890");
    }
  });

  it("6. App E2E: TopHeaderBar overflow menu & SidebarNav open AboutModal and FeedbackModal, and welcome stage renders <NexusLogo />", async () => {
    render(<App />);

    // Wait for bootstrap to finish
    await waitFor(() => {
      expect(byAx("nx-topbar-btn-more-panels")).toBeTruthy();
    });

    // Welcome stage uses new <NexusLogo variant="badge" />
    const welcomeStage = document.querySelector(".nx-welcome-stage");
    expect(welcomeStage?.querySelector(".nx-logo.is-badge")).toBeTruthy();

    // TopHeaderBar overflow menu no longer duplicates About/Feedback (Settings & ⌘K own them)
    fireEvent.click(byAx("nx-topbar-btn-more-panels"));
    expect(queryByAx("nx-topbar-btn-about")).toBeNull();
    expect(queryByAx("nx-topbar-btn-feedback")).toBeNull();

    // Wave A A1 declutter: SidebarNav footer keeps only the single Settings row (no About icon clutter)
    expect(queryByAx("nx-sidebar-btn-about")).toBeNull();

    // Open Feedback modal via CommandPalette (⌘⇧K)
    fireEvent.keyDown(window, { key: "k", metaKey: true, shiftKey: true });
    await waitFor(() => {
      expect(byAx("nx-palette-input-search")).toBeTruthy();
    });
    fireEvent.change(byAx("nx-palette-input-search"), { target: { value: "feedback" } });
    fireEvent.click(byAx("nx-palette-item-open-feedback"));
    await waitFor(() => {
      expect(byAx("nx-feedback-modal-dialog")).toBeTruthy();
    });
    fireEvent.click(byAx("nx-feedback-btn-close"));
    await waitFor(() => {
      expect(queryByAx("nx-feedback-modal-dialog")).toBeNull();
    });

    // Verify SettingsModal shows 65 MCP tools and About/Feedback shortcuts
    fireEvent.click(byAx("nx-sidebar-btn-settings"));
    await waitFor(() => {
      expect(byAx("nx-settings-dialog-main")).toBeTruthy();
    });
    fireEvent.click(byAx("nx-settings-tab-daemon_mcp"));
    await waitFor(() => {
      expect(byAx("nx-settings-dialog-main").textContent).toContain("65");
    });
    fireEvent.click(byAx("nx-settings-btn-about"));
    await waitFor(() => {
      expect(byAx("nx-about-modal-dialog")).toBeTruthy();
      expect(queryByAx("nx-settings-dialog-main")).toBeNull();
    });
    expect(byAx("nx-about-modal-dialog").textContent).toContain("v0.3.0");
    expect(byAx("nx-about-modal-dialog").textContent).toContain("65");
    fireEvent.click(byAx("nx-about-btn-close"));
    await waitFor(() => {
      expect(queryByAx("nx-about-modal-dialog")).toBeNull();
    });
  });

  it("7. App E2E: recordDiagnosticError with autoPromptOnCrash=true shows liquid-glass crash banner, prefills FeedbackModal as crash, and dismiss clears storage", async () => {
    render(<App />);

    await waitFor(() => {
      expect(byAx("nx-topbar-btn-more-panels")).toBeTruthy();
    });

    expect(queryByAx("nx-crash-auto-prompt-banner")).toBeNull();

    // Simulate an unhandled runtime error with sensitive tokens/paths
    act(() => {
      recordDiagnosticError({
        source: "window_error",
        message: "TypeError in /Users/alice/app.tsx using sk-proj-topsecret9999",
        stack: "at render (/Users/alice/app.tsx:42:7)",
      });
    });

    // Auto-prompt banner appears with redacted summary
    await waitFor(() => {
      expect(byAx("nx-crash-auto-prompt-banner")).toBeTruthy();
    });
    const banner = byAx("nx-crash-auto-prompt-banner");
    expect(banner.textContent).toContain("检测到运行异常");
    expect(banner.textContent).toContain("[REDACTED_KEY]");
    expect(banner.textContent).not.toContain("sk-proj-topsecret9999");
    expect(banner.textContent).not.toContain("/Users/alice");

    // Click "一键反馈" -> opens FeedbackModal prefilled with category="crash" and redacted summary
    fireEvent.click(byAx("nx-crash-btn-quick-feedback"));
    await waitFor(() => {
      expect(byAx("nx-feedback-modal-dialog")).toBeTruthy();
    });
    const titleInput = byAx("nx-feedback-input-title") as HTMLInputElement;
    const detailsInput = byAx("nx-feedback-input-details") as HTMLTextAreaElement;
    expect(titleInput.value).toContain("TypeError");
    expect(titleInput.value).toContain("[REDACTED_KEY]");
    expect(titleInput.value).not.toContain("/Users/alice");
    expect(detailsInput.value).toContain("window_error");
    const categoryControl = byAx("nx-feedback-category-select") as HTMLInputElement;
    expect(categoryControl.value).toBe("崩溃报告");

    // Close modal and click "忽略" -> hides banner and clears unacked crash
    fireEvent.click(byAx("nx-feedback-btn-close"));
    await waitFor(() => {
      expect(queryByAx("nx-feedback-modal-dialog")).toBeNull();
    });
    fireEvent.click(byAx("nx-crash-btn-dismiss"));
    await waitFor(() => {
      expect(queryByAx("nx-crash-auto-prompt-banner")).toBeNull();
    });
    expect(getUnackedCrash()).toBeNull();
  });

  it("8. <AboutModal /> localizes transport modes (live_uds / loopback_wire) in zh-CN and en-US with default v0.3.0", () => {
    const { rerender } = render(
      <AboutModal
        open
        onClose={vi.fn()}
        locale="zh-CN"
        daemonVersion="0.3.0"
        transportMode="loopback_wire"
      />
    );

    const zhDialog = byAx("nx-about-modal-dialog");
    expect(within(zhDialog).getAllByText("v0.3.0").length).toBeGreaterThanOrEqual(1);
    expect(within(zhDialog).getByText("nexusd v0.3.0 · 本地演示")).toBeTruthy();
    expect(within(zhDialog).getByTitle("nexusd v0.3.0 · loopback_wire")).toBeTruthy();

    rerender(
      <AboutModal
        open
        onClose={vi.fn()}
        locale="en-US"
        daemonVersion="0.3.0"
        transportMode="live_uds"
      />
    );

    const enDialog = byAx("nx-about-modal-dialog");
    expect(within(enDialog).getByText("nexusd v0.3.0 · Live UDS")).toBeTruthy();
    expect(within(enDialog).getByTitle("nexusd v0.3.0 · live_uds")).toBeTruthy();

    rerender(
      <AboutModal
        open
        onClose={vi.fn()}
        locale="en-US"
        daemonVersion="0.3.0"
        transportMode="loopback_wire"
      />
    );
    const enPreviewDialog = byAx("nx-about-modal-dialog");
    expect(within(enPreviewDialog).getByText("nexusd v0.3.0 · Local Preview")).toBeTruthy();
    expect(enPreviewDialog.textContent).not.toContain("Loopback");
  });

  it("9. redactDiagnosticsText strips Slack xox*, Google AIza keys, password/client_secret/secret_key pairs, and Windows user paths", () => {
    const raw = [
      "slack_bot=xoxb-1234567890-abcdef123456",
      "slack_user=xoxp-9988776655-fedcba654321",
      "slack_app=xoxa-2-1122334455-zzzzzzzz",
      "slack_refresh=xoxr-5544332211-yyyyyyyy",
      "google=AIzaSyD-1234567890_abcdefGHIJKLMN",
      "PASSWORD=SuperSecretPass99&client_secret=cs_live_xyz987;SECRET_KEY=sk_val_4433",
      '{"password": "json_secret_value"}',
      "winPath=C:\\Users\\alice\\Documents\\nexus\\config.toml",
    ].join("\n");

    const redacted = redactDiagnosticsText(raw);

    expect(redacted).not.toContain("xoxb-1234567890-abcdef123456");
    expect(redacted).not.toContain("xoxp-9988776655-fedcba654321");
    expect(redacted).not.toContain("xoxa-2-1122334455-zzzzzzzz");
    expect(redacted).not.toContain("xoxr-5544332211-yyyyyyyy");
    expect(redacted).not.toContain("AIzaSyD-1234567890_abcdefGHIJKLMN");
    expect(redacted).not.toContain("SuperSecretPass99");
    expect(redacted).not.toContain("cs_live_xyz987");
    expect(redacted).not.toContain("sk_val_4433");
    expect(redacted).not.toContain("json_secret_value");
    expect(redacted).not.toContain("C:\\Users\\alice");

    expect(redacted).toContain("[REDACTED_SLACK_TOKEN]");
    expect(redacted).toContain("[REDACTED_GOOGLE_KEY]");
    expect(redacted).toContain("PASSWORD=[REDACTED]");
    expect(redacted).toContain("client_secret=[REDACTED]");
    expect(redacted).toContain("SECRET_KEY=[REDACTED]");
    expect(redacted).toContain('"password": "[REDACTED]"');
    expect(redacted).toContain("~\\Documents\\nexus\\config.toml");
  });

  it("10. <L1ApprovalModal /> renders complete semantic dialog structure, before/after diff columns, and decision controls", async () => {
    const onResolve = vi.fn(async () => {});
    const onDismissModal = vi.fn();
    const dict = DICTIONARIES["zh-CN"];

    const { container } = render(
      <L1ApprovalModal
        dict={dict}
        request={{
          approval_id: "appr_v022_01",
          session_id: "sess_v022",
          expected_state_rev: 1,
          risk_level: "l1_sensitive",
          title: "Approve shell command",
          summary: "Execute database schema migration script",
          diff_preview: "--- a/run.sh\n+++ b/run.sh\n-echo dry-run\n+cargo run --bin migrate",
          created_at_ms: Date.now(),
          expires_at_ms: null,
        }}
        onResolve={onResolve}
        onDismissModal={onDismissModal}
      />
    );

    const dialog = byAx("nx-approval-dialog-card");
    expect(dialog.tagName).toBe("DIALOG");
    expect(dialog.className).toContain("nx-approval-dialog");
    expect(dialog.getAttribute("style")).toBeNull();

    expect(container.querySelector(".nx-dialog-header")).toBeTruthy();
    expect(container.querySelector(".nx-dialog-badge-row")).toBeTruthy();
    expect(container.querySelector(".nx-l1-chip")?.textContent).toContain(dict.approval.badgeGate);
    expect(container.querySelector(".nx-origin-chip")?.textContent).toContain(
      dict.approval.badgeOrigin
    );
    expect(container.querySelector(".nx-dialog-title")?.textContent).toBe(
      dict.approval.titleShellCommand
    );
    expect(container.querySelector(".nx-dialog-summary")?.textContent).toBe(
      "Execute database schema migration script"
    );

    expect(container.querySelector(".nx-before-after-grid")).toBeTruthy();
    expect(container.querySelector(".nx-ba-col.is-before .nx-ba-val")?.textContent).toBe(
      "echo dry-run"
    );
    expect(container.querySelector(".nx-ba-col.is-after .nx-ba-val")?.textContent).toBe(
      "cargo run --bin migrate"
    );
    expect(container.querySelector(".nx-approval-diff-pre")?.textContent).toContain(
      "+cargo run --bin migrate"
    );
    expect(container.querySelector(".nx-dialog-footer .nx-dialog-decision-btns")).toBeTruthy();

    fireEvent.click(byAx("nx-approval-btn-approve-once"));
    expect(onResolve).toHaveBeenCalledWith("appr_v022_01", "approve_once");

    fireEvent.click(byAx("nx-approval-btn-deny"));
    expect(onResolve).toHaveBeenCalledWith("appr_v022_01", "deny");

    fireEvent.click(byAx("nx-approval-btn-approve-session"));
    expect(onResolve).toHaveBeenCalledWith("appr_v022_01", "approve_for_session");

    fireEvent.click(byAx("nx-approval-btn-close"));
    expect(onDismissModal).toHaveBeenCalledTimes(1);
  });
});
