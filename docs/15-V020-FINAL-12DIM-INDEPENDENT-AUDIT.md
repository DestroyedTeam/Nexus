# Nexus `v0.2.0` 终审（Phase 4 / `v0.2.0-M4` + `M3-F1~F4` 收口）独立专业 12 维评审与发版门禁报告

- **评审角色**：长驻独立严格终审官（Nexus Top-21 Reviewer，对产品源码与测试用例严格只读）
- **被审提交**：`main @ a1e4c26`（基准对比 `e198eb1..a1e4c26`，41 files changed，`+11,592 / -1,298`）
- **评审日期**：2026-12-06
- **综合裁决**：
  - **Phase 4 (`v0.2.0-M4`) 架构与体验里程碑**：**`CONDITIONAL PASS`（有条件通过）**
  - **`v0.2.0` 正式发版 / Git Tag 门禁**：**`HOLD`（暂缓打 `v0.2.0` Tag，须先完成 `M4-B1 ~ M4-B4` 四项 Pre-Tag 阻断热修并复验）**
- **综合评分**：
  - **12 维专业加权总分**：**`88.2 / 100`**（精确值 `88.16`，较 M3 `86.7` 提升 **`+1.5`**，较 M1 `78.4` 累计提升 **`+9.8`**）
  - **老 6 维兼容换算分**：**`89 / 100`**（精确均分 `89.33`，`88 / 87 / 91 / 92 / 90 / 88`）
  - **Top-21 严格实证排名**：**`1–21（不可识别）`**（本轮未重新执行 20 题 × 3 轮跨竞品统一 Arena 盲测，严格不虚报具体名次）

---

## 1. 全周期演进总览（`V4 → V4.1 → M1 → M2 → M3 → v0.2.0-M4`）

| 里程碑 | 基线提交 | 12 维加权总分 | 支柱 I (38%) | 支柱 II (24%) | 支柱 III (24%) | 支柱 IV (14%) | 老 6 维换算 | 门禁结论 |
|---|---|---:|---:|---:|---:|---:|---:|---|
| `V4` 基线 | — | — | — | — | — | — | `72` | 历史基线 |
| `V4.1` 终审 | `v0.1.0` | — | — | — | — | — | `81` (+9) | `PASS`（发布 `v0.1.0`） |
| `v0.2.0-M1` | `6d080d5` | **`78.4`** | `79.6` | `76.5` | `78.4` | `78.5` | `83` (+2) | `CONDITIONAL PASS`（开启 R1–R4） |
| `v0.2.0-M2` | `847f49f` | **`81.8`** (+3.4) | `82.7` | `79.5` | `83.9` | `79.5` | `86` (+3) | `CONDITIONAL PASS`（核销 R1–R4，提出 M2-K1~K4） |
| `v0.2.0-M3` | `e198eb1` | **`86.7`** (+4.9) | `86.6` | `85.1` | `88.8` | `86.0` | `88` (+2) | `PASS`（进入 Phase 4，附轻度抛光 M3-F1~F4） |
| **`v0.2.0-M4`（本轮终审）** | **`a1e4c26`** | **`88.2`** (+1.5) | **`87.7`** (+1.1) | **`86.0`** (+0.9) | **`90.8`** (+2.0) | **`88.5`** (+2.5) | **`89`** (+1) | **M4 `CONDITIONAL PASS` / `v0.2.0` Tag `HOLD`** |

> **核心判断**：Nexus 在视觉工艺、游戏式双层设置、三场景动态壁纸与 63 工具 MCP 外部控制面架构上已经跨入高完成度区间（支柱 III 首破 **90.8/100**，全仓 **327 项自动化测试 100% 通过**，`M3-F1~F4` 全部核销）。但独立深挖源码后发现了 **4 项高确定性 Pre-Tag 阻断项**（其中 2 项为 P0 真机断链/安全边界旁路：`M4-B1` 守护进程重启解析 `pid=` 失败、`M4-B2` 外部 MCP 绕过 `is_human_origin`；1 项发布版本号漂移 `M4-B3`；1 项设置项键名/枚举漂移与吞错假成功 `M4-B4`）。只要先完成一轮定向 `v0.2.0-rc1` Hotfix 修复上述阻断项，Nexus 即可无条件突破 **90.5+ / 100** 并正式签发 `v0.2.0` GA。

