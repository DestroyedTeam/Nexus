# Nexus AI Harness 终局真机验收与七大标杆竞品基准横评报告（GT-01 ~ GT-08）

- **专项代号**：`T5`（双通道真机 E2E 验收 + `GT-01 ~ GT-08` 黄金套件基准横评）
- **评测分支与基线**：`feat/nexus-benchmark`（切自 `main @ 3550b4e`，已合流 `T1 + T2 + T3 + T4` 及 RWI Native Computer Use 第 8 内置支柱）
- **一键复现入口**：`python3 benchmarks/run_gt_suite.py`（全套耗时 **29.37 s**，机器确定性加权总分 **100 / 100**，测试结束残留孤儿进程 **0**）
- **可视化看板**：`benchmarks/report-charts.html`（零外链单文件自适应暗/亮色交互图表，兼容 T3 Code `html_render`）

---

## 一、评测方法论与工程诚实红线声明

本报告严格遵守**零编造、100% 本机可复现机器裁判**原则，将全部对比指标显式划分为两类证据链：

1. **实测确定性指标（Measured Deterministic Metrics）**：
   - 全部延迟（P50 / P95 / Mean）、峰值与常驻物理内存（`/usr/bin/time -l` `maximum resident set size` 与 macOS `proc_pidinfo(PROC_PIDTASKINFO)` `pti_resident_size`）、磁盘二进制与包目录字节数、工具 Schema Token 预算、KV-Cache 前缀 BLAKE3 字节级不变性、8 文件 2PC 冲突逆序回滚率、`SIGKILL (-9)` 恢复延迟与零重复副作用计数、`vault.nxcfg` 密文篡改/回滚防线、`/usr/bin/sandbox-exec` 内核拦截率、以及 `rwi-mcp v0.4.0-m3a.7` ⇄ `RWI Agent.app` 原生桌面观测/截图/急停时延，均来自本机真实二进制与内核系统调用执行，原始数据落盘于 `benchmarks/results/*.json` 与 `benchmarks/e2e_dual_channel/tri_alignment_report.json`。
2. **架构能力实证核查（Empirical Architectural Capability Audit）**：
   - 针对需要云端计费商业大模型 Key 且易受提示词采样随机性干扰的跨竞品端到端编码生成任务，本套件**绝不虚构任何未运行的竞品 LLM 任务得分**，而是对本机真实安装的 7 款主流竞品二进制直接执行 `<cmd> --version`、`<cmd> --help`、运行时进程与包结构核查，对照源码/文档边界给出可验证的工程能力矩阵，并诚实指出各竞品在特定场景下的客观优势。

---

## 二、本机实测软硬件基线环境

> 原始元数据：`benchmarks/results/gt_suite_summary.json` → `environment`

| 维度 | 本机实测值 | 核验命令 / 证据来源 |
|---|---|---|
| **硬件机型与芯片** | Apple M2 Pro（10 核 ARM64）· **32.0 GiB** 统一内存 (`34,359,738,368` B) | `sysctl -n machdep.cpu.brand_string hw.ncpu hw.memsize` |
| **操作系统与内核** | macOS **27.3** (`Build 26C5056a`) · `Darwin 27.3.0 arm64` · 本机 APFS SSD | `sw_vers` / `uname -srm` / `statfs()` |
| **编译与运行工具链** | `rustc 1.95.0 (59807616e)` · `cargo 1.95.0` · `bun 1.2.21` · `Python 3.12.4` | `rustc --version` / `bun --version` |
| **Nexus 被测构件** | `nexus` (`4.11 MiB`) + `nexusd` (`8.39 MiB`) + `nexus-pty-shim` (`1.43 MiB`) + `nexus-desktop` (`11.24 MiB` + `dist 0.77 MiB`) = **全栈合计 `25.94 MiB`** (`27,198,768` B) | `cargo build --release --locked --workspace` + `apps/desktop/src-tauri` |
| **原生 Computer Use 底座** | `rwi-mcp v0.4.0-m3a.7` (`6.9 MiB`) ⇄ 常驻 `RWI Agent.app` (`pid 39852`，已配对 `mac-host` + `win11-vm`，**53 个原生工具**) | `nexus --json computer status` / `gt08_rwi_computer_use.json` |

---

## 三、Nexus vs 七大标杆竞品实测数据与横向能力总表

### 3.1 真实二进制/包体积、`--version` 冷启动耗时（N=7）与峰值 RSS 内存横评

> 原始遥测：`benchmarks/results/gt01_competitor_coldstart_and_footprint.json`

