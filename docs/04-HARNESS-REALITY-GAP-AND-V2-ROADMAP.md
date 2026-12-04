# Nexus AI Harness 真实差距深度审计与 V2 演进蓝图（对标 T3 Code / Pi / OMP / Claude Code / 企业级 LangGraph & RAG）

> **基线提交**：`main @ 829c094`（已完成全仓 Antigravity 模型 ID 清零，默认切至 Magpie / 合规模型槽位）  
> **审计原则**：100% 基于本机源码与真实已安装标杆（`pi 0.73.1`、`omp 19.4.0`、`opencode 2.4.1`、`claude 2.1.76`、`codex 0.174.0`、T3 Code）逐行核查，**绝不拿单测当实机能力、绝不拿草图充数**。

---

## 一、硬红线立即兑现：零 Antigravity 模型依赖（已落地 `829c094`）

经全仓扫描，此前 7 个源码文件（`vault.rs`、`ecosystem.rs`、`config.rs`、`state.rs`、`App.tsx`、`i18n.ts`、`tauriBridge.ts`）中存在 15 处硬编码默认模型字符串（`gemini-4-carbon` / `gemini-4-neon` / `gemini-4-hydrogen` / `claude-opus-5-5`），**已全部清除并改切为 Magpie / 标准合规模型槽位**（`auto/deepseek-v4-pro`、`auto/deepseek-v4.1-flash`、`group/glm-5.4`、`group/kimi-k3.1-pro`、`codex/gpt-6-luna`、`claude-sonnet-4-5`、`ollama/qwen3-coder`）。  
- **架构红线**：Nexus 永远不接入 Antigravity ACP 或 Antigravity 订阅态；模型接入严格限定为 **Magpie 网关（OpenAI/Anthropic 协议兼容）**、用户自有 API Key（OpenAI / Anthropic / DeepSeek / OpenRouter）、本地 Ollama / MLX，以及可选的官方合规 CLI。

---

## 二、核心困惑拆解：为什么在现在的 AI Harness 里体会不到 LangGraph 编排与 RAG 向量检索？

你感受到的“割裂感”由 **一半客观行业形态差异 + 一半我们当前实现的真欠账** 共同造成：

### 2.1 行业客观真相：为什么 Claude Code / Codex 不把源码丢进向量库做 RAG？
| 维度 | 纯代码型 Coding Harness（Claude Code / Codex / Pi） | 企业级多源工作流 Agent（LangGraph + Hybrid RAG） |
|---|---|---|
| **核心数据特征** | 结构化源码，每秒变更，强依赖精确符号名与行号 | 海量非结构化知识（PRD/RFC/SOP/工单/PDF/历史复盘），变更慢 |
| **最佳检索方式** | **Agentic Search**：`ripgrep` + `glob` + AST 符号表 + 精确按行读（零索引滞后、零语义近似幻觉） | **Hybrid RAG**：BM25 词法 + 稠密向量语义 + RRF 融合 + Cross-Encoder Rerank |
| **核心控制流** | 开放式多轮 ReAct 工具循环（模型自主决定下一步查哪个文件） | 显式有向有环状态图（`Plan -> Retrieve -> Grade -> Generate -> Verify -> Repair -> Human Interrupt`） |

### 2.2 为什么你在「我们的 Nexus」里体会不到它们？（诚实暴露 3 项真欠账）
1. **`nexus-graph` 成了“单测摆设”**：
   - `crates/nexus-graph/src/runtime.rs` 虽然写了 `run_fast_loop`、`run_parallel_fan_out`、`run_bounded_verify_repair_loop` 和 `CircuitBreakerRepeatedFailure`，但 **`crates/nexusd/src/ecosystem.rs:1632` 实际上跑的是一个手写的 `for iteration in 0..6` 死循环**，根本没有调用 `nexus-graph` 的任何状态机节点、并行分叉、校验-修复回路或熔断器！
2. **`nexus-memory` 只有“假向量（特征哈希）”而无真正 Hybrid Neural RAG**：
   - `crates/nexus-memory/src/rrf.rs:46` 的 `embed_text_256` 本质是 FNV-1a 字符 3-gram 符号哈希，遇到跨语言/同义词（如问“登录态被劫持”去查“Session hijacking & HttpOnly CSRF”）语义相似度为 `0`；且完全缺少 **文档/知识库分块（Chunking）+ 真实 Embedding（本地 Ollama/OpenAI/Magpie `/v1/embeddings`）+ 向量索引 + Rerank**。
