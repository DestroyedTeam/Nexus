import type {
  ConfigFieldMeta,
  GraphNodeStatus,
  SubAgentRunCapsule,
} from "../lib/wireProtocol";

export interface ProjectGroupMeta {
  projectId: string;
  name: string;
  repoRoot: string;
  defaultBranch: string;
}

export interface StateGraphNodeItem {
  key: string;
  label: string;
  kind: "fast_loop" | "fanout" | "verify_gate" | "checkpoint";
  status: GraphNodeStatus;
  superstep: number;
  latencyMs: number;
  effectTool: string;
  idempotencyKey: string;
  preBlake3: string;
  postBlake3: string;
  goalVerified: boolean;
  detail: string;
}

export interface DiffLineRow {
  rowId: string;
  kind: "context" | "add" | "del" | "hunk_meta";
  oldLine: number | null;
  newLine: number | null;
  hashlineTag: string;
  content: string;
}

export interface DiffHunkBlock {
  hunkId: string;
  header: string;
  riskNote: string;
  disposition: "pending" | "accepted" | "rejected";
  lines: DiffLineRow[];
}

export interface StagedFileDiff {
  fileKey: string;
  path: string;
  language: string;
  preBlake3: string;
  postBlake3: string;
  lspStatus: string;
  additions: number;
  deletions: number;
  hunks: DiffHunkBlock[];
}

export interface MarketplacePackage {
  pkgId: string;
  name: string;
  format: "mcp_registry" | "claude_plugin" | "skill_md";
  version: string;
  previousVersion: string;
  author: string;
  verifiedPublisher: boolean;
  installed: boolean;
  enabled: boolean;
  riskTier: "l0_safe" | "l1_sensitive";
  summary: string;
  permissions: {
    filesystemRead: string[];
    filesystemWrite: string[];
    networkHosts: string[];
    vaultSecrets: string[];
    lifecycleHooks: string[];
    seatbeltProfile: string;
  };
}

export const PROJECT_CATALOG: Record<string, ProjectGroupMeta> = {
  prj_01JNXS0000COREHARNESS00001: {
    projectId: "prj_01JNXS0000COREHARNESS00001",
    name: "nexus-core",
    repoRoot: "~/Projects/nexus",
    defaultBranch: "main",
  },
  prj_01JNXS0000ECOSYSTEM0000002: {
    projectId: "prj_01JNXS0000ECOSYSTEM0000002",
    name: "nexus-ecosystem",
    repoRoot: "~/Projects/nexus/crates/nexus-mcp",
    defaultBranch: "main",
  },
};

export const INITIAL_WORKTREE_MAP: Record<
  string,
  { branch: string; worktreePath: string; prNumber: number; prChecks: "passing" | "running" }
> = {
  "macOS Desktop 9B UDS & AXUIElement Surface": {
    branch: "feat/nexus-desktop",
    worktreePath: "~/.t3/worktrees/nexus/feat-nexus-desktop",
    prNumber: 48,
    prChecks: "passing",
  },
  "Keychain XChaCha20 Vault & L1 Policy Gate": {
    branch: "feat/nexus-backend",
    worktreePath: "~/.t3/worktrees/nexus/feat-nexus-backend",
    prNumber: 46,
    prChecks: "running",
  },
  "MCP Registry OAuth 2.1 PKCE & Singleflight": {
    branch: "feat/nexus-ecosystem",
    worktreePath: "~/.t3/worktrees/nexus/feat-nexus-ecosystem",
    prNumber: 47,
    prChecks: "passing",
  },
};