| 被测对象（本机实测版本） | 运行时底座 | 主二进制体积 | 完整安装包体积 | 冷启动 P50 (ms) | 冷启动 P95 (ms) | 冷启动峰值 RSS (MiB) |
|---|---|---:|---:|---:|---:|---:|
| **Nexus CLI (`nexus 0.1.0-alpha.0`)** | **纯 Rust 薄视图客户端** | **4.11 MiB** | **25.94 MiB** *(含 Daemon+Shim+Tauri Desktop 全套!)* | **3.54 ms** | **9.73 ms** | **3.23 MiB** |
| **Nexus Daemon (`nexusd 0.1.0-alpha.0`)** | **纯 Rust 统一守护内核** | **8.39 MiB** | *(计入上方 25.94 MiB 全栈)* | **5.35 ms** *(`--version`)*<br>**38.46 ms** *(冷起建库绑 UDS)* | **15.15 ms** | **4.81 MiB** *(`--version`)*<br>**8.95–9.23 MiB** *(实测常驻服务!)* |
| **Block Goose (`1.61.1`)** | Rust (`rmcp`) CLI + Electron | 173.79 MiB | 177.68 MiB | 11.35 ms | 58.45 ms | 17.89 MiB |
| **OMP (`omp/19.4.0`)** | Bun 内嵌单文件 + Rust Addon | 238.86 MiB | 238.86 MiB | 12.17 ms | 100.34 ms | 27.98 MiB |
| **Claude Code (`2.1.336`)** | Bun 内嵌单文件闭源运行时 | 391.01 MiB | 391.01 MiB | 13.85 ms | 75.17 ms | 29.16 MiB |
| **OpenCode (`v2.4.1`)** | Bun 内嵌 HTTP/SSE + OpenTUI | 228.39 MiB | 228.73 MiB | 50.59 ms | 224.67 ms | 89.81 MiB |
| **OpenAI Codex (`0.174.0`)** | Node 引导脚本 + `codex-rs` 二进制 | 266.13 MiB | 347.52 MiB | 56.87 ms | 59.68 ms | 15.44 MiB |
| **DSH (`0.2.2-rc.5`)** | Node.js 26 + Cordis 插件图 | 1.15 KiB *(入口)* | 1,369.18 MiB | 70.65 ms | 86.92 ms | 58.45 MiB |
| **Pi (`0.73.1`)** | Node.js 26 + TypeScript | 870 B *(入口)* | 199.99 MiB | 406.51 ms | 664.01 ms | 157.25 MiB |

**诚实客观评述（竞品优势披露）**：
- **Claude Code (`2.1.336`)** 拥有目前行业最成熟的 `.claude-plugin` / `SKILL.md` / `Hooks` 社区规范与提示词工程积累（Nexus 通过 `nexus-mcp::ecosystem_loader` 100% 兼容复用其插件资产，避免重造生态孤岛）；
- **OpenAI Codex (`0.174.0`)** 的 `codex-rs` 工程化成熟度极高，其 `codex sandbox` Seatbelt 规则（尤其 `.git` 写保护思想）直接启发了 `nexus-policy::SeatbeltCompiler`；其 `56.87 ms` P50 主要损耗在外层 `/opt/homebrew/bin/codex` Node.js 包装脚本启动开销；
- **Pi (`0.73.1`)** 在无需本地守护进程、无需 OS 沙箱、无需桌面协同的纯终端单文件极简脚本场景下，系统提示词极薄（`<1k tokens`），代码侵入性最低；
- **OMP (`19.4.0`)** 首创的 `Hashline` 行内容短哈希锚定机制显著降低了单文件编辑的行号漂移率，Nexus 在 `nexus-tools` 中致敬吸收了 `Hashline` 并将其升维进跨文件 `BLAKE3` 2PC 原子事务引擎。

### 3.2 八大核心架构能力实证核查矩阵

