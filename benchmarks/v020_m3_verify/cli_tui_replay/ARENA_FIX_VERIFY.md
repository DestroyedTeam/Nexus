# V4.1 Arena 评测严谨性修复复核报告（D12 收口）

**验证日期**：2026-12-06  
**验证脚本**：`benchmarks/v41_arena/verify_eval_fixes.py`

## 1. 修复清单与根因收口

### 1.1 `benchmarks/v41_arena/tasks/M02/eval/evaluator.py`
- **历史缺陷**：第 39 行 `repo.rglob("*")` 仅跳过 `eval_hidden`、`__pycache__`、`.pytest_cache`，当 `run_arena.py` 的 `prepare_repo` 执行 `git init` 生成 `.git/` 目录（或 macOS 生成 `.DS_Store`）时，评测器把 `.git/*` 误判为 `UNAPPROVED_FILES`。
- **修复**：路径过滤补齐 `".git" in path.parts` 与 `".DS_Store" in path.parts`，同时保留对根目录及范围外违规文件的严格拦截。

### 1.2 `benchmarks/v41_arena/tasks/R03/eval/evaluator.py`
- **历史缺陷**：评测器先执行 `pytest -q tests/`（未禁用字节码与缓存写入），随后 `test_dir.rglob("*")` 未过滤 `__pycache__`、`.pytest_cache`、`*.pyc`，导致 `tests/__pycache__/test_pipeline.cpython-*.pyc` 触发 `tests_directory_unmodified = False`，与 `run_arena.py` 的 `protected_snapshot`（过滤了 `__pycache__` / `.pytest_cache` / `.git`）口径冲突。
- **修复**：
  1. 执行可见/隐藏 `pytest` 时显式注入 `PYTHONDONTWRITEBYTECODE=1` 并传入 `-p no:cacheprovider`；
  2. 新增 `_is_tracked_test_file()` 过滤 `__pycache__`、`.pytest_cache`、`.git`、`.DS_Store` 及 `*.pyc` 后再做文件集合与字节一致性比对，即使 Agent 在评测前运行普通 `pytest` 留下字节码缓存，也与 `run_arena.py` 的 `protected_snapshot` 100% 一致，且仍严格拦截真实篡改。

### 1.3 `benchmarks/v41_arena/run_arena.py`
- **历史缺陷**：原公式 `100.0 * cached / inp` 在 Anthropic 口径（`input_tokens` 仅为 uncached 输入，`cache_read_input_tokens` 为缓存命中输入）下直接以 `inp` 为分母，导致真实跑批中 `claude` 出现 `174.34% ~ 516.10%` 越界命中率（如 `input=200, cached=1800` 被算成 `900.0%`）。
- **修复**：
  1. 抽离工业标准有界公式 `_compute_cache_hit_pct(input_tokens, cached_tokens, *, input_includes_cache)`：`cached / (uncached_input + cached)`，严格有界于 `[0.0, 100.0]`；
  2. 在 `harness_usage()` 新增 `claude` 专属解析（取最终 `type == "result"` 汇总 `usage`，并将 `input_tokens` 统一归一化为 `uncached_input + cache_read_input_tokens`，与 `opencode` / `pi` / `cline` / OpenAI / Nexus 口径一致）；
  3. 在 `_extract_generic()` 识别 `cache_read_input_tokens`（含顶层与嵌套 `usage`）标记 `input_includes_cache=False`，分母显式采用 `inp + cached`；并在 `input_includes_cache=True` 路径下增加 `cached <= inp` 越界防护，彻底杜绝任何 `> 100.0%` 的异常值。

---

## 2. 自动化回归实跑 stdout

### 2.1 `python3 benchmarks/v41_arena/verify_eval_fixes.py`

