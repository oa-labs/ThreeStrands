//! Stage 3: sending (`docs/mcp-server-design.md`, "Send approval" and the
//! Stage 3 table). `send_draft` never queues mail by itself: it validates
//! the draft and opens the approval sheet, and the send itself is carried
//! out when the decision arrives — by `mcp_resolve_approval` in
//! `commands::mcp` for a late decision, and by the waiting tool call
//! otherwise. Both paths go through the existing Correspondence
//! `Queue`/`Schedule` requests, so the 10-second undo window,
//! archive-on-send, and reconciliation behave as for a user send. No
//! outbox row exists until **Send** is pressed.

use super::{check_id, fail, ok, parse, send_access_ok, ToolReturn};
use crate::correspondence::{Correspondence, Draft, OutboxItem, Request};
use crate::db::mcp::McpActivityOutcome;
use crate::mcp::approval::{ApprovalKind, ApprovalRequest, SendCompletion};
use crate::mcp::host::ToolContext;
use crate::mcp::policy;
use crate::mcp::schema::{
    CancelSendIn, CancelSendOut, GetSendStatusIn, GetSendStatusOut, ScheduleSelection, SendDraftIn,
    SendDraftOut,
};
use rmcp::model::{JsonObject, Tool, ToolAnnotations};

/// Status vocabulary shared by `send_draft` and `get_send_status`.
const STATUS_AWAITING: &str = "awaiting_approval";
const STATUS_DECLINED: &str = "declined";
const STATUS_EDITED: &str = "edited_by_user";
const STATUS_VOIDED: &str = "voided";
const STATUS_FAILED: &str = "failed";

// ---- definitions -----------------------------------------------------------

pub fn tool_definitions() -> Vec<Tool> {
    vec![
        define_send_draft(),
        define_get_send_status(),
        define_cancel_send(),
    ]
}

const KNOWN_TOOLS: &[&str] = &["send_draft", "get_send_status", "cancel_send"];

pub fn is_known_tool(name: &str) -> bool {
    KNOWN_TOOLS.contains(&name)
}

fn define_send_draft() -> Tool {
    Tool::new(
        "send_draft",
        "Request a send of a draft, optionally scheduled or with archive-on-send. Nothing is queued until the user presses Send in ThreeStrands' approval sheet; a decline, an edit in the composer, or a timeout leaves the outbox empty. On timeout the sheet stays open and the result is `awaiting_approval` with an approval id for `get_send_status`.",
        std::sync::Arc::new(obj_schema(
            serde_json::json!({
                "draftId": { "type": "string" },
                "expectedRevision": { "type": "integer" },
                "archiveOnSend": { "type": "boolean" },
                "schedule": {
                    "type": "object",
                    "properties": {
                        "localTime": { "type": "string" },
                        "timeZone": { "type": "string" },
                        "offsetSeconds": { "type": "integer" },
                    },
                    "required": ["localTime", "timeZone"],
                },
            }),
            &["draftId", "expectedRevision"],
        )),
    )
    .with_raw_output_schema(std::sync::Arc::new(obj_schema(
        serde_json::json!({
            "status": { "type": "string" },
            "approvalId": { "type": ["string", "null"] },
            "outboxId": { "type": ["string", "null"] },
            "draftId": { "type": "string" },
        }),
        &["status", "approvalId", "outboxId", "draftId"],
    )))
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
        std::sync::Arc::new(obj_schema(
            serde_json::json!({
                "approvalId": { "type": "string" },
                "outboxId": { "type": "string" },
            }),
            &[],
        )),
    )
    .with_raw_output_schema(std::sync::Arc::new(obj_schema(
        serde_json::json!({
            "status": { "type": "string" },
            "approvalId": { "type": ["string", "null"] },
            "outboxId": { "type": ["string", "null"] },
            "draftId": { "type": ["string", "null"] },
            "detail": { "type": ["string", "null"] },
        }),
        &["status", "approvalId", "outboxId", "draftId", "detail"],
    )))
    .with_annotations(super::read_annotations(false))
}

