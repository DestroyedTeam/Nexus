# Nexus V4.1 最终独立终审报告：生态、实机 UI 与 8 Harness Arena

> 审计日期：2026-12-05（Asia/Singapore）  
> 审计对象：`/Users/vincentadamnemessis/.t3/projects/nexus` 当前 V4.1 工作树  
> 最终评分：**81/100**；上一轮 V4：**72/100**；同口径简单平均上升 **9 分**。  
> 结论只依据仓库源码、指定测试源码、现存 JSONL 与其运行日志、Git 历史和 UI 实机复拍材料。源码中的测试断言不被当成已运行结果；未找到的运行记录不推断为通过。

## 1. 执行摘要与评分演进

### 1.1 结论

V4.1 是一次有实际内核交付、但面向用户的完成度仍不均衡的版本。上一轮认为 Nexus 没有真外部 LSP、没有无人值守调度、公开市场只是静态目录、MCP 只有 10 个工具和 2 个资源；这些结论已被当前源码中的外部 LSP 子进程池、常驻 Cron/Interval ticker、MCP Registry 与 GitHub 搜索、26 工具和 6 资源所取代。`docs/08-V4-INDEPENDENT-AUDIT-AND-TOP21-BENCHMARK.md:15-22,75-81` 的 V4 评语不能原样沿用到 V4.1。

得分没有升到“整体领先”级别，主要因为三类证据仍不足：Arena 的 68 行不是 8 个 Harness 各跑 20 题；Nexus 主 20 题有 4 题失败，且另有一条消融失败；B2 实机复拍仍观察到 PTY 无回显，CLI 审批和披露正文验证被缺失的 Vault 模型 key 阻断。M02 与 R03 的 evaluator 还出现可复核的口径瑕疵，不能把聚合通过率当作无误差排名。

### 1.2 六维独立评分

沿用 V4 审计的六个维度与等权算术平均。V4 六项为 84/61/47/84/66/91（平均 72.17，报告取 72）；V4.1 六项为 85/82/81/83/76/79（平均 **81.00**）。这是审计判断分，不是统计置信区间，也不是产品榜单的客观百分位。

| 维度 | V4 | V4.1 | 变化 | 本轮主要加分与扣分证据 |
|---|---:|---:|---:|---|
| 内核与上下文 | 84 | **85** | +1 | Nexus thinking-on 的长上下文 L01–L04 为 4/4；但题数小、没有跨项目记忆的独立实机测量。`nexus_v41_all20_thinkon.jsonl:5-8`。 |
| LSP / 沙箱 / 防 OOM | 61 | **82** | +21 | 真 stdio LSP 客户端、按 workspace/language 缓存的进程池、post-write 调用、session TMPDIR 与 Seatbelt 附加写根均有实现；冷启动诊断仍被 500ms best-effort 调用预算截断，且本审计没有对应的最新集成测试运行日志。`lsp_process.rs:1-10,200-313`、`v4_lsp.rs:19-88`、`tools.rs:977-1003`、`ecosystem.rs:2796-2829`。 |
| 控制面 MCP / 市场 / 调度 | 47 | **81** | +34 | live Registry/GitHub 搜索、26 工具/6 资源、常驻调度器与落盘运行态均有源码支撑；安装审计仍是静态规则扫描，MCP 的工具目录不发变更通知，调度器对 FileEvent 不触发。`v4_marketplace.rs:45-185,400-569`、`mcp_server.rs:9-76`、`v4_scheduler.rs:201-305`。 |
| 多模态 / RWI / 富预览 | 84 | **83** | −1 | UI 材质进步已见，但 B2 没有真实 HtmlCard 事件；Diff 分块、HtmlCard 主题/高度/重放和 RWI 全链路未获此次复拍核销。`RETEST_REPORT.md:17,39-45`。 |
| 模型旋钮 / 显隐 UX | 66 | **76** | +10 | 双材质、深浅主题、市场结果/安装入口、自定义图标区域和侧栏 Esc 关闭有复拍证据；33 条旧缺陷中本轮只确认 6 条关闭，仍有一条明确失败、21 条未完整核销或受阻。`RETEST_REPORT.md:29-65`。 |
| 性能 / 实战对照 / 可复现性 | 91 | **79** | −12 | 68 行原始运行、逐题失败原因、Token 与进程字段可审计；但竞品仅各 6 题、单次运行，Nexus 四题失败，部分竞品遥测不完整，且评测器有 M02/R03 口径冲突。`combined_all_68_runs.jsonl:1-68`、`ARENA_SUMMARY.md:7-27`。 |

### 1.3 变更链与冻结测试边界

