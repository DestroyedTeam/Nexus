//! Per-session BLAKE3 cryptographic hash chain and FTS5 indexing for `SemanticEvent` ledgers.

use crate::StorageError;
use crate::schema::sanitize_fts5_query;
use nexus_protocol::{SemanticEvent, SemanticEventPayload};
use nexus_types::SessionId;
use rusqlite::{Connection, OptionalExtension, params};
use std::collections::HashSet;
use std::time::{SystemTime, UNIX_EPOCH};

/// Genesis `prev_hash` anchor for `ledger_seq == 1` (or first event) of every session.
pub const GENESIS_PREV_HASH: &str =
    "0000000000000000000000000000000000000000000000000000000000000000";

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis() as i64)
        .unwrap_or(0)
}

/// Compute the deterministic BLAKE3 digest chaining `(session_id, ledger_seq, state_rev, prev_hash, payload_json)`.
pub fn compute_ledger_event_hash(
    session_id: &str,
    ledger_seq: u64,
    state_rev: u64,
    prev_hash: &str,
    payload_json: &str,
) -> String {
    let mut hasher = blake3::Hasher::new();
    hasher.update(b"dev.nexus.harness.ledger.v1\0");
    hasher.update(session_id.as_bytes());
    hasher.update(b"\0");
    hasher.update(&ledger_seq.to_be_bytes());
    hasher.update(&state_rev.to_be_bytes());
    hasher.update(prev_hash.as_bytes());
    hasher.update(b"\0");
    hasher.update(payload_json.as_bytes());
    hasher.finalize().to_hex().to_string()
}

