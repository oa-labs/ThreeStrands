//! Stage 2 bounded AI verification and strict evidence validation for Inbox Assistants.

use std::collections::{HashMap, HashSet};

use chrono::{DateTime, FixedOffset, NaiveDate, Utc};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::json;

use super::candidates::{CandidateMessage, CandidateThread};
use super::policy::*;
use super::{AgentId, AiRunConfig, ProposalEvidence, ProposalKind, ProposalPayload};
use crate::ai::manifest::Feature;
use crate::ai::output::strip_markdown_fences;
use crate::ai::provider::{call_provider_reply, AiCall, OutputSchema, STRUCTURED_OUTPUT_TOKENS};
use crate::ai::requests::RequestControl;
use crate::ai::schema::schema_value;
use crate::ai::{sent_message_count, with_purpose, RequestPurpose};

#[derive(Clone, Debug)]
pub(crate) struct AnalyzedProposal {
    pub kind: ProposalKind,
    pub headline: String,
    pub reason: String,
    pub payload: ProposalPayload,
    pub evidence: Vec<ProposalEvidence>,
}

pub(crate) const STALE_READS_SYSTEM_PROMPT: &str = concat!(
    "You summarize aging newsletters and long unread emails for an email client.\n",
    crate::ai::prompts::untrusted_data_guard!("Message subjects and bodies in the input JSON"),
    r#"
Use only facts present in the messages. Return only a JSON object matching the schema with no markdown fences.
- Set worthSummarizing=false if the email is trivial noise (e.g. a 1-line receipt or OTP) with nothing substantive to read.
- Otherwise provide: headline (crisp 1-line summary with no "Summary:" prefix), reason (1 sentence explaining why archiving after reading makes sense), takeaways (2-3 plain-text bullets <= 18 words each without bullet characters or repeating headline), deadline (short date label like "Dec 16" only if explicitly stated, else null), noteTitle (short Notes title, or null), suggestSaveToNote (true only for durable reference material/guides/ideas, false for reminders/announcements/promotions), sourceMessageId (exact message ID from input), and excerpt (short verbatim excerpt from that message)."#
);

pub(crate) const RESOLVED_SWEEPER_SYSTEM_PROMPT: &str = concat!(
    "You check whether an aging email in the user's Inbox has been handled elsewhere or has expired.\n",
    crate::ai::prompts::untrusted_data_guard!("Email and event texts in the input JSON"),
    r#"
Use only the supplied messages, relatedThreads, relatedEvents, userAddresses, and currentTime. Return only a JSON object matching the schema with no markdown fences.
- Use userAddresses to match the candidate message's To recipients (to). Work belongs to the user only when they are a direct recipient and the request applies to them. Being copied, sharing participants, or finding a similar subject is insufficient.
- Set verdict to "resolved" only when a later related message or past event description explicitly shows the same request was handled. A scheduled or elapsed event alone does not prove the work happened. Set resolvedByKind ("thread" or "event"), resolvedById (exact threadId or eventId), and resolvedByExcerpt (short exact quote showing the outcome). For a thread, also set resolvedByMessageId to the exact sourceMessageId of the later message; for an event, set it to null and quote description.
- Set verdict to "expired" only for time-bound mail with a clear cutoff. Use currentTime as the current instant. Anchor relative dates to the cited message's sentAt. For an unambiguous time, set expiredAt to RFC 3339 with seconds and the stated numeric offset or Z, or the offset in the stated zone on that date, including DST. If the source names an IANA timezone, return it in expiryTimeZone; otherwise set that field to null. Compare instants. If the zone, date, or clock time is ambiguous, including a DST gap or overlap without an offset, return "keep".
- Use expiredDate (YYYY-MM-DD) only for an unambiguous date-only cutoff with no specified timezone. Treat it as valid through that whole date on the device's local calendar represented by currentTime. Compare date-only values as calendar dates. Never turn an ambiguous timed cutoff into a date-only one.
- Otherwise set verdict to "keep". Set unused resolution and expiry fields to null. Always cite the candidate sourceMessageId and a short exact excerpt; for expiration the excerpt must include the stated cutoff."#
);

pub(crate) const AGING_REPLIES_SYSTEM_PROMPT: &str = concat!(
    "You decide whether an aging email genuinely needs a reply and draft a concise response.\n",
    crate::ai::prompts::untrusted_data_guard!("Message subjects and bodies in the input JSON"),
    r#"
Return only a JSON object matching the schema with no markdown fences.
- Set needsReply=true only for an unanswered request that applies to the user in a message with one of userAddresses in to. Set it to false for copied-only mail, requests directed to someone else, notifications, automated updates, newsletters, or requests already answered in a later message. Messages marked isOwn are from the user.
- Use currentTime as the current instant and each message's sentAt for relative dates in that message. Respect stated offsets and daylight saving time on the date in question. When timing or whether a request is still open is unclear, abstain from claims about it.
- If needsReply=true, write replyDraft (clear, polite, and substantive), and if ageDays >= 5, also write gentleOutDraft (a brief check-in asking whether a reply is still needed; otherwise null). If the user has not decided whether to accept an offer or make a commitment, leave the choice open or ask a clarifying question.
- "#,
    crate::ai::prompts::reply_grounding_rule!("the supplied messages"),
    r#" Apply this to both draft variants. Do not claim the user has done something or promise anything new.
- Always cite the sourceMessageId being replied to and a short exact excerpt from it."#
);

pub(crate) const UNANSWERED_SENT_SYSTEM_PROMPT: &str = concat!(
    "You check whether an unanswered email the user sent expects a reply and draft a concise follow-up.\n",
    crate::ai::prompts::untrusted_data_guard!("Email, event, and hold texts in the input JSON"),
    r#"
Return only a JSON object matching the schema with no markdown fences.
- Set needsFollowUp=true only when the user's latest sent message (isOwn=true) contains an unanswered question, request, proposal, or offered meeting times expecting a reply from externalRecipients.
- Set needsFollowUp=false for thank-yous, FYIs, confirmations, receipts, clean handoffs, or when relatedThreads (a newer inbound reply from the recipient) or relatedEvents (a calendar event with the recipient after the email) shows the request or scheduling is already resolved.
- Check offeredHolds: if any offered meeting time has passed=true or a non-null conflictTitle, acknowledge that in replyDraft (for example, ask what new times work) rather than re-pitching a dead or conflicted slot. Never invent replacement calendar times or availability.
- Use currentTime, ageDays, and consecutiveOwnCount: write replyDraft as a concise, polite bump referencing the concrete question or offered times (shorter and lower-pressure when consecutiveOwnCount >= 2). When ageDays >= 5 or consecutiveOwnCount >= 2, also write gentleOutDraft (a brief close-the-loop check-in asking if timing changed or if this is still relevant); otherwise set gentleOutDraft to null.
- "#,
    crate::ai::prompts::reply_grounding_rule!("the supplied messages and offeredHolds"),
    r#" Apply this to both draft variants. Do not claim the user has done something new or promise anything not stated.
- Always cite a sourceMessageId where isOwn=true in messages and a short verbatim excerpt from that message showing what was asked or offered."#
);

pub(super) fn stale_reads_schema() -> OutputSchema {
    OutputSchema {
        name: "stale_read_summary",
        description: "Summary and archive recommendation for an aging newsletter or long email.",
        schema: schema_value::<RawStaleRead>(),
    }
}

pub(super) fn resolved_sweeper_schema() -> OutputSchema {
    OutputSchema {
        name: "resolved_or_expired_check",
        description: "Check whether an aging email is already handled elsewhere or expired.",
        schema: schema_value::<RawResolvedCheck>(),
    }
}

pub(super) fn aging_replies_schema() -> OutputSchema {
    OutputSchema {
        name: "aging_reply_draft",
        description: "Reply-need check and draft response for an aging email.",
        schema: schema_value::<RawAgingReply>(),
    }
}

pub(super) fn unanswered_sent_schema() -> OutputSchema {
    OutputSchema {
        name: "unanswered_sent_follow_up",
        description: "Follow-up need check and draft bump for an unanswered sent email.",
        schema: schema_value::<RawUnansweredSent>(),
    }
}

pub(crate) const STALE_READS_DIGEST_SYSTEM_PROMPT: &str = concat!(
    "You write one-sentence gists of unread newsletters and articles for a weekly digest in an email client.\n",
    crate::ai::prompts::untrusted_data_guard!("Email subjects and bodies in the input JSON"),
    r#"
Use only facts present in each item. Return only a JSON object matching the schema with no markdown fences.
Return one entry per input item, echoing its candidateId exactly:
- gist: one plain-text sentence (<= 160 chars) saying what the email is actually about, without a "Summary:" prefix.
- suggestSaveToNote: true only for durable reference material, guides, or ideas worth keeping in Notes; false for announcements, promotions, and one-off reminders.
- deadline: short date label like "Dec 16" only if an explicit deadline or cutoff date is stated in that item, otherwise null.
- excerpt: a short verbatim substring from that item's bodyText or subject supporting the gist."#
);

/// What a batched digest request yields for one thread.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct DigestGist {
    pub gist: String,
    pub suggest_save_to_note: bool,
    pub deadline: Option<String>,
    pub excerpt: String,
}

#[allow(dead_code)]
#[derive(JsonSchema)]
#[schemars(rename_all = "camelCase", deny_unknown_fields)]
struct DigestResponseSchema {
    items: Vec<DigestItemSchema>,
}

