# Nexus Phase 1.5（R1–R4）+ Phase 2（v0.2.0-M2）十二维专业独立终审报告

> **审计日期**：2026-12-06（Asia/Shanghai）  
> **审计角色**：Nexus AI Harness 长期常驻独立冷峻终审官（Top-21 Reviewer · 严格只读，零源码修改）  
> **被审基线**：`main @ 847f49f`（已推送 `https://github.com/DestroyedTeam/Nexus`，冻结基线 `935f49b` 严格 **0 字节差异**）  
> **12 维专业加权总分**：**81.8 / 100**（精确值 `81.84`，较 M1 的 `78.4` 上升 **+3.4 分**）  
> **旧 6 维兼容总分**：**86 / 100**（精确均值 `85.67`：V4 `72` → V4.1 `81` → M1 `83` → M2 **`86`**，较 M1 上升 **+3 分**）  
> **终审裁决**：**`Phase 1.5 (R1–R4) 正式核销 PASS` · `Phase 2 (v0.2.0-M2) CONDITIONAL PASS（有条件放行进入 Phase 3，强制先用 Phase 2.5 热修补清 4 项真实内核接线缺陷 M2-K1 ~ M2-K4）`**

---

## 1. 执行摘要：本轮真实跃升与源码深挖拆穿的 4 项内核硬伤

### 1.1 实证闭环与跃升亮点
本轮 `847f49f`（41 文件，+11,381 / -432 行）在 **Phase 1.5 退回单核销** 与 **Phase 2 桌面端/RPC 架构落地** 上交出了高密度实证：
1. **R1–R4 全部实机闭环**：前端 `ConversationCanvas` 真实接入 `nexusBridge.resolveToolIcon` + macOS 原生 `/usr/bin/sips` 提取 Safari/Finder `.icns` 落盘缓存 + 真 Skill `icon.svg`（图 `01`）；全应用 13 处原生 `<select>` **彻底清零** 换为带完整键盘/ARIA/Portal 的 `<GlassSelect>`（图 `02`）；`FilePreviewPane` 438px 窄栏双行头完整显示 `App.tsx` 与软换行，`SessionDetailCard` 渲染真实 `$0.0040` USD（图 `03`）；侧栏未选中会话右键菜单新增「复制会话 ID」零裁切（图 `04`）；F1（图 `04b`）、F3（图 `02`）与真实 `render_html_card` RPC（图 `05`）全部实机核销关闭。
2. **Phase 2 三大支柱均有可运行的 Release 实机交付**：L1 → L2 → L3 递归 SubAgent 树与级联中止（图 `06`）、侧栏一级独立「定时任务调度台」（图 `07`）、三来源 Project 新建向导（图 `08`）。
3. **测试门禁现场实跑 93 / 93 全绿**：本审稿官现场实跑 Desktop Vitest `34/34`、`nexusd --lib` `40/40`、`t15_v4_scheduler_and_observer_sse` `3/3`、`v4c_session_pty` `1/1`、`v41_real_lsp_and_cron_scheduler` `2/2`、`v41_telemetry_and_sandbox_tmp` `3/3`（亲眼见证 macOS Seatbelt 拒绝越界写 `/tmp/nexus_v41_outside_forbidden.txt: Operation not permitted`）、`v41_live_marketplace_and_mcp` `2/2` 与 `nexus-cli` 冻结/遥测 `8/8`，冻结测试 `935f49b` 0 字节差异，9 张 2880×1800 截图全部 PIL 校验通过、0 残留进程。

### 1.2 冷峻源码深挖拆穿的 4 项真实内核接线缺陷（`M2-K1` ~ `M2-K4`）
如果不看源码只看 UI 截图，很容易给本轮打到 88+；但本审稿官逐行审计源码后，发现以下 **4 项被 UI 外表掩盖的真实架构断层**，这是本轮 12 维止步 `81.8` 的根本原因：

