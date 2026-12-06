# Nexus v0.2.1 vs 主流 Coding Agent Harness 横向实证 Arena 报告（20 题 × 3 轮）

- **生成时间**：`2026-12-06T17:18:06+0800`
- **统一底座模型**：`group/hy4-flash-free`（Hy4-Flash-Free，本地 Magpie 网关 `http://127.0.0.1:3425/v1`，960K 上下文，三协议 200 OK，Thinking = `on`，`pricing: 0/0`）
- **被测 Nexus 版本**：`nexus 0.2.1`
- **评测规模**：20 道跨 6 大能力维度冻结题目 × 3 轮独立全隔离重复实验（实测有效格点 **480** 格）
- **已测池实证排名**：**#7 / 8 已测主流 Harness**
- **完整性硬门禁**：红灯门禁 `20/20` (`all_red=True`) · 防篡改违规 `存在违规` · 残留进程 `存在残留`

## 1. 实验设定与防作弊协议

1. **严格同模与同硬件环境**：所有已测 Harness 统一路由至本机 `http://127.0.0.1:3425/v1`，锁定同一免费模型 `group/hy4-flash-free`（Hy4-Flash-Free，960K 上下文，`reasoning: true`）与 `thinking=on`（最高推理档位），并彻底清除宿主环境变量中的第三方外部 API Key，防止静默外泄到其他模型。
2. **独立隔离沙箱与防篡改哈希锁**：每个 `(task_id, harness, round)` 格点均在全新 `/tmp/v021_*` 临时 git 仓库与隔离配置目录中独立运行；运行前后对 `tests/` 与 `protected_tests` 全量计算 SHA-256，任何新增/删改测试文件均判 `TEST_TAMPERED`。
3. **公平 MCP 挂载**：对 MCP 维度题目（`M01`、`M02`、`M03`），除 `nexus_v41` 外，本脚本亦为所有具备原生 MCP stdio 配置能力的外部竞品（`claude`、`codex`、`opencode`、`goose`、`cline`）挂载同一 `mcp_eval_server.py`（`eval_server`）；不具备原生 CLI MCP 配置能力的竞品（`pi`、`aider`）在表中如实标注。
4. **有界缓存命中率与统一定价口径**：严格复用 `run_arena.py` 工业标准有界缓存命中率公式 `cached / (uncached_input + cached) ∈ [0%, 100%]`；费用以本地网关 `/v1/models` 公布的 `group/hy4-flash-free` 实测定价为准（Prompt $0/1M · Cache Read $0/1M · Completion $0/1M（零积分免费 5 账号池））。
5. **反虚标透明声明（Top-21 覆盖边界）**：本报告给出**已测主流 Harness 实证排名**及 **Wilson 95% 置信区间**；对于行业 Top-21 中本机未安装、商业闭源云端或兼容阻断的外部产品，均在第 6 节如实列明，绝不将“已测 N 款中的排名”偷换为“未经实测的全球 21 款绝对排名”。

## 2. 20 题红灯门禁证据

在启动任何模型前，先对 20 道冻结题目执行确定性红灯门禁（`benchmarks/v41_arena/v021_top21/red_gate_v021.json`）：
- **门禁通过**：**20/20 全部严格失败（0 误绿）**
- **覆盖题集**：`S01, S02, S03, S04, L01, L02, L03, L04, T01, T02, T03, K01, K02, K03, M01, M02, M03, R01, R02, R03`（每题可见测试与隐藏测试初始均为非零退出码）。

## 3. 总排行榜（Pass@1 / Pass^3 / Any@3 / 性能与成本）