#[allow(dead_code)]
#[derive(JsonSchema)]
#[schemars(inline, rename_all = "camelCase", deny_unknown_fields)]
struct DigestItemSchema {
    candidate_id: String,
    gist: String,
    suggest_save_to_note: bool,
    deadline: Option<String>,
    excerpt: String,
}

pub(super) fn digest_schema() -> OutputSchema {
    OutputSchema {
        name: "stale_reads_digest_gists",
        description: "One-sentence gists for a batch of unread newsletters and articles.",
        schema: schema_value::<DigestResponseSchema>(),
    }
}

fn candidate_digest_body(candidate: &CandidateThread) -> String {
    candidate
        .messages
        .last()
        .map(|m| {
            m.body_text
                .chars()
                .take(DIGEST_ITEM_BODY_CHARS)
                .collect::<String>()
        })
        .unwrap_or_default()
}

fn build_digest_prompt_json(candidates: &[&CandidateThread], current_date: &str) -> String {
    let items: Vec<_> = candidates
        .iter()
        .map(|c| {
            let newest = c.messages.last();
            json!({
                "candidateId": c.thread_id,
                "subject": c.subject,
                "ageDays": c.age_days,
                "sender": newest.map(|m| m.sender.as_str()).unwrap_or(""),
                "bodyText": candidate_digest_body(c),
            })
        })
        .collect();
    json!({ "currentDate": current_date, "items": items }).to_string()
}

/// Checks that a short deadline label (such as `"Nov 10"`, `"Dec 16"`, or
/// `"2026-12-16"`) is grounded in the source text: every numeric token and any
/// month/weekday token in `deadline` must appear in `source` (allowing month
/// names to match either the month word or its numeric month `1`..`12`).
fn deadline_is_grounded(deadline: &str, source: &str) -> bool {
    const MONTHS: &[(&str, &str, &str)] = &[
        ("jan", "january", "1"),
        ("feb", "february", "2"),
        ("mar", "march", "3"),
        ("apr", "april", "4"),
        ("may", "may", "5"),
        ("jun", "june", "6"),
        ("jul", "july", "7"),
        ("aug", "august", "8"),
        ("sep", "september", "9"),
        ("oct", "october", "10"),
        ("nov", "november", "11"),
        ("dec", "december", "12"),
    ];
    const WEEKDAYS: &[(&str, &str)] = &[
        ("mon", "monday"),
        ("tue", "tuesday"),
        ("wed", "wednesday"),
        ("thu", "thursday"),
        ("fri", "friday"),
        ("sat", "saturday"),
        ("sun", "sunday"),
    ];

    let source_numbers: HashSet<String> = source
        .split(|c: char| !c.is_ascii_digit())
        .filter(|s| !s.is_empty())
        .map(|s| {
            let stripped = s.trim_start_matches('0');
            if stripped.is_empty() {
                "0".to_string()
            } else {
                stripped.to_string()
            }
        })
        .collect();
    let source_words: HashSet<String> = source
        .split(|c: char| !c.is_alphabetic())
        .filter(|s| !s.is_empty())
        .map(|s| s.to_lowercase())
        .collect();

    let mut checked_any = false;
    for num in deadline
        .split(|c: char| !c.is_ascii_digit())
        .filter(|s| !s.is_empty())
    {
        checked_any = true;
        let canonical = num.trim_start_matches('0');
        let canonical = if canonical.is_empty() { "0" } else { canonical };
        if !source_numbers.contains(canonical) {
            return false;
        }
    }

    for word in deadline
        .split(|c: char| !c.is_alphabetic())
        .filter(|s| !s.is_empty())
        .map(|s| s.to_lowercase())
    {
        let prefix3: String = word.chars().take(3).collect();
        if let Some(&(abbr, full, num)) = MONTHS.iter().find(|&&(abbr, full, _)| {
            word == abbr || word == full || (word == "sept" && abbr == "sep")
        }) {
            checked_any = true;
            let has_month_word = source_words
                .iter()
                .any(|w| w == abbr || w == full || (abbr == "sep" && w == "sept"));
            if !has_month_word && !source_numbers.contains(num) {
                return false;
            }
        } else if let Some(&(abbr, full)) = WEEKDAYS
            .iter()
            .find(|&&(abbr, full)| prefix3 == abbr || word == full)
        {
            checked_any = true;
            if !source_words.iter().any(|w| w == abbr || w == full) {
                return false;
            }
        }
    }

    if checked_any {
        true
    } else {
        crate::ai::find_normalized_case_insensitive(source, deadline).is_some()
    }
}

/// Keeps only valid entries for known, first-seen candidate IDs whose `excerpt`
/// and optional `deadline` are grounded in that candidate's own subject/body.
/// Anything omitted, cross-wired from another batch item, or unverified is
/// absent from the result so the caller falls back to the deterministic gist.
pub(crate) fn validate_digest_response(
    candidates: &[&CandidateThread],
    raw: &str,
) -> HashMap<String, DigestGist> {
    let mut out = HashMap::new();
    let Ok(value) = serde_json::from_str::<serde_json::Value>(strip_markdown_fences(raw)) else {
        return out;
    };
    let Some(items) = value.get("items").and_then(|v| v.as_array()) else {
        return out;
    };
    let lookup: HashMap<&str, &CandidateThread> = candidates
        .iter()
        .map(|c| (c.thread_id.as_str(), *c))
        .collect();
    let mut seen: HashSet<String> = HashSet::new();
    for item in items {
        let Some(id) = item.get("candidateId").and_then(|v| v.as_str()) else {
            continue;
        };
        let Some(&candidate) = lookup.get(id) else {
            continue;
        };
        if !seen.insert(id.to_string()) {
            continue;
        }
        let Some(gist) = item.get("gist").and_then(|v| v.as_str()) else {
            continue;
        };
        let gist = gist.split_whitespace().collect::<Vec<_>>().join(" ");
        if gist.is_empty() || gist.chars().count() > DIGEST_GIST_MAX_CHARS {
            continue;
        }
        let Some(suggest) = item.get("suggestSaveToNote").and_then(|v| v.as_bool()) else {
            continue;
        };
        let Some(raw_excerpt) = item.get("excerpt").and_then(|v| v.as_str()) else {
            continue;
        };
        let body = candidate_digest_body(candidate);
        let Some(verified_excerpt) =
            crate::ai::find_normalized_case_insensitive(&body, raw_excerpt).or_else(|| {
                crate::ai::find_normalized_case_insensitive(&candidate.subject, raw_excerpt)
            })
        else {
            continue;
        };
        let deadline = item
            .get("deadline")
            .and_then(|v| v.as_str())
            .map(|d| {
                d.trim()
                    .chars()
                    .take(DIGEST_DEADLINE_MAX_CHARS)
                    .collect::<String>()
            })
            .filter(|d| !d.is_empty());
        if let Some(ref dl) = deadline {
            let combined = format!("{}\n{}", candidate.subject, body);
            if !deadline_is_grounded(dl, &combined) {
                continue;
            }
        }
        out.insert(
            id.to_string(),
            DigestGist {
                gist,
                suggest_save_to_note: suggest,
                deadline,
                excerpt: bounded_excerpt(verified_excerpt),
            },
        );
    }
    out
}

/// One batched request for up to `DIGEST_ITEMS_PER_REQUEST` threads.
pub(crate) async fn analyze_digest_chunk(
    candidates: &[&CandidateThread],
    ai: &AiRunConfig,
    api_key: &str,
    current_date: &str,
) -> Result<HashMap<String, DigestGist>, String> {
    debug_assert!(candidates.len() <= DIGEST_ITEMS_PER_REQUEST);
    let Some(first) = candidates.first() else {
        return Ok(HashMap::new());
    };
    let prompt = build_digest_prompt_json(candidates, current_date);
    let feature = Feature::AgentStaleReadsDigest;
    let schema = digest_schema();
    let (model, reasoning, price) = ai.fast_or_main_model();
    let mut purpose = RequestPurpose::about(
        feature.id(),
        "Stale Reads Digest",
        Some(sent_message_count(candidates.len())),
    );
    purpose.control = Some(RequestControl {
        request_id: uuid::Uuid::new_v4().to_string(),
        price,
        custom_endpoint_id: ai.custom_endpoint_id.clone(),
    });
    purpose.scope.account_ids = candidates
        .iter()
        .map(|c| c.account_id.clone())
        .collect::<HashSet<_>>()
        .into_iter()
        .collect();
    purpose.scope.record_id = Some(first.thread_id.clone());
    let reply = with_purpose(
        purpose,
        call_provider_reply(
            AiCall {
                feature,
                provider: ai.provider,
                model,
                endpoint: ai.endpoint.as_deref(),
                system_prompt: STALE_READS_DIGEST_SYSTEM_PROMPT,
                prompt: &prompt,
                max_tokens: STRUCTURED_OUTPUT_TOKENS,
                temperature: 0.2,
                schema: Some(&schema),
                api_key,
            },
            reasoning,
        ),
    )
    .await?;
    Ok(validate_digest_response(candidates, &reply.content))
}

#[allow(dead_code)]
#[derive(JsonSchema)]
#[serde(rename_all = "lowercase")]
enum ResolvedVerdict {
    Resolved,
    Expired,
    Keep,
}

