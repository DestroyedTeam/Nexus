# Nexus v0.2.0-M1（Phase 1）独立实机视觉复拍验收报告

- **目标提交**：`6d080d5`（`feat(v0.2.0-m1): auto tool icon resolution (RWI/MCP/Skill), UIOS micro-controls, bottom drawer terminal, SessionMinimap, SessionDetailCard & click-to-preview FilePreviewPane`）
- **验证二进制**：独立 Release 构建（启用 `custom-protocol` 内嵌前端）
  - `apps/desktop/src-tauri/target/release/nexus-desktop`
  - `target/release/nexusd`
  - `target/release/nexus-pty-shim`
- **运行环境**：完全隔离临时目录 `/tmp/nxm1_*` 与独立 UDS（`nexusd-ui.sock` + `pty-shim.sock` + `e2e-probe.sock`），注册真实仓库 `/Users/vincentadamnemessis/.t3/projects/nexus`，白盒探针确认 `transportMode: "live_uds"`、`consoleErrorCount: 0`、`appliedLedgerSeq: 8`。
- **驱动方式**：复用 `benchmarks/v41_ui_ux/scripts/nx_ax.py` 与 `nx_wire.py`，通过 macOS Accessibility + Quartz 真实键鼠事件操控，并使用原生窗口截图 `screencapture -x -o -l <wid>` 原子落盘（`.tmp.png` -> `os.replace`）。
- **结论总评**：**5/5 核心验收项实机通过（PASS）**，同时如实记录 3 处非阻塞 UI 精细化打磨观察供后续 Phase 迭代参考。

---

## 一、5 张 Retina 高清实机截图逐项核验（全部经 PIL + 目视复核）

| # | 产物文件 | 分辨率 / 体积 | PIL 完整性 | 目视与 AX 实机核验结果 | 结论 |
|---|---|---|---|---|---|
| 1 | [01_settings_auto_icons_uios_controls.png](screenshots/01_settings_auto_icons_uios_controls.png) | `2880×1800` RGBA / `825 KB` | PASS | 设置弹窗「外观与字体」完整呈现自定义液态玻璃 `<select>`（界面材质 / 聚焦样式 / 输入框密度）与复选框（减少界面动效）；「自动工具图标解析」卡片清晰标注 **自动溯源 · 免配置** 及 `MCP 服务` / `Skills 元数据` / `RWI 实时动态应用图标` 胶囊；AX 树与视觉双重确认**手动工具图标配置表单已彻底移除**（`has_manual_icon_form: false`）。 | **PASS** |
| 2 | [02_bottom_drawer_terminal_live_echo.png](screenshots/02_bottom_drawer_terminal_live_echo.png) | `2880×1800` RGBA / `691 KB` | PASS | 点击顶栏「终端」胶囊展开**底部抽屉式终端**（带顶部拖拽把手、标题栏「状态」「清空」「停靠右侧」停靠切换按钮与向下收起 `ChevronDown` 箭头、`终端 1` + `+ 新建终端` 标签页）；真实键入 `echo NEXUS_M1_BOTTOM_PTY_OK` 回车后，xterm 实时回显 `NEXUS_M1_BOTTOM_PTY_OK` 并回到活跃 zsh 提示符。 | **PASS** |
| 3 | [03_populated_minimap_detail_highlight.png](screenshots/03_populated_minimap_detail_highlight.png) | `2880×1800` RGBA / `846 KB` | PASS | 同屏清晰呈现：① 左侧边缘悬浮液态玻璃 **SessionMinimap**（多轮次与工具刻度条）；② 右上角展开的 **SessionDetailCard** 浮窗（就绪状态、`DeepSeek V4 Pro · medium`、`nexus · main`、`2 轮对话 · 4 次工具调用`、`9% (5,115 / 400,000)`、`工具耗时 316ms`、会话 ID 与 3 个快捷操作按钮）；③ Rust 与 TSX 语法高亮代码块（带语言标签、行数与复制按钮）；④ 展开的「工具执行链 (4 步)」含 **`RWI · Safari`**（Compass 图标）、**`RWI · Xcode`**（Code 图标）、`mcp_codegraph_explore` 与真实执行的 `fs_read`；⑤ 内联及工具卡片上的可点击路径芯片（`apps/desktop/src/App.tsx:10`、`crates/nexusd/src/server.rs:1`）。 | **PASS** |
| 4 | [04_click_file_preview_right_pane.png](screenshots/04_click_file_preview_right_pane.png) | `2880×1800` RGBA / `1,099 KB` | PASS | 真实点击对话中的路径芯片 `在右侧预览 apps/desktop/src/App.tsx 第 10 行` 后，右侧检查器自动切至「内置预览 -> 文件源码预览」（**FilePreviewPane**，带「返回 HTML/网页预览」按钮），准确加载仓库真实文件，展示完整行号（`1–36`）、TypeScript 语法高亮、**第 10 行蓝色高亮底纹 + 左侧强调竖条**，底栏显示 `共 3,399 行 · 定位 #L10`。 | **PASS** |
| 5 | [05_right_click_portal_and_git_sticky.png](screenshots/05_right_click_portal_and_git_sticky.png) | `2880×1800` RGBA / `1,043 KB` | PASS | **F2 验证通过**：在左侧栏会话行右缘（`x=258.0, y=185.5`）触发真实右键，由 `createPortal` 挂载的菜单（置顶 / 重命名 / 在当前位置分叉 / 分叉到其他项目分组 / 移动到 / 复制 CLI 接力命令 / 归档会话 / 删除会话）**完整跨越侧栏右边框悬浮于画布之上，零裁切**。<br>**F4 验证通过**：右侧「Git 与 Worktree」面板展示 `main 6d080d5`、`工作区改动 (45)` 定高可滚动文件列表（可见约 6 行自定义复选框条目），底部**吸底提交区**（提交说明输入框 + `已选 45/45 个文件` + `暂存并提交` 按钮）完整可见无遮挡。 | **PASS** |