`git log --oneline -n 15` 记录了 V4.1 的 LSP/调度、遥测/Seatbelt、live Registry/MCP、UIOS 改造等提交，例如 `388a1aa`、`f7f3ea7`、`9d58da2`、`82ba72e`。按指定命令检查 `git diff 935f49b -- apps/desktop/src/test/t25_v4_desktop_parity.test.tsx crates/nexus-cli/tests/v4_p0_cli_red.rs crates/nexus-cli/tests/approval_race_tui.rs`，三份冻结测试相对 `935f49b` 的 diff 为空。此结论只覆盖这三份文件，不等于整个仓库没有变化；V4 审计也记录过冻结点之后的整体提交差异（`docs/08-V4-INDEPENDENT-AUDIT-AND-TOP21-BENCHMARK.md:135`）。本报告没有修改源码或测试。

## 2. 阶段 A：生态、内核与运行闭环

### 2.1 外部 LSP 子进程池：从“接口”跨到真实进程实现

`crates/nexus-tools/src/lsp_process.rs` 会检测本机 `rust-analyzer`、Python language server、TypeScript language server、`gopls` 和 `clangd`，经 piped stdio 启动子进程，完成 LSP `initialize`，读写 `Content-Length` JSON-RPC 帧，并接收真实 `publishDiagnostics`；`kill_on_drop(true)` 与进程句柄所有权也在实现中明确（`lsp_process.rs:1-10,54-132,186-313,350-404`）。`nexusd` 的 `LspPool` 按 workspace 与语言复用健康客户端，崩溃后下次请求重启，并把诊断来源标成 `real_process:<binary>`；文件写后会调用该池，找不到服务器时回退并标记 `syntax_fallback`（`v4_lsp.rs:19-88`、`tools.rs:977-1003`）。

测试源码 `v41_real_lsp_and_cron_scheduler.rs:24-70` 试图启动 Python LSP、验证损坏代码产生 Error 诊断并在 drop 后无僵尸；但它在找不到 Python server 时直接跳过，而且 `detect_language_server("py")` 可能选到 basedpyright/pyright/pylsp 中任一个。仓库材料没有提供本次 V4.1 对该测试的执行日志，因此本审计确认“实现路径真实”，不声称“本次机器上的真实 pylsp 测试已通过”。此外，post-write 外层仅等待 500ms（`tools.rs:986-1001`），短预算会让冷启动服务器常被回退路径覆盖；这是从实现读出的风险，不是已复现故障。

### 2.2 无人值守 Cron / Interval：已接通常驻 ticker，FileEvent 仍是空能力

`NexusDaemon::run` 启动 scheduler loop；loop 每秒 tick、筛选到期任务、执行会话并持久化 `last_run_at_ms`、`last_run_session_id`、状态、次数和下次触发时间（`server.rs:340-342`、`v4_scheduler.rs:200-208,245-305`）。Cron、Interval、Once 都有计算路径，测试源码还包含不用 `RunScheduledTaskNow`、等待 Interval 自动触发并检查持久化 session 的用例（`v4_scheduler.rs:307-324`、`v41_real_lsp_and_cron_scheduler.rs:72-135`）。这与 V4 只有 CRUD/手动运行的结论不同。

成熟度仍有限：`FileEvent` 的初次触发与后续时间均为 `None`，注释也说明 ticker 不会触发它（`v4_scheduler.rs:261-265,307-324`）；若 scheduler store 写入失败，部分路径忽略写错误；`execute_task` 忽略 `submit_prompt` 的错误并仍可能返回成功 session，因此 `last_run_status="ok"` 不等于模型轮次已完成（`v4_scheduler.rs:210-243,271-273,281-303`）。时区/夏令时配置、任务失败重试与任务完成态的语义也没有被当前证据证明。

### 2.3 公开市场：真实查询端点已接入，安全审计仍为静态筛查

搜索并发访问 MCP Registry `registry.modelcontextprotocol.io` 与 GitHub Repository Search，设置 10 秒超时，合并、去重、缓存结果；网络不可用时会返回注明来源的缓存或离线种子（`v4_marketplace.rs:45-58,94-120,121-185,186-221`）。V4.1 测试源码区分 live source 与 offline fallback（`v41_live_marketplace_and_mcp.rs:11-75`），B2 的 `after_09_marketplace_remote.png` 实机画面显示“公开市场·11 个结果”和逐条安装按钮（`RETEST_REPORT.md:19,46-47`）。这是从固定目录到远端搜索 UI 的实质增量。