#[allow(dead_code)]
#[derive(JsonSchema)]
#[serde(rename_all = "lowercase")]
enum ResolvedByKind {
    Thread,
    Event,
}

#[derive(Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
#[serde(rename_all = "camelCase")]
struct RawStaleRead {
    worth_summarizing: bool,
    headline: String,
    reason: String,
    takeaways: Vec<String>,
    deadline: Option<String>,
    note_title: Option<String>,
    suggest_save_to_note: bool,
    source_message_id: String,
    excerpt: String,
}

#[derive(Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
#[serde(rename_all = "camelCase")]
struct RawResolvedCheck {
    #[schemars(with = "ResolvedVerdict")]
    verdict: String,
    confidence: f64,
    headline: String,
    reason: String,
    #[schemars(with = "Option<ResolvedByKind>")]
    resolved_by_kind: Option<String>,
    resolved_by_id: Option<String>,
    resolved_by_message_id: Option<String>,
    resolved_by_excerpt: Option<String>,
    expired_date: Option<String>,
    expired_at: Option<String>,
    expiry_time_zone: Option<String>,
    source_message_id: String,
    excerpt: String,
}

#[derive(Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
#[serde(rename_all = "camelCase")]
struct RawAgingReply {
    needs_reply: bool,
    confidence: f64,
    headline: String,
    reason: String,
    reply_draft: String,
    gentle_out_draft: Option<String>,
    source_message_id: String,
    excerpt: String,
}

#[derive(Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
#[serde(rename_all = "camelCase")]
struct RawUnansweredSent {
    needs_follow_up: bool,
    confidence: f64,
    headline: String,
    reason: String,
    reply_draft: String,
    gentle_out_draft: Option<String>,
    source_message_id: String,
    excerpt: String,
}

fn find_excerpt<'a>(
    candidate: &'a CandidateThread,
    message_id: &str,
    excerpt: &str,
) -> Option<&'a str> {
    let msg = candidate.messages.iter().find(|m| m.id == message_id)?;
    crate::ai::find_normalized_case_insensitive(&msg.body_text, excerpt)
}

fn bounded_excerpt(value: &str) -> String {
    value.trim().chars().take(MAX_EXCERPT_CHARS).collect()
}

fn prompt_messages(messages: &[CandidateMessage]) -> Vec<serde_json::Value> {
    messages
        .iter()
        .map(|message| {
            json!({
                "sourceMessageId": message.id,
                "sender": message.sender,
                "to": message.recipients,
                "sentAt": message.sent_at,
                "isOwn": message.is_own,
                "bodyText": message.body_text,
            })
        })
        .collect()
}

fn build_prompt_json(
    agent_id: AgentId,
    candidate: &CandidateThread,
    now: DateTime<FixedOffset>,
) -> String {
    let mut prompt = json!({
        "threadId": candidate.thread_id,
        "subject": candidate.subject,
        "ageDays": candidate.age_days,
        "hasUnsubscribe": candidate.has_unsubscribe,
        "messages": prompt_messages(&candidate.messages),
    });
    if agent_id == AgentId::StaleReads {
        prompt["currentDate"] = json!(now.with_timezone(&Utc).date_naive());
    } else {
        prompt["currentTime"] = json!(now.to_rfc3339());
        prompt["userAddresses"] = json!(candidate.user_addresses);
    }
    if matches!(
        agent_id,
        AgentId::ResolvedAndExpired | AgentId::UnansweredSent
    ) {
        prompt["relatedThreads"] = json!(candidate
            .related_threads
            .iter()
            .map(|thread| json!({
                "threadId": thread.thread_id,
                "subject": thread.subject,
                "lastMessageAt": thread.last_message_at,
                "messages": prompt_messages(&thread.messages),
            }))
            .collect::<Vec<_>>());
        prompt["relatedEvents"] = json!(candidate
            .related_events
            .iter()
            .map(|event| json!({
                "eventId": event.event_id,
                "title": event.title,
                "description": event.description,
                "start": event.start,
                "end": event.end,
            }))
            .collect::<Vec<_>>());
    }
    if agent_id == AgentId::UnansweredSent {
        prompt["consecutiveOwnCount"] = json!(candidate.consecutive_own_count);
        prompt["externalRecipients"] = json!(candidate.external_recipients);
        prompt["offeredHolds"] = json!(candidate
            .offered_holds
            .iter()
            .map(|hold| json!({
                "start": hold.start,
                "end": hold.end,
                "expiresAt": hold.expires_at,
                "passed": hold.passed,
                "conflictTitle": hold.conflict_title,
            }))
            .collect::<Vec<_>>());
    }
    prompt.to_string()
}

fn exact_excerpt<'a>(body: &'a str, excerpt: &str) -> Option<&'a str> {
    let excerpt = excerpt.trim();
    if excerpt.is_empty() || excerpt.chars().count() > MAX_EXCERPT_CHARS {
        return None;
    }
    let start = body.find(excerpt)?;
    body.get(start..start + excerpt.len())
}

pub(crate) fn validate_stale_reads_response(
    candidate: &CandidateThread,
    raw: &str,
) -> Option<AnalyzedProposal> {
    let parsed: RawStaleRead = serde_json::from_str(strip_markdown_fences(raw)).ok()?;
    if !parsed.worth_summarizing {
        return None;
    }
    let takeaways: Vec<String> = parsed
        .takeaways
        .into_iter()
        .map(|item| {
            item.trim()
                .trim_start_matches(|c| matches!(c, '•' | '-' | '*'))
                .trim()
                .to_string()
        })
        .filter(|item| !item.is_empty())
        .take(4)
        .collect();
    let headline = parsed.headline.trim().to_string();
    let reason = parsed.reason.trim().to_string();
    if takeaways.is_empty() || headline.is_empty() || reason.is_empty() {
        return None;
    }
    let deadline = parsed
        .deadline
        .map(|d| d.trim().chars().take(40).collect::<String>())
        .filter(|d| !d.is_empty());
    let summary = takeaways
        .iter()
        .map(|item| format!("• {item}"))
        .collect::<Vec<_>>()
        .join("\n");
    let verified_excerpt =
        find_excerpt(candidate, parsed.source_message_id.trim(), &parsed.excerpt)?;
    let candidate_text = format!(
        "{}\n{}",
        candidate.subject,
        candidate
            .messages
            .iter()
            .map(|m| m.body_text.as_str())
            .collect::<Vec<_>>()
            .join("\n")
    );
    let deadline = deadline.filter(|dl| deadline_is_grounded(dl, &candidate_text));
    let note_title = parsed
        .note_title
        .map(|t| t.trim().to_string())
        .filter(|t| !t.is_empty())
        .unwrap_or_else(|| candidate.subject.clone());
    Some(AnalyzedProposal {
        kind: ProposalKind::ArchiveWithSummary,
        headline,
        reason,
        payload: ProposalPayload {
            summary: Some(summary),
            takeaways: Some(takeaways),
            deadline,
            note_title: Some(note_title),
            suggest_save_to_note: Some(parsed.suggest_save_to_note),
            ..Default::default()
        },
        evidence: vec![ProposalEvidence {
            kind: "message".into(),
            id: parsed.source_message_id.trim().to_string(),
            label: candidate.subject.clone(),
            excerpt: Some(bounded_excerpt(verified_excerpt)),
        }],
    })
}

fn verified_resolution(
    candidate: &CandidateThread,
    parsed: &RawResolvedCheck,
    now: DateTime<FixedOffset>,
) -> Option<ProposalEvidence> {
    let kind = parsed.resolved_by_kind.as_deref()?;
    let id = parsed.resolved_by_id.as_deref()?;
    let quote = parsed.resolved_by_excerpt.as_deref()?;
    let latest_incoming = candidate
        .messages
        .iter()
        .rev()
        .find(|message| !message.is_own)?;
    let received = DateTime::parse_from_rfc3339(&latest_incoming.sent_at).ok()?;
    let (label, excerpt) = match kind {
        "thread" => {
            let thread = candidate
                .related_threads
                .iter()
                .find(|thread| thread.thread_id == id)?;
            let message_id = parsed.resolved_by_message_id.as_deref()?;
            let message = thread
                .messages
                .iter()
                .find(|message| message.id == message_id)?;
            let sent = DateTime::parse_from_rfc3339(&message.sent_at).ok()?;
            if sent <= received || sent > now {
                return None;
            }
            (&thread.subject, exact_excerpt(&message.body_text, quote)?)
        }
        "event" if parsed.resolved_by_message_id.is_none() => {
            let event = candidate
                .related_events
                .iter()
                .find(|event| event.event_id == id)?;
            let start = DateTime::parse_from_rfc3339(&event.start).ok()?;
            let end = DateTime::parse_from_rfc3339(&event.end).ok()?;
            if start <= received || end <= start || end >= now {
                return None;
            }
            (&event.title, exact_excerpt(&event.description, quote)?)
        }
        _ => return None,
    };
    Some(ProposalEvidence {
        kind: kind.to_owned(),
        id: id.to_owned(),
        label: label.clone(),
        excerpt: Some(excerpt.to_owned()),
    })
}

