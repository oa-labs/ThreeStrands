//! Stage 3: sending (`docs/mcp-server-design.md`, "Send approval" and the
//! Stage 3 table). `send_draft` never queues mail by itself: it validates
//! the draft and opens the approval sheet, and the send itself is carried
//! out when the decision arrives — by `mcp_resolve_approval` in
//! `commands::mcp` for a late decision, and by the waiting tool call
//! otherwise. Both paths go through the existing Correspondence
//! `queue`/`schedule` methods, so the 10-second undo window,
//! archive-on-send, and reconciliation behave as for a user send. No
//! outbox row exists until **Send** is pressed.

use super::{
    check_id, fail, input_schema, map_db_error, ok, organize_access_ok, output_schema, parse,
    send_access_ok, ToolReturn,
};
use crate::correspondence::{Correspondence, Draft, OutboxItem};
use crate::db::mcp::McpActivityOutcome;
use crate::db::mcp_proposals::{McpProposalKind, McpProposalState, NewMcpProposal};
use crate::db::DatabaseError;
use crate::mcp::approval::{ApprovalKind, ApprovalRequest, SendCompletion};
use crate::mcp::host::{SessionAuth, ToolContext};
use crate::mcp::policy;
use crate::mcp::schema::{
    CancelSendIn, CancelSendOut, GetSendStatusIn, GetSendStatusOut, ScheduleSelection, SendDraftIn,
    SendDraftOut, ToolStatus,
};
use crate::AppError;
use rmcp::model::{JsonObject, Tool, ToolAnnotations};
use serde::{Deserialize, Serialize};

// ---- definitions -----------------------------------------------------------

crate::mcp_handler!(handle_send_draft, send_draft);
crate::mcp_handler!(handle_get_send_status, get_send_status);
crate::mcp_handler!(handle_cancel_send, cancel_send);

pub(super) const TOOLS: &[super::ToolSpec] = &[
    crate::mcp_tool_spec!("send_draft", define_send_draft, handle_send_draft),
    crate::mcp_tool_spec!(
        "get_send_status",
        define_get_send_status,
        handle_get_send_status
    ),
    crate::mcp_tool_spec!("cancel_send", define_cancel_send, handle_cancel_send),
];

fn define_send_draft() -> Tool {
    Tool::new(
        "send_draft",
        "Request a send of a draft, optionally scheduled or with archive-on-send. Nothing is queued until the user presses Send in ThreeStrands' approval sheet; a decline, an edit in the composer, or a timeout leaves the outbox empty. On timeout the sheet stays open and the result is `awaiting_approval` with an approval id for `get_send_status`. With `stageForReview: true` (organize level suffices) the send is instead staged as a pending proposal for later review in Inbox Assistants, returning `staged_for_review` with a `proposalId`; nothing is queued until a human approves it there. `get_send_status` and `cancel_send` accept that proposal id too.",
        std::sync::Arc::new(input_schema::<SendDraftIn>()),
    )
    .with_raw_output_schema(std::sync::Arc::new(output_schema::<SendDraftOut>()))
    .with_annotations(ToolAnnotations::new()
        .read_only(false)
        .destructive(true)
        .idempotent(false)
        .open_world(false))
}

fn define_get_send_status() -> Tool {
    Tool::new(
        "get_send_status",
        "Report a pending send approval or the state of its outbox item: `awaiting_approval`, `declined`, `edited_by_user`, `voided`, `undo_pending`, `scheduled`, `sent`, `uncertain`, `failed`, or `canceled`. Pass the approval id from a timed-out `send_draft`, or the outbox id from an approved one.",
        std::sync::Arc::new(input_schema::<GetSendStatusIn>()),
    )
    .with_raw_output_schema(std::sync::Arc::new(output_schema::<GetSendStatusOut>()))
    .with_annotations(super::read_annotations(false))
}

fn define_cancel_send() -> Tool {
    Tool::new(
        "cancel_send",
        "Cancel a queued or scheduled send during the undo window, restoring the draft; or cancel a still-pending send approval. Once delivery has started the send can no longer be canceled.",
        std::sync::Arc::new(input_schema::<CancelSendIn>()),
    )
    .with_raw_output_schema(std::sync::Arc::new(output_schema::<CancelSendOut>()))
    .with_annotations(super::organize_annotations(false, false))
}

// ---- shared send helpers ---------------------------------------------------

/// The schedule recorded in send-approval metadata.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SendScheduleMetadata {
    pub local_time: String,
    pub time_zone: String,
    pub offset_seconds: Option<i32>,
}

/// The approval sheet's metadata: the exact message being sent,
/// without bytes or bodies beyond the reading cap. This one typed
/// shape is written by `send_metadata` and parsed back by every
/// reader (`send_intent_from_metadata`, `resolve_send_decision`,
/// `get_send_status`, `cancel_send`, `staged_send_status`, and
/// `cancel_staged_send`), so the JSON keys the approval sheet and
/// the Inbox Assistants UI consume cannot drift from the parser.
/// Fields other than `draftId`/`revision` default when absent, so
/// a minimal recorded payload still parses exactly as the old
/// hand-written readers accepted it; `send_intent_from_metadata`
/// additionally refuses a blank `draftId`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SendApprovalMetadata {
    pub draft_id: String,
    pub revision: i64,
    #[serde(default)]
    pub from: String,
    #[serde(default)]
    pub to: String,
    #[serde(default)]
    pub cc: String,
    #[serde(default)]
    pub bcc: String,
    #[serde(default)]
    pub subject: String,
    #[serde(default)]
    pub body_text: String,
    #[serde(default)]
    pub body_truncated: bool,
    #[serde(default)]
    pub attachment_names: Vec<String>,
    #[serde(default)]
    pub schedule_summary: Option<String>,
    #[serde(default)]
    pub archive_on_send: bool,
    #[serde(default)]
    pub new_recipients: Vec<String>,
    #[serde(default)]
    pub thread_id: Option<String>,
    #[serde(default)]
    pub schedule: Option<SendScheduleMetadata>,
}

/// Parses recorded send metadata once, as [`SendApprovalMetadata`].
/// `None` for anything malformed (not an object, a missing or
/// mistyped `draftId`/`revision`, a mistyped present field, or a
/// blank `draftId`); callers treat that as voided/none, exactly as
/// the hand-written field readers did.
fn parse_send_metadata(metadata: &serde_json::Value) -> Option<SendApprovalMetadata> {
    let parsed: SendApprovalMetadata = serde_json::from_value(metadata.clone()).ok()?;
    if parsed.draft_id.trim().is_empty() {
        return None;
    }
    Some(parsed)
}

/// One approved send: which draft revision goes out, through which
/// request. Built by the tool, and rebuilt by the resolve command from
/// the approval's metadata, so both paths queue with the same intent.
#[derive(Debug, Clone)]
pub struct SendIntent {
    pub draft_id: String,
    pub revision: i64,
    pub archive_on_send: bool,
    pub schedule: Option<crate::scheduled_send::Selection>,
}

fn send_intent_from_parsed(parsed: SendApprovalMetadata) -> SendIntent {
    SendIntent {
        draft_id: parsed.draft_id,
        revision: parsed.revision,
        archive_on_send: parsed.archive_on_send,
        schedule: parsed
            .schedule
            .map(|schedule| crate::scheduled_send::Selection {
                local_time: schedule.local_time,
                time_zone: schedule.time_zone,
                offset_seconds: schedule.offset_seconds,
            }),
    }
}

/// Rebuilds the intent from the approval's metadata. `None` when the
/// metadata is malformed, which the caller treats as voided: it can
/// never queue.
pub fn send_intent_from_metadata(metadata: &serde_json::Value) -> Option<SendIntent> {
    parse_send_metadata(metadata).map(send_intent_from_parsed)
}

/// Why a queued send did not happen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SendError {
    /// The draft changed after the approval was created; the approval is
    /// void and nothing was queued.
    Voided(String),
    /// The queue/schedule request itself failed.
    Failed(String),
}

/// Queues (or schedules) one approved send through Correspondence,
/// re-checking the draft revision first so a draft edited after the
/// approval was created voids it instead of sending a stale revision.
pub async fn execute_send(
    correspondence: &Correspondence,
    intent: &SendIntent,
) -> Result<OutboxItem, SendError> {
    let draft = correspondence
        .get_draft(&intent.draft_id)
        .await
        .map_err(|error| match error {
            AppError::Database(DatabaseError::NotFound("Draft")) => SendError::Voided(format!(
                "the draft no longer exists; nothing was queued: {error}"
            )),
            other => SendError::Failed(other.to_string()),
        })?;
    if draft.revision != intent.revision {
        return Err(SendError::Voided(
            "the draft changed after the approval was opened; nothing was queued".to_string(),
        ));
    }
    if draft.to.trim().is_empty() && draft.cc.trim().is_empty() && draft.bcc.trim().is_empty() {
        return Err(SendError::Voided(
            "the draft has no recipients; nothing was queued".to_string(),
        ));
    }
    let queued = match &intent.schedule {
        Some(selection) => {
            correspondence
                .schedule(&intent.draft_id, intent.revision, selection)
                .await
        }
        None => {
            correspondence
                .queue(&intent.draft_id, intent.revision, intent.archive_on_send)
                .await
        }
    };
    queued.map_err(|error| match error {
        AppError::Database(DatabaseError::Conflict(_)) => {
            SendError::Voided("the draft changed while preparing the send".to_string())
        }
        AppError::Database(DatabaseError::NotFound("Draft")) => SendError::Voided(format!(
            "the draft no longer exists; nothing was queued: {error}"
        )),
        other => SendError::Failed(other.to_string()),
    })
}

