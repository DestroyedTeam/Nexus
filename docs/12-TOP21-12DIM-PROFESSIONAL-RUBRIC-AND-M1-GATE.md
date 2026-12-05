# Nexus AI Harness Top-21 十二维专业评审体系与 v0.2.0-M1 整改退回单（Gate Verdict）

> **发布日期**：2026-12-06（Asia/Shanghai）  
> **评审官**：Nexus 长期常驻独立冷峻终审官（Top-21 Reviewer · 严格只读，零源码修改）  
> **适用范围**：即日起作为 `v0.2.0-M1.5`、`M2`、`M3`、`M4` 及后续全部里程碑的**统一正式专业评审基准**（同时保留旧 6 维映射表以维持 V4 → V4.1 → M1 历史可比性）。  
> **当前基线**：`v0.1.0 (64d3e27)` → `main @ 6d080d5`（冻结基线 `935f49b` 0 B 差异）  
> **本轮门禁裁决**：**`CONDITIONAL PASS（有条件通过 · 触发 Phase 1.5 必改整改单）`**  
> **专业 12 维加权总分**：**78.4 / 100**（旧 6 维兼容分 **83.3 / 100**）

---

## 一、为什么把旧 6 维升级为「4 大支柱 · 12 专业维度 · 48 项细粒度指标」

旧版 6 个维度在 V4/V4.1 阶段用于快速验证“从 0 到 1 有没有能力”，但放到 Top-21 行业级竞争语境下存在明显盲区：
1. **多 Agent 编排与软件工程 DevOps（Git/PR/Issue）被埋没**：旧维度没有独立评估 SubAgent 递归配额/树观测、Worktree 合并回流、PR Review/CI 与 Issue 闭环，导致“只做了 Git 面板展示”也能混在 UX 里拿高分；
2. **CLI/TUI 与 Desktop 混在一起打分**：桌面端 Liquid Glass 进步大幅掩盖了 CLI 隔离 Vault 实机回放长期受阻的短板；
3. **模型多源韧性、FinOps 成本口径与无障碍/窄窗响应缺少独立扣分锚点**：例如 `cache_hit_pct` 分母错误、`SessionDetailCard` 漏渲染 USD、13 处原生 `<select>` 残留、窄窗截断与移动端渲染兼容性都需要独立量化追责。

---

## 二、Top-21 十二维专业评审矩阵与 `v0.2.0-M1` 独立复核得分

### 四大支柱汇总

| 支柱 | 权重 | M1 支柱均分 | 核心短板与下一阶段主攻方向 |
|---|---:|---:|---|
| **I. 核心内核与执行安全**（D1–D4） | 38% | **84.0** | 内核底座最强，D01 PTY 已关闭；短板在 LSP 500ms 预算与跨项目记忆实测。 |
| **II. 协同自动化与 DevOps 闭环**（D5–D7） | 24% | **68.8** | **当前最大洼地**：Phase 2（SubAgent 递归/独立调度台/修吞错）与 Phase 3（Worktree 合并/PR/Issue）尚未落地。 |
| **III. 交互表面与多模态体验**（D8–D10） | 24% | **79.0** | 桌面端质感与预览跃升明显；但图标前后端半断链、13 处 `<select>`、3 处微瑕与 CLI 实机受阻拉低均值。 |
| **IV. 可观测性、FinOps 与实证严谨性**（D11–D12） | 14% | **78.5** | 遥测字段最全、发版最干净；但缓存分母公式未修、Arena 未扩跑 20 题×3 次、Top-21 排位仍未识别。 |
| **十二维加权总分** | **100%** | **78.4** | **旧 6 维兼容分 83.3 / 100（新口径更严苛、更贴近 Top-21 真实差距）** |

### 12 维度逐项明细与 48 项核心核验指标