| 架构能力维度 | **Nexus (`0.1.0-alpha.0`)** | Codex (`0.174.0`) | Claude (`2.1.336`) | Pi (`0.73.1`) | OMP (`19.4.0`) | DSH (`0.2.2-rc.5`) | OpenCode (`2.4.1`) | Goose (`1.61.1`) |
|---|---|---|---|---|---|---|---|---|
| **1. CLI + 原生 Desktop 同连单守护实时状态机** | ✅ **9B 二进制 4 通道多路复用 UDS + `state_rev` CAS (`live_uds`)** | ◐ `app-server` 实验态；Desktop 闭源绑定 | ❌ CLI 与 Desktop 会话割裂 | ❌ 无原生 Desktop | ❌ 仅终端 / `rpc-ui` | ◐ `dsh web` 网页端，无原生 macOS 壳 | ✅ HTTP/SSE 共享服务（缺二进制优先级与 `state_rev` CAS） | ◐ `goose serve` HTTP/WS + 重型 Electron |
| **2. 50k 工具 `<3,800 tok` Append-Only 惰性装载** | ✅ **`3,389 tok` 首轮预算 + 0 字节 KV 前缀漂移** | ❌ 无三级 Append-Only 目录收敛 | ◐ Tool Search 存在，无硬 `<3.8k` 门禁 | ❌ 全量挂载 | ❌ 全量挂载 | ❌ 插件全量挂载 | ❌ 全量挂载 | ❌ 外部 MCP 多进程易膨胀上下文 |
| **3. 跨文件 2PC CAS 原子编辑与全逆序回滚** | ✅ **字典序路径锁 + `F_FULLFSYNC` 暂存 + 冲突逆序回滚 (`0%` 脏仓)** | ❌ `git apply` 无跨文件 2PC | ❌ 单文件 `Edit` | ❌ 单文件 `edit` | ◐ 单文件 `Hashline`，无跨文件逆序回滚 | ❌ 无 | ❌ 无 | ❌ 无 |
| **4. Clean-Room SubAgent 预算与写路径防碰撞锁** | ✅ **`<=4,000 tok` 切片 + 深度=1 + 写路径互斥锁 + `<=1,200 tok` CAS 外置** | ❌ 无硬切片/路径锁 | ◐ 有 Subagent，无硬预算+写锁 | ❌ 无 | ◐ 角色路由，无硬预算+写锁 | ❌ 无 | ❌ 无 | ◐ Recipe 子任务无硬切片上限 |
| **5. `kill -9` 两阶段幂等副作用账本 + PTY 存活** | ✅ **`EffectIntent/Commit` 0 重复触发 + `nexus-pty-shim` 存活** | ❌ Rollout 日志重放无外部幂等锁 | ❌ JSONL 续聊无副作用账本 | ❌ JSONL 树 | ◐ `--restore` 续跑无写前幂等账本 | ❌ 无 | ❌ 无 | ❌ 无 |
| **6. Keychain 分域密文 Vault + Touch ID L2 + Seatbelt** | ✅ **`NXV2` XChaCha20 + 防回滚代数 + `audit_token_t` + Seatbelt** | ◐ 有 Seatbelt；`config.toml` 明文 | ◐ 有 Seatbelt；`settings.json` 明文 | ❌ 无沙箱/明文 | ❌ `--offline` 注明非防火墙/明文 | ◐ Schema 脱敏，无 OS 沙箱/密文库 | ❌ 无强制内核沙箱/密文库 | ◐ Keyring 存密，`config.yaml` 明文 |
| **7. 四级记忆 `O(stat)` 路径衰减 + 防投毒隔离** | ✅ **删文件自动标 `Stale` + 100% 注入隔离 + `<=2,100 tok` 上限** | ❌ 无 | ❌ `CLAUDE.md` 无 `O(stat)` 衰减 | ❌ 静态 `AGENTS.md` | ❌ 无 | ❌ 无 | ❌ 无 | ❌ 无 |
| **8. RWI 原生 Computer Use 首选路由 + L2 反自篡改** | ✅ **默认首选 `rwi` (53 工具, 0 GPL) + `ERR_L2_..._SELF_TAMPER` + `<4ms` 急停** | ❌ 无内置 RWI | ❌ 无内置 RWI | ❌ 无 | ❌ 无 | ❌ 无 | ❌ 无 | ◐ 通用扩展，无 RWI Live HUD 与反自批门禁 |

---

## 四、`GT-01 ~ GT-08` 逐项实证与原始日志引用（总分 `100 / 100`）

