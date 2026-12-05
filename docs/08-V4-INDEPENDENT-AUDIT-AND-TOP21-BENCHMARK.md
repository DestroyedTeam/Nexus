# Nexus V4 独立复评与 Top-21 实测审计

> 审计日：2026-12-05。审计范围：当前仓库源码、指定的原始 JSON、H1 日志与 Git 历史。本文是独立复评，不把产品蓝图、测试通过或自述指标等同于产品成熟度。数字仅取自下列原始记录；未实际对照的产品不伪造名次或分数。

## 结论摘要

**独立总评：72/100（工程内核有显著差异化，Harness 成熟度仍不均衡）**。Nexus V4 在 P1/OOM 看门狗、P4 进程回收、进程资源占用、原生 PTY/Seatbelt、ACP 流式和持久化控制面上确有可验证进步。它已不是“只有蓝图”：P1 在 1.218 秒触发自动杀除且零存活进程，P4 的 11 个标记进程无孤儿；H1-A 通过，H1-B 第三次记载的运行通过，ACP 流式探针通过。

但这还不足以支持“整体领先 Top 21”或“所有计划能力已完成”。原始 H1-B 记录是两次评测失败后第三次通过，最后一次修改了被测 `tests/router.test.ts`；token 用量字段持续为 `null`。公开市场仍为固定离线目录；没有发现真实启动的 `rust-analyzer`/`tsserver` 客户端；调度器的 `RunNow` 是人工触发而非定时触发；MCP 只有 10 个工具和 2 个资源。报告采用“已实现、已测、未证实”三分法，扣除实现表面与完整产品能力之间的差距。

## 一、口径、来源与独立评分

原始 Top-21 看板的六维 V3 值为 **78/52/42/74/48/55**，Top-21 标杆线为 **92/90/88/86/92/85**；十项差距原始当前值为 **12/20/22/25/30/32/35/40/48/95**，并非 V4 分数。维度顺序沿用原看板：**内核与上下文、LSP/沙箱/防 OOM、控制面 MCP/市场、多模态/RWI/富预览、模型旋钮/显隐 UX、性能压测/实战对照**。本次独立 V4 评分为 **84/61/47/84/66/91**，简单平均 **72/100**（四舍五入）；摘要总评亦为 72/100，强调内核兑现度与证据质量，没有另设加权评分。

| 维度 | V3 基线 | Top-21 标杆 | V4 独立分 | 评分依据 |
|---|---:|---:|---:|---|
| 内核与上下文 | 78 | 92 | **84** | 稳定会话/核心执行路径有加分；当前数据不足以证明长上下文/跨会话记忆全面领先。 |
| LSP / 沙箱 / 防 OOM | 52 | 90 | **61** | P1/P4与 Seatbelt 路径有加分；真实外部 LSP 客户端未接通。 |
| 控制面 MCP / 市场 | 42 | 88 | **47** | ACP 流式真实通过；MCP 可用但窄，市场离线，不能视作公开生态接入。 |
| 多模态 / RWI / 富预览 | 74 | 86 | **84** | 后端 RWI/流式与工具路径有基础；没有等同竞品的桌面/多模态端到端审计。 |
| 模型旋钮 / 显隐 UX | 48 | 92 | **66** | Desktop 有丰富会话交互状态；未对完整 UI 做可用性实测，成本/令牌可观测性有明显缺口。 |
| 性能压测 / 实战对照 | 55 | 85 | **91** | P1/P4及低资源 H1-A 有明显增益；同模覆盖与重复不足，谨慎加分。 |

原始看板把“Rust 轻量化 + RWI + 2PC + Vault”列为当前 95/100 并高于标杆 72。该数字来自蓝图口径，不是这轮复测结论；本报告没有把单项护城河分数照搬到总体评分。

### 十项差距的独立更新分

以下“原值”逐项沿用原看板的当前分；“V4复评”是本次独立判断（非原始实测量表），突出只实现一段时的扣分。项序/原值：OOM/Observer 12，公开市场 20，MCP+ACP 22，缓存+真 LSP 25，模型旋钮 30，披露/图标 32，调度/HTML 35，性能/真实对照 40，Worktree/apply_patch/记忆 UI 48，Rust/RWI/2PC/Vault 95。

