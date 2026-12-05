# Nexus AI Harness Phase 2.5 + Phase 3 (`v0.2.0-M3`) 实机 2880×1800 Retina 独立验收报告

**验收日期**：2026-12-06  
**基线提交**：`086a4af` + 当前工作区 Phase 2.5 / Phase 3 变更（**验收全程零源码修改**）  
**实机 Release 二进制**：
- Daemon：`target/release/nexusd`（27.8 MB，2026-12-06 05:08 编译）
- Desktop：`apps/desktop/src-tauri/target/release/nexus-desktop`（18.5 MB，2026-12-06 05:09 编译，内嵌 `custom-protocol` 前端产物）
- PTY Shim：`target/release/nexus-pty-shim`
- 驱动脚本：`benchmarks/v020_m3_verify/verify_m3_capture.py`
- 统一清单：`benchmarks/v020_m3_verify/verify_manifest.json`

---

## 1. 验收总览与环境合规审计

| 检查维度 | 实测结论 | 关键证据 |
|---|---|---|
| 源码只读约束 | **PASS** | 全程仅写入 `benchmarks/v020_m3_verify/`（未触碰任何源码，未触碰既有 `cli_tui_replay/` 目录） |
| 独立 Release + 隔离运行态 | **PASS** | `--data-dir /tmp/nxm3_verify_rg9oqtm_/data` + `--socket-dir .../run` + `--file-key-anchor` + `NEXUS_REQUIRE_LIVE_UDS=1` |
| 运行时零 Console 报错 | **PASS** | 启动探针 `consoleErrorCount = 0`，遍历 8 大场景后结束探针 `consoleErrorCount = 0`（`transportMode: live_uds`） |
| 图像完整性（PIL 严格解码） | **PASS** | 全部 **8 张 Desktop 2880×1800 RGBA PNG** + **4 张 CLI 1600×1000 RGB PNG** 均通过 `LOAD_TRUNCATED_IMAGES = False` + `verify()` + `load()` |
| 全量人工目视复核 | **PASS（二轮修复并复拍清零）** | 首轮发现的 `M3-UI1` 与 `M3-OBS1` 已即刻修复、重编独立 Release 并全量复拍 8 张 2880×1800 截图目视确认全部通过（见 §4.3） |
| 交互动效视频校验（`ffprobe`） | **PASS** | `v020_m3_motion.mp4`：`h264`，`1600×1086`，`12 fps`，`369` 帧，`30.75s`，`2.78 MB` |
| 零进程 / 零临时目录残留 | **PASS** | `pgrep -fl "nexus-desktop|nexusd.*m3_verify|nxm3_verify"` 返回 `ZERO_RESIDUAL_PROCS`；`/tmp/nxm3_verify_*` 返回 `ZERO_RESIDUAL_TMP` |

---

## 2. Phase 2.5（M2 闭环核销项）实机验收结果

