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

export type CodeLanguage =
  | "rust"
  | "typescript"
  | "javascript"
  | "python"
  | "json"
  | "css"
  | "shell"
  | "markdown"
  | "plain";

export type SyntaxTokenKind =
  | "plain"
  | "keyword"
  | "type"
  | "string"
  | "number"
  | "comment"
  | "fn"
  | "attr"
  | "op"
  | "md-heading"
  | "md-code"
  | "md-link";

export interface SyntaxToken {
  kind: SyntaxTokenKind;
  text: string;
}

const LANG_KEYWORDS: Record<Exclude<CodeLanguage, "json" | "css" | "markdown" | "plain">, Set<string>> = {
  rust: new Set([
    "as", "async", "await", "break", "const", "continue", "crate", "dyn", "else", "enum",
    "extern", "false", "fn", "for", "if", "impl", "in", "let", "loop", "match", "mod",
    "move", "mut", "pub", "ref", "return", "self", "Self", "static", "struct", "super",
    "trait", "true", "type", "unsafe", "use", "where", "while", "macro_rules",
  ]),
  typescript: new Set([
    "abstract", "as", "async", "await", "break", "case", "catch", "class", "const",
    "continue", "debugger", "declare", "default", "delete", "do", "else", "enum", "export",
    "extends", "false", "finally", "for", "from", "function", "get", "if", "implements",
    "import", "in", "infer", "instanceof", "interface", "is", "keyof", "let", "module",
    "namespace", "new", "null", "of", "override", "package", "private", "protected",
    "public", "readonly", "return", "satisfies", "set", "static", "super", "switch",
    "this", "throw", "true", "try", "type", "typeof", "undefined", "var", "void", "while",
    "with", "yield",
  ]),
  javascript: new Set([
    "async", "await", "break", "case", "catch", "class", "const", "continue", "debugger",
    "default", "delete", "do", "else", "export", "extends", "false", "finally", "for",
    "from", "function", "get", "if", "import", "in", "instanceof", "let", "new", "null",
    "of", "return", "set", "static", "super", "switch", "this", "throw", "true", "try",
    "typeof", "undefined", "var", "void", "while", "with", "yield",
  ]),
  python: new Set([
    "False", "None", "True", "and", "as", "assert", "async", "await", "break", "case",
    "class", "continue", "def", "del", "elif", "else", "except", "finally", "for", "from",
    "global", "if", "import", "in", "is", "lambda", "match", "nonlocal", "not", "or",
    "pass", "raise", "return", "try", "while", "with", "yield",
  ]),
  shell: new Set([
    "case", "do", "done", "elif", "else", "esac", "export", "fi", "for", "function", "if",
    "in", "local", "readonly", "return", "select", "set", "shift", "source", "then",
    "unset", "until", "while", "cd", "echo", "exit", "eval", "exec", "true", "false",
  ]),
};

const BUILTIN_TYPES: Record<"rust" | "typescript" | "python", Set<string>> = {
  rust: new Set([
    "bool", "char", "str", "u8", "u16", "u32", "u64", "u128", "usize", "i8", "i16", "i32",
    "i64", "i128", "isize", "f32", "f64", "String", "Vec", "Option", "Result", "Box",
    "Arc", "Rc", "HashMap", "BTreeMap", "HashSet", "Path", "PathBuf", "Pin", "Future",
  ]),
  typescript: new Set([
    "string", "number", "boolean", "unknown", "any", "never", "object", "symbol", "bigint",
    "Record", "Partial", "Required", "Readonly", "Pick", "Omit", "Promise", "Array", "Map",
    "Set", "Uint8Array", "React", "HTMLElement", "HTMLDivElement", "HTMLInputElement",
  ]),
  python: new Set([
    "int", "float", "str", "bool", "bytes", "list", "dict", "set", "tuple", "object",
    "Any", "Optional", "Union", "Callable", "Iterable", "Sequence", "Mapping", "Path",
  ]),
};

