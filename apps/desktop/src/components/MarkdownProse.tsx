import React, { useMemo, useRef, useState } from "react";
import ReactMarkdown, { defaultUrlTransform, type Components } from "react-markdown";
import remarkBreaks from "remark-breaks";
import remarkGfm from "remark-gfm";
import { Check, Copy, ExternalLink, FileCode2, Globe } from "lucide-react";
import { axProps } from "../lib/axContract";
import type { Dictionary } from "../lib/i18n";
import { markdownBlocks, scanMarkdown, type MarkdownBlock } from "../lib/markdownBlocks";
import { highlightCodeBlockLines, type SyntaxHighlightToken } from "../lib/syntaxHighlight";
import { formatCodeLangLabel, HighlightedTokenLine, normalizeCodeLang } from "./FilePreviewPane";

export interface MarkdownInlineContext {
  dict: Dictionary;
  onOpenFilePreview?: (filePath: string, line?: number) => void;
  onOpenUrlPreview?: (url: string) => void;
}

export interface MarkdownProseProps {
  body: string;
  ctx?: MarkdownInlineContext;
  /** Optional prefix used for stable copy-button automation IDs. */
  blockPrefix?: string;
  /** Enables streaming tolerance (auto-closes unclosed code fences cleanly mid-stream). */
  streaming?: boolean;
  /**
   * Optional syntax highlighter plug-in hook (e.g. Track C highlight.js engine).
   * Return sanitized HTML string of syntax-highlighted spans, or null to fall back
   * to the built-in line-numbered highlighter.
   */
  highlightCode?: (code: string, language?: string) => string | null;
}

const KNOWN_FILE_EXT_RE =
  /\.(?:tsx?|jsx?|mjs|cjs|rs|py|pyi|json|jsonc|css|scss|less|html?|md|mdx|toml|ya?ml|sh|bash|zsh|sql|swift|kt|go|c|h|cc|cpp|hpp|xml|svg|lock|env|txt|ini|cfg|pdf)$/i;

const KNOWN_ROOT_FILES = new Set([
  "Cargo.toml",
  "Cargo.lock",
  "package.json",
  "tsconfig.json",
  "README.md",
  "CHANGELOG.md",
  "Makefile",
  "Dockerfile",
  "CLAUDE.md",
  "AGENTS.md",
]);