| 差距项 | 原值 | V4复评 | 加分与扣分理由 |
|---|---:|---:|---|
| OOM / Observer | 12 | **76** | P1 自动杀除与 P4 回收实测显著加分；Observer 不能由这两项证明全面完成，按实现/覆盖范围扣分。 |
| 公开市场 | 20 | **24** | 有目录搜索与安装/审计结构；固定目录，无线上实时搜索或公开索引，几乎未消除核心差距。 |
| MCP + ACP | 22 | **65** | ACP 流式/会话探针通过；MCP Server 实有 10 工具、2 resources，但不是完整配置/生态控制面，首两轮探针失败。 |
| 缓存 + 真 LSP | 25 | **39** | 有能力接口/语法索引基础；未见真实 LSP 子进程/客户端；本轮 CLI token/cached 字段均空，无法评缓存改进。 |
| 模型旋钮 | 30 | **58** | Desktop 接口有动态能力读取和 reasoning/service-tier/verbosity 控件状态；现场 JSON `list_model_capabilities` 曾失败，不能按全链路完成计。 |
| 披露 / 图标 | 32 | **62** | Desktop 组件持有披露状态、工具图标状态；这不代表跨端完整与可访问性已验收。 |
| 调度 / HTML | 35 | **44** | 任务可持久化、列出、删除和手动启动；无自动触发器证据，不等于 schedule；看板的 HTML 呈现不是产品内 HTML 工具验收。 |
| 性能 / 真实对照 | 40 | **72** | 轻量及进程探针有实测；混合同一题不同批次，覆盖面与统计重复不足，不能宣称普遍胜过竞品。 |
| Worktree / apply_patch / 记忆 UI | 48 | **53** | 当前变更涉及多项 V4 功能，但指定 H1 记录不能证明整组用户工作流成熟，尤其未独立验证 Desktop 落盘/回滚。 |
| Rust / RWI / 2PC / Vault | 95 | **82** | Rust 与 Seatbelt/控制面等有源码支撑；95 属原看板自评，不由单项代码抽查直接推出，也不是竞品总体对比。 |

## 二、原始实验核验

### P1、P3、P4

- **P1：PASS。** `p1_p3_p4_v4_results.json` 记载自动杀除 `1.218s`，峰值 `ps RSS 219.34 MiB`、watchdog footprint `211.44 MiB`，四个事件依次为 warning60、paused80、paused80、killed95；自动终止后与清理后存活者均为 0。分配器目标 450 MiB、配置上限 256 MiB，不能把“450 MiB 目标”说成达到后才触发。基线 P1 曾到 469.72 MiB 且无自主终止。
- **P3：PASS（指定的 PTY 子项）。** 20 次 PTY 循环 fd `17 → 21 → 17`，稳定后增量 0。它不等于原计划中所有 fd/外部 MCP 场景都已重跑。
- **P4：PASS。** 11 个标记进程，detached escapee 为 false，泄漏/清理后 orphan 数均为 0。V3 基线曾有 1 个 `setsid` 脱离进程在关闭后存活；两个版本的测试结果不可泛化为所有恶意进程图。

### H1：结果表与失败重试

V3 基线 `docs/07` 与原始 `h1_h6_results.json`：Codex H1-A 13/13（61.00s，633.41 MiB），H1-B 4/4+tsc（169.63s，619.50 MiB）；Claude H1-A 13/13（76.08s，708.98 MiB），H1-B 180.22s 超时；OpenCode H1-A 13/13（117.02s，1,070.45 MiB），H1-B 183.48s 超时（补丁与类型检查通过但残留过 6 个子进程，后退出）；Nexus V3 两题均 0 diff（13.99/19.93s，23.33/23.73 MiB）。峰值为进程树 RSS。

