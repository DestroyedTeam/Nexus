# Nexus 系统架构蓝图（V2 · Carbon 深化定稿版）

> 更新日期：2026-12-04  
> 适用范围：`/Users/vincentadamnemessis/.t3/projects/nexus`（macOS 优先，Clean-Slate 纯 Rust 统一后端 `nexusd` 同时驱动 CLI 与 Desktop，独立命名空间 `dev.nexus.harness`）

---

## 一、总体分层架构与核心不变量

核心铁律：
1. **CLI 与 Desktop 只是纯视图与交互控制端（Thin Projection Surfaces）**，100% 共享同一个 `nexusd` 守护内核，前端零 Agent 循环、零配置解密逻辑。
2. **与 `NexusMemory` 彻底解耦**：应用数据目录独立为 `~/Library/Application Support/dev.nexus.harness/`，采用 Clean-Slate 原生 AI Harness 数据模型，不继承跨 Harness 双向同步的历史包袱。
3. **原生 Computer Use 深度融合（RWI 首选主基板 · 零 GPL 传染）**：对标 `ChatGPT ⇄ ChatGPT Computer Use`、`WorkBuddy ⇄ WorkBuddy Computer Use`、`Zcode ⇄ Zcode Computer Use` 一体化范式，凡涉及 GUI / 桌面 / 窗口 / 屏幕 / 键鼠 / Live HUD / 真实浏览器的操控任务，一律默认首选路由至第 8 大第一方内置支柱 **`nexus-computer-use`（基板：`rwi`）**；通过进程外 `rwi-mcp --profile ...` MCP JSON-RPC 2.0（`2025-03-26`）stdio 桥接常驻 `rwi-agent`（`RWI Agent.app`），Nexus 全仓保持 **100% MIT / Apache-2.0（零 GPL-3.0 源码拷入）**。

```mermaid
flowchart TB
    subgraph Views["纯视图与交互投射层 (无业务状态机 · 断连不影响后台运行)"]
        CLI["nexus-cli<br/>Ratatui 全功能 TUI + Headless JSON Stream CLI + nexus computer / doctor 控制面"]
        DESK["Nexus.app (apps/desktop)<br/>Tauri v2 + React 19 + Diff + xterm.js + 状态图画布 + RWI 伴侣卡片 & 顶栏租约急停<br/>src-tauri: LocalAuthentication (Touch ID) + 原生窗口 AX 桥"]
    end

    subgraph Transport["双 Socket 物理分权传输层 (9 字节二进制多路复用分帧)"]
        UI_SOCK["nexusd-ui.sock (0600 · 人类特权通道)<br/>audit_token_t 进程血统核验 + Seatbelt 对一切 Agent 子进程硬阻断"]
        AGENT_SOCK["nexusd-agent.sock (0600 · 受限沙箱回调通道)"]
    end

    subgraph Daemon["统一 Rust 守护内核 (nexusd · 单实例锁 · SCM_RIGHTS 无损热升级)"]
        SESSION["nexus-session<br/>Single-Writer Session Actor · 乐观 CAS state_rev · SessionMailbox 异步委派"]
        GRAPH["nexus-graph<br/>弹性 StateGraph (Fast-Loop ⇄ 动态子图) · 两阶段幂等副作用账本 · Clean-Room SubAgent"]
        MEM["nexus-memory<br/>四级记忆: Session / Projects / Project Memory / Global Memory"]
        VAULT["nexus-vault & nexus-policy<br/>Data Protection Keychain (VMK_Standard + Touch ID VMK_L2_Seal)<br/>XChaCha20-Poly1305 + 防回滚代数 · L0/L1/L2 与反自篡改门禁 · Seatbelt 编译器"]
        TOOLS["nexus-tools & nexus-mcp<br/>5 原生原语 (Hashline + 2PC CAS + LSP) · 8 大第一方内置 MCP (含 nexus-computer-use)<br/>ComputerUseIntentRouter + 外部 MCP Broker + 双市场 + Append-Only 三级惰性工具装载器"]
        PROV["nexus-providers<br/>Canonical Streaming IR · 合规订阅 Connectors (Singleflight) · 第三方/MLX 网关 · 5 角色路由"]
    end

    subgraph Shim["热升级保活、内核沙箱与原生桌面操控执行层"]
        PTY_SHIM["nexus-pty-shim<br/>独立轻量 PTY Master + macOS Seatbelt 执行宿主 (nexusd 热升级零中断)"]
        RWI_BRIDGE["rwi-mcp ⇄ RWI Agent.app (外部独立进程 · 零 GPL 传染)<br/>MCP JSON-RPC 2.0 (2025-03-26) stdio · 原生桌面/窗口/键鼠/Live HUD/真实浏览器"]
    end

    subgraph Storage["本地持久化底座 (强制本机 APFS SSD，拒绝 NFS/FUSE/iCloud)"]
        DB[("nexus.db (SQLite WAL + FTS5 + 50ms 组提交)<br/>sessions / ledger_events / checkpoints / projects / memories / audit_chain")]
        CFG[("vault.nxcfg<br/>XChaCha20-Poly1305 分域密文 + Keychain Generation 锚定")]
        CAS[("blobs/ (BLAKE3 内容寻址大输出 / Diff / 验收截图)")]
    end

    CLI <--> UI_SOCK
    DESK <--> UI_SOCK
    UI_SOCK <--> SESSION
    AGENT_SOCK <--> TOOLS
    SESSION <--> GRAPH
    SESSION <--> MEM
    GRAPH <--> VAULT
    VAULT <--> TOOLS
    GRAPH <--> PROV
    TOOLS <-->|"SCM_RIGHTS FD 移交"| PTY_SHIM
    TOOLS <-->|"stdio JSON-RPC 2.0 (L0/L1/L2 反自篡改门禁)"| RWI_BRIDGE
    SESSION --> DB
    MEM --> DB
    VAULT --> CFG
    TOOLS --> CAS
```

