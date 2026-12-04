//! Durable cross-session `SessionMailbox` (`session_delegate_async` & `session_handoff`).

use crate::SessionError;
use nexus_storage::{MailboxEnvelope, SqliteStorage};
use nexus_types::{MailboxMessageId, SessionId};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::sync::Arc;
use tokio::sync::broadcast;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MailboxKind {
    DelegateAsync,
    Handoff,
    DelegateResult,
}

impl MailboxKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::DelegateAsync => "delegate_async",
            Self::Handoff => "handoff",
            Self::DelegateResult => "delegate_result",
        }
    }
}

#[derive(Clone)]
pub struct SessionMailbox {
    storage: SqliteStorage,
    notifiers: Arc<Mutex<BTreeMap<SessionId, broadcast::Sender<MailboxEnvelope>>>>,
}

impl SessionMailbox {
    pub fn new(storage: SqliteStorage) -> Self {
        Self {
            storage,
            notifiers: Arc::new(Mutex::new(BTreeMap::new())),
        }
    }

    pub fn subscribe(&self, to_session_id: &SessionId) -> broadcast::Receiver<MailboxEnvelope> {
        let mut guard = self.notifiers.lock();
        let tx = guard
            .entry(to_session_id.clone())
            .or_insert_with(|| broadcast::channel(128).0);
        tx.subscribe()
    }

    pub async fn send(
        &self,
        from_session_id: SessionId,
        to_session_id: SessionId,
        kind: MailboxKind,
        subject: impl Into<String>,
        payload: &serde_json::Value,
        now_ms: i64,
    ) -> Result<MailboxEnvelope, SessionError> {
        let env = MailboxEnvelope {
            message_id: MailboxMessageId::new(),
            from_session_id,
            to_session_id: to_session_id.clone(),
            kind: kind.as_str().to_string(),
            subject: subject.into(),
            payload_json: serde_json::to_string(payload)?,
            delivered: false,
            created_at_ms: now_ms,
            acked_at_ms: None,
        };
        self.storage.send_mailbox_message(&env).await?;
        if let Some(tx) = self.notifiers.lock().get(&to_session_id) {
            let _ = tx.send(env.clone());
        }
        Ok(env)
    }

    pub fn poll_pending(&self, to_session_id: &SessionId) -> Result<Vec<MailboxEnvelope>, SessionError> {
        Ok(self.storage.list_pending_mailbox(to_session_id)?)
    }

    pub async fn ack(
        &self,
        message_id: &MailboxMessageId,
        acked_at_ms: i64,
    ) -> Result<(), SessionError> {
        self.storage
            .ack_mailbox_message(message_id, acked_at_ms)
            .await?;
        Ok(())
    }
}
