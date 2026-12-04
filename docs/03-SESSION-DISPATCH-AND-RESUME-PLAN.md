# Nexus 长期 Thread 派发拓扑、开发节奏与简历同步策略（V2 定稿）

> 更新日期：2026-12-04  
> 核心原则：**长期 Session 全部在 T3 Code 对应项目下承载为独立的顶层长期 Thread（绑定隔离 Git Worktree 与完全正交目录），主线程下的后台 SubAgent 仅作临时、无上下文污染的专项调研/审查/单测之用。**

---

## 一、T3 Code 顶层长期 Thread 拓扑（全局分工总表）

所有长期 Thread 均采用 **Antigravity · Gemini 4 Carbon (High)**（严禁使用旧版低阶模型），在 **Phase 0 契约骨架提交至 `main`** 后并行启动：

```mermaid
flowchart TB
    S0["S0 · 主控架构与合流编排 Thread (当前主线程)<br/>目录: Cargo.toml / schemas/ / crates/nexus-{types,protocol} / docs/<br/>职责: 冻结公共协议契约 · 里程碑合流审查 · 协调跨端联调"]

    subgraph NexusThreads["Nexus 项目下的独立顶层长期 Thread (各自绑定隔离 Git Worktree)"]
        T1["T1 · 统一 Rust 后端内核 (branch: feat/nexus-backend)<br/>目录: crates/nexus-{vault,policy,storage,memory,graph,session,pty-shim}, crates/nexusd<br/>职责: CLI 与 Desktop 唯一共享内核 + 零信任加密 Vault + L0/L1/L2 与反自篡改策略机 + 弹性 StateGraph"]
        T2["T2 · 模型网关、内置MCP与双市场 (branch: feat/nexus-ecosystem)<br/>目录: crates/nexus-{providers,tools,mcp}<br/>职责: 合规订阅+第三方/MLX网关 · Hashline+2PC+LSP · 8大内置MCP(含nexus-computer-use/RWI首选桥) · 双市场 · Worktree/PR"]
        T3["T3 · CLI & TUI 终端展示层 (branch: feat/nexus-cli)<br/>目录: crates/nexus-cli<br/>职责: 纯视图客户端对接 nexusd-ui.sock · Ratatui TUI + Headless CLI + 终端 L1 审批 + nexus computer/doctor · 终端直测"]
        T4["T4 · macOS Desktop 前端与原生壳 (branch: feat/nexus-desktop)<br/>目录: apps/desktop<br/>职责: Tauri v2 + React 19 对接同一 nexusd-ui.sock · UIOS RWI 伴侣卡片与顶栏租约急停 · Touch ID L2 · AXDOMIdentifier 全语义暴露"]
        T5["T5 · 双通道验收与竞品横评 (M3 合流后启动 · branch: feat/nexus-qa-bench)<br/>目录: tests/e2e/ / benchmarks/<br/>职责: 内置 nexus-ui-auto MCP × 外部 RWI 双通道真机验收 · GT-01~GT-08 同任务横评输出详尽报告"]
    end

    subgraph ResumeThread["Personal Title 项目下的独立顶层长期 Thread"]
        TR["TR · 简历长期维护专项 (Personal Title · root checkout)<br/>职责: 当前立出 2026-12 版 (RWI/UIOS/NemessixPaste，严禁写入未完 Nexus)<br/>待 T5 验收报告出炉后再追加 Nexus 实测战绩"]
    end

    S0 -->|"Phase 0 契约合入 main 后并行派生 Worktree"| T1
    S0 --> T2
    S0 --> T3
    S0 --> T4
    T1 -.->|"共享 nexus-protocol 契约"| T2
    T1 -.->|"同一 nexusd-ui.sock"| T3
    T1 -.->|"同一 nexusd-ui.sock"| T4
    T1 --> T5
    T2 --> T5
    T3 --> T5
    T4 --> T5
    T5 -->|"产出真实回归数与对比评测报告"| TR
```

---

## 二、长期 Thread 内部「零污染临时 SubAgent」使用规范

每个顶层长期 Thread（`T1 ~ T5`、`TR`）维护各自领域的**长期上下文连续性**，但在其内部遇到以下场景时，主动通过临时 SubAgent（空上下文或最小切片）解决，绝不让脏日志或大段参考源码污染长期 Thread 上下文：
1. **单点源码/Crate 核查**（如临时查 `codex-rs` Seatbelt 细节、`rmcp` API 签名、`WKWebView` IME 补丁细节）；
2. **独立单元测试/红队越权测试编写**（给明确输入契约与断言规则，生成后回收）；
3. **独立只读代码评审与 UI Quality OS 防自嗨核验**（实现者不自批；所有 UI/UX 涉及桌面端与 TUI 交互均须经过 **UI Quality OS** `uios-studio` / `uios-design-review` / `uios-verify` 独立闭环，必要时联动 `UI OS PLUGIN` 专项线程协助定制与评审）。

