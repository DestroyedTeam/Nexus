/**
 * Complete bilingual (`zh-CN` default / `en-US`) internationalization catalog for
 * Nexus macOS Desktop Workbench (V2-C2).
 *
 * HARD RED LINE: ZERO Antigravity model IDs anywhere in this file or bundle.
 */

import type { ArtifactKind, ModelRole, PermissionDecision, PermissionMode } from "./wireProtocol";

export type Locale = "zh-CN" | "en-US";

export const LOCALE_STORAGE_KEY = "nx-locale";

export function normalizeLocale(raw: unknown): Locale | null {
  if (typeof raw !== "string") return null;
  const lower = raw.trim().toLowerCase();
  if (lower === "zh" || lower === "zh-cn" || lower === "zh_cn" || lower === "zh-hans") {
    return "zh-CN";
  }
  if (lower === "en" || lower === "en-us" || lower === "en_us" || lower === "en-gb") {
    return "en-US";
  }
  return null;
}

export function readInitialLocale(): Locale {
  try {
    if (typeof window !== "undefined" && typeof window.localStorage?.getItem === "function") {
      const saved = normalizeLocale(window.localStorage.getItem(LOCALE_STORAGE_KEY));
      if (saved) return saved;
    }
  } catch {
    // ignore storage errors
  }
  return "zh-CN";
}

export interface StarterPromptItem {
  id: string;
  label: string;
  prompt: string;
  enableRwi?: boolean;
}

export interface Dictionary {
  app: {
    name: string;
    newThreadTitlePrefix: string;
  };
  appearance: {
    auto: string;
    dark: string;
    light: string;
    autoDesc: string;
    darkDesc: string;
    lightDesc: string;
    switchAria: string;
    autoAria: string;
    darkAria: string;
    lightAria: string;
  };
  language: {
    label: string;
    zhCN: string;
    enUS: string;
    toggleShort: string;
    toggleAria: string;
  };
  permissions: Record<
    PermissionMode,
    { short: string; label: string; desc: string }
  >;
  permissionDecisions: Record<PermissionDecision, string>;
  sidebar: {
    regionAria: string;
    newThread: string;
    newThreadAria: string;
    searchPlaceholder: string;
    searchInputAria: string;
    searchToggleAria: string;
    clearSearchAria: string;
    projectsHeading: string;
    pinnedSection: string;
    ungroupedSection: string;
    addSectionBtn: string;
    addSectionPlaceholder: string;
    addSectionConfirm: string;
    addProjectBtn: string;
    threadsTreeAria: string;
    emptyTitle: string;
    emptySubtitle: string;
    noMatches: string;
    forkThreadAria: string;
    pinThread: string;
    unpinThread: string;
    renameThread: string;
    renameInputAria: string;
    renameSaveBtn: string;
    renameCancelBtn: string;
    forkHere: string;
    forkToTarget: string;
    moveToTarget: string;
    projectRoot: string;
    moveToSection: string;
    removeFromSection: string;
    copyCliRelay: string;
    archiveThread: string;
    unarchiveThread: string;
    deleteThread: string;
    confirmDeleteThread: string;
    archivedSection: (count: number) => string;
    restoreThreadAria: string;
    moreActionsAria: string;
    subagentsBadge: (count: number) => string;
    marketplace: string;
    marketplaceAria: string;
    rag: string;
    ragAria: string;
    settings: string;
    settingsAria: string;
    connectedLive: string;
    connectedLoopback: string;
    collapseAria: string;
    expandAria: string;
    statusRunning: string;
    statusWaiting: string;
    statusIdle: string;
  };
  topbar: {
    bannerAria: string;
    untitledThread: string;
    rwiControlActive: string;
    rwiLeaseCount: (count: number) => string;
    rwiEmergencyStop: string;
    rwiEmergencyStopAria: string;
    pendingApprovalBadge: (count: number) => string;
    pendingApprovalAria: (count: number) => string;
    toggleInspectorAria: string;
    toggleArtifacts: string;
    togglePreview: string;
    toggleDiff: string;
    toggleDiffAria: string;
    toggleTerminal: string;
    toggleTerminalAria: string;
    toggleRwi: string;
    toggleRwiAria: string;
    toggleTrace: string;
    gitCapsuleLabel: string;
    gitCapsuleAria: string;
    branchSwitchAria: string;
    morePanelsAria: string;
    moreGroupDrawers: string;
    moreGroupInspector: string;
  };
  canvas: {
    regionAria: string;
    welcomeTitle: string;
    welcomeSubtitle: string;
    startersAria: string;
    starters: StarterPromptItem[];
    userLabel: string;
    assistantLabel: string;
    reasoningDisclosure: string;
    reasoningStreaming: string;
    streamingStatus: string;
    copyCode: string;
    copiedCode: string;
    actionCopy: string;
    actionCopied: string;
    actionForkHere: string;
    actionSaveArtifact: string;
    actionPinned: string;
    actionCliRelay: string;
    toolChainLabel: (count: number) => string;
    toolStatusLabels: Record<"pending" | "running" | "succeeded" | "failed" | "denied", string>;
    toolArgsLabel: string;
    toolOutputLabel: string;
    diffCardTitle: string;
    diffViewInInspector: string;
    diffRollbackBtn: string;
    diffRolledBack: string;
    questionBadge: string;
    questionOtherPlaceholder: string;
    questionSubmitBtn: string;
    questionAnsweredLabel: string;
    composerPlaceholder: string;
    composerAria: string;
    attachFileAria: string;
    insertSkillAria: string;
    filePopoverTitle: string;
    skillPopoverTitle: string;
    noFileMatches: string;
    modelSelectAria: string;
    permissionModeAria: string;
    rwiToggleLabel: string;
    rwiToggleAria: string;
    rwiReadyTooltip: string;
    rwiStandbyTooltip: string;
    reasoningEffort: string;
    serviceTier: string;
    serviceTierDefault: string;
    serviceTierPriority: string;
    verbosity: string;
    outputDisclosure: string;
    disclosureLevels: Record<"compact" | "balanced" | "verbose", string>;
    scheduledTasks: string;
    promptXRay: string;
    modelPopoverAria: string;
    modelPopoverModelLabel: string;
    modelPopoverGroupModel: string;
    modelPopoverGroupWorkflow: string;
    htmlCardLabel: string;
    htmlCardAria: string;
    htmlCardTitleAria: string;
    htmlCardSourceAria: string;
    htmlCardPreviewBtn: string;
    htmlCardDefaultTitle: string;
    rwiSwitchLabel: string;
    close: string;
    addScheduledTask: string;
    newScheduledTask: string;
    enabled: string;
    disabled: string;
    runNow: string;
    delete: string;
    readOnlySummary: (count: number) => string;
    sendAria: string;
    openFilePreviewAria: (path: string, line?: number) => string;
    openUrlPreviewAria: (url: string) => string;
    codeLinesCount: (lines: number) => string;
    rwiAppBadgeLabel: (app: string) => string;
  };
  inspector: {
    regionAria: string;
    tablistAria: string;
    closeAria: string;
    tabGit: string;
    tabArtifacts: string;
    tabPreview: string;
    tabDiff: string;
    tabTerminal: string;
    tabRwi: string;
    tabTrace: string;
    artifactsNewBtn: string;
    artifactsEmptyTitle: string;
    artifactsEmptySub: string;
    artifactsTitlePlaceholder: string;
    artifactsContentPlaceholder: string;
    artifactsCreateConfirm: string;
    artifactsCancel: string;
    artifactsCopy: string;
    artifactsExport: string;
    artifactsPreviewToggle: string;
    artifactsSourceToggle: string;
    artifactsOpenInPreview: string;
    artifactKinds: Record<ArtifactKind, string>;
    previewUrlPlaceholder: string;
    previewUrlAria: string;
    previewBackAria: string;
    previewForwardAria: string;
    previewReloadAria: string;
    previewExternalAria: string;
    previewViewportDesktop: string;
    previewViewportTablet: string;
    previewViewportMobile: string;
    previewGoBtn: string;
    previewArtifactBadge: string;
    diffEmptyTitle: string;
    diffEmptySubtitle: string;
    diffRollbackBatchBtn: string;
    diffRollbackBatchAria: string;
    diffRolledBackBadge: string;
    diffAccept: string;
    diffReject: string;
    diffPending: string;
    diffAccepted: string;
    diffRejected: string;
    terminalTitle: string;
    terminalRunStatus: string;
    terminalClear: string;
    terminalInputAria: string;
    terminalTabsAria: string;
    terminalNewTab: string;
    terminalCloseTab: string;
    terminalDockRight: string;
    terminalDockBottom: string;
    terminalCollapseAria: string;
    bottomTerminalResizeAria: string;
    rwiHeaderTitle: string;
    rwiRefresh: string;
    rwiRefreshAria: string;
    rwiStatusBinary: string;
    rwiStatusAgent: string;
    rwiStatusVersion: string;
    rwiStatusTools: string;
    rwiStatusTamperLock: string;
    rwiFound: string;
    rwiMissing: string;
    rwiRunning: string;
    rwiStopped: string;
    rwiActive: string;
    rwiInactive: string;
    rwiPairedDevices: string;
    rwiNoPairedDevices: string;
    rwiActiveLeases: string;
    rwiNoActiveLeases: string;
    rwiEmergencyStopBtn: string;
    rwiEmergencyStopAria: string;
    rwiPolicyNote: string;
    traceGraphHeading: string;
    traceGraphEmpty: string;
    traceSubagentsHeading: string;
    traceSubagentsEmpty: string;
    traceHealthHeading: string;
    traceHealthRefresh: string;
    traceHealthEmpty: string;
    traceTotalCost: string;
    traceColModel: string;
    traceColStatus: string;
    traceColFailures: string;
    traceColTokens: string;
    traceHealthy: string;
    traceCooldown: string;
    traceDegraded: string;
  };
  marketplace: {
    dialogAria: string;
    title: string;
    subtitle: string;
    searchPlaceholder: string;
    searchAria: string;
    pluginsHeading: string;
    pluginsEmpty: string;
    mcpHeading: string;
    enabledBadge: string;
    disabledBadge: string;
    enableBtn: string;
    disableBtn: string;
    toolsCount: (count: number) => string;
    closeAria: string;
  };
  rag: {
    dialogAria: string;
    title: string;
    subtitle: string;
    statsDocs: string;
    statsChunks: string;
    statsProvider: string;
    statsDims: string;
    indexHeading: string;
    indexPlaceholder: string;
    indexBtn: string;
    indexingBtn: string;
    queryHeading: string;
    queryPlaceholder: string;
    queryBtn: string;
    queryEmpty: string;
    scoreBadge: string;
    bm25Badge: string;
    vectorBadge: string;
    rerankBadge: string;
    closeAria: string;
  };
  settings: {
    dialogAria: string;
    title: string;
    closeAria: string;
    tablistAria: string;
    tabAppearance: string;
    tabModels: string;
    tabPermissions: string;
    tabHistory: string;
    appearancePresetHeading: string;
    appearancePresetSub: string;
    appearanceModeHeading: string;
    appearanceModeSub: string;
    appearanceLanguageHeading: string;
    appearanceLanguageSub: string;
    appearanceUiFontHeading: string;
    appearanceMonoFontHeading: string;
    appearanceFontSizeHeading: string;
    appearanceDensityHeading: string;
    densityComfortable: string;
    densityCompact: string;
    modelsMagpieUrlHeading: string;
    modelsMagpieUrlSub: string;
    modelsSaveUrlBtn: string;
    modelsRolesHeading: string;
    modelsRolesSub: string;
    modelsResilienceHeading: string;
    modelsResilienceSub: string;
    modelsFallbackLabel: string;
    modelsRetriesLabel: string;
    modelsBreakerLabel: string;
    modelsHealthHeading: string;
    modelsVaultHeading: string;
    modelsVaultSub: string;
    modelsConfigured: string;
    modelsNotConfigured: string;
    modelsFingerprint: string;
    modelsInputPlaceholder: string;
    modelsSealBtn: string;
    modelsSealingBtn: string;
    modelsSecretTooShort: string;
    modelsSealSuccess: (credId: string) => string;
    permissionsDefaultHeading: string;
    permissionsDefaultSub: string;
    permissionsRulesHeading: string;
    permissionsRulesSub: string;
    permissionsToolPlaceholder: string;
    permissionsArgPlaceholder: string;
    permissionsNotePlaceholder: string;
    permissionsAddRuleBtn: string;
    permissionsDeleteRuleAria: string;
    permissionsEmptyRules: string;
    securityTouchIdHeading: string;
    securityTouchIdSub: string;
    securityUnlocked: string;
    securityLocked: string;
    securityUnlockBtn: string;
    securityDevUnlockBtn: string;
    securityPoliciesHeading: string;
    securityPoliciesSub: string;
    securityLockedHint: string;
    securitySchemaHeading: string;
    securitySchemaSub: string;
    securitySchemaPlaceholder: string;
    securitySchemaExplainBtn: string;
    securityPolicyLabels: {
      seatbelt_strict_enforced: { title: string; desc: string };
      audit_token_lineage_enforced: { title: string; desc: string };
      offline_local_only_lock: { title: string; desc: string };
      deny_unverified_mcp_exec: { title: string; desc: string };
      keychain_anti_rollback_guard: { title: string; desc: string };
    };
    historyHeading: string;
    historySub: string;
    historyEmpty: string;
    historyRollback: string;
    historyRollbackAria: (rev: number) => string;
    historyCurrentRev: (rev: number) => string;
  };
  approval: {
    dialogAria: (title: string) => string;
    badgeGate: string;
    badgeOrigin: string;
    closeAria: string;
    beforeLabel: string;
    afterLabel: string;
    beforeFallback: string;
    titleFileEdit: string;
    titleShellCommand: string;
    titleGeneric: string;
    deny: string;
    approveOnce: string;
    approveSession: string;
  };
  palette: {
    dialogAria: string;
    inputPlaceholder: string;
    inputAria: string;
    empty: string;
    groupActions: string;
    groupAppearance: string;
    groupThreads: string;
    actionNewThread: string;
    actionOpenSettings: string;
    actionOpenMarketplace: string;
    actionOpenRag: string;
    actionToggleGit: string;
    actionToggleArtifacts: string;
    actionTogglePreview: string;
    actionToggleDiff: string;
    actionToggleTerminal: string;
    actionToggleRwi: string;
    actionToggleTrace: string;
    actionSwitchLanguage: string;
    actionThemeAuto: string;
    actionThemeDark: string;
    actionThemeLight: string;
  };
  toasts: {
    threadCreated: (title: string) => string;
    threadForked: (title: string) => string;
    threadRenamed: (title: string) => string;
    threadDeleted: (title: string) => string;
    threadArchived: (title: string) => string;
    threadRestored: (title: string) => string;
    threadMoved: (target: string) => string;
    sectionCreated: (name: string) => string;
    permissionModeUpdated: (modeLabel: string) => string;
    questionSubmitted: string;
    artifactSaved: (title: string) => string;
    diffRolledBack: (count: number) => string;
    cliRelayCopied: string;
    rwiStopped: (leases: number, ops: number) => string;
    configRolledBack: (rev: number) => string;
    configSaved: (key: string) => string;
    modelUpdated: (model: string) => string;
    touchIdUnlocked: (method: string) => string;
    touchIdExpired: string;
    approvalResolved: (decision: string, rev: number) => string;
    approvalIdempotent: (by: string, rev: number) => string;
    ragIndexed: (docs: number, chunks: number) => string;
    pluginToggled: (id: string, enabled: boolean) => string;
    gitCheckedOut: (branch: string, created: boolean) => string;
    gitWorktreeCreated: (branch: string) => string;
    gitWorktreeRemoved: (path: string) => string;
    gitCommitted: (count: number) => string;
    worktreeSessionCreated: (label: string) => string;
    sessionIdCopied: (id: string) => string;
    urlOpenedInPreview: (url: string) => string;
    urlBlocked: (url: string) => string;
  };
  git: {
    regionAria: string;
    refreshAria: string;
    refreshBtn: string;
    detachedHead: string;
    cleanBadge: string;
    dirtySummary: (staged: number, unstaged: number, untracked: number) => string;
    branchSectionTitle: string;
    branchSelectAria: string;
    newBranchToggle: string;
    newBranchPlaceholder: string;
    newBranchInputAria: string;
    newBranchSubmit: string;
    cancelBtn: string;
    worktreeSectionTitle: string;
    worktreeMainBadge: string;
    worktreeLinkedBadge: string;
    worktreeDetachedBadge: string;
    worktreeNewSessionBtn: string;
    worktreeNewSessionAria: (label: string) => string;
    worktreeRemoveBtn: string;
    worktreeRemoveAria: (path: string) => string;
    worktreeAddToggle: string;
    worktreeBranchPlaceholder: string;
    worktreeBranchInputAria: string;
    worktreePathPlaceholder: string;
    worktreePathInputAria: string;
    worktreeOpenSessionCheck: string;
    worktreeCreateSubmit: string;
    worktreeEmpty: string;
    changesSectionTitle: (count: number) => string;
    selectAllBtn: string;
    clearSelectionBtn: string;
    openDiffBtn: string;
    stagedLabel: string;
    unstagedLabel: string;
    untrackedLabel: string;
    noChangesTitle: string;
    noChangesSub: string;
    commitPlaceholder: string;
    commitInputAria: string;
    commitSubmitBtn: string;
    commitSelectedHint: (selected: number, total: number) => string;
    notRepoTitle: string;
    notRepoSub: (path: string) => string;
    loadingText: string;
  };
  v3: {
    contextBtnLabel: string;
    contextBtnAria: string;
    contextTitle: string;
    contextBucketSystem: string;
    contextBucketInstructions: string;
    contextBucketTools: string;
    contextBucketMemory: string;
    contextBucketHistory: string;
    contextBucketAttachments: string;
    contextBucketReserved: string;
    contextInstructionsHeading: string;
    contextCostHeading: string;
    contextCompactBtn: string;
    contextCompactingBtn: string;
    contextSwitchModelLabel: string;
    contextEpochBadge: (epoch: number) => string;
    btwBtnLabel: string;
    btwBtnAria: string;
    btwTitle: string;
    btwSubtitle: string;
    btwZeroMutationBadge: string;
    btwPlaceholder: string;
    btwSendBtn: string;
    btwClearBtn: string;
    btwEmptyHint: string;
    btwCloseAria: string;
    midTurnRunningBadge: string;
    stopTurnBtn: string;
    stopTurnAria: string;
    steerTurnBtn: string;
    steerTurnAria: string;
    queuePromptBtn: string;
    queuePromptAria: string;
    queueDrawerTitle: (count: number) => string;
    queueEditBtn: string;
    queueSaveBtn: string;
    queueCancelEditBtn: string;
    queuePromoteBtn: string;
    queueRemoveBtn: string;
    queueMoveUpAria: string;
    queueMoveDownAria: string;
    planBadge: string;
    planApproveAutoEdit: string;
    planApproveFullAuto: string;
    planRequestChanges: string;
    planFeedbackPlaceholder: string;
    planSendFeedback: string;
    planStatusLabels: Record<string, string>;
    todoStripTitle: (done: number, total: number) => string;
    annotationsHeading: string;
    annotationsPlaceholder: string;
    annotationsAddBtn: string;
    annotationsPinBtn: string;
    annotationsUnpinBtn: string;
    annotationsDeleteBtn: string;
    annotationsWeightLabel: string;
    annotationsEmpty: string;
    actionPinAnnotation: string;
    actionUndoTurn: string;
    attachMediaAria: string;
    attachDropHint: string;
    removeAttachmentAria: string;
    mcpAddBtn: string;
    mcpServerIdPlaceholder: string;
    mcpTransportLabel: string;
    mcpTransportStdio: string;
    mcpTransportHttp: string;
    mcpCommandPlaceholder: string;
    mcpArgsPlaceholder: string;
    mcpUrlPlaceholder: string;
    mcpEnvPlaceholder: string;
    mcpDescPlaceholder: string;
    mcpSaveBtn: string;
    mcpCancelBtn: string;
    mcpRestartBtn: string;
    mcpRemoveBtn: string;
    mcpResourcesBadge: (count: number) => string;
    mcpPromptsBadge: (count: number) => string;
    skillsHeading: string;
    skillsEmpty: string;
    skillsRunBtn: string;
    skillsRunningBtn: string;
    tasksHeading: string;
    tasksEmpty: string;
    tasksRefreshBtn: string;
    tasksKillBtn: string;
    tasksRunning: string;
    tasksExited: (code: number) => string;
    subagentsMessagePlaceholder: string;
    subagentsSendBtn: string;
    subagentsKillBtn: string;
    toastTurnCancelled: string;
    toastTurnSteered: string;
    toastPromptQueued: string;
    toastCompacted: (before: number, after: number) => string;
    toastModelSwitched: (model: string) => string;
    toastAnnotationSaved: string;
    toastPlanApproved: string;
    toastPlanRejected: string;
    toastTurnRewound: (files: number) => string;
    toastSkillInvoked: (name: string) => string;
    toastMcpSaved: (id: string) => string;
    toastMcpRestarted: (id: string) => string;
    toastMcpRemoved: (id: string) => string;
    toastTaskKilled: (id: string) => string;
    toastSubAgentMessaged: (id: string) => string;
    toastSubAgentKilled: (id: string) => string;
  };
  minimap: {
    navAria: string;
    turnLabel: (turn: number) => string;
    roleUser: string;
    roleAssistant: string;
    roleTools: string;
    charCount: (chars: number) => string;
    toolCount: (count: number) => string;
    jumpAria: (turn: number, role: string) => string;
    streamingLabel: string;
  };
  sessionDetail: {
    pillAria: string;
    popoverAria: string;
    title: string;
    turnsToolsSummary: (turns: number, tools: number) => string;
    modelLabel: string;
    workspaceLabel: string;
    activityLabel: string;
    usageLabel: string;
    durationLabel: string;
    sessionIdLabel: string;
    statusRunning: string;
    statusWaiting: string;
    statusIdle: string;
    turnsAndTools: (turns: number, tools: number) => string;
    estimatedTokens: (tokens: number) => string;
    contextRatio: (pct: number, used: number, max: number) => string;
    copySessionId: string;
    copiedSessionId: string;
    openGitPanel: string;
    openBottomTerminal: string;
  };
  filePreview: {
    regionAria: string;
    emptyTitle: string;
    emptySubtitle: string;
    loadingText: string;
    errorTitle: string;
    retryBtn: string;
    copyPathBtn: string;
    copiedPathBtn: string;
    copyContentBtn: string;
    copiedContentBtn: string;
    closeAria: string;
    reloadAria: string;
    modePreview: string;
    modeSource: string;
    linesCount: (count: number) => string;
    targetLineBadge: (line: number) => string;
    truncatedNotice: string;
    backToWebPreview: string;
    tabFilePreview: string;
  };
}

