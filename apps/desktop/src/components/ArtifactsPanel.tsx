import React, { useMemo, useState } from "react";
import {
  Check,
  Code2,
  Copy,
  Download,
  ExternalLink,
  Eye,
  FileCode2,
  FileDiff,
  FileText,
  GitBranch,
  Globe,
  Image as ImageIcon,
  Plus,
} from "lucide-react";
import { axProps } from "../lib/axContract";
import type { Dictionary } from "../lib/i18n";
import {
  extractUnifiedDiffPath,
  highlightCodeLine,
  highlightUnifiedDiffLine,
} from "../lib/syntaxHighlight";
import type { ArtifactKind, ArtifactRecord } from "../lib/wireProtocol";
import { GlassSelect } from "./GlassSelect";

export interface ArtifactsPanelProps {
  dict: Dictionary;
  artifacts: ArtifactRecord[];
  selectedArtifactId: string | null;
  onSelectArtifact: (artifactId: string) => void;
  onCreateArtifact: (
    title: string,
    kind: ArtifactKind,
    language: string | null,
    content: string
  ) => Promise<void>;
  onOpenHtmlInPreview: (artifact: ArtifactRecord) => void;
}

const ARTIFACT_KINDS: ReadonlyArray<ArtifactKind> = [
  "markdown",
  "html",
  "mermaid",
  "code",
  "image",
  "diff",
];

function kindIcon(kind: ArtifactKind) {
  switch (kind) {
    case "markdown":
      return <FileText size={12} strokeWidth={1.75} aria-hidden="true" />;
    case "html":
      return <Globe size={12} strokeWidth={1.75} aria-hidden="true" />;
    case "mermaid":
      return <GitBranch size={12} strokeWidth={1.75} aria-hidden="true" />;
    case "code":
      return <FileCode2 size={12} strokeWidth={1.75} aria-hidden="true" />;
    case "image":
      return <ImageIcon size={12} strokeWidth={1.75} aria-hidden="true" />;
    case "diff":
      return <FileDiff size={12} strokeWidth={1.75} aria-hidden="true" />;
  }
}

/** Parses simple Mermaid edges (`A --> B` or `A[Label] --> B[Label]`) into a crisp offline SVG preview. */
function renderMermaidPreviewSvg(source: string): React.ReactNode {
  const edges: Array<{ from: string; to: string }> = [];
  const nodesOrder: string[] = [];
  const labelMap = new Map<string, string>();
  const registerNode = (raw: string) => {
    const m = /^([A-Za-z0-9_-]+)(?:\["?([^"\]]+)"?\])?/.exec(raw.trim());
    const id = m ? m[1] : raw.trim();
    const label = m?.[2] ?? id;
    if (!labelMap.has(id)) {
      labelMap.set(id, label);
      nodesOrder.push(id);
    }
    return id;
  };

  for (const line of source.split("\n")) {
    const arrowMatch = /([^;\n]+?)\s*(?:-->|==>|-.->|->)\s*([^;\n]+)/.exec(line.trim());
    if (arrowMatch) {
      const from = registerNode(arrowMatch[1]);
      const to = registerNode(arrowMatch[2]);
      edges.push({ from, to });
    }
  }

  if (nodesOrder.length === 0) {
    return (
      <div className="nx-mermaid-fallback">
        <pre className="nx-code-pre">
          <code>{source}</code>
        </pre>
      </div>
    );
  }

  const nodeW = 128;
  const nodeH = 38;
  const gapX = 48;
  const width = Math.max(320, nodesOrder.length * (nodeW + gapX) + 32);
  const height = 110;
  const pos = new Map<string, { x: number; y: number }>();
  nodesOrder.forEach((id, idx) => {
    pos.set(id, { x: 24 + idx * (nodeW + gapX), y: 36 });
  });

  return (
    <div className="nx-mermaid-preview-canvas">
      <svg
        viewBox={`0 0 ${width} ${height}`}
        className="nx-mermaid-svg"
        role="img"
        aria-label="Mermaid diagram preview"
      >
        <defs>
          <marker
            id="nx-arrow"
            markerWidth="8"
            markerHeight="8"
            refX="7"
            refY="3.5"
            orient="auto"
          >
            <polygon points="0 0, 8 3.5, 0 7" fill="var(--nx-accent)" />
          </marker>
        </defs>
        {edges.map((e, i) => {
          const p1 = pos.get(e.from);
          const p2 = pos.get(e.to);
          if (!p1 || !p2) return null;
          return (
            <line
              key={i}
              x1={p1.x + nodeW}
              y1={p1.y + nodeH / 2}
              x2={p2.x - 4}
              y2={p2.y + nodeH / 2}
              stroke="var(--nx-accent)"
              strokeWidth="1.5"
              markerEnd="url(#nx-arrow)"
            />
          );
        })}
        {nodesOrder.map((id) => {
          const p = pos.get(id)!;
          return (
            <g key={id} transform={`translate(${p.x}, ${p.y})`}>
              <rect
                width={nodeW}
                height={nodeH}
                rx="8"
                fill="var(--nx-surface-elevated)"
                stroke="var(--nx-border-strong)"
                strokeWidth="1"
              />
              <text
                x={nodeW / 2}
                y={nodeH / 2 + 4}
                textAnchor="middle"
                fill="var(--nx-fg-primary)"
                fontSize="11.5"
                fontFamily="var(--nx-font-mono)"
              >
                {(labelMap.get(id) ?? id).slice(0, 16)}
              </text>
            </g>
          );
        })}
      </svg>
    </div>
  );
}

