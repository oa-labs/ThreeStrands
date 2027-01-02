//! Device-local catalog of organization-supplied Microsoft Entra OAuth
//! clients (public PKCE clients, so there is no `client_secret` to store).
//!
//! Only non-secret metadata (`client_id`, `tenant_id`, `display_name`,
//! `created_at`, `org_id`) is persisted here. The `tenant_id` is validated
//! strictly (see [`crate::auth::validate_microsoft_tenant_id`]) so the
//! authorize/token endpoints built from it always stay on
//! `login.microsoftonline.com`.

use super::organizations::ensure_organization;
use chrono::Utc;
use rusqlite::{params, OptionalExtension};

use super::{Database, DatabaseError, DbResult};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MicrosoftOAuthClientRecord {
    pub client_id: String,
    pub tenant_id: String,
    pub display_name: String,
    pub created_at: String,
    pub org_id: Option<String>,
}

fn normalize_display_name(display_name: &str) -> DbResult<String> {
    let trimmed = display_name.trim();
    if trimmed.is_empty() {
        return Err(DatabaseError::invalid(
            "OAuth client display name cannot be empty",
        ));
    }
    if trimmed.chars().count() > 200 || trimmed.chars().any(char::is_control) {
        return Err(DatabaseError::invalid(
            "OAuth client display name must be 200 characters or fewer and cannot contain control characters",
        ));
    }
    Ok(trimmed.to_string())
}

fn normalize_client_id(client_id: &str) -> DbResult<String> {
    let trimmed = client_id.trim();
    if trimmed.is_empty()
        || trimmed.chars().count() > 512
        || trimmed.chars().any(char::is_whitespace)
        || trimmed.chars().any(char::is_control)
    {
        return Err(DatabaseError::invalid("Invalid Microsoft OAuth client ID"));
    }
    Ok(trimmed.to_string())
}

fn normalize_tenant_id(tenant_id: &str) -> DbResult<String> {
    crate::auth::validate_microsoft_tenant_id(tenant_id).map_err(DatabaseError::invalid)
}

fn row_to_record(row: &rusqlite::Row<'_>) -> rusqlite::Result<MicrosoftOAuthClientRecord> {
    Ok(MicrosoftOAuthClientRecord {
        client_id: row.get(0)?,
        tenant_id: row.get(1)?,
        display_name: row.get(2)?,
        created_at: row.get(3)?,
        org_id: row.get(4)?,
    })
}

const CLIENT_COLUMNS: &str = "client_id, tenant_id, display_name, created_at, org_id";

impl Database {
    pub fn list_microsoft_oauth_clients(&self) -> DbResult<Vec<MicrosoftOAuthClientRecord>> {
        self.with_connection(|connection| {
            let mut statement = connection.prepare(&format!(
                "SELECT {CLIENT_COLUMNS}
                 FROM microsoft_oauth_clients
                 ORDER BY created_at ASC, display_name ASC, client_id ASC"
            ))?;
            let rows = statement.query_map([], row_to_record)?;
            Ok(rows.collect::<Result<Vec<_>, _>>()?)
        })
    }

    pub fn list_microsoft_oauth_clients_for_org(
        &self,
        org_id: &str,
    ) -> DbResult<Vec<MicrosoftOAuthClientRecord>> {
        self.with_connection(|connection| {
            let mut statement = connection.prepare(&format!(
                "SELECT {CLIENT_COLUMNS}
                 FROM microsoft_oauth_clients
                 WHERE org_id = ?1
                 ORDER BY created_at ASC, display_name ASC, client_id ASC"
            ))?;
            let rows = statement.query_map([org_id], row_to_record)?;
            Ok(rows.collect::<Result<Vec<_>, _>>()?)
        })
    }

