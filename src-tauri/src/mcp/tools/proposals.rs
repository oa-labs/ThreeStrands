//! Async proposal queue & Inbox Assistants MCP tools
//! (`list_proposals`, `get_proposal`, `cancel_proposal`,
//! `list_inbox_assistants`; `docs/async-proposal-queue-design.md`).
//! There is deliberately no approval tool here: approving a staged
//! proposal is desktop-only, in Inbox Assistants. These tools only
//! read the unified queue and cancel pending staged proposals.
//!
//! Visibility mirrors the design invariants: MCP proposals scope to
//! the visible task owners, Inbox Assistant proposals to the visible
//! mail accounts, and a missing proposal answers identically whether
//! it does not exist or sits on a hidden account.

use super::{
    check_id, fail, input_schema, map_db_error, ok, organize_access_ok, output_schema, parse,
    read_annotations, ToolReturn, UNTRUSTED_GUARD,
};
use crate::agents::{InboxAgentConfig, InboxAgentProposal, ProposalState, RunState};
use crate::db::mcp::McpActivityOutcome;
use crate::db::mcp_proposals::{ListMcpProposalsFilter, McpProposal};
use crate::mcp::host::ToolContext;
use rmcp::model::{JsonObject, Tool};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Page bounds for `list_proposals`; the offset cap keeps the
/// `offset + limit + 1` fetch arithmetic far from overflow.
const LIST_LIMIT_DEFAULT: i64 = 50;
const LIST_LIMIT_MAX: i64 = 100;
const LIST_OFFSET_MAX: i64 = 1_000_000;
/// Payload/result copies in a detail view stop here; bigger values
/// are replaced by a truncation marker (the host enforces the overall
/// response cap on top of this).
const DETAIL_JSON_MAX_CHARS: usize = 8192;

// ---- definitions -----------------------------------------------------------

pub fn tool_definitions() -> Vec<Tool> {
    vec![
        define_list_proposals(),
        define_get_proposal(),
        define_cancel_proposal(),
        define_list_inbox_assistants(),
    ]
}

const KNOWN_TOOLS: &[&str] = &[
    "list_proposals",
    "get_proposal",
    "cancel_proposal",
    "list_inbox_assistants",
];

pub fn is_known_tool(name: &str) -> bool {
    KNOWN_TOOLS.contains(&name)
}

fn define_list_proposals() -> Tool {
    Tool::new(
        "list_proposals",
        format!(
            "List proposals waiting for human review, newest first: staged connected-assistant proposals (`mcp`) and Inbox Assistants proposals (`inbox_assistants`), or both with `all`. `state` is `pending` (the default), `resolved`, or `all`. Only proposals on accounts visible to this assistant are returned. {UNTRUSTED_GUARD}"
        ),
        std::sync::Arc::new(input_schema::<ListProposalsIn>()),
    )
    .with_raw_output_schema(std::sync::Arc::new(output_schema::<ListProposalsOut>()))
    .with_annotations(read_annotations(false))
}

fn define_get_proposal() -> Tool {
    Tool::new(
        "get_proposal",
        format!(
            "Read one proposal by id, from either source. A proposal that does not exist or is on an account this assistant cannot see answers the same `proposal not found`. {UNTRUSTED_GUARD}"
        ),
        std::sync::Arc::new(input_schema::<GetProposalIn>()),
    )
    .with_raw_output_schema(std::sync::Arc::new(output_schema::<ProposalDetailView>()))
    .with_annotations(read_annotations(false))
}

fn define_cancel_proposal() -> Tool {
    Tool::new(
        "cancel_proposal",
        "Cancel a still-pending staged connected-assistant proposal. Inbox Assistants proposals cannot be canceled here (decline them in the app), and approval is never available over MCP.",
        std::sync::Arc::new(input_schema::<CancelProposalIn>()),
    )
    .with_raw_output_schema(std::sync::Arc::new(output_schema::<ProposalSummaryView>()))
    .with_annotations(super::organize_annotations(false, true))
}

fn define_list_inbox_assistants() -> Tool {
    Tool::new(
        "list_inbox_assistants",
        format!(
            "List the Inbox Assistants (standing review automations) visible to this assistant, with each one's pending proposal count over the visible accounts and its last run when that run covered a visible account. {UNTRUSTED_GUARD}"
        ),
        std::sync::Arc::new(input_schema::<ListInboxAssistantsIn>()),
    )
    .with_raw_output_schema(std::sync::Arc::new(output_schema::<ListInboxAssistantsOut>()))
    .with_annotations(read_annotations(false))
}

// ---- input/output types ----------------------------------------------------

#[derive(Debug, Clone, Deserialize, JsonSchema, Default)]
#[serde(rename_all = "camelCase")]
pub struct ListProposalsIn {
    /// `all` (the default), `mcp`, or `inbox_assistants`.
    #[serde(default)]
    pub source: Option<String>,
    /// `pending` (the default), `resolved`, or `all`.
    #[serde(default)]
    pub state: Option<String>,
    /// Restrict to one visible account.
    #[serde(default)]
    pub account_id: Option<String>,
    #[serde(default)]
    pub limit: Option<i64>,
    #[serde(default)]
    pub offset: Option<i64>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema, Default)]
#[serde(rename_all = "camelCase")]
pub struct GetProposalIn {
    pub proposal_id: String,
}

#[derive(Debug, Clone, Deserialize, JsonSchema, Default)]
#[serde(rename_all = "camelCase")]
pub struct CancelProposalIn {
    pub proposal_id: String,
}

#[derive(Debug, Clone, Deserialize, JsonSchema, Default)]
#[serde(rename_all = "camelCase")]
pub struct ListInboxAssistantsIn {
    /// Restrict pending counts (and the assistant list) to one visible
    /// account.
    #[serde(default)]
    pub account_id: Option<String>,
}

