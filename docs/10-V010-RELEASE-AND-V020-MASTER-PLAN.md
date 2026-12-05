# Nexus v0.1.0 远端发布、仓库与长期 Session 清理及 v0.2.0 产品级演进总规划

> 制定日期：2026-12-05  
> 当前基线：`main @ 8f4448b`（全绿门禁、独立 Release 全家桶已编译、冻结基线 `935f49b` 0 字节差异）

---

## 一、关于模型提供方（Magpie / 原生直连）的明确说明

经核查 [crates/nexus-providers/src/lib.rs](file:///Users/vincentadamnemessis/.t3/projects/nexus/crates/nexus-providers/src/lib.rs)，**Nexus 并非锁死只能使用 Magpie**，而是采用三轨并存架构：
1. **Track A 原生直连**：原生 HTTP/SSE 驱动 OpenAI（Responses & Chat）、Anthropic Messages（含 `thinking + signature` 与 `cache_control`）、Gemini、DeepSeek / GLM / Kimi / MiniMax / OpenRouter，以及本地 loopback 锁定的 Ollama 与 Apple Silicon MLX；
2. **Track B 官方订阅连接器**：Codex App Server Connector、Claude Official ACP Connector；
3. **Magpie 聚合网关（推荐默认外置层）**：作为首选本地聚合网关（`127.0.0.1:3425/v1`），帮用户把多账号池、模型路由与故障转移外置，开箱最省心；若用户无 Magpie，填自有 API Key 或连本地 Ollama/MLX 亦可完整独立运行。

---

## 二、阶段 0（立即执行）：仓库大扫除 + 长期 Session 治理 + 推送 `v0.1.0`

### 0.1 Git 分支与 Worktree 清理（经实查 100% 安全无丢失）
- 实查结果：本地现有 **31 个分支**，其中 **0 个未合并**（全部 30 个历史功能分支均已完整并入 `main`）；现有 **29 个 Worktree**，其中 **28 个**为历史 V1–V4.1 已完成任务的旧工作树。
- 清理动作：
  1. 清理 `.aider.chat.history.md`、`.nx_ui_cli_scratch/` 等零散临时文件，补齐 `.gitignore` 防止压测日志/临时截图再次污染工作区；
  2. 核实 28 个旧 Worktree 无未提交的必要变更后，逐一 `git worktree remove` + `git worktree prune`，再删除 30 个已合并旧分支，收敛回 **1 个主工作区 + 1 条干净 `main` 分支**；
  3. 对齐版本号（`0.1.0`），打 signed/annotated tag **`v0.1.0`**；
  4. 绑定用户确认的 GitHub 远程仓库（当前 `gh` 已登录 `VincentAdamNemessisX`），推送 `main` 与 `v0.1.0` Tag，发布首版 GitHub Release。

### 0.2 长期 Session（T3 Code 线程）清理与常驻角色体系
- **归档 9 个已完成的历史旧顶层线程**（V1–V4 的 `T1`–`T6` 构建线程及已退役的 `V2 / V3 / V4 Watchdog`），保持项目侧栏彻底清爽。
- **保留与新建的 2 个长期核心线程**：
  1. **主控研发协调线程**（当前主线程 `bb75a2dc`）：负责需求拆解、架构决策、并行派发（统一优先 Antigravity 原生模型）与合流发布；
  2. **长期常驻「Nexus Top-21 冷峻独立审稿官」线程**（新建顶层线程，Antigravity 原生模型）：不参与编码，每个里程碑（`v0.1.0`、`v0.2.0-M1/M2/M3`）完成后把源码/测试/实机截图与真实指标交给它，跨版本持续打分追踪，并**固定交付可交互 HTML 终审看板**（MP4/GIF 仅用于动效流畅度辅证，不再替代主验收报告）。

---

## 三、阶段 1（v0.2.0-M1）：UIOS 细节精雕、工具图标机制纠偏与工作区阅读/终端升级

### 1.1 工具图标体系纠偏（移除用户手填，落地自动溯源 + RWI 动态图标）
- **移除 Settings 中的「手动配置工具图标」表单**（普通用户绝不该手填工具图标）。
- 建立三级自动图标解析管线：
  1. **MCP 工具**：从 MCP Server manifest / `icons` / 站点 favicon 自动抓取并缓存到本地图标缓存；失败时按语义分类回退精美矢量默认图标；
  2. **Skills**：自动读取 Skill 目录内 `icon.svg` / `icon.png` / `SKILL.md` frontmatter 元数据，缺失时回退类别矢量图标；
  3. **RWI（Real-World Interaction）动态 App 图标**：每个 RWI 工具事件携带当前操控的目标 macOS App Bundle ID / 实时 `icon_url`（通过 macOS `NSWorkspace` / 后端图标缓存实时解析），同一会话中随操控不同 App 动态切换每条轨迹卡片的图标！

### 1.2 UIOS 控件微细节全面升级
- 配合 UIOS `unified-control-chrome-parity` 规范，替换全应用残余的粗糙原生 `<select>` / `<input type="checkbox">` / 尺寸不均小图标，统一为液态玻璃自定义 Dropdown、Switch、Checkbox、统一 14/16px 线性图标尺寸与按压微缩反馈。

### 1.3 底部抽屉式终端 + 会话体验三大件
1. **底部抽屉式终端（VS Code / ChatGPT 风格）**：在主会话区底部提供可拖拽高度、带向下收起箭头的底部终端抽屉（同时支持一键停靠右侧/底部切换），保留多标签 PTY 与实时 echo。
2. **会话边缘迷你导航条（Session Timeline Minimap）**：贴近会话区边缘的上下滚动指示轨，以刻度条长度/热区颜色可视化每轮输出体量、工具调用密集度与当前视口活跃位置，支持拖拽与点击直达任意轮次。
3. **主工作区右上角 Session Detail 悬浮小卡**：展示当前会话实时元信息（模型、上下文占比、Token/预估费用、所在项目/分支/Worktree、活跃 SubAgent 数、关联 PR/Issue），支持悬停/点击展开。
4. **文件与链接点击即在右侧打开预览 + 代码语法高亮闭环**：消息流与工具卡片中所有文件路径（含 `#L行号`）、Diff 文件名、HTTP 链接点击后，直接在右侧工作区打开带行号与语法高亮的只读代码/Markdown/网页预览面板；并在交互式 HTML 验收报告中直观展示各类内置工具卡片与语法高亮实景。

---

## 四、阶段 2（v0.2.0-M2）：SubAgent 递归关系治理 + 独立定时调度台 + Project 多源向导

### 2.1 SubAgent 递归树与治理配额（内核 + UI）
- **内核治理硬边界**（可配置，支持预设与专业微调）：
  - `subagent.max_depth`（默认 `3`，可调 `1..5`）：允许调研 SubAgent 二次递归派发子 SubAgent，超深明确拒派并返回结构化提示；
  - `subagent.max_concurrent`（单会话最大并发数，默认 `6`）与 `subagent.max_total_per_session`（单会话累计上限，默认 `24`）；
  - 每个子任务强制记录 `parent_agent_id`、`root_session_id`、`depth`、`token_usage`、`status`，支持单节点终止与「级联终止子树」。
- **可视化关系图谱 UI**：在会话内与右侧工作区提供可展开的 SubAgent 树状/DAG 视图，实时看到父子派发关系、各节点深度/耗时/Token 消耗，并支持一键点入查看子 Agent 日志或单独中止。

### 2.2 独立一级「定时任务调度台（Scheduled Tasks）」板块（对标 T3 Code）
- 从输入框气泡抽离，升级为左侧主导航栏独立一级页面 **「定时任务 / Scheduled Tasks」**：
  - 统一管理跨全部项目的后台计划任务；
  - 支持按 **Project 过滤**，项目多时进一步下钻按 **Session 过滤**；
  - 卡片清晰展示：触发规则（Cron / Interval / Once）、下次触发时间、最近运行状态与简要结果摘要、一键暂停/恢复 Switch、立即运行、查看最近运行会话、编辑与删除；
  - 同步修复独立审计指出的 `v4_scheduler.rs` 状态语义（不再吞 `submit_prompt` 错误，准确区分已创建 / 执行中 / 成功 / 失败，隐藏尚未实现的 `FileEvent`）。

### 2.3 Project 新建向导（多来源初始化）
- 重塑侧栏「+ 新建项目」弹窗为清晰的 3 选 1 来源向导：
  1. **从 GitHub / Git 仓库克隆**：输入仓库 URL 或搜索自有 GitHub 仓库 + 选择本地克隆目录；
  2. **关联本地已有文件夹**：选择本地目录，自动识别 Git 分支、Worktree 与项目技术栈；
  3. **新建空白项目**：输入项目名称与位置，自动初始化目录、`git init` 与基础 README；
  - 统一配置项：默认分支策略、是否默认开启 Worktree 隔离、初始化/启动脚本。

---

## 五、阶段 3（v0.2.0-M3）：Nexus 差异化护城河 —— Git / Worktree / PR / Issue 控制台与项目消耗排行

### 3.1 Git & Worktree 深度闭环（告别靠模型瞎敲 git 命令）
- 在现有右侧一等公民 **Git & Worktree 面板**基础上升级为全周期工作流：
  - **Worktree 生命周期**：一键从任意远端/本地分支创建隔离 Worktree 并绑定新会话、一键将 Worktree 分支合并回主分支（带冲突检测提示）、一键清理已合并旧 Worktree；
  - **分支治理**：区分活跃分支 / 已合并可清理分支，支持一键清理已合并旧分支与推送远端。

### 3.2 PR 控制台 & Issue 控制台
- **PR 控制台**：接入 `gh` / GitHub REST API（复用 `GitHubRestPrClient`），右侧与独立视图实时展示当前仓库 PR 列表、CI Checks 红绿状态、审阅评论、一键创建 PR、一键关联到当前会话、一键拉取 PR 到隔离 Worktree 进行 Review；
- **Issue 控制台**：实时拉取 GitHub Issues（支持筛选/搜索/新建/评论/改状态），支持对任意 Issue 点击 **「一键在独立 Worktree 开会话解决」**，自动将 Issue 上下文与追踪链接绑定到会话。

### 3.3 项目消耗排行（Cost & Usage Leaderboard）
- 在侧栏/工作台新增 **「消耗分析与项目排行」** 面板：基于 `nexus-storage` 持久化的全链路 `TurnUsageSummary`，按 **Project 维度排行**展示各项目总 Token、缓存节省比例、估算费用、活跃会话数与趋势柱图（同步修正缓存命中率分母公式为标准 `cached / (input + cached)`）。

---

## 六、阶段 4（v0.2.0-M4）：游戏画质预设式分层设置 + 动态壁纸引擎 + MCP 全控制面热重载

### 4.1 游戏级分层设置体系（Presets + 专业微调）
- 顶部提供 **一键场景预设**（面向普通用户秒级配置）：
  - **轻量省电（Battery / Fast）**：精简动效、静态材质、中等推理、严格 SubAgent 配额；
  - **均衡旗舰（Balanced · 推荐）**：Liquid Glass 液态玻璃、自适应推理、标准配额；
  - **极客全开（Max Power）**：完整动态壁纸、深度推理、高并发 SubAgent、全量遥测与 X-Ray；
- 下方保留中等偏丰满的专业分栏配置（外观与壁纸 / 模型与路由 / SubAgent 治理 / Git 与 Worktree 默认策略 / 权限与沙箱 / MCP 控制面与快捷键），满足极客逐项细调。

### 4.2 Appearance 深度个性化 + 内置动态壁纸引擎
- 支持分别独立配置 3 种场景背景：**① 应用启动/空会话欢迎背景**、**② 新建项目初始化背景**、**③ 正常工作区背景**；
- 内置轻量多模式壁纸引擎（自带 GPU 节能与降级保护）：
  - 纯色 / 多点径向渐变 / 静态本地图片 / **循环视频壁纸（MP4/WebM）** / **交互式 Canvas/Shader 动效背景**（如鼠标响应流体极光/星尘网格），与全应用 Liquid Glass 折射材质无缝联动！

### 4.3 MCP 对外全控制面 + 热重载 / 冷启动显式标注
- Desktop 与 CLI 共享同一套对外 `nexus mcp-server` 控制面，把 UI 中全部设置、Session、Project、Scheduled Tasks、Git/Worktree、PR/Issue、外观/壁纸全部纳入 MCP 可读写范围；
- 每个配置项在 Schema、Settings UI 与 MCP 返回元数据中均显式标注 **`apply_mode: "hot_reload" | "restart_required"`**（热重载即时生效 vs 需冷启动重启生效），并在修改需重启项时给出友好的一键重启横幅。

---

## 七、分阶段落地节奏与验收机制

| 阶段 | 核心交付 | 验收方式 |
|---|---|---|
| **Phase 0（今天立即可做）** | 清理 28 旧 Worktree + 30 旧分支 + 9 旧长期线程；推送 `main` & `v0.1.0` 到远端；建立长期「Top-21 独立审稿官」线程 | Git 状态验证 + 远端 Tag 验证 |
| **Phase 1（v0.2.0-M1）** | 工具图标纠偏（移除手填 + MCP/Skill 自动 + RWI 动态）+ UIOS 微件精雕 + 底部终端 + 侧边迷你导航 + 右上角 Session Detail + 文件链接右侧预览 | Antigravity 实机复拍 + 长期审稿线程出 **HTML 验收报告**（MP4 辅证动效） |
| **Phase 2（v0.2.0-M2）** | SubAgent 递归树与深度/数量配额 + 独立顶层 Scheduled Tasks 板块 + Project 三来源新建向导 | 全量单测 + 实机复拍 + HTML 验收 |
| **Phase 3（v0.2.0-M3）** | Git/Worktree 进阶治理 + PR 控制台 + Issue 控制台 + 项目消耗排行 | 真实 GitHub 仓库实测 + HTML 验收 |
| **Phase 4（v0.2.0-M4）** | 游戏预设分层设置 + 三场景动态壁纸引擎 + MCP 全控制面与热重载/冷启动标注 | 全量回归 + 长期审稿线程出 **v0.2.0 Top-21 HTML 终审看板** |