V4 Nexus `v4_nexus_h1_h6.json`：H1-A 13/13 通过，69.38s、85.41 MiB，34 次工具调用，43 行 diff；H1-B 92.13s，评测失败（测试退出 1、tsc 退出 1，`src/router.ts(24,5)` TS2322），30.11 MiB、32 调用。`v4_nexus_h1b_and_h6.json`：H1-B 再失败，90.20s，测试和类型检查同样未过，24.64 MiB、20 调用。`v4_nexus_h1b_and_h6_r2.json`：H1-B 通过，163.07s、263.22 MiB、48 调用；测试 4/4、tsc 退出 0，54 行 diff。故不是“V4 首次即胜”：最终一次才成功，耗时接近 180 秒门槛，RSS 也明显高于前两次记录。

用户提供的额外运行史称前两次还遇到 8 步上限与 45 秒 idle timeout、第三次设为 120 秒；当前 runner 确认使用 `--idle-timeout-ms 120000`，近期提交标题也记有 max supersteps 提高至 32。但**指定三份 JSON 只记录上述三次结果，不记录早先 8 步/45 秒运行**，不能把它们冒充 JSON 证据。应将前置失败视为未入本轮 JSON 的运行史，而不是把 92.13/90.20 秒失败误写成超时。

### H1-B 测试文件改动：重要公平性瑕疵

`h1_logs/nexus_v4_b.stdout` 的 `staged_diff_batch` 对 `tests/router.test.ts` 改了一行：将 `void next().then(() => { throw err; });` 改为 `next().then(() => { throw err; })`。V4 r2 JSON 的 numstat 明确列 `1 1 tests/router.test.ts`。Aider 的 H1-B 记录也改了同一测试文件一行，理由同属使 rejection 被测试器观察；因此不是 Nexus 独有行为，但这仍削弱“只修产品代码”的预设公平性。测试本身是被测仓库的 oracle，修改测试后通过应标为**测试+实现共同变更后通过**，不能与不改测试的 Codex/Pi/Goose 等同地计分。需固定竞品任务明示允许修测试、单独报告测试变更、由盲审者判断是否保持断言强度；本次综合分对此扣分。

### peers 与 token 观测

`v4_peers_h1.json` 的同批记录：Pi H1-A 通过 56.03s/258.41 MiB，input/output/cached=`75,363/44,596/672,256`；Pi H1-B 超过 180.15s（尽管测试/类型检查通过）。Goose H1-A 通过 54.30s/308.19 MiB，`552,571/7,528/0`；H1-B 180.22s 超时、437.67 MiB且留有 3 个子进程（测试、类型检查和 diff 已过）。Aider H1-A 72.63s/319.86 MiB，H1-B 51.91s/275.23 MiB，后者同样修改一行测试。八列参照组因此是：Nexus V4、Codex、Claude Code、OpenCode、Pi、Goose、Aider、Nexus V3；但非所有工具都在同一个 JSON 批次、相同题目/运行策略下，结果只做描述性对照，不做因果排名。

Nexus 三份 H1 记录的 `input_tokens`、`output_tokens`、`cached_tokens` 全为 `null`，不是零。可能原因只能定位到该执行/记录链路未提供字段；现有材料不足以断言模型实际没有 token 或缓存。Pi 的同模记录明确返回 token/cache 数，证明测量接口至少对部分 CLI 可用。Nexus 因缺失用量计量，无法比较成本、缓存命中率或 token 效率，是重要的产品可观测性与对照评测缺陷。

### H6 ACP/MCP

ACP 三次 JSON 探针均显示 `streaming:true`、sessions true，初始化约 3.17–3.67ms；prompt 约 1.37–1.45s，并收到了 6、6、7 次 stream update。最新一次还显示 session list；这验证了指定探针，不等于全量 ACP 规范互操作认证。MCP 探针三次均报告 10 工具；前两次分别因 `list_model_capabilities`、`config_get` 失败而整体失败；r2 中 `config_get` 与 `project_list` 通过、两个 L2 secret 绕过检查被阻断，整体通过。不可只引用最新绿灯而省略两次失败。

## 三、源码深抽查与实用取舍