/// Maps an outbox row's state to the tool's status vocabulary.
/// Known states map exhaustively; any unrecognized state passes
/// through verbatim instead of being silently reported as `failed`.
pub fn send_status_for_outbox(state: &str) -> &str {
    match state {
        "undo_pending" | "ready" | "sending" => ToolStatus::UndoPending.as_str(),
        "scheduled" | "overdue" => ToolStatus::Scheduled.as_str(),
        "sent" => ToolStatus::Sent.as_str(),
        "uncertain" | "unverifiable" => ToolStatus::Uncertain.as_str(),
        "canceled" => ToolStatus::Canceled.as_str(),
        "failed" => ToolStatus::Failed.as_str(),
        _ => state,
    }
}

/// Carries out the sheet's decision on one send approval. This is the
/// only place an MCP send is queued: the waiting `send_draft` call
/// never queues, it reports what was recorded here. The approval was
/// taken out of the pending set first, so a decision runs once, and its
/// waiters are answered only after the outcome is recorded. **Send**
/// re-checks the draft revision, so a draft edited after the request
/// voids the approval. Returns the message the sheet shows when Send
/// queued nothing.
pub async fn resolve_send_decision(
    correspondence: &Correspondence,
    approvals: &crate::mcp::approval::ApprovalRegistry,
    taken: crate::mcp::approval::TakenApproval,
    decision: crate::mcp::approval::ApprovalDecision,
) -> Result<(), String> {
    use crate::mcp::approval::ApprovalDecision;
    let parsed = parse_send_metadata(&taken.request.metadata);
    let draft_id = parsed
        .as_ref()
        .map(|metadata| metadata.draft_id.clone())
        .unwrap_or_default();
    let revision = parsed.as_ref().map_or(0, |metadata| metadata.revision);
    let approval_id = taken.request.id.clone();
    let record = |status: &str, outbox_id: Option<String>| {
        approvals.record_send_completion(
            &approval_id,
            SendCompletion {
                draft_id: draft_id.clone(),
                revision,
                outbox_id,
                status: status.to_string(),
            },
        );
    };
    let result = match decision {
        ApprovalDecision::Approved => match parsed {
            None => {
                record(ToolStatus::Voided.as_str(), None);
                Err("This approval is incomplete; nothing was queued.".to_string())
            }
            Some(parsed) => {
                let intent = send_intent_from_parsed(parsed);
                match execute_send(correspondence, &intent).await {
                    Ok(item) => {
                        record(send_status_for_outbox(&item.state), Some(item.id.clone()));
                        log::info!(target: "mcp", "approved send queued as {}", item.id);
                        Ok(())
                    }
                    Err(SendError::Voided(message)) => {
                        record(ToolStatus::Voided.as_str(), None);
                        Err(message)
                    }
                    Err(SendError::Failed(message)) => {
                        record(ToolStatus::Failed.as_str(), None);
                        Err(message)
                    }
                }
            }
        },
        ApprovalDecision::Declined => {
            record(ToolStatus::Declined.as_str(), None);
            Ok(())
        }
        ApprovalDecision::EditInComposer => {
            record(ToolStatus::EditedByUser.as_str(), None);
            Ok(())
        }
    };
    taken.answer(decision);
    result
}

fn ok_with_outcome<T: serde::Serialize>(
    value: T,
    outcome: McpActivityOutcome,
    draft_id: Option<&str>,
) -> ToolReturn {
    let mut ret = ok(value, None, None, draft_id, None);
    ret.outcome = outcome;
    ret
}

/// The addresses on one of a draft's recipient fields, best effort: the
/// strict parser rejects the whole field on one bad address, so fall
/// back to comma segments there rather than failing the approval.
fn recipient_emails(field: &str) -> Vec<String> {
    if field.trim().is_empty() {
        return Vec::new();
    }
    if let Ok(addresses) = crate::correspondence::addresses(field) {
        return addresses
            .into_iter()
            .map(|(_, email)| email.to_ascii_lowercase())
            .collect();
    }
    field
        .split(',')
        .map(|segment| segment.trim().to_ascii_lowercase())
        .filter(|segment| !segment.is_empty())
        .collect()
}

/// Recipients outside the conversation's existing participants, so the
/// sheet can highlight them. A reply/forward with no synced thread
/// highlights everyone (the safe direction); a new message has no
/// conversation, so everyone on it is new. The sender's own addresses
/// never count.
pub fn new_recipients(draft: &Draft, participants: &[String]) -> Vec<String> {
    let mut own = vec![
        draft.account.to_ascii_lowercase(),
        draft.sender_address().to_ascii_lowercase(),
    ];
    own.sort();
    own.dedup();
    let mut recipients: Vec<String> = Vec::new();
    for field in [&draft.to, &draft.cc, &draft.bcc] {
        for email in recipient_emails(field) {
            if !own.contains(&email) && !recipients.contains(&email) {
                recipients.push(email);
            }
        }
    }
    if participants.is_empty() {
        return recipients;
    }
    let known: Vec<String> = participants
        .iter()
        .flat_map(|p| recipient_emails(p))
        .collect();
    recipients
        .into_iter()
        .filter(|email| !known.contains(email))
        .collect()
}

/// The approval sheet's metadata: the exact message, without bytes or
/// bodies beyond the reading cap. The sheet renders From, To, Cc, Bcc,
/// subject, body, attachment names, schedule, and client from here.
pub fn send_metadata(
    draft: &Draft,
    archive_on_send: bool,
    schedule: &Option<crate::scheduled_send::Selection>,
    fresh: &[String],
) -> serde_json::Value {
    let (body_text, truncated) = policy::truncate_chars(&draft.body, policy::MESSAGE_BODY_CHARS);
    let attachment_names: Vec<String> = draft
        .attachments
        .iter()
        .map(|attachment| attachment.name.clone())
        .collect();
    let schedule_summary = schedule.as_ref().map(|selection| {
        format!(
            "Scheduled for {} ({})",
            selection.local_time, selection.time_zone
        )
    });
    let metadata = SendApprovalMetadata {
        draft_id: draft.id.clone(),
        revision: draft.revision,
        from: draft.sender_address().to_string(),
        to: draft.to.clone(),
        cc: draft.cc.clone(),
        bcc: draft.bcc.clone(),
        subject: draft.subject.clone(),
        body_text,
        body_truncated: truncated,
        attachment_names,
        schedule_summary,
        archive_on_send,
        new_recipients: fresh.to_vec(),
        thread_id: draft.thread_id.clone(),
        schedule: schedule.as_ref().map(|selection| SendScheduleMetadata {
            local_time: selection.local_time.clone(),
            time_zone: selection.time_zone.clone(),
            offset_seconds: selection.offset_seconds,
        }),
    };
    // Serializing this plain struct cannot fail on outside data; a
    // failure would only mean a programming error, and every reader
    // treats the resulting null as malformed (voided) metadata.
    serde_json::to_value(&metadata).unwrap_or(serde_json::Value::Null)
}

fn schedule_summary_of(schedule: &Option<ScheduleSelection>) -> Option<String> {
    schedule.as_ref().map(|selection| {
        format!(
            "Scheduled for {} ({})",
            selection.local_time, selection.time_zone
        )
    })
}

/// The send approval the sheet shows. The description stays a short
/// summary; the exact message lives in the metadata.
pub fn send_request(
    client_name: &str,
    client_version: &str,
    session_id: &str,
    tool_name: Option<&str>,
    draft: &Draft,
    archive_on_send: bool,
    schedule: &Option<ScheduleSelection>,
    fresh: &[String],
) -> Result<ApprovalRequest, String> {
    let selection: Option<crate::scheduled_send::Selection> =
        schedule.as_ref().map(|s| crate::scheduled_send::Selection {
            local_time: s.local_time.clone(),
            time_zone: s.time_zone.clone(),
            offset_seconds: s.offset_seconds,
        });
    let metadata = send_metadata(draft, archive_on_send, &selection, fresh);
    let recipients: Vec<String> = {
        let mut all = Vec::new();
        for field in [&draft.to, &draft.cc, &draft.bcc] {
            for email in recipient_emails(field) {
                if !all.contains(&email) {
                    all.push(email);
                }
            }
        }
        all
    };
    let shown: String = if recipients.is_empty() {
        "(no recipients)".to_string()
    } else if recipients.len() <= 10 {
        recipients.join(", ")
    } else {
        format!(
            "{}, and {} more",
            recipients[..10].join(", "),
            recipients.len() - 10
        )
    };
    let scheduled = schedule_summary_of(schedule).map_or_else(String::new, |s| format!(" {s}."));
    let title = "Send approval".to_string();
    let description = format!("From {} to {}.{}", draft.sender_address(), shown, scheduled);
    ApprovalRequest::new(
        ApprovalKind::Send,
        client_name,
        client_version,
        session_id,
        tool_name,
        &title,
        &description,
        metadata,
    )
}

// ---- dispatch --------------------------------------------------------------

pub async fn dispatch(
    context: &ToolContext,
    name: &str,
    arguments: Option<JsonObject>,
) -> ToolReturn {
    match TOOLS.iter().find(|spec| spec.name == name) {
        Some(spec) => (spec.handler)(context, arguments).await,
        None => fail(
            format!("unknown tool: {name}"),
            McpActivityOutcome::Refused,
            None,
            None,
            None,
        ),
    }
}

