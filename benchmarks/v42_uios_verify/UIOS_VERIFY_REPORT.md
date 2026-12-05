# Nexus Desktop V4.2 UIOS 实机视觉复拍与验收报告

- **验收日期**：2026-12-05（Asia/Shanghai）
- **被测提交**：`9a0ad0b` (`feat(v4.2-uios): unified 17-surface macOS Liquid Glass, restrained topbar, purified composer popover, full session right-click lifecycle, first-class Git/Worktree panel, and live PTY echo fix`)
- **被测二进制（Release 独立构建，含 `custom-protocol` 内嵌前端）**：
  - `apps/desktop/src-tauri/target/release/nexus-desktop`
  - `target/release/nexusd`
  - `target/release/nexus-pty-shim`
  - `target/release/nexus`
- **隔离运行环境**：独立临时目录 `/tmp/nx_v42_verify`（独立 `pty-shim.sock` / `nexusd-ui.sock` / `e2e-probe.sock` / `--file-key-anchor`），注册真实项目工作区 `/Users/vincentadamnemessis/.t3/projects/nexus`（真实分支 `main` @ `9a0ad0b`，29 个 Worktree），通过 macOS Accessibility API + 真实 Quartz 键鼠事件驱动，原生窗口 `screencapture -x -o -l <wid>` 截帧。
- **综合结论**：**核心 6 大 V4.2 改造项全部实机生效通过（10/10 实机抓帧完成、PIL 完整性校验 10/10 通过、MP4/GIF 合成及 `ffprobe` 校验通过、0 残留进程）**；同时在逐张目视核验与 AX 测量中如实记录了 **4 项可继续打磨的视觉/交互瑕疵**（详见第 4 节）。本轮验收严格只读，未修改任何源代码或冻结测试文件。

---

## 1. 六大 V4.2 核心目标逐项验收结论

| # | 验收项 | 结论 | 实机视觉与 AX 证据 |
|---|---|---|---|
| 1 | 17 表面统一 macOS Tahoe Liquid Glass + Neural Console 一键切换 | **通过** | 侧栏、顶栏、输入框、气泡、右键菜单、Inspector、设置弹窗、扩展市场均呈现统一磨砂半透玻璃与柔和顶高光；设置中切换 `神经控制台` 后即刻切换为纯碳黑极细 1px 工程风格（`01` / `02` / `07` / `08` / `10`）。 |
| 2 | 右上角顶栏精简为 4 控件（上下文 / Git / 终端 / `⋯`）+ `⌘J` | **通过（含 1 项层叠问题）** | 顶栏彻底告别旧版 9 按钮堆砌，清晰呈现 `13%`、`Git 3085`、`终端`、`⋯`、`⌘J`；点击 `⋯` 展开统一液态玻璃收纳菜单（`/btw 边路` / `制品` / `预览` / `变更` / `操控` / `追踪`）（`01` / `04`）。*瑕疵见 F1。* |
| 3 | 输入框净化与统一液态玻璃控制中心气泡（零底栏泄露、零刺眼蓝框） | **通过（含 1 项透底微瑕）** | 底栏仅保留左侧附件/`@`/`/`、中间模型胶囊与权限胶囊、右侧发送按钮；聚焦输入框时呈现柔和中性描边，无刺眼蓝框；点击模型胶囊整齐展开模型/推理强度/输出速度/详细程度/输出披露三档（精简/标准/全量）/RWI 开关/调度台/提示词 X-Ray/HTML 卡片（`01` / `03`）。*瑕疵见 F3。* |
| 4 | 原生右键 + `...` 完整 7 项会话生命周期菜单 | **通过（含 1 项右边裁切）** | 在侧栏会话行实测**原生右键**直接弹出完整液态玻璃菜单，包含：置顶、重命名、在当前位置分叉、分叉到其他项目/分组…、移动到…、复制 CLI 接力命令、归档会话、删除会话（红色强调），Esc 可正常关闭（`06`）。*瑕疵见 F2。* |
| 5 | 右侧第 1 位一等公民 Git & Worktree 面板 | **通过（含 1 项大仓滚屏问题）** | 点击顶栏 `Git` 胶囊立即展开右侧首位 `Git 与 Worktree` 面板，真实展示 `main`、`9a0ad0b`、`暂存 0 · 修改 1 · 未跟踪 3098`、分支下拉与 `+ 新建分支`、29 个真实 Worktree 列表（`主工作区`、`feat/nexus-backend` 等）及 `在此新建会话` / `移除` 操作（`05`）。AX 树实证存在 `前往 Diff 审阅`、`nx-git-input-commit` 与 `暂存并提交`。*瑕疵见 F4。* |
| 6 | 服务端 PTY 热流自动挂载 + 前端 Xterm 实时回显 | **通过（实证修复 D01）** | 打开右侧共享终端 `终端 1`，点击终端区后真实键入 `echo NEXUS_V42_PTY_LIVE_OK && uname -m` 并回车，xterm 屏幕清晰实时回显 `NEXUS_V42_PTY_LIVE_OK`、`arm64` 以及完整 zsh 提示符与焦点光标块，彻底关闭 V4.1 遗留的终端零回显阻塞缺陷（`09`）。 |