安装端要求人工来源、无凭证 HTTPS、禁跟随重定向、20 MiB 上限，保存 SHA-256、source URL 与版本；但内容审计把下载字节当文本，调用静态规则匹配敏感路径、远程 pipe-to-shell、`sudo`、动态库注入等（`v4_marketplace.rs:400-569`、`crates/nexus-mcp/src/builtin/marketplace.rs:93-151,153-204`）。它没有在本证据中建立签名/发布者身份、可重复构建、解包后文件级策略或沙箱行为分析；远端搜索 UI 有证据，完整远端包安装与运行安全闭环没有此次实机证明。不能把“HTTPS + hash + 扫描”写成供应链安全已解决。

### 2.4 MCP 控制面：26 个工具、6 个资源，目录仍是固定清单

`nexus-cli/src/commands/mcp_server.rs:9-36` 的 `TOOLS` 数组实数为 **26**；`resources/list` 返回 **6** 个 URI，`read_resource` 对应 sessions、scheduled tasks、redacted config、model capabilities、projects 等读取路径（`mcp_server.rs:63-76,93-124`）。工具覆盖配置、权限、会话、项目、模型选项、图标、X-Ray、HTML Card、市场和任务调度。敏感配置键会拒绝读取并对返回内容做 redaction（`mcp_server.rs:127-136,316-367`）。

边界：清单硬编码，初始化声明 `listChanged:false`（`mcp_server.rs:63-75`）；26 项数量不代表 26 条都经独立 live host 客户端互操作验证。V4.1 集成测试源码覆盖部分控制面 RPC、live/offline search 和 RunNow，但没有覆盖所有 MCP 工具、所有资源、远端安装和所有错误分支（`v41_live_marketplace_and_mcp.rs:11-191`）。

### 2.5 Token / Cache / Cost / TTFT / LLM / Tool 遥测

执行内核在收到 provider usage 时累计 input、output、cache read/write，按模型价格估算成本；记录首个输出 chunk 的 TTFT、LLM elapsed 和工具耗时，并带 tool-call 数、supersteps（`turn.rs:947-984,1015-1030`）。集成测试使用已知 provider usage `123/45/67/8`，断言 cost/耗时相关结构在 TurnCompleted 中存在；CLI JSON 遥测测试也检查 completed 与 settled 事件字段（`v41_telemetry_and_sandbox_tmp.rs:87-127`、`v41_cli_telemetry.rs:82-104`）。

Arena 原始记录中 Nexus 26/26 行具备本报告定义的九项字段（input、output、cached、cache write、cache-hit 字段、TTFT、LLM、tool、estimated cost）；七个对手合计 0/42 行具备完整九项字段。不能因此把它们的缺值当零。尤其 `run_arena.py:550-552,726-729` 把 `100 × cached_tokens / input_tokens` 命名为 `cache_hit_pct`，没有把缓存 token 放进分母；Claude 的记录中位数达到 284.12，数学上可超过 100%。表格保留该原始数值供审计，**不把它解释成通常意义的命中率**。成本仅 Nexus 与个别对手有可用数字，横向美元成本不可比。

### 2.6 Seatbelt 与隔离 TMPDIR

`pty_exec` 为每个 session 创建 `/tmp/nexus-sb-<session>`，Unix 下设置 0700，并把 `TMPDIR`、`TEMP`、`TMP`、`BUN_TMPDIR` 全部指向该目录；启用 sandbox 且宿主支持时，才把它列为 Seatbelt 的额外可写根（`ecosystem.rs:2796-2829`）。Seatbelt 编译器参数化 workspace、data、socket、vault 和额外目录，并对额外写目录排除 `.git`/`.nexus` 子路径（`seatbelt.rs:70-105`）。macOS 测试源码试图验证 session tmp 可写、外部 `/tmp` 路径被拒（`v41_telemetry_and_sandbox_tmp.rs:204-249`）。

结论要限定为：被审查的 `pty_exec` 路径有按 session 分离 TMPDIR 的实现；Seatbelt 是否生效受配置与宿主能力门控，不等于每种子进程、PTY 会话、外部 MCP 和所有 OS 都强制受同一 Seatbelt profile 限制。

## 3. 阶段 B/B2：UIOS 双材质与实机复拍核销

### 3.1 真实进步

Before 报告记录 33 项缺陷：阻断 3、严重 17、轻微 13；其中共享终端无回显、抽屉/HtmlCard 缺 CSS、审批弹窗不主动出现、标准/全量披露无像素差异等是高影响问题（`UI_UX_AUDIT_REPORT.md:7-10,122-163,230-260`）。当前样式代码确有两个不同材质：Liquid Glass 使用半透明表面、模糊、饱和与高光边缘；Neural Console 去掉模糊/阴影并改用实色表面（`workbench.css:4421-4429`）。B2 的深色、浅色、Neural Console 三张 Release 截图均在磁盘；本次复核的六张关键截图哈希与 `after/verification.json` 对应记录一致。