export const INITIAL_STATE_GRAPH_NODES: StateGraphNodeItem[] = [
  {
    key: "reason",
    label: "ReasonNode",
    kind: "fast_loop",
    status: "completed",
    superstep: 1,
    latencyMs: 184,
    effectTool: "memory_budget_inject",
    idempotencyKey: "idem_01JNXS_STEP1_REASON",
    preBlake3: "b3:8f12c9a4",
    postBlake3: "b3:8f12c9a4",
    goalVerified: true,
    detail: "Injected Project Passport (240 tok) + 3 FTS5 path-anchored memory cards (total 1,180 <= 2,100 tok).",
  },
  {
    key: "act-cas",
    label: "ActNode · 2PC CAS",
    kind: "fast_loop",
    status: "completed",
    superstep: 2,
    latencyMs: 46,
    effectTool: "fs_edit_cas",
    idempotencyKey: "idem_01JNXS_STEP2_FSCAS",
    preBlake3: "b3:44e09a11",
    postBlake3: "b3:9c71d2f8",
    goalVerified: true,
    detail: "Recorded write-ahead EffectIntent -> staged 3 files -> verified expected_blake3 -> LSP 0 errors in 112ms.",
  },
  {
    key: "subagent-fanout",
    label: "CleanRoom FanOut (×2)",
    kind: "fanout",
    status: "completed",
    superstep: 3,
    latencyMs: 620,
    effectTool: "subagent_dispatch",
    idempotencyKey: "idem_01JNXS_STEP3_FANOUT",
    preBlake3: "b3:9c71d2f8",
    postBlake3: "b3:9c71d2f8",
    goalVerified: true,
    detail: "Zero parent history inherited; passed 1,640-token ContextSlice to SubagentExplore & SubagentReview.",
  },
  {
    key: "verify-gate",
    label: "VerifyRepairGate",
    kind: "verify_gate",
    status: "running",
    superstep: 4,
    latencyMs: 92,
    effectTool: "pty_exec",
    idempotencyKey: "idem_01JNXS_STEP4_VERIFY",
    preBlake3: "b3:9c71d2f8",
    postBlake3: "b3:9c71d2f8",
    goalVerified: true,
    detail: "Running independent cargo test + RWI AXDOMIdentifier semantic tree alignment check.",
  },
];

export const INITIAL_SUBAGENT_CAPSULES: SubAgentRunCapsule[] = [
  {
    runId: "sub_01JNXSAUDITAXTREE001",
    role: "subagent_review",
    modelLabel: "Gemini 4 Carbon · Read-Only Slice",
    status: "succeeded",
    contextSlice: {
      objective: "Verify 100% deterministic AXDOMIdentifier + AXDescription mapping across Desktop controls",
      explicit_facts: [
        "Zero <div onClick> allowed anywhere in apps/desktop/src",
        "WebKit populates AXDescription from aria-label, not inner text alone",
        "xterm.js requires screenReaderMode: true and imperative textarea id stamp",
      ],
      file_refs: [
        { path: "apps/desktop/src/lib/axContract.ts", start_line: 1, end_line: 24 },
        { path: "apps/desktop/src/components/XtermTerminalPanel.tsx", start_line: 1, end_line: 140 },
      ],
      memory_snippets: ["Rule: Never apply display: contents to interactive ARIA wrappers in WKWebView"],
      max_input_tokens: 3200,
    },
    allowedTools: ["fs_read", "code_intel"],
    writePaths: [],
    inputTokens: 1640,
    outputTokens: 412,
    savedTokensPct: 58,
    durationMs: 610,
    structuredSummary:
      "PASS (0 blockers): All 34 interactive controls expose stable nx-<surface>-<widget>-<key> IDs + explicit aria-label; background shell sets inert while modal dialog is open.",
  },
  {
    runId: "sub_01JNXSIMEBUG165004",
    role: "subagent_explore",
    modelLabel: "Claude Sonnet · Focused Verification",
    status: "succeeded",
    contextSlice: {
      objective: "Audit WKWebView Bug 165004 post-compositionend Enter keydown suppression",
      explicit_facts: [
        "macOS WKWebView emits compositionend BEFORE trailing keydown(Enter, keyCode=229)",
        "Squirrel/Rime IMEs can emit keyCode=13 within <35ms after compositionend",
      ],
      file_refs: [{ path: "apps/desktop/src/lib/imeGuard.ts", start_line: 1, end_line: 165 }],
      memory_snippets: ["Never normalize UTF-16 value mid-composition"],
      max_input_tokens: 2400,
    },
    allowedTools: ["fs_read"],
    writePaths: [],
    inputTokens: 1120,
    outputTokens: 295,
    savedTokensPct: 63,
    durationMs: 440,
    structuredSummary:
      "PASS: Both React composer and xterm.js helper textarea suppress post-compositionend ghost Enter (<35ms / keyCode 229) and deduplicate <20ms multi-byte CJK commits.",
  },
];