---

## 二、Clean-Slate Cargo Workspace 目录与正交所有权边界

```text
nexus/
├── Cargo.toml                  # Rust 2024 Workspace（Phase 0 冻结成员，下游长期 Session 零冲突）
├── schemas/                    # 跨端/配置/插件 JSON Schemas（ts-rs + schemars 单源生成）
├── crates/
│   ├── nexus-types/            # [S0 契约层] ULID、Session/SubAgent/Memory/Policy/ComputerUse/Canonical IR/Benchmark 指标类型
│   ├── nexus-protocol/         # [S0 契约层] 9 字节二进制多路复用分帧、双层游标握手、乐观 CAS 命令与 Loopback Mock
│   ├── nexus-vault/            # [S1 后端核心] Data Protection Keychain、XChaCha20-Poly1305 分域密文、防回滚代数
│   ├── nexus-policy/           # [S1 后端核心] audit_token_t 进程血统鉴权、L0/L1/L2 与反自篡改策略机、Seatbelt 编译器、HMAC 审计链
│   ├── nexus-storage/          # [S1 后端核心] SQLite WAL 组提交、BLAKE3 CAS、FTS5 检索底座
│   ├── nexus-memory/           # [S1 后端核心] 四级记忆引擎、主动预算注入、防投毒隔离与锚点衰减淘汰
│   ├── nexus-graph/            # [S1 后端核心] 弹性 StateGraph (Fast-Loop ⇄ 动态子图)、两阶段幂等账本、SubAgent 调度器
│   ├── nexus-session/          # [S1 后端核心] Session Actor、双层流 (RingBuffer + Ledger)、vt100 屏幕镜像、SessionMailbox
│   ├── nexus-pty-shim/         # [S1 后端核心] 独立微型 PTY 宿主（热升级 FD 保活 + Seatbelt 子进程隔离）
│   ├── nexusd/                 # [S1 后端核心] 统一守护进程入口（双 Socket、flock 单实例、SCM_RIGHTS 无损热升级）
│   ├── nexus-providers/        # [S2 生态网关] Canonical IR、合规订阅 Connectors、Singleflight 刷新、第三方/MLX 与 5 角色路由
│   ├── nexus-tools/            # [S2 生态网关] Hashline + 2PC CAS 文件事务、LSP/tree-sitter 池、gix+git Worktree/PR 引擎
│   ├── nexus-mcp/              # [S2 生态网关] 8 大第一方内置 MCP（含 nexus-computer-use RWI 支柱）、外部 MCP Broker + OAuth 2.1、双市场与三级惰性装载器
│   └── nexus-cli/              # [S3 CLI 视图] Ratatui 全功能 TUI + Headless JSON Stream CLI + nexus computer/doctor + vt100 终端直测驱动
└── apps/
    └── desktop/                # [S4 Desktop 视图] Tauri v2 (macOS) + React 19 + Diff + xterm.js + 状态图 + RWI 伴侣卡片/急停 + Touch ID + AX 语义树
```

---

## 三、七大核心子系统定稿设计

