import React from "react";
import hljs from "highlight.js/lib/core";
import bash from "highlight.js/lib/languages/bash";
import c from "highlight.js/lib/languages/c";
import cpp from "highlight.js/lib/languages/cpp";
import csharp from "highlight.js/lib/languages/csharp";
import css from "highlight.js/lib/languages/css";
import diff from "highlight.js/lib/languages/diff";
import dockerfile from "highlight.js/lib/languages/dockerfile";
import dos from "highlight.js/lib/languages/dos";
import graphql from "highlight.js/lib/languages/graphql";
import go from "highlight.js/lib/languages/go";
import ini from "highlight.js/lib/languages/ini";
import java from "highlight.js/lib/languages/java";
import javascript from "highlight.js/lib/languages/javascript";
import json from "highlight.js/lib/languages/json";
import kotlin from "highlight.js/lib/languages/kotlin";
import less from "highlight.js/lib/languages/less";
import makefile from "highlight.js/lib/languages/makefile";
import markdown from "highlight.js/lib/languages/markdown";
import nginx from "highlight.js/lib/languages/nginx";
import perl from "highlight.js/lib/languages/perl";
import php from "highlight.js/lib/languages/php";
import powershell from "highlight.js/lib/languages/powershell";
import properties from "highlight.js/lib/languages/properties";
import python from "highlight.js/lib/languages/python";
import ruby from "highlight.js/lib/languages/ruby";
import rust from "highlight.js/lib/languages/rust";
import scss from "highlight.js/lib/languages/scss";
import sql from "highlight.js/lib/languages/sql";
import swift from "highlight.js/lib/languages/swift";
import typescript from "highlight.js/lib/languages/typescript";
import xml from "highlight.js/lib/languages/xml";
import yaml from "highlight.js/lib/languages/yaml";

export type UnifiedDiffLineKind = "add" | "del" | "hunk" | "meta" | "context";
export type SyntaxHighlightToken = { kind: string; text: string };

const LANGUAGE_DEFINITIONS: Record<string, { grammar: Parameters<typeof hljs.registerLanguage>[1]; aliases?: string[] }> = {
  rust: { grammar: rust },
  typescript: { grammar: typescript, aliases: ["ts", "tsx", "mts", "cts"] },
  javascript: { grammar: javascript, aliases: ["js", "jsx", "mjs", "cjs"] },
  python: { grammar: python, aliases: ["py", "pyi"] },
  go: { grammar: go, aliases: ["golang"] },
  swift: { grammar: swift },
  c: { grammar: c, aliases: ["h"] },
  cpp: { grammar: cpp, aliases: ["cc", "cxx", "hpp", "h++"] },
  java: { grammar: java },
  kotlin: { grammar: kotlin, aliases: ["kt", "kts"] },
  csharp: { grammar: csharp, aliases: ["cs", "c#"] },
  ruby: { grammar: ruby, aliases: ["rb"] },
  php: { grammar: php },
  sql: { grammar: sql },
  graphql: { grammar: graphql, aliases: ["gql"] },
  css: { grammar: css },
  scss: { grammar: scss },
  less: { grammar: less },
  markdown: { grammar: markdown, aliases: ["md", "mdx"] },
  diff: { grammar: diff, aliases: ["patch"] },
  json: { grammar: json, aliases: ["jsonc", "json5"] },
  ini: {
    grammar: ini,
    aliases: ["toml", "conf", "cfg", "editorconfig", "gitconfig", "env", "dotenv"],
  },
  yaml: { grammar: yaml, aliases: ["yml"] },
  xml: { grammar: xml, aliases: ["html", "svg", "plist", "xhtml"] },
  dockerfile: { grammar: dockerfile, aliases: ["docker"] },
  makefile: { grammar: makefile, aliases: ["make"] },
  nginx: { grammar: nginx },
  properties: { grammar: properties },
  bash: { grammar: bash, aliases: ["sh", "zsh", "fish", "shell", "console"] },
  powershell: { grammar: powershell, aliases: ["ps", "ps1"] },
  dos: { grammar: dos, aliases: ["bat", "cmd"] },
  perl: { grammar: perl, aliases: ["pl", "pm"] },
};

