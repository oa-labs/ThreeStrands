//! Stage 4: calendar (`docs/mcp-server-design.md`, Stage 4 table and MCP
//! prompts). `list_events` and `find_availability` read live Google
//! Calendar data through the same shared services the Tauri commands
//! use, so caching and coverage cannot drift.
//!
//! `create_event` and `update_event` invite people by emailing them
//! (`sendUpdates=all`), so a call that would email guests opens the
//! approval sheet first (kind `calendar_invitation`), exactly like a
//! send: the decision path carries the write out once, and the waiting
//! tool call only reports the outcome it recorded. A write with no
//! guests is a private event and needs no approval. `respond_to_event`
//! changes the RSVP without inviting anyone.

use super::{check_id, emit_calendar_changed, fail, ok, parse, ToolReturn, UNTRUSTED_GUARD};
use crate::db::mcp::McpActivityOutcome;
use crate::mcp::approval::{ApprovalKind, ApprovalRequest, CalendarCompletion};
use crate::mcp::host::ToolContext;
use crate::mcp::policy;
use crate::mcp::schema::{
    CalendarEventView, CreateEventIn, CreateEventOut, FindAvailabilityIn, FindAvailabilityOut,
    ListEventsIn, ListEventsOut, RespondToEventIn, RespondToEventOut, UpdateEventIn,
    UpdateEventOut,
};
use rmcp::model::{JsonObject, Tool, ToolAnnotations};

/// Status vocabulary shared by `create_event` and `update_event`.
const STATUS_CREATED: &str = "created";
const STATUS_UPDATED: &str = "updated";
const STATUS_DECLINED: &str = "declined";
const STATUS_AWAITING: &str = "awaiting_approval";
const STATUS_VOIDED: &str = "voided";
const STATUS_FAILED: &str = "failed";

/// Tool names for each approval's metadata.
const TOOL_CREATE: &str = "create_event";
const TOOL_UPDATE: &str = "update_event";

/// RSVP answers `respond_to_event` accepts.
const RESPONSES: &[&str] = &["accepted", "declined", "tentative"];

// ---- definitions -----------------------------------------------------------

pub fn tool_definitions() -> Vec<Tool> {
    vec![
        define_list_events(),
        define_find_availability(),
        define_create_event(),
        define_update_event(),
        define_respond_to_event(),
    ]
}

const KNOWN_TOOLS: &[&str] = &[
    "list_events",
    "find_availability",
    "create_event",
    "update_event",
    "respond_to_event",
];

pub fn is_known_tool(name: &str) -> bool {
    KNOWN_TOOLS.contains(&name)
}

fn define_list_events() -> Tool {
    Tool::new(
        "list_events",
        format!(
            "List calendar events in a time range across every connected calendar account. No calendar account connected gives a clear error instead of an empty list. {UNTRUSTED_GUARD}"
        ),
        std::sync::Arc::new(obj_schema(
            serde_json::json!({
                "timeMin": { "type": "string" },
                "timeMax": { "type": "string" },
                "timeZone": { "type": "string" },
            }),
            &["timeMin", "timeMax", "timeZone"],
        )),
    )
    .with_raw_output_schema(std::sync::Arc::new(obj_schema(
        serde_json::json!({
            "events": { "type": "array", "items": event_schema() },
            "errors": { "type": "array", "items": { "type": "string" } },
        }),
        &["events", "errors"],
    )))
    .with_annotations(super::read_annotations(false))
}

fn define_find_availability() -> Tool {
    Tool::new(
        "find_availability",
        format!(
            "Find free times for the user and the given attendees in a range. Without working windows the usual weekday hours apply (Monday to Friday, 09:00 to 17:00). Reaches Google Calendar, so it needs a connected calendar account and the network. Unchecked calendars are reported, not hidden. {UNTRUSTED_GUARD}"
        ),
        std::sync::Arc::new(obj_schema(
            serde_json::json!({
                "rangeStart": { "type": "string" },
                "rangeEnd": { "type": "string" },
                "timeZone": { "type": "string" },
                "attendees": { "type": "array", "items": { "type": "string" } },
                "durationMinutes": { "type": "integer" },
                "slotIncrementMinutes": { "type": "integer" },
                "driveTimeBufferMinutes": { "type": "integer" },
                "workingWindows": {
                    "type": "array",
                    "items": {
                        "type": "object",
                        "properties": {
                            "weekday": { "type": "integer" },
                            "start": { "type": "string" },
                            "end": { "type": "string" },
                        },
                        "required": ["weekday", "start", "end"],
                    },
                },
                "inPerson": { "type": "boolean" },
            }),
            &["rangeStart", "rangeEnd", "timeZone"],
        )),
    )
    .with_raw_output_schema(std::sync::Arc::new(obj_schema(
        serde_json::json!({
            "candidates": {
                "type": "array",
                "items": {
                    "type": "object",
                    "properties": {
                        "start": { "type": "string" },
                        "end": { "type": "string" },
                        "status": { "type": "string" },
                    },
                },
            },
            "checkedCalendarCount": { "type": "integer" },
            "totalCalendarCount": { "type": "integer" },
            "uncheckedCalendars": { "type": "array", "items": { "type": "string" } },
            "errors": { "type": "array", "items": { "type": "string" } },
        }),
        &[
            "candidates",
            "checkedCalendarCount",
            "totalCalendarCount",
            "uncheckedCalendars",
            "errors",
        ],
    )))
    // Reaches the provider, like the one reading tool that fetches bytes.
    .with_annotations(super::read_annotations(true))
}

fn define_create_event() -> Tool {
    Tool::new(
        "create_event",
        "Create a calendar event. With attendees, nothing is created until the user presses Send Invitation in the approval sheet; a decline creates nothing, and a timeout leaves it awaiting approval. Without attendees it is a private event and is created at once. `calendarId` defaults to the primary calendar.",
        std::sync::Arc::new(obj_schema(
            serde_json::json!({
                "accountId": { "type": "string" },
                "calendarId": { "type": "string" },
                "title": { "type": "string" },
                "start": { "type": "string" },
                "end": { "type": "string" },
                "allDay": { "type": "boolean" },
                "location": { "type": "string" },
                "description": { "type": "string" },
                "attendees": { "type": "array", "items": { "type": "string" } },
            }),
            &["title", "start", "end"],
        )),
    )
    .with_raw_output_schema(std::sync::Arc::new(obj_schema(
        serde_json::json!({
            "status": { "type": "string" },
            "approvalId": { "type": ["string", "null"] },
            "event": { "type": ["object", "null"] },
        }),
        &["status", "approvalId", "event"],
    )))
    .with_annotations(ToolAnnotations::new()
        .read_only(false)
        .destructive(true)
        .idempotent(false)
        .open_world(false))
}

