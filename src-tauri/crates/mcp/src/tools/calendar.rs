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

use super::{
    check_id, emit_calendar_changed, fail, input_schema, map_db_error, ok, output_schema, parse,
    ToolReturn, UNTRUSTED_GUARD,
};
use crate::db::mcp::McpActivityOutcome;
use crate::db::mcp_proposals::{McpProposalKind, NewMcpProposal};
use crate::mcp::approval::{ApprovalKind, ApprovalRequest, CalendarCompletion};
use crate::mcp::host::{SessionAuth, ToolContext};
use crate::mcp::policy;
use crate::mcp::schema::{
    CalendarEventView, CalendarWriteOut, CreateEventIn, FindAvailabilityIn, FindAvailabilityOut,
    ListEventsIn, ListEventsOut, RespondToEventIn, RespondToEventOut, UpdateEventIn,
};
use rmcp::model::{JsonObject, Tool, ToolAnnotations};
use serde::{Deserialize, Serialize};

/// Status vocabulary shared by `create_event` and `update_event`.
const STATUS_CREATED: &str = "created";
const STATUS_UPDATED: &str = "updated";
const STATUS_DECLINED: &str = "declined";
const STATUS_AWAITING: &str = "awaiting_approval";
const STATUS_VOIDED: &str = "voided";
const STATUS_FAILED: &str = "failed";
const STATUS_STAGED: &str = "staged_for_review";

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
        std::sync::Arc::new(input_schema::<ListEventsIn>()),
    )
    .with_raw_output_schema(std::sync::Arc::new(output_schema::<ListEventsOut>()))
    .with_annotations(super::read_annotations(false))
}

fn define_find_availability() -> Tool {
    Tool::new(
        "find_availability",
        format!(
            "Find free times for the user and the given attendees in a range. Without working windows the usual weekday hours apply (Monday to Friday, 09:00 to 17:00). Reaches Google Calendar, so it needs a connected calendar account and the network. Unchecked calendars are reported, not hidden. {UNTRUSTED_GUARD}"
        ),
        std::sync::Arc::new(input_schema::<FindAvailabilityIn>()),
    )
    .with_raw_output_schema(std::sync::Arc::new(output_schema::<FindAvailabilityOut>()))
    // Reaches the provider, like the one reading tool that fetches bytes.
    .with_annotations(super::read_annotations(true))
}

fn define_create_event() -> Tool {
    Tool::new(
        "create_event",
        "Create a calendar event. With attendees, nothing is created until the user presses Send Invitation in the approval sheet; a decline creates nothing, and a timeout leaves it awaiting approval. Without attendees it is a private event and is created at once. `calendarId` defaults to the primary calendar. With attendees and `stageForReview: true` (organize level suffices), the invitation is instead staged as a pending proposal for later review in Inbox Assistants, returning `staged_for_review` with a `proposalId`; no invitation is sent until a human approves it there.",
        std::sync::Arc::new(input_schema::<CreateEventIn>()),
    )
    .with_raw_output_schema(std::sync::Arc::new(output_schema::<CalendarWriteOut>()))
    .with_annotations(ToolAnnotations::new()
        .read_only(false)
        .destructive(true)
        .idempotent(false)
        .open_world(false))
}

fn define_update_event() -> Tool {
    Tool::new(
        "update_event",
        "Replace an event's editable fields in full: title, time, location, description, and guest list. If guests are on the event or being invited, the user approves the invitation first; a decline changes nothing. An event changed since the approval was opened is voided instead of updated. `calendarId` defaults to the calendar embedded in `eventId`. When the change would email guests, `stageForReview: true` (organize level suffices) instead stages it as a pending proposal for later review in Inbox Assistants, returning `staged_for_review` with a `proposalId`.",
        std::sync::Arc::new(input_schema::<UpdateEventIn>()),
    )
    .with_raw_output_schema(std::sync::Arc::new(output_schema::<CalendarWriteOut>()))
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
        std::sync::Arc::new(input_schema::<RespondToEventIn>()),
    )
    .with_raw_output_schema(std::sync::Arc::new(output_schema::<RespondToEventOut>()))
    .with_annotations(super::organize_annotations(true, true))
}

// ---- shared handles and helpers -------------------------------------------

/// Every handle a calendar write needs. The Tauri decision command
/// builds this from `AppState`; the tools build it from their context.
/// A missing event sink (tests) only silences events, never the write.
#[derive(Clone)]
pub struct CalendarDeps {
    pub auth_config: crate::auth::AuthConfig,
    pub database: std::sync::Arc<crate::db::Database>,
    pub recording: Option<std::sync::Arc<crate::recording::runtime::RecordingRuntime>>,
    pub events: Option<std::sync::Arc<dyn crate::runtime_events::AppEventSink>>,
}

impl CalendarDeps {
    fn from_context(context: &ToolContext) -> CalendarDeps {
        CalendarDeps {
            auth_config: context.auth_config.clone(),
            database: context.database.clone(),
            recording: context.recording.clone(),
            events: context.events.clone(),
        }
    }

    fn recording_ref(&self) -> Option<&crate::recording::runtime::RecordingRuntime> {
        self.recording.as_deref()
    }
}

/// The request recovered from an approval for the decision path.
#[derive(Debug)]
enum CalendarIntent {
    Create(crate::models::CreateCalendarEventRequest),
    Update {
        request: crate::models::UpdateCalendarEventRequest,
        snapshot: Option<CalendarSnapshot>,
    },
}

