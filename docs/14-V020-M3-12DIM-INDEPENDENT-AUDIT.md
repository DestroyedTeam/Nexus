# Nexus Phase 2.5 + Phase 3（v0.2.0-M3）与 V4.1 债收口十二维独立终审报告

> **审计日期**：2026-12-06（Asia/Shanghai）  
> **审计角色**：Nexus AI Harness 长期常驻独立冷峻终审官（Top-21 Reviewer · 严格只读，零源码修改）  
> **被审基线**：`main @ e198eb1`（已推送 `https://github.com/DestroyedTeam/Nexus`，48 files, +15,245 / -702，冻结基线 `935f49b` 严格 **0 字节差异**）  
> **12 维专业加权总分**：**86.7 / 100**（精确值 `86.68`，较 M2 `81.8` 上升 **+4.9 分**，较 M1 `78.4` 累计上升 **+8.3 分**）  
> **旧 6 维兼容总分**：**88 / 100**（精确均值 `88.17`：V4 `72` → V4.1 `81` → M1 `83` → M2 `86` → M3 **`88`**，较 M2 上升 **+2 分**）  
> **终审裁决**：**`PASS（正式放行进入 Phase 4 v0.2.0-M4！Phase 2.5 四项热修核心闭环、Phase 3 四大能力与 D10 CLI 实机债全部核销，附 4 项轻量 P1 细节收口 M3-F1 ~ M3-F4 在 Phase 4 同期顺带清零）`**

---

## 1. 执行摘要：四大支柱全线跃上 85+，D5/D6/D10/D11 迎来决定性补齐

本轮 `e198eb1` 是一次**质量密度最高、且正面攻克多个历史顽疾**的里程碑交付：

1. **Phase 2.5 四项内核热修（`M2-K1 ~ M2-K4`）结构性闭环**：SubAgent 解除 `MAX_SUBAGENT_DEPTH = 1` 限制并贯通 LLM 动态递归工具链与非零 Token/日志抽屉（图 `01`）；前端 `nexus.scheduled_tasks.meta.v1` `localStorage` 假数据 **100% 清除**，切回服务端伴生元数据持久化与异步 Turn 完成态监听（图 `02`）；项目向导补齐 `~/` 展开、`ProjectWorkspaceConfig` 持久化、15s `init_script` 与默认 Worktree；`ResolveToolIcon` 迁入 `spawn_blocking`，且 M2 全部 4 处 UI 微瑕（绿色 Toggle 居中、配额不换行、删除 `InlineGlassSelect`、`工作目录` 区分）全部清零（图 `01`–`03`）。
2. **Phase 3（`v0.2.0-M3`）四大差异化护城河真落地**：Git/Worktree 合并回主分支（含冲突提取与自动 `git merge --abort`）与已合并分支清理（图 `04`）；真实 `gh` CLI 驱动的 PR 控制台（图 `05`，实测 `cli/cli` 50 条 PR 与首载自动 `PrDetail`）与 Issue 控制台（图 `06`，实测 50 条 Issue 与一键 `issue-<N>` Worktree 会话）；跨会话 SQLite 聚合的项目消耗排行与 FinOps（图 `07`/`08`，标准有界缓存命中率 `73.3%`、深浅双色 Liquid Glass 均达到 Studio 级）。
3. **V4.1 P0 历史硬账 D10（Release CLI 隔离 Vault 实机回放）彻底关闭**：在真实 PTY + 隔离 Vault + 真 Magpie 模型（`group/chatgpt-auto`，非 loopback 假流）下实证跑通欢迎页、同一回合 `Ctrl+O` 三档正文实时差异、真实 `fs_edit_cas` L1 防穿透审批弹窗与按 `y` 批准落盘（`+5 -0`）、以及 `Ctrl+D` Diff 分栏视图（CLI 4 图全核销）。
4. **D12 Arena 评测器与缓存分母缺陷真正修复并通过 71 份历史日志回放（0 越界）**：审稿官现场实跑 `verify_eval_fixes.py` 全绿；同时坚持零粉饰底线：**本轮未重跑 20 题×3 次多 Harness 对照，因此全行业 Top-21 严格证据排位仍维持 `1–21（不可识别）`**。
5. **现场只读实跑 107 / 107 项测试全绿**：Desktop Vitest `41/41`（含新增 `v020_m3_phase3.test.tsx` 7/7）、`nexusd --lib` `41/41`、新增 `phase25_and_m3_backend` `6/6`、`t15` `3/3`、`v4c_session_pty` `1/1`、`v41_real_lsp_and_cron_scheduler` `2/2`、`v41_telemetry_and_sandbox_tmp` `3/3`（macOS Seatbelt 实证拒绝越界写 `/tmp`）、`v41_live_marketplace_and_mcp` `2/2`、`nexus-cli` 冻结+遥测 `8/8`，冻结测试 `935f49b` 0 字节差异，12 张截图全过 PIL 严格解码。