---

## 三、分阶段合流里程碑（M0 → M4）

- **M0（契约冻结 · 当前会话立即落盘）**：Clean-Slate Rust 2024 Workspace、`nexus-types`（含 Computer Use 路由/租约/急停契约与 `ERR_L2_FORBIDDEN_COMPUTER_USE_SELF_TAMPER` 错误码）、`nexus-protocol`（9 字节二进制多路复用编解码 + 双层游标 + 乐观 CAS + 内存 Loopback Mock）及各正交 Crate 骨架提交至 `main`，解除 `T1/T2/T3/T4` 并行阻塞。
- **M1（核心闭环 · `T1 + T3` 首轮合流）**：`nexus-vault`（Keychain + `XChaCha20-Poly1305` + 防回滚）、`nexus-policy`（双 Socket + Seatbelt + `audit_token_t` + L2 反自篡改硬阻断策略表）、`nexus-storage` / `nexus-memory`、`nexus-graph` / `nexus-session`、`nexusd` + `nexus-pty-shim` 与 `nexus-cli`（含 `nexus computer status|targets|route|stop` 及 `nexus doctor` RWI 健康检查）联调跑通，完成终端原生直测与 `A1~A6` 越权红蓝测试。
- **M2（全生态接入 · `T2` 合流进 `nexusd`）**：接入双轨 `nexus-providers`（合规订阅 + 第三方/MLX + 5 角色路由）、`Hashline + 2PC CAS + LSP`、**8 大第一方内置 MCP**（`nexus-config`、`nexus-memory`、`nexus-session`、`nexus-git-pr`、`nexus-artifacts`、`nexus-marketplace`、`nexus-ui-auto` 及第 8 支柱 **`nexus-computer-use`**：进程外 `rwi-mcp --profile ...` JSON-RPC 2.0 `2025-03-26` stdio 桥接 `RWI Agent.app` 零 GPL 污染、`ComputerUseIntentRouter` 默认首选 `rwi` 基板、`LazyToolAssembler` `< 3,800 tokens` Append-Only 装配、L1 租约同步与 `computer_use_emergency_stop`）、`.claude-plugin`/`SKILL.md`/MCP 市场与 Git Worktree/PR 闭环。
- **M3（macOS 精品桌面端 · `T4` 联调合流）**：`Nexus.app` (Tauri v2) 直连同一 `nexusd-ui.sock`，跑通 CLI ↔ Desktop 同 Session 毫秒同步（Token 流、PTY、Diff、审批弹窗瞬时互消、Live HUD 活跃租约同步）、UIOS 治理的 **Computer Use (RWI) Companion Card** 与顶栏活跃租约指示器 + 一键 **Emergency Stop**、Touch ID L2 安全中心、状态图画布与完整 `AXDOMIdentifier` 语义树。
- **M4（双通道真机验收 + 同任务横评出炉 · 启动 `T5`）**：执行内置 `nexus-ui-auto` MCP × 外部 `RWI` 并行交叉真机验收，跑完 **`GT-01 ~ GT-08` 八大黄金用例**（含 `GT-08`：RWI 原生 Computer Use 首选路由、L1 租约急停与 `ERR_L2_FORBIDDEN_COMPUTER_USE_SELF_TAMPER` 反自篡改红队门禁验收）对比 **Codex、Claude Code、Pi、DSH、OMP**，交付 `docs/04-BENCHMARK-EVALUATION-REPORT.md`；随后通知长期简历会话 `TR` 追加 Nexus 实测成果。

---

## 四、简历长期维护策略（由独立长期 Thread `TR` 承载）

- **当前立即推进（2026-12 版，已启动 `TR`）**：在 `/Volumes/ChatGPT/Personal Title` 严格遵循 3 页 A4、禁用词红线与真实证据账本，将 **RWI**（升级至最新回归与 41/42 工具双模）、**UI Quality OS v0.15.0**（新增独立条目，突出 10-skill 与 DirectionLock 独立评审防自嗨）和 **NemessixPaste v0.2.0**（升级为三端开源 + `nemessix-core` Rust 核心 + SPAKE2 v3 E2EE + 离线 OCR + 剪贴板 MCP）更新并编译校验输出新版 PDF。**严禁写入尚未开发验收的 `Nexus`。**
- **未来追加（Stage R2）**：待 `T5` 交付真实回归数据与竞品同任务对比评测报告后，回到 `TR` 长期会话将 `Nexus` 写入简历头条并附真实可核验战绩。