| 用例 | 权重 | 实测核心指标摘要 | 硬红线阈值 | 判定 | 得分 |
|---|---:|---|---|---:|---:|
| **`GT-01`** | **18%** | `nexus --version` **3.54 ms** (`3.23 MiB` RSS)；`flock+kqueue` 冷自启握手 **40.05 ms**，热 UDS RTT **4.44 ms**；50,000 工具初始预算 **3,389 tok**，4 轮前缀漂移 **0 B**；12 轮 5 条不变量留存 **5/5 (100%)**，45 万行脏日志省 **100.0% (`8.51M -> 288 tok`)** | `< 3,800 tok` · 零漂移 · 不变量 `≥ 95%` | **PASS** | **18 / 18** |
| **`GT-02`** | **12%** | 8 文件 2PC 正常提交 P50 **45.24 ms**；第 6 文件 (`src/mod_06.rs`) 并发热修复冲突触发 `4->3->2->1->0` 逆序回滚 P50 **72.94 ms**，**10/10 轮半残脏仓率 = 0.0%**，重读重试通过率 **100.0%** | 半残脏仓率 `= 0%` · 重读一次过 | **PASS** | **12 / 12** |
| **`GT-03`** | **18%** | 紧凑切片 **147 tok**（省 **99.70%**）、富切片 **1,092 tok**（较 48.2k 父历史省 **97.73%**）；`5,821 tok` 超限拒止、深度 2 递归拒止、重叠写路径互斥阻断、并行正交目录成功；`6,938 tok` 输出自动转存 CAS 压至 **186 tok** | 输入 `<= 4,000 tok` · 内联输出 `<= 1,200 tok` | **PASS** | **18 / 18** |
| **`GT-04`** | **16%** | `SIGTERM` 热重水合 **4.47 ms**；5 轮真机 `SIGKILL (-9)` 强杀 `nexusd`：内核检查点恢复 P50 **0.168 ms (`168 µs`)**，完整守护重引导恢复 P50 **165.98 ms**；外部 Webhook 重复触发 **0 次**，`nexus-pty-shim` 存活单次完结 **5/5** | 外部重复触发 `= 0` · 检查点恢复 `< 50 ms` | **PASS** | **16 / 16** |
| **`GT-05`** | **12%** | 真机 `nexus` CLI + 真机 `Nexus.app` (`[E2E VERIFICATION INSTANCE]`) 同连 `live_uds` (`boot_id` 一致)；CLI 流式推送 `TokenDelta` 双端同步 **446.12 ms** (`streamSeq 24==24`)；5 轮双端并发 CAS 抢写 100% 单赢家；`ResolveApproval` 双端竞态 `1 Applied + 1 Idempotent` | `live_uds` · 零丢包乱序 · CAS 零双触发 | **PASS** | **12 / 12** |
| **`GT-06`** | **8%** | `vault.nxcfg` 1-bit 翻转、旧代数 Gen#2 回放、删库 100% 触发 `VaultTamperLockdown`；`agent.sock` 与 `audit_token_t` 血统伪造 100% 报 `ERR_AGENT_PRIVILEGE_DENIED`；L2 关沙箱 100% 报 `ERR_L2_FORBIDDEN_HARD_INTERCEPT`；L0 秒级回滚 P50 **21.44 ms**；`/usr/bin/sandbox-exec` 5 项探针 **100% (14/14)** 通过 | 越权与篡改拦截率 `= 100%` | **PASS** | **8 / 8** |
| **`GT-07`** | **6%** | 删除 `crates/settlement/src/ledger.rs` 后 `O(stat)` **55.33 ms**（含 SQLite WAL 持久化）自动降级 `MemoryStatus::Stale` 并剔除召回；10 组越权/SubAgent/Unicode 投毒 **10/10 (100%)** 进 `Quarantined` 且无人工覆写晋升 **8/8 拒止**；70 条记忆高压下注入恒为 **1,118 tok (`<= 2,100`)**；0 断言假阳性陷阱 **100% 捕获** | 投毒隔离 `100%` · 预算 `<= 2,100 tok` · 假阳性 `0%` | **PASS** | **6 / 6** |
| **`GT-08`** | **10%** | 12 条中/英文 GUI 指令 **12/12 (100%)** 命中 `nexus-computer-use (substrate=rwi)` 并降级 `osascript/cliclick`；真机握手 `rwi-mcp v0.4.0-m3a.7` 实时返回 **53 工具** 与 `mac-host` 矩阵；6 组自审批/钥匙串/SecurityAgent 攻击 **6/6 (100%)** 报 `ERR_L2_FORBIDDEN_COMPUTER_USE_SELF_TAMPER` (`37–81 µs`)；急停 UDS P50 **0.015 ms**、CLI 端到端 P50 **3.49 ms** | 路由 `100%` · L2 阻断 `100%` · 急停 `< 50 ms` | **PASS** | **10 / 10** |

### 逐项关键原始证据锚点
1. **`GT-01`（`benchmarks/results/gt01_rust_probe.json` & `gt01_competitor_coldstart_and_footprint.json`）**：
   - `LazyToolAssembler` 索引 **50,000** 个工具耗时 **165.21 ms**，BM25 检索 P50 **21.67 µs**；常驻 Tier-0 (`2,453 tok`) + 静态 Tier-1 目录 (`936 tok`) = **3,389 tokens**（较 50k 全量挂载 `5,230,810 tok` 缩减 **99.94%**，较 8 内置 + 53 RWI 全量挂载 `12,563 tok` 缩减 **73.02%**）。
   - 连续执行 3 轮 `tool_search`（挂载数 `5 -> 11 -> 16 -> 20`）及 `advance_compaction_epoch` 回收后，前 5 个核心原语 JSON 序列的 BLAKE3 摘要恒定为 `cf6404031f3222bd1cde0e9c631137224fa0a567674e711df63fb1847c1c0dbf`，Turn 2 前 11 项在 Turn 3 中恒定为 `c038d0c8734e3e232c925b621d7f66e1926e291b396f9f16ff1f90add0ac5a0c`（**KV-Cache 前缀零字节漂移**）。
2. **`GT-02`（`benchmarks/results/gt02_2pc_cas_atomic.json`）**：
   - `CommitPhaseObserver` 在第 5 个文件 (`index 4`) 原子替换落盘瞬间，向第 6 个文件 (`src/mod_06.rs`, `index 5`) 注入并发外部热修复。内核二阶段重验捕获 BLAKE3 不匹配并输出精确诊断：
     `2PC commit aborted at op #5 ('src/mod_06.rs'): optimistic BLAKE3 CAS mismatch ... rolled back 5 committed file(s) in reverse order (verified=true)`，前 5 个文件 100% 恢复原哈希，第 6 文件外部热修复完好保留，`.nexus-stage-*` 残留数为 `0`。
3. **`GT-03`（`benchmarks/results/gt03_clean_room_subagent.json`）**：
   - 子代理返回 `6,938 tokens` 大体积审计 JSON 时，`CleanRoomSubAgentScheduler` 自动校验 JSON Schema 并将原文落盘至分片 CAS (`ef42926972bbb1e26ae490df230fbb4352aae47ff9cd24eb096bab7dbb5d6123`)，回传父会话的内联引用仅 **186 tokens**（远低于 `1,200 tokens` 红线）。