const BARE_FILE_REF_RE =
  /((?:[a-zA-Z0-9._()\[\]-]+\/)+[a-zA-Z0-9._()\[\]-]+\.(?:tsx?|jsx?|mjs|cjs|rs|py|pyi|json|jsonc|css|scss|less|html?|md|mdx|toml|ya?ml|sh|bash|zsh|sql|swift|kt|go|c|h|cc|cpp|hpp|xml|svg|lock|txt|pdf)(?::\d+(?::\d+)?|#L\d+(?:-L?\d+)?)?)/gi;

const REMARK_PLUGINS = [remarkGfm, remarkBreaks];

export function sanitizeAssistantText(raw: string): string {
  return raw.replace(/\[ComputerUse=[^\]]*\]\s*/g, "");
}

export function parseWorkspaceFileRef(raw: string): { path: string; line?: number } | null {
  let trimmed = raw
    .trim()
    .replace(/^['"`<]+/, "")
    .replace(/['"`>.,;!?]+$/, "");
  if (!trimmed || trimmed.length > 360) return null;

  let isFileUri = false;
  if (/^file:\/\//i.test(trimmed)) {
    isFileUri = true;
    trimmed = trimmed.replace(/^file:\/\//i, "");
    try {
      trimmed = decodeURIComponent(trimmed);
    } catch {
      // Keep raw decoded fallback if malformed percent encoding
    }
  } else if (/^https?:\/\//i.test(trimmed) || trimmed.includes("://") || trimmed.includes("@")) {
    return null;
  }

  // Strip balanced surrounding brackets/parens only when they wrap the whole token
  if (
    (trimmed.startsWith("(") && trimmed.endsWith(")")) ||
    (trimmed.startsWith("[") && trimmed.endsWith("]"))
  ) {
    trimmed = trimmed.slice(1, -1).trim();
  }

  let filePath = trimmed;
  let line: number | undefined;

  const hashLine = /^(.*?)(?:#L(\d+)(?:-L?\d+)?)$/i.exec(filePath);
  if (hashLine) {
    filePath = hashLine[1];
    line = Number.parseInt(hashLine[2], 10);
  } else {
    const colonLine = /^(.*?):(\d+)(?::\d+)?$/.exec(filePath);
    if (colonLine) {
      filePath = colonLine[1];
      line = Number.parseInt(colonLine[2], 10);
    }
  }

  filePath = filePath.trim();
  if (!filePath || /[\r\n\t]/.test(filePath)) return null;
  if (!isFileUri && KNOWN_ROOT_FILES.has(filePath)) {
    return { path: filePath, line: Number.isFinite(line) ? line : undefined };
  }
  if (!filePath.includes("/")) return null;
  if (!KNOWN_FILE_EXT_RE.test(filePath)) return null;
  // Allow workspace paths with spaces, parentheses `(auth)`, brackets `[id]`, `@scope`, `+`, etc.
  if (!/^[a-zA-Z0-9._/@+\-\s()\[\]]+$/.test(filePath)) return null;
  // Reject prose sentences accidentally containing a slash + extension (more than 2 spaces in a non-file:// ref)
  if (!isFileUri && (filePath.match(/\s+/g)?.length ?? 0) > 2) return null;
  return { path: filePath, line: Number.isFinite(line) ? line : undefined };
}

const IS_PUNCT_OR_SYM_CHAR_RE = /^[\p{P}\p{S}]$/u;
const IS_WORD_OR_CJK_CHAR_RE = /^[^\s\p{P}\p{S}]$/u;
const PAIRED_STRONG_OR_STRIKE_RE = /(\*{2,3}|~~)((?!\s)(?:(?!\1).)+?(?<!\s))\1/gu;
const CJK_SINGLE_BEFORE_CLOSE_RE =
  /([：:。，、！？；》）】」』”’"'）\]])(?<!\*)(\*)(?!\*)(?=[^\s\p{P}*])/gu;
const CJK_SINGLE_AFTER_OPEN_RE =
  /(?<=[^\s\p{P}*])(?<!\*)(\*)(?!\*)([（(【《「『“‘"'\[]+)/gu;

function normalizePairedCjkEmphasis(line: string): string {
  // Preserve inline code spans verbatim using private-use placeholders so bold wrapping
  // inline code (`在**`foo`**中`) is also flanked cleanly while `**code**` stays untouched.
  const codeSpans: string[] = [];
  const placeholdered = line.replace(/`+[^`]*`+/g, (span) => {
    const idx = codeSpans.length;
    codeSpans.push(span);
    return `\uE000${idx}\uE001`;
  });

  const normalized = placeholdered
    .replace(PAIRED_STRONG_OR_STRIKE_RE, (match, delim: string, inner: string, offset: number, full: string) => {
      const prevChar = offset > 0 ? Array.from(full.slice(0, offset)).at(-1) ?? "" : "";
      const afterOffset = offset + match.length;
      const nextChar = afterOffset < full.length ? Array.from(full.slice(afterOffset))[0] ?? "" : "";
      const innerChars = Array.from(inner);
      const firstChar = innerChars[0] ?? "";
      const lastChar = innerChars[innerChars.length - 1] ?? "";

      const firstIsPunctOrCode =
        IS_PUNCT_OR_SYM_CHAR_RE.test(firstChar) || firstChar === "\uE000";
      const lastIsPunctOrCode =
        IS_PUNCT_OR_SYM_CHAR_RE.test(lastChar) || lastChar === "\uE001";

      const needLeadingBreak =
        prevChar !== "" && IS_WORD_OR_CJK_CHAR_RE.test(prevChar) && firstIsPunctOrCode;
      const needTrailingBreak =
        nextChar !== "" && lastIsPunctOrCode && IS_WORD_OR_CJK_CHAR_RE.test(nextChar);

      if (!needLeadingBreak && !needTrailingBreak) return match;
      return `${needLeadingBreak ? "\u200A" : ""}${delim}${inner}${delim}${needTrailingBreak ? "\u200A" : ""}`;
    })
    .replace(CJK_SINGLE_BEFORE_CLOSE_RE, "$1$2\u200A")
    .replace(CJK_SINGLE_AFTER_OPEN_RE, "\u200A$1$2");

  if (codeSpans.length === 0) return normalized;
  return normalized.replace(/\uE000(\d+)\uE001/g, (_, idxStr: string) => {
    const idx = Number.parseInt(idxStr, 10);
    return codeSpans[idx] ?? "";
  });
}

/**
 * CommonMark strict flanking rules reject closing `**` when preceded by CJK/Unicode
 * punctuation and immediately followed by CJK/word text, and reject opening `**` when
 * preceded by CJK/word text and followed by punctuation. Matching paired spans outside
 * fenced and inline code blocks inserts a U+200A hair space only where flanking fails,
 * without disturbing valid `**满减规则**，` or `（**重要**）` spans.
 */
export function normalizeCjkEmphasisBoundaries(markdown: string): string {
  if (!markdown.includes("*") && !markdown.includes("~")) {
    return markdown;
  }
  const lines = markdown.split("\n");
  let openChar: "`" | "~" | null = null;
  let openLen = 0;

  return lines
    .map((line) => {
      if (openChar === null) {
        const openMatch = /^ {0,6}(`{3,}|~{3,})(.*)$/.exec(line);
        if (openMatch) {
          const fence = openMatch[1];
          const info = openMatch[2] ?? "";
          const char = fence[0] as "`" | "~";
          if (!(char === "`" && info.includes("`"))) {
            openChar = char;
            openLen = fence.length;
            return line;
          }
        }
      } else {
        const closeMatch = /^ {0,6}(`{3,}|~{3,})[ \t]*$/.exec(line);
        if (closeMatch && closeMatch[1][0] === openChar && closeMatch[1].length >= openLen) {
          openChar = null;
          openLen = 0;
        }
        return line;
      }

      if (!line.includes("*") && !line.includes("~")) {
        return line;
      }

      return normalizePairedCjkEmphasis(line);
    })
    .join("\n");
}

export function closeUnclosedCodeFences(markdown: string): string {
  const lines = markdown.split("\n");
  let openChar: "`" | "~" | null = null;
  let openLen = 0;

  for (const line of lines) {
    if (openChar === null) {
      const openMatch = /^ {0,6}(`{3,}|~{3,})(.*)$/.exec(line);
      if (openMatch) {
        const fence = openMatch[1];
        const info = openMatch[2] ?? "";
        const char = fence[0] as "`" | "~";
        if (char === "`" && info.includes("`")) {
          continue;
        }
        openChar = char;
        openLen = fence.length;
      }
    } else {
      const closeMatch = /^ {0,6}(`{3,}|~{3,})[ \t]*$/.exec(line);
      if (closeMatch && closeMatch[1][0] === openChar && closeMatch[1].length >= openLen) {
        openChar = null;
        openLen = 0;
      }
    }
  }

  if (openChar !== null) {
    const closingFence = openChar.repeat(openLen);
    return markdown.endsWith("\n") ? `${markdown}${closingFence}` : `${markdown}\n${closingFence}`;
  }
  return markdown;
}

function safeMarkdownUrlTransform(url: string): string {
  if (parseWorkspaceFileRef(url)) {
    return url;
  }
  return defaultUrlTransform(url);
}

function extractNodeText(node: React.ReactNode): string {
  if (typeof node === "string") return node;
  if (typeof node === "number") return String(node);
  if (Array.isArray(node)) return node.map(extractNodeText).join("");
  if (React.isValidElement<{ children?: React.ReactNode }>(node)) {
    return extractNodeText(node.props.children);
  }
  return "";
}

function renderTextSegmentWithFileRefs(
  segment: string,
  keyPrefix: string,
  ctx?: MarkdownInlineContext
): React.ReactNode {
  if (!segment.includes("/")) return segment;
  BARE_FILE_REF_RE.lastIndex = 0;
  let match: RegExpExecArray | null = null;
  let lastIdx = 0;
  let out: React.ReactNode[] | null = null;
  let k = 0;

  while ((match = BARE_FILE_REF_RE.exec(segment)) !== null) {
    const candidate = match[1];
    const before = segment.slice(Math.max(0, match.index - 8), match.index);
    if (/(?:https?:\/\/|file:\/\/|[a-zA-Z0-9._%+-]+@)$/i.test(before)) {
      continue;
    }
    const parsed = parseWorkspaceFileRef(candidate);
    if (!parsed) continue;

    if (!out) out = [];
    if (match.index > lastIdx) {
      out.push(segment.slice(lastIdx, match.index));
    }
    const aria = ctx?.dict.canvas.openFilePreviewAria(parsed.path, parsed.line);
    out.push(
      <button
        key={`${keyPrefix}-fp-${k++}`}
        type="button"
        className="nx-file-ref-chip"
        title={aria}
        aria-label={aria}
        onClick={() => ctx?.onOpenFilePreview?.(parsed.path, parsed.line)}
      >
        <FileCode2 size={11} strokeWidth={1.85} aria-hidden="true" />
        <span>{candidate}</span>
      </button>
    );
    lastIdx = match.index + candidate.length;
  }

  if (!out) return segment;
  if (lastIdx < segment.length) {
    out.push(segment.slice(lastIdx));
  }
  return out;
}

function enhanceChildrenWithFileRefs(
  children: React.ReactNode,
  ctx?: MarkdownInlineContext
): React.ReactNode {
  if (typeof children === "string") {
    return renderTextSegmentWithFileRefs(children, "s", ctx);
  }
  if (!Array.isArray(children)) {
    return children;
  }
  let changed = false;
  const mapped = children.map((child, idx) => {
    if (typeof child === "string") {
      const enhanced = renderTextSegmentWithFileRefs(child, `c${idx}`, ctx);
      if (enhanced !== child) {
        changed = true;
        return <React.Fragment key={`fr-${idx}`}>{enhanced}</React.Fragment>;
      }
    }
    return child;
  });
  return changed ? mapped : children;
}

interface MarkdownCodeBlockProps {
  lang: string;
  code: string;
  blockId: string;
  dict?: Dictionary;
  streamingOpen?: boolean;
  highlightCode?: (code: string, language?: string) => string | null;
}

const MarkdownCodeBlock: React.FC<MarkdownCodeBlockProps> = React.memo(
  ({ lang, code, blockId, dict, streamingOpen = false, highlightCode }) => {
    const [copied, setCopied] = useState(false);

    const normalizedLang = useMemo(() => normalizeCodeLang(lang), [lang]);
    const langLabel = useMemo(
      () => formatCodeLangLabel(normalizedLang, lang),
      [normalizedLang, lang]
    );
    const customHighlightedHtml = useMemo(() => {
      if (!highlightCode) return null;
      try {
        return highlightCode(code, lang === "code" ? undefined : lang);
      } catch {
        return null;
      }
    }, [highlightCode, code, lang]);

    const highlightedLines = useMemo<SyntaxHighlightToken[][]>(() => {
      if (customHighlightedHtml !== null) return [];
      if (streamingOpen) {
        // Lightweight O(n) plain lines while code fence is actively streaming mid-line;
        // full multi-line hljs lexical highlighting runs cleanly once closed (and hits LRU cache).
        return code.split("\n").map((line) => (line ? [{ kind: "plain", text: line }] : []));
      }
      return highlightCodeBlockLines(code, normalizedLang);
    }, [customHighlightedHtml, code, normalizedLang, streamingOpen]);

    const lineCount = useMemo(
      () => (customHighlightedHtml === null ? highlightedLines.length : code.split("\n").length),
      [customHighlightedHtml, highlightedLines.length, code]
    );

    const copyLabel = dict?.canvas.copyCode ?? "Copy";
    const copiedLabel = dict?.canvas.copiedCode ?? "Copied";
    const linesLabel = dict
      ? dict.canvas.codeLinesCount(lineCount)
      : `${lineCount} line${lineCount === 1 ? "" : "s"}`;

    const handleCopy = () => {
      if (typeof navigator !== "undefined" && navigator.clipboard?.writeText) {
        void navigator.clipboard.writeText(code).catch(() => {});
      }
      setCopied(true);
      window.setTimeout(() => setCopied(false), 1600);
    };

    return (
      <div className="nx-code-block" data-lang={normalizedLang}>
        <div className="nx-code-block-header">
          <div className="nx-code-header-meta">
            <span className="nx-code-lang-badge">{langLabel}</span>
            <span className="nx-code-line-count">{linesLabel}</span>
          </div>
          <button
            type="button"
            className="nx-code-copy-btn"
            onClick={handleCopy}
            {...axProps(`nx-code-btn-copy-${blockId}`, `${copyLabel} (${langLabel})`)}
          >
            {copied ? (
              <>
                <Check size={12} strokeWidth={1.75} aria-hidden="true" focusable="false" />
                <span>{copiedLabel}</span>
              </>
            ) : (
              <>
                <Copy size={12} strokeWidth={1.75} aria-hidden="true" focusable="false" />
                <span>{copyLabel}</span>
              </>
            )}
          </button>
        </div>
        <pre className="nx-code-pre">
          {customHighlightedHtml !== null ? (
            <code
              className={`nx-code-highlighted language-${normalizedLang}`}
              dangerouslySetInnerHTML={{ __html: customHighlightedHtml }}
            />
          ) : (
            <code>
              {highlightedLines.map((tokens, idx) => (
                <div key={idx} className="nx-code-line">
                  <span className="nx-code-line-num" aria-hidden="true">
                    {idx + 1}
                  </span>
                  <span className="nx-code-line-content">
                    <HighlightedTokenLine tokens={tokens} />
                  </span>
                </div>
              ))}
            </code>
          )}
        </pre>
      </div>
    );
  }
);
MarkdownCodeBlock.displayName = "MarkdownCodeBlock";

interface MemoProseBlockProps {
  text: string;
  components: Components;
}

const MemoProseBlock: React.FC<MemoProseBlockProps> = React.memo(
  ({ text, components }) => {
    const normalized = useMemo(
      () => normalizeCjkEmphasisBoundaries(closeUnclosedCodeFences(text)),
      [text]
    );
    if (!normalized.trim()) return null;
    return (
      <ReactMarkdown
        remarkPlugins={REMARK_PLUGINS}
        urlTransform={safeMarkdownUrlTransform}
        components={components}
      >
        {normalized}
      </ReactMarkdown>
    );
  }
);
MemoProseBlock.displayName = "MemoProseBlock";

export const MarkdownProse: React.FC<MarkdownProseProps> = React.memo(
  ({ body, ctx, blockPrefix = "md", streaming = false, highlightCode }) => {
    // Store mutable callbacks/context in refs so `components` identity NEVER changes across renders.
    // This completely eliminates 60FPS full-DOM unmount/remount inside react-markdown v10!
    const ctxRef = useRef(ctx);
    const blockPrefixRef = useRef(blockPrefix);
    const highlightCodeRef = useRef(highlightCode);
    ctxRef.current = ctx;
    blockPrefixRef.current = blockPrefix;
    highlightCodeRef.current = highlightCode;

    const components = useMemo<Components>(() => {
      return {
        h1: ({ children }) => (
          <h1 className="nx-prose-h1">{enhanceChildrenWithFileRefs(children, ctxRef.current)}</h1>
        ),
        h2: ({ children }) => (
          <h2 className="nx-prose-h2">{enhanceChildrenWithFileRefs(children, ctxRef.current)}</h2>
        ),
        h3: ({ children }) => (
          <h3 className="nx-prose-h3">{enhanceChildrenWithFileRefs(children, ctxRef.current)}</h3>
        ),
        h4: ({ children }) => (
          <h4 className="nx-prose-h4">{enhanceChildrenWithFileRefs(children, ctxRef.current)}</h4>
        ),
        h5: ({ children }) => (
          <h5 className="nx-prose-h5">{enhanceChildrenWithFileRefs(children, ctxRef.current)}</h5>
        ),
        h6: ({ children }) => (
          <h6 className="nx-prose-h6">{enhanceChildrenWithFileRefs(children, ctxRef.current)}</h6>
        ),
        p: ({ children }) => (
          <p className="nx-prose-p">{enhanceChildrenWithFileRefs(children, ctxRef.current)}</p>
        ),
        ul: ({ children, className }) => (
          <ul className={className ? `nx-prose-ul ${className}` : "nx-prose-ul"}>{children}</ul>
        ),
        ol: ({ children, start, className }) => (
          <ol start={start} className={className ? `nx-prose-ol ${className}` : "nx-prose-ol"}>
            {children}
          </ol>
        ),
        li: ({ children, className }) => (
          <li className={className ? `nx-prose-li ${className}` : "nx-prose-li"}>
            {enhanceChildrenWithFileRefs(children, ctxRef.current)}
          </li>
        ),
        blockquote: ({ children }) => (
          <blockquote className="nx-prose-blockquote">{children}</blockquote>
        ),
        hr: () => <hr className="nx-prose-hr" />,
        strong: ({ children }) => (
          <strong>{enhanceChildrenWithFileRefs(children, ctxRef.current)}</strong>
        ),
        em: ({ children }) => <em>{enhanceChildrenWithFileRefs(children, ctxRef.current)}</em>,
        del: ({ children }) => (
          <del className="nx-prose-del">{enhanceChildrenWithFileRefs(children, ctxRef.current)}</del>
        ),
        table: ({ children }) => (
          <div className="nx-md-table-wrap">
            <table className="nx-md-table">{children}</table>
          </div>
        ),
        th: ({ children, style }) => (
          <th style={style}>{enhanceChildrenWithFileRefs(children, ctxRef.current)}</th>
        ),
        td: ({ children, style }) => (
          <td style={style}>{enhanceChildrenWithFileRefs(children, ctxRef.current)}</td>
        ),
        input: ({ type, checked, ...rest }) => {
          if (type === "checkbox") {
            return (
              <input
                type="checkbox"
                className="nx-prose-task-checkbox"
                checked={Boolean(checked)}
                readOnly
                disabled
                tabIndex={-1}
                aria-hidden="true"
              />
            );
          }
          return <input type={type} checked={checked} {...rest} />;
        },
        a: ({ href, children }) => {
          const targetHref = typeof href === "string" ? href : "";
          if (!targetHref) {
            return <span>{children}</span>;
          }
          const parsedRef = parseWorkspaceFileRef(targetHref);
          if (parsedRef) {
            const aria = ctxRef.current?.dict.canvas.openFilePreviewAria(
              parsedRef.path,
              parsedRef.line
            );
            const labelText = extractNodeText(children) || targetHref;
            return (
              <button
                type="button"
                className="nx-file-ref-chip"
                title={aria}
                aria-label={aria}
                onClick={() => ctxRef.current?.onOpenFilePreview?.(parsedRef.path, parsedRef.line)}
              >
                <FileCode2 size={11} strokeWidth={1.85} aria-hidden="true" />
                <span>{labelText}</span>
              </button>
            );
          }
          const labelText = extractNodeText(children);
          const isBareUrl = labelText === targetHref && /^https?:\/\//i.test(targetHref);
          return (
            <a
              href={targetHref}
              className="nx-inline-link"
              rel="noopener noreferrer"
              target="_blank"
              aria-label={ctxRef.current?.dict.canvas.openUrlPreviewAria(targetHref)}
              onClick={(e) => {
                if (ctxRef.current?.onOpenUrlPreview) {
                  e.preventDefault();
                  ctxRef.current.onOpenUrlPreview(targetHref);
                }
              }}
            >
              {isBareUrl && <Globe size={11} strokeWidth={1.9} aria-hidden="true" />}
              <span>{children}</span>
              <ExternalLink size={10} strokeWidth={1.9} aria-hidden="true" />
            </a>
          );
        },
        pre: ({ node, children }) => {
          const childArray = React.Children.toArray(children);
          const firstChild = childArray[0];
          if (
            childArray.length === 1 &&
            React.isValidElement<{ className?: string; children?: React.ReactNode }>(firstChild)
          ) {
            const className = firstChild.props.className ?? "";
            const langMatch = /language-([^\s]+)/.exec(className);
            const lang = langMatch?.[1] || "code";
            const rawCode = extractNodeText(firstChild.props.children).replace(/\n$/, "");
            const offset = node?.position?.start?.offset ?? node?.position?.start?.line ?? 0;
            return (
              <MarkdownCodeBlock
                lang={lang}
                code={rawCode}
                blockId={`${blockPrefixRef.current}-${offset}`}
                dict={ctxRef.current?.dict}
                highlightCode={highlightCodeRef.current}
              />
            );
          }
          return <pre className="nx-code-pre">{children}</pre>;
        },
        code: ({ children }) => {
          const inner = extractNodeText(children);
          const parsedRef = parseWorkspaceFileRef(inner);
          if (parsedRef) {
            const aria = ctxRef.current?.dict.canvas.openFilePreviewAria(
              parsedRef.path,
              parsedRef.line
            );
            return (
              <button
                type="button"
                className="nx-file-ref-chip"
                title={aria}
                aria-label={aria}
                onClick={() => ctxRef.current?.onOpenFilePreview?.(parsedRef.path, parsedRef.line)}
              >
                <FileCode2 size={11} strokeWidth={1.85} aria-hidden="true" />
                <span>{inner}</span>
              </button>
            );
          }
          return <code className="nx-inline-code">{children}</code>;
        },
        img: ({ src, alt }) => (
          <img className="nx-prose-img" src={src} alt={alt ?? ""} loading="lazy" />
        ),
      };
    }, []);

    // Incremental streaming block scanner: previously finalized top-level blocks stay
    // referentially identical and never re-parse during 60FPS streaming updates.
    const scanStateRef = useRef<ReturnType<typeof scanMarkdown> | undefined>(undefined);
    const cleaned = useMemo(() => sanitizeAssistantText(body), [body]);
    const blocks = useMemo<MarkdownBlock[]>(() => {
      if (!cleaned.trim()) {
        scanStateRef.current = undefined;
        return [];
      }
      const nextState = scanMarkdown(cleaned, scanStateRef.current);
      scanStateRef.current = nextState;
      return markdownBlocks(nextState);
    }, [cleaned]);

    if (blocks.length === 0) {
      return null;
    }

    return (
      <div
        className={`nx-prose-text nx-markdown-prose ${streaming ? "is-streaming" : ""}`}
        data-streaming={streaming ? "true" : undefined}
      >
        {blocks.map((block) =>
          block.language !== undefined ? (
            <MarkdownCodeBlock
              key={`cb-${block.start}`}
              lang={block.language}
              code={block.text}
              blockId={`${blockPrefix}-${block.start}`}
              dict={ctx?.dict}
              streamingOpen={Boolean(streaming && block.open)}
              highlightCode={highlightCode}
            />
          ) : (
            <MemoProseBlock
              key={`mb-${block.start}`}
              text={block.text}
              components={components}
            />
          )
        )}
      </div>
    );
  }
);
MarkdownProse.displayName = "MarkdownProse";