- **市场不是实时公开市场。** `crates/nexusd/src/kernel/v4_marketplace.rs:70-132` 固定常量目录仅 5 项，search 是内存筛选、无网络抓取。另一 `crates/nexus-mcp/src/builtin/marketplace.rs:218-288` 的默认后端是内存种子目录。供应链扫描在 `:153-204` 是对字符串/命令等的规则扫描，可作为提醒，不能证明远端包真实来源、运行行为或整体安全。原计划的 Registry/Smithery/skills.sh 接入未兑现。
- **LSP 尚非真实语言服务器。** `crates/nexus-tools/src/code_intel.rs:82-93,147-189` 是可注册客户端接口/引擎；`:199-272` 的符号路径以 `syn` AST/结构扫描为主，诊断通过显式注册的 warm client。单测使用 `FastMockLsp`/`rust-analyzer-mock`（`crates/nexus-tools/src/lib.rs:260-343`）。`ecosystem.rs:2616-2662` 调用时新建引擎且未见外部进程启动/默认 client。未发现启动 `rust-analyzer` 或 `tsserver` 的源码路径；把它说成真 LSP 闭环不成立。
- **PTY/OOM 是真实内核路径。** `crates/nexus-pty-shim/src/shim.rs:149-205,542-565` 创建操作系统 PTY、执行进程树资源采样和阈值动作；`crates/nexusd/src/ecosystem.rs:2662-2756` 的 `pty_exec` 通过 `PtyShimClient::call(Spawn)`，具备默认沙箱/Seatbelt 传递路径。这是本次最扎实的亮点之一；然而抽查不覆盖全部工具、MCP 和宿主行为，报告不把“全程 Seatbelt”外推为所有竞品与场景统一条件。
- **定时器只是 CRUD+手动启动。** `v4_scheduler.rs:12-33,49-145` 持久化 JSON 任务，提供 upsert/list/delete/RunNow；RunNow 新建会话并返回 started，没有观察到 cron/interval/文件事件调度器。UI 上出现 Scheduled Tasks 不等于具备无人值守调度。
- **控制面写入设计谨慎但边界有限。** `v4_control_plane.rs:34-59` 采用临时文件、fsync、rename、目录 fsync，体现单记录耐久写；不能描述为覆盖整个应用的数据库级原子事务。
- **计划与桌面能力并非都属 V4 新增。** `v3_plan.rs:1-4,31-69` 明确是 V3 结构化计划；JSON Schema 仅实现 type/required/properties/items/enum/additionalProperties 子集（`:271-284`）。`ConversationCanvas.tsx:366+` 有队列、计划、权限、工具轨迹和模型选项状态，证明交互面存在，不证明端到端体验全部成熟。
- **MCP 实用但范围有限。** `nexus-cli/src/commands/mcp_server.rs:9-74` 有 stdio JSON-RPC MCP，当前固定 10 工具、2 resources，`listChanged=false`。ACP 在 `acp.rs:33-103,326,338` 有 JSON-RPC framing 和语义流更新，是真实可用的互操作基础；不等于“全控制面 MCP”。

### 对照优势、短板与未测工具

Nexus 的可证绝对优势是 native Rust 小型服务/进程管理、P1 在约 1.2 秒触发防护、P4 探针零孤儿、P3 PTY 稳态 fd 回归为零、ACP 确有流式事件以及可用的 MCP stdio 服务。这些对资源受限和本地受控执行很有价值。Codex 在既有 H1 基线以 633.41/619.50 MiB完成双题；Claude/OpenCode/Pi/Goose/Aider 的具体强弱各受超时、残留进程、任务/批次差异影响。Nexus 不能只凭“低 RSS”宣称模型工作更强：第一次 H1-B失败/重试，最终最高 263.22 MiB；缺 token 计量；最后一次改了测试。Codex 是本次基线的完成度强参照，Pi/Aider 在部分实战更快，OpenCode/Goose 的 H1-B 超时/残留需同时计入，不宜挑单一指标下结论。