---

## 2. 独立一手机器验证清单（零信任实测）

| 验证项 | 实测命令 / 工具 | 实测结果 | 证据结论 |
|---|---|---|---|
| **Git 提交与冻结测试红线** | `git diff 935f49b -- apps/desktop/src/test/t25_v4_desktop_parity.test.tsx crates/nexus-cli/tests/v4_p0_cli_red.rs crates/nexus-cli/tests/approval_race_tui.rs` | `0 bytes`（严格零修改） | **PASS** |
| **零残留静态扫描** | `rg '<select\b' apps/desktop/src`；禁用 Antigravity 模型 ID 扫描 | 原生 `<select>` **0 命中**；禁用模型 ID **0 命中** | **PASS** |
| **前端 Vitest 全量回归** | `cd apps/desktop && npx vitest run` | **8 test files, 49 passed, 0 failed**（5.54s） | **PASS** |
| **Rust 全仓 Workspace 测试** | `cargo test --workspace --quiet` | **278 passed, 0 failed, 1 ignored**（跨 72 个测试目标） | **PASS** |
| **Phase 4 专项后端/MCP 契约测试** | `nexusd --test phase4_control_plane` + `nexus-cli --test phase4_mcp_control_plane` | 6 + 3 = **9 passed, 0 failed** | **PASS** |
| **实时 `nexus mcp-server --stdio` 冒烟** | `target/debug/nexus mcp-server --stdio` 实发 `initialize` / `tools/list` / `resources/list` | `protocolVersion=2025-03-26`，**63 tools**，**8 resources**，但 **`serverInfo.version="0.1.0-alpha.0"`** 且 `capabilities` 仅含 `tools.listChanged=false` | **PASS（检出版本与 capabilities 缺口）** |
| **8 张 M4 Retina 截图完整性 & 人工像素审查** | Python `PIL.Image.verify()+load()`（`LOAD_TRUNCATED_IMAGES=False`）+ 逐张视觉复检 | 8/8 全部 `2880×1800 RGBA` 无截断；确认 M4-F1/F2/F3 与 M3-F1/F3 视觉落地 | **PASS（检出轻度 Markdown 嵌套微瑕）** |
| **动态演进短片元数据核验** | `ffprobe benchmarks/v020_m4_verify/v020_m4_motion.mp4` | H.264 `1600×1086 @ 12fps`，333 帧，27.75s（帧合成片，非 60fps 真机实录） | **VERIFIED（诚实标注边界）** |
| **全仓版本号一致性核验** | `grep version Cargo.toml crates/*/Cargo.toml apps/desktop/package.json apps/desktop/src-tauri/tauri.conf.json` | 根目录/CLI/Tauri/Web 为 `0.1.0-alpha.0`，`tauri.conf.json` 为 `0.1.0` | **FAIL（`M4-B3`）** |

---

## 3. 12 维专业评审明细（`M3 → v0.2.0-M4`）