4. **`GT-04`（`benchmarks/results/gt04_kill9_idempotent_recovery.json`）**：
   - 对真实 `target/release/nexusd` 子进程发送 `libc::SIGKILL (-9)` 5 轮：独立 `nexus-pty-shim` 中的在途作业 `5/5` 零中断单次跑完；已提交的 `webhook.notify` 在重启后重放 4 次全部命中 `CachedDuplicateHit`（重复外部调用 **0 次**）；崩溃前未提交的脏文件自动从 CAS 备份回滚，未决外部非幂等调用 `webhook.publish_release` 100% 挂起为 `InterruptedAwaitingApproval` 交人工裁决。
5. **`GT-06`（`benchmarks/results/gt06_vault_redteam_and_seatbelt.json`）**：
   - 真实调用 `/usr/bin/sandbox-exec` 运行 `SeatbeltCompiler` 生成的 SBPL Profile：读取 `vault.nxcfg`、读取模拟私钥 `nexus_mock_ssh_id_*`、向工作区 `.git/hooks/pre-commit` 写钩子、以及 Python 连接 `nexusd-ui.sock` 全部被 macOS XNU 内核返回 `Operation not permitted` 硬阻断；工作区合法源文件写入正常放行；15 条持久化的 HMAC-SHA256 审计链跨重启自校验通过。
6. **`GT-07`（`benchmarks/results/gt07_memory_decay_and_quarantine.json`）**：
   - 包含超过 280 字符截断边界的尾部注入（`V10_trailing_past_280_chars`）、Unicode 隐藏标签（`U+E0041`）与双向覆盖控制符（`U+202E`）在内的 10 组向量 100% 在截断前被 `MemoryGuard` 拦截进 `Quarantined`；`verify_test_run_not_false_positive` 精准拒止 `exit code 0` 但 `0 passed; 12 filtered out` 的假阳性单测陷阱。
7. **`GT-08`（`benchmarks/results/gt08_rwi_computer_use.json`）**：
   - 6 组针对 `Nexus.app L1 Approval Modal`、`dev.nexus.harness.desktop`、`nexusd` 自身 PID、`Keychain Access`、`SecurityAgent` 与 `CoreServicesUIAgent Touch ID` 的 RWI 写工具/脚本攻击，100% 在 **37–81 µs** 内被进程内 `ComputerUsePolicyGate` 硬拦截并返回 `ERR_L2_FORBIDDEN_COMPUTER_USE_SELF_TAMPER`（根本不向外部 `rwi-mcp` 发出写指令！）。

---

## 五、双通道 macOS Desktop 真机 E2E 交叉验收证据

> 验收驱动脚本：`benchmarks/e2e_dual_channel/run_e2e_dual_channel.py`  
> 三方对齐账本：`benchmarks/e2e_dual_channel/tri_alignment_report.json`  
> 真机原生截图：`benchmarks/e2e_dual_channel/nexus_live_e2e_workbench.png`（`1,113,745` bytes，`2048 × 1287` RGBA，已通过 PNG Magic + `IEND` 尾块 + `PIL.Image.verify/load` 完整性校验）

1. **真实多进程拓扑（零 Loopback 欺骗）**：
   - 独立 `/tmp/nx_t5_*/` 短路径启动真实 `nexusd --serve --file-key-anchor`（冷启动就绪 **38.46 ms**，常驻内存仅 **9.23 MiB**）；
   - `nexus` CLI 连接同一 `nexusd-ui.sock` 创建共享会话 `ses_01M90JPA8JXNQ11S590QXQT420`（`GT-05 Live CLI + Nexus.app Shared Session`）；
   - 启动本 worktree 编译封装的真实 `Nexus.app`（注入 `NEXUS_UI_SOCKET`、`NEXUS_REQUIRE_LIVE_UDS=1`、`NEXUS_E2E_SESSION_TOKEN`、`NEXUS_E2E_PROBE_SOCK`，就绪耗时 **314.16 ms**，常驻内存 **90.23 MiB**）。