export const INITIAL_STAGED_DIFFS: StagedFileDiff[] = [
  {
    fileKey: "uds-client",
    path: "apps/desktop/src-tauri/src/uds_client.rs",
    language: "rust",
    preBlake3: "44e09a11c8b2",
    postBlake3: "9c71d2f831a0",
    lspStatus: "0 errors · 0 warnings (94ms)",
    additions: 14,
    deletions: 3,
    hunks: [
      {
        hunkId: "hunk-uds-priority",
        header: "@@ -142,7 +142,18 @@ impl UdsMultiplexClient",
        riskNote: "Biased priority select guarantees 0x01 ControlRpc approvals never block behind 0x04 PtyStream output.",
        disposition: "pending",
        lines: [
          {
            rowId: "r1",
            kind: "context",
            oldLine: 142,
            newLine: 142,
            hashlineTag: "142#7a1c",
            content: "        tokio::spawn(async move {",
          },
          {
            rowId: "r2",
            kind: "del",
            oldLine: 143,
            newLine: null,
            hashlineTag: "143#19f0",
            content: "-           while let Some(frame) = unified_rx.recv().await {",
          },
          {
            rowId: "r3",
            kind: "add",
            oldLine: null,
            newLine: 143,
            hashlineTag: "143#b4e2",
            content: "+           loop {",
          },
          {
            rowId: "r4",
            kind: "add",
            oldLine: null,
            newLine: 144,
            hashlineTag: "144#c8d1",
            content: "+               let next_frame = tokio::select! {",
          },
          {
            rowId: "r5",
            kind: "add",
            oldLine: null,
            newLine: 145,
            hashlineTag: "145#e09a",
            content: "+                   biased;",
          },
          {
            rowId: "r6",
            kind: "add",
            oldLine: null,
            newLine: 146,
            hashlineTag: "146#3f88",
            content: "+                   Some(ctrl) = control_rx.recv() => Some(ctrl),",
          },
          {
            rowId: "r7",
            kind: "add",
            oldLine: null,
            newLine: 147,
            hashlineTag: "147#51ab",
            content: "+                   Some(pty) = pty_rx.recv() => Some(pty),",
          },
          {
            rowId: "r8",
            kind: "add",
            oldLine: null,
            newLine: 148,
            hashlineTag: "148#92cc",
            content: "+               };",
          },
          {
            rowId: "r9",
            kind: "context",
            oldLine: 144,
            newLine: 149,
            hashlineTag: "149#0d4e",
            content: "                if let Ok(encoded) = frame.encode() {",
          },
        ],
      },
      {
        hunkId: "hunk-uds-raw-channel",
        header: "@@ -188,5 +199,9 @@ FrameTag::SemanticEvent | FrameTag::TokenDelta | FrameTag::PtyStream",
        riskNote: "Forwards raw 9-byte binary frame directly to Tauri InvokeResponseBody::Raw channel.",
        disposition: "pending",
        lines: [
          {
            rowId: "r10",
            kind: "del",
            oldLine: 188,
            newLine: null,
            hashlineTag: "188#41aa",
            content: "-               let _ = json_event_tx.send(serde_json::to_string(&frame)?);",
          },
          {
            rowId: "r11",
            kind: "add",
            oldLine: null,
            newLine: 199,
            hashlineTag: "199#8c7d",
            content: "+               seq_clone.fetch_add(1, Ordering::SeqCst);",
          },
          {
            rowId: "r12",
            kind: "add",
            oldLine: null,
            newLine: 200,
            hashlineTag: "200#f312",
            content: "+               if let Ok(raw_bytes) = frame.encode() { let _ = raw_tx_clone.send(raw_bytes); }",
          },
        ],
      },
    ],
  },
  {
    fileKey: "ime-guard",
    path: "apps/desktop/src/lib/imeGuard.ts",
    language: "typescript",
    preBlake3: "10a8bc3291ef",
    postBlake3: "77d3e8104cb2",
    lspStatus: "0 errors · tsc strict pass",
    additions: 11,
    deletions: 1,
    hunks: [
      {
        hunkId: "hunk-ime-webkit165004",
        header: "@@ -52,4 +52,14 @@ shouldSuppressKeyAction",
        riskNote: "Prevents macOS WKWebView post-compositionend trailing Enter (keyCode 229 / <35ms) from double-submitting.",
        disposition: "accepted",
        lines: [
          {
            rowId: "m1",
            kind: "del",
            oldLine: 52,
            newLine: null,
            hashlineTag: "52#220a",
            content: "-     return Boolean(ev.isComposing);",
          },
          {
            rowId: "m2",
            kind: "add",
            oldLine: null,
            newLine: 52,
            hashlineTag: "52#98fe",
            content: "+     return Boolean(",
          },
          {
            rowId: "m3",
            kind: "add",
            oldLine: null,
            newLine: 53,
            hashlineTag: "53#a412",
            content: "+       ev.isComposing || ev.keyCode === 229 || composing || justEnded ||",
          },
          {
            rowId: "m4",
            kind: "add",
            oldLine: null,
            newLine: 54,
            hashlineTag: "54#c771",
            content: "+       nowTs - lastCompositionEndTs < IME_POST_COMPOSITION_GUARD_MS",
          },
          {
            rowId: "m5",
            kind: "add",
            oldLine: null,
            newLine: 55,
            hashlineTag: "55#09dc",
            content: "+     );",
          },
        ],
      },
    ],
  },
];