export function normalizeCodeLang(raw?: string | null): CodeLanguage {
  const key = (raw ?? "").trim().toLowerCase();
  if (!key || key === "code" || key === "text" || key === "txt" || key === "plaintext") {
    return "plain";
  }
  if (key === "rs" || key === "rust") return "rust";
  if (key === "ts" || key === "tsx" || key === "typescript" || key === "mts" || key === "cts") {
    return "typescript";
  }
  if (key === "js" || key === "jsx" || key === "javascript" || key === "mjs" || key === "cjs") {
    return "javascript";
  }
  if (key === "py" || key === "python" || key === "pyi") return "python";
  if (key === "json" || key === "jsonc" || key === "json5") return "json";
  if (key === "css" || key === "scss" || key === "less" || key === "sass") return "css";
  if (key === "sh" || key === "bash" || key === "zsh" || key === "shell" || key === "fish" || key === "console") {
    return "shell";
  }
  if (key === "md" || key === "markdown" || key === "mdx") return "markdown";
  return "plain";
}

export function detectLanguageFromPath(filePath?: string | null): CodeLanguage {
  if (!filePath) return "plain";
  const base = filePath.split(/[\\/]/).pop() ?? "";
  const lowerBase = base.toLowerCase();
  if (lowerBase === "makefile" || lowerBase === "dockerfile" || lowerBase.endsWith(".bashrc") || lowerBase.endsWith(".zshrc")) {
    return "shell";
  }
  const dot = lowerBase.lastIndexOf(".");
  if (dot < 0) return "plain";
  const ext = lowerBase.slice(dot + 1);
  return normalizeCodeLang(ext);
}

export function formatCodeLangLabel(lang: CodeLanguage, raw?: string | null): string {
  switch (lang) {
    case "rust":
      return "Rust";
    case "typescript":
      return raw?.toLowerCase() === "tsx" ? "TSX" : "TypeScript";
    case "javascript":
      return raw?.toLowerCase() === "jsx" ? "JSX" : "JavaScript";
    case "python":
      return "Python";
    case "json":
      return "JSON";
    case "css":
      return "CSS";
    case "shell":
      return "Shell";
    case "markdown":
      return "Markdown";
    default: {
      const cleaned = (raw ?? "").trim();
      if (cleaned && cleaned.toLowerCase() !== "code" && cleaned.toLowerCase() !== "plain") {
        return cleaned.toUpperCase();
      }
      return "Text";
    }
  }
}

function tokenizeMarkdownLine(line: string): SyntaxToken[] {
  if (/^\s{0,3}#{1,6}\s+/.test(line)) {
    return [{ kind: "md-heading", text: line }];
  }
  if (/^\s*```/.test(line)) {
    return [{ kind: "keyword", text: line }];
  }
  if (/^\s*>\s?/.test(line)) {
    return [{ kind: "comment", text: line }];
  }
  const tokens: SyntaxToken[] = [];
  const re = /(`[^`]+`|\[[^\]]+\]\([^)]+\)|https?:\/\/[^\s)]+|\*\*[^*]+\*\*)/g;
  let last = 0;
  let match: RegExpExecArray | null = null;
  while ((match = re.exec(line)) !== null) {
    if (match.index > last) {
      tokens.push({ kind: "plain", text: line.slice(last, match.index) });
    }
    const hit = match[0];
    if (hit.startsWith("`")) {
      tokens.push({ kind: "md-code", text: hit });
    } else if (hit.startsWith("**")) {
      tokens.push({ kind: "keyword", text: hit });
    } else {
      tokens.push({ kind: "md-link", text: hit });
    }
    last = re.lastIndex;
  }
  if (last < line.length) {
    tokens.push({ kind: "plain", text: line.slice(last) });
  }
  return tokens.length > 0 ? tokens : [{ kind: "plain", text: line }];
}

