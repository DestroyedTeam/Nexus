# Nexus V3 实机三维基线报告（`P1..P6` × `H1..H6` × 731 条开源社区真 Issue）与 V4 工程实施计划

> **基线提交**：Nexus V3 `main @ 689b535`（Release 二进制：`nexus` 6.9M、`nexusd` 24M、`nexus-desktop` 15M）  
> **测试日期**：2026-12-05 · **测试环境**：macOS 32 GB RAM / 10-core · 本地 Magpie 网关 `http://127.0.0.1:3425/v1` · 同模 `auto/deepseek-v4.1-flash`  
> **独立审计**：14 轮 10 分钟独立 Scheduler Watchdog（`scheduled-task:fabe64ca-70d1-42f1-b5b4-01b504c38586`）逐字节核验 `0` 偏差、零伪造、零 Mock、零 Antigravity 模型 ID、黄金夹具 SHA-256 不可变与跑前红灯门禁（Run #14 `GREEN` 放行 V4）  
> **配套交互式可视化看板**：[v4-empirical-baseline-dashboard.html](file:///Users/vincentadamnemessis/.t3/projects/nexus/docs/v4-empirical-baseline-dashboard.html)

---

## 一、执行摘要：三大实证结论

1. **内核硬实力断层领先（护城河已实证）**：
   - **极速与轻量**：`Nexus V3` 在 `H1` 实测中（CLI + `nexusd` 整棵进程树）峰值内存仅 **`23.33 / 23.73 MiB`**，相比同模同题的 **`Codex 0.174.0`（`633.41 / 619.50 MiB`）**、**`Claude Code 2.1.337`（`708.98 / 693.58 MiB`）** 和 **`OpenCode v2.4.1`（`1,070.45 / 1,113.25 MiB`）** 轻 **27×–47×**！
   - **高并发吞吐与零泄露**：9-byte UDS 二进制帧达 **`100,443.22 frames/s`**（`nexusd` RSS 恒定 **`13.78 MiB`** / `0.000 MiB/min`）；`FsReadEngine` 1,000 并发读达 **`50,333.67 ops/s`**（P99 `0.788 ms`）；`FsEditCasEngine` 100 并发陈旧哈希写争用 **`20` 成功 / `80` 干净 CAS 拒绝 / `0` 损坏 / `0` 死锁**；UDS、20 轮 PTY、10 轮真实外部 MCP 启停均实现 **FD 增量 `Δ = 0`**。
   - **长上下文记忆与双端并发**：`H4` 20 轮真模型长跑经历第 12 轮 **96.0% 压缩**（`41,353 → 1,663 tokens`，`9,791.31 ms`）后第 20 轮实现 **3/3 逐字红线召回**（Turn 17 `GetSessionCost` 累计缓存读命中 **`72.7%`**）；`H5` 双端并发中途 `Queue`/`Steer`/`/btw`（零污染账本）/`Pin` 全通过，`dual_client_parity.equal = true`（`state_rev=17 == 17`）。

2. **实机实战暴露出 6 条单测从未发现的 V3 真实 P0 缺陷（V4 第一优先级清零）**：
   - **`P0-1` 多项目工作区 CWD 逃逸 + 无头 `awaiting_approval` 静默退出 0**（`H1` `0` diff 根因）：[run.rs:209](file:///Users/vincentadamnemessis/.t3/projects/nexus/crates/nexus-cli/src/commands/run.rs#L209) 发送哈希 `ProjectId` 却未向 `nexusd` 注册 `project_id → root_path`，[ecosystem.rs:3235-3253](file:///Users/vincentadamnemessis/.t3/projects/nexus/crates/nexusd/src/ecosystem.rs#L3235-L3253) 查无此项目后静默回退至 `nexusd` 启动目录；首次 `pty_exec` 触发 `awaiting_approval` 后静默 `exit 0`。
   - **`P0-2` 无进程树防 OOM 看门狗（`P1`）与 `setsid` 脱离进程逃逸泄漏（`P4`）**：`P1` 线性分配器在 `nexus-pty-shim` 内冲到 **`469.72 MiB`** 零预警零干预；`P4` 11 进程 3 层树关闭后 **`1` 个 `setsid` 脱离进程存活逃逸**。
   - **`P0-3` `nexusd` UDS 补帧死锁（`server.rs:565-583`）与 `UpsertAnnotation` 漏回 `new_state_rev`**：客户端以 `(0,0)` 重连时，[server.rs:565-583](file:///Users/vincentadamnemessis/.t3/projects/nexus/crates/nexusd/src/server.rs#L565-L583) 在 reader 协程内同步 `lane.send().await` 导致套接字死锁；`UpsertAnnotation` 递增 `state_rev` 却未在回执返回新版本号导致下一轮撞 `CAS_REVISION_CONFLICT`。
   - **`P0-4` 外部 MCP/ACP 控制面缺失与 Seatbelt 运行时兼容**：`H6` 实测 `nexus acp` 宣告 `streaming: false`、11/11 控制面 RPC 返回 `-32601`、`session/prompt` 不回传完成流、`session/new` 写死 `prj_acp`；`H3` 缺 MCP resource-read 工具挂载与真实公开市场索引；`P3` 暴露 macOS Seatbelt 下 Conda Python 缺 `encodings` 读权限。
   - **`P0-5` Desktop 交互真落盘与流式打标缺口（`H5`）**：[ConversationCanvas.tsx:1223](file:///Users/vincentadamnemessis/.t3/projects/nexus/apps/desktop/src/components/ConversationCanvas.tsx#L1223) `{!msg.streaming}` 阻断流式中途 Pin；[App.tsx:1964](file:///Users/vincentadamnemessis/.t3/projects/nexus/apps/desktop/src/App.tsx#L1964) 逐块 Diff 仅改 React state 未落盘；[App.tsx:2262](file:///Users/vincentadamnemessis/.t3/projects/nexus/apps/desktop/src/App.tsx#L2262) 终端硬编码 `writePtyStdin(1)`。
   - **`P0-6` L2 反自篡改清单未涵盖宿主编排器（`T3 Code`）且单轮事件漏透传 Wire Usage**：`H2` 确认 `Nexus.app`/`Keychain Access` 已硬阻断，但 `T3 Code` 等宿主编排器未纳入 L2 禁区；`turn_completed` 事件未附带单轮 `input/output/cache_read` 用量。

3. **社区 731 条零重叠实时验证真 Issue 指明最高 ROI 差异化战场**：
   - 合并初筛 76 条高赞深度目录（[issues_catalog.json](file:///Users/vincentadamnemessis/.t3/projects/nexus/benchmarks/v4_baseline/community_issues/issues_catalog.json)，~19.5k 👍）与 Watchdog Run #1–#14 补掘的 655 条零重叠真 Issue（[watchdog_audit_log.md](file:///Users/vincentadamnemessis/.t3/projects/nexus/benchmarks/v4_baseline/watchdog_audit_log.md)），覆盖 11 个主流开源 AI Harness 仓库，合计 **731 条实时验证 GitHub Issue**（Run #15 持续巡检已进一步增至 792 条）。
   - 官方手册完全没写的头号用户怒火：**破坏性命令失控（3,492 👍）**、**模型推理/速度旋钮缺失（3,286 👍）**、**TUI 滚屏破坏/闪烁/粘贴污染/IME 冲突（2,400+ 👍）**、**多账号 Profile（1,155 👍）**、**隐私 User-Agent 遥测（1,129 👍）**、**隐藏 Token 暴涨/缓存失效（728+557 👍）**、**SQLite 640 TB/年 SSD 写放大（617 👍）**、**MCP 多账号/OAuth/懒加载/隐形 Unicode 注入（515+495 👍）**、**SSE 流卡死无看门狗（197–277 👍）**、**复合 Shell AST 权限拆分（210 👍）**。

---

## 二、`H1` 四强同模工程竞技场实测明细（`auto/deepseek-v4.1-flash`）

> 原始数据：[h1_h6_results.json](file:///Users/vincentadamnemessis/.t3/projects/nexus/benchmarks/v4_baseline/h_suite/h1_h6_results.json) · [REPORT.md](file:///Users/vincentadamnemessis/.t3/projects/nexus/benchmarks/v4_baseline/h_suite/REPORT.md)  
> 跑前红灯门禁 verified：`H1-A` 4/10 可见失败（6 通过）+ 2/3 隐藏失败（1 通过）；`H1-B` 2/4 `bun test` 失败 + `src/router.ts:24 TS2322`；黄金夹具 SHA-256 跑前跑后 100% 不变；单格硬超时 180s。

| Harness | H1-A (Python 10可见+3隐藏) | H1-A 耗时 | H1-B (TS 4测+`tsc`) | H1-B 耗时 | 峰值进程树 RSS (A / B) | 缓存读命中率 (A / B) | 工具调用 (A / B) | 备注与实证缺陷 |
|---|---|---:|---|---:|---:|---:|---:|---|
| **Codex 0.174.0** | **PASS (13/13)** | **61.00 s** | **PASS (4/4 + `tsc` 0)** | **169.63 s** | `633.41 / 619.50 MiB` | `92.7% / 98.9%` | `16 / 21` | 唯一双题 180s 内全过；`diff` 45/93 行 |
| **Claude Code 2.1.337** | **PASS (13/13)** | `76.08 s` | **FAIL (超时 180.22 s)** | `180.22 s` | `708.98 / 693.58 MiB` | `90.8% / null` | `16 / 20` | 含宿主默认 MCP 内存；`H1-B` 致 `bun test` 卡死 >60s |
| **OpenCode v2.4.1** | **PASS (13/13)** | `117.02 s` | **超时 183.48 s**（补丁 4/4+`tsc` 过） | `183.48 s` | `1,070.45 / 1,113.25 MiB` | `86.6% / 79.6%` | `17 / 16` | 含宿主 MCP 内存超 1.1 GB；超时残留 **6 子进程**（后退出） |
| **Nexus V3** | **FAIL (`0` diff)** | `13.99 s` | **FAIL (`0` diff)** | `19.93 s` | **`23.33 / 23.73 MiB`** | `null`（CLI 侧） | `13 / 19` | **比竞品轻 27×–47×**；败于 `P0-1` CWD 逃逸 + 无头 `awaiting_approval` 静默 `exit 0` |

---

## 三、`P1..P6` 压测与 `H2..H6` 实机全链路实测明细

> 原始数据：[p1_p6_results.json](file:///Users/vincentadamnemessis/.t3/projects/nexus/benchmarks/v4_baseline/p_suite/p1_p6_results.json) · [p_suite/REPORT.md](file:///Users/vincentadamnemessis/.t3/projects/nexus/benchmarks/v4_baseline/p_suite/REPORT.md) · [h1_h6_results.json](file:///Users/vincentadamnemessis/.t3/projects/nexus/benchmarks/v4_baseline/h_suite/h1_h6_results.json)

| 探针 | 状态 | 实测核心指标 | V4 必改项 |
|---|---|---|---|
| **P1 线性 OOM 防护** | 🔴 `GAP_CONFIRMED` | 峰值 **`469.72 MiB`**（500 MiB 保险丝内），无预警无自动杀进程 | 实装 250ms `libproc` 进程树 RSS/斜率看门狗（60% 预警 → 80% `SIGSTOP` → 95% `SIGKILL -pgid`） |
| **P2 高并发读 & CAS 写** | 🟢 `PASS` | `FsReadEngine` 1,000 并发 **`50,333.67 ops/s`**（P99 `0.788 ms`）；UDS 1,000 并发 `9,862.30 ops/s`；100 并发 CAS 写 **`20` 成功 / `80` 冲突 / `0` 损坏**（P99 `28.239 ms`） | 保持 BLAKE3 内容哈希 CAS，并新增 `U+FFFD`/非 UTF-8/CRLF 编码保护 |
| **P3 FD 零泄露浸泡** | 🟢 `PASS` | UDS `23→23→23`（**Δ=0**）；20 轮 PTY `16→18→16`（**Δ=0**）；10 轮外部 MCP `23→27→23`（**Δ=0**） | 修复 Seatbelt 放行 Conda/uv/nvm/Go TLS `Security.framework` 读路径 |
| **P4 进程树孤儿清零** | 🔴 `GAP_CONFIRMED` | 11 进程 3 层树关闭后泄漏 **`1` 个 `setsid` 脱离进程**（事后清零） | 升级跨 PGID/SID 后代 PID 追踪回收 + `RLIMIT_NPROC` |
| **P5 长稳帧吞吐与 RSS** | 🟢 `PASS` | 50,000 真实 9-byte 帧达 **`100,443.22 frames/s`**，`nexusd` RSS 稳在 **`13.78 MiB`**（`0.000 MiB/min`），WAL `635.73 KiB` | 加 `PRAGMA wal_checkpoint(TRUNCATE)` 与写放大上限防 13GB DB 膨胀 |
| **P6 多端并发与双订阅** | 🟡 `PARTIAL` | 8 客户端并发 + 100 控制 RPC P50/P99 **`0.881 / 1.946 ms`**；单 Socket 双会话 `TAG_PTY` `2/2` 送达 | 修复 `server.rs:565-583` 同步补帧死锁 + `attached_session_id` 单入站覆盖 |
| **H2 真模型 + RWI** | 🟡 `PARTIAL` | `computer_use_status`（`38 ms`）/`targets`（`53 ms`）实时成功；`Nexus.app`/`Keychain` 硬拦截 | 将 `T3 Code` 等宿主编排器加入 L2 硬禁区；支持固定签名路径防 TCC 重置 |
| **H3 外部 MCP + 市场** | 🟡 `PARTIAL` | 实时 `mcp__h3fixture__calc_checksum` **`31 ms`** 精确通过；Skill 发现与 Resource 工具缺失；市场无公开索引 | 实装公开 MCP Registry / Smithery / `skills.sh` 搜索引擎 + Resource/Prompt 工具挂载 + 供应链安全审计 |
| **H4 20 轮压缩与召回** | 🟢 `PASS` | **20/20** 轮完成；第 12 轮压缩 **`41,353 → 1,663`**（`9,791.31 ms`）；红线 **3/3 逐字召回**；Turn 17 累计缓存读 **`72.7%`** | 修复 `UpsertAnnotation` 返 `new_state_rev` + 单轮 `turn_completed` 透传用量 + 防顶格 `/compact` 死锁 |
| **H5 双端流式控制** | 🟢 `PASS`（后端） / 🔴（UI） | `39.61 s` 完成 2 轮；`Queue`/`Steer`/`/btw`/`Pin` 全成功；双端 **`state_rev=17 == 17`**；缓存读 `48.7%` | 解除 `!msg.streaming` 打标锁、逐块 Diff 真落盘、多标签 PTY |
| **H6 `nexus acp` 控制面** | 🔴 `GAP_CONFIRMED` | 握手 `3.0–9.4 ms`，但 `streaming: false`、11/11 控制面方法 `-32601`、`session/prompt` 无完成事件、`prj_acp` 写死 | 实装流式 `nexus acp`（`streaming: true` + `session/list`/`load`）+ `nexus mcp-server` 全量控制面 |

---

## 四、V4 工程实施总路线（严格 TDD Red→Green + 独立 Watchdog 持续护航）

基于上述实测证据与 731 条社区真 Issue，V4 按 **4 条完全互斥的并行 Worktree 轨道（Wave 1）** 推进（受当前宿主 Swap 监控，严格控制并发 Cargo 编译数，严禁零 Antigravity 模型 ID 越界）：

- **Track `V4-A` — P0 内核止血 + 防 OOM 进程树看门狗 + 双模 Observer & SSE 看门狗**
  - 修复 `P0-1`（`nexus run` 注册 canonical `workspace_root` + fail-closed + `--permission-mode` + 非零退出码）、`P0-2`（`nexus-pty-shim` 250ms `libproc` 进程树 RSS/斜率看门狗 `60%→80% SIGSTOP→95% SIGKILL` + 跨 PGID/SID 后代回收 + `RLIMIT_NOFILE/NPROC`）、`P0-3`（非阻塞 UDS 补帧防 `server.rs:565-583` 死锁 + `UpsertAnnotation` 返回 `new_state_rev` + 单轮 `turn_completed` 用量）、`P0-6`（L2 禁区纳入 `T3 Code` + 复合 Shell AST 权限拆分 + 破坏性命令自动快照 + 内核硬锁 Plan 只读模式 + `.nexusignore` + Seatbelt Conda/Go TLS）、以及 **5 类 `StuckDetector` + 轻量异步 Observer + SSE 空闲看门狗 + 中断 `tool_use` 账本自愈**。
  - 验收：`P1`/`P4` 转绿 + `H1` **Nexus V4 冲刺 2/2 全通且保持 ~25 MiB 轻量优势** + `T20`/`T26`/`T27`！
- **Track `V4-B` — 控制面 `nexus mcp-server` + 流式 `nexus acp` + 公开生态引擎 + 动态模型选项与缓存断点**
  - 实装 `nexus mcp-server`（Stdio + Streamable HTTP，暴露配置/主题/语言/权限/Skills/MCP/Projects/Sections/Sessions/Worktree/Scheduler 全控制面）+ 100% 流式 `nexus acp`（`streaming: true`、`session/list`/`load`、动态 `reasoning_effort`）；
  - 实装真实公开 MCP Registry + Smithery + GitHub/`skills.sh` 搜索引擎 + `SupplyChainAuditReport`（含隐形 Unicode Tag `U+E0000` 剥离、SHA 钉死、MCP OAuth 2.1 + 预注册 `client_id`、子代理隔离 MCP + 懒加载 `mcp_tool_search`、MCP Resource/Prompt 挂载与 `package_id` Bug 修复）；
  - 实装 **`ModelOptionSchema`** 动态注册表（直读 Magpie/OpenAI `/v1/models`：`reasoning_effort`、`service_tier:"priority"`、`text.verbosity`、`thinking_budget_tokens`）+ 真线缆 Prompt Caching 断点（随工具循环推进 + TTL 降级告警）+ Scheduled Tasks 持久调度引擎。
  - 验收：`T13`/`T14`/`T15`/`T18`/`T21`/`T28` + `H3`/`H6` 全绿！
- **Track `V4-C` — 工具链硬核升级（`apply_patch` / LSP / Worktree / 4 层记忆蒸馏）+ CLI/TUI 体验革新**
  - 字节精确 `apply_patch`（保留 CRLF/LF/BOM/非 UTF-8 编码 + `U+FFFD` 写保护 + `finish_reason=="length"` 写拦截）+ 真实 LSP 诊断池 + 会话级 Git Worktree 与覆盖 Bash 改动的影子 Git `/rewind` + 4 层记忆自动蒸馏与 `nms` 联动 + 实时 Token/USD 硬闸；
  - `nexus-cli` TUI 3 级输出披露（`Compact` 胶囊内联文件名 / `Balanced` / `Verbose Ctrl+O`）+ `ToolIconRegistry` + 主屏防闪烁/滚屏锚定/`CSI ? 2026` + IME/CJK 回车保护 + `OSC 52` 剪贴板 + 动态 OSC 11 明暗重探。
  - 验收：`T19`/`T22`/`T23`/`T24`/`T25`/`T29`！
- **Track `V4-D` — Desktop 旗舰工作台 V4 跃升**
  - 解除 `!msg.streaming` 流式中途打标限制 + Prompt X-Ray 逐层透视 + `html_preview`/`html_render` 内联交互看板 + RPA 截图画廊 + 调度台（Scheduled Tasks Console）+ 逐块 Split Diff 真落盘 + 多标签块化 PTY + 动态模型能力旋钮（含 `reasoning_effort` + `service_tier`）+ 工具/MCP 自定义图标 + 3 级输出披露切换 + `Cmd+V` 贴图 + 可展开编辑粘贴胶囊 + 后台完成通知/提示音。
  - 验收：`T16`/`T17`/`T18`/`T19`/`H5` + Desktop Vitest & Playwright 视觉验收！
