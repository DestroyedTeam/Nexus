import React, { useEffect, useMemo, useRef, useState } from "react";
import {
  AlertCircle,
  Check,
  ClipboardCopy,
  Code2,
  Copy,
  ExternalLink,
  Eye,
  FileCode2,
  FileText,
  Hash,
  Loader2,
  RefreshCw,
  WrapText,
  X,
} from "lucide-react";
import { axProps } from "../lib/axContract";
import type { Dictionary } from "../lib/i18n";
import {
  detectLanguageFromPath as detectSyntaxLanguageFromPath,
  highlightCodeLineTokens,
  normalizeLanguageAlias,
} from "../lib/syntaxHighlight";

export type CodeLanguage = string;

export type SyntaxTokenKind = string;

export interface SyntaxToken {
  kind: SyntaxTokenKind;
  text: string;
}

export function normalizeCodeLang(raw?: string | null): CodeLanguage {
  return normalizeLanguageAlias(raw) ?? "plain";
}

export function detectLanguageFromPath(filePath?: string | null): CodeLanguage {
  return detectSyntaxLanguageFromPath(filePath) ?? "plain";
}

export function formatCodeLangLabel(lang: CodeLanguage, raw?: string | null): string {
  const normalized = normalizeLanguageAlias(lang) ?? lang;
  const labels: Record<string, string> = {
    rust: "Rust",
    typescript: raw?.toLowerCase() === "tsx" ? "TSX" : "TypeScript",
    javascript: raw?.toLowerCase() === "jsx" ? "JSX" : "JavaScript",
    python: "Python",
    go: "Go",
    swift: "Swift",
    c: "C",
    cpp: "C++",
    csharp: "C#",
    kotlin: "Kotlin",
    ruby: "Ruby",
    php: "PHP",
    sql: "SQL",
    graphql: "GraphQL",
    css: "CSS",
    scss: "SCSS",
    less: "Less",
    markdown: "Markdown",
    json: "JSON",
    ini: "TOML / INI",
    yaml: "YAML",
    xml: "XML",
    dockerfile: "Dockerfile",
    makefile: "Makefile",
    nginx: "Nginx",
    properties: "Properties",
    bash: "Shell",
    powershell: "PowerShell",
    dos: "Batch",
    diff: "Diff",
    text: "Text",
    plain: "Text",
  };
  return labels[normalized] ?? (raw?.trim() || "Text").toUpperCase();
}

export function highlightCodeLines(source: string, lang: CodeLanguage): SyntaxToken[][] {
  return source.split("\n").map((line) =>
    highlightCodeLineTokens(line, lang).map((token) => ({
      kind: token.kind === "plain" ? "plain" : token.kind.replace(/^hljs-/, ""),
      text: token.text,
    }))
  );
}

export const HighlightedTokenLine: React.FC<{ tokens: SyntaxToken[] }> = React.memo(({ tokens }) => {
  if (tokens.length === 0) return <>{"\n"}</>;
  return (
    <>
      {tokens.map((tok, i) =>
        tok.kind === "plain" ? (
          <React.Fragment key={i}>{tok.text}</React.Fragment>
        ) : (
          <span key={i} className={`hljs-${tok.kind} nx-hl-${tok.kind}`}>
            {tok.text}
          </span>
        )
      )}
    </>
  );
});

export interface FilePreviewPaneProps {
  dict: Dictionary;
  filePath: string | null;
  content?: string | null;
  language?: string | null;
  targetLine?: number | null;
  loading?: boolean;
  error?: string | null;
  truncated?: boolean;
  totalLines?: number | null;
  onClose?: () => void;
  onReload?: () => void;
  onOpenUrlPreview?: (url: string) => void;
  onOpenFilePreview?: (filePath: string, line?: number) => void;
}

interface PreviewMdBlock {
  type: "prose" | "code";
  lang?: string;
  body: string;
}