---

## 2. 10 张高清实机截图逐张目视核验清单

全部 PNG 均已通过 `PIL.Image.verify()` + `load()`（`ImageFile.LOAD_TRUNCATED_IMAGES = False`）校验，并已逐张通过 `read_file` 直接目视审查。

| 序号 | 文件 | 分辨率 / 大小 | PIL 校验 | 目视验收说明 |
|---|---|---|---|---|
| 01 | `screenshots/01_liquid_glass_dark_main.png` | 2800×1760 / 514 KB | PASS | 默认 Liquid Glass 深色全屏：悬浮毛玻璃侧栏、精简 4 控件顶栏 + `⌘J`、3 行极简净化输入框（底栏零泄露、聚焦柔和无刺眼蓝框）。 |
| 02 | `screenshots/02_liquid_glass_light_main.png` | 2800×1760 / 592 KB | PASS | Liquid Glass 浅色全屏：层次通透柔和，文字与控件对比度清晰，侧栏/顶栏/输入框保持完整材质一致。 |
| 03 | `screenshots/03_composer_unified_popover.png` | 2800×1760 / 631 KB | PASS | 点击 `DeepSeek V4 Pro · medium` 胶囊展开统一液态玻璃控制中心：模型/推理强度/输出速度/详细程度 + 输出披露（精简/标准/全量）+ RWI 开关 + 调度台/提示词 X-Ray/HTML 卡片全部收纳整齐（可见背景标题轻微透出，见 F3）。 |
| 04 | `screenshots/04_topbar_more_popover.png` | 2800×1760 / 555 KB | PASS | Inspector 收起状态下点击右上角 `⋯`，清晰展开玻璃收纳菜单：`辅助工具（/btw 边路）` 与 `工作台检查器（制品 / 预览 / 变更 / 操控 / 追踪）`（Inspector 打开时存在层叠遮挡，见 F1）。 |
| 05 | `screenshots/05_git_worktree_panel.png` | 2800×1760 / 776 KB | PASS | 点击顶栏 `Git` 胶囊展开右侧第 1 位 `Git 与 Worktree` 面板：真实显示 `main`、`9a0ad0b`、`暂存 0 · 修改 1 · 未跟踪 3098`、分支选择与 `+ 新建分支`、`Worktree 隔离工作区 (29)` 卡片列表（大仓下改动文件与提交区被推至首屏以下，见 F4）。 |
| 06 | `screenshots/06_session_right_click_menu.png` | 2800×1760 / 590 KB | PASS | 侧栏会话行触发**原生右键**展开液态玻璃菜单：完整可见 8 行条目（置顶、重命名、在当前位置分叉、分叉到其他项目/分组…、移动到…、复制 CLI 接力命令、归档会话、红色删除会话）；右侧边缘在侧栏边界处被轻微裁切（见 F2）。 |
| 07 | `screenshots/07_settings_liquid_glass.png` | 2800×1760 / 674 KB | PASS | 设置弹窗呈现全屏模糊背景 + 统一液态玻璃双栏模态框；首屏完整展示「界面材质与交互」（液态玻璃 / 柔和 / 舒适·3行 / 减少动效）、「工具图标管理」与 5 套视觉主题预设。 |
| 08 | `screenshots/08_marketplace_liquid_glass.png` | 2800×1760 / 630 KB | PASS | 扩展市场弹窗统一为液态玻璃材质，实时拉取并展示 `公开市场 · 11 个结果`，每项右侧整齐排列 `未安装` 状态标签与单行高对比 `安装` 按钮。 |
| 09 | `screenshots/09_terminal_live_pty_echo.png` | 2800×1760 / 576 KB | PASS | 右侧多标签共享终端 `终端 1`（带 `+ 新建终端` / `状态` / `清空`）：实机键入 `echo NEXUS_V42_PTY_LIVE_OK && uname -m` 后，xterm 真实清晰回显 `NEXUS_V42_PTY_LIVE_OK` 与 `arm64` 以及完整 zsh 提示符和光标块。 |
| 10 | `screenshots/10_neural_console_switch.png` | 2800×1760 / 318 KB | PASS | 在设置中一键切换 `神经控制台` 后主界面即刻切换为纯碳黑无玻璃高对比工程控制台材质，与 Liquid Glass 形成鲜明双材质区分。 |

---

## 3. 视频与动图产出及 `ffprobe` 校验

