//! Audit rows for MCP tool calls. One call writes one row to
//! `mcp_activity` via [`crate::db::Database::record_mcp_activity`]; the entry
//! carries identifiers and counts only, never message text, subjects, or
//! queries, so the Recent activity list cannot leak mail content.

use crate::db::mcp::{McpActivityEntry, McpActivityOutcome};
use crate::mcp::host::ToolContext;

/// Records one tool call's outcome without subject or body text.
pub async fn record(
    context: &ToolContext,
    tool_name: &str,
    outcome: McpActivityOutcome,
    account_id: Option<&str>,
    thread_id: Option<&str>,
    draft_id: Option<&str>,
    result_count: Option<i64>,
) {
    let client_name = context.client_name_snapshot();
    let database = context.database.clone();
    let session_id = context.session_id.clone();
    let tool_name = tool_name.to_string();
    let account_id = account_id.map(str::to_string);
    let thread_id = thread_id.map(str::to_string);
    let draft_id = draft_id.map(str::to_string);
    let _ = crate::run_database_task(move || {
        database.record_mcp_activity(&McpActivityEntry {
            session_id,
            client_name,
            tool_name,
            account_id,
            thread_id,
            draft_id,
            task_id: None,
            outcome,
            result_count,
        })
    })
    .await;
}