function parsePreviewMarkdown(raw: string): PreviewMdBlock[] {
  const blocks: PreviewMdBlock[] = [];
  const fenceRe = /```([a-zA-Z0-9_-]*)\n([\s\S]*?)```/g;
  let last = 0;
  let m: RegExpExecArray | null = null;
  while ((m = fenceRe.exec(raw)) !== null) {
    if (m.index > last) {
      blocks.push({ type: "prose", body: raw.slice(last, m.index) });
    }
    blocks.push({ type: "code", lang: m[1] || "plain", body: m[2].replace(/\n$/, "") });
    last = fenceRe.lastIndex;
  }
  if (last < raw.length) {
    blocks.push({ type: "prose", body: raw.slice(last) });
  }
  return blocks;
}

export const FilePreviewPane: React.FC<FilePreviewPaneProps> = ({
  dict,
  filePath,
  content,
  language,
  targetLine = null,
  loading = false,
  error = null,
  truncated = false,
  totalLines = null,
  onClose,
  onReload,
  onOpenUrlPreview,
}) => {
  const resolvedLang = useMemo(
    () => (language ? normalizeCodeLang(language) : detectLanguageFromPath(filePath)),
    [language, filePath]
  );
  const isMarkdown = resolvedLang === "markdown";
  const isEn = dict.filePreview.copyPathBtn === "Copy Path";
  const [viewMode, setViewMode] = useState<"source" | "preview">("source");
  const [softWrap, setSoftWrap] = useState(false);
  const [copiedPath, setCopiedPath] = useState(false);
  const [copiedContent, setCopiedContent] = useState(false);
  const targetRowRef = useRef<HTMLDivElement | null>(null);

  useEffect(() => {
    setViewMode(isMarkdown && !targetLine ? "preview" : "source");
  }, [filePath, isMarkdown, targetLine]);

  useEffect(() => {
    if (!targetLine || viewMode !== "source" || loading || error) return;
    const node = targetRowRef.current;
    if (node && typeof node.scrollIntoView === "function") {
      node.scrollIntoView({ behavior: "smooth", block: "center" });
    }
  }, [filePath, targetLine, viewMode, loading, error, content]);

  const highlightedLines = useMemo(() => {
    if (!content) return [];
    return highlightCodeLines(content, resolvedLang);
  }, [content, resolvedLang]);

  const mdBlocks = useMemo(() => {
    if (!content || !isMarkdown || viewMode !== "preview") return [];
    return parsePreviewMarkdown(content);
  }, [content, isMarkdown, viewMode]);

  const fileName = useMemo(() => {
    if (!filePath) return "";
    return filePath.split(/[\\/]/).filter(Boolean).pop() ?? filePath;
  }, [filePath]);

  const langBadgeLabel = formatCodeLangLabel(resolvedLang, language);
  const lineCount = totalLines ?? highlightedLines.length;

  const handleCopyPath = () => {
    if (!filePath) return;
    const text = targetLine ? `${filePath}:${targetLine}` : filePath;
    if (typeof navigator !== "undefined" && navigator.clipboard?.writeText) {
      void navigator.clipboard.writeText(text).catch(() => {});
    }
    setCopiedPath(true);
    window.setTimeout(() => setCopiedPath(false), 1500);
  };

  const handleCopyContent = () => {
    if (!content) return;
    if (typeof navigator !== "undefined" && navigator.clipboard?.writeText) {
      void navigator.clipboard.writeText(content).catch(() => {});
    }
    setCopiedContent(true);
    window.setTimeout(() => setCopiedContent(false), 1500);
  };

  const renderMarkdownInline = (text: string): React.ReactNode[] => {
    const out: React.ReactNode[] = [];
    const re = /(`[^`\n]+`|\[[^\]]+\]\((https?:\/\/[^)\s]+)\)|https?:\/\/[^\s)<>]+|\*\*[^*\n]+\*\*)/g;
    let last = 0;
    let m: RegExpExecArray | null = null;
    let key = 0;
    while ((m = re.exec(text)) !== null) {
      if (m.index > last) out.push(text.slice(last, m.index));
      const tok = m[0];
      if (tok.startsWith("`")) {
        out.push(
          <code key={`mc-${key++}`} className="nx-inline-code">
            {tok.slice(1, -1)}
          </code>
        );
      } else if (tok.startsWith("**")) {
        out.push(<strong key={`mb-${key++}`}>{tok.slice(2, -2)}</strong>);
      } else if (tok.startsWith("[")) {
        const label = tok.slice(1, tok.indexOf("]"));
        const url = m[2];
        out.push(
          <a
            key={`ml-${key++}`}
            href={url}
            className="nx-inline-link"
            rel="noopener noreferrer"
            onClick={(e) => {
              if (onOpenUrlPreview) {
                e.preventDefault();
                onOpenUrlPreview(url);
              }
            }}
          >
            <span>{label}</span>
            <ExternalLink size={11} strokeWidth={1.9} aria-hidden="true" />
          </a>
        );
      } else {
        out.push(
          <a
            key={`mu-${key++}`}
            href={tok}
            className="nx-inline-link"
            rel="noopener noreferrer"
            onClick={(e) => {
              if (onOpenUrlPreview) {
                e.preventDefault();
                onOpenUrlPreview(tok);
              }
            }}
          >
            <span>{tok}</span>
            <ExternalLink size={11} strokeWidth={1.9} aria-hidden="true" />
          </a>
        );
      }
      last = re.lastIndex;
    }
    if (last < text.length) out.push(text.slice(last));
    return out;
  };

  const softWrapTitle = isEn
    ? softWrap
      ? "Disable soft wrap"
      : "Enable soft wrap"
    : softWrap
      ? "关闭软换行"
      : "开启软换行";

  return (
    <section
      className="nx-file-preview"
      {...axProps("nx-file-preview-pane", dict.filePreview.regionAria)}
    >
      <header
        className="nx-file-preview-header is-two-row"
        style={{
          display: "flex",
          flexDirection: "column",
          alignItems: "stretch",
          gap: "6px",
        }}
      >
        {/* Row 1: File icon + full filename (never squashed into A..) + language & #L line badges */}
        <div
          className="nx-file-preview-row-primary"
          style={{
            display: "flex",
            alignItems: "center",
            justifyContent: "space-between",
            gap: "8px",
            minWidth: 0,
            width: "100%",
          }}
        >
          <div
            className="nx-file-preview-ident"
            style={{
              display: "flex",
              alignItems: "center",
              gap: "8px",
              minWidth: 0,
              flex: 1,
            }}
          >
            <span className="nx-file-preview-icon" aria-hidden="true">
              {isMarkdown ? (
                <FileText size={14} strokeWidth={1.85} />
              ) : (
                <FileCode2 size={14} strokeWidth={1.85} />
              )}
            </span>
            <span
              className="nx-file-preview-name"
              title={filePath ?? undefined}
              style={{
                minWidth: 0,
                flex: 1,
                overflow: "hidden",
                textOverflow: "ellipsis",
                whiteSpace: "nowrap",
              }}
            >
              {fileName || dict.filePreview.regionAria}
            </span>
          </div>

          <div
            className="nx-file-preview-badges"
            style={{
              display: "inline-flex",
              alignItems: "center",
              gap: "5px",
              flexShrink: 0,
            }}
          >
            {filePath && <span className="nx-file-preview-lang-pill">{langBadgeLabel}</span>}
            {targetLine ? (
              <span className="nx-file-preview-line-pill">
                <Hash size={10} strokeWidth={2.2} aria-hidden="true" />
                <span>L{targetLine}</span>
              </span>
            ) : null}
            {filePath && isMarkdown && !loading && !error && (
              <div className="nx-file-preview-mode-group" role="group">
                <button
                  type="button"
                  className={`nx-mini-btn ${viewMode === "preview" ? "is-active" : ""}`}
                  aria-pressed={viewMode === "preview"}
                  title={dict.filePreview.modePreview}
                  onClick={() => setViewMode("preview")}
                >
                  <Eye size={12} strokeWidth={1.85} aria-hidden="true" />
                  <span>{dict.filePreview.modePreview}</span>
                </button>
                <button
                  type="button"
                  className={`nx-mini-btn ${viewMode === "source" ? "is-active" : ""}`}
                  aria-pressed={viewMode === "source"}
                  title={dict.filePreview.modeSource}
                  onClick={() => setViewMode("source")}
                >
                  <Code2 size={12} strokeWidth={1.85} aria-hidden="true" />
                  <span>{dict.filePreview.modeSource}</span>
                </button>
              </div>
            )}
          </div>
        </div>

        {/* Row 2: Full relative path + compact icon action group with tooltips */}
        <div
          className="nx-file-preview-row-secondary"
          style={{
            display: "flex",
            alignItems: "center",
            justifyContent: "space-between",
            gap: "8px",
            minWidth: 0,
            width: "100%",
          }}
        >
          <div
            className="nx-file-preview-path"
            title={filePath ?? undefined}
            style={{ minWidth: 0, flex: 1 }}
          >
            {filePath ?? ""}
          </div>

          <div
            className="nx-file-preview-actions"
            style={{
              display: "inline-flex",
              alignItems: "center",
              gap: "3px",
              flexShrink: 0,
              flexWrap: "nowrap",
            }}
          >
            {filePath && viewMode === "source" && !loading && !error && (
              <button
                type="button"
                className={`nx-ghost-icon-btn ${softWrap ? "is-active" : ""}`}
                aria-pressed={softWrap}
                aria-label={softWrapTitle}
                title={softWrapTitle}
                onClick={() => setSoftWrap((v) => !v)}
              >
                <WrapText size={13} strokeWidth={1.85} aria-hidden="true" />
              </button>
            )}

            {filePath && (
              <button
                type="button"
                className={`nx-ghost-icon-btn ${copiedPath ? "is-active" : ""}`}
                aria-label={dict.filePreview.copyPathBtn}
                title={copiedPath ? dict.filePreview.copiedPathBtn : dict.filePreview.copyPathBtn}
                onClick={handleCopyPath}
              >
                {copiedPath ? (
                  <Check size={13} strokeWidth={2} aria-hidden="true" />
                ) : (
                  <Copy size={13} strokeWidth={1.85} aria-hidden="true" />
                )}
              </button>
            )}

            {content && !loading && !error && (
              <button
                type="button"
                className={`nx-ghost-icon-btn ${copiedContent ? "is-active" : ""}`}
                aria-label={dict.filePreview.copyContentBtn}
                title={
                  copiedContent
                    ? dict.filePreview.copiedContentBtn
                    : dict.filePreview.copyContentBtn
                }
                onClick={handleCopyContent}
              >
                {copiedContent ? (
                  <Check size={13} strokeWidth={2} aria-hidden="true" />
                ) : (
                  <ClipboardCopy size={13} strokeWidth={1.85} aria-hidden="true" />
                )}
              </button>
            )}

            {onReload && filePath && (
              <button
                type="button"
                className="nx-ghost-icon-btn"
                aria-label={dict.filePreview.reloadAria}
                title={dict.filePreview.reloadAria}
                onClick={onReload}
              >
                <RefreshCw size={13} strokeWidth={1.85} aria-hidden="true" />
              </button>
            )}

            {onClose && (
              <button
                type="button"
                className="nx-ghost-icon-btn"
                aria-label={dict.filePreview.closeAria}
                title={dict.filePreview.closeAria}
                onClick={onClose}
              >
                <X size={14} strokeWidth={1.85} aria-hidden="true" />
              </button>
            )}
          </div>
        </div>
      </header>

      <div className="nx-file-preview-body">
        {!filePath ? (
          <div className="nx-file-preview-empty">
            <FileCode2 size={24} strokeWidth={1.5} aria-hidden="true" />
            <h4>{dict.filePreview.emptyTitle}</h4>
            <p>{dict.filePreview.emptySubtitle}</p>
          </div>
        ) : loading ? (
          <div className="nx-file-preview-loading" role="status">
            <Loader2 size={18} className="nx-spin" aria-hidden="true" />
            <span>{dict.filePreview.loadingText}</span>
          </div>
        ) : error ? (
          <div className="nx-file-preview-error" role="alert">
            <AlertCircle size={18} strokeWidth={1.8} aria-hidden="true" />
            <h4>{dict.filePreview.errorTitle}</h4>
            <p>{error}</p>
            {onReload && (
              <button type="button" className="nx-secondary-btn" onClick={onReload}>
                <RefreshCw size={12} strokeWidth={1.85} aria-hidden="true" />
                <span>{dict.filePreview.retryBtn}</span>
              </button>
            )}
          </div>
        ) : isMarkdown && viewMode === "preview" ? (
          <article className="nx-file-preview-md">
            {mdBlocks.map((blk, bi) => {
              if (blk.type === "code") {
                const subLang = normalizeCodeLang(blk.lang);
                const subLines = highlightCodeLines(blk.body, subLang);
                return (
                  <div key={`mdb-${bi}`} className="nx-code-block">
                    <div className="nx-code-block-header">
                      <span className="nx-code-lang-badge">
                        {formatCodeLangLabel(subLang, blk.lang)}
                      </span>
                    </div>
                    <pre className="nx-code-pre">
                      <code>
                        {subLines.map((toks, li) => (
                          <div key={li} className="nx-code-line">
                            <HighlightedTokenLine tokens={toks} />
                          </div>
                        ))}
                      </code>
                    </pre>
                  </div>
                );
              }
              return (
                <div key={`mdp-${bi}`} className="nx-prose-text">
                  {blk.body.split("\n").map((line, li) => {
                    const trimmed = line.trim();
                    if (!trimmed) return <div key={li} className="nx-prose-gap" />;
                    if (trimmed === "---" || trimmed === "***") {
                      return <hr key={li} className="nx-file-md-hr" />;
                    }
                    if (trimmed.startsWith("### ")) {
                      return (
                        <h4 key={li} className="nx-prose-h3">
                          {renderMarkdownInline(trimmed.slice(4))}
                        </h4>
                      );
                    }
                    if (trimmed.startsWith("## ")) {
                      return (
                        <h3 key={li} className="nx-prose-h2">
                          {renderMarkdownInline(trimmed.slice(3))}
                        </h3>
                      );
                    }
                    if (trimmed.startsWith("# ")) {
                      return (
                        <h2 key={li} className="nx-prose-h1">
                          {renderMarkdownInline(trimmed.slice(2))}
                        </h2>
                      );
                    }
                    if (trimmed.startsWith("> ")) {
                      return (
                        <blockquote key={li} className="nx-file-md-quote">
                          {renderMarkdownInline(trimmed.slice(2))}
                        </blockquote>
                      );
                    }
                    if (trimmed.startsWith("- ") || trimmed.startsWith("* ")) {
                      return (
                        <div key={li} className="nx-prose-li">
                          <span className="nx-prose-bullet" aria-hidden="true">
                            •
                          </span>
                          <span>{renderMarkdownInline(trimmed.slice(2))}</span>
                        </div>
                      );
                    }
                    return (
                      <p key={li} className="nx-prose-p">
                        {renderMarkdownInline(line)}
                      </p>
                    );
                  })}
                </div>
              );
            })}
          </article>
        ) : (
          <div className={`nx-file-code-scroll ${softWrap ? "is-soft-wrap" : ""}`}>
            <div
              className={`nx-file-code-table ${softWrap ? "is-soft-wrap" : ""}`}
              role="region"
              aria-label={fileName}
              style={softWrap ? { minWidth: 0, width: "100%" } : undefined}
            >
              {highlightedLines.map((tokens, idx) => {
                const lineNum = idx + 1;
                const isTarget = targetLine !== null && targetLine === lineNum;
                return (
                  <div
                    key={lineNum}
                    ref={isTarget ? targetRowRef : undefined}
                    data-line={lineNum}
                    className={`nx-file-line ${isTarget ? "is-target" : ""}`}
                  >
                    <span className="nx-file-line-no" aria-hidden="true">
                      {lineNum}
                    </span>
                    <span
                      className={`nx-file-line-code ${softWrap ? "is-soft-wrap" : ""}`}
                      style={
                        softWrap
                          ? {
                              whiteSpace: "pre-wrap",
                              wordBreak: "break-word",
                              overflowWrap: "anywhere",
                            }
                          : undefined
                      }
                    >
                      <HighlightedTokenLine tokens={tokens} />
                    </span>
                  </div>
                );
              })}
            </div>
          </div>
        )}
      </div>

      {filePath && !loading && !error && (
        <footer className="nx-file-preview-footer">
          <span>{dict.filePreview.linesCount(lineCount)}</span>
          {targetLine ? (
            <span className="nx-file-preview-footer-target">
              {dict.filePreview.targetLineBadge(targetLine)}
            </span>
          ) : null}
          {truncated && (
            <span className="nx-file-preview-footer-warn">{dict.filePreview.truncatedNotice}</span>
          )}
        </footer>
      )}
    </section>
  );
};