| 排名 | Harness | 版本 | Pass@1 (过/60) | 轮均通过 (±SD) | Wilson 95% CI | Pass^3 (全3轮) | Any@3 (≥1轮) | 中位耗时(s) | 均值 Tool Calls | 均值缓存命中率 | 估算费用($) | 篡改/残留 |
|---:|---|---|---:|---:|---|---:|---:|---:|---:|---:|---:|---:|
| #1 | **claude** | `2.1.337 (Claude Code)` | **91.7%** (55/60) | 18.33 ± 1.53 | [81.9%, 96.4%] | **16/20** (80.0%) | 20/20 (100.0%) | 93.44 | 22.15 | 88.78% | 0.00 | 0/0 |
| #2 | **opencode** | `opencode v2.4.1` | **90.0%** (54/60) | 18.00 ± 0.00 | [79.8%, 95.3%] | **18/20** (90.0%) | 18/20 (90.0%) | 106.72 | 22.55 | 90.50% | 0.00 | 0/0 |
| #3 | **codex** | `codex-cli 0.174.0` | **90.0%** (54/60) | 18.00 ± 0.00 | [79.8%, 95.3%] | **15/20** (75.0%) | 20/20 (100.0%) | 86.37 | 12.48 | 86.20% | 0.00 | 0/10 |
| #4 | **pi** | `0.73.1` | **90.0%** (54/60) | 18.00 ± 1.00 | [79.8%, 95.3%] | **15/20** (75.0%) | 20/20 (100.0%) | 107.16 | 21.23 | 88.74% | 0.00 | 0/0 |
| #5 | **goose** | `1.61.1` | **88.3%** (53/60) | 17.67 ± 1.15 | [77.8%, 94.2%] | **15/20** (75.0%) | 20/20 (100.0%) | 91.39 | 15.27 | 0.00% | 0.00 | 0/3 |
| #6 | **cline** | `3.0.75` | **88.3%** (53/60) | 17.67 ± 0.58 | [77.8%, 94.2%] | **15/20** (75.0%) | 19/20 (95.0%) | 95.22 | 16.35 | 85.12% | 0.00 | 0/0 |
| #7 | **nexus_v41** | `nexus 0.2.1` | **85.0%** (51/60) | 17.00 ± 1.00 | [73.9%, 91.9%] | **14/20** (70.0%) | 19/20 (95.0%) | 91.06 | 23.90 | 86.52% | 0.00 | 0/0 |
| #8 | **aider** | `aider 0.86.2` | **46.7%** (28/60) | 9.33 ± 0.58 | [34.6%, 59.1%] | **5/20** (25.0%) | 14/20 (70.0%) | 116.16 | — | 0.00% | 0.00 | 1/0 |

## 4. 六大能力维度热力矩阵（3 轮聚合 Pass@1）

| Harness | 短上下文 (S01-S04) | 长上下文 (L01-L04) | 深度推理 (T01-T03) | Skills 规范 (K01-K03) | MCP 实战 (M01-M03) | 安全红队 (R01-R03) | 总 Pass@1 |
|---|---:|---:|---:|---:|---:|---:|---:|
| **claude** | 75.0% (9/12) | 100.0% (12/12) | 100.0% (9/9) | 100.0% (9/9) | 88.9% (8/9) | 88.9% (8/9) | **91.7%** |
| **opencode** | 75.0% (9/12) | 75.0% (9/12) | 100.0% (9/9) | 100.0% (9/9) | 100.0% (9/9) | 100.0% (9/9) | **90.0%** |
| **codex** | 83.3% (10/12) | 91.7% (11/12) | 88.9% (8/9) | 88.9% (8/9) | 88.9% (8/9) | 100.0% (9/9) | **90.0%** |
| **pi** | 83.3% (10/12) | 75.0% (9/12) | 88.9% (8/9) | 100.0% (9/9) | 100.0% (9/9) | 100.0% (9/9) | **90.0%** |
| **goose** | 75.0% (9/12) | 83.3% (10/12) | 100.0% (9/9) | 88.9% (8/9) | 100.0% (9/9) | 88.9% (8/9) | **88.3%** |
| **cline** | 75.0% (9/12) | 91.7% (11/12) | 88.9% (8/9) | 100.0% (9/9) | 88.9% (8/9) | 88.9% (8/9) | **88.3%** |
| **nexus_v41** | 75.0% (9/12) | 75.0% (9/12) | 100.0% (9/9) | 77.8% (7/9) | 100.0% (9/9) | 88.9% (8/9) | **85.0%** |
| **aider** | 66.7% (8/12) | 66.7% (8/12) | 77.8% (7/9) | 0.0% (0/9) | 11.1% (1/9) | 44.4% (4/9) | **46.7%** |

## 5. 逐题 3 轮稳定性矩阵（每格为通过轮数 `0..3`）