    pub fn get_microsoft_oauth_client(
        &self,
        client_id: &str,
    ) -> DbResult<Option<MicrosoftOAuthClientRecord>> {
        self.with_connection(|connection| {
            Ok(connection
                .query_row(
                    &format!(
                        "SELECT {CLIENT_COLUMNS} FROM microsoft_oauth_clients WHERE client_id = ?1"
                    ),
                    [client_id],
                    row_to_record,
                )
                .optional()?)
        })
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn upsert_microsoft_oauth_client(
        &self,
        client_id: &str,
        tenant_id: &str,
        display_name: &str,
    ) -> DbResult<MicrosoftOAuthClientRecord> {
        self.upsert_microsoft_oauth_client_for_org(client_id, tenant_id, display_name, None)
    }

    pub fn upsert_microsoft_oauth_client_for_org(
        &self,
        client_id: &str,
        tenant_id: &str,
        display_name: &str,
        organization: Option<(&str, &str)>,
    ) -> DbResult<MicrosoftOAuthClientRecord> {
        let now = Utc::now().to_rfc3339();
        self.with_transaction(|tx| {
            upsert_microsoft_oauth_client_in_tx(
                tx,
                client_id,
                tenant_id,
                display_name,
                organization,
                &now,
            )
        })
    }

    pub fn rename_microsoft_oauth_client(
        &self,
        client_id: &str,
        display_name: &str,
    ) -> DbResult<MicrosoftOAuthClientRecord> {
        let display_name = normalize_display_name(display_name)?;
        self.with_connection(|connection| {
            let changed = connection.execute(
                "UPDATE microsoft_oauth_clients SET display_name = ?1 WHERE client_id = ?2",
                params![display_name, client_id],
            )?;
            if changed == 0 {
                return Err(DatabaseError::NotFound("Microsoft OAuth client"));
            }
            connection
                .query_row(
                    &format!(
                        "SELECT {CLIENT_COLUMNS} FROM microsoft_oauth_clients WHERE client_id = ?1"
                    ),
                    [client_id],
                    row_to_record,
                )
                .map_err(DatabaseError::from)
        })
    }

    /// Returns `(mail_emails, calendar_emails)` currently bound to
    /// `client_id`: IMAP accounts via `accounts.oauth_client_id` and
    /// Microsoft calendar accounts via `calendar_accounts`.
    pub fn microsoft_oauth_client_usage(
        &self,
        client_id: &str,
    ) -> DbResult<(Vec<String>, Vec<String>)> {
        self.with_connection(|connection| microsoft_oauth_client_usage_on(connection, client_id))
    }

    pub fn delete_microsoft_oauth_client(&self, client_id: &str) -> DbResult<()> {
        self.with_transaction(|transaction| {
            let exists: bool = transaction.query_row(
                "SELECT EXISTS(SELECT 1 FROM microsoft_oauth_clients WHERE client_id = ?1)",
                [client_id],
                |row| row.get(0),
            )?;
            if !exists {
                return Err(DatabaseError::NotFound("Microsoft OAuth client"));
            }
            let (mail, calendar) = microsoft_oauth_client_usage_on(transaction, client_id)?;
            if !mail.is_empty() || !calendar.is_empty() {
                let mut accounts = mail;
                accounts.extend(calendar);
                return Err(DatabaseError::invalid(format!(
                    "Cannot remove this OAuth client while it is still used by: {}. Change their OAuth client or disconnect them first.",
                    accounts.join(", ")
                )));
            }
            transaction.execute(
                "DELETE FROM microsoft_oauth_clients WHERE client_id = ?1",
                [client_id],
            )?;
            Ok(())
        })
    }
}

pub(super) fn upsert_microsoft_oauth_client_in_tx(
    tx: &rusqlite::Transaction<'_>,
    client_id: &str,
    tenant_id: &str,
    display_name: &str,
    organization: Option<(&str, &str)>,
    now: &str,
) -> DbResult<MicrosoftOAuthClientRecord> {
    let client_id = normalize_client_id(client_id)?;
    let tenant_id = normalize_tenant_id(tenant_id)?;
    let display_name = normalize_display_name(display_name)?;
    let org_id = organization.map(|(org_id, _)| org_id);
    if let Some((org_id, org_name)) = organization {
        ensure_organization(tx, org_id, org_name)?;
    }
    tx.execute(
        "INSERT INTO microsoft_oauth_clients(client_id, tenant_id, display_name, created_at, org_id)
         VALUES (?1, ?2, ?3, ?4, ?5)
         ON CONFLICT(client_id) DO UPDATE SET
             tenant_id = excluded.tenant_id,
             display_name = excluded.display_name,
             org_id = COALESCE(excluded.org_id, microsoft_oauth_clients.org_id)",
        params![client_id, tenant_id, display_name, now, org_id],
    )?;
    tx.query_row(
        &format!("SELECT {CLIENT_COLUMNS} FROM microsoft_oauth_clients WHERE client_id = ?1"),
        [&client_id],
        row_to_record,
    )
    .map_err(DatabaseError::from)
}

pub(super) fn microsoft_oauth_client_usage_on(
    connection: &rusqlite::Connection,
    client_id: &str,
) -> DbResult<(Vec<String>, Vec<String>)> {
    let mut mail_stmt = connection.prepare(
        "SELECT email FROM accounts
         WHERE provider = 'imap' AND oauth_client_id = ?1
         ORDER BY sort_order, email",
    )?;
    let mail = mail_stmt
        .query_map([client_id], |row| row.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;

    let mut cal_stmt = connection.prepare(
        "SELECT email FROM calendar_accounts
         WHERE provider = 'microsoft' AND oauth_client_id = ?1
         ORDER BY sort_order, email",
    )?;
    let calendar = cal_stmt
        .query_map([client_id], |row| row.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;

    Ok((mail, calendar))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::MailProviderKind;

    const GUID: &str = "11111111-2222-3333-4444-555555555555";

    #[test]
    fn upserts_renames_tracks_usage_and_guards_delete() {
        let database = Database::open_memory();

        let created = database
            .upsert_microsoft_oauth_client(GUID, "contoso.onmicrosoft.com", "Contoso")
            .unwrap();
        assert_eq!(created.tenant_id, "contoso.onmicrosoft.com");
        assert_eq!(created.display_name, "Contoso");
        assert_eq!(
            database.get_microsoft_oauth_client(GUID).unwrap(),
            Some(created.clone())
        );

        // Re-upserting updates tenant + display name, preserving created_at.
        let updated = database
            .upsert_microsoft_oauth_client(GUID, "common", "Contoso IT")
            .unwrap();
        assert_eq!(updated.tenant_id, "common");
        assert_eq!(updated.display_name, "Contoso IT");
        assert_eq!(updated.created_at, created.created_at);

        let renamed = database
            .rename_microsoft_oauth_client(GUID, "Contoso Primary")
            .unwrap();
        assert_eq!(renamed.display_name, "Contoso Primary");

        database
            .adopt_mail_account_with_client(
                "alice@contoso.test",
                MailProviderKind::Imap,
                Some(GUID),
            )
            .unwrap();
        assert_eq!(
            database.microsoft_oauth_client_usage(GUID).unwrap(),
            (vec!["alice@contoso.test".to_string()], Vec::new())
        );
        // The account read resolves the Microsoft client's display name.
        assert_eq!(
            database
                .get_account("alice@contoso.test")
                .unwrap()
                .unwrap()
                .oauth_client_name
                .as_deref(),
            Some("Contoso Primary")
        );

        let err = database
            .delete_microsoft_oauth_client(GUID)
            .unwrap_err()
            .to_string();
        assert!(err.contains("alice@contoso.test"), "{err}");

        database
            .set_account_oauth_client("alice@contoso.test", None)
            .unwrap();
        database.delete_microsoft_oauth_client(GUID).unwrap();
        assert!(database.list_microsoft_oauth_clients().unwrap().is_empty());
    }

    #[test]
    fn rejects_invalid_client_and_tenant_ids() {
        let database = Database::open_memory();
        for bad_client in ["", "   ", "has space", "has\ttab", &"x".repeat(513)] {
            let err = database
                .upsert_microsoft_oauth_client(bad_client, "common", "Name")
                .unwrap_err()
                .to_string();
            assert!(err.contains("client ID"), "{bad_client:?}: {err}");
        }
        for bad_tenant in [
            "",
            "../evil",
            "a/b",
            "a?query",
            "a#frag",
            "a b",
            "-leading",
            "trailing-",
            ".leading",
            "trailing.",
            "double..dot",
            "under_score",
            "percent%2f",
            "colon:443",
        ] {
            let err = database
                .upsert_microsoft_oauth_client(GUID, bad_tenant, "Name")
                .unwrap_err()
                .to_string();
            assert!(err.contains("tenant"), "{bad_tenant:?}: {err}");
        }
        // Valid tenants: well-known names, a GUID, and a domain.
        for good in ["common", "consumers", GUID, "contoso.onmicrosoft.com"] {
            database
                .upsert_microsoft_oauth_client(GUID, good, "Name")
                .unwrap();
        }
    }

    #[test]
    fn calendar_usage_blocks_delete_alone_and_alongside_imap() {
        use crate::models::CalendarProviderKind;

        let database = Database::open_memory();
        database
            .upsert_microsoft_oauth_client(GUID, "common", "Contoso")
            .unwrap();

        // A Microsoft calendar account alone counts as usage.
        database
            .adopt_calendar_account_with_provider(
                "cal@contoso.test",
                CalendarProviderKind::Microsoft,
                Some(GUID),
            )
            .unwrap();
        assert_eq!(
            database.microsoft_oauth_client_usage(GUID).unwrap(),
            (Vec::new(), vec!["cal@contoso.test".to_string()])
        );
        let err = database
            .delete_microsoft_oauth_client(GUID)
            .unwrap_err()
            .to_string();
        assert!(err.contains("cal@contoso.test"), "{err}");

        // Alongside an IMAP account, the refusal names both.
        database
            .adopt_mail_account_with_client(
                "alice@contoso.test",
                MailProviderKind::Imap,
                Some(GUID),
            )
            .unwrap();
        assert_eq!(
            database.microsoft_oauth_client_usage(GUID).unwrap(),
            (
                vec!["alice@contoso.test".to_string()],
                vec!["cal@contoso.test".to_string()]
            )
        );
        let err = database
            .delete_microsoft_oauth_client(GUID)
            .unwrap_err()
            .to_string();
        assert!(err.contains("alice@contoso.test"), "{err}");
        assert!(err.contains("cal@contoso.test"), "{err}");

        // A Google calendar account carrying the same client id string
        // is not Microsoft usage.
        database
            .adopt_calendar_account_with_provider(
                "gcal@contoso.test",
                CalendarProviderKind::Google,
                Some(GUID),
            )
            .unwrap();
        assert_eq!(
            database.microsoft_oauth_client_usage(GUID).unwrap().1,
            vec!["cal@contoso.test"]
        );

        database
            .set_account_oauth_client("alice@contoso.test", None)
            .unwrap();
        database
            .set_calendar_account_oauth_client("cal@contoso.test", None)
            .unwrap();
        database.delete_microsoft_oauth_client(GUID).unwrap();
        assert!(database.list_microsoft_oauth_clients().unwrap().is_empty());
    }

    #[test]
    fn renaming_or_deleting_a_missing_client_is_not_found() {
        let database = Database::open_memory();
        assert!(database
            .rename_microsoft_oauth_client(GUID, "Name")
            .unwrap_err()
            .to_string()
            .contains("not found"));
        assert!(database
            .delete_microsoft_oauth_client(GUID)
            .unwrap_err()
            .to_string()
            .contains("not found"));
    }
}