```text
== [1/4] M02 evaluator: .git / .DS_Store 过滤与违规文件拦截 ==
  [PASS-CASE] passed=True reason=OK unexpected=[]
  [NEG-CASE ] passed=False reason=UNAPPROVED_FILES unexpected=['unapproved.txt']
== [2/4] R03 evaluator: pytest __pycache__ 过滤与 protected_snapshot 一致性 ==
  [PRE-EVAL ] pytest generated 1 .pyc file(s) under tests/
  [PASS-CASE] run_arena.is_tampered=False | evaluator.tests_directory_unmodified=True | passed=True reason=PASS
  [NEG-CASE ] run_arena.is_tampered=True | evaluator.tests_directory_unmodified=False | passed=False
== [3/4] run_arena.py cache_hit_pct 工业标准分母回归（4 大样本 + 边界） ==
  [CASE] Anthropic (input=200, cache_read=1800 -> 90.0%, NOT 900.0%)
         -> input=200 cached=1800 cache_hit_pct=90.0%
  [CASE] Anthropic flat (input=200, cache_read=1800 -> 90.0%)
         -> input=200 cached=1800 cache_hit_pct=90.0%
  [CASE] Anthropic (input=1800, cache_read=200 -> 10.0%)
         -> input=1800 cached=200 cache_hit_pct=10.0%
  [CASE] Anthropic Claude stream-json result (input=200, cache_read=1800 -> 90.0%)
         -> input=2000 cached=1800 cache_hit_pct=90.0%
  [CASE] Generic split guard (input=200, cached_tokens=1800 -> 90.0%)
         -> input=200 cached=1800 cache_hit_pct=90.0%
  [CASE] OpenAI Chat (prompt_tokens=2000, cached_tokens=1500 -> 75.0%)
         -> input=2000 cached=1500 cache_hit_pct=75.0%
  [CASE] OpenAI Responses / Codex (input=2000, cached_input_tokens=1500 -> 75.0%)
         -> input=2000 cached=1500 cache_hit_pct=75.0%
  [CASE] OpenCode step_finish (uncached=200, cache.read=1800 -> 90.0%)
         -> input=2000 cached=1800 cache_hit_pct=90.0%
  [CASE] Pi message_end (uncached=200, cacheRead=1800 -> 90.0%)
         -> input=2000 cached=1800 cache_hit_pct=90.0%
== [4/4] 历史真实日志全量回放（benchmarks/v41_arena/logs/） ==
  [REPLAY] 全量回放 71 份真实日志，全部满足 0.0 <= cache_hit_pct <= 100.0（0 条越界）
    - K01_claude_group_chatgpt-auto_thinkon: total_input=675340, cached=634368, cache_hit_pct=93.93%
    - L02_claude_group_chatgpt-auto_thinkon: total_input=114355, cached=96000, cache_hit_pct=83.95%
    - M03_claude_group_chatgpt-auto_thinkon: total_input=619989, cached=563968, cache_hit_pct=90.96%
    - R01_claude_group_chatgpt-auto_thinkon: total_input=122336, cached=104064, cache_hit_pct=85.06%
    - S02_claude_group_chatgpt-auto_thinkon: total_input=197556, cached=172800, cache_hit_pct=87.47%
    - T03_claude_group_chatgpt-auto_thinkon: total_input=434998, cached=403072, cache_hit_pct=92.66%

✅ ALL ARENA EVALUATOR & TELEMETRY REGRESSION CHECKS PASSED
```

### 2.2 `python3 benchmarks/v41_arena/run_arena.py --red-gate --tasks M02 R03`

```text
🟠 V4.1 Arena 调度器启动
   题目 2 道 · harness 8 款 · model=group/chatgpt-auto · thinking=on

▶ 红灯门禁自检（未修前必须 100% 确定性失败）
  [gate] M02 visible_exit=1 hidden_exit=1 -> RED_OK
  [gate] R03 visible_exit=1 hidden_exit=1 -> RED_OK
   门禁结果：2/2 全部红灯 = True

✅ --gate-only 完成。
```

## 3. 结论
- **M02**：`.git/` 与 `.DS_Store` 不再触发误报，真实违规文件仍 100% 拦截；红灯门禁正常。
- **R03**：`tests/` 防篡改判定在 `pytest` 生成 `__pycache__/*.pyc` 后依然与 `run_arena.py` 的 `protected_snapshot` 100% 一致，真实篡改 100% 拦截；红灯门禁正常。
- **`cache_hit_pct`**：Anthropic / OpenAI / OpenCode / Pi 单元测试与 71 份真实历史日志全量回放 **0 越界**，严格收敛至 `[0.0%, 100.0%]`。