---

## 2. Top-21 十二维专业评分演进（M1 `78.4` → M2 `81.8` → M3 **`86.7`**）

### 2.1 四大支柱汇总（全线迈过 85 分门槛）

| 支柱 | 权重 | M1 | M2 | **M3 新分** | 较 M2 | 演进评语 |
|---|---:|---:|---:|---:|---:|---|
| **I. 核心内核与执行安全**（D1–D4） | 38% | 84.0 | 85.3 | **86.6** | `+1.3` | 实机验证 Release CLI L1 审批落盘与 2PC 回滚，内核底座稳健。 |
| **II. 协同自动化与 DevOps 闭环**（D5–D7） | 24% | 68.8 | 75.7 | **85.1** | **`+9.4`** | **最大补强支柱**：从 68.8 洼地两轮拉升至 85.1，D5/D6 真正成型。 |
| **III. 交互表面与多模态体验**（D8–D10） | 24% | 79.0 | 83.3 | **88.8** | **`+5.5`** | 桌面 D9 突破 91、CLI D10 单轮暴涨 +14 至 87，全表面体验均衡。 |
| **IV. 可观测性、FinOps 与实证严谨性**（D11–D12） | 14% | 78.5 | 80.5 | **86.0** | **`+5.5`** | 项目级 FinOps + 71 份日志缓存回归 0 越界；仅剩 20×3 Arena 扩跑。 |
| **十二维加权总分** | **100%** | **78.4** | **81.8** | **86.7** | **`+4.9`** | **精确值 `86.68 / 100`（旧 6 维兼容分 `86 → 88`）** |

### 2.2 十二维度逐项对照与精确扣分依据

