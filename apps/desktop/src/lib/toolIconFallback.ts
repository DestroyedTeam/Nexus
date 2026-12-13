import type { ToolIconRuntimeMeta } from "./wireProtocol";

function buildInlineSvgBadge(code: string, bg: string, fg: string): string {
  const safe = code.replace(/[^A-Za-z0-9]/g, "").slice(0, 2).toUpperCase() || "NX";
  const svg = `<svg xmlns="http://www.w3.org/2000/svg" width="32" height="32" viewBox="0 0 32 32"><rect width="32" height="32" rx="8" fill="${bg}"/><text x="16" y="21" text-anchor="middle" font-family="-apple-system,BlinkMacSystemFont,sans-serif" font-size="12" font-weight="700" fill="${fg}">${safe}</text></svg>`;
  return `data:image/svg+xml;utf8,${encodeURIComponent(svg)}`;
}

export function resolveToolIconFallback(
  toolName: string,
  argumentsPreview?: string | null,
  outputPreview?: string | null
): ToolIconRuntimeMeta {
  const trimmed = toolName.trim();
  const lower = trimmed.toLowerCase();

  if (
    lower.startsWith("computer.") ||
    lower.startsWith("computer_") ||
    lower.startsWith("browser.") ||
    lower.startsWith("browser_") ||
    lower.startsWith("rwi_") ||
    lower.includes("nexus-computer-use") ||
    lower.includes("real_world_interaction")
  ) {
    const combined = `${argumentsPreview ?? ""} ${outputPreview ?? ""}`.toLowerCase();
    const knownApps: ReadonlyArray<[string, string, string, string, string, string]> = [
      ["safari", "Safari", "SF", "#0284c7", "#ffffff", "globe"],
      ["google chrome", "Google Chrome", "CH", "#2563eb", "#ffffff", "globe"],
      ["chrome", "Google Chrome", "CH", "#2563eb", "#ffffff", "globe"],
      ["arc", "Arc", "AR", "#4f46e5", "#ffffff", "globe"],
      ["finder", "Finder", "FN", "#0ea5e9", "#ffffff", "folder"],
      ["xcode", "Xcode", "XC", "#1d4ed8", "#ffffff", "hammer"],
      ["iterm", "iTerm2", "TM", "#18181b", "#4ade80", "terminal"],
      ["terminal", "Terminal", "TM", "#18181b", "#4ade80", "terminal"],
      ["slack", "Slack", "SL", "#7c3aed", "#ffffff", "message-square"],
      ["wechat", "WeChat", "WX", "#16a34a", "#ffffff", "message-circle"],
      ["figma", "Figma", "FG", "#ec4899", "#ffffff", "pen-tool"],
      ["linear", "Linear", "LN", "#4338ca", "#ffffff", "layers"],
      ["cursor", "Cursor", "VS", "#0284c7", "#ffffff", "code-2"],
    ];
    const hit = knownApps.find(([needle]) => combined.includes(needle));
    if (hit) {
      const [, label, code, bg, fg, semantic] = hit;
      return {
        tool_name: trimmed,
        source: "rwi_dynamic_app",
        icon_url: buildInlineSvgBadge(code, bg, fg),
        semantic_icon: semantic,
        target_label: label,
        accent_color: bg,
      };
    }
    return {
      tool_name: trimmed,
      source: "rwi_dynamic_app",
      icon_url: null,
      semantic_icon: lower.includes("browser") ? "globe" : "monitor",
      target_label: "macOS Desktop",
      accent_color: "#38bdf8",
    };
  }

  if (lower.startsWith("skill:") || lower.startsWith("skill__") || lower === "invoke_skill") {
    return {
      tool_name: trimmed,
      source: "skill_metadata",
      icon_url: null,
      semantic_icon: "sparkles",
      target_label: trimmed.replace(/^skill[:_]+/i, "") || "skill",
      accent_color: "#a78bfa",
    };
  }

  if (
    lower.startsWith("mcp__") ||
    (lower.startsWith("mcp_") && trimmed.slice(4).includes("_")) ||
    trimmed.includes("__")
  ) {
    let server = "mcp";
    if (lower.startsWith("mcp__")) {
      server = trimmed.slice(5).split("__")[0] || "mcp";
    } else if (lower.startsWith("mcp_") && trimmed.slice(4).includes("_")) {
      server = trimmed.slice(4).split("_")[0] || "mcp";
    } else {
      server = trimmed.split("__")[0] || "mcp";
    }
    const semantic = server.includes("rag")
      ? "database"
      : server.includes("web")
        ? "globe"
        : server.includes("fs")
          ? "file-code"
          : server.includes("pty")
            ? "terminal"
            : "plug";
    return {
      tool_name: trimmed,
      source: "mcp_service",
      icon_url: null,
      semantic_icon: semantic,
      target_label: server,
      accent_color: "#2dd4bf",
    };
  }

  const bare = lower.split("__").pop() ?? lower;
  let semantic = "wrench";
  let accent = "#94a3b8";
  if (bare === "fs_read" || bare === "fs_write" || bare === "fs_edit_cas") {
    semantic = "file-code";
    accent = "#60a5fa";
  } else if (bare === "grep" || bare === "glob") {
    semantic = "search";
    accent = "#34d399";
  } else if (bare.startsWith("pty_")) {
    semantic = "terminal";
    accent = "#f59e0b";
  } else if (bare === "web_search" || bare === "web_fetch") {
    semantic = "globe";
    accent = "#38bdf8";
  } else if (bare.startsWith("rag_")) {
    semantic = "database";
    accent = "#c084fc";
  } else if (bare === "dispatch_subagent") {
    semantic = "git-branch";
    accent = "#f472b6";
  } else if (bare === "ask_user_question") {
    semantic = "help-circle";
    accent = "#fbbf24";
  }

  return {
    tool_name: trimmed,
    source: "builtin_semantic",
    icon_url: null,
    semantic_icon: semantic,
    target_label: null,
    accent_color: accent,
  };
}