export const DICTIONARIES: Record<Locale, Dictionary> = {
  "zh-CN": {
    app: {
      name: "Nexus",
      newThreadTitlePrefix: "新会话",
    },
    appearance: {
      auto: "跟随系统",
      dark: "深色",
      light: "浅色",
      autoDesc: "自动匹配 macOS 外观",
      darkDesc: "低眩光深邃工程模式",
      lightDesc: "清晰通透日光模式",
      switchAria: "界面外观切换",
      autoAria: "外观设为跟随系统",
      darkAria: "外观设为深色模式",
      lightAria: "外观设为浅色模式",
    },
    language: {
      label: "语言",
      zhCN: "简体中文",
      enUS: "English",
      toggleShort: "中 / EN",
      toggleAria: "切换界面显示语言",
    },
    permissions: {
      plan: { short: "Plan 只读", label: "Plan 只读规划", desc: "仅允许检索与分析，禁止文件写入或命令执行" },
      ask: { short: "Ask 询问", label: "Ask 询问确认", desc: "修改文件、执行 Shell 与 RWI 前请求人工确认" },
      auto_edit: { short: "Auto-Edit 自动改码", label: "Auto-Edit 自动改码", desc: "自动应用 2PC CAS 补丁，高危命令与 RWI 仍需确认" },
      full_access: { short: "Full 全自动", label: "Full 沙箱全自动", desc: "在 L2 Seatbelt 与防自审批硬锁内全自动执行" },
    },
    permissionDecisions: {
      allow: "允许 (Allow)",
      ask: "询问 (Ask)",
      deny: "拒绝 (Deny)",
    },
    sidebar: {
      regionAria: "项目与会话导航侧边栏",
      newThread: "新建会话",
      newThreadAria: "新建对话会话",
      searchPlaceholder: "搜索项目、分组或会话…",
      searchInputAria: "搜索侧边栏项目与会话",
      searchToggleAria: "聚焦侧边栏搜索框",
      clearSearchAria: "清空搜索关键词",
      projectsHeading: "工作区项目",
      pinnedSection: "已置顶",
      ungroupedSection: "会话",
      addSectionBtn: "+ 新建分组",
      addSectionPlaceholder: "输入分组名称后回车…",
      addSectionConfirm: "创建分组",
      addProjectBtn: "注册项目",
      threadsTreeAria: "当前工作区层级会话树",
      emptyTitle: "暂无会话",
      emptySubtitle: "点击上方新建按钮，或在工作区直接输入任务开始。",
      noMatches: "没有匹配的项目或会话",
      forkThreadAria: "分叉此会话",
      pinThread: "置顶",
      unpinThread: "取消置顶",
      renameThread: "重命名",
      renameInputAria: "会话名称",
      renameSaveBtn: "保存",
      renameCancelBtn: "取消",
      forkHere: "在当前位置分叉",
      forkToTarget: "分叉到其他项目/分组…",
      moveToTarget: "移动到…",
      projectRoot: "项目根目录",
      moveToSection: "移动到分组",
      removeFromSection: "移出分组",
      copyCliRelay: "复制 CLI 接力命令",
      archiveThread: "归档会话",
      unarchiveThread: "取消归档",
      deleteThread: "删除会话",
      confirmDeleteThread: "确认删除",
      archivedSection: (count) => `已归档会话 (${count})`,
      restoreThreadAria: "恢复此会话",
      moreActionsAria: "会话更多操作",
      subagentsBadge: (count) => `${count} 子代理`,
      marketplace: "扩展市场",
      marketplaceAria: "打开扩展市场（Skills / Plugins / MCP）",
      rag: "知识库 RAG",
      ragAria: "打开本地混合检索引擎知识库",
      settings: "设置",
      settingsAria: "打开设置与安全中心",
      connectedLive: "nexusd 在线",
      connectedLoopback: "本地回环",
      collapseAria: "收起侧边栏",
      expandAria: "展开侧边栏",
      statusRunning: "执行中",
      statusWaiting: "待确认",
      statusIdle: "就绪",
    },
    topbar: {
      bannerAria: "顶部工作栏",
      untitledThread: "新会话",
      rwiControlActive: "RWI 原生操控",
      rwiLeaseCount: (count) => `RWI 租约 (${count})`,
      rwiEmergencyStop: "紧急停止",
      rwiEmergencyStopAria: "紧急停止 RWI 桌面操控并释放全部租约",
      pendingApprovalBadge: (count) => `待审批 (${count})`,
      pendingApprovalAria: (count) => `查看 ${count} 项待确认的敏感操作`,
      toggleInspectorAria: "切换右侧工作台检查器",
      toggleArtifacts: "制品",
      togglePreview: "预览",
      toggleDiff: "变更",
      toggleDiffAria: "展开或收起变更与回滚面板",
      toggleTerminal: "终端",
      toggleTerminalAria: "展开或收起共享终端面板",
      toggleRwi: "操控",
      toggleRwiAria: "展开或收起 RWI 操控面板",
      toggleTrace: "追踪",
      gitCapsuleLabel: "Git",
      gitCapsuleAria: "打开 Git 与 Worktree 面板",
      branchSwitchAria: "查看当前分支与 Worktree",
      morePanelsAria: "更多工作台面板",
      moreGroupDrawers: "辅助工具",
      moreGroupInspector: "工作台检查器",
    },
    canvas: {
      regionAria: "对话工作区",
      welcomeTitle: "有什么我可以帮你的？",
      welcomeSubtitle: "输入 @ 引用工作区文件，输入 / 调用技能与命令",
      startersAria: "快速建议",
      starters: [
        {
          id: "review",
          label: "审阅当前分支改动与边界风险",
          prompt: "请审阅当前工作区的最近改动，指出潜在边界问题并给出最小化重构建议。",
        },
        {
          id: "cas",
          label: "规划多文件 2PC 原子重构",
          prompt: "请分析当前项目的模块依赖，规划一次多文件原子重构并列出待改动清单。",
        },
        {
          id: "rwi",
          label: "通过 RWI 巡检桌面窗口目标",
          prompt: "请通过 RWI 检查当前可用的桌面窗口目标，并汇报设备连接与权限状态。",
          enableRwi: true,
        },
        {
          id: "tests",
          label: "运行测试并定位回归原因",
          prompt: "请运行工作区测试套件，总结通过情况并分析任何警告或失败项。",
        },
      ],
      userLabel: "你",
      assistantLabel: "Nexus",
      reasoningDisclosure: "推理过程",
      reasoningStreaming: "正在深度推理…",
      streamingStatus: "生成中…",
      copyCode: "复制",
      copiedCode: "已复制",
      actionCopy: "复制",
      actionCopied: "已复制",
      actionForkHere: "从此处分叉",
      actionSaveArtifact: "保存为制品",
      actionPinned: "已置顶",
      actionCliRelay: "CLI 接力命令",
      toolChainLabel: (count) => `工具执行链（${count} 步）`,
      toolStatusLabels: {
        pending: "等待中",
        running: "执行中",
        succeeded: "已完成",
        failed: "失败",
        denied: "已拒绝",
      },
      toolArgsLabel: "调用参数",
      toolOutputLabel: "执行输出",
      diffCardTitle: "2PC 原子变更批次",
      diffViewInInspector: "在右侧查看 Diff",
      diffRollbackBtn: "回滚",
      diffRolledBack: "已回滚",
      questionBadge: "需要你的澄清决策",
      questionOtherPlaceholder: "其他补充说明（可选）…",
      questionSubmitBtn: "提交回答",
      questionAnsweredLabel: "已提交回答",
      composerPlaceholder: "输入任务或问题…（@ 引用文件，/ 调用技能，Enter 发送）",
      composerAria: "对话输入框",
      attachFileAria: "插入 @工作区文件引用",
      insertSkillAria: "插入 /技能或命令",
      filePopoverTitle: "工作区文件（@file）",
      skillPopoverTitle: "技能与斜杠命令（/skill）",
      noFileMatches: "未匹配到工作区文件",
      modelSelectAria: "选择当前会话模型",
      permissionModeAria: "切换当前会话权限模式",
      rwiToggleLabel: "RWI",
      rwiToggleAria: "切换 RWI 原生电脑操控模式",
      rwiReadyTooltip: "RWI 原生底座已就绪，将优先使用 RWI 操控桌面与窗口",
      rwiStandbyTooltip: "启用后将在本轮对话中优先路由至 RWI 原生桌面操控底座",
      reasoningEffort: "推理强度",
      serviceTier: "输出速度",
      serviceTierDefault: "标准",
      serviceTierPriority: "极速",
      verbosity: "详细程度",
      outputDisclosure: "输出披露",
      disclosureLevels: { compact: "精简", balanced: "标准", verbose: "全量" },
      scheduledTasks: "调度台",
      promptXRay: "提示词 X-Ray",
      modelPopoverAria: "模型与工作流控制中心",
      modelPopoverModelLabel: "模型",
      modelPopoverGroupModel: "模型与推理",
      modelPopoverGroupWorkflow: "输出与工作流",
      htmlCardLabel: "HTML 卡片",
      htmlCardAria: "新建 HTML 卡片",
      htmlCardTitleAria: "HTML 卡片标题",
      htmlCardSourceAria: "HTML 卡片内容",
      htmlCardPreviewBtn: "预览并生成",
      htmlCardDefaultTitle: "HTML 预览",
      rwiSwitchLabel: "RWI 桌面操控",
      close: "关闭",
      addScheduledTask: "新增任务",
      newScheduledTask: "每小时任务",
      enabled: "已启用",
      disabled: "已停用",
      runNow: "立即运行",
      delete: "删除",
      readOnlySummary: (count) => `${count} 个文件读取`,
      sendAria: "发送消息",
      openFilePreviewAria: (path, line) =>
        line ? `在右侧预览 ${path} 第 ${line} 行` : `在右侧预览文件 ${path}`,
      openUrlPreviewAria: (url) => `在右侧预览链接 ${url}`,
      codeLinesCount: (lines) => `${lines} 行`,
      rwiAppBadgeLabel: (app) => `RWI · ${app}`,
    },
    inspector: {
      regionAria: "右侧工作台检查器",
      tablistAria: "右侧检查器视图切换",
      closeAria: "关闭右侧检查器",
      tabGit: "Git 与 Worktree",
      tabArtifacts: "制品",
      tabPreview: "内置预览",
      tabDiff: "变更与回滚",
      tabTerminal: "终端",
      tabRwi: "原生操控",
      tabTrace: "图引擎与熔断",
      artifactsNewBtn: "+ 新建制品",
      artifactsEmptyTitle: "当前会话暂无制品",
      artifactsEmptySub: "点击右上角“+ 新建制品”或将助手回复保存为 Markdown / HTML / Mermaid / 代码制品。",
      artifactsTitlePlaceholder: "制品标题（例如：架构流程图）",
      artifactsContentPlaceholder: "输入 Markdown、HTML、Mermaid 或代码内容…",
      artifactsCreateConfirm: "保存制品",
      artifactsCancel: "取消",
      artifactsCopy: "复制内容",
      artifactsExport: "导出文件",
      artifactsPreviewToggle: "预览",
      artifactsSourceToggle: "源码",
      artifactsOpenInPreview: "在内置预览打开",
      artifactKinds: {
        markdown: "Markdown",
        html: "HTML 实时页",
        mermaid: "Mermaid 图表",
        code: "代码片段",
        image: "图像",
        diff: "差异补丁",
      },
      previewUrlPlaceholder: "输入本地开发服务地址，例如 http://localhost:5173",
      previewUrlAria: "内置预览地址栏",
      previewBackAria: "后退",
      previewForwardAria: "前进",
      previewReloadAria: "重新加载预览",
      previewExternalAria: "在外部浏览器打开",
      previewViewportDesktop: "桌面",
      previewViewportTablet: "平板 768",
      previewViewportMobile: "手机 390",
      previewGoBtn: "前往",
      previewArtifactBadge: "HTML 制品实时沙箱",
      diffEmptyTitle: "暂无 2PC 暂存变更批次",
      diffEmptySubtitle: "当代理提交 2PC 原子代码修改后，统一 Diff 树与一键回滚按钮会在此显示。",
      diffRollbackBatchBtn: "一键 2PC 回滚",
      diffRollbackBatchAria: "一键回滚此 2PC 变更批次",
      diffRolledBackBadge: "已完成 2PC 回滚",
      diffAccept: "接受",
      diffReject: "拒绝",
      diffPending: "待审",
      diffAccepted: "已接受",
      diffRejected: "已拒绝",
      terminalTitle: "共享终端",
      terminalRunStatus: "状态",
      terminalClear: "清空",
      terminalInputAria: "共享终端输入区",
      terminalTabsAria: "终端标签",
      terminalNewTab: "新建终端",
      terminalCloseTab: "关闭终端",
      terminalDockRight: "停靠右侧",
      terminalDockBottom: "停靠底部",
      terminalCollapseAria: "收起终端",
      bottomTerminalResizeAria: "拖拽调整底部终端高度",
      rwiHeaderTitle: "RWI 原生桌面操控底座",
      rwiRefresh: "刷新",
      rwiRefreshAria: "刷新 RWI 运行状态",
      rwiStatusBinary: "rwi-mcp 侧车",
      rwiStatusAgent: "RWI Agent 服务",
      rwiStatusVersion: "版本",
      rwiStatusTools: "可用工具数",
      rwiStatusTamperLock: "L2 防自审批硬锁",
      rwiFound: "已就绪",
      rwiMissing: "未检测到",
      rwiRunning: "运行中",
      rwiStopped: "未运行",
      rwiActive: "已激活",
      rwiInactive: "未激活",
      rwiPairedDevices: "已配对目标设备",
      rwiNoPairedDevices: "暂未检测到已配对的 RWI 设备",
      rwiActiveLeases: "当前活跃窗口租约",
      rwiNoActiveLeases: "当前无活跃操控租约",
      rwiEmergencyStopBtn: "紧急停止并释放租约",
      rwiEmergencyStopAria: "立即停止所有 RWI 操控并释放租约",
      rwiPolicyNote: "RWI 为默认首选桌面操控底座（优先于 osascript / cliclick），L2 防自审批锁保护 Nexus 弹窗与钥匙串。",
      traceGraphHeading: "StateGraph 节点执行时间线",
      traceGraphEmpty: "暂无状态图节点跃迁记录。",
      traceSubagentsHeading: "SubAgent 并行运行记录",
      traceSubagentsEmpty: "暂无子代理运行记录。",
      traceHealthHeading: "Provider 健康度、熔断冷却与成本",
      traceHealthRefresh: "刷新健康度",
      traceHealthEmpty: "暂无 Provider 健康度快照。",
      traceTotalCost: "累计估算成本",
      traceColModel: "模型 / 角色",
      traceColStatus: "状态",
      traceColFailures: "连败 / 冷却",
      traceColTokens: "Token (入/出)",
      traceHealthy: "健康",
      traceCooldown: "冷却中",
      traceDegraded: "异常",
    },
    marketplace: {
      dialogAria: "扩展市场与 MCP 管理",
      title: "扩展市场",
      subtitle: "发现并启停本地 Skills / Plugins（~/.claude · ~/.codex · ~/.agents · .claude-plugin）与内置 MCP 服务。",
      searchPlaceholder: "搜索技能、插件或 MCP 服务…",
      searchAria: "搜索扩展市场",
      pluginsHeading: "Skills 与插件目录",
      pluginsEmpty: "未找到匹配的插件或技能包。",
      mcpHeading: "内置与外部 MCP 服务",
      enabledBadge: "已启用",
      disabledBadge: "已停用",
      enableBtn: "启用",
      disableBtn: "停用",
      toolsCount: (count) => `${count} 个工具`,
      closeAria: "关闭扩展市场",
    },
    rag: {
      dialogAria: "本地知识库混合检索 RAG",
      title: "知识库 RAG",
      subtitle: "索引本地代码库与文档目录，测试 BM25 + 向量 RRF + Reranker 混合召回与得分拆解。",
      statsDocs: "已索引文档",
      statsChunks: "语义切片数",
      statsProvider: "向量化引擎",
      statsDims: "向量维度",
      indexHeading: "添加并索引本地路径",
      indexPlaceholder: "输入目录或文件路径，多个路径以逗号分隔（如 docs, crates/nexus-protocol）",
      indexBtn: "开始索引",
      indexingBtn: "索引中…",
      queryHeading: "混合检索实时测试",
      queryPlaceholder: "输入查询语句测试 BM25 + Vector + Rerank 召回效果…",
      queryBtn: "执行检索",
      queryEmpty: "输入关键词点击“执行检索”查看带得分拆解的召回片段。",
      scoreBadge: "综合得分",
      bm25Badge: "BM25",
      vectorBadge: "向量",
      rerankBadge: "精排",
      closeAria: "关闭知识库视图",
    },
    settings: {
      dialogAria: "设置与安全中心",
      title: "设置",
      closeAria: "关闭设置窗口",
      tablistAria: "设置分类导航",
      tabAppearance: "外观与字体",
      tabModels: "模型与韧性",
      tabPermissions: "权限与安全",
      tabHistory: "配置历史与回滚",
      appearancePresetHeading: "视觉主题预设",
      appearancePresetSub: "5 套精选桌面主题预设，写入共享配置 ui.theme_preset。",
      appearanceModeHeading: "明暗外观模式",
      appearanceModeSub: "实时同步至 macOS 原生窗口（NSWindow）与系统深浅切换（ui.theme）。",
      appearanceLanguageHeading: "界面语言",
      appearanceLanguageSub: "全界面实时切换简体中文与 English（ui.language）。",
      appearanceUiFontHeading: "界面正文字体",
      appearanceMonoFontHeading: "代码等宽字体",
      appearanceFontSizeHeading: "阅读字号（12–20px）",
      appearanceDensityHeading: "排版密度",
      densityComfortable: "舒适",
      densityCompact: "紧凑",
      modelsMagpieUrlHeading: "Magpie 网关地址",
      modelsMagpieUrlSub: "配置本地或私有 Magpie OpenAI 兼容网关端点（providers.magpie.base_url）。",
      modelsSaveUrlBtn: "保存网关地址",
      modelsRolesHeading: "5 角色模型路由池",
      modelsRolesSub: "仅暴露合规 Magpie / OpenAI / Anthropic / DeepSeek / Ollama / MLX 模型，严禁任何 Antigravity 模型。",
      modelsResilienceHeading: "容错降级与熔断策略",
      modelsResilienceSub: "配置 429/5xx 故障回退链、最大重试次数与连续失败熔断阈值。",
      modelsFallbackLabel: "故障回退链（逗号分隔）",
      modelsRetriesLabel: "最大指数退避重试次数 (0–8)",
      modelsBreakerLabel: "熔断连续失败阈值 (1–10)",
      modelsHealthHeading: "Provider 实时健康状态",
      modelsVaultHeading: "只写加密凭据保险箱",
      modelsVaultSub: "密钥经 XChaCha20-Poly1305 独立信封封装写入 vault.nxcfg，永不回显明文。",
      modelsConfigured: "已封存",
      modelsNotConfigured: "未配置",
      modelsFingerprint: "指纹",
      modelsInputPlaceholder: "粘贴新密钥（封存后立即清空）",
      modelsSealBtn: "封存密钥",
      modelsSealingBtn: "封存中…",
      modelsSecretTooShort: "密钥长度至少需要 6 个字符。",
      modelsSealSuccess: (credId) => `已将 ${credId} 写入加密凭据库并抹除明文。`,
      permissionsDefaultHeading: "默认会话权限模式",
      permissionsDefaultSub: "新建会话的默认安全姿态（permissions.default_mode）。",
      permissionsRulesHeading: "细粒度工具权限规则表",
      permissionsRulesSub: "按工具名与参数通配符精确配置 Allow / Ask / Deny 规则。",
      permissionsToolPlaceholder: "工具模式（如 pty_exec）",
      permissionsArgPlaceholder: "参数模式（可选，如 cargo test*）",
      permissionsNotePlaceholder: "规则说明（可选）",
      permissionsAddRuleBtn: "添加规则",
      permissionsDeleteRuleAria: "删除此权限规则",
      permissionsEmptyRules: "暂无自定义权限规则。",
      securityTouchIdHeading: "Touch ID 生物识别解锁",
      securityTouchIdSub: "修改 L2 核心安全基线前需验证 macOS 本地硬件身份。",
      securityUnlocked: "已解锁（临时硬件票据有效）",
      securityLocked: "已锁定",
      securityUnlockBtn: "使用 Touch ID 解锁",
      securityDevUnlockBtn: "开发回环临时解锁",
      securityPoliciesHeading: "L2 不可变安全基线",
      securityPoliciesSub: "Seatbelt 沙箱、防自审批锁与离线锁：AI 与外部 MCP 永远无法关闭。",
      securityLockedHint: "请先完成上方 Touch ID 解锁后再调整 L2 安全策略。",
      securitySchemaHeading: "配置项策略查询",
      securitySchemaSub: "输入配置键名查看风险分级与双语说明。",
      securitySchemaPlaceholder: "例如 ui.theme_preset 或 security.sandbox_enabled",
      securitySchemaExplainBtn: "查询说明",
      securityPolicyLabels: {
        seatbelt_strict_enforced: {
          title: "macOS Seatbelt 强隔离沙箱",
          desc: "禁止子进程读取凭据库与主控套接字，保护 .git 目录。",
        },
        audit_token_lineage_enforced: {
          title: "内核级调用者谱系校验",
          desc: "基于 LOCAL_PEERTOKEN 防止代理子进程伪造人工审批。",
        },
        offline_local_only_lock: {
          title: "纯本地离线隐私锁",
          desc: "锁定仅允许本地模型推理，阻止任何云端上下文外发。",
        },
        deny_unverified_mcp_exec: {
          title: "拦截未审计外部 MCP 执行",
          desc: "未通过静态权限确认的外部 MCP 进程不得启动。",
        },
        keychain_anti_rollback_guard: {
          title: "钥匙串防回滚代际锚点",
          desc: "检测旧密文替换或删除并立即触发保险箱锁定。",
        },
      },
      historyHeading: "配置版本历史与一键回滚",
      historySub: "每次配置写入均保存在 nexus-vault 版本链中，可随时回滚。",
      historyEmpty: "暂无历史变更记录。",
      historyRollback: "回滚到此版本",
      historyRollbackAria: (rev) => `将配置回滚至版本 #${rev}`,
      historyCurrentRev: (rev) => `当前版本 #${rev}`,
    },
    approval: {
      dialogAria: (title) => `敏感操作人工确认：${title}`,
      badgeGate: "敏感操作人工确认",
      badgeOrigin: "仅限本人桌面确认",
      closeAria: "暂缓关闭确认框",
      beforeLabel: "变更前（当前策略）",
      afterLabel: "变更后（拟执行动作）",
      beforeFallback: "变更前基线保持不变",
      titleFileEdit: "批准文件修改",
      titleShellCommand: "批准执行终端命令",
      titleGeneric: "敏感操作审批",
      deny: "拒绝",
      approveOnce: "仅批准本次",
      approveSession: "本会话持续允许",
    },
    palette: {
      dialogAria: "快捷命令面板",
      inputPlaceholder: "搜索会话、切换预设或执行命令…",
      inputAria: "命令面板搜索框",
      empty: "未找到匹配的会话或命令",
      groupActions: "快捷操作",
      groupAppearance: "外观与语言",
      groupThreads: "切换会话",
      actionNewThread: "新建会话",
      actionOpenSettings: "打开设置",
      actionOpenMarketplace: "打开扩展市场",
      actionOpenRag: "打开知识库 RAG",
      actionToggleGit: "打开 Git 与 Worktree 面板",
      actionToggleArtifacts: "打开制品面板",
      actionTogglePreview: "打开内置预览浏览器",
      actionToggleDiff: "打开变更与 2PC 回滚面板",
      actionToggleTerminal: "打开共享终端",
      actionToggleRwi: "打开 RWI 原生操控面板",
      actionToggleTrace: "打开图引擎与熔断追踪",
      actionSwitchLanguage: "切换语言为 English",
      actionThemeAuto: "外观：跟随系统",
      actionThemeDark: "外观：深色模式",
      actionThemeLight: "外观：浅色模式",
    },
    toasts: {
      threadCreated: (title) => `已新建会话「${title}」`,
      threadForked: (title) => `已分叉会话「${title}」`,
      threadRenamed: (title) => `会话已重命名为「${title}」`,
      threadDeleted: (title) => `已删除会话「${title}」`,
      threadArchived: (title) => `已归档会话「${title}」`,
      threadRestored: (title) => `已恢复会话「${title}」`,
      threadMoved: (target) => `会话已移动至「${target}」`,
      sectionCreated: (name) => `已创建分组「${name}」`,
      permissionModeUpdated: (modeLabel) => `权限模式已切换为 ${modeLabel}`,
      questionSubmitted: "已提交回答并恢复代理执行",
      artifactSaved: (title) => `已保存制品「${title}」`,
      diffRolledBack: (count) => `2PC 回滚完成，已恢复 ${count} 个文件`,
      cliRelayCopied: "已复制 CLI 接力命令到剪贴板",
      rwiStopped: (leases, ops) => `已执行紧急停止（释放 ${leases} 个租约，取消 ${ops} 项操作）`,
      configRolledBack: (rev) => `配置已回滚至版本 #${rev}`,
      configSaved: (key) => `已保存配置 ${key}`,
      modelUpdated: (model) => `主会话模型已切换为 ${model}`,
      touchIdUnlocked: (method) => `安全中心已解锁（${method}）`,
      touchIdExpired: "Touch ID 临时解锁已过期，安全中心已重新锁定。",
      approvalResolved: (decision, rev) => `已提交审批决策（${decision}，版本 #${rev}）`,
      approvalIdempotent: (by, rev) => `该审批已由 ${by} 处理（版本 #${rev}）`,
      ragIndexed: (docs, chunks) => `知识库索引完成：${docs} 篇文档，${chunks} 个切片`,
      pluginToggled: (id, enabled) => `扩展 ${id} 已${enabled ? "启用" : "停用"}`,
      gitCheckedOut: (branch, created) =>
        created ? `已创建并签出分支「${branch}」` : `已切换至分支「${branch}」`,
      gitWorktreeCreated: (branch) => `已创建隔离 Worktree（分支 ${branch}）`,
      gitWorktreeRemoved: (path) => `已移除 Worktree：${path}`,
      gitCommitted: (count) =>
        count > 0 ? `已暂存并提交 ${count} 个文件` : "已完成工作区暂存并提交",
      worktreeSessionCreated: (label) => `已在 Worktree「${label}」中新建会话`,
      sessionIdCopied: (id) => `已复制会话 ID（${id.slice(0, 14)}）`,
      urlOpenedInPreview: (url) => `已在右侧预览打开：${url}`,
      urlBlocked: (url) => `已拦截非安全协议链接：${url}`,
    },
    git: {
      regionAria: "Git 与 Worktree 工作台",
      refreshAria: "刷新 Git 与 Worktree 状态",
      refreshBtn: "刷新",
      detachedHead: "游离 HEAD",
      cleanBadge: "工作区干净",
      dirtySummary: (staged, unstaged, untracked) =>
        `暂存 ${staged} · 修改 ${unstaged} · 未跟踪 ${untracked}`,
      branchSectionTitle: "分支切换与新建",
      branchSelectAria: "切换本地 Git 分支",
      newBranchToggle: "+ 新建分支",
      newBranchPlaceholder: "输入新分支名，例如 feat/liquid-glass",
      newBranchInputAria: "新建分支名称",
      newBranchSubmit: "创建并签出",
      cancelBtn: "取消",
      worktreeSectionTitle: "Worktree 隔离工作区",
      worktreeMainBadge: "主工作区",
      worktreeLinkedBadge: "关联工作区",
      worktreeDetachedBadge: "游离",
      worktreeNewSessionBtn: "在此新建会话",
      worktreeNewSessionAria: (label) => `在 Worktree ${label} 中新建会话`,
      worktreeRemoveBtn: "移除",
      worktreeRemoveAria: (path) => `移除 Worktree ${path}`,
      worktreeAddToggle: "+ 新建 Worktree",
      worktreeBranchPlaceholder: "目标分支名（必填，如 feat/wt-demo）",
      worktreeBranchInputAria: "Worktree 分支名",
      worktreePathPlaceholder: "工作区路径（可选，留空自动生成）",
      worktreePathInputAria: "Worktree 路径",
      worktreeOpenSessionCheck: "创建后立即在此 Worktree 新建会话",
      worktreeCreateSubmit: "创建 Worktree",
      worktreeEmpty: "暂未检测到关联 Worktree。",
      changesSectionTitle: (count) => `工作区改动 (${count})`,
      selectAllBtn: "全选",
      clearSelectionBtn: "取消全选",
      openDiffBtn: "前往 Diff 审阅",
      stagedLabel: "已暂存",
      unstagedLabel: "未暂存",
      untrackedLabel: "未跟踪",
      noChangesTitle: "当前没有未提交的改动",
      noChangesSub: "工作树与最新提交完全一致，随时可切换分支或创建隔离 Worktree。",
      commitPlaceholder: "输入提交说明…（⌘Enter 快速提交）",
      commitInputAria: "Git 提交说明输入框",
      commitSubmitBtn: "暂存并提交",
      commitSelectedHint: (selected, total) => `已选 ${selected}/${total} 个文件`,
      notRepoTitle: "当前目录不是 Git 仓库",
      notRepoSub: (path) =>
        `路径「${path}」下未检测到 .git 目录。请在终端执行 git init 或切换至已受控的代码仓库。`,
      loadingText: "正在读取 Git 与 Worktree 状态…",
    },
    v3: {
      contextBtnLabel: "上下文",
      contextBtnAria: "查看上下文窗口与费用明细",
      contextTitle: "上下文窗口与实时费用",
      contextBucketSystem: "系统提示词",
      contextBucketInstructions: "项目指令",
      contextBucketTools: "工具定义",
      contextBucketMemory: "记忆与批注",
      contextBucketHistory: "对话历史",
      contextBucketAttachments: "附件",
      contextBucketReserved: "输出预留",
      contextInstructionsHeading: "已加载指令源",
      contextCostHeading: "会话 Token 与估算成本 (/cost)",
      contextCompactBtn: "立即压缩",
      contextCompactingBtn: "压缩中…",
      contextSwitchModelLabel: "切换模型",
      contextEpochBadge: (epoch) => `压缩纪元 #${epoch}`,
      btwBtnLabel: "边路",
      btwBtnAria: "打开边路提问抽屉 (/btw)",
      btwTitle: "边路提问 (/btw)",
      btwSubtitle: "结合当前上下文快速解答，不写入主会话账本",
      btwZeroMutationBadge: "0 账本写入",
      btwPlaceholder: "输入边路问题（不污染主会话历史）…",
      btwSendBtn: "发送边路提问",
      btwClearBtn: "清空",
      btwEmptyHint: "在此询问语法、路径或临时方案，不会中断当前轮次或污染对话历史。",
      btwCloseAria: "关闭边路提问抽屉",
      midTurnRunningBadge: "本轮执行中",
      stopTurnBtn: "停止",
      stopTurnAria: "立即停止当前轮次",
      steerTurnBtn: "纠偏",
      steerTurnAria: "向当前执行轮次注入纠偏指令",
      queuePromptBtn: "排队",
      queuePromptAria: "将输入加入后续待执行队列",
      queueDrawerTitle: (count) => `待执行队列 (${count})`,
      queueEditBtn: "编辑",
      queueSaveBtn: "保存",
      queueCancelEditBtn: "取消",
      queuePromoteBtn: "转为纠偏",
      queueRemoveBtn: "移除",
      queueMoveUpAria: "上移排队提示词",
      queueMoveDownAria: "下移排队提示词",
      planBadge: "执行方案待确认",
      planApproveAutoEdit: "批准 (Auto-Edit)",
      planApproveFullAuto: "批准 (Full 自动)",
      planRequestChanges: "要求修改",
      planFeedbackPlaceholder: "输入希望调整的方案细节…",
      planSendFeedback: "提交修改意见",
      planStatusLabels: {
        draft: "草稿",
        awaiting_approval: "待批准",
        approved: "已批准",
        rejected: "已驳回",
        executing: "执行中",
        completed: "已完成",
      },
      todoStripTitle: (done, total) => `实时步骤清单 ${done}/${total}`,
      annotationsHeading: "加权会话批注与固定约束",
      annotationsPlaceholder: "添加高权重约束或批注（如：严禁修改测试断言）…",
      annotationsAddBtn: "添加批注",
      annotationsPinBtn: "置顶",
      annotationsUnpinBtn: "取消置顶",
      annotationsDeleteBtn: "删除",
      annotationsWeightLabel: "权重",
      annotationsEmpty: "暂无会话批注，可在消息操作栏置顶或在此新增。",
      actionPinAnnotation: "固定为批注",
      actionUndoTurn: "撤销本轮 (/undo)",
      attachMediaAria: "添加图片或文件附件",
      attachDropHint: "拖拽图片或文件至输入框可随提示词一并发送",
      removeAttachmentAria: "移除附件",
      mcpAddBtn: "添加外部 MCP",
      mcpServerIdPlaceholder: "服务 ID（例如 sqlite-local）",
      mcpTransportLabel: "传输协议",
      mcpTransportStdio: "Stdio 本地进程",
      mcpTransportHttp: "Streamable HTTP",
      mcpCommandPlaceholder: "命令（如 npx / python3）",
      mcpArgsPlaceholder: "参数（空格分隔，如 -y @modelcontextprotocol/server-sqlite）",
      mcpUrlPlaceholder: "服务 URL（如 http://127.0.0.1:8080/mcp）",
      mcpEnvPlaceholder: "环境变量 KEY=VALUE（可选，逗号分隔）",
      mcpDescPlaceholder: "服务说明（可选）",
      mcpSaveBtn: "保存并挂载",
      mcpCancelBtn: "取消",
      mcpRestartBtn: "重启",
      mcpRemoveBtn: "移除",
      mcpResourcesBadge: (count) => `${count} 资源`,
      mcpPromptsBadge: (count) => `${count} 提示模板`,
      skillsHeading: "可执行技能目录 (SKILL.md)",
      skillsEmpty: "暂无已发现的本地技能。",
      skillsRunBtn: "运行技能",
      skillsRunningBtn: "执行中…",
      tasksHeading: "后台 PTY 任务管理",
      tasksEmpty: "当前无运行中的后台任务。",
      tasksRefreshBtn: "刷新任务",
      tasksKillBtn: "终止",
      tasksRunning: "运行中",
      tasksExited: (code) => `已退出 (${code})`,
      subagentsMessagePlaceholder: "向此子代理发送补充指令…",
      subagentsSendBtn: "发送",
      subagentsKillBtn: "终止",
      toastTurnCancelled: "已停止当前执行轮次",
      toastTurnSteered: "已注入纠偏引导至下一超步",
      toastPromptQueued: "已加入会话待执行队列",
      toastCompacted: (before, after) => `上下文已压缩：${before.toLocaleString()} → ${after.toLocaleString()} tokens`,
      toastModelSwitched: (model) => `会话模型已切换为 ${model}`,
      toastAnnotationSaved: "已保存加权会话批注",
      toastPlanApproved: "已批准方案并切换执行模式",
      toastPlanRejected: "已提交方案修改意见",
      toastTurnRewound: (files) => `已撤销最近一轮改动（恢复 ${files} 个文件）`,
      toastSkillInvoked: (name) => `已激活技能「${name}」`,
      toastMcpSaved: (id) => `外部 MCP「${id}」已保存并挂载`,
      toastMcpRestarted: (id) => `已重启 MCP 服务「${id}」`,
      toastMcpRemoved: (id) => `已移除外部 MCP「${id}」`,
      toastTaskKilled: (id) => `已终止后台任务 ${id}`,
      toastSubAgentMessaged: (id) => `已向子代理 ${id} 发送消息`,
      toastSubAgentKilled: (id) => `已终止子代理 ${id}`,
    },
    minimap: {
      navAria: "会话轮次迷你导航条",
      turnLabel: (turn) => `第 ${turn} 轮`,
      roleUser: "用户提问",
      roleAssistant: "助手回复",
      roleTools: "工具调用",
      charCount: (chars) => `${chars.toLocaleString()} 字`,
      toolCount: (count) => `${count} 次工具`,
      jumpAria: (turn, role) => `跳转到第 ${turn} 轮（${role}）`,
      streamingLabel: "输出中",
    },
    sessionDetail: {
      pillAria: "展开或收起会话详情浮卡",
      popoverAria: "当前会话实时详情",
      title: "会话详情",
      turnsToolsSummary: (turns, tools) =>
        tools > 0 ? `${turns} 轮 · ${tools} 工具` : `${turns} 轮`,
      modelLabel: "模型与推理",
      workspaceLabel: "工作区与分支",
      activityLabel: "轮次与工具",
      usageLabel: "上下文与用量",
      durationLabel: "工具耗时",
      sessionIdLabel: "会话 ID",
      statusRunning: "执行中",
      statusWaiting: "待确认",
      statusIdle: "就绪",
      turnsAndTools: (turns, tools) => `${turns} 轮对话 · ${tools} 次工具调用`,
      estimatedTokens: (tokens) => `约 ${tokens.toLocaleString()} tokens`,
      contextRatio: (pct, used, max) =>
        `${Math.round(pct)}%（${used.toLocaleString()} / ${max.toLocaleString()}）`,
      copySessionId: "复制会话 ID",
      copiedSessionId: "已复制 ID",
      openGitPanel: "打开 Git 面板",
      openBottomTerminal: "打开底部终端",
    },
    filePreview: {
      regionAria: "工作区代码与文档预览",
      emptyTitle: "点击会话中的文件即可预览",
      emptySubtitle: "支持源码语法高亮、行号定位（#L 行号）与 Markdown 实时渲染。",
      loadingText: "正在加载文件内容…",
      errorTitle: "无法读取文件",
      retryBtn: "重新加载",
      copyPathBtn: "复制路径",
      copiedPathBtn: "已复制路径",
      copyContentBtn: "复制内容",
      copiedContentBtn: "已复制",
      closeAria: "关闭文件预览",
      reloadAria: "重新加载文件",
      modePreview: "渲染预览",
      modeSource: "源码",
      linesCount: (count) => `共 ${count.toLocaleString()} 行`,
      targetLineBadge: (line) => `定位 #L${line}`,
      truncatedNotice: "文件较大，当前展示前部预览内容",
      backToWebPreview: "返回 HTML/网页预览",
      tabFilePreview: "文件源码预览",
    },
  },
  "en-US": {
    app: {
      name: "Nexus",
      newThreadTitlePrefix: "New Thread",
    },
    appearance: {
      auto: "Auto",
      dark: "Dark",
      light: "Light",
      autoDesc: "Follow macOS system appearance",
      darkDesc: "Calm low-glare dark workspace",
      lightDesc: "Crisp daylight reading surface",
      switchAria: "Switch appearance mode",
      autoAria: "Use Auto system appearance",
      darkAria: "Use Dark appearance",
      lightAria: "Use Light appearance",
    },
    language: {
      label: "Language",
      zhCN: "简体中文",
      enUS: "English",
      toggleShort: "EN / 中",
      toggleAria: "Switch display language",
    },
    permissions: {
      plan: { short: "Plan", label: "Plan (Read-Only)", desc: "Strictly read-only research; blocks edits and shell commands" },
      ask: { short: "Ask", label: "Ask Before Mutating", desc: "Prompts human confirmation for edits, shell, and RWI" },
      auto_edit: { short: "Auto-Edit", label: "Auto-Edit (2PC CAS)", desc: "Auto-applies 2PC file patches while gating shell and RWI" },
      full_access: { short: "Full", label: "Full Access (Sandboxed)", desc: "Autonomous execution within L2 Seatbelt & anti-tamper baselines" },
    },
    permissionDecisions: {
      allow: "Allow",
      ask: "Ask",
      deny: "Deny",
    },
    sidebar: {
      regionAria: "Projects and threads navigation sidebar",
      newThread: "New Thread",
      newThreadAria: "Create a new thread",
      searchPlaceholder: "Filter projects, sections, threads…",
      searchInputAria: "Filter sidebar projects and threads",
      searchToggleAria: "Focus sidebar search",
      clearSearchAria: "Clear search query",
      projectsHeading: "Projects",
      pinnedSection: "Pinned",
      ungroupedSection: "Threads",
      addSectionBtn: "+ New Section",
      addSectionPlaceholder: "Section name, then press Enter…",
      addSectionConfirm: "Create",
      addProjectBtn: "Register Project",
      threadsTreeAria: "Hierarchical workspace threads",
      emptyTitle: "No threads yet",
      emptySubtitle: "Start a new thread above or type directly in the workspace.",
      noMatches: "No matching projects or threads",
      forkThreadAria: "Fork thread",
      pinThread: "Pin",
      unpinThread: "Unpin",
      renameThread: "Rename",
      renameInputAria: "Thread title",
      renameSaveBtn: "Save",
      renameCancelBtn: "Cancel",
      forkHere: "Fork here",
      forkToTarget: "Fork to project/section…",
      moveToTarget: "Move to…",
      projectRoot: "Project root",
      moveToSection: "Move to section",
      removeFromSection: "Ungroup",
      copyCliRelay: "Copy CLI relay command",
      archiveThread: "Archive thread",
      unarchiveThread: "Unarchive thread",
      deleteThread: "Delete thread",
      confirmDeleteThread: "Confirm delete",
      archivedSection: (count) => `Archived (${count})`,
      restoreThreadAria: "Restore thread",
      moreActionsAria: "Thread actions",
      subagentsBadge: (count) => `${count} subagent${count > 1 ? "s" : ""}`,
      marketplace: "Marketplace",
      marketplaceAria: "Open Extensions Marketplace (Skills / Plugins / MCP)",
      rag: "Knowledge RAG",
      ragAria: "Open Local Hybrid RAG Knowledge Base",
      settings: "Settings",
      settingsAria: "Open Settings and Security",
      connectedLive: "nexusd live",
      connectedLoopback: "Loopback",
      collapseAria: "Collapse sidebar",
      expandAria: "Expand sidebar",
      statusRunning: "Running",
      statusWaiting: "Waiting",
      statusIdle: "Idle",
    },
    topbar: {
      bannerAria: "Workspace top bar",
      untitledThread: "New Thread",
      rwiControlActive: "RWI Control",
      rwiLeaseCount: (count) => `RWI Leases (${count})`,
      rwiEmergencyStop: "Stop",
      rwiEmergencyStopAria: "Emergency stop RWI Computer Use and release all leases",
      pendingApprovalBadge: (count) => `Approval (${count})`,
      pendingApprovalAria: (count) => `Review ${count} pending sensitive approval`,
      toggleInspectorAria: "Toggle right workbench inspector",
      toggleArtifacts: "Artifacts",
      togglePreview: "Preview",
      toggleDiff: "Diff",
      toggleDiffAria: "Toggle Diff & 2PC Rollback inspector",
      toggleTerminal: "Terminal",
      toggleTerminalAria: "Toggle Shared Terminal inspector",
      toggleRwi: "RWI",
      toggleRwiAria: "Toggle RWI Computer Use inspector",
      toggleTrace: "Trace",
      gitCapsuleLabel: "Git",
      gitCapsuleAria: "Open Git & Worktree panel",
      branchSwitchAria: "Inspect current branch and worktrees",
      morePanelsAria: "More workbench panels",
      moreGroupDrawers: "Utilities",
      moreGroupInspector: "Workbench Inspector",
    },
    canvas: {
      regionAria: "Conversation workspace",
      welcomeTitle: "What would you like to build?",
      welcomeSubtitle: "Type @ to attach workspace files, / for skills and commands",
      startersAria: "Suggested starter prompts",
      starters: [
        {
          id: "review",
          label: "Review recent branch changes & edge cases",
          prompt: "Review recent changes in this workspace, flag edge cases, and propose a minimal refactor.",
        },
        {
          id: "cas",
          label: "Plan an atomic 2PC multi-file refactor",
          prompt: "Analyze module boundaries in this repository and outline an atomic multi-file update plan.",
        },
        {
          id: "rwi",
          label: "Inspect native desktop targets via RWI",
          prompt: "Inspect available desktop targets via RWI and report device pairing and lease status.",
          enableRwi: true,
        },
        {
          id: "tests",
          label: "Run test suite and diagnose regressions",
          prompt: "Run the workspace test suite, summarize results, and analyze any failures or warnings.",
        },
      ],
      userLabel: "You",
      assistantLabel: "Nexus",
      reasoningDisclosure: "Reasoning",
      reasoningStreaming: "Reasoning…",
      streamingStatus: "Streaming…",
      copyCode: "Copy",
      copiedCode: "Copied",
      actionCopy: "Copy",
      actionCopied: "Copied",
      actionForkHere: "Fork from here",
      actionSaveArtifact: "Save as Artifact",
      actionPinned: "Pinned",
      actionCliRelay: "CLI Relay",
      toolChainLabel: (count) => `Tool steps (${count})`,
      toolStatusLabels: {
        pending: "Pending",
        running: "Running",
        succeeded: "Done",
        failed: "Failed",
        denied: "Denied",
      },
      toolArgsLabel: "Arguments",
      toolOutputLabel: "Output",
      diffCardTitle: "2PC Staged Diff Batch",
      diffViewInInspector: "View Diff",
      diffRollbackBtn: "Rollback",
      diffRolledBack: "Rolled back",
      questionBadge: "Clarification Needed",
      questionOtherPlaceholder: "Other / custom instructions (optional)…",
      questionSubmitBtn: "Submit Answer",
      questionAnsweredLabel: "Answered",
      composerPlaceholder: "Ask anything… (@ files, / skills, Enter to send)",
      composerAria: "Message composer",
      attachFileAria: "Insert @file reference",
      insertSkillAria: "Insert /skill or command",
      filePopoverTitle: "Workspace Files (@file)",
      skillPopoverTitle: "Skills & Commands (/skill)",
      noFileMatches: "No matching workspace files",
      modelSelectAria: "Select session model",
      permissionModeAria: "Switch session permission mode",
      rwiToggleLabel: "RWI",
      rwiToggleAria: "Toggle RWI Native Computer Use mode",
      rwiReadyTooltip: "RWI native substrate ready and prioritized for desktop control",
      rwiStandbyTooltip: "Enable to route desktop actions through native RWI substrate",
      reasoningEffort: "Reasoning effort",
      serviceTier: "Service tier",
      serviceTierDefault: "Standard",
      serviceTierPriority: "Priority",
      verbosity: "Verbosity",
      outputDisclosure: "Output disclosure",
      disclosureLevels: { compact: "Compact", balanced: "Balanced", verbose: "Verbose" },
      scheduledTasks: "Scheduled tasks",
      promptXRay: "Prompt X-Ray",
      modelPopoverAria: "Model & Workflow Controls",
      modelPopoverModelLabel: "Model",
      modelPopoverGroupModel: "Model & Reasoning",
      modelPopoverGroupWorkflow: "Output & Workflow",
      htmlCardLabel: "HTML Card",
      htmlCardAria: "New HTML Card",
      htmlCardTitleAria: "HTML Card title",
      htmlCardSourceAria: "HTML Card source",
      htmlCardPreviewBtn: "Preview & Render",
      htmlCardDefaultTitle: "HTML Preview",
      rwiSwitchLabel: "RWI Desktop Control",
      close: "Close",
      addScheduledTask: "Add task",
      newScheduledTask: "Hourly task",
      enabled: "Enabled",
      disabled: "Disabled",
      runNow: "Run now",
      delete: "Delete",
      readOnlySummary: (count) => `${count} file reads`,
      sendAria: "Send message",
      openFilePreviewAria: (path, line) =>
        line ? `Preview ${path} at line ${line}` : `Preview file ${path}`,
      openUrlPreviewAria: (url) => `Preview link ${url}`,
      codeLinesCount: (lines) => `${lines} lines`,
      rwiAppBadgeLabel: (app) => `RWI · ${app}`,
    },
    inspector: {
      regionAria: "Right workbench inspector",
      tablistAria: "Right inspector tabs",
      closeAria: "Close right inspector",
      tabGit: "Git & Worktree",
      tabArtifacts: "Artifacts",
      tabPreview: "Preview",
      tabDiff: "Diff & 2PC",
      tabTerminal: "Terminal",
      tabRwi: "RWI",
      tabTrace: "Trace",
      artifactsNewBtn: "+ New Artifact",
      artifactsEmptyTitle: "No session artifacts yet",
      artifactsEmptySub: "Create a Markdown, HTML, Mermaid, Code, Image, or Diff artifact or save any reply.",
      artifactsTitlePlaceholder: "Artifact title (e.g. Architecture Diagram)",
      artifactsContentPlaceholder: "Paste Markdown, HTML, Mermaid, or code content…",
      artifactsCreateConfirm: "Create Artifact",
      artifactsCancel: "Cancel",
      artifactsCopy: "Copy",
      artifactsExport: "Export",
      artifactsPreviewToggle: "Preview",
      artifactsSourceToggle: "Source",
      artifactsOpenInPreview: "Open in Builtin Preview",
      artifactKinds: {
        markdown: "Markdown",
        html: "HTML Live",
        mermaid: "Mermaid",
        code: "Code",
        image: "Image",
        diff: "Diff",
      },
      previewUrlPlaceholder: "Dev server URL, e.g. http://localhost:5173",
      previewUrlAria: "Builtin preview URL bar",
      previewBackAria: "Back",
      previewForwardAria: "Forward",
      previewReloadAria: "Reload preview",
      previewExternalAria: "Open in external browser",
      previewViewportDesktop: "Desktop",
      previewViewportTablet: "Tablet 768",
      previewViewportMobile: "Mobile 390",
      previewGoBtn: "Go",
      previewArtifactBadge: "HTML Artifact Live Sandbox",
      diffEmptyTitle: "No 2PC staged diff batches yet",
      diffEmptySubtitle: "Atomic file edits staged during this session appear here with one-click 2PC rollback.",
      diffRollbackBatchBtn: "2PC Rollback",
      diffRollbackBatchAria: "One-click 2PC rollback for this diff batch",
      diffRolledBackBadge: "Rolled Back",
      diffAccept: "Accept",
      diffReject: "Reject",
      diffPending: "Pending",
      diffAccepted: "Accepted",
      diffRejected: "Rejected",
      terminalTitle: "Shared Terminal",
      terminalRunStatus: "Status",
      terminalClear: "Clear",
      terminalInputAria: "Shared terminal input",
      terminalTabsAria: "Terminal tabs",
      terminalNewTab: "New terminal",
      terminalCloseTab: "Close terminal",
      terminalDockRight: "Dock Right",
      terminalDockBottom: "Dock Bottom",
      terminalCollapseAria: "Collapse terminal",
      bottomTerminalResizeAria: "Resize bottom terminal height",
      rwiHeaderTitle: "RWI Native Computer Use",
      rwiRefresh: "Refresh",
      rwiRefreshAria: "Refresh RWI substrate status",
      rwiStatusBinary: "rwi-mcp sidecar",
      rwiStatusAgent: "RWI Agent.app",
      rwiStatusVersion: "Version",
      rwiStatusTools: "Available tools",
      rwiStatusTamperLock: "L2 Self-Tamper Lock",
      rwiFound: "Found",
      rwiMissing: "Missing",
      rwiRunning: "Running",
      rwiStopped: "Stopped",
      rwiActive: "Active",
      rwiInactive: "Inactive",
      rwiPairedDevices: "Paired targets",
      rwiNoPairedDevices: "No paired RWI devices detected",
      rwiActiveLeases: "Active window leases",
      rwiNoActiveLeases: "No active leases",
      rwiEmergencyStopBtn: "Emergency Stop & Release Leases",
      rwiEmergencyStopAria: "Immediately stop RWI Computer Use and release all window leases",
      rwiPolicyNote: "RWI is the default primary substrate (preferred over osascript / cliclick). L2 self-tamper lock protects Nexus approvals and Keychain.",
      traceGraphHeading: "StateGraph Node Transitions",
      traceGraphEmpty: "No graph node transitions recorded yet.",
      traceSubagentsHeading: "SubAgent Runs",
      traceSubagentsEmpty: "No SubAgent runs recorded yet.",
      traceHealthHeading: "Provider Health, Cooldown & Cost",
      traceHealthRefresh: "Refresh Health",
      traceHealthEmpty: "No provider health data available.",
      traceTotalCost: "Estimated Cost",
      traceColModel: "Model / Role",
      traceColStatus: "Status",
      traceColFailures: "Failures / Cooldown",
      traceColTokens: "Tokens (In/Out)",
      traceHealthy: "Healthy",
      traceCooldown: "Cooldown",
      traceDegraded: "Degraded",
    },
    marketplace: {
      dialogAria: "Extensions Marketplace and MCP Catalog",
      title: "Marketplace",
      subtitle: "Discover and toggle Skills/Plugins (~/.claude, ~/.codex, ~/.agents, .claude-plugin) and MCP servers.",
      searchPlaceholder: "Search skills, plugins, or MCP servers…",
      searchAria: "Search marketplace",
      pluginsHeading: "Skills & Plugins",
      pluginsEmpty: "No matching skills or plugins found.",
      mcpHeading: "Built-In & External MCP Servers",
      enabledBadge: "Enabled",
      disabledBadge: "Disabled",
      enableBtn: "Enable",
      disableBtn: "Disable",
      toolsCount: (count) => `${count} tools`,
      closeAria: "Close Marketplace",
    },
    rag: {
      dialogAria: "Local Hybrid RAG Knowledge Base",
      title: "Knowledge Base RAG",
      subtitle: "Index local folders and run live Hybrid BM25 + Vector + Rerank queries with score breakdowns.",
      statsDocs: "Documents",
      statsChunks: "Chunks",
      statsProvider: "Embeddings",
      statsDims: "Dimensions",
      indexHeading: "Index Local Paths",
      indexPlaceholder: "Comma-separated folder or file paths (e.g. docs, crates/nexus-protocol)",
      indexBtn: "Index Paths",
      indexingBtn: "Indexing…",
      queryHeading: "Hybrid Search Playground",
      queryPlaceholder: "Query the knowledge base to inspect BM25 + Vector + Rerank scores…",
      queryBtn: "Search",
      queryEmpty: "Run a query above to inspect matching chunks and score breakdowns.",
      scoreBadge: "Score",
      bm25Badge: "BM25",
      vectorBadge: "Vector",
      rerankBadge: "Rerank",
      closeAria: "Close Knowledge Base",
    },
    settings: {
      dialogAria: "Settings and Security",
      title: "Settings",
      closeAria: "Close Settings",
      tablistAria: "Settings categories",
      tabAppearance: "Appearance & Fonts",
      tabModels: "Models & Resilience",
      tabPermissions: "Permissions & Security",
      tabHistory: "Config History & Rollback",
      appearancePresetHeading: "Visual Theme Presets",
      appearancePresetSub: "5 curated presets synced to ui.theme_preset.",
      appearanceModeHeading: "Color Mode",
      appearanceModeSub: "Syncs with macOS NSWindow appearance and system dark/light shifts (ui.theme).",
      appearanceLanguageHeading: "Display Language",
      appearanceLanguageSub: "Live bilingual toggle between 简体中文 and English (ui.language).",
      appearanceUiFontHeading: "UI Font Family",
      appearanceMonoFontHeading: "Monospace Font Family",
      appearanceFontSizeHeading: "Reading Font Size (12–20px)",
      appearanceDensityHeading: "Interface Density",
      densityComfortable: "Comfortable",
      densityCompact: "Compact",
      modelsMagpieUrlHeading: "Magpie Gateway Base URL",
      modelsMagpieUrlSub: "Local or private OpenAI-compatible Magpie endpoint (providers.magpie.base_url).",
      modelsSaveUrlBtn: "Save URL",
      modelsRolesHeading: "5-Role Model Pool",
      modelsRolesSub: "Magpie, OpenAI, Anthropic, DeepSeek, and local Ollama/MLX models only.",
      modelsResilienceHeading: "Fallback & Circuit Breaker",
      modelsResilienceSub: "Configure ordered failover chain, exponential retries, and breaker threshold.",
      modelsFallbackLabel: "Fallback Chain (comma-separated)",
      modelsRetriesLabel: "Max Backoff Retries (0–8)",
      modelsBreakerLabel: "Circuit Breaker Threshold (1–10)",
      modelsHealthHeading: "Live Provider Health",
      modelsVaultHeading: "Write-Only API Key Vault",
      modelsVaultSub: "Sealed per-credential with XChaCha20-Poly1305 into vault.nxcfg. Plaintext is never read back.",
      modelsConfigured: "Sealed",
      modelsNotConfigured: "Not set",
      modelsFingerprint: "Fingerprint",
      modelsInputPlaceholder: "Paste API key (cleared immediately on seal)",
      modelsSealBtn: "Seal Key",
      modelsSealingBtn: "Sealing…",
      modelsSecretTooShort: "API key must be at least 6 characters.",
      modelsSealSuccess: (credId) => `Sealed ${credId} into encrypted vault and wiped plaintext.`,
      permissionsDefaultHeading: "Default Permission Mode",
      permissionsDefaultSub: "Initial runtime security posture for new sessions (permissions.default_mode).",
      permissionsRulesHeading: "Granular Tool Permission Rules",
      permissionsRulesSub: "Fine-grained Allow / Ask / Deny rules by tool and argument glob.",
      permissionsToolPlaceholder: "Tool pattern (e.g. pty_exec)",
      permissionsArgPlaceholder: "Argument pattern (optional, e.g. cargo test*)",
      permissionsNotePlaceholder: "Note (optional)",
      permissionsAddRuleBtn: "Add Rule",
      permissionsDeleteRuleAria: "Delete permission rule",
      permissionsEmptyRules: "No custom permission rules yet.",
      securityTouchIdHeading: "Touch ID Hardware Unlock",
      securityTouchIdSub: "Authenticate local human presence before changing L2 security baselines.",
      securityUnlocked: "Unlocked (ephemeral hardware ticket active)",
      securityLocked: "Locked",
      securityUnlockBtn: "Unlock with Touch ID",
      securityDevUnlockBtn: "Dev Loopback Unlock",
      securityPoliciesHeading: "L2 Immutable Security Baselines",
      securityPoliciesSub: "Seatbelt sandbox, anti-self-tamper lock, and offline lock cannot be weakened by AI/MCP.",
      securityLockedHint: "Authenticate with Touch ID above to modify L2 policy switches.",
      securitySchemaHeading: "Explainable Config Schema",
      securitySchemaSub: "Query any config key for risk classification and docs.",
      securitySchemaPlaceholder: "e.g. ui.theme_preset or security.sandbox_enabled",
      securitySchemaExplainBtn: "Explain",
      securityPolicyLabels: {
        seatbelt_strict_enforced: {
          title: "macOS Seatbelt Mandatory Sandbox",
          desc: "Blocks child processes from reading vault.nxcfg, ui.sock, or writing .git.",
        },
        audit_token_lineage_enforced: {
          title: "Kernel Audit Token Lineage",
          desc: "Verifies LOCAL_PEERTOKEN so agent subprocesses cannot spoof human approvals.",
        },
        offline_local_only_lock: {
          title: "Offline Local-Only Lock",
          desc: "Restricts inference strictly to local Ollama or Apple Silicon MLX endpoints.",
        },
        deny_unverified_mcp_exec: {
          title: "Deny Unverified External MCP",
          desc: "Prevents spawning external MCP processes without static permission review.",
        },
        keychain_anti_rollback_guard: {
          title: "Keychain Anti-Rollback Anchor",
          desc: "Detects stale vault substitution or deletion and triggers immediate lockdown.",
        },
      },
      historyHeading: "Config Revision History & Rollback",
      historySub: "Every configuration change is versioned in nexus-vault with instant rollback.",
      historyEmpty: "No config revisions recorded yet.",
      historyRollback: "Rollback",
      historyRollbackAria: (rev) => `Rollback config to revision #${rev}`,
      historyCurrentRev: (rev) => `Current revision #${rev}`,
    },
    approval: {
      dialogAria: (title) => `Human confirmation required: ${title}`,
      badgeGate: "L1 Human Confirmation",
      badgeOrigin: "Verified Human Surface",
      closeAria: "Minimize confirmation dialog",
      beforeLabel: "Before (Current Policy)",
      afterLabel: "After (Proposed Action)",
      beforeFallback: "Current policy baseline remains unchanged",
      titleFileEdit: "Approve file edit",
      titleShellCommand: "Approve shell command",
      titleGeneric: "Approve sensitive action",
      deny: "Deny",
      approveOnce: "Approve Once",
      approveSession: "Approve for Session",
    },
    palette: {
      dialogAria: "Command Palette",
      inputPlaceholder: "Search threads, switch preset, or run a command…",
      inputAria: "Command palette search input",
      empty: "No matching threads or commands",
      groupActions: "Actions",
      groupAppearance: "Appearance & Language",
      groupThreads: "Threads",
      actionNewThread: "New Thread",
      actionOpenSettings: "Open Settings",
      actionOpenMarketplace: "Open Marketplace",
      actionOpenRag: "Open Knowledge Base RAG",
      actionToggleGit: "Open Git & Worktree Panel",
      actionToggleArtifacts: "Open Artifacts Panel",
      actionTogglePreview: "Open Builtin Preview",
      actionToggleDiff: "Open Diff & 2PC Panel",
      actionToggleTerminal: "Open Shared Terminal",
      actionToggleRwi: "Open RWI Inspector",
      actionToggleTrace: "Open Trace & Health Panel",
      actionSwitchLanguage: "Switch language to 简体中文",
      actionThemeAuto: "Appearance: Auto (System)",
      actionThemeDark: "Appearance: Dark",
      actionThemeLight: "Appearance: Light",
    },
    toasts: {
      threadCreated: (title) => `Created thread "${title}"`,
      threadForked: (title) => `Forked thread "${title}"`,
      threadRenamed: (title) => `Renamed thread to "${title}"`,
      threadDeleted: (title) => `Deleted thread "${title}"`,
      threadArchived: (title) => `Archived thread "${title}"`,
      threadRestored: (title) => `Restored thread "${title}"`,
      threadMoved: (target) => `Moved thread to "${target}"`,
      sectionCreated: (name) => `Created section "${name}"`,
      permissionModeUpdated: (modeLabel) => `Permission mode set to ${modeLabel}`,
      questionSubmitted: "Submitted clarification answers",
      artifactSaved: (title) => `Saved artifact "${title}"`,
      diffRolledBack: (count) => `2PC rollback restored ${count} file(s)`,
      cliRelayCopied: "Copied CLI relay command to clipboard",
      rwiStopped: (leases, ops) => `Emergency stop complete (${leases} leases released, ${ops} ops canceled)`,
      configRolledBack: (rev) => `Configuration rolled back to revision #${rev}`,
      configSaved: (key) => `Saved ${key}`,
      modelUpdated: (model) => `Primary model switched to ${model}`,
      touchIdUnlocked: (method) => `Security Center unlocked (${method})`,
      touchIdExpired: "Touch ID session expired; Security Center re-locked.",
      approvalResolved: (decision, rev) => `Approval submitted (${decision}, rev #${rev})`,
      approvalIdempotent: (by, rev) => `Already resolved by ${by} (rev #${rev})`,
      ragIndexed: (docs, chunks) => `Indexed ${docs} documents (${chunks} chunks)`,
      pluginToggled: (id, enabled) => `Extension ${id} ${enabled ? "enabled" : "disabled"}`,
      gitCheckedOut: (branch, created) =>
        created ? `Created and checked out branch "${branch}"` : `Switched to branch "${branch}"`,
      gitWorktreeCreated: (branch) => `Created worktree on branch "${branch}"`,
      gitWorktreeRemoved: (path) => `Removed worktree: ${path}`,
      gitCommitted: (count) =>
        count > 0 ? `Staged & committed ${count} file(s)` : "Staged & committed workspace changes",
      worktreeSessionCreated: (label) => `Started new thread in worktree "${label}"`,
      sessionIdCopied: (id) => `Copied session ID (${id.slice(0, 14)})`,
      urlOpenedInPreview: (url) => `Opened in preview: ${url}`,
      urlBlocked: (url) => `Blocked unsupported URL protocol: ${url}`,
    },
    git: {
      regionAria: "Git & Worktree Panel",
      refreshAria: "Refresh Git & Worktree status",
      refreshBtn: "Refresh",
      detachedHead: "Detached HEAD",
      cleanBadge: "Clean",
      dirtySummary: (staged, unstaged, untracked) =>
        `${staged} staged · ${unstaged} modified · ${untracked} untracked`,
      branchSectionTitle: "Branches",
      branchSelectAria: "Switch local Git branch",
      newBranchToggle: "+ New Branch",
      newBranchPlaceholder: "New branch name, e.g. feat/liquid-glass",
      newBranchInputAria: "New branch name",
      newBranchSubmit: "Create & Checkout",
      cancelBtn: "Cancel",
      worktreeSectionTitle: "Worktree Workspaces",
      worktreeMainBadge: "Main",
      worktreeLinkedBadge: "Linked",
      worktreeDetachedBadge: "Detached",
      worktreeNewSessionBtn: "New Thread Here",
      worktreeNewSessionAria: (label) => `Create new thread in worktree ${label}`,
      worktreeRemoveBtn: "Remove",
      worktreeRemoveAria: (path) => `Remove worktree ${path}`,
      worktreeAddToggle: "+ New Worktree",
      worktreeBranchPlaceholder: "Branch name (required, e.g. feat/wt-demo)",
      worktreeBranchInputAria: "Worktree branch name",
      worktreePathPlaceholder: "Worktree path (optional, auto-derived if empty)",
      worktreePathInputAria: "Worktree path",
      worktreeOpenSessionCheck: "Start a new thread in this worktree right away",
      worktreeCreateSubmit: "Create Worktree",
      worktreeEmpty: "No linked worktrees detected.",
      changesSectionTitle: (count) => `Workspace Changes (${count})`,
      selectAllBtn: "Select All",
      clearSelectionBtn: "Clear",
      openDiffBtn: "Review in Diff",
      stagedLabel: "Staged",
      unstagedLabel: "Unstaged",
      untrackedLabel: "Untracked",
      noChangesTitle: "Working tree clean",
      noChangesSub: "No uncommitted changes. Switch branches or spin up a parallel worktree anytime.",
      commitPlaceholder: "Commit message… (⌘Enter to commit)",
      commitInputAria: "Git commit message input",
      commitSubmitBtn: "Stage & Commit",
      commitSelectedHint: (selected, total) => `${selected}/${total} selected`,
      notRepoTitle: "Not a Git repository",
      notRepoSub: (path) =>
        `No .git directory found at "${path}". Initialize Git in the terminal or switch to a Git project.`,
      loadingText: "Loading Git & Worktree status…",
    },
    v3: {
      contextBtnLabel: "Context",
      contextBtnAria: "Inspect Context Window and Cost",
      contextTitle: "Context Window & Live Cost",
      contextBucketSystem: "System Prompt",
      contextBucketInstructions: "Instructions",
      contextBucketTools: "Tools",
      contextBucketMemory: "Memory & Annotations",
      contextBucketHistory: "History",
      contextBucketAttachments: "Attachments",
      contextBucketReserved: "Reserved",
      contextInstructionsHeading: "Loaded Instruction Sources",
      contextCostHeading: "Session Tokens & Cost (/cost)",
      contextCompactBtn: "Compact Now",
      contextCompactingBtn: "Compacting…",
      contextSwitchModelLabel: "Switch Model",
      contextEpochBadge: (epoch) => `Epoch #${epoch}`,
      btwBtnLabel: "BTW",
      btwBtnAria: "Open Side Question (BTW) Drawer",
      btwTitle: "Side Question (/btw)",
      btwSubtitle: "Ask using live session context with zero ledger mutation",
      btwZeroMutationBadge: "0 Ledger Writes",
      btwPlaceholder: "Ask a side question without polluting main session…",
      btwSendBtn: "Ask BTW",
      btwClearBtn: "Clear",
      btwEmptyHint: "Ask quick side questions without interrupting active turns or mutating main history.",
      btwCloseAria: "Close Side Question Drawer",
      midTurnRunningBadge: "Turn Running",
      stopTurnBtn: "Stop",
      stopTurnAria: "Stop active turn immediately",
      steerTurnBtn: "Steer",
      steerTurnAria: "Inject mid-turn steering guidance",
      queuePromptBtn: "Queue",
      queuePromptAria: "Queue follow-up prompt",
      queueDrawerTitle: (count) => `Queued Prompts (${count})`,
      queueEditBtn: "Edit",
      queueSaveBtn: "Save",
      queueCancelEditBtn: "Cancel",
      queuePromoteBtn: "Promote to Steer",
      queueRemoveBtn: "Remove",
      queueMoveUpAria: "Move queued prompt up",
      queueMoveDownAria: "Move queued prompt down",
      planBadge: "Plan Proposal",
      planApproveAutoEdit: "Approve (AutoEdit)",
      planApproveFullAuto: "Approve (FullAuto)",
      planRequestChanges: "Request Changes",
      planFeedbackPlaceholder: "Describe requested plan changes…",
      planSendFeedback: "Send Feedback",
      planStatusLabels: {
        draft: "Draft",
        awaiting_approval: "Awaiting Approval",
        approved: "Approved",
        rejected: "Rejected",
        executing: "Executing",
        completed: "Completed",
      },
      todoStripTitle: (done, total) => `Live Steps ${done}/${total}`,
      annotationsHeading: "Weighted Annotations & Pinned Rules",
      annotationsPlaceholder: "Add weighted constraint or note (e.g. never weaken tests)…",
      annotationsAddBtn: "Add Note",
      annotationsPinBtn: "Pin",
      annotationsUnpinBtn: "Unpin",
      annotationsDeleteBtn: "Delete",
      annotationsWeightLabel: "Weight",
      annotationsEmpty: "No session annotations yet. Pin a message or add a constraint here.",
      actionPinAnnotation: "Pin as Note",
      actionUndoTurn: "Undo Turn (/undo)",
      attachMediaAria: "Attach image or file",
      attachDropHint: "Drop images or files here to attach",
      removeAttachmentAria: "Remove attachment",
      mcpAddBtn: "Add External MCP",
      mcpServerIdPlaceholder: "server_id (e.g. sqlite-local)",
      mcpTransportLabel: "Transport",
      mcpTransportStdio: "Stdio Process",
      mcpTransportHttp: "Streamable HTTP",
      mcpCommandPlaceholder: "Command (e.g. npx / python3)",
      mcpArgsPlaceholder: "Args (space-separated)",
      mcpUrlPlaceholder: "Server URL (e.g. http://127.0.0.1:8080/mcp)",
      mcpEnvPlaceholder: "Env KEY=VALUE (optional, comma-separated)",
      mcpDescPlaceholder: "Description (optional)",
      mcpSaveBtn: "Save & Mount",
      mcpCancelBtn: "Cancel",
      mcpRestartBtn: "Restart",
      mcpRemoveBtn: "Remove",
      mcpResourcesBadge: (count) => `${count} res`,
      mcpPromptsBadge: (count) => `${count} prompts`,
      skillsHeading: "Executable Skills (SKILL.md)",
      skillsEmpty: "No installed skills discovered.",
      skillsRunBtn: "Run Skill",
      skillsRunningBtn: "Running…",
      tasksHeading: "Background PTY Tasks",
      tasksEmpty: "No background tasks running.",
      tasksRefreshBtn: "Refresh",
      tasksKillBtn: "Kill",
      tasksRunning: "Running",
      tasksExited: (code) => `Exited (${code})`,
      subagentsMessagePlaceholder: "Message this subagent…",
      subagentsSendBtn: "Send",
      subagentsKillBtn: "Kill",
      toastTurnCancelled: "Stopped active turn",
      toastTurnSteered: "Injected steering guidance into active turn",
      toastPromptQueued: "Added prompt to FIFO queue",
      toastCompacted: (before, after) => `Compacted context: ${before.toLocaleString()} → ${after.toLocaleString()} tokens`,
      toastModelSwitched: (model) => `Switched session model to ${model}`,
      toastAnnotationSaved: "Saved weighted session annotation",
      toastPlanApproved: "Plan approved; switching to execution",
      toastPlanRejected: "Submitted plan feedback",
      toastTurnRewound: (files) => `Undid last turn (restored ${files} file(s))`,
      toastSkillInvoked: (name) => `Activated skill "${name}"`,
      toastMcpSaved: (id) => `Saved & mounted external MCP "${id}"`,
      toastMcpRestarted: (id) => `Restarted MCP server "${id}"`,
      toastMcpRemoved: (id) => `Removed external MCP "${id}"`,
      toastTaskKilled: (id) => `Terminated background task ${id}`,
      toastSubAgentMessaged: (id) => `Sent message to subagent ${id}`,
      toastSubAgentKilled: (id) => `Terminated subagent ${id}`,
    },
    minimap: {
      navAria: "Conversation turn minimap",
      turnLabel: (turn) => `Turn ${turn}`,
      roleUser: "Prompt",
      roleAssistant: "Reply",
      roleTools: "Tool Chain",
      charCount: (chars) => `${chars.toLocaleString()} chars`,
      toolCount: (count) => `${count} tools`,
      jumpAria: (turn, role) => `Jump to turn ${turn} (${role})`,
      streamingLabel: "Streaming",
    },
    sessionDetail: {
      pillAria: "Toggle session detail card",
      popoverAria: "Live session details",
      title: "Session Details",
      turnsToolsSummary: (turns, tools) =>
        tools > 0 ? `${turns} turns · ${tools} tools` : `${turns} turns`,
      modelLabel: "Model & Effort",
      workspaceLabel: "Workspace & Branch",
      activityLabel: "Turns & Tools",
      usageLabel: "Usage & Window",
      durationLabel: "Tool Time",
      sessionIdLabel: "Session ID",
      statusRunning: "Running",
      statusWaiting: "Waiting",
      statusIdle: "Ready",
      turnsAndTools: (turns, tools) => `${turns} turns · ${tools} tool calls`,
      estimatedTokens: (tokens) => `~${tokens.toLocaleString()} tokens`,
      contextRatio: (pct, used, max) =>
        `${Math.round(pct)}% (${used.toLocaleString()} / ${max.toLocaleString()})`,
      copySessionId: "Copy Session ID",
      copiedSessionId: "Copied ID",
      openGitPanel: "Open Git Panel",
      openBottomTerminal: "Open Bottom Terminal",
    },
    filePreview: {
      regionAria: "Workspace code and document preview",
      emptyTitle: "Click any file path to preview",
      emptySubtitle: "Supports syntax highlighting, #L line jump, and live Markdown rendering.",
      loadingText: "Loading file content…",
      errorTitle: "Unable to load file",
      retryBtn: "Reload",
      copyPathBtn: "Copy Path",
      copiedPathBtn: "Path Copied",
      copyContentBtn: "Copy Content",
      copiedContentBtn: "Copied",
      closeAria: "Close file preview",
      reloadAria: "Reload file",
      modePreview: "Rendered",
      modeSource: "Source",
      linesCount: (count) => `${count.toLocaleString()} lines`,
      targetLineBadge: (line) => `Line #L${line}`,
      truncatedNotice: "Large file truncated for fast preview",
      backToWebPreview: "Back to HTML / Web Preview",
      tabFilePreview: "Workspace File Preview",
    },
  },
};

