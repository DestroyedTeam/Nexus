import { createRef } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, render } from "@testing-library/react";
import { ArtifactsPanel } from "../components/ArtifactsPanel";
import { FilePreviewPane } from "../components/FilePreviewPane";
import { InspectorDrawer, type InspectorDrawerProps } from "../components/InspectorDrawer";
import { L1ApprovalModal } from "../components/L1ApprovalModal";
import { VirtualizedDiffPanel } from "../components/VirtualizedDiffPanel";
import { DICTIONARIES } from "../lib/i18n";
import {
  detectLanguageFromPath,
  highlightCodeToHtml,
  highlightUnifiedDiffLine,
} from "../lib/syntaxHighlight";
import type { ArtifactRecord, StagedDiffBatchSummary, StagedFileDiff } from "../lib/wireProtocol";

const dict = DICTIONARIES["en-US"];
const diffFile: StagedFileDiff = {
  fileKey: "batch:src/main.rs",
  path: "src/main.rs",
  preBlake3: "before",
  postBlake3: "after",
  additions: 1,
  deletions: 1,
  lspStatus: "ok",
  hunks: [{
    hunkId: "h1",
    header: "@@ -1,1 +1,1 @@",
    riskNote: "",
    disposition: "pending",
    lines: [
      { rowId: "old", kind: "del", oldLine: 1, newLine: null, hashlineTag: "", content: "let old = 1;" },
      { rowId: "new", kind: "add", oldLine: null, newLine: 1, hashlineTag: "", content: "let new = 2;" },
    ],
  }],
};

const batch: StagedDiffBatchSummary = {
  batch_id: "batch",
  session_id: "session",
  label: "Rust change",
  rollback_available: true,
  created_at_ms: 1,
  files: [{
    path: "src/main.rs",
    before_sha256: "before",
    after_sha256: "after",
    unified_diff: [
      "--- a/src/main.rs",
      "+++ b/src/main.rs",
      "@@ -1,1 +1,1 @@",
      "-let old = 1;",
      "+let new = 2;",
    ].join("\n"),
    added_lines: 1,
    removed_lines: 1,
  }],
};

afterEach(cleanup);