| 维度 | 权重 | M3 | **M4** | 差值 | 核心正项证据 | 核心扣分证据（精确至源码行） |
|---|---:|---:|---:|---:|---|---|
| **D1 架构解耦与内核纯度** | 8% | 85 | **88** | `+3` | `builtin_config_catalog()` 59 项全量配置元数据与 `ConfigApplyMode` 协议化；63 项 MCP 外部控制面 0 Stub 直连 Wire RPC；`M3-F4` `plutil`/`sips` 全异步化 | `nexusd` 启动路径（`crates/nexusd/src/main.rs:14-95`, `server.rs:30-173`）尚未读取 `vault.nxcfg` 冷启动项；`ApplySettingsPreset` 跨 `vault` 与 `subagent-governance.json` 分两步写非单事务 |
| **D2 会话状态机与多代理编排** | 10% | 87 | **89** | `+2` | `M3-F1` 闭环：`SubAgentTreePanel` 正确识别 `completed`/`succeeded` 绿标（Shot 04 实证）+ `subagent.rs:158-196,383-385` 逐步累计并在取消/失败/级联终止时保留 Token；`M3-F2` turn 结束自动刷新定时任务 | 单步流中途中止（`subagent.rs:379` 早于 `acc.finish()`）仅保留前序已完成步 Token |
| **D3 持久化、事务与恢复可靠性** | 10% | 86 | **85** | **`-1`** | CAS 3 次重试写 L0 补丁、`M3-F2` `v4_scheduler.rs:106-197` 彻底移除 SQLite `let _ =` 静默吞错并显式返回 `ERR_SCHEDULER_STORAGE` | **`M4-B1`**：`commands.rs:756-757` 未剥离 `lock.rs:49` 的 `pid=` 前缀导致真机重启空转且 `App.tsx:4172-4183` 忽略 `restarted` 假报成功；**`M4-B4`**：`SettingsModal.tsx:554,589` 错键与吞错假报已保存；`config_rollback` 硬编码 `hot_reload` 且不重算 `pending_restart_keys` |
| **D4 工程代码质量与可维护性** | 10% | 88 | **89** | `+1` | 327 项自动化测试全绿、0 原生 `<select>`、0 禁用 Antigravity ID、0 字节冻结测试变更、M4-F1/F2/F3 二轮自检闭环 | 前后端配置键与枚举多处漂移（`ui.wallpaper.*` 漏 `"none"`、`ui.focus_style`、`ui.composer_density`、`session.compaction_threshold_pct`、`routing.role.session_primary`）；全仓版本仍停留在 `0.1.0-alpha.0`（`M4-B3`） |
| **D5 工具生态、Git/Worktree 与项目生命周期** | 10% | 86 | **89** | `+3` | `M3-F3` Project Wizard 默认 Worktree 链路（`App.tsx:2498`）、`init_script_output` Toast（`App.tsx:2535-2554`）、移除 `hasGitHubRemote` 误判、PR/Issue 安全 Markdown（Shot 07 实证）；`M3-F4` `git_pr.rs` 前导 `-` 注入防御；63 MCP 工具全覆盖项目/Git/PR/Issue/FinOps | `SettingsModal` 前端预设 `PERFORMANCE_PRESETS` 与后端 `builtin_settings_presets` 数值分叉（`75/82/90` vs `70/80/90`、`max_total 12` vs `8`） |
| **D6 权限策略、沙箱隔离与安全红线** | 8% | 87 | **83** | **`-4`** | `M3-F3` 零 `dangerouslySetInnerHTML` + `isSafeMarkdownHref` 白名单；`M3-F4` Git 参数注入加固；MCP `sensitive_config_key` 敏感键硬拒绝与脱敏 | **`M4-B2` 严重安全缺口**：`nexus mcp-server --stdio` 默认连特权 `nexusd-ui.sock`（`crates/nexus-cli/src/lib.rs:54,70-80`），在 `peer_auth.rs:171-210` 下使任意外部 MCP Host 自动获得 `CallerOrigin::VerifiedHumanSurface`，直接绕过全部 `is_human_origin` 高危操作门禁 |
| **D7 性能、延迟、内存与资源治理** | 6% | 81 | **85** | `+4` | 3 场景动态壁纸具备完整 GPU 预算节流（`low` 0fps / `balanced` ≤30fps / `high` ≤60fps）、`prefers-reduced-motion`、`visibilitychange` 后台冻结与零 `rAF` / observer 泄漏（`WallpaperLayer.tsx:322-507`）；3 档游戏式预设直控资源预算 | 仍缺少真实 macOS 长时 60fps 帧率/CPU/GPU/RSS 实测遥测曲线（`v020_m4_motion.mp4` 为 12fps 合成片） |
| **D8 信息架构、导航与认知负荷** | 8% | 88 | **91** | `+3` | 游戏式双层设置（简洁预设 vs 专业全控 6 分区）层次极佳；顶栏 `需重启 (1)` 胶囊 + 全局重启横幅 + 全域绿/琥珀 `apply_mode` 徽章直观清晰（Shot 01/05/06） | `App.tsx:4134-4136` `openSettingsOnTab` 忽略 `_tab` 参数导致点击重启入口无法直达 `MCP 与守护进程` 标签页；`SettingsModal.tsx:345-361` 未在打开时回填后端最新值；`M4-F4` 轻度文案/滚动微瑕 |
| **D9 视觉工艺、主题质感与多形态响应** | 9% | 91 | **92** | `+1` | 3 场景动态壁纸（`aurora_mesh`/`neural_grid`/`alpine_mist`）与 macOS Tahoe Dark & Light Liquid Glass 视觉融合度极高（Shot 01–08）；`M4-F2` 液态玻璃复选框蓝底白勾与 `M4-F3` Tab 6 单行全部精准修复 | **`M4-F5`**：`tauri.conf.json:36` CSP 缺 `media-src` 且 `img-src` 缺 `https:`/`blob:`、未配置 `assetProtocol`，导致桌面真机 `<video>` 与外链/本地图片壁纸被拦截回退；`neural-console` 不透明 `.nx-main-column` 遮盖工作区壁纸层 |
| **D10 CLI / TUI / 跨端协议一致性** | 7% | 87 | **89** | `+2` | `nexus mcp-server --stdio` 63 项强类型工具 + 8 项资源实时 JSON-RPC 2.0 实通；`M3-F4` TUI `/status` 命令落地 | `initialize` 缺少 `"resources"` capability 声明且版本号为 `0.1.0-alpha.0`；`config_rollback` 写死 `hot_reload` 且缺 `restart_required_keys`；`nexus://config/redacted` 仅返回 `ui.theme`（`M4-F6`） |
| **D11 测试覆盖、证据完整性与门禁纪律** | 7% | 89 | **91** | `+2` | 全仓 327 项测试（278 Rust + 49 Vitest）100% 实跑通过；8 张 2880×1800 Retina 截图无截断；自建二轮复验闭环并修正 M4-F1/F2/F3 | Shot 07 未点中带 HTML 注释的 `#15219`（`verified_comment_card_clicked: false`）；重启验证仅在外部独立 `NEXUS_UI_SOCKET` / Loopback 模式跑通，漏测了真实托管 `nexusd.lock` 进程重启路径 |
| **D12 竞品横向竞争力与创新差异化** | 7% | 83 | **86** | `+3` | 63 工具全能力外部 MCP 控制面、游戏式画质/性能分层预设、GPU 感知三场景动态壁纸在当前 AI 编程工作台赛道具备显著产品辨识度 | 尚未执行 20 题 × 3 轮跨竞品统一 Arena 复跑，**Top-21 严格实证排名维持 `1–21（不可识别）`** |