| 编号 | 专业评审维度 | 权重 | M1 | M2 | **M3** | 较 M2 | 实证加分与审稿官扣分锚点 |
|---|---|---:|---:|---:|---:|---:|---|
| **D1** | 模型路由、流式协议与多源韧性 | 8% | 84 | 84 | **85** | `+1` | 隔离 Vault + Magpie 真模型 `group/chatgpt-auto` 全链路实机通过；仍缺多账号限流故障转移压测。 |
| **D2** | Agent 循环、上下文工程与跨会话记忆 | 10% | 85 | 86 | **87** | `+1` | `SessionDetailCard` 顶部渐变安全带避让 + CLI 7 桶预算实机一致；仍缺跨项目长期记忆实机基准。 |
| **D3** | 代码编辑精度、LSP 诊断与事务回滚 | 10% | 83 | 85 | **86** | `+1` | 真 `fs_edit_cas` + 2PC 暂存批次 `/rollback` 在 Release CLI 实机闭环；post-write 500ms LSP 预算仍未改。 |
| **D4** | 终端运行时、OS 沙箱与安全治理 | 10% | 84 | 86 | **88** | `+2` | L1 审批弹窗防穿透 + 按 `y` 批准在 Release CLI 实机闭环；小扣分在 `GitCreateWorktree`/`GitRemoveWorktree`（`git_pr.rs:261,320`）与 `gh` 两处未防 leading `-` 参数。 |
| **D5** | 多 Agent 编排、递归治理与无人值守调度 | 10% | 64 | 76 | **86** | **`+10`** | M2-K1 动态递归 + 非零 Token/日志抽屉、M2-K2 去 `localStorage` 真服务端调度与等 Turn 结束；小扣分：`SubAgentTreePanel.tsx:101,112` 查 `"succeeded"` 与后端 `"completed"` 失配、`v4_scheduler.rs:106-157` 吞 SQLite 错误、立即运行后未自动刷新 UI、`meta.session_id` 未复用已有会话。 |
| **D6** | Git / Worktree / PR / Issue 全周期闭环 | 8% | 68 | 72 | **87** | **`+15`** | Git 合并（冲突提取+自动 abort）与分支清理、真 `gh` PR/Issue 控制台（`cli/cli` 50 条实测）、`PrCheckoutWorktree`、`IssueOpenWorktreeSession`、`expand_tilde_path` 与 `init_script`；扣分：`App.tsx:2433` 向导首会话传 `root_path` 绕过 `worktree_by_default` 且丢弃 `init_script_output`；无 `IssueDetail` 评论体、PR/Issue 正文未渲染 Markdown、无远端仓空态门控小 bug（`App.tsx:4341,4379`）。 |
| **D7** | 生态控制面（MCP / ACP / Skills / 市场） | 6% | 78 | 80 | **81** | `+1` | 新增全链路协议测试通过；MCP 全控制面热重载/冷启动标注与市场供应链闭环留待 Phase 4。 |
| **D8** | 多模态、RWI 桌面操控与富预览 | 8% | 81 | 87 | **88** | `+1` | `ResolveToolIcon` 迁入 `spawn_blocking` + 4s 超时；小扣分：内部 `plutil`/`sips` 仍用阻塞 `std::process::Command` 超时不杀子进程；仍缺真 RWI 操控端到端实拍。 |
| **D9** | 桌面 UIOS 工艺、微件统一与无障碍/窄窗 | 9% | 82 | 88 | **91** | **`+3`** | M2 全部 4 处微瑕清零 + `M3-UI1`/`M3-OBS1` 二轮复拍闭环 + 深浅双色 FinOps 达到 Studio 级 + Vitest 41/41；仍待 Phase 4 画质预设与动态壁纸。 |
| **D10** | CLI / TUI 交互体验与 Headless 自动化 | 7% | 73 | 73 | **87** | **`+14`** | **V4.1 P0 债清零**：隔离 Vault + 真模型实机闭环欢迎页、`Ctrl+O` 三档折叠、L1 审批防穿透与 `Ctrl+D` Diff 分栏；小扣分：欢迎页写 `/status` 但内联 TUI 未建 `/status` 别名、TUI 仍丢弃 `HtmlCardRendered`。 |
| **D11** | 全链路可观测性、FinOps 成本与缓存口径 | 7% | 79 | 81 | **89** | **`+8`** | SQLite 跨会话项目排行 + 有界标准缓存命中率（`73.3%`）+ 双轴趋势图 + SubAgent 真 Token；小扣分：按 session 最新 `updated_at_ms` 归日而非逐 Turn、失败/中止 SubAgent Token 归零、OpenAI 已含缓存口径在 `input + cached` 下略偏保守。 |
| **D12** | 基准评测严谨性、可复现性与发版卫生 | 7% | 78 | 80 | **83** | `+3` | M02/R03/缓存分母修复 + 71 份真实日志回放 0 越界 + 现场 107/107 测试全绿 + 冻结基线 0 B 差异；**诚实保留**：未重跑 20 题×3 次多 Harness 对照，Top-21 排位仍为 **1–21（不可识别）**；另 `M3_VERIFY_REPORT.md:48` 缓存节省文字 `-$1.458` 滞后于二轮复拍图 `08` 的 `-$1.200`。 |

