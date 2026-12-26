//! Schema migration v168: device-local MCP capability tokens. Only the
//! SHA-256 hex digest of a token is stored (`token_hash`); the raw
//! `ts_tok_...` secret is shown once at creation and never persisted.
//! Tokens are capped at `read_only` / `read_organize` by the CHECK, and
//! the table is device-local: it is outside the encrypted settings
//! export allowlist and replicated sync.

use super::error;

pub(super) fn to_v168(tx: &rusqlite::Transaction) -> Result<(), String> {
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS mcp_tokens (
            id TEXT PRIMARY KEY,
            label TEXT NOT NULL,
            token_hash TEXT NOT NULL UNIQUE,
            access_level TEXT NOT NULL CHECK(access_level IN ('read_only', 'read_organize')),
            visible_accounts_json TEXT,
            created_at TEXT NOT NULL,
            last_used_at TEXT,
            revoked_at TEXT
        );
        CREATE INDEX IF NOT EXISTS mcp_tokens_by_state ON mcp_tokens(revoked_at, created_at);",
    )
    .map_err(error)?;
    Ok(())
}