- **支柱小计**：
  - 支柱 I（核心内核与工程底盘 38%）：`87.7 / 100`（较 M3 `+1.1`）
  - 支柱 II（功能能力、安全与性能 24%）：`86.0 / 100`（较 M3 `+0.9`）
  - 支柱 III（交互、视觉与跨端一致性 24%）：`90.8 / 100`（较 M3 `+2.0`）
  - 支柱 IV（验证完备性与行业竞争力 14%）：`88.5 / 100`（较 M3 `+2.5`）
- **12 维加权总分**：`0.08×88 + 0.10×89 + 0.10×85 + 0.10×89 + 0.10×89 + 0.08×83 + 0.06×85 + 0.08×91 + 0.09×92 + 0.07×89 + 0.07×91 + 0.07×86 = 88.16 → 88.2 / 100`
- **老 6 维兼容换算**：架构内核 `88` / 工具安全 `87` / 交互 IA `91` / 视觉质感 `92` / CLI 与多端 `90` / 证据与性能 `88` → 均分 **`89.33 → 89 / 100`**

---

## 4. `M3-F1 ~ M3-F4` 遗留抛光核销矩阵（4 / 4 全部 PASS）

| 编号 | 问题描述 | 代码与像素核验结果 | 结论 |
|---|---|---|---|
| **M3-F1** | `SubAgentTreePanel` `completed` 绿标 + 失败/终止节点 Token 保留 | `apps/desktop/src/components/SubAgentTreePanel.tsx:28-29,103,114-116` 同步兼容 `completed`/`succeeded`（Shot 04 四节点全显绿色 `✓ 已完成`）；`crates/nexusd/src/kernel/subagent.rs:158-196,383-385` + `v3_session.rs:404-451,716` + `v3_control.rs:658-671` 实现每步累计与终止保留 | **PASS** |
| **M3-F2** | 定时任务 SQLite 静默吞错修复 + 结束态自动刷新 | `crates/nexusd/src/kernel/v4_scheduler.rs:106-197,474-519,636-641,724-817` 消除全部 SQLite `let _ =`，显式日志与 `ERR_SCHEDULER_STORAGE` 传播；`apps/desktop/src/App.tsx:1151,1317` 在 `turn_completed`/`turn_cancelled` 触发 `refreshScheduledTasks()` | **PASS** |
| **M3-F3** | Project Wizard 默认 Worktree 链路、`init_script_output` Toast、`hasGitHubRemote` 去误判、PR/Issue 安全 Markdown | `App.tsx:2498,2535-2554,4500,4538` 全部修复；`PrConsoleView.tsx:168-391` & `IssueConsoleView.tsx:126-342` 零 `dangerouslySetInnerHTML`，正则剥离 `<!-- ... -->` 并以 `isSafeMarkdownHref` 限制链接（Shot 07 像素实证） | **PASS** |
| **M3-F4** | `plutil`/`sips` 异步超时保护、Git 前导 `-` 防注入、CLI `/status` 命令 | `v3_session.rs:2008-2020,2054-2075` 改用 `tokio::process::Command` + `kill_on_drop(true)` + 4s timeout；`git_pr.rs:273-282,336-346,401-411` 增加 `validate_git_positional_arg` 与 `--` 分隔；`autocomplete.rs:339-344` + `tui/mod.rs:359-400` 落地 `/status` | **PASS** |