3. **`nexus-providers` 熔断/重试/降级池每轮都被销毁重建**：
   - `crates/nexusd/src/ecosystem.rs:957` 每处理一条用户消息才 `build_live_router()` 一次、跑完立刻丢弃，导致 `RoleModelRouter` 的 `SinkState` 指数退避冷却（`500ms..60s`）、`429/5xx` 自动切换备用池、Prompt Cache 粘滞表与 `BillingLedger` 全部在单轮结束时归零！且 **Magpie 网关底座与多角色路由池（Explore / Implement / Review / Utility）** 未接通，UI 不可配、运行不可见。

### 2.3 有机融合方案：Nexus 里 RAG、LangGraph 编排与熔断应该长在哪里？（不硬凑概念，既实用又面试绝杀）
- **Hybrid RAG（BM25 + 真实向量 + Rerank）落在 3 个真正比 grep 强 10 倍的地方**：
  1. **项目知识库与长文档 RAG（`docs/`、PRD、API 规范、架构 RFC、PDF/Markdown）**：语义分块 + 真实 Embedding（支持 Magpie/OpenAI/本地 Ollama `bge-m3` / `nomic-embed-text`）+ SQLite 向量/FTS5 RRF 融合 + Rerank；源码本身依然用 `ripgrep` + AST，**“源码精确检索 + 文档/记忆语义 RAG”双轨并用**——这正是 2026 企业面试最顶级的架构回答！
  2. **跨会话情景与经验记忆库**：用真实语义向量召回历史排障经验与用户偏好，同时保留 `O(stat)` 路径衰减防陈旧与防投毒隔离。
  3. **大规模工具/技能语义检索（Tool-RAG）**：给 `LazyToolAssembler` 叠加向量召回，解决中英文意图与工具描述词汇不重叠问题。
- **LangGraph 级显式状态机编排落在「工作流模式 + 可视化执行图」**：
  - 普通问答走低延迟 `FastLoop`；复杂工程任务（或用户开启 `Plan / Workflow` 模式）真正调用 `nexus-graph` 的 **`Plan -> Parallel Fan-Out Subagents (Clean-Room + 写路径互斥锁) -> 2PC Edit -> Verify (Build/Test/Lint) -> Repair Loop (同错指纹熔断 max=3 -> Escalate to AskUserQuestion/Human)`**，并通过 `SemanticEvent::GraphNodeTransition` 实时推送给 UI 与 CLI，让节点状态、重试次数、熔断原因清晰可感！
- **常驻模型路由器与可见熔断降级**：
  - `RoleModelRouter` 在 `nexusd` 进程生命周期内常驻（`Arc<RoleModelRouter>`），支持 **Magpie 主池 → 备用模型池 → 本地 Ollama** 自动降级，429/5xx 指数退避、首字超时切换、熔断状态与 Token 费用账本在 UI/CLI 实时可查可配。

---

## 三、CLI 为什么看起来“非常丑”？深度拆解 `pi` / `omp` vs 我们当前 `Ratatui` 实现

对本机真实安装的 **`pi` v0.73.1**（`/opt/homebrew/lib/node_modules/@mariozechner/`）与 **`omp` v19.4.0**（`~/.local/bin/omp`）源码级剖析后，结论极其震撼：**问题根本不是审美小修小补，而是渲染范式选错了！**