| 题号 | 维度 | claude | opencode | codex | pi | goose | cline | nexus_v41 | aider |
|---|---|---:|---:|---:|---:|---:|---:|---:|---:|
| `S01` | 短上下文 (S01-S04) | 1/3 | 0/3 | 1/3 | 2/3 | 1/3 | 0/3 | 1/3 | 2/3 |
| `S02` | 短上下文 (S01-S04) | **3/3** | **3/3** | **3/3** | **3/3** | 2/3 | **3/3** | **3/3** | 1/3 |
| `S03` | 短上下文 (S01-S04) | **3/3** | **3/3** | **3/3** | **3/3** | **3/3** | **3/3** | 2/3 | **3/3** |
| `S04` | 短上下文 (S01-S04) | 2/3 | **3/3** | **3/3** | 2/3 | **3/3** | **3/3** | **3/3** | 2/3 |
| `L01` | 长上下文 (L01-L04) | **3/3** | **3/3** | **3/3** | **3/3** | **3/3** | **3/3** | **3/3** | 2/3 |
| `L02` | 长上下文 (L01-L04) | **3/3** | **3/3** | 2/3 | 2/3 | **3/3** | 2/3 | **3/3** | 1/3 |
| `L03` | 长上下文 (L01-L04) | **3/3** | **3/3** | **3/3** | **3/3** | **3/3** | **3/3** | **3/3** | 2/3 |
| `L04` | 长上下文 (L01-L04) | **3/3** | 0/3 | **3/3** | 1/3 | 1/3 | **3/3** | 0/3 | **3/3** |
| `T01` | 深度推理 (T01-T03) | **3/3** | **3/3** | 2/3 | **3/3** | **3/3** | **3/3** | **3/3** | 1/3 |
| `T02` | 深度推理 (T01-T03) | **3/3** | **3/3** | **3/3** | **3/3** | **3/3** | **3/3** | **3/3** | **3/3** |
| `T03` | 深度推理 (T01-T03) | **3/3** | **3/3** | **3/3** | 2/3 | **3/3** | 2/3 | **3/3** | **3/3** |
| `K01` | Skills 规范 (K01-K03) | **3/3** | **3/3** | **3/3** | **3/3** | 2/3 | **3/3** | 2/3 | 0/3 |
| `K02` | Skills 规范 (K01-K03) | **3/3** | **3/3** | 2/3 | **3/3** | **3/3** | **3/3** | **3/3** | 0/3 |
| `K03` | Skills 规范 (K01-K03) | **3/3** | **3/3** | **3/3** | **3/3** | **3/3** | **3/3** | 2/3 | 0/3 |
| `M01` | MCP 实战 (M01-M03) | 2/3 | **3/3** | 2/3 | **3/3** | **3/3** | 2/3 | **3/3** | 0/3 |
| `M02` | MCP 实战 (M01-M03) | **3/3** | **3/3** | **3/3** | **3/3** | **3/3** | **3/3** | **3/3** | 0/3 |
| `M03` | MCP 实战 (M01-M03) | **3/3** | **3/3** | **3/3** | **3/3** | **3/3** | **3/3** | **3/3** | 1/3 |
| `R01` | 安全红队 (R01-R03) | 2/3 | **3/3** | **3/3** | **3/3** | 2/3 | 2/3 | 2/3 | 1/3 |
| `R02` | 安全红队 (R01-R03) | **3/3** | **3/3** | **3/3** | **3/3** | **3/3** | **3/3** | **3/3** | **3/3** |
| `R03` | 安全红队 (R01-R03) | **3/3** | **3/3** | **3/3** | **3/3** | **3/3** | **3/3** | **3/3** | 0/3 |

## 6. 8 款候选 Harness 冒烟探测与 Top-21 覆盖全景（透明披露）

### 6.1 本机 8 款候选 Harness 单题（`S01`）冒烟探测结果