describe("v0.2.5 unified offline syntax highlighting", () => {
  it("detects all requested code/config/script path families offline", () => {
    expect(detectLanguageFromPath("src/lib.rs")).toBe("rust");
    expect(detectLanguageFromPath("Cargo.toml")).toBe("ini");
    expect(detectLanguageFromPath("config.yaml")).toBe("yaml");
    expect(detectLanguageFromPath(".env.local")).toBe("ini");
    expect(detectLanguageFromPath("Dockerfile")).toBe("dockerfile");
    expect(detectLanguageFromPath("scripts/build.sh")).toBe("bash");
    expect(detectLanguageFromPath("src/App.tsx")).toBe("typescript");
    for (const [source, language] of [
      ["fn main() { let answer: i32 = 42; }", "rust"],
      ["[package]\nname = \"nexus\"", "toml"],
      ["services:\n  app:\n    image: nexus", "yaml"],
      ["NEXUS_ENV=local # offline", ".env"],
      ["FROM node:22\nRUN npm test", "Dockerfile"],
      ["#!/usr/bin/env bash\necho \"offline\"", "sh"],
      ["const view: React.FC = () => <main />", "tsx"],
    ] as const) {
      expect(highlightCodeToHtml(source, language)).toMatch(/hljs-/);
    }
  });

  it("highlights diff content with the target file language, not diff colors", () => {
    const line = highlightUnifiedDiffLine('+let answer: i32 = 42;', "src/main.rs");
    expect(line.kind).toBe("add");
    expect(line.prefix).toBe("+");
    expect(line.highlightedContent).toBeTruthy();
  });

  it("leaves malformed numeric HTML entities literal instead of throwing RangeError", () => {
    expect(() => highlightCodeToHtml("const malformed = '&#99999999;'", "typescript")).not.toThrow();
  });

  it("renders syntax tokens in VirtualizedDiffPanel, InspectorDrawer, ArtifactsPanel, L1ApprovalModal, and FilePreviewPane", () => {
    const onHunkDecision = vi.fn();
    const virtualized = render(
      <VirtualizedDiffPanel dict={dict} files={[diffFile]} onHunkDecision={onHunkDecision} />
    );
    expect(virtualized.container.querySelectorAll(".hljs-keyword").length).toBeGreaterThan(0);
    virtualized.unmount();

    const inspectorProps: InspectorDrawerProps = {
      open: true,
      widthPx: 460,
      activeTab: "diff",
      dict,
      resolvedTheme: "dark",
      artifacts: [],
      selectedArtifactId: null,
      previewArtifact: null,
      stagedBatches: [batch],
      diffs: [],
      rwiStatus: null,
      graphTransitions: [],
      subAgentRuns: [],
      liveSubAgents: [],
      backgroundTasks: [],
      annotations: [],
      providerHealth: [],
      totalCostUsd: 0,
      terminalRef: createRef(),
      terminalTabs: [],
      activePtyId: null,
      onSelectTab: vi.fn(),
      onClose: vi.fn(),
      onSelectArtifact: vi.fn(),
      onCreateArtifact: vi.fn().mockResolvedValue(undefined),
      onOpenHtmlInPreview: vi.fn(),
      onClearPreviewArtifact: vi.fn(),
      onRollbackDiffBatch: vi.fn().mockResolvedValue(undefined),
      onHunkDecision,
      onPtyStdin: vi.fn(),
      onSelectPty: vi.fn(),
      onCreatePty: vi.fn(),
      onClosePty: vi.fn(),
      onRefreshRwi: vi.fn(),
      onEmergencyStopRwi: vi.fn(),
      onRefreshHealth: vi.fn(),
      onRefreshTasks: vi.fn(),
      onKillBackgroundTask: vi.fn().mockResolvedValue(undefined),
      onMessageSubAgent: vi.fn().mockResolvedValue(undefined),
      onKillSubAgent: vi.fn().mockResolvedValue(undefined),
      onUpsertAnnotation: vi.fn().mockResolvedValue(undefined),
      onDeleteAnnotation: vi.fn().mockResolvedValue(undefined),
      onOpenFilePreview: vi.fn(),
    };
    const inspector = render(<InspectorDrawer {...inspectorProps} />);
    expect(inspector.container.querySelectorAll(".nx-udiff-line .hljs-keyword").length).toBeGreaterThan(0);
    inspector.unmount();

    const artifact: ArtifactRecord = {
      artifact_id: "artifact",
      session_id: "session",
      title: "main.rs diff",
      kind: "diff",
      language: "diff",
      content: batch.files[0].unified_diff,
      created_at_ms: 1,
      updated_at_ms: 1,
    };
    const artifacts = render(
      <ArtifactsPanel
        dict={dict}
        artifacts={[artifact]}
        selectedArtifactId={artifact.artifact_id}
        onSelectArtifact={vi.fn()}
        onCreateArtifact={vi.fn().mockResolvedValue(undefined)}
        onOpenHtmlInPreview={vi.fn()}
      />
    );
    expect(artifacts.container.querySelectorAll(".nx-udiff-line .hljs-keyword").length).toBeGreaterThan(0);
    artifacts.unmount();

    const approval = render(
      <L1ApprovalModal
        dict={dict}
        request={{
          approval_id: "approval",
          session_id: "session",
          expected_state_rev: 1,
          risk_level: "l1_sensitive",
          title: "Approve file edit",
          summary: "Update Rust source",
          diff_preview: batch.files[0].unified_diff,
          created_at_ms: 1,
          expires_at_ms: null,
        }}
        onResolve={vi.fn().mockResolvedValue(undefined)}
        onDismissModal={vi.fn()}
      />
    );
    expect(approval.container.querySelectorAll(".nx-approval-diff-pre .hljs-keyword").length).toBeGreaterThan(0);
    approval.unmount();

    const preview = render(
      <FilePreviewPane
        dict={dict}
        filePath="src/App.tsx"
        content={'const App: React.FC = () => <main className="app" />;'}
      />
    );
    expect(preview.container.querySelectorAll(".nx-file-line .hljs-keyword").length).toBeGreaterThan(0);
    preview.unmount();

    // Regression: highlight.js encodes single quotes as &#x27;; must decode cleanly without raw entities.
    const rustPreview = render(
      <FilePreviewPane
        dict={dict}
        filePath="crates/nexus-cli/src/cli.rs"
        content={"#[arg(short = 'p', long)]\npub project: Option<String>, // &lt;kept&gt;"}
      />
    );
    expect(rustPreview.container.textContent).toContain("short = 'p'");
    expect(rustPreview.container.textContent).not.toContain("&#x27;");
    expect(rustPreview.container.textContent).toContain("&lt;kept&gt;");
  });
});