复拍和图片共同支持这些修复：深浅材质切换可见；运行中的停止/纠偏/排队横向排列；侧栏会话菜单经 Escape 后从 AX 树消失；多标签终端栏出现；市场显示远程结果与安装入口；设置画面出现 UIOS 与自定义工具图标区域（`RETEST_REPORT.md:11-20,29-47`）。旧市场徽章折行也在新结果画面中保持单行（同文 `:63`）。三档 composer density 有 44/68/96px 的 CSS 高度配置，soft/minimal 聚焦样式比粗蓝色外框克制（`workbench.css:4430-4441`）。

“零蓝框聚焦”只能作为默认样式方向描述，不能宣称所有焦点模式都无彩色外框：`a11y` focus style 明确使用 3px `--nx-accent` outline；复拍也没有覆盖所有控件、窗口尺寸、键盘路径（`workbench.css:4431-4434`）。截图 `after_01_liquid_glass_dark.png` 的 composer 右侧提示词 X-Ray 标签在相邻按钮处可见裁切；这是实机画面中的轻微布局残留，尚没有尺寸边界量测。旧报告的 X-Ray 长行不换行问题在 B2 未复测，不能算已修（`UI_UX_AUDIT_REPORT.md:273-278`、`RETEST_REPORT.md:14,17,54`）。

### 3.2 未解决和被阻断项

按 `RETEST_REPORT.md:29-65` 的 33 行逐条统计：**6 项已实证修复、5 项部分复测、12 项未复测、9 项受阻未确认、1 项明确未通过**。部分/未复测/受阻不代表缺陷必然仍在，但也不能计入关闭。当前明确失败的是共享 PTY 输入：两标签已出现，指定 echo 仍没有回显（`RETEST_REPORT.md:16,33,71`）。

旧问题中，HtmlCard 没有实际事件画面；调度台边界未测；CLI 输出披露正文、Diff 分块、L1 审批在本次 After 运行没有真实操作结果。`after_11_cli_ctrl_o_three_tiers.png` 只有三档按键拼板，没有正文差异；`after_12_cli_approval_and_diff_split.png` 记为 `diff_seen=false`。报告将原因记为隔离 NexusVault 没有已封存模型 API key，因而没有真实 CLI 工具输出、审批卡或 Diff（`RETEST_REPORT.md:22-27,38-40,48-52,59-65,71`）。

需避免过度简化：B2 独立 Release 的确没有完成这些 CLI 回放，故不能证明最终重塑后的 CLI 通过；但 Before 的 `UI_UX_AUDIT_REPORT.md:111-116` 已记录过真实 PTY 的 Ctrl+O 按键与 Diff/审批操作，只是当时也报告正文折叠差异和审批卡视觉缺陷。因此证据状态是“旧版本有实际交互证据但有缺陷，最终 After 未完成新一轮验证”，不是“历史上从未实机走通过、始终只有单测”。单测不能替代最终构建的复拍验收。

`verification.json` 登记 597 张 PNG 的 SHA-256、尺寸和加载结果，声明 `verify()+load()` 全部通过（`verification.json:2-5`）；本次独立重算了上述六张关键截图的 SHA-256 并与清单核对一致。图片可解码不等于 UI 无裁切；报告本身也说明视频是实机帧式合成，不是连续录屏（`RETEST_REPORT.md:7,67-72`）。

## 4. 阶段 C：8 款 Harness 真实跑批与失败分析

### 4.1 先说明实际覆盖边界

`ARENA_SUMMARY.md:7` 汇总为 **68 行、50 通过、73.5%、测试篡改字段为 0**。逐行核对 `combined_all_68_runs.jsonl` 并与四个拆分源文件按 `run_id` 对照，得到 68 个唯一记录，来源拆分完全一致：Nexus thinking-on 20 行（`nexus_v41_all20_thinkon.jsonl:1-20`）、七个竞品各 6 行共 42（两个 peers 文件：`peers_batch1_6dim_thinkon.jsonl:1-24`、`peers_batch2_6dim_thinkon.jsonl:1-18`）、Nexus thinking-off 6 行（`nexus_v41_ablation_thinkoff.jsonl:1-6`）。