async fn draft_or_refuse(context: &ToolContext, draft_id: &str) -> Result<Draft, ToolReturn> {
    if let Err(ret) = check_id("draftId", draft_id) {
        return Err(ret);
    }
    match context.correspondence.get_draft(draft_id).await {
        Ok(draft) => Ok(draft),
        Err(AppError::Database(DatabaseError::NotFound("Draft"))) => Err(fail(
            format!("draft not found: {}", DatabaseError::NotFound("Draft")),
            McpActivityOutcome::Refused,
            None,
            None,
            Some(draft_id),
        )),
        Err(error) => {
            let (message, outcome) = map_db_error(error);
            Err(fail(message, outcome, None, None, Some(draft_id)))
        }
    }
}

async fn thread_participants(context: &ToolContext, draft: &Draft) -> Vec<String> {
    let Some(provider_id) = &draft.thread_id else {
        return Vec::new();
    };
    let thread_id = format!("{}:{provider_id}", draft.account);
    let database = context.database.clone();
    match crate::run_database_task(move || database.get_thread(&thread_id)).await {
        Ok(detail) => detail.thread.participants,
        Err(_) => Vec::new(),
    }
}

// ---- send_draft ------------------------------------------------------------

async fn send_draft(context: &ToolContext, arguments: Option<JsonObject>) -> ToolReturn {
    // Staging asks only for the organize level, so peek at the raw
    // arguments to pick the gate before parsing; every other send
    // keeps the send-level gate (and the interactive sheet).
    let staged_peek = arguments
        .as_ref()
        .and_then(|args| args.get("stageForReview"))
        .and_then(|value| value.as_bool())
        .unwrap_or(false);
    if staged_peek {
        if let Err(ret) = organize_access_ok(context) {
            return ret;
        }
    } else if context.is_token_session()
        || !crate::mcp::host::allows_interactive_approvals(&context.events)
    {
        if let Err(ret) = organize_access_ok(context) {
            return ret;
        }
        return fail(
            "send_draft requires interactive approval in the ThreeStrands desktop app \
             (unavailable for token or headless sessions), or pass stageForReview: true \
             to stage it for later review in Inbox Assistants",
            McpActivityOutcome::Refused,
            None,
            None,
            None,
        );
    } else if let Err(ret) = send_access_ok(context) {
        return ret;
    }
    let input: SendDraftIn = match parse(arguments) {
        Ok(input) => input,
        Err(ret) => return ret,
    };
    let archive_on_send = input.archive_on_send.unwrap_or(false);
    if let Some(schedule) = &input.schedule {
        if schedule.local_time.trim().is_empty() || schedule.time_zone.trim().is_empty() {
            return fail(
                "schedule needs both localTime and timeZone",
                McpActivityOutcome::Refused,
                None,
                None,
                Some(&input.draft_id),
            );
        }
        if schedule.local_time.chars().count() > 128 || schedule.time_zone.chars().count() > 128 {
            return fail(
                "schedule is too long",
                McpActivityOutcome::Refused,
                None,
                None,
                Some(&input.draft_id),
            );
        }
        let selection = crate::scheduled_send::Selection {
            local_time: schedule.local_time.clone(),
            time_zone: schedule.time_zone.clone(),
            offset_seconds: schedule.offset_seconds,
        };
        if let Err(error) = crate::scheduled_send::resolve(&selection, crate::clock::unix_millis())
        {
            return fail(
                error,
                McpActivityOutcome::Refused,
                None,
                None,
                Some(&input.draft_id),
            );
        }
    }
    let draft = match draft_or_refuse(context, &input.draft_id).await {
        Ok(draft) => draft,
        Err(ret) => return ret,
    };
    if !context.is_account_visible(&draft.account).await {
        return fail(
            "account not visible",
            McpActivityOutcome::Refused,
            Some(&draft.account),
            None,
            Some(&draft.id),
        );
    }
    if draft.revision != input.expected_revision {
        return fail(
            "the draft changed since it was read; re-read it and try again",
            McpActivityOutcome::Refused,
            Some(&draft.account),
            None,
            Some(&draft.id),
        );
    }
    if draft.to.trim().is_empty() && draft.cc.trim().is_empty() && draft.bcc.trim().is_empty() {
        return fail(
            "the draft has no recipients",
            McpActivityOutcome::Refused,
            Some(&draft.account),
            None,
            Some(&draft.id),
        );
    }
    if input.stage_for_review == Some(true) {
        return stage_send_for_review(context, &input, &draft, archive_on_send).await;
    }
    // Headless or token-authenticated sessions have no interactive sheet
    // to approve a send: refuse at once instead of enrolling an approval
    // nobody can decide.
    if context.is_token_session()
        || !crate::mcp::host::allows_interactive_approvals(&context.events)
    {
        return fail(
            "send_draft requires interactive approval in the ThreeStrands desktop app \
             (unavailable for token or headless sessions), or pass stageForReview: true \
             to stage it for later review in Inbox Assistants",
            McpActivityOutcome::Refused,
            Some(&draft.account),
            None,
            Some(&draft.id),
        );
    }
    let participants = thread_participants(context, &draft).await;
    let fresh = new_recipients(&draft, &participants);
    let client_name = context.client_name_snapshot();
    let client_version = context
        .client_version
        .read()
        .map(|version| version.clone())
        .unwrap_or_else(|_| "unknown".to_string());
    let request = match send_request(
        &client_name,
        &client_version,
        &context.session_id,
        Some("send_draft"),
        &draft,
        archive_on_send,
        &input.schedule,
        &fresh,
    ) {
        Ok(request) => request,
        Err(error) => {
            return fail(
                error,
                McpActivityOutcome::Refused,
                Some(&draft.account),
                None,
                Some(&draft.id),
            );
        }
    };
    let (shown, receiver) = match context.approvals.enroll(request) {
        Ok(enrolled) => enrolled,
        Err(error) => {
            return fail(
                error,
                McpActivityOutcome::Refused,
                Some(&draft.account),
                None,
                Some(&draft.id),
            );
        }
    };
    crate::mcp::approval::notify_requested(&context.events, &shown);
    match context.approvals.wait(receiver).await {
        crate::mcp::approval::ApprovalOutcome::Approved => {
            // `resolve_send_decision` queued (or voided) the send and
            // recorded the outcome before answering; this call reports it
            // and never queues a second time.
            match context.approvals.send_completion(&shown.id) {
                Some(completion) if completion.outbox_id.is_some() => ok_with_outcome(
                    SendDraftOut {
                        status: completion.status,
                        approval_id: Some(shown.id),
                        proposal_id: None,
                        outbox_id: completion.outbox_id,
                        draft_id: completion.draft_id,
                    },
                    McpActivityOutcome::Approved,
                    Some(&draft.id),
                ),
                Some(completion) if completion.status == ToolStatus::Voided.as_str() => fail(
                    "the draft changed after the approval was opened; nothing was queued",
                    McpActivityOutcome::Refused,
                    Some(&draft.account),
                    None,
                    Some(&draft.id),
                ),
                _ => fail(
                    "the send was approved but not queued; check get_send_status",
                    McpActivityOutcome::Error,
                    Some(&draft.account),
                    None,
                    Some(&draft.id),
                ),
            }
        }
        crate::mcp::approval::ApprovalOutcome::Declined => {
            context.approvals.record_send_completion(
                &shown.id,
                SendCompletion {
                    draft_id: draft.id.clone(),
                    revision: draft.revision,
                    outbox_id: None,
                    status: ToolStatus::Declined.as_str().to_string(),
                },
            );
            let draft_id = draft.id.clone();
            ok_with_outcome(
                SendDraftOut {
                    status: ToolStatus::Declined.as_str().to_string(),
                    approval_id: Some(shown.id),
                    proposal_id: None,
                    outbox_id: None,
                    draft_id,
                },
                McpActivityOutcome::Declined,
                Some(&draft.id),
            )
        }
        crate::mcp::approval::ApprovalOutcome::Edited => {
            context.approvals.record_send_completion(
                &shown.id,
                SendCompletion {
                    draft_id: draft.id.clone(),
                    revision: draft.revision,
                    outbox_id: None,
                    status: ToolStatus::EditedByUser.as_str().to_string(),
                },
            );
            let draft_id = draft.id.clone();
            ok_with_outcome(
                SendDraftOut {
                    status: ToolStatus::EditedByUser.as_str().to_string(),
                    approval_id: Some(shown.id),
                    proposal_id: None,
                    outbox_id: None,
                    draft_id,
                },
                McpActivityOutcome::Declined,
                Some(&draft.id),
            )
        }
        crate::mcp::approval::ApprovalOutcome::TimedOut => {
            let draft_id = draft.id.clone();
            ok_with_outcome(
                SendDraftOut {
                    status: ToolStatus::AwaitingApproval.as_str().to_string(),
                    approval_id: Some(shown.id),
                    proposal_id: None,
                    outbox_id: None,
                    draft_id,
                },
                McpActivityOutcome::TimedOut,
                Some(&draft.id),
            )
        }
    }
}

/// The capability-token attribution a staged proposal records:
/// the grant's id and label for token sessions, nothing for
/// interactive ones (approval there is desktop-only anyway).
fn token_attribution(context: &ToolContext) -> (Option<String>, Option<String>) {
    match context.session_auth_snapshot() {
        SessionAuth::Token(grant) => (Some(grant.id), Some(grant.label)),
        SessionAuth::Interactive | SessionAuth::InvalidToken => (None, None),
    }
}