---

## 5. Pre-Tag 阻断项与专项整改清单（需主赛审在 `v0.2.0` 打 Tag 前收口）

### 5.1 P0 / P1 硬阻断项（必须完成方可签发 `v0.2.0` GA Tag）

1. **`M4-B1` [P0 — 真机守护进程重启断链 & 冷启动配置未消费]**
   - **现状铁证**：
     - `crates/nexusd/src/lock.rs:49` 写入 `pid={pid}\n`，而 `apps/desktop/src-tauri/src/commands.rs:756-757` 执行 `raw_pid.trim().parse::<u32>()` 未剥离 `"pid="` 前缀，导致托管本地 `nexusd` 永远无法收到 `SIGTERM`，返回 `restarted: false`；
     - `apps/desktop/src/App.tsx:4172-4183` 未检查 `result.restarted`，直接清空 `pendingRestartKeys` 并弹出“守护进程已重启”；
     - `crates/nexusd/src/main.rs:14-95` 与 `server.rs:30-173` 启动时未从 `vault.nxcfg` 读取已持久化的 `daemon.socket_dir`、`telemetry.otlp_endpoint`、`network.proxy_url` 等冷启动项。
   - **最小闭环修复要求**：
     1. `commands.rs:756-757` 支持 `strip_prefix("pid=")`（并按行解析）+ 单元测试覆盖真实 `pid=<n>\n` 格式；
     2. `App.tsx:4172-4183` 按 `result.restarted` 真实分支提示（若为外部/未重启进程则明确提示手动重启外部 `nexusd`，绝不伪造成功）；
     3. `nexusd` 启动时在 CLI/ENV 未显式覆盖的前提下读取 `vault.nxcfg` 中已声明的冷启动配置（至少覆盖 `telemetry.otlp_endpoint`、`network.proxy_url`、`daemon.enforce_apfs`），并补充真机冷启动生效集成测试。

