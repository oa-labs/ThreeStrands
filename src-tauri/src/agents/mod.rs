//! Standing, configurable Inbox Assistants backed by local SQLite state and
//! the user's configured AI provider. Proposals always require user review.

use serde::{Deserialize, Serialize};

use crate::ai::requests::ModelPrice;
use crate::ai::{AiProvider, Reasoning};

pub(crate) mod analyzer;
pub(crate) mod candidates;
pub(crate) mod policy;
pub(crate) mod runner;
pub(crate) use runner::Runner;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum AgentId {
    StaleReads,
    ResolvedAndExpired,
    AgingReplies,
    SenderHygiene,
    StaleReadsDigest,
    UnansweredSent,
}

impl AgentId {
    pub(crate) const ALL: [Self; 6] = [
        Self::StaleReads,
        Self::ResolvedAndExpired,
        Self::AgingReplies,
        Self::SenderHygiene,
        Self::StaleReadsDigest,
        Self::UnansweredSent,
    ];

    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::StaleReads => "stale_reads",
            Self::ResolvedAndExpired => "resolved_and_expired",
            Self::AgingReplies => "aging_replies",
            Self::SenderHygiene => "sender_hygiene",
            Self::StaleReadsDigest => "stale_reads_digest",
            Self::UnansweredSent => "unanswered_sent",
        }
    }

    pub(crate) fn parse(raw: &str) -> Option<Self> {
        match raw {
            "stale_reads" => Some(Self::StaleReads),
            "resolved_and_expired" => Some(Self::ResolvedAndExpired),
            "aging_replies" => Some(Self::AgingReplies),
            "sender_hygiene" => Some(Self::SenderHygiene),
            "stale_reads_digest" => Some(Self::StaleReadsDigest),
            "unanswered_sent" => Some(Self::UnansweredSent),
            _ => None,
        }
    }

    pub(crate) fn catalog(self) -> AgentCatalogEntry {
        match self {
            Self::StaleReads => AgentCatalogEntry {
                name: "Stale Reads Summarizer",
                description: "Summarizes aging newsletters and long unread emails so you can read the gist, save to Notes, and archive.",
                default_age_days: 7,
                default_max_threads: 15,
                default_include_starred: false,
                default_schedule_hours: None,
            },
            Self::ResolvedAndExpired => AgentCatalogEntry {
                name: "Expired & Already-Handled Sweeper",
                description: "Spots aging emails already handled in another thread, completed task, or past meeting, or past an expired date.",
                default_age_days: 7,
                default_max_threads: 15,
                default_include_starred: false,
                default_schedule_hours: None,
            },
            Self::AgingReplies => AgentCatalogEntry {
                name: "Aging Reply Drafter",
                description: "Detects unreplied emails from people and stages a draft reply (plus a polite check-in for older threads) for your review.",
                default_age_days: 3,
                default_max_threads: 10,
                default_include_starred: true,
                default_schedule_hours: None,
            },
            Self::SenderHygiene => AgentCatalogEntry {
                name: "Sender Hygiene Advisor",
                description: "Spots senders you keep ignoring or dismissing within a second and suggests unsubscribing, muting, or giving them a split.",
                default_age_days: 14,
                default_max_threads: 10,
                default_include_starred: false,
                default_schedule_hours: None,
            },
            Self::StaleReadsDigest => AgentCatalogEntry {
                name: "Stale Reads Digest",
                description: "Rolls up unread newsletters and articles older than a week into one scannable list you can clear in one click.",
                default_age_days: 7,
                default_max_threads: 30,
                default_include_starred: false,
                default_schedule_hours: Some(168),
            },
            Self::UnansweredSent => AgentCatalogEntry {
                name: "Unanswered Sent Follow-Up",
                description: "Spots sent emails with unanswered questions or offered meeting times and stages a follow-up draft for your review.",
                default_age_days: 3,
                default_max_threads: 10,
                default_include_starred: true,
                default_schedule_hours: Some(24),
            },
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct AgentCatalogEntry {
    pub name: &'static str,
    pub description: &'static str,
    pub default_age_days: i64,
    pub default_max_threads: i64,
    pub default_include_starred: bool,
    pub default_schedule_hours: Option<i64>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct InboxAgentConfig {
    pub agent_id: AgentId,
    pub name: String,
    pub description: String,
    pub enabled: bool,
    pub age_days: i64,
    pub max_threads_per_run: i64,
    pub include_starred: bool,
    pub account_id: Option<String>,
    pub schedule_hours: Option<i64>,
    /// The assistant's most recently finished run, derived from its run rows.
    pub last_run: Option<InboxAgentLastRun>,
    /// Up to 10 recent completed runs whose AI usage was measured, newest
    /// first, for projecting what a schedule would cost.
    #[serde(default)]
    pub recent_runs: Vec<InboxAgentRunCost>,
    pub updated_at: i64,
}

/// A finished (completed or failed) run, with the account it covered.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct InboxAgentLastRun {
    /// `None` means the run covered all accounts.
    pub account_id: Option<String>,
    pub state: RunState,
    pub error: Option<String>,
    pub scanned: i64,
    pub proposed: i64,
    pub finished_at: i64,
    /// False for runs that finished before usage was tracked.
    pub usage_recorded: bool,
    pub usage: Vec<InboxAgentRunUsage>,
}

/// What one run asked of one AI model.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct InboxAgentRunUsage {
    pub provider: String,
    pub model: String,
    pub requests: i64,
    pub input_tokens: i64,
    pub output_tokens: i64,
    pub reported_cost_requests: i64,
    pub reported_cost_usd: f64,
}

/// A completed run's measured AI usage.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct InboxAgentRunCost {
    pub run_id: String,
    pub finished_at: i64,
    pub account_id: Option<String>,
    pub usage: Vec<InboxAgentRunUsage>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct UpdateInboxAgentConfig {
    pub agent_id: AgentId,
    pub enabled: bool,
    pub age_days: i64,
    pub max_threads_per_run: i64,
    pub include_starred: bool,
    pub account_id: Option<String>,
    pub schedule_hours: Option<i64>,
}

/// Non-secret AI provider settings supplied by the UI for manual and scheduled runs.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct AiRunConfig {
    pub provider: AiProvider,
    pub model: String,
    pub fast_model: Option<String>,
    #[serde(default)]
    pub model_price: Option<ModelPrice>,
    #[serde(default)]
    pub fast_model_price: Option<ModelPrice>,
    pub endpoint: Option<String>,
    #[serde(default)]
    pub custom_endpoint_id: Option<String>,
    #[serde(default)]
    pub reasoning: Reasoning,
}