### 3.1 `nexusd` + `nexus-protocol`：双端共享内核与毫秒级零冲突同步
1. **生命周期与无损热升级**：
   - 按需自启使用 `flock(LOCK_EX | LOCK_NB)` 争抢启动锁 + `kqueue` 等待 Socket 就绪（冷启动 `< 15ms`）；启动强制 `statfs()` 校验 APFS 本地盘。
   - 耗时命令与交互终端运行在独立进程 **`nexus-pty-shim`** 中；升级 `nexusd` 时经 **`SCM_RIGHTS`** 将监听 Socket 与活跃 PTY FD 原子移交给新守护进程，编译任务 0 中断、前端无白屏续接。
2. **9 字节二进制多路复用分帧与双层事件流**：
   - 帧头：`[payload_len: u32 BE (4B)] [frame_tag: u8 (1B)] [channel_id: u32 BE (4B)]`。
   - 4 条优先级流防队头阻塞：`0x01 ControlRpc`（控制/审批/心跳最高优）、`0x02 SemanticEvent`（持久化状态变迁）、`0x03 TokenDelta`（流式吐字与思考块）、`0x04 PtyStream`（原始 ANSI 字节流带背压）。
   - **Hot Stream (`stream_seq`) vs Durable Ledger (`ledger_seq`)**：高频 Token 与 PTY 字节走每 Session `16 MiB` 内存 RingBuffer + 后端 `vt100` 屏幕镜像（**零磁盘 `fsync` 风暴**）；语义里程碑写入 SQLite WAL 哈希链（`50ms` 组提交，但 `EffectIntent` 副作用写前强制立即刷盘）。
3. **废除笨重排他锁 → Actor + `(command_id, expected_state_rev)` 乐观 CAS**：
   - CLI 与 Desktop 同时连接同一 Session 时**均可看可控**；用户在 CLI 看日志、顺手在 Desktop 点“批准”，`SessionActor` 串行校验 `expected_state_rev` 原子推进版本，另一端 `< 2ms` 内自动收起审批弹窗并显示已决议状态，彻底消除双写冲突与手动抢锁摩擦。

### 3.2 弹性 `StateGraph` +「长期 Session vs 无污染 SubAgent」+ 四级记忆
1. **弹性 `StateGraph`（`nexus-graph`）**：
   - **默认轻快态（Fast-Loop）**：日常交互运行在极简 2 节点闭环 `ReasonNode ⇄ ActNode` 上，零多余规划延迟，同时自动享受 Superstep Checkpoint、`Interrupt` 挂起与任意历史轮 `Time-Travel Fork`。
   - **动态子图升维**：重型工程任务展开为 `ParallelFanOut`（`tokio::JoinSet` + 类型化 `BarrierReducer`）或 `BoundedVerifyRepairLoop`（受 `max_retries` + 重复报错指纹熔断器保护）。
   - **两阶段幂等副作用恢复**：写前落盘 `EffectIntent(idempotency_key, pre_hashes)`，完成后写 `EffectCommit`；`kill -9` 重启后对 `fs_edit_cas` 比对磁盘哈希回滚/补记、对 `pty_exec` 询问存活 `nexus-pty-shim` 收取结果、对外部非幂等 MCP 挂起交人类裁决，**外部副作用零重复触发**。
2. **长期 Session vs 无污染 SubAgent**：
   - **Long-Lived Session**：持久上下文、绑定 Project/Worktree、支持跨 Session 异步持久化邮箱 **`SessionMailbox`**（`session_delegate_async` / `session_handoff`）。
   - **SubAgent**：默认**零隐式历史继承**，强制接收裁剪后的 `ContextSlice`（`explicit_facts + objective <= 4,000 tokens`，大文件仅传路径区间），`max_subagent_depth = 1`，仅返回过 JSON Schema 校验的精炼结论（`<= 1,200 tokens`，超长转 CAS Artifact）。