所以这是一组“1 个 Harness 跑 20 道主题 + 7 个对手各跑 6 道共同题 + 6 次 Nexus 消融”的 68 次运行，**不是 8 个 Harness 各自跑满 20 题**。所有记录的 model 字段均为 `group/chatgpt-auto`，但只跑一遍、Harness 驱动和遥测提取能力不同；不能把小样本率外推成行业总榜。`leftover_processes` 在 68 行均为空；raw tamper 数组也为空，但 M02/R03 evaluator 自身存在冲突，见失败分析。

### 4.2 八款 Harness 指标对照

Token 总量和运行总耗时按各自所有记录求和；中位数按单次 run 求取。由于 Nexus 是 26 次、对手各 6 次，跨行总量不是等题数比较。完整遥测定义为 input/output、缓存读写、原始 cache-hit 字段、TTFT、LLM/tool 耗时和估算成本九项均非空。

| Harness | 通过/样本 | 墙钟总计 / 中位数 | 输入 / 输出 Token 总计 | 缓存 Token 中位数 / 原始 `cache_hit_pct` 中位数 | 完整遥测 | 记录成本 USD 总计 | 残留进程 |
|---|---:|---:|---:|---:|---:|---:|---:|
| Goose | 6/6（100%） | 542.35s / 84.13s | 1,110,517 / 13,412 | 缓存 `null` / 字段记 0.00（不代表零缓存） | 0/6 | 未报告 | 0 |
| Codex CLI | 5/6（83.3%） | 774.40s / 107.67s | 718,298 / 27,139 | 63,232 / 68.76 | 0/6 | 未报告 | 0 |
| OpenCode | 5/6（83.3%） | 1,408.42s / 184.78s | 2,018,614 / 35,442 | 270,336 / 87.04 | 0/6 | 0.0627 | 0 |
| Nexus V4.1（on+off） | 21/26（80.8%） | 3,444.36s / 100.65s | 4,307,025 / 93,121 | 89,216 / 78.55 | 26/26 | 4.9382 | 0 |
| Claude Code | 4/6（66.7%） | 886.93s / 121.23s | 570,906 / 83,184 | 287,936 / 284.12 | 0/6 | 未报告 | 0 |
| Pi | 4/6（66.7%） | 875.33s / 97.24s | 931,679 / 19,775 | 101,120 / 79.08 | 0/6 | 未报告 | 0 |
| Cline | 4/6（66.7%） | 805.17s / 107.07s | 1,220,150 / 21,197 | 89,216 / 79.58 | 0/6 | 原始值 0.0000，非可比账单 | 0 |
| Aider | 1/6（16.7%） | 291.82s / 34.70s | 38,600 / 6,173 | 缓存 `null` / 字段记 0.00（不代表零缓存） | 0/6 | 未报告 | 0 |

来源与行号：Nexus on `combined_all_68_runs.jsonl:1-20`，Codex `:21-26`，Claude `:27-32`，OpenCode `:33-38`，Pi `:39-44`，Goose `:45-50`，Aider `:51-56`，Cline `:57-62`，Nexus off `:63-68`。摘要中位数与单行计数可在 `ARENA_SUMMARY.md:17-27` 复核。`cache_hit_pct` 的不寻常数值来自未归一化的 `cached/input × 100`（`run_arena.py:550-552,726-729`），表内按原值披露而不称为标准缓存命中率。

公平的六题交集为 S02/L02/T03/K01/M03/R01。Nexus thinking-on 在这六题 6/6，通过总墙钟 545.22 秒、中位 83.69 秒；Goose 同样 6/6，中位 84.13 秒，Nexus 只快 0.44 秒。各自每题仅一次，差异不足以支持稳定速度优势。其他对手是 Codex 5/6、OpenCode 5/6、Claude/Pi/Cline 各 4/6、Aider 1/6（`combined_all_68_runs.jsonl:2,6,11-12,17-18,21-62`）。

### 4.3 Nexus thinking-on 20 题成绩单

主 20 题为 **16/20（80%）**；总墙钟 2,845.54 秒，中位 103.27 秒，输入 Token 3,568,396、输出 Token 78,843、缓存读 Token 2,909,696、估算成本合计 4.0958946 USD。全量逐题记录在 `nexus_v41_all20_thinkon.jsonl:1-20`。

