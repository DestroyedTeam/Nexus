//! Full bilingual (`简体中文 zh-CN` / `English en-US`) copy catalog for `nexus-cli` V3 inline TUI.
//!
//! Craft invariant: Zero mixed Chinglish chrome. Every visible header, empty-state guide,
//! role label, tool/diff/graph/subagent card, interactive `AskUserQuestion` card, footer strip,
//! V3 runtime control cards, and local command toast switches atomically when `state.locale` changes.

use nexus_types::{
    ConfigRiskLevel, ModelRole, OutputDisclosureLevel, PermissionDecision, PermissionMode,
    PlanStatus,
};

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

    // ── Connection & Substrate Badges ────────────────────────────────────────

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
            Self::ZhCn => "● RWI",
            Self::EnUs => "● RWI",
        }
    }

    pub const fn header_right_hints(self) -> &'static str {
        match self {
            Self::ZhCn => "Ctrl+L 中文/EN · /help",
            Self::EnUs => "Ctrl+L 中文/EN · /help",
        }
    }

    pub const fn header_help_compact(self) -> &'static str {
        match self {
            Self::ZhCn => "/help",
            Self::EnUs => "/help",
        }
    }

    pub const fn tiny_viewport_notice(self) -> &'static str {
        match self {
            Self::ZhCn => "Nexus 终端窗口过小，请放大窗口",
            Self::EnUs => "Nexus TUI — enlarge terminal window",
        }
    }

    // ── Permission Mode Copy ─────────────────────────────────────────────────

    pub const fn permission_mode_short(self, mode: PermissionMode) -> &'static str {
        match (self, mode) {
            (Self::ZhCn, PermissionMode::Plan) => "规划",
            (Self::ZhCn, PermissionMode::Ask) => "询问",
            (Self::ZhCn, PermissionMode::AutoEdit) => "自动编辑",
            (Self::ZhCn, PermissionMode::FullAccess) => "全访问",
            (Self::EnUs, PermissionMode::Plan) => "Plan",
            (Self::EnUs, PermissionMode::Ask) => "Ask",
            (Self::EnUs, PermissionMode::AutoEdit) => "Auto-edit",
            (Self::EnUs, PermissionMode::FullAccess) => "Full access",
        }
    }

    pub const fn permission_mode_title(self, mode: PermissionMode) -> &'static str {
        match (self, mode) {
            (Self::ZhCn, PermissionMode::Plan) => "Plan（只读规划）",
            (Self::ZhCn, PermissionMode::Ask) => "Ask（写操作询问）",
            (Self::ZhCn, PermissionMode::AutoEdit) => "自动编辑（自动补丁）",
            (Self::ZhCn, PermissionMode::FullAccess) => "全访问（沙箱全自动）",
            (Self::EnUs, PermissionMode::Plan) => "Plan (Read-only)",
            (Self::EnUs, PermissionMode::Ask) => "Ask (Prompt on edits)",
            (Self::EnUs, PermissionMode::AutoEdit) => "Auto-edit (2PC auto-patch)",
            (Self::EnUs, PermissionMode::FullAccess) => "Full access (Sandboxed)",
        }
    }

    pub const fn plan_status_label(self, status: PlanStatus) -> &'static str {
        match (self, status) {
            (Self::ZhCn, PlanStatus::Draft) => "草案",
            (Self::ZhCn, PlanStatus::AwaitingApproval) => "等待审批",
            (Self::ZhCn, PlanStatus::Approved) => "已批准",
            (Self::ZhCn, PlanStatus::Rejected) => "已退回",
            (Self::ZhCn, PlanStatus::Executing) => "执行中",
            (Self::ZhCn, PlanStatus::Completed) => "已完成",
            (Self::EnUs, PlanStatus::Draft) => "Draft",
            (Self::EnUs, PlanStatus::AwaitingApproval) => "Awaiting approval",
            (Self::EnUs, PlanStatus::Approved) => "Approved",
            (Self::EnUs, PlanStatus::Rejected) => "Rejected",
            (Self::EnUs, PlanStatus::Executing) => "Executing",
            (Self::EnUs, PlanStatus::Completed) => "Completed",
        }
    }

    pub const fn model_role_label(self, role: ModelRole) -> &'static str {
        match (self, role) {
            (Self::ZhCn, ModelRole::SessionPrimary) => "主会话",
            (Self::ZhCn, ModelRole::SubagentExplore) => "探索子任务",
            (Self::ZhCn, ModelRole::SubagentImplement) => "实现子任务",
            (Self::ZhCn, ModelRole::SubagentReview) => "审查子任务",
            (Self::ZhCn, ModelRole::BackgroundUtility) => "后台辅助",
            (Self::EnUs, ModelRole::SessionPrimary) => "Primary session",
            (Self::EnUs, ModelRole::SubagentExplore) => "Explore subtask",
            (Self::EnUs, ModelRole::SubagentImplement) => "Implement subtask",
            (Self::EnUs, ModelRole::SubagentReview) => "Review subtask",
            (Self::EnUs, ModelRole::BackgroundUtility) => "Background utility",
        }
    }

    pub const fn config_risk_level_label(self, risk: ConfigRiskLevel) -> &'static str {
        match (self, risk) {
            (Self::ZhCn, ConfigRiskLevel::L0Safe) => "L0 安全",
            (Self::ZhCn, ConfigRiskLevel::L1Sensitive) => "L1 敏感",
            (Self::ZhCn, ConfigRiskLevel::L2Forbidden) => "L2 禁止",
            (Self::EnUs, ConfigRiskLevel::L0Safe) => "L0 safe",
            (Self::EnUs, ConfigRiskLevel::L1Sensitive) => "L1 sensitive",
            (Self::EnUs, ConfigRiskLevel::L2Forbidden) => "L2 forbidden",
        }
    }

    pub const fn permission_decision_label(self, decision: PermissionDecision) -> &'static str {
        match (self, decision) {
            (Self::ZhCn, PermissionDecision::Allow) => "允许",
            (Self::ZhCn, PermissionDecision::Ask) => "询问",
            (Self::ZhCn, PermissionDecision::Deny) => "拒绝",
            (Self::EnUs, PermissionDecision::Allow) => "Allow",
            (Self::EnUs, PermissionDecision::Ask) => "Ask",
            (Self::EnUs, PermissionDecision::Deny) => "Deny",
        }
    }

    pub fn toast_mode_switched(self, mode: PermissionMode) -> String {
        match self {
            Self::ZhCn => format!("权限模式已切换为 {}", self.permission_mode_title(mode)),
            Self::EnUs => format!("Permission mode set to {}", self.permission_mode_title(mode)),
        }
    }

    pub const fn full_access_confirmation(self) -> &'static str {
        match self {
            Self::ZhCn => "确认开启 Full Access 完全访问？按 y/Enter 确认，Esc/n 取消；或输入 /mode full-access confirm",
            Self::EnUs => "Enable Full Access? Press y/Enter to confirm, Esc/n to cancel; or type /mode full-access confirm",
        }
    }

    pub const fn full_access_cancelled(self) -> &'static str {
        match self {
            Self::ZhCn => "已取消开启 Full Access",
            Self::EnUs => "Full Access activation cancelled",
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
            Self::ZhCn => "原生主屏内联流式终端 · 与 Nexus.app 实时共享会话、加密凭据库与 RWI 操控",
            Self::EnUs => "Primary-screen inline harness · Live shared sessions, vault, and RWI with Nexus.app",
        }
    }

    pub const fn welcome_tips(self) -> [&'static str; 5] {
        match self {
            Self::ZhCn => [
                "• 引用与命令：输入 @ 模糊搜索工作区文件，输入 / 打开命令补全菜单，/status 查看状态",
                "• 运行态控制：Esc 中断运行回合 · Enter 排队 · Alt+Enter 实时纠偏 · Ctrl+X 急停 RWI",
                "• 会话与终端：Ctrl+K / Ctrl+S 切换会话 · Ctrl+P 交互终端 · Ctrl+D 变更视图",
                "• 智能与工作流：/btw 旁路问答（不打断） · /note 加权批注（权重 1.8） · /context · /plan · /goal · /skill · /undo",
                "• 快捷操作：Ctrl+O 切换输出披露 · Ctrl+D 变更分栏",
            ],
            Self::EnUs => [
                "• Context & commands: Type @ for fuzzy file picker, / for slash commands",
                "• Mid-turn control: Esc interrupt · Enter queue · Alt+Enter steer · Ctrl+X RWI stop",
                "• Sessions & shell: Ctrl+K / Ctrl+S sessions · Ctrl+P live PTY · Ctrl+D Diff",
                "• V3 workflows: /btw side Q&A (non-interrupting) · /note weighted annotation (1.8) · /context · /plan · /goal · /skill · /undo",
                "• Quick actions: Ctrl+O disclosure · Ctrl+D Diff split",
            ],
        }
    }

    // ── Transcript Role Labels & Structured Cards ────────────────────────────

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

    pub fn tool_output_collapsed_hint(self, line_count: usize) -> String {
        match self {
            Self::ZhCn => format!("⎿ 输出已折叠（共 {line_count} 行 · 按 Ctrl+O 展开）"),
            Self::EnUs => format!("⎿ Output collapsed ({line_count} lines · press Ctrl+O to expand)"),
        }
    }

    pub fn staged_diff_header(self, label: &str, files: usize, added: usize, removed: usize) -> String {
        match self {
            Self::ZhCn => format!("● 暂存变更批次 · {label} ({files} 个文件 · +{added} -{removed})"),
            Self::EnUs => format!("● Staged Diff Batch · {label} ({files} files · +{added} -{removed})"),
        }
    }

    pub fn staged_diff_rollback_hint(self, batch_id: &str) -> String {
        match self {
            Self::ZhCn => format!("回滚: /rollback {batch_id} 或 Ctrl+R · Ctrl+O 展开/折叠补丁"),
            Self::EnUs => format!("Rollback: /rollback {batch_id} or Ctrl+R · Ctrl+O toggle diff"),
        }
    }

    pub const fn subagent_role_tag(self, role: ModelRole) -> &'static str {
        self.model_role_label(role)
    }

    pub fn question_answered_trace(self, title: &str, summary: &str) -> String {
        match self {
            Self::ZhCn => format!("✓ 已回答 · {title}: {summary}"),
            Self::EnUs => format!("✓ Answered · {title}: {summary}"),
        }
    }

    pub fn question_pending_trace(self, title: &str) -> String {
        match self {
            Self::ZhCn => format!("◌ 等待澄清回答 · {title}"),
            Self::EnUs => format!("◌ Awaiting answer · {title}"),
        }
    }

    pub const fn question_other_label(self) -> &'static str {
        match self {
            Self::ZhCn => "Other...（输入自定义回答）",
            Self::EnUs => "Other... (Type custom answer)",
        }
    }

    pub const fn question_auto_decide_fallback(self) -> &'static str {
        match self {
            Self::ZhCn => "请按你的推荐方案自行决定并继续。",
            Self::EnUs => "Use your recommended option and continue.",
        }
    }

    pub const fn question_card_hints(self, multi_select: bool, multi_tabs: bool) -> &'static str {
        match (self, multi_select, multi_tabs) {
            (Self::ZhCn, true, true) => "↑/↓ 移动 · 1-9 选择 · Space 多选 · Tab 切题 · Enter 提交 · [s] 模型自行决定",
            (Self::ZhCn, true, false) => "↑/↓ 移动 · 1-9 选择 · Space 多选 · Enter 确认 · [s] 模型自行决定",
            (Self::ZhCn, false, true) => "↑/↓ 选择 · 1-9 直选 · Tab 切题 · Enter 确认 · [s] 模型自行决定",
            (Self::ZhCn, false, false) => "↑/↓ 选择 · 1-9 直选 · Enter 确认 · [s] 模型自行决定",
            (Self::EnUs, true, true) => "↑/↓ move · 1-9 select · Space toggle · Tab next tab · Enter submit · [s] decide",
            (Self::EnUs, true, false) => "↑/↓ move · 1-9 select · Space toggle · Enter confirm · [s] decide",
            (Self::EnUs, false, true) => "↑/↓ select · 1-9 direct · Tab switch · Enter confirm · [s] decide",
            (Self::EnUs, false, false) => "↑/↓ select · 1-9 direct · Enter confirm · [s] decide",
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
            Self::ZhCn => "输入问题、@文件、/命令 或桌面操控指令（Enter 发送 · Shift/Alt+Enter 换行）",
            Self::EnUs => "Ask anything, @file, /command, or Computer Use task (Enter send · Shift/Alt+Enter newline)",
        }
    }

    pub const fn composer_running_badge(self) -> &'static str {
        match self {
            Self::ZhCn => " ● 运行中 · Esc中断 · Enter排队 · Alt+Enter纠偏 ",
            Self::EnUs => " ● Running · Esc stop · Enter queue · Alt+Enter steer ",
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
            (Self::ZhCn, true) => "交互终端 PTY · 直通输入 · Esc返回输入 · ^P关闭",
            (Self::ZhCn, false) => "终端 PTY · Tab聚焦输入 · ^P关闭",
            (Self::EnUs, true) => "Interactive PTY · Live stdin · Esc input · ^P close",
            (Self::EnUs, false) => "Terminal PTY · Tab focus · ^P close",
        }
    }

    pub const fn pty_idle_placeholder(self) -> &'static str {
        match self {
            Self::ZhCn => "$ (终端就绪 — 聚焦后可直接输入命令)",
            Self::EnUs => "$ (terminal ready — focus to type commands)",
        }
    }

    // ── 2-Line Minimal Footer Strip ──────────────────────────────────────────

    pub const fn no_session_label(self) -> &'static str {
        match self {
            Self::ZhCn => "未连接会话",
            Self::EnUs => "No session",
        }
    }

    pub fn footer_shortcut_hints(
        self,
        session_count: usize,
        disclosure: OutputDisclosureLevel,
    ) -> String {
        let disclosure = self.disclosure_label(disclosure);
        match self {
            Self::ZhCn => format!(
                "Shift+Tab 切模式 · @文件 · /命令 · Ctrl+O 披露：{disclosure} · ^S 会话({session_count})"
            ),
            Self::EnUs => format!(
                "Shift+Tab Mode · @file · /cmd · Ctrl+O: {disclosure} · ^S Sessions({session_count})"
            ),
        }
    }

    pub fn status_bar_hints(
        self,
        session_count: usize,
        disclosure: OutputDisclosureLevel,
    ) -> [String; 6] {
        let disclosure = self.disclosure_label(disclosure);
        match self {
            Self::ZhCn => [
                "Shift+Tab 切模式".to_string(),
                "@文件 · /命令".to_string(),
                format!("Ctrl+O 披露：{disclosure}"),
                format!("^S 会话({session_count})"),
                "^P 终端".to_string(),
                "^L 中/EN".to_string(),
            ],
            Self::EnUs => [
                "Shift+Tab Mode".to_string(),
                "@file · /cmd".to_string(),
                format!("Ctrl+O: {disclosure}"),
                format!("^S Sessions({session_count})"),
                "^P Term".to_string(),
                "^L 中/EN".to_string(),
            ],
        }
    }

    pub const fn disclosure_label(self, disclosure: OutputDisclosureLevel) -> &'static str {
        match (self, disclosure) {
            (Self::ZhCn, OutputDisclosureLevel::Compact) => "精简",
            (Self::ZhCn, OutputDisclosureLevel::Balanced) => "标准",
            (Self::ZhCn, OutputDisclosureLevel::Verbose) => "全量",
            (Self::EnUs, OutputDisclosureLevel::Compact) => "Compact",
            (Self::EnUs, OutputDisclosureLevel::Balanced) => "Balanced",
            (Self::EnUs, OutputDisclosureLevel::Verbose) => "Verbose",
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
            Self::ZhCn => "[a/y] 批准 · [s] 本会话批准 · [d/n/Esc] 拒绝 · [j/k] 滚动",
            Self::EnUs => "[a/y] Approve · [s] Approve this session · [d/n/Esc] Deny · [j/k] Scroll",
        }
    }

    // ── Borderless Cards (L1 Approval / Session Switcher / Help) ─────────────

    pub fn l1_modal_header(self, queue_total: usize, rev: u64, ses_label: &str) -> String {
        match self {
            Self::ZhCn => {
                format!("⚠ L1 敏感变更审批 [!{queue_total}] (rev#{rev} · {ses_label})")
            }
            Self::EnUs => {
                format!("⚠ L1 Sensitive Approval [!{queue_total}] (rev#{rev} · {ses_label})")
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
            Self::ZhCn => format!("── Diff {start}..{end}/{total} · j/k滚审 "),
            Self::EnUs => format!("── Diff {start}..{end}/{total} · j/k scroll "),
        }
    }

    pub const fn l1_action_bar(self) -> &'static str {
        match self {
            Self::ZhCn => " [a/y] 批准  [s] 本会话批准  [d/n/Esc] 拒绝  [j/k] 滚审Diff (与 Nexus.app 实时互消) ",
            Self::EnUs => " [a/y] Approve  [s] Allow Session  [d/n/Esc] Deny  [j/k] Scroll Diff (Nexus.app synced) ",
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
                "Esc / Ctrl+C        运行中按 Esc 或首次 Ctrl+C 立即中断当前回合；空闲按 Ctrl+C 退出",
                "Enter / Alt+Enter   运行中 Enter 加入待发队列 · Alt+Enter (/steer) 实时纠偏当前回合",
                "Ctrl+X              RWI 桌面操控紧急制动（立即取消在途操作并释放所有窗口租约）",
                "Shift+Tab (/mode)   循环切换会话权限模式 Plan -> Ask -> AutoEdit -> FullAccess",
                "@文件 / /命令       实时工作区模糊文件选择器 / V3 全量斜杠命令补全菜单",
                "/btw 旁路问答（不打断） · /note 加权批注（1.8） · /context 7 桶预算 · /cost 会话账单",
                "/plan /goal /undo   结构化方案审批 / 带测试校验的自主闭环 / 原子撤销上一回合",
                "/skill /tasks /pin  激活 SKILL.md 技能 / 管理后台 PTY 与 SubAgent / 权重标注锚定",
                "Ctrl+K / Ctrl+S     打开会话切换卡片（j/k选择 · Enter切换 · n新建 · /过滤）",
                "Ctrl+O · ^P · ^D    展开折叠轨迹 · 交互式 PTY 终端直通 · 文件变更 Diff 分栏",
                "Ctrl+L · Alt+T      实时切换 简体中文 / English · 循环切换 5 套 TrueColor 主题",
            ],
            Self::EnUs => &[
                "Esc / Ctrl+C        Esc or 1st Ctrl+C interrupts active turn; idle Ctrl+C quits cleanly",
                "Enter / Alt+Enter   While running: Enter queues prompt · Alt+Enter (/steer) steers live",
                "Ctrl+X              RWI Computer Use Emergency Stop (aborts ops & releases all leases)",
                "Shift+Tab (/mode)   Cycle permission mode Plan -> Ask -> AutoEdit -> FullAccess",
                "@file / /command    Fuzzy workspace file picker / Full V3 slash command menu",
                "/btw side Q&A (non-interrupting) · /note weighted annotation (1.8) · /context 7-bucket bar · /cost session cost",
                "/plan /goal /undo   Plan draft approval / Verified autonomous goal loop / Rewind last turn",
                "/skill /tasks /pin  Invoke SKILL.md / Manage background PTYs & SubAgents / Pin constraints",
                "Ctrl+K / Ctrl+S     Toggle Session Switcher card (j/k · Enter · n new · / filter)",
                "Ctrl+O · ^P · ^D    Toggle reasoning & tool traces · Live PTY shell · Diff split view",
                "Ctrl+L · Alt+T      Toggle 简体中文 / English · Cycle 5 TrueColor theme presets",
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
            (Self::ZhCn, true) => "已展开文件变更 Diff 视图 (^D 关闭)",
            (Self::ZhCn, false) => "已收起文件变更 Diff 视图",
            (Self::EnUs, true) => "Opened Diff view (^D to close)",
            (Self::EnUs, false) => "Closed Diff view",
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
            Self::ZhCn => "用法：/lang <zh|en>",
            Self::EnUs => "Usage: /lang <zh|en>",
        }
    }

    pub const fn toast_theme_usage(self) -> &'static str {
        match self {
            Self::ZhCn => "用法：/theme <auto|dark|light|tokyo-night|codex-slate|paper-light|solarized-dark>",
            Self::EnUs => "Usage: /theme <auto|dark|light|tokyo-night|codex-slate|paper-light|solarized-dark>",
        }
    }

    pub const fn toast_mode_usage(self) -> &'static str {
        match self {
            Self::ZhCn => "用法：/mode <plan|ask|auto_edit|full_access>",
            Self::EnUs => "Usage: /mode <plan|ask|auto_edit|full_access>",
        }
    }

    pub const fn toast_interrupting_turn(self) -> &'static str {
        match self {
            Self::ZhCn => "⏹ 正在中断当前运行回合…",
            Self::EnUs => "⏹ Interrupting active turn…",
        }
    }

    pub const fn toast_ctrl_c_interrupt(self) -> &'static str {
        match self {
            Self::ZhCn => "⏹ 已中断当前回合（空闲态再按 Ctrl+C 退出）",
            Self::EnUs => "⏹ Interrupting turn (press Ctrl+C again when idle to quit)",
        }
    }

    pub const fn toast_rwi_emergency_stop(self) -> &'static str {
        match self {
            Self::ZhCn => "🛑 RWI 紧急停止已触发 — 正在取消操作并释放所有窗口租约",
            Self::EnUs => "🛑 RWI Emergency Stop triggered — aborting ops & releasing leases",
        }
    }

    pub const fn toast_queued_mid_turn(self) -> &'static str {
        match self {
            Self::ZhCn => "⏳ 已加入待发队列（按 Alt+Enter 或 /steer 可实时纠偏）",
            Self::EnUs => "⏳ Queued follow-up prompt (Alt+Enter or /steer to steer live)",
        }
    }

    pub const fn toast_steered_mid_turn(self) -> &'static str {
        match self {
            Self::ZhCn => "↪ 已向当前运行回合注入实时纠偏指令",
            Self::EnUs => "↪ Injected live mid-turn steering guidance",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::TuiLocale;
    use nexus_types::{ModelRole, PermissionMode, PlanStatus};

    #[test]
    fn enum_labels_are_localized_instead_of_debug_variant_names() {
        for locale in [TuiLocale::ZhCn, TuiLocale::EnUs] {
            let rendered = format!(
                "{} {} {}",
                locale.plan_status_label(PlanStatus::AwaitingApproval),
                locale.permission_mode_title(PermissionMode::AutoEdit),
                locale.model_role_label(ModelRole::SubagentExplore),
            );
            assert!(!rendered.contains("AwaitingApproval"), "{rendered}");
            assert!(!rendered.contains("AutoEdit"), "{rendered}");
            assert!(!rendered.contains("SubagentExplore"), "{rendered}");
        }
    }
}