fn define_cancel_send() -> Tool {
    Tool::new(
        "cancel_send",
        "Cancel a queued or scheduled send during the undo window, restoring the draft; or cancel a still-pending send approval. Once delivery has started the send can no longer be canceled.",
        std::sync::Arc::new(obj_schema(
            serde_json::json!({
                "approvalId": { "type": "string" },
                "outboxId": { "type": "string" },
            }),
            &[],
        )),
    )
    .with_raw_output_schema(std::sync::Arc::new(obj_schema(
        serde_json::json!({
            "status": { "type": "string" },
            "outboxId": { "type": ["string", "null"] },
            "draftId": { "type": ["string", "null"] },
        }),
        &["status", "outboxId", "draftId"],
    )))
    .with_annotations(super::organize_annotations(false, false))
}

fn obj_schema(properties: serde_json::Value, required: &[&str]) -> JsonObject {
    let required: Vec<serde_json::Value> = required
        .iter()
        .map(|name| serde_json::Value::String((*name).to_string()))
        .collect();
    serde_json::Map::from_iter([
        ("type".to_string(), serde_json::json!("object")),
        ("properties".to_string(), properties),
        ("required".to_string(), serde_json::Value::Array(required)),
    ])
}

// ---- shared send helpers ---------------------------------------------------

/// One approved send: which draft revision goes out, through which
/// request. Built by the tool, and rebuilt by the resolve command from
/// the approval's metadata, so both paths queue with the same intent.
#[derive(Debug, Clone)]
pub(crate) struct SendIntent {
    pub draft_id: String,
    pub revision: i64,
    pub archive_on_send: bool,
    pub schedule: Option<crate::scheduled_send::Selection>,
}

/// Rebuilds the intent from the approval's metadata. `None` when the
/// metadata is malformed, which the caller treats as voided: it can
/// never queue.
pub(crate) fn send_intent_from_metadata(metadata: &serde_json::Value) -> Option<SendIntent> {
    let draft_id = metadata.get("draftId")?.as_str()?;
    let revision = metadata.get("revision")?.as_i64()?;
    if draft_id.trim().is_empty() {
        return None;
    }
    let archive_on_send = metadata
        .get("archiveOnSend")
        .and_then(|value| value.as_bool())
        .unwrap_or(false);
    let schedule = match metadata.get("schedule") {
        Some(value) if !value.is_null() => {
            let local_time = value.get("localTime")?.as_str()?;
            let time_zone = value.get("timeZone")?.as_str()?;
            let offset_seconds = value
                .get("offsetSeconds")
                .and_then(|offset| offset.as_i64().map(|offset| offset as i32));
            Some(crate::scheduled_send::Selection {
                local_time: local_time.to_string(),
                time_zone: time_zone.to_string(),
                offset_seconds,
            })
        }
        _ => None,
    };
    Some(SendIntent {
        draft_id: draft_id.to_string(),
        revision,
        archive_on_send,
        schedule,
    })
}

/// Why a queued send did not happen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum SendError {
    /// The draft changed after the approval was created; the approval is
    /// void and nothing was queued.
    Voided(String),
    /// The queue/schedule request itself failed.
    Failed(String),
}

fn is_changed_error(message: &str) -> bool {
    let lower = message.to_ascii_lowercase();
    lower.contains("changed while preparing") || lower.contains("draft is still saving")
}

/// Queues (or schedules) one approved send through Correspondence,
/// re-checking the draft revision first so a draft edited after the
/// approval was created voids it instead of sending a stale revision.
pub(crate) async fn execute_send(
    correspondence: &Correspondence,
    intent: &SendIntent,
) -> Result<OutboxItem, SendError> {
    let value = correspondence
        .request(Request::GetDraft {
            id: intent.draft_id.clone(),
        })
        .await
        .map_err(|message| {
            if message.to_ascii_lowercase().contains("not found") {
                SendError::Voided(format!(
                    "the draft no longer exists; nothing was queued: {message}"
                ))
            } else {
                SendError::Failed(message)
            }
        })?;
    let draft: Draft =
        serde_json::from_value(value).map_err(|error| SendError::Failed(error.to_string()))?;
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
    let request = match &intent.schedule {
        Some(selection) => Request::Schedule {
            id: intent.draft_id.clone(),
            revision: intent.revision,
            selection: selection.clone(),
        },
        None => Request::Queue {
            id: intent.draft_id.clone(),
            revision: intent.revision,
            archive_on_send: intent.archive_on_send,
        },
    };
    let value = correspondence.request(request).await.map_err(|message| {
        if is_changed_error(&message) {
            SendError::Voided("the draft changed while preparing the send".to_string())
        } else {
            SendError::Failed(message)
        }
    })?;
    serde_json::from_value(value).map_err(|error| SendError::Failed(error.to_string()))
}

