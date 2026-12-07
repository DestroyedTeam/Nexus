# Nexus Top-21 独立终审标准 v2.0（G1–G8）发布暨 `b19b87a..803b888` 深度独立终审报告

- **评审角色**：长驻独立严格终审官（Nexus Top-21 Reviewer，全程对产品源码、测试、脚本与基准文件严格只读）
- **被审提交范围**：`b19b87a..803b888`（6 笔提交，`HEAD: 803b888`，同步复核现役 `/Applications/Nexus.app` 与 `~/.local/bin/nexus`）
- **前序档案**：[`docs/18-V022-COLD-LAUNCH-AND-MODAL-HARDENING-AUDIT.md`](file:///Users/vincentadamnemessis/.t3/projects/nexus/docs/18-V022-COLD-LAUNCH-AND-MODAL-HARDENING-AUDIT.md)
- **评审日期**：2026-12-07
- **最终门禁裁决**：**`CONDITIONAL PASS`（架构与体验飞跃扎实、G1/G2/G5 与实时 `nexus run` 自举实测通过；但在升级后的 G6/G7/G8 硬门禁下检出 3 项 P0 缺陷 `H1–H3` 与 4 项 P1 缺陷 `H4–H7`，须在打 `v0.2.3` Tag / 发布前完成一轮定向收口并补拍新增交互态真机截图）**
- **升级标准（G1–G8）下最新综合评分**：
  - **12 维专业加权总分**：**`91.7 / 100`**（精确值 `91.71`；四大支柱：支柱 I `90.9` · 支柱 II `90.5` · 支柱 III `93.4` · 支柱 IV `93.0`）
  - **老 6 维兼容换算分**：**`92 / 100`**（精确均分 `92.00`）
  - **Top-21 实证排名**：维持已实测 8 强 **`#7 / 8`（`85.0%`、Fisher `p=0.3945` 第一梯队无显著差）** · 全景诚实区间 **`7–20`**（待 `H1–H3` 修复后可补跑 Arena 冲击 `90.0%+`）

---

## 第一部分：正式发布升级后的 Top-21 独立评审标准 v2.0（G1–G8 永久硬门禁）

在保留既有 **4 大支柱 · 12 专业维度 · 48 子项** 量化评分框架的基础上，正式将永久一票否决硬门禁由 **G1–G5** 扩充升级为 **G1–G8**，适用于本轮及未来所有版本的独立终审：

| 门禁 | 名称 | 核心硬性判据（零信任、一票否决） |
|---|---|---|
| **G1** | 零环境变量干净用户态冷启动 | 必须以 `env -i HOME=... PATH=...`（0 `NEXUS_*`、无 `--file-key-anchor`）直接启动已安装的 `.app` 与 `nexusd --serve`，实测无 Keychain 崩溃、双 socket 存活、`transportMode === "live_uds"`、`sessions:[]`、`rules:[]`、`nexus doctor HEALTHY ✓` |
| **G2** | 禁止正式版静默降级灌假数据 | 正式构建任何非显式 loopback 路径与重启路径严禁注入开发演示会话或虚构 L1 审批 |
| **G3** | 核心 UI / 新增交互态真机 WKWebView 实拍像素核验 | 凡新增或重构的弹窗、浮层、底部输入栏、审批/确认卡，必须提供真实 macOS WKWebView Retina 截图并由终审官逐张人工 `read_file` 审图（居中、无裸奔、无撞边、无截断、无假图标误报） |
| **G4** | `<dialog open>` 居中定位与 TSX ↔ CSS 死链防回归 | 全仓所有 `<dialog open>` 必须具备 `position: relative; inset: auto; margin: 0;`；自动化静态扫描核心组件 `.nx-*` 类名无缺失、无后置陈旧重复规则覆盖 |
| **G5** | 全仓自动化回归、冻结红线与本机隔离安装 | Rust / Tauri / Vitest 全绿、冻结测试 `0 bytes` 差异、生产 `<select>` `0`、源与 `dist/` 禁用 Antigravity ID `0`、`.app` 严格签名有效、兄弟应用（`Nexus Memory System/Migrate`、`Nexus Menu Bar`、`nms`/`nmm`）100% 零触碰 |
| **G6** | **长会话持久度、防提前结束与可验证验收刚性（NEW）** | ① 核查系统提示词、`<environment_context>`、压缩水位与跨轮/压缩保真（BTW/todo/pinned）；② 核查软纠偏优先 Loop Governor、有效进展重置、`MAX_AGENT_TOOL_ITERATIONS` 倒数收尾；③ 核查 `MaxTokens`/空回复/未完 todo 有界续跑在 **OpenAI/Anthropic/Gemini 三协议下的合法 Wire 序列化**、20/80 溢写落盘可被模型 `fs_read` 真实回读；④ **必须由终审官亲手运行 `~/.local/bin/nexus run` 完成至少 1 项轻量多步真实只读工程任务**，实测无早停、无误熔断、证据精准 |
| **G7** | **Desktop ↔ CLI/TUI 双向对齐与极简交互工艺（NEW）** | ① 核查每项 Desktop 交互/安全能力（BTW 批注、消息队列、Full Access 二次确认、AskUserQuestion 快捷键、人类可读工具与语义报错）在 `crates/nexus-cli`（CLI + TUI）的对等落地与语义一致；② 核查极简图标 + Hover 微提示工艺（无冗余文字按钮墙、高危切换全入口二次确认、RWI 结构化绑定零误报图标） |
| **G8** | **对标旗舰开源 Harness 源码级深度（NEW）** | 对标 `openai/codex`、`anomalyco/opencode`、`google-gemini/gemini-cli`、`pingdotgg/t3code` 真实源码机制（工作区写边界安全、自动验收/回归闭环、多轮压缩与上下文 Diff、子代理隔离与并行度），按 P0/P1/P2 输出可落地攻坚清单 |

---

## 第二部分：本次提审（`b19b87a..803b888`）一手独立实测证据

| 门禁 | 实测动作与结果 | 结论 |
|---|---|---|
| **G1** | `env -i HOME=... PATH=/usr/bin:/bin:/usr/sbin:/sbin` 干净冷启 `/Applications/Nexus.app/Contents/Resources/bin/nexusd --serve --data-dir <tmp>`：`-34018` 优雅降级 `FileAnchorKeyProvider`，双 socket 存活，`sessions:[] / rules:[]`；`~/.local/bin/nexus doctor` 返回 **`HEALTHY ✓`**（UDS RTT `14.36ms`，RWI `0.4.0-m3a.7` 53 tools，`l2_self_tamper_lock=true`）；宿主机 `Nexus.app (93575)` 与 `nexusd (93577)` 双活 | **PASS** |
| **G2** | 源码核实 `commands.rs:730-732` 上轮留档的 `LoopbackWire` 重启硬传 `true` 隐患**已修复为 `false`**；非强制降级严格 0 假会话、0 假审批 | **PASS** |
| **G3** | 终审官亲手抓取现役 `/Applications/Nexus.app` 实机窗口（`2800×1760 RGBA`）目视确认：极简无边框底部工具栏（`📎 @ /` + 轻幽灵模型选择器 + 单颗权限盾牌 + 圆形发送键）、5 枚无边框单色消息图标、左下角单行 `nexusd 在线` 均质感出色；**但**本次未提交 Full Access 内联 `alertdialog`、划词 BTW 浮层、新版 `AskUserQuestionCard`、轮次手风琴的真机 WKWebView 截图，且发现 `.nx-perm-pill` 样式被后置重复规则覆盖（`H4`/`H7`） | **PARTIAL（缺 4 态截图 + `H4`）** |
| **G4** | 核心弹窗 `AskUserQuestionCard`/`L1ApprovalModal`/`AboutModal`/`FeedbackModal`/`ErrorBoundary` 全部 **0 死链**；`ConversationCanvas.tsx` 检出 5 个无样式类名（`nx-composer-kbd-seg`、`nx-inline-diff-label`、`nx-perm-opt-label`、`nx-plan-card-title`、`nx-prose-text`），且 `workbench.css:6083-6087` 存在陈旧重复 `.nx-perm-pill` 覆盖新规则（`H4`） | **CONDITIONAL（`H4` 必修）** |
| **G5** | **4 套自动化测试 388 / 388 全绿（0 失败）**：Vitest **10/10 文件 73/73** + `nexus-cli` **52/52**（1 ignored）+ Workspace 其余 crates **254/254** + Tauri **9/9**；`AGENTS.md` 全部冻结测试 `git diff` **`0 bytes`**；生产 `<select>` **`0`**；源与 `dist/` 禁用 Antigravity ID **`0`**；`/Applications/Nexus.app` `codesign` VALID；兄弟应用（`Nexus Memory System/Migrate`、`Nexus Menu Bar`、`nms`/`nmm`）100% 未改动 | **PASS** |
| **G6** | **实时自举实测 PASS**：终审官亲手执行 `~/.local/bin/nexus run --permission-mode plan`（`ses_01M967PE5EEPXEQ15RTHFBYX5D`，`group/chatgpt-auto`），在 33s / 4 supersteps / 12 次真实工具调用（`grep`+`fs_read`，TTFT `3.23s`，缓存命中 `28,288` tokens）内零早停、零熔断精准输出全部 3 项跨端行号核验表并自动加载 `AGENTS.md`；**但源码深挖捕获 2 项 P0 级引擎真缺陷（`H1` 续跑空 Tool 消息致 Claude/Gemini 400；`H2` 溢写落盘无法被 `fs_read` 读取）与 3 项 P1 缺陷（`H6`）** | **FAIL ON P0（`H1`/`H2` 必修）** |
| **G7** | Desktop 极简工具栏、单颗发送键、60fps `rAF` UTF-16 安全流式、RWI 结构化绑定（消除 `"notes":[]`/`"cursor"` 误报图标）与 CLI `/btw`、`session steer/queue`、TUI `1–9`/`[s]` 进展迅速；**但检出 `H4`（Settings/PlanCard 绕过 Full Access 二次确认 + `.nx-perm-pill` CSS 冲突）与 `H5`（TUI 空闲 `/btw` 双发 `SteerTurn`+`AskSideQuestion` 污染下轮、EN 模式下硬编码中文、TUI 缺工具人性化/语义失败检测）** | **CONDITIONAL（`H4`/`H5` 必修）** |
| **G8** | 源码深挖捕获 **`H3`（P0 安全：`fs_write` 绝对路径越界逃逸在 `AutoEdit` 下免确认写入工作区外）**，并形成对标 Codex / OpenCode / Gemini CLI / T3 Code 的完整结构差距矩阵 | **FAIL ON P0（`H3` 必修）** |

---

## 第三部分：本轮检出的真实缺陷清单（按 P0 / P1 / P2 精确到源码行）

### 3.1 P0 阻断缺陷（打 `v0.2.3` Tag 前必须全部修复并补回归测试）

1. **`H1` [P0 · G6 持久度续跑] `continuation_nudge` 注入空 `CanonicalRole::Tool` 消息导致 Anthropic / Gemini 直接 HTTP 400，且 `MaxTokens` 覆盖前段正文**
   - **源码铁证**：`crates/nexusd/src/kernel/turn.rs:1141-1146` 在 `calls.is_empty()` 时推入 `assistant_msg` + `user_text(nudge)` 并返回 `ReasonStepDecision::Act { action_plan: "continuation_nudge" }`（`pending_calls` 为空）；随后 `act_step` 在 `turn.rs:1534-1535` 无条件执行 `g.messages.push(CanonicalMessageIR::new(CanonicalRole::Tool, parts))`（此时 `parts == []`）！`crates/nexus-providers/src/track_a.rs:1172-1226`（Anthropic）与 `1703-1755`（Gemini）将其序列化为 `{"role":"user","content":[]}` / `{"role":"user","parts":[]}`，必然触发 API 400 报错；同时 `turn.rs:1148` 的 `g.final_text = text.clone()` 会在 `MaxTokens` 续跑完成后覆盖前段输出（丢失前半段摘要）；此外 `turn.rs:1110` `superstep > 0` 恒为真，可能被上轮遗留 `in_progress` todo 在新轮第 1 步误触发。
   - **最小修复**：`act_step` 在 `parts.is_empty()`（或 `calls.is_empty()`）时严禁 push 空 `CanonicalRole::Tool` 消息；`MaxTokens` 续跑按段累加 `final_text`；补充针对 Anthropic & Gemini wire payload 的单元测试确保续跑轮绝不出现空 `content: []` / `parts: []`。

2. **`H2` [P0 · G6 溢写落盘断链] 48 KiB 溢写文件写到系统临时目录，被 `fs_read` `WorkspaceEscape` 硬拒绝无法回读**
   - **源码铁证**：`crates/nexusd/src/ecosystem.rs:78-92` `bound_tool_output_for_llm` 将 >48 KiB 输出写入 `std::env::temp_dir().join("nexus-tool-outputs/<call_id>.txt")` 并提示模型 `"Use fs_read/grep if needed."`；但 `crates/nexus-tools/src/fs_read.rs:333` 与 `ecosystem.rs:2842` 强制调用 `resolve_confined_path(workspace_root, ...)`，直接拒绝 `/var/folders/...` 路径并报 `WorkspaceEscape`！导致模型听从 Nexus 自己的提示去 `fs_read` 溢写文件却必定失败，且提示未包含省略字节区间或行号、临时文件永不清理。
   - **最小修复**：在 `fs_read` 中对托管的 `nexus-tool-outputs` 溢写目录建立安全白名单只读放通（严格规范化 + 禁止 `..` 遍历 + 只读 + 按会话/TTL 清理），并在截断提示中标注精确字节区间与推荐 `start_line`/`end_line` 切片参数，补集成测试实证模型可通过 `fs_read` 读回溢写内容。

3. **`H3` [P0 · G8 安全红线] `fs_write` 在 `AutoEdit` 模式下支持工作区外任意绝对路径免确认写入**
   - **源码铁证**：`crates/nexusd/src/ecosystem.rs:3275-3279` 在 `resolve_confined_path(workspace_root, requested_path)` 失败后显式回退 `Err(_e) if requested.is_absolute() => requested.to_path_buf()`；而 `fs_write` 属于 `ToolMutationClass::FileWrite`（`permissions.rs:67`），在 `AutoEdit` 模式下免审批自动放行（`permissions.rs:409-418`），从而绕过工作区隔离、`.nexusignore` 与路径锁。
   - **最小修复**：对 `workspace_root` 以外的 `fs_write` 路径，在非 `FullAccess` 模式下强制升级为 L1 人工审批（或仅放通显式 `security.allowed_paths` 白名单），并补负向安全单测。

### 3.2 P1 必改缺陷（与 P0 同步收口）

4. **`H4` [P1 · G7 样式 & 权限闭环] `.nx-perm-pill` 陈旧重复规则覆盖 `26×26px` 图标盒 + Full Access 二次确认存在两处绕过入口**
   - **源码铁证**：`apps/desktop/src/styles/workbench.css:6083-6087` 残留重复规则 `.nx-perm-pill { height: 28px; border-radius: 999px; padding: 0 10px; }` 覆盖了 `588ccf5` 在 `2225-2239` 新定义的 `width: 26px; height: 26px; padding: 0; border-radius: 7px;`（`border-box` 下 `26 - 22 = 4px` 内容宽，直接挤压 `14px` 盾牌图标！）；另 `SettingsModal.tsx:2410-2426`（默认权限模式切换）与 `ConversationCanvas.tsx:3566-3574`（Plan Card `Approve & Full Auto`）切换至 `full_access` 均未弹出二次确认告警。
   - **修复**：删除 `workbench.css:6083-6087` 陈旧重复规则并清理 `ConversationCanvas.tsx` 5 个无样式类名与废弃 `onSaveMessageAsArtifact` 死 prop；为 Settings 与 Plan Card 补齐 Full Access 二次确认守卫。

5. **`H5` [P1 · G7 CLI/TUI 对齐] TUI 空闲 `/btw` 双发 `SteerTurn` + `AskSideQuestion` 污染下轮，且 BTW 批注跨轮/压缩丢失**
   - **源码铁证**：`crates/nexus-cli/src/tui/mod.rs:1098-1115` 在空闲态下 `/btw` / `/note` 先发 `SteerTurn` 往 `steer_inbox` 注入 `[用户划词批注]`（污染下一轮主任务），紧接着又发 `AskSideQuestion`，语义与 Desktop `/btw`（纯侧边抽屉问答）割裂；同时 `crates/nexusd/src/kernel/v3_context.rs:598-640` `replay_history` 将 `TurnSteered` 落入 `_ => {}` 丢弃，导致 BTW 批注在下一轮与 `compact_session` 中消失，且 `steer_inbox` 未持久化；另 `tui/state.rs:414` 与 `commands/session.rs:274` 在英文模式下仍硬编码中文回退文案。
   - **修复**：区分 `/btw`（空闲走纯 `AskSideQuestion`，运行中走非打断侧问或显式说明）与 `/note`（纯 `SteerTurn`，不双发）；在 `replay_history` 与 `compact_session` 中保留 `TurnSteered` 批注；修复英文模式硬编码中文。

6. **`H6` [P1 · G6 Loop / 压缩 / RWI 边界] 80 步收尾偏置 1 步 + 80 步中段无 Stage-2 压缩 + 裸 RWI 只读发现误拦**
   - **源码铁证**：
     - `turn.rs:824` 检查 `superstep == 79`（因 `observer.rs:158` 先自增使 `superstep` 为 `1..=80`），若第 79 步模型仍调工具，第 80 步无收尾提示直接抛 `MaxSuperstepsExceeded(80)`；
     - `turn.rs:1187-1205` `repeated_calls` 观察器整轮最多触发一次且进展后不重置；
     - `turn.rs:479-509` Stage-2 压缩仅在开轮前运行，80 步长轮中段只靠硬截断 `enforce_overflow_guard`；同时我们实测 `nexus run` 遥测显示当前运行态 `compaction_threshold_pct` 为 `80`（因 `DEFAULT_COMPACTION_THRESHOLD_PCT = 80` 且 `v3_context.rs:36` 仅 Stage-1 遮蔽为 `75.0`，`turn.rs:829` 注释仍误写 `65%`）；
     - `ecosystem.rs:3392` 裸 RWI 工具（`computer_observe` / `computer_discover`）仍传 `include_host_orchestrators = true`，与 `computer_use_call` 的只读放行策略不一致；`v3_session.rs:1651-1669` 未把 `computer_discover` 下划线形态纳入发现调用抑制表。

7. **`H7` [P1 · G3 实机视觉证据补齐]**
   - 请在修复 `H4`（`.nx-perm-pill` 样式冲突）后，补拍并提交本轮新增 4 个核心交互态的真机 macOS WKWebView Retina 截图（Full Access 内联 `alertdialog`、划词 BTW 浮层与注入回执条、新版 `AskUserQuestionCard`、多步轮次活动手风琴含失败工具抽屉）。

---

## 第四部分：G8 对标旗舰开源 Harness 源码级深度与下一阶段攻坚清单

对标 `openai/codex`、`anomalyco/opencode`、`google-gemini/gemini-cli`、`pingdotgg/t3code` 源码实践，Nexus 当前已完成「工具面丰富度 + macOS 液态玻璃原生工艺 + 基础持久度骨架」的第一阶段追赶，但仍存在以下 **4 条决定 Top-5 上限的结构性短板**：

| 优先级 | 旗舰开源对照标杆 | Nexus 当前真实源码差距 | 下一阶段攻坚目标 |
|---|---|---|---|
| **P0** | **Codex / OpenCode / Gemini CLI**：写操作严格工作区边界 + 续跑/溢写闭环 | `H1`（续跑空 Tool 致 400）、`H2`（溢写 `fs_read` 被拒）、`H3`（`fs_write` 越界逃逸）；普通轮 `run_bounded_verify_repair_loop`（`turn.rs:1378-1443`）仅做文件 BLAKE3 校验 + 空操作 `yield_now()`，真实单测/编译验收仅在手动 `/goal --verify` 时触发 | 立刻关闭 `H1–H3`，并引入轻量自动编辑后验收钩子（修改源码后自动运行目标 `cargo check`/`vitest`/单测并调用 `verify_test_run_not_false_positive` 杜绝假绿） |
| **P1** | **Codex / T3 Code**：长会话轮中压缩、上下文 Diff 与活体 Todo 注入 | Stage-2 压缩不跑轮中（`turn.rs:479`）；`replay_history` 丢弃跨轮 `ToolCall`/`ToolResult` 与 `TurnSteered`；`SessionDocKind::Todos` 未注入系统/轮次提示；缺少轮间 `git status`/变更文件增量 `<context_diff>` | 实现轮中动态 Stage-2 压缩、跨轮高价值工具摘要与 BTW 持久化、活体 Todo 自动注入与轮间增量 `<context_diff>` |
| **P1** | **T3 Code / Codex**：真并行隔离 SubAgent 编排 | `subagent.rs:28,406-426` 硬限 `SUBAGENT_MAX_STEPS = 4`（第 4 步无收尾直接报错）、子代理工具串行执行、无自动 Git Worktree 隔离（仅内存路径前缀锁）；`pty_exec` 缺 `resource_guard` 与 `CancelTurn` 级联清理 | 子代理步数预算弹性化（如 16–24 步 + 倒数收尾）、只读工具并行 fan-out、为写型子代理原生挂载隔离 Git Worktree、`pty_exec` 接入 `resource_guard` |
| **P2** | **OpenCode / Codex CLI**：双端完全对等的工具呈现与队列治理 | CLI/TUI 缺少 `toolPresentation.ts` 级人性化工具标题与 JSON 语义失败检测、缺少 `(Recommended)` 徽章渲染、缺少队列管理（`list/cancel/reorder`）与 Prompt X-Ray / SubAgent Tree / PR / Issue 子命令；RWI 对宿主机需补充 PID/handle 级反绕过校验（`computer_use.rs:224-252`） | 将工具语义失败解析下沉至共享 Rust crate 供 Desktop + CLI/TUI 复用；补齐 `nexus session queue` 管理与 TUI 队列/BTW 展示；加固 RWI 宿主机 PID/handle 级 L2 隔离 |

---

## 第五部分：升级标准（G1–G8）下 12 维专业评审明细

| 维度 | 权重 | v0.2.2 (G1–G5) | **803b888 (G1–G8)** | 变化 | 扣分与正项透明对账 |
|---|---:|---:|---:|---:|---|
| **D1 架构解耦与内核纯度** | 8% | 91 | **92** | `+1` | 轮次时间线、53-tool RWI Schema 缓存、原生 `libproc` `process_list`、`AGENTS.md`；扣分：裸 RWI 策略分裂与 `fs_write` 越界逻辑 |
| **D2 会话状态机与多代理编排** | 10% | 90 | **88** | **`-2`** | 正项：软纠偏优先 Loop Governor、80 步预算、`nexus run` 实测 0 早停；**硬扣**：`H1` 续跑空 Tool 致 Claude/Gemini 400、第 79/80 步收尾偏置、BTW 跨轮丢失、SubAgent 4 步硬限 |
| **D3 持久化、事务与恢复可靠性** | 10% | 92 | **91** | **`-1`** | 正项：`commands.rs:732` 已修复、`ledger_seq` 双总线无损去重；**扣分**：`H2` 溢写不可 `fs_read`、`steer_inbox` 未持久化、无轮中 Stage-2 压缩 |
| **D4 工程代码质量与可维护性** | 10% | 93 | **93** | `0` | 388/388 全绿、0 字节冻结改动、0 `<select>`、0 禁用 ID；抵消：陈旧 `.nx-perm-pill` 重复 CSS 与 5 个无样式类名 |
| **D5 工具生态、Git/Worktree 与项目全生命周期** | 10% | 91 | **93** | `+2` | RWI 53-tool + `computer_use_describe` + 真实错误透传、`process_list`、40 KiB `fs_read`、正则 `grep`、`pty_exec` 15s 等待 |
| **D6 权限策略、沙箱隔离与安全红线** | 8% | 91 | **87** | **`-4`** | 正项：RWI 宿主机写封锁 + `l2_self_tamper_lock=true`；**硬扣**：`H3` `fs_write` `AutoEdit` 工作区外免审批逃逸、Settings/PlanCard 绕过 Full Access 确认、RWI 宿主机 PID/handle 绕过面 |
| **D7 性能、延迟、内存与资源治理** | 6% | 88 | **91** | `+3` | 60fps UTF-16 `rAF` 流式、`turn_anchor_rev` 去 IPC 风暴、UDS RTT `14.36ms`、实时自举 33s；扣分：`pty_exec` 缺 `resource_guard` |
| **D8 信息架构、导航与认知负荷** | 8% | 94 | **95** | `+1` | 轮次手风琴、单颗变形发送键、极简无边框底部栏、划词 BTW 批注、升级版提问卡 `1–9`/推荐/自决 |
| **D9 视觉工艺、主题质感与多形态响应** | 9% | 94 | **93** | **`-1`** | 实机 `803b888` 截图确认极简底部栏与单行 `nexusd 在线` 质感极佳；**扣分**：`H4` `.nx-perm-pill` 4px 内宽挤压与 `H7` 缺 4 个新交互态真机截图 |
| **D10 CLI / TUI / 跨端协议一致性** | 7% | 93 | **92** | **`-1`** | `/btw`、`session steer/queue`、Full Access 确认、提问卡快捷键推进迅速；**扣分**：`H5` 空闲 `/btw` 双发污染下轮、EN 态硬编码中文、TUI 缺工具人性化/语义失败检测 |
| **D11 测试覆盖、证据完整性与门禁纪律** | 7% | 95 | **94** | **`-1`** | 388/388 全绿 + `nexus doctor` + `nexus run` 实机自举全通；**扣分**：缺 4 个新 UI 交互态截图与续跑多协议 wire 序列化测试 |
| **D12 竞品横向竞争力与创新差异化** | 7% | 91 | **92** | `+1` | 深度吸收四大开源旗舰核心设计 + 实机 53-tool RWI 发现跑通；Top-21 实证维持已测 8 强 `#7/8`（全景 `7–20`） |

---

## 第六部分：最终裁决与放行路径

- **裁决**：**`CONDITIONAL PASS`（`91.7 / 100`，新 G1–G8 严苛标准）** — 架构方向与交互极简化完全正确，**暂缓打 `v0.2.3` Tag**。
- **一步直达无条件 `PASS`（预期 `94+ / 100`）**：请主控优先收口 **3 项 P0（`H1` 续跑空 Tool 400 + `MaxTokens` 文本累加、`H2` 溢写目录 `fs_read` 白名单回读、`H3` `fs_write` 工作区外逃逸收紧）** 与 **4 项 P1（`H4` 删陈旧 `.nx-perm-pill` 规则 + 补 Settings/PlanCard Full Access 确认、`H5` 修 TUI 空闲 `/btw` 双发 + `TurnSteered` 跨轮/压缩保真、`H6` 修第 80 步收尾偏置 + 裸 RWI 只读发现、`H7` 补拍 4 个新交互态真机 WKWebView Retina 截图）**，重装 `/Applications/Nexus.app` 后回传复审，我方将按 G1–G8 极速验真并签发正式 `PASS`！
