/**
 * Nexus Desktop — Global Crash & Error Diagnostic Collector
 *
 * Maintains a bounded 30-entry ring buffer of frontend-redacted runtime errors,
 * persists unacknowledged crashes to `localStorage`, emits live subscriber updates
 * for non-intrusive auto-prompt banners, and constructs clean prefilled GitHub
 * Issue URLs for one-click issue reporting.
 */

export type DiagnosticErrorSource =
  | "react_boundary"
  | "window_error"
  | "unhandled_rejection"
  | "daemon_transport"
  | "manual";

export interface DiagnosticErrorEntry {
  id: string;
  timestampMs: number;
  source: DiagnosticErrorSource;
  message: string;
  stack?: string;
  componentStack?: string;
}

export interface RecordDiagnosticErrorInput {
  source: DiagnosticErrorSource;
  message: string;
  stack?: string;
  componentStack?: string;
  timestampMs?: number;
  /** Override whether this entry is stored as an unacknowledged crash. */
  markUnackedCrash?: boolean;
}

export interface PrefilledGitHubIssueOptions {
  repoSlug?: string;
  title: string;
  body: string;
  labels?: readonly string[];
}

export interface ClientFallbackDiagnosticsOptions {
  appVersion?: string;
  daemonVersion?: string;
  transportMode?: string;
  daemonBootId?: string;
  repoSlug?: string;
  recentErrors?: ReadonlyArray<DiagnosticErrorEntry | string>;
}

export type DiagnosticErrorListener = (
  entry: DiagnosticErrorEntry,
  recent: DiagnosticErrorEntry[]
) => void;

import { APP_VERSION } from "./appVersion";

export const DEFAULT_GITHUB_REPO_SLUG = "DestroyedTeam/Nexus";
export const MAX_DIAGNOSTIC_ERRORS = 30;
export const UNACKED_CRASH_STORAGE_KEY = "nexus.feedback.unacked_crash.v1";

const MAX_ISSUE_URL_LENGTH = 7200;
const REPO_SLUG_PATTERN = /^[A-Za-z0-9_.-]+\/[A-Za-z0-9_.-]+$/;

const ringBuffer: DiagnosticErrorEntry[] = [];
const listeners = new Set<DiagnosticErrorListener>();

let idCounter = 0;

function generateDiagnosticId(timestampMs: number): string {
  idCounter = (idCounter + 1) % 100_000;
  return `diag-${timestampMs.toString(36)}-${idCounter.toString(36)}`;
}

/**
 * Strictly redacts API secrets, OAuth/PAT tokens, Bearer credentials,
 * key-value secret params, and local OS home directory usernames.
 */
