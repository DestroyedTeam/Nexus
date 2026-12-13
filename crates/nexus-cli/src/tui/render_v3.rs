//! Borderless V3 inline transcript cards (`ZERO` 4-sided box corners, strict `NO_COLOR` compliance)
//! for all 15 new V3 `SemanticEventPayload` variants and V3 slash-command reports (`/btw`, `/context`,
//! `/cost`, `/compact`, `/plan`, `/goal`, `/skill`, `/tasks`, `/undo`, `/steer`, `/queue`, `/pin`).

use nexus_types::{PlanStatus, RewindScope, TodoStepStatus};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};

use super::i18n::TuiLocale;
use super::markdown::render_markdown_prose;
use super::state::{SessionViewProjection, TranscriptEntry, TuiState};
use super::text_width::{display_width, sanitize_single_line, truncate_to_cols, wrap_lines_cjk};
use super::theme::TuiPalette;

fn with_bg(style: Style, bg: Color) -> Style {
    if bg == Color::Reset {
        style
    } else {
        style.bg(bg)
    }
}

fn bold_fg(fg: Color, bg: Color, no_color: bool) -> Style {
    let base = if no_color {
        Style::default().add_modifier(Modifier::BOLD)
    } else {
        Style::default().fg(fg).add_modifier(Modifier::BOLD)
    };
    with_bg(base, bg)
}

fn card_row(
    bar_fg: Color,
    body: &str,
    body_style: Style,
    max_w: usize,
    bg: Color,
    no_color: bool,
) -> Line<'static> {
    let bar = "▎ ";
    let budget = max_w.saturating_sub(2).max(1);
    let clipped = truncate_to_cols(body, budget, "…");
    let used = 2 + display_width(&clipped);
    let pad = max_w.saturating_sub(used);
    let bar_st = bold_fg(bar_fg, bg, no_color);
    Line::from(vec![
        Span::styled(bar, bar_st),
        Span::styled(clipped, with_bg(body_style, bg)),
        Span::styled(" ".repeat(pad), with_bg(Style::default(), bg)),
    ])
}

fn format_tok(n: u64) -> String {
    if n >= 1_000_000 {
        format!("{:.2}M", n as f64 / 1_000_000.0)
    } else if n >= 1_000 {
        format!("{:.1}k", n as f64 / 1_000.0)
    } else {
        format!("{n}")
    }
}

fn build_progress_bar(pct: f32, width: usize) -> String {
    let clamped = pct.clamp(0.0, 100.0);
    let filled = ((clamped / 100.0) * width as f32).round() as usize;
    let filled_c = filled.min(width);
    let empty_c = width.saturating_sub(filled_c);
    format!("{}{}", "█".repeat(filled_c), "░".repeat(empty_c))
}