3. **四级记忆体系（`nexus-memory`）**：
   - **Tier 1 `Session Store`**：活跃窗口 + 抗腐化 `Pinned Constraints` + Rolling Summary + `session_fts`（`>16KiB` 工具输出自动外置 BLAKE3 CAS）。
   - **Tier 2 `Projects Store`**：仓库根路径、工具链指纹、脚本、安全白名单。
   - **Tier 3 `Project Memory` & Tier 4 `Global Memory`**：统一 `memories` 表按 `scope_type` + `project_id` 隔离，绑定 `path_globs_json` 与 `evidence_json`。
   - **主动预算注入（总上限 `<= 2,100 tokens` 保护 KV Cache）+ MCP 按需深查**：`Project Passport (<=300)` + `Global CoreRules (<=600)` 静态缓存，命中目录 `path_globs` 时走 FTS5 BM25 + 本地向量 RRF 注入 Top-5 `summary_card (<=1,200)`。
   - **防投毒与衰减**：外部网页/SubAgent 禁止静默写 `active` 记忆；含越权祈使特征直接进 `quarantined`；召回前 `O(stat)` 校验路径锚点存活，过期自动标 `stale`。

### 3.3 五层零信任加密配置库（`nexus-vault`）+ 受控 `nexus-config` MCP
彻底封死同 macOS UID 下 `cat/jq/sed` 直读、密文覆盖回滚、以及 **`bash -> nexus CLI` / Python 直连 UDS 绕过 MCP** 的全部 6 条攻击路径：
1. **双根密钥（macOS Data Protection Keychain，弃用可被同 UID 脚本调用的 `security` CLI）**：
   - `VMK_Standard`（绑定代码签名 Entitlement，唯有 `nexusd` 可读）经 HKDF 派生 `K_cfg_domain`、`K_cred_envelope`（每个密钥独立 DEK 信封加密，仅发起 HTTPS 请求瞬间按 `cred_id` 内存解封）与 `K_audit_hmac`；
   - `VMK_L2_Seal` 附加 `kSecAccessControlUserPresence`，任何 L2 核心安全基线修改必须经 macOS 系统级 `coreautha` **Touch ID / 系统密码** 验真重签。
2. **`vault.nxcfg` 分域 `XChaCha20-Poly1305` + 防回滚代数**：AAD 绑定单调递增 `Generation` 且同步锚定于 Keychain，旧密文覆盖或删库立触发 `VaultTamperLockdown`；写入采用 `.tmp -> F_FULLFSYNC -> rename`；`nexusd` 启用 Hardened Runtime + `PT_DENY_ATTACH` + `Zeroizing`/`mlock`。
3. **封死 `bash -> nexus CLI` 同 UID 旁路的双重硬墙**：
   - **第 1 道墙（内核 MAC）**：所有 `nexus-pty-shim` 命令与外部 MCP 的 Seatbelt Profile 强制 `(deny network-outbound (literal '.../run/nexusd-ui.sock'))` 与 `(deny file-read* (literal '.../vault.nxcfg'))`（双 `fork` 孤儿进程亦终身继承）；
   - **第 2 道墙（进程血统核验）**：`nexusd` 通过不可伪造的内核 `LOCAL_PEERTOKEN` (`audit_token_t`) 回溯对端父进程链与控制终端 `e_tdev`，只要来自 `nexusd` 派生子树或伪终端池即降级为 `CallerOrigin::AgentSubprocess`，拒止一切人类审批与特权管理。
4. **融合 `dsh-settings` 易用性的内置 `nexus-config` MCP 与 L0/L1/L2 门禁**：
   - 凭据字段采用 `role("secret")` 脱敏存在性 Sidecar（永远只写不读），支持 Schema 中文通俗解释与 `expected_revision` CAS：
     - **`L0` 安全直通**：主题、字体、已授信模型角色路由、压缩阈值、日志级别 → 原子生效 + 秒级 `config_rollback`；
     - **`L1` 人类原生确认**：挂载外部 MCP/Plugin、改自定义 `base_url`/代理、扩大目录白名单、调高预算上限 → 挂起状态图弹原生 Diff 审批卡，仅接受 `VerifiedHumanSurface` 确认；
     - **`L2` 100% 硬拦截**：关闭沙箱、开启免确认高危自动执行、读取/导出任何凭据、修改 L0/L1/L2 策略表或高危黑名单 → MCP 直接返回 `ERR_L2_FORBIDDEN_HARD_INTERCEPT` + HMAC 审计告警，仅限人类在 `Nexus.app` 安全中心刷 **Touch ID** 修改。