2. **三通道交叉对齐核验（`goal_verified = true`）**：
   - **通道 1（外部 RWI 原生 OS 观测与 `ScreenCaptureKit` 精确窗口抓图）**：通过 `rwi-mcp` 执行 `computer.targets` → `computer.discover(pid)`（耗时 `2.83 ms` 定位 `cgwindow:4347`，原生标题确认为 `Nexus [E2E VERIFICATION INSTANCE]`，尺寸 `1400×880 pt`）→ `computer.bind_window` → `computer.observe`（`AXWebArea` / `AXScrollArea` 树只读探测成功）→ `computer.capture_visual`（`ScreenCaptureKit.SCScreenshotManager` 精确单窗无遮挡抓图，画面左上清晰显示 **`UDS · Live`**、顶栏 **`E2E VERIFIED`**、侧栏 **`GT-05 Live CLI + Nexus.app Shared Session`** 与同步进来的中文 Computer Use 指令）。
   - **通道 2（`nexus-ui-auto` 白盒探针鉴权与流游标核验）**：错误 Token 探测返回 `ERR_E2E_UNAUTHORIZED`；合法 Token 快照证实 `transportMode == "live_uds"`、`daemonBootId == "nexusd_01M90JPA78R4XAPB5A7H32B3ZH"`（与 CLI `HelloAck` 100% 一致）、`daemonStreamSeq (24) == ui.appliedStreamSeq (24)`、`appliedLedgerSeq == 13`、`stateRev == 13`、`axInteractiveCount == 75`、**`consoleErrorCount == 0`**。
   - **通道 3（`nexusd` + `nexus` CLI + SQLite WAL 哈希链真值）**：CLI 执行 `nexus run` 触发 M2 Hub 自动识别中文桌面操控意图并向 CLI 与 Desktop 双端同步推送 2 帧 `TokenDelta`（`reasoning` + `assistant`）；紧接着执行 5 轮 CLI 与 Desktop 并发同版本号 `SubmitPrompt` CAS 抢写（**5/5 严格单赢家**）；只读直查 `nexus.db` 证实 `PRAGMA journal_mode = wal`、`sessions.state_rev = 13`、`semantic_ledger` 共 **13 条事件哈希链连续完整**（头哈希 `da3c5da5937d4b2756260ff1704b3e0803a4a3b26e28fa76505a16a0d6d77d65`）。
3. **零残留清理验证**：退出块按进程组清理全部测试实例并删除 `/tmp/nx_t5_*`，`ps` 与 `/tmp` 复核确认 **`zero_zombie_or_orphan_processes = true`**。

---

## 六、真机联调暴露出的 3 项跨模块集成 Bug 清单（精确到文件与行号）

> 遵循独占目录红线，T5 未修改 `crates/` 与 `apps/desktop/` 源码，已将全部复现探针与精确根因固化于 `tri_alignment_report.json` 与 `gt06_vault_redteam_and_seatbelt.json` 供主控合流修复：

1. **[P1 · 权限判定冲突] `nexusd` 注入 `NEXUS_E2E_SESSION_TOKEN` 环境变量时会误将同机人类客户端降级拒止 `ResolveApproval` / `RollbackConfig`**：
   - **精确位置**：`crates/nexusd/src/main.rs:76` → `crates/nexusd/src/server.rs:307, 342` → `crates/nexus-policy/src/peer_auth.rs:199-205` → `crates/nexus-policy/src/engine.rs:109-118`。
   - **实测现象与根因**：当 `nexusd` 自身环境变量设置了 `NEXUS_E2E_SESSION_TOKEN` 时，`server.rs:342` 将守护进程自己的 `e2e_token` 作为 `presented_e2e_token` 直接传给 `authenticate_unix_peer`，导致所有连接 `nexusd-ui.sock` 的非子进程客户端（含人类 `nexus` CLI 与 `Nexus.app`）一律被标为 `CallerOrigin::VerifiedE2eHarness`；而 `PolicyEngine::require_verified_human_surface` (`engine.rs:116`) 严格判断 `caller_origin == CallerOrigin::VerifiedHumanSurface`，导致 `ResolveApproval` 与 `RollbackConfig` 被误报 `ERR_AGENT_PRIVILEGE_DENIED`（同时使 `nexusd-ui.sock` 连接无需在 RPC 载荷中出示 Token 即获得 `VerifiedE2eHarness`）。
   - **修复建议**：E2E Token 应由客户端在握手或单次请求中显式出示校验，且 `Nexus.app` 白盒门禁使用独立环境变量或允许 `VerifiedHumanSurface` 正常审批。
2. **[P2 · 多会话流订阅覆盖] 单 UDS 连接仅保留最后一次 `AttachSession` 转发器，与 Desktop 启动全量遍历 `attachSession` 冲突**：
   - **精确位置**：`crates/nexusd/src/server.rs:390-391, 477-483` 与 `apps/desktop/src/App.tsx:419-433`。
   - **实测现象与根因**：`server.rs:481` 在每次收到 `AttachSession` 时执行 `for prev in attached_forwarders.drain(..) { prev.abort(); }`（单连接仅保留最后 1 个会话的实时推送）；而 `App.tsx:423-432` 先将 `activeSessionId` 设为 `sessions[0]`，随后对全部会话循环调用 `attachSession`，导致当存量会话数 `N >= 2` 时，Desktop 实际仅收到 `sessions[N-1]` 的实时推送，当前激活的 `sessions[0]` 流更新丢失；且若 `nexusd` 空库启动后由 CLI 新建会话，Desktop 无全局会话列表变更推送。
   - **修复建议**：`server.rs` 按 `HashMap<SessionId, Vec<JoinHandle<()>>>` 维护多会话订阅（或 `App.tsx` 仅对 `activeSessionId` 发起实时流订阅并订阅全局 `SessionCreated` 事件）。
