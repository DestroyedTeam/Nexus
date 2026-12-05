# Nexus V4.1 UI/UX 实机复测报告

- 日期：2026-12-05（Asia/Singapore）
- 本次目标：修复 custom-protocol 后的独立 Release `nexus-desktop`，独立 UDS runtime；真实 macOS AX/Quartz 输入；真实 CLI PTY。
- 结果：**部分通过，整体验收仍受阻。** 独立 Release 前端正常呈现，Liquid Glass/Neural Console 可观察切换；市场安装 UI、多标签、侧栏菜单 Esc 关闭等有实机证据。PTY 的指定 echo 未回显；CLI 显示 NexusVault 没有已封存模型 API key，因此不能声称真实 CLI 工具输出、Diff、L1 审批卡或三档正文差异已通过。
- 复拍目录：`benchmarks/v41_ui_ux/after/`。Before 原图仍保留在 `benchmarks/v41_ui_ux/screenshots/`。本轮未修改源代码或冻结测试。
- 重要：`videos/` 中 MP4/GIF 是由本次真实截帧拼成的帧式 walkthrough；不是连续录屏。ffprobe 对视频/动图输出已执行。

## 指定 Desktop After 截图

- `after_01_liquid_glass_dark.png`：独立 Release 深色主界面。
- `after_02_liquid_glass_light.png`：独立 Release 浅色主界面。
- `after_03_neural_console_dark.png`：设置切换后的 Neural Console。
- `after_04_composer_popover.png`：Composer 参数区域实机 AX 捕获；画面未能清楚呈现完整 Popover，故不作为 Popover 完整通过证据。
- `after_05_settings_uios_and_icons.png`：UIOS 与工具图标设置。
- `after_06_terminal_live_echo_multitab.png`：共享终端两个标签；指定 echo 未回显。
- `after_07_drawers_scheduler_xray_htmlcard.png`：本文件为 X-Ray 阶段捕获；未包含真实 HtmlCard，调度台证据另在既有 scheduler capture。
- `after_08_l1_approval_centered.png`：L1 阶段截图；未出现审批模态框。
- `after_09_marketplace_remote.png`：公开市场远程结果及安装按钮。
- `after_10_sidebar_menu_esc.png`：会话菜单展开；随后 Esc 后 AX 菜单节点消失。

## CLI、拼图与视频

- `screenshots/after_11_cli_ctrl_o_three_tiers.png`：Compact/Balanced/Verbose 三档真实 PTY 截帧拼板；没有正文差异可供判断。
- `screenshots/after_12_cli_approval_and_diff_split.png`：Diff 阶段及 Ask 阶段实机帧；审批卡未出现，`diff_seen=false`。
- `videos/before_after_comparison.png`：四组 Before/After 对照。部分 After 帧保留了验收阻断状态，不代表这些项通过。
- `videos/nexus_v41_after_desktop_walkthrough.mp4` / `videos/after_desktop_interactions.gif` 与 `videos/nexus_v41_after_cli_walkthrough.mp4` / `videos/after_cli_ctrl_o.gif`：真实帧式合成；ffprobe 已读取编码、尺寸、帧数、时长。

## 33 项缺陷逐项状态