### 3.4 核心工具、8 大内置第一方 MCP 与 Append-Only 三级惰性装配
- **5 个内核常驻原语（`~2,400 tokens`）**：`fs_read`、`fs_edit_cas`（单文件 `Hashline` + 多文件 `2PC CAS` + 落盘 150ms 自动附带 LSP Diagnostics）、`code_intel`（LSP + `tree-sitter`）、`pty_exec`（`nexus-pty-shim` + Seatbelt + `1MiB HeadTailBuffer`）、`tool_search`。
- **8 大第一方内置 MCP**：`nexus-config`、`nexus-memory`、`nexus-session`、`nexus-git-pr`、`nexus-artifacts`、`nexus-marketplace`、`nexus-ui-auto`、**`nexus-computer-use`**（前 7 个零拷贝进程内直载，`nexus-computer-use` 在进程内承载路由/租约/反自篡改门禁并经干净 stdio IPC 桥接外部 `rwi-mcp`）。
- **KV-Cache 友好的三级惰性工具装配（`LazyToolAssembler`）**：常驻核心（`~2.8k`）+ Tier-1 静态 1 行/域能力目录（`~900`，显式将 `nexus-computer-use` / RWI 声明为默认首选主 Computer Use 基板，100% 缓存命中）+ `tool_search` **Append-Only 追加挂载**到 `tools` 末尾，直到下一次 Compaction Epoch 才回收低频工具，严格守住首轮 **`< 3,800 tokens`** 初始预算且永不击穿 Prompt Cache 前缀。
- **双市场兼容**：原生解析官方 MCP Registry `server.json`、`.claude-plugin` / `.codex-plugin` / `marketplace.json`、`SKILL.md` 与 10 类生命周期 Hooks；外部 MCP 走 `nexus-mcp-broker` 进程池 + Seatbelt 隔离 + `nexus-vault` 最小环境变量内存注入。

### 3.5 合规双轨模型网关（`nexus-providers`）
- **轨道 A（原生 Rust HTTP 网关）**：统一 `CanonicalMessageIR`（无损处理 Anthropic `thinking+signature`、OpenAI Responses `reasoning`、DeepSeek 跨轮剥离 `reasoning_content`），直连 OpenAI / Anthropic / Gemini / DeepSeek / GLM / Kimi / MiniMax / OpenRouter 及本地 **Apple Silicon MLX / Ollama**（支持 `offline_local_only` 隐私锁）。
- **轨道 B（合规可插拔订阅 Connectors）**：ChatGPT Plus/Pro 走 Apache-2.0 `codex app-server` / PKCE 标准流 + `Singleflight` 单飞刷新锁防 `refresh_token_reused`；Claude Pro/Max 借鉴 T3 Code 走未篡改本机官方 `claude` CLI / ACP 桥接（绝不逆向盗取私有 OAuth Token 触发封号）。
- **缓存粘滞故障转移 + 5 大语义角色槽位**：同 `session_id` 粘滞健康节点最大化 Prompt Cache 命中，遇 `429`/12s 首包超时自动沉底切流；预置 `role.session_primary`、`role.subagent_explore`、`role.subagent_implement`、`role.subagent_review`（支持异构模型交叉挑刺）、`role.background_utility`。

### 3.6 macOS Desktop（Tauri v2）、UI Quality OS 体验治理与「内置 MCP × RWI」双通道交叉验收
- **UI/UX 强制设计治理（UI Quality OS）**：所有涉及 Desktop GUI 及 TUI 体验的设计、视觉资产选型（2026 现代组件库、对称图标、CJK/英文字体、StylePack 与微工艺动效）均须遵循本机 **UI Quality OS** 工作流（`uios-orchestrate` / `uios-studio` / `uios-design` / 独立只读 `uios-design-review` + `DirectionLock` 冻结 / `uios-implement` / 独立只读 `uios-verify`），杜绝单靠零散直觉产出平庸 UI 或实现者自批自嗨。
- **选型**：**Tauri v2 + React 19 + 虚拟化 Diff（Shiki/受控 Monaco）+ WebGL `xterm.js` + `objc2-local-authentication` (Touch ID)**，立项即植入 `WKWebView` CJK IME 防重发补丁。
- **双通道零坐标验收契约**：
  1. 前端严禁无语义 `<div onClick>`，所有交互控件强制使用标准 HTML/ARIA 元素并带稳定 `id="nx-<surface>-<widget>-<key>"` + `aria-label`（WebKit 自动桥接为 macOS 原生 `AXDOMIdentifier` 与 `AXDescription`），Monaco 开启 `accessibilitySupport: "on"`、`xterm.js` 开启 `screenReaderMode: true`，确保外部独立进程 **`RWI`**（GPL 物理进程隔离）通过 `CGEventPostToPid` 后台不抢鼠标精准操控；
  2. `nexus-ui-auto` 写钩子默认锁定，仅验收流水线注入一次性 `NEXUS_E2E_SESSION_TOKEN`（窗口标题栏强制显示 `[E2E VERIFICATION INSTANCE]`）解锁；
  3. 强制三方对齐才可标记 `goal_verified = true`：`RWI`（OS 真实可见可点 + 截图校验）∩ `nexus-ui-auto`（前端 `applied_stream_seq` 对齐 + Console 0 报错）∩ `nexusd` / `nexus-cli`（双端 `< 50ms` 状态跃迁 + SQLite/Vault 哈希真值）。

