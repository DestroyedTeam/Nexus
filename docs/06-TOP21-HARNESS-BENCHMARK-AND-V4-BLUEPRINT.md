# Nexus V4 旗舰蓝图：Top 21 主流 AI Harness 官方手册全景调研、差距诊断与三维测试体系

> **调研基准**：Nexus `main @ f3ff759`（V3 全量 227/227 通过，`GT-01..GT-08` `100/100`）  
> **调研方法**：研读 Top 21 主流 AI Harness 官方使用手册、架构文档、API 参数规范与运维安全实践，而非仅凭零散印象；逐项对照 Nexus 当前代码库实证（`crates/`、`apps/desktop/`、`benchmarks/`）。  
> **配套交互式可视化看板**：[v4-top21-harness-dashboard.html](file:///Users/vincentadamnemessis/.t3/projects/nexus/docs/v4-top21-harness-dashboard.html)

---

## 一、Top 21 主流 AI Harness 官方手册“集百家之长、弃百家之糟粕”总表

### A 组：CLI 与终端原生 Harness（6 家）

| # | Harness | 官方手册核心王牌（必学之长） | 典型短板（必弃糟粕） | Nexus V3 现状 | V4 吸收方案 |
|---|---|---|---|---|---|
| 1 | **Claude Code** | 终端极简流、`Ctrl+O` 渐进折叠/展开转录、输出风格 (`outputStyle`)、Prompt Caching 自动断点、Fast Mode (`speed:"fast"`)、`/loop` 定时任务、双回滚 Checkpoints、细粒度 `sandbox.filesystem.allowWrite`、`Skills over MCP` | 闭源绑定单一厂商；Node.js 内存偶发膨胀；无内置原生 GUI 桌面控制台 | 🟡 缺 `Ctrl+O` 折叠披露、缺真缓存断点、缺 `/schedule`、缺任意点双回滚 | **全部吸收**：真 `cache_control` 断点 + 3 级输出披露 + 调度台 + 任意节点双回滚 |
| 2 | **OpenAI Codex (CLI + App)** | 原生 Responses API 参数矩阵（`reasoning.effort` + `service_tier:"priority"` + `text.verbosity`）、统一补丁 `apply_patch`、隔离 Worktree 线程、OS 沙箱 (`:read-only`/`:workspace`) | 执行失控命令时缺少进程树 RSS 线性监控（曾导致 32GB Mac 飙至 160GB+ OOM 死机） | 🔴 无 `service_tier`/`verbosity`；无 `apply_patch`；无会话级 Worktree；无进程树防 OOM | **全部吸收 + 超越**：动态模型能力注册表 + `apply_patch` + 会话 Worktree + **进程树 OOM 熔断看门狗** |
| 3 | **OpenCode** | MIT 开源多模型无锁定、共享后台服务架构、透明上下文与费用、LSP 实时诊断闭环、自定义 Agent/Command、动态模型目录 (`models.dev`) | 缺少原生 macOS 桌面级 RWI 操控与写后 2PC 原子回滚 | 🟡 有后台守护与 7 桶上下文，但缺真 LSP 诊断与自定义 `.nexus/commands/*.md` | 接入真 `rust-analyzer`/`tsserver`/`pyright`/`gopls` LSP 池 + 动态模型目录 |
| 4 | **Gemini CLI** | 1M 超长上下文原生优化、轻量工具链、Google Search Grounding、Checkpointing、免费/低延迟迭代、`.gemini/` 规则扩展 | 企业级策略审计与多端双通桌面壳较薄 | 🟢 已有 4 层记忆与双端架构，需补 PDF/音视频富文档 `Document` part | 扩展 `CanonicalContentPart::Document` 与 PDF/`.ipynb` 原生读取 |
| 5 | **Aider** | 极致轻量的 Git 原子自动提交与 `/undo`、Repo Map（Tree-sitter AST 依赖图压缩全仓上下文）、`--verbose` 精细日志控制 | 纯 CLI 无多 Agent 编排、无 MCP 生态与可视化桌面工作台 | 🔴 非 Rust 语言无 Tree-sitter AST，缺 Repo Map 压缩与细粒度 Git 提交工具 | 引入 Tree-sitter Repo Map + 完整 `git_diff`/`stage`/`commit`/PR 闭环 |
| 6 | **Pi (`pi-coding-agent`) & `omp`** | 极小原语哲学（低提示词通胀）、主屏内联无边框 TUI、RPC/SDK 多模式、`omp` 动态路由 + LSP + 会话记忆 | 原生默认接近 YOLO 权限，缺少内置 Zero-Trust Vault 与 OS 沙箱 | 🟢 Nexus CLI 已吸收其主屏内联 TUI 精髓，补齐流式 RPC/SDK | 补齐流式 ACP + 控制面 MCP Server + 轻量化提示词透视 |

### B 组：AI-First IDE 与桌面管制塔（7 家）

| # | Harness | 官方手册核心王牌（必学之长） | 典型短板（必弃糟粕） | Nexus V3 现状 | V4 吸收方案 |
|---|---|---|---|---|---|
| 7 | **Google Antigravity (2.0 + CLI + SDK)** | **Execute Model + Observer/Monitor 监督架构**、Planning vs Fast 双模式、结构化 Artifacts（Plan/Walkthrough/Review Policy 行内评论）、Browser Agent 视觉闭环、Scheduled Tasks、全局/项目双层权限覆盖（文件/网络/浏览器白名单）、HTML 辅助面板、Python SDK | Electron 内存偏重；闭源；依赖官方生态 | 🟡 有 Plan/Artifacts/RWI，但**缺 Observer 监督模型、缺调度台、缺内置浏览器、缺项目级网络/文件覆盖、缺 Python/TS SDK** | **核心吸收**：双模 Observer + 进程树资源看门狗 + 调度台 + 内置 CDP 浏览器 + 项目级权限覆盖 |
| 8 | **T3 Code** | **多 Harness 编排中枢**（原生模型选项 schema、`serviceTier`、结构化 `outputSchema`）、**`html_preview` + `html_render` 富报告内联渲染**、Worktree Handoff、PR Review Guide & Watch、Issue Tracker、Linked Environments（跨机互联）、`request_secret` 隐私卡片、主题自定制、控制面工具生态 | 本身是聚合编排层，不替代底层专属 Rust 内核与 RWI 原生操控 | 🔴 缺 `html_preview`/`html_render`、缺控制面 MCP 让 T3 Code 原生编排 Nexus、缺模型能力 schema 透出 | **双向融合**：把 Nexus 打造为 T3 Code 一等原生引擎（控制面 MCP + 流式 ACP）+ 内置 `html_preview`/`html_render` |
| 9 | **Cursor** | Composer 多文件并行流式编辑 + 逐块 Accept/Reject、Shadow Workspace 后台静默编译验错、Background/Cloud Agents、Bugbot PR 审阅、Notepads + `@folder`/`@symbol`/`@git`/`@web`、Max Mode | 强绑定 VS Code Fork、内存与扩展宿主偶发泄漏 OOM | 🔴 Desktop 逐块 Accept/Reject 仅改 React state 未落盘；`@` 仅支持 `@file`；缺 Shadow 编译验证 | 逐块 Diff 真落盘 + 扩展 `@folder`/`@symbol`/`@git-diff`/`@mcp-resource` + 左右分栏 Split Diff |
| 10 | **Windsurf** | **Cascade 预测式多步流**、自动 Memories 跨会话沉淀、Workflows（可复用的多步轨迹）、Turbo Mode、App Preview 点击选中 DOM 注入对话 | 同样绑定 IDE 壳，黑盒记忆缺少用户可编辑审计 | 🟡 有 4 层记忆引擎但无自动蒸馏与管理 UI；无 Workflows 轨迹复用 | 新增自动记忆蒸馏 + 4 层记忆管理 UI + `.nexus/workflows/*.md` 轨迹复用 |
| 11 | **AWS Kiro** | **Spec-Driven Development (`requirements.md` → `design.md` → `tasks.md`)**、Agent Hooks（文件保存/创建触发）、Steering 文件、Enterprise Profiles（按角色锁定工具与权限边界） | 偏重企业流程，轻量问答略重 | 🟡 有 Plan Mode 与 `PreToolUse` Hooks，缺三段式 Spec 工作流与文件事件 Hook、缺 Profiles | 引入可选 Spec 三件套模式 + FSEvents 文件 Hook + 权限/模型 Profiles |
| 12 | **Trae SOLO** | SOLO 全自主端到端模式、可视化规划地图、多子代理（Builder/Coder/Docs）并发协作、自定义 Agent 角色、跨端任务接力 | 权限模型粒度偏硬，社区反馈定制能力不足 | 🟡 有 `CleanRoomSubAgent`，缺自定义 `.nexus/agents/*.md` 角色模板与跨端续接 | 支持 `.nexus/agents/*.md` 自定义角色 + 跨设备续接接口 |
| 13 | **Zed Agent Panel** | **原生 Rust 极速性能**、**ACP (Agent Client Protocol) 开放标准**、Profiles、Context Server、实时 Token 燃烧表、内联代码辅助 | 专注编辑器内交互，缺独立桌面 RPA / 调度台 / 市场安装器 | 🟡 同样纯 Rust 高性能，但 `nexus acp` 标着 `streaming: false` | 将 `nexus acp` 升级为 100% 流式 ACP 规范服务器，支持 Zed/JetBrains/T3 Code 直连 |

### C 组：开源强引擎、编排器与云端 Agent（8 家）

| # | Harness | 官方手册核心王牌（必学之长） | 典型短板（必弃糟粕） | Nexus V3 现状 | V4 吸收方案 |
|---|---|---|---|---|---|
| 14 | **Cline** | **Plan / Act 双模型分离**（规划用强推理模型，执行用高性价比快模型）、细粒度 Auto-Approve 矩阵、Shadow Git Checkpoints（任意一步可视化对比/恢复）、Browser Use 截图回环、Memory Bank | VS Code 插件受限宿主，多任务并发调度弱 | 🟡 已有角色路由但缺 Plan/Act 独立选模 UI、缺任意步 Checkpoint Diff 对比器 | 增加 Plan/Act 独立模型绑定 + 任意历史步 Checkpoint 双回滚对比器 |
| 15 | **Roo Code** | **Boomerang Tasks（回旋镖编排）**（父任务拆给隔离上下文的专职子模式，仅带回摘要避免主上下文污染）、Custom Modes（每模式独立工具白名单、文件正则与专属图标）、内置代码库语义索引 | 配置项繁多，新手上手门槛高 | 🟡 有 `CleanRoomSubAgent`，缺用户可视化 Custom Modes 与**自定义工具/角色图标** | 补齐 Custom Modes + **工具/MCP/角色自定义图标注册表** |
| 16 | **Sourcegraph Amp** | **Oracle 顾问模型**（执行模型遇难题自动请教更强的推理模型审阅/破局）、Smart vs Rush 双档位、Thread 分享链接、Toolbox 可执行脚本工具、简洁无冗余输出 | 闭源 SaaS，模型绑定且无本地离线模式 | 🟡 有异构 Review SubAgent，缺按需自动触发的 Oracle 顾问工具 | 内置 `consult_oracle` 强推理顾问原语 + 智能/极速双档 |
| 17 | **Block Goose** | **Rust 编写 + 100% MCP-Native**、**Lead / Worker 双模型自动切换**（前几轮高智商 Lead 建构，后续低成本 Worker 批量落地，遇错切回 Lead）、YAML **Recipes / Subrecipes** 声明式工作流 | 缺少内置高密度桌面 IDE 级 Diff/预览与 OS 级 RWI | 🟡 已有 `RoleModelRouter`，缺声明式 Recipes 与动态 Lead/Worker 切换策略 | 支持声明式 `.nexus/recipes/*.yaml` + Lead/Worker 自动降本切换 |
| 18 | **Warp / Oz** | **Blocks 终端块化交互**（每次命令输入输出结构化可折叠/引用/分享）、Warp Drive 团队共享 Workflows/Notebooks、Active AI 实时纠错、多 Agent 分发 | 闭源商业终端，强耦合账号体系 | 🟢 CLI 已具备 OSC 133 语义块，Desktop 终端仍写死单 `writePtyStdin(1)` | 升级 Desktop 多标签块化 PTY 终端 + 按会话/Worktree 独立绑定 |
| 19 | **OpenHands / Devin** | **StuckDetector（死循环/空转/独白/上下文错误 5 类卡死检测）**、**SecurityAnalyzer（每步动作风险打分与拦截）**、Microagents、沙箱事件流回放 | 依赖 Docker/云端重容器，本地冷启与内存开销大 | 🟡 仅有 3 次相同错误熔断器，缺 5 类 StuckDetector 与运行期风险评分 | 升级 5 类 `StuckDetector` + 事件流安全分析器，同时保持原生 11 MiB 轻量化 |
| 20 | **GitHub Copilot Coding Agent** | **Mission Control 任务控制中心**、PR 原生异步托管（从 Issue → 代码 → CI 修复 → PR 回复闭环）、Spaces 知识空间、组织级治理策略 | 深度绑定 GitHub 云端与生态，本地自由度低 | 🔴 `LiveGitPrMcpAdapter` 的 PR 检查/回复仍是离线假桩 | 实装 `GitHubRestPrClient` + PR 创建/CI Watch/评论回复闭环 |
| 21 | **Continue.dev** | **Hub 可组合声明式块 (`config.yaml`)**（模型、规则、MCP、提示词、上下文提供器像乐高一样跨项目/团队复用）、丰富 `@` Context Providers、Headless CI Agent | 本地自主多步执行深度不如原生 Agent Harness | 🟡 规则与配置已可解释回滚，缺可分享/可导入的组合配置块与丰富 `@` | 支持可导出/导入的 Profile Bundle + 完整 `@` 上下文提供器 |

---

## 二、用户重点关切的 5 大深层架构设计（从源码空白到工程定型）

### 1. Antigravity 双模观察者架构 × Nexus 进程树级防 OOM 熔断看门狗
> **痛点背景**：ChatGPT/Codex/Claude 等 Harness 执行一个内存失控命令时，32GB Mac 被吃光内存并飙至 160–170GB Swap 直接导致 **macOS 整机硬死机**；命令运行期间内存明明线性增长，却**没有任何观察者或守护层介入**。当前 Nexus `nexus-pty-shim` 也**仅有 1 MiB 文本输出缓冲上限，完全没有进程树内存/FD/进程数限制**。

**Nexus V4 双层防失控体系（确定性内核看门狗 + 轻量异步观察者模型）**：
1. **第一层（确定性 OS 进程树看门狗 — `nexus-pty-shim` 250ms 采样，0ms 模型延迟）**：
   - 每个 `pty_exec` / External MCP / Verification Command 强制以独立进程组 `setsid` / `setpgid` 启动，并施加硬 `rlimit`（`RLIMIT_NOFILE` 防句柄耗尽、`RLIMIT_NPROC` 防 Fork 炸弹）。
   - 每 **250ms** 通过 macOS `libproc`（`proc_listallpids` + `proc_pid_rusage` / `ri_phys_footprint` + Swap/Compressed footprint）聚合**整棵子进程树**的总物理内存、增速斜率 $\Delta \text{RSS}/\Delta t$、打开 FD 数与子进程数：
     - **60% 阈值（软预警）**：发射 `ResourcePressureWarning` 事件，实时喂给 UI 警示条与 Observer；
     - **80% 或线性增速预计 10 秒内撞墙（自动暂停）**：对整棵进程组发 `SIGSTOP`，挂起失控进程，弹出 L1 人工接管或触发 Observer 决策；
     - **95% 硬红线（默认不超过宿主机物理内存 40%，如 32GB Mac 上默认 10GB 硬顶，可按项目配置）**：直接 `SIGKILL(-pgid)` 瞬间回收整棵进程树与全部子孙进程，向 LLM 返回结构化 `ERR_PROCESS_OOM_GUARD_KILLED` 诊断（含峰值 RSS、增长曲线、罪魁祸首子进程 PID/argv），**绝对防止 macOS 整机死机**！
2. **第二层（轻量异步 Observer 监督模型 — 对标 Antigravity Observer + OpenHands StuckDetector + Amp Oracle）**：
   - **触发时机（事件驱动，而非每 token 浪费钱）**：
     1. 确定性看门狗触发 `ResourcePressureWarning` 或命令挂起超时；
     2. 5 类 **StuckDetector** 命中（重复调用、交替死循环、空转独白、持续报错、长时间无文件/测试进展）；
     3. 动作偏离当前批准的 `SessionPlan` 范围或触发高危权限边界；
     4. 定时巡检点（长任务每 N 步或每 M 分钟，使用极速低成本模型如 `auto/deepseek-v4.1-flash` 审计轨迹）。
   - **介入动作**：`Continue`（放行）、`InjectSteer`（向执行模型注入纠偏指令）、`EscalateOracle`（切高阶强推理模型破局）、`PauseForHuman`（暂停交人审批）或 `AbortTurn`（熔断并回滚脏改动）。

### 2. 模型级动态能力与个性化参数注册表（Model Capability & Options Schema）
不同模型支持的调节旋钮完全不同，Nexus V4 不再硬编码单一 `model_id` 下拉框，而是建立 **`ModelOptionSchema` 能力注册表**（类似 T3 Code `orchestrator_capabilities`），按所选模型动态渲染专属控制项并真实透传到底层 Wire Payload：
- **推理强度 (`reasoning_effort`)**：`none | minimal | low | medium | high | xhigh | max`（OpenAI Responses `reasoning.effort` / DeepSeek / GLM / Kimi）；
- **输出速度 / 服务等级 (`service_tier` / `fast_mode`)**：`default | priority`（如 ChatGPT 订阅池同时可配 `reasoningEffort` + `serviceTier: "priority"` 1.5× 加速；Claude 支持 `speed: "fast"`）；
- **输出详略度 (`verbosity`)**：`low | medium | high`（OpenAI Responses `text.verbosity` + 系统提示词精简模式）；
- **思考预算 (`thinking_budget_tokens`) & 温度 (`temperature`) & 上下文档位 (`200k` / `1M`)**；
- **多模态能力标签**：`vision`、`pdf_document`、`audio`、`prompt_caching`、`structured_output`，前端自动启用/禁用对应按钮与缓存断点。

### 3. 输出内容显隐控制（Progressive Disclosure）与工具/MCP 自定义图标体系
- **3 级输出披露模式（对标 T3 Code + Claude Code `Ctrl+O`）**：
  1. **精简模式（Compact）**：自动折叠连续只读工具调用簇（例如 `已读取 4 个文件 · 检索 2 次` 一行胶囊），隐藏原始 JSON 参数与长输出，思考链仅显示耗时摘要；
  2. **标准模式（Balanced，默认）**：关键写操作/Diff/命令内联展示预览，长日志自动折行截取，思考链可点击折叠展开；
  3. **全量透视模式（Verbose / `Ctrl+O` 一键切换）**：完整流式展示思考过程、原始工具入参/出参、LSP 诊断、系统提示词注入段与 Hook 回执。
- **语义工具图标与用户自定义图标注册表 (`ToolIconRegistry`)**：
  - 内置工具按语义分组配色（读写文件、检索、终端、Git、RWI 操控、网页/浏览器、记忆、规划、MCP、HTML 汇报）；
  - 用户为外部 MCP Server、Skill、Custom Agent、Project/Section 注册时支持自定义 **Lucide 图标名 / Emoji / 本地 PNG·SVG 图标**，在对话工具卡片、侧边栏和扩展市场中全链路统一呈现。

### 4. Nexus 控制面 MCP Server + 公开生态搜索引擎 + 调度台 + `html_render` 富预览
- **`nexus mcp-server` (Stdio + Streamable HTTP) + 流式 `nexus acp`**：对外暴露配置/主题/语言/权限、Skills/MCP 市场、Projects/Sections、带 Model+Options+Skills+Worktree 的 Session 全生命周期编排；修复 [server.rs](file:///Users/vincentadamnemessis/.t3/projects/nexus/crates/nexusd/src/server.rs#L559-L563) 单 Socket 多会话订阅互斥问题。
- **公开 Skill & MCP 搜索引擎**：聚合 `registry.modelcontextprotocol.io/v0.1/servers` + Smithery + GitHub/`skills.sh` + SQLite 缓存 + `SupplyChainAuditReport` 安全门禁 + 真安装/更新/卸载（同步修复 [ecosystem.rs](file:///Users/vincentadamnemessis/.t3/projects/nexus/crates/nexusd/src/ecosystem.rs#L1527-L1531) `package_id` 序列化 Bug）。
- **Scheduled Tasks 调度台 + 实时中途打标 + Prompt X-Ray**：解除 [ConversationCanvas.tsx](file:///Users/vincentadamnemessis/.t3/projects/nexus/apps/desktop/src/components/ConversationCanvas.tsx#L1223-L1301) `{!msg.streaming}` 对打标的限制；[v3_context.rs](file:///Users/vincentadamnemessis/.t3/projects/nexus/crates/nexusd/src/kernel/v3_context.rs#L790-L828) 保留并透出各层真实拼接文本。
- **`html_preview` / `html_render` + 截图画廊 + 富文件预览**：复用 `validate_self_contained_html_card` 在对话流内直接渲染交互式 HTML 总结汇报、RPA 截图画廊与文件/Split Diff 预览，并在 `open_preview` 发射实时前端事件。

---

## 三、为什么现有测试远远不够？V4 三维全景测试体系（36 项硬指标）

当前 `227` 项自动化测试 + `GT-01..GT-08` 虽然严谨，但**本质仍偏向“单测 + 脚本 Mock + 低负载确定性探针”**，存在 3 个重大盲区：
1. **无高并发 / 泄露 / 失控命令防 OOM 压测**；
2. **无真实活模型（Magpie DeepSeek/GLM/Kimi/ChatGPT）驱动工具、RPA、Skills、MCP、30 轮长上下文压缩与 4 层记忆的端到端实战测试**；
3. **无与本机已装真实竞品（`claude`、`codex`、`opencode`）的同题同仓横向性能与成功率对照**。

### 维度 1：V4 功能深度红灯验收矩阵（`T13..T24` — 12 组）
- `T13`：控制面 `nexus mcp-server` + 流式 `nexus acp`（外部编排器建项目/分组/带模型与 Skill 的会话、改配置/主题/权限、L2 零密钥外泄）
- `T14`：公开 MCP Registry / Skill 搜索引擎 + `SupplyChainAuditReport` 拦截恶意包 + 真安装/热挂载/卸载
- `T15`：Scheduled Tasks 调度台（Cron/一次性/文件触发持久化、独立 fresh session 执行、暂停/试跑/清理）
- `T16`：流式中途实时打标（streaming 期间加权标注生效）+ Prompt X-Ray（逐层还原系统提示词注入原文）
- `T17`：`html_preview`（无头自检控制台+高度）+ `html_render`（对话内联交互式 HTML 报告 + 禁止外泄脚本）+ 截图画廊 + 文件预览
- `T18`：模型级动态 `ModelOptionSchema`（`reasoning_effort` + `service_tier:"priority"` + `text.verbosity` + `thinking_budget_tokens` 真 Wire Payload 透传）
- `T19`：输出披露 3 档切换（Compact 连续只读折叠 / Balanced / Verbose `Ctrl+O`）+ 自定义工具/MCP 图标渲染
- `T20`：双模 Observer + 5 类 `StuckDetector` 介入纠偏（检测重复死循环 / 越权漂移 / 长时卡顿并自动 Steer 或 Pause）
- `T21`：Prompt Caching 真线缆断点（Anthropic `cache_control: ephemeral` + OpenAI `prompt_cache_key` 实发验证）
- `T22`：真 LSP 诊断闭环（`rust-analyzer` / `tsserver` 真实编译错误回流）+ `apply_patch` 统一补丁 + PDF/`.ipynb` 读取
- `T23`：会话级独立 Git Worktree 隔离 + 真实 Git/PR 工具 + Desktop 逐块 Diff 真落盘 + 任意节点双回滚 + `Cmd+V` 贴图
- `T24`：4 层记忆自动蒸馏 + 记忆管理 CRUD UI/CLI + 本机 `nms` 实时联动 + Ollama/MLX 自动探测 + Token/USD 预算硬闸 + macOS 后台通知

### 维度 2：性能、高并发、资源泄露与防 OOM 压测矩阵（`P1..P6` — 6 组）
- **`P1` 进程树线性内存暴涨防 OOM 实测**：启动真实子进程以 50MB/100ms 线性疯狂吃内存（含多级子进程），校验 Nexus 250ms 进程树看门狗在触达设定红线前先发预警、再 `SIGSTOP`/`SIGKILL -pgid` 彻底清零整棵进程树，宿主机 0 抖动、0 孤儿！
- **`P2` 千级高并发工具与写锁争用压测**：同时发起 1,000+ 并发只读工具（`fs_read`/`glob`/`grep`）与 100 并发跨文件写请求（`fs_edit_cas`/`fs_write`），验证死锁 = 0、Panic = 0、数据损坏 = 0、P99 延迟有界。
- **`P3` 文件描述符（FD）零泄露长压测试**：连续执行 500 轮工具调用 + 50 轮外部 MCP 重启 + 50 轮 PTY 启停，校验 `nexusd` 打开 FD 数在收尾后回落至基线 ±2 以内。
- **`P4` Fork 炸弹与孤儿进程清零压测**：测试恶意递归子 shell / `nohup` 脱离进程，`RLIMIT_NPROC` + `killpg` 保证 100% 拦截与零残留进程。
- **`P5` Daemon 长稳内存泄露浸泡测试**：连续跑 1,000 轮对话与 50,000 条 9-byte 二进制流帧，校验 `nexusd` RSS 呈平稳水平线（无持续线性上涨）。
- **`P6` 多端高吞吐背压测试**：同时挂载 8 个 CLI + Desktop 客户端并发订阅多会话流，验证 `ControlRpc > SemanticEvent > TokenDelta > PtyStream` 优先级不饥饿、WAL 提交延迟稳定。

### 维度 3：实机真模型 × RPA × GUI × 跨竞品对照竞技场（`H1..H6` — 6 组）
- **`H1` 多文件真实工程对照**：**Nexus vs `claude` vs `codex` vs `opencode`** 同题同仓隔离 Worktree 实测（一次通过率、耗时、轮次、Cache 命中率、Token/费用、LSP 自愈）；
- **`H2` 真模型 + RPA (RWI) 端到端实机操控**：真模型驱动 RWI 完成真实 macOS 沙箱 App 发现→点击→输入→视觉校验→异常恢复→L2 反自篡改急停；
- **`H3` 真模型 + 公共 Skills & MCP 2025 实战**：运行态搜索安装真实 MCP/Skill → 触发 Hook → 读 Resource/Prompt → 动态热刷 `tools/list_changed`；
- **`H4` 30 轮长上下文滑动 + 4 层记忆 + 自动压缩保留率实测**：验证第 30 轮对第 1 轮红线与中途加权标记的召回率；
- **`H5` Desktop + CLI 真 GUI 全旅程交互测试**：真实点击建项目→中途 Stop/Steer/Queue→`/btw`→流式打标→市场搜装→调度台→HTML 汇报/截图预览→双端同步；
- **`H6` 第三方编排器控制面 MCP / 流式 ACP 驱动实测**：模拟 T3 Code Orchestrator 全链路调用 `nexus mcp-server` / `nexus acp`。
