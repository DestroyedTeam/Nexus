//! `@file` workspace fuzzy picker and `/` slash command autocomplete engine powered by `nucleo-matcher`.

use nucleo_matcher::pattern::{AtomKind, CaseMatching, Normalization, Pattern};
use nucleo_matcher::{Config, Matcher, Utf32Str};
use std::ops::Range;
use std::path::Path;
use nexus_types::ModelOptionSchema;

use super::i18n::TuiLocale;

pub const COMPLIANT_MODEL_SLOTS: &[(&str, &str, &str)] = &[
    (
        "auto/deepseek-v4-pro",
        "Magpie 深度推理与主力编码池",
        "Magpie primary deep reasoning & coding pool",
    ),
    (
        "auto/deepseek-v4.1-flash",
        "Magpie 高吞吐极速检索池",
        "Magpie high-throughput fast exploration pool",
    ),
    (
        "group/glm-5.4",
        "Magpie 异构架构与中文工程池",
        "Magpie heterogeneous review & engineering pool",
    ),
    (
        "group/kimi-k3.1-pro",
        "Magpie 超长上下文综合分析池",
        "Magpie long-context synthesis pool",
    ),
    (
        "ollama/qwen3-coder:30b",
        "本地 Ollama 离线代码推理模型",
        "Local Ollama offline coding model",
    ),
    (
        "mlx/deepseek-coder-v2-lite",
        "Apple Silicon MLX 原生本地推理",
        "Apple Silicon MLX native local model",
    ),
];

