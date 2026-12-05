# Nexus AI Harness · Phase 4（`v0.2.0-M4` 收官终局）实机 2880×1800 Retina 与 63 工具 MCP 控制面验收报告

- **验收日期**：2026-12-06
- **基线提交**：`a315f48`
- **验收环境**：macOS Apple Silicon · 2880×1800 Retina（逻辑窗口 `1440×900`）· 全独立 Release 二进制隔离运行（零修改源码，临时目录 `/tmp/nxm4_verify_*` 用后全量清除）
- **实测二进制**：
  - `target/release/nexus`（8.9 MB，stdio MCP 控制面服务器）
  - `target/release/nexusd`（27 MB，隔离 UDS 守护进程）
  - `target/release/nexus-pty-shim`（1.5 MB，隔离 PTY shim）
  - `apps/desktop/src-tauri/target/release/nexus-desktop`（18 MB，内嵌 `custom-protocol` 生产前端）
- **关键总评**：
  - **验收一（63 工具 MCP 外部控制面 E2E）**：**PASS（5/5 项全通过）** — 精确暴露 **63** 项工具、`config_catalog` 全量 59 字段均带显式 `apply_mode`（42 `hot_reload` + 17 `restart_required`）、游戏式预设热切换与三场景壁纸写入均返回 `hot_reload / restart_required: false`，冷启动键 `telemetry.otlp_endpoint` 精准触发 `restart_required: true` 并在重启守护进程后干净清零。
  - **验收二（8 张 2880×1800 Retina 实拍与回归核销）**：**PASS（8/8 张 PIL 完整性校验通过，M3-F1 与 M3-F3 核心回归均已实机核销）** — 全程 `consoleErrorCount == 0`，目视巡检同时如实记录 4 项可后续微调的视觉/文案瑕疵（`M4-F1` ~ `M4-F4`，详见第 4 节）。
  - **验收三（动效视频与零残留门禁）**：**PASS** — `v020_m4_motion.mp4` 通过 `ffprobe` 校验（H.264 / `1600×1086` / `12 fps` / `333 帧` / `27.75s`），零残留进程、零 `/tmp/nxm4_*` 目录残留、零 Antigravity 模型 ID。