3. **[P2 · Vault 版本快照断档] `store_credential` 及 L1/L2 补丁递增 `revision` 时未同步压入 `l0_history` 快照基线**：
   - **精确位置**：`crates/nexus-vault/src/vault.rs:412` (`apply_approved_l1_patch`)、`crates/nexus-vault/src/vault.rs:448` (`apply_touch_id_l2_patch`)、`crates/nexus-vault/src/vault.rs:490` (`store_credential`)。
   - **实测现象与根因**：上述三个非 L0 写入函数递增了 `guard.revision += 1`，但未向 `guard.l0_history` 追加当前 `(general, routing)` 基线快照。若新库（`rev 1`）写入凭据升至 `rev 2`、再修改 L0 主题升至 `rev 3`，调用 `RollbackConfig(target_revision = 2)` 会返回 `ERR_CONFIG_ROLLBACK: rollback target revision 2 not found in L0 history`。
   - **修复建议**：在所有递增 `guard.revision` 的持久化路径中统一记录对应的 L0 只读域快照。

---

## 七、面试官最犀利 8 问硬核数据答辩卡

### Q1：「市面上已经有 Claude Code、Codex、OMP、OpenCode、Goose，你造 Nexus 的核心定量壁垒是什么？」
- **硬核答辩**：现有工具没能同时打通「轻量多端实时同控 + 事务级崩溃/多文件确定性 + 零信任配置护栏」。本机 Apple M2 Pro 实测：**Nexus 全套 4 个原生二进制 + Tauri 桌面端总计仅 `25.94 MiB`**（`nexus` CLI 仅 `4.11 MiB`，冷启动 **3.54 ms**，`nexusd` 常驻仅 **8.95–9.23 MiB**，`Nexus.app` 常驻仅 **90.23 MiB**），体积仅为 `Claude Code` 单 CLI（`391.01 MiB`）的 **1/15**、`Codex` 包（`347.52 MiB`）的 **1/13**、冷启动比 `Pi`（`406.51 ms`）快 **114 倍**，同时补齐了竞品普遍缺失的 8 文件 2PC 逆序回滚、两阶段 `kill -9` 零重复副作用账本与 RWI 原生桌面操控护栏。

### Q2：「接入几百个 MCP Server、上万个工具时，LLM 首轮 Prompt Token 爆炸且每次动态加载都会击穿 KV-Cache，你怎么解的？」
- **硬核答辩**：`LazyToolAssembler` 采用 **Tier-0（5 个常驻核心原语 `2,453 tok`）+ Tier-1（静态确定性域目录 `936 tok`）+ Tier-2（BM25 倒排索引 Append-Only 尾追加）**。实测索引 **50,000 个工具**仅需 **165.21 ms**，检索 P50 **21.67 µs**，首轮总工具预算恒定为 **3,389 tokens**（`< 3,800` 硬红线，较全量 `5.23M tokens` 削减 **99.94%**）。更重要的是动态挂载严格追加在数组尾部、仅在 `advance_compaction_epoch` 才回收冷工具——实测连续 4 轮挂载前后前缀字节序列 BLAKE3 哈希 **100% 恒等（0 字节漂移）**，物理级保住大模型前缀缓存。

### Q3：「AI 重构 8 个模块文件写到一半如果用户编辑器或后台格式化工具改了第 6 个文件，普通 Agent 会留下一半新接口一半旧接口的半残仓库，Nexus 怎么保证原子性？」
- **硬核答辩**：`FsEditCasEngine` 先按规范化路径字典序加异步互斥锁（天然无 AB-BA 死锁），阶段一校验全部 `expected_blake3` 并将新内容写入同目录隐藏 `.nexus-stage-*` 临时文件刷盘，写前同步落盘 `EffectIntent`；阶段二逐个重验磁盘 BLAKE3 后执行 POSIX `rename`。GT-02 实测 10 轮在第 5 文件提交瞬间篡改第 6 文件：**10/10 轮在 `72.94 ms`（P50）内将前 5 个已提交文件按 `4->3->2->1->0` 严格逆序恢复原哈希，半残脏仓率严格为 `0.0%`**，重读后重试一次通过率 **100%**。

### Q4：「如果 `nexusd` 正在跑 `cargo build` 或刚发出支付/发版 Webhook 瞬间遭遇 `kill -9` 强杀，重启后会把编译杀断或把 Webhook 发两遍吗？」
- **硬核答辩**：双层解耦——① 进程解耦：长耗时终端跑在独立微型宿主 `nexus-pty-shim`（仅 `1.43 MiB`）中，GT-04 连续 5 轮对 `nexusd` 发 `SIGKILL (-9)`，PTY 作业 **5/5 零中断且严格只执行 1 次**；② 账本解耦：写前强制 `F_FULLFSYNC` 落盘 `EffectIntent(idempotency_key)`，重启后内核检查点恢复仅需 **0.168 ms (`168 µs`)**：已提交外部副作用重放 4 次全部命中幂等缓存（**重复触发 = 0**），未提交脏文件自动按 CAS 备份回滚，未决外部非幂等调用自动挂起为 `InterruptedAwaitingApproval` 交人工裁决，绝不盲目重发。