/// Extract default human-meaningful text from a `SemanticEventPayload` for `session_fts`
/// when callers pass `index_text: None`.
pub fn default_event_index_text(payload: &SemanticEventPayload) -> String {
    match payload {
        SemanticEventPayload::SessionCreated { title } => title.clone(),
        SemanticEventPayload::UserPromptCommitted { prompt } => prompt.clone(),
        SemanticEventPayload::ApprovalPending { request } => {
            if let Some(diff) = &request.diff_preview {
                format!("{} {} {}", request.title, request.summary, diff)
            } else {
                format!("{} {}", request.title, request.summary)
            }
        }
        SemanticEventPayload::ApprovalResolved { resolved_by, .. } => resolved_by.clone(),
        SemanticEventPayload::TurnCompleted { summary, .. } => summary.clone(),
        SemanticEventPayload::TurnFailed {
            code,
            message,
            partial_summary,
        } => format!(
            "failed {code} {message} {}",
            partial_summary.as_deref().unwrap_or_default()
        ),
        SemanticEventPayload::ReasoningSegment { text, .. }
        | SemanticEventPayload::AssistantSegment { text, .. } => text.clone(),
                SemanticEventPayload::HtmlCardRendered { title, .. } => title.clone(),
        SemanticEventPayload::ObserverIntervention { intervention: event } => format!("{:?} {:?} {}", event.stuck_class, event.action, event.detail),
        SemanticEventPayload::StreamStalled { idle_ms } => format!("stream stalled after {idle_ms}ms"),
        SemanticEventPayload::ToolCallObserved { trace } => {
            format!("{} {}", trace.tool_name, trace.summary)
        }
        SemanticEventPayload::UserQuestionPending { request } => {
            let qs: Vec<&str> = request
                .questions
                .iter()
                .map(|q| q.question.as_str())
                .collect();
            format!("{} {}", request.title, qs.join(" "))
        }
        SemanticEventPayload::UserQuestionAnswered {
            answered_by,
            answers,
            ..
        } => {
            let texts: Vec<String> = answers
                .iter()
                .map(|a| {
                    let mut s = a.selected_labels.join(", ");
                    if let Some(ref ft) = a.freeform_text {
                        if !s.is_empty() {
                            s.push(' ');
                        }
                        s.push_str(ft);
                    }
                    s
                })
                .collect();
            format!("{} {}", answered_by, texts.join(" "))
        }
        SemanticEventPayload::GraphNodeTransition { node, detail, .. } => {
            format!("{} {}", node, detail.as_deref().unwrap_or_default())
        }
        SemanticEventPayload::SubAgentSpawned { objective, .. } => objective.clone(),
        SemanticEventPayload::SubAgentCompleted { summary, .. } => summary.clone(),
        SemanticEventPayload::StagedDiffBatch { batch } => {
            let files: Vec<&str> = batch.files.iter().map(|f| f.path.as_str()).collect();
            format!("{} {}", batch.label, files.join(" "))
        }
        SemanticEventPayload::ArtifactPublished { artifact } => {
            format!(
                "{} {}",
                artifact.title,
                artifact.content.chars().take(240).collect::<String>()
            )
        }
        SemanticEventPayload::PermissionModeChanged { mode, changed_by } => {
            format!("{:?} {}", mode, changed_by)
        }
        SemanticEventPayload::TurnCancelled {
            reason,
            partial_summary,
        } => format!(
            "cancelled {} {}",
            reason,
            partial_summary.as_deref().unwrap_or_default()
        ),
        SemanticEventPayload::TurnSteered { guidance, .. } => guidance.clone(),
        SemanticEventPayload::QueueUpdated { queued } => format!("queued:{}", queued.len()),
        SemanticEventPayload::AnnotationUpdated { annotations } => annotations
            .iter()
            .map(|a| a.text.as_str())
            .collect::<Vec<_>>()
            .join(" "),
        SemanticEventPayload::ContextBudgetUpdated { breakdown } => format!(
            "context {} {}/{}",
            breakdown.model_id, breakdown.total_used_tokens, breakdown.max_context_tokens
        ),
        SemanticEventPayload::SessionCompacted {
            summary_preview, ..
        } => summary_preview.clone(),
        SemanticEventPayload::SessionModelSwitched { new_model, .. } => new_model.clone(),
        SemanticEventPayload::PlanProposed { plan } => format!("{} {}", plan.title, plan.markdown),
        SemanticEventPayload::PlanDecisionRecorded {
            status, feedback, ..
        } => format!("{:?} {}", status, feedback.as_deref().unwrap_or_default()),
        SemanticEventPayload::TodoChecklistUpdated { steps } => steps
            .iter()
            .map(|s| s.title.as_str())
            .collect::<Vec<_>>()
            .join(" "),
        SemanticEventPayload::GoalProgressUpdated { goal } => {
            format!("{} iter={}", goal.objective, goal.current_iteration)
        }
        SemanticEventPayload::TurnRewound {
            target_ledger_seq,
            restored_files,
            ..
        } => format!("rewind:{} {}", target_ledger_seq, restored_files.join(" ")),
        SemanticEventPayload::SkillActivated { name, .. } => format!("skill:{name}"),
        SemanticEventPayload::McpCatalogChanged {
            server_id, status, ..
        } => format!("mcp:{server_id} {status}"),
        SemanticEventPayload::ComputerUseStatusChanged {
            last_action,
            active_leases,
            ..
        } => format!(
            "rwi:{} {}",
            active_leases.join(","),
            last_action.as_deref().unwrap_or_default()
        ),
        SemanticEventPayload::UserQuestionExpired {
            question_id,
            reason,
        } => format!("question_expired {question_id} {reason}"),
        SemanticEventPayload::SessionRenamed { title } => title.clone(),
        SemanticEventPayload::PhaseCheckpoint {
            phase,
            summary,
            completed_steps,
            next_focus,
        } => format!(
            "{phase} {summary} {} {}",
            completed_steps.join(" "),
            next_focus.as_deref().unwrap_or_default()
        ),
        SemanticEventPayload::CourseCorrection {
            reason,
            action,
            guidance,
        } => format!("{reason} {action} {guidance}"),
        SemanticEventPayload::StreamLagged { skipped } => format!("stream_lagged {skipped}"),
    }
}