/// Stages one validated send as a durable proposal instead of opening
/// the approval sheet. The payload is the exact metadata the sheet
/// path builds, so desktop approval replays it through `execute_send`
/// unchanged; nothing reaches the outbox here.
async fn stage_send_for_review(
    context: &ToolContext,
    input: &SendDraftIn,
    draft: &Draft,
    archive_on_send: bool,
) -> ToolReturn {
    if let Some(reason) = &input.reason {
        if let Err(error) = policy::check_proposal_reason(reason) {
            return fail(
                error,
                McpActivityOutcome::Refused,
                Some(&draft.account),
                None,
                Some(&draft.id),
            );
        }
    }
    let participants = thread_participants(context, draft).await;
    let fresh = new_recipients(draft, &participants);
    let client_name = context.client_name_snapshot();
    let client_version = context
        .client_version
        .read()
        .map(|version| version.clone())
        .unwrap_or_else(|_| "unknown".to_string());
    let request = match send_request(
        &client_name,
        &client_version,
        &context.session_id,
        Some("send_draft"),
        draft,
        archive_on_send,
        &input.schedule,
        &fresh,
    ) {
        Ok(request) => request,
        Err(error) => {
            return fail(
                error,
                McpActivityOutcome::Refused,
                Some(&draft.account),
                None,
                Some(&draft.id),
            );
        }
    };
    let (token_id, token_label) = token_attribution(context);
    let new = NewMcpProposal {
        kind: McpProposalKind::SendDraft,
        account_id: draft.account.clone(),
        client_name: request.client_name.clone(),
        client_version: request.client_version.clone(),
        token_id,
        token_label,
        title: request.title.clone(),
        summary: request.description.clone(),
        reason: input.reason.clone(),
        payload_json: request.metadata.clone(),
    };
    let database = context.database.clone();
    match crate::run_database_task(move || database.create_mcp_proposal(&new)).await {
        Ok(created) => {
            crate::proposals::emit_proposals_changed(&context.events);
            let id = created.id;
            ok_with_outcome(
                SendDraftOut {
                    status: ToolStatus::StagedForReview.as_str().to_string(),
                    approval_id: Some(id.clone()),
                    proposal_id: Some(id),
                    outbox_id: None,
                    draft_id: draft.id.clone(),
                },
                McpActivityOutcome::Ok,
                Some(&draft.id),
            )
        }
        Err(error) => {
            let (message, outcome) = map_db_error(error);
            fail(
                message,
                outcome,
                Some(&draft.account),
                None,
                Some(&draft.id),
            )
        }
    }
}

/// The staged-proposal fallback for `get_send_status`: an approval id
/// that is not in the live registry may be a durable send proposal.
/// Only `send_draft` proposals on visible accounts answer; anything
/// else stays indistinguishable from unknown (`None`).
async fn staged_send_status(context: &ToolContext, approval_id: &str) -> Option<ToolReturn> {
    let database = context.database.clone();
    let id = approval_id.to_string();
    let proposal = match crate::run_database_task(move || database.get_mcp_proposal(&id)).await {
        Ok(Some(proposal)) => proposal,
        _ => return None,
    };
    if proposal.kind != McpProposalKind::SendDraft {
        return None;
    }
    if !context.is_account_visible(&proposal.account_id).await {
        return None;
    }
    let draft_id = parse_send_metadata(&proposal.payload_json).map(|metadata| metadata.draft_id);
    let recorded_outbox = proposal
        .result_json
        .as_ref()
        .and_then(|result| result.get("outboxId"))
        .and_then(|value| value.as_str())
        .map(str::to_string);
    if proposal.state == McpProposalState::Approved {
        if let Some(outbox_id) = &recorded_outbox {
            if let Ok(item) = outbox_item(context, outbox_id).await {
                return Some(ok(
                    GetSendStatusOut {
                        status: send_status_for_outbox(&item.state).to_string(),
                        approval_id: Some(approval_id.to_string()),
                        outbox_id: Some(item.id.clone()),
                        draft_id: Some(item.draft.id.clone()),
                        detail: item.error.clone(),
                    },
                    Some(&item.draft.account),
                    None,
                    Some(&item.draft.id),
                    None,
                ));
            }
        }
    }
    let status = match proposal.state {
        McpProposalState::Pending => ToolStatus::AwaitingApproval.as_str(),
        McpProposalState::Declined => ToolStatus::Declined.as_str(),
        McpProposalState::EditedByUser => ToolStatus::EditedByUser.as_str(),
        McpProposalState::Voided => ToolStatus::Voided.as_str(),
        McpProposalState::Failed => ToolStatus::Failed.as_str(),
        McpProposalState::Canceled => ToolStatus::Canceled.as_str(),
        McpProposalState::Expired => ToolStatus::Expired.as_str(),
        McpProposalState::Approved => proposal
            .result_json
            .as_ref()
            .and_then(|result| result.get("status"))
            .and_then(|value| value.as_str())
            .unwrap_or(ToolStatus::UndoPending.as_str()),
    };
    Some(ok(
        GetSendStatusOut {
            status: status.to_string(),
            approval_id: Some(approval_id.to_string()),
            outbox_id: recorded_outbox,
            draft_id: draft_id.clone(),
            detail: proposal.error.clone(),
        },
        Some(&proposal.account_id),
        None,
        draft_id.as_deref(),
        None,
    ))
}

/// The staged-proposal fallback for `cancel_send`. The kind and
/// visibility checks run on the loaded row before anything is
/// canceled, so a calendar proposal id can never be canceled here.
async fn cancel_staged_send(context: &ToolContext, approval_id: &str) -> Option<ToolReturn> {
    let database = context.database.clone();
    let id = approval_id.to_string();
    let proposal = match crate::run_database_task(move || database.get_mcp_proposal(&id)).await {
        Ok(Some(proposal)) => proposal,
        _ => return None,
    };
    if proposal.kind != McpProposalKind::SendDraft {
        return None;
    }
    if !context.is_account_visible(&proposal.account_id).await {
        return None;
    }
    let draft_id = parse_send_metadata(&proposal.payload_json).map(|metadata| metadata.draft_id);
    let visible = vec![proposal.account_id.clone()];
    let database = context.database.clone();
    let id = approval_id.to_string();
    match crate::run_database_task(move || database.cancel_mcp_proposal(&id, &visible)).await {
        Ok(Some(_canceled)) => {
            crate::proposals::emit_proposals_changed(&context.events);
            Some(ok(
                CancelSendOut {
                    status: ToolStatus::Canceled.as_str().to_string(),
                    outbox_id: None,
                    draft_id: draft_id.clone(),
                },
                Some(&proposal.account_id),
                None,
                draft_id.as_deref(),
                None,
            ))
        }
        Ok(None) => None,
        Err(error) => {
            let (message, outcome) = map_db_error(error);
            Some(fail(
                message,
                outcome,
                Some(&proposal.account_id),
                None,
                draft_id.as_deref(),
            ))
        }
    }
}

// ---- get_send_status ---------------------------------------------------------

async fn outbox_item(context: &ToolContext, outbox_id: &str) -> Result<OutboxItem, ToolReturn> {
    if let Err(ret) = check_id("outboxId", outbox_id) {
        return Err(ret);
    }
    let items: Vec<OutboxItem> = match context.correspondence.list_outbox().await {
        Ok(items) => items,
        Err(error) => {
            let (message, outcome) = map_db_error(error);
            return Err(fail(message, outcome, None, None, None));
        }
    };
    let item = items
        .into_iter()
        .find(|item| item.id == outbox_id)
        .ok_or_else(|| {
            fail(
                "send not found",
                McpActivityOutcome::Refused,
                None,
                None,
                None,
            )
        })?;
    if !context.is_account_visible(&item.draft.account).await {
        return Err(fail(
            "send not found",
            McpActivityOutcome::Refused,
            None,
            None,
            None,
        ));
    }
    Ok(item)
}

