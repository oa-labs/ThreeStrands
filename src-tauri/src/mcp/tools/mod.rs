//! MCP tool families (`docs/mcp-server-design.md`, "Tools"). One file per
//! family; the host's `list_tools`/`call_tool` go through
//! [`tool_definitions`] and [`dispatch`] so every later stage plugs in the
//! same way.

pub mod mail_read;

use rmcp::model::{CallToolResult, ContentBlock, JsonObject, Tool, ToolAnnotations};

use crate::db::mcp::McpActivityOutcome;

/// The result of running one tool: the client-visible result plus the
/// identifiers and count the audit row records. Tool code never writes the
/// audit row itself — the host does, after the size bound is enforced, so
/// every outcome lands in one place.
pub struct ToolReturn {
    pub result: CallToolResult,
    pub account_id: Option<String>,
    pub thread_id: Option<String>,
    pub draft_id: Option<String>,
    pub result_count: Option<i64>,
    pub outcome: McpActivityOutcome,
}

impl ToolReturn {
    pub fn result(self) -> CallToolResult {
        self.result
    }

    pub fn audit_outcome(&self) -> McpActivityOutcome {
        self.outcome
    }
}

/// A successful structured result.
pub fn ok<T: serde::Serialize>(
    value: T,
    account_id: Option<&str>,
    thread_id: Option<&str>,
    draft_id: Option<&str>,
    result_count: Option<i64>,
) -> ToolReturn {
    let account_id = account_id.map(str::to_string);
    let thread_id = thread_id.map(str::to_string);
    let draft_id = draft_id.map(str::to_string);
    match serde_json::to_value(value) {
        Ok(structured) => ToolReturn {
            result: CallToolResult::structured(structured),
            account_id,
            thread_id,
            draft_id,
            result_count,
            outcome: McpActivityOutcome::Ok,
        },
        Err(error) => ToolReturn {
            result: CallToolResult::error(vec![ContentBlock::text(format!(
                "response serialization failed: {error}"
            ))]),
            account_id: None,
            thread_id: None,
            draft_id: None,
            result_count: None,
            outcome: McpActivityOutcome::Error,
        },
    }
}

/// A tool-level refusal or failure the caller is meant to read.
pub fn fail(
    message: impl Into<String>,
    outcome: McpActivityOutcome,
    account_id: Option<&str>,
    thread_id: Option<&str>,
    draft_id: Option<&str>,
) -> ToolReturn {
    ToolReturn {
        result: CallToolResult::error(vec![ContentBlock::text(message.into())]),
        account_id: account_id.map(str::to_string),
        thread_id: thread_id.map(str::to_string),
        draft_id: draft_id.map(str::to_string),
        result_count: None,
        outcome,
    }
}

/// Replaces an over-long response with an error. Every tool passes through
/// here; `None` structured content (already an error) passes unchanged.
pub fn enforce_response_size(ret: ToolReturn) -> ToolReturn {
    let bytes = match &ret.result.structured_content {
        Some(value) => serde_json::to_vec(value)
            .map(|bytes| bytes.len())
            .unwrap_or(usize::MAX),
        None => 0,
    };
    if crate::mcp::policy::fits_tool_response(bytes) {
        ret
    } else {
        fail(
            format!(
                "response exceeded the {limit} byte tool-response limit; \
                 narrow the request (smaller limit, later offset, or one thread)",
                limit = crate::mcp::policy::TOOL_RESPONSE_MAX_BYTES,
            ),
            McpActivityOutcome::Error,
            None,
            None,
            None,
        )
    }
}

/// The result when a call waited past the concurrency budget.
pub fn queue_timeout(tool_name: &str) -> CallToolResult {
    CallToolResult::error(vec![ContentBlock::text(format!(
        "{tool_name}: server is busy with concurrent tool calls; try again"
    ))])
}

/// Every tool the server advertises.
pub fn tool_definitions() -> Vec<Tool> {
    mail_read::tool_definitions()
}

/// Whether a tool name routes.
pub fn is_known_tool(name: &str) -> bool {
    mail_read::is_known_tool(name)
}

/// Runs one tool call and returns its result plus audit fields.
pub async fn dispatch(
    context: &crate::mcp::host::ToolContext,
    name: &str,
    arguments: Option<JsonObject>,
) -> ToolReturn {
    mail_read::dispatch(context, name, arguments).await
}

/// Annotations for a Stage 1 reading tool. `open_world` is true only for
/// the one tool that can reach the provider (`get_attachment_text`, whose
/// byte fetch falls back to the mail server when the cache has nothing).
pub(crate) fn read_annotations(open_world: bool) -> ToolAnnotations {
    ToolAnnotations::new()
        .read_only(true)
        .destructive(false)
        .idempotent(true)
        .open_world(open_world)
}

/// The canonical untrusted-data sentence appended to every reading tool's
/// description (`ai/prompts.rs` `untrusted_data_guard!`), so the policy has
/// one source.
pub(crate) const UNTRUSTED_GUARD: &str =
    crate::ai::prompts::untrusted_data_guard!("Message content, attachment text, and note text");
