//! Full bilingual (`简体中文 zh-CN` / `English en-US`) copy catalog for `nexus-cli` TUI.
//!
//! Craft invariant: Zero mixed Chinglish chrome. Every visible header, empty-state guide,
//! role label, drawer header, status-bar hint, modal, and local command toast switches
//! atomically when `state.locale` changes (`Ctrl+L` or `/lang`).

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TuiLocale {
    #[default]
    ZhCn,
    EnUs,
}

impl TuiLocale {
    /// Parses a vault/CLI language string (`"zh-CN"`, `"zh"`, `"en-US"`, `"en"`).
    pub fn from_config_str(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "zh" | "zh-cn" | "zh_cn" | "zh-hans" | "cn" | "chinese" | "中文" | "简体中文" => {
                Some(Self::ZhCn)
            }
            "en" | "en-us" | "en_us" | "en-gb" | "english" => Some(Self::EnUs),
            _ => None,
        }
    }

    /// Canonical value persisted under `["ui", "language"]` in `nexus-vault` / `nexusd`.
    pub const fn as_config_str(self) -> &'static str {
        match self {
            Self::ZhCn => "zh-CN",
            Self::EnUs => "en-US",
        }
    }

    /// Compact status-bar tag (`中文` / `EN`).
    pub const fn short_tag(self) -> &'static str {
        match self {
            Self::ZhCn => "中文",
            Self::EnUs => "EN",
        }
    }

    pub const fn toggle(self) -> Self {
        match self {
            Self::ZhCn => Self::EnUs,
            Self::EnUs => Self::ZhCn,
        }
    }

    // ── Row 0: Quiet Header ──────────────────────────────────────────────────

    pub const fn conn_uds(self) -> &'static str {
        match self {
            Self::ZhCn => "● 已连接 · UDS",
            Self::EnUs => "● Connected · UDS",
        }
    }

    pub const fn conn_loopback(self) -> &'static str {
        match self {
            Self::ZhCn => "● 本地回环",
            Self::EnUs => "● Loopback",
        }
    }

    pub const fn conn_reconnecting(self) -> &'static str {
        match self {
            Self::ZhCn => "↻ 重连中",
            Self::EnUs => "↻ Reconnecting",
        }
    }

    pub const fn conn_connecting(self) -> &'static str {
        match self {
            Self::ZhCn => "◌ 连接中",
            Self::EnUs => "◌ Connecting",
        }
    }

    pub const fn conn_offline(self) -> &'static str {
        match self {
            Self::ZhCn => "○ 离线",
            Self::EnUs => "○ Offline",
        }
    }

    pub const fn rwi_active_badge(self) -> &'static str {
        match self {
            Self::ZhCn => "● RWI 托管",
            Self::EnUs => "● RWI Active",
        }
    }

    pub const fn header_right_hints(self) -> &'static str {
        match self {
            Self::ZhCn => "[Ctrl+L 中文/EN] [?:帮助]",
            Self::EnUs => "[Ctrl+L 中文/EN] [?:Help]",
        }
    }

    pub const fn header_help_compact(self) -> &'static str {
        match self {
            Self::ZhCn => "[?:帮助]",
            Self::EnUs => "[?:Help]",
        }
    }

    pub const fn tiny_viewport_notice(self) -> &'static str {
        match self {
            Self::ZhCn => "Nexus 终端窗口过小，请放大窗口",
            Self::EnUs => "Nexus TUI — enlarge terminal window",
        }
    }

    // ── Empty Conversation Welcome Guide ─────────────────────────────────────

    pub const fn welcome_title(self) -> &'static str {
        match self {
            Self::ZhCn => "◆ 欢迎使用 Nexus 终端工作台",
            Self::EnUs => "◆ Welcome to Nexus Terminal",
        }
    }

    pub const fn welcome_subtitle(self) -> &'static str {
        match self {
            Self::ZhCn => "与 Nexus.app 实时共享会话、加密凭据库与 RWI 桌面操控",
            Self::EnUs => "Live shared sessions, encrypted vault, and RWI Computer Use with Nexus.app",
        }
    }

    pub const fn welcome_tips(self) -> [&'static str; 4] {
        match self {
            Self::ZhCn => [
                "• 提问与引用：直接输入问题、@文件 或 /read，输入 /help 查看斜杠命令",
                "• 会话切换：按 Ctrl+S 打开会话列表（n 新建 · / 模糊搜索）",
                "• 按需抽屉：Ctrl+D 展开文件变更 Diff · Ctrl+P 打开交互式终端",
                "• 语言与主题：Ctrl+L 切换 简体中文 / English · Alt+T 切换 Auto/Dark/Light",
            ],
            Self::EnUs => [
                "• Context & commands: Ask anything, @file or /read, or type /help",
                "• Switch sessions: Press Ctrl+S for session list (n new · / filter)",
                "• On-demand drawers: Ctrl+D for Diff view · Ctrl+P for interactive Terminal",
                "• Language & theme: Ctrl+L toggles 中文 / English · Alt+T cycles Auto/Dark/Light",
            ],
        }
    }

    // ── Transcript Role Labels & Indicators ──────────────────────────────────

    pub const fn role_user(self) -> &'static str {
        match self {
            Self::ZhCn => "你",
            Self::EnUs => "You",
        }
    }

    pub const fn role_assistant(self) -> &'static str {
        "Nexus"
    }

    pub fn reasoning_collapsed_label(self, chars: usize, streaming: bool) -> String {
        match self {
            Self::ZhCn => {
                let live = if streaming { " · 思考中…" } else { "" };
                format!("▸ 思考与工具轨迹 ({chars} 字{live} · Ctrl+O 展开)")
            }
            Self::EnUs => {
                let live = if streaming { " · thinking…" } else { "" };
                format!("▸ Reasoning & tools ({chars} chars{live} · Ctrl+O to expand)")
            }
        }
    }

    pub const fn reasoning_expanded_label(self, streaming: bool) -> &'static str {
        match (self, streaming) {
            (Self::ZhCn, true) => "▾ 思考与工具轨迹 · 实时思考中▍ (Ctrl+O 折叠)",
            (Self::ZhCn, false) => "▾ 思考与工具轨迹 (Ctrl+O 折叠)",
            (Self::EnUs, true) => "▾ Reasoning & tools · thinking▍ (Ctrl+O to collapse)",
            (Self::EnUs, false) => "▾ Reasoning & tools (Ctrl+O to collapse)",
        }
    }

    pub fn scroll_up_badge(self, offset: u16) -> String {
        match self {
            Self::ZhCn => format!("[↑+{offset} · G回底]"),
            Self::EnUs => format!("[↑+{offset} · G bottom]"),
        }
    }

    pub const fn transcript_focus_badge(self) -> &'static str {
        match self {
            Self::ZhCn => "◆ 历史浏览 (j/k 滚动 · g/G 顶/底 · i 输入)",
            Self::EnUs => "◆ Transcript (j/k scroll · g/G top/bottom · i input)",
        }
    }

    pub fn milestone_session_created(self, title: &str) -> String {
        match self {
            Self::ZhCn => format!("会话已就绪：{title}"),
            Self::EnUs => format!("Session ready: {title}"),
        }
    }

    pub fn milestone_approval_pending(self, title: &str, summary: &str) -> String {
        match self {
            Self::ZhCn => format!("⏸ 等待 L1 敏感审批：{title} ({summary})"),
            Self::EnUs => format!("⏸ Awaiting L1 approval: {title} ({summary})"),
        }
    }

    pub fn milestone_turn_completed(self, summary: &str) -> String {
        match self {
            Self::ZhCn => format!("✓ 回合完成：{summary}"),
            Self::EnUs => format!("✓ Turn completed: {summary}"),
        }
    }

    // ── Composer & Drawers ───────────────────────────────────────────────────

    pub const fn composer_placeholder(self) -> &'static str {
        match self {
            Self::ZhCn => "输入问题、/命令 或桌面操控指令（Enter 发送 · Alt+Enter 换行）",
            Self::EnUs => "Ask anything, /command, or Computer Use task (Enter send · Alt+Enter newline)",
        }
    }

    pub fn diff_drawer_title(self, scroll: u16, max_scroll: u16, total_lines: usize) -> String {
        match self {
            Self::ZhCn => {
                if scroll > 0 {
                    format!("变更 Diff [+{scroll}/{max_scroll} · g回顶 · ^D关闭]")
                } else if max_scroll > 0 {
                    format!("变更 Diff [共{total_lines}行 · j/k滚动 · ^D关闭]")
                } else {
                    "变更 Diff [^D关闭]".to_string()
                }
            }
            Self::EnUs => {
                if scroll > 0 {
                    format!("Diff [+{scroll}/{max_scroll} · g top · ^D close]")
                } else if max_scroll > 0 {
                    format!("Diff [{total_lines} lines · j/k scroll · ^D close]")
                } else {
                    "Diff [^D close]".to_string()
                }
            }
        }
    }

    pub const fn empty_diff_placeholder(self) -> &'static str {
        match self {
            Self::ZhCn => "  (暂无文件变更 Diff)",
            Self::EnUs => "  (No file changes)",
        }
    }

    pub const fn pty_drawer_title(self, focused: bool) -> &'static str {
        match (self, focused) {
            (Self::ZhCn, true) => "交互终端 PTY [直通输入 · Esc返回输入 · ^P关闭]",
            (Self::ZhCn, false) => "终端 PTY [Tab聚焦输入 · ^P关闭]",
            (Self::EnUs, true) => "Interactive PTY [Live stdin · Esc input · ^P close]",
            (Self::EnUs, false) => "Terminal PTY [Tab focus · ^P close]",
        }
    }

    pub const fn pty_idle_placeholder(self) -> &'static str {
        match self {
            Self::ZhCn => "$ (终端就绪 — 聚焦后可直接输入命令)",
            Self::EnUs => "$ (terminal ready — focus to type commands)",
        }
    }

    // ── Row H-1: Calm Status Bar ─────────────────────────────────────────────

    pub const fn no_session_label(self) -> &'static str {
        match self {
            Self::ZhCn => "未连接会话",
            Self::EnUs => "No session",
        }
    }

    pub fn status_bar_hints(self, session_count: usize) -> [String; 6] {
        match self {
            Self::ZhCn => [
                format!("^S 会话({session_count})"),
                "^D 变更".to_string(),
                "^P 终端".to_string(),
                "^L 中/EN".to_string(),
                "?:帮助".to_string(),
                "q 退出".to_string(),
            ],
            Self::EnUs => [
                format!("^S Sessions({session_count})"),
                "^D Diff".to_string(),
                "^P Term".to_string(),
                "^L 中/EN".to_string(),
                "?:Help".to_string(),
                "q Quit".to_string(),
            ],
        }
    }

    pub const fn status_bar_pty_hints(self) -> &'static str {
        match self {
            Self::ZhCn => "终端输入态 · Esc 返回对话 · ^P 关闭",
            Self::EnUs => "PTY Focus · Esc composer · ^P close",
        }
    }

    pub const fn status_bar_approval_hints(self) -> &'static str {
        match self {
            Self::ZhCn => "[y]批准  [a]本会话批准  [n/Esc]拒绝  [j/k]滚审",
            Self::EnUs => "[y]Approve  [a]Session  [n/Esc]Deny  [j/k]Scroll",
        }
    }

    // ── Modals ───────────────────────────────────────────────────────────────

    pub fn l1_modal_header(self, queue_total: usize, rev: u64, ses_label: &str) -> String {
        match self {
            Self::ZhCn => {
                format!(" ⚠ L1 敏感变更审批 [!{queue_total}] (rev#{rev} · {ses_label}) ")
            }
            Self::EnUs => {
                format!(" ⚠ L1 Sensitive Approval [!{queue_total}] (rev#{rev} · {ses_label}) ")
            }
        }
    }

    pub const fn l1_id_label(self) -> &'static str {
        match self {
            Self::ZhCn => "审批单号: ",
            Self::EnUs => "Approval: ",
        }
    }

    pub const fn l1_title_label(self) -> &'static str {
        match self {
            Self::ZhCn => "变更标题: ",
            Self::EnUs => "Action:   ",
        }
    }

    pub const fn l1_summary_label(self) -> &'static str {
        match self {
            Self::ZhCn => "风险摘要: ",
            Self::EnUs => "Reason:   ",
        }
    }

    pub fn l1_diff_scroll_tag(self, start: usize, end: usize, total: usize) -> String {
        match self {
            Self::ZhCn => format!("── [Diff {start}..{end}/{total} · j/k滚审] "),
            Self::EnUs => format!("── [Diff {start}..{end}/{total} · j/k scroll] "),
        }
    }

    pub const fn l1_action_bar(self) -> &'static str {
        match self {
            Self::ZhCn => " [y] 批准  [a] 本会话批准  [n/Esc] 拒绝  [j/k] 滚审Diff (与 Nexus.app 实时互消) ",
            Self::EnUs => " [y] Approve  [a] Allow Session  [n/Esc] Deny  [j/k] Scroll Diff (Nexus.app synced) ",
        }
    }

    pub fn session_modal_title(self, filtering: bool, filter: &str) -> String {
        match self {
            Self::ZhCn => {
                if filtering {
                    format!("会话切换 · 搜索 /{filter}▏ (Enter确认 · Esc清空)")
                } else if !filter.is_empty() {
                    format!("会话切换 [/{filter}] (↑/↓选择 · Enter切换 · n新建 · Esc关闭)")
                } else {
                    "会话切换 (↑/↓选择 · Enter切换 · n新建 · /搜索 · Esc关闭)".to_string()
                }
            }
            Self::EnUs => {
                if filtering {
                    format!("Switch Session · Filter /{filter}▏ (Enter apply · Esc clear)")
                } else if !filter.is_empty() {
                    format!("Switch Session [/{filter}] (↑/↓ select · Enter attach · n new · Esc close)")
                } else {
                    "Switch Session (↑/↓ select · Enter attach · n new · / filter · Esc close)".to_string()
                }
            }
        }
    }

    pub const fn session_modal_empty(self) -> &'static str {
        match self {
            Self::ZhCn => "  (无匹配会话 — 按 n 新建会话，或按 Esc 关闭)",
            Self::EnUs => "  (No matching sessions — press n to create, or Esc to close)",
        }
    }

    pub const fn new_session_default_title(self) -> &'static str {
        match self {
            Self::ZhCn => "新建交互会话",
            Self::EnUs => "New Interactive Session",
        }
    }

    pub const fn help_modal_title(self) -> &'static str {
        match self {
            Self::ZhCn => "Nexus 快捷键与斜杠命令 (? / Esc 关闭)",
            Self::EnUs => "Nexus Shortcuts & Slash Commands (? / Esc to close)",
        }
    }

    pub const fn help_modal_rows(self) -> &'static [&'static str] {
        match self {
            Self::ZhCn => &[
                "Enter / Alt+Enter   发送消息 / 在输入框内插入换行（3..6行自适应）",
                "Ctrl+S  (/sessions) 打开或关闭会话切换浮层（j/k选择 · Enter切换 · n新建）",
                "Ctrl+D  (/diff)     展开或收起右侧/底部文件变更 Diff 抽屉",
                "Ctrl+P  (/pty)      打开交互式终端抽屉（直接输入命令 · Esc 返回输入框）",
                "Ctrl+O              展开或折叠当前回合思考与工具轨迹",
                "Ctrl+L  (/lang)     实时切换 简体中文 / English 并同步至 nexusd",
                "Alt+T   (/theme)    切换终端外观模式 Auto（跟随终端）/ Dark / Light",
                "Tab / Esc           在可见区域间切换焦点 / 从输入或终端返回上一层",
                "j/k · g/G           浏览态上下滚动历史消息或 Diff / g 跳顶 · G 回底",
                "y / a / n           L1 敏感审批：批准本次 / 本会话批准 / 拒绝",
                "/clear · q / ^Q     清空当前屏幕消息 / 安全退出 TUI（后台会话继续运行）",
            ],
            Self::EnUs => &[
                "Enter / Alt+Enter   Send prompt / Insert newline in composer (3..6 rows)",
                "Ctrl+S  (/sessions) Toggle Session Switcher modal (j/k · Enter · n new)",
                "Ctrl+D  (/diff)     Toggle Diff changes split drawer",
                "Ctrl+P  (/pty)      Open interactive Terminal drawer (Esc returns to input)",
                "Ctrl+O              Expand or collapse Reasoning & tools trace",
                "Ctrl+L  (/lang)     Toggle 简体中文 / English live & sync to nexusd",
                "Alt+T   (/theme)    Cycle appearance Auto (terminal native) / Dark / Light",
                "Tab / Esc           Cycle focus across open panes / Return from PTY or input",
                "j/k · g/G           Scroll transcript or Diff / g top · G bottom",
                "y / a / n           L1 Approval: Approve once / Allow for session / Deny",
                "/clear · q / ^Q     Clear screen transcript / Quit TUI (daemon keeps running)",
            ],
        }
    }

    // ── Local Toast Feedback ─────────────────────────────────────────────────

    pub const fn toast_locale_switched(self) -> &'static str {
        match self {
            Self::ZhCn => "界面语言已切换为简体中文",
            Self::EnUs => "Display language set to English",
        }
    }

    pub fn toast_theme_switched(self, theme_label: &str) -> String {
        match self {
            Self::ZhCn => format!("终端外观已切换为 {theme_label}"),
            Self::EnUs => format!("Appearance theme set to {theme_label}"),
        }
    }

    pub const fn toast_cleared(self) -> &'static str {
        match self {
            Self::ZhCn => "已清空当前会话屏幕消息",
            Self::EnUs => "Cleared transcript view",
        }
    }

    pub const fn toast_diff_toggled(self, open: bool) -> &'static str {
        match (self, open) {
            (Self::ZhCn, true) => "已展开文件变更 Diff 抽屉 (^D 关闭)",
            (Self::ZhCn, false) => "已收起文件变更 Diff 抽屉",
            (Self::EnUs, true) => "Opened Diff drawer (^D to close)",
            (Self::EnUs, false) => "Closed Diff drawer",
        }
    }

    pub const fn toast_pty_toggled(self, open: bool) -> &'static str {
        match (self, open) {
            (Self::ZhCn, true) => "已打开交互式终端 (^P 关闭 · Esc 返回对话)",
            (Self::ZhCn, false) => "已关闭交互式终端",
            (Self::EnUs, true) => "Opened interactive Terminal (^P close · Esc input)",
            (Self::EnUs, false) => "Closed interactive Terminal",
        }
    }

    pub const fn toast_lang_usage(self) -> &'static str {
        match self {
            Self::ZhCn => "用法：/lang [zh|en]",
            Self::EnUs => "Usage: /lang [zh|en]",
        }
    }

    pub const fn toast_theme_usage(self) -> &'static str {
        match self {
            Self::ZhCn => "用法：/theme [auto|dark|light]",
            Self::EnUs => "Usage: /theme [auto|dark|light]",
        }
    }
}