| 维度 | `pi` / `omp`（为什么一眼高级且顺手） | 我们当前 `nexus-cli`（为什么丑到不想用） |
|---|---|---|
| **屏幕模式** | **绝不进 Alternate Screen（`\x1b[?1049h`）**！主缓冲区行级 Diff + **CSI 2026 同步输出** + OSC 133；天然保留原生滚屏、鼠标拖选复制、`Cmd+F` 搜索 | 强行 `EnterAlternateScreen` 全屏接管 + 50ms 整屏重绘 + 忽略鼠标事件，被迫 `Esc` 进 `j/k` 历史模式，完全反终端直觉 |
| **视觉语法** | **零四面方框（`┌──┐`）**！用极克制的 TrueColor 柔和底色块区分角色（如 `userMessageBg #343541`、`toolPendingBg #282832`、`toolSuccessBg #283228`、`toolErrorBg #3c2828`），AI 正文无框自然呼吸；输入框仅上下两条语义色细横线（`─`） | 到处画 `Borders::ALL` 粗细四面方框，标题硬塞在框线上（`┌─ ◆ › 你 ──┐`），80~120 列瞬间像上世纪电子表格 |
| **Markdown 与代码** | 完整 `marked` Markdown 渲染（标题/列表/表格/引用/OSC 8 可点击链接）+ 语言级语法高亮 + 词级行内 Diff 反色高亮 | 对话正文 **0 Markdown 渲染、0 语法高亮**（原样打印 `###`、`**`、```` ``` ````），只有 Diff 抽屉硬编码了 25 个关键词 |
| **工具与子代理流** | 内联结构化卡片（`read` 10 行高亮预览、`bash` 5 行流式尾部、`edit` 行内 Diff、`omp` 树状 `renderTree` 子代理嵌套），态变底色绿/红 + `Ctrl+O` 展开 | 无工具卡片类型，把思考和工具全塞进一条斜体 `▸ 思考与工具轨迹` 纯文本 |
| **编辑器体验** | 软换行自动增高、`@` 文件模糊浮窗（尊重 `.gitignore`）、`/` 技能命令浮窗、大段粘贴折叠 `[paste #1 +123 lines]`、Kitty 键盘协议（`Shift+Enter` 必生效）、Inline 图片协议 | 硬限 1~4 行且水平滚动截断 `…`、**零 `@` / `/` 补全浮窗**、无粘贴折叠、无 Kitty 协议协商 |
| **主题与定制** | JSON 主题引擎 + 多套社区主题预设（`dark`、`light`、`omp-codex-theme` 等）+ `/settings` 实时预览热重载 + Nerd Font 自动探针升级 | 仅裸 16 色 ANSI `Auto`（连角色底色都没有），视觉干瘪发灰 |

### CLI 技术路线关键抉择（架构透明交代）
要达到 `pi` / `omp` 级别颜值与体验，有两条清晰路线：
- **路线 A（推荐 · 纯 Rust 内联行级差分引擎 / Ratatui `Viewport::Inline` + `insert_before`）**：
  - 彻底废除 `EnterAlternateScreen` 和 `Borders::ALL` 方框；在 Rust 内用 **CSI 2026 同步输出 + 主屏流式插入（类似 Codex 0.174.0 + Pi 视觉语法）** + `pulldown-cmark` + `syntect` 真高亮 + TrueColor 柔和底色卡片 + `@`/`/` 浮窗 + Kitty 键盘/图片协议 + JSON 主题引擎。
  - **优点**：继续保持 **3.5ms 冷启动、4 MiB 单二进制、0 Node/Bun 依赖**的极致 Rust 优势，同时视觉对齐 `pi` / `omp`！
- **路线 B（双栈方案 · 用 `pi-tui` / TypeScript 写薄壳 CLI，仍连 Rust `nexusd-ui.sock`）**：
  - 后端守护 `nexusd` 完全不动，把 CLI 渲染层换用现成 `@mariozechner/pi-tui`（MIT），通过 9 字节 UDS 协议直连 `nexusd`。
  - **优点**：直接继承 `pi` 原生手感；**代价**：CLI 引入 Node/Bun 运行时（冷启动从 3.5ms 涨到 ~50–150ms、包体增大）。

---

## 四、全景 12 维度实盘体检：Nexus 当前“简陋架子” vs 真实旗舰 AI Harness 差距总账

| # | 真实 AI Harness 核心模块 | 当前 `main` 真实状态 | 缺失与简陋根因（精准落点） | V2 补齐目标 |
|---|---|---|---|---|
| **1** | **Projects → Sections → Sessions → Subagents 四层工作区树** | **薄桩**（仅 1 级平铺会话列表；Desktop 写死 `DEFAULT_PROJECT_ID`） | 无 Project 增删切换 RPC、无 Section 分组、无嵌套 Subagent 运行树；Fork 只是空会话克隆前端状态 | 真实多项目注册 + 文件夹/分组（Pinned/Sections）+ Worktree 分支绑定 + 嵌套子代理树 + 真实后端 Ledger 分叉 |
| **2** | **真实权限治理与运行中交互（Permissions + `AskUserQuestion`）** | **过度精简 / 薄桩** | 无 `Plan / Ask / Auto-Edit / Full` 运行模式；`fs_edit_cas` 竟跳过审批直写；`ApproveForSession` 未缓存；**完全缺少 `AskUserQuestion` 运行中多选/自定义提问工具**；无细粒度命令/路径白名单规则编辑器 | 顶栏/输入框直选 4 档权限模式 + 细粒度 Tool/Command/Path 规则表（Allow Once / Session / Always Pattern / Deny）+ 一等 `AskUserQuestion` 交互卡片（Desktop + CLI 双端同步） |
| **3** | **LangGraph 级显式编排 + 子代理真调度** | **仅单测存在** | `ecosystem.rs` 只是 6 步手写 `for` 循环；`CleanRoomSubAgentScheduler` 未接入；`NexusSessionServer` 仍返回假 JSON | 真接通 `nexus-graph`（FastLoop / Plan-FanOut / Verify-Repair / 同错熔断 / 断点恢复）+ 真并行子代理 LLM 调度 + UI 节点进度条 |
| **4** | **Hybrid Neural RAG + 记忆库 + 知识库** | **仅 FTS5 + 哈希 RRF** | 无真实语义 Embedding、无文档分块、无向量索引、无 Rerank、无项目知识库管理界面 | 双轨检索：源码走 `ripgrep`+AST，文档/记忆/工具走 **BM25 + 真实 Embedding（Magpie/OpenAI/Ollama）+ RRF + Rerank** + 记忆与知识库可视化面板 |
| **5** | **模型路由、重试、降级、熔断与 Magpie 网关** | **半成品（每轮丢状态）** | `RoleModelRouter` 每轮新建即丢弃；仅填 1 个角色槽；无 Magpie BaseURL/Model 配置界面；熔断与费用不可见 | 常驻 `Arc<RoleModelRouter>` + Magpie 网关一键配置 + 主/备模型链 + 429/5xx 指数退避 + 熔断状态与 Token 成本面板 |
| **6** | **Artifacts 产物系统（预览/演进/持久化）** | **仅内存单测存在** | `InMemoryArtifactsBackend` 未持久化、仅支持 MD/HTML、Desktop/CLI 完全无 Artifact 面板与内联卡片 | SQLite 持久化 Artifact 库（Markdown / 交互 HTML / Mermaid / Code / Image）+ 内联预览卡 + 右侧专属 Artifacts 分栏 |
| **7** | **Web Search & Web Fetch** | **完全缺失（前端甚至有假 `nexus-web` 占位）** | 后端零联网搜索与网页抓取工具 | 内置一等 `nexus-web`（支持 DuckDuckGo/SearXNG/Brave/Tavily + Readability 正文抽取 + 域名白名单/离线锁）+ 对话内引用胶囊 |
| **8** | **Builtin Browser / 实时预览** | **仅外置 RWI 桌面操控** | `preview_open_controlled` 只是内存 Map；缺少像 T3 Code / Cursor 一样的内置轻量网页预览窗 | 右侧分栏新增 **内置预览浏览器（Live Preview + Console/Network 捕获 + 元素选取）**，与 RWI 系统级原生操控互补 |
| **9** | **插件 / Skill / MCP 真实市场与管理** | **仅只读硬编码列表** | `ecosystem_loader` 与 `ExternalMcpBroker` 未接进 `nexusd`；不扫描本机 `~/.claude`/`~/.codex`/`~/.agents`；UI 不能搜、不能装、不能开关 | 独立「扩展中心」视图（搜索/安装/开关/配置）：自动发现本机 Skills & `.claude-plugin` + 外部 MCP 增删启停 + Hooks 管理 |
| **10** | **输入框生产力（`@` / `/` / 附件 / 队列）** | **空白** | 仅裸 `<textarea>`；无 `@文件`/`@符号`、无 `/技能`/`/命令` 浮窗、无图片/文件拖拽附件、无运行中排队/Steer | Desktop + CLI 统一支持 `@` 文件/符号模糊浮窗、`/` 技能命令菜单、图片/文档附件、运行中消息队列与打断（Steer） |
| **11** | **Desktop 信息密度、分区布局与个性化（字体/主题/搜索框）** | **过度精简 + AI 模板味** | 无侧栏真实搜索框、无主/副多区可拖拽分栏、无字体族选择器、无策划主题库、空态是泛滥的蓝框 `✨` + 4 卡片 | 重建 **T3 Code 级专业工作台密度**：侧栏真实即时搜索框 + 项目/分组树 + 可拖拽多区工作台（主对话 / Artifacts / 预览 / Diff / 终端 / RWI 可自由组合开关）+ 字体/字号/多套精美主题预设（如 Tahoe Glass、Linear Carbon、Tokyo Night、Paper Light、Solarized 等） |
| **12** | **CLI TUI 体验** | **丑陋全屏方框** | `EnterAlternateScreen` + 四面 ASCII 方框 + 无 Markdown 高亮 + 无内联工具卡 | 按 `pi` / `omp` 级别重塑（路线 A Rust 内联引擎 或 路线 B `pi-tui` 薄壳） |

---

## 五、清晰的 V2 分阶段迭代路线图（先打通“真实可用核心”，再拉满“质感与生态密度”）

### 阶段 V2-A（P0 · 成为真正每天能用的 AI Harness）
1. **Magpie 网关 & 常驻高可用路由器**：配置 Magpie Base URL + Key、5 角色主备模型池、常驻 `SinkState` 熔断/重试/降级与实时用量状态。
2. **真权限系统 + `AskUserQuestion`**：4 档运行权限（`Plan` / `Ask` / `Auto-Edit` / `Full`）、细粒度工具/命令/路径规则审批（含 `fs_edit_cas` 写前 Diff 审阅与 Session 级记忆）、一等 `AskUserQuestion` 运行中提问卡片。
3. **Projects / Sections / Sessions / Nested Subagents 真结构**：后端 SQLite + UDS 协议补齐项目/分组/真分叉与 `CleanRoomSubAgentScheduler` 真实并行子代理调度。
4. **真 `nexus-graph` 状态机接通**：复杂任务跑真实 `Plan -> FanOut -> Edit(2PC) -> Verify -> Repair(CircuitBreaker) -> HITL` 并实时下发节点事件。

### 阶段 V2-B（P1 · 企业级 RAG 深度 + 补齐核心日常工具）
1. **双轨 Hybrid Neural RAG 引擎**：新增 `nexus-rag`（Markdown/PDF/Doc 语义分块 + Magpie/OpenAI/Ollama Embedding + SQLite 向量索引 + BM25 RRF + Rerank），赋能项目知识库、长程记忆与 Tool-RAG。
2. **一等 Built-in 能力补全**：`nexus-web`（Web Search + Web Fetch 引用胶囊）、持久化 **Artifacts 系统**（Markdown/HTML/Mermaid/Image/Code 渲染）、内置 **Live Preview 浏览器面板**。
3. **真实扩展市场（Skills / Plugins / MCP）**：接入 `ecosystem_loader` + `ExternalMcpBroker`，自动纳管本机 `~/.claude` / `~/.codex` / `~/.agents` 资产，支持搜索、一键开关与自定义 MCP 配置。

### 阶段 V2-C（P1/P2 · 彻底告别“AI 简陋风”的 UI/UX 质变重塑）
1. **Desktop 工作台按 UI Quality OS（`uios-research` → `uios-studio` → `uios-verify`）高密度重塑**：
   - 真实侧栏即时搜索框 + Projects/Sections/Sessions/Subagents 树；
   - 去“套框病”与蓝框 `✨` 模板味，引入可拖拽多区工作台（Artifacts / Builtin Preview / Diff / Terminal / RWI / Graph Trace 按需开关组合）；
   - 输入框补齐 `@文件`、`/` 技能命令浮窗、权限模式切换器、图片/文件附件；
   - 完整外观定制中心：**多套精选主题预设 + 真正跟随系统 Auto + UI/代码双字体族选择 + 密度模式（紧凑/舒适）**。
2. **CLI 终端按 `pi` / `omp` 标准重塑**：
   - 取消 Alternate Screen 四面方框，实现主屏同步输出 + 柔和 TrueColor 角色底色块 + 完整 Markdown/语法高亮 + 树状工具/子代理卡片 + `@`/`/` 浮窗 + Kitty 键盘协议 + 多主题配置。