for (const [name, definition] of Object.entries(LANGUAGE_DEFINITIONS)) {
  hljs.registerLanguage(name, definition.grammar as never);
  if (definition.aliases) hljs.registerAliases(definition.aliases, { languageName: name });
}

const PATH_LANGUAGE_MAP: Record<string, string> = {
  rs: "rust",
  ts: "typescript",
  tsx: "typescript",
  mts: "typescript",
  cts: "typescript",
  js: "javascript",
  jsx: "javascript",
  mjs: "javascript",
  cjs: "javascript",
  py: "python",
  pyi: "python",
  go: "go",
  swift: "swift",
  c: "c",
  h: "c",
  cc: "cpp",
  cpp: "cpp",
  cxx: "cpp",
  hpp: "cpp",
  java: "java",
  kt: "kotlin",
  kts: "kotlin",
  cs: "csharp",
  rb: "ruby",
  php: "php",
  sql: "sql",
  gql: "graphql",
  graphql: "graphql",
  css: "css",
  scss: "scss",
  less: "less",
  md: "markdown",
  mdx: "markdown",
  json: "json",
  jsonc: "json",
  json5: "json",
  toml: "ini",
  lock: "ini",
  ini: "ini",
  conf: "ini",
  cfg: "ini",
  editorconfig: "ini",
  gitconfig: "ini",
  yaml: "yaml",
  yml: "yaml",
  xml: "xml",
  html: "xml",
  htm: "xml",
  svg: "xml",
  plist: "xml",
  xhtml: "xml",
  dockerfile: "dockerfile",
  makefile: "makefile",
  mk: "makefile",
  nginx: "nginx",
  properties: "properties",
  env: "ini",
  sh: "bash",
  bash: "bash",
  zsh: "bash",
  fish: "bash",
  ps1: "powershell",
  bat: "dos",
  cmd: "dos",
  diff: "diff",
  patch: "diff",
  pl: "perl",
  pm: "perl",
};

const LANGUAGE_ALIASES: Record<string, string> = {
  ...Object.fromEntries(Object.entries(LANGUAGE_DEFINITIONS).map(([name]) => [name, name])),
  ...Object.fromEntries(
    Object.entries(LANGUAGE_DEFINITIONS).flatMap(([name, definition]) =>
      (definition.aliases ?? []).map((alias) => [alias, name])
    )
  ),
  shell: "bash",
  plaintext: "text",
  text: "text",
  plain: "text",
};

export function normalizeLanguageAlias(lang?: string | null): string | null {
  const value = (lang ?? "").trim().toLowerCase().replace(/^\./, "");
  if (!value) return null;
  if (value.includes("/") || value.includes("\\")) return detectLanguageFromPath(value);
  return LANGUAGE_ALIASES[value] ?? PATH_LANGUAGE_MAP[value] ?? null;
}

export function detectLanguageFromPath(filePath?: string | null): string | null {
  if (!filePath) return null;
  const base = filePath.split(/[\\/]/).pop() ?? "";
  const lower = base.toLowerCase();
  if (lower === "dockerfile" || lower.startsWith("dockerfile.")) return "dockerfile";
  if (lower === "makefile" || lower === "gnumakefile") return "makefile";
  if (lower === ".env" || lower.startsWith(".env.")) return "ini";
  if (lower === ".zshrc" || lower === ".bashrc" || lower === ".profile" || lower === ".fishrc") return "bash";
  if (lower === ".gitignore" || lower === ".dockerignore") return "ini";
  if (lower === "cargo.toml" || lower === "cargo.lock") return "ini";
  if (lower === "nginx.conf" || lower === "nginx.conf.template") return "nginx";
  const ext = lower.includes(".") ? lower.slice(lower.lastIndexOf(".") + 1) : lower;
  return PATH_LANGUAGE_MAP[ext] ?? LANGUAGE_ALIASES[ext] ?? null;
}

