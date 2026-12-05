# Nexus V4.1 阶段 B · CLI TUI + macOS Desktop 实机 UI/UX 验收与缺陷报告

> 生成时间：2026-12-05T16:15:09+0800　·　全部素材均来自**真实运行**的 Release `nexus-desktop` / `nexus` CLI + 真实隔离 `nexusd`（真实 Magpie 模型），零伪造；无法证实之处均明确标注。

## 0. 结论摘要

- Desktop 逐控件记录 35 条（已去重；「RPC 可达」与「界面可用」已区分，终端等 4 条原「通过」已更正），状态分布：{'partial': 3, 'pass': 26, 'defect': 6}；CLI TUI 3 大模块：1 通过、2 部分通过。
- 实机缺陷共 **33** 条：阻断 3、严重 17、轻微 13（其中 2 条标注「待确认」）。
- 最影响可用性的 5 个问题：① 共享终端完全无输出（阻断）；② 调度台 / Prompt X-Ray / HtmlCard 缺失整族 CSS，被渲染为消息流末尾的裸 HTML（阻断）；③ L1 审批不自动弹模态框，仅顶栏小徽标，且模态框本身贴左缘未居中；④ 「标准」与「全量」披露档位像素级相同；⑤ CLI 审批卡片叠绘在旧时间线上，旧文字穿透、输入框被截断。
- 验收证据本身也有缺口（见第 5 节）：10a 实为权限页、10f 并无弹窗、09a/b/c 完全相同、没有任何连续原始录屏。

## 1. 测试环境与方法

| 项 | 值 |
|---|---|
| Desktop 进程 | Release `nexus-desktop`（窗口标题「Nexus [E2E VERIFICATION INSTANCE]」，启动实测 RSS **~105 MB**）|
| 守护与 PTY 进程 | 隔离 Release `nexusd`（PID 23740，RSS **16.8 MB** / 17,152 KB）+ `nexus-pty-shim`（PID 24672，RSS **4.4 MB** / 4,464 KB）|
| 传输 | live_uds（真实 UDS，隔离 daemon boot_id `nexusd_01M92GR8RJJFCYYZMECRPC8YFK`）|
| 截图方式 | screencapture -l <CGWindowID> (native window, Retina 2x)（Retina 2×，2800×1760）|
| 驱动方式 | macOS Accessibility API + Quartz CGEvent real input |
| CLI 驱动 | 真实 PTY（120×34）运行 `./target/release/nexus` + 真实 nexusd UDS；pyte 解码 + PIL 渲染成 PNG，逐帧落盘 |
| 完整性校验 | 所有 PNG 通过 `PIL.Image.verify()` + `load()`（`LOAD_TRUNCATED_IMAGES=False`）；所有视频经 `ffprobe -count_frames` |

## 2. 逐控件验收总表

### 2.1 Desktop（10 大模块）

#### 01-02 主题

| 控件 | 状态 | 说明 | 截图证据 |
|---|---|---|---|
| 深色主题切换 (nx-sidebar-tab-theme-dark) | ✅ 通过 | 侧边栏外观 tablist 点击生效 | [`screenshots/01_desktop_dark_main.png`](screenshots/01_desktop_dark_main.png) |
| 浅色主题切换 (nx-sidebar-tab-theme-light) | ✅ 通过 | 侧边栏外观 tablist 点击生效 | [`screenshots/02_desktop_light_main.png`](screenshots/02_desktop_light_main.png) |

#### 03 侧边栏

| 控件 | 状态 | 说明 | 截图证据 |
|---|---|---|---|
| 新建会话 (nx-sidebar-btn-new-thread) | ✅ 通过 | 点击后真实 rpc_create_session 生成新会话 | [`screenshots/03a_sidebar_new_session.png`](screenshots/03a_sidebar_new_session.png) |
| 搜索过滤 (nx-sidebar-input-search) | ✅ 通过 | 输入关键词后客户端过滤会话列表 | [`screenshots/03b_sidebar_search_filter.png`](screenshots/03b_sidebar_search_filter.png) |
| 切换会话 (nx-sidebar-btn-thread-*) | ✅ 通过 | 点击真实会话行切换当前会话 | [`screenshots/03_desktop_sidebar_projects_sessions.png`](screenshots/03_desktop_sidebar_projects_sessions.png) |
| 新建分组 (nx-sidebar-btn-add-section-*) | ✅ 通过 | 输入分组名回车后真实 upsert_section | [`screenshots/03c_sidebar_section.png`](screenshots/03c_sidebar_section.png) |

#### 04 流式 / Pin / 边路 / 队列

| 控件 | 状态 | 说明 | 截图证据 |
|---|---|---|---|
| 流式输出 (rpc_submit_prompt + semantic stream) | ✅ 通过 | 真实模型 token 增量流式渲染 | [`screenshots/04a_streaming.png`](screenshots/04a_streaming.png) |
| 流式中途 Pin 打标 (nx-msg-pin-*) | ✅ 通过 | 点击后按钮文案由「固定为批注」变为「已置顶」，真实 rpc_upsert_annotation；见 04_desktop_streaming_pin_btw_queue.png 中「固定为批注」与已置顶态 | [`screenshots/04b_stream_pin.png`](screenshots/04b_stream_pin.png) |
| /btw 侧边问答 (nx-btw-*) | ✅ 通过 | 真实 rpc_ask_side_question 返回答案且不写入主会话账本 | [`screenshots/04c_btw_drawer.png`](screenshots/04c_btw_drawer.png) |
| Queue 排队 (nx-composer-btn-queue-prompt) | ✅ 通过 | 运行中排队后续提示词，真实 rpc_queue_prompt | [`screenshots/04d_queue_drawer.png`](screenshots/04d_queue_drawer.png) |
| 流式输出 (rpc_submit_prompt + TokenDelta 语义流) | ✅ 通过 | 发送后立即出现 nx-composer-btn-stop-turn=True | [`screenshots/04a_streaming.png`](screenshots/04a_streaming.png) |
| Steer 转向 (nx-composer-btn-steer-turn) | ⚠️ 记录为通过，但无截图证据 | 运行中改写当前轮次方向 | （无截图） |

#### 05 模型旋钮与输出披露