---

## 二、动效视频与媒体完整性校验

- **视频产物**：[v020_m1_motion.mp4](v020_m1_motion.mp4)
- **`ffprobe` 校验结果**：
  - 编码 / 格式：`h264`（`yuvj420p` + `faststart`）
  - 分辨率 / 帧率：`1600×1086` @ `12 fps`
  - 总帧数 / 时长：`227 frames` / `18.92 s`
  - 文件大小：`1,273,271 bytes`（`~1.21 MB`）
- **PNG 校验**：5 张截图全部执行 `ImageFile.LOAD_TRUNCATED_IMAGES = False` + `PIL.Image.verify()` + `load()`，均通过且由视觉模型逐张目视核查。
- **元数据清单**：[verify_manifest.json](verify_manifest.json)
- **复拍脚本**：[verify_m1_capture.py](verify_m1_capture.py)

---

## 三、目视复核如实记录的精细化观察（非阻塞 / 供后续打磨）

1. **`FilePreviewPane` 窄栏头部文件名过度截断（图 04）**：右侧检查器宽度 `438px` 时，文件预览头部单行同时放置文件名、`TypeScript`、`# L10`、`复制路径`、`复制内容`、刷新与关闭图标，导致 `App.tsx` 被挤压截断为 `A..`（副标题 `apps/desktop/src/App.t...` 亦略有截断）。建议后续将操作按钮收窄为纯图标+Tooltip 或将元信息折至紧凑第二行，以完整保留文件名。
2. **自定义 `<select>` 下拉箭头在深色液态玻璃下对比度偏低（图 01）**：设置弹窗中三个自定义 `<select>` 控件圆角与边框质感统一，但右侧下拉指示箭头视觉存在感较弱，建议略微提高指示箭头不透明度。
3. **窄画布下右上角 `SessionDetailCard` 胶囊与滚入顶部的代码块略有叠压（图 04）**：右侧检查器展开压缩主画布宽度后，悬浮胶囊 `DeepSeek V4 Pro · medium · 2 轮 · 4 工具` 会盖住滚动至最顶部代码块的右上角；建议给会话流顶部增加少量安全内边距或为悬浮胶囊加更明显的毛玻璃背板隔离。

---

## 四、隔离环境清理与源码完整性确认

- **进程残留检查**：`ps aux | grep -E "nexusd|nexus-desktop|nexus-pty-shim"` -> **0 残留进程**。
- **临时目录清理**：`/tmp/nxm1_*` 已在 `finally` 块彻底删除（**0 残留目录**）。
- **源码与冻结测试保护**：`git diff --stat` 为空，未修改任何源码或冻结测试文件。
