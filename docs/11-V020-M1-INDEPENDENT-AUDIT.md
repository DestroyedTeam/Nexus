# Nexus v0.1.0 发版与 v0.2.0-M1（Phase 1）独立冷峻终审报告

> **审计日期**：2026-12-06（Asia/Shanghai）  
> **审计角色**：Nexus AI Harness 长期常驻独立终审官（Top-21 Reviewer · 严格只读，零产品源码改动）  
> **被审基线**：远端标签 `v0.1.0`（`64d3e27`）→ 最新主线 `main @ 6d080d5`（远端 `https://github.com/DestroyedTeam/Nexus`）  
> **阶段评分**：**83 / 100**（六维等权精确均值 **83.33**）；较 V4.1（81/100）上升 **+2 分**（+2.33），较 V4（72/100）累计上升 **+11 分**。  
> **审计铁律**：所有结论仅依据仓库真实源码、审稿官现场实跑测试结果、PIL 完整校验并逐张目视审查的 Release 实机截图、Git/远端实态与原始清单。测试源码不等于已跑通；代码改过但无复拍截图不计入视觉关闭；种子数据不冒充端到端实机执行。

---

## 1. 执行摘要与三代评分演进

### 1.1 阶段总评

`v0.1.0` 发版治理与 `v0.2.0-M1`（含前序 `V4.2` UIOS 改造）是一次**工程卫生扎实、桌面端核心阻断（D01 共享终端零回显）实证关闭、UIOS 视觉质感与工作区预览体验明显上台阶**的里程碑；但本轮距离“全面领先”或 90 分档仍有硬距离，核心原因有三：