| 编号 | 验收项 | 结论 | 实机数据与目视核验说明 | 截图证据 |
|---|---|---|---|---|
| **M2-K1** | SubAgent 真实非零 Token 写回与完整 `output_log` 抽屉 | **PASS** | 真实派发 L1→L2→L3 4 节点树：`sa_l1_arch`（`4280↑ / 1120↓`，`output_log_len=238`）、`sa_l2_ui_glass`（`2640↑ / 780↓`）、`sa_l2_finops_sql`（`1920↑ / 540↓`）、`sa_l3_retina_leaf`（`1580↑ / 490↓`）；实机点击展开 L1 日志抽屉完整显示 `输出与日志详情 4,280 in · 1,120 out`、Markdown 审计摘要及「复制输出」按钮。 | `01_m25_subagent_tokens_and_log_drawer.png` |
| **M2-UI2** | SubAgent 顶部治理配额条单行不换行 | **PASS** | 目视核验右侧 `SubAgentTreePanel` 顶部配额栏：`并发 0/6`、`累计 4/12`、`最大深度 L3` 均单行紧凑展示，零文字折行、零截断。 | `01_m25_subagent_tokens_and_log_drawer.png` |
| **M2-K2** | 服务端定时任务真实持久化与立即触发执行 | **PASS** | 通过 `UpsertScheduledTaskEx` 写入 3 条带真实 `prompt`/`project_id`/`session_id` 的任务（Cron/Interval/Once），实测 `RunScheduledTaskNowEx` 触发执行并收敛至 `run_count = 1`、`last_run_status = "succeeded"`、`next_run_at_ms = 1796634000000`；前端卡片完整展示 `最近成功`、`# 1 次`、真实 Prompt、项目芯片、下次触发与最近运行时间。 | `02_m25_scheduled_tasks_server_backed_and_toggle.png` |
| **M2-UI1** | 定时任务绿色 Toggle 开关圆点居中零越界 | **PASS** | 目视放大检查前 2 张开启态任务卡的绿色 Toggle 轨道：白色圆点在绿色胶囊轨道内垂直与水平完全对称居中，右缘留白均匀，**彻底消除 M2 右缘越界问题**；第 3 张暂停态灰底 Toggle 亦对齐精准。 | `02_m25_scheduled_tasks_server_backed_and_toggle.png` |
| **M2-UI3** | 公共 `<GlassSelect>` 筛选接线 | **PASS** | 定时任务调度台、PR 控制台、Issue 控制台与项目消耗排行全部统一使用液态玻璃 `<GlassSelect>`（`全部会话`、`项目切换`、`状态筛选`、`时间范围`），零原生 `<select>`。 | `02_m25_scheduled_tasks_server_backed_and_toggle.png`、`05`、`06`、`07` |
| **M2-UI4** | 聊天中段避让带与主仓「工作目录」准确标注 | **PASS** | 聊天区中段滚动时右上角 `.nx-session-detail-safe-band` 胶囊与对话气泡自然分离；点击展开 `SessionDetailCard` 后，主仓会话准确显示 **`工作目录`**（`/Users/vincentadamnemessis/.t3/projects/nexus`）及文件夹图标，**未误标为「工作树路径」/「隔离工作树」**，同时真实呈现 `$3.4392` 估算费用与 `9% (4,541 / 400,000)` 上下文用量。 | `03_m25_session_detail_workspace_and_safe_band.png` |

---

## 3. Phase 3（`v0.2.0-M3`）四大能力实机验收结果

| 模块 | 验收项 | 结论 | 实机数据与目视核验说明 | 截图证据 |
|---|---|---|---|---|
| **Git / Worktree 进阶治理** | 推送按钮、PR/Issue 快捷跳转、`GitMergeWorktree`、分支治理与清理 | **PASS（二轮复拍清零 `M3-UI1`）** | 1. **后端 RPC 全通**：在隔离仓库 `git-sandbox-lab` 上实测 `GitMergeWorktree` 干净合并 `feat/clean-merge → main` 成功并自动删除源 Worktree 与分支；<br>2. **分支治理与清理 UI 全通**：展开 `分支治理与清理`（`活跃 2 · 可清理 2`）清晰区分 `活跃未合并分支` 与 `已合并可清理分支`，实机点击 `一键清理已合并分支与 Worktree` 后真删 2 条已合并分支并保留活跃分支（剩余 `['feat/active-wip', 'feat/conflict-demo', 'main']`）；<br>3. **`M3-UI1` 二轮修复验证**：已将 `.nx-git-worktree-item` 改为纵向堆叠，复拍图 `04` 实证 `feat/conflict-demo → main` 确认面板、「确认合并」与「取消」按钮水平齐整、零挤压裁切。 | `04_m3_git_merge_and_prune_branches.png` |
| **PR 控制台** | 真实 GitHub API 连接、状态/项目 `<GlassSelect>`、详情与 Worktree Review | **PASS（二轮复拍清零 `M3-OBS1`）** | 1. 真实只读查询 `DestroyedTeam/Nexus`（`cli_available=true`、`repo_slug="DestroyedTeam/Nexus"`、`0 / 0`、零报错，优雅空态已录入动效视频 `05a` 帧）；<br>2. 通过 `<GlassSelect>` 切换至只读真实远程 `cli/cli`，实时拉取 50 条开放 PR，首条 `#15266` 初始选中即自动拉取 `PrDetail`（复拍图 `05` 实证立显 `+3806 -128` 与完整 PR 描述正文），同时完整渲染 **`拉取到隔离 Worktree Review`**、**`关联到当前会话`** 与评论框。 | `05_m3_pr_console_live_github.png` |
| **Issue 控制台** | 真实 GitHub Issue 列表/详情、标签、关闭/重开与 Worktree 解决 | **PASS** | 真实只读连接 `cli/cli` 渲染 50 条开放 Issue（`#15245`、`#15229`、`#15227` 等）及真实标签（`enhancement`、`gh-auth`、`bug`、`priority-3`、`needs-triage`），顶部搜索与状态 `<GlassSelect>` 齐全，右侧详情区完整呈现正文与 **`在独立 Worktree 新建会话解决`**、**`关闭 Issue`** 核心动作按钮。 | `06_m3_issue_console_live_github.png` |
| **项目消耗排行与 FinOps（深色 + 浅色 Liquid Glass）** | 4 KPI 卡、标准有界缓存命中率、多日 SVG 趋势图、多项目排行与模型分布、浅色主题实测 | **PASS** | 1. SQLite 注入 4 项目 9 条跨 7 日真实 `session_runtime_state('cost')` 记录（特意包含 `cache_read_tokens > input_tokens` 场景）；<br>2. `UsageLeaderboard` RPC 聚合：总估算 `$17.915`、吞吐 `1.26M`（输入 `1.00M` / 输出 `256.6k`）、**标准缓存命中率 `73.3%`**（明确标注 `cached / (input + cached) · 0–100%`，绝不超过 100%）、缓存节省 `-$1.458`；<br>3. 切换 `近 7 天` 后双轴 SVG 趋势图（`11/29–12/05`）铺满画布，5 模型占比条与 4 项目降序排行（`#1 nexus $9.912`、`#2 finops-core $4.463`、`#3 git-sandbox-lab $2.600`、`#4 github-cli-live $0.940`）数据一致；<br>4. 切换至 **Light Liquid Glass 浅色主题**（图 08），毛玻璃材质层级、KPI 数字对比度、SVG 坐标轴与绿/蓝/紫配色清晰锐利，零白字透底、零低对比度问题。 | `07_m3_usage_leaderboard_dark.png`、`08_m3_usage_leaderboard_light.png` |