fn verified_expiry(parsed: &RawResolvedCheck, now: DateTime<FixedOffset>) -> Option<NaiveDate> {
    match (
        parsed.expired_date.as_deref(),
        parsed.expired_at.as_deref(),
        parsed.expiry_time_zone.as_deref(),
    ) {
        (Some(raw), None, None) => {
            let expiry = NaiveDate::parse_from_str(raw, "%Y-%m-%d").ok()?;
            (expiry.to_string() == raw && expiry < now.date_naive()).then_some(expiry)
        }
        (None, Some(raw), zone) if !raw.ends_with("-00:00") => {
            let expiry = DateTime::parse_from_rfc3339(raw).ok()?;
            if let Some(zone) = zone {
                let zone: chrono_tz::Tz = zone.parse().ok()?;
                if expiry.with_timezone(&zone).naive_local() != expiry.naive_local() {
                    return None;
                }
            }
            (expiry < now).then(|| expiry.date_naive())
        }
        _ => None,
    }
}

pub(crate) fn validate_resolved_response(
    candidate: &CandidateThread,
    raw: &str,
    now: DateTime<FixedOffset>,
) -> Option<AnalyzedProposal> {
    let parsed: RawResolvedCheck = serde_json::from_str(strip_markdown_fences(raw)).ok()?;
    if !(MIN_RESOLVED_CONFIDENCE..=1.0).contains(&parsed.confidence) {
        return None;
    }
    let headline = parsed.headline.trim().to_string();
    let reason = parsed.reason.trim().to_string();
    if headline.is_empty() || reason.is_empty() {
        return None;
    }
    let source = candidate
        .messages
        .iter()
        .find(|message| message.id == parsed.source_message_id)?;
    let excerpt = exact_excerpt(&source.body_text, &parsed.excerpt)?;
    let mut evidence = vec![ProposalEvidence {
        kind: "message".into(),
        id: source.id.clone(),
        label: candidate.subject.clone(),
        excerpt: Some(excerpt.to_owned()),
    }];

    let (kind, payload) = match parsed.verdict.as_str() {
        "resolved" if source.is_addressed_to_user(&candidate.user_addresses) => {
            let resolution = verified_resolution(candidate, &parsed, now)?;
            let payload = ProposalPayload {
                resolved_by_kind: Some(resolution.kind.clone()),
                resolved_by_id: Some(resolution.id.clone()),
                ..Default::default()
            };
            evidence.insert(0, resolution);
            (ProposalKind::ArchiveAsResolved, payload)
        }
        "expired" => {
            let expired_date = verified_expiry(&parsed, now)?;
            let cutoff = parsed
                .expired_at
                .as_deref()
                .or(parsed.expired_date.as_deref())?;
            evidence[0].label = format!("Expired {cutoff}");
            let payload = ProposalPayload {
                expired_date: Some(expired_date.to_string()),
                ..Default::default()
            };
            (ProposalKind::ArchiveAsExpired, payload)
        }
        _ => return None,
    };
    Some(AnalyzedProposal {
        kind,
        headline,
        reason,
        payload,
        evidence,
    })
}

pub(crate) fn validate_aging_reply_response(
    candidate: &CandidateThread,
    raw: &str,
) -> Option<AnalyzedProposal> {
    let parsed: RawAgingReply = serde_json::from_str(strip_markdown_fences(raw)).ok()?;
    if !parsed.needs_reply || !(MIN_REPLY_CONFIDENCE..=1.0).contains(&parsed.confidence) {
        return None;
    }
    let headline = parsed.headline.trim().to_string();
    let reason = parsed.reason.trim().to_string();
    let reply_draft = parsed.reply_draft.trim().to_string();
    if headline.is_empty() || reason.is_empty() || reply_draft.is_empty() {
        return None;
    }
    let index = candidate
        .messages
        .iter()
        .position(|message| message.id == parsed.source_message_id)?;
    let source = &candidate.messages[index];
    if !source.is_addressed_to_user(&candidate.user_addresses)
        || candidate.messages[index + 1..]
            .iter()
            .any(|message| message.is_own)
    {
        return None;
    }
    let excerpt = exact_excerpt(&source.body_text, &parsed.excerpt)?;
    let gentle_out = parsed
        .gentle_out_draft
        .map(|d| d.trim().to_string())
        .filter(|d| !d.is_empty() && candidate.age_days >= 5);
    Some(AnalyzedProposal {
        kind: ProposalKind::DraftReply,
        headline,
        reason,
        payload: ProposalPayload {
            message_id: Some(source.id.clone()),
            reply_draft: Some(reply_draft),
            gentle_out_draft: gentle_out,
            ..Default::default()
        },
        evidence: vec![ProposalEvidence {
            kind: "message".into(),
            id: source.id.clone(),
            label: candidate.subject.clone(),
            excerpt: Some(excerpt.to_owned()),
        }],
    })
}

fn summarize_offered_hold_status(
    holds: &[super::candidates::OfferedHoldContext],
) -> Option<String> {
    if holds.is_empty() {
        return None;
    }
    let conflicts: Vec<&str> = holds
        .iter()
        .filter_map(|hold| {
            hold.conflict_title
                .as_deref()
                .map(str::trim)
                .filter(|t| !t.is_empty())
        })
        .collect();
    let passed = holds.iter().filter(|hold| hold.passed).count();
    let mut parts = Vec::new();
    if let Some(title) = conflicts.first() {
        if conflicts.len() == 1 {
            parts.push(format!("1 offered time is now booked: {title}"));
        } else {
            parts.push(format!(
                "{} offered times conflict with booked events",
                conflicts.len()
            ));
        }
    }
    if passed == 1 {
        parts.push("1 offered time has passed".to_string());
    } else if passed > 1 {
        parts.push(format!("{passed} offered times have passed"));
    }
    if parts.is_empty() {
        None
    } else {
        Some(parts.join(" · "))
    }
}

pub(crate) fn validate_unanswered_sent_response(
    candidate: &CandidateThread,
    raw: &str,
) -> Option<AnalyzedProposal> {
    let parsed: RawUnansweredSent = serde_json::from_str(strip_markdown_fences(raw)).ok()?;
    if !parsed.needs_follow_up || !(MIN_FOLLOW_UP_CONFIDENCE..=1.0).contains(&parsed.confidence) {
        return None;
    }
    let headline = parsed.headline.trim().to_string();
    let reason = parsed.reason.trim().to_string();
    let reply_draft = parsed.reply_draft.trim().to_string();
    if headline.is_empty() || reason.is_empty() || reply_draft.is_empty() {
        return None;
    }
    let source = candidate
        .messages
        .iter()
        .find(|message| message.id == parsed.source_message_id)?;
    if !source.is_own {
        return None;
    }
    let excerpt = exact_excerpt(&source.body_text, &parsed.excerpt)?;
    let latest_id = candidate.messages.last()?.id.clone();
    let gentle_out = parsed
        .gentle_out_draft
        .map(|d| d.trim().to_string())
        .filter(|d| {
            !d.is_empty() && (candidate.age_days >= 5 || candidate.consecutive_own_count >= 2)
        });
    let offered_hold_status = summarize_offered_hold_status(&candidate.offered_holds);
    let consecutive_own_count =
        (candidate.consecutive_own_count > 0).then_some(candidate.consecutive_own_count as i64);
    let recipients =
        (!candidate.external_recipients.is_empty()).then(|| candidate.external_recipients.clone());
    Some(AnalyzedProposal {
        kind: ProposalKind::DraftFollowUp,
        headline,
        reason,
        payload: ProposalPayload {
            message_id: Some(latest_id),
            reply_draft: Some(reply_draft),
            gentle_out_draft: gentle_out,
            consecutive_own_count,
            offered_hold_status,
            recipients,
            ..Default::default()
        },
        evidence: vec![ProposalEvidence {
            kind: "message".into(),
            id: source.id.clone(),
            label: candidate.subject.clone(),
            excerpt: Some(excerpt.to_owned()),
        }],
    })
}