/// Returns `true` if `s` contains any CJK ideograph, Kana, or Hangul character where SQLite FTS5
/// `unicode61` cannot segment compound words without spaces.
pub(crate) fn contains_cjk(s: &str) -> bool {
    s.chars().any(|ch| {
        matches!(
            ch,
            '\u{3400}'..='\u{4DBF}'
                | '\u{4E00}'..='\u{9FFF}'
                | '\u{F900}'..='\u{FAFF}'
                | '\u{20000}'..='\u{2A6DF}'
                | '\u{2A700}'..='\u{2B73F}'
                | '\u{2B740}'..='\u{2B81F}'
                | '\u{3040}'..='\u{309F}'
                | '\u{30A0}'..='\u{30FF}'
                | '\u{1100}'..='\u{11FF}'
                | '\u{3130}'..='\u{318F}'
                | '\u{AC00}'..='\u{D7AF}'
        )
    })
}

/// Escapes SQLite `LIKE` wildcards (`\`, `%`, `_`) using `\` as the `ESCAPE '\'` character.
pub(crate) fn escape_sqlite_like_pattern(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        match ch {
            '\\' | '%' | '_' => {
                out.push('\\');
                out.push(ch);
            }
            _ => out.push(ch),
        }
    }
    out
}

/// Splits a query into non-empty whitespace-delimited terms that contain at least one alphanumeric
/// character (including CJK ideographs).
pub(crate) fn extract_like_terms(raw: &str) -> Vec<String> {
    raw.split_whitespace()
        .map(str::trim)
        .filter(|term| !term.is_empty() && term.chars().any(char::is_alphanumeric))
        .map(str::to_string)
        .collect()
}

pub(crate) fn text_matches_all_terms(haystack: &str, terms: &[String]) -> bool {
    let lower = haystack.to_lowercase();
    terms
        .iter()
        .all(|term| lower.contains(&term.to_lowercase()))
}

pub(crate) fn append_event_in_tx(
    conn: &Connection,
    event: &SemanticEvent,
    index_text: Option<&str>,
) -> Result<String, StorageError> {
    let prev_hash: String = conn
        .query_row(
            "SELECT event_hash FROM semantic_ledger
             WHERE session_id = ?1
             ORDER BY ledger_seq DESC
             LIMIT 1",
            params![event.session_id.as_str()],
            |row| row.get(0),
        )
        .optional()?
        .unwrap_or_else(|| GENESIS_PREV_HASH.to_string());

    let raw_payload_json = serde_json::to_string(&event.payload)?;
    let payload_json = crate::redact::redact_json_string(&raw_payload_json);
    let event_hash = compute_ledger_event_hash(
        event.session_id.as_str(),
        event.ledger_seq,
        event.state_rev,
        &prev_hash,
        &payload_json,
    );

    let raw_text_to_index = match index_text {
        Some(custom) => custom.to_owned(),
        None => default_event_index_text(&event.payload),
    };
    let text_to_index = crate::redact::redact_secrets(&raw_text_to_index);
    let now = now_ms();

    conn.execute(
        "INSERT INTO semantic_ledger (
             session_id, ledger_seq, state_rev, payload_json, index_text, prev_hash, event_hash,
             created_at_ms
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        params![
            event.session_id.as_str(),
            event.ledger_seq as i64,
            event.state_rev as i64,
            payload_json,
            text_to_index,
            prev_hash,
            event_hash,
            now,
        ],
    )?;

    let rowid = conn.last_insert_rowid();
    if !text_to_index.trim().is_empty() {
        conn.execute(
            "INSERT INTO session_fts (rowid, session_id, ledger_seq, content)
             VALUES (?1, ?2, ?3, ?4)",
            params![
                rowid,
                event.session_id.as_str(),
                event.ledger_seq as i64,
                text_to_index,
            ],
        )?;
    }

    // Keep session cursors monotonically aligned if a session summary row already exists.
    conn.execute(
        "UPDATE sessions
         SET last_ledger_seq = MAX(last_ledger_seq, ?2),
             state_rev = MAX(state_rev, ?3),
             updated_at_ms = MAX(updated_at_ms, ?4)
         WHERE session_id = ?1",
        params![
            event.session_id.as_str(),
            event.ledger_seq as i64,
            event.state_rev as i64,
            now,
        ],
    )?;

    Ok(event_hash)
}