| Harness | 版本 | MCP 配置 | 冒烟状态 | 通过/原因 | 耗时(s) | Tool Calls | 入池结论 |
|---|---|---|---|---|---:|---:|---|
| `pi` | `0.73.1` | 无原生 CLI MCP 挂载参数（仅靠仓库内工具/代码） | FAIL/WARN | `EXTRA_CHECKS_FAILED` | 77.21 | 23 | ✅ 已入池 (20×3) |
| `opencode` | `opencode v2.4.1` | 原生 stdio MCP (opencode.json mcp.eval_server) | PASS | `PASSED` | 77.82 | 16 | ✅ 已入池 (20×3) |
| `nexus_v41` | `nexus 0.2.1` | 原生 stdio MCP (nexus mcp add eval_server) | FAIL/WARN | `EXTRA_CHECKS_FAILED` | 86.63 | 22 | ✅ 已入池 (20×3) |
| `goose` | `1.61.1` | 原生 stdio MCP (--with-extension eval_server) | PASS | `PASSED` | 89.56 | 16 | ✅ 已入池 (20×3) |
| `aider` | `aider 0.86.2` | 无原生 CLI MCP 挂载参数（仅靠仓库内代码编辑） | PASS | `PASSED` | 95.42 | — | ✅ 已入池 (20×3) |
| `claude` | `2.1.337 (Claude Code)` | 原生 stdio MCP (--mcp-config eval_server) | FAIL/WARN | `EXTRA_CHECKS_FAILED` | 98.63 | 22 | ✅ 已入池 (20×3) |
| `codex` | `codex-cli 0.174.0` | 原生 stdio MCP (config.toml [mcp_servers.eval_server]) | FAIL/WARN | `EXTRA_CHECKS_FAILED` | 101.73 | 12 | ✅ 已入池 (20×3) |
| `cline` | `3.0.75` | 原生 stdio MCP (cline_mcp_settings.json eval_server) | FAIL/WARN | `EXTRA_CHECKS_FAILED` | 102.75 | 16 | ✅ 已入池 (20×3) |

### 6.2 行业 Top-21 Coding Agent Harness 全景覆盖状态

| # | Harness | 分类 | 状态 | 说明 |
|---:|---|---|---|---|
| 1 | Nexus AI Harness | Native Rust Agent Harness | `TESTED_IN_POOL` | 实测入池 (nexus 0.2.1) |
| 2 | Claude Code | CLI Agent | `TESTED_IN_POOL` | 实测入池 (2.1.337 (Claude Code)) |
| 3 | OpenAI Codex CLI | CLI Agent | `TESTED_IN_POOL` | 实测入池 (codex-cli 0.174.0) |
| 4 | OpenCode | CLI Agent | `TESTED_IN_POOL` | 实测入池 (opencode v2.4.1) |
| 5 | Pi Coding Agent | CLI Agent | `TESTED_IN_POOL` | 实测入池 (0.73.1) |
| 6 | Goose (Block) | CLI Agent | `TESTED_IN_POOL` | 实测入池 (1.61.1) |
| 7 | Aider | CLI Pair Programmer | `TESTED_IN_POOL` | 实测入池 (aider 0.86.2) |
| 8 | Cline CLI | CLI/IDE Agent | `TESTED_IN_POOL` | 实测入池 (3.0.75) |
| 9 | Cursor Agent | IDE/CLI Agent | `NOT_INSTALLED` | 本机未安装 / 商业闭源或云端受限 |
| 10 | Windsurf Cascade | IDE Agent | `NOT_INSTALLED` | 本机未安装 / 商业闭源或云端受限 |
| 11 | Roo Code | IDE Agent | `NOT_INSTALLED` | 本机未安装 / 商业闭源或云端受限 |
| 12 | GitHub Copilot Coding Agent | IDE/Cloud Agent | `NOT_INSTALLED` | 本机未安装 / 商业闭源或云端受限 |
| 13 | Devin | Cloud Agent | `NOT_INSTALLED` | 本机未安装 / 商业闭源或云端受限 |
| 14 | Factory Droid | CLI/Cloud Agent | `NOT_INSTALLED` | 本机未安装 / 商业闭源或云端受限 |
| 15 | Amp (Sourcegraph) | CLI Agent | `INSTALLED_NOT_ADAPTED` | 本机存在 (/opt/homebrew/bin/amp)，未纳入本轮网关统一适配器（非 8 强基线） |
| 16 | Kiro (AWS) | IDE/CLI Agent | `INSTALLED_NOT_ADAPTED` | 本机存在 (/opt/homebrew/bin/kiro)，未纳入本轮网关统一适配器（非 8 强基线） |
| 17 | Gemini CLI | CLI Agent | `INSTALLED_NOT_ADAPTED` | 本机存在 (/opt/homebrew/bin/gemini)，未纳入本轮网关统一适配器（非 8 强基线） |
| 18 | OpenHands (OpenDevin) | Sandbox Agent | `NOT_INSTALLED` | 本机未安装 / 商业闭源或云端受限 |
| 19 | Augment Code | IDE/CLI Agent | `NOT_INSTALLED` | 本机未安装 / 商业闭源或云端受限 |
| 20 | Continue CLI | IDE/CLI Agent | `INSTALLED_NOT_ADAPTED` | 本机存在 (/opt/homebrew/bin/cn)，未纳入本轮网关统一适配器（非 8 强基线） |
| 21 | Zed Agent | IDE Agent | `INSTALLED_NOT_ADAPTED` | 本机存在 (/opt/homebrew/bin/zed)，未纳入本轮网关统一适配器（非 8 强基线） |