/// One proposal in a list page, from either source.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ProposalSummaryView {
    /// `mcp` or `inbox_assistants`.
    pub source: String,
    pub id: String,
    /// `send_draft`, `calendar_create`, `calendar_update`, or an Inbox
    /// Assistants kind such as `draft_reply`.
    pub kind: String,
    pub state: String,
    pub account_id: String,
    pub title: String,
    /// RFC 3339 UTC.
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ListProposalsOut {
    pub proposals: Vec<ProposalSummaryView>,
    pub has_more: bool,
}

/// One proposal with its review-relevant detail, bounded so a large
/// recorded payload cannot crowd out the response cap.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ProposalDetailView {
    /// `mcp` or `inbox_assistants`.
    pub source: String,
    pub id: String,
    pub kind: String,
    pub state: String,
    pub account_id: String,
    pub title: String,
    pub summary: Option<String>,
    pub reason: Option<String>,
    /// RFC 3339 UTC.
    pub created_at: String,
    pub expires_at: Option<String>,
    pub resolved_at: Option<String>,
    pub error: Option<String>,
    /// Staged connected-assistant proposals only.
    pub client_name: Option<String>,
    pub token_label: Option<String>,
    pub payload: serde_json::Map<String, serde_json::Value>,
    pub result: Option<serde_json::Map<String, serde_json::Value>>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct LastRunView {
    pub account_id: Option<String>,
    pub state: String,
    pub error: Option<String>,
    pub scanned: i64,
    pub proposed: i64,
    /// RFC 3339 UTC.
    pub finished_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct InboxAssistantView {
    pub agent_id: String,
    pub name: String,
    pub enabled: bool,
    /// The account this assistant is pinned to, when it is one of the
    /// visible accounts.
    pub account_id: Option<String>,
    /// Pending proposals over the visible accounts only.
    pub pending_count: i64,
    /// Omitted when the last run covered only a hidden account.
    pub last_run: Option<LastRunView>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ListInboxAssistantsOut {
    pub runner_enabled: bool,
    pub assistants: Vec<InboxAssistantView>,
}

// ---- shared helpers --------------------------------------------------------

fn read_ok(context: &ToolContext) -> Result<(), ToolReturn> {
    context
        .require_access(crate::db::mcp::McpAccessLevel::ReadOnly)
        .map_err(|error| fail(error, McpActivityOutcome::Refused, None, None, None))
}

/// Case-insensitive membership: account spellings differ between the
/// mail list, the calendar list, and stored proposal rows.
fn contains_ci(accounts: &[String], needle: &str) -> bool {
    accounts
        .iter()
        .any(|account| account.eq_ignore_ascii_case(needle))
}

fn unix_to_rfc3339(seconds: i64) -> String {
    chrono::DateTime::from_timestamp(seconds, 0)
        .map(|time| time.to_rfc3339())
        .unwrap_or_else(|| "1970-01-01T00:00:00+00:00".to_string())
}

fn rfc3339_to_utc(text: &str) -> chrono::DateTime<chrono::Utc> {
    chrono::DateTime::parse_from_rfc3339(text)
        .map(|time| time.with_timezone(&chrono::Utc))
        .unwrap_or(chrono::DateTime::UNIX_EPOCH)
}

fn unix_to_utc(seconds: i64) -> chrono::DateTime<chrono::Utc> {
    chrono::DateTime::from_timestamp(seconds, 0).unwrap_or(chrono::DateTime::UNIX_EPOCH)
}

/// Newest first across both sources at full timestamp precision; id
/// breaks exact ties so pagination agrees with each source's SQL order.
fn merge_and_page(
    mut merged: Vec<(chrono::DateTime<chrono::Utc>, ProposalSummaryView)>,
    page_offset: usize,
    page_limit: usize,
) -> (Vec<ProposalSummaryView>, bool) {
    merged.sort_by(|left, right| {
        right
            .0
            .cmp(&left.0)
            .then_with(|| right.1.id.cmp(&left.1.id))
    });
    let has_more = merged.len() > page_offset + page_limit;
    let page = merged
        .into_iter()
        .skip(page_offset)
        .take(page_limit)
        .map(|(_, view)| view)
        .collect();
    (page, has_more)
}

/// Caps a recorded payload/result for a detail view. Oversized values
/// collapse to a marker instead of a half-cut JSON text. Non-object
/// JSON values are wrapped so the schema stays a strict object.
fn bounded_json(value: serde_json::Value) -> serde_json::Map<String, serde_json::Value> {
    let text = serde_json::to_string(&value).unwrap_or_default();
    if text.chars().count() > DETAIL_JSON_MAX_CHARS {
        let mut truncated = serde_json::Map::new();
        truncated.insert("truncated".to_string(), serde_json::Value::Bool(true));
        return truncated;
    }
    match value {
        serde_json::Value::Object(map) => map,
        other => {
            let mut wrapped = serde_json::Map::new();
            wrapped.insert("value".to_string(), other);
            wrapped
        }
    }
}

fn mcp_summary(proposal: &McpProposal) -> ProposalSummaryView {
    ProposalSummaryView {
        source: "mcp".to_string(),
        id: proposal.id.clone(),
        kind: proposal.kind.as_str().to_string(),
        state: proposal.state.as_str().to_string(),
        account_id: proposal.account_id.clone(),
        title: proposal.title.clone(),
        created_at: proposal.created_at.clone(),
    }
}

fn inbox_summary(proposal: &InboxAgentProposal) -> ProposalSummaryView {
    ProposalSummaryView {
        source: "inbox_assistants".to_string(),
        id: proposal.id.clone(),
        kind: proposal.kind.as_str().to_string(),
        state: proposal.state.as_str().to_string(),
        account_id: proposal.account_id.clone(),
        title: proposal.headline.clone(),
        created_at: unix_to_rfc3339(proposal.created_at),
    }
}

fn mcp_detail(proposal: &McpProposal) -> ProposalDetailView {
    ProposalDetailView {
        source: "mcp".to_string(),
        id: proposal.id.clone(),
        kind: proposal.kind.as_str().to_string(),
        state: proposal.state.as_str().to_string(),
        account_id: proposal.account_id.clone(),
        title: proposal.title.clone(),
        summary: if proposal.summary.trim().is_empty() {
            None
        } else {
            Some(proposal.summary.clone())
        },
        reason: proposal.reason.clone(),
        created_at: proposal.created_at.clone(),
        expires_at: Some(proposal.expires_at.clone()),
        resolved_at: proposal.resolved_at.clone(),
        error: proposal.error.clone(),
        client_name: Some(proposal.client_name.clone()),
        token_label: proposal.token_label.clone(),
        payload: bounded_json(proposal.payload_json.clone()),
        result: proposal.result_json.clone().map(bounded_json),
    }
}

fn inbox_detail(proposal: &InboxAgentProposal) -> ProposalDetailView {
    let expires_at = proposal
        .created_at
        .checked_add(proposal.kind.expires_after_secs())
        .unwrap_or(i64::MAX);
    ProposalDetailView {
        source: "inbox_assistants".to_string(),
        id: proposal.id.clone(),
        kind: proposal.kind.as_str().to_string(),
        state: proposal.state.as_str().to_string(),
        account_id: proposal.account_id.clone(),
        title: proposal.headline.clone(),
        summary: proposal.payload.summary.clone(),
        reason: if proposal.reason.trim().is_empty() {
            None
        } else {
            Some(proposal.reason.clone())
        },
        created_at: unix_to_rfc3339(proposal.created_at),
        expires_at: Some(unix_to_rfc3339(expires_at)),
        resolved_at: if proposal.state == ProposalState::Pending {
            None
        } else {
            Some(unix_to_rfc3339(proposal.updated_at))
        },
        error: None,
        client_name: None,
        token_label: None,
        payload: bounded_json(
            serde_json::to_value(&proposal.payload).unwrap_or(serde_json::Value::Null),
        ),
        result: None,
    }
}

fn run_state_str(state: RunState) -> &'static str {
    match state {
        RunState::Queued => "queued",
        RunState::Running => "running",
        RunState::Paused => "paused",
        RunState::Completed => "completed",
        RunState::Failed => "failed",
        RunState::Cancelled => "cancelled",
    }
}

/// The bounded view of one Inbox Assistant over the visible accounts.
/// An assistant pinned to a hidden account is omitted entirely; a
/// last run that covered only a hidden account is dropped rather than
/// summarized, so neither its account nor its counts can leak.
fn assistant_view(
    config: &InboxAgentConfig,
    proposals: &[InboxAgentProposal],
    visible: &[String],
    all_accounts_visible: bool,
) -> Option<InboxAssistantView> {
    if let Some(account) = &config.account_id {
        if !contains_ci(visible, account) {
            return None;
        }
    }
    let pending_count = proposals
        .iter()
        .filter(|proposal| {
            proposal.agent_id == config.agent_id
                && proposal.state == ProposalState::Pending
                && contains_ci(visible, &proposal.account_id)
        })
        .count() as i64;
    let last_run = config.last_run.as_ref().and_then(|run| {
        if visible.is_empty() {
            return None;
        }
        match &run.account_id {
            Some(account) => {
                if !contains_ci(visible, account) {
                    return None;
                }
            }
            None => {
                // An un-scoped run aggregates every account, so omit it
                // whenever any account is hidden or filtered out.
                if !all_accounts_visible {
                    return None;
                }
            }
        }
        Some(LastRunView {
            account_id: run.account_id.clone(),
            state: run_state_str(run.state).to_string(),
            error: run.error.clone(),
            scanned: run.scanned,
            proposed: run.proposed,
            finished_at: unix_to_rfc3339(run.finished_at),
        })
    });
    Some(InboxAssistantView {
        agent_id: config.agent_id.as_str().to_string(),
        name: config.name.clone(),
        enabled: config.enabled,
        account_id: config.account_id.clone(),
        pending_count,
        last_run,
    })
}

// ---- dispatch --------------------------------------------------------------

pub async fn dispatch(
    context: &ToolContext,
    name: &str,
    arguments: Option<JsonObject>,
) -> ToolReturn {
    match name {
        "list_proposals" => list_proposals(context, arguments).await,
        "get_proposal" => get_proposal(context, arguments).await,
        "cancel_proposal" => cancel_proposal(context, arguments).await,
        "list_inbox_assistants" => list_inbox_assistants(context, arguments).await,
        other => fail(
            format!("unknown tool: {other}"),
            McpActivityOutcome::Refused,
            None,
            None,
            None,
        ),
    }
}

async fn list_proposals(context: &ToolContext, arguments: Option<JsonObject>) -> ToolReturn {
    if let Err(ret) = read_ok(context) {
        return ret;
    }
    let input: ListProposalsIn = match parse(arguments) {
        Ok(input) => input,
        Err(ret) => return ret,
    };
    let source = input.source.as_deref().unwrap_or("all");
    if !matches!(source, "all" | "mcp" | "inbox_assistants") {
        return fail(
            "source must be one of all, mcp, or inbox_assistants",
            McpActivityOutcome::Refused,
            input.account_id.as_deref(),
            None,
            None,
        );
    }
    let state = input.state.as_deref().unwrap_or("pending");
    if !matches!(state, "pending" | "resolved" | "all") {
        return fail(
            "state must be one of pending, resolved, or all",
            McpActivityOutcome::Refused,
            input.account_id.as_deref(),
            None,
            None,
        );
    }
    if let Some(account) = &input.account_id {
        if let Err(ret) = check_id("accountId", account) {
            return ret;
        }
    }
    let limit = input
        .limit
        .unwrap_or(LIST_LIMIT_DEFAULT)
        .clamp(1, LIST_LIMIT_MAX);
    let offset = input.offset.unwrap_or(0).clamp(0, LIST_OFFSET_MAX);
    // One extra row past the page decides hasMore exactly.
    let fetch = (offset + limit + 1) as usize;
    let page_offset = offset as usize;
    let page_limit = limit as usize;

    let visible_owners = context.visible_task_owner_ids().await;
    let visible_accounts = context.visible_account_ids().await;
    let include_mcp = source == "all" || source == "mcp";
    let include_inbox = source == "all" || source == "inbox_assistants";
    // A requested account hidden from both visibility sets refuses;
    // hidden from one set only empties that source's side.
    let (mcp_accounts, inbox_accounts) = match &input.account_id {
        Some(account) => {
            let owner_visible = contains_ci(&visible_owners, account);
            let account_visible = contains_ci(&visible_accounts, account);
            if !owner_visible && !account_visible {
                return fail(
                    "account not visible",
                    McpActivityOutcome::Refused,
                    Some(account),
                    None,
                    None,
                );
            }
            (
                if include_mcp {
                    Some(if owner_visible {
                        vec![account.clone()]
                    } else {
                        Vec::new()
                    })
                } else {
                    None
                },
                if include_inbox && account_visible {
                    vec![account.clone()]
                } else {
                    Vec::new()
                },
            )
        }
        None => (
            if include_mcp {
                Some(visible_owners.clone())
            } else {
                None
            },
            if include_inbox {
                visible_accounts.clone()
            } else {
                Vec::new()
            },
        ),
    };

    let mut merged: Vec<(chrono::DateTime<chrono::Utc>, ProposalSummaryView)> = Vec::new();
    if let Some(accounts) = mcp_accounts.clone() {
        let filter = ListMcpProposalsFilter {
            state: state.to_string(),
            account_ids: Some(accounts),
            limit: fetch,
            offset: 0,
        };
        let database = context.database.clone();
        match crate::run_database_task(move || database.list_mcp_proposals(&filter)).await {
            Ok(rows) => {
                for proposal in &rows {
                    merged.push((rfc3339_to_utc(&proposal.created_at), mcp_summary(proposal)));
                }
            }
            Err(error) => {
                let (message, outcome) = map_db_error(error);
                return fail(message, outcome, input.account_id.as_deref(), None, None);
            }
        }
    }
    if include_inbox && !inbox_accounts.is_empty() {
        let database = context.database.clone();
        let state_text = state.to_string();
        let rows = crate::run_database_task(move || {
            database.list_inbox_agent_proposals_for_accounts(&inbox_accounts, &state_text, fetch, 0)
        })
        .await;
        match rows {
            Ok(rows) => {
                for proposal in &rows {
                    merged.push((unix_to_utc(proposal.created_at), inbox_summary(proposal)));
                }
            }
            Err(error) => {
                let (message, outcome) = map_db_error(error);
                return fail(message, outcome, input.account_id.as_deref(), None, None);
            }
        }
    }
    let (page, has_more) = merge_and_page(merged, page_offset, page_limit);
    let count = page.len() as i64;
    ok(
        ListProposalsOut {
            proposals: page,
            has_more,
        },
        input.account_id.as_deref(),
        None,
        None,
        Some(count),
    )
}

async fn get_proposal(context: &ToolContext, arguments: Option<JsonObject>) -> ToolReturn {
    if let Err(ret) = read_ok(context) {
        return ret;
    }
    let input: GetProposalIn = match parse(arguments) {
        Ok(input) => input,
        Err(ret) => return ret,
    };
    if let Err(ret) = check_id("proposalId", &input.proposal_id) {
        return ret;
    }
    let owners = context.visible_task_owner_ids().await;
    let database = context.database.clone();
    let id = input.proposal_id.clone();
    match crate::run_database_task(move || database.get_mcp_proposal(&id)).await {
        Ok(Some(proposal)) => {
            if contains_ci(&owners, &proposal.account_id) {
                let account_id = proposal.account_id.clone();
                return ok(mcp_detail(&proposal), Some(&account_id), None, None, None);
            }
        }
        Ok(None) => {}
        Err(error) => {
            let (message, outcome) = map_db_error(error);
            return fail(message, outcome, None, None, None);
        }
    }
    let accounts = context.visible_account_ids().await;
    let database = context.database.clone();
    let id = input.proposal_id.clone();
    match crate::run_database_task(move || {
        database.get_inbox_agent_proposal_for_accounts(&id, &accounts)
    })
    .await
    {
        Ok(Some(proposal)) => {
            let account_id = proposal.account_id.clone();
            ok(inbox_detail(&proposal), Some(&account_id), None, None, None)
        }
        Ok(None) => fail(
            "proposal not found",
            McpActivityOutcome::Refused,
            None,
            None,
            None,
        ),
        Err(error) => {
            let (message, outcome) = map_db_error(error);
            fail(message, outcome, None, None, None)
        }
    }
}

async fn cancel_proposal(context: &ToolContext, arguments: Option<JsonObject>) -> ToolReturn {
    if let Err(ret) = organize_access_ok(context) {
        return ret;
    }
    let input: CancelProposalIn = match parse(arguments) {
        Ok(input) => input,
        Err(ret) => return ret,
    };
    if let Err(ret) = check_id("proposalId", &input.proposal_id) {
        return ret;
    }
    let owners = context.visible_task_owner_ids().await;
    let database = context.database.clone();
    let id = input.proposal_id.clone();
    match crate::run_database_task(move || database.cancel_mcp_proposal(&id, &owners)).await {
        Ok(Some(canceled)) => {
            crate::services::proposals::emit_proposals_changed(&context.events);
            let account_id = canceled.account_id.clone();
            ok(mcp_summary(&canceled), Some(&account_id), None, None, None)
        }
        Ok(None) => {
            // Missing, hidden, and not-an-MCP-proposal must not be
            // distinguishable beyond the inbox-assistants hint a
            // visible inbox proposal earns.
            let accounts = context.visible_account_ids().await;
            let database = context.database.clone();
            let id = input.proposal_id.clone();
            match crate::run_database_task(move || {
                database.get_inbox_agent_proposal_for_accounts(&id, &accounts)
            })
            .await
            {
                Ok(Some(_proposal)) => fail(
                    "only staged connected-assistant proposals can be canceled",
                    McpActivityOutcome::Refused,
                    None,
                    None,
                    None,
                ),
                Ok(None) => fail(
                    "proposal not found",
                    McpActivityOutcome::Refused,
                    None,
                    None,
                    None,
                ),
                Err(error) => {
                    let (message, outcome) = map_db_error(error);
                    fail(message, outcome, None, None, None)
                }
            }
        }
        Err(error) => {
            let (message, outcome) = map_db_error(error);
            fail(message, outcome, None, None, None)
        }
    }
}

async fn list_inbox_assistants(context: &ToolContext, arguments: Option<JsonObject>) -> ToolReturn {
    if let Err(ret) = read_ok(context) {
        return ret;
    }
    let input: ListInboxAssistantsIn = match parse(arguments) {
        Ok(input) => input,
        Err(ret) => return ret,
    };
    let visible = match &input.account_id {
        Some(account) => {
            if let Err(ret) = check_id("accountId", account) {
                return ret;
            }
            if !context.is_account_visible(account).await {
                return fail(
                    "account not visible",
                    McpActivityOutcome::Refused,
                    Some(account),
                    None,
                    None,
                );
            }
            vec![account.clone()]
        }
        None => context.visible_account_ids().await,
    };
    let database = context.database.clone();
    let visible_for_check = visible.clone();
    let all_accounts_visible = if visible_for_check.is_empty() {
        false
    } else {
        crate::run_database_task(move || database.list_accounts())
            .await
            .map(|accounts| {
                accounts
                    .iter()
                    .all(|account| contains_ci(&visible_for_check, &account.email))
            })
            .unwrap_or(false)
    };
    let database = context.database.clone();
    let snapshot =
        match crate::run_database_task(move || database.inbox_agents_snapshot(None)).await {
            Ok(snapshot) => snapshot,
            Err(error) => {
                let (message, outcome) = map_db_error(error);
                return fail(message, outcome, input.account_id.as_deref(), None, None);
            }
        };
    let assistants: Vec<InboxAssistantView> = snapshot
        .agents
        .iter()
        .filter_map(|config| {
            assistant_view(config, &snapshot.proposals, &visible, all_accounts_visible)
        })
        .collect();
    let count = assistants.len() as i64;
    ok(
        ListInboxAssistantsOut {
            runner_enabled: snapshot.runner_enabled,
            assistants,
        },
        input.account_id.as_deref(),
        None,
        None,
        Some(count),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agents::{AgentId, InboxAgentLastRun, ProposalKind, ProposalPayload};
    use crate::db::mcp::{McpAccessLevel, McpSettings};
    use crate::db::mcp_proposals::{McpProposalKind, McpProposalState, NewMcpProposal};
    use crate::db::Database;
    use crate::runtime_events::BroadcastEventSink;
    use rmcp::model::ContentBlock;
    use std::collections::BTreeSet;
    use std::sync::{Arc, RwLock};

    const YOU: &str = "you@example.com";
    const HIDDEN: &str = "hidden@example.com";
    const CALONLY: &str = "cal@example.com";

    struct Harness {
        database: Arc<Database>,
        context: ToolContext,
        receiver: tokio::sync::broadcast::Receiver<crate::runtime_events::RuntimeEvent>,
    }

    fn harness(access: McpAccessLevel) -> Harness {
        let database = Arc::new(Database::open_memory());
        database.adopt_account(YOU).unwrap();
        database.adopt_account(HIDDEN).unwrap();
        database.adopt_calendar_account(CALONLY).unwrap();
        let sink = Arc::new(BroadcastEventSink::new());
        let receiver = sink.subscribe();
        let correspondence = crate::correspondence::Correspondence {
            sending_identity: Arc::new(|_| Ok("test@example.com".to_string())),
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
        let visible: BTreeSet<String> = [YOU, CALONLY].iter().map(|s| s.to_string()).collect();
        let settings = McpSettings {
            enabled: true,
            access_level: access,
            visible_accounts: Some(visible),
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
            session_id: "proposal-test-session".to_string(),
            approvals: Arc::new(crate::mcp::approval::ApprovalRegistry::new()),
            tool_call_permits: Arc::new(tokio::sync::Semaphore::new(
                crate::mcp::policy::MAX_CONCURRENT_TOOL_CALLS,
            )),
            session_auth: Arc::new(RwLock::new(crate::mcp::host::SessionAuth::Interactive)),
        };
        Harness {
            database,
            context,
            receiver,
        }
    }

    fn seed_mcp(database: &Database, account: &str, kind: McpProposalKind) -> McpProposal {
        database
            .create_mcp_proposal(&NewMcpProposal {
                kind,
                account_id: account.into(),
                client_name: "Test Client".into(),
                client_version: "1.0".into(),
                token_id: Some("tok-1".into()),
                token_label: Some("worker".into()),
                title: "Staged title".into(),
                summary: "A staged proposal".into(),
                reason: Some("please review".into()),
                payload_json: serde_json::json!({ "draftId": "d1", "revision": 1 }),
            })
            .unwrap()
    }

    fn seed_inbox(
        database: &Database,
        account: &str,
        tag: &str,
        headline: &str,
        created_at: i64,
    ) -> String {
        let provider = format!("thread-{tag}");
        database
            .upsert_thread(
                account,
                &[crate::db::test_support::message(
                    &format!("msg-{tag}"),
                    &provider,
                    "2026-09-21T00:00:00Z",
                    "body",
                )],
            )
            .unwrap();
        let thread_id = format!("{account}:{provider}");
        let revision = database
            .get_thread(&thread_id)
            .unwrap()
            .thread
            .last_message_at;
        let mut payload = ProposalPayload::default();
        payload.summary = Some("Inbox summary".into());
        database
            .save_inbox_agent_proposal(
                AgentId::StaleReads,
                account,
                &thread_id,
                &revision,
                ProposalKind::ArchiveWithSummary,
                headline,
                "inbox reason",
                &payload,
                &[],
                created_at,
            )
            .unwrap();
        database
            .list_inbox_agent_proposals_for_accounts(&[account.to_string()], "all", 50, 0)
            .unwrap()
            .into_iter()
            .find(|proposal| proposal.headline == headline)
            .expect("seeded inbox proposal")
            .id
    }

    async fn call(context: &ToolContext, name: &str, args: serde_json::Value) -> ToolReturn {
        let object = match args {
            serde_json::Value::Object(map) => map,
            _ => serde_json::Map::new(),
        };
        dispatch(context, name, Some(object)).await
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

    fn now_ts() -> i64 {
        chrono::Utc::now().timestamp()
    }

    #[tokio::test]
    async fn list_merges_sources_newest_first_and_pages_exactly() {
        let harness = harness(McpAccessLevel::ReadOrganize);
        let first = seed_mcp(&harness.database, YOU, McpProposalKind::SendDraft);
        let second = seed_mcp(&harness.database, YOU, McpProposalKind::CalendarCreate);
        let older_inbox = seed_inbox(
            &harness.database,
            YOU,
            "old",
            "Older inbox proposal",
            now_ts() - 7200,
        );
        let hidden_mcp = seed_mcp(&harness.database, HIDDEN, McpProposalKind::SendDraft);
        let hidden_inbox = seed_inbox(
            &harness.database,
            HIDDEN,
            "hidden",
            "Hidden inbox proposal",
            now_ts(),
        );

        let page1: ListProposalsOut = structured(
            &call(
                &harness.context,
                "list_proposals",
                serde_json::json!({ "limit": 2, "offset": 0 }),
            )
            .await,
        );
        assert_eq!(page1.proposals.len(), 2);
        assert!(page1.has_more, "a third visible proposal remains");

        let page2: ListProposalsOut = structured(
            &call(
                &harness.context,
                "list_proposals",
                serde_json::json!({ "limit": 2, "offset": 2 }),
            )
            .await,
        );
        assert!(!page2.has_more);
        // The older inbox proposal sorts last across the merge.
        assert_eq!(page2.proposals.len(), 1);
        assert_eq!(page2.proposals[0].id, older_inbox);
        assert_eq!(page2.proposals[0].source, "inbox_assistants");
        assert_eq!(page2.proposals[0].kind, "archive_with_summary");

        let mut ids: Vec<String> = page1
            .proposals
            .iter()
            .chain(page2.proposals.iter())
            .map(|proposal| proposal.id.clone())
            .collect();
        ids.sort();
        let mut expected = vec![first.id.clone(), second.id.clone(), older_inbox.clone()];
        expected.sort();
        assert_eq!(ids, expected, "pages cover the visible set exactly once");
        assert!(!ids.contains(&hidden_mcp.id));
        assert!(!ids.contains(&hidden_inbox));

        let empty: ListProposalsOut = structured(
            &call(
                &harness.context,
                "list_proposals",
                serde_json::json!({ "source": "mcp", "accountId": CALONLY }),
            )
            .await,
        );
        assert!(empty.proposals.is_empty());
        assert!(!empty.has_more);
    }

    #[tokio::test]
    async fn list_scopes_by_source_state_and_account() {
        let harness = harness(McpAccessLevel::ReadOrganize);
        let pending = seed_mcp(&harness.database, YOU, McpProposalKind::SendDraft);
        let resolved = seed_mcp(&harness.database, YOU, McpProposalKind::CalendarCreate);
        harness
            .database
            .transition_mcp_proposal(&resolved.id, McpProposalState::Declined, None, None)
            .unwrap()
            .unwrap();
        let calendar_only = seed_mcp(&harness.database, CALONLY, McpProposalKind::SendDraft);
        let inbox_id = seed_inbox(&harness.database, YOU, "scope", "Scoped inbox", now_ts());

        let mcp_pending: ListProposalsOut = structured(
            &call(
                &harness.context,
                "list_proposals",
                serde_json::json!({ "source": "mcp", "state": "pending" }),
            )
            .await,
        );
        let ids: Vec<&str> = mcp_pending
            .proposals
            .iter()
            .map(|proposal| proposal.id.as_str())
            .collect();
        assert!(ids.contains(&pending.id.as_str()));
        assert!(ids.contains(&calendar_only.id.as_str()));
        assert!(!ids.contains(&resolved.id.as_str()));
        assert!(!ids.contains(&inbox_id.as_str()));

        let mcp_resolved: ListProposalsOut = structured(
            &call(
                &harness.context,
                "list_proposals",
                serde_json::json!({ "source": "mcp", "state": "resolved" }),
            )
            .await,
        );
        assert_eq!(mcp_resolved.proposals.len(), 1);
        assert_eq!(mcp_resolved.proposals[0].id, resolved.id);
        assert_eq!(mcp_resolved.proposals[0].state, "declined");

        // A calendar-only visible owner answers on the MCP side and
        // contributes nothing on the Inbox Assistants side.
        let scoped: ListProposalsOut = structured(
            &call(
                &harness.context,
                "list_proposals",
                serde_json::json!({ "accountId": CALONLY }),
            )
            .await,
        );
        assert_eq!(scoped.proposals.len(), 1);
        assert_eq!(scoped.proposals[0].id, calendar_only.id);
        assert_eq!(scoped.proposals[0].source, "mcp");

        let hidden = call(
            &harness.context,
            "list_proposals",
            serde_json::json!({ "accountId": "ghost@example.com" }),
        )
        .await;
        assert_eq!(hidden.result.is_error, Some(true));
        assert_eq!(error_text(&hidden), "account not visible");
        assert_eq!(hidden.outcome, McpActivityOutcome::Refused);

        let bogus = call(
            &harness.context,
            "list_proposals",
            serde_json::json!({ "source": "bogus" }),
        )
        .await;
        assert_eq!(bogus.result.is_error, Some(true));
        assert!(error_text(&bogus).contains("source must be one of"));
    }

    #[tokio::test]
    async fn get_missing_and_hidden_proposals_answer_identically() {
        let harness = harness(McpAccessLevel::ReadOnly);
        let visible = seed_mcp(&harness.database, YOU, McpProposalKind::SendDraft);
        let hidden = seed_mcp(&harness.database, HIDDEN, McpProposalKind::SendDraft);
        let inbox_created = now_ts() - 3600;
        let inbox_id = seed_inbox(
            &harness.database,
            YOU,
            "getme",
            "Readable inbox proposal",
            inbox_created,
        );

        let detail: ProposalDetailView = structured(
            &call(
                &harness.context,
                "get_proposal",
                serde_json::json!({ "proposalId": visible.id }),
            )
            .await,
        );
        assert_eq!(detail.source, "mcp");
        assert_eq!(detail.kind, "send_draft");
        assert_eq!(detail.state, "pending");
        assert_eq!(detail.token_label.as_deref(), Some("worker"));
        assert_eq!(detail.client_name.as_deref(), Some("Test Client"));
        assert_eq!(detail.reason.as_deref(), Some("please review"));
        assert_eq!(detail.payload["draftId"], "d1");
        assert!(detail.expires_at.is_some());
        assert!(detail.resolved_at.is_none());

        let inbox_detail: ProposalDetailView = structured(
            &call(
                &harness.context,
                "get_proposal",
                serde_json::json!({ "proposalId": inbox_id }),
            )
            .await,
        );
        assert_eq!(inbox_detail.source, "inbox_assistants");
        assert_eq!(inbox_detail.title, "Readable inbox proposal");
        assert_eq!(inbox_detail.created_at, unix_to_rfc3339(inbox_created));
        assert_eq!(inbox_detail.summary.as_deref(), Some("Inbox summary"));
        assert!(inbox_detail.client_name.is_none());

        let missing = call(
            &harness.context,
            "get_proposal",
            serde_json::json!({ "proposalId": "does-not-exist" }),
        )
        .await;
        let hidden_result = call(
            &harness.context,
            "get_proposal",
            serde_json::json!({ "proposalId": hidden.id }),
        )
        .await;
        assert_eq!(error_text(&missing), "proposal not found");
        assert_eq!(error_text(&hidden_result), error_text(&missing));
        assert_eq!(missing.outcome, McpActivityOutcome::Refused);
        assert_eq!(hidden_result.outcome, McpActivityOutcome::Refused);
    }

    #[tokio::test]
    async fn cancel_proposal_happy_path_and_guards() {
        let mut harness = harness(McpAccessLevel::ReadOrganize);
        let staged = seed_mcp(&harness.database, YOU, McpProposalKind::SendDraft);
        let inbox_id = seed_inbox(
            &harness.database,
            YOU,
            "cancelme",
            "Uncancelable inbox proposal",
            now_ts(),
        );
        let hidden = seed_mcp(&harness.database, HIDDEN, McpProposalKind::SendDraft);

        let canceled: ProposalSummaryView = structured(
            &call(
                &harness.context,
                "cancel_proposal",
                serde_json::json!({ "proposalId": staged.id }),
            )
            .await,
        );
        assert_eq!(canceled.id, staged.id);
        assert_eq!(canceled.state, "canceled");
        assert_eq!(
            harness
                .database
                .get_mcp_proposal(&staged.id)
                .unwrap()
                .unwrap()
                .state,
            McpProposalState::Canceled
        );
        match harness.receiver.try_recv() {
            Ok(event) => assert_eq!(event.event, "mcp-proposals-changed"),
            Err(error) => panic!("expected a proposals-changed event: {error}"),
        }

        // Already resolved: a clear refusal, not a silent no-op.
        let again = call(
            &harness.context,
            "cancel_proposal",
            serde_json::json!({ "proposalId": staged.id }),
        )
        .await;
        assert_eq!(again.result.is_error, Some(true), "{}", error_text(&again));
        assert_eq!(again.outcome, McpActivityOutcome::Refused);

        // Inbox Assistants proposals refuse with their own message.
        let inbox = call(
            &harness.context,
            "cancel_proposal",
            serde_json::json!({ "proposalId": inbox_id }),
        )
        .await;
        assert_eq!(
            error_text(&inbox),
            "only staged connected-assistant proposals can be canceled"
        );

        // Hidden and missing stay indistinguishable, and nothing moves.
        let hidden_result = call(
            &harness.context,
            "cancel_proposal",
            serde_json::json!({ "proposalId": hidden.id }),
        )
        .await;
        let missing = call(
            &harness.context,
            "cancel_proposal",
            serde_json::json!({ "proposalId": "does-not-exist" }),
        )
        .await;
        assert_eq!(error_text(&hidden_result), "proposal not found");
        assert_eq!(error_text(&hidden_result), error_text(&missing));
        assert_eq!(
            harness
                .database
                .get_mcp_proposal(&hidden.id)
                .unwrap()
                .unwrap()
                .state,
            McpProposalState::Pending
        );

        // Read-only sessions cannot cancel at all.
        harness.context.settings.write().unwrap().access_level = McpAccessLevel::ReadOnly;
        let refused = call(
            &harness.context,
            "cancel_proposal",
            serde_json::json!({ "proposalId": staged.id }),
        )
        .await;
        assert_eq!(refused.result.is_error, Some(true));
        assert_eq!(refused.outcome, McpActivityOutcome::Refused);
    }

    #[tokio::test]
    async fn list_inbox_assistants_scopes_counts_and_configs() {
        let harness = harness(McpAccessLevel::ReadOnly);
        seed_inbox(&harness.database, YOU, "a1", "Pending one", now_ts());
        seed_inbox(&harness.database, YOU, "a2", "Pending two", now_ts());
        seed_inbox(&harness.database, HIDDEN, "a3", "Hidden pending", now_ts());
        // Pin an assistant to the hidden account: it must disappear.
        let current = harness
            .database
            .get_inbox_agent_config(AgentId::AgingReplies)
            .unwrap();
        harness
            .database
            .update_inbox_agent_config(
                &crate::agents::UpdateInboxAgentConfig {
                    agent_id: current.agent_id,
                    enabled: current.enabled,
                    age_days: current.age_days,
                    max_threads_per_run: current.max_threads_per_run,
                    include_starred: current.include_starred,
                    account_id: Some(HIDDEN.to_string()),
                    schedule_hours: current.schedule_hours,
                },
                now_ts(),
            )
            .unwrap();

        let out: ListInboxAssistantsOut = structured(
            &call(
                &harness.context,
                "list_inbox_assistants",
                serde_json::json!({}),
            )
            .await,
        );
        let stale_reads = out
            .assistants
            .iter()
            .find(|assistant| assistant.agent_id == "stale_reads")
            .expect("stale reads assistant");
        assert_eq!(
            stale_reads.pending_count, 2,
            "hidden pending proposals never count"
        );
        assert!(
            out.assistants
                .iter()
                .all(|assistant| assistant.agent_id != "aging_replies"),
            "an assistant pinned to a hidden account is omitted"
        );
        assert!(out
            .assistants
            .iter()
            .all(|assistant| assistant.account_id.as_deref() != Some(HIDDEN)));

        let scoped: ListInboxAssistantsOut = structured(
            &call(
                &harness.context,
                "list_inbox_assistants",
                serde_json::json!({ "accountId": YOU }),
            )
            .await,
        );
        let scoped_stale = scoped
            .assistants
            .iter()
            .find(|assistant| assistant.agent_id == "stale_reads")
            .expect("stale reads assistant");
        assert_eq!(scoped_stale.pending_count, 2);

        let hidden = call(
            &harness.context,
            "list_inbox_assistants",
            serde_json::json!({ "accountId": HIDDEN }),
        )
        .await;
        assert_eq!(hidden.result.is_error, Some(true));
        assert_eq!(error_text(&hidden), "account not visible");
    }

    #[test]
    fn assistant_view_masks_a_hidden_last_run() {
        let config = InboxAgentConfig {
            agent_id: AgentId::StaleReads,
            name: "Stale Reads".into(),
            description: String::new(),
            enabled: true,
            age_days: 7,
            max_threads_per_run: 15,
            include_starred: false,
            account_id: None,
            schedule_hours: None,
            last_run: Some(InboxAgentLastRun {
                account_id: Some(HIDDEN.into()),
                state: RunState::Completed,
                error: None,
                scanned: 9,
                proposed: 3,
                finished_at: 1_700_000_000,
                usage_recorded: false,
                usage: vec![],
            }),
            recent_runs: vec![],
            updated_at: 0,
        };
        let visible = vec![YOU.to_string()];
        let masked =
            assistant_view(&config, &[], &visible, true).expect("config itself is visible");
        assert!(
            masked.last_run.is_none(),
            "hidden last run never summarized"
        );

        let mut shown = config.clone();
        if let Some(run) = shown.last_run.as_mut() {
            run.account_id = Some(YOU.into());
        }
        let view = assistant_view(&shown, &[], &visible, true).expect("visible config");
        let last_run = view.last_run.expect("visible last run");
        assert_eq!(last_run.account_id.as_deref(), Some(YOU));
        assert_eq!(last_run.finished_at, unix_to_rfc3339(1_700_000_000));
        assert_eq!(last_run.state, "completed");

        // An all-accounts last_run (account_id: None) is omitted when
        // any account is hidden or when visible is empty, and included
        // only when every account is visible.
        let mut all_accounts_run = config.clone();
        if let Some(run) = all_accounts_run.last_run.as_mut() {
            run.account_id = None;
        }
        assert!(assistant_view(&all_accounts_run, &[], &visible, false)
            .expect("config visible")
            .last_run
            .is_none());
        assert!(assistant_view(&all_accounts_run, &[], &[], true)
            .expect("config visible")
            .last_run
            .is_none());
        assert!(assistant_view(&all_accounts_run, &[], &visible, true)
            .expect("config visible")
            .last_run
            .is_some());
    }

    #[test]
    fn merge_and_page_keeps_subsecond_order_consistent_with_sql() {
        let make_row = |id: &str, created_at: &str| {
            (
                rfc3339_to_utc(created_at),
                ProposalSummaryView {
                    source: "mcp".into(),
                    id: id.into(),
                    kind: "send_draft".into(),
                    state: "pending".into(),
                    account_id: YOU.into(),
                    title: id.into(),
                    created_at: created_at.into(),
                },
            )
        };
        // Same whole second, with ids ordered oppositely from subsecond timestamps.
        let rows = vec![
            make_row("zzz", "2026-12-20T12:00:00.100Z"),
            make_row("mmm", "2026-12-20T12:00:00.500Z"),
            make_row("aaa", "2026-12-20T12:00:00.900Z"),
        ];
        let (p0, more0) = merge_and_page(rows.clone(), 0, 1);
        let (p1, more1) = merge_and_page(rows.clone(), 1, 1);
        let (p2, more2) = merge_and_page(rows, 2, 1);
        assert_eq!(p0[0].id, "aaa");
        assert!(more0);
        assert_eq!(p1[0].id, "mmm");
        assert!(more1);
        assert_eq!(p2[0].id, "zzz");
        assert!(!more2);
    }

    #[tokio::test]
    async fn read_only_sessions_can_read_the_queue() {
        let harness = harness(McpAccessLevel::ReadOnly);
        let staged = seed_mcp(&harness.database, YOU, McpProposalKind::SendDraft);
        let listed: ListProposalsOut =
            structured(&call(&harness.context, "list_proposals", serde_json::json!({})).await);
        assert_eq!(listed.proposals.len(), 1);
        assert_eq!(listed.proposals[0].id, staged.id);
        let _ = call(
            &harness.context,
            "list_inbox_assistants",
            serde_json::json!({}),
        )
        .await;
    }
}