async fn get_send_status(context: &ToolContext, arguments: Option<JsonObject>) -> ToolReturn {
    if let Err(ret) = organize_access_ok(context) {
        return ret;
    }
    let send_check = send_access_ok(context);
    let has_send_access = send_check.is_ok();
    let input: GetSendStatusIn = match parse(arguments) {
        Ok(input) => input,
        Err(ret) => return ret,
    };
    let approval_id = input
        .approval_id
        .as_deref()
        .filter(|id| !id.trim().is_empty());
    let outbox_id = input
        .outbox_id
        .as_deref()
        .filter(|id| !id.trim().is_empty());
    if approval_id.is_none() && outbox_id.is_none() {
        return fail(
            "provide approvalId or outboxId",
            McpActivityOutcome::Refused,
            None,
            None,
            None,
        );
    }
    if let Some(outbox_id) = outbox_id {
        if !has_send_access {
            if approval_id.is_none() {
                if let Err(ret) = send_check {
                    return ret;
                }
            }
        } else {
            match outbox_item(context, outbox_id).await {
                Ok(item) => {
                    let status = send_status_for_outbox(&item.state).to_string();
                    return ok(
                        GetSendStatusOut {
                            status,
                            approval_id: approval_id.map(str::to_string),
                            outbox_id: Some(item.id.clone()),
                            draft_id: Some(item.draft.id.clone()),
                            detail: item.error.clone(),
                        },
                        Some(&item.draft.account),
                        None,
                        Some(&item.draft.id),
                        None,
                    );
                }
                Err(ret) => {
                    // An unknown outbox id with a known approval still answers below.
                    if approval_id.is_none() {
                        return ret;
                    }
                }
            }
        }
    }
    // No live outbox row: fall back to the approval itself.
    let approval_id = match approval_id {
        Some(id) => id,
        None => {
            return fail(
                "send not found",
                McpActivityOutcome::Refused,
                None,
                None,
                None,
            )
        }
    };
    if let Err(ret) = check_id("approvalId", approval_id) {
        return ret;
    }
    if has_send_access {
        let pending = context.approvals.pending();
        if let Some(request) = pending.iter().find(|request| request.id == approval_id) {
            let draft_id = parse_send_metadata(&request.metadata).map(|metadata| metadata.draft_id);
            return ok(
                GetSendStatusOut {
                    status: ToolStatus::AwaitingApproval.as_str().to_string(),
                    approval_id: Some(approval_id.to_string()),
                    outbox_id: None,
                    draft_id,
                    detail: None,
                },
                None,
                None,
                None,
                None,
            );
        }
        if let Some(completion) = context.approvals.send_completion(approval_id) {
            if let Some(outbox_id) = &completion.outbox_id {
                if let Ok(item) = outbox_item(context, outbox_id).await {
                    let status = send_status_for_outbox(&item.state).to_string();
                    return ok(
                        GetSendStatusOut {
                            status,
                            approval_id: Some(approval_id.to_string()),
                            outbox_id: Some(item.id.clone()),
                            draft_id: Some(item.draft.id.clone()),
                            detail: item.error.clone(),
                        },
                        Some(&item.draft.account),
                        None,
                        Some(&item.draft.id),
                        None,
                    );
                }
            }
            return ok(
                GetSendStatusOut {
                    status: completion.status.clone(),
                    approval_id: Some(approval_id.to_string()),
                    outbox_id: completion.outbox_id.clone(),
                    draft_id: Some(completion.draft_id.clone()),
                    detail: None,
                },
                None,
                None,
                Some(&completion.draft_id),
                None,
            );
        }
    }
    // Not a live approval (or caller is capped at ReadOrganize): check
    // durable staged send_draft proposals.
    if let Some(ret) = staged_send_status(context, approval_id).await {
        return ret;
    }
    fail(
        "approval not found; send_draft may have been restarted or never started",
        McpActivityOutcome::Refused,
        None,
        None,
        None,
    )
}

// ---- cancel_send -------------------------------------------------------------

async fn cancel_outbox(context: &ToolContext, outbox_id: &str) -> Result<Draft, ToolReturn> {
    let item = outbox_item(context, outbox_id).await?;
    let account = item.draft.account.clone();
    match context.correspondence.cancel_send(outbox_id).await {
        Ok(draft) => Ok(draft),
        Err(error) => {
            let (message, outcome) = map_db_error(error);
            Err(fail(
                message,
                outcome,
                Some(&account),
                None,
                Some(&item.draft.id),
            ))
        }
    }
}

async fn cancel_send(context: &ToolContext, arguments: Option<JsonObject>) -> ToolReturn {
    if let Err(ret) = organize_access_ok(context) {
        return ret;
    }
    let send_check = send_access_ok(context);
    let has_send_access = send_check.is_ok();
    let input: CancelSendIn = match parse(arguments) {
        Ok(input) => input,
        Err(ret) => return ret,
    };
    let approval_id = input
        .approval_id
        .as_deref()
        .filter(|id| !id.trim().is_empty());
    let outbox_id = input
        .outbox_id
        .as_deref()
        .filter(|id| !id.trim().is_empty());
    if approval_id.is_none() && outbox_id.is_none() {
        return fail(
            "provide approvalId or outboxId",
            McpActivityOutcome::Refused,
            None,
            None,
            None,
        );
    }
    if let Some(outbox_id) = outbox_id {
        if !has_send_access {
            if approval_id.is_none() {
                if let Err(ret) = send_check {
                    return ret;
                }
            }
        } else {
            match cancel_outbox(context, outbox_id).await {
                Ok(draft) => {
                    return ok(
                        CancelSendOut {
                            status: ToolStatus::Canceled.as_str().to_string(),
                            outbox_id: Some(outbox_id.to_string()),
                            draft_id: Some(draft.id.clone()),
                        },
                        Some(&draft.account),
                        None,
                        Some(&draft.id),
                        None,
                    );
                }
                Err(ret) => {
                    if approval_id.is_none() {
                        return ret;
                    }
                }
            }
        }
    }
    let approval_id = match approval_id {
        Some(id) => id,
        None => {
            return fail(
                "send not found",
                McpActivityOutcome::Refused,
                None,
                None,
                None,
            )
        }
    };
    if let Err(ret) = check_id("approvalId", approval_id) {
        return ret;
    }
    // Live approvals and outbox cancellations need ReadOrganizeSend; a
    // ReadOrganize caller (including every headless token) can only
    // cancel durable staged send_draft proposals.
    if has_send_access {
        let pending = context.approvals.pending();
        if let Some(request) = pending.iter().find(|request| request.id == approval_id) {
            let parsed = parse_send_metadata(&request.metadata);
            let draft_id = parsed
                .as_ref()
                .map(|metadata| metadata.draft_id.clone())
                .unwrap_or_default();
            let revision = parsed.as_ref().map_or(0, |metadata| metadata.revision);
            context.approvals.resolve(
                approval_id,
                crate::mcp::approval::ApprovalDecision::Declined,
            );
            context.approvals.record_send_completion(
                approval_id,
                SendCompletion {
                    draft_id: draft_id.clone(),
                    revision,
                    outbox_id: None,
                    status: ToolStatus::Declined.as_str().to_string(),
                },
            );
            return ok(
                CancelSendOut {
                    status: ToolStatus::Canceled.as_str().to_string(),
                    outbox_id: None,
                    draft_id: Some(draft_id),
                },
                None,
                None,
                None,
                None,
            );
        }
        if let Some(completion) = context.approvals.send_completion(approval_id) {
            if let Some(outbox_id) = &completion.outbox_id {
                match cancel_outbox(context, outbox_id).await {
                    Ok(draft) => {
                        return ok(
                            CancelSendOut {
                                status: ToolStatus::Canceled.as_str().to_string(),
                                outbox_id: Some(outbox_id.clone()),
                                draft_id: Some(draft.id.clone()),
                            },
                            Some(&draft.account),
                            None,
                            Some(&draft.id),
                            None,
                        );
                    }
                    Err(ret) => return ret,
                }
            }
        }
    }
    // Not a live approval (or caller is capped at ReadOrganize): check
    // durable staged send_draft proposals.
    if let Some(ret) = cancel_staged_send(context, approval_id).await {
        return ret;
    }
    fail(
        "send not found",
        McpActivityOutcome::Refused,
        None,
        None,
        None,
    )
}

#[cfg(test)]
mod tests {
    use super::{
        new_recipients, send_intent_from_metadata, send_metadata, send_request,
        send_status_for_outbox,
    };
    use crate::correspondence::Draft;

    fn draft(to: &str, thread_id: Option<&str>) -> Draft {
        Draft {
            id: "d1".into(),
            revision: 3,
            account: "you@example.com".into(),
            from: None,
            sign: None,
            mode: "reply".into(),
            source_id: None,
            thread_id: thread_id.map(str::to_string),
            reply_id: None,
            references: vec![],
            to: to.into(),
            cc: String::new(),
            bcc: String::new(),
            subject: "Hi".into(),
            body: "hello".into(),
            body_html: String::new(),
            signature: None,
            forwarded_content: None,
            forwarded_edit: None,
            follow_up_task_id: None,
            completes_task_id: None,
            offered_times: vec![],
            attachments: vec![],
            updated_at: 1,
            server_draft: None,
        }
    }

    #[test]
    fn outbox_states_map_to_the_tool_vocabulary() {
        for (state, status) in [
            ("undo_pending", "undo_pending"),
            ("ready", "undo_pending"),
            ("sending", "undo_pending"),
            ("scheduled", "scheduled"),
            ("overdue", "scheduled"),
            ("sent", "sent"),
            ("uncertain", "uncertain"),
            ("unverifiable", "uncertain"),
            ("canceled", "canceled"),
            ("failed", "failed"),
            // Unknown states pass through verbatim, never as `failed`.
            ("mystery_state", "mystery_state"),
            (
                "pending_provider_confirmation",
                "pending_provider_confirmation",
            ),
        ] {
            assert_eq!(send_status_for_outbox(state), status, "{state}");
        }
    }

    #[test]
    fn recipients_outside_the_thread_are_new_and_own_addresses_never_are() {
        let value = draft(
            "jane@example.com, ops@example.com, you@example.com",
            Some("t1"),
        );
        let fresh = new_recipients(
            &value,
            &[
                "Jane <jane@example.com>".to_string(),
                "you@example.com".to_string(),
            ],
        );
        assert_eq!(fresh, vec!["ops@example.com".to_string()]);
        // No conversation (new message) or no synced thread: everyone is new.
        assert_eq!(
            new_recipients(&draft("jane@example.com", None), &[]),
            vec!["jane@example.com".to_string()]
        );
        assert_eq!(
            new_recipients(&draft("jane@example.com", Some("t1")), &[]),
            vec!["jane@example.com".to_string()]
        );
    }

