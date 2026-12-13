import type { ToolCallStatus, ToolCallTrace } from "./wireProtocol";

export interface FormattedToolPresentation {
  title: string;
  detail: string | null;
  serverBadge: string | null;
  rawToolName: string;
  effectiveStatus: ToolCallStatus;
  errorReason: string | null;
}

function tryParseJsonObject(raw: string | null | undefined): Record<string, unknown> | null {
  if (!raw) return null;
  const trimmed = raw.trim();
  if (!trimmed.startsWith("{")) return null;
  try {
    const parsed: unknown = JSON.parse(trimmed);
    if (parsed && typeof parsed === "object" && !Array.isArray(parsed)) {
      return parsed as Record<string, unknown>;
    }
  } catch {
    // Fallback to regex extraction below
  }
  return null;
}

function truncateText(text: string, maxLen = 56): string {
  const singleLine = text.replace(/\s+/g, " ").trim();
  if (singleLine.length <= maxLen) return singleLine;
  return `${singleLine.slice(0, maxLen - 1)}…`;
}

function pickFirstString(
  obj: Record<string, unknown> | null,
  keys: readonly string[]
): string | null {
  if (!obj) return null;
  for (const key of keys) {
    const val = obj[key];
    if (typeof val === "string" && val.trim().length > 0) {
      return val.trim();
    }
  }
  return null;
}

function looksLikeRawJsonBlob(text: string): boolean {
  const t = text.trim();
  return (
    (t.startsWith("{") && (t.includes('":') || t.endsWith("}"))) ||
    (t.startsWith("[") && (t.includes('":') || t.endsWith("]")))
  );
}

function humanizeIdentifier(raw: string): string {
  return raw
    .replace(/[_-]+/g, " ")
    .replace(/\s+/g, " ")
    .trim()
    .replace(/\b[a-z]/g, (ch) => ch.toUpperCase());
}

function basenameOf(path: string): string {
  const parts = path.split(/[\\/]/).filter(Boolean);
  return parts[parts.length - 1] ?? path;
}

export function formatPrettyJson(raw: string | null | undefined): string {
  if (!raw) return "";
  const trimmed = raw.trim();
  if (!trimmed) return "";
  try {
    const parsed: unknown = JSON.parse(trimmed);
    return JSON.stringify(parsed, null, 2);
  } catch {
    return raw;
  }
}

export function formatDurationMsCompact(ms: number): string {
  if (ms < 1000) return `${Math.max(0, Math.round(ms))}ms`;
  const sec = ms / 1000;
  if (sec < 60) return `${sec.toFixed(1)}s`;
  const mins = Math.floor(sec / 60);
  const rem = Math.round(sec % 60);
  return `${mins}m ${rem}s`;
}

export function formatTurnDurationSummary(ms: number): string {
  if (ms <= 0) return "";
  if (ms < 100) return `${Math.round(ms)}ms`;
  const sec = ms / 1000;
  if (sec < 60) return `${sec.toFixed(1)}s`;
  const mins = Math.floor(sec / 60);
  const rem = Math.round(sec % 60);
  return `${mins}m ${rem}s`;
}

export function resolveEffectiveToolStatus(trace: ToolCallTrace): ToolCallStatus {
  if (trace.status === "failed" || trace.status === "denied") {
    return trace.status;
  }
  if (trace.status === "running" || trace.status === "pending") {
    return trace.status;
  }
  const out = trace.output_preview ?? "";
  if (out) {
    if (
      /"goal_verified"\s*:\s*false/i.test(out) ||
      /"code"\s*:\s*"(?:invalid_arguments|resource_unknown|window_not_found|target_not_found|permission_denied|sandbox_denied|not_found|timeout|timed_out|internal_error)"/i.test(
        out
      ) ||
      /"ok"\s*:\s*false/i.test(out) ||
      /"success"\s*:\s*false/i.test(out)
    ) {
      return "failed";
    }
  }
  return trace.status;
}