1. **M2-K1（P0 · SubAgent LLM 自主递归尚未贯通，且已完成节点 Token 永远归零）**：
   - [crates/nexus-graph/src/subagent.rs:20,75-80](file:///Users/vincentadamnemessis/.t3/projects/nexus/crates/nexus-graph/src/subagent.rs#L20) 仍硬编码 `pub const MAX_SUBAGENT_DEPTH: u8 = 1`；且 [crates/nexusd/src/kernel/subagent.rs:55-71](file:///Users/vincentadamnemessis/.t3/projects/nexus/crates/nexusd/src/kernel/subagent.rs#L55-L71) 的 `subagent_tools` 剥离了子 Agent 的 `dispatch_subagent` 工具，`execute_dispatch_subagent_tool` 忽略了 `parent_run_id` 且未调用 `reserve_subagent_tree_slot`。因此当前 L1→L2→L3 树**仅能通过外部 `DispatchChildSubAgent` RPC 触发，大模型自身无法真正递归派发孙子 Agent**！
   - `run_subagent` 完成后调用 `finish_subagent_run`（[v3_session.rs:403-411](file:///Users/vincentadamnemessis/.t3/projects/nexus/crates/nexusd/src/kernel/v3_session.rs#L403-L411)）从未把 SSE usage 写回 `SubAgentRunEntry.token_usage_in/out`，导致图 `06` 已完成节点 `sa_l2_kernel_quota` 显示 `0↑ / 0↓`。
   - `SubAgentTreePanel.tsx:175-318` 节点仅显示摘要与按钮，尚无点击查看子 Agent 完整日志/执行记录的抽屉。
2. **M2-K2（P0 · 定时任务 UI 元数据停留在浏览器 `localStorage`，与 `nexusd` 后端割裂）**：
   - [apps/desktop/src/App.tsx:107-135,2143-2259](file:///Users/vincentadamnemessis/.t3/projects/nexus/apps/desktop/src/App.tsx#L107-L135) 将定时任务的 `prompt`、`project_id`、`session_id`、`next_run_at_ms`、`last_run_status`、`last_session_id` 全部存放在浏览器 `localStorage`（`nexus.scheduled_tasks.meta.v1`）并在前端推算；
   - 而后端 [crates/nexusd/src/kernel/v4_scheduler.rs:335-352](file:///Users/vincentadamnemessis/.t3/projects/nexus/crates/nexusd/src/kernel/v4_scheduler.rs#L335-L352) 的 `execute_task` 仍硬编码 `ProjectId("prj_scheduled")`、把 `task.title` 当 prompt 提交，且服务端真实的 `TaskRuntime` 从未通过 RPC 暴露给前端！另外 `execute_task` 在 `spawn_turn_execution` 异步拉起后立即记为 `"succeeded"`，尚不等模型轮次真正结束。
3. **M2-K3（P1 · 项目向导未展开 `~/` 路径且后端直接丢弃 `worktree_by_default / init_script`）**：
   - [ProjectWizardModal.tsx:62,108,120](file:///Users/vincentadamnemessis/.t3/projects/nexus/apps/desktop/src/components/ProjectWizardModal.tsx#L62) 默认生成 `~/workspace/<name>`，但 [crates/nexusd/src/kernel/rpc.rs:857-1054](file:///Users/vincentadamnemessis/.t3/projects/nexus/crates/nexusd/src/kernel/rpc.rs#L857-L1054) 未做 `~/` 家目录展开，实际克隆/初始化会在 `nexusd` 工作目录下建出字面量 `~` 文件夹；
   - [crates/nexusd/src/kernel/rpc.rs:1032](file:///Users/vincentadamnemessis/.t3/projects/nexus/crates/nexusd/src/kernel/rpc.rs#L1032) 明确写着 `let _ = (worktree_by_default, init_script);`，用户在向导中配置的默认 Worktree 隔离与初始化脚本被直接丢弃，既未持久化也未执行。
4. **M2-K4（P1 · `ResolveToolIcon` 同步阻塞 Tokio 任务 + 4 处目视微瑕）**：
   - [v3_session.rs:883-896,1491-1536](file:///Users/vincentadamnemessis/.t3/projects/nexus/crates/nexusd/src/kernel/v3_session.rs#L883-L896) 在异步 RPC 处理中直接同步调用 `/usr/bin/sips` 与 `/usr/bin/plutil`（未包 `spawn_blocking` 且无子进程超时），存在卡顿 RPC 事件循环风险；
   - 同步记录 4 处目视微瑕（详见第 4 节）：① 绿色 Toggle 滑块右缘越界 2–3px（图 `07`/`08`）；② `治理配额` 副标题末尾 `3` 孤行换行（图 `06`）；③ `ScheduledTasksView.tsx:106-234` 重复手写了缺方向键导航的 `InlineGlassSelect` 未复用 `<GlassSelect>`；④ 中段滚动时 `SessionDetailCard` 胶囊仍叠压顶部消息（`nx-session-detail-safe-band` 无 CSS 规则），且普通会话把仓库根目录标成了「工作树路径」。

---

## 2. Top-21 十二维专业评分演进（`v0.2.0-M1` 78.4 → `v0.2.0-M2` 81.8）

### 2.1 四大支柱汇总

| 支柱 | 权重 | M1 基线 | **M2 新分** | 变化 | 演进评语 |
|---|---:|---:|---:|---:|---|
| **I. 核心内核与执行安全**（D1–D4） | 38% | 84.0 | **85.3** | `+1.3` | 现场实跑 LSP 与 macOS Seatbelt 沙箱全绿，向导路径/URL 护栏规范。 |
| **II. 协同自动化与 DevOps 闭环**（D5–D7） | 24% | 68.8 | **75.7** | **`+6.9`** | 最大增幅支柱：SubAgent 树/配额 + 独立调度台 + 3 源向导落地；受 M2-K1/K2/K3 制约暂未破 85。 |
| **III. 交互表面与多模态体验**（D8–D10） | 24% | 79.0 | **83.3** | **`+4.3`** | R1–R4 全面闭环把桌面/多模态推至 87–88；仅 D10（CLI 实机）仍拖后腿。 |
| **IV. 可观测性、FinOps 与实证严谨性**（D11–D12） | 14% | 78.5 | **80.5** | `+2.0` | DetailCard 真显 `$0.0040`、93/93 实跑全绿；Arena 与缓存分母待 Phase 3 收口。 |
| **十二维加权总分** | **100%** | **78.4** | **81.8** | **`+3.4`** | **精确值 `81.84 / 100`（旧 6 维兼容分 `83.3 → 85.7`，取整 `86`）** |

### 2.2 十二维度逐项对照表

| 编号 | 专业评审维度 | 权重 | M1 | **M2** | 变化 | 实证加扣分依据 |
|---|---|---:|---:|---:|---:|---|
| **D1** | 模型路由、流式协议与多源韧性 | 8% | 84 | **84** | `±0` | 本轮未改动模型层，维持 84。 |
| **D2** | Agent 循环、上下文工程与跨会话记忆 | 10% | 85 | **86** | `+1` | `SessionMinimap` 实作 pointer-capture drag-to-scrub + Portal tooltip；缺跨仓记忆基准。 |
| **D3** | 代码编辑精度、LSP 诊断与事务回滚 | 10% | 83 | **85** | `+2` | 现场实跑 `v41_real_lsp_and_cron_scheduler` 2/2 PASS + Diff 面板点击跳源码预览；post-write 500ms 预算未改。 |
| **D4** | 终端运行时、OS 沙箱与安全治理 | 10% | 84 | **86** | `+2` | 现场实跑 `v41_telemetry_and_sandbox_tmp` 3/3 PASS（实证 macOS Seatbelt 阻断越界写 `/tmp`）+ `InitWorkspaceProject` 防命令/路径注入护栏。 |
| **D5** | 多 Agent 编排、递归治理与无人值守调度 | 10% | 64 | **76** | **`+12`** | RPC 递归树/配额/级联中止 + 独立调度台 + `v4_scheduler.rs` 不再吞错；**扣分**：M2-K1（LLM 自主递归被 `MAX_SUBAGENT_DEPTH=1` 阻断）+ M2-K2（前端 `localStorage` 与后端 `execute_task` 割裂）。 |
| **D6** | Git / Worktree / PR / Issue 全周期闭环 | 8% | 68 | **72** | `+4` | 3 源 Project 新建向导落地；**扣分**：M2-K3（`~/` 未展开 + `worktree_by_default/init_script` 被 `let _ =` 丢弃），且 Worktree 合并/PR/Issue 在 Phase 3。 |
| **D7** | 生态控制面（MCP / ACP / Skills / 市场） | 6% | 78 | **80** | `+2` | 现场实跑 `v41_live_marketplace_and_mcp` 2/2 PASS + MCP 单/双下划线与 manifest `icons` 补齐；热重载控制面在 Phase 4。 |
| **D8** | 多模态、RWI 桌面操控与富预览 | 8% | 81 | **87** | **`+6`** | **R1 & R4 闭环**：macOS `sips` 真 Safari/Finder PNG + 真 Skill `icon.svg` + 真实 `render_html_card` RPC（图 `01`/`05`）；扣分在 `sips` 同步阻塞 Tokio 且缺端到端真 RWI 操控实拍。 |
| **D9** | 桌面 UIOS 工艺、微件统一与无障碍/窄窗 | 9% | 82 | **88** | **`+6`** | **R2/R3/R4 闭环**：13 处原生 `<select>` 清零换 `<GlassSelect>`、右键「复制会话 ID」、F1/F3 核销、窄栏双行头、Vitest 34/34 全绿；扣分在绿色 Toggle 越界等 4 处小瑕疵。 |
| **D10** | CLI / TUI 交互体验与 Headless 自动化 | 7% | 73 | **73** | `±0` | 本轮未涉及 CLI，隔离 Vault 补 Key 实机回放继续挂账至 Phase 3。 |
| **D11** | 全链路可观测性、FinOps 成本与缓存口径 | 7% | 79 | **81** | `+2` | `SessionDetailCard` 真显 `$0.0040` USD 与路径；扣分在 SubAgent 完成节点 `0↑/0↓`、`cache_hit_pct` 分母未修与项目消耗排行待 M3。 |
| **D12** | 基准评测严谨性、可复现性与发版卫生 | 7% | 78 | **80** | `+2` | 现场实跑 **93/93 项全绿**、冻结基线 0 B 差异、9 张 2880×1800 截图全 PIL 通过、0 残留；Arena 6 题旧账未修，Top-21 严格排位仍为 **1–21（未识别）**。 |

*(旧 6 维兼容分明细：内核与上下文 87 / LSP·沙箱 85 / 控制面·市场·调度 84 / 多模态·RWI·预览 89 / UIOS·UX 88 / 性能·实战·复现 81，平均 **85.67 → 86 / 100**。)*

---

## 3. Phase 1.5 退回整改单（R1–R4）逐项核销结果

| 退回编号 | 要求事项 | 源码与实机核验结果 | 核销结论 |
|---|---|---|---|
| **R1** | 自动图标前后端真闭环 + 真 macOS App 图标 + MCP 单/双下划线与 manifest | `ConversationCanvas.tsx:910-983` 真实调用 `resolveToolIcon`（带去重缓存）；`v3_session.rs:1491-1549` 用 `plutil`+`sips` 原子生成 64×64 PNG 缓存；图 `01` 实见真 Safari 指南针 PNG、真 Finder 笑脸 PNG、真 Skill 渐变闪电 `icon.svg` 与 `codegraph` 徽章（仅需将 `sips` 迁至 `spawn_blocking` 加超时）。 | **PASS（核销关闭）** |
| **R2** | 清零 13 处原生 `<select>` + M1-W1/W2/W3 + `range` 统一 | 全仓扫描 `<select` **0 命中**；`<GlassSelect>`（451 行）具完整 ARIA/键盘/Portal；`FilePreviewPane` 438px 双行头完整显示 `App.tsx` + 软换行（图 `03`）；`TraceHealthPanel` 滑块已统一 `.nx-uios-range`。 | **PASS（核销关闭）** |
| **R3** | 右键「复制会话 ID」+ DetailCard USD/Worktree + Diff 跳预览 + Minimap 拖拽/Portal | 图 `04` 实证未选中会话右键弹出「复制会话 ID」零裁切；图 `03` 实证 `$0.0040` 与路径；`VirtualizedDiffPanel` 接通 `onOpenFilePreview`；`SessionMinimap` 实作 pointer-capture 拖拽与 Portal tooltip。 | **PASS（核销关闭）** |
| **R4** | 补拍 F1 / F3 与真实 `HtmlCard` | 图 `04b` 实证展开 Inspector 时顶栏 `⋯` 悬浮顶层无遮挡（F1）；图 `02` 实证欢迎页模型气泡无白字透底（F3）；图 `05` 实证真实 `render_html_card` RPC 暗色桥接卡片。 | **PASS（核销关闭）** |

---

## 4. 9 张 2880×1800 Retina 实拍核验与诚实保留的 4 项轻微打磨点

全部 9 张截图均经审稿官重新执行 `PIL.Image.verify()` + `load()`（`LOAD_TRUNCATED_IMAGES = False`）通过并逐张目视审查（`v020_m2_motion.mp4` 为 12fps 帧式合成章节演示，仅作辅证）：

1. **M2-UI1（低 · 图 `07`/`08`）**：绿色 Toggle 开关开启态时白色圆形滑块右缘外凸出绿色轨道约 `2–3px`（CSS `translateX` 偏移量偏大）。
2. **M2-UI2（低 · 图 `06`）**：右侧 438px `子代理树` 顶栏 `并发 3/6 · 累计 4/24 · 最大递归深度 3` 末尾数字 `3` 孤行折行。
3. **M2-UI3（低 · `ScheduledTasksView.tsx:106-234`）**：重复手写了缺方向键导航的 `InlineGlassSelect`，未直接复用公共 `<GlassSelect>`。
4. **M2-UI4（低-中 · 图 `03`/`04`/`04b`）**：中段滚动时右上悬浮 `SessionDetailCard` 触发胶囊仍压在顶部气泡右上角（`nx-session-detail-safe-band` 无 CSS 规则），且非 Worktree 会话将普通仓库根目录标成了「工作树路径」。

---

## 5. 审稿官现场实跑测试门禁表（93 / 93 项全绿）

| 测试套件 | 实跑命令 | 实跑结果 | 耗时 |
|---|---|---|---:|
| Desktop 全量 Vitest（含 `v020_m2_phase2` 6 项、冻结 `t25` 6 项） | `npx vitest run` | **6 文件 / 34 PASS** | 3.79s |
| `nexusd` 库单测（含 R1/M2 配额、调度、向导安全） | `cargo test -p nexusd --lib` | **40 PASS** | 0.84s |
| 调度器与 Observer SSE 集成测试 | `cargo test -p nexusd --test t15_v4_scheduler_and_observer_sse` | **3 PASS** | 0.50s |
| 共享 PTY 集成测试 | `cargo test -p nexusd --test v4c_session_pty` | **1 PASS** | 0.40s |
| 真外部 LSP 与 Cron 自动触发集成测试 | `cargo test -p nexusd --test v41_real_lsp_and_cron_scheduler` | **2 PASS** | 3.07s |
| 遥测与 macOS Seatbelt 沙箱 TMPDIR 测试 | `cargo test -p nexusd --test v41_telemetry_and_sandbox_tmp` | **3 PASS** | 0.78s |
| 在线市场与 MCP 集成测试 | `cargo test -p nexusd --test v41_live_marketplace_and_mcp` | **2 PASS** | 2.50s |
| CLI 冻结测试与遥测测试 | `cargo test -p nexus-cli --test v4_p0_cli_red --test approval_race_tui --test v41_cli_telemetry` | **8 PASS** | 0.07s |
| **合计** | **只读实跑，冻结测试 `935f49b` 0 B 差异** | **93 / 93 PASS** | — |

---

## 6. 正式放行裁决与 Phase 2.5 热修 + Phase 3 准入清单

- **裁决**：**正式核销 Phase 1.5（R1–R4 全项关闭），对 Phase 2（`v0.2.0-M2`）给予 `CONDITIONAL PASS` 并放行进入 Phase 3（`v0.2.0-M3`）**；但强制要求主控线程在推进 Phase 3 前/同期先用轻量 **Phase 2.5 热修** 清零以下 4 项硬账（下轮 M3 送审必查）：
  1. **M2-K1（P0）**：解除 `nexus-graph` 的 `MAX_SUBAGENT_DEPTH = 1` 硬编码，让 SubAgent 工具链路受 `SubAgentGovernanceConfig` 动态治理并把 `token_usage_in/out` 写回 `SubAgentRunEntry`，同时给 `SubAgentTreePanel` 节点补上点击查看子代理日志；
  2. **M2-K2（P0）**：把定时任务 `prompt / project_id / session_id` 与服务端 `TaskRuntime` 真实通过扩展 RPC 持久化并下发前端（摆脱 `localStorage` 假象），让 `execute_task` 真正按绑定项目与真实 `prompt` 执行；
  3. **M2-K3（P1）**：`InitWorkspaceProject` 正确展开 `~/` 家目录路径，持久化并落实 `worktree_by_default` 与 `init_script`；
  4. **M2-K4（P1）**：`ResolveToolIcon` 的 `sips`/`plutil` 迁入 `spawn_blocking` 并加超时，顺手修复绿色 Toggle 滑块越界、`治理配额` 换行与 `InlineGlassSelect` 复用。
- **Phase 3（`v0.2.0-M3`）核心目标**（冲刺 12 维 **88+**）：Git/Worktree 合并回主分支与清旧分支、PR 控制台、Issue 控制台、项目消耗排行（同步修正 `cache_hit_pct` 分母公式为 `cached / (input + cached)`），并同步收口 V4.1 遗留的 **隔离 Vault 带 Key CLI 实机回放** 与 **Arena M02/R03 口径修正**！
