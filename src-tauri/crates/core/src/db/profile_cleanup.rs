//! Read-only enumeration of OS keychain account identifiers recorded inside an
//! inactive profile's SQLite database so deleting a profile can clean up its
//! scoped keychain entries without leaving stale secrets behind.

use std::collections::BTreeSet;
use std::path::Path;

use rusqlite::{Connection, OpenFlags, OptionalExtension};

use crate::keychain::KeychainDomain;

/// Reads all `(KeychainDomain, account)` pairs referenced by `db_path` (opened
/// strictly read-only) so profile deletion can remove their scoped keychain
/// entries. A missing database yields an empty list; an unreadable database or
/// unreadable credential rows return an error so callers do not delete a profile
/// while silently leaving keychain secrets behind.
pub fn collect_profile_keychain_entries(
    db_path: &Path,
) -> Result<Vec<(KeychainDomain, String)>, String> {
    if !db_path.is_file() {
        return Ok(Vec::new());
    }
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let connection = Connection::open_with_flags(db_path, flags).map_err(read_err)?;
    collect_from_connection(&connection)
}

fn read_err(error: rusqlite::Error) -> String {
    format!("Could not read profile database to clean up keychain entries: {error}")
}

/// Reads the mail and calendar account addresses recorded in `db_path`
/// (opened strictly read-only), mail first ordered by its stored sort
/// order then address, calendar ordered by address. Missing, unreadable,
/// or corrupt databases and missing tables yield empty lists rather than
/// an error, so callers can inspect inactive profiles best-effort.
pub fn collect_profile_account_emails(db_path: &Path) -> (Vec<String>, Vec<String>) {
    if !db_path.is_file() {
        return (Vec::new(), Vec::new());
    }
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let Ok(connection) = Connection::open_with_flags(db_path, flags) else {
        return (Vec::new(), Vec::new());
    };
    let mail_accounts = if table_exists(&connection, "accounts").unwrap_or(false) {
        read_email_column(
            &connection,
            "SELECT email FROM accounts ORDER BY sort_order, email",
        )
    } else {
        Vec::new()
    };
    let calendar_accounts = if table_exists(&connection, "calendar_accounts").unwrap_or(false) {
        read_email_column(
            &connection,
            "SELECT email FROM calendar_accounts ORDER BY email",
        )
    } else {
        Vec::new()
    };
    (mail_accounts, calendar_accounts)
}

fn read_email_column(connection: &Connection, sql: &str) -> Vec<String> {
    let Ok(mut stmt) = connection.prepare(sql) else {
        return Vec::new();
    };
    let Ok(rows) = stmt.query_map([], |row| row.get::<_, String>(0)) else {
        return Vec::new();
    };
    rows.flatten().collect()
}

