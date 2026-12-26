//! Contacts and local Mail Trust MCP tools (`get_contact_timeline`,
//! `list_keep_in_touch`, `get_sender_history`, `get_message_trust`).
//! Implemented by bead `threestrands-4xt.3`.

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
