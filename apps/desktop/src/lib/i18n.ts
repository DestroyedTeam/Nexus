/**
 * Complete bilingual (`zh-CN` / `en-US`) internationalization catalog for Nexus macOS Desktop.
 * Default locale is `zh-CN`; persists in `localStorage` for zero-flash mount and syncs
 * bidirectionally with `nexusd` `ui.language`.
 */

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
  title: string;
  description: string;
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
  sidebar: {
    regionAria: string;
    newThread: string;
    newThreadAria: string;
    searchButton: string;
    searchButtonAria: string;
    threadsHeading: string;
    threadsTreeAria: string;
    emptyTitle: string;
    emptySubtitle: string;
    forkThreadAria: string;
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
    toggleDiff: string;
    toggleDiffAria: string;
    toggleTerminal: string;
    toggleTerminalAria: string;
    toggleRwi: string;
    toggleRwiAria: string;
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
    composerPlaceholder: string;
    composerAria: string;
    modelSelectAria: string;
    rwiToggleLabel: string;
    rwiToggleAria: string;
    rwiReadyTooltip: string;
    rwiStandbyTooltip: string;
    sendAria: string;
  };
  inspector: {
    regionAria: string;
    tablistAria: string;
    closeAria: string;
    tabDiff: string;
    tabTerminal: string;
    tabRwi: string;
    diffEmptyTitle: string;
    diffEmptySubtitle: string;
    diffAccept: string;
    diffReject: string;
    diffPending: string;
    diffAccepted: string;
    diffRejected: string;
    terminalTitle: string;
    terminalRunStatus: string;
    terminalClear: string;
    terminalInputAria: string;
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
  };
  settings: {
    dialogAria: string;
    title: string;
    closeAria: string;
    tablistAria: string;
    tabGeneral: string;
    tabModels: string;
    tabRwi: string;
    tabSecurity: string;
    tabMcp: string;
    generalAppearanceHeading: string;
    generalAppearanceSub: string;
    generalLanguageHeading: string;
    generalLanguageSub: string;
    generalFontHeading: string;
    generalFontSub: string;
    generalHistoryHeading: string;
    generalHistorySub: string;
    generalHistoryEmpty: string;
    generalRollback: string;
    generalRollbackAria: (rev: number) => string;
    generalCurrentRev: (rev: number) => string;
    modelsPrimaryHeading: string;
    modelsPrimarySub: string;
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
    rwiHeading: string;
    rwiSub: string;
    rwiRoutingCardTitle: string;
    rwiRoutingCardBody: string;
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
    mcpServersHeading: string;
    mcpServersSub: string;
    mcpToolsSuffix: (count: number) => string;
    mcpPluginsHeading: string;
    mcpPluginsSub: string;
    mcpPluginsEmpty: string;
  };
  approval: {
    dialogAria: (title: string) => string;
    badgeGate: string;
    badgeOrigin: string;
    closeAria: string;
    beforeLabel: string;
    afterLabel: string;
    beforeFallback: string;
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
    actionToggleDiff: string;
    actionToggleTerminal: string;
    actionToggleRwi: string;
    actionSwitchLanguage: string;
    actionThemeAuto: string;
    actionThemeDark: string;
    actionThemeLight: string;
  };
  toasts: {
    threadCreated: (title: string) => string;
    threadForked: (title: string) => string;
    rwiStopped: (leases: number, ops: number) => string;
    configRolledBack: (rev: number) => string;
    modelUpdated: (model: string) => string;
    touchIdUnlocked: (method: string) => string;
    touchIdExpired: string;
    approvalResolved: (decision: string, rev: number) => string;
    approvalIdempotent: (by: string, rev: number) => string;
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
      autoDesc: "随 macOS 外观自动切换",
      darkDesc: "低眩光深邃护眼模式",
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
    sidebar: {
      regionAria: "会话与导航侧边栏",
      newThread: "新建会话",
      newThreadAria: "新建对话会话",
      searchButton: "搜索会话与命令…",
      searchButtonAria: "打开命令面板与搜索",
      threadsHeading: "会话列表",
      threadsTreeAria: "当前工作区会话列表",
      emptyTitle: "暂无会话",
      emptySubtitle: "点击上方“新建会话”或在右侧直接提问开始。",
      forkThreadAria: "分叉此会话",
      settings: "设置",
      settingsAria: "打开设置与安全中心",
      connectedLive: "已连接 nexusd",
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
      toggleDiff: "变更",
      toggleDiffAria: "展开或收起代码变更抽屉",
      toggleTerminal: "终端",
      toggleTerminalAria: "展开或收起终端抽屉",
      toggleRwi: "电脑操控",
      toggleRwiAria: "展开或收起 RWI 电脑操控检查器",
    },
    canvas: {
      regionAria: "对话工作区",
      welcomeTitle: "有什么我可以帮你的？",
      welcomeSubtitle: "由统一的 nexusd 引擎与 RWI 原生桌面操控底座驱动，安全、安静且可控。",
      startersAria: "推荐起始任务",
      starters: [
        {
          id: "review",
          title: "代码审阅与重构",
          description: "检查当前分支改动、识别边界缺陷并给出精准补丁建议",
          prompt: "请审阅当前工作区的最近改动，指出潜在边界问题并给出最小化重构建议。",
        },
        {
          id: "cas",
          title: "跨文件原子修改",
          description: "基于 CAS 校验执行多文件协同改动并自动运行静态检查",
          prompt: "请分析当前项目的模块依赖，规划一次多文件原子重构并列出待改动清单。",
        },
        {
          id: "rwi",
          title: "RWI 原生桌面操控巡检",
          description: "检查已配对设备与窗口目标，准备原生键鼠与悬浮反馈流程",
          prompt: "请通过 RWI 检查当前可用的桌面窗口目标，并汇报设备连接与权限状态。",
          enableRwi: true,
        },
        {
          id: "tests",
          title: "运行工作区测试",
          description: "执行单元测试并定位失败用例与性能退化原因",
          prompt: "请运行工作区测试套件，总结通过情况并分析任何警告或失败项。",
        },
      ],
      userLabel: "你",
      assistantLabel: "Nexus",
      reasoningDisclosure: "推理与工具调用",
      reasoningStreaming: "正在思考与调用工具…",
      streamingStatus: "生成中…",
      copyCode: "复制",
      copiedCode: "已复制",
      composerPlaceholder: "输入任务或问题…（Enter 发送，Shift+Enter 换行）",
      composerAria: "对话输入框",
      modelSelectAria: "选择当前会话模型",
      rwiToggleLabel: "RWI 电脑操控",
      rwiToggleAria: "切换 RWI 电脑操控模式",
      rwiReadyTooltip: "RWI 原生底座已就绪，将优先使用 RWI 操控桌面与窗口",
      rwiStandbyTooltip: "启用后将在本轮对话中路由至 RWI 原生桌面操控底座",
      sendAria: "发送消息",
    },
    inspector: {
      regionAria: "右侧检查器抽屉",
      tablistAria: "检查器视图切换",
      closeAria: "关闭右侧抽屉",
      tabDiff: "变更",
      tabTerminal: "终端",
      tabRwi: "电脑操控",
      diffEmptyTitle: "当前会话暂无待审文件变更",
      diffEmptySubtitle: "当代理提出代码补丁或 2PC 暂存变更时，差异视图会在此呈现。",
      diffAccept: "接受",
      diffReject: "拒绝",
      diffPending: "待审",
      diffAccepted: "已接受",
      diffRejected: "已拒绝",
      terminalTitle: "共享终端",
      terminalRunStatus: "检查状态",
      terminalClear: "清空",
      terminalInputAria: "共享终端输入区",
      rwiHeaderTitle: "RWI 原生桌面操控底座",
      rwiRefresh: "刷新状态",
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
    },
    settings: {
      dialogAria: "设置与安全中心",
      title: "设置",
      closeAria: "关闭设置窗口",
      tablistAria: "设置分类导航",
      tabGeneral: "通用与外观",
      tabModels: "模型与凭据",
      tabRwi: "电脑操控",
      tabSecurity: "安全基线",
      tabMcp: "MCP 与插件",
      generalAppearanceHeading: "界面外观",
      generalAppearanceSub: "自动同步至 macOS 原生窗口外观与 nexusd 共享配置（ui.theme）。",
      generalLanguageHeading: "显示语言",
      generalLanguageSub: "实时切换桌面端与 nexusd 共享语言偏好（ui.language）。",
      generalFontHeading: "正文字号",
      generalFontSub: "调整对话内容与代码区域的阅读字号。",
      generalHistoryHeading: "配置版本历史（支持一键回滚）",
      generalHistorySub: "每次安全配置变更均记录在 nexus-vault 中，可随时恢复至历史版本。",
      generalHistoryEmpty: "暂无历史变更记录。",
      generalRollback: "回滚到此版本",
      generalRollbackAria: (rev) => `将配置回滚至版本 #${rev}`,
      generalCurrentRev: (rev) => `当前版本 #${rev}`,
      modelsPrimaryHeading: "主会话默认模型",
      modelsPrimarySub: "同步写入 nexusd 路由配置（routing.session_primary）。",
      modelsVaultHeading: "只写加密凭据保险箱",
      modelsVaultSub: "密钥经 XChaCha20-Poly1305 独立信封封装写入 vault.nxcfg，永不回显明文。",
      modelsConfigured: "已封存",
      modelsNotConfigured: "未配置",
      modelsFingerprint: "指纹",
      modelsInputPlaceholder: "粘贴新密钥（提交后立即清空）",
      modelsSealBtn: "封存密钥",
      modelsSealingBtn: "封存中…",
      modelsSecretTooShort: "密钥长度至少需要 6 个字符。",
      modelsSealSuccess: (credId) => `已将 ${credId} 写入加密凭据库并抹除明文。`,
      rwiHeading: "RWI 原生电脑操控",
      rwiSub: "查看 RWI 侧车状态、跨设备配对目标与默认路由策略。",
      rwiRoutingCardTitle: "默认首选路由策略",
      rwiRoutingCardBody: "涉及窗口发现、屏幕观察、原生点击输入或悬浮窗预览时，优先通过 RWI 底座执行，而非 osascript 或 cliclick。",
      securityTouchIdHeading: "Touch ID 生物识别解锁",
      securityTouchIdSub: "修改 L2 核心安全基线前需验证 macOS 本地硬件身份。",
      securityUnlocked: "已解锁（临时硬件票据有效）",
      securityLocked: "已锁定",
      securityUnlockBtn: "使用 Touch ID 解锁",
      securityDevUnlockBtn: "开发回环临时解锁",
      securityPoliciesHeading: "L2 零信任安全基线",
      securityPoliciesSub: "AI 与外部 MCP 永远无法关闭以下安全底线。",
      securityLockedHint: "请先在上方完成 Touch ID 解锁后再调整策略。",
      securitySchemaHeading: "配置项策略查询",
      securitySchemaSub: "输入配置键名（如 ui.theme、security.sandbox_enabled）查看风险分级与说明。",
      securitySchemaPlaceholder: "例如 ui.theme 或 security.sandbox_enabled",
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
      mcpServersHeading: "内置第一方 MCP 支柱",
      mcpServersSub: "由 nexusd 统一托管的核心工具服务与运行状态。",
      mcpToolsSuffix: (count) => `${count} 个工具`,
      mcpPluginsHeading: "已安装插件与技能",
      mcpPluginsSub: "扫描本地 .claude-plugin 与 SKILL.md 扩展包。",
      mcpPluginsEmpty: "当前未安装外部插件，所有内置第一方 MCP 支柱均已就绪。",
    },
    approval: {
      dialogAria: (title) => `敏感操作人工确认：${title}`,
      badgeGate: "敏感操作人工确认",
      badgeOrigin: "仅限本人桌面确认",
      closeAria: "暂缓关闭确认框",
      beforeLabel: "变更前（当前策略）",
      afterLabel: "变更后（拟执行动作）",
      beforeFallback: "变更前基线保持不变",
      deny: "拒绝",
      approveOnce: "仅批准本次",
      approveSession: "本会话持续允许",
    },
    palette: {
      dialogAria: "快捷命令面板",
      inputPlaceholder: "搜索会话、切换外观或执行命令…",
      inputAria: "命令面板搜索框",
      empty: "未找到匹配的会话或命令",
      groupActions: "快捷操作",
      groupAppearance: "外观与语言",
      groupThreads: "切换会话",
      actionNewThread: "新建会话",
      actionOpenSettings: "打开设置",
      actionToggleDiff: "打开代码变更抽屉",
      actionToggleTerminal: "打开共享终端抽屉",
      actionToggleRwi: "打开 RWI 电脑操控检查器",
      actionSwitchLanguage: "切换语言为 English",
      actionThemeAuto: "外观：跟随系统",
      actionThemeDark: "外观：深色模式",
      actionThemeLight: "外观：浅色模式",
    },
    toasts: {
      threadCreated: (title) => `已新建会话「${title}」`,
      threadForked: (title) => `已分叉会话「${title}」`,
      rwiStopped: (leases, ops) => `已执行紧急停止（释放 ${leases} 个租约，取消 ${ops} 项操作）`,
      configRolledBack: (rev) => `配置已回滚至版本 #${rev}`,
      modelUpdated: (model) => `主会话模型已切换为 ${model}`,
      touchIdUnlocked: (method) => `安全中心已解锁（${method}）`,
      touchIdExpired: "Touch ID 临时解锁已过期，安全中心已重新锁定。",
      approvalResolved: (decision, rev) => `已提交审批决策（${decision}，版本 #${rev}）`,
      approvalIdempotent: (by, rev) => `该审批已由 ${by} 处理（版本 #${rev}）`,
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
      autoDesc: "Match macOS system appearance",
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
    sidebar: {
      regionAria: "Threads and navigation sidebar",
      newThread: "New Thread",
      newThreadAria: "Create a new thread",
      searchButton: "Search threads & commands…",
      searchButtonAria: "Open command palette and search",
      threadsHeading: "Threads",
      threadsTreeAria: "Workspace threads",
      emptyTitle: "No threads yet",
      emptySubtitle: "Start a new thread above or type a message on the right.",
      forkThreadAria: "Fork thread",
      settings: "Settings",
      settingsAria: "Open Settings and Security",
      connectedLive: "Connected to nexusd",
      connectedLoopback: "Loopback",
      collapseAria: "Collapse sidebar",
      expandAria: "Expand sidebar",
      statusRunning: "Running",
      statusWaiting: "Approval needed",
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
      toggleDiff: "Diff",
      toggleDiffAria: "Toggle Diff inspector drawer",
      toggleTerminal: "Terminal",
      toggleTerminalAria: "Toggle Terminal inspector drawer",
      toggleRwi: "RWI",
      toggleRwiAria: "Toggle RWI Computer Use inspector drawer",
    },
    canvas: {
      regionAria: "Conversation workspace",
      welcomeTitle: "What would you like to build?",
      welcomeSubtitle: "Powered by unified nexusd orchestration and native RWI Computer Use.",
      startersAria: "Suggested starter tasks",
      starters: [
        {
          id: "review",
          title: "Review & Refactor Code",
          description: "Inspect recent branch changes, catch edge cases, and suggest clean patches",
          prompt: "Review recent changes in this workspace, flag edge cases, and propose a minimal refactor.",
        },
        {
          id: "cas",
          title: "Atomic Multi-File Edit",
          description: "Coordinate CAS-protected cross-file updates with static verification",
          prompt: "Analyze module boundaries in this repository and outline an atomic multi-file update plan.",
        },
        {
          id: "rwi",
          title: "Inspect Native Desktop via RWI",
          description: "Check paired devices, target windows, and RWI Computer Use readiness",
          prompt: "Inspect available desktop targets via RWI and report device pairing and lease status.",
          enableRwi: true,
        },
        {
          id: "tests",
          title: "Run Workspace Tests",
          description: "Execute the test suite and diagnose any warnings or regressions",
          prompt: "Run the workspace test suite, summarize results, and analyze any failures or warnings.",
        },
      ],
      userLabel: "You",
      assistantLabel: "Nexus",
      reasoningDisclosure: "Reasoning & tool trace",
      reasoningStreaming: "Reasoning and calling tools…",
      streamingStatus: "Streaming…",
      copyCode: "Copy",
      copiedCode: "Copied",
      composerPlaceholder: "Ask anything or describe a task… (Enter to send, Shift+Enter for newline)",
      composerAria: "Message composer",
      modelSelectAria: "Select primary session model",
      rwiToggleLabel: "Computer Use",
      rwiToggleAria: "Toggle RWI Computer Use mode",
      rwiReadyTooltip: "RWI native substrate is ready and prioritized for desktop and window control",
      rwiStandbyTooltip: "Enable to route desktop actions through the native RWI Computer Use substrate",
      sendAria: "Send message",
    },
    inspector: {
      regionAria: "Right inspector drawer",
      tablistAria: "Inspector panel tabs",
      closeAria: "Close inspector drawer",
      tabDiff: "Diff",
      tabTerminal: "Terminal",
      tabRwi: "RWI",
      diffEmptyTitle: "No uncommitted session diffs yet",
      diffEmptySubtitle: "Staged file changes and 2PC patches proposed during this thread will appear here.",
      diffAccept: "Accept",
      diffReject: "Reject",
      diffPending: "Pending",
      diffAccepted: "Accepted",
      diffRejected: "Rejected",
      terminalTitle: "Shared Terminal",
      terminalRunStatus: "Status",
      terminalClear: "Clear",
      terminalInputAria: "Shared terminal input",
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
    },
    settings: {
      dialogAria: "Settings and Security",
      title: "Settings",
      closeAria: "Close Settings",
      tablistAria: "Settings categories",
      tabGeneral: "General & Appearance",
      tabModels: "Models & Credentials",
      tabRwi: "Computer Use · RWI",
      tabSecurity: "Security & Touch ID",
      tabMcp: "MCP & Plugins",
      generalAppearanceHeading: "Appearance",
      generalAppearanceSub: "Syncs with native macOS window appearance and nexusd shared config (ui.theme).",
      generalLanguageHeading: "Display Language",
      generalLanguageSub: "Updates Desktop and shared nexusd language preference live (ui.language).",
      generalFontHeading: "Font Size",
      generalFontSub: "Adjust base reading size across the conversation canvas.",
      generalHistoryHeading: "Config Revision History",
      generalHistorySub: "Every safe configuration change is versioned in nexus-vault with instant rollback.",
      generalHistoryEmpty: "No config revisions recorded yet.",
      generalRollback: "Rollback",
      generalRollbackAria: (rev) => `Rollback config to revision #${rev}`,
      generalCurrentRev: (rev) => `Current revision #${rev}`,
      modelsPrimaryHeading: "Primary Session Model",
      modelsPrimarySub: "Persisted directly to nexusd routing config (routing.session_primary).",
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
      rwiHeading: "Computer Use · RWI",
      rwiSub: "Inspect live RWI sidecar readiness, paired devices, and default routing policy.",
      rwiRoutingCardTitle: "Default Primary Routing Policy",
      rwiRoutingCardBody: "Desktop, window, screenshot, and live-HUD actions route through RWI by default instead of osascript or cliclick.",
      securityTouchIdHeading: "Touch ID Hardware Unlock",
      securityTouchIdSub: "Authenticate local human presence before changing L2 security baselines.",
      securityUnlocked: "Unlocked (ephemeral hardware ticket active)",
      securityLocked: "Locked",
      securityUnlockBtn: "Unlock with Touch ID",
      securityDevUnlockBtn: "Dev Loopback Unlock",
      securityPoliciesHeading: "L2 Zero-Trust Guardrails",
      securityPoliciesSub: "AI agents and external MCP servers can never weaken these baselines.",
      securityLockedHint: "Authenticate with Touch ID above to modify L2 policy switches.",
      securitySchemaHeading: "Explainable Config Schema",
      securitySchemaSub: "Query any config key (e.g. ui.theme, security.sandbox_enabled) for risk tier and docs.",
      securitySchemaPlaceholder: "e.g. ui.theme or security.sandbox_enabled",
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
      mcpServersHeading: "Built-In First-Party MCP Pillars",
      mcpServersSub: "Core tool servers managed directly by nexusd.",
      mcpToolsSuffix: (count) => `${count} tools`,
      mcpPluginsHeading: "Installed Plugins & Skills",
      mcpPluginsSub: "External .claude-plugin and SKILL.md extensions registered with nexusd.",
      mcpPluginsEmpty: "No external plugins installed. All built-in first-party MCP pillars are ready.",
    },
    approval: {
      dialogAria: (title) => `Human confirmation required: ${title}`,
      badgeGate: "L1 Human Confirmation",
      badgeOrigin: "Verified Human Surface",
      closeAria: "Minimize confirmation dialog",
      beforeLabel: "Before (Current Policy)",
      afterLabel: "After (Proposed Action)",
      beforeFallback: "Current policy baseline remains unchanged",
      deny: "Deny",
      approveOnce: "Approve Once",
      approveSession: "Approve for Session",
    },
    palette: {
      dialogAria: "Command Palette",
      inputPlaceholder: "Search threads, switch theme, or run a command…",
      inputAria: "Command palette search input",
      empty: "No matching threads or commands",
      groupActions: "Actions",
      groupAppearance: "Appearance & Language",
      groupThreads: "Threads",
      actionNewThread: "New Thread",
      actionOpenSettings: "Open Settings",
      actionToggleDiff: "Open Diff Inspector",
      actionToggleTerminal: "Open Shared Terminal",
      actionToggleRwi: "Open RWI Inspector",
      actionSwitchLanguage: "Switch language to 简体中文",
      actionThemeAuto: "Appearance: Auto (System)",
      actionThemeDark: "Appearance: Dark",
      actionThemeLight: "Appearance: Light",
    },
    toasts: {
      threadCreated: (title) => `Created thread "${title}"`,
      threadForked: (title) => `Forked thread "${title}"`,
      rwiStopped: (leases, ops) => `Emergency stop complete (${leases} leases released, ${ops} ops canceled)`,
      configRolledBack: (rev) => `Configuration rolled back to revision #${rev}`,
      modelUpdated: (model) => `Primary model switched to ${model}`,
      touchIdUnlocked: (method) => `Security Center unlocked (${method})`,
      touchIdExpired: "Touch ID session expired; Security Center re-locked.",
      approvalResolved: (decision, rev) => `Approval submitted (${decision}, rev #${rev})`,
      approvalIdempotent: (by, rev) => `Already resolved by ${by} (rev #${rev})`,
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
  { id: "codex/gpt-6-luna", label: "GPT-6 Luna · Magpie/OpenAI", provider: "OpenAI" },
  { id: "claude-sonnet-4-5", label: "Claude Sonnet 4.5 · Anthropic", provider: "Anthropic" },
  { id: "ollama/qwen3-coder", label: "Local Ollama", provider: "Local" },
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
];