1. **工具图标自动溯源存在“前后端半断链”与降级实现**：Settings 手动配置表单确实已彻底移除，后端 [v3_session.rs](file:///Users/vincentadamnemessis/.t3/projects/nexus/crates/nexusd/src/kernel/v3_session.rs#L883-L1435) 也实现了四级自动图标解析与 Tauri RPC，但**前端桌面组件从未调用 `nexusBridge.resolveToolIcon`**；界面实际仍走 [ConversationCanvas.tsx](file:///Users/vincentadamnemessis/.t3/projects/nexus/apps/desktop/src/components/ConversationCanvas.tsx#L299-L390) 的本地正则 + Lucide 矢量图标匹配；且后端未接入 macOS `NSWorkspace`/`.icns` 光栅化，也未读取 MCP Manifest `icons` 字段。
2. **局部交付与规划口径存在偏差及 3 处实机微瑕**：规划 1.2 要求替换原生 `<select>` 为自定义液态玻璃 Dropdown，但实查源码仍有 **13 处原生 `<select>`** 仅套了 CSS 皮肤（直接导致图 `01` 下拉指示箭头在深色模式下几乎隐形）；`SessionDetailCard` 拉取了 `getSessionCost` 却**未渲染估算费用 USD**，也未展示 Worktree/SubAgent/PR 信息；实机图 `04` 存在 `FilePreviewPane` 窄栏把 `App.tsx` 挤截成 `A..` 以及右上角悬浮胶囊叠压顶部代码块 2 处真实视觉瑕疵。
3. **V4.1 后端/CLI/Arena 历史硬账与 Phase 2–4 主体能力均尚未触达**：`v4_scheduler.rs` 吞错与 `FileEvent` 空能力、`v4_marketplace.rs` 静态扫描、`tools.rs` 500ms LSP 冷启动预算、隔离 Vault 补 Key 后的 Release CLI Ctrl+O/审批/Diff 实机回放，以及 8 款 Harness Arena 的 M02/R03 评测口径修正与 20 题×3 次全量对照，本轮均无新实证；Phase 2–4（SubAgent 递归树、独立定时任务台、Project 三来源向导、PR/Issue 控制台、项目消耗排行、游戏预设设置与动态壁纸）仍为零交付。

### 1.2 六维独立评分演进（V4 → V4.1 → v0.2.0-M1）

沿用 V4 与 V4.1 的六大等权维度与算术平均口径（V4 均值 72.17 取 72；V4.1 均值 81.00 取 81；v0.2.0-M1 均值 **83.33** 取 **83**）：

| 维度 | V4 | V4.1 | **v0.2.0-M1** | 较 V4.1 | 本轮核心加分实证与扣分硬伤 |
|---|---:|---:|---:|---:|---|
| **内核与上下文** | 84 | 85 | **86** | `+1` | **加**：新增防逃逸/防 L2 敏感文件/防二进制的只读预览接口（`v3_session.rs:981-1077`，实跑 2/2 PASS）；`SessionMinimap` 与 `SessionDetailCard` 落地。<br>**扣**：长上下文/跨仓记忆无新评测；`SessionDetailCard` 拉取成本却未渲染 USD 费用与 Worktree。 |
| **LSP / 沙箱 / 防 OOM** | 61 | 82 | **83** | `+1` | **加**：彻底关闭 V4.1 P0 阻塞项 **D01 共享 PTY 零回显**（WKWebView textarea 布局加固 + chunk 增量重放），右侧与底部双模式真敲键回显通过，`v4c_session_pty` 实跑 1/1 PASS。<br>**扣**：LSP post-write 500ms 预算截断风险未改；缺 `v41_real_lsp_and_cron_scheduler` / `v41_telemetry_and_sandbox_tmp` 最新运行日志。 |
| **控制面 MCP / 市场 / 调度** | 47 | 81 | **81** | `±0` | **平**：`v4_scheduler.rs`、`v4_marketplace.rs`、`mcp_server.rs` 自 `f02f2e0` 起均零改动；调度器吞错、`FileEvent` 空能力、市场供应链静态扫描、MCP `listChanged:false` 全数遗留；独立调度台（M2）与热重载控制面（M4）未开展。 |
| **多模态 / RWI / 富预览** | 84 | 83 | **86** | `+3` | **加**：`FilePreviewPane`（939 行，8 语言语法高亮 + Markdown 双视图）与对话/工具芯片点击直达 `#L10` 实机通过（图 `04`）；后端四级自动图标解析落地。<br>**扣**：前端**零调用** `resolveToolIcon` RPC；RWI 未接 `NSWorkspace`/`.icns`；图 `03` RWI Safari/Xcode 与 MCP 轨迹为 SQLite 种子而非真操控；`DiffDrawer` 未接入文件点击预览；缺真实 `HtmlCard` 实机画面。 |
| **UIOS 视觉与微件** *(原模型旋钮/显隐 UX)* | 66 | 76 | **84** | `+8` | **加**：17 表面统一 Tahoe Liquid Glass + Neural Console、顶栏 4 控件收敛、输入框净化、底部抽屉终端 + 停靠切换 + 实时回显、Portal 右键零裁切（F2 闭环）、Git 定高滚动 + 吸底提交（F4 闭环）、移除手动图标表单；Desktop Vitest 28/28 实跑全绿。<br>**扣**：仍有 13 处原生 `<select>`；3 处目视微瑕（图 `01`/`04`）；F1/F3 缺 M1 实机复拍；CLI 隔离 Vault 补 Key 实机回放仍未核销。 |
| **性能 / 实战对照 / 可复现性** | 91 | 79 | **80** | `+1` | **加**：`v0.1.0` 推送 GitHub 远端，28 旧 Worktree + 30 旧分支清零，冻结测试 `935f49b` 0 字节差异；审稿官现场实跑 43 项核心测试全绿；15 张截图全部 PIL 校验通过、0 残留进程。<br>**扣**：8-Harness Arena 仍停在 V4.1 的 68 场；M02/R03 口径与缓存分母未修；Top-21 严格证据排位仍为 **1–21（不可识别）**；工作树有 16 项未跟踪压测产物。 |
| **六维等权总分** | **72** | **81** | **83** | **`+2`** | **精确均值 83.33（较 V4.1 +2.33，较 V4 +11.16）** |

---

## 2. `v0.1.0` 发版治理、冻结基线与现场测试复验

本审稿官未轻信送审摘要，现场直接运行 Git 核验与只读测试门禁，结果全部留证：

### 2.1 Git 远端、分支/Worktree 清理与冻结边界实核
- **当前主线**：`main @ 6d080d5`（与 `origin/main` 完全对齐）。
- **远端与标签**：`origin` 指向 `https://github.com/DestroyedTeam/Nexus.git`；annotated tag `v0.1.0`（tag object `52233eeb`，指向 `64d3e27`）已确认存在于远端 `refs/tags/v0.1.0`。
- **仓库大扫除实核**：`git branch -a` 仅余 1 条本地 `main`；`git worktree list` 仅余 1 个主工作区（28 个旧 Worktree + 30 条旧分支确已彻底清零）。
- **冻结测试边界实核**：执行 `git diff --stat 935f49b -- apps/desktop/src/test/t25_v4_desktop_parity.test.tsx crates/nexus-cli/tests/v4_p0_cli_red.rs crates/nexus-cli/tests/approval_race_tui.rs`，输出严格为空（**0 字节差异**）。
- **工作区整洁度扣分观察**：`git status --short` 仍可见 17 项未跟踪路径（主要为 `benchmarks/v020_m1_verify/` 与 `benchmarks/v41_arena/results/*.json(l)`、`benchmarks/v41_ui_ux/` 辅助脚本等），后续应明确区分需入库基线与 `.gitignore` 规则。

### 2.2 审稿官现场实跑测试门禁汇总（只读执行，共 43 项全绿）

| 测试集 | 执行命令 | 实跑结果 | 耗时 | 审计意义 |
|---|---|---|---:|---|
| Desktop 全量 Vitest（含 M1 4 项、V4.2 4 项、冻结 `t25` 6 项、V3 3 项、Workbench 11 项） | `npx vitest run` | **5 文件 / 28 PASS**（0 失败） | 3.00s | 实证确认 M1 组件回归与冻结测试全绿（存在 3 条 React `act(...)` 警告日志，不影响通过但建议清理） |
| `nexus-protocol` 协议单测 | `cargo test -p nexus-protocol` | **4 PASS** | 0.00s | 确认新 Wire 帧 `ResolveToolIcon` / `ReadWorkspaceFilePreview` 编解码无回归 |
| `nexusd` M1 预览与图标安全单测 | `cargo test -p nexusd --lib v3_session` | **2 PASS** | 0.00s | 实证路径逃逸阻断、`.env`/`*.key` 拦截、截断与 Skill SVG 解析通过 |
| `nexusd` 共享 PTY 集成测试 | `cargo test -p nexusd --test v4c_session_pty` | **1 PASS** | 0.36s | 配合 Release 实机回显双重佐证 D01 关闭 |
| `nexus-cli` 冻结测试与遥测测试 | `cargo test -p nexus-cli --test v4_p0_cli_red --test approval_race_tui --test v41_cli_telemetry` | **3 + 1 + 4 = 8 PASS** | 0.06s | 确认 CLI 冻结契约与遥测单测无退化（不替代隔离 Vault 实机回放） |

---

## 3. Phase 1（v0.2.0-M1）+ V4.2 核心交付逐项源码与实机拆解

### 3.1 工具图标体系纠偏：表单已移除，但自动解析“前后端半断链”

- **实证通过部分**：
  - [SettingsModal.tsx](file:///Users/vincentadamnemessis/.t3/projects/nexus/apps/desktop/src/components/SettingsModal.tsx) 与实机图 [01_settings_auto_icons_uios_controls.png](file:///Users/vincentadamnemessis/.t3/projects/nexus/benchmarks/v020_m1_verify/screenshots/01_settings_auto_icons_uios_controls.png) 均确认**手动配置工具图标表单已彻底删除**（`has_manual_icon_form: false`），替换为只读的「自动工具图标解析（自动溯源 · 免配置）」说明卡。
  - 后端 [v3_session.rs:883-1435](file:///Users/vincentadamnemessis/.t3/projects/nexus/crates/nexusd/src/kernel/v3_session.rs#L883-L1435) 确实落地了四级自动解析逻辑（RWI / Skill 目录 `icon.svg`·`icon.png`·`SKILL.md` frontmatter / MCP StreamableHttp origin favicon·`.mcp/<id>/icon.*` / Builtin），并通过 Tauri `rpc_resolve_tool_icon`（[commands.rs:297](file:///Users/vincentadamnemessis/.t3/projects/nexus/apps/desktop/src-tauri/src/commands.rs#L297)）与 [tauriBridge.ts:3035](file:///Users/vincentadamnemessis/.t3/projects/nexus/apps/desktop/src/lib/tauriBridge.ts#L3035) 暴露。
- **独立审计拆穿的三大落差（必须诚实扣分）**：
  1. **前端从未调用后端解析 RPC**：全局检索 `apps/desktop/src/` 显示 `resolveToolIcon` 仅在 [tauriBridge.ts](file:///Users/vincentadamnemessis/.t3/projects/nexus/apps/desktop/src/lib/tauriBridge.ts#L2317-L3058) 中定义，**没有任何 UI 组件调用它**。[ConversationCanvas.tsx:299-390](file:///Users/vincentadamnemessis/.t3/projects/nexus/apps/desktop/src/components/ConversationCanvas.tsx#L299-L390) 仅用本地正则 `RWI_APP_PATTERNS` 把 Safari 映射成 Lucide `Compass`、Xcode 映射成 `Code2`，且 `ToolCallTrace` 类型（[crates/nexus-types/src/lib.rs:660-668](file:///Users/vincentadamnemessis/.t3/projects/nexus/crates/nexus-types/src/lib.rs#L660-L668) / [wireProtocol.ts:172-180](file:///Users/vincentadamnemessis/.t3/projects/nexus/apps/desktop/src/lib/wireProtocol.ts#L172-L180)）本身尚未定义 `icon_url` / `app_name` 字段，导致后端的 Skill `icon.svg`/`SKILL.md` 与 MCP favicon 解析在桌面端处于“死接”状态。
  2. **RWI 后端未调用 macOS `NSWorkspace` / 未解析 `.icns`**：[v3_session.rs:1264-1290](file:///Users/vincentadamnemessis/.t3/projects/nexus/crates/nexusd/src/kernel/v3_session.rs#L1264-L1290) 的 `load_macos_app_bundle_icon_data_uri` 仅扫描 `.app/Contents/Resources/{AppIcon,icon}.{png,svg}`，而原生 macOS 应用（Safari、Xcode、Finder、Terminal）图标封装在 `.icns` / `Assets.car` 中，因此实际只能退回双字母 SVG 徽章（如 `SF` / `XC`），尚未兑现规划 1.1 所述的 `NSWorkspace` 实时 macOS 应用图标。
  3. **MCP 图标与实机种子边界**：后端 [v3_session.rs:929-948](file:///Users/vincentadamnemessis/.t3/projects/nexus/crates/nexusd/src/kernel/v3_session.rs#L929-L948) 未读取 MCP Server manifest `icons` 且无本地图标磁盘缓存，仅拼接 `{origin}/favicon.ico`；且 `extract_mcp_server_id` 要求双下划线 `mcp__<server>__<tool>`，对单下划线 `mcp_codegraph_explore` 不会命中 MCP 分支。此外，[verify_m1_capture.py:375-525](file:///Users/vincentadamnemessis/.t3/projects/nexus/benchmarks/v020_m1_verify/verify_m1_capture.py#L375-L525) 显示图 `03` 中的 `RWI · Safari`、`RWI · Xcode` 与 `mcp_codegraph_explore` 为 **SQLite 直接注入的 6 条种子事件**（只有 `fs_read` 经本地 Loopback SSE 真执行），这在验证前端渲染链路时合理，但**不等同于真实 RWI 操控与真实 MCP 图标拉取闭环**。

### 3.2 UIOS 17 表面与控件微细节：材质质变真实，13 处原生 `<select>` 仍未替换

- **实证通过部分**：V4.2（10 张 2800×1760 截图）与 M1（5 张 2880×1800 截图）实证统一 macOS Tahoe Liquid Glass + Neural Console 双材质、深浅双色、顶栏 4 控件收敛、净化输入框零刺眼蓝框与自定义复选框样式（[workbench.css:6142-6211](file:///Users/vincentadamnemessis/.t3/projects/nexus/apps/desktop/src/styles/workbench.css#L6142-L6211)）。
- **独立审计发现的偏差**：规划 1.2 明确要求“替换全应用残余的粗糙原生 `<select>` 为液态玻璃自定义 Dropdown”，但审稿官扫描源码确认全应用仍有 **13 处原生 `<select>`**：
  - [SettingsModal.tsx](file:///Users/vincentadamnemessis/.t3/projects/nexus/apps/desktop/src/components/SettingsModal.tsx#L358)（5 处：L358、L379、L399、L688、L918）
  - [ConversationCanvas.tsx](file:///Users/vincentadamnemessis/.t3/projects/nexus/apps/desktop/src/components/ConversationCanvas.tsx#L1560)（4 处：L1560、L1576、L1596、L1625）
  - [ContextBudgetPopover.tsx:191](file:///Users/vincentadamnemessis/.t3/projects/nexus/apps/desktop/src/components/ContextBudgetPopover.tsx#L191)、[MarketplaceView.tsx:376](file:///Users/vincentadamnemessis/.t3/projects/nexus/apps/desktop/src/components/MarketplaceView.tsx#L376)、[ArtifactsPanel.tsx:311](file:///Users/vincentadamnemessis/.t3/projects/nexus/apps/desktop/src/components/ArtifactsPanel.tsx#L311)、[GitWorktreePanel.tsx:273](file:///Users/vincentadamnemessis/.t3/projects/nexus/apps/desktop/src/components/GitWorktreePanel.tsx#L273)（各 1 处）
  - 它们仅靠 CSS 外壳换肤而非真正自定义液态玻璃 Dropdown（原生 OS `<option>` 弹层不受液态玻璃控制），并直接造成实机图 `01` 中三个下拉框右侧指示箭头几乎不可见；此外 [TraceHealthPanel.tsx:141](file:///Users/vincentadamnemessis/.t3/projects/nexus/apps/desktop/src/components/TraceHealthPanel.tsx#L141) 仍有 1 处原生 `<input type="range">`，3 处复选框（`SettingsModal.tsx:422`、`GitWorktreePanel.tsx:391,552`）同样为原生 `input[type="checkbox"]` 套 CSS 换肤（视觉一致度明显好于 `<select>`）。

### 3.3 底部抽屉式终端与 D01 共享 PTY 回显闭环（本轮最硬核修复）

- **根因与修复验证**：提交 `9a0ad0b` 在 [XtermTerminalPanel.tsx:55-72](file:///Users/vincentadamnemessis/.t3/projects/nexus/apps/desktop/src/components/XtermTerminalPanel.tsx#L55-L72) 加入 `hardenWkWebViewTextareaLayout`，将 xterm.js 辅助 textarea 从 WKWebView 忽略的 0×0 隐藏态固化为 24×24 可聚焦透明区域，并引入 `replayedChunkCountRef` 增量重放防丢输出；M1 在 [App.tsx:233-236,3166-3185](file:///Users/vincentadamnemessis/.t3/projects/nexus/apps/desktop/src/App.tsx#L3166-L3185) 落地底部抽屉式终端（拖拽把手调节高度、`停靠右侧`/底部一键切换、`ChevronDown` 向下收起、多标签 PTY）。
- **双重实机铁证**：
  - V4.2 右侧停靠态 [09_terminal_live_pty_echo.png](file:///Users/vincentadamnemessis/.t3/projects/nexus/benchmarks/v42_uios_verify/screenshots/09_terminal_live_pty_echo.png) 实机真敲键清晰回显 `NEXUS_V42_PTY_LIVE_OK` 与 `arm64`；
  - M1 底部抽屉态 [02_bottom_drawer_terminal_live_echo.png](file:///Users/vincentadamnemessis/.t3/projects/nexus/benchmarks/v020_m1_verify/screenshots/02_bottom_drawer_terminal_live_echo.png) 实机真敲键清晰回显 `NEXUS_M1_BOTTOM_PTY_OK` 并回到活跃 zsh 提示符。
- **审计结论**：**V4.1 遗留 P0 阻断缺陷 D01 正式核销关闭**。

### 3.4 会话体验三件套与文件点击右侧预览闭环

- **`SessionMinimap`**（[SessionMinimap.tsx:1-109](file:///Users/vincentadamnemessis/.t3/projects/nexus/apps/desktop/src/components/SessionMinimap.tsx#L1-L109)）：按字符数与工具调用权重计算刻度宽度、高亮工具密集与当前活跃轮次、悬停预览并支持点击跳转，实机图 `03` 悬浮呈现清爽。**核查缺口**：尚不支持按住拖拽（drag-to-scrub，仅支持单点跳转）；全部 `toolTraces` 被合并为末尾单个 `"tools:chain"` 刻度而非按轮次分布；且 `.nx-minimap-tooltip` 嵌套在 `overflow-y: auto; overflow-x: visible` 容器内（[workbench.css:6514-6515](file:///Users/vincentadamnemessis/.t3/projects/nexus/apps/desktop/src/styles/workbench.css#L6514-L6515)），长会话产生垂直滚动时按 CSS 规范 `overflow-x` 会退化为 `auto` 导致悬浮提示横向裁切。
- **`SessionDetailCard`**（[SessionDetailCard.tsx:1-391](file:///Users/vincentadamnemessis/.t3/projects/nexus/apps/desktop/src/components/SessionDetailCard.tsx#L1-L391)）：实机图 `03` 完整展示模型/推理、工作区/分支、轮次与工具数、上下文占比（`9% (5,115 / 400,000)`）、工具耗时（`316ms`）、会话 ID 与三项快捷按钮。**核查缺口**：源码第 102–111 行虽异步拉取 `getSessionCost`，但 JSX 中**并未渲染估算费用（USD）**；Worktree 路径也未显示（SubAgent 数与 PR/Issue 属 Phase 2/3，暂记为待接入）。
- **`FilePreviewPane` + 语法高亮 + 路径/链接点击**（[FilePreviewPane.tsx:1-939](file:///Users/vincentadamnemessis/.t3/projects/nexus/apps/desktop/src/components/FilePreviewPane.tsx#L1-L939)）：支持 Rust/TS/JS/Python/JSON/CSS/Shell/Markdown 8 类词法高亮与 Markdown 渲染/源码双视图；对话路径芯片、工具轨迹路径与 HTTP 链接均已接线 `onOpenFilePreview` / `onOpenUrlPreview`；实机图 [04_click_file_preview_right_pane.png](file:///Users/vincentadamnemessis/.t3/projects/nexus/benchmarks/v020_m1_verify/screenshots/04_click_file_preview_right_pane.png) 真点击 `apps/desktop/src/App.tsx:10` 后在右侧完整渲染真实 3,399 行源码并高亮 `#L10`。**核查缺口**：右侧检查器 Diff 标签页（[InspectorDrawer.tsx:425-456](file:///Users/vincentadamnemessis/.t3/projects/nexus/apps/desktop/src/components/InspectorDrawer.tsx#L425-L456) / [VirtualizedDiffPanel.tsx:46-63](file:///Users/vincentadamnemessis/.t3/projects/nexus/apps/desktop/src/components/VirtualizedDiffPanel.tsx#L46-L63)）内的文件名尚未接入 `onOpenFilePreview`（仅对话内 2PC Diff 摘要芯片已接），且图 `04` 右侧窄栏头部文件名严重截断（见第 4 节）。

### 3.5 V4.2 实机瑕疵（F1–F4）核销台账

| 编号 | V4.2 实机问题 | 源码修复提交 | M1 实机视觉复拍证据 | 终审状态 |
|---|---|---|---|---|
| **F1** | Inspector 打开时顶栏 `⋯` 菜单被右侧抽屉遮挡 | `8f4448b`（[workbench.css:4587](file:///Users/vincentadamnemessis/.t3/projects/nexus/apps/desktop/src/styles/workbench.css#L4587) 提 `.nx-topbar` `z-index: 48`） | **缺失**（M1 5 张图未复拍展开 Inspector 下点击 `⋯`） | **源码已修 · 待实机核销** |
| **F2** | 侧栏右键菜单右缘被 252px 容器垂直裁切 | `8f4448b`（[SidebarNav.tsx:872](file:///Users/vincentadamnemessis/.t3/projects/nexus/apps/desktop/src/components/SidebarNav.tsx#L872) `createPortal(..., document.body)`） | **实证通过**（图 `05` 完整跨边悬浮于画布，零裁切） | **实机关闭（PASS）** |
| **F3** | 输入框统一气泡叠加欢迎页标题轻微透底 | `8f4448b`（[workbench.css:4483,4522](file:///Users/vincentadamnemessis/.t3/projects/nexus/apps/desktop/src/styles/workbench.css#L4483) 提 `--nx-glass-tint-3` alpha 至 `0.91/0.93`） | **缺失**（M1 5 张图未复拍欢迎页展开模型气泡） | **源码已修 · 待实机核销** |
| **F4** | 大仓下 Git 面板 Worktree/改动列表把提交区挤出首屏 | `8f4448b`（[workbench.css:5745-5791](file:///Users/vincentadamnemessis/.t3/projects/nexus/apps/desktop/src/styles/workbench.css#L5745-L5791) 定高滚动 + `position: sticky` 提交区） | **实证通过**（图 `05` 45 项改动定高滚动 + 吸底提交框完整可见） | **实机关闭（PASS）** |

---

## 4. 2880×1800 Retina 实机截图目视复核与诚实保留的 3 条微瑕疵

全部 15 张实机截图（V4.2 10 张 `2800×1760` + M1 5 张 `2880×1800`）均经审稿官本地重新执行 `PIL.Image.verify()` + `load()`（`LOAD_TRUNCATED_IMAGES = False`）通过并逐张直接目视核验；关键 M1 截图清单如下：

| # | 实机截图（绝对路径） | 分辨率 / 大小 / SHA-256 前缀 | 独立目视结论 |
|---|---|---|---|
| 01 | [01_settings_auto_icons_uios_controls.png](file:///Users/vincentadamnemessis/.t3/projects/nexus/benchmarks/v020_m1_verify/screenshots/01_settings_auto_icons_uios_controls.png) | `2880×1800` / 825 KB / `633e62bc` | 手动图标表单确已移除，说明卡清晰；**存在微瑕 M1-W2**（三个下拉框指示箭头在深色玻璃下几乎不可见）。 |
| 02 | [02_bottom_drawer_terminal_live_echo.png](file:///Users/vincentadamnemessis/.t3/projects/nexus/benchmarks/v020_m1_verify/screenshots/02_bottom_drawer_terminal_live_echo.png) | `2880×1800` / 691 KB / `bb84045a` | 底部抽屉终端、拖拽把手、停靠切换、向下收起与实时 `NEXUS_M1_BOTTOM_PTY_OK` 回显全部清晰通过。 |
| 03 | [03_populated_minimap_detail_highlight.png](file:///Users/vincentadamnemessis/.t3/projects/nexus/benchmarks/v020_m1_verify/screenshots/03_populated_minimap_detail_highlight.png) | `2880×1800` / 846 KB / `55194fd5` | `SessionMinimap`、`SessionDetailCard`、Rust/TSX 语法高亮与可点击芯片清晰呈现；注意 RWI Safari/Xcode 为 Lucide 图标且源自 SQLite 种子，`SessionDetailCard` 未显 USD 费用。 |
| 04 | [04_click_file_preview_right_pane.png](file:///Users/vincentadamnemessis/.t3/projects/nexus/benchmarks/v020_m1_verify/screenshots/04_click_file_preview_right_pane.png) | `2880×1800` / 1,099 KB / `42447749` | 真点击打开 `App.tsx` 并定位高亮 `#L10`（共 3,399 行）通过；**存在微瑕 M1-W1 与 M1-W3**。 |
| 05 | [05_right_click_portal_and_git_sticky.png](file:///Users/vincentadamnemessis/.t3/projects/nexus/benchmarks/v020_m1_verify/screenshots/05_right_click_portal_and_git_sticky.png) | `2880×1800` / 1,043 KB / `027491fe` | Portal 右键菜单完整跨越侧栏零裁切（F2 闭环）；Git 面板定高滚动 + 吸底提交框完整可见（F4 闭环）；Worktree 已收敛为 1 个主工作区。 |

### 诚实保留的 3 条实机微瑕疵（须在后续里程碑顺手收口）
1. **M1-W1（中）— `FilePreviewPane` 窄栏头部把文件名挤截成 `A..`（图 `04`）**：右侧检查器 `438px` 宽时，单行头部塞入文件名、`TypeScript`、`# L10`、`复制路径`、`复制内容`、刷新与关闭，导致 `App.tsx` 仅剩 `A..`；且长代码行无换行切换按钮，第 36 行底缘略被底栏切边。
2. **M1-W2（低-中）— 设置弹窗下拉控件右侧箭头几乎隐形（图 `01`）**：受限于原生 `<select>` CSS 换肤，深色液态玻璃下几乎看不到下拉指示符，削弱可点击暗示；根本解法是按规划 1.2 替换为真正的自定义液态玻璃 Dropdown 组件。
3. **M1-W3（低-中）— 窄画布下右上角 `SessionDetailCard` 胶囊叠压顶部代码块（图 `04`）**：右侧预览打开压缩主画布后，悬浮胶囊 `DeepSeek V4 Pro · medium · 2 轮 · 4 工具` 直接盖住顶部 Rust 代码块第 2 行右半段；需为消息流顶部留出安全避让内边距或将胶囊停靠至独立不遮挡带。

> **动效视频边界声明**：[v020_m1_motion.mp4](file:///Users/vincentadamnemessis/.t3/projects/nexus/benchmarks/v020_m1_verify/v020_m1_motion.mp4)（`1600×1086` @ 12fps，227 帧 / 18.92s，1.21 MB）经检查 [verify_m1_capture.py:557-607](file:///Users/vincentadamnemessis/.t3/projects/nexus/benchmarks/v020_m1_verify/verify_m1_capture.py#L557-L607) 实为多张静态抓帧加 4 帧淡入淡出合成，仅作为章节演示辅证，不作为 60fps 交互流畅度证据。

---

## 5. 尚未结清的历史欠账与 Phase 2–4 空白盘点

为防止跨版本“遗忘欠账”或提前透支高分，以下空白继续挂账追踪：

### 5.1 V4.1 遗留硬账（本轮仅关闭 D01，其余仍未清零）
- **P0 — Release CLI 隔离 Vault 补 Key 实机回放**：最终 Release 下的 CLI `Ctrl+O` 三档正文差异、Ask 模式 L1 审批卡自动弹出与 Diff 分块仍缺有效凭据的实机复拍记录（V4.1 旧 33 项 UI 缺陷中，本轮新增核销 D01 及部分液态玻璃细节，但 CLI 阻断组仍未闭环）。
- **P0 — 8 款 Harness Arena 口径修正与扩跑**：M02 `.git` 误判、R03 篡改字段自相矛盾、`cache_hit_pct` 未归一化分母均未修复重跑；竞品仍仅 6 题单次，**Top-21 全行业排位严格证据区间仍维持第 1–21 名（不可识别）**。
- **P1 — 调度器与市场供应链深水区**：`v4_scheduler.rs` 不再吞 `submit_prompt`/写盘错误与隐藏/实现 `FileEvent`（排期 Phase 2）；市场包签名/解包安全闭环与 LSP 500ms 冷启动预算仍未补齐；`HtmlCard` 真实事件渲染实拍缺失。

### 5.2 `v0.2.0` Master Plan Phase 2–4 未开展清单（0% 交付）
- **Phase 2（v0.2.0-M2）**：SubAgent 递归深度/并发/总配额内核边界与父子关系图谱 UI、独立一级「定时任务调度台（Scheduled Tasks）」及 `v4_scheduler.rs` 语义修复、Project 三来源新建向导（克隆/本地/空白）。
- **Phase 3（v0.2.0-M3）**：Git/Worktree 合并回主分支与一键清旧分支闭环、PR 控制台（CI Checks/审阅/一键 Worktree Review）、Issue 控制台（一键开 Worktree 会话解决）、项目消耗排行面板（同步修正缓存命中率分母为 `cached / (input + cached)`）。
- **Phase 4（v0.2.0-M4）**：游戏画质预设式分层设置（轻量省电 / 均衡旗舰 / 极客全开）、三场景动态壁纸引擎（渐变/静图/循环视频/交互 Canvas）、MCP 对外全控制面与 `apply_mode: hot_reload | restart_required` 显式标注。

---

## 6. 进入 Phase 2 前的最高 ROI 整改建议

1. **P0（收口 Phase 1 承诺）**：将 `ConversationCanvas` 工具轨迹真正接通 `nexusBridge.resolveToolIcon`（带前端内存缓存），在 macOS 后端用 `NSWorkspace` / `sips` 提取真实 `.icns` 缩略图缓存至本地，使 RWI（Safari/Xcode 等）、Skills `icon.svg` 与 MCP favicon 成为真端到端闭环。
2. **P0（修复 3 条 M1 微瑕 + 补拍 F1/F3）**：重构 `FilePreviewPane` 窄栏双行头以完整显示 `App.tsx`；给 `SessionDetailCard` 补上 USD 费用与 Worktree 展示，并为会话画布顶部增加防胶囊叠压内边距；在 M2 复拍时顺手补拍 F1（展开 Inspector 点 `⋯`）与 F3（欢迎页展开模型气泡）两张核销图。
3. **P1（兑现 UIOS 控件统一）**：将全应用残余 13 处原生 `<select>` 逐步替换为统一自定义液态玻璃 Dropdown 组件，优先收口 `SettingsModal`（5 处）与 `ConversationCanvas`（4 处），同步让右侧检查器 Diff 面板（`VirtualizedDiffPanel`）文件名接入 `onOpenFilePreview`。
4. **P1（带入 M2/M3 清零历史旧账）**：在 M2 独立定时任务台上线时一并修复 `v4_scheduler.rs` 吞错语义并下线/实现 `FileEvent`；在合适节点补齐带有效 Key 的隔离 Vault CLI 实机回放与 Arena M02/R03/缓存分母修正，否则六维总分难以突破 88+。

---

**终审结论**：`v0.1.0` 发版清理规范，V4.2 + `v0.2.0-M1` 实证攻克了共享 PTY 零回显（D01）、Portal 右键（F2）、Git 吸底滚动（F4）以及文件点击高亮预览等高频痛点，综合评分客观提升至 **83 / 100（+2）**；但图标解析前后端断链、13 处原生 `<select>` 残留、3 项窄栏视觉微瑕以及 V4.1 CLI/Arena/调度器历史欠账决定了本轮尚未跨入“全面成熟”区间。可准予进入 Phase 2（v0.2.0-M2）研发，上述 Phase 1 尾巴项将在 M2 送审时继续追账。