export interface ModelOption {
  id: string;
  label: string;
  provider: string;
}

export const MODEL_OPTIONS: ReadonlyArray<ModelOption> = [
  { id: "auto/deepseek-v4-pro", label: "DeepSeek V4 Pro · Magpie", provider: "Magpie" },
  { id: "auto/deepseek-v4.1-flash", label: "DeepSeek V4.1 Flash · Magpie", provider: "Magpie" },
  { id: "group/glm-5.4", label: "GLM-5.4 · Magpie", provider: "Magpie" },
  { id: "group/kimi-k3.1-pro", label: "Kimi K3.1 Pro · Magpie", provider: "Magpie" },
  { id: "codex/gpt-6-luna", label: "GPT-6 Luna · Magpie/OpenAI", provider: "Magpie" },
  { id: "gpt-4.1", label: "GPT-4.1 · OpenAI", provider: "OpenAI" },
  { id: "claude-sonnet-4-5", label: "Claude Sonnet 4.5 · Anthropic", provider: "Anthropic" },
  { id: "deepseek-reasoner", label: "DeepSeek Reasoner · Direct", provider: "DeepSeek" },
  { id: "ollama/qwen3-coder", label: "Qwen3 Coder · Local Ollama", provider: "Ollama" },
  { id: "mlx/qwen2.5-coder-32b", label: "Qwen2.5 Coder · Apple MLX", provider: "MLX" },
];

