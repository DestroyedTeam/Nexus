# Nexus Phase 1.5 (R1–R4) + Phase 2 (`v0.2.0-M2`, commit `847f49f`) 独立 2880×1800 Retina 实机视觉复拍验收报告

- **验收日期**：2026-12-06
- **目标提交**：`847f49fa403d1bb457202d1b664dba9aef7eefca`
- **被测 Release 二进制**（`custom-protocol` 内嵌前端）：
  - `apps/desktop/src-tauri/target/release/nexus-desktop`
  - `target/release/nexusd`
  - `target/release/nexus-pty-shim`
- **运行环境与隔离性**：独立临时数据目录与独立 UDS Socket（`transportMode: "live_uds"`，`consoleErrorCount: 0`）；注册真实仓库 `/Users/vincentadamnemessis/.t3/projects/nexus` 及隔离辅助仓库 `sandbox-lab`；在隔离 `$HOME/.agents/skills/demo-skill/` 放置真实 `icon.svg` 与 `SKILL.md`；零修改任何源码或冻结测试文件。
- **复拍脚本与清单**：
  - 驱动脚本：[verify_m2_capture.py](file:///Users/vincentadamnemessis/.t3/projects/nexus/benchmarks/v020_m2_verify/verify_m2_capture.py)
  - 结构化清单：[verify_manifest.json](file:///Users/vincentadamnemessis/.t3/projects/nexus/benchmarks/v020_m2_verify/verify_manifest.json)
  - 动效辅证视频：[v020_m2_motion.mp4](file:///Users/vincentadamnemessis/.t3/projects/nexus/benchmarks/v020_m2_verify/v020_m2_motion.mp4)（`h264`，`1600×1086`，`12 fps`，`322 帧`，`26.83s`，`1,860,466 bytes`，`ffprobe` 校验通过）

---

## 一、核心验收结论总览

| 编号 | 验收项 | 实拍文件（2880×1800 RGBA，PIL 校验通过） | 核销结论 | 目视核验摘要 |
|---|---|---|---|---|
| **01** | **R1**：macOS `sips` 真实 App PNG + Skill `icon.svg` + MCP 图标 | [01_r1_real_macos_app_and_skill_icons.png](file:///Users/vincentadamnemessis/.t3/projects/nexus/benchmarks/v020_m2_verify/screenshots/01_r1_real_macos_app_and_skill_icons.png) | **通过** | 展开 4 步工具链真实渲染：Safari 真实指南针 PNG（`uri_len=7258`）、Finder 真实笑脸 PNG（`uri_len=6142`）、`skill:demo-skill` 真实渐变闪电 `icon.svg`（`uri_len=650`）、`mcp_codegraph_explore` MCP 插件图标与 `App.tsx:10` 路径芯片。 |
| **02** | **R2 + R4(F3)**：欢迎页统一玻璃控制中心 + `<GlassSelect>` Portal 下拉 | [02_r2_glass_select_and_f3_welcome_popover.png](file:///Users/vincentadamnemessis/.t3/projects/nexus/benchmarks/v020_m2_verify/screenshots/02_r2_glass_select_and_f3_welcome_popover.png) | **通过** | 欢迎页点击模型胶囊展开统一控制中心，**无背景白字透底（F3 闭环）**；点开模型 `<GlassSelect>` 呈高对比度箭头与深色磨砂 Portal 选项列表，零原生 `<select>`。 |
| **03** | **M1-W1 + M1-W3 + R3-2**：窄栏双行头 `FilePreviewPane` + `SessionDetailCard` 费用与 Worktree | [03_r2_file_preview_narrow_and_detail_cost.png](file:///Users/vincentadamnemessis/.t3/projects/nexus/benchmarks/v020_m2_verify/screenshots/03_r2_file_preview_narrow_and_detail_cost.png) | **通过（附轻微观察）** | 右侧 438px 窄栏双行头完整显示 `App.tsx` 与 `# L10` 不截断，第二行软换行/复制/刷新/关闭按钮清晰且第 10 行高亮；`SessionDetailCard` 清晰展示真实预估费用 **`$0.0040`**（`2,480 / 520`）与 Worktree 路径 `/Users/vincentadamnemessis/.t3/projects/nexus`。详见下方轻微观察 #4。 |
| **04a** | **R3-1**：侧栏右键未选中会话 Portal 菜单 | [04_r3_right_click_copy_session_id_and_f1_topbar.png](file:///Users/vincentadamnemessis/.t3/projects/nexus/benchmarks/v020_m2_verify/screenshots/04_r3_right_click_copy_session_id_and_f1_topbar.png) | **通过** | 在侧栏右键未选中会话，Portal 菜单跨栏悬浮零裁切，**「复制会话 ID」** 与 **「复制 CLI 接力命令」** 并列清晰可见。 |
| **04b** | **R4(F1)**：Inspector 展开态顶栏 `⋯` 玻璃收纳菜单层级 | [04b_f1_topbar_over_inspector.png](file:///Users/vincentadamnemessis/.t3/projects/nexus/benchmarks/v020_m2_verify/screenshots/04b_f1_topbar_over_inspector.png) | **通过** | 右侧 `FilePreviewPane` 展开态下，顶栏 `⋯` 玻璃收纳菜单（`/btw 边路`、`调度台`、`SubAgents 递归树` 等）完整悬浮于 Inspector 之上，零遮挡、零裁切。 |
| **05** | **R4**：真实 `HtmlCardRendered` 语义事件卡片 | [05_r4_real_html_card.png](file:///Users/vincentadamnemessis/.t3/projects/nexus/benchmarks/v020_m2_verify/screenshots/05_r4_real_html_card.png) | **通过** | 经真实 `render_html_card` RPC 推送并落流渲染，深色主题桥接自然融合，无刺眼白边、无高度裁切，4 格 KPI 与进度条清晰锐利。 |
| **06** | **M2**：SubAgent L1 → L2 → L3 递归树与级联中止 | [06_m2_subagent_recursive_tree.png](file:///Users/vincentadamnemessis/.t3/projects/nexus/benchmarks/v020_m2_verify/screenshots/06_m2_subagent_recursive_tree.png) | **通过（附轻微观察）** | 经真实 `dispatch_sub_agent` + `dispatch_child_sub_agent` 派发 4 节点（3 运行中 + 1 已完成），右侧检查器清晰呈现 L1 → L2 → L3 树形缩进连线、顶部治理配额条（`并发 3/6 · 累计 4/24 · 最大递归深度 3`）以及 **`级联中止子树 (4)` / `(2)`** 危险操作按钮；侧栏同步显示 `3 子代理` 活态子行。详见轻微观察 #2、#3。 |
| **07** | **M2**：侧栏一级独立定时调度台 `ScheduledTasksView` | [07_m2_scheduled_tasks_top_level.png](file:///Users/vincentadamnemessis/.t3/projects/nexus/benchmarks/v020_m2_verify/screenshots/07_m2_scheduled_tasks_top_level.png) | **通过（附轻微观察）** | 全液态玻璃独立视图清晰呈现跨项目筛选芯片（`全部项目 3` / `nexus 3` / `sandbox-lab 0`）、会话过滤 `<GlassSelect>`、严格 3 种触发模式（`Cron` / `间隔` / `单次`，**零 `FileEvent`**）、3 张真实任务卡片与启停开关，以及同屏展开的新建任务表单。详见轻微观察 #1。 |
| **08** | **M2**：Project 三来源向导 `ProjectWizardModal` | [08_m2_project_wizard_3_sources.png](file:///Users/vincentadamnemessis/.t3/projects/nexus/benchmarks/v020_m2_verify/screenshots/08_m2_project_wizard_3_sources.png) | **通过（附轻微观察）** | 点击侧栏「+ 新建项目」清晰展示 3 选 1 来源卡片（`Git Clone` / `本地目录` / `全新初始化`）、仓库地址与路径输入、默认分支（`main`）、初始化脚本及默认 Worktree 隔离开关。详见轻微观察 #1。 |

---

## 二、后端接口与媒体完整性实测证据

1. **R1 后端真实 `resolve_tool_icon` RPC 核验**：
   - `computer_act` (`app_name: "Safari"`) → `source: "rwi_dynamic_app"`, `data:image/png;base64,...`（`7,258` chars，实机调用 `/usr/bin/sips` 解析 `/Applications/Safari.app/Contents/Resources/AppIconUpdated.icns`）。
   - `computer_observe` (`app_name: "Finder"`) → `source: "rwi_dynamic_app"`, `data:image/png;base64,...`（`6,142` chars，实机调用 `/usr/bin/sips` 解析 `/System/Library/CoreServices/Finder.app/Contents/Resources/Finder.icns`）。
   - `skill:demo-skill` → `source: "skill_metadata"`, `data:image/svg+xml;base64,...`（`650` chars，实机读取 `.agents/skills/demo-skill/icon.svg`）。
   - `mcp_codegraph_explore` → `source: "mcp_service"`, `target_label: "codegraph"`, `semantic_icon: "plug"`。
2. **PNG 完整性校验**：全部 9 张截图均以 `.tmp.png -> os.replace` 原子落盘，并逐张通过 `PIL.Image.verify()` 与 `im.load()`（`LOAD_TRUNCATED_IMAGES = False`），分辨率统一为 `2880×1800 RGBA`。
3. **MP4 完整性校验**：`v020_m2_motion.mp4` 经 `/opt/homebrew/bin/ffprobe` 校验通过（`h264`, `1600×1086`, `12/1 fps`, `322 frames`, `26.833333s`, `1.86 MB`）。

---

## 三、如实记录的轻微打磨观察（非阻塞项）

目视逐帧核查全部 9 张 2880×1800 截图后，发现以下 4 项轻微细节，供后续打磨参考：

1. **绿色 Toggle 开关滑块右缘轻微越界（低优先级，图 07、08）**：在 `ScheduledTasksView` 任务启停开关与 `ProjectWizardModal`「新建会话默认启用 Worktree 隔离」开关处于开启态（绿色轨道）时，白色圆形滑块右缘比绿色胶囊轨道外凸约 `2–3px`（`translateX` 偏移量略大于轨道内宽），功能正常、辨识清晰，后续微调 CSS 位移即可贴齐。
2. **`治理配额` 副标题单字符换行（低优先级，图 06）**：在右侧 438px 宽度的 `子代理树` 面板中，`并发 3/6 · 累计 4/24 · 最大递归深度 3` 末尾的数字 `3` 独自换到了第二行，可对 `最大递归深度 3` 加上 `white-space: nowrap` 或压缩中间分隔间距保持单行。
3. **已完成 SubAgent 节点 Token 计数显示 `0↑ / 0↓`（中低优先级，图 06）**：已完成节点 `sa_l2_kernel_quota` 正常回传了结构化结果并标记 `completed (14ms)`，但节点芯片仍显示 `0↑ / 0↓`（尽管上游 SSE 返回了 `prompt_tokens: 1340, completion_tokens: 420`），表明 `run_subagent` 完成后尚未将 SSE usage 写回 `SubAgentRunEntry.token_usage_in/out`。
4. **会话中段滚动时 `SessionDetailCard` 胶囊与展开浮层的叠放（提示性观察，图 03、04、04b）**：当对话区滚动至中段使气泡/代码块贴近顶边时，右上角悬浮的 `SessionDetailCard` 触发胶囊会压在顶行内容右上角；点击展开后的详情卡作为锚定下拉浮层覆盖在右侧局部代码块之上（属于预期下拉浮层行为），若希望彻底零叠压可考虑在会话流顶部保留独立清净条或将触发胶囊挪入顶栏。

---

## 四、清理核验

- 全部临时进程（`nexus-desktop` / `nexusd` / `nexus-pty-shim`）均已正常终止，**0 残留进程**。
- 隔离临时目录 `/tmp/nxm2_*` 已彻底清除，未对仓库源码或任何冻结测试文件做任何修改。