impl AiRunConfig {
    pub(crate) fn fast_or_main_model(&self) -> (&str, Reasoning, Option<ModelPrice>) {
        if let Some(fast) = self
            .fast_model
            .as_deref()
            .map(str::trim)
            .filter(|m| !m.is_empty())
        {
            let price = self.fast_model_price.clone().or_else(|| {
                (fast == self.model.trim())
                    .then(|| self.model_price.clone())
                    .flatten()
            });
            (fast, self.reasoning, price)
        } else {
            (
                self.model.trim(),
                Reasoning::Default,
                self.model_price.clone(),
            )
        }
    }

    pub(crate) fn main_model(&self) -> (&str, Reasoning, Option<ModelPrice>) {
        (
            self.model.trim(),
            Reasoning::Default,
            self.model_price.clone(),
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum RunState {
    Queued,
    Running,
    Paused,
    Completed,
    Failed,
    Cancelled,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct InboxAgentRun {
    pub id: String,
    pub agent_id: AgentId,
    pub account_id: Option<String>,
    pub state: RunState,
    pub reason: Option<String>,
    pub scanned_count: i64,
    pub proposed_count: i64,
    pub created_at: i64,
    pub started_at: Option<i64>,
    pub finished_at: Option<i64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ProposalKind {
    ArchiveWithSummary,
    ArchiveAsResolved,
    ArchiveAsExpired,
    DraftReply,
    SenderHygiene,
    DigestItem,
    DraftFollowUp,
}

impl ProposalKind {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::ArchiveWithSummary => "archive_with_summary",
            Self::ArchiveAsResolved => "archive_as_resolved",
            Self::ArchiveAsExpired => "archive_as_expired",
            Self::DraftReply => "draft_reply",
            Self::SenderHygiene => "sender_hygiene",
            Self::DigestItem => "digest_item",
            Self::DraftFollowUp => "draft_follow_up",
        }
    }

    /// How long a pending suggestion of this kind stays before it expires,
    /// measured from when it was created. Exhaustive, so a new kind cannot
    /// compile without a limit.
    pub(crate) fn expires_after_secs(self) -> i64 {
        let days = match self {
            Self::DraftReply => policy::EXPIRY_DRAFT_REPLY_DAYS,
            Self::ArchiveWithSummary => policy::EXPIRY_ARCHIVE_WITH_SUMMARY_DAYS,
            Self::ArchiveAsExpired => policy::EXPIRY_ARCHIVE_AS_EXPIRED_DAYS,
            Self::ArchiveAsResolved => policy::EXPIRY_ARCHIVE_AS_RESOLVED_DAYS,
            Self::SenderHygiene => policy::EXPIRY_SENDER_HYGIENE_DAYS,
            Self::DigestItem => policy::EXPIRY_DIGEST_ITEM_DAYS,
            Self::DraftFollowUp => policy::EXPIRY_DRAFT_FOLLOW_UP_DAYS,
        };
        days * 86_400
    }

    pub(crate) fn parse(raw: &str) -> Option<Self> {
        match raw {
            "archive_with_summary" => Some(Self::ArchiveWithSummary),
            "archive_as_resolved" => Some(Self::ArchiveAsResolved),
            "archive_as_expired" => Some(Self::ArchiveAsExpired),
            "draft_reply" => Some(Self::DraftReply),
            "sender_hygiene" => Some(Self::SenderHygiene),
            "digest_item" => Some(Self::DigestItem),
            "draft_follow_up" => Some(Self::DraftFollowUp),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ProposalState {
    Pending,
    Accepted,
    Dismissed,
    Superseded,
    /// Left unanswered past its kind's limit. Blocks re-proposal of the same
    /// thread revision like a dismissal does.
    Expired,
}

impl ProposalState {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Accepted => "accepted",
            Self::Dismissed => "dismissed",
            Self::Superseded => "superseded",
            Self::Expired => "expired",
        }
    }

    pub(crate) fn parse(raw: &str) -> Option<Self> {
        match raw {
            "pending" => Some(Self::Pending),
            "accepted" => Some(Self::Accepted),
            "dismissed" => Some(Self::Dismissed),
            "superseded" => Some(Self::Superseded),
            "expired" => Some(Self::Expired),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ProposalEvidence {
    pub kind: String,
    pub id: String,
    pub label: String,
    pub excerpt: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ProposalPayload {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub takeaways: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deadline: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note_title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suggest_save_to_note: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resolved_by_kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resolved_by_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_completion_source: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expired_date: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reply_draft: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gentle_out_draft: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sender_email: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sender_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub aging_unread_count: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quick_dismiss_count: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dismiss_count: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inbox_thread_ids: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recommendation: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub consecutive_own_count: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offered_hold_status: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recipients: Option<Vec<String>>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct InboxAgentProposal {
    pub id: String,
    pub agent_id: AgentId,
    pub account_id: String,
    pub thread_id: String,
    pub thread_revision: String,
    pub thread_subject: String,
    pub thread_sender: String,
    pub thread_last_received_at: String,
    pub thread_snippet: String,
    pub thread_unread: bool,
    pub thread_starred: bool,
    pub kind: ProposalKind,
    pub state: ProposalState,
    pub headline: String,
    pub reason: String,
    pub payload: ProposalPayload,
    pub evidence: Vec<ProposalEvidence>,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct InboxAgentsSnapshot {
    pub runner_enabled: bool,
    pub agents: Vec<InboxAgentConfig>,
    pub active_runs: Vec<InboxAgentRun>,
    pub proposals: Vec<InboxAgentProposal>,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn price(input: f64, output: f64) -> ModelPrice {
        ModelPrice {
            input_per_million: input,
            output_per_million: output,
            cache_read_per_million: None,
            cache_write_per_million: None,
        }
    }

    fn base_config() -> AiRunConfig {
        AiRunConfig {
            provider: AiProvider::OpenRouter,
            model: "main/model".into(),
            fast_model: None,
            model_price: Some(price(3.0, 15.0)),
            fast_model_price: None,
            endpoint: None,
            custom_endpoint_id: None,
            reasoning: Reasoning::Off,
        }
    }

    #[test]
    fn fast_or_main_model_uses_model_price_when_no_fast_model_is_set() {
        let cfg = base_config();
        assert_eq!(
            cfg.fast_or_main_model(),
            ("main/model", Reasoning::Default, Some(price(3.0, 15.0)))
        );
    }

    #[test]
    fn fast_or_main_model_uses_fast_model_price_for_distinct_fast_model() {
        let mut cfg = base_config();
        cfg.fast_model = Some("fast/model".into());
        cfg.fast_model_price = Some(price(0.5, 1.5));
        assert_eq!(
            cfg.fast_or_main_model(),
            ("fast/model", Reasoning::Off, Some(price(0.5, 1.5)))
        );
    }

    #[test]
    fn fast_or_main_model_does_not_leak_model_price_into_distinct_unpriced_fast_model() {
        let mut cfg = base_config();
        cfg.fast_model = Some("fast/model".into());
        cfg.fast_model_price = None;
        assert_eq!(
            cfg.fast_or_main_model(),
            ("fast/model", Reasoning::Off, None)
        );
    }

    #[test]
    fn fast_or_main_model_reuses_model_price_when_fast_model_matches_main_model() {
        let mut cfg = base_config();
        cfg.fast_model = Some(" main/model ".into());
        cfg.fast_model_price = None;
        assert_eq!(
            cfg.fast_or_main_model(),
            ("main/model", Reasoning::Off, Some(price(3.0, 15.0)))
        );
    }

    #[test]
    fn main_model_always_returns_model_price() {
        let mut cfg = base_config();
        cfg.fast_model = Some("fast/model".into());
        cfg.fast_model_price = Some(price(0.5, 1.5));
        assert_eq!(
            cfg.main_model(),
            ("main/model", Reasoning::Default, Some(price(3.0, 15.0)))
        );
    }

    #[test]
    fn legacy_ai_run_config_json_deserializes_without_price_fields() {
        let raw = r#"{
            "provider": "openai",
            "model": "gpt-4o",
            "fastModel": "gpt-4o-mini",
            "endpoint": null,
            "reasoning": "default"
        }"#;
        let parsed: AiRunConfig = serde_json::from_str(raw).unwrap();
        assert_eq!(parsed.model, "gpt-4o");
        assert_eq!(parsed.fast_model.as_deref(), Some("gpt-4o-mini"));
        assert_eq!(parsed.model_price, None);
        assert_eq!(parsed.fast_model_price, None);
    }
}