export const EXPLAINABLE_CONFIG_SCHEMA: ConfigFieldMeta[] = [
  {
    path: ["ui", "density_mode"],
    title: "Workbench Information Density",
    description_zh: "L0 安全直通项：控制会话流与 Diff 视图行距密度，支持热重载与单键秒级回滚。",
    risk_level: "l0_safe",
    is_secret: false,
    volatile_hot_reload: true,
    currentValueDisplay: '"compact_pro"',
    previousValueDisplay: '"comfortable"',
  },
  {
    path: ["providers", "role", "session_primary"],
    title: "Primary Session Model Slot",
    description_zh: "L0 安全直通项：在已授信订阅池内切换主会话路由角色，自动保持同 Session KV Cache 粘滞。",
    risk_level: "l0_safe",
    is_secret: false,
    volatile_hot_reload: true,
    currentValueDisplay: '"claude-sonnet-4-5 (Track B ACP)"',
    previousValueDisplay: '"gpt-5.4-codex (Track B Singleflight)"',
  },
  {
    path: ["mcp", "external_servers", "postgres_analytics"],
    title: "External MCP Mount & DSN Scope",
    description_zh: "L1 人类原生确认项：挂载外部 stdio/SSE MCP 或扩大目录白名单时立即挂起 StateGraph，弹出防伪 Diff 审批卡。",
    risk_level: "l1_sensitive",
    is_secret: false,
    volatile_hot_reload: false,
    currentValueDisplay: '"disabled"',
    previousValueDisplay: '"disabled"',
  },
  {
    path: ["security", "seatbelt_mac_enforced"],
    title: "macOS Seatbelt Kernel Sandbox",
    description_zh: "L2 硬拦截禁区：AI 与一切 MCP 调用 100% 返回 ERR_L2_FORBIDDEN_HARD_INTERCEPT，仅限人类在桌面安全中心刷 Touch ID 修改。",
    risk_level: "l2_forbidden",
    is_secret: false,
    volatile_hot_reload: false,
    currentValueDisplay: "true (Kernel Enforced)",
  },
  {
    path: ["credentials", "anthropic_api_key"],
    title: "Anthropic Envelope DEK Secret",
    description_zh: "L2 只写不读凭据（role=secret）：采用 XChaCha20-Poly1305 独立信封加密，前端与 Agent 永远无法回读明文。",
    risk_level: "l2_forbidden",
    is_secret: true,
    volatile_hot_reload: true,
    currentValueDisplay: "WRITE-ONLY (Configured · Gen #4)",
  },
];