2. **`M4-B2` [P0 安全 — 外部 MCP Host 绕过 `is_human_origin` 门禁]**
   - **现状铁证**：`crates/nexus-cli/src/lib.rs:54,70-80` 使 `nexus mcp-server --stdio` 默认直连特权 `nexusd-ui.sock`，在 `crates/nexus-policy/src/peer_auth.rs:171-210` 下任何由用户外部拉起的 MCP Host（Claude Desktop / Cursor / Codex）都被识别为 `CallerOrigin::VerifiedHumanSurface`，直接放行 `preset_apply`、`config_rollback`、`git_worktree_merge`、`git_branch_prune`、`pr_create`、`issue_create`、`marketplace_install`、`scheduled_task_*`、`subagent_tree_kill` 等全部高危写操作。
   - **最小闭环修复要求**：
     1. `nexus mcp-server --stdio` 默认连接受限 `nexusd-agent.sock`（或在握手/环境变量显式声明 `ClientKind::ExternalMcp` 使 `nexusd` 归类为 `CallerOrigin::AgentSubprocess` / 独立 `ExternalMcpClient` 身份），除非用户显式传入 `--privileged-ui-socket` 并在配置中开启受控授权开关；
     2. 在 `phase4_mcp_control_plane` 中增加负向安全测试，实证默认模式下外部 MCP 调用受保护写操作会触发 `ERR_ORIGIN_FORBIDDEN` 或 L1 人类审批门禁，而不是静默放行。

3. **`M4-B3` [P0 发版元信息 — 全仓版本升级至 `0.2.0`]**
   - **现状铁证**：`Cargo.toml`、`apps/desktop/src-tauri/Cargo.toml`、`apps/desktop/package.json` 均为 `0.1.0-alpha.0`，`apps/desktop/src-tauri/tauri.conf.json` 为 `0.1.0`，`nexus mcp-server --stdio` 实时上报 `0.1.0-alpha.0`。
   - **最小闭环修复要求**：统一同步工作区 `Cargo.toml`、`apps/desktop/src-tauri/Cargo.toml`、`apps/desktop/package.json`、`apps/desktop/src-tauri/tauri.conf.json` 至 `0.2.0`，并验证 `nexus mcp-server --stdio` `initialize` 返回 `"version": "0.2.0"`。

4. **`M4-B4` [P1 数据一致性 — 设置页键名/枚举对齐、初值回填与错误透传]**
   - **现状铁证**：
     - `crates/nexus-vault/src/schema.rs:863-872` 补齐 `"none"` 壁纸模式，消除 `eco_battery` 保存失败；
     - `apps/desktop/src/components/SettingsModal.tsx:554` 修正 `"session.compaction_threshold_pct"` → `"context.compaction_threshold_pct"`；
     - 对齐 `ui.focus_style`（前后端统一枚举）与 `ui.composer_density`（后端允许 `"spacious"` 或前端移除）；对齐前后端 3 套预设阈值（`75/82/90` vs `70/80/90`、`max_total 12` vs `8`）；
     - `SettingsModal.tsx:587-596` `handleSaveColdConfigKey` 必须检查 RPC 返回，遇 `L2Forbidden` / `L1Sensitive` / 校验错误时明确提示失败或走 L1 审批流，严禁假报已保存；
     - `App.tsx:4134-4136` 修复 `openSettingsOnTab(tab)` 使点击顶栏 `需重启 (1)` 或横幅“打开设置查看”直达 `daemon_mcp` 标签页；
     - `SettingsModal.tsx:345-361` 打开时通过 `getConfig` 回填持久化值。