export function extractToolErrorReason(
  trace: ToolCallTrace,
  effectiveStatus: ToolCallStatus,
  isEn: boolean
): string | null {
  if (effectiveStatus !== "failed" && effectiveStatus !== "denied") return null;
  const haystack = `${trace.output_preview ?? ""} ${trace.summary ?? ""}`;
  if (/invalid_arguments/i.test(haystack)) {
    return isEn ? "Invalid args" : "参数无效";
  }
  if (/resource_unknown|window_not_found|target_not_found/i.test(haystack)) {
    return isEn ? "Unknown target" : "目标句柄未知";
  }
  if (/sandbox|seatbelt|permission_denied|forbidden|denied/i.test(haystack) || effectiveStatus === "denied") {
    return isEn ? "Blocked" : "沙箱拦截";
  }
  if (/timeout|timed_out/i.test(haystack)) {
    return isEn ? "Timed out" : "执行超时";
  }
  if (/"goal_verified"\s*:\s*false/i.test(haystack)) {
    return isEn ? "Not verified" : "目标未达成";
  }
  return isEn ? "Failed" : "执行失败";
}

const COMPUTER_SUBTOOL_MAP: Record<string, { zh: string; en: string }> = {
  "computer.discover": { zh: "桌面窗口发现", en: "Discover desktop windows" },
  "computer.observe": { zh: "桌面界面观察", en: "Observe desktop UI" },
  "computer.capture_visual": { zh: "桌面窗口截图", en: "Capture desktop window" },
  "computer.screenshot": { zh: "桌面窗口截图", en: "Capture desktop window" },
  "computer.targets": { zh: "查询桌面设备目标", en: "List desktop targets" },
  "computer.click": { zh: "桌面点击操作", en: "Click desktop target" },
  "computer.double_click": { zh: "桌面双击操作", en: "Double-click target" },
  "computer.hover": { zh: "桌面悬停定位", en: "Hover desktop target" },
  "computer.type": { zh: "桌面文本输入", en: "Type into desktop" },
  "computer.type_text": { zh: "桌面文本输入", en: "Type into desktop" },
  "computer.set_text": { zh: "填充桌面输入文本", en: "Set desktop text" },
  "computer.hotkey": { zh: "执行桌面快捷键", en: "Press desktop hotkey" },
  "computer.press_hotkey": { zh: "执行桌面快捷键", en: "Press desktop hotkey" },
  "computer.press_key": { zh: "发送桌面按键", en: "Press desktop key" },
  "computer.scroll": { zh: "滚动桌面视图", en: "Scroll desktop view" },
  "computer.drag": { zh: "拖拽桌面元素", en: "Drag desktop element" },
  "computer.focus": { zh: "聚焦目标窗口", en: "Focus desktop window" },
  "computer.focus_window": { zh: "聚焦目标窗口", en: "Focus desktop window" },
  "computer.activate_window": { zh: "激活目标窗口", en: "Activate desktop window" },
  "computer.launch": { zh: "启动桌面应用", en: "Launch application" },
  "computer.launch_application": { zh: "启动桌面应用", en: "Launch application" },
  "computer.verify": { zh: "核验桌面操作结果", en: "Verify desktop state" },
  "computer.claim": { zh: "申请窗口操控租约", en: "Claim window lease" },
  "computer.release": { zh: "释放窗口操控租约", en: "Release window lease" },
  "computer.act": { zh: "执行桌面交互动作", en: "Execute desktop action" },
  "computer.act_checked": { zh: "执行并核验桌面动作", en: "Execute verified action" },
};

function extractComputerUseSubtool(
  argsObj: Record<string, unknown> | null,
  rawArgs: string | null
): { subtool: string | null; subArgs: Record<string, unknown> | null } {
  let subtool: string | null = null;
  let subArgs: Record<string, unknown> | null = null;

  if (argsObj) {
    subtool = pickFirstString(argsObj, ["tool_name", "tool", "action", "name"]);
    const nested = argsObj.arguments ?? argsObj.args ?? argsObj.input;
    if (nested && typeof nested === "object" && !Array.isArray(nested)) {
      subArgs = nested as Record<string, unknown>;
    } else if (typeof nested === "string") {
      subArgs = tryParseJsonObject(nested);
    }
  }
  if (!subtool && rawArgs) {
    const m = /"tool_name"\s*:\s*"([^"]+)"/i.exec(rawArgs);
    if (m?.[1]) subtool = m[1];
  }
  return { subtool, subArgs: subArgs ?? argsObj };
}