export const INITIAL_MARKETPLACE_PACKAGES: MarketplacePackage[] = [
  {
    pkgId: "mcp-postgres-readonly",
    name: "@modelcontextprotocol/server-postgres",
    format: "mcp_registry",
    version: "1.4.2",
    previousVersion: "1.4.1",
    author: "MCP Official Registry",
    verifiedPublisher: true,
    installed: true,
    enabled: true,
    riskTier: "l1_sensitive",
    summary: "Read-only schema introspection and parameterized SQL diagnostics via nexus-mcp-broker.",
    permissions: {
      filesystemRead: ["~/Projects/nexus/schemas/**"],
      filesystemWrite: [],
      networkHosts: ["127.0.0.1:5432"],
      vaultSecrets: ["POSTGRES_READONLY_DSN"],
      lifecycleHooks: ["PreToolUse(sql_guard)"],
      seatbeltProfile: "seatbelt://mcp-broker/strict-local-db (deny vault.nxcfg & nexusd-ui.sock)",
    },
  },
  {
    pkgId: "plugin-claude-rust-audit",
    name: "rust-unsafe-seatbelt-auditor.claude-plugin",
    format: "claude_plugin",
    version: "2.1.0",
    previousVersion: "2.0.4",
    author: "Nexus Security Guild",
    verifiedPublisher: true,
    installed: true,
    enabled: true,
    riskTier: "l0_safe",
    summary: "100% native .claude-plugin compatibility: slash commands + PostEdit cargo clippy & unsafe block verification hooks.",
    permissions: {
      filesystemRead: ["crates/**/*.rs", "Cargo.toml"],
      filesystemWrite: [],
      networkHosts: [],
      vaultSecrets: [],
      lifecycleHooks: ["PostToolUse(fs_edit_cas)", "Stop(goal_verified_gate)"],
      seatbeltProfile: "seatbelt://plugin/read-only-workspace (zero network egress)",
    },
  },
  {
    pkgId: "skill-apple-fluid-ui",
    name: "macos-hig-ax-verifier (SKILL.md)",
    format: "skill_md",
    version: "1.2.0",
    previousVersion: "1.1.0",
    author: "Apple Craft Collective",
    verifiedPublisher: true,
    installed: false,
    enabled: false,
    riskTier: "l0_safe",
    summary: "Append-only lazy-loaded SKILL.md enforcing WKWebView AXDOMIdentifier lineage, CJK typography, and spring physics.",
    permissions: {
      filesystemRead: ["apps/desktop/src/**"],
      filesystemWrite: [],
      networkHosts: [],
      vaultSecrets: [],
      lifecycleHooks: ["OnDemand(tool_search)"],
      seatbeltProfile: "seatbelt://skill/in-memory-prompt-only (zero subprocess spawn)",
    },
  },
  {
    pkgId: "mcp-github-pr-checks",
    name: "github-graphql-checks-mcp",
    format: "mcp_registry",
    version: "0.9.8",
    previousVersion: "0.9.5",
    author: "OctoCraft OSS",
    verifiedPublisher: false,
    installed: false,
    enabled: false,
    riskTier: "l1_sensitive",
    summary: "Streams GitHub Actions check-runs, review threads, and stacked PR status with OAuth 2.1 PKCE token isolation.",
    permissions: {
      filesystemRead: [".git/HEAD", ".git/refs/heads/**"],
      filesystemWrite: [],
      networkHosts: ["api.github.com:443"],
      vaultSecrets: ["GITHUB_PKCE_TOKEN"],
      lifecycleHooks: ["PostCommit(sync_pr_badge)"],
      seatbeltProfile: "seatbelt://mcp-broker/https-allowlist-only (deny ~/.ssh & vault.nxcfg)",
    },
  },
];