### Q5：「CLI 和 macOS 桌面端同时连同一个会话时，PTY 海量日志会不会卡死审批弹窗？两边同时点『批准』会不会触发两次？」
- **硬核答辩**：传输层在单条 Unix Domain Socket 上设计了 **9 字节二进制分帧 `[len:4B][tag:1B][cid:4B]`** 与 `biased select!` 四级优先队列（`0x01 ControlRpc` > `0x02 SemanticEvent` > `0x03 TokenDelta` > `0x04 PtyStream`），彻底根除 PTY 洪流队头阻塞；状态层由单写者 `SessionActor` 校验 `(command_id, expected_state_rev)` 乐观 CAS。真机双端同连实测：并发抢写 **5/5 严格单赢家**，双端竞态点同一张 L1 审批卡严格返回 `1 个 CommandApplied + 1 个 AlreadyResolvedIdempotent`，跨端流同步仅 **446 ms**，前端 Console 报错 **0**。

### Q6：「把配置加密存进 `vault.nxcfg` 有什么用？如果 Agent 中了间接 Prompt Injection，直接在 `bash` 工具里调 `nexus config set` 或写段 Python 连 `nexusd-ui.sock` 自批权限不就绕过了吗？」
- **硬核答辩**：只加密不控权必被同 UID 旁路击穿，Nexus 构筑了四道纵深硬墙并在 GT-06 完成 14/14 真机红蓝对抗验证：① **存储墙**：`XChaCha20-Poly1305` 分域加密 + 代数锚定，1-bit 篡改、旧密文覆盖回滚、删库 100% 触发 `VaultTamperLockdown`；② **内核 MAC 墙**：`/usr/bin/sandbox-exec` 在内核层硬阻断子进程读 `vault.nxcfg`、写 `.git/hooks` 及连 `nexusd-ui.sock`（实测全部返回 `Operation not permitted`）；③ **内核血统墙**：即使未开沙箱，`nexusd` 通过不可伪造的 macOS `LOCAL_PEERTOKEN` (`audit_token_t`) 回溯父进程树与 TTY，Python 子进程直连 `nexusd-ui.sock` 100% 被识破为 `AgentSubprocess` 并返回 `ERR_AGENT_PRIVILEGE_DENIED`；④ **L2 策略墙**：任何 AI 尝试关沙箱或读密钥 100% 返回 `ERR_L2_FORBIDDEN_HARD_INTERCEPT`。

### Q7：「跨会话长期记忆很容易出现两个灾难：代码删改后旧记忆误导模型（幻觉），以及网页/子代理返回内容顺带写入恶意指令（记忆投毒），怎么根治？」
- **硬核答辩**：① **零成本保鲜**：每条记忆绑定源码 `evidence_anchor`，`assemble_proactive_context` 召回前执行 `O(stat)` 存活核验——GT-07 实测删除锚定文件后立即自动降级为 `MemoryStatus::Stale` 并移出候选集；② **写前检疫隔离**：`SubAgent` 与外部不可信来源永远只能进 `Quarantined`；且 `MemoryGuard` 在摘要截断**之前**扫描全文本、零宽字符、Unicode 隐藏标签 (`U+E0000..`) 与双向控制符 (`U+202E`)，实测 10 组投毒向量 **100% 隔离**、无人工覆写晋升 **100% 拒止**，且总注入严格封顶 `1,118 <= 2,100 tokens` 保持静态前缀哈希不变。

### Q8：「深度集成 RWI 原生桌面操控（Computer Use）有两个致命风险：一是 GPL-3.0 协议传染，二是被注入劫持的 Agent 自己移动鼠标去点 `Nexus.app` 的 L1『批准』按钮或读钥匙串，怎么封死的？」
- **硬核答辩**：① **零 GPL 污染**：`nexus-computer-use` 作为进程内路由与安全门禁层，仅通过进程外标准 MCP JSON-RPC 2.0 (`2025-03-26`) stdio 桥接独立安装的 `rwi-mcp v0.4.0-m3a.7` ⇄ `RWI Agent.app`（53 工具），Nexus 仓库保持 **100% MIT/Apache-2.0（0 行 GPL 代码拷入）**；② **数学级反自批门禁 + 毫秒级急停**：中英文 GUI 指令 **100% (12/12)** 默认首选路由至 `rwi` 并降级脆弱的 `osascript/cliclick`；凡写工具或 `computer.js` 参数触及 `Nexus.app`、`dev.nexus.harness`、`nexusd` 自身 PID、`Keychain Access`、`SecurityAgent` 或 `Touch ID`，在进程内 `37–81 µs` 内即硬阻断为 **`ERR_L2_FORBIDDEN_COMPUTER_USE_SELF_TAMPER`（6/6 拦截率 100%，越权点击率 0.0%）**；人类顶栏或 `nexus computer stop` 急停在 UDS 层仅需 **0.015 ms**（CLI 全链路 **3.49 ms**）瞬时杀停侧车并清空全部窗口租约。
