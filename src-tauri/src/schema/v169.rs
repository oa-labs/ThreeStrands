//! Schema migration v169: device-local async MCP proposal queue. Outbound
//! actions staged by headless or interactive assistants (`send_draft`,
//! attendee-emailing `create_event`/`update_event`) persist here until a human
//! approves, declines, or edits them in **Inbox Assistants**. Device-local:
//! outside the encrypted settings export allowlist and replicated sync.

use super::error;

pub(super) fn to_v169(tx: &rusqlite::Transaction) -> Result<(), String> {
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS mcp_proposals (
            id TEXT PRIMARY KEY,
            kind TEXT NOT NULL CHECK(kind IN ('send_draft', 'calendar_create', 'calendar_update')),
            state TEXT NOT NULL CHECK(state IN (
                'pending', 'approved', 'declined', 'edited_by_user',
                'voided', 'failed', 'canceled', 'expired'
            )),
            account_id TEXT NOT NULL,
            client_name TEXT NOT NULL,
            client_version TEXT NOT NULL,
            token_id TEXT,
            token_label TEXT,
            title TEXT NOT NULL,
            summary TEXT NOT NULL,
            reason TEXT,
            payload_json TEXT NOT NULL,
            result_json TEXT,
            error TEXT,
            created_at TEXT NOT NULL,
            updated_at TEXT NOT NULL,
            expires_at TEXT NOT NULL,
            resolved_at TEXT
        );
        CREATE INDEX IF NOT EXISTS mcp_proposals_by_state
            ON mcp_proposals(state, created_at DESC);
        CREATE INDEX IF NOT EXISTS mcp_proposals_by_account
            ON mcp_proposals(account_id, state, created_at DESC);",
    )
    .map_err(error)?;
    Ok(())
}