    #[test]
    fn intent_round_trips_through_metadata_and_rejects_junk() {
        let value = draft("jane@example.com", None);
        let metadata = send_metadata(&value, true, &None, &[]);
        let intent = send_intent_from_metadata(&metadata).unwrap();
        assert_eq!(intent.draft_id, "d1");
        assert_eq!(intent.revision, 3);
        assert!(intent.archive_on_send);
        assert!(intent.schedule.is_none());
        assert!(send_intent_from_metadata(&serde_json::json!("junk")).is_none());
        assert!(send_intent_from_metadata(&serde_json::json!({"draftId": "x"})).is_none());
        // Malformed variants the typed parser must refuse (voided),
        // where the old field readers also refused or defaulted.
        for malformed in [
            serde_json::json!({"draftId": "  ", "revision": 1}),
            serde_json::json!({"draftId": "d1", "revision": "1"}),
            serde_json::json!({"draftId": "d1", "revision": 1, "schedule": {"timeZone": "UTC"}}),
            serde_json::json!({"draftId": "d1", "revision": 1, "archiveOnSend": "yes"}),
        ] {
            assert!(
                send_intent_from_metadata(&malformed).is_none(),
                "{malformed}"
            );
        }
        // A minimal recorded payload (draftId + revision only) still
        // parses, as the old readers accepted it.
        let minimal =
            send_intent_from_metadata(&serde_json::json!({"draftId": "d1", "revision": 7}))
                .unwrap();
        assert_eq!(minimal.revision, 7);
        assert!(!minimal.archive_on_send);
        assert!(minimal.schedule.is_none());
    }

    #[test]
    fn metadata_round_trips_as_the_typed_struct_with_schedule() {
        use super::SendApprovalMetadata;
        let selection = crate::scheduled_send::Selection {
            local_time: "2026-12-28T09:00".to_string(),
            time_zone: "America/New_York".to_string(),
            offset_seconds: Some(-18_000),
        };
        let value = draft("jane@example.com", Some("t1"));
        let metadata = send_metadata(
            &value,
            true,
            &Some(selection),
            &["ops@example.com".to_string()],
        );
        // The writer emits exactly the established JSON keys.
        let object = metadata.as_object().unwrap();
        let mut keys: Vec<&str> = object.keys().map(String::as_str).collect();
        keys.sort_unstable();
        assert_eq!(
            keys,
            vec![
                "archiveOnSend",
                "attachmentNames",
                "bcc",
                "bodyText",
                "bodyTruncated",
                "cc",
                "draftId",
                "from",
                "newRecipients",
                "revision",
                "schedule",
                "scheduleSummary",
                "subject",
                "threadId",
                "to",
            ]
        );
        let parsed: SendApprovalMetadata = serde_json::from_value(metadata.clone()).unwrap();
        assert_eq!(parsed.draft_id, "d1");
        assert_eq!(parsed.revision, 3);
        assert_eq!(parsed.from, "you@example.com");
        assert_eq!(parsed.to, "jane@example.com");
        assert_eq!(parsed.subject, "Hi");
        assert_eq!(parsed.body_text, "hello");
        assert!(parsed.archive_on_send);
        assert_eq!(parsed.new_recipients, vec!["ops@example.com".to_string()]);
        assert_eq!(parsed.thread_id.as_deref(), Some("t1"));
        assert_eq!(
            parsed.schedule_summary.as_deref(),
            Some("Scheduled for 2026-12-28T09:00 (America/New_York)")
        );
        let schedule = parsed.schedule.expect("schedule");
        assert_eq!(schedule.local_time, "2026-12-28T09:00");
        assert_eq!(schedule.time_zone, "America/New_York");
        assert_eq!(schedule.offset_seconds, Some(-18_000));
        let intent = send_intent_from_metadata(&metadata).unwrap();
        let scheduled = intent.schedule.expect("intent schedule");
        assert_eq!(scheduled.local_time, "2026-12-28T09:00");
        assert_eq!(scheduled.time_zone, "America/New_York");
        assert_eq!(scheduled.offset_seconds, Some(-18_000));
    }

    #[test]
    fn metadata_carries_the_message_and_truncates_bodies() {
        let mut value = draft("jane@example.com", None);
        value.body = "x".repeat(20_001);
        let metadata = send_metadata(&value, false, &None, &[]);
        assert_eq!(
            metadata["bodyText"].as_str().unwrap().chars().count(),
            20_000
        );
        assert_eq!(metadata["bodyTruncated"], true);
        assert_eq!(metadata["from"], "you@example.com");
        let request = send_request(
            "Cursor",
            "1.0",
            "session-1",
            Some("send_draft"),
            &value,
            false,
            &None,
            &[],
        )
        .unwrap();
        assert_eq!(request.kind, crate::mcp::approval::ApprovalKind::Send);
        assert_eq!(request.title, "Send approval");
        assert!(request.description.contains("jane@example.com"));
    }

    // ---- staged send_for_review dispatch ------------------------------------

    use super::ToolReturn;
    use crate::db::mcp::{McpAccessLevel, McpActivityOutcome, McpSettings, VerifiedMcpToken};
    use crate::db::mcp_proposals::{
        ListMcpProposalsFilter, McpProposalKind, McpProposalState, NewMcpProposal,
    };
    use crate::db::Database;
    use crate::mcp::host::{SessionAuth, ToolContext};
    use crate::runtime_events::BroadcastEventSink;
    use rmcp::model::ContentBlock;
    use std::collections::BTreeSet;
    use std::sync::{Arc, RwLock};

    const YOU: &str = "you@example.com";
    const HIDDEN_ACCOUNT: &str = "hidden@example.com";

    struct Harness {
        database: Arc<Database>,
        context: ToolContext,
        receiver: tokio::sync::broadcast::Receiver<crate::runtime_events::RuntimeEvent>,
    }

    fn token_auth(access: McpAccessLevel) -> SessionAuth {
        SessionAuth::Token(VerifiedMcpToken {
            id: "tok-1".into(),
            label: "worker".into(),
            access_level: access,
            visible_accounts: None,
        })
    }

    fn harness(
        access: McpAccessLevel,
        auth: SessionAuth,
        visible: Option<BTreeSet<String>>,
    ) -> Harness {
        let database = Arc::new(Database::open_memory());
        database.adopt_account(YOU).unwrap();
        database.adopt_account(HIDDEN_ACCOUNT).unwrap();
        let sink = Arc::new(BroadcastEventSink::new());
        let receiver = sink.subscribe();
        let correspondence = crate::correspondence::Correspondence {
            sending_identity: Arc::new(|_| Ok(YOU.to_string())),
            database: database.clone(),
            accounts: Arc::new(tokio::sync::Mutex::new(std::collections::HashMap::new())),
            root: std::env::temp_dir(),
            gate: Arc::new(tokio::sync::RwLock::new(())),
            edits: Arc::new(tokio::sync::Mutex::new(())),
            scheduling: Arc::new(tokio::sync::Mutex::new(())),
            draft_pushes: Arc::new(tokio::sync::Mutex::new(())),
            draft_events: Arc::new(|_| {}),
            draft_pull_requested: Arc::new(std::sync::atomic::AtomicBool::new(false)),
        };
        let settings = McpSettings {
            enabled: true,
            access_level: access,
            visible_accounts: visible,
            ..Default::default()
        };
        let context = ToolContext {
            database: database.clone(),
            correspondence,
            auth_config: crate::auth::AuthConfig::default(),
            recording: None,
            events: Some(sink),
            replicated_sync: None,
            settings: Arc::new(RwLock::new(settings)),
            client_name: Arc::new(RwLock::new("Test Client".to_string())),
            client_version: Arc::new(RwLock::new("1.0".to_string())),
            session_id: "send-test-session".to_string(),
            approvals: Arc::new(crate::mcp::approval::ApprovalRegistry::new()),
            tool_call_permits: Arc::new(tokio::sync::Semaphore::new(
                crate::mcp::policy::MAX_CONCURRENT_TOOL_CALLS,
            )),
            session_auth: Arc::new(RwLock::new(auth)),
        };
        Harness {
            database,
            context,
            receiver,
        }
    }

    fn seed_draft(database: &Database, id: &str, account: &str, to: &str) -> i64 {
        let mut seeded = Draft {
            id: id.into(),
            revision: 1,
            account: account.into(),
            from: None,
            sign: None,
            mode: "new".into(),
            source_id: None,
            thread_id: None,
            reply_id: None,
            references: vec![],
            to: to.into(),
            cc: String::new(),
            bcc: String::new(),
            subject: "Hi".into(),
            body: "hello".into(),
            body_html: String::new(),
            signature: None,
            forwarded_content: None,
            forwarded_edit: None,
            follow_up_task_id: None,
            completes_task_id: None,
            offered_times: vec![],
            attachments: vec![],
            updated_at: 1,
            server_draft: None,
        };
        database.insert_draft(&mut seeded).unwrap();
        seeded.revision
    }

    async fn call(context: &ToolContext, name: &str, args: serde_json::Value) -> ToolReturn {
        let object = args.as_object().cloned().expect("args object");
        super::dispatch(context, name, Some(object)).await
    }

    fn structured<T: serde::de::DeserializeOwned>(ret: &ToolReturn) -> T {
        let value = ret
            .result
            .structured_content
            .clone()
            .expect("structured content");
        serde_json::from_value(value).expect("decode structured content")
    }

    fn error_text(ret: &ToolReturn) -> String {
        ret.result
            .content
            .iter()
            .next()
            .map(|block| match block {
                ContentBlock::Text(text) => text.text.clone(),
                other => format!("{other:?}"),
            })
            .unwrap_or_default()
    }