- **产物索引**：
  - 验收脚本：[verify_m4_capture.py](file:///Users/vincentadamnemessis/.t3/projects/nexus/benchmarks/v020_m4_verify/verify_m4_capture.py)
  - 结构化清单：[verify_manifest.json](file:///Users/vincentadamnemessis/.t3/projects/nexus/benchmarks/v020_m4_verify/verify_manifest.json)
  - 动效视频：[v020_m4_motion.mp4](file:///Users/vincentadamnemessis/.t3/projects/nexus/benchmarks/v020_m4_verify/v020_m4_motion.mp4)

---

## 一、验收一：真实 Release `nexus mcp-server`（stdio JSON-RPC 2.0）端到端核验

在隔离 `nexusd` UDS 上直接拉起 `target/release/nexus --socket "$SOCK" --no-auto-spawn mcp-server`，通过标准输入/输出发送 12 条 JSON-RPC 2.0 请求，全部返回 `isError: false`：

| 序号 | MCP JSON-RPC 请求 | 实测关键返回 | 核验结论 |
| --- | --- | --- | --- |
| 1 | `initialize` + `tools/list` | `protocolVersion: "2025-03-26"`, `serverInfo.name: "nexus-control-plane"`, 工具总数 **`63`**；全部 11 项必检工具（`config_catalog` / `preset_list` / `preset_apply` / `wallpaper_get` / `wallpaper_set` / `daemon_restart_status` / `subagent_governance_get` / `git_worktree_merge` / `pr_list` / `issue_list` / `usage_leaderboard_get`）均存在 | **PASS** |
| 2 | `tools/call` `config_catalog` | 共返回 **`59`** 项配置元数据字段，**100%** 字段均具备合法 `apply_mode`（`hot_reload`: **42** 项；`restart_required`: **17** 项，含 `daemon.socket_dir`、`telemetry.otlp_endpoint`、`network.proxy_url`、`mcp.servers`、`security.*` 等） | **PASS** |
| 3 | `tools/call` `preset_list` + `preset_apply`（`geek_max` → `balanced_flagship`） | `preset_list` 返回 3 档预设（`eco_battery` / `balanced_flagship` / `geek_max`）；`geek_max` 返回 `apply_mode: "hot_reload"`, `restart_required: false`, `subagent_governance: {max_depth: 5, max_concurrent: 10, max_total: 48}`；切回 `balanced_flagship` 返回 `apply_mode: "hot_reload"`, `restart_required: false`, `subagent_governance: {max_depth: 3, max_concurrent: 6, max_total: 24}` | **PASS** |
| 4 | `tools/call` `wallpaper_set`（`startup` / `project_init` / `workspace`）+ `wallpaper_get` | 3 个独立场景分别写入 `tahoe_aurora` / `neural_blueprint` / `midnight_prism`（`mode: "canvas"`），3 次调用均返回 `apply_mode: "hot_reload"`, `restart_required: false`；`wallpaper_get` 完整回读三场景配置 | **PASS** |
| 5 | `tools/call` `config_set`（`telemetry.otlp_endpoint = "http://127.0.0.1:4318"`）+ `daemon_restart_status` | `config_set` 返回 `apply_mode: "restart_required"`, `restart_required: true`, `restart_required_keys: ["telemetry.otlp_endpoint"]`；紧随 `daemon_restart_status` 返回 `restart_required: true`, `pending_keys: ["telemetry.otlp_endpoint"]`；随后重启 `nexusd` 复测 `daemon_restart_status` 干净归零为 `restart_required: false`, `pending_keys: []` | **PASS** |

---

## 二、验收二：8 张 2880×1800 Retina 实拍与人工目视巡检

全部 8 张截图均通过 `PIL.ImageFile.LOAD_TRUNCATED_IMAGES = False` + `verify()` + `load()` 校验，分辨率均为 **`2880×1800` RGBA**，白盒探针 `consoleErrorCount == 0`：

| 序号 | 截图文件 | 尺寸 / 大小 | 实拍目视巡检结论 |
| --- | --- | --- | --- |
| 01 | [01_m4_settings_game_presets_and_wallpaper_studio.png](file:///Users/vincentadamnemessis/.t3/projects/nexus/benchmarks/v020_m4_verify/screenshots/01_m4_settings_game_presets_and_wallpaper_studio.png) | `2880×1800` / 1.01 MB | 顶部 3 张游戏式预设卡（**轻量省电 / 均衡旗舰 / 极客全开**）边界锐利、「均衡旗舰」蓝框选中态与右上角勾选清晰；左侧 6 大工程分层导航完整；主体「三场景动态壁纸工作室」呈现 3 场景切换、实时缩略预览、模式/GPU/着色器 `<GlassSelect>`（零原生 `<select>`）、4 条精细滑块、绿色 `即时生效` 胶囊与精选预设条。发现 `M4-F2`（Liquid Glass 复选框勾选态被 CSS 简写覆盖）与 `M4-F4`（6 套预设 5 列排布导致第 6 套折至第 2 行）。 |
| 02 | [02_m4_startup_scene_canvas_wallpaper_dark.png](file:///Users/vincentadamnemessis/.t3/projects/nexus/benchmarks/v020_m4_verify/screenshots/02_m4_startup_scene_canvas_wallpaper_dark.png) | `2880×1800` / 2.88 MB | 空会话欢迎态（`startup` 场景）底层 `aurora_mesh` 交互式 Canvas 流体极光波纹层次优雅柔和；居中液态玻璃输入框、`DeepSeek V4 Pro · medium`、`Auto-Edit 自动改码` 胶囊与欢迎标题对比度极高，无白字透底或眩光。 |
| 03 | [03_m4_project_init_scene_wallpaper.png](file:///Users/vincentadamnemessis/.t3/projects/nexus/benchmarks/v020_m4_verify/screenshots/03_m4_project_init_scene_wallpaper.png) | `2880×1800` / 2.58 MB | 「新建工作区项目」向导全屏底幕独立渲染 `neural_blueprint`（`neural_grid`）极客点阵网格动态壁纸；居中折射液态玻璃向导模态框层次分明，3 种项目来源卡片、绿色 Worktree 隔离开关圆点完全居中。附微瑕记录 `M4-F4`（「默认分支」输入框高度受右侧副标题撑高）。 |
| 04 | [04_m4_workspace_scene_wallpaper_and_m3f1_subagent_green.png](file:///Users/vincentadamnemessis/.t3/projects/nexus/benchmarks/v020_m4_verify/screenshots/04_m4_workspace_scene_wallpaper_and_m3f1_subagent_green.png) | `2880×1800` / 2.02 MB | **M3-F1 正式核销**：正常会话工作区底层激活 `workspace` 场景动态壁纸，右侧 `SubAgentTreePanel` 展示真实 `L1 -> L2 -> L3` 4 个已完成节点（后端 `status: "completed"`），全部准确渲染 **绿色「已完成」徽章与勾选图标**，以及真实非零 Token（`4.6k↑ / 1.2k↓`、`2.9k↑ / 860↓`、`1.7k↑ / 510↓`、`2.1k↑ / 620↓`），顶部治理配额条单行不折行。 |
| 05 | [05_m4_settings_daemon_mcp_and_restart_mode.png](file:///Users/vincentadamnemessis/.t3/projects/nexus/benchmarks/v020_m4_verify/screenshots/05_m4_settings_daemon_mcp_and_restart_mode.png) | `2880×1800` / 0.91 MB | `MCP、守护进程与历史` Tab 完整呈现：顶部琥珀色待重启清单横幅（`当前有 1 项冷启动配置待重启生效` + `telemetry.otlp_endpoint` + `立即重启生效`）、`MCP 外部控制面（nexus mcp-server）` 状态卡片、3 项冷启动配置卡片（`daemon.socket_dir`、`telemetry.otlp_endpoint` 琥珀高亮框、`network.proxy_url`）均清晰标注琥珀色 **`需重启生效`** 徽章。发现 `M4-F1`（卡片静态显示 `24 能力` 而非实际 `63` 工具）与 `M4-F3`（左侧 Tab 6 标签遇徽章 `1` 单字折行）。 |
| 06 | [06_m4_restart_banner_topbar_live.png](file:///Users/vincentadamnemessis/.t3/projects/nexus/benchmarks/v020_m4_verify/screenshots/06_m4_restart_banner_topbar_live.png) | `2880×1800` / 2.18 MB | 关闭设置回到主工作台：顶栏右上角紧凑琥珀胶囊 **`需重启 (1)`** 与上下文圆环/Git 胶囊间距匀称；紧贴顶栏下方的全宽 `<RestartRequiredBanner />` 横幅清晰列出 `telemetry.otlp_endpoint` 代码标签及「立即重启守护进程」「打开设置查看」「稍后 ×」三按钮，零遮挡零错位。 |
| 07 | [07_m4_eco_battery_preset_and_m3f3_markdown.png](file:///Users/vincentadamnemessis/.t3/projects/nexus/benchmarks/v020_m4_verify/screenshots/07_m4_eco_battery_preset_and_m3f3_markdown.png) | `2880×1800` / 0.86 MB | **M3-F3 正式核销**：切换「轻量省电（`eco_battery`）」后全局切为 Neural Console 零模糊哑光低 GPU 预算材质；打开真实只读 `cli/cli` Issue 控制台，详情正文零 `<!--` HTML 注释泄漏，行内代码胶囊（`gh auth switch` / `GH_TOKEN` / `--account`）、无序列表、二级标题 `Architecture overview` 及围栏代码块（`MERMAID`）均清晰优雅渲染。附细节观察 `M4-F4`（加粗文本内嵌套反引号未递归解析为行内代码胶囊）。 |
| 08 | [08_m4_light_liquid_glass_alpine_mist_wallpaper.png](file:///Users/vincentadamnemessis/.t3/projects/nexus/benchmarks/v020_m4_verify/screenshots/08_m4_light_liquid_glass_alpine_mist_wallpaper.png) | `2880×1800` / 3.24 MB | 切回「均衡旗舰」+ **Light 浅色主题** + `alpine_mist` 雪山晨雾动态壁纸：浅蓝晨雾与淡翠渐变底幕细腻自然，上方半透明浅色液态玻璃侧边栏、顶栏、消息气泡、工具执行链卡片与底部输入框通透且边界分明，文字深炭色高对比度极佳。 |

---

## 三、验收三：动效视频、白盒探针与零残留校验

1. **动效视频 `ffprobe` 实测结果**：
   - 文件：`benchmarks/v020_m4_verify/v020_m4_motion.mp4`（2,690,187 字节 ≈ 2.57 MB）
   - 编码与规格：`h264` · `1600×1086` · `12/1 fps` · `333 frames` · 时长 **`27.750s`**（包含 8 张 Retina 核心定格 + `startup` 极光动画帧 + `eco_battery` 切换过渡帧 + Light `alpine_mist` 过渡帧）
2. **白盒 E2E 探针**：
   - 启动探针：`transportMode: "live_uds"`, `e2eModeActive: true`, `consoleErrorCount: 0`
   - 终态探针（遍历全部 8 大视图与设置/预设/主题/控制台切换后）：`consoleErrorCount: 0`, `axInteractiveCount: 69`
3. **零残留核验**：
   - 进程检查：`ps aux | grep -E 'nexus-desktop|nexusd|nexus-pty-shim'` 返回空（零残留）
   - 临时目录检查：`ls /tmp/nxm4_*` 返回无匹配（临时隔离目录 `/tmp/nxm4_verify_prinwzft` 已 100% 删除）
   - 源码完整性检查：本次验收未修改任何项目源码文件，测试种子数据零 Antigravity 模型 ID（仅使用 `auto/deepseek-v4-pro`、`codex/gpt-5.6-luna`、`group/kimi-k3.1-pro`、`group/minimax-m4`）。

---

## 四、目视巡检如实记录的后续优化项（Findings）

| 编号 | 严重度 | 位置 | 实拍现象与根因 | 建议修复 |
| --- | --- | --- | --- | --- |
| **M4-F1** | 中（文案数据偏差） | `apps/desktop/src/components/SettingsModal.tsx`（`MCP_CAPABILITY_DOMAINS`） | Shot 05 中 MCP 外部控制面状态卡片显示「`就绪 · 24 能力` / `共 24 项强类型控制工具`」，而实测 Release `nexus mcp-server` 实际暴露 **63** 项工具。前端静态域计数未同步 Phase 4 全量扩展。 | 更新 `MCP_CAPABILITY_DOMAINS` 使其域工具数之和精确为 `63`（或从控制面动态读取）。 |
| **M4-F2** | 低（Liquid Glass 复选框视觉） | `apps/desktop/src/styles/workbench.css:6184-6216` | Shot 01 中「启用动态壁纸动画」复选框在 `checked=true` 时仍显示为空白框。原因：`:root[data-material="liquid-glass"] input[type="checkbox"]`（特异性 `0,2,2`）使用了 `background:` 简写，覆盖了 `input[type="checkbox"]:checked`（特异性 `0,2,1`）的 `background-color` 与勾选图标 `background-image`。 | 将第 6184 行改为 `background-color: var(--nx-glass-tint-2)`（不覆盖 `background-image`），或将第 6206 行补充 `:root[data-material="liquid-glass"] input[type="checkbox"]:checked`。 |
| **M4-F3** | 低（导航折行） | `apps/desktop/src/components/SettingsModal.tsx:654` | Shot 05 中 Tab 6 `MCP、守护进程与历史` 在出现待重启琥珀色徽章 `1` 后折为两行（孤字 `史` 掉至第二行）。 | 将中文 Tab 名精简为 `MCP 与守护进程` 或增大左侧导航 rail 宽度并保持 `white-space: nowrap`。 |
| **M4-F4** | 微（细节打磨） | `ProjectWizardModal.tsx` / `SettingsModal.tsx` / `IssueConsoleView.tsx` | ① Shot 03「默认分支」输入框被右侧带说明文字的「初始化脚本」栏拉高；② Shot 01 底部 6 套壁纸预设呈 5+1 换行，第 6 套「深空星尘」落至折叠线下方；③ Shot 07 `**... \`#15260\` ...**` 加粗内嵌套反引号未递归解析为行内代码胶囊。 | 分别添加 `align-items: start`、调整预设网格为 3×2 或 6 列、增强简易行内 Markdown 解析器支持加粗内嵌套代码。 |


---

## 五、二轮立即修复与复拍闭环（2026-12-06 06:43）

在首轮目视巡检后，主控已即刻完成 **M4-F1 / M4-F2 / M4-F3** 三项修复、重跑 Desktop Vitest `49/49`、重编独立 Release `nexus-desktop --features custom-protocol`，并完整重跑 `verify_m4_capture.py`（63 工具 MCP E2E + 8 张 2880×1800 复拍 + 动效视频，`consoleErrorCount == 0`）：
- **M4-F1 已清零**：`SettingsModal.tsx` 的 `MCP_CAPABILITY_DOMAINS` 更新为 8 大域精确合计 **63 项工具**（与 `target/release/nexus mcp-server` 实测 `tools/list` 100% 一致），复拍 Shot `05` 目视确认显示「`就绪 · 63 能力` / `开放 8 大域、共 63 项强类型控制工具`」。
- **M4-F2 已清零**：`workbench.css:6184` 限定为 `:root[data-material="liquid-glass"] input[type="checkbox"]:not(:checked)`，复拍 Shot `01` 目视确认「启用动态壁纸动画」复选框在 Liquid Glass 下正确呈现蓝色强调底色与白色勾选图标。
- **M4-F3 已清零**：Tab 6 标题精简为 `MCP 与守护进程`（en-US: `MCP & Daemon`），复拍 Shot `05` 目视确认附带待重启徽章 `1` 时单行齐整、零折行。