| 编号 | 专业评审维度 | 权重 | M1 得分 | 同维 Top-21 标杆 | 4 项细粒度核验子项（✓ 实证达成 / ◐ 部分 / ✗ 缺失或未核销） |
|---|---|---:|---:|---|---|
| **D1** | **模型路由、流式协议与多源韧性** | 8% | **84** | Claude Code / OpenCode | ✓ 三轨架构（直连/官方连接器/Magpie）+ 本地 Ollama/MLX；✓ `thinking+signature` 保留；◐ 断流重试与限流退避有代码缺压测；✗ 多账号池故障转移实机演练未录证。 |
| **D2** | **Agent 循环、上下文工程与跨会话记忆** | 10% | **85** | Claude Code / Codex / Cursor | ✓ L01–L04 长上下文 4/4；✓ 纠偏/排队/停止三态 + `SessionMinimap`；◐ 压缩阈值与预算拆解可见；✗ 跨项目/跨会话长期记忆缺独立实机基准，Minimap 缺 drag-to-scrub。 |
| **D3** | **代码编辑精度、LSP 诊断与事务回滚** | 10% | **83** | Cursor / Zed / Codex CLI | ✓ 2PC/CAS 原子编辑与回滚；✓ 真 stdio 外部 LSP 子进程池；✓ 防逃逸只读预览（实跑 2/2）；✗ post-write 500ms 预算易截断冷启动 LSP，缺最新集成测试实跑日志。 |
| **D4** | **终端运行时、OS 沙箱与安全治理** | 10% | **84** | Codex Seatbelt / Claude Code | ✓ **D01 共享 PTY 实时回显双模式实机关闭**；✓ R01 红队 8 款中仅 2 款通过；✓ 会话隔离 TMPDIR；✗ Seatbelt 未覆盖全部子进程/MCP，L1 审批实机闭环受阻未核销。 |
| **D5** | **多 Agent 编排、递归治理与无人值守调度** | 10% | **64** | T3 Code / Devin / Amp | ✓ 常驻 Cron/Interval ticker；✗ **SubAgent 递归深度/并发/总配额与树图谱未做（M2）**；✗ 独立一级定时调度台未做（M2）；✗ `v4_scheduler.rs` 吞 `submit_prompt`/写盘错误、`FileEvent` 空能力。 |
| **D6** | **Git / Worktree / PR / Issue 全周期闭环** | 8% | **68** | T3 Code / Cursor / Copilot | ✓ 一等公民 Git & Worktree 面板 + F4 吸底提交实机通过；✗ Worktree 一键合并回主分支与冲突检测未做（M3）；✗ PR 控制台（CI/Review）未做（M3）；✗ Issue 一键开 Worktree 会话未做（M3）。 |
| **D7** | **生态控制面（MCP / ACP / Skills / 市场）** | 6% | **78** | Claude Code / Goose / Zed | ✓ 26 工具/6 资源 MCP + 脱敏；✓ 在线 Registry/GitHub 搜索 UI；◐ 市场静态规则扫（缺签名/解包沙箱）；✗ MCP `listChanged:false` 与全控制面热重载/冷启动标注未做（M4）。 |
| **D8** | **多模态、RWI 桌面操控与富预览** | 8% | **81** | Antigravity / Computer Use | ✓ `FilePreviewPane`（939 行 + 8 语言高亮 + 点击 `#L10` 实机通过）；✗ **自动图标 RPC 前端零调用 + RWI 未接 `NSWorkspace`/`.icns`**；✗ 图 03 RWI/MCP 属 SQLite 种子；✗ 缺真实 `HtmlCard` 实拍与 Diff 面板点击预览。 |
| **D9** | **桌面 UIOS 工艺、微件统一与无障碍/窄窗响应** | 9% | **82** | Linear / Zed / T3 Code | ✓ 17 表面 Liquid Glass + Neural Console + Portal 右键（F2）+ 底部终端；✗ **13 处原生 `<select>` + 1 处 `range` 未替换**；✗ 3 处实机微瑕（`A..` 截断/箭头隐形/胶囊叠压）；✗ F1/F3 缺 M1 复拍、无连续 60fps 录屏与画质预设/动态壁纸（M4）。 |
| **D10** | **CLI / TUI 交互体验与 Headless 自动化** | 7% | **73** | Claude Code / Codex CLI / Pi | ✓ 冻结测试与遥测单测 8/8 现场全绿；✓ CLI JSON 遥测结构完备；✗ **最终 Release 隔离 Vault 带 Key 的 Ctrl+O 三档正文 / L1 审批 / Diff 分块实机仍未核销**；✗ TUI 仍丢弃 `HtmlCardRendered`（`state.rs:1883`）。 |
| **D11** | **全链路可观测性、FinOps 成本与缓存口径** | 7% | **79** | Nexus / Enterprise FinOps | ✓ 8 款中唯一 26/26 全量上报 9 项遥测 + X-Ray；✗ **`cache_hit_pct` 未归一化（分母未含 cached）**；✗ `SessionDetailCard` 拉取成本却未渲染 USD 费用；✗ 项目消耗排行未做（M3）。 |
| **D12** | **基准评测严谨性、可复现性与发版卫生** | 7% | **78** | Verified Benchmark Suites | ✓ `v0.1.0` 推送 GitHub、28 旧 Worktree/30 旧分支清零、冻结测试 0 B 差异、43/43 实跑全绿；✗ Arena 竞品仅 6 题单次、M02 `.git` 误判与 R03 篡改矛盾未修、Top-21 排位仍为 **1–21（未识别）**。 |