function resolveLanguage(langOrPath?: string | null): string | null {
  if (!langOrPath) return null;
  const trimmed = langOrPath.trim();
  const pathLike = /[\\/]/.test(trimmed) || /(^|[\\/])(?:dockerfile|makefile|\.env(?:\.|$)|\.zshrc|\.bashrc)$/i.test(trimmed);
  return pathLike ? detectLanguageFromPath(trimmed) : normalizeLanguageAlias(trimmed) ?? detectLanguageFromPath(trimmed);
}

function escapeHtml(value: string): string {
  return value.replace(/[&<>"']/g, (character) => {
    switch (character) {
      case "&": return "&amp;";
      case "<": return "&lt;";
      case ">": return "&gt;";
      case '"': return "&quot;";
      default: return "&#39;";
    }
  });
}

export function highlightCodeToHtml(code: string, langOrPath?: string | null): string {
  const language = resolveLanguage(langOrPath);
  if (!language || language === "text" || !hljs.getLanguage(language)) return escapeHtml(code);
  try {
    return hljs.highlight(code, { language, ignoreIllegals: true }).value;
  } catch {
    return escapeHtml(code);
  }
}

function decodeEntities(text: string): string {
  return text.replace(/&(?:amp|lt|gt|quot|apos|#x[0-9a-fA-F]+|#\d+);/g, (entity) => {
    switch (entity) {
      case "&amp;":
        return "&";
      case "&lt;":
        return "<";
      case "&gt;":
        return ">";
      case "&quot;":
        return '"';
      case "&apos;":
        return "'";
      default: {
        if (entity.startsWith("&#x") || entity.startsWith("&#X")) {
          const cp = Number.parseInt(entity.slice(3, -1), 16);
          return Number.isFinite(cp) && cp >= 0 && cp <= 0x10ffff
            ? String.fromCodePoint(cp)
            : entity;
        }
        const cp = Number.parseInt(entity.slice(2, -1), 10);
        return Number.isFinite(cp) && cp >= 0 && cp <= 0x10ffff
          ? String.fromCodePoint(cp)
          : entity;
      }
    }
  });
}

function htmlToReactNodes(html: string): React.ReactNode[] {
  type Frame = { className?: string; children: React.ReactNode[] };
  const root: Frame = { children: [] };
  const stack: Frame[] = [root];
  const token = /<span class="([^"]+)">|<\/span>/g;
  let last = 0;
  let match: RegExpExecArray | null;
  const appendText = (text: string) => {
    if (text) stack[stack.length - 1].children.push(decodeEntities(text));
  };
  while ((match = token.exec(html)) !== null) {
    appendText(html.slice(last, match.index));
    if (match[0] === "</span>") {
      if (stack.length > 1) {
        const frame = stack.pop()!;
        stack[stack.length - 1].children.push(
          React.createElement("span", { className: frame.className, key: stack[stack.length - 1].children.length }, frame.children)
        );
      } else {
        appendText(match[0]);
      }
    } else {
      const className = match[1]
        .split(/\s+/)
        .filter((name) => /^hljs-[\w-]+$/.test(name))
        .join(" ") || "hljs-plain";
      stack.push({ className, children: [] });
    }
    last = token.lastIndex;
  }
  appendText(html.slice(last));
  while (stack.length > 1) {
    const frame = stack.pop()!;
    stack[stack.length - 1].children.push(
      React.createElement("span", { className: frame.className, key: stack[stack.length - 1].children.length }, frame.children)
    );
  }
  return root.children;
}

function htmlToTokens(html: string): SyntaxHighlightToken[] {
  const tokens: SyntaxHighlightToken[] = [];
  const token = /<span class="([^"]+)">|<\/span>/g;
  const stack: string[] = [];
  let last = 0;
  let match: RegExpExecArray | null;
  const push = (text: string) => {
    if (!text) return;
    const kind = stack[stack.length - 1] ?? "plain";
    const previous = tokens[tokens.length - 1];
    if (previous?.kind === kind) previous.text += decodeEntities(text);
    else tokens.push({ kind, text: decodeEntities(text) });
  };
  while ((match = token.exec(html)) !== null) {
    push(html.slice(last, match.index));
    if (match[0] === "</span>") stack.pop();
    else {
      const className = match[1]
        .split(/\s+/)
        .find((name) => /^hljs-[\w-]+$/.test(name));
      stack.push(className ?? "hljs-plain");
    }
    last = token.lastIndex;
  }
  push(html.slice(last));
  return tokens.length > 0 ? tokens : [{ kind: "plain", text: "" }];
}