/// The event's editable fields as the tool saw them when the approval
/// was opened. The resolve path re-fetches and compares, so an event
/// changed underneath the sheet voids the approval instead of being
/// updated blindly, the way sends re-check the draft revision.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CalendarSnapshot {
    title: String,
    start: String,
    end: String,
    #[serde(default)]
    all_day: bool,
    #[serde(default)]
    location: String,
    #[serde(default)]
    description: String,
    attendees: Vec<String>,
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

/// Shared invitation fields. The sheet displays the bounded body preview.
/// A separate description is optional for compatibility with older metadata.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct InvitationFields {
    account_id: String,
    calendar_id: String,
    title: String,
    start: String,
    end: String,
    #[serde(default)]
    all_day: bool,
    #[serde(default)]
    location: String,
    #[serde(default)]
    description_text: String,
    #[serde(default)]
    description_truncated: bool,
    attendees: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    description: Option<String>,
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "tool")]
enum CalendarInvitationMetadata {
    #[serde(rename = "create_event")]
    Create(InvitationFields),
    #[serde(rename = "update_event")]
    Update {
        #[serde(flatten)]
        fields: InvitationFields,
        #[serde(rename = "eventId")]
        event_id: String,
        snapshot: Option<CalendarSnapshot>,
    },
}

impl CalendarInvitationMetadata {
    fn fields(&self) -> &InvitationFields {
        match self {
            Self::Create(fields) | Self::Update { fields, .. } => fields,
        }
    }

    fn into_intent(self) -> Option<CalendarIntent> {
        let fields = self.fields();
        if fields.account_id.trim().is_empty() || fields.calendar_id.trim().is_empty() {
            return None;
        }
        Some(match self {
            Self::Create(fields) => {
                CalendarIntent::Create(crate::models::CreateCalendarEventRequest {
                    account_id: fields.account_id,
                    calendar_id: fields.calendar_id,
                    title: fields.title,
                    start: fields.start,
                    end: fields.end,
                    all_day: fields.all_day,
                    location: fields.location,
                    description: fields.description.unwrap_or_default(),
                    attendees: fields.attendees,
                    source_message_id: None,
                    source_task_id: None,
                    source_plan_key: None,
                    source_sender: None,
                })
            }
            Self::Update {
                fields,
                event_id,
                snapshot,
            } => CalendarIntent::Update {
                request: crate::models::UpdateCalendarEventRequest {
                    account_id: fields.account_id,
                    calendar_id: fields.calendar_id,
                    event_id,
                    title: fields.title,
                    start: fields.start,
                    end: fields.end,
                    all_day: fields.all_day,
                    location: fields.location,
                    description: fields.description.unwrap_or_default(),
                    attendees: fields.attendees,
                    scope: crate::models::EventChangeScope::Instance,
                },
                snapshot,
            },
        })
    }
}

fn create_metadata(
    request: crate::models::CreateCalendarEventRequest,
) -> CalendarInvitationMetadata {
    let (description_text, description_truncated) =
        policy::truncate_chars(&request.description, policy::MESSAGE_BODY_CHARS);
    CalendarInvitationMetadata::Create(InvitationFields {
        account_id: request.account_id,
        calendar_id: request.calendar_id,
        title: request.title,
        start: request.start,
        end: request.end,
        all_day: request.all_day,
        location: request.location,
        description_text,
        description_truncated,
        attendees: request.attendees,
        description: None,
    })
}

fn update_metadata(
    request: crate::models::UpdateCalendarEventRequest,
    snapshot: CalendarSnapshot,
) -> CalendarInvitationMetadata {
    let (description_text, description_truncated) =
        policy::truncate_chars(&request.description, policy::MESSAGE_BODY_CHARS);
    CalendarInvitationMetadata::Update {
        fields: InvitationFields {
            account_id: request.account_id,
            calendar_id: request.calendar_id,
            title: request.title,
            start: request.start,
            end: request.end,
            all_day: request.all_day,
            location: request.location,
            description_text,
            description_truncated,
            attendees: request.attendees,
            description: None,
        },
        event_id: request.event_id,
        snapshot: Some(snapshot),
    }
}

fn intent_from_metadata(metadata: &serde_json::Value) -> Option<CalendarIntent> {
    CalendarInvitationMetadata::deserialize(metadata)
        .ok()?
        .into_intent()
}