/// Maps an outbox row's state to the tool's status vocabulary.
pub(crate) fn send_status_for_outbox(state: &str) -> &'static str {
    match state {
        "undo_pending" | "ready" | "sending" => "undo_pending",
        "scheduled" | "overdue" => "scheduled",
        "sent" => "sent",
        "uncertain" | "unverifiable" => "uncertain",
        "canceled" => "canceled",
        _ => "failed",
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
pub(crate) async fn resolve_send_decision(
    correspondence: &Correspondence,
    approvals: &crate::mcp::approval::ApprovalRegistry,
    taken: crate::mcp::approval::TakenApproval,
    decision: crate::mcp::approval::ApprovalDecision,
) -> Result<(), String> {
    use crate::mcp::approval::ApprovalDecision;
    let metadata = &taken.request.metadata;
    let draft_id = metadata
        .get("draftId")
        .and_then(|value| value.as_str())
        .unwrap_or_default()
        .to_string();
    let revision = metadata
        .get("revision")
        .and_then(|value| value.as_i64())
        .unwrap_or(0);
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
        ApprovalDecision::Approved => match send_intent_from_metadata(metadata) {
            None => {
                record(STATUS_VOIDED, None);
                Err("This approval is incomplete; nothing was queued.".to_string())
            }
            Some(intent) => match execute_send(correspondence, &intent).await {
                Ok(item) => {
                    record(send_status_for_outbox(&item.state), Some(item.id.clone()));
                    log::info!(target: "mcp", "approved send queued as {}", item.id);
                    Ok(())
                }
                Err(SendError::Voided(message)) => {
                    record(STATUS_VOIDED, None);
                    Err(message)
                }
                Err(SendError::Failed(message)) => {
                    record(STATUS_FAILED, None);
                    Err(message)
                }
            },
        },
        ApprovalDecision::Declined => {
            record(STATUS_DECLINED, None);
            Ok(())
        }
        ApprovalDecision::EditInComposer => {
            record(STATUS_EDITED, None);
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
pub(crate) fn new_recipients(draft: &Draft, participants: &[String]) -> Vec<String> {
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
pub(crate) fn send_metadata(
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
    serde_json::json!({
        "draftId": draft.id,
        "revision": draft.revision,
        "from": draft.sender_address(),
        "to": draft.to,
        "cc": draft.cc,
        "bcc": draft.bcc,
        "subject": draft.subject,
        "bodyText": body_text,
        "bodyTruncated": truncated,
        "attachmentNames": attachment_names,
        "scheduleSummary": schedule_summary,
        "archiveOnSend": archive_on_send,
        "newRecipients": fresh,
        "threadId": draft.thread_id,
        "schedule": schedule.as_ref().map(|selection| serde_json::json!({
            "localTime": selection.local_time,
            "timeZone": selection.time_zone,
            "offsetSeconds": selection.offset_seconds,
        })),
    })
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
pub(crate) fn send_request(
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
    match name {
        "send_draft" => send_draft(context, arguments).await,
        "get_send_status" => get_send_status(context, arguments).await,
        "cancel_send" => cancel_send(context, arguments).await,
        other => fail(
            format!("unknown tool: {other}"),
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
    let value = context
        .correspondence
        .request(Request::GetDraft {
            id: draft_id.to_string(),
        })
        .await;
    match value {
        Ok(value) => serde_json::from_value(value).map_err(|error| {
            fail(
                format!("draft response failed: {error}"),
                McpActivityOutcome::Error,
                None,
                None,
                Some(draft_id),
            )
        }),
        Err(message) => {
            let not_found = message.to_ascii_lowercase().contains("not found");
            Err(fail(
                if not_found {
                    format!("draft not found: {message}")
                } else {
                    message
                },
                if not_found {
                    McpActivityOutcome::Refused
                } else {
                    McpActivityOutcome::Error
                },
                None,
                None,
                Some(draft_id),
            ))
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
    if let Err(ret) = send_access_ok(context) {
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
    crate::mcp::approval::notify_requested(&context.app_handle, &shown);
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
                        outbox_id: completion.outbox_id,
                        draft_id: completion.draft_id,
                    },
                    McpActivityOutcome::Approved,
                    Some(&draft.id),
                ),
                Some(completion) if completion.status == STATUS_VOIDED => fail(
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
                    status: STATUS_DECLINED.to_string(),
                },
            );
            let draft_id = draft.id.clone();
            ok_with_outcome(
                SendDraftOut {
                    status: STATUS_DECLINED.to_string(),
                    approval_id: Some(shown.id),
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
                    status: STATUS_EDITED.to_string(),
                },
            );
            let draft_id = draft.id.clone();
            ok_with_outcome(
                SendDraftOut {
                    status: STATUS_EDITED.to_string(),
                    approval_id: Some(shown.id),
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
                    status: STATUS_AWAITING.to_string(),
                    approval_id: Some(shown.id),
                    outbox_id: None,
                    draft_id,
                },
                McpActivityOutcome::TimedOut,
                Some(&draft.id),
            )
        }
    }
}

// ---- get_send_status ---------------------------------------------------------

async fn outbox_item(context: &ToolContext, outbox_id: &str) -> Result<OutboxItem, ToolReturn> {
    if let Err(ret) = check_id("outboxId", outbox_id) {
        return Err(ret);
    }
    let value = context.correspondence.request(Request::ListOutbox).await;
    let items: Vec<OutboxItem> = match value {
        Ok(value) => serde_json::from_value(value).map_err(|error| {
            fail(
                format!("outbox response failed: {error}"),
                McpActivityOutcome::Error,
                None,
                None,
                None,
            )
        })?,
        Err(message) => return Err(fail(message, McpActivityOutcome::Error, None, None, None)),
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
    if let Err(ret) = send_access_ok(context) {
        return ret;
    }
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
    let pending = context.approvals.pending();
    if let Some(request) = pending.iter().find(|request| request.id == approval_id) {
        let draft_id = request
            .metadata
            .get("draftId")
            .and_then(|value| value.as_str())
            .map(str::to_string);
        return ok(
            GetSendStatusOut {
                status: STATUS_AWAITING.to_string(),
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
    match context
        .correspondence
        .request(Request::Cancel {
            id: outbox_id.to_string(),
        })
        .await
    {
        Ok(value) => serde_json::from_value(value).map_err(|error| {
            fail(
                format!("cancel response failed: {error}"),
                McpActivityOutcome::Error,
                Some(&account),
                None,
                Some(&item.draft.id),
            )
        }),
        Err(message) => {
            let refusal =
                message.contains("not found") || message.contains("cannot be safely canceled");
            Err(fail(
                message,
                if refusal {
                    McpActivityOutcome::Refused
                } else {
                    McpActivityOutcome::Error
                },
                Some(&account),
                None,
                Some(&item.draft.id),
            ))
        }
    }
}

async fn cancel_send(context: &ToolContext, arguments: Option<JsonObject>) -> ToolReturn {
    if let Err(ret) = send_access_ok(context) {
        return ret;
    }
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
        match cancel_outbox(context, outbox_id).await {
            Ok(draft) => {
                return ok(
                    CancelSendOut {
                        status: "canceled".to_string(),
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
    // A still-pending approval is declined; a decided one with an outbox
    // row cancels that row; anything else was never started here.
    let pending = context.approvals.pending();
    if let Some(request) = pending.iter().find(|request| request.id == approval_id) {
        let draft_id = request
            .metadata
            .get("draftId")
            .and_then(|value| value.as_str())
            .unwrap_or_default()
            .to_string();
        let revision = request
            .metadata
            .get("revision")
            .and_then(|v| v.as_i64())
            .unwrap_or(0);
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
                status: STATUS_DECLINED.to_string(),
            },
        );
        return ok(
            CancelSendOut {
                status: "canceled".to_string(),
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
                            status: "canceled".to_string(),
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
}