本机已安装的 Gemini、Amp、Kiro、Cursor、Zed 未出现在指定原始对照 JSON。独立审计只能说：当前冻结夹具、同模、同任务环境没有记录它们的实测运行，无法假定其版本/驱动参数、模型接入、工具权限或计量接口与其余参照一致；安装状态不等于同模可测，也不能补写虚构结果。V4 单模竞技场当前可复核的记录集中于少量 CLI；不应声称“Top 21 已同模逐家实测”。

## 四、Top-21 独立矩阵：真实差距变化

矩阵按原始 21 项名单。状态：“有变化”仅表示本轮源码/探针有直接证据，“差距仍在”不代表产品不可用，“未同模”即无本轮原始竞赛证据。V3→V4描述是能力变化，不是同量表分数。

| # | Harness | 类型 | V3 → V4 可证差距变化 | 复评状态 |
|---:|---|---|---|---|
| 1 | Claude Code | CLI | V3 对照 H1-A 通过、H1-B 超时；V4 有轻量/安全能力增量，但不能替代其终端与工作流深度。 | 有对照；差距仍在 |
| 2 | OpenAI Codex | CLI/桌面 | V3 双题均通过；V4 有进程树保护与 ACP/MCP 加分，但 Codex 在 H1 可复现完成度更强。 | 有对照；有反超项 |
| 3 | OpenCode | CLI/开源 | V3 H1-A 通过、B超时且有残留；V4 市场仍静态、真 LSP 缺失，核心生态/LSP 差距未补。 | 有对照；差距仍在 |
| 4 | Gemini CLI | CLI/云端 | V3 文档列为 1M 上下文/Search/检查点标杆；本轮未同模。 | 本机已安装，未同模 |
| 5 | Aider | CLI/开源 | 本轮 A/B 都有记录；H1-B 快但改了测试文件。V4 的内核控制更强，编码效率优势未证。 | 有对照；公平性注意 |
| 6 | Pi / omp | CLI/开源 | Pi A 通过且 token/cache 可见，B超时；V4 缺 token 计量且场景覆盖较少。 | 有对照；差距仍在 |
| 7 | Antigravity | IDE/云端 | V3 蓝图列 Observer/浏览器闭环差距；本轮未对照，也未有相等条件实测。 | 未同模 |
| 8 | T3 Code | IDE/编排 | V4 ACP/MCP 是新增可连基础；MCP 能力窄且有前两次失败，非 T3 原生能力等价。 | 部分互操作探针 |
| 9 | Cursor | IDE/桌面 | V3 指出逐块 Diff 落盘/Shadow Workspace 差距；本轮未对照，不能将 Desktop UI 状态当成追平。 | 本机已安装，未同模 |
| 10 | Windsurf | IDE/桌面 | V3 指出自动记忆、Workflows、App Preview差距；本轮无源码/运行对照消除证据。 | 未同模 |
| 11 | Kiro | IDE/桌面 | Spec 驱动与文件事件 Hooks 的 V3 差距仍未由本轮证明解决。 | 本机已安装，未同模 |
| 12 | Trae SOLO | IDE/桌面 | 自定义子代理角色、跨端续接均无本轮可比验证。 | 未同模 |
| 13 | Zed Agent Panel | IDE/Rust | ACP 流式探针缩小协议连接差距；Profiles/编辑器内体验未作同模验证。 | 本机已安装，部分变化 |
| 14 | Cline | IDE/开源 | Plan/Act、Shadow Git 等 V3差距没有本轮同模证据。 | 未同模 |
| 15 | Roo Code | IDE/开源 | Boomerang/Custom Modes/语义索引无本轮同模证据。 | 未同模 |
| 16 | Amp | CLI/云端 | Oracle顾问等 V3差距没有本轮同模实证。 | 本机已安装，未同模 |
| 17 | Goose | CLI/开源 | A通过；B超时且残留3子进程；V4资源内核有明确优势，但本轮最终B的公平对照不足。 | 有对照；差距仍在 |
| 18 | Warp / Oz | 终端/云端 | V3称 CLI有OSC语义块、Desktop PTY差距；本轮未验证块级交互改善。 | 未同模 |
| 19 | OpenHands / Devin | 云端/容器 | StuckDetector、安全分析与沙箱事件流差距无本轮同模证据。 | 未同模 |
| 20 | GitHub Copilot Coding Agent | 云端/IDE | PR异步闭环差距未在本轮证实解决。 | 未同模 |
| 21 | Continue.dev | IDE/开源 | 配置块/上下文提供器差距未在本轮证实解决。 | 未同模 |

