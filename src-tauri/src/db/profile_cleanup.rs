//! Read-only enumeration of OS keychain account identifiers recorded inside an
//! inactive profile's SQLite database so deleting a profile can clean up its
//! scoped keychain entries without leaving stale secrets behind.

use std::collections::BTreeSet;
use std::path::Path;

use rusqlite::{Connection, OpenFlags, OptionalExtension};

use crate::keychain::KeychainDomain;

/// Reads all `(KeychainDomain, account)` pairs referenced by `db_path` (opened
/// strictly read-only) so profile deletion can remove their scoped keychain
/// entries. Missing or unreadable databases yield an empty list rather than
/// failing profile deletion.
pub(crate) fn collect_profile_keychain_entries(db_path: &Path) -> Vec<(KeychainDomain, String)> {
    if !db_path.is_file() {
        return Vec::new();
    }
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let Ok(connection) = Connection::open_with_flags(db_path, flags) else {
        return Vec::new();
    };
    collect_from_connection(&connection)
}

/// Reads the mail and calendar account addresses recorded in `db_path`
/// (opened strictly read-only), mail first ordered by its stored sort
/// order then address, calendar ordered by address. Missing, unreadable,
/// or corrupt databases and missing tables yield empty lists rather than
/// an error, so callers can inspect inactive profiles best-effort.
pub(crate) fn collect_profile_account_emails(db_path: &Path) -> (Vec<String>, Vec<String>) {
    if !db_path.is_file() {
        return (Vec::new(), Vec::new());
    }
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let Ok(connection) = Connection::open_with_flags(db_path, flags) else {
        return (Vec::new(), Vec::new());
    };
    let mail_accounts = if table_exists(&connection, "accounts") {
        read_email_column(
            &connection,
            "SELECT email FROM accounts ORDER BY sort_order, email",
        )
    } else {
        Vec::new()
    };
    let calendar_accounts = if table_exists(&connection, "calendar_accounts") {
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

pub(crate) fn collect_from_connection(connection: &Connection) -> Vec<(KeychainDomain, String)> {
    let mut entries: BTreeSet<(u8, String)> = BTreeSet::new();
    let mut push = |domain: KeychainDomain, account: String| {
        if !account.is_empty() {
            entries.insert((domain_order(domain), account));
        }
    };

    // Mail accounts (OAuth + IMAP + legacy placeholder)
    if table_exists(connection, "accounts") {
        let has_client_col = column_exists(connection, "accounts", "oauth_client_id");
        let sql = if has_client_col {
            "SELECT email, oauth_client_id FROM accounts"
        } else {
            "SELECT email, NULL FROM accounts"
        };
        if let Ok(mut stmt) = connection.prepare(sql) {
            if let Ok(rows) = stmt.query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?))
            }) {
                for row in rows.flatten() {
                    let (email, client_id) = row;
                    push(
                        KeychainDomain::Mail,
                        crate::auth::scoped_keychain_account(&email, client_id.as_deref()),
                    );
                    push(KeychainDomain::Mail, email);
                }
            }
        }
    }

    // Calendar accounts
    if table_exists(connection, "calendar_accounts") {
        let has_client_col = column_exists(connection, "calendar_accounts", "oauth_client_id");
        let sql = if has_client_col {
            "SELECT email, oauth_client_id FROM calendar_accounts"
        } else {
            "SELECT email, NULL FROM calendar_accounts"
        };
        if let Ok(mut stmt) = connection.prepare(sql) {
            if let Ok(rows) = stmt.query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?))
            }) {
                for row in rows.flatten() {
                    let (email, client_id) = row;
                    push(
                        KeychainDomain::Calendar,
                        crate::auth::scoped_keychain_account(&email, client_id.as_deref()),
                    );
                    push(KeychainDomain::Calendar, email);
                }
            }
        }
    }

    // Imported Google OAuth desktop client secrets
    if table_exists(connection, "google_oauth_clients") {
        for client_id in
            read_single_column(connection, "SELECT client_id FROM google_oauth_clients")
        {
            push(KeychainDomain::OAuthClient, client_id);
        }
    }

    // Note publishing credentials
    if table_exists(connection, "note_publishing_destination") {
        for credential_id in read_single_column(
            connection,
            "SELECT credential_id FROM note_publishing_destination",
        ) {
            push(KeychainDomain::NotePublishing, credential_id);
        }
    }

    // Organization channels (subscriptions + managed)
    if table_exists(connection, "org_subscriptions") {
        for org_id in read_single_column(connection, "SELECT org_id FROM org_subscriptions") {
            push(KeychainDomain::OrgChannel, format!("sub:{org_id}:read_key"));
            for index in 0..8 {
                push(
                    KeychainDomain::OrgChannel,
                    format!("sub:{org_id}:source:{index}"),
                );
            }
        }
    }
    if table_exists(connection, "managed_org_channels") {
        for org_id in read_single_column(connection, "SELECT org_id FROM managed_org_channels") {
            push(
                KeychainDomain::OrgChannel,
                format!("admin:{org_id}:signing_key"),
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
    if table_exists(connection, "sync_epoch_history") {
        if let Ok(mut stmt) = connection.prepare("SELECT key_epoch FROM sync_epoch_history") {
            if let Ok(rows) = stmt.query_map([], |row| row.get::<_, u32>(0)) {
                for epoch in rows.flatten() {
                    push(KeychainDomain::ReplicatedSync, format!("epoch-key-{epoch}"));
                }
            }
        }
    }
    if table_exists(connection, "sync_transports") {
        for instance_id in read_single_column(
            connection,
            "SELECT instance_id FROM sync_transports WHERE kind = 's3'",
        ) {
            push(KeychainDomain::ReplicatedSyncS3, instance_id);
        }
    }

    // Custom AI endpoints from client_storage
    if table_exists(connection, "client_storage") {
        if let Ok(Some(raw)) = connection
            .query_row(
                "SELECT value FROM client_storage WHERE key = 'threestrands.settings.ai.customEndpoints'",
                [],
                |row| row.get::<_, String>(0),
            )
            .optional()
        {
            if let Ok(serde_json::Value::Array(items)) = serde_json::from_str(&raw) {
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

    entries
        .into_iter()
        .map(|(order, account)| (order_to_domain(order), account))
        .collect()
}

pub(crate) fn table_exists(connection: &Connection, name: &str) -> bool {
    connection
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1)",
            [name],
            |row| row.get::<_, bool>(0),
        )
        .unwrap_or(false)
}

fn column_exists(connection: &Connection, table: &str, column: &str) -> bool {
    connection
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info(?1) WHERE name = ?2)",
            [table, column],
            |row| row.get::<_, bool>(0),
        )
        .unwrap_or(false)
}

fn read_single_column(connection: &Connection, sql: &str) -> Vec<String> {
    let Ok(mut stmt) = connection.prepare(sql) else {
        return Vec::new();
    };
    let Ok(rows) = stmt.query_map([], |row| row.get::<_, String>(0)) else {
        return Vec::new();
    };
    rows.flatten().collect()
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
        assert!(collect_profile_keychain_entries(&dir.path().join("missing.sqlite")).is_empty());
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
            .with_connection(|conn| Ok(collect_from_connection(conn)))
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
            .with_connection(|conn| Ok(collect_from_connection(conn)))
            .unwrap();
        assert_eq!(
            entries,
            vec![(KeychainDomain::SmimeSigning, "identities".to_string())]
        );
    }
}
