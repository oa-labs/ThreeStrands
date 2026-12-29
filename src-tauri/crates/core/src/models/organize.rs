use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Label {
    pub id: String,
    pub name: String,
    pub kind: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateLabelRequest {
    pub name: String,
    #[serde(default)]
    pub folder: bool,
    #[serde(default)]
    pub account_id: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateLabelRequest {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub account_id: Option<String>,
}

/// A user-defined, persistent inbox view that narrows one account's inbox to
/// threads matching one rule (sending domain, Gmail label, or a substring
/// pattern against the sender address). Purely local — unlike `Label`,
/// there's no provider-side equivalent to sync against. Scoped to a single
/// account: it never applies to another account's mail, even when viewing
/// every account merged together.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SplitInbox {
    pub id: String,
    pub name: String,
    pub match_kind: String,
    pub match_value: String,
    pub sort_order: i64,
    pub created_at: String,
    pub account_id: String,
}

/// Account-scoped unread and total conversation counts for Mail views.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MailboxUnreadCounts {
    /// Total follow-ups, including read and archived conversations.
    pub starred: i64,
    pub inbox: i64,
    pub splits: std::collections::HashMap<String, i64>,
    pub inbox_total: i64,
    pub split_totals: std::collections::HashMap<String, i64>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateSplitInboxRequest {
    pub name: String,
    pub match_kind: String,
    pub match_value: String,
    pub account_id: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateSplitInboxRequest {
    pub id: String,
    pub name: String,
}

/// A user-authored canned-text template inserted into a compose body via the
/// snippet picker. Purely local, and global across accounts — unlike
/// `SplitInbox`, there's no per-account ownership.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Snippet {
    pub id: String,
    pub name: String,
    pub body: String,
    pub created_at: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateSnippetRequest {
    pub name: String,
    pub body: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateSnippetRequest {
    pub id: String,
    pub name: String,
    pub body: String,
}