> 诚实溯源说明：以下 MP4 与 GIF 均由本次实机捕获的 10 张原生窗口高清关键帧按章节顺序合成（附中文标题栏与平滑淡入淡出转场），非连续屏幕录屏。

| 产出文件 | 格式 / 编码 | 分辨率 | 帧率 / 总帧数 | 时长 | 体积 | `ffprobe` 状态 |
|---|---|---|---|---|---|---|
| `v42_uios_walkthrough.mp4` | MP4 / H.264 (`yuvj420p`) | 1800×1232 | 12 fps / 397 帧 | 33.08 s | 1.76 MB | **PASS** |
| `v42_uios_walkthrough.gif` | GIF (`bgra`) | 960×676 | 6 fps / 118 帧 | 19.67 s | 3.96 MB | **PASS** |

完整校验元数据另存：`benchmarks/v42_uios_verify/media_verify.json`。

---

## 4. 诚实记录的实机视觉与交互瑕疵（4 项）

本轮严格逐张目视并核查 AX 树后，发现以下 4 项真实存在的打磨点，建议在后续小版本补齐：

1. **F1（中）— Inspector 打开时，顶栏 `⋯` 玻璃收纳菜单被右侧抽屉层叠遮挡**：
   - **现象**：当右侧 Inspector 抽屉处于展开态时，点击右上角 `⋯`（`nx-topbar-btn-more-panels`），AX 树中菜单项已渲染，但视觉上被右侧 `.nx-inspector` 抽屉遮挡不可见；收起 Inspector 后菜单正常浮于顶层显示（见 `04_topbar_more_popover.png`）。
   - **根因推测**：顶栏应用 `backdrop-filter` 后创建了独立 stacking context，其 `z-index` 低于或平级于后序 DOM 中的右侧 Inspector，导致菜单未逃逸顶栏层叠上下文（建议将 `.nx-topbar` 的 `z-index` 显式高于 Inspector，或将浮层通过 Portal 挂载至 `document.body`）。
2. **F2（低-中）— 侧栏会话右键菜单右边缘被侧栏容器裁切**：
   - **现象**：在 `06_session_right_click_menu.png` 中，右键菜单整体向右偏移后，菜单右边缘正好被 252px 宽侧栏的右边界垂直裁切，失去右侧圆角与右边描边，且 `分叉到其他项目/分组…` 紧贴裁切边缘。
   - **根因推测**：菜单直接渲染在带 `overflow: hidden/auto` 的侧栏内部容器中；改用 `createPortal(..., document.body)` 配合 `position: fixed` 可彻底避免裁切。
3. **F3（低）— 输入框统一气泡背景透明度偏高，叠加高对比欢迎标题时轻微透底**：
   - **现象**：在 `03_composer_unified_popover.png` 中，欢迎页高对比白色标题「有什么我可以帮你的？」透过半透明玻璃气泡在「输出披露 · 标准」行附近明显透出，轻微影响局部文字可读性。
   - **建议**：小幅提高深色模式下 `.nx-composer-model-popover` 的玻璃基底不透明度（如由当前 alpha 提升约 +0.10~0.14）并保持 `backdrop-filter: blur(28px) saturate(160%)`，兼顾通透感与文字清晰度。
4. **F4（中）— Git & Worktree 面板在大仓（29 Worktree / 3000+ 未跟踪文件）下未给列表设独立滚动区，提交区落至极远首屏外**：
   - **现象**：在真实仓库（29 个 Worktree、3098 个未跟踪文件）中打开 `Git 与 Worktree` 面板（`05_git_worktree_panel.png`），Worktree 列表直接完整平铺占满整个首屏高度；AX 实测 `前往 Diff 审阅` 位于 `y = 3026px`，`nx-git-input-commit` 与 `暂存并提交` 被 3000+ 文件列表推至 `y ≈ 101,793px`，用户无法直接触达提交框。
   - **建议**：为 Worktree 列表与改动文件列表分别设置可折叠或固定 `max-height`（如 `220px~260px`）内部滚动区（及文件列表分页/截断提示），并将底部提交区（`nx-git-input-commit` + `暂存并提交`）设为 `position: sticky; bottom: 0` 常驻底部。

---

## 5. 环境清理与只读合规确认

- **临时进程清理**：已向本次启动的 `nexus-desktop` / `nexusd` / `nexus-pty-shim` 进程组发送终止信号并删除临时目录 `/tmp/nx_v42_verify`。
- **清理复核**：执行 `ps aux | grep -E "nexus-desktop|nexusd|nexus-pty-shim" | grep -v grep` 结果为 **`ZERO_REMAINING_PROCESSES`（0 残留进程）**。
- **源代码只读**：`git diff --stat` 确认本轮未改动任何应用源代码或冻结测试文件，全部验收产物集中输出于 `benchmarks/v42_uios_verify/`。