## 五、红黑榜与 V4.1 务实优先级

**黑榜/确切加分：** P1 监控/自动终止有具象的时序与零存活证据；P4 对 `setsid` 脱离者的该场景回收通过；P3稳定 fd 回归为 0；Seatbelt 可由真实 PTY 执行路径传递；ACP stream update 实测有效；原子文件持久化设计有源码实现。

**红榜/必须扣分：** H1-B 要第三次才通过，且改变测试 oracle；Nexus token/cached 计量全为空；首两次 MCP probe 失败；公开市场本质静态本机目录；没有发现外部 LSP 真客户端；调度器缺自动触发；MCP 覆盖窄；供应链安全是启发式扫描而非行为验证；三份 H1 JSON以外的“8步/45秒”失败不应混入原始证据；“全程 Seatbelt”“Top21领先”“全面完成”等绝对表述超出本轮证据。

**V4.1 排序建议：**
1. **固定竞赛公正性与可复现性**：永久冻结题目/测试；各次运行记录完整配置与所有失败；测试文件改动单列并由独立审核确认断言未被放松；至少重复若干次，报告中位数与波动。
2. **补齐 token/成本遥测**：同一运行记录原生 input/output/cache usage，字段缺失显式标示“不支持/采集失败”，不可留作无解释 `null`。
3. **完成真实 LSP**：启动和管理外部服务器生命周期、协议诊断回流、错误路径与版本隔离，做 rust/ts 冷启和真实错误自愈测试。
4. **实现真实公开市场**：实时来源、来源/版本/哈希、超时/离线策略、签名/供应链校验，区分“搜索”“安装”“安全审查”。
5. **自动化调度与可审计 MCP**：持久化计划/触发器/重启恢复/执行结果；扩展工具目录但坚持最小权限，完整测全部工具/资源/错误状态。
6. **扩大跨产品同模矩阵**：加入本机已安装工具的版本、同工作树快照、同题、任务权限、启动时/结束时资源、超时和残留统一规则；至少 3 次运行并公开所有原始记录。

## 六、证据清单与边界

一手基线：`docs/06-TOP21-HARNESS-BENCHMARK-AND-V4-BLUEPRINT.md`、`docs/07-V3-EMPIRICAL-BASELINE-AND-V4-EXECUTION-PLAN.md`、`docs/v4-top21-harness-dashboard.html`。一手数据：指定的 V3 P/H JSON 与 `benchmarks/v4_post/{p1_p3_p4_v4_results.json,v4_nexus_h1_h6.json,v4_nexus_h1b_and_h6.json,v4_nexus_h1b_and_h6_r2.json,v4_peers_h1.json}` 及 `h1_logs/`。源码抽查：`crates/nexus-pty-shim/src/shim.rs`、`crates/nexusd/src/kernel/{v4_control_plane.rs,v4_marketplace.rs,v4_scheduler.rs,v3_plan.rs}`、`crates/nexusd/src/ecosystem.rs`、`crates/nexus-cli/src/commands/{acp.rs,mcp_server.rs}`、`crates/nexus-tools/src/`、`apps/desktop/src/components/ConversationCanvas.tsx`。

当前 `git diff --stat 935f49b..HEAD` 为 **55 files changed, 5430 insertions(+), 360 deletions(-)**，含 crates、apps、benchmarks，不是冻结测试期间“零字节代码改动”的状态。冻结红测提交 `935f49b` 之后确有后续 V4 变更；这不能证明黄金 fixture 被改，因为原始 H1 JSON 仍记 `golden_fixture_sha256_verified=true`，但也不能将“测试夹具哈希不变”错误表达为“整个代码仓零差异”。本次没有改动任何 `crates/`、`apps/` 或 `benchmarks/` 文件。