/** Sanitized React Markdown renderer (zero `dangerouslySetInnerHTML`). */
function renderSanitizedMarkdown(content: string): React.ReactNode {
  return (
    <div className="nx-artifact-markdown">
      {content.split("\n").map((line, i) => {
        const t = line.trim();
        if (!t) return <div key={i} className="nx-prose-gap" />;
        if (t.startsWith("### ")) return <h4 key={i}>{t.slice(4)}</h4>;
        if (t.startsWith("## ")) return <h3 key={i}>{t.slice(3)}</h3>;
        if (t.startsWith("# ")) return <h2 key={i}>{t.slice(2)}</h2>;
        if (t.startsWith("- ") || t.startsWith("* ")) {
          return (
            <div key={i} className="nx-prose-li">
              <span className="nx-prose-bullet">•</span>
              <span>{t.slice(2)}</span>
            </div>
          );
        }
        return <p key={i}>{line}</p>;
      })}
    </div>
  );
}

function renderUnifiedDiffLines(content: string): React.ReactNode {
  const filePath = extractUnifiedDiffPath(content);
  return (
    <pre className="nx-unified-diff-pre">
      {content.split("\n").map((line, idx) => {
        const highlighted = highlightUnifiedDiffLine(line, filePath);
        const cls = highlighted.kind === "add"
          ? "is-add"
          : highlighted.kind === "del"
            ? "is-del"
            : highlighted.kind === "hunk"
              ? "is-hunk"
              : highlighted.kind === "meta"
                ? "is-meta"
                : "is-ctx";
        return (
          <div key={idx} className={`nx-udiff-line ${cls}`}>
            <span className="nx-diff-prefix" aria-hidden="true">{highlighted.kind === "add" || highlighted.kind === "del" || highlighted.kind === "context" ? highlighted.prefix : ""}</span>
            <code className="nx-diff-line-content">{highlighted.highlightedContent || " "}</code>
          </div>
        );
      })}
    </pre>
  );
}