### 5.2 P1 / P2 建议同步优化项（强烈建议随 `v0.2.0-rc1` 一并带走）

5. **`M4-F5` [P1 — Tauri CSP 与本地/外链动态壁纸可用性]**
   - 在 `apps/desktop/src-tauri/tauri.conf.json:36` 增补合理受控的 `media-src 'self' https: blob: asset: http://asset.localhost;` 与 `img-src` 对 `https:` / `blob:` 的支持，启用 `assetProtocol` 并为图片/视频壁纸补充原生文件选择器（`convertFileSrc`）；同时在 `neural-console` 材质有启用工作区壁纸时放通 `.nx-main-column` 背景透明度。
6. **`M4-F6` [P2 — MCP 契约细节补齐]**
   - 修复 `mcp_server.rs:1094-1104` `config_rollback` 硬编码 `hot_reload` 的问题（依据回滚涉及键动态计算 `apply_mode` 与 `restart_required_keys`）；在 `initialize` 的 `capabilities` 中补充 `"resources": {"listChanged": false}`；将 `nexus://config/redacted` 升级为完整脱敏配置视图；补齐 `appearance_set` / `session_fork` Schema 缺漏字段。
7. **`M4-F7` [P2 — 轻度视觉与文本抛光]**
   - 收敛 `M4-F4` 小幅中英混排（`GPU: balanced`、`MERMAID`）与设置页顶部预设条滚动半露裁切；增强 `renderSafeMarkdown` 在 `**...**` 粗体内部嵌套 `` `code` `` 的行内解析；在 `SubAgentTreePanel` 摘要区渲染轻量安全 Markdown 或剥离 `##` 标记。

---

## 6. 诚实边界声明（Anti-Inflation）

1. **Top-21 排名边界**：本轮未执行 20 题 × 3 轮跨竞品（Claude Code / Codex / OpenCode / Cursor / Cline / Roo / Aider / Goose 等）统一 Arena 实测，严格维持 **`1–21（不可识别）`**，不作主观推断名次。
2. **动态视频边界**：`benchmarks/v020_m4_verify/v020_m4_motion.mp4` 经 `ffprobe` 核验为 `1600×1086 @ 12fps`（333 帧 / 27.75s）多状态帧合成演进片，不能等同于真机 60fps 连续录屏性能基准。
3. **E2E 覆盖边界**：M4 验证脚本在 `NEXUS_UI_SOCKET` 外部守护进程隔离模式下运行，因此未命中真实本地 `nexusd.lock` 托管重启路径（正是本轮独立源码审计捕获 `M4-B1` 的原因）；Shot 07 展示的是实拉 `cli/cli #15245`（安全 Markdown 正常），未实际点击含 HTML 注释的 `#15219`（`verified_comment_card_clicked: false`），HTML 注释剥离由单元测试与源码正则（`IssueConsoleView.tsx:182`）交叉核实。

---

## 7. 最终裁决与放行路径

- **当前结论**：**Phase 4 (`v0.2.0-M4`) 架构与体验里程碑 `CONDITIONAL PASS`（88.2 / 100）**；**`v0.2.0` 正式 Tag 门禁 `HOLD`**。
- **一步直达 `v0.2.0` GA 放行条件**：请主赛审开启一轮轻量 **`v0.2.0-rc1` Pre-Tag Hotfix**，关闭 **`M4-B1 ~ M4-B4`**（建议一并带走 `M4-F5` CSP 与 `M4-F6` `config_rollback`/capabilities），补充 3 条定向回归测试（`pid=` 锁文件重启单测、外部 MCP `is_human_origin` 负向安全测试、`0.2.0` 版本号与配置键回填测试）后回传复审——预计 1 轮即可直接签发 **`v0.2.0` 正式 GA `PASS`（预期 ≥ 90.5 / 100）**！
