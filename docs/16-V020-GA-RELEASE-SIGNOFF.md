# Nexus `v0.2.0` 正式 GA 放行签发报告（`v0.2.0-rc1` Pre-Tag 复审）

- **评审角色**：长驻独立严格终审官（Nexus Top-21 Reviewer，对产品源码与测试用例严格只读）
- **被审提交**：`main @ 9f498f0`（对比上一轮 `HOLD` 提交 `a1e4c26..9f498f0`，39 files changed，`+3,029 / -211`）
- **前序记录**：上一轮 `M4` 独立评审与 `HOLD` 阻断清单见 [`docs/15-V020-FINAL-12DIM-INDEPENDENT-AUDIT.md`](file:///Users/vincentadamnemessis/.t3/projects/nexus/docs/15-V020-FINAL-12DIM-INDEPENDENT-AUDIT.md)
- **签发日期**：2026-12-06
- **最终发版门禁裁决**：**`PASS` — 正式批准签发 `v0.2.0` GA（放行打 `git tag v0.2.0` 并发布）**
- **最终综合评分**：
  - **12 维专业加权总分**：**`90.7 / 100`**（精确值 `90.70`，较 M4 HOLD `88.2` 提升 **`+2.5`**，较 M3 `86.7` 提升 **`+4.0`**，较 M1 `78.4` 全周期累计提升 **`+12.3`**）
  - **老 6 维兼容换算分**：**`92 / 100`**（精确均分 `91.67`，`91 / 90 / 93 / 94 / 92 / 90`）
  - **Top-21 严格实证排名**：**`1–21（不可识别）`**（本轮未重跑 20 题 × 3 轮跨竞品统一 Arena，严格维持反虚报红线）

---

## 1. 全周期演进总览（`V4 → V4.1 → M1 → M2 → M3 → M4(HOLD) → v0.2.0 GA`）

| 里程碑 | 提交 | 12 维加权总分 | 支柱 I (38%) | 支柱 II (24%) | 支柱 III (24%) | 支柱 IV (14%) | 老 6 维换算 | 门禁结论 |
|---|---|---:|---:|---:|---:|---:|---:|---|
| `V4` 基线 | — | — | — | — | — | — | `72` | 历史基线 |
| `V4.1` 终审 | `v0.1.0` | — | — | — | — | — | `81` (+9) | `PASS`（发布 `v0.1.0`） |
| `v0.2.0-M1` | `6d080d5` | `78.4` | `79.6` | `76.5` | `78.4` | `78.5` | `83` (+2) | `CONDITIONAL PASS` |
| `v0.2.0-M2` | `847f49f` | `81.8` (+3.4) | `82.7` | `79.5` | `83.9` | `79.5` | `86` (+3) | `CONDITIONAL PASS` |
| `v0.2.0-M3` | `e198eb1` | `86.7` (+4.9) | `86.6` | `85.1` | `88.8` | `86.0` | `88` (+2) | `PASS`（进 Phase 4） |
| `v0.2.0-M4` 首审 | `a1e4c26` | `88.2` (+1.5) | `87.7` | `86.0` | `90.8` | `88.5` | `89` (+1) | `HOLD`（4 项 Pre-Tag 阻断） |
| **`v0.2.0` GA 终审** | **`9f498f0`** | **`90.7`** (+2.5) | **`90.5`** (+2.8) | **`89.0`** (+3.0) | **`93.1`** (+2.3) | **`90.0`** (+1.5) | **`92`** (+3) | **`PASS`（正式放行 `v0.2.0`）** |

---

## 2. 独立一手实测与红线复核（`main @ 9f498f0`）

| 验证维度 | 实测命令 / 工具 | 一手实测结果 | 结论 |
|---|---|---|---|
| **冻结测试红线** | `git diff 935f49b -- apps/desktop/src/test/t25_v4_desktop_parity.test.tsx crates/nexus-cli/tests/v4_p0_cli_red.rs crates/nexus-cli/tests/approval_race_tui.rs` | `0 bytes`（严格零修改） | **PASS** |
| **零残留静态扫描** | `rg '<select\b' apps/desktop/src`；Antigravity 禁用模型 ID 全仓扫描 | 产品代码中原生 `<select>` **0 命中**（仅测试注释提及）；禁用模型 ID **0 命中** | **PASS** |
| **全仓版本号一致性** | `Cargo.toml` + `apps/desktop/src-tauri/Cargo.toml` + `package.json` + `tauri.conf.json` | 全仓统一为 **`0.2.0`**（全部 15 个 workspace crate 继承 `version.workspace = true`） | **PASS** |
| **Rust Workspace 全量测试** | `cargo test --workspace --quiet` | **281 passed, 0 failed, 1 ignored**（跨 72 个测试目标） | **PASS** |
| **Tauri Desktop 原生测试** | `cargo test --manifest-path apps/desktop/src-tauri/Cargo.toml --quiet` | **8 passed, 0 failed**（含 `parse_lockfile_pid` 全边界单测） | **PASS** |
| **Desktop Vitest 全量回归** | `cd apps/desktop && npx vitest run` | **8 test files, 53 passed, 0 failed**（4.76s） | **PASS** |
| **全仓自动化总计** | 上述三套独立实测汇总 | **342 / 342 通过，0 失败** | **PASS** |
| **Release 版 `nexus mcp-server` 实时冒烟** | `target/release/nexus mcp-server --stdio` 实发 `initialize` / `tools/list` / `resources/list` | `serverInfo: {"name":"nexus-mcp-server","version":"0.2.0"}`、`capabilities: {"resources":{"listChanged":false},"tools":{"listChanged":false}}`、**63 tools**、**8 resources** | **PASS** |
| **8 张 `0.2.0` Release 复拍 PNG 完整性 & 像素复核** | Python `PIL.Image.verify()+load()`（`LOAD_TRUNCATED_IMAGES=False`）+ 逐张视觉检查 | 8/8 全部 `2880×1800 RGBA` 全新复拍无截断；确认 Shot 01（3×2 网格 + `主题：深色 · 均衡 GPU`）、Shot 03（顶对齐）、Shot 04（剥离 `## `）、Shot 07（`**bold \`#15260\`**` 内联代码胶囊）全部到位 | **PASS** |

---

## 3. 4 项阻断（`M4-B1 ~ M4-B4`）与 3 项优化（`M4-F5 ~ M4-F7`）逐条核销

| 编号 | 级别 | 核销证据（精确源码行与实测结果） | 诚实残余说明（非阻断，转入 `v0.2.1`） | 结论 |
|---|---|---|---|---|
| **M4-B1** | P0 阻断 | `commands.rs:697-719,775-833` 新增 `parse_lockfile_pid` 精确剥离 `pid=` 前缀（`pid > 1` 在调用点 `781-783` 守卫），Tauri 单测 **8/8 PASS**；`App.tsx:4179-4222` & `SettingsModal.tsx:796-824` 严格校验 `result.restarted`，为 `false` 时保留 `pendingRestartKeys` 并 Toast 透传 `result.note`；`main.rs:14-105` & `server.rs:181-266` 实现 `DaemonColdConfig`（CLI/ENV > Vault 优先级）并将 `enforce_apfs`/`socket_dir`/`pty_shim_socket` 真实接入启动路径（`phase4_control_plane` 5/5 PASS） | `otlp_endpoint` 与 `proxy_url` 已加载并记入启动日志，但尚未接入实际 OTLP Exporter 与 `reqwest` 代理层；自定义 `~` 路径暂未做 tilde 展开 | **PASS（附 `v0.2.1` 注记）** |
| **M4-B2** | P0 安全 | `cli.rs:135-142` + `lib.rs:72-97` 使 `nexus mcp-server --stdio` 默认连受限 `nexusd-agent.sock` 且握手声明 `ClientKind::ExternalMcp`；`server.rs:502-512,588-597` 单调降级为 `CallerOrigin::AgentSubprocess`（即便手动指向 `nexusd-ui.sock` 亦不可提权）；19 项高危写 RPC 全部拦截默认 `ExternalMcp`；负向安全单测（`phase4_mcp_control_plane` 3/3 PASS）与 Release 真机实测（默认拒 `preset_apply`、`--privileged-ui-socket` 全通）双通过 | 19 项拦截中 10 项返回 `ERR_ORIGIN_FORBIDDEN`、9 项返回 `ERR_AGENT_PRIVILEGE_DENIED`（安全拦截等价，建议 `v0.2.1` 统一错误码）；L0 级 `daemon.*` 键建议 `v0.2.1` 升为 L1 防止受限代理修改 | **PASS（附 `v0.2.1` 注记）** |
| **M4-B3** | P0 卫生 | `Cargo.toml:22`、15 个 workspace crate、`package.json:4`、`src-tauri/Cargo.toml:7`、`tauri.conf.json:4` 全部统一为 **`0.2.0`**；实时 `target/release/nexus mcp-server --stdio` 返回 `"version":"0.2.0"` | 仅剩 `uds_client.rs:806` 一处无害 Loopback PTY 模拟横幅字符串 | **PASS** |
| **M4-B4** | P1 一致性 | `schema.rs:811-888` 补齐 `"none"` 壁纸模式、统一 `ui.focus_style` 与 `"spacious"`；前后端 3 档预设 100% 数值锁定（`75/82/90`、`max_total 8/24/48`、`max_depth 2/3/5`、`max_concurrent 2/6/10`）；`SettingsModal.tsx:491-557` 打开时通过 `getConfig` 回填 8 项持久化值、`711-719` 写入 `context.compaction_threshold_pct`、`232-271,768-794` 经 `resolveConfigWriteError` 严禁吞错假成功；`App.tsx:4142-4147` + `SettingsModal.tsx:482-489` 实现 `openSettingsOnTab("daemon_mcp")` 精准直达 | 无 | **PASS** |
| **M4-F5** | P1 优化 | `src-tauri/Cargo.toml:33` 启用 `protocol-asset`；`tauri.conf.json:36-40` CSP 补齐 `img-src` / `media-src`（`https:` / `blob:` / `asset:` / `http://asset.localhost`）并开启 `assetProtocol`（`$HOME/**`）；`App.tsx:4375` + `workbench.css:4778-4780` 放通 `neural-console` 工作区壁纸透明层 | 无 | **PASS** |
| **M4-F6** | P2 优化 | `mcp_server.rs:138-141` `initialize` 补齐 `"resources":{"listChanged":false}`；`1184-1203` `config_rollback` 动态查询 `GetDaemonRestartStatus` 返回真实 `apply_mode` 与 `restart_required_keys`；`204-277` `nexus://config/redacted` 输出完整脱敏配置树；`appearance_set` / `session_fork` Schema 补齐 | 后端 `manager.rs:721-726` `RollbackConfig` 当前 diff 4 个冷启动路径，建议 `v0.2.1` 扩至全量 17 个 `RestartRequired` 键 | **PASS** |
| **M4-F7** | P2 抛光 | `PrConsoleView.tsx:173-234` & `IssueConsoleView.tsx:131-192` 安全递归解析粗体嵌套内联代码（Shot 07 `**Multi-account support (stack #15260 ...)**` 像素实证）；Shot 01 3×2 壁纸预设网格 + `主题：深色 · 均衡 GPU` 中文化；Shot 03 顶对齐；`SubAgentTreePanel.tsx:101-108,324` 剥离 `## ` 前缀（Shot 04 像素实证） | 无 | **PASS** |

---

## 4. 12 维专业评审最终得分表（`M3 → M4 HOLD → v0.2.0 GA`）

| 维度 | 权重 | M3 | M4 HOLD | **v0.2.0 GA** | 较 M4 变化 | 最终定分依据 |
|---|---:|---:|---:|---:|---:|---|
| **D1 架构解耦与内核纯度** | 8% | 85 | 88 | **90** | `+2` | `DaemonColdConfig` 分层启动、`ExternalMcp` 独立协议身份、前后端预设单一真源；扣分保留 `otlp`/`proxy` 运行态接线待补 |
| **D2 会话状态机与多代理编排** | 10% | 87 | 89 | **90** | `+1` | `M3-F1/F2` 闭环稳固 + SubAgent 摘要规范化 + `session_fork` Schema 完整 |
| **D3 持久化、事务与恢复可靠性** | 10% | 86 | 85 | **90** | **`+5`** | `M4-B1` 重启真解析与诚实回馈、`M4-B4` 初值回填与错误透传、`M4-F6` 动态回滚检测全闭环；扣分保留 `otlp`/`proxy` 消费与 `RollbackConfig` 4→17 键扩展 |
| **D4 工程代码质量与可维护性** | 10% | 88 | 89 | **92** | `+3` | 342 项测试全绿、全仓 `0.2.0` 统一、键名/枚举/预设 100% 对齐、0 冻结改动、0 原生 `<select>` |
| **D5 工具生态、Git/Worktree 与项目生命周期** | 10% | 86 | 89 | **90** | `+1` | 63 工具 MCP 全域完整 + Project Wizard 排版与 Worktree 闭环 + 预设统一 |
| **D6 权限策略、沙箱隔离与安全红线** | 8% | 87 | 83 | **90** | **`+7`** | `M4-B2` 彻底关闭（默认 `ExternalMcp` 走受限 socket 且服务端单调降级，19 项高危写 RPC 硬拦截 + 双线验证）；扣分保留错误码统一与 L0 `daemon.*` 升 L1 建议 |
| **D7 性能、延迟、内存与资源治理** | 6% | 81 | 85 | **86** | `+1` | GPU 感知三场景动态壁纸 + `eco_battery` 零错误持久化；扣分保留真机 60fps 长时遥测采点缺失 |
| **D8 信息架构、导航与认知负荷** | 8% | 88 | 91 | **93** | `+2` | `openSettingsOnTab` 精准直达、真实初值回填与错态透传、中文化细节与 3×2 网格收口完毕 |
| **D9 视觉工艺、主题质感与多形态响应** | 9% | 91 | 92 | **94** | `+2` | `M4-F5` Tauri `protocol-asset` + CSP 全面打通 + `neural-console` 透光；`M4-F7` 全项像素实证 |
| **D10 CLI / TUI / 跨端协议一致性** | 7% | 87 | 89 | **92** | `+3` | Release 二进制实测 `0.2.0`、`resources` capability、63 工具 / 8 资源、完整脱敏树、`config_rollback` 动态契约 |
| **D11 测试覆盖、证据完整性与门禁纪律** | 7% | 89 | 91 | **93** | `+2` | 342 项测试（含安全负向/重启/冷启动专项）全绿 + 8 张 `0.2.0` Release 复拍 + 两轮严格门禁闭环 |
| **D12 竞品横向竞争力与创新差异化** | 7% | 83 | 86 | **87** | `+1` | 具备发版级差异化竞争力；**Top-21 严格实证排名维持 `1–21（不可识别）`** |

- **支柱终评**：支柱 I **`90.5`** · 支柱 II **`89.0`** · 支柱 III **`93.1`** · 支柱 IV **`90.0`**
- **12 维加权总分**：**`90.7 / 100`**（精确 `90.70`）｜**老 6 维兼容换算**：**`92 / 100`**（精确 `91.67`）

---

## 5. `v0.2.1` 非阻断后续演进建议与诚实边界

1. **Top-21 严格实证边界**：本轮仍未重跑 20 题 × 3 轮跨竞品统一 Arena，**严格维持 `1–21（不可识别）`**；若需锁定 Top-21 精确名次，建议在 `v0.2.0` 归档后独立执行 Arena 复测。
2. **`v0.2.1` 轻量技术债清单（不影响 `v0.2.0` GA 放行）**：
   - 将 `DaemonColdConfig.otlp_endpoint` 与 `proxy_url` 真实接入 OTLP Exporter 与 `reqwest` HTTP 客户端，并对 `daemon.socket_dir` / `daemon.pty_shim_socket` 增加 `~` 展开；
   - 统一 19 项受保护 RPC 的拒访错误码为 `ERR_ORIGIN_FORBIDDEN`，并评估将 `daemon.*` 键从 `L0` 升级至 `L1Sensitive`；
   - 将 `manager.rs:721-726` `RollbackConfig` 的冷启动 diff 覆盖面从 4 键扩展至全部 17 个 `RestartRequired` 键；
   - 补充真实 macOS 60fps 连续录屏与长时 CPU/GPU/RSS 性能基线曲线。

---

## 6. 最终签发结论

> **独立终审官正式签发：`Nexus v0.2.0` 达到 GA 发布门禁标准 —— `PASS`（12 维 `90.7 / 100` · 老 6 维 `92 / 100` · 342 / 342 测试全绿 · `M4-B1~B4` 与 `M4-F5~F7` 全部核销）。批准主控立即在 `main @ 9f498f0`（或合并本终审文档后）打 `v0.2.0` Git Tag 并执行正式发布！**