---

## 三、正式退回与整改派单：Phase 1.5 必改清零清单（交主线程立即处理）

本审稿官明确裁定：**Phase 1（`v0.2.0-M1`）不得带着“半断链功能 + 3 处目视微瑕”草草结案**。以下清单已直接派发主控研发线程处理，须在 `v0.2.0-M2` 终审时一并核销（其中 R1–R4 为 **硬门禁 P0/P1**，未关闭不予 M2 高分放行）：

### 必须清零的 Phase 1.5 整改项（不改完不结账）

| 编号 | 级别 | 整改项 | 明确验收标准（怎么算真正通过） |
|---|---|---|---|
| **R1** | **P0 必改** | **打通自动工具图标前后端真闭环 + 真实 macOS App 图标** | 1. 在 `ToolCallTrace` 协议补充可选 `icon_url` / `app_name` 或让 `ConversationCanvas` 真实调用 `nexusBridge.resolveToolIcon`（带内存去重缓存）；<br>2. 后端在 macOS 上通过 `NSWorkspace` / `sips` 提取真实 `.icns` 并转 PNG/WebP 缓存落盘（支持 Safari/Xcode/Finder 等常见 App，不再落回双字母或 Lucide 占位）；<br>3. 修复 `extract_mcp_server_id` 同时兼容 `mcp__server__tool` 与 `mcp_server_tool`，补齐 MCP server manifest `icons` 读取；<br>4. 送审须附真实 Skill `icon.svg` + 真实 macOS App 图标渲染实拍。 |
| **R2** | **P0 必改** | **一次性根治 M1 全部 3 处实机微瑕（W1 / W2 / W3）** | 1. **M1-W1**：重构 `FilePreviewPane` 438px 窄栏头部为双行布局或图标+Tooltip 操作按钮，确保 `App.tsx` 等常规文件名完整展示不截成 `A..`，并补齐软换行切换；<br>2. **M1-W2 + G2**：构建统一可复用液态玻璃 `<GlassSelect>` 组件，替换全应用残余 **13 处原生 `<select>`**（优先全部清理 `SettingsModal` 5 处、`ConversationCanvas` 4 处及 `ContextBudgetPopover`/`MarketplaceView`/`ArtifactsPanel`/`GitWorktreePanel` 各 1 处），顺带将 `TraceHealthPanel.tsx:141` 原生 `<input type="range">` 统一 UIOS 样式；<br>3. **M1-W3**：为会话画布顶部增加防遮挡安全内边距或将 `SessionDetailCard` 胶囊停靠至独立顶部带，确保窄画布下零叠压顶部代码块。 |
| **R3** | **P1 必改** | **补全 Phase 1 细节漏项（右键 Copy Session ID / DetailCard / Minimap / Diff 预览）** | 1. **侧栏右键 Session 菜单（Projects 与 Section 分组下任意会话）新增「复制会话 ID / Copy Session ID」**：无需点进会话即可右键一键复制原始 `session_id`（与「复制 CLI 接力命令」并列，带复制成功提示）；<br>2. `SessionDetailCard` 真实渲染已拉取的估算费用（USD）与当前 Worktree 路径；<br>3. 右侧检查器 Diff 标签页（`VirtualizedDiffPanel`）文件名接入 `onOpenFilePreview` 点击跳源码预览；<br>4. `SessionMinimap` 补齐按住拖拽定位（drag-to-scrub），并将悬停 tooltip 改为 Portal 或逃逸滚动容器防止长会话横向裁切。 |
| **R4** | **P1 补证** | **补拍 F1 / F3 与真实 HtmlCard 实机核销图** | 在下一次实机复拍脚本中增加 3 帧：① Inspector 展开态下点击顶栏 `⋯` 菜单浮于顶层无遮挡（核销 F1）；② 欢迎页展开输入框模型气泡无透底干扰（核销 F3）；③ 真实 `HtmlCardRendered` 事件渲染与深浅切换画面。 |