    fn pending_proposals(database: &Database) -> Vec<crate::db::mcp_proposals::McpProposal> {
        database
            .list_mcp_proposals(&ListMcpProposalsFilter {
                state: "pending".into(),
                account_ids: None,
                limit: 50,
                offset: 0,
            })
            .unwrap()
    }

    #[tokio::test]
    async fn headless_token_stages_send_for_review() {
        let mut harness = harness(
            McpAccessLevel::ReadOrganizeSend,
            token_auth(McpAccessLevel::ReadOrganize),
            None,
        );
        let revision = seed_draft(&harness.database, "d-stage", YOU, "friend@example.com");

        let ret = call(
            &harness.context,
            "send_draft",
            serde_json::json!({
                "draftId": "d-stage",
                "expectedRevision": revision,
                "stageForReview": true,
                "reason": "please review",
            }),
        )
        .await;
        assert_eq!(ret.result.is_error, Some(false), "{}", error_text(&ret));
        assert_eq!(ret.outcome, McpActivityOutcome::Ok);
        let out: crate::mcp::schema::SendDraftOut = structured(&ret);
        assert_eq!(out.status, "staged_for_review");
        assert!(out.proposal_id.is_some());
        assert_eq!(out.approval_id, out.proposal_id);
        assert!(out.outbox_id.is_none());
        assert_eq!(out.draft_id, "d-stage");
        assert!(
            harness.database.outbox().unwrap().is_empty(),
            "staging queues nothing"
        );
        assert!(harness.context.approvals.pending().is_empty());

        let proposal_id = out.proposal_id.clone().expect("proposal id");
        let stored = harness
            .database
            .get_mcp_proposal(&proposal_id)
            .unwrap()
            .expect("stored proposal");
        assert_eq!(stored.kind, McpProposalKind::SendDraft);
        assert_eq!(stored.state, McpProposalState::Pending);
        assert_eq!(stored.account_id, YOU);
        assert_eq!(stored.token_id.as_deref(), Some("tok-1"));
        assert_eq!(stored.token_label.as_deref(), Some("worker"));
        assert_eq!(stored.reason.as_deref(), Some("please review"));
        assert_eq!(stored.payload_json["draftId"], "d-stage");
        assert_eq!(stored.payload_json["revision"], revision);
        assert_eq!(stored.title, "Send approval");

        match harness.receiver.try_recv() {
            Ok(event) => assert_eq!(event.event, "mcp-proposals-changed"),
            Err(error) => panic!("expected a proposals-changed event: {error}"),
        }
    }

    #[tokio::test]
    async fn staging_validates_revision_and_reason() {
        let harness = harness(
            McpAccessLevel::ReadOrganizeSend,
            token_auth(McpAccessLevel::ReadOrganize),
            None,
        );
        let revision = seed_draft(&harness.database, "d-check", YOU, "friend@example.com");

        let stale = call(
            &harness.context,
            "send_draft",
            serde_json::json!({
                "draftId": "d-check",
                "expectedRevision": revision + 1,
                "stageForReview": true,
            }),
        )
        .await;
        assert_eq!(stale.result.is_error, Some(true));
        assert_eq!(stale.outcome, McpActivityOutcome::Refused);

        let long_reason = "r".repeat(crate::mcp::policy::MAX_PROPOSAL_REASON_CHARS + 1);
        let refused = call(
            &harness.context,
            "send_draft",
            serde_json::json!({
                "draftId": "d-check",
                "expectedRevision": revision,
                "stageForReview": true,
                "reason": long_reason,
            }),
        )
        .await;
        assert_eq!(refused.result.is_error, Some(true));
        assert!(error_text(&refused).contains("reason is over"));
        assert!(
            pending_proposals(&harness.database).is_empty(),
            "refused staging stores nothing"
        );
    }

    #[tokio::test]
    async fn read_only_token_cannot_stage_send() {
        let harness = harness(
            McpAccessLevel::ReadOnly,
            token_auth(McpAccessLevel::ReadOnly),
            None,
        );
        let revision = seed_draft(&harness.database, "d-ro", YOU, "friend@example.com");
        let ret = call(
            &harness.context,
            "send_draft",
            serde_json::json!({
                "draftId": "d-ro",
                "expectedRevision": revision,
                "stageForReview": true,
            }),
        )
        .await;
        assert_eq!(ret.result.is_error, Some(true));
        assert_eq!(ret.outcome, McpActivityOutcome::Refused);
        assert!(pending_proposals(&harness.database).is_empty());
    }

    #[tokio::test]
    async fn unstaged_headless_send_keeps_refusal_with_stage_hint() {
        let harness = harness(
            McpAccessLevel::ReadOrganizeSend,
            SessionAuth::Interactive,
            None,
        );
        let revision = seed_draft(&harness.database, "d-live", YOU, "friend@example.com");
        for args in [
            serde_json::json!({ "draftId": "d-live", "expectedRevision": revision }),
            serde_json::json!({
                "draftId": "d-live",
                "expectedRevision": revision,
                "stageForReview": false,
            }),
        ] {
            let ret = call(&harness.context, "send_draft", args).await;
            assert_eq!(ret.result.is_error, Some(true));
            let text = error_text(&ret);
            assert!(
                text.contains("requires interactive approval in the ThreeStrands desktop app"),
                "{text}"
            );
            assert!(text.contains("stageForReview: true"), "{text}");
            assert_eq!(ret.outcome, McpActivityOutcome::Refused);
        }
        assert!(pending_proposals(&harness.database).is_empty());
        assert!(harness.context.approvals.pending().is_empty());
        assert!(harness.database.outbox().unwrap().is_empty());
    }

    #[tokio::test]
    async fn unstaged_token_send_gives_stage_hint_and_read_only_token_gets_access_refusal() {
        for server_level in [
            McpAccessLevel::ReadOrganize,
            McpAccessLevel::ReadOrganizeSend,
        ] {
            let harness = harness(server_level, token_auth(McpAccessLevel::ReadOrganize), None);
            let revision = seed_draft(&harness.database, "d-tok", YOU, "friend@example.com");
            let ret = call(
                &harness.context,
                "send_draft",
                serde_json::json!({
                    "draftId": "d-tok",
                    "expectedRevision": revision,
                }),
            )
            .await;
            assert_eq!(ret.result.is_error, Some(true));
            assert_eq!(ret.outcome, McpActivityOutcome::Refused);
            let text = error_text(&ret);
            assert!(
                text.contains("requires interactive approval in the ThreeStrands desktop app"),
                "{text}"
            );
            assert!(text.contains("stageForReview: true"), "{text}");
            assert!(pending_proposals(&harness.database).is_empty());
        }

        let ro = harness(
            McpAccessLevel::ReadOrganizeSend,
            token_auth(McpAccessLevel::ReadOnly),
            None,
        );
        let revision = seed_draft(&ro.database, "d-tok-ro", YOU, "friend@example.com");
        let ret = call(
            &ro.context,
            "send_draft",
            serde_json::json!({
                "draftId": "d-tok-ro",
                "expectedRevision": revision,
            }),
        )
        .await;
        assert_eq!(ret.result.is_error, Some(true));
        assert_eq!(ret.outcome, McpActivityOutcome::Refused);
        let text = error_text(&ret);
        assert!(
            text.contains("this access token is capped at read_only"),
            "{text}"
        );
    }

    #[tokio::test]
    async fn staged_send_status_and_cancel_fall_back_to_the_proposal() {
        let mut harness = harness(
            McpAccessLevel::ReadOrganizeSend,
            SessionAuth::Interactive,
            None,
        );
        let revision = seed_draft(&harness.database, "d-fallback", YOU, "friend@example.com");
        let staged: crate::mcp::schema::SendDraftOut = structured(
            &call(
                &harness.context,
                "send_draft",
                serde_json::json!({
                    "draftId": "d-fallback",
                    "expectedRevision": revision,
                    "stageForReview": true,
                }),
            )
            .await,
        );
        let proposal_id = staged.proposal_id.clone().expect("proposal id");

        let status: crate::mcp::schema::GetSendStatusOut = structured(
            &call(
                &harness.context,
                "get_send_status",
                serde_json::json!({ "approvalId": proposal_id }),
            )
            .await,
        );
        assert_eq!(status.status, "awaiting_approval");
        assert_eq!(status.draft_id.as_deref(), Some("d-fallback"));
        assert!(status.outbox_id.is_none());

        let canceled: crate::mcp::schema::CancelSendOut = structured(
            &call(
                &harness.context,
                "cancel_send",
                serde_json::json!({ "approvalId": proposal_id }),
            )
            .await,
        );
        assert_eq!(canceled.status, "canceled");
        assert_eq!(canceled.draft_id.as_deref(), Some("d-fallback"));
        // The staging event arrives first; drain it, then the cancel.
        let mut saw_cancel_event = false;
        for _ in 0..4 {
            match harness.receiver.try_recv() {
                Ok(_event) => saw_cancel_event = true,
                Err(_) => break,
            }
        }
        assert!(saw_cancel_event, "cancel emits proposals-changed");
        assert_eq!(
            harness
                .database
                .get_mcp_proposal(&proposal_id)
                .unwrap()
                .unwrap()
                .state,
            McpProposalState::Canceled
        );

        let after: crate::mcp::schema::GetSendStatusOut = structured(
            &call(
                &harness.context,
                "get_send_status",
                serde_json::json!({ "approvalId": proposal_id }),
            )
            .await,
        );
        assert_eq!(after.status, "canceled");
    }