pub fn render_v3_entry_lines(
    state: &TuiState,
    view: &SessionViewProjection,
    entry: &TranscriptEntry,
    max_w: usize,
    pal: TuiPalette,
) -> Vec<Line<'static>> {
    if max_w == 0 {
        return Vec::new();
    }
    let loc = state.locale;
    let bg = if pal.no_color {
        Color::Reset
    } else {
        pal.card_surface_bg
    };
    let mut lines: Vec<Line<'static>> = Vec::new();

    match entry {
        TranscriptEntry::SideQuestionCard {
            question,
            answer,
            model_id,
            ledger_mutated,
        } => {
            let zero_tag = if *ledger_mutated {
                "ledger+1"
            } else {
                match loc {
                    TuiLocale::ZhCn => "0 账本写入",
                    TuiLocale::EnUs => "0 ledger writes",
                }
            };
            let hdr = match loc {
                TuiLocale::ZhCn => format!("◆ /btw 旁路快问 [{model_id} · {zero_tag}]"),
                TuiLocale::EnUs => format!("◆ /btw Side Question [{model_id} · {zero_tag}]"),
            };
            lines.push(card_row(
                pal.intent_info,
                &hdr,
                bold_fg(pal.intent_info, bg, pal.no_color),
                max_w,
                bg,
                pal.no_color,
            ));
            lines.push(card_row(
                pal.intent_info,
                &format!("? {}", sanitize_single_line(question)),
                pal.secondary_text().add_modifier(Modifier::ITALIC),
                max_w,
                bg,
                pal.no_color,
            ));
            let md_w = max_w.saturating_sub(4).max(4);
            for ml in render_markdown_prose(answer, md_w, pal, false) {
                let mut spans = vec![Span::styled(
                    "▎   ",
                    bold_fg(pal.intent_info, bg, pal.no_color),
                )];
                for sp in ml.spans {
                    spans.push(Span::styled(sp.content, with_bg(sp.style, bg)));
                }
                lines.push(Line::from(spans));
            }
        }
        TranscriptEntry::ContextBudgetCard(bd) => {
            let bar = build_progress_bar(bd.utilization_pct, 20);
            let bar_color = if bd.utilization_pct >= bd.compaction_threshold_pct as f32 {
                pal.intent_warning
            } else {
                pal.intent_info
            };
            let hdr = match loc {
                TuiLocale::ZhCn => format!(
                    "◆ 上下文窗口 7 桶预算 · {} [{bar}] {:.1}% ({} / {})",
                    bd.model_id,
                    bd.utilization_pct,
                    format_tok(bd.total_used_tokens),
                    format_tok(bd.max_context_tokens)
                ),
                TuiLocale::EnUs => format!(
                    "◆ Context Window 7-Bucket Budget · {} [{bar}] {:.1}% ({} / {})",
                    bd.model_id,
                    bd.utilization_pct,
                    format_tok(bd.total_used_tokens),
                    format_tok(bd.max_context_tokens)
                ),
            };
            lines.push(card_row(
                bar_color,
                &hdr,
                bold_fg(bar_color, bg, pal.no_color),
                max_w,
                bg,
                pal.no_color,
            ));

            let buckets: [(&str, &str, u64); 7] = [
                ("1. 系统与项目规则", "1. System & Rules   ", bd.system_prompt_tokens),
                ("2. 锚定与权重标注", "2. Pinned & Annot.  ", bd.pinned_and_annotations_tokens),
                ("3. 技能与记忆卡片", "3. Skills & Memory  ", bd.skills_and_memory_tokens),
                ("4. 工具与外部 MCP", "4. Tools & MCP      ", bd.tools_and_mcp_tokens),
                ("5. 对话历史与摘要", "5. Conversation     ", bd.conversation_history_tokens),
                ("6. 工具输出观测值", "6. Tool Outputs     ", bd.tool_outputs_tokens),
                ("7. 预留输出安全区", "7. Output Headroom  ", bd.reserved_output_headroom),
            ];
            let denom = bd.max_context_tokens.max(1) as f64;
            for (zh_lbl, en_lbl, tok) in buckets {
                let lbl = match loc {
                    TuiLocale::ZhCn => zh_lbl,
                    TuiLocale::EnUs => en_lbl,
                };
                let pct = (tok as f64 / denom) * 100.0;
                let lbl_w = display_width(lbl);
                let pad_spaces = 20usize.saturating_sub(lbl_w);
                let row = format!(
                    "⎿ {lbl}{} {:>8} tok  ({:>4.1}%)",
                    " ".repeat(pad_spaces),
                    format_tok(tok),
                    pct
                );
                lines.push(card_row(
                    bar_color,
                    &row,
                    pal.secondary_text(),
                    max_w,
                    bg,
                    pal.no_color,
                ));
            }
            let meta = match loc {
                TuiLocale::ZhCn => format!(
                    "⎿ 压缩阈值: {}% · 压缩纪元: #{} · 已压缩至 seq#{}",
                    bd.compaction_threshold_pct, bd.compaction_epoch, bd.compacted_through_ledger_seq
                ),
                TuiLocale::EnUs => format!(
                    "⎿ Threshold: {}% · Epoch: #{} · Compacted through seq#{}",
                    bd.compaction_threshold_pct, bd.compaction_epoch, bd.compacted_through_ledger_seq
                ),
            };
            lines.push(card_row(bar_color, &meta, pal.muted_text(), max_w, bg, pal.no_color));
            if !bd.instruction_sources.is_empty() {
                let srcs = format!("⎿ Rules: {}", bd.instruction_sources.join(", "));
                lines.push(card_row(bar_color, &srcs, pal.muted_text(), max_w, bg, pal.no_color));
            }
        }
        TranscriptEntry::SessionCostCard(cost) => {
            let total_in = cost.total_input_tokens + cost.total_cache_read_tokens;
            let cache_pct = if total_in > 0 {
                (cost.total_cache_read_tokens as f64 / total_in as f64) * 100.0
            } else {
                0.0
            };
            let hdr = match loc {
                TuiLocale::ZhCn => format!(
                    "◆ 会话用量与账单 · 预估 ${:.4} USD · 缓存读取率 {:.1}%",
                    cost.estimated_cost_usd, cache_pct
                ),
                TuiLocale::EnUs => format!(
                    "◆ Session Token & Cost · Est. ${:.4} USD · Cache Read {:.1}%",
                    cost.estimated_cost_usd, cache_pct
                ),
            };
            lines.push(card_row(
                pal.intent_success,
                &hdr,
                bold_fg(pal.intent_success, bg, pal.no_color),
                max_w,
                bg,
                pal.no_color,
            ));
            let detail = format!(
                "⎿ in={} · out={} · cache_read={} · cache_write={}",
                format_tok(cost.total_input_tokens),
                format_tok(cost.total_output_tokens),
                format_tok(cost.total_cache_read_tokens),
                format_tok(cost.total_cache_creation_tokens),
            );
            lines.push(card_row(
                pal.intent_success,
                &detail,
                pal.secondary_text(),
                max_w,
                bg,
                pal.no_color,
            ));
            for (model, tok) in &cost.by_model_tokens {
                lines.push(card_row(
                    pal.intent_success,
                    &format!("⎿ {model}: {} tok", format_tok(*tok)),
                    pal.muted_text(),
                    max_w,
                    bg,
                    pal.no_color,
                ));
            }
        }
        TranscriptEntry::CompactionCard {
            epoch,
            compacted_through_ledger_seq,
            summary_preview,
            tokens_before,
            tokens_after,
        } => {
            let hdr = match loc {
                TuiLocale::ZhCn => format!(
                    "⟳ 上下文滚动压缩完成 [epoch #{epoch} · seq≤{compacted_through_ledger_seq}] {} -> {} tok",
                    format_tok(*tokens_before),
                    format_tok(*tokens_after)
                ),
                TuiLocale::EnUs => format!(
                    "⟳ Session Compacted [epoch #{epoch} · seq≤{compacted_through_ledger_seq}] {} -> {} tok",
                    format_tok(*tokens_before),
                    format_tok(*tokens_after)
                ),
            };
            lines.push(card_row(
                pal.intent_accent,
                &hdr,
                bold_fg(pal.intent_accent, bg, pal.no_color),
                max_w,
                bg,
                pal.no_color,
            ));
            if !summary_preview.trim().is_empty() && !view.reasoning_collapsed {
                for wrapped in wrap_lines_cjk(
                    &sanitize_single_line(summary_preview),
                    max_w.saturating_sub(6).max(4),
                )
                .into_iter()
                .take(3)
                {
                    lines.push(card_row(
                        pal.intent_accent,
                        &format!("⎿ {wrapped}"),
                        pal.muted_text(),
                        max_w,
                        bg,
                        pal.no_color,
                    ));
                }
            }
        }
        TranscriptEntry::TurnCancelledCard {
            reason,
            partial_summary,
        } => {
            let hdr = match loc {
                TuiLocale::ZhCn => format!("⏹ 回合已中断 · {reason}"),
                TuiLocale::EnUs => format!("⏹ Turn Interrupted · {reason}"),
            };
            lines.push(card_row(
                pal.intent_warning,
                &hdr,
                bold_fg(pal.intent_warning, bg, pal.no_color),
                max_w,
                bg,
                pal.no_color,
            ));
            if let Some(partial) = partial_summary
                && !partial.trim().is_empty()
            {
                lines.push(card_row(
                    pal.intent_warning,
                    &format!("⎿ {}", sanitize_single_line(partial)),
                    pal.muted_text(),
                    max_w,
                    bg,
                    pal.no_color,
                ));
            }
        }
        TranscriptEntry::TurnFailedCard {
            code,
            message,
            partial_summary,
        } => {
            let hdr = match loc {
                TuiLocale::ZhCn => format!("✗ 回合失败 · {code}"),
                TuiLocale::EnUs => format!("✗ Turn Failed · {code}"),
            };
            lines.push(card_row(
                pal.intent_danger,
                &hdr,
                bold_fg(pal.intent_danger, bg, pal.no_color),
                max_w,
                bg,
                pal.no_color,
            ));
            lines.push(card_row(
                pal.intent_danger,
                &format!("⎿ {}", sanitize_single_line(message)),
                pal.muted_text(),
                max_w,
                bg,
                pal.no_color,
            ));
            if let Some(partial) = partial_summary
                && !partial.trim().is_empty()
            {
                lines.push(card_row(
                    pal.intent_warning,
                    &format!("⎿ partial: {}", sanitize_single_line(partial)),
                    pal.muted_text(),
                    max_w,
                    bg,
                    pal.no_color,
                ));
            }
        }
        TranscriptEntry::TurnSteeredCard {
            guidance,
            weight,
            steered_by,
        } => {
            let hdr = match loc {
                TuiLocale::ZhCn => {
                    format!("↪ 实时纠偏已注入 [w={weight:.1} · {steered_by}]: {guidance}")
                }
                TuiLocale::EnUs => {
                    format!("↪ Live Steer Injected [w={weight:.1} · {steered_by}]: {guidance}")
                }
            };
            lines.push(card_row(
                pal.intent_info,
                &hdr,
                bold_fg(pal.intent_info, bg, pal.no_color),
                max_w,
                bg,
                pal.no_color,
            ));
        }
        TranscriptEntry::QueueSnapshotCard { items } => {
            let hdr = match (loc, items.is_empty()) {
                (TuiLocale::ZhCn, true) => "⏳ 待发消息队列为空".to_string(),
                (TuiLocale::EnUs, true) => "⏳ Prompt queue is empty".to_string(),
                (TuiLocale::ZhCn, false) => {
                    format!("⏳ FIFO 待发消息队列 ({} 条 · /queue cancel|promote <id>)", items.len())
                }
                (TuiLocale::EnUs, false) => format!(
                    "⏳ FIFO Queued Prompts ({} · /queue cancel|promote <id>)",
                    items.len()
                ),
            };
            lines.push(card_row(
                pal.intent_info,
                &hdr,
                bold_fg(pal.intent_info, bg, pal.no_color),
                max_w,
                bg,
                pal.no_color,
            ));
            for item in items.iter().take(6) {
                let row = format!(
                    "⎿ #{:<2} [{}] {}",
                    item.position + 1,
                    item.queue_id,
                    sanitize_single_line(&item.prompt)
                );
                lines.push(card_row(
                    pal.intent_info,
                    &row,
                    pal.secondary_text(),
                    max_w,
                    bg,
                    pal.no_color,
                ));
            }
        }
        TranscriptEntry::AnnotationsCard { annotations } => {
            let hdr = match (loc, annotations.is_empty()) {
                (TuiLocale::ZhCn, true) => "📌 当前会话暂无自定义权重标注 (/pin <约束>)".to_string(),
                (TuiLocale::EnUs, true) => "📌 No active session annotations (/pin <text>)".to_string(),
                (TuiLocale::ZhCn, false) => {
                    format!("📌 实时上下文标注与锚定约束 ({} 条)", annotations.len())
                }
                (TuiLocale::EnUs, false) => {
                    format!("📌 Active Context Annotations & Pins ({})", annotations.len())
                }
            };
            lines.push(card_row(
                pal.intent_accent,
                &hdr,
                bold_fg(pal.intent_accent, bg, pal.no_color),
                max_w,
                bg,
                pal.no_color,
            ));
            let mut sorted = annotations.clone();
            sorted.sort_by(|a, b| {
                b.pinned
                    .cmp(&a.pinned)
                    .then_with(|| b.weight.partial_cmp(&a.weight).unwrap_or(std::cmp::Ordering::Equal))
            });
            for ann in sorted.iter().take(8) {
                let pin = if ann.pinned { "📌" } else { "•" };
                let row = format!(
                    "⎿ {pin} [w={:.1} · {} · {}] {}",
                    ann.weight,
                    ann.scope,
                    ann.annotation_id,
                    sanitize_single_line(&ann.text)
                );
                lines.push(card_row(
                    pal.intent_accent,
                    &row,
                    pal.secondary_text(),
                    max_w,
                    bg,
                    pal.no_color,
                ));
            }
        }
        TranscriptEntry::PlanCard(plan) => {
            let hdr = match loc {
                TuiLocale::ZhCn => format!(
                    "◆ 结构化方案草案 · {} [{} -> {}]",
                    plan.title,
                    loc.plan_status_label(plan.status),
                    loc.permission_mode_title(plan.target_execution_mode)
                ),
                TuiLocale::EnUs => format!(
                    "◆ Plan Draft · {} [{} -> {}]",
                    plan.title,
                    loc.plan_status_label(plan.status),
                    loc.permission_mode_title(plan.target_execution_mode)
                ),
            };
            lines.push(card_row(
                pal.intent_info,
                &hdr,
                bold_fg(pal.intent_info, bg, pal.no_color),
                max_w,
                bg,
                pal.no_color,
            ));
            for step in &plan.steps {
                let mark = match step.status {
                    TodoStepStatus::Completed => "✓",
                    TodoStepStatus::InProgress => "◉",
                    TodoStepStatus::Pending => "○",
                    TodoStepStatus::Skipped => "–",
                    TodoStepStatus::Failed => "✗",
                };
                lines.push(card_row(
                    pal.intent_info,
                    &format!("⎿ {mark} {}", step.title),
                    pal.secondary_text(),
                    max_w,
                    bg,
                    pal.no_color,
                ));
            }
            if !plan.markdown.trim().is_empty() && !view.reasoning_collapsed {
                for raw_l in plan.markdown.lines().take(8) {
                    lines.push(card_row(
                        pal.intent_info,
                        &format!("  {raw_l}"),
                        pal.secondary_text(),
                        max_w,
                        bg,
                        pal.no_color,
                    ));
                }
            }
            if plan.status == PlanStatus::AwaitingApproval || plan.status == PlanStatus::Draft {
                let hint = match loc {
                    TuiLocale::ZhCn => "⎿ 操作: /plan approve 批准并进入执行 · /plan reject <意见> 退回修改",
                    TuiLocale::EnUs => "⎿ Actions: /plan approve to execute · /plan reject <feedback>",
                };
                lines.push(card_row(
                    pal.intent_info,
                    hint,
                    pal.muted_text(),
                    max_w,
                    bg,
                    pal.no_color,
                ));
            }
        }
        TranscriptEntry::PlanDecisionCard {
            plan_id,
            status,
            feedback,
        } => {
            let approved = matches!(
                status,
                PlanStatus::Approved | PlanStatus::Executing | PlanStatus::Completed
            );
            let fg = if approved {
                pal.intent_success
            } else {
                pal.intent_warning
            };
            let mark = if approved { "✓" } else { "✗" };
            let hdr = match loc {
                TuiLocale::ZhCn => format!(
                    "{mark} 方案审批结果 [{plan_id}]: {}",
                    loc.plan_status_label(*status)
                ),
                TuiLocale::EnUs => format!(
                    "{mark} Plan Decision [{plan_id}]: {}",
                    loc.plan_status_label(*status)
                ),
            };
            lines.push(card_row(fg, &hdr, bold_fg(fg, bg, pal.no_color), max_w, bg, pal.no_color));
            if let Some(fb) = feedback
                && !fb.trim().is_empty()
            {
                lines.push(card_row(
                    fg,
                    &format!("⎿ {}", sanitize_single_line(fb)),
                    pal.secondary_text(),
                    max_w,
                    bg,
                    pal.no_color,
                ));
            }
        }
        TranscriptEntry::TodoChecklistCard { steps } => {
            let done = steps
                .iter()
                .filter(|s| s.status == TodoStepStatus::Completed)
                .count();
            let hdr = match loc {
                TuiLocale::ZhCn => format!("◆ 任务进度清单 ({done}/{})", steps.len()),
                TuiLocale::EnUs => format!("◆ Live Task Checklist ({done}/{})", steps.len()),
            };
            lines.push(card_row(
                pal.intent_accent,
                &hdr,
                bold_fg(pal.intent_accent, bg, pal.no_color),
                max_w,
                bg,
                pal.no_color,
            ));
            for step in steps {
                let (mark, st) = match step.status {
                    TodoStepStatus::Completed => ("✓", bold_fg(pal.intent_success, bg, pal.no_color)),
                    TodoStepStatus::InProgress => (
                        "◉",
                        bold_fg(pal.intent_info, bg, pal.no_color),
                    ),
                    TodoStepStatus::Failed => ("✗", bold_fg(pal.intent_danger, bg, pal.no_color)),
                    TodoStepStatus::Skipped => ("–", pal.muted_text()),
                    TodoStepStatus::Pending => ("○", pal.secondary_text()),
                };
                let det = step
                    .detail
                    .as_deref()
                    .filter(|d| !d.trim().is_empty())
                    .map(|d| format!(" — {}", sanitize_single_line(d)))
                    .unwrap_or_default();
                lines.push(card_row(
                    pal.intent_accent,
                    &format!("⎿ {mark} {}{det}", step.title),
                    st,
                    max_w,
                    bg,
                    pal.no_color,
                ));
            }
        }
        TranscriptEntry::GoalProgressCard(goal) => {
            let (mark, fg) = if goal.achieved {
                ("✓", pal.intent_success)
            } else if goal.active {
                ("●", pal.intent_info)
            } else {
                ("⏹", pal.text_muted)
            };
            let hdr = match loc {
                TuiLocale::ZhCn => format!(
                    "{mark} 自主目标闭环 [第 {}/{} 轮] · {}",
                    goal.current_iteration,
                    goal.max_iterations,
                    sanitize_single_line(&goal.objective)
                ),
                TuiLocale::EnUs => format!(
                    "{mark} Autonomous Goal [iter {}/{}] · {}",
                    goal.current_iteration,
                    goal.max_iterations,
                    sanitize_single_line(&goal.objective)
                ),
            };
            lines.push(card_row(fg, &hdr, bold_fg(fg, bg, pal.no_color), max_w, bg, pal.no_color));
            if let Some(vcmd) = &goal.verification_command
                && !vcmd.trim().is_empty()
            {
                lines.push(card_row(
                    fg,
                    &format!("⎿ verify: `{vcmd}`"),
                    pal.muted_text(),
                    max_w,
                    bg,
                    pal.no_color,
                ));
            }
            if let Some(ev) = &goal.last_evidence
                && !ev.trim().is_empty()
            {
                lines.push(card_row(
                    fg,
                    &format!("⎿ evidence: {}", sanitize_single_line(ev)),
                    pal.secondary_text(),
                    max_w,
                    bg,
                    pal.no_color,
                ));
            }
        }
        TranscriptEntry::TurnRewoundCard {
            target_ledger_seq,
            scope,
            restored_files,
        } => {
            let scope_lbl = match scope {
                RewindScope::CodeAndConversation => "code+chat",
                RewindScope::CodeOnly => "code-only",
                RewindScope::ConversationOnly => "chat-only",
            };
            let hdr = match loc {
                TuiLocale::ZhCn => format!(
                    "↶ 已原子回退至 seq#{target_ledger_seq} [{scope_lbl}] · 恢复 {} 个文件",
                    restored_files.len()
                ),
                TuiLocale::EnUs => format!(
                    "↶ Rewound to seq#{target_ledger_seq} [{scope_lbl}] · {} files restored",
                    restored_files.len()
                ),
            };
            lines.push(card_row(
                pal.intent_success,
                &hdr,
                bold_fg(pal.intent_success, bg, pal.no_color),
                max_w,
                bg,
                pal.no_color,
            ));
            for f in restored_files.iter().take(6) {
                lines.push(card_row(
                    pal.intent_success,
                    &format!("⎿ {f}"),
                    pal.secondary_text(),
                    max_w,
                    bg,
                    pal.no_color,
                ));
            }
        }
        TranscriptEntry::SkillActivatedCard {
            skill_id,
            name,
            allowed_tools,
        } => {
            let tools_info = if allowed_tools.is_empty() {
                "all session tools".to_string()
            } else {
                allowed_tools.join(", ")
            };
            let hdr = match loc {
                TuiLocale::ZhCn => format!("✦ 已激活技能 `{name}` ({skill_id}) · 工具域: {tools_info}"),
                TuiLocale::EnUs => format!("✦ Skill Activated `{name}` ({skill_id}) · tools: {tools_info}"),
            };
            lines.push(card_row(
                pal.intent_accent,
                &hdr,
                bold_fg(pal.intent_accent, bg, pal.no_color),
                max_w,
                bg,
                pal.no_color,
            ));
        }
        TranscriptEntry::SkillCatalogCard { skills } => {
            let hdr = match (loc, skills.is_empty()) {
                (TuiLocale::ZhCn, true) => "✦ 当前未发现本地 SKILL.md 技能包".to_string(),
                (TuiLocale::EnUs, true) => "✦ 0 SKILL.md skills discovered".to_string(),
                (TuiLocale::ZhCn, false) => {
                    format!("✦ 可用 SKILL.md 技能目录 ({} 项 · /skill <id> 激活)", skills.len())
                }
                (TuiLocale::EnUs, false) => {
                    format!("✦ Discovered SKILL.md Catalog ({} · /skill <id>)", skills.len())
                }
            };
            lines.push(card_row(
                pal.intent_accent,
                &hdr,
                bold_fg(pal.intent_accent, bg, pal.no_color),
                max_w,
                bg,
                pal.no_color,
            ));
            for sk in skills.iter().take(10) {
                let st = if sk.enabled { "✓" } else { "○" };
                lines.push(card_row(
                    pal.intent_accent,
                    &format!(
                        "⎿ {st} {} — {}",
                        sk.id,
                        sanitize_single_line(&sk.description)
                    ),
                    pal.secondary_text(),
                    max_w,
                    bg,
                    pal.no_color,
                ));
            }
        }
        TranscriptEntry::BackgroundTasksCard { tasks, subagents } => {
            let hdr = match loc {
                TuiLocale::ZhCn => format!(
                    "◆ 后台任务与异步 SubAgent (PTY={} · SubAgent={} · /tasks kill <id>)",
                    tasks.len(),
                    subagents.len()
                ),
                TuiLocale::EnUs => format!(
                    "◆ Background PTYs & SubAgents (PTY={} · SubAgent={} · /tasks kill <id>)",
                    tasks.len(),
                    subagents.len()
                ),
            };
            lines.push(card_row(
                pal.intent_info,
                &hdr,
                bold_fg(pal.intent_info, bg, pal.no_color),
                max_w,
                bg,
                pal.no_color,
            ));
            if tasks.is_empty() && subagents.is_empty() {
                let empty = match loc {
                    TuiLocale::ZhCn => "⎿ (暂无运行中的后台 PTY 或异步 SubAgent)",
                    TuiLocale::EnUs => "⎿ (No active background PTYs or SubAgents)",
                };
                lines.push(card_row(
                    pal.intent_info,
                    empty,
                    pal.muted_text(),
                    max_w,
                    bg,
                    pal.no_color,
                ));
            }
            for t in tasks.iter().take(8) {
                let status_s = if t.running {
                    "running".to_string()
                } else {
                    format!("exit={}", t.exit_code.unwrap_or(0))
                };
                lines.push(card_row(
                    pal.intent_info,
                    &format!(
                        "⎿ [PTY {} · {status_s}] {}",
                        t.task_id,
                        sanitize_single_line(&t.command)
                    ),
                    pal.secondary_text(),
                    max_w,
                    bg,
                    pal.no_color,
                ));
                if !t.output_tail.trim().is_empty() && !view.reasoning_collapsed {
                    for l in t.output_tail.lines().rev().take(2).collect::<Vec<_>>().into_iter().rev() {
                        lines.push(card_row(
                            pal.intent_info,
                            &format!("    {l}"),
                            pal.muted_text(),
                            max_w,
                            bg,
                            pal.no_color,
                        ));
                    }
                }
            }
            for sub in subagents.iter().take(8) {
                lines.push(card_row(
                    pal.intent_info,
                    &format!(
                        "⎿ [{} · {} · {}] {}",
                        sub.run_id,
                        sub.status,
                        loc.model_role_label(sub.role),
                        sanitize_single_line(&sub.objective)
                    ),
                    pal.secondary_text(),
                    max_w,
                    bg,
                    pal.no_color,
                ));
            }
        }
        TranscriptEntry::McpStatusCard {
            server_id,
            tool_count,
            status,
        } => {
            let hdr = match loc {
                TuiLocale::ZhCn => {
                    format!("◈ 外部 MCP 状态变更 · `{server_id}` [{status}] (工具数={tool_count})")
                }
                TuiLocale::EnUs => {
                    format!("◈ External MCP `{server_id}` [{status}] (tools={tool_count})")
                }
            };
            lines.push(card_row(
                pal.intent_info,
                &hdr,
                bold_fg(pal.intent_info, bg, pal.no_color),
                max_w,
                bg,
                pal.no_color,
            ));
        }
        TranscriptEntry::ComputerUseStatusCard {
            active_leases,
            hud_active,
            last_action,
        } => {
            let is_active = *hud_active || !active_leases.is_empty();
            let fg = if is_active {
                pal.intent_success
            } else {
                pal.intent_warning
            };
            let act = last_action.as_deref().unwrap_or("idle");
            let hdr = match loc {
                TuiLocale::ZhCn => format!(
                    "● RWI 桌面操控状态 · HUD={} · 活动租约={} · 最近动作={act}",
                    if *hud_active { "开启" } else { "关闭" },
                    active_leases.len()
                ),
                TuiLocale::EnUs => format!(
                    "● RWI Computer Use · HUD={} · leases={} · last={act}",
                    if *hud_active { "on" } else { "off" },
                    active_leases.len()
                ),
            };
            lines.push(card_row(fg, &hdr, bold_fg(fg, bg, pal.no_color), max_w, bg, pal.no_color));
        }
        TranscriptEntry::ModelSwitchedCard {
            previous_model,
            new_model,
            reasoning_effort,
            auto_compacted,
        } => {
            let prev = previous_model.as_deref().unwrap_or("default");
            let eff = reasoning_effort
                .as_deref()
                .map(|e| format!(" · effort={e}"))
                .unwrap_or_default();
            let comp = if *auto_compacted {
                " · auto-compacted"
            } else {
                ""
            };
            let hdr = match loc {
                TuiLocale::ZhCn => format!("◈ 会话模型热切换: {prev} -> {new_model}{eff}{comp}"),
                TuiLocale::EnUs => format!("◈ Session model switched: {prev} -> {new_model}{eff}{comp}"),
            };
            lines.push(card_row(
                pal.intent_info,
                &hdr,
                bold_fg(pal.intent_info, bg, pal.no_color),
                max_w,
                bg,
                pal.no_color,
            ));
        }
        _ => {}
    }

    lines
}