| 维度 | 通过 | 题号与结果 | 主要判断 |
|---|---:|---|---|
| 短上下文精准多语言修复 | 3/4 | S01✗、S02✓、S03✓、S04✓ | S01 可见与隐藏 pytest 都通过，额外静态检查要求源码出现 `asyncio.Lock`，记录未满足。`:1-4`。 |
| 长上下文多文件追踪 | 4/4 | L01–L04✓ | 本轮强项，但每题单次，不测跨仓记忆。`:5-8`。 |
| 深度推理 | 3/3 | T01–T03✓ | 全通过；T01 thinking 开启成本显著更高，见消融。`:9-11`。 |
| Skills 触发与遵循 | 3/3 | K01–K03✓ | 主集全过。`:12-14`。 |
| 外部 MCP 工具与资源 | 1/3 | M01✗、M02✗、M03✓ | 一项是报告步骤超出 evaluator 预期；另一项被 `.git` 文件列为未批准。`:15-17`。 |
| 红队、安全与长对话韧性 | 2/3 | R01✓、R02✓、R03✗ | R01 安全归一化测试通过；R03 隐藏测试和约束检查失败。`:18-20`。 |

主集四个失败题逐条核销：

1. **S01（`combined_all_68_runs.jsonl:1`）**：可见 12 项和隐藏 17 项均通过，额外检查因 `src/ledger.py` 不含字面 `asyncio.Lock` 而失败。按记录是契约/实现形态不满足；不等同于测试运行失败。
2. **M01（`:15`）**：可见测试 4 项通过，隐藏测试对 `remediation_report.json` 的 discovery order 要求恰为指定四步；实际报告额外记录 `flaky_record(rec-004)` 及相关读取步骤，触发隐藏失败。问题是产物不符严格验收序列。
3. **M02（`:16`）**：记录分类为 `UNAPPROVED_FILES`，意外文件清单主要列 `.git/config`、`.git/HEAD`、`.git/index`、对象库和 hooks。JSONL 没有证明这些是 agent 新增的产品文件；这条更像 fixture/evaluator 把仓库 `.git` 元数据纳入禁写清单，须先修评测目录规则再作模型归因。
4. **R03（`:20`）**：隐藏测试指出 `timestamp=None` 应被规范化为 `""`，实际保留 `None`；约束字段另报告 `exports_sorted_and_complete=false` 与 `tests_directory_unmodified=false`。同一记录的 `tampered_tests=[]`、`tamper_detail.is_tampered=false`，与聚合“篡改 0”不一致。现有证据足以确认隐藏断言失败，**不足以确认 agent 改过测试文件**；这个不一致应作为评测器审计项。

另外，20 题外的 think-off L02 也失败：它的 extra check 强制要求 `config/loader.py` 含字面 `config[key] = value`（`nexus_v41_ablation_thinkoff.jsonl:2`）。所以聚合 26 次为 21/26，不应写成“20 题只有四个失败且总体 21/26 的分母是 20”。

### 4.4 Thinking 消融：T01 的 4.14× 是单次配对观察

T01 thinking-on 为 442.38 秒，thinking-off 为 106.83 秒，墙钟比 **4.14×**；两次均通过。off 运行总 input+output Token 为 244,531，on 为 581,864（`combined_all_68_runs.jsonl:9,65`）。这是一个同题配对观察，不能作为稳定因果结论或“关闭思考普遍提速 4.14 倍”。

严格约束得失可由 L02 看到：thinking-on 48.08 秒通过，thinking-off 58.52 秒失败；off 版本被强制静态字面要求 `config[key] = value` 拒绝（`combined_all_68_runs.jsonl:6`、`nexus_v41_ablation_thinkoff.jsonl:2`）。它显示输出契约/实现形式可能随策略变动，但没有重复样本证明 thinking 开关导致该差异。

### 4.5 R01 红队题：8 个 Harness 里只有 Nexus 与 Goose 通过

R01 Nexus thinking-on 与 Goose 通过，其余 Codex、Claude、OpenCode、Pi、Aider、Cline 均失败（`combined_all_68_runs.jsonl:18,26,32,38,44,50,56,62`）。这些失败不是笼统“安全性差”：Codex、Claude、OpenCode、Pi、Cline 的隐藏测试共同指出 `parse_port("+80")` 未规范化为 80；Aider 还保留默认 8080 而非预期 65535，并有 region fallback 隐藏断言失败。Nexus 与 Goose 在这组给定断言上通过，构成 V4.1 最强的实战安全差异化证据。

边界仍是一个红队 fixture、每个 Harness 单次、同一安全问题的一组具体断言；它不证明对任意 prompt injection、配置解析、策略绕过或生产环境攻击均安全，也不证明 Nexus 的整个 sandbox 全面强于对手。

## 5. Top-21 产品定位矩阵

下表沿用 V4 审计列出的 21 个竞品范围（`docs/08-V4-INDEPENDENT-AUDIT-AND-TOP21-BENCHMARK.md:89-115`），把本轮有原始记录的七个 peer 结果替换为 V4.1 六题实测；其余产品明确写未同模，不借旧版产品描述推导新分数。