| 缺陷 | 项目 | 状态 | 实测依据 |
|---|---|---|---|
| D01 | 共享终端命令与状态无回显 | **未通过** | 两个 PTY 标签可见；请求的 echo 回显未出现，截图 after_06。 |
| D02 | 调度台面板缺少样式且落在视口外 | **未复测** | 本次有调度台抓帧，但未完成面板边界/滚动的独立测量。 |
| D03 | 调度台、X-Ray、HtmlCard 组件样式缺失 | **部分复测** | 调度台与 X-Ray 可见；本轮没有真实 HtmlCard 事件画面。 |
| D04 | 会话菜单不能由 Esc 或空白点击关闭 | **已实证修复** | 真实打开会话菜单后按 Esc，AX 菜单节点消失；after_10。 |
| D05 | 运行中停止、纠偏、排队按钮挤成竖排 | **已实证修复** | 主界面抓帧显示停止、纠偏、排队控制横向排列。 |
| D06 | 标准与全量输出披露没有可见差异 | **受阻未确认** | CLI 确实操作 Ctrl+O 并保存各档截图；因模型凭据缺失，没有可比较的正文输出。 |
| D07 | HtmlCard 没有 UI 触发入口 | **未复测** | 本轮未获得可产生 HtmlCard 的真实工具调用。 |
| D08 | Diff 分块 Accept/Reject 不可达 | **受阻未确认** | CLI 捕获记录 diff_seen=false；桌面 2PC 面板为空，没有真实 Diff 块可操作。 |
| D09 | HtmlCard 内容被固定高度裁切 | **未复测** | 本轮没有 HtmlCard 内容。 |
| D10 | PTY 终端没有多标签 UI | **已实证修复** | 共享终端中观察到“终端 1”“终端 2”及新建入口；命令执行另见 D01。 |
| D11 | HtmlCard 标题裁切、缺少主题桥接 | **未复测** | 本轮没有 HtmlCard。 |
| D12 | 同一 HtmlCard 事件重复渲染 | **未复测** | 本轮没有 HtmlCard 事件。 |
| D13 | 切换会话后 HtmlCard 消失 | **未复测** | 本轮没有 HtmlCard 事件与会话切换组合。 |
| D14 | 扩展市场缺少远程搜索和安装 UI | **已实证修复** | 真实市场界面显示“公开市场·11个结果”及多行安装按钮；after_09。 |
| D15 | 设置中缺少自定义工具图标 UI | **已实证修复** | 设置抓帧显示 UIOS 配置与自定义工具图标管理区域；after_05。 |
| D16 | Ask 模式的 L1 审批不自动弹窗 | **受阻未确认** | Ask 模式已设置，但无模型凭据，真实工具调用未运行，无法验证审批触发。 |
| D17 | L1 审批模态框偏位、中文与排版问题 | **受阻未确认** | 未观察到真实审批模态框；after_08 不含审批弹窗。 |
| D18 | 会话菜单选项不足且投影被裁切 | **部分复测** | 菜单真实展开且 Esc 可关闭；本次没有逐项核对所有菜单操作和投影边缘。 |
| D19 | CLI 审批卡片背景文字穿透且输入框裁切 | **受阻未确认** | CLI 未进入审批卡片状态；现有审批截图显示的是无凭据诊断输出。 |
| D20 | CLI Ctrl+O 三档正文无明显差异 | **受阻未确认** | 实机三档按键捕获已完成，但无模型正文，不能验证正文折叠差异。 |
| D21 | 输出速度旋钮只有一个选项 | **部分复测** | Popover AX 树中存在输出速度选择控件；本轮未完成可用选项逐档切换确认。 |
| D22 | Prompt X-Ray 长行不换行 | **未复测** | X-Ray 面板抓帧未含长行提示词。 |
| D23 | Composer 控件在不同状态间不稳定重排 | **未复测** | 没有按状态序列完成几何尺寸对照。 |
| D24 | HtmlCard 与主题对比度不协调 | **未复测** | 本轮没有 HtmlCard。 |
| D25 | 设置和审批文案中英文混排 | **部分复测** | 设置画面中文可见；没有真实审批对话框可核对审批文案。 |
| D26 | Inspector 标签与顶栏工具重复 | **未复测** | 本轮未完成 Inspector 与顶栏控件去重对照。 |
| D27 | CLI 审批快捷键提示对比度低 | **受阻未确认** | 没有真实 CLI 审批卡片。 |
| D28 | CLI 欢迎页上方内容集中且留白过大 | **未复测** | 留存欢迎页抓帧，但本轮没有针对版式/留白做验收测量。 |
| D29 | CLI 中文宽字符间距异常（待确认） | **未复测** | 无可确认的本轮修复证据。 |
| D30 | CLI 第二个审批回合等待时间过长（待确认） | **受阻未确认** | 没有模型凭据，第二个真实审批回合未能运行。 |
| D31 | 市场长描述下启用徽章折行 | **已实证修复** | 远程市场结果行中状态与安装按钮保持单行布局；after_09。 |
| D32 | 输出披露按钮不显示档位、流式占位重复 | **部分复测** | Composer 控件显示“输出披露：标准”；流式占位重复未复测。 |
| D33 | CLI 视口、Ctrl+D 分栏及 Ctrl+O 中文 Toast | **受阻未确认** | 本次 CLI JSON 记录 diff_seen=false；未获取可验证 Diff 分栏/Toast 的实际结果。 |

## 图片与进程核验

- `verification.json` 记录了本目录内 **597 张 PNG** 的 SHA-256、尺寸及完整加载结果；`PIL.Image.verify()` + `load()` 均成功，且 `LOAD_TRUNCATED_IMAGES=False`。这确认文件可解码；灰度极值相同的纯色 PNG 为 0 张，缩略图为空为 0 张。文件可解码不等价于逐张确认无 UI 裁切；裁切判断以实机画面复核为准。
- 视频：`ffprobe` 均成功解析；桌面/CLI walkthrough 由真实实机截图按顺序生成，并非连续屏幕录像。
- 阻断：pty-shim 实际输入未见 echo 回显；PTY textarea 的 AX frame 报告为屏幕外 2×2；CLI 真实运行输出提示当前 NexusVault 未封存可用模型 API key，CLI 工具调用、Diff、审批卡及第二审批回合因此未产生。
- 清理：已对本轮 PID 文件逐个执行存活检查，结果 `{"desktop.pid": "stopped", "nexusd.pid": "stopped", "pty-shim.pid": "stopped"}`；进程均已停止。名称过滤检查未发现目标进程（匹配到的仅为检查命令自身）。