function summarizeComputerUseDetail(
  subArgs: Record<string, unknown> | null,
  rawArgs: string | null
): string | null {
  const parts: string[] = [];
  const pushUnique = (val: string | null) => {
    if (!val) return;
    const clean = truncateText(val, 28);
    if (clean && !parts.includes(clean)) parts.push(clean);
  };

  if (subArgs) {
    pushUnique(
      pickFirstString(subArgs, [
        "app_name",
        "app",
        "application",
        "window_title",
        "title",
        "query",
        "target",
        "target_app",
        "filter",
        "bundle_id",
        "text",
        "selector",
      ])
    );
    pushUnique(pickFirstString(subArgs, ["host", "device_id", "device", "target_id", "window_id"]));
  }
  if (parts.length === 0 && rawArgs) {
    const appM = /"(?:app_name|app|window_title|query|target|host|device_id)"\s*:\s*"([^"]+)"/i.exec(
      rawArgs
    );
    if (appM?.[1]) pushUnique(appM[1]);
  }
  return parts.length > 0 ? truncateText(parts.slice(0, 2).join(" · "), 52) : null;
}

export function formatToolStepPresentation(
  trace: ToolCallTrace,
  isEn: boolean
): FormattedToolPresentation {
  const rawName = trace.tool_name;
  const lower = rawName.toLowerCase();
  const argsObj = tryParseJsonObject(trace.arguments_preview);
  const effectiveStatus = resolveEffectiveToolStatus(trace);
  const errorReason = extractToolErrorReason(trace, effectiveStatus, isEn);

  const cleanSummary =
    trace.summary &&
    !looksLikeRawJsonBlob(trace.summary) &&
    trace.summary.trim().toLowerCase() !== lower
      ? truncateText(trace.summary, 58)
      : null;

  // 1. Builtin RWI / Computer Use MCP tools
  if (lower === "mcp__nexus-computer-use__computer_use_call" || lower === "computer_use_call") {
    const { subtool, subArgs } = extractComputerUseSubtool(argsObj, trace.arguments_preview);
    const mapped = subtool ? COMPUTER_SUBTOOL_MAP[subtool.toLowerCase()] : undefined;
    const title = mapped
      ? isEn
        ? mapped.en
        : mapped.zh
      : subtool
        ? isEn
          ? `Desktop Control · ${subtool}`
          : `RWI 桌面操控 · ${subtool}`
        : isEn
          ? "Desktop Control Action"
          : "RWI 桌面操控";
    const detail = summarizeComputerUseDetail(subArgs, trace.arguments_preview);
    return {
      title,
      detail,
      serverBadge: "RWI",
      rawToolName: rawName,
      effectiveStatus,
      errorReason,
    };
  }

  if (
    lower === "mcp__nexus-computer-use__computer_use_targets" ||
    lower === "computer_use_targets"
  ) {
    return {
      title: isEn ? "List desktop targets & windows" : "查询桌面设备与窗口目标",
      detail: summarizeComputerUseDetail(argsObj, trace.arguments_preview),
      serverBadge: "RWI",
      rawToolName: rawName,
      effectiveStatus,
      errorReason,
    };
  }

  if (lower === "mcp__nexus-computer-use__computer_use_route" || lower === "computer_use_route") {
    const detail =
      pickFirstString(argsObj, ["intent", "prompt", "query", "task"]) ??
      summarizeComputerUseDetail(argsObj, trace.arguments_preview);
    return {
      title: isEn ? "Route desktop control intent" : "桌面操控意图路由",
      detail: detail ? truncateText(detail, 52) : null,
      serverBadge: "RWI",
      rawToolName: rawName,
      effectiveStatus,
      errorReason,
    };
  }

  if (
    lower === "mcp__nexus-computer-use__computer_use_status" ||
    lower === "computer_use_status"
  ) {
    return {
      title: isEn ? "Check desktop control engine" : "检查桌面操控引擎状态",
      detail: null,
      serverBadge: "RWI",
      rawToolName: rawName,
      effectiveStatus,
      errorReason,
    };
  }

  if (
    lower === "mcp__nexus-computer-use__computer_use_describe" ||
    lower === "computer_use_describe"
  ) {
    const detail = pickFirstString(argsObj, ["tool_name", "name", "query"]);
    return {
      title: isEn ? "Inspect desktop tool schema" : "查询桌面操控工具定义",
      detail: detail ? truncateText(detail, 48) : null,
      serverBadge: "RWI",
      rawToolName: rawName,
      effectiveStatus,
      errorReason,
    };
  }

  // 2. Core built-in harness tools
  if (lower === "tool_search") {
    const query = pickFirstString(argsObj, ["query", "keyword", "pattern", "name"]);
    return {
      title: isEn ? "Search available tools" : "检索可用工具",
      detail: query ? truncateText(query, 52) : cleanSummary,
      serverBadge: null,
      rawToolName: rawName,
      effectiveStatus,
      errorReason,
    };
  }

  if (lower === "process_list") {
    const filter = pickFirstString(argsObj, ["filter", "query", "name", "pattern"]);
    return {
      title: isEn ? "List local processes" : "查询本机运行进程",
      detail: filter ? truncateText(filter, 48) : null,
      serverBadge: null,
      rawToolName: rawName,
      effectiveStatus,
      errorReason,
    };
  }

  if (
    lower === "pty_exec" ||
    lower === "shell_exec" ||
    lower === "run_command" ||
    lower === "bash" ||
    lower === "exec_command"
  ) {
    const cmd = pickFirstString(argsObj, ["command", "cmd", "script"]);
    return {
      title: isEn ? "Run terminal command" : "执行终端命令",
      detail: cmd ? truncateText(cmd, 62) : cleanSummary,
      serverBadge: null,
      rawToolName: rawName,
      effectiveStatus,
      errorReason,
    };
  }

  if (lower === "fs_read" || lower === "read_file") {
    const path = pickFirstString(argsObj, ["path", "file_path", "file"]);
    return {
      title: isEn ? "Read file" : "读取文件",
      detail: path ? basenameOf(path) : cleanSummary,
      serverBadge: null,
      rawToolName: rawName,
      effectiveStatus,
      errorReason,
    };
  }

  if (lower === "glob" || lower === "find_files") {
    const pattern = pickFirstString(argsObj, ["pattern", "glob", "path"]);
    return {
      title: isEn ? "Find files" : "匹配文件",
      detail: pattern ? truncateText(pattern, 52) : cleanSummary,
      serverBadge: null,
      rawToolName: rawName,
      effectiveStatus,
      errorReason,
    };
  }

  if (lower === "grep" || lower === "grep_search" || lower === "code_search") {
    const pattern = pickFirstString(argsObj, ["pattern", "query", "regex"]);
    return {
      title: isEn ? "Search code" : "搜索代码",
      detail: pattern ? truncateText(pattern, 52) : cleanSummary,
      serverBadge: null,
      rawToolName: rawName,
      effectiveStatus,
      errorReason,
    };
  }

  if (
    lower === "fs_edit_cas" ||
    lower === "fs_write" ||
    lower === "edit_file" ||
    lower === "write_file" ||
    lower === "apply_patch" ||
    lower === "file_op" ||
    lower === "file_batch"
  ) {
    const path = pickFirstString(argsObj, ["path", "file_path", "file", "target_path"]);
    return {
      title: isEn ? "Edit file" : "修改文件",
      detail: path ? basenameOf(path) : cleanSummary,
      serverBadge: null,
      rawToolName: rawName,
      effectiveStatus,
      errorReason,
    };
  }

  if (lower === "web_search") {
    const query = pickFirstString(argsObj, ["query", "q"]);
    return {
      title: isEn ? "Web search" : "网络检索",
      detail: query ? truncateText(query, 54) : cleanSummary,
      serverBadge: null,
      rawToolName: rawName,
      effectiveStatus,
      errorReason,
    };
  }

  if (lower === "web_fetch") {
    const url = pickFirstString(argsObj, ["url", "uri"]);
    return {
      title: isEn ? "Fetch web page" : "抓取网页内容",
      detail: url ? truncateText(url.replace(/^https?:\/\//i, ""), 52) : cleanSummary,
      serverBadge: null,
      rawToolName: rawName,
      effectiveStatus,
      errorReason,
    };
  }

  if (lower.startsWith("rag_") || lower === "memory_search") {
    const query = pickFirstString(argsObj, ["query", "q"]);
    return {
      title: isEn ? "Query knowledge base" : "检索本地知识库",
      detail: query ? truncateText(query, 52) : cleanSummary,
      serverBadge: null,
      rawToolName: rawName,
      effectiveStatus,
      errorReason,
    };
  }

  // 3. External MCP tools (`mcp__<server>__<tool>`)
  const mcpMatch = /^mcp__([^_]+(?:-[^_]+)*)__(.+)$/i.exec(rawName);
  if (mcpMatch) {
    const serverName = mcpMatch[1].replace(/^nexus-/, "");
    const toolPart = mcpMatch[2];
    const detail =
      pickFirstString(argsObj, [
        "query",
        "path",
        "file_path",
        "url",
        "title",
        "name",
        "repo",
        "command",
        "id",
      ]) ?? cleanSummary;
    return {
      title: humanizeIdentifier(toolPart),
      detail: detail ? truncateText(detail, 52) : null,
      serverBadge: serverName,
      rawToolName: rawName,
      effectiveStatus,
      errorReason,
    };
  }

  // 4. Generic readable fallback
  const fallbackArg = pickFirstString(argsObj, [
    "path",
    "file_path",
    "query",
    "command",
    "url",
    "name",
    "title",
  ]);
  return {
    title: humanizeIdentifier(rawName),
    detail: fallbackArg ? truncateText(fallbackArg, 52) : cleanSummary,
    serverBadge: null,
    rawToolName: rawName,
    effectiveStatus,
    errorReason,
  };
}

const RAW_INTERNAL_TOOL_PREFIX_RE =
  /^(?:fs_edit_cas|fs_write|fs_read|apply_patch|file_batch|file_op|edit_file|write_file|pty_exec|shell_exec|mcp__[a-z0-9_.-]+)\s*[·•:\-|]\s*/i;
const RAW_INTERNAL_TOOL_ONLY_RE =
  /^(?:fs_edit_cas|fs_write|fs_read|apply_patch|file_batch|file_op|edit_file|write_file|pty_exec|shell_exec|mcp__[a-z0-9_.-]+)$/i;
const MACHINE_DIFF_COUNT_STEP_RE =
  /^\d+\s*file\(s\)(?:\s*[·•:\-|]\s*step\s+\d+)?$/i;
const RAW_INTERNAL_TOOL_TOKEN_RE =
  /\b(?:fs_edit_cas|fs_write|fs_read|apply_patch|file_batch|file_op|pty_exec|shell_exec|mcp__[a-z0-9_.-]+)\b/gi;

/**
 * Strips internal `|nexus-hunks:{...}` metadata suffixes and raw internal tool names
 * (such as `fs_edit_cas · 2 file(s) · step 19` or `fs_write · path`) from staged diff
 * batch labels before displaying in Turn Diff capsules or Inspector chips.
 */
export function formatStagedBatchLabel(raw?: string | null, fallback = ""): string {
  if (!raw) return fallback;
  let cleaned = raw.replace(/\s*\|nexus-hunks:[\s\S]*$/, "").trim();
  if (!cleaned) return fallback;

  if (RAW_INTERNAL_TOOL_ONLY_RE.test(cleaned)) {
    return fallback;
  }
  if (RAW_INTERNAL_TOOL_PREFIX_RE.test(cleaned)) {
    cleaned = cleaned.replace(RAW_INTERNAL_TOOL_PREFIX_RE, "").trim();
    if (!cleaned || MACHINE_DIFF_COUNT_STEP_RE.test(cleaned)) {
      return fallback;
    }
  }
  if (RAW_INTERNAL_TOOL_TOKEN_RE.test(cleaned)) {
    cleaned = cleaned
      .replace(RAW_INTERNAL_TOOL_TOKEN_RE, "")
      .replace(/`+\s*`+/g, "")
      .replace(/\(\s*\)/g, "")
      .replace(/\s*[·•:\-|]\s*(?=[·•:\-|]|$)/g, "")
      .replace(/^[·•:\-|]\s*/, "")
      .replace(/\s{2,}/g, " ")
      .trim();
    if (!cleaned || MACHINE_DIFF_COUNT_STEP_RE.test(cleaned)) {
      return fallback;
    }
  }
  return cleaned || fallback;
}