// A bounded LRU shared by the diff viewer, file preview and Markdown. Keep the
// HTML lazy conversions together so a second representation never reruns hljs.
interface HighlightEntry {
  html: string;
  nodes?: React.ReactNode[];
  tokens?: SyntaxHighlightToken[];
  lines?: SyntaxHighlightToken[][];
}
const lineCache = new Map<string, HighlightEntry>();
const LINE_CACHE_LIMIT = 2400;
const CACHE_CHAR_LIMIT = 1_000_000;
let cachedChars = 0;

function cachedHighlight(source: string, langOrPath?: string | null): HighlightEntry {
  const language = resolveLanguage(langOrPath) ?? "text";
  const key = `${language}\u0000${source}`;
  const cached = lineCache.get(key);
  if (cached) {
    lineCache.delete(key);
    lineCache.set(key, cached);
    return cached;
  }
  const entry = { html: highlightCodeToHtml(source, language) };
  const cost = key.length + entry.html.length;
  if (cost > CACHE_CHAR_LIMIT) return entry;
  while (lineCache.size >= LINE_CACHE_LIMIT || cachedChars + cost > CACHE_CHAR_LIMIT) {
    const oldest = lineCache.keys().next().value!;
    cachedChars -= oldest.length + lineCache.get(oldest)!.html.length;
    lineCache.delete(oldest);
  }
  cachedChars += cost;
  lineCache.set(key, entry);
  return entry;
}

export function highlightCodeLine(line: string, langOrPath?: string | null): React.ReactNode {
  const entry = cachedHighlight(line, langOrPath);
  return entry.nodes ??= htmlToReactNodes(entry.html);
}

export function highlightCodeLineTokens(line: string, langOrPath?: string | null): SyntaxHighlightToken[] {
  const entry = cachedHighlight(line, langOrPath);
  return entry.tokens ??= htmlToTokens(entry.html);
}

/** Tokenize once with full lexical context, then split spans at line boundaries. */
export function highlightCodeBlockLines(source: string, langOrPath?: string | null): SyntaxHighlightToken[][] {
  const entry = cachedHighlight(source, langOrPath);
  if (entry.lines) return entry.lines;
  const lines: SyntaxHighlightToken[][] = [[]];
  for (const token of entry.tokens ??= htmlToTokens(entry.html)) {
    const kind = token.kind.replace(/^hljs-/, "");
    token.text.split("\n").forEach((text, index) => {
      if (index) lines.push([]);
      if (text) lines[lines.length - 1].push({ kind, text });
    });
  }
  return entry.lines = lines;
}

export function highlightUnifiedDiffLine(rawLine: string, filePath?: string | null): {
  prefix: string;
  kind: UnifiedDiffLineKind;
  highlightedContent: React.ReactNode;
} {
  if (rawLine.startsWith("@@")) return { prefix: "", kind: "hunk", highlightedContent: rawLine };
  if (rawLine.startsWith("+++") || rawLine.startsWith("---") || /^(?:diff |index |new file|deleted file|similarity|rename|\\ No newline)/.test(rawLine)) {
    return { prefix: "", kind: "meta", highlightedContent: rawLine };
  }
  const marker = rawLine[0];
  const kind: UnifiedDiffLineKind = marker === "+" ? "add" : marker === "-" ? "del" : marker === " " ? "context" : "meta";
  const hasMarker = kind !== "meta";
  const content = hasMarker ? rawLine.slice(1) : rawLine;
  return {
    prefix: hasMarker ? marker : "",
    kind,
    highlightedContent: highlightCodeLine(content, filePath),
  };
}

export function extractUnifiedDiffPath(diffText: string, fallback?: string | null): string | null {
  const header = diffText.split("\n").find((line) => line.startsWith("+++ "));
  if (header) {
    const target = header.slice(4).trim().split("\t")[0];
    if (target && target !== "/dev/null") return target.replace(/^b\//, "");
  }
  return fallback ?? null;
}