export function sanitizeDiagnosticText(text: string): string {
  if (!text || typeof text !== "string") {
    return "";
  }

  let out = text;

  // 1. OpenAI / Anthropic / provider `sk-*` keys
  out = out.replace(
    /\bsk-(?:proj-|ant-|live-|test-|or-)?[A-Za-z0-9_-]{8,}\b/g,
    "[REDACTED_KEY]"
  );

  // 2. GitHub OAuth / PAT tokens (`gho_*`, `ghp_*`, `ghu_*`, `ghs_*`, `ghr_*`, `github_pat_*`)
  out = out.replace(
    /\b(?:gh[pousr]_[A-Za-z0-9_]{8,}|github_pat_[A-Za-z0-9_]{12,})\b/g,
    "[REDACTED_GH_TOKEN]"
  );

  // 2b. Slack tokens (`xoxb-*`, `xoxp-*`, `xoxa-*`, `xoxr-*`, `xoxs-*`)
  out = out.replace(/\bxox[bpars]-[0-9A-Za-z_-]{8,}/g, "[REDACTED_SLACK_TOKEN]");

  // 2c. Google API keys (`AIza...`)
  out = out.replace(/\bAIza[0-9A-Za-z_-]{20,}/g, "[REDACTED_GOOGLE_KEY]");

  // 3. Bearer authorization headers & tokens
  out = out.replace(
    /\b(Bearer)\s+[A-Za-z0-9._~+/=-]{6,}/gi,
    "$1 [REDACTED_TOKEN]"
  );

  // 4. Query / env / JSON secret assignments (`api_key=...`, `"password": "..."`, `client_secret=...`, `secret_key=...`, etc.)
  out = out.replace(
    /(\b(?:api[_-]?key|access[_-]?token|refresh[_-]?token|auth[_-]?token|client[_-]?secret|secret[_-]?key|private[_-]?key|password|passwd)\b["']?\s*[:=]\s*["']?)([^"'\s&;,}\]]+)/gi,
    "$1[REDACTED]"
  );

  // 5. macOS / Linux / Windows home directory usernames
  out = out.replace(/\/Users\/[^/\s:'")\]}]+/g, "~");
  out = out.replace(/\/home\/[^/\s:'")\]}]+/g, "~");
  out = out.replace(/[A-Za-z]:\\Users\\[^\\\s:'")\]}]+/gi, "~");
  out = out.replace(/[A-Za-z]:\/Users\/[^/\s:'")\]}]+/gi, "~");

  return out;
}

/** Alias for `sanitizeDiagnosticText` used across diagnostic collectors and tests. */
export const redactDiagnosticsText = sanitizeDiagnosticText;

function sanitizeOptionalText(value: string | undefined, maxLen = 4000): string | undefined {
  if (!value) return undefined;
  const cleaned = sanitizeDiagnosticText(value).trim();
  if (!cleaned) return undefined;
  if (cleaned.length <= maxLen) return cleaned;
  return `${cleaned.slice(0, maxLen)}\n...[truncated]`;
}

function getSafeStorage(): Storage | null {
  try {
    if (typeof window !== "undefined" && window.localStorage) {
      return window.localStorage;
    }
  } catch {
    // Ignore restricted storage environments.
  }
  return null;
}

function persistUnackedCrash(entry: DiagnosticErrorEntry): void {
  const storage = getSafeStorage();
  if (!storage) return;
  try {
    storage.setItem(UNACKED_CRASH_STORAGE_KEY, JSON.stringify(entry));
  } catch {
    // Ignore quota or serialization errors.
  }
}

export function getUnackedCrash(): DiagnosticErrorEntry | null {
  const storage = getSafeStorage();
  if (!storage) return null;
  try {
    const raw = storage.getItem(UNACKED_CRASH_STORAGE_KEY);
    if (!raw) return null;
    const parsed = JSON.parse(raw) as Partial<DiagnosticErrorEntry> | null;
    if (!parsed || typeof parsed.message !== "string" || typeof parsed.source !== "string") {
      return null;
    }
    return {
      id: typeof parsed.id === "string" ? parsed.id : generateDiagnosticId(Date.now()),
      timestampMs:
        typeof parsed.timestampMs === "number" && Number.isFinite(parsed.timestampMs)
          ? parsed.timestampMs
          : Date.now(),
      source: parsed.source as DiagnosticErrorSource,
      message: sanitizeDiagnosticText(parsed.message),
      stack: sanitizeOptionalText(parsed.stack),
      componentStack: sanitizeOptionalText(parsed.componentStack),
    };
  } catch {
    return null;
  }
}

export function clearUnackedCrash(): void {
  const storage = getSafeStorage();
  if (!storage) return;
  try {
    storage.removeItem(UNACKED_CRASH_STORAGE_KEY);
  } catch {
    // Ignore storage errors.
  }
}

export function getRecentDiagnosticErrors(): DiagnosticErrorEntry[] {
  return ringBuffer.map((item) => ({ ...item }));
}

export function clearDiagnosticErrors(): void {
  ringBuffer.length = 0;
}

export function formatDiagnosticErrorsAsStrings(
  entries: readonly DiagnosticErrorEntry[] = ringBuffer
): string[] {
  return entries.map((entry) => {
    const ts = new Date(entry.timestampMs).toISOString();
    const head = `[${ts}] (${entry.source}) ${entry.message}`;
    const firstFrame = entry.stack
      ?.split("\n")
      .map((line) => line.trim())
      .find((line) => line && !line.includes(entry.message));
    return firstFrame ? `${head} | ${firstFrame}` : head;
  });
}

export function recordDiagnosticError(
  input: RecordDiagnosticErrorInput
): DiagnosticErrorEntry {
  const timestampMs =
    typeof input.timestampMs === "number" && Number.isFinite(input.timestampMs)
      ? input.timestampMs
      : Date.now();

  const sanitizedMessage =
    sanitizeDiagnosticText(input.message || "Unknown runtime error").trim() ||
    "Unknown runtime error";

  const entry: DiagnosticErrorEntry = {
    id: generateDiagnosticId(timestampMs),
    timestampMs,
    source: input.source,
    message: sanitizedMessage,
    stack: sanitizeOptionalText(input.stack),
    componentStack: sanitizeOptionalText(input.componentStack),
  };

  ringBuffer.push(entry);
  if (ringBuffer.length > MAX_DIAGNOSTIC_ERRORS) {
    ringBuffer.splice(0, ringBuffer.length - MAX_DIAGNOSTIC_ERRORS);
  }

  const shouldMarkCrash =
    input.markUnackedCrash ??
    (input.source === "react_boundary" ||
      input.source === "window_error" ||
      input.source === "unhandled_rejection");

  if (shouldMarkCrash) {
    persistUnackedCrash(entry);
  }

  const snapshot = getRecentDiagnosticErrors();
  for (const listener of Array.from(listeners)) {
    try {
      listener(entry, snapshot);
    } catch {
      // Never let a subscriber break error collection.
    }
  }

  return entry;
}

export function subscribeDiagnosticErrors(cb: DiagnosticErrorListener): () => void {
  listeners.add(cb);
  return () => {
    listeners.delete(cb);
  };
}

function extractUnknownError(reason: unknown): { message: string; stack?: string } {
  if (reason instanceof Error) {
    return {
      message: reason.message || reason.name || "Unhandled error",
      stack: reason.stack,
    };
  }
  if (typeof reason === "string") {
    return { message: reason };
  }
  if (reason && typeof reason === "object") {
    const record = reason as Record<string, unknown>;
    const msg =
      typeof record.message === "string"
        ? record.message
        : (() => {
            try {
              return JSON.stringify(reason);
            } catch {
              return String(reason);
            }
          })();
    const stack = typeof record.stack === "string" ? record.stack : undefined;
    return { message: msg, stack };
  }
  return { message: String(reason ?? "Unhandled promise rejection") };
}

/**
 * Registers global `window` `error` and `unhandledrejection` listeners.
 * Returns a cleanup function suitable for `useEffect`.
 */
export function installGlobalErrorCapture(): () => void {
  if (typeof window === "undefined") {
    return () => {};
  }

  let active = true;

  const handleWindowError = (event: ErrorEvent) => {
    if (!active) return;
    const err = event.error instanceof Error ? event.error : null;
    const location =
      event.filename && event.lineno
        ? ` (${event.filename}:${event.lineno}:${event.colno ?? 0})`
        : "";
    const rawMessage = err?.message || event.message || "Uncaught window error";
    recordDiagnosticError({
      source: "window_error",
      message: `${rawMessage}${location}`,
      stack: err?.stack,
      markUnackedCrash: true,
    });
  };

  const handleUnhandledRejection = (event: PromiseRejectionEvent) => {
    if (!active) return;
    const { message, stack } = extractUnknownError(event.reason);
    recordDiagnosticError({
      source: "unhandled_rejection",
      message,
      stack,
      markUnackedCrash: true,
    });
  };

  window.addEventListener("error", handleWindowError);
  window.addEventListener("unhandledrejection", handleUnhandledRejection);

  return () => {
    if (!active) return;
    active = false;
    window.removeEventListener("error", handleWindowError);
    window.removeEventListener("unhandledrejection", handleUnhandledRejection);
  };
}

export function normalizeRepoSlug(repoSlug?: string): string {
  const trimmed = (repoSlug ?? "")
    .trim()
    .replace(/^https?:\/\/github\.com\//i, "")
    .replace(/\.git$/i, "")
    .replace(/^\/+|\/+$/g, "");
  return REPO_SLUG_PATTERN.test(trimmed) ? trimmed : DEFAULT_GITHUB_REPO_SLUG;
}

/**
 * Builds a clean, prefilled GitHub new-issue URL with automatic text redaction
 * and safe query-string length clamping.
 */
export function buildPrefilledGitHubIssueUrl({
  repoSlug,
  title,
  body,
  labels,
}: PrefilledGitHubIssueOptions): string {
  const slug = normalizeRepoSlug(repoSlug);
  const baseUrl = `https://github.com/${slug}/issues/new`;

  const cleanTitle = sanitizeDiagnosticText(title || "").trim().slice(0, 200);
  const cleanLabels = (labels ?? [])
    .map((label) => sanitizeDiagnosticText(label).trim())
    .filter(Boolean);

  let cleanBody = sanitizeDiagnosticText(body || "").trim();

  const buildUrl = (candidateBody: string): string => {
    const params = new URLSearchParams();
    if (cleanTitle) params.set("title", cleanTitle);
    if (candidateBody) params.set("body", candidateBody);
    if (cleanLabels.length > 0) params.set("labels", cleanLabels.join(","));
    const qs = params.toString();
    return qs ? `${baseUrl}?${qs}` : baseUrl;
  };

  let url = buildUrl(cleanBody);
  if (url.length > MAX_ISSUE_URL_LENGTH && cleanBody.length > 400) {
    const overflow = url.length - MAX_ISSUE_URL_LENGTH;
    const targetLen = Math.max(300, cleanBody.length - Math.ceil(overflow * 0.75) - 96);
    cleanBody = `${cleanBody.slice(0, targetLen)}\n\n<!-- Truncated to fit URL length limit -->`;
    url = buildUrl(cleanBody);
  }

  return url;
}

/**
 * Builds a client-side sanitized Markdown diagnostic bundle when daemon-side
 * diagnostics are unavailable or offline.
 */
export function buildClientFallbackDiagnosticsMarkdown(
  options: ClientFallbackDiagnosticsOptions = {}
): string {
  const repoSlug = normalizeRepoSlug(options.repoSlug);
  const appVersion = options.appVersion
    ? `v${options.appVersion.replace(/^v/i, "")}`
    : `v${APP_VERSION}`;
  const daemonInfo = options.daemonVersion
    ? `${options.daemonVersion}${options.transportMode ? ` (${options.transportMode})` : ""}`
    : options.transportMode || "nexusd · UDS v1";

  const platform =
    typeof navigator !== "undefined" ? sanitizeDiagnosticText(navigator.platform || "unknown") : "unknown";
  const language =
    typeof navigator !== "undefined" ? sanitizeDiagnosticText(navigator.language || "unknown") : "unknown";
  const viewport =
    typeof window !== "undefined"
      ? `${window.innerWidth}x${window.innerHeight} @${window.devicePixelRatio || 1}x`
      : "n/a";

  const rawErrors = options.recentErrors ?? getRecentDiagnosticErrors();
  const formattedErrors = rawErrors.map((item) =>
    typeof item === "string"
      ? sanitizeDiagnosticText(item)
      : formatDiagnosticErrorsAsStrings([item])[0] ?? ""
  );

  const lines: string[] = [
    "### Nexus Desktop Diagnostics (Sanitized)",
    "",
    `- **Repository**: \`${repoSlug}\``,
    `- **Desktop Version**: \`${appVersion}\``,
    `- **Daemon / Transport**: \`${sanitizeDiagnosticText(daemonInfo)}\``,
  ];

  if (options.daemonBootId) {
    lines.push(`- **Daemon Boot ID**: \`${sanitizeDiagnosticText(options.daemonBootId)}\``);
  }

  lines.push(
    `- **Platform / Locale**: \`${platform}\` / \`${language}\``,
    `- **Viewport**: \`${viewport}\``,
    `- **Captured At**: \`${new Date().toISOString()}\``,
    "- **Redaction**: API keys (`sk-*`, `gho_*`, `ghp_*`, `xox*-*`, `AIza*`), `Bearer` tokens, secret params, and home paths (`~`) automatically stripped."
  );

  if (formattedErrors.length > 0) {
    lines.push("", "#### Recent Sanitized Client Errors", "```text");
    for (const errLine of formattedErrors.slice(-10)) {
      lines.push(errLine);
    }
    lines.push("```");
  }

  return sanitizeDiagnosticText(lines.join("\n"));
}

/**
 * Safely opens an external `http:` or `https:` URL in a new browser context.
 */
export function openExternalUrlSafe(url: string): boolean {
  try {
    const parsed = new URL(url);
    if (parsed.protocol !== "https:" && parsed.protocol !== "http:") {
      return false;
    }
    if (typeof window !== "undefined" && typeof window.open === "function") {
      window.open(parsed.toString(), "_blank", "noopener,noreferrer");
      return true;
    }
  } catch {
    return false;
  }
  return false;
}