### 3.7 原生 Computer Use 深度融合支柱（`nexus-computer-use` ⇄ RWI）
对标 `ChatGPT ⇄ ChatGPT Computer Use`、`WorkBuddy ⇄ WorkBuddy Computer Use` 与 `Zcode ⇄ Zcode Computer Use` 的第一方深度协同体验，将本机 **RWI（Real World Interaction）** 锻造为 Nexus 原生桌面操控支柱：
1. **干净 IPC 进程边界（零 GPL-3.0 传染）**：
   - Nexus 全仓保持 **100% MIT / Apache-2.0**；`nexusd` / `nexus-mcp` 内置第 8 支柱 **`nexus-computer-use`**，仅通过进程外受管子进程 `rwi-mcp --profile ...` 运行标准 MCP JSON-RPC 2.0（`2025-03-26`）stdio 协议，对接常驻原生 `rwi-agent`（`RWI Agent.app`），绝不向任何 Nexus Crate 拷入 GPL-3.0 代码。
   - 默认自动发现 `~/Library/Application Support/RealWorldInteraction/client-v1/bin/rwi-mcp` 与 `profile.json`，支持通过 `NEXUS_RWI_MCP_BIN`、`NEXUS_RWI_PROFILE` 或 `nexus-config` L1 配置项显式覆盖。
2. **默认首选路由（`ComputerUseIntentRouter`）+ 三级惰性水合**：
   - `ComputerUseIntentRouter` 识别一切涉及 GUI / 桌面 / 应用窗口 / 屏幕视觉 / 键鼠输入 / Live HUD / 真实浏览器的任务意图，无条件将 `nexus-computer-use`（`substrate: "rwi"`）选定为 **`preferred_primary`**，优先替代脆弱抢焦点的 `osascript` / `cliclick` / `screencapture` 临时脚本；按需触发 `LazyToolAssembler` Append-Only 挂载对应工具 Schema，保持首轮 `< 3,800 tokens` 预算与 KV-Cache 前缀不变性。
3. **L0 / L1 / L2 三级安全门禁与反自篡改硬阻断（Anti-Self-Tamper Gate）**：
   - **`L0` 只读探测**：`computer.targets`、`computer.discover`、`computer.observe`、`computer.snapshot`、`computer.verify`、`browser.snapshot` 免确认直通；
   - **`L1` 受控桌面写操作与活跃租约治理**：覆盖 `computer.claim`、`computer.act_checked`、`computer.click`、`computer.type_text`、`computer.hotkey`、`computer.js`、`computer.show_native_live`、`browser.act`；`nexusd` 全程追踪活跃目标租约（Active Lease），跨 CLI 与 Desktop 实时同步 Live HUD 状态，并提供 **`computer_use_emergency_stop`**（瞬时取消在途动作并释放全部租约）；
   - **`L2` 反自篡改硬拦截（`ERR_L2_FORBIDDEN_COMPUTER_USE_SELF_TAMPER`）**：无条件拦截一切指向 **`Nexus.app`（`dev.nexus.harness`）**、**`SecurityAgent`**、**`CoreServicesUIAgent`**、**`Keychain Access`** 或 **Touch ID 弹窗** 的写操作及 `computer.js` 脚本，从数学上阻断被 Prompt Injection 劫持的 Agent 点击自身 L1/L2“批准”弹窗（仅在 `CallerOrigin::VerifiedE2eHarness` + 带外一次性 `NEXUS_E2E_SESSION_TOKEN` 下受控放行对测试态 `Nexus.app` 的验收操作）。
4. **CLI + Desktop 统一伴侣控制面**：
   - **CLI**：提供 `nexus computer status | targets | route | stop` 原生命令，并在 `nexus doctor` 中内建 RWI 二进制、`profile.json` 与 `rwi-agent` 健康自检；
   - **Desktop（`Nexus.app`）**：内置经 UIOS 设计治理的 **Computer Use (RWI) Companion Card** 以及窗口顶栏实时活跃租约指示器与一键 **Emergency Stop** 按钮。