/// Strict enumeration for profile deletion: any table lookup, prepare, query,
/// or row decode failure is returned as an error rather than skipping the
/// affected credentials. Missing tables are still skipped so older schemas can
/// be cleaned up.
pub fn collect_from_connection(
    connection: &Connection,
) -> Result<Vec<(KeychainDomain, String)>, String> {
    let mut entries: BTreeSet<(u8, String)> = BTreeSet::new();
    let mut push = |domain: KeychainDomain, account: String| {
        if !account.is_empty() {
            entries.insert((domain_order(domain), account));
        }
    };

    // Mail accounts (OAuth + IMAP + legacy placeholder)
    if table_exists(connection, "accounts").map_err(read_err)? {
        let has_client_col =
            column_exists(connection, "accounts", "oauth_client_id").map_err(read_err)?;
        let sql = if has_client_col {
            "SELECT email, oauth_client_id FROM accounts"
        } else {
            "SELECT email, NULL FROM accounts"
        };
        let mut stmt = connection.prepare(sql).map_err(read_err)?;
        let rows = stmt
            .query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?))
            })
            .map_err(read_err)?;
        for row in rows {
            let (email, client_id) = row.map_err(read_err)?;
            push(
                KeychainDomain::Mail,
                crate::auth::scoped_keychain_account(&email, client_id.as_deref()),
            );
            push(KeychainDomain::Mail, email);
        }
    }

    // Calendar accounts
    if table_exists(connection, "calendar_accounts").map_err(read_err)? {
        let has_client_col =
            column_exists(connection, "calendar_accounts", "oauth_client_id").map_err(read_err)?;
        let sql = if has_client_col {
            "SELECT email, oauth_client_id FROM calendar_accounts"
        } else {
            "SELECT email, NULL FROM calendar_accounts"
        };
        let mut stmt = connection.prepare(sql).map_err(read_err)?;
        let rows = stmt
            .query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?))
            })
            .map_err(read_err)?;
        for row in rows {
            let (email, client_id) = row.map_err(read_err)?;
            push(
                KeychainDomain::Calendar,
                crate::auth::scoped_keychain_account(&email, client_id.as_deref()),
            );
            push(KeychainDomain::Calendar, email);
        }
    }

    // Imported Google OAuth desktop client secrets
    if table_exists(connection, "google_oauth_clients").map_err(read_err)? {
        for client_id in
            read_single_column(connection, "SELECT client_id FROM google_oauth_clients")?
        {
            push(KeychainDomain::OAuthClient, client_id);
        }
    }

    // Note publishing credentials
    if table_exists(connection, "note_publishing_destination").map_err(read_err)? {
        for credential_id in read_single_column(
            connection,
            "SELECT credential_id FROM note_publishing_destination",
        )? {
            push(KeychainDomain::NotePublishing, credential_id);
        }
    }

    // Organization channels (subscriptions + managed)
    if table_exists(connection, "org_subscriptions").map_err(read_err)? {
        for org_id in read_single_column(connection, "SELECT org_id FROM org_subscriptions")? {
            push(KeychainDomain::OrgChannel, format!("sub:{org_id}:read_key"));
            for index in 0..8 {
                push(
                    KeychainDomain::OrgChannel,
                    format!("sub:{org_id}:source:{index}"),
                );
            }
        }
    }
    if table_exists(connection, "managed_org_channels").map_err(read_err)? {
        for org_id in read_single_column(connection, "SELECT org_id FROM managed_org_channels")? {
            push(
                KeychainDomain::OrgChannel,
                format!("admin:{org_id}:signing_key"),
            );
            push(
                KeychainDomain::OrgChannel,
                format!("admin:{org_id}:mldsa_seed"),
            );
            push(
                KeychainDomain::OrgChannel,
                format!("admin:{org_id}:read_key"),
            );
            for index in 0..8 {
                push(
                    KeychainDomain::OrgChannel,
                    format!("admin:{org_id}:source:{index}"),
                );
            }
        }
    }

    // Replicated sync epochs & S3 connectors
    if table_exists(connection, "sync_epoch_history").map_err(read_err)? {
        let mut stmt = connection
            .prepare("SELECT key_epoch FROM sync_epoch_history")
            .map_err(read_err)?;
        let rows = stmt
            .query_map([], |row| row.get::<_, u32>(0))
            .map_err(read_err)?;
        for epoch in rows {
            let epoch = epoch.map_err(read_err)?;
            push(KeychainDomain::ReplicatedSync, format!("epoch-key-{epoch}"));
        }
    }
    if table_exists(connection, "sync_transports").map_err(read_err)? {
        for instance_id in read_single_column(
            connection,
            "SELECT instance_id FROM sync_transports WHERE kind = 's3'",
        )? {
            push(KeychainDomain::ReplicatedSyncS3, instance_id);
        }
    }

    // Custom AI endpoints from client_storage
    if table_exists(connection, "client_storage").map_err(read_err)? {
        let raw = connection
            .query_row(
                "SELECT value FROM client_storage WHERE key = 'threestrands.settings.ai.customEndpoints'",
                [],
                |row| row.get::<_, String>(0),
            )
            .optional()
            .map_err(read_err)?;
        if let Some(raw) = raw {
            let parsed: serde_json::Value = serde_json::from_str(&raw).map_err(|error| {
                format!("Could not read custom AI endpoint settings for keychain cleanup: {error}")
            })?;
            if let serde_json::Value::Array(items) = parsed {
                for item in items {
                    if let Some(id) = item.get("id").and_then(|value| value.as_str()) {
                        let trimmed = id.trim();
                        if !trimmed.is_empty() {
                            push(
                                KeychainDomain::Mail,
                                format!("ai-provider-api-key:custom:{trimmed}"),
                            );
                        }
                    }
                }
            }
        }
    }

    // Imported S/MIME signing identities (Linux): one entry holding
    // every imported certificate and key, present regardless of what
    // the database records, so deleting a profile deletes them too.
    push(KeychainDomain::SmimeSigning, "identities".into());

    Ok(entries
        .into_iter()
        .map(|(order, account)| (order_to_domain(order), account))
        .collect())
}

fn table_exists(connection: &Connection, name: &str) -> rusqlite::Result<bool> {
    connection.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1)",
        [name],
        |row| row.get::<_, bool>(0),
    )
}

fn column_exists(connection: &Connection, table: &str, column: &str) -> rusqlite::Result<bool> {
    connection.query_row(
        "SELECT EXISTS(SELECT 1 FROM pragma_table_info(?1) WHERE name = ?2)",
        [table, column],
        |row| row.get::<_, bool>(0),
    )
}

fn read_single_column(connection: &Connection, sql: &str) -> Result<Vec<String>, String> {
    let mut stmt = connection.prepare(sql).map_err(read_err)?;
    let rows = stmt
        .query_map([], |row| row.get::<_, String>(0))
        .map_err(read_err)?;
    rows.collect::<Result<Vec<_>, _>>().map_err(read_err)
}

const fn domain_order(domain: KeychainDomain) -> u8 {
    match domain {
        KeychainDomain::Mail => 0,
        KeychainDomain::Calendar => 1,
        KeychainDomain::OAuthClient => 2,
        KeychainDomain::SendingDevice => 3,
        KeychainDomain::NotePublishing => 4,
        KeychainDomain::OrgChannel => 5,
        KeychainDomain::ReplicatedSync => 6,
        KeychainDomain::ReplicatedSyncS3 => 7,
        KeychainDomain::SmimeSigning => 8,
    }
}