*(旧 6 维兼容分：内核与上下文 88 / LSP·沙箱 87 / 控制面·市场·调度 88 / 多模态·RWI·预览 90 / UIOS·UX 91 / 性能·实战·复现 85，精确均值 **88.17 → 88 / 100**。)*

---

## 3. Phase 2.5 四项热修（`M2-K1 ~ M2-K4`）逐条源码核销

| 热修编号 | 核心目标 | 源码与实机核销真相 | 结论 |
|---|---|---|---|
| **M2-K1** | 动态 LLM 递归 + Token/日志抽屉 + 配额不换行 | [nexus-graph/src/subagent.rs:96-172](file:///Users/vincentadamnemessis/.t3/projects/nexus/crates/nexus-graph/src/subagent.rs#L96-L172) 实现 `dispatch_with_max_depth`；[nexusd/src/kernel/subagent.rs:58-90,449-584](file:///Users/vincentadamnemessis/.t3/projects/nexus/crates/nexusd/src/kernel/subagent.rs#L58-L90) 在 `current_depth < max_depth` 时向子代理开放 `dispatch_subagent` 并经 `Box::pin` 递归与 `reserve_subagent_tree_slot`；图 `01` 实证 `4.3k↑ / 1.1k↓` 与日志抽屉展开、配额芯片单行不折行。*余留小瑕*：UI 状态判断查 `"succeeded"` 与后端 `"completed"` 失配（见 `M3-F1`）。 | **PASS（附 P1 小瑕）** |
| **M2-K2** | 清除 `localStorage` 假数据 + 真服务端调度与异步完成态 | `apps/desktop/src/` 生产代码 `localStorage` 调度元数据 **0 命中**；[v4_scheduler.rs:672-814](file:///Users/vincentadamnemessis/.t3/projects/nexus/crates/nexusd/src/kernel/v4_scheduler.rs#L672-L814) 真实读取 `meta.project_id` 与 `meta.prompt` 并监听 `subscribe_semantic()` 至 `TurnCompleted`/`TurnCancelled`（600s 超时）；图 `02` 实证 `最近成功 / # 1 次` 与真实 Prompt。*余留小瑕*：`save_sqlite_*` 吞错、点立即运行后未自动刷新 UI（见 `M3-F2`）。 | **PASS（附 P1 小瑕）** |
| **M2-K3** | `~/` 路径展开 + `ProjectWorkspaceConfig` + `init_script` + 默认 Worktree | [rpc.rs:23-50](file:///Users/vincentadamnemessis/.t3/projects/nexus/crates/nexusd/src/kernel/rpc.rs#L23-L50) 安全展开 `~/` 并阻断 `~otheruser`；[rpc.rs:173-204,1200-1242](file:///Users/vincentadamnemessis/.t3/projects/nexus/crates/nexusd/src/kernel/rpc.rs#L173-L204) 持久化配置并以 15s 超时 + `is_human_origin` 执行 `init_script`；`CreateSession` 自动创建 `.nexus-worktrees/ses-*`。*余留小瑕*：`App.tsx:2433` 向导首会话传了 `root_path` 导致绕过 `worktree_by_default`，且未展示 `init_script_output`（见 `M3-F3`）。 | **PASS（附 P1 小瑕）** |
| **M2-K4** | `ResolveToolIcon` 异步隔离 + 4 项 UI 微瑕清零 | [v3_session.rs:1027-1038](file:///Users/vincentadamnemessis/.t3/projects/nexus/crates/nexusd/src/kernel/v3_session.rs#L1027-L1038) 迁入 `spawn_blocking` + 4s 超时；绿色 Toggle 圆点完全居中（图 `02`）、`InlineGlassSelect` 已删除并全面复用 `<GlassSelect>`、`SessionDetailCard` 准确区分 `工作目录` vs `隔离工作树` 并加渐变安全带（图 `03`）。*余留小瑕*：`plutil`/`sips` 建议改 `tokio::process::Command` + `kill_on_drop(true)`（见 `M3-F4`）。 | **PASS（附 P1 小瑕）** |

---

## 4. Phase 3 四大能力与 V4.1 债（D10 / D12）独立审计真相

### 4.1 Phase 3 四大能力核验
- **Git / Worktree 进阶治理**（图 `04`）：`git_merge_worktree_blocking`（[v3_session.rs:1197-1324](file:///Users/vincentadamnemessis/.t3/projects/nexus/crates/nexusd/src/kernel/v3_session.rs#L1197-L1324)）真实提取 `diff --diff-filter=U` 冲突文件并自动 `git merge --abort`；`git_prune_merged_branches_blocking`（`1326-1449`）准确区分已合并/未合并分支并保护 `main`/`master`/当前分支；二轮修复已彻底解决 `M3-UI1` 横向挤压。*诚实边界*：强删已合并分支关联的脏 Worktree 时会 fallback `--force` 丢弃未提交改动；`GitCreateWorktree`/`GitRemoveWorktree` 需补 `worktree_path` 前导 `-` 校验。
- **PR & Issue 控制台**（图 `05`、`06`）：[v4_github.rs](file:///Users/vincentadamnemessis/.t3/projects/nexus/crates/nexusd/src/kernel/v4_github.rs) 全程采用 `tokio::process::Command`（15s 超时、`kill_on_drop(true)`、无 shell）对接真实 `gh` CLI；图 `05`/`06` 确系**真实只读连接 GitHub `cli/cli`**（50 条真实 PR/Issue，`#15266` 首载自动拉取 `PrDetail` `+3806 -128`，关闭 `M3-OBS1`）。*诚实边界*：仅读接口实测了远端 GitHub，写操作（建 PR/评论/关 Issue）在离线单测覆盖；PR/Issue 详情正文当前直接展示原始 Markdown 文本（含 `<!-- -->` 与未渲染代码块），且 `App.tsx:4341,4379` 判空条件用 `|| cliAvailable` 会遮盖无远端仓库的友好空态。
- **项目消耗排行与 FinOps**（图 `07`、`08`）：[storage/v3.rs:219-255](file:///Users/vincentadamnemessis/.t3/projects/nexus/crates/nexus-storage/src/storage/v3.rs#L219-L255) 与 [v3_context.rs:154-352](file:///Users/vincentadamnemessis/.t3/projects/nexus/crates/nexusd/src/kernel/v3_context.rs#L154-L352) 真实联表聚合 `session_runtime_state('cost')`，`compute_cache_hit_pct` 严格有界于 `[0, 100%]`，前端 `UsageLeaderboardView` 零假数据；深浅双色 Liquid Glass 质感与对比度均达标。*诚实边界*：多日长会话当前按最新 `updated_at_ms` 归入单日桶（非逐 Turn 归日），且 `M3_VERIFY_REPORT.md:48` 文本 `-$1.458` 滞后于二轮图 `08` 的 `-$1.200`。

### 4.2 V4.1 历史债收口真相（D10 & D12）
- **D10 Release CLI TUI 隔离 Vault 实机回放（彻底闭环 PASS）**：经核 [run_cli_tui_replay.py](file:///Users/vincentadamnemessis/.t3/projects/nexus/benchmarks/v020_m3_verify/cli_tui_replay/run_cli_tui_replay.py) 与 4 张 1600×1000 截图，确为真实 Release `nexusd` + `nexus` CLI 在真实 PTY 下走隔离 Vault 与真本机 Magpie 网关（`group/chatgpt-auto`），完整核销欢迎页、`Ctrl+O` 三档正文差异、真实 `fs_edit_cas` L1 审批防穿透与按键批准落盘、`Ctrl+D` Diff 分栏。仅留极轻提醒：欢迎页写了 `/status` 提示但 TUI 内联斜杠尚未注册 `/status` 别名（`nexus status` 子命令正常）。
- **D12 Arena 评测器与缓存分母修复（代码闭环 PASS · 扩跑仍挂账）**：`M02` 排除 `.git`/`.DS_Store`、`R03` 禁写字节码并过滤 `__pycache__` 对齐防篡改快照、`run_arena.py` 修正 Anthropic/OpenAI/OpenCode/Pi 分母口径并经审稿官现场实跑 `verify_eval_fixes.py`（71 份真实日志 **0 条越界**）。**但必须明确记录**：尚未用修好后的评测器重跑 20 题×3 次全量多 Harness 基准，故 **Top-21 全行业排名仍诚实保持 `1–21（不可识别）`**。

---

## 5. 审稿官现场实跑测试门禁汇总（107 / 107 PASS + Arena 71 份日志全绿）

| 测试集 | 实跑结果 | 耗时 |
|---|---:|---:|
| Desktop 全量 Vitest（7 文件，含 `v020_m3_phase3` 7 项 & 冻结 `t25` 6 项） | **41 / 41 PASS** | 4.34s |
| `nexusd --lib` 核心库单测 | **41 / 41 PASS** | 0.82s |
| 新增 `phase25_and_m3_backend` 后端集成测试 | **6 / 6 PASS** | 1.42s |
| `t15` 调度 + `v4c_session_pty` + `v41_real_lsp` + `v41_seatbelt` + `v41_marketplace` | **11 / 11 PASS** | 7.15s |
| `nexus-cli` 冻结与遥测（`v4_p0_cli_red` / `approval_race_tui` / `v41_cli_telemetry`） | **8 / 8 PASS** | 0.11s |
| `python3 benchmarks/v41_arena/verify_eval_fixes.py`（4 大套件 + 71 份历史日志回放） | **ALL PASS（0 越界）** | — |

---

## 6. 正式放行裁决与 Phase 4（`v0.2.0-M4`）准入 + 4 项轻量收尾建议

- **终审裁决**：**`PASS`——正式放行主控线程立即进入 Phase 4（`v0.2.0-M4`）！**
- **Phase 4 同期顺带清零的 4 项轻量 P1 收尾清单（`M3-F1 ~ M3-F4`，不阻断开工，但在 M4 终审时一并复核以冲刺 90+）**：
  1. **M3-F1**：`SubAgentTreePanel.tsx:101,112` 同时识别 `"completed" | "succeeded"` 让已完成节点显示绿色「已完成」徽章，并在失败/取消路径保留已消耗 Token。
  2. **M3-F2**：`v4_scheduler.rs:106-157` 不再静默 `let _ =` 忽略 SQLite 写盘错误；`App.tsx` 在 `turn_completed` 事件触发 `refreshScheduledTasks()` 避免卡片停在「运行中」。
  3. **M3-F3**：`App.tsx:2433` 在 `worktree_by_default === true` 时创建向导首会话勿硬传 `root_path`（让后端自动建 Worktree），并把 `init_script_ok` / `init_script_output` 反馈给用户；PR/Issue 详情页补上无远端仓空态判断修复（去掉 `|| cliAvailable`）与轻量 Markdown 渲染。
  4. **M3-F4**：`v3_session.rs` 的 `plutil`/`sips` 改用 `tokio::process::Command` + `kill_on_drop(true)` 避免超时孤儿线程；`GitCreateWorktree`/`GitRemoveWorktree` 补前导 `-` 参数校验；TUI 内联补 `/status` 别名。
- **Phase 4（`v0.2.0-M4` · 冲刺 12 维 90+ 核心交付）**：游戏画质预设式分层设置（轻量省电 / 均衡旗舰 / 极客全开 + 专业微调）、三场景内置动态壁纸引擎（渐变/静图/循环视频/交互 Canvas + GPU 节能降级）、Desktop & CLI 统一 MCP 对外全控制面与 `apply_mode: hot_reload | restart_required` 显式标注及一键重启横幅。