pub(crate) fn load_events_after_conn(
    conn: &Connection,
    session_id: &SessionId,
    after_ledger_seq: u64,
) -> Result<Vec<SemanticEvent>, StorageError> {
    let mut stmt = conn.prepare_cached(
        "SELECT ledger_seq, state_rev, payload_json
         FROM semantic_ledger
         WHERE session_id = ?1 AND ledger_seq > ?2
         ORDER BY ledger_seq ASC",
    )?;

    let rows = stmt.query_map(
        params![session_id.as_str(), after_ledger_seq as i64],
        |row| {
            let ledger_seq = row.get::<_, i64>(0)? as u64;
            let state_rev = row.get::<_, i64>(1)? as u64;
            let payload_json: String = row.get(2)?;
            Ok((ledger_seq, state_rev, payload_json))
        },
    )?;

    let mut out = Vec::new();
    for item in rows {
        let (ledger_seq, state_rev, payload_json) = item?;
        let payload: SemanticEventPayload = serde_json::from_str(&payload_json)?;
        out.push(SemanticEvent {
            session_id: session_id.clone(),
            ledger_seq,
            state_rev,
            payload,
        });
    }
    Ok(out)
}

pub(crate) fn verify_ledger_chain_conn(
    conn: &Connection,
    session_id: &SessionId,
) -> Result<u64, StorageError> {
    let mut stmt = conn.prepare_cached(
        "SELECT ledger_seq, state_rev, payload_json, prev_hash, event_hash
         FROM semantic_ledger
         WHERE session_id = ?1
         ORDER BY ledger_seq ASC",
    )?;

    let rows = stmt.query_map(params![session_id.as_str()], |row| {
        Ok((
            row.get::<_, i64>(0)? as u64,
            row.get::<_, i64>(1)? as u64,
            row.get::<_, String>(2)?,
            row.get::<_, String>(3)?,
            row.get::<_, String>(4)?,
        ))
    })?;

    let mut expected_prev = GENESIS_PREV_HASH.to_string();
    let mut verified_count = 0u64;

    for row in rows {
        let (ledger_seq, state_rev, payload_json, prev_hash, event_hash) = row?;
        if prev_hash != expected_prev {
            return Err(StorageError::LedgerChainTampered {
                session_id: session_id.0.clone(),
                ledger_seq,
            });
        }
        let recomputed = compute_ledger_event_hash(
            session_id.as_str(),
            ledger_seq,
            state_rev,
            &prev_hash,
            &payload_json,
        );
        if recomputed != event_hash {
            return Err(StorageError::LedgerChainTampered {
                session_id: session_id.0.clone(),
                ledger_seq,
            });
        }
        // Also ensure payload_json still deserializes cleanly into SemanticEventPayload.
        if serde_json::from_str::<SemanticEventPayload>(&payload_json).is_err() {
            return Err(StorageError::LedgerChainTampered {
                session_id: session_id.0.clone(),
                ledger_seq,
            });
        }

        expected_prev = event_hash;
        verified_count += 1;
    }

    Ok(verified_count)
}

