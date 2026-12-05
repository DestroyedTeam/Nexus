# Nexus Release CLI TUI 隔离 Vault 实机回放验证报告（D10 收口）

**验证日期**：2026-12-06  
**实机二进制**：
- Daemon：`target/release/nexusd --serve --data-dir "$ISO/data" --socket-dir "$ISO" --file-key-anchor`
- CLI TUI：`target/release/nexus --socket "$ISO/nexusd-ui.sock" --no-auto-spawn`（默认 Primary-Screen Inline 模式，未启用 `--fullscreen`）
- 真实模型后端：本机 Magpie 本地网关（`http://127.0.0.1:3425/v1`，模型 `group/chatgpt-auto`，凭据经隔离 Vault `config set-secret magpie.api_key [REDACTED]` 封存）
- 回放脚本：`benchmarks/v020_m3_verify/cli_tui_replay/run_cli_tui_replay.py`

---

## 1. 隔离与零污染合规审计

| 检查项 | 实测结果 | 证据 |
|---|---|---|
| 临时目录与文件密钥锚定 | **PASS** | `ISO=/tmp/nexus_m3_cli_tui.bqzx0bab` + `NEXUS_FILE_KEY_ANCHOR=1` + `--file-key-anchor`，零写入全局 `~/.config` / Keychain / `~/.local` |
| 凭据脱敏审计 | **PASS** | `grep` 扫描 `benchmarks/v020_m3_verify/cli_tui_replay/` 全目录返回 `ZERO_SECRETS_FOUND` |
| 进程零残留 | **PASS** | `pgrep -fl "nexus_m3_cli_tui"` 返回 `ZERO_RESIDUAL_PROCS` |
| 临时目录零残留 | **PASS** | `ls -d /tmp/nexus_m3_cli_tui.*` 返回 `ZERO_RESIDUAL_TMP` |
| 图像媒体完整性 | **PASS** | 全部 4 张 PNG 均经 `PIL.ImageFile.LOAD_TRUNCATED_IMAGES = False` + `Image.verify()` + `Image.load()` 校验通过（均为 `1600×1000 RGB`）并经人工目视复核 |

---

## 2. 四大实机交互状态逐项验收

### 2.1 状态一：欢迎页与连接状态（`01_cli_welcome_status.png`）
- **截图文件**：`screenshots/01_cli_welcome_status.png`（`1600×1000 RGB`，137,070 bytes）
- **实时 CLI `nexus status` 输出**（`logs/nexus_status.txt`，exit code `0`）：
  ```text
  Nexus Harness Status — transport=uds (v0.1.0-alpha.0) · sessions=0 · rwi=active · surface=primary-inline
  ```
- **实机目视与文本核验**（`logs/01_welcome.txt`）：
  - 顶栏显示 `NEXUS ● 已连接 · UDS · dev.nexus.harness` 与 `Ctrl+L 中文/EN · /help`；
  - 完整中文欢迎引导 `◆ 欢迎使用 Nexus 终端工作台`，清晰包含 `/status 查看状态`、`Ctrl+O 切换输出披露`、`Ctrl+D 变更分栏`；
  - 底部双行状态栏准确展示 `…/workspace (git:main) · ● UDS · [Ask] · group/chatgpt-auto · ● RWI · 中文` 与 `Ctrl+O 披露：标准`。
  - *客观记录*：欢迎页提示含 `/status 查看状态`，`nexus status` 子命令正常运行（rc=0），交互 TUI 内联斜杠命令当前提供 `/health`、`/context`、`/cost` 等实时状态指令（未另建 `/status` 别名），如实记录不粉饰。

### 2.2 状态二：真实模型回合 + `Ctrl+O` 三档实时折叠对比（`02_cli_ctrl_o_3tier_fold.png`）
- **截图文件**：`screenshots/02_cli_ctrl_o_3tier_fold.png`（`1600×1000 RGB`，270,986 bytes）
- **真实模型交互**：向 `group/chatgpt-auto` 发送真实读取任务（读取隔离仓库 `src/calculator.py` 并总结 4 个函数），真实触发 `fs_read` 工具调用（耗时 `12ms`）并返回准确中文回答（`add` / `subtract` / `multiply` / `safe_divide`）及 7 桶上下文预算卡（`9.4% · 4.9k / 400.0k`）。
- **同一回合连续 3 次按 `Ctrl+O`（`\x0f`）的真实差异对比**（`logs/02_ctrl_o_{compact,balanced,verbose}.txt`）：
  1. **Compact（精简档）**：右上角实时 Toast `输出披露：精简`，底栏 `Ctrl+O 披露：精简`，工具记录折叠为单行 `▸ [工具] fs_read · Read src/calculator.py (12ms) · 按 Ctrl+O 展开`；
  2. **Balanced（标准档）**：右上角实时 Toast `输出披露：标准`，底栏 `Ctrl+O 披露：标准`，呈现工具卡片 `● fs_read ✓ · Read src/calculator.py (12ms)` 与 `⎿ 输出已折叠（共 1 行 · 按 Ctrl+O 展开）`；
  3. **Verbose（全量档）**：右上角实时 Toast `输出披露：全量`，底栏 `Ctrl+O 披露：全量`，完整展开 `⎿ args: {"max_inline_bytes":16384,"path":"src/calculator.py"}` 与 `⎿ {"blake3_hex":"747f32a0...","kind":"text",...}`。