const fn order_to_domain(order: u8) -> KeychainDomain {
    match order {
        0 => KeychainDomain::Mail,
        1 => KeychainDomain::Calendar,
        2 => KeychainDomain::OAuthClient,
        3 => KeychainDomain::SendingDevice,
        4 => KeychainDomain::NotePublishing,
        5 => KeychainDomain::OrgChannel,
        6 => KeychainDomain::ReplicatedSync,
        7 => KeychainDomain::ReplicatedSyncS3,
        _ => KeychainDomain::SmimeSigning,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::Database;
    use crate::models::MailProviderKind;

    #[test]
    fn missing_database_yields_empty_entries() {
        let dir = crate::test_util::TempDir::named("profile-cleanup-missing");
        assert!(
            collect_profile_keychain_entries(&dir.path().join("missing.sqlite"))
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn unreadable_database_file_returns_an_error() {
        let dir = crate::test_util::TempDir::named("profile-cleanup-corrupt");
        std::fs::create_dir_all(dir.path()).unwrap();
        let db_path = dir.path().join("threestrands.sqlite");
        std::fs::write(
            &db_path,
            b"this is not a sqlite database at all, just padding bytes",
        )
        .unwrap();
        assert!(collect_profile_keychain_entries(&db_path).is_err());
    }

    #[test]
    fn collects_accounts_clients_and_custom_ai_endpoints() {
        let database = Database::open_memory();
        database
            .adopt_mail_account("work@example.com", MailProviderKind::Gmail)
            .unwrap();
        database
            .apply_client_storage_updates(&[crate::db::client_storage::ClientStorageUpdate {
                key: "threestrands.settings.ai.customEndpoints".into(),
                value: Some(r#"[{"id":"local-ollama","name":"Ollama","endpoint":"http://localhost:11434"}]"#.into()),
            }])
            .unwrap();

        let entries = database
            .with_connection(|conn| Ok(collect_from_connection(conn).unwrap()))
            .unwrap();
        assert!(entries.contains(&(KeychainDomain::Mail, "work@example.com".into())));
        assert!(entries.contains(&(
            KeychainDomain::Mail,
            "ai-provider-api-key:custom:local-ollama".into()
        )));
        assert!(entries.contains(&(KeychainDomain::SmimeSigning, "identities".into())));
    }

    #[test]
    fn empty_database_still_carries_the_signing_identities_entry() {
        let database = Database::open_memory();
        let entries = database
            .with_connection(|conn| Ok(collect_from_connection(conn).unwrap()))
            .unwrap();
        assert_eq!(
            entries,
            vec![(KeychainDomain::SmimeSigning, "identities".to_string())]
        );
    }

    #[test]
    fn row_decode_errors_are_reported_instead_of_skipping_accounts() {
        let connection = Connection::open_in_memory().unwrap();
        connection
            .execute_batch(
                "CREATE TABLE accounts (email, oauth_client_id);
                 INSERT INTO accounts (email, oauth_client_id) VALUES ('good@example.com', NULL), (X'0011', NULL);",
            )
            .unwrap();
        assert!(collect_from_connection(&connection).is_err());

        let legacy = Connection::open_in_memory().unwrap();
        legacy
            .execute_batch(
                "CREATE TABLE accounts (email);
                 INSERT INTO accounts (email) VALUES ('legacy@example.com');",
            )
            .unwrap();
        let entries = collect_from_connection(&legacy).unwrap();
        assert!(entries.contains(&(KeychainDomain::Mail, "legacy@example.com".to_string())));
    }

    #[test]
    fn prepare_failures_for_present_tables_are_reported() {
        let connection = Connection::open_in_memory().unwrap();
        connection
            .execute_batch("CREATE TABLE google_oauth_clients (name TEXT);")
            .unwrap();
        assert!(collect_from_connection(&connection).is_err());

        let orgs = Connection::open_in_memory().unwrap();
        orgs.execute_batch("CREATE TABLE org_subscriptions (id INTEGER);")
            .unwrap();
        assert!(collect_from_connection(&orgs).is_err());
    }

    #[test]
    fn invalid_sync_epochs_and_malformed_custom_endpoint_json_are_reported() {
        let epochs = Connection::open_in_memory().unwrap();
        epochs
            .execute_batch(
                "CREATE TABLE sync_epoch_history (key_epoch);
                 INSERT INTO sync_epoch_history VALUES ('not-an-epoch');",
            )
            .unwrap();
        assert!(collect_from_connection(&epochs).is_err());

        let storage = Connection::open_in_memory().unwrap();
        storage
            .execute_batch(
                "CREATE TABLE client_storage (key TEXT, value TEXT);
                 INSERT INTO client_storage VALUES ('threestrands.settings.ai.customEndpoints', '{broken');",
            )
            .unwrap();
        assert!(collect_from_connection(&storage).is_err());

        storage
            .execute(
                "UPDATE client_storage SET value = '[]' WHERE key = 'threestrands.settings.ai.customEndpoints'",
                [],
            )
            .unwrap();
        assert!(collect_from_connection(&storage).is_ok());
    }
}