export interface ModelRoleMeta {
  role: ModelRole;
  configKey: string;
  labelZh: string;
  labelEn: string;
}

export const MODEL_ROLE_SLOTS: ReadonlyArray<ModelRoleMeta> = [
  { role: "session_primary", configKey: "routing.session_primary", labelZh: "主会话默认模型", labelEn: "Session Primary" },
  { role: "subagent_explore", configKey: "routing.subagent_explore", labelZh: "探索子代理", labelEn: "SubAgent Explore" },
  { role: "subagent_implement", configKey: "routing.subagent_implement", labelZh: "实现子代理", labelEn: "SubAgent Implement" },
  { role: "subagent_review", configKey: "routing.subagent_review", labelZh: "独立审查子代理", labelEn: "SubAgent Review" },
  { role: "background_utility", configKey: "routing.background_utility", labelZh: "后台辅助 / 压缩", labelEn: "Background Utility" },
];

export interface VaultCredentialSlot {
  credId: string;
  providerLabel: string;
  envKey: string;
}

export const VAULT_CREDENTIAL_SLOTS: ReadonlyArray<VaultCredentialSlot> = [
  { credId: "magpie.api_key", providerLabel: "Magpie Gateway", envKey: "MAGPIE_API_KEY" },
  { credId: "openai.api_key", providerLabel: "OpenAI", envKey: "OPENAI_API_KEY" },
  { credId: "anthropic.api_key", providerLabel: "Anthropic", envKey: "ANTHROPIC_API_KEY" },
  { credId: "deepseek.api_key", providerLabel: "DeepSeek", envKey: "DEEPSEEK_API_KEY" },
  { credId: "brave.api_key", providerLabel: "Brave Search", envKey: "BRAVE_API_KEY" },
  { credId: "tavily.api_key", providerLabel: "Tavily Search", envKey: "TAVILY_API_KEY" },
];