fn define_update_event() -> Tool {
    Tool::new(
        "update_event",
        "Replace an event's editable fields in full: title, time, location, description, and guest list. If guests are on the event or being invited, the user approves the invitation first; a decline changes nothing. An event changed since the approval was opened is voided instead of updated. `calendarId` defaults to the calendar embedded in `eventId`.",
        std::sync::Arc::new(obj_schema(
            serde_json::json!({
                "accountId": { "type": "string" },
                "calendarId": { "type": "string" },
                "eventId": { "type": "string" },
                "title": { "type": "string" },
                "start": { "type": "string" },
                "end": { "type": "string" },
                "allDay": { "type": "boolean" },
                "location": { "type": "string" },
                "description": { "type": "string" },
                "attendees": { "type": "array", "items": { "type": "string" } },
            }),
            &["eventId", "title", "start", "end"],
        )),
    )
    .with_raw_output_schema(std::sync::Arc::new(obj_schema(
        serde_json::json!({
            "status": { "type": "string" },
            "approvalId": { "type": ["string", "null"] },
            "event": { "type": ["object", "null"] },
        }),
        &["status", "approvalId", "event"],
    )))
    .with_annotations(ToolAnnotations::new()
        .read_only(false)
        .destructive(true)
        .idempotent(false)
        .open_world(false))
}

fn define_respond_to_event() -> Tool {
    Tool::new(
        "respond_to_event",
        "Answer an invitation: accept, decline, or tentatively accept. The answer goes to the organizer. `calendarId` defaults to the calendar embedded in `eventId`.",
        std::sync::Arc::new(obj_schema(
            serde_json::json!({
                "accountId": { "type": "string" },
                "calendarId": { "type": "string" },
                "eventId": { "type": "string" },
                "response": { "type": "string" },
            }),
            &["eventId", "response"],
        )),
    )
    .with_raw_output_schema(std::sync::Arc::new(obj_schema(
        serde_json::json!({ "event": event_schema() }),
        &["event"],
    )))
    .with_annotations(super::organize_annotations(true, true))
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

// ---- shared handles and helpers -------------------------------------------

/// Every handle a calendar write needs. The Tauri decision command
/// builds this from `AppState`; the tools build it from their context.
/// A missing app handle (tests) only silences events, never the write.
#[derive(Clone)]
pub(crate) struct CalendarDeps {
    pub auth_config: crate::auth::AuthConfig,
    pub database: std::sync::Arc<crate::db::Database>,
    pub recording: Option<std::sync::Arc<crate::recording::runtime::RecordingRuntime>>,
    pub app_handle: Option<tauri::AppHandle>,
}

impl CalendarDeps {
    fn from_context(context: &ToolContext) -> CalendarDeps {
        CalendarDeps {
            auth_config: context.auth_config.clone(),
            database: context.database.clone(),
            recording: context.recording.clone(),
            app_handle: context.app_handle.clone(),
        }
    }

    fn recording_ref(&self) -> Option<&crate::recording::runtime::RecordingRuntime> {
        self.recording.as_deref()
    }
}

/// One approved invitation: which tool writes, with the request it
/// carries. Built by the tool, and rebuilt by the resolve command from
/// the approval's metadata, so both paths write with the same intent.
#[derive(Debug, Clone)]
pub(crate) enum CalendarIntent {
    Create(crate::models::CreateCalendarEventRequest),
    Update(crate::models::UpdateCalendarEventRequest),
}

/// The event's editable fields as the tool saw them when the approval
/// was opened. The resolve path re-fetches and compares, so an event
/// changed underneath the sheet voids the approval instead of being
/// updated blindly, the way sends re-check the draft revision.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CalendarSnapshot {
    pub title: String,
    pub start: String,
    pub end: String,
    pub all_day: bool,
    pub location: String,
    pub description: String,
    pub attendees: Vec<String>,
}

fn snapshot_of(event: &crate::models::ScheduleEvent) -> CalendarSnapshot {
    CalendarSnapshot {
        title: event.title.clone(),
        start: event.start.clone(),
        end: event.end.clone(),
        all_day: event.all_day,
        location: event.location.clone().unwrap_or_default(),
        description: event.description.clone().unwrap_or_default(),
        attendees: event.attendees.clone(),
    }
}

/// Whether `current` still matches what the approval recorded.
/// Attendees compare as sets: Google's order is not the user's.
fn snapshot_matches(snapshot: &CalendarSnapshot, current: &crate::models::ScheduleEvent) -> bool {
    let mut before = snapshot.attendees.clone();
    before.sort();
    before.dedup();
    let mut now = current.attendees.clone();
    now.sort();
    now.dedup();
    snapshot.title == current.title
        && snapshot.start == current.start
        && snapshot.end == current.end
        && snapshot.all_day == current.all_day
        && snapshot.location == current.location.clone().unwrap_or_default()
        && snapshot.description == current.description.clone().unwrap_or_default()
        && before == now
}

/// Whether a write would email guests: inviting someone now, or
/// removing someone who is already invited. Both go through the sheet.
fn emails_guests(current: &[String], requested: &[String]) -> bool {
    !requested.is_empty() || !current.is_empty()
}

/// The approval sheet's metadata: the requested invitation, without
/// bytes. The snapshot travels with an update so the resolve path can
/// re-check the event before writing. Description text is trimmed to
/// the reading cap for display; the snapshot keeps the exact value.
fn create_metadata(request: &crate::models::CreateCalendarEventRequest) -> serde_json::Value {
    let (description_text, description_truncated) =
        policy::truncate_chars(&request.description, policy::MESSAGE_BODY_CHARS);
    serde_json::json!({
        "tool": TOOL_CREATE,
        "accountId": request.account_id,
        "calendarId": request.calendar_id,
        "title": request.title,
        "start": request.start,
        "end": request.end,
        "allDay": request.all_day,
        "location": request.location,
        "descriptionText": description_text,
        "descriptionTruncated": description_truncated,
        "attendees": request.attendees,
    })
}

fn update_metadata(
    request: &crate::models::UpdateCalendarEventRequest,
    snapshot: &CalendarSnapshot,
) -> serde_json::Value {
    let (description_text, description_truncated) =
        policy::truncate_chars(&request.description, policy::MESSAGE_BODY_CHARS);
    serde_json::json!({
        "tool": TOOL_UPDATE,
        "accountId": request.account_id,
        "calendarId": request.calendar_id,
        "eventId": request.event_id,
        "title": request.title,
        "start": request.start,
        "end": request.end,
        "allDay": request.all_day,
        "location": request.location,
        "descriptionText": description_text,
        "descriptionTruncated": description_truncated,
        "attendees": request.attendees,
        "snapshot": {
            "title": snapshot.title,
            "start": snapshot.start,
            "end": snapshot.end,
            "allDay": snapshot.all_day,
            "location": snapshot.location,
            "description": snapshot.description,
            "attendees": snapshot.attendees,
        },
    })
}