    #[tokio::test]
    async fn staged_fallback_hides_other_kinds_and_hidden_accounts() {
        let visible: BTreeSet<String> = [YOU.to_string()].into_iter().collect();
        let harness = harness(
            McpAccessLevel::ReadOrganizeSend,
            SessionAuth::Interactive,
            Some(visible),
        );
        let seed_payload = serde_json::json!({ "draftId": "d-x", "revision": 1 });
        let calendar = harness
            .database
            .create_mcp_proposal(&NewMcpProposal {
                kind: McpProposalKind::CalendarCreate,
                account_id: YOU.into(),
                client_name: "Test Client".into(),
                client_version: "1.0".into(),
                token_id: None,
                token_label: None,
                title: "Invite".into(),
                summary: "A staged invitation".into(),
                reason: None,
                payload_json: seed_payload.clone(),
            })
            .unwrap();
        let hidden_send = harness
            .database
            .create_mcp_proposal(&NewMcpProposal {
                kind: McpProposalKind::SendDraft,
                account_id: HIDDEN_ACCOUNT.into(),
                client_name: "Test Client".into(),
                client_version: "1.0".into(),
                token_id: None,
                token_label: None,
                title: "Send approval".into(),
                summary: "A staged send".into(),
                reason: None,
                payload_json: seed_payload,
            })
            .unwrap();

        let missing_status = call(
            &harness.context,
            "get_send_status",
            serde_json::json!({ "approvalId": "does-not-exist" }),
        )
        .await;
        for id in [&calendar.id, &hidden_send.id] {
            let ret = call(
                &harness.context,
                "get_send_status",
                serde_json::json!({ "approvalId": id }),
            )
            .await;
            assert_eq!(ret.result.is_error, Some(true));
            assert_eq!(error_text(&ret), error_text(&missing_status));
        }

        let missing_cancel = call(
            &harness.context,
            "cancel_send",
            serde_json::json!({ "approvalId": "does-not-exist" }),
        )
        .await;
        for id in [&calendar.id, &hidden_send.id] {
            let ret = call(
                &harness.context,
                "cancel_send",
                serde_json::json!({ "approvalId": id }),
            )
            .await;
            assert_eq!(ret.result.is_error, Some(true));
            assert_eq!(error_text(&ret), error_text(&missing_cancel));
        }
        // Neither fallback attempt touched the stored rows.
        assert_eq!(
            harness
                .database
                .get_mcp_proposal(&calendar.id)
                .unwrap()
                .unwrap()
                .state,
            McpProposalState::Pending
        );
        assert_eq!(
            harness
                .database
                .get_mcp_proposal(&hidden_send.id)
                .unwrap()
                .unwrap()
                .state,
            McpProposalState::Pending
        );
    }

    #[tokio::test]
    async fn token_read_organize_can_poll_and_cancel_staged_send_but_not_live_outbox() {
        let harness = harness(
            McpAccessLevel::ReadOrganize,
            token_auth(McpAccessLevel::ReadOrganize),
            None,
        );
        let revision = seed_draft(&harness.database, "d-token", YOU, "friend@example.com");
        let staged: crate::mcp::schema::SendDraftOut = structured(
            &call(
                &harness.context,
                "send_draft",
                serde_json::json!({
                    "draftId": "d-token",
                    "expectedRevision": revision,
                    "stageForReview": true,
                }),
            )
            .await,
        );
        let proposal_id = staged.proposal_id.expect("proposal id");
        assert_eq!(staged.approval_id.as_deref(), Some(proposal_id.as_str()));

        // Polling and canceling the staged proposal succeed at ReadOrganize.
        let status: crate::mcp::schema::GetSendStatusOut = structured(
            &call(
                &harness.context,
                "get_send_status",
                serde_json::json!({ "approvalId": proposal_id }),
            )
            .await,
        );
        assert_eq!(status.status, "awaiting_approval");
        assert_eq!(status.draft_id.as_deref(), Some("d-token"));

        // Direct outbox access still requires ReadOrganizeSend.
        let outbox_status = call(
            &harness.context,
            "get_send_status",
            serde_json::json!({ "outboxId": "outbox-live" }),
        )
        .await;
        assert_eq!(outbox_status.result.is_error, Some(true));
        let outbox_cancel = call(
            &harness.context,
            "cancel_send",
            serde_json::json!({ "outboxId": "outbox-live" }),
        )
        .await;
        assert_eq!(outbox_cancel.result.is_error, Some(true));

        let canceled: crate::mcp::schema::CancelSendOut = structured(
            &call(
                &harness.context,
                "cancel_send",
                serde_json::json!({ "approvalId": proposal_id }),
            )
            .await,
        );
        assert_eq!(canceled.status, "canceled");

        let after: crate::mcp::schema::GetSendStatusOut = structured(
            &call(
                &harness.context,
                "get_send_status",
                serde_json::json!({ "approvalId": proposal_id }),
            )
            .await,
        );
        assert_eq!(after.status, "canceled");

        // ReadOnly cannot call get_send_status or cancel_send at all.
        let read_only = harness_with_auth_read_only();
        let ro_status = call(
            &read_only.context,
            "get_send_status",
            serde_json::json!({ "approvalId": proposal_id }),
        )
        .await;
        assert_eq!(ro_status.result.is_error, Some(true));
        let ro_cancel = call(
            &read_only.context,
            "cancel_send",
            serde_json::json!({ "approvalId": proposal_id }),
        )
        .await;
        assert_eq!(ro_cancel.result.is_error, Some(true));
    }

    fn harness_with_auth_read_only() -> Harness {
        harness(
            McpAccessLevel::ReadOnly,
            token_auth(McpAccessLevel::ReadOnly),
            None,
        )
    }

    #[tokio::test]
    async fn execute_send_classifies_missing_conflict_and_operational_errors() {
        use super::{execute_send, SendError, SendIntent};

        let harness = harness(
            McpAccessLevel::ReadOrganizeSend,
            SessionAuth::Interactive,
            None,
        );

        // Missing draft -> Voided (via typed NotFound("Draft"), not prose matching).
        let missing = execute_send(
            &harness.context.correspondence,
            &SendIntent {
                draft_id: "does-not-exist".into(),
                revision: 1,
                archive_on_send: false,
                schedule: None,
            },
        )
        .await;
        assert!(matches!(missing, Err(SendError::Voided(_))), "{missing:?}");

        // Valid draft whose account has no connected provider -> Failed (not Voided).
        let revision = seed_draft(&harness.database, "d-no-conn", YOU, "friend@example.com");
        let disconnected = execute_send(
            &harness.context.correspondence,
            &SendIntent {
                draft_id: "d-no-conn".into(),
                revision,
                archive_on_send: false,
                schedule: None,
            },
        )
        .await;
        assert!(
            matches!(disconnected, Err(SendError::Failed(_))),
            "{disconnected:?}"
        );

        // Stale revision when queueing -> Voided (via revision check before queue).
        let stale = execute_send(
            &harness.context.correspondence,
            &SendIntent {
                draft_id: "d-no-conn".into(),
                revision: revision + 1,
                archive_on_send: false,
                schedule: None,
            },
        )
        .await;
        assert!(matches!(stale, Err(SendError::Voided(_))), "{stale:?}");
    }

    #[tokio::test]
    async fn send_draft_missing_draft_is_refused_and_cancel_non_cancelable_is_refused() {
        let harness = harness(
            McpAccessLevel::ReadOrganizeSend,
            SessionAuth::Interactive,
            None,
        );

        // Missing draft in send_draft (staged) must refuse via NotFound("Draft").
        let missing = call(
            &harness.context,
            "send_draft",
            serde_json::json!({
                "draftId": "missing-draft",
                "expectedRevision": 1,
                "stageForReview": true,
            }),
        )
        .await;
        assert_eq!(missing.result.is_error, Some(true));
        assert_eq!(missing.outcome, McpActivityOutcome::Refused);
        assert!(
            error_text(&missing).contains("draft not found"),
            "{}",
            error_text(&missing)
        );

        // Canceling an outbox item already in `sent` or `sending` refuses via Validation.
        let revision = seed_draft(&harness.database, "d-cancel", YOU, "friend@example.com");
        let draft = harness.database.draft("d-cancel").unwrap();
        let queued_item = crate::correspondence::OutboxItem {
            id: "outbox-sent-1".into(),
            draft,
            state: "sent".into(),
            deadline: 0,
            error: None,
            provider_id: None,
            last_attempt_at: None,
            archive_on_send: false,
            schedule: None,
            sent_copy: None,
        };
        harness
            .database
            .insert_queued_send(&queued_item, revision, b"raw")
            .unwrap();
        for state in ["sent", "sending"] {
            harness
                .database
                .test_connection()
                .unwrap()
                .execute(
                    "UPDATE outbox_messages SET state = ?2 WHERE id = ?1",
                    rusqlite::params!["outbox-sent-1", state],
                )
                .unwrap();
            let ret = call(
                &harness.context,
                "cancel_send",
                serde_json::json!({ "outboxId": "outbox-sent-1" }),
            )
            .await;
            assert_eq!(ret.result.is_error, Some(true), "state={state}");
            assert_eq!(
                ret.outcome,
                McpActivityOutcome::Refused,
                "expected Refused for state={state}, got {:?}: {}",
                ret.outcome,
                error_text(&ret)
            );
        }
    }
}
