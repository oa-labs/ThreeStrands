//! Central bounds and defaults for standing Inbox Assistants.

pub const CONCURRENT_JOBS: i64 = 1;
pub const LEASE_SECONDS: i64 = 180;
pub const POLL_MILLIS: u64 = 2_000;

// The four bounds below must equal `INBOX_ASSISTANT_LIMITS` in
// `src/inboxAssistantPolicy.ts`; `inboxAssistantPolicyContract.test.ts` enforces it.
pub const MIN_AGE_DAYS: i64 = 1;
pub const MAX_AGE_DAYS: i64 = 365;
pub const MIN_THREADS_PER_RUN: i64 = 1;
pub const MAX_THREADS_PER_RUN: i64 = 30;

pub const STALE_READ_MIN_CHARS: usize = 1_200;
pub const MAX_CANDIDATE_MESSAGES: usize = 8;
pub const MAX_CANDIDATE_BODY_CHARS: usize = 4_000;
pub const MAX_RELATED_THREADS: usize = 3;
pub const MAX_RELATED_EVENTS: usize = 3;
pub const MAX_RELATED_MESSAGES_PER_THREAD: usize = 3;
pub const MAX_RELATED_BODY_CHARS: usize = 1_000;
pub const MAX_EXCERPT_CHARS: usize = 240;

pub const MIN_RESOLVED_CONFIDENCE: f64 = 0.75;
pub const MIN_REPLY_CONFIDENCE: f64 = 0.70;
pub const MIN_FOLLOW_UP_CONFIDENCE: f64 = 0.75;

/// Unanswered Sent Follow-Up: ignore sent mail older than this window so
/// enabling the assistant never dredges up stale history.
pub const UNANSWERED_SENT_LOOKBACK_DAYS: i64 = 30;
/// Stop proposing automatic follow-ups after this many consecutive own
/// messages at the tail of a thread.
pub const UNANSWERED_SENT_MAX_CONSECUTIVE_OWN: usize = 3;
/// Skip outbound broadcasts with more external recipients than this.
pub const UNANSWERED_SENT_MAX_RECIPIENTS: usize = 8;

/// Sender Hygiene Advisor: how far back triage telemetry counts.
pub const HYGIENE_LOOKBACK_DAYS: i64 = 90;
/// Quick dismissals (opened, archived or trashed within a second) needed
/// before a sender qualifies on dismissal behavior...
pub const HYGIENE_MIN_QUICK_DISMISSALS: i64 = 3;
/// ...together with this share of the sender's Inbox dispositions.
pub const HYGIENE_MIN_QUICK_RATE: f64 = 0.6;
/// Unread Inbox conversations older than the assistant's age setting that
/// qualify a sender on their own.
pub const HYGIENE_MIN_AGING_UNREAD: i64 = 3;
/// A sender whose suggestion was dismissed is left alone for this long.
pub const HYGIENE_DISMISSED_COOLDOWN_DAYS: i64 = 30;
/// Most of a sender's Inbox conversations a proposal carries.
pub const HYGIENE_MAX_INBOX_THREADS: usize = 25;
/// Conversations listed as evidence on a proposal.
pub const HYGIENE_EVIDENCE_THREADS: usize = 3;

/// Stale Reads Digest: most items sent to the model in one batched request.
pub const DIGEST_ITEMS_PER_REQUEST: usize = 15;
/// Longest gist, in characters, for one digest item.
pub const DIGEST_GIST_MAX_CHARS: usize = 160;
/// Most body text, in characters, sent to the model for one digest item.
pub const DIGEST_ITEM_BODY_CHARS: usize = 1_500;
/// Longest deadline label a digest item keeps.
pub const DIGEST_DEADLINE_MAX_CHARS: usize = 40;

/// How long a pending suggestion waits, from its creation, before it expires.
/// Expired suggestions disappear and are not proposed again for the same
/// conversation revision; new mail in the conversation allows a fresh one.
/// Stale Read deadlines are free text ("Dec 16", no year), so they do not
/// shorten the limit.
pub const EXPIRY_DRAFT_REPLY_DAYS: i64 = 7;
pub const EXPIRY_ARCHIVE_WITH_SUMMARY_DAYS: i64 = 14;
pub const EXPIRY_ARCHIVE_AS_EXPIRED_DAYS: i64 = 21;
pub const EXPIRY_ARCHIVE_AS_RESOLVED_DAYS: i64 = 21;
pub const EXPIRY_SENDER_HYGIENE_DAYS: i64 = 30;
pub const EXPIRY_DIGEST_ITEM_DAYS: i64 = 14;
pub const EXPIRY_DRAFT_FOLLOW_UP_DAYS: i64 = 7;

pub fn valid_schedule_hours(hours: Option<i64>) -> bool {
    matches!(hours, None | Some(24) | Some(168))
}