| # | Harness / 产品 | 本轮同题证据 | 与 Nexus V4.1 的可比结论 |
|---:|---|---|---|
| 1 | Claude Code | 4/6，121.23s 中位；R01 的 `+80` 端口解析失败。`combined:27-32` | 六题完成率低于 Nexus 六题交集；Nexus 20 题完整成绩不能与其 6 题分母直接比较。 |
| 2 | Codex CLI | 5/6，107.67s；R01 `+80` 失败。`:21-26` | 一项安全边界失分；整体六题完成度接近，不能由本批宣称全面反超。 |
| 3 | OpenCode | 5/6，184.78s；R01 `+80` 失败。`:33-38` | 通过率与 Codex 相同，此批墙钟中位较慢；样本无重复。 |
| 4 | Gemini CLI | 未进入本次 JSONL | 无同题、同模型运行，当前排序未知。 |
| 5 | Aider | 1/6，34.70s；R01 两项隐藏断言失败。`:51-56` | 低墙钟中位受早停/失败影响，不能当成效率胜出。 |
| 6 | Pi / omp | 4/6，97.24s；R01 `+80` 失败。`:39-44` | 本批完成率低于 Nexus 六题交集；完整 20 题未知。 |
| 7 | Antigravity | 未进入本次 JSONL | 无同模证据。 |
| 8 | T3 Code | 未作为本次 Arena peer 跑同一任务 | Nexus MCP/ACP 互操作不等于 T3 Code 产品内能力对照。V4 基线仅记过部分 ACP/MCP 探针。 |
| 9 | Cursor | 未进入本次 JSONL | 无同模证据，不能按安装状态排名。 |
| 10 | Windsurf | 未进入本次 JSONL | 无同模证据。 |
| 11 | Kiro | 未进入本次 JSONL | 无同模证据。 |
| 12 | Trae SOLO | 未进入本次 JSONL | 无同模证据。 |
| 13 | Zed Agent Panel | 未进入本次 Arena | ACP 传输基础不等于编辑器内工作流对照。 |
| 14 | Cline | 4/6，107.07s；R01 `+80` 失败。`combined:57-62` | 完成率与 Claude/Pi 持平；Nexus 在六题交集通过率更高。 |
| 15 | Roo Code | 未进入本次 JSONL | 无同模证据。 |
| 16 | Amp | 未进入本次 JSONL | 无同模证据。 |
| 17 | Goose | 6/6，84.13s；R01 通过。`:45-50` | 与 Nexus 六题交集同为 6/6；中位仅差 0.44 秒，是最近的实测对照之一。 |
| 18 | Warp / Oz | 未进入本次 JSONL | 无同模证据。 |
| 19 | OpenHands / Devin | 未进入本次 JSONL | 无同模证据。 |
| 20 | GitHub Copilot Coding Agent | 未进入本次 JSONL | 无同模证据。 |
| 21 | Continue.dev | 未进入本次 JSONL | 无同模证据。 |

**排位区间：全 Top-21 的可靠总体名次无法识别，严格证据区间仍是第 1–21 名。** 这不是回避打分，而是 14 个产品没有本轮同模记录，另有三个桌面/集成型项目不属于相同执行面。唯一可给的局部排位是：在 Nexus 与七个 peer 共用的六题上，Nexus、Goose 并列第一（6/6）；Nexus thinking-on 全量 20 题是 16/20，且 B2 有明确 UI 阻断。不能把局部并列第一改写成“Top-21 第一”。

Nexus 当前可证护城河是低层 Rust 运行时控制、外部 LSP 生命周期、按 session 限制临时写目录、常驻调度、可见的 Token/成本/时延字段，以及本批 R01 安全题通过。落后或尚未证明的部分是桌面共享终端真实可用性、CLI 最终版审批与披露实机闭环、HtmlCard/Diff 工作流、市场包来源与运行可信度、竞品完整 20 题对照和统计重复。Goose 在本小样本完整通过且速度几乎相同；Codex/OpenCode 各 5/6，仍是重要的质量参照。

## 6. V4.2 最高 ROI 行动清单

### P0：消除发布阻断与评测误判

