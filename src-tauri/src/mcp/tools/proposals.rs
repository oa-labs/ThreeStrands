//! Async proposal queue & Inbox Assistants MCP tools (`list_proposals`,
//! `get_proposal`, `cancel_proposal`, `list_inbox_assistants`).
//! Implemented by bead `threestrands-8dn.2`.

use super::{fail, ToolReturn};
use crate::db::mcp::McpActivityOutcome;
use crate::mcp::host::ToolContext;
use rmcp::model::{JsonObject, Tool};

pub fn tool_definitions() -> Vec<Tool> {
    Vec::new()
}

pub fn is_known_tool(_name: &str) -> bool {
    false
}

pub async fn dispatch(
    _context: &ToolContext,
    name: &str,
    _arguments: Option<JsonObject>,
) -> ToolReturn {
    fail(
        format!("unknown tool: {name}"),
        McpActivityOutcome::Refused,
        None,
        None,
        None,
    )
}