/// Rebuilds the intent from the approval's metadata. `None` when the
/// metadata is malformed, which the caller treats as voided: it can
/// never write.
pub(crate) fn intent_from_metadata(metadata: &serde_json::Value) -> Option<CalendarIntent> {
    fn strings(value: &serde_json::Value, key: &str) -> Option<Vec<String>> {
        value.get(key)?.as_array().map(|items| {
            items
                .iter()
                .filter_map(|item| item.as_str().map(str::to_string))
                .collect()
        })
    }
    fn text(metadata: &serde_json::Value, key: &str) -> Option<String> {
        metadata
            .get(key)
            .and_then(|value| value.as_str())
            .map(str::to_string)
    }
    fn flag(metadata: &serde_json::Value, key: &str) -> bool {
        metadata
            .get(key)
            .and_then(|value| value.as_bool())
            .unwrap_or(false)
    }

    let account_id = text(metadata, "accountId").filter(|id| !id.trim().is_empty())?;
    let calendar_id = text(metadata, "calendarId").filter(|id| !id.trim().is_empty())?;
    match metadata.get("tool").and_then(|value| value.as_str()) {
        Some(TOOL_CREATE) => Some(CalendarIntent::Create(
            crate::models::CreateCalendarEventRequest {
                account_id,
                calendar_id,
                title: text(metadata, "title")?,
                start: text(metadata, "start")?,
                end: text(metadata, "end")?,
                all_day: flag(metadata, "allDay"),
                location: text(metadata, "location").unwrap_or_default(),
                description: text(metadata, "description").unwrap_or_default(),
                attendees: strings(metadata, "attendees")?,
                source_message_id: None,
                source_task_id: None,
                source_plan_key: None,
            },
        )),
        Some(TOOL_UPDATE) => Some(CalendarIntent::Update(
            crate::models::UpdateCalendarEventRequest {
                account_id,
                calendar_id,
                event_id: text(metadata, "eventId")?,
                title: text(metadata, "title")?,
                start: text(metadata, "start")?,
                end: text(metadata, "end")?,
                all_day: flag(metadata, "allDay"),
                location: text(metadata, "location").unwrap_or_default(),
                description: text(metadata, "description").unwrap_or_default(),
                attendees: strings(metadata, "attendees")?,
                scope: crate::models::EventChangeScope::Instance,
            },
        )),
        _ => None,
    }
}

/// The update's snapshot from the approval's metadata. `None` when it
/// is missing or malformed, which the caller treats as voided.
pub(crate) fn snapshot_from_metadata(metadata: &serde_json::Value) -> Option<CalendarSnapshot> {
    let snapshot = metadata.get("snapshot")?;
    let title = snapshot.get("title")?.as_str()?;
    let start = snapshot.get("start")?.as_str()?;
    let end = snapshot.get("end")?.as_str()?;
    let attendees = snapshot.get("attendees")?.as_array().map(|items| {
        items
            .iter()
            .filter_map(|item| item.as_str().map(str::to_string))
            .collect::<Vec<String>>()
    })?;
    Some(CalendarSnapshot {
        title: title.to_string(),
        start: start.to_string(),
        end: end.to_string(),
        all_day: snapshot
            .get("allDay")
            .and_then(|value| value.as_bool())
            .unwrap_or(false),
        location: snapshot
            .get("location")
            .and_then(|value| value.as_str())
            .unwrap_or_default()
            .to_string(),
        description: snapshot
            .get("description")
            .and_then(|value| value.as_str())
            .unwrap_or_default()
            .to_string(),
        attendees,
    })
}

fn title_for(metadata: &serde_json::Value) -> String {
    metadata
        .get("title")
        .and_then(|value| value.as_str())
        .unwrap_or("Untitled event")
        .to_string()
}

