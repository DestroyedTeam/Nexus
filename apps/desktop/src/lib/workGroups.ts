import type { StagedDiffBatchSummary, ToolCallStatus, ToolCallTrace } from "./wireProtocol";
import {
  formatDurationMsCompact,
  formatStagedBatchLabel,
  formatToolStepPresentation,
  resolveEffectiveToolStatus,
} from "./toolPresentation";

export type OutputDisclosureLevel = "compact" | "balanced" | "verbose";

export type WorkGroupIntent =
  | "explore"
  | "edit"
  | "command"
  | "web"
  | "desktop"
  | "delegate"
  | "tool";

export interface WorkGroupActionRow {
  id: string;
  intent: WorkGroupIntent;
  label: string;
  targets: string[];
  extraCount: number;
  status: ToolCallStatus;
  durationMs: number;
  errorReason: string | null;
  traces: ToolCallTrace[];
  primaryFilePath?: string;
}

export interface WorkGroupProjection {
  id: string;
  status: "running" | "failed" | "completed";
  capsuleSummary: string;
  actionCount: number;
  fileCount: number;
  editCount: number;
  commandCount: number;
  failedCount: number;
  durationLabel: string;
  actions: WorkGroupActionRow[];
  /** Whether L1 rows should be auto-expanded under current disclosure policy. */
  defaultExpanded: boolean;
  /** Whether L0 capsule should be visible under current disclosure policy. */
  showDetailsLink: boolean;
}

export interface TurnChangeFileEntry {
  path: string;
  added: number;
  removed: number;
  status: "modified" | "added" | "deleted";
}

export interface TurnChangeSummary {
  turnKey: string;
  batchIds: string[];
  latestBatchId: string;
  label: string;
  files: TurnChangeFileEntry[];
  additions: number;
  deletions: number;
  reviewState: "pending" | "reviewed" | "rolled_back";
  rollbackAvailable: boolean;
}

function classifyIntent(trace: ToolCallTrace): WorkGroupIntent {
  const lower = trace.tool_name.toLowerCase();
  if (
    lower === "fs_read" ||
    lower === "read_file" ||
    lower === "glob" ||
    lower === "find_files" ||
    lower === "grep" ||
    lower === "grep_search" ||
    lower === "code_search" ||
    lower === "list_dir" ||
    lower === "tool_search" ||
    lower === "process_list" ||
    lower.startsWith("codegraph") ||
    lower.startsWith("rag_") ||
    lower === "memory_search"
  ) {
    return "explore";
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
    return "edit";
  }
  if (
    lower === "pty_exec" ||
    lower === "shell_exec" ||
    lower === "run_command" ||
    lower === "bash" ||
    lower === "exec_command"
  ) {
    return "command";
  }
  if (lower === "web_search" || lower === "web_fetch") {
    return "web";
  }
  if (
    lower.includes("computer_use") ||
    lower.startsWith("computer.") ||
    lower.startsWith("browser.") ||
    lower.startsWith("rwi_")
  ) {
    return "desktop";
  }
  if (lower.includes("subagent") || lower.includes("sub_agent") || lower === "dispatch_subagent") {
    return "delegate";
  }
  return "tool";
}

function tryExtractFilePath(trace: ToolCallTrace): string | null {
  if (!trace.arguments_preview) return null;
  try {
    const parsed = JSON.parse(trace.arguments_preview) as Record<string, unknown>;
    for (const key of ["path", "file_path", "file", "target_path"]) {
      const v = parsed[key];
      if (typeof v === "string" && v.trim()) return v.trim();
    }
  } catch {
    const m = /"(?:path|file_path|file|target_path)"\s*:\s*"([^"]+)"/i.exec(trace.arguments_preview);
    if (m?.[1]) return m[1].trim();
  }
  return null;
}

function basename(path: string): string {
  const parts = path.split(/[\\/]/).filter(Boolean);
  return parts[parts.length - 1] ?? path;
}