pub(crate) fn search_session_fts_conn(
    conn: &Connection,
    session_id: &SessionId,
    query: &str,
    limit: usize,
) -> Result<Vec<(u64, String, f64)>, StorageError> {
    if limit == 0 {
        return Ok(Vec::new());
    }
    let Some(fts_expr) = sanitize_fts5_query(query) else {
        return Ok(Vec::new());
    };

    let mut stmt = conn.prepare_cached(
        "SELECT ledger_seq, content, bm25(session_fts) AS rank_score
         FROM session_fts
         WHERE session_fts MATCH ?1 AND session_id = ?2
         ORDER BY rank_score ASC, ledger_seq ASC
         LIMIT ?3",
    )?;

    let rows = stmt.query_map(
        params![fts_expr, session_id.as_str(), limit as i64],
        |row| {
            let seq = row.get::<_, i64>(0)? as u64;
            let content: String = row.get(1)?;
            let raw_bm25: f64 = row.get(2)?;
            let score = (-raw_bm25).max(0.0);
            Ok((seq, content, score))
        },
    )?;

    let mut hits = Vec::new();
    let mut seen_seqs: HashSet<u64> = HashSet::new();
    for hit in rows {
        let (seq, content, score) = hit?;
        if seen_seqs.insert(seq) {
            hits.push((seq, content, score));
        }
    }

    let trimmed = query.trim();
    if (contains_cjk(trimmed) || hits.is_empty()) && hits.len() < limit && !trimmed.is_empty() {
        let pattern = format!("%{}%", escape_sqlite_like_pattern(trimmed));
        let fetch_limit = (limit.saturating_sub(hits.len())).saturating_mul(4).max(16) as i64;

        // 1) Substring match on `session_fts.content`
        let mut fts_like = conn.prepare_cached(
            "SELECT ledger_seq, content
             FROM session_fts
             WHERE session_id = ?1 AND content LIKE ?2 ESCAPE '\\'
             ORDER BY ledger_seq DESC
             LIMIT ?3",
        )?;
        let fts_rows =
            fts_like.query_map(params![session_id.as_str(), &pattern, fetch_limit], |row| {
                Ok((row.get::<_, i64>(0)? as u64, row.get::<_, String>(1)?))
            })?;
        for row in fts_rows {
            let (seq, content) = row?;
            if seen_seqs.insert(seq) {
                hits.push((seq, content, 1.0));
                if hits.len() >= limit {
                    return Ok(hits);
                }
            }
        }

        // 2) Substring match on `semantic_ledger` (catches events whose text lives in index_text or payload_json)
        let mut ledger_like = conn.prepare_cached(
            "SELECT ledger_seq,
                    CASE WHEN TRIM(index_text) != '' THEN index_text ELSE payload_json END
             FROM semantic_ledger
             WHERE session_id = ?1
               AND (index_text LIKE ?2 ESCAPE '\\' OR payload_json LIKE ?2 ESCAPE '\\')
             ORDER BY ledger_seq DESC
             LIMIT ?3",
        )?;
        let ledger_rows =
            ledger_like.query_map(params![session_id.as_str(), &pattern, fetch_limit], |row| {
                Ok((row.get::<_, i64>(0)? as u64, row.get::<_, String>(1)?))
            })?;
        for row in ledger_rows {
            let (seq, content) = row?;
            if seen_seqs.insert(seq) {
                hits.push((seq, content, 0.9));
                if hits.len() >= limit {
                    return Ok(hits);
                }
            }
        }

        // 3) Substring match on `sessions.title`
        let mut title_like = conn.prepare_cached(
            "SELECT last_ledger_seq, title
             FROM sessions
             WHERE session_id = ?1 AND title LIKE ?2 ESCAPE '\\'",
        )?;
        if let Some((seq, title)) = title_like
            .query_row(params![session_id.as_str(), &pattern], |row| {
                Ok((row.get::<_, i64>(0)? as u64, row.get::<_, String>(1)?))
            })
            .optional()?
            && seen_seqs.insert(seq)
        {
            hits.push((seq, title, 1.5));
            if hits.len() >= limit {
                return Ok(hits);
            }
        }

        // 4) Multi-term whitespace query fallback (e.g. "满减 折扣" when non-adjacent)
        let terms = extract_like_terms(trimmed);
        if terms.len() > 1 && hits.len() < limit {
            let first_pat = format!("%{}%", escape_sqlite_like_pattern(&terms[0]));
            let mut multi_like = conn.prepare_cached(
                "SELECT ledger_seq,
                        CASE WHEN TRIM(index_text) != '' THEN index_text ELSE payload_json END
                 FROM semantic_ledger
                 WHERE session_id = ?1
                   AND (index_text LIKE ?2 ESCAPE '\\' OR payload_json LIKE ?2 ESCAPE '\\')
                 ORDER BY ledger_seq DESC
                 LIMIT ?3",
            )?;
            let multi_rows =
                multi_like.query_map(params![session_id.as_str(), &first_pat, fetch_limit], |row| {
                    Ok((row.get::<_, i64>(0)? as u64, row.get::<_, String>(1)?))
                })?;
            for row in multi_rows {
                let (seq, content) = row?;
                if text_matches_all_terms(&content, &terms) && seen_seqs.insert(seq) {
                    hits.push((seq, content, 0.8));
                    if hits.len() >= limit {
                        break;
                    }
                }
            }
        }
    }

    Ok(hits)
}