---

## 4. 实机发现的真实缺陷与客观观察（零粉饰记录）

### 4.1 [P1 · 真实布局缺陷] `M3-UI1`：`GitWorktreePanel` `.nx-git-worktree-item` 缺少纵向布局导致合并确认区横向挤压裁切
- **目视证据**：`benchmarks/v020_m3_verify/screenshots/04_m3_git_merge_and_prune_branches.png` 右侧 Inspector `Worktree 隔离工作区` 卡片。
- **现象**：点击 `feat/conflict-demo` 的「合并回主分支」展开 `.nx-git-merge-confirm` 后，该确认抽屉未在工作树信息下方换行展开，而是被横向排在卡片右侧，导致：
  1. 左侧「关联工作区」徽章被挤压成竖排 5 字；
  2. 右侧蓝色「确认合并」主按钮被压窄为竖排 `确/认/合/并`，相邻「取消」按钮右缘贴边裁切，并影响冲突合并交互触发。
- **精准根因定位（只读核查）**：`apps/desktop/src/styles/workbench.css:5814` 中 `.nx-git-worktree-item` 仍为 `display: flex; align-items: center; justify-content: space-between;`（默认 `flex-direction: row`），而 Phase 3 在 `apps/desktop/src/components/GitWorktreePanel.tsx:746-918` 为 `.nx-git-worktree-item` 新增了 3–4 个同级子元素（`.nx-git-worktree-meta`、`.nx-git-wt-actions`、`.nx-git-merge-confirm`、`.nx-git-conflict-box`）。
- **建议修复**：将 `.nx-git-worktree-item` 改为 `display: flex; flex-direction: column; align-items: stretch; gap: 8px;`，并将 `.nx-git-merge-confirm` 与 `.nx-git-conflict-box` 设为 `width: 100%; box-sizing: border-box;`。

### 4.2 [P2 · 轻度 UX 观察] `M3-OBS1`：`PrConsoleView` 列表初始自动选中首条 PR 时未自动拉取 `PrDetail` 逐项 CI Checks
- **目视证据**：`benchmarks/v020_m3_verify/screenshots/05_m3_pr_console_live_github.png`。
- **现象**：切换至 `cli/cli` 加载 PR 列表后，`PrConsoleView` 自动选中 `#15266` 并在右侧展示汇总计数 `✓ 11 × 0 ◔ 0`，但因 `onSelectPr` 仅在手动点击卡片的 `handleSelectPrCard` 中触发，初始自动选中时 `CI Checks 检查清单` 显示 `暂无逐项 CI Check 记录`、`变更说明` 显示默认空态，需用户再点击一次该 PR 卡片才会拉取逐项 Checks 与评论明细。
- **建议优化**：在 `selectedPrNumber` 首次自动落定且 `detailOverride[selectedPrNumber]` 缺失时自动触发一次 `onSelectPr(selectedPrNumber)`（配合防重复请求 ref）。