function sanitizeSemanticTarget(raw: string | null | undefined): string | null {
  if (!raw) return null;
  const trimmed = raw.replace(/\s+/g, " ").trim();
  if (!trimmed) return null;
  // Reject raw shell pipelines, JSON blobs, or protocol identifiers at L0/L1
  if (trimmed.startsWith("{") || trimmed.startsWith("[")) return null;
  if (/^(?:mcp__|pty_exec|fs_read|fs_edit_cas|shell_exec)/i.test(trimmed)) return null;
  return trimmed.length > 42 ? `${trimmed.slice(0, 41)}…` : trimmed;
}

/**
 * Projects a sequence of tool traces into a strict T3-style 3-level disclosure WorkGroup:
 * - L0 (`capsuleSummary`): single human-semantic sentence, zero raw tool names/MCP badges/shell cmds
 * - L1 (`actions`): intent-grouped semantic rows (max 2 visible target chips + `+N`), zero inline JSON `<pre>`
 * - L2: click-through to InspectorDrawer
 *
 * Also honors `compact` / `balanced` / `verbose` deterministically (fixing the tautological predicate!).
 */
export function buildWorkGroupProjection(
  id: string,
  traces: ToolCallTrace[],
  disclosure: OutputDisclosureLevel,
  isEn: boolean
): WorkGroupProjection {
  let runningCount = 0;
  let failedCount = 0;
  let totalDurationMs = 0;
  const exploredFiles = new Set<string>();
  const editedFiles = new Set<string>();
  let commandCount = 0;
  let webCount = 0;
  let desktopCount = 0;

  // Group contiguous traces sharing the same semantic intent (reads, edits, commands, web, desktop)
  const groupedBuckets: Array<{ intent: WorkGroupIntent; traces: ToolCallTrace[] }> = [];

  for (const trace of traces) {
    const effStatus = resolveEffectiveToolStatus(trace);
    if (effStatus === "running" || effStatus === "pending") runningCount += 1;
    if (effStatus === "failed" || effStatus === "denied") failedCount += 1;
    if (typeof trace.duration_ms === "number" && trace.duration_ms > 0) {
      totalDurationMs += trace.duration_ms;
    }

    const intent = classifyIntent(trace);
    const filePath = tryExtractFilePath(trace);
    if (intent === "explore") {
      exploredFiles.add(filePath ? basename(filePath) : trace.call_id);
    } else if (intent === "edit") {
      editedFiles.add(filePath ? basename(filePath) : trace.call_id);
    } else if (intent === "command") {
      commandCount += 1;
    } else if (intent === "web") {
      webCount += 1;
    } else if (intent === "desktop") {
      desktopCount += 1;
    }

    const prev = groupedBuckets[groupedBuckets.length - 1];
    const prevHasFailure =
      prev?.traces.some((t) => {
        const s = resolveEffectiveToolStatus(t);
        return s === "failed" || s === "denied";
      }) ?? false;
    const curIsFailure = effStatus === "failed" || effStatus === "denied";

    // Keep failing rows isolated so users can spot and inspect failures immediately;
    // in verbose mode also keep distinct non-explore operations easier to scan.
    const canCoalesce =
      prev &&
      prev.intent === intent &&
      !prevHasFailure &&
      !curIsFailure &&
      (disclosure !== "verbose" || intent === "explore");

    if (canCoalesce) {
      prev.traces.push(trace);
    } else {
      groupedBuckets.push({ intent, traces: [trace] });
    }
  }

  const actions: WorkGroupActionRow[] = groupedBuckets.map((bucket, idx) => {
    const count = bucket.traces.length;
    let bucketDuration = 0;
    let status: ToolCallStatus = "succeeded";
    let errorReason: string | null = null;
    const targets: string[] = [];
    let primaryFilePath: string | undefined;

    for (const t of bucket.traces) {
      const p = formatToolStepPresentation(t, isEn);
      if (typeof t.duration_ms === "number" && t.duration_ms > 0) {
        bucketDuration += t.duration_ms;
      }
      if (p.effectiveStatus === "failed" || p.effectiveStatus === "denied") {
        status = p.effectiveStatus;
        errorReason = p.errorReason ?? errorReason;
      } else if (
        status !== "failed" &&
        status !== "denied" &&
        (p.effectiveStatus === "running" || p.effectiveStatus === "pending")
      ) {
        status = p.effectiveStatus;
      }

      const fp = tryExtractFilePath(t);
      if (fp) {
        if (!primaryFilePath) primaryFilePath = fp;
        const base = basename(fp);
        if (!targets.includes(base)) targets.push(base);
      } else if (bucket.intent !== "command") {
        // Commands NEVER leak raw shell lines into L1; other semantic targets keep short labels
        const cleanTarget = sanitizeSemanticTarget(p.detail);
        if (cleanTarget && !targets.includes(cleanTarget)) {
          targets.push(cleanTarget);
        }
      }
    }

    let label: string;
    switch (bucket.intent) {
      case "explore":
        label = isEn
          ? count === 1
            ? "Explored 1 file"
            : `Explored ${count} files`
          : `已查阅 ${count} 个文件`;
        break;
      case "edit":
        label = isEn
          ? count === 1
            ? "Edited 1 file"
            : `Edited ${count} files`
          : `已修改 ${count} 处文件`;
        break;
      case "command":
        label = isEn
          ? status === "running"
            ? "Running check"
            : count === 1
              ? "Ran verification command"
              : `Ran ${count} commands`
          : status === "running"
            ? "正在执行命令"
            : count === 1
              ? "执行了校验命令"
              : `执行了 ${count} 条命令`;
        break;
      case "web":
        label = isEn
          ? count === 1
            ? "Searched the web"
            : `Searched the web (${count})`
          : count === 1
            ? "检索了网络资料"
            : `检索了 ${count} 次网络资料`;
        break;
      case "desktop":
        label = isEn
          ? count === 1
            ? "Desktop interaction"
            : `Desktop interactions (${count})`
          : count === 1
            ? "执行了桌面交互"
            : `执行了 ${count} 步桌面交互`;
        break;
      case "delegate":
        label = isEn
          ? count === 1
            ? "Delegated sub-task"
            : `Delegated ${count} sub-tasks`
          : count === 1
            ? "委派了子任务"
            : `委派了 ${count} 个子任务`;
        break;
      default: {
        const firstPres = formatToolStepPresentation(bucket.traces[0], isEn);
        label =
          count === 1
            ? firstPres.title
            : isEn
              ? `${firstPres.title} (${count})`
              : `${firstPres.title}（${count} 步）`;
        break;
      }
    }

    const visibleTargets = targets.slice(0, 2);
    const extraCount = Math.max(0, targets.length - visibleTargets.length);

    return {
      id: `${id}-act-${idx}`,
      intent: bucket.intent,
      label,
      targets: visibleTargets,
      extraCount,
      status,
      durationMs: bucketDuration,
      errorReason,
      traces: bucket.traces,
      primaryFilePath,
    };
  });

  // In `compact` mode, L1 keeps only edits, failures, commands, or top-level summary rows (hides noisy read bursts unless failed)
  const filteredActions =
    disclosure === "compact"
      ? actions.filter(
          (a) =>
            a.status === "failed" ||
            a.status === "denied" ||
            a.status === "running" ||
            a.intent === "edit" ||
            a.intent === "delegate" ||
            actions.length <= 2
        )
      : actions;

  const finalActions = filteredActions.length > 0 ? filteredActions : actions.slice(0, 1);

  const durationLabel = totalDurationMs > 0 ? formatDurationMsCompact(totalDurationMs) : "";
  const status: WorkGroupProjection["status"] =
    runningCount > 0 ? "running" : failedCount > 0 ? "failed" : "completed";

  // Build strict L0 semantic capsule sentence (zero raw tool IDs, zero shell strings, zero JSON)
  const parts: string[] = [];
  if (exploredFiles.size > 0) {
    parts.push(
      isEn
        ? `Explored ${exploredFiles.size} ${exploredFiles.size === 1 ? "file" : "files"}`
        : `已探索 ${exploredFiles.size} 个文件`
    );
  }
  if (editedFiles.size > 0) {
    parts.push(
      isEn
        ? `Edited ${editedFiles.size} ${editedFiles.size === 1 ? "file" : "files"}`
        : `修改 ${editedFiles.size} 处`
    );
  }
  if (commandCount > 0) {
    parts.push(
      isEn
        ? `Ran ${commandCount} ${commandCount === 1 ? "check" : "checks"}`
        : `执行 ${commandCount} 项检查`
    );
  }
  if (webCount > 0) {
    parts.push(isEn ? `Web research (${webCount})` : `网络检索 ${webCount} 次`);
  }
  if (desktopCount > 0) {
    parts.push(isEn ? `Desktop steps (${desktopCount})` : `桌面交互 ${desktopCount} 步`);
  }
  if (parts.length === 0) {
    parts.push(
      isEn
        ? `${traces.length} ${traces.length === 1 ? "step" : "steps"}`
        : `完成 ${traces.length} 个步骤`
    );
  }
  if (status === "running") {
    parts.unshift(isEn ? "Working" : "正在处理");
  } else if (durationLabel) {
    parts.push(isEn ? `Worked for ${durationLabel}` : `用时 ${durationLabel}`);
  }
  if (failedCount > 0) {
    parts.push(
      isEn
        ? `${failedCount} ${failedCount === 1 ? "issue" : "issues"}`
        : `${failedCount} 项异常`
    );
  }

  return {
    id,
    status,
    capsuleSummary: parts.join(" · "),
    actionCount: traces.length,
    fileCount: exploredFiles.size,
    editCount: editedFiles.size,
    commandCount,
    failedCount,
    durationLabel,
    actions: finalActions,
    defaultExpanded: disclosure === "verbose",
    showDetailsLink: disclosure !== "compact",
  };
}