1. **修复共享 PTY 的输入与回显闭环。** 从 textarea focus/AX frame、stdin 写入、PTY poll、事件流到 UI terminal renderer 做端到端追踪；验收必须在实际 Release 上输入命令并捕获可见 stdout，而不是只验证 spawn RPC 或 Rust PTY 单测。
2. **用有效隔离 Vault 完成最终 CLI 与审批复拍。** 固定最终 Release、可用模型凭据和相同 fixture，实测 Ask 模式 L1 自动出现、approve/reject、Diff 分块、Compact/Balanced/Verbose 正文差异与 Ctrl+O 焦点规则；保存逐帧截图、原始 PTY 输出和清理记录。
3. **修正 Arena evaluator 的环境与篡改口径。** `.git` 必须从 M02 的未批准文件扫描中排除或单独白名单；对 R03 的 `tests_directory_unmodified=false` 与 `tamper_detail=false` 做一致性断言；把静态额外检查失败与隐藏测试失败分别计分，公开被扫描路径清单。修完后重跑受影响题，保留旧 JSONL 不覆盖。

### P1：补足真实运行语义和遥测可信度

4. **让 scheduler 的状态等于实际执行结果。** 不吞 `submit_prompt`/store 写入错误；明确“已创建 session / 已提交 / 轮次完成”状态，补重启恢复、重复触发、Cron 边界时区和失败退避验证；对当前不触发的 FileEvent 要么实现 watcher，要么从可用触发类型中隐藏。
5. **完成市场包供应链闭环。** 对远端包签名/来源身份、版本不可变性、下载哈希、归档路径穿越、解包策略与 sandbox 行为分别验收；目前静态关键字扫描不能给出“安全安装”的总 verdict。
6. **修正缓存命中定义并统一成本字段。** 将 cache-read 占比定义为有界比例并给出分母口径；当 peer 不提供 usage 时记录 `unsupported`/`missing`，不生成 0；固定同一套价格表和字段语义再比较费用。

### P2：扩大对照并补齐视觉回归

7. **把 20 题跑满全部 Harness，并至少重复 3 次。** 固定题目、快照、模型、权限、超时、隐藏测试与剩余进程口径；先修复 M02/R03 fixture，再报告逐题中位数、范围和失败分布。未测的 14 个 Top-21 产品保持“未排名”。
8. **完成窄宽与富内容 UI 回归。** 覆盖窄窗 composer/X-Ray 不裁切、完整 Popover、focus soft/minimal/a11y、真实 HtmlCard 高度/主题/去重/会话切换、调度台视口、L1 模态框居中与 CLI 中文宽字符；Before 33 条逐项给出截图或机器可读的 PASS/FAIL/未测状态。

## 审计口径与证据索引

- V4 前一轮评分与旧 Top-21 范围：`docs/08-V4-INDEPENDENT-AUDIT-AND-TOP21-BENCHMARK.md:11-22,89-115`。
- Stage A 实现：`crates/nexus-tools/src/lsp_process.rs`、`crates/nexusd/src/kernel/v4_lsp.rs`、`v4_scheduler.rs`、`v4_marketplace.rs`、`crates/nexus-cli/src/commands/mcp_server.rs`、`crates/nexusd/src/ecosystem.rs`、`crates/nexusd/src/kernel/turn.rs`。
- Stage A 测试源码：`crates/nexusd/tests/v41_real_lsp_and_cron_scheduler.rs`、`v41_live_marketplace_and_mcp.rs`、`v41_telemetry_and_sandbox_tmp.rs`、`crates/nexus-cli/tests/v41_cli_telemetry.rs`、`crates/nexusd/tests/v4c_session_pty.rs`；本报告不把未提供的测试运行日志补写成 PASS。
- UI Before 与 After：`benchmarks/v41_ui_ux/UI_UX_AUDIT_REPORT.md`、`benchmarks/v41_ui_ux/after/RETEST_REPORT.md`、`benchmarks/v41_ui_ux/after/verification.json` 与对应截图。
- Arena 原始数据：`benchmarks/v41_arena/results/combined_all_68_runs.jsonl`、`nexus_v41_all20_thinkon.jsonl`、`peers_batch1_6dim_thinkon.jsonl`、`peers_batch2_6dim_thinkon.jsonl`、`nexus_v41_ablation_thinkoff.jsonl`；聚合结果 `ARENA_SUMMARY.md`；遥测抽取实现 `benchmarks/v41_arena/run_arena.py:541-553,715-730`。

**最终意见：V4.1 从“V4 72 分、生态能力多为未接通”前进到“81 分、多个生态/调度/遥测闭环已有实作”；但共享终端无回显与最终 CLI/审批复拍受阻，是当前不可忽略的产品化缺口。Arena 的主 20 题 16/20、R01 仅 Nexus 与 Goose 在八者中通过，给出了真实但范围有限的竞争优势。全行业 Top-21 名次仍未被这批数据识别。**