pub(crate) async fn analyze_candidate(
    agent_id: AgentId,
    candidate: &CandidateThread,
    ai: &AiRunConfig,
    api_key: &str,
    now: DateTime<FixedOffset>,
) -> Result<Option<AnalyzedProposal>, String> {
    if matches!(agent_id, AgentId::SenderHygiene | AgentId::StaleReadsDigest) {
        // Sender Hygiene is local and deterministic. The digest batches its
        // threads through `analyze_digest_chunk` instead.
        return Ok(None);
    }
    let prompt = build_prompt_json(agent_id, candidate, now);
    let msg_count = sent_message_count(candidate.messages.len());
    let (feature, system_prompt, schema, (model, reasoning, price)) = match agent_id {
        AgentId::StaleReads => (
            Feature::AgentStaleReads,
            STALE_READS_SYSTEM_PROMPT,
            stale_reads_schema(),
            ai.fast_or_main_model(),
        ),
        AgentId::ResolvedAndExpired => (
            Feature::AgentResolvedSweeper,
            RESOLVED_SWEEPER_SYSTEM_PROMPT,
            resolved_sweeper_schema(),
            ai.main_model(),
        ),
        AgentId::AgingReplies => (
            Feature::AgentAgingReplies,
            AGING_REPLIES_SYSTEM_PROMPT,
            aging_replies_schema(),
            ai.fast_or_main_model(),
        ),
        AgentId::UnansweredSent => (
            Feature::AgentUnansweredSent,
            UNANSWERED_SENT_SYSTEM_PROMPT,
            unanswered_sent_schema(),
            ai.fast_or_main_model(),
        ),
        AgentId::SenderHygiene | AgentId::StaleReadsDigest => return Ok(None),
    };

    let mut purpose = RequestPurpose::about(feature.id(), &candidate.subject, Some(msg_count));
    purpose.control = Some(RequestControl {
        request_id: uuid::Uuid::new_v4().to_string(),
        price,
        custom_endpoint_id: ai.custom_endpoint_id.clone(),
    });
    purpose.scope.account_ids = vec![candidate.account_id.clone()];
    purpose.scope.record_id = Some(candidate.thread_id.clone());
    purpose.scope.revision = Some(candidate.last_message_at.clone());

    let reply = with_purpose(
        purpose,
        call_provider_reply(
            AiCall {
                feature,
                provider: ai.provider,
                model,
                endpoint: ai.endpoint.as_deref(),
                system_prompt,
                prompt: &prompt,
                max_tokens: STRUCTURED_OUTPUT_TOKENS,
                temperature: 0.2,
                schema: Some(&schema),
                api_key,
            },
            reasoning,
        ),
    )
    .await?;

    let validated = match agent_id {
        AgentId::StaleReads => validate_stale_reads_response(candidate, &reply.content),
        AgentId::ResolvedAndExpired => validate_resolved_response(candidate, &reply.content, now),
        AgentId::AgingReplies => validate_aging_reply_response(candidate, &reply.content),
        AgentId::UnansweredSent => validate_unanswered_sent_response(candidate, &reply.content),
        AgentId::SenderHygiene | AgentId::StaleReadsDigest => None,
    };
    Ok(validated)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agents::candidates::{CandidateMessage, RelatedEventContext, RelatedThreadContext};
    use crate::ai::{AiProvider, Reasoning};
    use axum::{routing::post, Json, Router};
    use serde_json::json;

    fn sample_candidate() -> CandidateThread {
        CandidateThread {
            thread_id: "t1".into(),
            account_id: "me@example.com".into(),
            subject: "Q4 Roadmap Webinar".into(),
            last_message_at: "2026-11-05T10:00:00Z".into(),
            age_days: 10,
            has_unsubscribe: true,
            user_addresses: ["me@example.com".into()].into(),
            messages: vec![CandidateMessage {
                id: "m1".into(),
                sender: "Sam <sam@partner.example>".into(),
                recipients: vec!["me@example.com".into()],
                sent_at: "2026-11-05T10:00:00Z".into(),
                body_text: "Join us on Nov 10 for the Q4 Roadmap Webinar. Can you confirm if your team wants a seat?".into(),
                is_own: false,
                has_unsubscribe: true,
            }],
            related_threads: vec![RelatedThreadContext {
                thread_id: "t2".into(),
                subject: "Re: Q4 Roadmap Follow-up".into(),
                last_message_at: "2026-11-12T10:00:00Z".into(),
                messages: vec![CandidateMessage {
                    id: "m2".into(),
                    sender: "me@example.com".into(),
                    recipients: vec!["sam@partner.example".into()],
                    sent_at: "2026-11-12T10:00:00Z".into(),
                    body_text: "I confirmed our team's webinar registration with Sam.".into(),
                    is_own: true,
                    has_unsubscribe: false,
                }],
            }],
            related_events: vec![RelatedEventContext {
                event_id: "ev1".into(),
                title: "Partner Sync".into(),
                description: "Outcome: Sam confirmed the team's roadmap webinar registration.".into(),
                start: "2026-11-11T14:00:00Z".into(),
                end: "2026-11-11T15:00:00Z".into(),
            }],
            consecutive_own_count: 0,
            external_recipients: vec![],
            offered_holds: vec![],
        }
    }

    fn time(value: &str) -> DateTime<FixedOffset> {
        DateTime::parse_from_rfc3339(value).unwrap()
    }

    fn resolved(
        now: DateTime<FixedOffset>,
        candidate: &CandidateThread,
        verdict: &serde_json::Value,
    ) -> Option<AnalyzedProposal> {
        validate_resolved_response(candidate, &verdict.to_string(), now)
    }

    fn digest_candidate(id: &str, subject: &str, body: &str) -> CandidateThread {
        CandidateThread {
            thread_id: id.into(),
            account_id: "me@example.com".into(),
            subject: subject.into(),
            last_message_at: "2026-11-15T10:00:00Z".into(),
            age_days: 10,
            has_unsubscribe: true,
            user_addresses: ["me@example.com".into()].into(),
            messages: vec![CandidateMessage {
                id: format!("msg-{id}"),
                sender: "news@example.com".into(),
                recipients: vec!["me@example.com".into()],
                sent_at: "2026-11-15T10:00:00Z".into(),
                body_text: body.into(),
                is_own: false,
                has_unsubscribe: true,
            }],
            related_threads: vec![],
            related_events: vec![],
            consecutive_own_count: 0,
            external_recipients: vec![],
            offered_holds: vec![],
        }
    }

    #[test]
    fn digest_validation_ignores_unknown_duplicate_and_invalid_items() {
        let long = "x".repeat(DIGEST_GIST_MAX_CHARS + 1);
        let exact = "y".repeat(DIGEST_GIST_MAX_CHARS);
        let ca = digest_candidate("a", "Annual notes", "Submit feedback by Dec 16.");
        let cb = digest_candidate("b", "Long note", "Detailed guide body.");
        let cc = digest_candidate("c", "Issue 3", "Checklist inside.");
        let cd = digest_candidate("d", "Issue 4", "Notes inside.");
        let ce = digest_candidate("e", "Issue 5", "Blank gist.");
        let cf = digest_candidate("f", "Issue 6", "Omitted item.");
        let cg = digest_candidate("g", "Issue 7", "Cross-bleed test body.");
        let ch = digest_candidate("h", "Issue 8", "No dates mentioned here.");
        let ci = digest_candidate("i", "Issue 9", "Hallucinated excerpt test.");
        let candidates = [&ca, &cb, &cc, &cd, &ce, &cf, &cg, &ch, &ci];
        let raw = json!({"items": [
            {"candidateId": "a", "gist": "  First   gist. ", "suggestSaveToNote": true, "deadline": " Dec 16 ", "excerpt": "Submit feedback by Dec 16."},
            {"candidateId": "a", "gist": "Second gist for the same thread.", "suggestSaveToNote": false, "deadline": null, "excerpt": "Submit feedback by Dec 16."},
            {"candidateId": "invented", "gist": "Not a candidate.", "suggestSaveToNote": false, "deadline": null, "excerpt": "Submit feedback"},
            {"candidateId": "b", "gist": long, "suggestSaveToNote": false, "deadline": null, "excerpt": "Detailed guide body."},
            {"candidateId": "c", "gist": exact, "suggestSaveToNote": false, "deadline": "", "excerpt": "Checklist inside."},
            {"candidateId": "d", "gist": "Missing the flag.", "deadline": null, "excerpt": "Notes inside."},
            {"candidateId": "e", "gist": "   ", "suggestSaveToNote": false, "deadline": null, "excerpt": "Blank gist."},
            {"candidateId": "g", "gist": "Cross-wired excerpt from thread a.", "suggestSaveToNote": false, "deadline": null, "excerpt": "Submit feedback by Dec 16."},
            {"candidateId": "h", "gist": "Invented deadline.", "suggestSaveToNote": false, "deadline": "Jan 5", "excerpt": "No dates mentioned here."},
            {"candidateId": "i", "gist": "Invented excerpt.", "suggestSaveToNote": false, "deadline": null, "excerpt": "Not present anywhere"}
        ]})
        .to_string();
        let result = validate_digest_response(&candidates, &raw);
        assert_eq!(result.len(), 2);
        let a = &result["a"];
        assert_eq!(a.gist, "First gist.");
        assert!(a.suggest_save_to_note);
        assert_eq!(a.deadline.as_deref(), Some("Dec 16"));
        assert_eq!(a.excerpt, "Submit feedback by Dec 16.");
        // Exactly at the limit is kept; an empty deadline becomes none.
        assert_eq!(result["c"].gist.chars().count(), DIGEST_GIST_MAX_CHARS);
        assert_eq!(result["c"].deadline, None);
        assert_eq!(result["c"].excerpt, "Checklist inside.");
        // Over the limit, invalid, omitted, cross-wired, or ungrounded items are absent (deterministic fallback).
        for id in ["b", "d", "e", "f", "g", "h", "i", "invented"] {
            assert!(!result.contains_key(id), "{id}");
        }
    }

    #[test]
    fn digest_validation_rejects_malformed_output() {
        let ca = digest_candidate("a", "Annual notes", "Body.");
        let candidates = [&ca];
        assert!(validate_digest_response(&candidates, "not json").is_empty());
        assert!(validate_digest_response(&candidates, "{\"items\": \"nope\"}").is_empty());
        assert!(validate_digest_response(&candidates, "{}").is_empty());
    }

    #[tokio::test]
    async fn digest_chunk_makes_one_request_and_validates_each_item() {
        let app = Router::new().route(
            "/chat/completions",
            post(|| async {
                Json(json!({
                    "choices": [{
                        "message": {
                            "content": serde_json::to_string(&json!({"items": [
                                {"candidateId": "t1", "gist": "A roadmap webinar invite.", "suggestSaveToNote": false, "deadline": "Nov 10", "excerpt": "Join us on Nov 10"}
                            ]})).unwrap()
                        },
                        "finish_reason": "stop"
                    }]
                }))
            }),
        );
        let (endpoint, _) = crate::test_util::serve(app).await;
        let ai = AiRunConfig {
            provider: AiProvider::Custom,
            model: "test-model".into(),
            fast_model: None,
            model_price: None,
            fast_model_price: None,
            endpoint: Some(endpoint),
            custom_endpoint_id: None,
            reasoning: Reasoning::Default,
        };
        let candidate = sample_candidate();
        let result = analyze_digest_chunk(&[&candidate], &ai, "test-key", "2026-11-25")
            .await
            .unwrap();
        assert_eq!(result["t1"].gist, "A roadmap webinar invite.");
        assert_eq!(result["t1"].deadline.as_deref(), Some("Nov 10"));
        assert_eq!(result["t1"].excerpt, "Join us on Nov 10");
    }

    #[test]
    fn digest_prompt_bounds_body_text_per_item() {
        let mut candidate = sample_candidate();
        candidate.messages[0].body_text = "z".repeat(DIGEST_ITEM_BODY_CHARS + 500);
        let prompt: serde_json::Value =
            serde_json::from_str(&build_digest_prompt_json(&[&candidate], "2026-11-25")).unwrap();
        let body = prompt["items"][0]["bodyText"].as_str().unwrap();
        assert_eq!(body.chars().count(), DIGEST_ITEM_BODY_CHARS);
        assert_eq!(prompt["items"][0]["candidateId"], "t1");
    }

    fn unanswered_sent_candidate(
        age_days: i64,
        consecutive_own_count: usize,
        offered_holds: Vec<crate::agents::candidates::OfferedHoldContext>,
    ) -> CandidateThread {
        CandidateThread {
            thread_id: "sent-1".into(),
            account_id: "me@example.com".into(),
            subject: "Coffee next week?".into(),
            last_message_at: "2026-11-20T10:00:00Z".into(),
            age_days,
            has_unsubscribe: false,
            user_addresses: ["me@example.com".into()].into(),
            messages: vec![
                CandidateMessage {
                    id: "m-in".into(),
                    sender: "Stan <stan@partner.example>".into(),
                    recipients: vec!["me@example.com".into()],
                    sent_at: "2026-11-19T09:00:00Z".into(),
                    body_text: "Would love to catch up soon!".into(),
                    is_own: false,
                    has_unsubscribe: false,
                },
                CandidateMessage {
                    id: "m-own".into(),
                    sender: "me@example.com".into(),
                    recipients: vec!["Stan <stan@partner.example>".into()],
                    sent_at: "2026-11-20T10:00:00Z".into(),
                    body_text: "Does Tuesday at 10am or Wednesday at 2pm work for you?".into(),
                    is_own: true,
                    has_unsubscribe: false,
                },
            ],
            related_threads: vec![],
            related_events: vec![],
            consecutive_own_count,
            external_recipients: vec!["Stan <stan@partner.example>".into()],
            offered_holds,
        }
    }

    #[test]
    fn unanswered_sent_validation_grounds_own_message_and_gates_gentle_out() {
        let valid_json = json!({
            "needsFollowUp": true,
            "confidence": 0.9,
            "headline": "Follow up with Stan on meeting times",
            "reason": "You offered two meeting times and haven't heard back.",
            "replyDraft": "Hi Stan, just bumping this — do either of those times still work?",
            "gentleOutDraft": "No rush if this week got busy — let me know if next week is better.",
            "sourceMessageId": "m-own",
            "excerpt": "Tuesday at 10am or Wednesday at 2pm"
        })
        .to_string();

        // Day 3, first follow-up: gentleOutDraft is stripped.
        let young = unanswered_sent_candidate(3, 1, vec![]);
        let proposal = validate_unanswered_sent_response(&young, &valid_json).unwrap();
        assert_eq!(proposal.kind, ProposalKind::DraftFollowUp);
        assert_eq!(proposal.payload.message_id.as_deref(), Some("m-own"));
        assert_eq!(proposal.payload.consecutive_own_count, Some(1));
        assert_eq!(proposal.payload.gentle_out_draft, None);
        assert_eq!(proposal.payload.offered_hold_status, None);
        assert_eq!(
            proposal.payload.recipients.as_deref(),
            Some(&["Stan <stan@partner.example>".to_string()][..])
        );

        // Day 5 or consecutiveOwnCount >= 2 keeps gentleOutDraft and formats hold status.
        let aged = unanswered_sent_candidate(
            5,
            2,
            vec![
                crate::agents::candidates::OfferedHoldContext {
                    start: "2026-11-24T10:00:00Z".into(),
                    end: "2026-11-24T10:30:00Z".into(),
                    expires_at: "2026-11-27T10:00:00Z".into(),
                    passed: true,
                    conflict_title: None,
                },
                crate::agents::candidates::OfferedHoldContext {
                    start: "2026-11-25T14:00:00Z".into(),
                    end: "2026-11-25T14:30:00Z".into(),
                    expires_at: "2026-11-27T10:00:00Z".into(),
                    passed: false,
                    conflict_title: Some("Design Sync".into()),
                },
            ],
        );
        let proposal = validate_unanswered_sent_response(&aged, &valid_json).unwrap();
        assert!(proposal.payload.gentle_out_draft.is_some());
        assert_eq!(proposal.payload.consecutive_own_count, Some(2));
        assert_eq!(
            proposal.payload.offered_hold_status.as_deref(),
            Some("1 offered time is now booked: Design Sync · 1 offered time has passed")
        );

        // Rejects non-own citation, hallucinated excerpt, low confidence, and needsFollowUp=false.
        let non_own = json!({
            "needsFollowUp": true,
            "confidence": 0.9,
            "headline": "H",
            "reason": "R",
            "replyDraft": "D",
            "gentleOutDraft": null,
            "sourceMessageId": "m-in",
            "excerpt": "Would love to catch up"
        })
        .to_string();
        assert!(validate_unanswered_sent_response(&young, &non_own).is_none());

        let hallucinated = json!({
            "needsFollowUp": true,
            "confidence": 0.9,
            "headline": "H",
            "reason": "R",
            "replyDraft": "D",
            "gentleOutDraft": null,
            "sourceMessageId": "m-own",
            "excerpt": "Friday at 4pm"
        })
        .to_string();
        assert!(validate_unanswered_sent_response(&young, &hallucinated).is_none());

        let low_conf = json!({
            "needsFollowUp": true,
            "confidence": 0.5,
            "headline": "H",
            "reason": "R",
            "replyDraft": "D",
            "gentleOutDraft": null,
            "sourceMessageId": "m-own",
            "excerpt": "Tuesday at 10am"
        })
        .to_string();
        assert!(validate_unanswered_sent_response(&young, &low_conf).is_none());

        let not_needed = json!({
            "needsFollowUp": false,
            "confidence": 0.95,
            "headline": "H",
            "reason": "R",
            "replyDraft": "D",
            "gentleOutDraft": null,
            "sourceMessageId": "m-own",
            "excerpt": "Tuesday at 10am"
        })
        .to_string();
        assert!(validate_unanswered_sent_response(&young, &not_needed).is_none());
    }

    #[test]
    fn schemas_are_strict() {
        fn assert_strict(schema: &serde_json::Value) {
            if let Some(properties) = schema.get("properties").and_then(|v| v.as_object()) {
                assert_eq!(schema["additionalProperties"], false, "{schema}");
                let mut required = schema["required"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|v| v.as_str().unwrap())
                    .collect::<Vec<_>>();
                let mut keys = properties.keys().map(String::as_str).collect::<Vec<_>>();
                required.sort_unstable();
                keys.sort_unstable();
                assert_eq!(required, keys, "{schema}");
                properties.values().for_each(assert_strict);
            }
            if let Some(items) = schema.get("items") {
                assert_strict(items);
            }
        }
        assert_strict(&stale_reads_schema().schema);
        assert_strict(&resolved_sweeper_schema().schema);
        assert_strict(&aging_replies_schema().schema);
        assert_strict(&digest_schema().schema);
    }

    #[test]
    fn validation_rejects_hallucinated_ids_and_future_expiry_dates() {
        let candidate = sample_candidate();
        // Future expiry date rejected
        let future = json!({
            "verdict": "expired",
            "confidence": 0.95,
            "headline": "Webinar passed",
            "reason": "Expired.",
            "resolvedByKind": null,
            "resolvedById": null,
            "expiredDate": "2026-11-30",
            "sourceMessageId": "m1",
            "excerpt": "Join us on Nov 10"
        })
        .to_string();
        assert!(
            validate_resolved_response(&candidate, &future, time("2026-11-25T10:00:00Z")).is_none()
        );

        // Past expiry date accepted
        let past = json!({
            "verdict": "expired",
            "confidence": 0.95,
            "headline": "Webinar on Nov 10 already happened",
            "reason": "The Nov 10 webinar date has passed.",
            "resolvedByKind": null,
            "resolvedById": null,
            "expiredDate": "2026-11-10",
            "sourceMessageId": "m1",
            "excerpt": "Join us on Nov 10"
        })
        .to_string();
        let accepted =
            validate_resolved_response(&candidate, &past, time("2026-11-25T10:00:00Z")).unwrap();
        assert_eq!(accepted.kind, ProposalKind::ArchiveAsExpired);

        // Hallucinated resolving thread ID rejected
        let bogus_thread = json!({
            "verdict": "resolved",
            "confidence": 0.95,
            "headline": "Handled",
            "reason": "Done.",
            "resolvedByKind": "thread",
            "resolvedById": "invented-thread-id",
            "resolvedByMessageId": "m2",
            "resolvedByExcerpt": "I confirmed our team's webinar registration",
            "expiredDate": null,
            "sourceMessageId": "m1",
            "excerpt": "Join us on Nov 10"
        })
        .to_string();
        assert!(validate_resolved_response(
            &candidate,
            &bogus_thread,
            time("2026-11-25T10:00:00Z")
        )
        .is_none());

        // Hallucinated excerpt rejected on aging reply
        let bad_excerpt = json!({
            "needsReply": true,
            "confidence": 0.9,
            "headline": "Confirm seat",
            "reason": "Sam asked if your team wants a seat.",
            "replyDraft": "Hi Sam, thanks!",
            "gentleOutDraft": null,
            "sourceMessageId": "m1",
            "excerpt": "Not in the email at all"
        })
        .to_string();
        assert!(validate_aging_reply_response(&candidate, &bad_excerpt).is_none());
    }

    #[test]
    fn resolution_requires_the_exact_later_related_message_or_event_description() {
        let mut candidate = sample_candidate();
        let now = time("2026-11-25T10:00:00Z");
        let mut output = json!({
            "verdict": "resolved", "confidence": 0.95,
            "headline": "Registration confirmed", "reason": "The seat was confirmed.",
            "resolvedByKind": "thread", "resolvedById": "t2",
            "resolvedByMessageId": "m2",
            "resolvedByExcerpt": "I confirmed our team's webinar registration",
            "expiredDate": null, "expiredAt": null,
            "sourceMessageId": "m1", "excerpt": "Can you confirm if your team wants a seat?"
        });
        let result = resolved(now, &candidate, &output).unwrap();
        assert_eq!(result.evidence[0].id, "t2");
        assert_eq!(
            result.evidence[0].excerpt.as_deref(),
            output["resolvedByExcerpt"].as_str()
        );
        assert_eq!(result.evidence[1].id, "m1");

        output["resolvedByMessageId"] = json!("m1");
        assert!(resolved(now, &candidate, &output).is_none());
        output["resolvedByMessageId"] = json!("m2");
        output["resolvedByExcerpt"] = json!("I booked the whole venue");
        assert!(resolved(now, &candidate, &output).is_none());
        output["resolvedByExcerpt"] = json!("I confirmed our team's webinar registration");
        // Same instant as the original, despite the later local wall clock.
        candidate.related_threads[0].messages[0].sent_at = "2026-11-05T11:00:00+01:00".into();
        assert!(resolved(now, &candidate, &output).is_none());

        output["resolvedByKind"] = json!("event");
        output["resolvedById"] = json!("ev1");
        output["resolvedByMessageId"] = json!(null);
        output["resolvedByExcerpt"] = json!("Partner Sync");
        assert!(resolved(now, &candidate, &output).is_none());
        output["resolvedByExcerpt"] =
            json!("Sam confirmed the team's roadmap webinar registration");
        assert_eq!(
            resolved(now, &candidate, &output).unwrap().evidence[0].id,
            "ev1"
        );
        candidate.messages[0].recipients = vec!["Other <other@example.test>".into()];
        assert!(resolved(now, &candidate, &output).is_none());
        candidate.messages[0].recipients = vec!["Me <ME@example.com>".into()];
        candidate.related_events[0].end = "2026-11-25T10:01:00Z".into();
        assert!(resolved(now, &candidate, &output).is_none());
    }

    #[test]
    fn expiry_compares_local_dates_and_offset_aware_instants() {
        let mut candidate = sample_candidate();
        let mut output = json!({
            "verdict": "expired", "confidence": 0.95,
            "headline": "Registration closed", "reason": "The cutoff passed.",
            "expiredDate": "2026-11-05", "expiredAt": null,
            "sourceMessageId": "m1", "excerpt": "Register by Nov 5"
        });
        candidate.messages[0].body_text = "Register by Nov 5".into();
        assert!(resolved(time("2026-11-05T23:59:59-08:00"), &candidate, &output).is_none());
        assert!(resolved(time("2026-11-06T00:00:00-08:00"), &candidate, &output).is_some());

        candidate.messages[0].body_text = "Register by 2026-11-05T09:30:00-05:00".into();
        output["excerpt"] = json!("Register by 2026-11-05T09:30:00-05:00");
        output["expiredDate"] = json!(null);
        output["expiredAt"] = json!("2026-11-05T09:30:00-05:00");
        assert!(resolved(time("2026-11-05T14:30:00Z"), &candidate, &output).is_none());
        assert!(resolved(time("2026-11-05T14:30:01Z"), &candidate, &output).is_some());
        output["expiredAt"] = json!("2026-11-05T09:30:00");
        assert!(resolved(time("2026-11-06T00:00:00Z"), &candidate, &output).is_none());

        // Both clocks read 01:30 in the fall overlap, but the offsets differ.
        candidate.messages[0].body_text = "Register by 2026-11-01T01:30:00-05:00".into();
        output["excerpt"] = json!("Register by 2026-11-01T01:30:00-05:00");
        output["expiredAt"] = json!("2026-11-01T01:30:00-05:00");
        assert!(resolved(time("2026-11-01T01:30:00-04:00"), &candidate, &output).is_none());
        output["expiryTimeZone"] = json!("America/New_York");
        assert!(resolved(time("2026-11-01T01:31:00-05:00"), &candidate, &output).is_some());

        // This wall clock falls in the spring DST gap. An arbitrary offset
        // cannot make it valid in New York.
        candidate.messages[0].body_text =
            "Register by 2026-03-08 at 2:30 AM America/New_York".into();
        output["excerpt"] = json!(candidate.messages[0].body_text);
        output["expiredAt"] = json!("2026-03-08T02:30:00-05:00");
        assert!(resolved(time("2026-03-09T00:00:00Z"), &candidate, &output).is_none());
    }

    #[test]
    fn aging_reply_targets_only_direct_unanswered_requests_and_has_a_clock() {
        let mut candidate = sample_candidate();
        let output = json!({
            "needsReply": true, "confidence": 0.9, "headline": "Confirm seat",
            "reason": "Sam asked if your team wants a seat.",
            "replyDraft": "Hi Sam, is registration still open?",
            "gentleOutDraft": "Hi Sam, do you still need a reply?",
            "sourceMessageId": "m1", "excerpt": "Can you confirm if your team wants a seat?"
        })
        .to_string();
        candidate.user_addresses.insert("alias@example.com".into());
        candidate.messages[0].recipients = vec!["Reader <ALIAS@example.com>".into()];
        assert!(validate_aging_reply_response(&candidate, &output).is_some());
        let payload: serde_json::Value = serde_json::from_str(&build_prompt_json(
            AgentId::AgingReplies,
            &candidate,
            time("2026-11-25T07:00:00-05:00"),
        ))
        .unwrap();
        assert_eq!(payload["currentTime"], "2026-11-25T07:00:00-05:00");
        assert_eq!(
            payload["userAddresses"],
            json!(["alias@example.com", "me@example.com"])
        );
        assert_eq!(
            payload["messages"][0]["to"][0],
            "Reader <ALIAS@example.com>"
        );
        assert!(AGING_REPLIES_SYSTEM_PROMPT.contains("do not invent commitments"));
        assert!(AGING_REPLIES_SYSTEM_PROMPT.contains("Apply this to both draft variants"));

        candidate.messages[0].recipients = vec!["other@example.test".into()];
        assert!(validate_aging_reply_response(&candidate, &output).is_none());
        candidate.messages[0].recipients = vec!["alias@example.com".into()];
        candidate
            .messages
            .push(candidate.related_threads[0].messages[0].clone());
        assert!(validate_aging_reply_response(&candidate, &output).is_none());
    }

    #[tokio::test]
    async fn analyze_candidate_calls_provider_and_validates_output() {
        let app = Router::new().route(
            "/chat/completions",
            post(|| async {
                Json(json!({
                    "choices": [{
                        "message": {
                            "content": serde_json::to_string(&json!({
                                "worthSummarizing": true,
                                "headline": "Q4 Roadmap Webinar overview",
                                "reason": "Informational webinar announcement from 10 days ago.",
                                "takeaways": [
                                    "Covers Q4 roadmap plans on Nov 10.",
                                    "Asks if your team wants a seat."
                                ],
                                "deadline": "Nov 10",
                                "noteTitle": "Q4 Roadmap Webinar",
                                "suggestSaveToNote": false,
                                "sourceMessageId": "m1",
                                "excerpt": "Q4 Roadmap Webinar"
                            })).unwrap()
                        },
                        "finish_reason": "stop"
                    }]
                }))
            }),
        );
        let (endpoint, _) = crate::test_util::serve(app).await;

        let ai = AiRunConfig {
            provider: AiProvider::Custom,
            model: "test-model".into(),
            fast_model: None,
            model_price: None,
            fast_model_price: None,
            endpoint: Some(endpoint),
            custom_endpoint_id: None,
            reasoning: Reasoning::Default,
        };
        let result = analyze_candidate(
            AgentId::StaleReads,
            &sample_candidate(),
            &ai,
            "test-key",
            time("2026-11-25T10:00:00Z"),
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(result.kind, ProposalKind::ArchiveWithSummary);
        assert_eq!(result.headline, "Q4 Roadmap Webinar overview");
        assert_eq!(
            result.payload.takeaways.as_deref(),
            Some(
                [
                    "Covers Q4 roadmap plans on Nov 10.".to_string(),
                    "Asks if your team wants a seat.".to_string(),
                ]
                .as_slice()
            )
        );
        assert_eq!(result.payload.deadline.as_deref(), Some("Nov 10"));
    }

    #[test]
    fn stale_reads_validation_normalizes_takeaways_and_deadline() {
        let candidate = sample_candidate();
        let empty = json!({
            "worthSummarizing": true,
            "headline": "Headline",
            "reason": "Reason.",
            "takeaways": ["  ", "• "],
            "deadline": null,
            "noteTitle": null,
            "suggestSaveToNote": false,
            "sourceMessageId": "m1",
            "excerpt": "Q4 Roadmap Webinar"
        })
        .to_string();
        assert!(validate_stale_reads_response(&candidate, &empty).is_none());

        let normalized = json!({
            "worthSummarizing": true,
            "headline": "Headline",
            "reason": "Reason.",
            "takeaways": ["- First bullet", "• Second bullet", "* Third bullet", "Fourth bullet", "Fifth dropped"],
            "deadline": "   ",
            "noteTitle": null,
            "suggestSaveToNote": true,
            "sourceMessageId": "m1",
            "excerpt": "Q4 Roadmap Webinar"
        })
        .to_string();
        let parsed = validate_stale_reads_response(&candidate, &normalized).unwrap();
        assert_eq!(
            parsed.payload.takeaways.as_deref(),
            Some(
                [
                    "First bullet".to_string(),
                    "Second bullet".to_string(),
                    "Third bullet".to_string(),
                    "Fourth bullet".to_string(),
                ]
                .as_slice()
            )
        );
        assert_eq!(parsed.payload.deadline, None);

        let invented_deadline = json!({
            "worthSummarizing": true,
            "headline": "Headline",
            "reason": "Reason.",
            "takeaways": ["Covers Q4 roadmap plans."],
            "deadline": "Dec 31",
            "noteTitle": null,
            "suggestSaveToNote": false,
            "sourceMessageId": "m1",
            "excerpt": "Q4 Roadmap Webinar"
        })
        .to_string();
        let parsed = validate_stale_reads_response(&candidate, &invented_deadline).unwrap();
        assert_eq!(parsed.payload.deadline, None);
    }

    fn recorded_price_for_thread(thread_id: &str) -> Option<crate::ai::requests::ModelPrice> {
        crate::ai::requests::RUNTIME
            .snapshot()
            .unwrap()
            .records
            .into_iter()
            .find(|record| record.context.scope.record_id.as_deref() == Some(thread_id))
            .and_then(|record| record.price)
    }

    #[tokio::test]
    async fn analyze_candidate_forwards_fast_model_price_for_stale_reads() {
        let app = Router::new().route(
            "/chat/completions",
            post(|| async {
                Json(json!({
                    "choices": [{
                        "message": {
                            "content": serde_json::to_string(&json!({
                                "worthSummarizing": false,
                                "headline": "",
                                "reason": "",
                                "takeaways": [],
                                "deadline": null,
                                "noteTitle": null,
                                "suggestSaveToNote": false,
                                "sourceMessageId": "m1",
                                "excerpt": ""
                            })).unwrap()
                        },
                        "finish_reason": "stop"
                    }]
                }))
            }),
        );
        let (endpoint, _) = crate::test_util::serve(app).await;
        let fast_price = crate::ai::requests::ModelPrice {
            input_per_million: 0.4,
            output_per_million: 1.6,
            cache_read_per_million: None,
            cache_write_per_million: None,
        };
        let ai = AiRunConfig {
            provider: AiProvider::Custom,
            model: "main-model".into(),
            fast_model: Some("fast-model".into()),
            model_price: Some(crate::ai::requests::ModelPrice {
                input_per_million: 3.0,
                output_per_million: 15.0,
                cache_read_per_million: None,
                cache_write_per_million: None,
            }),
            fast_model_price: Some(fast_price.clone()),
            endpoint: Some(endpoint),
            custom_endpoint_id: None,
            reasoning: Reasoning::Off,
        };
        let mut candidate = sample_candidate();
        candidate.thread_id = uuid::Uuid::new_v4().to_string();

        let _ = analyze_candidate(
            AgentId::StaleReads,
            &candidate,
            &ai,
            "test-key",
            time("2026-11-25T10:00:00Z"),
        )
        .await
        .unwrap();

        assert_eq!(
            recorded_price_for_thread(&candidate.thread_id),
            Some(fast_price)
        );
    }

    #[tokio::test]
    async fn analyze_candidate_forwards_main_model_price_for_resolved_and_expired() {
        let app = Router::new().route(
            "/chat/completions",
            post(|| async {
                Json(json!({
                    "choices": [{
                        "message": {
                            "content": serde_json::to_string(&json!({
                                "verdict": "keep",
                                "confidence": 0.9,
                                "headline": "Keep",
                                "reason": "Still relevant.",
                                "resolvedByKind": null,
                                "resolvedById": null,
                                "resolvedByMessageId": null,
                                "resolvedByExcerpt": null,
                                "expiredDate": null,
                                "expiredAt": null,
                                "expiryTimeZone": null,
                                "sourceMessageId": "m1",
                                "excerpt": "Q4 Roadmap Webinar"
                            })).unwrap()
                        },
                        "finish_reason": "stop"
                    }]
                }))
            }),
        );
        let (endpoint, _) = crate::test_util::serve(app).await;
        let main_price = crate::ai::requests::ModelPrice {
            input_per_million: 3.0,
            output_per_million: 15.0,
            cache_read_per_million: None,
            cache_write_per_million: None,
        };
        let ai = AiRunConfig {
            provider: AiProvider::Custom,
            model: "main-model".into(),
            fast_model: Some("fast-model".into()),
            model_price: Some(main_price.clone()),
            fast_model_price: Some(crate::ai::requests::ModelPrice {
                input_per_million: 0.4,
                output_per_million: 1.6,
                cache_read_per_million: None,
                cache_write_per_million: None,
            }),
            endpoint: Some(endpoint),
            custom_endpoint_id: None,
            reasoning: Reasoning::Off,
        };
        let mut candidate = sample_candidate();
        candidate.thread_id = uuid::Uuid::new_v4().to_string();

        let _ = analyze_candidate(
            AgentId::ResolvedAndExpired,
            &candidate,
            &ai,
            "test-key",
            time("2026-11-25T10:00:00Z"),
        )
        .await
        .unwrap();

        assert_eq!(
            recorded_price_for_thread(&candidate.thread_id),
            Some(main_price)
        );
    }

    #[tokio::test]
    async fn digest_chunk_forwards_selected_model_price() {
        let app = Router::new().route(
            "/chat/completions",
            post(|| async {
                Json(json!({
                    "choices": [{
                        "message": {
                            "content": serde_json::to_string(&json!({"items": []})).unwrap()
                        },
                        "finish_reason": "stop"
                    }]
                }))
            }),
        );
        let (endpoint, _) = crate::test_util::serve(app).await;
        let fast_price = crate::ai::requests::ModelPrice {
            input_per_million: 0.25,
            output_per_million: 1.25,
            cache_read_per_million: None,
            cache_write_per_million: None,
        };
        let ai = AiRunConfig {
            provider: AiProvider::Custom,
            model: "main-model".into(),
            fast_model: Some("fast-model".into()),
            model_price: Some(crate::ai::requests::ModelPrice {
                input_per_million: 3.0,
                output_per_million: 15.0,
                cache_read_per_million: None,
                cache_write_per_million: None,
            }),
            fast_model_price: Some(fast_price.clone()),
            endpoint: Some(endpoint),
            custom_endpoint_id: None,
            reasoning: Reasoning::Off,
        };
        let mut candidate = sample_candidate();
        candidate.thread_id = uuid::Uuid::new_v4().to_string();

        let _ = analyze_digest_chunk(&[&candidate], &ai, "test-key", "2026-11-25")
            .await
            .unwrap();

        assert_eq!(
            recorded_price_for_thread(&candidate.thread_id),
            Some(fast_price)
        );
    }

    #[tokio::test]
    async fn analyze_candidate_rejects_invalid_model_price_without_calling_provider() {
        let called = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let called_flag = std::sync::Arc::clone(&called);
        let app = Router::new().route(
            "/chat/completions",
            post(move || {
                let called_flag = std::sync::Arc::clone(&called_flag);
                async move {
                    called_flag.store(true, std::sync::atomic::Ordering::SeqCst);
                    Json(json!({}))
                }
            }),
        );
        let (endpoint, _) = crate::test_util::serve(app).await;
        let ai = AiRunConfig {
            provider: AiProvider::Custom,
            model: "test-model".into(),
            fast_model: None,
            model_price: Some(crate::ai::requests::ModelPrice {
                input_per_million: -1.0,
                output_per_million: 2.0,
                cache_read_per_million: None,
                cache_write_per_million: None,
            }),
            fast_model_price: None,
            endpoint: Some(endpoint),
            custom_endpoint_id: None,
            reasoning: Reasoning::Default,
        };

        let err = analyze_candidate(
            AgentId::StaleReads,
            &sample_candidate(),
            &ai,
            "test-key",
            time("2026-11-25T10:00:00Z"),
        )
        .await
        .unwrap_err();
        assert_eq!(err, "Invalid AI model prices");
        assert!(!called.load(std::sync::atomic::Ordering::SeqCst));
    }
}