/**
 * Coalesces N staged diff batches produced during a turn/session into ONE clean Turn-level
 * change summary pill (`Edited N files (+X −Y) · Review changes ›`), updating in place on
 * subsequent edits rather than stacking N permanent inline diff cards in the transcript.
 */
export function coalesceTurnChangeSummary(
  turnKey: string,
  batches: StagedDiffBatchSummary[]
): TurnChangeSummary | null {
  if (batches.length === 0) return null;
  const byPath = new Map<string, TurnChangeFileEntry>();
  const batchIds: string[] = [];
  let anyRollbackAvailable = false;
  let allRolledBack = true;

  for (const batch of batches) {
    batchIds.push(batch.batch_id);
    if (batch.rollback_available) {
      anyRollbackAvailable = true;
      allRolledBack = false;
    }
    for (const file of batch.files) {
      const existing = byPath.get(file.path);
      const status: TurnChangeFileEntry["status"] =
        !file.before_sha256 && file.after_sha256
          ? "added"
          : file.before_sha256 && !file.after_sha256
            ? "deleted"
            : "modified";
      if (existing) {
        existing.added += file.added_lines;
        existing.removed += file.removed_lines;
        existing.status = status;
      } else {
        byPath.set(file.path, {
          path: file.path,
          added: file.added_lines,
          removed: file.removed_lines,
          status,
        });
      }
    }
  }

  const files = Array.from(byPath.values());
  let additions = 0;
  let deletions = 0;
  for (const f of files) {
    additions += f.added;
    deletions += f.removed;
  }

  const latest = batches[0];
  return {
    turnKey,
    batchIds,
    latestBatchId: latest.batch_id,
    label: formatStagedBatchLabel(latest.label, ""),
    files,
    additions,
    deletions,
    reviewState: allRolledBack ? "rolled_back" : "pending",
    rollbackAvailable: anyRollbackAvailable,
  };
}