function tokenizeJsonLine(line: string): SyntaxToken[] {
  const tokens: SyntaxToken[] = [];
  const re = /(\/\/.*$|"(?:\\.|[^"\\])*"(?=\s*:)|"(?:\\.|[^"\\])*"|\b(?:true|false|null)\b|-?\d+(?:\.\d+)?(?:[eE][+-]?\d+)?|[{}\[\]:,])/g;
  let last = 0;
  let match: RegExpExecArray | null = null;
  while ((match = re.exec(line)) !== null) {
    if (match.index > last) {
      tokens.push({ kind: "plain", text: line.slice(last, match.index) });
    }
    const hit = match[0];
    if (hit.startsWith("//")) {
      tokens.push({ kind: "comment", text: hit });
    } else if (hit.startsWith('"')) {
      const rest = line.slice(re.lastIndex);
      const isKey = /^\s*:/.test(rest);
      tokens.push({ kind: isKey ? "attr" : "string", text: hit });
    } else if (hit === "true" || hit === "false" || hit === "null") {
      tokens.push({ kind: "keyword", text: hit });
    } else if (/^[{}\[\]:,]$/.test(hit)) {
      tokens.push({ kind: "op", text: hit });
    } else {
      tokens.push({ kind: "number", text: hit });
    }
    last = re.lastIndex;
  }
  if (last < line.length) {
    tokens.push({ kind: "plain", text: line.slice(last) });
  }
  return tokens.length > 0 ? tokens : [{ kind: "plain", text: line }];
}

function tokenizeCssLine(line: string, inBlockComment: boolean): { tokens: SyntaxToken[]; inBlockComment: boolean } {
  const tokens: SyntaxToken[] = [];
  let idx = 0;
  let block = inBlockComment;

  while (idx < line.length) {
    if (block) {
      const end = line.indexOf("*/", idx);
      if (end < 0) {
        tokens.push({ kind: "comment", text: line.slice(idx) });
        return { tokens, inBlockComment: true };
      }
      tokens.push({ kind: "comment", text: line.slice(idx, end + 2) });
      idx = end + 2;
      block = false;
      continue;
    }

    const rest = line.slice(idx);
    if (rest.startsWith("/*")) {
      const end = rest.indexOf("*/", 2);
      if (end < 0) {
        tokens.push({ kind: "comment", text: rest });
        return { tokens, inBlockComment: true };
      }
      tokens.push({ kind: "comment", text: rest.slice(0, end + 2) });
      idx += end + 2;
      continue;
    }

    const match =
      /^(?:@[a-zA-Z-]+|--[a-zA-Z0-9_-]+|"(?:\\.|[^"\\])*"|'(?:\\.|[^'\\])*'|#[0-9a-fA-F]{3,8}\b|\b\d+(?:\.\d+)?(?:px|rem|em|vh|vw|%|ms|s|deg|fr)?\b|[a-zA-Z-]+(?=\s*:)|[.#][a-zA-Z_-][a-zA-Z0-9_-]*|[a-zA-Z_-][a-zA-Z0-9_-]*(?=\()|!important)/.exec(
        rest
      );
    if (match) {
      const hit = match[0];
      let kind: SyntaxTokenKind = "plain";
      if (hit.startsWith("@") || hit === "!important") kind = "keyword";
      else if (hit.startsWith("--")) kind = "attr";
      else if (hit.startsWith('"') || hit.startsWith("'")) kind = "string";
      else if (hit.startsWith("#") && /^#[0-9a-fA-F]{3,8}$/.test(hit)) kind = "number";
      else if (/^\d/.test(hit)) kind = "number";
      else if (hit.startsWith(".") || hit.startsWith("#")) kind = "type";
      else if (rest.slice(hit.length).startsWith("(")) kind = "fn";
      else kind = "attr";
      tokens.push({ kind, text: hit });
      idx += hit.length;
      continue;
    }

    tokens.push({ kind: "plain", text: line[idx] });
    idx += 1;
  }

  return { tokens: mergeAdjacentPlain(tokens), inBlockComment: block };
}