const IGNORED_DIRS: &[&str] = &[
    ".git",
    "target",
    "node_modules",
    ".next",
    "dist",
    "build",
    ".turbo",
    ".venv",
    "__pycache__",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AutocompleteKind {
    AtFile,
    SlashCommand,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AutocompleteItem {
    /// Display label in the floating menu (`@crates/nexus-cli/src/lib.rs` or `/mode <plan|ask|...>`).
    pub display: String,
    /// Secondary muted description.
    pub description: String,
    /// Replacement text inserted into `input[replace_range]`.
    pub replacement: String,
    /// If true, pressing `Enter` on this slash command executes it immediately instead of only completing text.
    pub execute_on_enter: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AutocompletePopup {
    pub kind: AutocompleteKind,
    pub query: String,
    pub replace_range: Range<usize>,
    pub items: Vec<AutocompleteItem>,
}

/// Scans workspace files up to `max_files` while strictly skipping `.git`, `target`, `node_modules`, etc.
pub fn scan_workspace_files(root: &Path, max_files: usize) -> Vec<String> {
    let mut files = Vec::new();
    collect_files_rec(root, root, 0, max_files, &mut files);
    files.sort();
    files
}

fn collect_files_rec(
    root: &Path,
    dir: &Path,
    depth: usize,
    max_files: usize,
    out: &mut Vec<String>,
) {
    if depth > 7 || out.len() >= max_files {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut sorted_entries: Vec<_> = entries.flatten().collect();
    sorted_entries.sort_by_key(|e| e.file_name());

    for entry in sorted_entries {
        if out.len() >= max_files {
            break;
        }
        let name_os = entry.file_name();
        let Some(name) = name_os.to_str() else {
            continue;
        };
        if name == ".DS_Store" || IGNORED_DIRS.contains(&name) {
            continue;
        }
        if name.starts_with('.') && name != ".gitignore" && name != ".env.example" {
            continue;
        }
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        let path = entry.path();
        if ft.is_dir() {
            collect_files_rec(root, &path, depth + 1, max_files, out);
        } else if ft.is_file()
            && let Ok(rel) = path.strip_prefix(root)
        {
            out.push(rel.to_string_lossy().replace('\\', "/"));
        }
    }
}

struct SlashSpec {
    cmd: &'static str,
    usage: &'static str,
    desc_zh: &'static str,
    desc_en: &'static str,
    needs_arg: bool,
}

const SLASH_CATALOG: &[SlashSpec] = &[
    SlashSpec {
        cmd: "/mode",
        usage: "/mode <plan|ask|auto_edit|full_access>",
        desc_zh: "切换会话权限策略（Shift+Tab 循环）",
        desc_en: "Set session permission mode (Shift+Tab cycles)",
        needs_arg: true,
    },
    SlashSpec {
        cmd: "/theme",
        usage: "/theme <auto|dark|light|tokyo-night|codex-slate|paper-light|solarized-dark>",
        desc_zh: "热切换终端 TrueColor 主题并同步至 nexus-vault",
        desc_en: "Hot-switch TrueColor theme preset & sync to nexus-vault",
        needs_arg: true,
    },
    SlashSpec {
        cmd: "/btw",
        usage: "/btw <question>",
        desc_zh: "旁路提问并获取即时回答；不打断当前回合",
        desc_en: "Ask an ephemeral side question without interrupting the current turn",
        needs_arg: true,
    },
    SlashSpec {
        cmd: "/note",
        usage: "/note <annotation>",
        desc_zh: "发送非打断式加权会话批注（权重 1.8）",
        desc_en: "Send a non-interrupting weighted session annotation (weight 1.8)",
        needs_arg: true,
    },
    SlashSpec {
        cmd: "/compact",
        usage: "/compact [instructions]",
        desc_zh: "立即执行上下文滚动摘要压缩并保留锚定约束",
        desc_en: "Compact session history while preserving pinned constraints",
        needs_arg: false,
    },
    SlashSpec {
        cmd: "/context",
        usage: "/context",
        desc_zh: "查看 7 桶透明上下文窗口占用分布与压缩水位",
        desc_en: "Inspect transparent 7-bucket context window breakdown",
        needs_arg: false,
    },
    SlashSpec {
        cmd: "/cost",
        usage: "/cost",
        desc_zh: "查看当前会话累计 Token、缓存读取率与预估美元开销",
        desc_en: "Show cumulative session tokens, cache rate & estimated USD cost",
        needs_arg: false,
    },
    SlashSpec {
        cmd: "/plan",
        usage: "/plan [approve|reject <feedback>|show]",
        desc_zh: "进入只读规划模式，或审批/退回当前结构化执行方案",
        desc_en: "Enter Plan mode, inspect draft plan, or approve/reject it",
        needs_arg: false,
    },
    SlashSpec {
        cmd: "/goal",
        usage: "/goal <objective> --verify \"<cmd>\" | /goal stop",
        desc_zh: "启动带验证命令的自主闭环迭代（或 /goal stop 停止）",
        desc_en: "Start autonomous verification goal loop (or /goal stop)",
        needs_arg: true,
    },
    SlashSpec {
        cmd: "/skill",
        usage: "/skill [skill_id] [args]",
        desc_zh: "列出可用 SKILL.md 技能包或在当前会话激活执行",
        desc_en: "List discovered SKILL.md skills or invoke one in session",
        needs_arg: false,
    },
    SlashSpec {
        cmd: "/tasks",
        usage: "/tasks [list|read <id>|kill <id>]",
        desc_zh: "查看或终止后台持久 PTY 任务与异步 SubAgent",
        desc_en: "Inspect or kill background PTY tasks & live SubAgents",
        needs_arg: false,
    },
    SlashSpec {
        cmd: "/undo",
        usage: "/undo [all|code|chat]",
        desc_zh: "按快照原子撤销上一回合文件修改与账本位点",
        desc_en: "Rewind last turn's workspace edits and/or conversation",
        needs_arg: false,
    },
    SlashSpec {
        cmd: "/steer",
        usage: "/steer <guidance>",
        desc_zh: "向正在运行的回合实时注入纠偏指令（Alt+Enter）",
        desc_en: "Inject live mid-turn steering guidance (or Alt+Enter)",
        needs_arg: true,
    },
    SlashSpec {
        cmd: "/queue",
        usage: "/queue [list|cancel <id>|promote <id>|<prompt>]",
        desc_zh: "查看、取消或提权运行中会话的 FIFO 待发消息队列",
        desc_en: "List, cancel, promote-to-steer, or enqueue prompts",
        needs_arg: false,
    },
    SlashSpec {
        cmd: "/pin",
        usage: "/pin <constraint>",
        desc_zh: "高权重锚定关键约束（跨压缩永久保留）",
        desc_en: "Pin high-priority session constraint (survives compaction)",
        needs_arg: true,
    },
    SlashSpec {
        cmd: "/annotate",
        usage: "/annotate <weight> <text> | /annotate list",
        desc_zh: "添加带优先级权重的实时上下文标注（0.1..5.0）",
        desc_en: "Add weighted live context annotation (0.1..5.0)",
        needs_arg: true,
    },
    SlashSpec {
        cmd: "/model",
        usage: "/model <slot>",
        desc_zh: "安全热切换会话模型并自动清理跨厂商思考签名",
        desc_en: "Switch session model live (Magpie / Ollama / MLX)",
        needs_arg: true,
    },
    SlashSpec {
        cmd: "/lang",
        usage: "/lang <zh|en>",
        desc_zh: "切换界面语言（简体中文 / English）",
        desc_en: "Switch display language (zh-CN / en-US)",
        needs_arg: true,
    },
    SlashSpec {
        cmd: "/fork",
        usage: "/fork [title]",
        desc_zh: "从当前账本位点分叉新会话",
        desc_en: "Time-travel fork current session",
        needs_arg: false,
    },
    SlashSpec {
        cmd: "/sessions",
        usage: "/sessions",
        desc_zh: "打开会话切换面板（Ctrl+K / Ctrl+S）",
        desc_en: "Open session switcher (Ctrl+K / Ctrl+S)",
        needs_arg: false,
    },
    SlashSpec {
        cmd: "/health",
        usage: "/health",
        desc_zh: "查看模型网关熔断、重试与账单健康状态",
        desc_en: "Inspect provider circuit-breaker & cost health",
        needs_arg: false,
    },
    SlashSpec {
        cmd: "/rag",
        usage: "/rag <query>",
        desc_zh: "混合检索本地代码与知识库切片（BM25 + 向量）",
        desc_en: "Hybrid BM25 + vector RAG workspace search",
        needs_arg: true,
    },
    SlashSpec {
        cmd: "/web",
        usage: "/web <query>",
        desc_zh: "联网检索实时技术文档与外部资料",
        desc_en: "Search the web via nexusd web substrate",
        needs_arg: true,
    },
    SlashSpec {
        cmd: "/artifacts",
        usage: "/artifacts",
        desc_zh: "列出当前会话已发布的 Artifact 产物",
        desc_en: "List published session artifacts",
        needs_arg: false,
    },
    SlashSpec {
        cmd: "/rules",
        usage: "/rules",
        desc_zh: "查看持久化工具权限白名单与拦截规则",
        desc_en: "List persistent tool permission rules",
        needs_arg: false,
    },
    SlashSpec {
        cmd: "/rollback",
        usage: "/rollback [batch_id]",
        desc_zh: "原子回滚 2PC 暂存文件补丁批次（Ctrl+R）",
        desc_en: "Atomically roll back 2PC staged diff batch (Ctrl+R)",
        needs_arg: false,
    },
    SlashSpec {
        cmd: "/diff",
        usage: "/diff",
        desc_zh: "展开或关闭文件变更 Diff 视图（Ctrl+D）",
        desc_en: "Toggle Diff changes drawer (Ctrl+D)",
        needs_arg: false,
    },
    SlashSpec {
        cmd: "/pty",
        usage: "/pty",
        desc_zh: "打开或关闭实时交互终端（Ctrl+P）",
        desc_en: "Toggle live interactive PTY terminal (Ctrl+P)",
        needs_arg: false,
    },
    SlashSpec {
        cmd: "/clear",
        usage: "/clear",
        desc_zh: "清空当前会话屏幕轨迹",
        desc_en: "Clear current session transcript view",
        needs_arg: false,
    },
    SlashSpec {
        cmd: "/status",
        usage: "/status",
        desc_zh: "查看连接态、UDS 路径、活跃会话、模型、权限模式与披露档位",
        desc_en: "Show daemon connection, UDS socket, active session, model, permission mode & disclosure",
        needs_arg: false,
    },
    SlashSpec {
        cmd: "/help",
        usage: "/help",
        desc_zh: "查看快捷键与斜杠命令速查卡",
        desc_en: "Show keyboard shortcuts & slash command reference",
        needs_arg: false,
    },
];

/// Computes the active `@file` or `/` autocomplete popup for `(input, cursor)` if applicable.
pub fn compute_autocomplete(
    input: &str,
    byte_cursor: usize,
    workspace_files: &[String],
    locale: TuiLocale,
) -> Option<AutocompletePopup> {
    compute_autocomplete_with_models(input, byte_cursor, workspace_files, locale, &[])
}

pub fn compute_autocomplete_with_models(
    input: &str,
    byte_cursor: usize,
    workspace_files: &[String],
    locale: TuiLocale,
    available_models: &[ModelOptionSchema],
) -> Option<AutocompletePopup> {
    let cursor = byte_cursor.min(input.len());
    let before = &input[..cursor];

    // 1. Check `@file` token immediately preceding the cursor
    if let Some((at_byte, query)) = extract_at_mention(before) {
        let items = rank_at_files(workspace_files, query, at_byte..cursor, locale);
        if !items.is_empty() {
            return Some(AutocompletePopup {
                kind: AutocompleteKind::AtFile,
                query: format!("@{query}"),
                replace_range: at_byte..cursor,
                items,
            });
        }
    }

    // 2. Check `/` slash command at start of single-line input
    if !input.contains('\n') && input.starts_with('/') {
        let items = rank_slash_commands(before, 0..input.len(), locale, available_models);
        if !items.is_empty() {
            return Some(AutocompletePopup {
                kind: AutocompleteKind::SlashCommand,
                query: before.to_string(),
                replace_range: 0..input.len(),
                items,
            });
        }
    }

    None
}

fn extract_at_mention(before_cursor: &str) -> Option<(usize, &str)> {
    let at_pos = before_cursor.rfind('@')?;
    if at_pos > 0 {
        let prev_char = before_cursor[..at_pos].chars().next_back()?;
        if !prev_char.is_whitespace() && !matches!(prev_char, '(' | '[' | '"' | '\'') {
            return None;
        }
    }
    let query = &before_cursor[at_pos + 1..];
    if query.chars().any(char::is_whitespace) {
        return None;
    }
    Some((at_pos, query))
}

fn rank_at_files(
    workspace_files: &[String],
    query: &str,
    _range: Range<usize>,
    locale: TuiLocale,
) -> Vec<AutocompleteItem> {
    let desc = match locale {
        TuiLocale::ZhCn => "工作区文件引用",
        TuiLocale::EnUs => "Workspace file",
    };

    if query.is_empty() {
        return workspace_files
            .iter()
            .take(8)
            .map(|path| AutocompleteItem {
                display: format!("@{path}"),
                description: desc.to_string(),
                replacement: format!("@{path} "),
                execute_on_enter: false,
            })
            .collect();
    }

    let mut matcher = Matcher::new(Config::DEFAULT);
    let pattern = Pattern::new(
        query,
        CaseMatching::Ignore,
        Normalization::Smart,
        AtomKind::Fuzzy,
    );
    let mut buf = Vec::new();
    let mut scored: Vec<(u32, &String)> = workspace_files
        .iter()
        .filter_map(|path| {
            buf.clear();
            let u32_s = Utf32Str::new(path, &mut buf);
            pattern.score(u32_s, &mut matcher).map(|sc| {
                let basename = path.rsplit('/').next().unwrap_or(path);
                let bonus = if basename
                    .to_ascii_lowercase()
                    .starts_with(&query.to_ascii_lowercase())
                {
                    50
                } else {
                    0
                };
                (sc + bonus, path)
            })
        })
        .collect();

    scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.len().cmp(&b.1.len())));
    scored
        .into_iter()
        .take(8)
        .map(|(_, path)| AutocompleteItem {
            display: format!("@{path}"),
            description: desc.to_string(),
            replacement: format!("@{path} "),
            execute_on_enter: false,
        })
        .collect()
}

fn rank_slash_commands(
    before_cursor: &str,
    _range: Range<usize>,
    locale: TuiLocale,
    available_models: &[ModelOptionSchema],
) -> Vec<AutocompleteItem> {
    let lower = before_cursor.to_ascii_lowercase();

    // Sub-argument completions for `/mode `, `/theme `, `/lang `, `/model `, `/plan `, `/queue `, `/tasks `, `/undo `
    if let Some(arg_q) = lower.strip_prefix("/mode ") {
        let modes = [
            ("plan", "只读规划模式（禁止写入与命令执行）", "Read-only planning mode"),
            ("ask", "默认平衡模式（敏感变更询问人类）", "Balanced ask-before-mutate mode"),
            ("auto_edit", "自动应用 2PC 工作区文件补丁", "Auto-apply 2PC workspace file edits"),
            ("full_access", "Seatbelt 沙箱内全自动执行", "Autonomous execution inside Seatbelt"),
        ];
        return modes
            .into_iter()
            .filter(|(m, _, _)| m.starts_with(arg_q.trim()) && *m != arg_q.trim())
            .map(|(m, zh, en)| AutocompleteItem {
                display: format!("/mode {m}"),
                description: if locale == TuiLocale::ZhCn { zh } else { en }.to_string(),
                replacement: format!("/mode {m}"),
                execute_on_enter: true,
            })
            .collect();
    }

    if let Some(arg_q) = lower.strip_prefix("/theme ") {
        let presets = [
            ("auto", "跟随终端原生背景色 + TrueColor 微表面", "Terminal-native canvas + TrueColor tints"),
            ("tokyo-night", "Tokyo Night 深色高对比预设", "Tokyo Night dark TrueColor preset"),
            ("codex-slate", "Codex Slate 冷灰工程深色预设", "Codex Slate engineering dark preset"),
            ("paper-light", "Paper Light 清爽浅色纸感预设", "Paper Light crisp daylight preset"),
            ("solarized-dark", "Solarized Dark 经典护眼深色预设", "Solarized Dark classic preset"),
            ("dark", "Tokyo Night 深色模式别名", "Alias for Tokyo Night dark"),
            ("light", "Paper Light 浅色模式别名", "Alias for Paper Light"),
        ];
        return presets
            .into_iter()
            .filter(|(p, _, _)| p.contains(arg_q.trim()) && *p != arg_q.trim())
            .map(|(p, zh, en)| AutocompleteItem {
                display: format!("/theme {p}"),
                description: if locale == TuiLocale::ZhCn { zh } else { en }.to_string(),
                replacement: format!("/theme {p}"),
                execute_on_enter: true,
            })
            .collect();
    }

    if let Some(arg_q) = lower.strip_prefix("/lang ") {
        let langs = [
            ("zh", "切换为简体中文 (zh-CN)", "Switch to Simplified Chinese (zh-CN)"),
            ("en", "Switch to English (en-US)", "Switch to English (en-US)"),
        ];
        return langs
            .into_iter()
            .filter(|(l, _, _)| l.starts_with(arg_q.trim()) && *l != arg_q.trim())
            .map(|(l, zh, en)| AutocompleteItem {
                display: format!("/lang {l}"),
                description: if locale == TuiLocale::ZhCn { zh } else { en }.to_string(),
                replacement: format!("/lang {l}"),
                execute_on_enter: true,
            })
            .collect();
    }

    if let Some(arg_q) = lower.strip_prefix("/model ") {
        let q = arg_q.trim();
        let mut items = vec![
            AutocompleteItem { display: "/model list".into(), description: "List available models".into(), replacement: "/model list".into(), execute_on_enter: true },
            AutocompleteItem { display: "/model refresh".into(), description: "Refresh the live model catalog".into(), replacement: "/model refresh".into(), execute_on_enter: true },
        ];
        if q == "list" || q == "refresh" {
            return items.into_iter().filter(|item| item.display.ends_with(q)).collect();
        }
        if !q.is_empty() {
            items.retain(|item| item.display.to_ascii_lowercase().contains(q));
        }
        let dynamic = available_models.iter().map(|model| {
            let description = model.display_name.as_deref().or(model.owned_by.as_deref()).unwrap_or("Available model");
            AutocompleteItem {
                display: format!("/model {}", model.model_id),
                description: description.to_string(),
                replacement: format!("/model {}", model.model_id),
                execute_on_enter: true,
            }
        });
        let fallback = COMPLIANT_MODEL_SLOTS.iter().map(|(slot, zh, en)| AutocompleteItem {
            display: format!("/model {slot}"),
            description: if locale == TuiLocale::ZhCn { *zh } else { *en }.to_string(),
            replacement: format!("/model {slot}"),
            execute_on_enter: true,
        });
        items.extend(if available_models.is_empty() { fallback.collect::<Vec<_>>() } else { dynamic.collect::<Vec<_>>() });
        items.retain(|item| item.display.to_ascii_lowercase().contains(q) && item.display.to_ascii_lowercase() != format!("/model {q}"));
        return items;
    }

    if let Some(arg_q) = lower.strip_prefix("/plan ") {
        let subs = [
            ("approve", "批准当前方案并切换至执行模式", "Approve current plan & switch to execute", true),
            ("reject ", "退回当前方案并附上修改意见", "Reject plan with feedback", false),
            ("show", "查看当前结构化方案与待办步骤", "Inspect current plan draft & steps", true),
        ];
        return subs
            .into_iter()
            .filter(|(s, _, _, _)| s.trim().starts_with(arg_q.trim()) && s.trim() != arg_q.trim())
            .map(|(s, zh, en, exec)| AutocompleteItem {
                display: format!("/plan {}", s.trim()),
                description: if locale == TuiLocale::ZhCn { zh } else { en }.to_string(),
                replacement: format!("/plan {s}"),
                execute_on_enter: exec,
            })
            .collect();
    }

    if let Some(arg_q) = lower.strip_prefix("/queue ") {
        let subs = [
            ("list", "列出当前 FIFO 待发消息队列", "List queued prompts", true),
            ("cancel ", "取消队列中的指定消息 (<queue_id>)", "Cancel queued prompt by ID", false),
            ("promote ", "将排队消息提权为实时纠偏 (<queue_id>)", "Promote queued prompt to live steer", false),
        ];
        return subs
            .into_iter()
            .filter(|(s, _, _, _)| s.trim().starts_with(arg_q.trim()) && s.trim() != arg_q.trim())
            .map(|(s, zh, en, exec)| AutocompleteItem {
                display: format!("/queue {}", s.trim()),
                description: if locale == TuiLocale::ZhCn { zh } else { en }.to_string(),
                replacement: format!("/queue {s}"),
                execute_on_enter: exec,
            })
            .collect();
    }

    if let Some(arg_q) = lower.strip_prefix("/tasks ") {
        let subs = [
            ("list", "列出后台持久 PTY 与异步 SubAgent", "List background PTYs & SubAgents", true),
            ("kill ", "终止指定后台任务或 SubAgent (<id>)", "Terminate background task or SubAgent", false),
            ("read ", "读取后台 PTY 最新标准输出 (<id>)", "Read background PTY output tail", false),
        ];
        return subs
            .into_iter()
            .filter(|(s, _, _, _)| s.trim().starts_with(arg_q.trim()) && s.trim() != arg_q.trim())
            .map(|(s, zh, en, exec)| AutocompleteItem {
                display: format!("/tasks {}", s.trim()),
                description: if locale == TuiLocale::ZhCn { zh } else { en }.to_string(),
                replacement: format!("/tasks {s}"),
                execute_on_enter: exec,
            })
            .collect();
    }

    if let Some(arg_q) = lower.strip_prefix("/undo ") {
        let subs = [
            ("all", "同时回滚文件修改与对话账本", "Rewind both code edits & conversation"),
            ("code", "仅恢复文件修改，保留对话记录", "Rewind workspace file edits only"),
            ("chat", "仅回退对话位点，保留当前文件", "Rewind conversation ledger only"),
        ];
        return subs
            .into_iter()
            .filter(|(s, _, _)| s.starts_with(arg_q.trim()) && *s != arg_q.trim())
            .map(|(s, zh, en)| AutocompleteItem {
                display: format!("/undo {s}"),
                description: if locale == TuiLocale::ZhCn { zh } else { en }.to_string(),
                replacement: format!("/undo {s}"),
                execute_on_enter: true,
            })
            .collect();
    }

    // Only suggest top-level command names when typing the first word (`/mo`, `/`, etc.)
    if before_cursor.contains(' ') {
        return Vec::new();
    }

    let query = before_cursor.trim_start_matches('/');
    if query.is_empty() {
        return SLASH_CATALOG
            .iter()
            .take(14)
            .map(|s| slash_spec_to_item(s, locale))
            .collect();
    }

    let mut matcher = Matcher::new(Config::DEFAULT);
    let pattern = Pattern::new(
        query,
        CaseMatching::Ignore,
        Normalization::Smart,
        AtomKind::Fuzzy,
    );
    let mut buf = Vec::new();
    let mut scored: Vec<(u32, &SlashSpec)> = SLASH_CATALOG
        .iter()
        .filter_map(|spec| {
            let name_only = spec.cmd.trim_start_matches('/');
            buf.clear();
            let u32_s = Utf32Str::new(name_only, &mut buf);
            pattern.score(u32_s, &mut matcher).map(|sc| {
                let exact_bonus = if name_only.eq_ignore_ascii_case(query) {
                    200
                } else if name_only.starts_with(&query.to_ascii_lowercase()) {
                    80
                } else {
                    0
                };
                (sc + exact_bonus, spec)
            })
        })
        .collect();

    scored.sort_by_key(|b| std::cmp::Reverse(b.0));
    scored
        .into_iter()
        .take(10)
        .map(|(_, spec)| slash_spec_to_item(spec, locale))
        .collect()
}

fn slash_spec_to_item(spec: &SlashSpec, locale: TuiLocale) -> AutocompleteItem {
    let desc = match locale {
        TuiLocale::ZhCn => spec.desc_zh,
        TuiLocale::EnUs => spec.desc_en,
    };
    let replacement = if spec.needs_arg {
        format!("{} ", spec.cmd)
    } else {
        spec.cmd.to_string()
    };
    AutocompleteItem {
        display: spec.usage.to_string(),
        description: desc.to_string(),
        replacement,
        execute_on_enter: !spec.needs_arg,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn at_file_and_slash_autocomplete_rank_candidates_cleanly() {
        let files = vec![
            "Cargo.toml".to_string(),
            "crates/nexus-cli/src/tui/render.rs".to_string(),
            "crates/nexus-cli/src/tui/theme.rs".to_string(),
            "crates/nexus-cli/src/lib.rs".to_string(),
        ];
        let pop = compute_autocomplete("检查 @rend", "检查 @rend".len(), &files, TuiLocale::ZhCn)
            .expect("@file popup");
        assert_eq!(pop.kind, AutocompleteKind::AtFile);
        assert_eq!(pop.items[0].replacement, "@crates/nexus-cli/src/tui/render.rs ");

        let slash = compute_autocomplete("/mo", 3, &files, TuiLocale::EnUs).expect("/slash popup");
        assert_eq!(slash.kind, AutocompleteKind::SlashCommand);
        assert!(slash.items.iter().any(|i| i.display.starts_with("/mode")));
        assert!(slash.items.iter().any(|i| i.display.starts_with("/model")));

        let mode_opts =
            compute_autocomplete("/mode au", 8, &files, TuiLocale::ZhCn).expect("/mode arg popup");
        assert_eq!(mode_opts.items[0].replacement, "/mode auto_edit");
    }
}