| 控件 | 状态 | 说明 | 截图证据 |
|---|---|---|---|
| reasoning_effort / service_tier / verbosity 三旋钮 | ✅ 通过 | 推理强度 low/medium/high 切换 medium→high 成功；详细程度 low/medium/high 切换 medium→high 成功；输出速度仅 priority 一档（见缺陷记录） | [`screenshots/05a_model_knobs.png`](screenshots/05a_model_knobs.png) |
| 三档披露 (精简 / 标准 / 全量) 经「输出披露」按钮 | ✅ 通过 | 实测: [{"level": "精简", "shot": "benchmarks/v41_ui_ux/screenshots/05b_disclosure_0_精简.png", "reachable": true, "capsules": 0}, {"level": "标准", "shot": "b… | [`screenshots/05_desktop_model_knobs_and_disclosure.png`](screenshots/05_desktop_model_knobs_and_disclosure.png) |
| Ctrl+O 键盘三档切换 | ✅ 通过 | 真实 Ctrl+O 键盘事件生效：第1次按下即产生 218262 像素变化（折叠胶囊展开/收起），第2次按下与第3次按下之间 0 像素差异——与「标准/全量渲染相同」缺陷一致。焦点须先移出输入框，否则事件被忽略。 | [`screenshots/evidence/ctrlO_0.png`](screenshots/evidence/ctrlO_0.png)<br>[`screenshots/evidence/ctrlO_1.png`](screenshots/evidence/ctrlO_1.png) |

#### 06 Prompt X-Ray 与 HtmlCard

| 控件 | 状态 | 说明 | 截图证据 |
|---|---|---|---|
| 提示词 X-Ray (get_prompt_x_ray) | ❌ 缺陷 | 点击后真实拉取分层提示词 | [`screenshots/06a_prompt_xray.png`](screenshots/06a_prompt_xray.png) |
| 内联富报告卡片 (render_html_card) | ⚠️ 部分通过 | render_html_card RPC 渲染成功，但显示层存在多项缺陷：无 UI 入口、被 iframe 硬裁、重复三张、切换会话后消失、未做主题桥接 | [`screenshots/06_desktop_prompt_xray_and_html_card.png`](screenshots/06_desktop_prompt_xray_and_html_card.png) |

#### 07 Diff 审阅

| 控件 | 状态 | 说明 | 截图证据 |
|---|---|---|---|
| Diff 审阅面板 (nx-topbar-btn-inspector-diff) | ✅ 通过 | 面板打开=True，空态文案出现=True | [`screenshots/07a_diff_panel.png`](screenshots/07a_diff_panel.png) |
| 逐块 Accept/Reject (nx-diff-btn-accept/reject-*) | ❌ 缺陷 | 实测 accept 按钮 0 个、reject 按钮 0 个 | [`screenshots/07a_diff_panel.png`](screenshots/07a_diff_panel.png) |

#### 08 PTY 终端

| 控件 | 状态 | 说明 | 截图证据 |
|---|---|---|---|
| 终端输入与回显 (nx-terminal-input-main) | ❌ 缺陷 | 实测零回显（见缺陷：共享终端完全无输出）；原「通过」仅代表 spawn_session_pty RPC 可达 | [`screenshots/08a_terminal_echo.png`](screenshots/08a_terminal_echo.png) |
| 状态按钮 (nx-terminal-btn-status) | ❌ 缺陷 | 点击后终端区仍零输出（见缺陷：共享终端完全无输出）；原「通过」仅代表按钮可点击 | [`screenshots/08b_terminal_status.png`](screenshots/08b_terminal_status.png) |
| 多标签（新建 / 切换 / 关闭标签） | ❌ 缺陷 | AX 树中 nx-terminal-tab-* 控件 0 个 | [`screenshots/08b_terminal_status.png`](screenshots/08b_terminal_status.png) |

#### 09 调度台与扩展市场

| 控件 | 状态 | 说明 | 截图证据 |
|---|---|---|---|
| 打开调度台 (composer 工具栏按钮) | ✅ 通过 |  | [`screenshots/09a_scheduler_open.png`](screenshots/09a_scheduler_open.png) |
| 新建任务 (upsert_scheduled_task) | ✅ 通过 | 真实 daemon RPC 验证：list_scheduled_tasks 返回 task_1796457157944「每小时任务」(interval 3600000ms, enabled=true)，操作后变为 []；窗口像素逐帧变化 419785→432769→429687→419785。注意：… | [`screenshots/evidence/s1_after_add.png`](screenshots/evidence/s1_after_add.png)<br>[`screenshots/evidence/s3_after_run.png`](screenshots/evidence/s3_after_run.png)<br>[`screenshots/evidence/s4_after_delete.png`](screenshots/evidence/s4_after_delete.png) |
| 立即运行 (run_scheduled_task_now) | ✅ 通过 | 真实 daemon RPC 验证：list_scheduled_tasks 返回 task_1796457157944「每小时任务」(interval 3600000ms, enabled=true)，操作后变为 []；窗口像素逐帧变化 419785→432769→429687→419785。注意：… | [`screenshots/evidence/s1_after_add.png`](screenshots/evidence/s1_after_add.png)<br>[`screenshots/evidence/s3_after_run.png`](screenshots/evidence/s3_after_run.png)<br>[`screenshots/evidence/s4_after_delete.png`](screenshots/evidence/s4_after_delete.png) |
| 删除任务 (delete_scheduled_task) | ✅ 通过 | 真实 daemon RPC 验证：list_scheduled_tasks 返回 task_1796457157944「每小时任务」(interval 3600000ms, enabled=true)，操作后变为 []；窗口像素逐帧变化 419785→432769→429687→419785。注意：… | [`screenshots/evidence/s1_after_add.png`](screenshots/evidence/s1_after_add.png)<br>[`screenshots/evidence/s3_after_run.png`](screenshots/evidence/s3_after_run.png)<br>[`screenshots/evidence/s4_after_delete.png`](screenshots/evidence/s4_after_delete.png) |
| 市场搜索框 (nx-marketplace-input-search) | ✅ 通过 | 输入关键词过滤已加载的 Skills / Plugins / MCP 列表 | [`screenshots/09_desktop_scheduler_and_marketplace.png`](screenshots/09_desktop_scheduler_and_marketplace.png) |

#### 10 设置 / 图标 / L1 审批

| 控件 | 状态 | 说明 | 截图证据 |
|---|---|---|---|
| 打开设置 (nx-sidebar-btn-settings) | ✅ 通过 |  | [`screenshots/10a_settings_appearance.png`](screenshots/10a_settings_appearance.png) |
| 设置标签页集合 | ✅ 通过 | 实测可见标签: ["", "this button also has an action to zoom the window", "关闭设置窗口", "外观与字体", "模型与韧性", "设置分类导航"] | [`screenshots/10a_settings_appearance.png`](screenshots/10a_settings_appearance.png) |
| 权限与安全 标签页 | ✅ 通过 |  | [`screenshots/10b_settings_permissions.png`](screenshots/10b_settings_permissions.png) |
| 配置历史与回滚 标签页 | ✅ 通过 |  | [`screenshots/10c_settings_history.png`](screenshots/10c_settings_history.png) |
| 自定义工具图标面板 | ❌ 缺陷 | 设置全部标签页中图标相关控件 0 个 | [`screenshots/10c_settings_history.png`](screenshots/10c_settings_history.png) |
| 权限模式切换 (nx-composer-btn-permission-mode) | ✅ 通过 | 真实 set_session_permission_mode；菜单项: [["nx-composer-perm-opt-plan", "Plan 只读规划"], ["nx-composer-perm-opt-ask", "Ask 询问确认"], ["nx-composer-perm-opt-auto… | [`screenshots/10e_perm_ask.png`](screenshots/10e_perm_ask.png) |
| L1 审批弹窗 (approval_pending) | ⚠️ 部分通过 | approval_pending 真实触发，但模态框不会自动弹出：仅顶栏出现「待审批」徽标，点击后才出现模态框；原证据 10f 并无弹窗，已更正为 10h | [`screenshots/10h_approval_after_alert_click.png`](screenshots/10h_approval_after_alert_click.png) |
| 仅批准本次 (resolve_approval) | ⚠️ 部分通过 | rpc_resolve_approval 可达；10 号图并无模态框画面，Desktop 端「批准」的画面证据缺失（CLI 侧 a / d 链路有真实帧证据） | [`screenshots/10_desktop_settings_icons_l1_approval.png`](screenshots/10_desktop_settings_icons_l1_approval.png) |

> 注：清单里同一控件被前序多次重复写入（X-Ray / HtmlCard / 流式输出），已按（模块, 控件）去重并保留最差状态；终端回显 / 状态按钮 / HtmlCard / 仅批准本次 4 条原为「通过」，因与缺陷记录或画面证据矛盾已更正；「Steer 转向」在原始记录中没有截图证据。

### 2.2 CLI TUI（3 大模块）

| 模块 | 状态 | 已走通的控件 | 说明 | 截图证据 |
|---|---|---|---|---|
| CLI① 欢迎页 / 斜杠命令菜单 / @文件补全 | ✅ 通过 | attach 真实会话首屏；输入 / 打开补全菜单 (↑↓ 选择 · Tab 补全 · Enter 执行 · Esc 关闭)；@ 文件模糊补全；深/浅主题帧 | 全部按预期 | [`screenshots/11_cli_tui_welcome_and_slash_menu.png`](screenshots/11_cli_tui_welcome_and_slash_menu.png)（原始帧：`logs/cli_11*`）|
| CLI② Ctrl+O 三级输出披露 | ⚠️ 部分通过 | /mode full_access；Balanced 默认；Ctrl+O→Verbose；Ctrl+O→Compact；Ctrl+O→Balanced 循环闭合 | 真实按键 0x0F 三次均被接受且右上角标签正确循环；但正文三态在帧中无可见差异（见缺陷） | [`screenshots/12_cli_tui_compact_balanced_verbose.png`](screenshots/12_cli_tui_compact_balanced_verbose.png)（原始帧：`logs/cli_12*`）|
| CLI③ Diff 抽屉 / L1 审批卡片 | ⚠️ 部分通过 | Shift+Tab 切换模式；fs_edit_cas 真实变更 → Ctrl+D Diff 抽屉(词级高亮)；审批卡片 a 批准一次；j/k 滚动卡片内 Diff；d 拒绝 → ERR_PERMISSION_DENIED | 功能链路全部走通；审批卡片存在叠绘/截断/低对比度缺陷 | [`screenshots/13_cli_tui_diff_and_approval.png`](screenshots/13_cli_tui_diff_and_approval.png)（原始帧：`logs/cli_13*`）|

## 3. 实机抓到的全部 UI/UX 缺陷

以下按严重度排序；「来源」区分前序工程师（MiniMax M4）已记录与收尾复核时看图/看帧新发现。

### D01 · 🔴 阻断 · [PTY 终端] 共享终端完全无输出：输入命令与「状态」按钮均零回显

- **现象**：在真实运行态（live_uds，daemon_boot_id=nexusd_01M92GR8RJJFCYYZMECRPC8YFK）下，向 nx-terminal-input-main 输入 `echo NEXUS_PTY_OK && uname -m` 并回车，终端区域无任何回显；随后点击 nx-terminal-btn-status（状态），依然零输出。客观像素实测：终端区域 (1932,224) 共 430000 像素，仅 4 种唯一颜色，亮度>60 的像素仅 210 个（即只有一个光标块），证明终端渲染区为绝对空白。同时观察到：点击「状态」后窗口 traffic light 变灰、AXFocused=False，疑似用户态 PTY 路径抛出未捕获异常。pty-shim 进程存活（PID 24672，RSS 4464），pty-shim.sock 存在；desktop.log / nexusd.log / pty-shim.log 均为 0 字节，无 stderr 佐证。另：终端输入区 nx-terminal-input-main 的 AX frame 高度仅 10px（1542,211,434,10），低于任何可点击/可聚焦的最小可用高度。
- **复现**：展开共享终端面板 → 点击输入区 → 输入命令 → 回车；或点击终端面板右上角「状态」按钮
- **证据**：[`screenshots/08a_terminal_echo.png`](screenshots/08a_terminal_echo.png)<br>[`screenshots/08b_terminal_status.png`](screenshots/08b_terminal_status.png)<br>[`screenshots/evidence/terminal_crop.png`](screenshots/evidence/terminal_crop.png)
- **来源**：前序工程师（实机驱动时记录）

### D02 · 🔴 阻断 · [调度台] 调度台面板无 CSS 样式，被渲染成消息流末尾的裸 HTML 段落且默认落在视口之外

- **现象**：ConversationCanvas.tsx:1641 渲染 <section className="nx-scheduled-tasks-drawer">，但 workbench.css （4406 行 / 576 条规则）中 nx-scheduled-tasks-drawer 与 nx-scheduled-task-row 的 CSS 规则数为 0。缺失 position/fixed 定位后，该面板退化为消息滚动区内的普通流式块，被排在全部 HtmlCard 之后。实测：点击「调度台」后 AX 树确实生成了 新增任务/立即运行/删除 控件，但其坐标 y=1068~1179，而窗口可视区下沿为 y=979 —— 整个面板 100% 位于可视区之外，用户点击后屏幕无任何变化。只有把消息流手动滚到底部，面板才以「一个 h2 + 两个灰色裸按钮」的形态出现，无抽屉外观、无边框、无层级。这导致任务书要求的「新建 / 列表 / 立即运行 / 删除」在默认视角下完全不可达。
- **复现**：点击 composer 工具栏「调度台」→ 屏幕无任何变化；必须把消息流滚到底部才能看到裸按钮
- **证据**：[`screenshots/evidence/dbg_sched_click.png`](screenshots/evidence/dbg_sched_click.png)<br>[`screenshots/evidence/dbg_scroll19.png`](screenshots/evidence/dbg_scroll19.png)<br>[`screenshots/evidence/s1_after_add.png`](screenshots/evidence/s1_after_add.png)
- **来源**：前序工程师（实机驱动时记录）

### D03 · 🔴 阻断 · [样式体系] workbench.css 缺失整族组件样式：调度台抽屉 / Prompt X-Ray 抽屉 / HtmlCard 全部无 CSS 规则

- **现象**：在 apps/desktop/src/styles/workbench.css（4406 行，576 条选择器）中检索，以下 class 的 CSS 规则数全部为 0：nx-scheduled-tasks-drawer、nx-scheduled-task-row、nx-prompt-xray-drawer、nx-html-card。这四个 class 在 ConversationCanvas.tsx 中均有 JSX 使用。这不是单点 bug，而是同一批新特性整体漏写样式层，直接解释了本轮验收中三个独立现象：调度台渲染到视口外、Prompt X-Ray 抽屉没有抽屉外观、HtmlCard 呈现为白色裸边框且内容被硬裁。属于顶层设计层面的缺失。
- **复现**：对比 workbench.css 选择器清单与 ConversationCanvas.tsx 中使用的 className
- **证据**：[`screenshots/evidence/dbg_scroll19.png`](screenshots/evidence/dbg_scroll19.png)<br>[`screenshots/06a_prompt_xray.png`](screenshots/06a_prompt_xray.png)<br>[`screenshots/07_desktop_diff_hunk_accept_reject.png`](screenshots/07_desktop_diff_hunk_accept_reject.png)
- **来源**：前序工程师（实机驱动时记录）

### D04 · 🟠 严重 · [侧边栏] 会话行「...」菜单无法用 Esc 或点击空白处关闭

- **现象**：nx-sidebar-btn-menu-* 展开后 AXExpanded=True；发送真实 Escape 键事件后菜单仍存在（menus=1, AXExpanded=True）；点击对话区空白处同样无法关闭。唯一关闭方式是再次点击同一个「...」按钮。
- **复现**：侧边栏 → 会话行「...」→ 按 Esc / 点击空白处 → 菜单不关闭
- **证据**：[`screenshots/evidence/defect_sidebar_menu_escape.png`](screenshots/evidence/defect_sidebar_menu_escape.png)
- **来源**：前序工程师（实机驱动时记录）

### D05 · 🟠 严重 · [composer] 运行中「停止 / 纠偏 / 排队」按钮文字被压缩成竖排

- **现象**：轮次运行期间 composer 右侧出现三个动作按钮，其文字被容器宽度压成两行竖排（「停
止」「纠
偏」「排
队」），按钮高度被撑高并与发送按钮错位，视觉上明显破版。
- **复现**：composer 发送一条会触发多步工具调用的提示词 → 轮次运行中观察 composer 右下角
- **证据**：[`screenshots/04_desktop_streaming_pin_btw_queue.png`](screenshots/04_desktop_streaming_pin_btw_queue.png)
- **来源**：前序工程师（实机驱动时记录）

### D06 · 🟠 严重 · [输出披露] 「标准」与「全量」两档渲染完全相同（像素级零差异）

- **现象**：对三档截图做逐像素比对（2800x1760）：精简 vs 标准 差异 218262 像素、bbox=(906,1022,2800,1502)；精简 vs 全量 差异同为 218262 像素、同 bbox；而 标准 vs 全量 差异为 0 像素、bbox=None。即前端只有 compact 档位真正改变渲染（折叠为「N 个文件读取」胶囊），balanced 与 verbose 在 UI 上完全不可区分，Ctrl+O 三档披露在桌面端实际只有两档可见效果。
- **复现**：composer → 输出披露 → 依次选 精简 / 标准 / 全量 → 后两档画面完全一致
- **证据**：[`screenshots/05b_disclosure_1_标准.png`](screenshots/05b_disclosure_1_标准.png)<br>[`screenshots/05b_disclosure_2_全量.png`](screenshots/05b_disclosure_2_全量.png)
- **来源**：前序工程师（实机驱动时记录）

### D07 · 🟠 严重 · [HtmlCard] HtmlCard 无任何 UI 触发入口

- **现象**：前端没有任何按钮调用 render_html_card / preview_html_card；卡片只能由 daemon 侧事件驱动，桌面端用户无法主动生成。
- **复现**：打开会话 → 无 HtmlCard 按钮；仅当 daemon 推送 html_card_rendered 事件时才出现
- **证据**：[`screenshots/06_desktop_prompt_xray_and_html_card.png`](screenshots/06_desktop_prompt_xray_and_html_card.png)
- **来源**：前序工程师（实机驱动时记录）

### D08 · 🟠 严重 · [Diff] 逐块 Accept/Reject 在真实运行态不可达

- **现象**：打开变更面板后 AX 树中 nx-diff-btn-accept-* = 0 个、nx-diff-btn-reject-* = 0 个，面板显示空态文案（暂无 2PC 暂存变更批次）。数据源 stagedDiffs 在 App.tsx:201 初始化为 []，且只被 handleHunkDecision 自身回写，从不由 daemon 的 staged_diff_batch 事件填充，因此本轮真实工具调用产生的暂存差异无法进入审阅面板，逐块接受/拒绝永不渲染。
- **复现**：顶栏 → 变更 标签页 → 面板恒为空态
- **证据**：[`screenshots/07a_diff_panel.png`](screenshots/07a_diff_panel.png)
- **来源**：前序工程师（实机驱动时记录）

### D09 · 🟠 严重 · [HtmlCard] HtmlCard 内容被 iframe 固定高度硬裁，height_px 与内容不匹配

- **现象**：render_html_card 指定 height_px=340，但卡片实际内容（标题+说明+三行表格）高于该值，iframe 不自适应也不出现纵向滚动条，表格只露出表头一行就被裁掉。卡片外框还出现一条细窄的内部滚动条，与外层滚动区叠加。
- **复现**：触发 render_html_card（height_px=340，内容约 420px）→ 观察卡片底部被裁
- **证据**：[`screenshots/07_desktop_diff_hunk_accept_reject.png`](screenshots/07_desktop_diff_hunk_accept_reject.png)
- **来源**：前序工程师（实机驱动时记录）

### D10 · 🟠 严重 · [PTY 终端] 多标签 PTY 终端在 UI 上不存在

- **现象**：App.tsx:202 存在 ptyIdsBySession 状态，但整个 Desktop 界面没有任何 PTY 标签栏 / 新建标签 / 切换 / 关闭控件；AX 遍历 390 个节点中无 nx-terminal-tab-* 或等价标识。任务书要求的「新开标签、输入、回显、切换/关闭」四步无法完成。
- **复现**：顶栏 → 终端 标签页 → 无标签栏，仅单个终端 + 状态/清空按钮
- **证据**：[`screenshots/08_desktop_multitab_pty_terminal.png`](screenshots/08_desktop_multitab_pty_terminal.png)
- **来源**：前序工程师（实机驱动时记录）

### D11 · 🟠 严重 · [HtmlCard] HtmlCard 顶部标题被硬裁一半，且 iframe 未做主题 token 桥接

- **现象**：HtmlCard 容器对标题行做了固定高度裁切，标题文字下半部分被裁掉；iframe 内 HTML 使用浅色前景色，在深色主题下深色文字几乎不可读，缺少主题 token 桥接。
- **复现**：深色主题下查看 HtmlCard；对比浅色主题
- **证据**：[`screenshots/01_desktop_dark_main.png`](screenshots/01_desktop_dark_main.png)<br>[`screenshots/02_desktop_light_main.png`](screenshots/02_desktop_light_main.png)
- **来源**：前序工程师（实机驱动时记录）

### D12 · 🟠 严重 · [HtmlCard] HtmlCard 同一事件被重复渲染三张卡片

- **现象**：同一次 render_html_card 语义事件在消息流中渲染出三张完全相同的 HtmlCard 卡片（ConversationCanvas.tsx:1636 用 key={`${card.title}-${index}`} 且 renderedHtmlCards 未按事件 id 去重），第三张还被消息流容器裁掉下半部分。
- **复现**：触发 render_html_card 后查看消息流
- **证据**：[`screenshots/evidence/dbg_scroll19.png`](screenshots/evidence/dbg_scroll19.png)<br>[`screenshots/07_desktop_diff_hunk_accept_reject.png`](screenshots/07_desktop_diff_hunk_accept_reject.png)
- **来源**：前序工程师（实机驱动时记录）

### D13 · 🟠 严重 · [会话切换] 切换会话后 HtmlCard 消失，语义事件未重放

- **现象**：从包含 HtmlCard 的会话切换到另一会话再切回，HtmlCard 不再渲染；说明历史语义事件在会话重挂载时未重放，用户会丢失已渲染的富文本报告。
- **复现**：在含 HtmlCard 的会话中 → 侧边栏点击另一会话 → 再切回
- **证据**：[`screenshots/03_desktop_sidebar_projects_sessions.png`](screenshots/03_desktop_sidebar_projects_sessions.png)
- **来源**：前序工程师（实机驱动时记录）

### D14 · 🟠 严重 · [扩展市场] 市场搜索为纯前端过滤，无远程搜索与安装 UI

- **现象**：搜索框只对已加载的 plugins/skills/mcpServers 做客户端过滤；searchPublicMarketplace / installMarketplacePackage / uninstallMarketplacePackage 在前端从未被任何组件调用，远程市场搜索与安装/卸载无 UI 入口。
- **复现**：侧边栏 → 扩展市场 → 搜索框仅过滤本地已加载列表，无安装/卸载按钮
- **证据**：[`screenshots/09_desktop_scheduler_and_marketplace.png`](screenshots/09_desktop_scheduler_and_marketplace.png)
- **来源**：前序工程师（实机驱动时记录）

### D15 · 🟠 严重 · [设置] 自定义工具图标无任何 UI

- **现象**：upsert_tool_icon / list_tool_icons 已在 Tauri 注册，listToolIcons 被会话区读取用于渲染工具图标，但 upsertToolIcon 从未被任何组件调用——没有图标选择器、没有上传、没有设置项。遍历设置全部标签页后 AX 树中图标相关控件为 0。
- **复现**：设置 → 外观 / 权限 / 历史 等全部标签页 → 无工具图标自定义入口
- **证据**：[`screenshots/10c_settings_history.png`](screenshots/10c_settings_history.png)
- **来源**：前序工程师（实机驱动时记录）

### D16 · 🟠 严重 · [L1 审批] L1 审批只在顶栏出现「待审批 (N)」小按钮，不会自动弹出模态框

- **现象**：ask 模式下真实 fs_write 触发 approval_pending 后，仅顶栏出现橙色「待审批 (1)」提示（录屏帧 #723）；用户必须自己发现并点击才会出现审批模态框（10h）。高危操作无强提示，容易被忽略，任务也会一直挂起。
- **复现**：composer 切到 Ask → 让 agent 写文件 → 观察窗口：无弹窗，仅顶栏小徽标
- **证据**：[`screenshots/10g_approval_alert_only.png`](screenshots/10g_approval_alert_only.png)
- **来源**：收尾工程师（看图/看帧发现）

### D17 · 🟠 严重 · [L1 审批] L1 审批模态框布局错位：贴窗口左缘、未居中，内部排版粗糙

- **现象**：实机像素：模态卡片左缘 x=0 贴住窗口边缘、垂直方向偏下，并非居中；顶部两枚「敏感操作人工确认 / 仅限本人桌面确认」徽标文字紧贴无间距，关闭 × 被挤到独立一行；「拒绝」与「仅批准本次」两个按钮零间距相贴；标题 'Approve file edit (fs_write)' 为英文，与中文界面混杂；正文「变更前（当前策略）变更前基线保持不变」缺少分隔与换行，反引号原样显示。
- **复现**：点击顶栏「待审批」→ 观察模态框位置与内部排版
- **证据**：[`screenshots/10h_approval_after_alert_click.png`](screenshots/10h_approval_after_alert_click.png)
- **来源**：收尾工程师（看图/看帧发现）

### D18 · 🟠 严重 · [侧边栏] 会话「...」菜单仅一项且投影在侧栏边界被硬裁

- **现象**：菜单只有「置顶」一个动作（无重命名/归档/删除）；弹层投影在侧栏右边界处被硬裁；加上无法用 Esc/点空白关闭，在浅色主题截图 02 中该弹层常驻遮挡会话列表。
- **复现**：侧边栏会话行「...」→ 观察弹层
- **证据**：[`screenshots/evidence/defect_sidebar_menu_escape.png`](screenshots/evidence/defect_sidebar_menu_escape.png)
- **来源**：收尾工程师（看图/看帧发现）

### D19 · 🟠 严重 · [CLI · L1 审批卡片] 审批卡片叠绘在旧时间线上，旧文字穿透残留，输入框被截断

- **现象**：13 号图 ⑤⑥⑦：审批卡片出现时，背景时间线的残留片段（「等待 L1 敏」「nexus-approval」「用 工 具 , 不 要」「The user wan」「args: {"co」）从卡片左右两侧穿透显示；输入框被截成「› 输入问题、@文」；说明 overlay 未清除下层单元格，卡片区外的行被粗暴截断。
- **复现**：Ask 模式提交需审批回合 → 观察审批卡片周围
- **证据**：[`screenshots/13_cli_tui_diff_and_approval.png`](screenshots/13_cli_tui_diff_and_approval.png)
- **来源**：收尾工程师（看图/看帧发现）

### D20 · 🟠 严重 · [CLI · Ctrl+O 披露] Ctrl+O 三档在捕获帧中正文无可见差异；底栏提示固定写「Ctrl+O 展开」

- **现象**：12 号图 Balanced / Verbose / Compact 三态正文完全一致（同样的 7 桶上下文预算 + 1..16 行回答），唯一差别是右上角临时标签 'Output disclosure: X'；未能在任一帧目击「折叠提示行」或「(+N lines)」截断提示；底栏提示始终写「Ctrl+O 展开」，与三态循环语义不符。
- **代码根因（已核实）**：`crates/nexus-cli/src/tui/render.rs:565-620` 虽已实现 `Compact / Balanced / Verbose` 三档分支，但 `render.rs:946` 仅从 `flushed_scrollback_count` 渲染活跃视口；一旦多行工具输出完成并刷入原生终端 scrollback，用户再按 `Ctrl+O` 无法原地折叠/展开已完成轮次的工具卡片。
- **复现**：同一回合内连按 Ctrl+O 三次并对比正文
- **证据**：[`screenshots/12_cli_tui_compact_balanced_verbose.png`](screenshots/12_cli_tui_compact_balanced_verbose.png)
- **来源**：收尾工程师（看图/看帧发现）

### D21 · 🟡 轻微 · [模型旋钮] service_tier 旋钮只有 priority 单一选项，形式上是下拉但不可切换

- **现象**：实测三个模型能力旋钮的选项集合：推理强度=[low, medium, high]（3 档，可切换 medium→high）；详细程度=[low, medium, high]（3 档，可切换 medium→high）；输出速度=[priority]（仅 1 项）。因此「输出速度」渲染为下拉控件但点开只有一个选项，用户无法做任何选择，属于无效控件。
- **复现**：composer → 输出速度 下拉 → 展开后仅有一项 priority
- **证据**：[`screenshots/05a_model_knobs.png`](screenshots/05a_model_knobs.png)
- **来源**：前序工程师（实机驱动时记录）

### D22 · 🟡 轻微 · [Prompt X-Ray] X-Ray 面板长行不换行，右侧文字被硬裁并出现横向滚动条

- **现象**：打开提示词 X-Ray 后，base_instructions / pinned_annotations / tools_catalog 三层内容均为不换行的长行，超出面板宽度的部分被直接裁切（例如 “override confli…”、“optimistic C…”、“PR d…”），面板底部出现一条横向滚动条才能看到完整内容。
- **复现**：composer → 提示词 X-Ray → 观察右侧边缘与底部滚动条
- **证据**：[`screenshots/06a_prompt_xray.png`](screenshots/06a_prompt_xray.png)
- **来源**：前序工程师（实机驱动时记录）

### D23 · 🟡 轻微 · [composer] composer 工具栏控件在空闲/运行/审批状态间重排，换行位置与顺序不稳定

- **现象**：对比 04（运行中）、09a（空闲）、10f（Ask 模式运行中）：「详细程度」时而在第二行行首，时而在同一行；「输出速度/详细程度」位置互换；控件无固定栅格，造成视觉跳动。
- **复现**：对比 04 / 09a / 10f 的 composer 工具栏
- **证据**：[`screenshots/10f_l1_approval_modal.png`](screenshots/10f_l1_approval_modal.png)
- **来源**：收尾工程师（看图/看帧发现）

### D24 · 🟡 轻微 · [HtmlCard] HtmlCard 白色粗边框在深色主题下刺眼，浅色主题下表头为纯黑块

- **现象**：深色主题（04/07a）卡片外框为接近纯白的 3px 边框，与整体低对比深色界面突兀；浅色主题（02）表头纯黑底，二者均说明 iframe 内未做主题 token 桥接（与已有 HtmlCard 缺陷相互印证）。
- **复现**：切换深/浅主题观察 HtmlCard
- **证据**：[`screenshots/02_desktop_light_main.png`](screenshots/02_desktop_light_main.png)
- **来源**：收尾工程师（看图/看帧发现）

### D25 · 🟡 轻微 · [设置] 设置页中英文混排：Touch ID 状态文案、Approve file edit 标题保持英文

- **现象**：权限与安全页「Touch ID hardware enrolled & ready (coreautha)」、审批模态框标题 'Approve file edit (fs_write)'、权限模式芯片 'Plan 只读 / Ask 询问' 等中英夹杂；L2 开关处于「开」态但旋钮为灰色，开/关状态靠颜色区分，对比度偏弱。
- **复现**：设置 → 权限与安全
- **证据**：[`screenshots/10b_settings_permissions.png`](screenshots/10b_settings_permissions.png)
- **来源**：收尾工程师（看图/看帧发现）

### D26 · 🟡 轻微 · [Inspector] 右侧 Inspector 顶部标签条与顶栏工具按钮完全重复

- **现象**：07a：顶栏已有「制品/预览/变更/终端/操控/追踪」，打开右侧面板后其顶部又重复一整排同名标签，占用空间且易混淆当前聚焦的是哪一排。
- **复现**：点击顶栏「变更」→ 观察右侧面板
- **证据**：[`screenshots/07a_diff_panel.png`](screenshots/07a_diff_panel.png)
- **来源**：收尾工程师（看图/看帧发现）

### D27 · 🟡 轻微 · [CLI · L1 审批卡片] 审批键位提示以暗灰低对比度文字绘制在分隔线上，几乎不可读

- **现象**：[a/y] 批准 · [s] 本会话批准 · [d/n/Esc] 拒绝 · [j/k] 滚动 以深灰色叠印在顶部分隔线上，目测对比度明显偏低（疑似低于 WCAG 4.5:1，未做像素测量）；同样内容在状态栏第二行才有清晰版本。
- **复现**：触发审批卡片 → 观察分隔线上的键位提示
- **证据**：[`screenshots/13_cli_tui_diff_and_approval.png`](screenshots/13_cli_tui_diff_and_approval.png)
- **来源**：收尾工程师（看图/看帧发现）

### D28 · 🟡 轻微 · [CLI · 欢迎页] 欢迎页内容集中在顶部，中部约 25 行大面积空白

- **现象**：11 号图 ①：欢迎文案占 8 行，其后到输入框之间是整片空白；对 120×34 终端属于空间浪费，首屏缺少「最近会话 / 快速开始」等可操作入口。
- **复现**：attach 新会话 → 观察首屏
- **证据**：[`screenshots/11_cli_tui_welcome_and_slash_menu.png`](screenshots/11_cli_tui_welcome_and_slash_menu.png)
- **来源**：收尾工程师（看图/看帧发现）

### D29 · 🟡 轻微 · [CLI · 渲染(待确认)] 汉字之间出现整格空隙（疑似捕获渲染器的宽字符处理，未必是 Nexus 缺陷）

- **现象**：全部 CLI 截图中每个汉字后均多出一格空白（如「欢 迎 使 用」），而半角字符正常；PTY→PNG 渲染链路（pyte + PIL）对 East-Asian Wide 字符的处理很可能是成因。cli_capture_*.json 的 pyte 文本转储里同样带空格（宽字符占位符），故无法 100% 排除 TUI 自身行为；标记为待确认。
- **复现**：对比真实终端（iTerm/Terminal）下同一界面
- **证据**：[`screenshots/11_cli_tui_welcome_and_slash_menu.png`](screenshots/11_cli_tui_welcome_and_slash_menu.png)
- **来源**：收尾工程师（看图/看帧发现）

### D30 · 🟡 轻微 · [CLI · 耗时(待确认)] 第二个需审批回合从提交到出现可操作审批卡片约 307 秒

- **现象**：section3 标记：46.7s「提交第二个需审批回合」→ 353.6s「按 d 拒绝」，期间 PTY 画面几乎静止（约 1348 帧被去重）。无法区分是模型响应慢还是审批卡片出现延迟，需查 nexusd 日志。
- **复现**：Ask 模式连续提交第二个需审批回合并计时
- **证据**：[`videos/nexus_v41_cli_tui_walkthrough.mp4`](videos/nexus_v41_cli_tui_walkthrough.mp4)
- **来源**：收尾工程师（看图/看帧发现）

### D31 · 🟡 轻微 · [扩展市场] 长描述行「已启用」徽章被压成三行竖排，且顶部空态文案与下方列表矛盾

- **现象**：打开扩展市场搜索「skill」后，描述超过两行的条目（`a11y-debugging`、`animation-vocabulary`、`apple-design`）右侧绿色「已启用」徽章缺少 `white-space: nowrap` / `flex-shrink: 0`，被挤压为「已\n启\n用」三行竖排；同时顶部「可执行技能目录 (SKILL.md)」显示「暂无已发现的本地技能。」，但紧邻下方的「Skills 与插件目录」却列出了数十个已发现的 `claude-skill`，信息架构存在语义冲突。
- **复现**：侧边栏 → 扩展市场 → 输入 `skill` 过滤并查看长描述技能行
- **证据**：[`screenshots/09_desktop_scheduler_and_marketplace.png`](screenshots/09_desktop_scheduler_and_marketplace.png)
- **来源**：终审工程师（逐图复核发现）

### D32 · 🟡 轻微 · [输出披露 / 流式] 「输出披露」按钮不显示当前档位；流式中偶现重复「正在深度推理.../生成中...」占位块

- **现象**：composer 底部「输出披露」按钮文案恒定不指示当前处于精简/标准/全量哪一档，且焦点在输入框内时 `Ctrl+O` 不生效；此外 `04b_stream_pin.png` 中单轮流式响应下方出现两组连续的「正在深度推理.../生成中...」占位区块。
- **复现**：切换输出披露档位观察按钮标签；发送多步工具轮次并在流式阶段观察占位块
- **证据**：[`screenshots/05_desktop_model_knobs_and_disclosure.png`](screenshots/05_desktop_model_knobs_and_disclosure.png)<br>[`screenshots/04b_stream_pin.png`](screenshots/04b_stream_pin.png)
- **来源**：终审工程师（逐图复核发现）

### D33 · 🟡 轻微 · [CLI · 视口与国际化] 内联头栏下移、Ctrl+D 分栏裁切预算条与分隔线、中文界面下 Ctrl+O Toast 为英文硬编码

- **现象**：① 因内联视口刷入 scrollback，旧消息残留在 `NEXUS` 顶栏之上，顶栏视觉下移至屏幕中段（12/13 号图）；② `Ctrl+D` 展开右侧 Diff 抽屉时，左栏 7 桶预算条尾部被截断，底部输入框上分隔线仅画至半宽（`logs/cli_13c_diff_drawer_light.png`）；③ 中文界面下按 `Ctrl+O` 弹出的 Toast 为英文硬编码 `Output disclosure: Verbose/Compact/Balanced`（`crates/nexus-cli/src/tui/input.rs:117`），审批通过提示为英文 `Approved on CliTui#...`。
- **复现**：CLI TUI 中文模式下执行编辑后按 `Ctrl+D` 与 `Ctrl+O`
- **证据**：[`screenshots/12_cli_tui_compact_balanced_verbose.png`](screenshots/12_cli_tui_compact_balanced_verbose.png)<br>[`screenshots/13_cli_tui_diff_and_approval.png`](screenshots/13_cli_tui_diff_and_approval.png)<br>[`logs/cli_13c_diff_drawer_light.png`](logs/cli_13c_diff_drawer_light.png)
- **来源**：终审工程师（逐图与源码核实发现）

## 4. 视频与 GIF（`videos/`）

| 文件 | 时长 | 分辨率 | 帧数 / 帧率 | 编码 | 大小 | 来源说明 |
|---|---|---|---|---|---|---|
| [`videos/nexus_v41_desktop_walkthrough.mp4`](videos/nexus_v41_desktop_walkthrough.mp4) | 132.08 秒 | 1800×1232 | 1585 / 12/1 | h264 (yuv420p) | 6.83 MB | 合成：18 张真实静态实机截图(01–08) + 36 帧去重后的真实窗口连续抓帧(nx_record.py, 约 0.55s/帧, 15:47–15:55)，交叉淡入 + 中文章节条；条上每帧标注来源 |
| [`videos/desktop_interactions.gif`](videos/desktop_interactions.gif) | 27.88 秒 | 960×676 | 223 / 8/1 | gif (bgra) | 3.84 MB | 合成：深浅主题/披露/X-Ray/Diff/终端为真实静态截图，调度台与权限/L1 审批为真实抓帧序列 |
| [`videos/nexus_v41_cli_tui_walkthrough.mp4`](videos/nexus_v41_cli_tui_walkthrough.mp4) | 47.0 秒 | 2196×1368 | 560 / 12/1 | h264 (yuv420p) | 2.77 MB | 真实 PTY 渲染帧序列(cli_frames s1/s2/s3)，静态段去重(≤1s)，章节时间按 mark 线性映射 |
| [`videos/cli_ctrl_o_disclosure.gif`](videos/cli_ctrl_o_disclosure.gif) | 6.01 秒 | 1100×1112 | 48 / 8/1 | gif (bgra) | 0.10 MB | 4 张真实 PTY 渲染截图(Balanced→Verbose→Compact→Balanced)循环 |

**诚实声明（Desktop 视频来源）**：`screencapture -v` 实测 21 分钟 0 字节，系统级连续录屏不可用，因此不存在原始 `.mov`。
`nexus_v41_desktop_walkthrough.mp4` 由两类**真实**素材合成：（A）模块 01–08 的 18 张实机原生窗口截图（静态关键帧，每张 2.5–3.5 秒）；（B）`nx_record.py` 约 0.55 秒/帧抓取的真实窗口帧序列（15:47–15:55，去重后 36 个真实状态变化帧，涵盖终端 / 扩展市场 / HtmlCard / 调度台 / 设置 / 权限菜单 / L1 审批）。
镜头之间使用交叉淡入，每一帧顶栏标注来源（「实机截图（静态关键帧）」或「实机窗口连续抓帧序列」）与实录时间码。**两类素材之间的时序并非连续一镜到底，播放速度不代表真实操作速度。**
`nexus_v41_cli_tui_walkthrough.mp4` 为真实 PTY 渲染帧序列（约 4.2 帧/秒的真实捕获），静态段落去重至 ≤1 秒（section3 中约 5 分钟的等待被压缩），章节标题按真实 mark 时间线性映射到帧序号（录制器未保存逐帧时间戳，故章节切换点有秒级近似误差）。

> 收尾时曾尝试对存活的 Desktop 再录一段主题/披露/Ctrl+O 的实时操作：第一次运行因上一轮遗留的 L1 审批模态框遮挡而画面无变化；第二次运行（先点「拒绝」再依次操作）结束后，`nexus-desktop` 与其隔离 `nexusd` 均已不在运行，原因未查明（不能排除与该次点击驱动有关，也可能是环境回收），该次录得 0 帧，因此未产出该段素材，也没有用任何替代内容冒充；该临时脚本已删除。

## 5. 验收证据缺口（诚实披露）

- 10a_settings_appearance.png 与 10b_settings_permissions.png 仅 2 像素之差，二者均为「权限与安全」页：「外观与字体」「模型与韧性」两个设置标签页没有任何截图证据。
- 10f_l1_approval_modal.png 与 10_desktop_settings_icons_l1_approval.png 逐像素相同（0 差异），且画面中并没有审批模态框；真正的模态框只出现在 10h。因此原清单里「L1 审批弹窗 pass」的证据已更正为 10h，状态改为 partial。
- 09a/09b/09c 与 evidence/dbg_sched_click.png 逐像素相同：调度台抽屉渲染在视口之外，新增/立即运行/删除只能靠 evidence/s1_after_add、s3_after_run、s4_after_delete 的文本变化佐证。
- 05_desktop_model_knobs_and_disclosure = 05b_disclosure_2_全量 = 05b_disclosure_1_标准（同字节），07_desktop_diff_hunk_accept_reject = 07a_diff_panel：汇总图与分图重复。
- 无任何连续 .mov/.mp4 原始录屏：screencapture -v 实测 0 字节。Desktop 视频为「真实静态截图 + 真实窗口抓帧序列」合成。

另外：CLI 的 Ctrl+O 帧中未能目击「折叠提示行 / (+N lines)」，该项只能判为「按键与标签循环已证实、正文差异未证实」。

## 6. 素材完整性校验

- 共校验 `screenshots/` 下 **50** 张 PNG，全部通过 `verify()+load()`：**True**。
- 核心编号截图 01–13：13 张全部存在、非空，缺失：无。
- `_dbg_*` / `_probe_*` 等临时调试图已移入 `logs/debug_captures/`；被清单引用为缺陷证据的 10 张图移入 `screenshots/evidence/`（并同步更新清单路径）。
- CLI 12、13 号截图由 `scripts/cli_compose.py` 重新生成（2196 px 宽，无裁切）；11 号图中状态栏标注已与真实帧一致由 `[Ask]` 更正为 `[Plan]`。
- 去重后的真实 Desktop 抓帧（1400×880 缩放版 + manifest）归档在 `logs/desktop_rec_frames/`。

## 7. 本次收尾产出与脚本

- 脚本：`scripts/cli_compose.py`（12/13 号图）、`scripts/cli_build_videos.py`（CLI MP4/GIF，已修正章节时间漂移并加入静态帧去重）、`scripts/desktop_build_videos.py`（Desktop MP4/GIF）、`scripts/finalize_audit.py`（校验 + 清单合并）、`scripts/gen_report.py`（本报告）。
- 清单：[`ui_ux_checklist.json`](ui_ux_checklist.json)（已合并 `screenshot_audit` / `cli_controls` / `videos` / `final_summary`，并同步更正了 L1 审批弹窗状态、D20 Rust 根因及 D31–D33 复核缺陷）。

## 8. 实机 UI/UX 亮点汇总

在客观暴露 33 项缺陷的同时，以下已走通的真实能力表现扎实：

1. **轻量原生运行底座**：Release `nexus-desktop` 启动 RSS 约 **105 MB**，`nexusd` 仅 **16.8 MB**，`nexus-pty-shim` 仅 **4.4 MB**；通过 `live_uds` 与 `nexusd` 实连流畅无卡顿。
2. **深浅双主题主框架质感**：Desktop 主界面深色（`01`）与浅色（`02`）主题对比度清晰，侧边栏、顶栏、悬浮输入框层次分明；CLI TUI 深/浅主题（`11`、`logs/cli_11a_welcome_light.png`）无乱码、无中文截断。
3. **流式多步工具链 + `/btw` 零账本污染 + 队列抽屉**：实测 13–15 步工具调用逐条带毫秒级耗时回显，`/btw` 右侧抽屉明确标注「`0 账本写入`」且正常返回独立答案，运行中 `Queue` 排队抽屉支持「编辑 / 转为纠偏 / 移除」（`04`）。
4. **Compact 折叠胶囊实效**：Desktop 切至「精简」档位时，11 步只读文件调用干净折叠为单张「`11 个文件读取`」胶囊（`05b_disclosure_0_精简.png`）。
5. **安全治理与配置回滚 UI 完整**：设置页「权限与安全」（Touch ID 硬件状态、细粒度规则表、L2 不可变安全基线锁）及「配置历史与回滚」（#17–#24 版本链一键回滚）视觉完成度高（`10b`、`10c`）。
6. **CLI TUI 补全、词级 Diff 与 7 桶预算条**：`/` 斜杠菜单、`@file` 实时模糊检索、`Ctrl+D` 右侧词级高亮 Diff（`2-/3-` 与 `2+/3+` 行内变更词加粗高亮 + `/rollback` 提示）及 7 桶上下文预算条均在真实 PTY 中清晰渲染（`11`、`13`、`logs/cli_13c_diff_drawer_light.png`）。

## 9. 修复优先级建议

- **P0（阻断级，发版前必修）**：
  1. 修复 Desktop 共享终端零回显及输入区 10px 高度问题（D01），排查 `spawn_session_pty` / 前端终端渲染链路与点击「状态」失焦异常；
  2. 为 `workbench.css` 补全 `nx-scheduled-tasks-drawer` / `nx-scheduled-task-row` / `nx-prompt-xray-drawer` / `nx-html-card` 整族组件样式与弹层定位（D02、D03），确保调度台默认在视口内可见。
- **P1（核心交互与功能完整度）**：
  1. 接入 `staged_diff_batch` 事件填充 `App.tsx:201` 的 `stagedDiffs`，打通 Diff 面板逐块 Accept/Reject（D08）；
  2. 修复 Desktop L1 审批在 `approval_pending` 时自动弹出居中模态框并修复内部排版间距（D16、D17）；
  3. 修复 HtmlCard 重复渲染去重、iframe 自适应高度与深浅主题 Token 桥接、会话切换重放（D07、D09、D11、D12、D13）；
  4. 补齐 Desktop PTY 多标签栏（D10）、区分「标准 / 全量」两档渲染差异（D06）、修复运行中「停止 / 纠偏 / 排队」按钮竖排挤压与侧栏「...」菜单 Esc/点空白关闭（D04、D05）；
  5. 修复 CLI TUI L1 审批浮层清屏遮罩与边框（D19、D27），以及 `Ctrl+O` 无法重绘已刷入 scrollback 的工具卡片问题（D20）。
- **P2（打磨与体验一致性）**：
  1. 修复扩展市场长描述行「已启用」徽章竖排挤压与空态矛盾文案（D31），按规划接通远程市场搜索/安装与自定义工具图标设置 UI（D14、D15）；
  2. 统一中英文国际化文案（CLI `input.rs:117` `Output disclosure` Toast、审批弹窗标题与 Touch ID 状态，D25、D33），修复 `service_tier` 单选项无效下拉与 Prompt X-Ray 换行（D21、D22）、CLI 分栏 Diff 裁剪与内联头栏漂移（D33）。

## 10. 进程与环境清理确认

- 终审复核 `ps aux`：**0 个残留** `/tmp/nx_ui_b1` 相关进程（`nexusd`、`nexus-desktop`、`nexus-pty-shim`、`nx_record.py`、测试浏览器/Playwright 均已全部退出，未触碰其他并行测试进程）。
- `crates/` 与 `apps/` 下业务源码 **0 修改**，全部产出物均隔离存放于 `benchmarks/v41_ui_ux/`。