export const ArtifactsPanel: React.FC<ArtifactsPanelProps> = ({
  dict,
  artifacts,
  selectedArtifactId,
  onSelectArtifact,
  onCreateArtifact,
  onOpenHtmlInPreview,
}) => {
  const [creating, setCreating] = useState(false);
  const [draftTitle, setDraftTitle] = useState("");
  const [draftKind, setDraftKind] = useState<ArtifactKind>("markdown");
  const [draftLang, setDraftLang] = useState("typescript");
  const [draftContent, setDraftContent] = useState("");
  const [viewMode, setViewMode] = useState<"preview" | "source">("preview");
  const [copied, setCopied] = useState(false);

  const activeArtifact = useMemo(() => {
    if (artifacts.length === 0) return null;
    return artifacts.find((a) => a.artifact_id === selectedArtifactId) ?? artifacts[0];
  }, [artifacts, selectedArtifactId]);

  const handleCreateSubmit = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!draftTitle.trim() || !draftContent.trim()) return;
    await onCreateArtifact(
      draftTitle.trim(),
      draftKind,
      draftKind === "code" ? draftLang.trim() || "text" : draftKind,
      draftContent
    );
    setDraftTitle("");
    setDraftContent("");
    setCreating(false);
  };

  const handleCopy = () => {
    if (!activeArtifact) return;
    if (typeof navigator !== "undefined" && navigator.clipboard?.writeText) {
      void navigator.clipboard.writeText(activeArtifact.content).catch(() => {});
    }
    setCopied(true);
    window.setTimeout(() => setCopied(false), 1500);
  };

  const handleExport = () => {
    if (!activeArtifact || typeof document === "undefined") return;
    const ext =
      activeArtifact.kind === "html"
        ? "html"
        : activeArtifact.kind === "mermaid"
          ? "mmd"
          : activeArtifact.kind === "diff"
            ? "diff"
            : activeArtifact.kind === "code"
              ? activeArtifact.language || "txt"
              : "md";
    const blob = new Blob([activeArtifact.content], { type: "text/plain;charset=utf-8" });
    const url = URL.createObjectURL(blob);
    const a = document.createElement("a");
    a.href = url;
    a.download = `${activeArtifact.title.replace(/[^a-zA-Z0-9\u4e00-\u9fa5_-]+/g, "_")}.${ext}`;
    a.click();
    URL.revokeObjectURL(url);
  };

  return (
    <div className="nx-artifacts-panel" {...axProps("nx-inspector-artifacts-pane", dict.inspector.tabArtifacts)}>
      <div className="nx-pane-toolbar">
        <span className="nx-pane-toolbar-title">
          {dict.inspector.tabArtifacts} ({artifacts.length})
        </span>
        <button
          type="button"
          className="nx-mini-btn"
          onClick={() => setCreating((v) => !v)}
          {...axProps("nx-artifacts-btn-new", dict.inspector.artifactsNewBtn)}
        >
          <Plus size={12} strokeWidth={1.8} aria-hidden="true" />
          <span>{dict.inspector.artifactsNewBtn.replace(/^\+\s*/, "")}</span>
        </button>
      </div>

      {creating && (
        <form className="nx-artifact-creator" onSubmit={(e) => void handleCreateSubmit(e)}>
          <div className="nx-artifact-creator-row">
            <input
              type="text"
              value={draftTitle}
              placeholder={dict.inspector.artifactsTitlePlaceholder}
              className="nx-text-input"
              onChange={(e) => setDraftTitle(e.target.value)}
              {...axProps("nx-artifacts-input-title", dict.inspector.artifactsTitlePlaceholder)}
            />
            <GlassSelect
              value={draftKind}
              options={ARTIFACT_KINDS.map((k) => ({
                value: k,
                label: dict.inspector.artifactKinds[k],
              }))}
              onChange={(next) => setDraftKind(next as ArtifactKind)}
              className="nx-compact-select"
              size="sm"
              {...axProps("nx-artifacts-select-kind", dict.inspector.tabArtifacts)}
            />
          </div>
          {draftKind === "code" && (
            <input
              type="text"
              value={draftLang}
              placeholder="typescript / rust / python"
              className="nx-text-input"
              onChange={(e) => setDraftLang(e.target.value)}
            />
          )}
          <textarea
            rows={5}
            value={draftContent}
            placeholder={dict.inspector.artifactsContentPlaceholder}
            className="nx-artifact-textarea"
            onChange={(e) => setDraftContent(e.target.value)}
            {...axProps("nx-artifacts-input-content", dict.inspector.artifactsContentPlaceholder)}
          />
          <div className="nx-artifact-creator-actions">
            <button
              type="button"
              className="nx-mini-btn"
              onClick={() => setCreating(false)}
            >
              {dict.inspector.artifactsCancel}
            </button>
            <button
              type="submit"
              className="nx-primary-btn"
              {...axProps("nx-artifacts-btn-confirm", dict.inspector.artifactsCreateConfirm)}
            >
              {dict.inspector.artifactsCreateConfirm}
            </button>
          </div>
        </form>
      )}

      {artifacts.length === 0 ? (
        <div className="nx-inspector-empty">
          <p className="nx-inspector-empty-title">{dict.inspector.artifactsEmptyTitle}</p>
          <p className="nx-inspector-empty-sub">{dict.inspector.artifactsEmptySub}</p>
        </div>
      ) : (
        <>
          <div className="nx-artifact-chips" role="tablist">
            {artifacts.map((art) => {
              const selected = activeArtifact?.artifact_id === art.artifact_id;
              return (
                <button
                  key={art.artifact_id}
                  type="button"
                  role="tab"
                  aria-selected={selected}
                  className={`nx-artifact-chip ${selected ? "is-selected" : ""}`}
                  onClick={() => onSelectArtifact(art.artifact_id)}
                >
                  {kindIcon(art.kind)}
                  <span className="nx-artifact-chip-title">{art.title}</span>
                </button>
              );
            })}
          </div>

          {activeArtifact && (
            <div className="nx-artifact-stage">
              <div className="nx-artifact-stage-bar">
                <div className="nx-artifact-stage-meta">
                  <span className="nx-rwi-pill is-muted">
                    {dict.inspector.artifactKinds[activeArtifact.kind]}
                  </span>
                  <span className="nx-artifact-stage-title">{activeArtifact.title}</span>
                </div>

                <div className="nx-artifact-stage-actions">
                  {(activeArtifact.kind === "mermaid" || activeArtifact.kind === "html") && (
                    <button
                      type="button"
                      className="nx-mini-btn"
                      onClick={() => setViewMode((m) => (m === "preview" ? "source" : "preview"))}
                    >
                      {viewMode === "preview" ? (
                        <>
                          <Code2 size={11} aria-hidden="true" />
                          <span>{dict.inspector.artifactsSourceToggle}</span>
                        </>
                      ) : (
                        <>
                          <Eye size={11} aria-hidden="true" />
                          <span>{dict.inspector.artifactsPreviewToggle}</span>
                        </>
                      )}
                    </button>
                  )}

                  {activeArtifact.kind === "html" && (
                    <button
                      type="button"
                      className="nx-mini-btn"
                      onClick={() => onOpenHtmlInPreview(activeArtifact)}
                      {...axProps("nx-artifacts-btn-open-preview", dict.inspector.artifactsOpenInPreview)}
                    >
                      <ExternalLink size={11} aria-hidden="true" />
                      <span>{dict.inspector.artifactsOpenInPreview}</span>
                    </button>
                  )}

                  <button type="button" className="nx-mini-btn" onClick={handleCopy}>
                    {copied ? <Check size={11} aria-hidden="true" /> : <Copy size={11} aria-hidden="true" />}
                    <span>{dict.inspector.artifactsCopy}</span>
                  </button>

                  <button type="button" className="nx-mini-btn" onClick={handleExport}>
                    <Download size={11} aria-hidden="true" />
                    <span>{dict.inspector.artifactsExport}</span>
                  </button>
                </div>
              </div>

              <div className="nx-artifact-viewer">
                {activeArtifact.kind === "html" && viewMode === "preview" ? (
                  <iframe
                    title={activeArtifact.title}
                    sandbox="allow-scripts"
                    srcDoc={activeArtifact.content}
                    className="nx-artifact-iframe"
                  />
                ) : activeArtifact.kind === "mermaid" && viewMode === "preview" ? (
                  renderMermaidPreviewSvg(activeArtifact.content)
                ) : activeArtifact.kind === "markdown" ? (
                  renderSanitizedMarkdown(activeArtifact.content)
                ) : activeArtifact.kind === "diff" ? (
                  renderUnifiedDiffLines(activeArtifact.content)
                ) : activeArtifact.kind === "image" ? (
                  <div className="nx-artifact-image-wrap">
                    <img
                      src={activeArtifact.content}
                      alt={activeArtifact.title}
                      className="nx-artifact-image"
                    />
                  </div>
                ) : (
                  <pre className="nx-code-pre">
                    <code>
                      {activeArtifact.content.split("\n").map((line, idx) => (
                        <div key={idx} className="nx-code-line">
                          {highlightCodeLine(line, activeArtifact.language ?? activeArtifact.title)}
                        </div>
                      ))}
                    </code>
                  </pre>
                )}
              </div>
            </div>
          )}
        </>
      )}
    </div>
  );
};