---

## 四、后续 Phase 2 → Phase 3 → Phase 4 连续推进与终审门禁要求

主控线程清零 Phase 1.5（R1–R4）后，请不停顿按 [10-V010-RELEASE-AND-V020-MASTER-PLAN.md](file:///Users/vincentadamnemessis/.t3/projects/nexus/docs/10-V010-RELEASE-AND-V020-MASTER-PLAN.md) 持续推进并逐阶段送审本线程：

1. **Phase 2（`v0.2.0-M2` · 目标拉升 D5 64 → 88+）**：
   - 内核与 UI 双落地 SubAgent 递归树与深度/并发/总配额 + 级联终止子树；
   - 独立一级「定时任务调度台（Scheduled Tasks）」，支持按 Project / Session 过滤，并同步彻底修复 `v4_scheduler.rs` 吞 `submit_prompt`/写盘错误与下线或真实现 `FileEvent`；
   - Project 三来源新建向导（GitHub/Git 克隆、本地文件夹关联、空白项目初始化）；
   - 送审时连同 **R1–R4** 一并复拍核销。
2. **Phase 3（`v0.2.0-M3` · 目标拉升 D6 68 → 88+、D10/D11/D12 同步跃升）**：
   - Git/Worktree 合并回主分支（含冲突检测）+ 一键清理已合并旧分支；
   - PR 控制台（列表/CI/评论/一键 Worktree Review）与 Issue 控制台（一键在独立 Worktree 开会话）；
   - 项目消耗排行面板，同步修正 `cache_hit_pct` 分母公式为标准 `cached / (input + cached)`；
   - 同步收口两项 V4.1 硬账：① 带有效隔离 Vault Key 的 Release CLI Ctrl+O / L1 审批 / Diff 实机回放；② 修正 Arena M02 `.git` 误判与 R03 篡改矛盾并扩跑可复核批次。
3. **Phase 4（`v0.2.0-M4` · 目标拉升 D7/D9 全线冲刺 90+）**：
   - 游戏画质预设式分层设置（轻量省电 / 均衡旗舰 / 极客全开）+ 专业微调；
   - 三场景动态壁纸引擎（纯色/渐变/静图/循环视频/交互 Canvas）+ GPU 节能降级；
   - Desktop & CLI 统一 MCP 对外全控制面 + `apply_mode: hot_reload | restart_required` 显式标注与重启横幅。

---

## 五、终审看板工程规范升级（移动端 + 离线 100% 必看）

针对移动端打开渲染 HTML 无法看到外部路径截图的问题，即日起本终审官所有交互式 HTML 终审看板强制执行以下 4 条硬规范：
1. **100% 静态内联通用 JPEG（`data:image/jpeg;base64,...`）**：零本地绝对路径、零外部文件夹引用、零 JS 二次搬运 `src`，总文件体积严格控制在 **< 460 KB**，确保 T3 Code 桌面端、T3 Code 移动端与任意离线浏览器均 100% 正常显示；
2. **废除 iframe 内易错位的 `position: fixed` 灯箱**：统一采用内联全宽检视台 + 一键「审稿焦点直达」局部放大与触控/鼠标拖拽平移；
3. **强制双宽度实测**：每次交付前同时用 `html_preview` 在 **`width=390`（手机端）** 与 **`width=728`（桌面端）** 双端目视验证零溢出、零裁切；
4. **配套更新版看板**：[v020-m1-audit-dashboard.html](file:///Users/vincentadamnemessis/.t3/projects/nexus/docs/v020-m1-audit-dashboard.html) 已按上述新规范重制完成。
