//! Add Microsoft OAuth (Entra) support to IMAP accounts: the per-account
//! `auth_method` on `imap_account_settings` and the device-local
//! `microsoft_oauth_clients` catalog. Client secrets never live here —
//! Entra directory clients are public PKCE clients with no secret.

use super::error;

pub(super) fn to_v174(tx: &rusqlite::Transaction) -> Result<(), String> {
    let exists: bool = tx
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info('imap_account_settings') WHERE name='auth_method')",
            [],
            |row| row.get(0),
        )
        .map_err(error)?;
    if !exists {
        tx.execute_batch(
            "ALTER TABLE imap_account_settings
             ADD COLUMN auth_method TEXT NOT NULL DEFAULT 'password';",
        )
        .map_err(error)?;
    }
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS microsoft_oauth_clients(
             client_id TEXT PRIMARY KEY,
             tenant_id TEXT NOT NULL,
             display_name TEXT NOT NULL,
             created_at TEXT NOT NULL,
             org_id TEXT);",
    )
    .map_err(error)?;
    Ok(())
}