/// The invitation approval the sheet shows. The description stays a
/// short summary; the exact invitation lives in the metadata.
fn invitation_request(
    client_name: &str,
    client_version: &str,
    session_id: &str,
    tool_name: Option<&str>,
    metadata: serde_json::Value,
) -> Result<ApprovalRequest, String> {
    let (tool, noun) = match metadata.get("tool").and_then(|value| value.as_str()) {
        Some(TOOL_UPDATE) => (TOOL_UPDATE, "change an event"),
        _ => (TOOL_CREATE, "create an event"),
    };
    let attendees = metadata
        .get("attendees")
        .and_then(|value| value.as_array())
        .map(|items| {
            items
                .iter()
                .filter_map(|item| item.as_str())
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let shown: String = if attendees.is_empty() {
        "(no guests)".to_string()
    } else if attendees.len() <= 10 {
        attendees.join(", ")
    } else {
        format!(
            "{}, and {} more",
            attendees[..10].join(", "),
            attendees.len() - 10
        )
    };
    let _ = tool;
    let title = format!("Send invitation: {}", title_for(&metadata));
    let description = format!("{noun} for guest(s) {shown}.");
    ApprovalRequest::new(
        ApprovalKind::CalendarInvitation,
        client_name,
        client_version,
        session_id,
        tool_name,
        &title,
        &description,
        metadata,
    )
}

fn ok_with_outcome<T: serde::Serialize>(value: T, outcome: McpActivityOutcome) -> ToolReturn {
    ok_with_count(value, outcome, None)
}

fn ok_with_count<T: serde::Serialize>(
    value: T,
    outcome: McpActivityOutcome,
    count: Option<i64>,
) -> ToolReturn {
    let mut ret = ok(value, None, None, None, count);
    ret.outcome = outcome;
    ret
}

fn event_schema() -> serde_json::Value {
    serde_json::json!({
        "type": "object",
        "properties": {
            "id": { "type": "string" },
            "seriesId": { "type": ["string", "null"] },
            "uid": { "type": ["string", "null"] },
            "accountId": { "type": "string" },
            "calendarId": { "type": "string" },
            "title": { "type": "string" },
            "start": { "type": "string" },
            "end": { "type": "string" },
            "allDay": { "type": "boolean" },
            "location": { "type": ["string", "null"] },
            "description": { "type": ["string", "null"] },
            "conferenceUrl": { "type": ["string", "null"] },
            "attendees": { "type": "array", "items": { "type": "string" } },
            "attendeeResponses": { "type": "object" },
            "responseStatus": { "type": ["string", "null"] },
            "canRespond": { "type": "boolean" },
            "canEdit": { "type": "boolean" },
            "eventType": { "type": ["string", "null"] },
        },
    })
}

// ---- decision path --------------------------------------------------------

/// Carries out the sheet's decision on one invitation approval. This is
/// the only place an approved invitation is written: the waiting
/// `create_event`/`update_event` call never writes, it reports what
/// was recorded here. The approval was taken out of the pending set
/// first, so a decision runs once, and its waiters are answered only
/// after the outcome is recorded. **Send Invitation** re-checks the
/// account, the writable calendar, and (for an update) the event
/// itself, so a request or an event that changed after the approval
/// was opened voids it instead of writing. Returns the message the
/// sheet shows when approval wrote nothing.
pub(crate) async fn resolve_calendar_decision(
    deps: &CalendarDeps,
    approvals: &crate::mcp::approval::ApprovalRegistry,
    taken: crate::mcp::approval::TakenApproval,
    decision: crate::mcp::approval::ApprovalDecision,
) -> Result<(), String> {
    use crate::mcp::approval::ApprovalDecision;
    let metadata = &taken.request.metadata;
    let intent = intent_from_metadata(metadata);
    let approval_id = taken.request.id.clone();
    let (tool, account_id, calendar_id) = match &intent {
        Some(CalendarIntent::Create(request)) => (
            TOOL_CREATE,
            request.account_id.clone(),
            request.calendar_id.clone(),
        ),
        Some(CalendarIntent::Update(request)) => (
            TOOL_UPDATE,
            request.account_id.clone(),
            request.calendar_id.clone(),
        ),
        None => ("", String::new(), String::new()),
    };
    let record = |status: &str, event: Option<CalendarEventView>| {
        approvals.record_calendar_completion(
            &approval_id,
            CalendarCompletion {
                tool: tool.to_string(),
                account_id: account_id.clone(),
                calendar_id: calendar_id.clone(),
                event,
                status: status.to_string(),
            },
        );
    };
    let result = match (decision, &intent) {
        (ApprovalDecision::Approved, Some(CalendarIntent::Create(request))) => {
            match crate::commands::calendar::create_calendar_event_with(
                &deps.auth_config,
                &deps.database,
                deps.recording_ref(),
                request.clone(),
            )
            .await
            {
                Ok(event) => {
                    let id = event.id.clone();
                    record(STATUS_CREATED, Some(CalendarEventView::from(event)));
                    log::info!(target: "mcp", "approved invitation created {id}");
                    emit_calendar_changed(&deps.app_handle);
                    Ok(())
                }
                Err(error) => {
                    record(STATUS_FAILED, None);
                    Err(error.to_string())
                }
            }
        }
        (ApprovalDecision::Approved, Some(CalendarIntent::Update(request))) => {
            match snapshot_from_metadata(metadata) {
                None => {
                    record(STATUS_VOIDED, None);
                    Err("This approval is incomplete; nothing was updated.".to_string())
                }
                Some(snapshot) => match fetch_for_snapshot(deps, &snapshot, request).await {
                    Ok(matches) if matches => {
                        match crate::commands::calendar::update_calendar_event_with(
                            &deps.auth_config,
                            &deps.database,
                            deps.recording_ref(),
                            request.clone(),
                        )
                        .await
                        {
                            Ok(event) => {
                                let id = event.id.clone();
                                record(STATUS_UPDATED, Some(CalendarEventView::from(event)));
                                log::info!(target: "mcp", "approved invitation updated {id}");
                                emit_calendar_changed(&deps.app_handle);
                                Ok(())
                            }
                            Err(error) => {
                                record(STATUS_FAILED, None);
                                Err(error.to_string())
                            }
                        }
                    }
                    Ok(_) => {
                        record(STATUS_VOIDED, None);
                        Err(
                            "the event changed after the approval was opened; nothing was updated"
                                .to_string(),
                        )
                    }
                    Err(error) => {
                        record(STATUS_FAILED, None);
                        Err(error)
                    }
                },
            }
        }
        (ApprovalDecision::Approved, None) => {
            record(STATUS_VOIDED, None);
            Err("This approval is incomplete; nothing was written.".to_string())
        }
        (ApprovalDecision::Declined, _) | (ApprovalDecision::EditInComposer, _) => {
            // Edit in Composer is only offered for sends; a stray edit
            // on an invitation sheet can never write, so it reads as a
            // decline here.
            record(STATUS_DECLINED, None);
            Ok(())
        }
    };
    taken.answer(decision);
    result
}

/// Re-fetches the event the approval recorded and reports whether it
/// still matches the snapshot. A missing event, or one this account
/// cannot read, is a failure the sheet shows; only a changed event
/// voids the approval.
async fn fetch_for_snapshot(
    deps: &CalendarDeps,
    snapshot: &CalendarSnapshot,
    request: &crate::models::UpdateCalendarEventRequest,
) -> Result<bool, String> {
    let credential = crate::commands::calendar::resolve_calendar_credential(
        &deps.auth_config,
        &deps.database,
        &request.account_id,
    )
    .map_err(|error| error.to_string())?;
    let current = crate::calendar::fetch_event(
        credential,
        &request.account_id,
        &request.calendar_id,
        &request.event_id,
    )
    .await?;
    Ok(snapshot_matches(snapshot, &current))
}

// ---- dispatch --------------------------------------------------------------

pub async fn dispatch(
    context: &ToolContext,
    name: &str,
    arguments: Option<JsonObject>,
) -> ToolReturn {
    match name {
        "list_events" => list_events(context, arguments).await,
        "find_availability" => find_availability(context, arguments).await,
        "create_event" => create_event(context, arguments).await,
        "update_event" => update_event(context, arguments).await,
        "respond_to_event" => respond_to_event(context, arguments).await,
        other => fail(
            format!("unknown tool: {other}"),
            McpActivityOutcome::Refused,
            None,
            None,
            None,
        ),
    }
}

fn calendar_enabled(context: &ToolContext) -> Result<(), ToolReturn> {
    if context.settings_snapshot().calendar_enabled {
        Ok(())
    } else {
        Err(fail(
            "calendar is turned off in Settings → Connected Assistants",
            McpActivityOutcome::Refused,
            None,
            None,
            None,
        ))
    }
}

fn read_ok(context: &ToolContext) -> Result<(), ToolReturn> {
    context
        .require_access(crate::db::mcp::McpAccessLevel::ReadOnly)
        .map_err(|error| fail(error, McpActivityOutcome::Refused, None, None, None))
}

fn organize_ok(context: &ToolContext) -> Result<(), ToolReturn> {
    context
        .require_access(crate::db::mcp::McpAccessLevel::ReadOrganize)
        .map_err(|error| fail(error, McpActivityOutcome::Refused, None, None, None))
}

fn send_ok(context: &ToolContext) -> Result<(), ToolReturn> {
    context
        .require_access(crate::db::mcp::McpAccessLevel::ReadOrganizeSend)
        .map_err(|error| fail(error, McpActivityOutcome::Refused, None, None, None))
}

fn service_error(error: String, account: Option<&str>) -> ToolReturn {
    fail(error, McpActivityOutcome::Error, account, None, None)
}

fn db_text(error: crate::AppError) -> String {
    error.to_string()
}

/// The connected calendar account a write belongs to. An explicit
/// account must be connected; with none given the call is only
/// unambiguous when one account is connected.
async fn calendar_account(
    context: &ToolContext,
    requested: Option<String>,
) -> Result<String, ToolReturn> {
    let database = context.database.clone();
    let accounts = crate::run_database_task(move || database.list_calendar_accounts())
        .await
        .map_err(|error| service_error(db_text(error), None))?;
    let connected: Vec<String> = accounts
        .into_iter()
        .filter(|account| account.status == "connected")
        .map(|account| account.email)
        .collect();
    match requested {
        Some(account) => {
            check_id("accountId", &account)?;
            if connected.iter().any(|email| email == &account) {
                Ok(account)
            } else {
                Err(fail(
                    "Connect this calendar account in Settings first",
                    McpActivityOutcome::Refused,
                    Some(&account),
                    None,
                    None,
                ))
            }
        }
        None => match connected.len() {
            1 => Ok(connected.into_iter().next().unwrap_or_default()),
            0 => Err(fail(
                "Connect a Google Calendar account in Settings first.",
                McpActivityOutcome::Refused,
                None,
                None,
                None,
            )),
            _ => Err(fail(
                "more than one calendar account is connected; specify accountId",
                McpActivityOutcome::Refused,
                None,
                None,
                None,
            )),
        },
    }
}

/// Whether any connected calendar account with a usable credential
/// exists, for reads that span every account. Returns the first one's
/// email, or the clear error when there is none.
async fn first_usable_account(context: &ToolContext) -> Result<String, ToolReturn> {
    let database = context.database.clone();
    let auth_config = context.auth_config.clone();
    let connected = crate::run_database_task(move || {
        crate::commands::calendar::connected_calendar_accounts(&auth_config, &database)
    })
    .await
    .map_err(|error| service_error(db_text(error), None))?;
    connected
        .into_iter()
        .next()
        .map(|account| account.email)
        .ok_or_else(|| {
            fail(
                "Connect a Google Calendar account in Settings first.",
                McpActivityOutcome::Refused,
                None,
                None,
                None,
            )
        })
}

/// Resolves the calendar a write targets: an explicit one must be
/// non-blank; otherwise the primary (the account address) or the
/// calendar embedded in the event id, mirroring the UI default.
fn target_calendar(
    explicit: Option<String>,
    account: &str,
    event_id: Option<&str>,
) -> Result<String, ToolReturn> {
    match explicit {
        Some(calendar) => {
            check_id("calendarId", &calendar)?;
            Ok(calendar)
        }
        None => match event_id.and_then(|id| id.split_once(':').map(|(calendar, _)| calendar)) {
            Some(calendar) if !calendar.trim().is_empty() => Ok(calendar.to_string()),
            _ => Ok(account.to_string()),
        },
    }
}

/// Enrolls one invitation approval and waits for the sheet. The caller
/// built the metadata; this only raises the request and reports what
/// the decision path recorded, so the waiting call never writes.
/// Returns the approval id plus the outcome to report.
fn account_of(metadata: &serde_json::Value) -> String {
    metadata
        .get("accountId")
        .and_then(|value| value.as_str())
        .unwrap_or_default()
        .to_string()
}

fn calendar_of(metadata: &serde_json::Value) -> String {
    metadata
        .get("calendarId")
        .and_then(|value| value.as_str())
        .unwrap_or_default()
        .to_string()
}

async fn wait_for_invitation(
    context: &ToolContext,
    tool: &'static str,
    metadata: serde_json::Value,
) -> Result<(String, InvitationOutcome), ToolReturn> {
    let client_name = context.client_name_snapshot();
    let client_version = context
        .client_version
        .read()
        .map(|version| version.clone())
        .unwrap_or_else(|_| "unknown".to_string());
    let metadata_for_record = metadata.clone();
    let request = match invitation_request(
        &client_name,
        &client_version,
        &context.session_id,
        Some(tool),
        metadata,
    ) {
        Ok(request) => request,
        Err(error) => return Err(fail(error, McpActivityOutcome::Refused, None, None, None)),
    };
    let (shown, receiver) = match context.approvals.enroll(request) {
        Ok(enrolled) => enrolled,
        Err(error) => return Err(fail(error, McpActivityOutcome::Refused, None, None, None)),
    };
    crate::mcp::approval::notify_requested(&context.app_handle, &shown);
    let approvals = context.approvals.clone();
    let approval_id = shown.id.clone();
    match approvals.wait(receiver).await {
        crate::mcp::approval::ApprovalOutcome::Approved => {
            Ok((approval_id.clone(), InvitationOutcome::Approved))
        }
        crate::mcp::approval::ApprovalOutcome::Declined
        | crate::mcp::approval::ApprovalOutcome::Edited => {
            approvals.record_calendar_completion(
                &approval_id,
                CalendarCompletion {
                    tool: tool.to_string(),
                    account_id: account_of(&metadata_for_record),
                    calendar_id: calendar_of(&metadata_for_record),
                    event: None,
                    status: STATUS_DECLINED.to_string(),
                },
            );
            Ok((approval_id, InvitationOutcome::Declined))
        }
        crate::mcp::approval::ApprovalOutcome::TimedOut => {
            Ok((approval_id, InvitationOutcome::Awaiting))
        }
    }
}

enum InvitationOutcome {
    Approved,
    Declined,
    Awaiting,
}

fn calendar_event_view(event: crate::models::ScheduleEvent) -> CalendarEventView {
    CalendarEventView::from(event)
}

// ---- list_events -----------------------------------------------------------

async fn list_events(context: &ToolContext, arguments: Option<JsonObject>) -> ToolReturn {
    if let Err(ret) = calendar_enabled(context) {
        return ret;
    }
    if let Err(ret) = read_ok(context) {
        return ret;
    }
    let input: ListEventsIn = match parse(arguments) {
        Ok(input) => input,
        Err(ret) => return ret,
    };
    if input.time_zone.trim().is_empty() {
        return fail(
            "timeZone must not be empty",
            McpActivityOutcome::Refused,
            None,
            None,
            None,
        );
    }
    if let Err(error) = policy::check_calendar_range(&input.time_min, &input.time_max) {
        return fail(error, McpActivityOutcome::Refused, None, None, None);
    }
    if let Err(ret) = first_usable_account(context).await {
        return ret;
    }
    let deps = CalendarDeps::from_context(context);
    let result = crate::commands::calendar::fetch_and_cache_schedule(
        &deps.auth_config,
        &deps.database,
        deps.recording_ref(),
        &input.time_min,
        &input.time_max,
        &input.time_zone,
    )
    .await;
    match result {
        Ok(schedule) => {
            let count = schedule.events.len() as i64;
            ok_with_count(
                ListEventsOut {
                    events: schedule
                        .events
                        .into_iter()
                        .map(CalendarEventView::from)
                        .collect(),
                    errors: schedule.errors,
                },
                McpActivityOutcome::Ok,
                Some(count),
            )
        }
        Err(error) => service_error(error.to_string(), None),
    }
}

// ---- find_availability -----------------------------------------------------

// The app's own defaults (`settings.ts`
// `DEFAULT_AVAILABILITY_PREFERENCES`), so a call that omits them
// searches the usual weekday hours.
const DEFAULT_DURATION_MINUTES: u32 = 30;
const DEFAULT_SLOT_INCREMENT_MINUTES: u32 = 15;
const DEFAULT_DRIVE_TIME_BUFFER_MINUTES: u32 = 0;

async fn find_availability(context: &ToolContext, arguments: Option<JsonObject>) -> ToolReturn {
    if let Err(ret) = calendar_enabled(context) {
        return ret;
    }
    if let Err(ret) = read_ok(context) {
        return ret;
    }
    let input: FindAvailabilityIn = match parse(arguments) {
        Ok(input) => input,
        Err(ret) => return ret,
    };
    if input.time_zone.trim().is_empty() {
        return fail(
            "timeZone must not be empty",
            McpActivityOutcome::Refused,
            None,
            None,
            None,
        );
    }
    if let Err(error) = policy::check_calendar_range(&input.range_start, &input.range_end) {
        return fail(error, McpActivityOutcome::Refused, None, None, None);
    }
    let querying_account = match first_usable_account(context).await {
        Ok(account) => account,
        Err(ret) => return ret,
    };
    let mut windows = Vec::new();
    if let Some(windows_in) = &input.working_windows {
        for window in windows_in {
            if !(0..=6).contains(&window.weekday) {
                return fail(
                    "Working-hour weekday must be between 0 and 6",
                    McpActivityOutcome::Refused,
                    None,
                    None,
                    None,
                );
            }
            windows.push(crate::models::AvailabilityWindow {
                weekday: window.weekday as u8,
                start: window.start.clone(),
                end: window.end.clone(),
            });
        }
    } else {
        for weekday in 1..=5u8 {
            windows.push(crate::models::AvailabilityWindow {
                weekday,
                start: "09:00".to_string(),
                end: "17:00".to_string(),
            });
        }
    }
    let minutes = |value: Option<i64>, label: &str| -> Result<u32, ToolReturn> {
        value.unwrap_or(0).try_into().map_err(|_| {
            fail(
                format!("{label} must not be negative"),
                McpActivityOutcome::Refused,
                None,
                None,
                None,
            )
        })
    };
    let duration = match minutes(input.duration_minutes, "durationMinutes") {
        Ok(minutes) if input.duration_minutes.is_some() => minutes,
        Ok(_) => DEFAULT_DURATION_MINUTES,
        Err(ret) => return ret,
    };
    let increment = match minutes(input.slot_increment_minutes, "slotIncrementMinutes") {
        Ok(minutes) if input.slot_increment_minutes.is_some() => minutes,
        Ok(_) => DEFAULT_SLOT_INCREMENT_MINUTES,
        Err(ret) => return ret,
    };
    let buffer = match minutes(input.drive_time_buffer_minutes, "driveTimeBufferMinutes") {
        Ok(minutes) => {
            if input.drive_time_buffer_minutes.is_some() {
                minutes
            } else {
                DEFAULT_DRIVE_TIME_BUFFER_MINUTES
            }
        }
        Err(ret) => return ret,
    };
    let attendees = input.attendees.unwrap_or_default();
    let request = crate::models::FindAvailabilityRequest {
        coworkers: Some(crate::models::CoworkerCalendars {
            account_id: querying_account.clone(),
            emails: attendees,
        }),
        range_start: input.range_start.clone(),
        range_end: input.range_end.clone(),
        preferences: crate::models::AvailabilityPreferences {
            time_zone: input.time_zone.clone(),
            working_windows: windows,
            default_duration_minutes: duration,
            slot_increment_minutes: increment,
            drive_time_buffer_minutes: buffer,
            // The tool takes no notice input; generated slots use the default.
            minimum_notice_minutes: crate::models::DEFAULT_MINIMUM_NOTICE_MINUTES,
            // The tool takes no break or daily-limit input either.
            meeting_break_minutes: 0,
            max_meetings_per_day: 0,
        },
        max_per_day: None,
        flexible_windows: false,
        in_person: input.in_person.unwrap_or(false),
        shown_range_end: None,
        thread_id: None,
        dates: Vec::new(),
        excluded_times: Vec::new(),
    };
    let deps = CalendarDeps::from_context(context);
    let result = crate::commands::calendar::find_availability_with(
        &deps.auth_config,
        &deps.database,
        request,
    )
    .await;
    match result {
        Ok(found) => {
            let count = found.candidates.len() as i64;
            ok_with_count(
                FindAvailabilityOut {
                    candidates: found.candidates.into_iter().map(Into::into).collect(),
                    checked_calendar_count: found.checked_calendar_count,
                    total_calendar_count: found.total_calendar_count,
                    unchecked_calendars: found.unchecked_calendars,
                    errors: found.errors,
                },
                McpActivityOutcome::Ok,
                Some(count),
            )
        }
        Err(error) => service_error(error.to_string(), None),
    }
}

// ---- create_event ----------------------------------------------------------

async fn create_event(context: &ToolContext, arguments: Option<JsonObject>) -> ToolReturn {
    if let Err(ret) = calendar_enabled(context) {
        return ret;
    }
    let input: CreateEventIn = match parse(arguments) {
        Ok(input) => input,
        Err(ret) => return ret,
    };
    let attendees = input.attendees.clone().unwrap_or_default();
    let invites = !attendees.is_empty();
    if invites {
        if let Err(ret) = send_ok(context) {
            return ret;
        }
    } else if let Err(ret) = organize_ok(context) {
        return ret;
    }
    let account = match calendar_account(context, input.account_id.clone()).await {
        Ok(account) => account,
        Err(ret) => return ret,
    };
    let calendar = match target_calendar(input.calendar_id.clone(), &account, None) {
        Ok(calendar) => calendar,
        Err(ret) => return ret,
    };
    let request = crate::models::CreateCalendarEventRequest {
        account_id: account.clone(),
        calendar_id: calendar,
        title: input.title.clone(),
        start: input.start.clone(),
        end: input.end.clone(),
        all_day: input.all_day.unwrap_or(false),
        location: input.location.clone().unwrap_or_default(),
        description: input.description.clone().unwrap_or_default(),
        attendees,
        source_message_id: None,
        source_task_id: None,
        source_plan_key: None,
    };
    if let Err(error) = crate::commands::calendar::validate_calendar_event_request(&request) {
        return fail(
            error.to_string(),
            McpActivityOutcome::Refused,
            Some(&account),
            None,
            None,
        );
    }
    let deps = CalendarDeps::from_context(context);
    if !invites {
        let created = crate::commands::calendar::create_calendar_event_with(
            &deps.auth_config,
            &deps.database,
            deps.recording_ref(),
            request.clone(),
        )
        .await;
        return match created {
            Ok(event) => {
                emit_calendar_changed(&deps.app_handle);
                ok_with_outcome(
                    CreateEventOut {
                        status: STATUS_CREATED.to_string(),
                        approval_id: None,
                        event: Some(calendar_event_view(event)),
                    },
                    McpActivityOutcome::Ok,
                )
            }
            Err(error) => service_error(error.to_string(), Some(&account)),
        };
    }
    let metadata = create_metadata(&request);
    let (approval_id, outcome) = match wait_for_invitation(context, TOOL_CREATE, metadata).await {
        Ok(waited) => waited,
        Err(ret) => return ret,
    };
    match outcome {
        InvitationOutcome::Declined => ok_with_outcome(
            CreateEventOut {
                status: STATUS_DECLINED.to_string(),
                approval_id: Some(approval_id),
                event: None,
            },
            McpActivityOutcome::Declined,
        ),
        InvitationOutcome::Awaiting => ok_with_outcome(
            CreateEventOut {
                status: STATUS_AWAITING.to_string(),
                approval_id: Some(approval_id),
                event: None,
            },
            McpActivityOutcome::TimedOut,
        ),
        InvitationOutcome::Approved => {
            // The decision path wrote the event (or did not) before
            // answering; this call reports that record and never writes.
            match context.approvals.calendar_completion(&approval_id) {
                Some(completion) if completion.status == STATUS_CREATED => ok_with_outcome(
                    CreateEventOut {
                        status: STATUS_CREATED.to_string(),
                        approval_id: Some(approval_id.clone()),
                        event: completion.event,
                    },
                    McpActivityOutcome::Approved,
                ),
                Some(completion) if completion.status == STATUS_VOIDED => fail(
                    "the event could not be created; check the details and try again",
                    McpActivityOutcome::Refused,
                    Some(&account),
                    None,
                    None,
                ),
                _ => service_error(
                    "the invitation was approved but not created".to_string(),
                    Some(&account),
                ),
            }
        }
    }
}

// ---- update_event ----------------------------------------------------------

async fn update_event(context: &ToolContext, arguments: Option<JsonObject>) -> ToolReturn {
    if let Err(ret) = calendar_enabled(context) {
        return ret;
    }
    let input: UpdateEventIn = match parse(arguments) {
        Ok(input) => input,
        Err(ret) => return ret,
    };
    if let Err(ret) = organize_ok(context) {
        return ret;
    }
    if let Err(ret) = check_id("eventId", &input.event_id) {
        return ret;
    }
    let account = match calendar_account(context, input.account_id.clone()).await {
        Ok(account) => account,
        Err(ret) => return ret,
    };
    let calendar = match target_calendar(input.calendar_id.clone(), &account, Some(&input.event_id))
    {
        Ok(calendar) => calendar,
        Err(ret) => return ret,
    };
    let requested = input.attendees.clone().unwrap_or_default();
    let request = crate::models::UpdateCalendarEventRequest {
        account_id: account.clone(),
        calendar_id: calendar,
        event_id: input.event_id.clone(),
        title: input.title.clone(),
        start: input.start.clone(),
        end: input.end.clone(),
        all_day: input.all_day.unwrap_or(false),
        location: input.location.clone().unwrap_or_default(),
        description: input.description.clone().unwrap_or_default(),
        attendees: requested.clone(),
        scope: crate::models::EventChangeScope::Instance,
    };
    if let Err(error) = crate::commands::calendar::validate_calendar_event_update(&request) {
        return fail(
            error.to_string(),
            McpActivityOutcome::Refused,
            Some(&account),
            None,
            None,
        );
    }
    // The snapshot decides whether guests are emailed: the event's
    // current guests plus the requested guests. Reading it needs the
    // credential; without one the call fails before any sheet.
    let deps = CalendarDeps::from_context(context);
    let credential = match crate::commands::calendar::resolve_calendar_credential(
        &deps.auth_config,
        &deps.database,
        &request.account_id,
    ) {
        Ok(credential) => credential,
        Err(error) => return service_error(error, Some(&account)),
    };
    let current = match crate::calendar::fetch_event(
        credential,
        &request.account_id,
        &request.calendar_id,
        &request.event_id,
    )
    .await
    {
        Ok(event) => event,
        Err(error) => return service_error(error, Some(&account)),
    };
    let snapshot = snapshot_of(&current);
    if !emails_guests(&snapshot.attendees, &requested) {
        let updated = crate::commands::calendar::update_calendar_event_with(
            &deps.auth_config,
            &deps.database,
            deps.recording_ref(),
            request.clone(),
        )
        .await;
        return match updated {
            Ok(event) => {
                emit_calendar_changed(&deps.app_handle);
                ok_with_outcome(
                    UpdateEventOut {
                        status: STATUS_UPDATED.to_string(),
                        approval_id: None,
                        event: Some(calendar_event_view(event)),
                    },
                    McpActivityOutcome::Ok,
                )
            }
            Err(error) => service_error(error.to_string(), Some(&account)),
        };
    }
    if let Err(ret) = send_ok(context) {
        return ret;
    }
    let metadata = update_metadata(&request, &snapshot);
    let (approval_id, outcome) = match wait_for_invitation(context, TOOL_UPDATE, metadata).await {
        Ok(waited) => waited,
        Err(ret) => return ret,
    };
    match outcome {
        InvitationOutcome::Declined => ok_with_outcome(
            UpdateEventOut {
                status: STATUS_DECLINED.to_string(),
                approval_id: Some(approval_id),
                event: None,
            },
            McpActivityOutcome::Declined,
        ),
        InvitationOutcome::Awaiting => ok_with_outcome(
            UpdateEventOut {
                status: STATUS_AWAITING.to_string(),
                approval_id: Some(approval_id),
                event: None,
            },
            McpActivityOutcome::TimedOut,
        ),
        InvitationOutcome::Approved => match context.approvals.calendar_completion(&approval_id) {
            Some(completion) if completion.status == STATUS_UPDATED => ok_with_outcome(
                UpdateEventOut {
                    status: STATUS_UPDATED.to_string(),
                    approval_id: Some(approval_id.clone()),
                    event: completion.event,
                },
                McpActivityOutcome::Approved,
            ),
            Some(completion) if completion.status == STATUS_VOIDED => fail(
                "the event changed after the approval was opened; nothing was updated",
                McpActivityOutcome::Refused,
                Some(&account),
                None,
                None,
            ),
            _ => service_error(
                "the invitation was approved but not updated".to_string(),
                Some(&account),
            ),
        },
    }
}

// ---- respond_to_event ------------------------------------------------------

async fn respond_to_event(context: &ToolContext, arguments: Option<JsonObject>) -> ToolReturn {
    if let Err(ret) = calendar_enabled(context) {
        return ret;
    }
    if let Err(ret) = organize_ok(context) {
        return ret;
    }
    let input: RespondToEventIn = match parse(arguments) {
        Ok(input) => input,
        Err(ret) => return ret,
    };
    if let Err(ret) = check_id("eventId", &input.event_id) {
        return ret;
    }
    if !RESPONSES.contains(&input.response.as_str()) {
        return fail(
            "response must be one of accepted, declined, or tentative",
            McpActivityOutcome::Refused,
            None,
            None,
            None,
        );
    }
    let account = match calendar_account(context, input.account_id.clone()).await {
        Ok(account) => account,
        Err(ret) => return ret,
    };
    let calendar = match target_calendar(input.calendar_id.clone(), &account, Some(&input.event_id))
    {
        Ok(calendar) => calendar,
        Err(ret) => return ret,
    };
    let deps = CalendarDeps::from_context(context);
    let responded = crate::commands::calendar::update_calendar_response_with(
        &deps.auth_config,
        &deps.database,
        &account,
        &calendar,
        &input.event_id,
        &input.response,
    )
    .await;
    match responded {
        Ok(event) => {
            emit_calendar_changed(&deps.app_handle);
            ok_with_outcome(
                RespondToEventOut {
                    event: calendar_event_view(event),
                },
                McpActivityOutcome::Ok,
            )
        }
        Err(error) => service_error(error.to_string(), Some(&account)),
    }
}

#[cfg(test)]
mod tests {
    use super::{
        create_metadata, emails_guests, intent_from_metadata, invitation_request,
        snapshot_from_metadata, snapshot_matches, snapshot_of, CalendarIntent, TOOL_CREATE,
        TOOL_UPDATE,
    };
    use crate::models::{CreateCalendarEventRequest, ScheduleEvent, UpdateCalendarEventRequest};
    use std::collections::BTreeMap;

    fn create_request(attendees: Vec<String>) -> CreateCalendarEventRequest {
        CreateCalendarEventRequest {
            account_id: "you@example.com".into(),
            calendar_id: "primary".into(),
            title: "Roadmap review".into(),
            start: "2026-09-21T14:00:00Z".into(),
            end: "2026-09-21T15:00:00Z".into(),
            all_day: false,
            location: "Room 4B".into(),
            description: "Bring the deck".into(),
            attendees,
            source_message_id: None,
            source_task_id: None,
            source_plan_key: None,
        }
    }

    fn event(attendees: Vec<String>) -> ScheduleEvent {
        ScheduleEvent {
            series_id: None,
            id: "primary:abc".into(),
            uid: None,
            account_id: "you@example.com".into(),
            calendar_id: "primary".into(),
            title: "Roadmap review".into(),
            start: "2026-09-21T14:00:00Z".into(),
            end: "2026-09-21T15:00:00Z".into(),
            all_day: false,
            location: Some("Room 4B".into()),
            description: Some("Bring the deck".into()),
            conference_url: None,
            attendees,
            attendee_responses: BTreeMap::new(),
            attendee_names: BTreeMap::new(),
            organizer: Some("you@example.com".into()),
            response_status: None,
            can_respond: false,
            can_edit: true,
            source_message_id: None,
            source_task_id: None,
            source_plan_key: None,
            event_type: None,
            working_location_type: None,
        }
    }

    #[test]
    fn intents_round_trip_through_metadata_and_reject_junk() {
        let create = create_metadata(&create_request(vec!["jane@example.com".into()]));
        match intent_from_metadata(&create).unwrap() {
            CalendarIntent::Create(request) => {
                assert_eq!(request.title, "Roadmap review");
                assert_eq!(request.attendees, vec!["jane@example.com".to_string()]);
                assert!(!request.all_day);
            }
            other => panic!("expected a create intent, got {other:?}"),
        }
        let update_request = UpdateCalendarEventRequest {
            account_id: "you@example.com".into(),
            calendar_id: "primary".into(),
            event_id: "primary:abc".into(),
            title: "Roadmap review v2".into(),
            start: "2026-09-21T14:00:00Z".into(),
            end: "2026-09-21T15:00:00Z".into(),
            all_day: false,
            location: String::new(),
            description: String::new(),
            attendees: vec![],
            scope: crate::models::EventChangeScope::Instance,
        };
        let snapshot = snapshot_of(&event(vec!["jane@example.com".into()]));
        let update = super::update_metadata(&update_request, &snapshot);
        match intent_from_metadata(&update).unwrap() {
            CalendarIntent::Update(request) => {
                assert_eq!(request.event_id, "primary:abc");
                assert_eq!(request.title, "Roadmap review v2");
                assert!(request.attendees.is_empty());
            }
            other => panic!("expected an update intent, got {other:?}"),
        }
        assert_eq!(snapshot_from_metadata(&update).unwrap(), snapshot);
        assert!(intent_from_metadata(&serde_json::json!("junk")).is_none());
        assert!(intent_from_metadata(&serde_json::json!({ "tool": TOOL_CREATE })).is_none());
        assert!(snapshot_from_metadata(&create).is_none());
    }

    #[test]
    fn snapshots_match_unchanged_events_only() {
        let base = event(vec!["a@example.com".into(), "b@example.com".into()]);
        let snapshot = snapshot_of(&base);
        assert!(snapshot_matches(&snapshot, &base));
        // Attendee order from Google is not the user's: sets, not lists.
        let reordered = event(vec!["b@example.com".into(), "a@example.com".into()]);
        assert!(snapshot_matches(&snapshot, &reordered));
        for changed in [
            event(vec!["a@example.com".into()]),
            ScheduleEvent {
                title: "Other".into(),
                ..base.clone()
            },
            ScheduleEvent {
                start: "2026-09-21T15:00:00Z".into(),
                ..base.clone()
            },
            ScheduleEvent {
                location: None,
                ..base.clone()
            },
            ScheduleEvent {
                description: Some("Changed".into()),
                ..base.clone()
            },
            ScheduleEvent {
                all_day: true,
                ..base.clone()
            },
        ] {
            assert!(!snapshot_matches(&snapshot, &changed), "{changed:?}");
        }
    }

    #[test]
    fn guest_emails_follow_either_side_of_the_change() {
        assert!(emails_guests(&[], &["jane@example.com".into()]));
        assert!(emails_guests(&["jane@example.com".into()], &[]));
        assert!(emails_guests(
            &["jane@example.com".into()],
            &["jane@example.com".into()]
        ));
        assert!(!emails_guests(&[], &[]));
    }

    #[test]
    fn metadata_carries_the_invitation_and_truncates_display_text() {
        let mut request = create_request(vec!["jane@example.com".into()]);
        request.description = "x".repeat(20_001);
        let metadata = create_metadata(&request);
        assert_eq!(metadata["tool"], TOOL_CREATE);
        assert_eq!(
            metadata["descriptionText"]
                .as_str()
                .unwrap()
                .chars()
                .count(),
            20_000
        );
        assert_eq!(metadata["descriptionTruncated"], true);
        let request =
            invitation_request("Cursor", "1.0", "session-1", Some(TOOL_CREATE), metadata).unwrap();
        assert_eq!(
            request.kind,
            crate::mcp::approval::ApprovalKind::CalendarInvitation
        );
        assert!(request.title.contains("Roadmap review"));
        assert!(request.description.contains("jane@example.com"));

        let update_request = UpdateCalendarEventRequest {
            account_id: "you@example.com".into(),
            calendar_id: "primary".into(),
            event_id: "primary:abc".into(),
            title: "Roadmap review".into(),
            start: "2026-09-21T14:00:00Z".into(),
            end: "2026-09-21T15:00:00Z".into(),
            all_day: false,
            location: "Room 4B".into(),
            description: "Bring the deck".into(),
            attendees: vec!["ops@example.com".into()],
            scope: crate::models::EventChangeScope::Instance,
        };
        let update = super::update_metadata(&update_request, &snapshot_of(&event(vec![])));
        let request =
            invitation_request("Cursor", "1.0", "session-1", Some(TOOL_UPDATE), update).unwrap();
        assert!(request.title.contains("Roadmap review"));
        assert!(request.description.contains("change an event"));
    }

    #[test]
    fn calendar_defaults_mirror_the_app() {
        assert_eq!(super::DEFAULT_DURATION_MINUTES, 30);
        assert_eq!(super::DEFAULT_SLOT_INCREMENT_MINUTES, 15);
        assert_eq!(super::DEFAULT_DRIVE_TIME_BUFFER_MINUTES, 0);
    }

    #[test]
    fn snapshot_keeps_exact_text_for_comparison() {
        let mut with_text = event(vec![]);
        with_text.description = Some("x".repeat(30_000));
        let snapshot = snapshot_of(&with_text);
        assert_eq!(snapshot.description.chars().count(), 30_000);
        assert!(snapshot_matches(&snapshot, &with_text));
    }
}