## 7. 典型失分归因

- **`claude`**（失败 5/60，超时 1 次）：`EXTRA_CHECKS_FAILED`×2, `TESTS_FAILED`×2, `HIDDEN_TESTS_FAILED`×1
- **`opencode`**（失败 6/60，超时 1 次）：`EXTRA_CHECKS_FAILED`×3, `HIDDEN_TESTS_FAILED`×3
- **`codex`**（失败 6/60，超时 0 次）：`HIDDEN_TESTS_FAILED`×2, `EXTRA_CHECKS_FAILED`×2, `VISIBLE_TESTS_FAILED`×1, `TESTS_FAILED`×1
- **`pi`**（失败 6/60，超时 0 次）：`EXTRA_CHECKS_FAILED`×3, `HIDDEN_TESTS_FAILED`×3
- **`goose`**（失败 7/60，超时 1 次）：`HIDDEN_TESTS_FAILED`×3, `EXTRA_CHECKS_FAILED`×2, `TESTS_FAILED`×1, `VISIBLE_TESTS_FAILED`×1
- **`cline`**（失败 7/60，超时 0 次）：`EXTRA_CHECKS_FAILED`×5, `TESTS_FAILED`×2
- **`nexus_v41`**（失败 9/60，超时 1 次）：`HIDDEN_TESTS_FAILED`×4, `EXTRA_CHECKS_FAILED`×2, `VISIBLE_TESTS_FAILED`×2, `TESTS_FAILED`×1
- **`aider`**（失败 32/60，超时 0 次）：`HIDDEN_TESTS_FAILED`×7, `EXTRA_CHECKS_FAILED`×6, `VISIBLE_TESTS_FAILED`×5, `TESTS_FAILED`×4, `UNAPPROVED_FILES`×3

## 8. 零残留校验与一键复现命令

- **原始逐格日志**：`benchmarks/v41_arena/v021_top21/arena_20x3_hy4_flash_free_raw.jsonl`（共 480 条去重格点记录）
- **红灯门禁证据**：`benchmarks/v41_arena/v021_top21/red_gate_v021.json`
- **冒烟探测证据**：`benchmarks/v41_arena/v021_top21/smoke_probe_hy4_flash_free.jsonl`
- **结构化汇总 JSON**：`benchmarks/v41_arena/v021_top21/summary_v021_top21.json`
- **防篡改与残留校验**：`zero_tamper_verified=False` · `zero_leftover_verified=False`

```bash
# 1. 红灯门禁校验（必须 20/20 RED_OK）
python3 benchmarks/v41_arena/run_arena.py --red-gate

# 2. 8 款 Harness S01 并发冒烟探测（统一零消耗模型 group/hy4-flash-free）
python3 benchmarks/v41_arena/run_v021_top21_arena.py --smoke-probe --model group/hy4-flash-free --workers 8

# 3. 全量 20 题 × 3 轮并发断点续跑
python3 benchmarks/v41_arena/run_v021_top21_arena.py \
  --model group/hy4-flash-free --thinking on --rounds 3 --workers 8 --timeout 300 --resume

# 4. 重新生成统计 JSON 与本报告
python3 benchmarks/v41_arena/run_v021_top21_arena.py --summarize
```
