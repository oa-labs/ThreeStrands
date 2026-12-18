use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum ThreadMutation {
    Archive {
        thread_id: String,
        value: bool,
    },
    Trash {
        thread_id: String,
        value: bool,
    },
    Spam {
        thread_id: String,
        value: bool,
    },
    Read {
        thread_id: String,
        value: bool,
    },
    Star {
        thread_id: String,
        value: bool,
    },
    Label {
        thread_id: String,
        label_id: String,
        value: bool,
    },
}

impl ThreadMutation {
    pub fn thread_id(&self) -> &str {
        match self {
            Self::Archive { thread_id, .. }
            | Self::Trash { thread_id, .. }
            | Self::Spam { thread_id, .. }
            | Self::Read { thread_id, .. }
            | Self::Star { thread_id, .. }
            | Self::Label { thread_id, .. } => thread_id,
        }
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FailedMutation {
    pub id: String,
    pub kind: String,
    pub thread_id: String,
    pub attempts: i64,
    pub error: String,
    pub created_at: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
/// Messages of one conversation set aside for the same reason.
pub struct QuarantinedMessage {
    /// One of the messages, named when it is the only one.
    pub message_id: String,
    pub thread_id: String,
    pub error: String,
    /// When the most recent of these messages was first set aside.
    pub created_at: String,
    pub message_count: i64,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncStatus {
    pub state: &'static str,
    pub last_successful_sync: Option<String>,
    pub cursor: Option<String>,
    pub pending_mutations: i64,
    pub failed_mutations: Vec<FailedMutation>,
    pub quarantined_messages: Vec<QuarantinedMessage>,
    pub error: Option<String>,
    /// The last sync failure of each account whose latest check for new mail
    /// failed. Unlike `error`, failed queued actions never appear here.
    pub fetch_errors: Vec<AccountSyncError>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountSyncError {
    pub account_id: String,
    pub error: String,
}