### 2.3 状态三：真实 L1 审批弹窗防穿透与按键批准（`03_cli_l1_approval_overlay.png`）
- **截图文件**：`screenshots/03_cli_l1_approval_overlay.png`（`1600×1000 RGB`，159,906 bytes）
- **实机触发链路**：在默认 `Ask` 权限模式下，发送真实代码修改指令（在 `src/calculator.py` 末尾新增 `power(base: float, exp: float) -> float`）。`nexusd` 实时拦截 `fs_edit_cas` 并推送真实 L1 审批单（`apr_01M93ZPGE8A8N7QWATGDYCXNTC · L1Sensitive`）。
- **防穿透与高对比度核验**（`logs/03_l1_approval.txt`）：
  - 居中无边框高对比度中文弹窗完整显示标题 `⚠ L1 敏感变更审批 [!1] (rev#26 · ...)`、审批单号、变更标题、风险摘要、带语法高亮的统一 Diff 预览（`@@ -17,3 +17,8 @@`、`22+ def power(...)`）及琥珀色高对比度快捷键操作栏 `[a/y] 批准 [s] 本会话批准 [d/n/Esc] 拒绝 [j/k] 滚审Diff (与 Nexus.app 实时互消)`；
  - 弹窗裁剪边界严格停留在输入框与底栏之上，底部输入框与 2 行状态栏（`[a/y] 批准 · [s] 本会话批准 · [d/n/Esc] 拒绝 · [j/k] 滚动`）100% 完整无穿透；
  - 真实发送按键 `y` 批准后，`fs_edit_cas` 立即落盘执行，隔离工作区 `git diff` 实测产生真实 `+5 -0` 变更（`logs/git_diff_after_approval.patch`）。

### 2.4 状态四：`Ctrl+D` Diff 分栏视图（`04_cli_ctrl_d_diff_split.png`）
- **截图文件**：`screenshots/04_cli_ctrl_d_diff_split.png`（`1600×1000 RGB`，209,948 bytes）
- **实机核验**（`logs/04_ctrl_d_diff_split.txt`）：
  - 审批落盘完成后按真实 `Ctrl+D`（`\x04`），顶栏右侧弹出中文 Toast `已展开文件变更 Diff 视图 (^D 关闭)`；
  - 左侧保留完整中文对话流、批准回执（`✓ Approved on CliTui#35562`）、2PC 暂存变更批次卡（`● 暂存变更批次 · fs_edit_cas · 1 file(s) · step 2 (1 个文件 · +5 -0)` 及 `/rollback` ID）与上下文 7 桶预算卡；
  - 右侧分栏清晰展示 `-- 变更 Diff [^D关闭] --`、`-- src/calculator.py --` 及完整语法高亮新增行 `22+ def power(base: float, exp: float) -> float:`；
  - 全屏中英文与 Box-Drawing / 符号清晰锐利，零乱码、零方框、零截断。

---

## 3. 交付产物索引
- 回放驱动与高清终端渲染脚本：`benchmarks/v020_m3_verify/cli_tui_replay/run_cli_tui_replay.py`
- 高清实机截图（全部 `1600×1000 RGB`，已 PIL 完整性验证 + 目视确认）：
  - `benchmarks/v020_m3_verify/cli_tui_replay/screenshots/01_cli_welcome_status.png`
  - `benchmarks/v020_m3_verify/cli_tui_replay/screenshots/02_cli_ctrl_o_3tier_fold.png`
  - `benchmarks/v020_m3_verify/cli_tui_replay/screenshots/03_cli_l1_approval_overlay.png`
  - `benchmarks/v020_m3_verify/cli_tui_replay/screenshots/04_cli_ctrl_d_diff_split.png`
- 脱敏实机文本帧与遥测日志：`benchmarks/v020_m3_verify/cli_tui_replay/logs/`
- Arena D12 评测修复回归报告：`benchmarks/v020_m3_verify/cli_tui_replay/ARENA_FIX_VERIFY.md`