function mergeAdjacentPlain(tokens: SyntaxToken[]): SyntaxToken[] {
  if (tokens.length <= 1) return tokens;
  const out: SyntaxToken[] = [];
  for (const tok of tokens) {
    const prev = out[out.length - 1];
    if (prev && prev.kind === tok.kind) {
      prev.text += tok.text;
    } else {
      out.push({ ...tok });
    }
  }
  return out;
}

function tokenizeCodeLine(
  line: string,
  lang: CodeLanguage,
  inBlockComment: boolean
): { tokens: SyntaxToken[]; inBlockComment: boolean } {
  if (lang === "plain") {
    return { tokens: [{ kind: "plain", text: line }], inBlockComment: false };
  }
  if (lang === "markdown") {
    return { tokens: tokenizeMarkdownLine(line), inBlockComment: false };
  }
  if (lang === "json") {
    return { tokens: tokenizeJsonLine(line), inBlockComment: false };
  }
  if (lang === "css") {
    return tokenizeCssLine(line, inBlockComment);
  }

  const keywords = LANG_KEYWORDS[lang];
  const types =
    lang === "rust"
      ? BUILTIN_TYPES.rust
      : lang === "typescript"
        ? BUILTIN_TYPES.typescript
        : lang === "python"
          ? BUILTIN_TYPES.python
          : null;
  const supportsSlashComment = lang === "rust" || lang === "typescript" || lang === "javascript";
  const supportsHashComment = lang === "python" || lang === "shell";

  const tokens: SyntaxToken[] = [];
  let idx = 0;
  let block = inBlockComment;

  while (idx < line.length) {
    if (block) {
      const end = line.indexOf("*/", idx);
      if (end < 0) {
        tokens.push({ kind: "comment", text: line.slice(idx) });
        return { tokens: mergeAdjacentPlain(tokens), inBlockComment: true };
      }
      tokens.push({ kind: "comment", text: line.slice(idx, end + 2) });
      idx = end + 2;
      block = false;
      continue;
    }

    const rest = line.slice(idx);

    if (supportsSlashComment && rest.startsWith("//")) {
      tokens.push({ kind: "comment", text: rest });
      break;
    }
    if (supportsSlashComment && rest.startsWith("/*")) {
      const end = rest.indexOf("*/", 2);
      if (end < 0) {
        tokens.push({ kind: "comment", text: rest });
        return { tokens: mergeAdjacentPlain(tokens), inBlockComment: true };
      }
      tokens.push({ kind: "comment", text: rest.slice(0, end + 2) });
      idx += end + 2;
      continue;
    }
    if (supportsHashComment && rest.startsWith("#")) {
      tokens.push({ kind: "comment", text: rest });
      break;
    }

    // Rust attributes #[...] / #![...] or Python/TS decorators @foo
    if (lang === "rust" && /^#!?\[[^\]]*\]/.test(rest)) {
      const m = /^#!?\[[^\]]*\]/.exec(rest)!;
      tokens.push({ kind: "attr", text: m[0] });
      idx += m[0].length;
      continue;
    }
    if ((lang === "python" || lang === "typescript") && /^@[A-Za-z_][A-Za-z0-9_.]*/.test(rest)) {
      const m = /^@[A-Za-z_][A-Za-z0-9_.]*/.exec(rest)!;
      tokens.push({ kind: "attr", text: m[0] });
      idx += m[0].length;
      continue;
    }

    // Shell variables $VAR / ${VAR}
    if (lang === "shell" && /^\$(?:\{[^}]+\}|[A-Za-z_][A-Za-z0-9_]*|[0-9?*@#$-])/.test(rest)) {
      const m = /^\$(?:\{[^}]+\}|[A-Za-z_][A-Za-z0-9_]*|[0-9?*@#$-])/.exec(rest)!;
      tokens.push({ kind: "attr", text: m[0] });
      idx += m[0].length;
      continue;
    }

    // Strings (double, single, template backtick)
    if (rest[0] === '"' || rest[0] === "'" || (rest[0] === "`" && (lang === "typescript" || lang === "javascript" || lang === "shell"))) {
      const quote = rest[0];
      // Rust lifetime like 'a or 'static (not a char literal)
      if (lang === "rust" && quote === "'") {
        const life = /^'(?:static|[a-z_][a-z0-9_]*)(?!')/.exec(rest);
        if (life) {
          tokens.push({ kind: "attr", text: life[0] });
          idx += life[0].length;
          continue;
        }
      }
      let end = 1;
      while (end < rest.length) {
        if (rest[end] === "\\") {
          end += 2;
          continue;
        }
        if (rest[end] === quote) {
          end += 1;
          break;
        }
        end += 1;
      }
      tokens.push({ kind: "string", text: rest.slice(0, end) });
      idx += end;
      continue;
    }

    // Numbers
    const numMatch = /^(?:0x[0-9a-fA-F_]+|0b[01_]+|\d[\d_]*(?:\.[\d_]+)?(?:[eE][+-]?\d+)?)/.exec(rest);
    if (numMatch && (idx === 0 || !/[A-Za-z0-9_$]/.test(line[idx - 1]))) {
      tokens.push({ kind: "number", text: numMatch[0] });
      idx += numMatch[0].length;
      continue;
    }

    // Identifiers, keywords, types, function calls & Rust macros
    const identMatch = /^[A-Za-z_][A-Za-z0-9_]*/.exec(rest);
    if (identMatch) {
      const word = identMatch[0];
      const after = rest.slice(word.length);
      if (lang === "rust" && after.startsWith("!")) {
        tokens.push({ kind: "fn", text: `${word}!` });
        idx += word.length + 1;
        continue;
      }
      if (keywords.has(word)) {
        tokens.push({ kind: "keyword", text: word });
      } else if (types?.has(word) || (/^[A-Z][A-Za-z0-9_]*$/.test(word) && lang !== "shell")) {
        tokens.push({ kind: "type", text: word });
      } else if (/^\s*\(/.test(after)) {
        tokens.push({ kind: "fn", text: word });
      } else {
        tokens.push({ kind: "plain", text: word });
      }
      idx += word.length;
      continue;
    }

    // Shell flags like --dry-run, -la
    if (lang === "shell" && (idx === 0 || /\s/.test(line[idx - 1]))) {
      const flagMatch = /^--?[A-Za-z0-9][A-Za-z0-9_-]*/.exec(rest);
      if (flagMatch) {
        tokens.push({ kind: "attr", text: flagMatch[0] });
        idx += flagMatch[0].length;
        continue;
      }
    }

    tokens.push({ kind: "plain", text: line[idx] });
    idx += 1;
  }

  return { tokens: mergeAdjacentPlain(tokens), inBlockComment: block };
}

export function highlightCodeLines(source: string, lang: CodeLanguage): SyntaxToken[][] {
  const lines = source.split("\n");
  const result: SyntaxToken[][] = [];
  let inBlockComment = false;
  for (const line of lines) {
    const { tokens, inBlockComment: nextBlock } = tokenizeCodeLine(line, lang, inBlockComment);
    result.push(tokens);
    inBlockComment = nextBlock;
  }
  return result;
}

export const HighlightedTokenLine: React.FC<{ tokens: SyntaxToken[] }> = React.memo(({ tokens }) => {
  if (tokens.length === 0) return <>{"\n"}</>;
  return (
    <>
      {tokens.map((tok, i) =>
        tok.kind === "plain" ? (
          <React.Fragment key={i}>{tok.text}</React.Fragment>
        ) : (
          <span key={i} className={`nx-hl-${tok.kind}`}>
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