/// Builds the sheet's guest summary and serializes the invitation metadata.
fn invitation_request(
    client_name: &str,
    client_version: &str,
    session_id: &str,
    tool_name: Option<&str>,
    metadata: CalendarInvitationMetadata,
) -> Result<ApprovalRequest, String> {
    let noun = match &metadata {
        CalendarInvitationMetadata::Update { .. } => "change an event",
        CalendarInvitationMetadata::Create(_) => "create an event",
    };
    let attendees = &metadata.fields().attendees;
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
    let title = format!("Send invitation: {}", metadata.fields().title);
    let description = format!("{noun} for guest(s) {shown}.");
    ApprovalRequest::new(
        ApprovalKind::CalendarInvitation,
        client_name,
        client_version,
        session_id,
        tool_name,
        &title,
        &description,
        serde_json::to_value(metadata).map_err(|error| error.to_string())?,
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

// ---- decision path --------------------------------------------------------

/// What carrying out one approved invitation produced, shared by the
/// interactive approval path and the async proposal queue so the two
/// cannot drift: a created/updated event, a voided write (the
/// metadata was incomplete, or the event changed under the approval),
/// or a failed write with the provider's message.
pub enum CalendarExecOutcome {
    Executed {
        status: &'static str,
        event: CalendarEventView,
    },
    Voided(String),
    Failed(String),
}

/// Carries out one approved invitation from its recorded metadata:
/// creates the event, or re-checks the update snapshot before
/// replacing the event, exactly as the approval sheet always has.
/// Emitting change events is the caller's job, so a caller that
/// records the outcome elsewhere still announces it once.
pub async fn execute_calendar_invitation(
    deps: &CalendarDeps,
    metadata: &serde_json::Value,
) -> CalendarExecOutcome {
    match intent_from_metadata(metadata) {
        None => CalendarExecOutcome::Voided(
            "This approval is incomplete; nothing was written.".to_string(),
        ),
        Some(CalendarIntent::Create(request)) => {
            match crate::services::calendar::create_calendar_event_with(
                &deps.auth_config,
                deps.database.clone(),
                deps.recording.clone(),
                request,
            )
            .await
            {
                Ok(event) => CalendarExecOutcome::Executed {
                    status: STATUS_CREATED,
                    event: CalendarEventView::from(event),
                },
                Err(error) => CalendarExecOutcome::Failed(error.to_string()),
            }
        }
        Some(CalendarIntent::Update { request, snapshot }) => match snapshot {
            None => CalendarExecOutcome::Voided(
                "This approval is incomplete; nothing was updated.".to_string(),
            ),
            Some(snapshot) => match fetch_for_snapshot(deps, &snapshot, &request).await {
                Ok(true) => {
                    match crate::services::calendar::update_calendar_event_with(
                        &deps.auth_config,
                        deps.database.clone(),
                        deps.recording.clone(),
                        request,
                    )
                    .await
                    {
                        Ok(event) => CalendarExecOutcome::Executed {
                            status: STATUS_UPDATED,
                            event: CalendarEventView::from(event),
                        },
                        Err(error) => CalendarExecOutcome::Failed(error.to_string()),
                    }
                }
                Ok(false) => CalendarExecOutcome::Voided(
                    "the event changed after the approval was opened; nothing was updated"
                        .to_string(),
                ),
                Err(error) => CalendarExecOutcome::Failed(error),
            },
        },
    }
}

/// Carries out the sheet's decision on one invitation approval.
/// Approved invitations are written by [`execute_calendar_invitation`],
/// shared with the async proposal queue: the waiting
/// `create_event`/`update_event` call never writes, it reports what
/// was recorded here. The approval was taken out of the pending set
/// first, so a decision runs once, and its waiters are answered only
/// after the outcome is recorded. **Send Invitation** re-checks the
/// account, the writable calendar, and (for an update) the event
/// itself, so a request or an event that changed after the approval
/// was opened voids it instead of writing. Returns the message the
/// sheet shows when approval wrote nothing.
pub async fn resolve_calendar_decision(
    deps: &CalendarDeps,
    approvals: &crate::mcp::approval::ApprovalRegistry,
    taken: crate::mcp::approval::TakenApproval,
    decision: crate::mcp::approval::ApprovalDecision,
) -> Result<(), String> {
    use crate::mcp::approval::ApprovalDecision;
    let intent = intent_from_metadata(&taken.request.metadata);
    let approval_id = taken.request.id.clone();
    let (tool, account_id, calendar_id) = match &intent {
        Some(CalendarIntent::Create(request)) => (
            TOOL_CREATE,
            request.account_id.clone(),
            request.calendar_id.clone(),
        ),
        Some(CalendarIntent::Update { request, .. }) => (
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
    let result = match (decision, intent) {
        (ApprovalDecision::Approved, _) => {
            match execute_calendar_invitation(deps, &taken.request.metadata).await {
                CalendarExecOutcome::Executed { status, event } => {
                    let id = event.id.clone();
                    record(status, Some(event));
                    if status == STATUS_CREATED {
                        log::info!(target: "mcp", "approved invitation created {id}");
                    } else {
                        log::info!(target: "mcp", "approved invitation updated {id}");
                    }
                    emit_calendar_changed(&deps.events);
                    Ok(())
                }
                CalendarExecOutcome::Voided(message) => {
                    record(STATUS_VOIDED, None);
                    Err(message)
                }
                CalendarExecOutcome::Failed(message) => {
                    record(STATUS_FAILED, None);
                    Err(message)
                }
            }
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
    let credential = crate::services::calendar::resolve_calendar_credential(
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
        crate::services::calendar::connected_calendar_accounts(&auth_config, &database)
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

/// The capability-token attribution a staged proposal records:
/// the grant's id and label for token sessions, nothing for
/// interactive ones.
fn token_attribution(context: &ToolContext) -> (Option<String>, Option<String>) {
    match context.session_auth_snapshot() {
        SessionAuth::Token(grant) => (Some(grant.id), Some(grant.label)),
        SessionAuth::Interactive | SessionAuth::InvalidToken => (None, None),
    }
}

/// Stages one validated invitation as a durable proposal instead of
/// opening the approval sheet. The payload is the exact metadata the
/// sheet path builds, so desktop approval replays it through
/// `execute_calendar_invitation` unchanged; nothing is written here.
async fn stage_invitation_proposal(
    context: &ToolContext,
    metadata: CalendarInvitationMetadata,
    kind: McpProposalKind,
    reason: Option<String>,
) -> ToolReturn {
    let account_id = metadata.fields().account_id.clone();
    if let Some(reason) = &reason {
        if let Err(error) = policy::check_proposal_reason(reason) {
            return fail(
                error,
                McpActivityOutcome::Refused,
                Some(&account_id),
                None,
                None,
            );
        }
    }
    let tool = match kind {
        McpProposalKind::CalendarCreate => TOOL_CREATE,
        McpProposalKind::CalendarUpdate => TOOL_UPDATE,
        McpProposalKind::SendDraft => "send_draft",
    };
    let client_name = context.client_name_snapshot();
    let client_version = context
        .client_version
        .read()
        .map(|version| version.clone())
        .unwrap_or_else(|_| "unknown".to_string());
    let request = match invitation_request(
        &client_name,
        &client_version,
        &context.session_id,
        Some(tool),
        metadata,
    ) {
        Ok(request) => request,
        Err(error) => {
            return fail(
                error,
                McpActivityOutcome::Refused,
                Some(&account_id),
                None,
                None,
            );
        }
    };
    let (token_id, token_label) = token_attribution(context);
    let new = NewMcpProposal {
        kind,
        account_id: account_id.clone(),
        client_name: request.client_name.clone(),
        client_version: request.client_version.clone(),
        token_id,
        token_label,
        title: request.title.clone(),
        summary: request.description.clone(),
        reason,
        payload_json: request.metadata.clone(),
    };
    let database = context.database.clone();
    match crate::run_database_task(move || database.create_mcp_proposal(&new)).await {
        Ok(created) => {
            crate::proposals::emit_proposals_changed(&context.events);
            let id = created.id;
            ok_with_outcome(
                CalendarWriteOut {
                    status: STATUS_STAGED.to_string(),
                    approval_id: Some(id.clone()),
                    proposal_id: Some(id),
                    event: None,
                },
                McpActivityOutcome::Ok,
            )
        }
        Err(error) => {
            let (message, outcome) = map_db_error(error);
            fail(message, outcome, Some(&account_id), None, None)
        }
    }
}

/// Enrolls one invitation approval and waits for the sheet. The caller
/// built the metadata; this only raises the request and reports what
/// the decision path recorded, so the waiting call never writes.
async fn request_invitation(
    context: &ToolContext,
    metadata: CalendarInvitationMetadata,
) -> ToolReturn {
    use crate::mcp::approval::ApprovalOutcome;

    // Headless or token-authenticated sessions have no interactive sheet
    // to approve an invitation: refuse at once instead of enrolling an
    // approval nobody can decide.
    let account_id = metadata.fields().account_id.clone();
    if context.is_token_session()
        || !crate::mcp::host::allows_interactive_approvals(&context.events)
    {
        return fail(
            "sending a calendar invitation requires interactive approval in the \
             ThreeStrands desktop app (unavailable for token or headless sessions), \
             or pass stageForReview: true to stage it for later review in Inbox Assistants",
            McpActivityOutcome::Refused,
            Some(&account_id),
            None,
            None,
        );
    }
    let (tool, success_status, voided_message, missing_message) = match &metadata {
        CalendarInvitationMetadata::Create(_) => (
            TOOL_CREATE,
            STATUS_CREATED,
            "the event could not be created; check the details and try again",
            "the invitation was approved but not created",
        ),
        CalendarInvitationMetadata::Update { .. } => (
            TOOL_UPDATE,
            STATUS_UPDATED,
            "the event changed after the approval was opened; nothing was updated",
            "the invitation was approved but not updated",
        ),
    };
    let client_name = context.client_name_snapshot();
    let client_version = context
        .client_version
        .read()
        .map(|version| version.clone())
        .unwrap_or_else(|_| "unknown".to_string());
    let calendar_id = metadata.fields().calendar_id.clone();
    let request = match invitation_request(
        &client_name,
        &client_version,
        &context.session_id,
        Some(tool),
        metadata,
    ) {
        Ok(request) => request,
        Err(error) => return fail(error, McpActivityOutcome::Refused, None, None, None),
    };
    let approvals = &context.approvals;
    let (shown, receiver) = match approvals.enroll(request) {
        Ok(enrolled) => enrolled,
        Err(error) => return fail(error, McpActivityOutcome::Refused, None, None, None),
    };
    crate::mcp::approval::notify_requested(&context.events, &shown);
    let approval_id = shown.id;
    let (status, event, outcome) = match approvals.wait(receiver).await {
        ApprovalOutcome::Approved => match approvals.calendar_completion(&approval_id) {
            Some(completion) if completion.status == success_status => (
                success_status,
                completion.event,
                McpActivityOutcome::Approved,
            ),
            Some(completion) if completion.status == STATUS_VOIDED => {
                return fail(
                    voided_message,
                    McpActivityOutcome::Refused,
                    Some(&account_id),
                    None,
                    None,
                );
            }
            _ => return service_error(missing_message.to_string(), Some(&account_id)),
        },
        ApprovalOutcome::Declined | ApprovalOutcome::Edited => {
            approvals.record_calendar_completion(
                &approval_id,
                CalendarCompletion {
                    tool: tool.to_string(),
                    account_id,
                    calendar_id,
                    event: None,
                    status: STATUS_DECLINED.to_string(),
                },
            );
            (STATUS_DECLINED, None, McpActivityOutcome::Declined)
        }
        ApprovalOutcome::TimedOut => (STATUS_AWAITING, None, McpActivityOutcome::TimedOut),
    };
    ok_with_outcome(
        CalendarWriteOut {
            status: status.to_string(),
            approval_id: Some(approval_id),
            proposal_id: None,
            event,
        },
        outcome,
    )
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
    let result = crate::services::calendar::fetch_and_cache_schedule(
        &deps.auth_config,
        deps.database.clone(),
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
    let result = crate::services::calendar::find_availability_with(
        &deps.auth_config,
        deps.database.clone(),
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
    // Staging an invitation asks only for the organize level; a live
    // invitation keeps the send-level gate and the approval sheet.
    let staged = invites && input.stage_for_review == Some(true);
    if staged {
        if let Err(ret) = organize_ok(context) {
            return ret;
        }
    } else if invites {
        if context.is_token_session()
            || !crate::mcp::host::allows_interactive_approvals(&context.events)
        {
            if let Err(ret) = organize_ok(context) {
                return ret;
            }
            return fail(
                "sending a calendar invitation requires interactive approval in the \
                 ThreeStrands desktop app (unavailable for token or headless sessions), \
                 or pass stageForReview: true to stage it for later review in Inbox Assistants",
                McpActivityOutcome::Refused,
                None,
                None,
                None,
            );
        }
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
        source_sender: None,
    };
    if let Err(error) = crate::services::calendar::validate_calendar_event_request(&request) {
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
        let created = crate::services::calendar::create_calendar_event_with(
            &deps.auth_config,
            deps.database.clone(),
            deps.recording.clone(),
            request,
        )
        .await;
        return match created {
            Ok(event) => {
                emit_calendar_changed(&deps.events);
                ok_with_outcome(
                    CalendarWriteOut {
                        status: STATUS_CREATED.to_string(),
                        approval_id: None,
                        proposal_id: None,
                        event: Some(calendar_event_view(event)),
                    },
                    McpActivityOutcome::Ok,
                )
            }
            Err(error) => service_error(error.to_string(), Some(&account)),
        };
    }
    if staged {
        return stage_invitation_proposal(
            context,
            create_metadata(request),
            McpProposalKind::CalendarCreate,
            input.reason.clone(),
        )
        .await;
    }
    request_invitation(context, create_metadata(request)).await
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
    if let Err(error) = crate::services::calendar::validate_calendar_event_update(&request) {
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
    let credential = match crate::services::calendar::resolve_calendar_credential(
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
        let updated = crate::services::calendar::update_calendar_event_with(
            &deps.auth_config,
            deps.database.clone(),
            deps.recording.clone(),
            request,
        )
        .await;
        return match updated {
            Ok(event) => {
                emit_calendar_changed(&deps.events);
                ok_with_outcome(
                    CalendarWriteOut {
                        status: STATUS_UPDATED.to_string(),
                        approval_id: None,
                        proposal_id: None,
                        event: Some(calendar_event_view(event)),
                    },
                    McpActivityOutcome::Ok,
                )
            }
            Err(error) => service_error(error.to_string(), Some(&account)),
        };
    }
    // The organize gate at the top of this tool already passed, so a
    // staged guest-emailing update needs nothing more; a live one
    // keeps the send-level gate and the approval sheet.
    let staged = input.stage_for_review == Some(true);
    if !staged {
        if context.is_token_session()
            || !crate::mcp::host::allows_interactive_approvals(&context.events)
        {
            return fail(
                "sending a calendar invitation requires interactive approval in the \
                 ThreeStrands desktop app (unavailable for token or headless sessions), \
                 or pass stageForReview: true to stage it for later review in Inbox Assistants",
                McpActivityOutcome::Refused,
                Some(&account),
                None,
                None,
            );
        }
        if let Err(ret) = send_ok(context) {
            return ret;
        }
    }
    if staged {
        return stage_invitation_proposal(
            context,
            update_metadata(request, snapshot),
            McpProposalKind::CalendarUpdate,
            input.reason.clone(),
        )
        .await;
    }
    request_invitation(context, update_metadata(request, snapshot)).await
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
    let responded = crate::services::calendar::update_calendar_response_with(
        &deps.auth_config,
        deps.database.clone(),
        &account,
        &calendar,
        &input.event_id,
        &input.response,
    )
    .await;
    match responded {
        Ok(event) => {
            emit_calendar_changed(&deps.events);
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
        create_metadata, emails_guests, intent_from_metadata, invitation_request, snapshot_matches,
        snapshot_of, CalendarIntent, TOOL_CREATE, TOOL_UPDATE,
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
            source_sender: None,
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
            source_sender: None,
            source_domain: None,
            event_type: None,
            working_location_type: None,
        }
    }

    #[test]
    fn intents_round_trip_through_metadata_and_reject_junk() {
        let create = serde_json::to_value(create_metadata(create_request(vec![
            "jane@example.com".into(),
        ])))
        .unwrap();
        match intent_from_metadata(&create).unwrap() {
            CalendarIntent::Create(request) => {
                assert_eq!(request.title, "Roadmap review");
                assert_eq!(request.attendees, vec!["jane@example.com".to_string()]);
                assert!(!request.all_day);
                // Preexisting quirk, preserved: generated metadata
                // carries only the bounded `descriptionText` preview,
                // so the rebuilt intent's description is empty even
                // though the request had one.
                assert_eq!(request.description, "");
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
        let update =
            serde_json::to_value(super::update_metadata(update_request, snapshot.clone())).unwrap();
        match intent_from_metadata(&update).unwrap() {
            CalendarIntent::Update {
                request,
                snapshot: parsed,
            } => {
                assert_eq!(parsed.as_ref(), Some(&snapshot));
                assert_eq!(request.event_id, "primary:abc");
                assert_eq!(request.title, "Roadmap review v2");
                assert!(request.attendees.is_empty());
            }
            other => panic!("expected an update intent, got {other:?}"),
        }
        assert!(intent_from_metadata(&serde_json::json!("junk")).is_none());
        assert!(intent_from_metadata(&serde_json::json!({ "tool": TOOL_CREATE })).is_none());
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
        let metadata = create_metadata(request);
        let value = serde_json::to_value(&metadata).unwrap();
        assert_eq!(value["tool"], TOOL_CREATE);
        assert_eq!(
            value["descriptionText"].as_str().unwrap().chars().count(),
            20_000
        );
        assert_eq!(value["descriptionTruncated"], true);
        // The full description never enters the sheet's metadata.
        assert!(value.get("description").is_none());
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
        let update = super::update_metadata(update_request, snapshot_of(&event(vec![])));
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

    fn create_value() -> serde_json::Value {
        serde_json::to_value(create_metadata(create_request(vec![
            "jane@example.com".into()
        ])))
        .unwrap()
    }

    fn update_value() -> serde_json::Value {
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
        serde_json::to_value(super::update_metadata(
            update_request,
            snapshot_of(&event(vec![])),
        ))
        .unwrap()
    }

    #[test]
    fn malformed_invitation_metadata_fails_closed() {
        // A mixed attendee array rejects instead of dropping the
        // non-string entry and writing anyway.
        let mut value = create_value();
        value["attendees"] = serde_json::json!(["jane@example.com", 42]);
        assert!(intent_from_metadata(&value).is_none());

        // Wrong-typed optional fields reject instead of defaulting.
        let mut value = create_value();
        value["allDay"] = serde_json::json!("yes");
        assert!(intent_from_metadata(&value).is_none());
        let mut value = create_value();
        value["location"] = serde_json::json!(42);
        assert!(intent_from_metadata(&value).is_none());

        // Blank account/calendar still reject.
        let mut value = create_value();
        value["accountId"] = serde_json::json!("  ");
        assert!(intent_from_metadata(&value).is_none());
        let mut value = create_value();
        value["calendarId"] = serde_json::json!("");
        assert!(intent_from_metadata(&value).is_none());
    }

    #[test]
    fn legacy_description_still_applies_when_present() {
        let mut value = create_value();
        value["description"] = serde_json::json!("Bring the deck");
        match intent_from_metadata(&value).unwrap() {
            CalendarIntent::Create(request) => {
                assert_eq!(request.description, "Bring the deck");
            }
            other => panic!("expected a create intent, got {other:?}"),
        }
        // A wrong-typed legacy description rejects instead of defaulting.
        value["description"] = serde_json::json!(42);
        assert!(intent_from_metadata(&value).is_none());
    }

    #[test]
    fn malformed_snapshots_fail_closed() {
        let mut value = update_value();
        value["snapshot"]["attendees"] = serde_json::json!(["jane@example.com", null]);
        assert!(intent_from_metadata(&value).is_none());

        let mut value = update_value();
        value["snapshot"]["extra"] = serde_json::json!(true);
        assert!(intent_from_metadata(&value).is_some());

        // A missing snapshot description keeps the prior tolerance
        // and reads as empty.
        let mut value = update_value();
        value["snapshot"]
            .as_object_mut()
            .unwrap()
            .remove("description");
        let Some(CalendarIntent::Update {
            snapshot: Some(snapshot),
            ..
        }) = intent_from_metadata(&value)
        else {
            panic!("expected an update intent with a snapshot");
        };
        assert!(snapshot.description.is_empty());
    }

    // ---- staged invitation dispatch -----------------------------------------

    use super::{stage_invitation_proposal, ToolReturn};
    use crate::db::mcp::{McpAccessLevel, McpActivityOutcome, McpSettings, VerifiedMcpToken};
    use crate::db::mcp_proposals::{McpProposalKind, McpProposalState};
    use crate::db::Database;
    use crate::mcp::host::{SessionAuth, ToolContext};
    use crate::runtime_events::BroadcastEventSink;
    use rmcp::model::ContentBlock;
    use std::sync::{Arc, RwLock};

    const CALENDAR_ACCOUNT: &str = "calendar@example.com";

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

    fn harness(access: McpAccessLevel, auth: SessionAuth) -> Harness {
        let database = Arc::new(Database::open_memory());
        database.adopt_calendar_account(CALENDAR_ACCOUNT).unwrap();
        let sink = Arc::new(BroadcastEventSink::new());
        let receiver = sink.subscribe();
        let correspondence = crate::correspondence::Correspondence {
            sending_identity: Arc::new(|_| Ok(CALENDAR_ACCOUNT.to_string())),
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
            session_id: "calendar-test-session".to_string(),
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

    fn pending_count(database: &Database) -> usize {
        database
            .list_mcp_proposals(&crate::db::mcp_proposals::ListMcpProposalsFilter {
                state: "pending".into(),
                account_ids: None,
                limit: 50,
                offset: 0,
            })
            .unwrap()
            .len()
    }

    #[tokio::test]
    async fn headless_token_stages_create_event_invitation() {
        let mut harness = harness(
            McpAccessLevel::ReadOrganizeSend,
            token_auth(McpAccessLevel::ReadOrganize),
        );
        let ret = call(
            &harness.context,
            "create_event",
            serde_json::json!({
                "accountId": CALENDAR_ACCOUNT,
                "title": "Roadmap review",
                "start": "2026-09-21T14:00:00Z",
                "end": "2026-09-21T15:00:00Z",
                "attendees": ["jane@example.com"],
                "stageForReview": true,
                "reason": "please review",
            }),
        )
        .await;
        assert_eq!(ret.result.is_error, Some(false), "{}", error_text(&ret));
        assert_eq!(ret.outcome, McpActivityOutcome::Ok);
        let out: crate::mcp::schema::CalendarWriteOut = structured(&ret);
        assert_eq!(out.status, "staged_for_review");
        assert!(out.proposal_id.is_some());
        assert_eq!(out.approval_id, out.proposal_id);
        assert!(out.event.is_none());
        assert!(harness.context.approvals.pending().is_empty());

        let proposal_id = out.proposal_id.clone().expect("proposal id");
        let stored = harness
            .database
            .get_mcp_proposal(&proposal_id)
            .unwrap()
            .expect("stored proposal");
        assert_eq!(stored.kind, McpProposalKind::CalendarCreate);
        assert_eq!(stored.state, McpProposalState::Pending);
        assert_eq!(stored.account_id, CALENDAR_ACCOUNT);
        assert_eq!(stored.token_id.as_deref(), Some("tok-1"));
        assert_eq!(stored.token_label.as_deref(), Some("worker"));
        assert_eq!(stored.reason.as_deref(), Some("please review"));
        // The payload is the sheet metadata, replayable verbatim.
        match intent_from_metadata(&stored.payload_json) {
            Some(CalendarIntent::Create(request)) => {
                assert_eq!(request.title, "Roadmap review");
                assert_eq!(request.attendees, vec!["jane@example.com".to_string()]);
                assert_eq!(request.account_id, CALENDAR_ACCOUNT);
            }
            other => panic!("expected a create intent, got {other:?}"),
        }

        match harness.receiver.try_recv() {
            Ok(event) => assert_eq!(event.event, "mcp-proposals-changed"),
            Err(error) => panic!("expected a proposals-changed event: {error}"),
        }
    }

    #[tokio::test]
    async fn read_only_cannot_stage_create_event_invitation() {
        let harness = harness(
            McpAccessLevel::ReadOnly,
            token_auth(McpAccessLevel::ReadOnly),
        );
        let ret = call(
            &harness.context,
            "create_event",
            serde_json::json!({
                "accountId": CALENDAR_ACCOUNT,
                "title": "Roadmap review",
                "start": "2026-09-21T14:00:00Z",
                "end": "2026-09-21T15:00:00Z",
                "attendees": ["jane@example.com"],
                "stageForReview": true,
            }),
        )
        .await;
        assert_eq!(ret.result.is_error, Some(true));
        assert_eq!(ret.outcome, McpActivityOutcome::Refused);
        assert_eq!(pending_count(&harness.database), 0);
    }

    #[tokio::test]
    async fn unstaged_headless_invitation_keeps_refusal_with_stage_hint() {
        let harness = harness(McpAccessLevel::ReadOrganizeSend, SessionAuth::Interactive);
        for args in [
            serde_json::json!({
                "accountId": CALENDAR_ACCOUNT,
                "title": "Roadmap review",
                "start": "2026-09-21T14:00:00Z",
                "end": "2026-09-21T15:00:00Z",
                "attendees": ["jane@example.com"],
            }),
            serde_json::json!({
                "accountId": CALENDAR_ACCOUNT,
                "title": "Roadmap review",
                "start": "2026-09-21T14:00:00Z",
                "end": "2026-09-21T15:00:00Z",
                "attendees": ["jane@example.com"],
                "stageForReview": false,
            }),
        ] {
            let ret = call(&harness.context, "create_event", args).await;
            assert_eq!(ret.result.is_error, Some(true));
            let text = error_text(&ret);
            assert!(
                text.contains("requires interactive approval in the ThreeStrands desktop app"),
                "{text}"
            );
            assert!(text.contains("stageForReview: true"), "{text}");
            assert_eq!(ret.outcome, McpActivityOutcome::Refused);
        }
        assert_eq!(pending_count(&harness.database), 0);
        assert!(harness.context.approvals.pending().is_empty());
    }

    #[tokio::test]
    async fn unstaged_token_invitation_gives_stage_hint_and_read_only_gets_access_refusal() {
        for server_level in [
            McpAccessLevel::ReadOrganize,
            McpAccessLevel::ReadOrganizeSend,
        ] {
            let harness = harness(server_level, token_auth(McpAccessLevel::ReadOrganize));
            let ret = call(
                &harness.context,
                "create_event",
                serde_json::json!({
                    "accountId": CALENDAR_ACCOUNT,
                    "title": "Roadmap review",
                    "start": "2026-09-21T14:00:00Z",
                    "end": "2026-09-21T15:00:00Z",
                    "attendees": ["jane@example.com"],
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
            assert_eq!(pending_count(&harness.database), 0);
        }

        let ro = harness(
            McpAccessLevel::ReadOrganizeSend,
            token_auth(McpAccessLevel::ReadOnly),
        );
        let ret = call(
            &ro.context,
            "create_event",
            serde_json::json!({
                "accountId": CALENDAR_ACCOUNT,
                "title": "Roadmap review",
                "start": "2026-09-21T14:00:00Z",
                "end": "2026-09-21T15:00:00Z",
                "attendees": ["jane@example.com"],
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
    async fn staged_update_invitation_persists_with_its_snapshot() {
        // Dispatch-level update staging needs a live credential to
        // fetch the event snapshot (the same fetch the sheet path
        // makes), which no unit test can supply; the staging step
        // itself is exercised here with a fabricated snapshot, and
        // the dispatch gates are covered by the tests below.
        let mut harness = harness(
            McpAccessLevel::ReadOrganizeSend,
            token_auth(McpAccessLevel::ReadOrganize),
        );
        let snapshot = snapshot_of(&event(vec!["jane@example.com".into()]));
        let request = UpdateCalendarEventRequest {
            account_id: CALENDAR_ACCOUNT.into(),
            calendar_id: "primary".into(),
            event_id: "primary:abc".into(),
            title: "Roadmap review v2".into(),
            start: "2026-09-21T16:00:00Z".into(),
            end: "2026-09-21T17:00:00Z".into(),
            all_day: false,
            location: "Room 4B".into(),
            description: "Bring the deck".into(),
            attendees: vec!["ops@example.com".into()],
            scope: crate::models::EventChangeScope::Instance,
        };
        let ret = stage_invitation_proposal(
            &harness.context,
            super::update_metadata(request, snapshot.clone()),
            McpProposalKind::CalendarUpdate,
            Some("time changed".into()),
        )
        .await;
        assert_eq!(ret.result.is_error, Some(false), "{}", error_text(&ret));
        assert_eq!(ret.outcome, McpActivityOutcome::Ok);
        let out: crate::mcp::schema::CalendarWriteOut = structured(&ret);
        assert_eq!(out.status, "staged_for_review");
        assert!(out.event.is_none());

        let stored = harness
            .database
            .get_mcp_proposal(&out.proposal_id.clone().expect("proposal id"))
            .unwrap()
            .expect("stored proposal");
        assert_eq!(stored.kind, McpProposalKind::CalendarUpdate);
        assert_eq!(stored.token_label.as_deref(), Some("worker"));
        assert_eq!(stored.reason.as_deref(), Some("time changed"));
        match intent_from_metadata(&stored.payload_json) {
            Some(CalendarIntent::Update {
                request,
                snapshot: parsed,
            }) => {
                assert_eq!(request.title, "Roadmap review v2");
                assert_eq!(parsed.as_ref(), Some(&snapshot));
            }
            other => panic!("expected an update intent, got {other:?}"),
        }
        match harness.receiver.try_recv() {
            Ok(event) => assert_eq!(event.event, "mcp-proposals-changed"),
            Err(error) => panic!("expected a proposals-changed event: {error}"),
        }
    }

    #[tokio::test]
    async fn staged_invitation_validates_reason() {
        let harness = harness(
            McpAccessLevel::ReadOrganizeSend,
            token_auth(McpAccessLevel::ReadOrganize),
        );
        let long_reason = "r".repeat(crate::mcp::policy::MAX_PROPOSAL_REASON_CHARS + 1);
        let ret = stage_invitation_proposal(
            &harness.context,
            create_metadata(create_request(vec!["jane@example.com".into()])),
            McpProposalKind::CalendarCreate,
            Some(long_reason),
        )
        .await;
        assert_eq!(ret.result.is_error, Some(true));
        assert!(error_text(&ret).contains("reason is over"));
        assert_eq!(pending_count(&harness.database), 0);
    }

    #[tokio::test]
    async fn update_event_staging_gates_before_any_credential_use() {
        // Read-only never reaches the snapshot fetch.
        let read_only = harness(
            McpAccessLevel::ReadOnly,
            token_auth(McpAccessLevel::ReadOnly),
        );
        let refused = call(
            &read_only.context,
            "update_event",
            serde_json::json!({
                "accountId": CALENDAR_ACCOUNT,
                "eventId": "primary:abc",
                "title": "Roadmap review v2",
                "start": "2026-09-21T16:00:00Z",
                "end": "2026-09-21T17:00:00Z",
                "attendees": ["jane@example.com"],
                "stageForReview": true,
            }),
        )
        .await;
        assert_eq!(refused.result.is_error, Some(true));
        assert_eq!(refused.outcome, McpActivityOutcome::Refused);
        assert!(error_text(&refused).contains("set to"));

        // An organize token passes the gate and then fails on the
        // missing credential (a service error, not an access refusal),
        // staging nothing: the snapshot fetch is part of validation.
        let token = harness(
            McpAccessLevel::ReadOrganizeSend,
            token_auth(McpAccessLevel::ReadOrganize),
        );
        let failed = call(
            &token.context,
            "update_event",
            serde_json::json!({
                "accountId": CALENDAR_ACCOUNT,
                "eventId": "primary:abc",
                "title": "Roadmap review v2",
                "start": "2026-09-21T16:00:00Z",
                "end": "2026-09-21T17:00:00Z",
                "attendees": ["jane@example.com"],
                "stageForReview": true,
            }),
        )
        .await;
        assert_eq!(
            failed.result.is_error,
            Some(true),
            "{}",
            error_text(&failed)
        );
        assert_eq!(failed.outcome, McpActivityOutcome::Error);
        assert!(!error_text(&failed).contains("set to"));
        assert_eq!(pending_count(&token.database), 0);
        assert!(token.context.approvals.pending().is_empty());
    }
}