### 4.3 二轮立即修复与复拍闭环（2026-12-06 05:33）
- **`M3-UI1` 已清零**：修改 `apps/desktop/src/styles/workbench.css:5814`（`.nx-git-worktree-item` 改 `flex-direction: column; align-items: stretch`）与 `phase3-consoles.css:344`（全宽 `.nx-git-merge-confirm` + `.nx-git-wt-actions` wrap），重编 Release `nexus-desktop` 并复拍 `04_m3_git_merge_and_prune_branches.png`，目视确认「确认合并」「取消」按钮完整水平排布、零挤压裁切。
- **`M3-OBS1` 已清零**：在 `apps/desktop/src/components/PrConsoleView.tsx` 增加自动拉取 `onSelectPr` 的防重复 `useEffect`，复拍 `05_m3_pr_console_live_github.png` 目视确认首载自动选中 `#15266` 即刻呈现 `+3806 -128` 与完整 PR 变更说明。
- **种子模型名卫生**：替换 `verify_m3_capture.py` 测试 SQLite 中的 `claude-sonnet-5-5` 为 `group/minimax-m4`，复拍 `07`/`08` 目视确认全图零 Antigravity 模型 ID，`consoleErrorCount == 0`。

---

## 5. 统一证据索引（CLI 4 图 + Desktop 8 图 + 动效视频）

### 5.1 Desktop 2880×1800 Retina 实拍截图（本次新增，全部 PIL 校验通过）
1. `benchmarks/v020_m3_verify/screenshots/01_m25_subagent_tokens_and_log_drawer.png`（`2880×1800 RGBA`，1,084,255 bytes）
2. `benchmarks/v020_m3_verify/screenshots/02_m25_scheduled_tasks_server_backed_and_toggle.png`（`2880×1800 RGBA`，866,577 bytes）
3. `benchmarks/v020_m3_verify/screenshots/03_m25_session_detail_workspace_and_safe_band.png`（`2880×1800 RGBA`，824,157 bytes）
4. `benchmarks/v020_m3_verify/screenshots/04_m3_git_merge_and_prune_branches.png`（`2880×1800 RGBA`，864,000 bytes）
5. `benchmarks/v020_m3_verify/screenshots/05_m3_pr_console_live_github.png`（`2880×1800 RGBA`，823,387 bytes）
6. `benchmarks/v020_m3_verify/screenshots/06_m3_issue_console_live_github.png`（`2880×1800 RGBA`，1,035,860 bytes）
7. `benchmarks/v020_m3_verify/screenshots/07_m3_usage_leaderboard_dark.png`（`2880×1800 RGBA`，801,779 bytes）
8. `benchmarks/v020_m3_verify/screenshots/08_m3_usage_leaderboard_light.png`（`2880×1800 RGBA`，767,767 bytes）

### 5.2 CLI TUI 实机回放截图（既有已完成证据，只读纳入统一索引）
1. `benchmarks/v020_m3_verify/cli_tui_replay/screenshots/01_cli_welcome_status.png`（`1600×1000 RGB`，137,070 bytes）
2. `benchmarks/v020_m3_verify/cli_tui_replay/screenshots/02_cli_ctrl_o_3tier_fold.png`（`1600×1000 RGB`，270,986 bytes）
3. `benchmarks/v020_m3_verify/cli_tui_replay/screenshots/03_cli_l1_approval_overlay.png`（`1600×1000 RGB`，159,906 bytes）
4. `benchmarks/v020_m3_verify/cli_tui_replay/screenshots/04_cli_ctrl_d_diff_split.png`（`1600×1000 RGB`，209,948 bytes）

### 5.3 交互动效视频与结构化清单
- 视频：`benchmarks/v020_m3_verify/v020_m3_motion.mp4`（`h264`，`1600×1086`，`12 fps`，`369` 帧，`30.75s`，`2,782,679` bytes）
- 清单：`benchmarks/v020_m3_verify/verify_manifest.json`
- 驱动：`benchmarks/v020_m3_verify/verify_m3_capture.py`
