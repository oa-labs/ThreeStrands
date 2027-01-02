//! Device-local catalog of imported Google Desktop OAuth clients.
//!
//! Only non-secret metadata (`client_id`, `display_name`, `project_id`,
//! `created_at`) is persisted here. The `client_secret` lives exclusively in
//! the OS keychain and is never stored in SQLite, exported in settings
//! transfers, or replicated across devices.

use super::organizations::ensure_organization;
use chrono::Utc;
use rusqlite::{params, OptionalExtension};

use super::{Database, DatabaseError, DbResult};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GoogleOAuthClientRecord {
    pub client_id: String,
    pub display_name: String,
    pub project_id: Option<String>,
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
        return Err(DatabaseError::invalid("Invalid Google OAuth client ID"));
    }
    Ok(trimmed.to_string())
}

fn row_to_record(row: &rusqlite::Row<'_>) -> rusqlite::Result<GoogleOAuthClientRecord> {
    Ok(GoogleOAuthClientRecord {
        client_id: row.get(0)?,
        display_name: row.get(1)?,
        project_id: row.get(2)?,
        created_at: row.get(3)?,
        org_id: row.get(4)?,
    })
}

const CLIENT_COLUMNS: &str = "client_id, display_name, project_id, created_at, org_id";

impl Database {
    pub fn list_google_oauth_clients(&self) -> DbResult<Vec<GoogleOAuthClientRecord>> {
        self.with_connection(|connection| {
            let mut statement = connection.prepare(&format!(
                "SELECT {CLIENT_COLUMNS}
                 FROM google_oauth_clients
                 ORDER BY created_at ASC, display_name ASC, client_id ASC"
            ))?;
            let rows = statement.query_map([], row_to_record)?;
            Ok(rows.collect::<Result<Vec<_>, _>>()?)
        })
    }

    pub fn list_google_oauth_clients_for_org(
        &self,
        org_id: &str,
    ) -> DbResult<Vec<GoogleOAuthClientRecord>> {
        self.with_connection(|connection| {
            let mut statement = connection.prepare(&format!(
                "SELECT {CLIENT_COLUMNS}
                 FROM google_oauth_clients
                 WHERE org_id = ?1
                 ORDER BY created_at ASC, display_name ASC, client_id ASC"
            ))?;
            let rows = statement.query_map([org_id], row_to_record)?;
            Ok(rows.collect::<Result<Vec<_>, _>>()?)
        })
    }

    pub fn get_google_oauth_client(
        &self,
        client_id: &str,
    ) -> DbResult<Option<GoogleOAuthClientRecord>> {
        self.with_connection(|connection| {
            Ok(connection
                .query_row(
                    &format!(
                        "SELECT {CLIENT_COLUMNS} FROM google_oauth_clients WHERE client_id = ?1"
                    ),
                    [client_id],
                    row_to_record,
                )
                .optional()?)
        })
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn upsert_google_oauth_client(
        &self,
        client_id: &str,
        display_name: &str,
        project_id: Option<&str>,
    ) -> DbResult<GoogleOAuthClientRecord> {
        self.upsert_google_oauth_client_for_org(client_id, display_name, project_id, None)
    }

    pub fn upsert_google_oauth_client_for_org(
        &self,
        client_id: &str,
        display_name: &str,
        project_id: Option<&str>,
        organization: Option<(&str, &str)>,
    ) -> DbResult<GoogleOAuthClientRecord> {
        let now = Utc::now().to_rfc3339();
        self.with_transaction(|tx| {
            upsert_google_oauth_client_in_tx(
                tx,
                client_id,
                display_name,
                project_id,
                organization,
                &now,
            )
        })
    }

    pub fn rename_google_oauth_client(
        &self,
        client_id: &str,
        display_name: &str,
    ) -> DbResult<GoogleOAuthClientRecord> {
        let display_name = normalize_display_name(display_name)?;
        self.with_connection(|connection| {
            let changed = connection.execute(
                "UPDATE google_oauth_clients SET display_name = ?1 WHERE client_id = ?2",
                params![display_name, client_id],
            )?;
            if changed == 0 {
                return Err(DatabaseError::NotFound("Google OAuth client"));
            }
            connection
                .query_row(
                    &format!(
                        "SELECT {CLIENT_COLUMNS} FROM google_oauth_clients WHERE client_id = ?1"
                    ),
                    [client_id],
                    row_to_record,
                )
                .map_err(DatabaseError::from)
        })
    }

    /// Returns `(mail_emails, calendar_emails)` currently bound to `client_id`.
    pub fn google_oauth_client_usage(
        &self,
        client_id: &str,
    ) -> DbResult<(Vec<String>, Vec<String>)> {
        self.with_connection(|connection| google_oauth_client_usage_on(connection, client_id))
    }

    pub fn delete_google_oauth_client(&self, client_id: &str) -> DbResult<()> {
        self.with_transaction(|transaction| {
            let exists: bool = transaction.query_row(
                "SELECT EXISTS(SELECT 1 FROM google_oauth_clients WHERE client_id = ?1)",
                [client_id],
                |row| row.get(0),
            )?;
            if !exists {
                return Err(DatabaseError::NotFound("Google OAuth client"));
            }
            let (mail, calendar) = google_oauth_client_usage_on(transaction, client_id)?;
            if !mail.is_empty() || !calendar.is_empty() {
                let mut accounts = mail;
                accounts.extend(calendar);
                return Err(DatabaseError::invalid(format!(
                    "Cannot remove this OAuth client while it is still used by: {}. Change their OAuth client or disconnect them first.",
                    accounts.join(", ")
                )));
            }
            transaction.execute(
                "DELETE FROM google_oauth_clients WHERE client_id = ?1",
                [client_id],
            )?;
            Ok(())
        })
    }
}

pub(super) fn upsert_google_oauth_client_in_tx(
    tx: &rusqlite::Transaction<'_>,
    client_id: &str,
    display_name: &str,
    project_id: Option<&str>,
    organization: Option<(&str, &str)>,
    now: &str,
) -> DbResult<GoogleOAuthClientRecord> {
    let client_id = normalize_client_id(client_id)?;
    let display_name = normalize_display_name(display_name)?;
    let project_id = project_id
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string);
    let org_id = organization.map(|(org_id, _)| org_id);
    if let Some((org_id, org_name)) = organization {
        ensure_organization(tx, org_id, org_name)?;
    }
    tx.execute(
        "INSERT INTO google_oauth_clients(client_id, display_name, project_id, created_at, org_id)
         VALUES (?1, ?2, ?3, ?4, ?5)
         ON CONFLICT(client_id) DO UPDATE SET
             display_name = excluded.display_name,
             project_id = COALESCE(excluded.project_id, google_oauth_clients.project_id),
             org_id = COALESCE(excluded.org_id, google_oauth_clients.org_id)",
        params![client_id, display_name, project_id, now, org_id],
    )?;
    tx.query_row(
        &format!("SELECT {CLIENT_COLUMNS} FROM google_oauth_clients WHERE client_id = ?1"),
        [&client_id],
        row_to_record,
    )
    .map_err(DatabaseError::from)
}

pub(super) fn google_oauth_client_usage_on(
    connection: &rusqlite::Connection,
    client_id: &str,
) -> DbResult<(Vec<String>, Vec<String>)> {
    let mut mail_stmt = connection.prepare(
        "SELECT email FROM accounts
         WHERE provider = 'gmail' AND oauth_client_id = ?1
         ORDER BY sort_order, email",
    )?;
    let mail = mail_stmt
        .query_map([client_id], |row| row.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;

    let mut cal_stmt = connection.prepare(
        "SELECT email FROM calendar_accounts
         WHERE provider = 'google' AND oauth_client_id = ?1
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

    #[test]
    fn upserts_renames_tracks_usage_and_guards_delete() {
        let database = Database::open_memory();

        let created = database
            .upsert_google_oauth_client(
                "client-a.apps.googleusercontent.com",
                "Acme Corp",
                Some("acme-mail"),
            )
            .unwrap();
        assert_eq!(created.display_name, "Acme Corp");
        assert_eq!(created.project_id.as_deref(), Some("acme-mail"));

        // Re-upserting updates display_name while preserving created_at.
        let updated = database
            .upsert_google_oauth_client(
                "client-a.apps.googleusercontent.com",
                "Acme Workspace",
                None,
            )
            .unwrap();
        assert_eq!(updated.display_name, "Acme Workspace");
        assert_eq!(updated.project_id.as_deref(), Some("acme-mail"));
        assert_eq!(updated.created_at, created.created_at);

        let renamed = database
            .rename_google_oauth_client("client-a.apps.googleusercontent.com", "Acme Primary")
            .unwrap();
        assert_eq!(renamed.display_name, "Acme Primary");

        database
            .adopt_mail_account_with_client(
                "alice@acme.test",
                MailProviderKind::Gmail,
                Some("client-a.apps.googleusercontent.com"),
            )
            .unwrap();
        database
            .adopt_calendar_account_with_client(
                "alice-cal@acme.test",
                Some("client-a.apps.googleusercontent.com"),
            )
            .unwrap();

        let (mail, cal) = database
            .google_oauth_client_usage("client-a.apps.googleusercontent.com")
            .unwrap();
        assert_eq!(mail, vec!["alice@acme.test"]);
        assert_eq!(cal, vec!["alice-cal@acme.test"]);

        let err = database
            .delete_google_oauth_client("client-a.apps.googleusercontent.com")
            .unwrap_err()
            .to_string();
        assert!(err.contains("alice@acme.test"), "{err}");
        assert!(err.contains("alice-cal@acme.test"), "{err}");

        // Unbind mail and calendar accounts, then delete succeeds.
        database
            .set_account_oauth_client("alice@acme.test", None)
            .unwrap();
        database
            .set_calendar_account_oauth_client("alice-cal@acme.test", None)
            .unwrap();
        database
            .delete_google_oauth_client("client-a.apps.googleusercontent.com")
            .unwrap();
        assert!(database.list_google_oauth_clients().unwrap().is_empty());
    }

    #[test]
    fn calendar_usage_ignores_microsoft_accounts_with_the_same_client_id() {
        use crate::models::CalendarProviderKind;

        let database = Database::open_memory();
        database
            .upsert_google_oauth_client("client-a.apps.googleusercontent.com", "Acme Corp", None)
            .unwrap();
        database
            .adopt_calendar_account_with_client(
                "alice-cal@acme.test",
                Some("client-a.apps.googleusercontent.com"),
            )
            .unwrap();
        database
            .adopt_calendar_account_with_provider(
                "outlook-cal@acme.test",
                CalendarProviderKind::Microsoft,
                Some("client-a.apps.googleusercontent.com"),
            )
            .unwrap();

        let (mail, calendar) = database
            .google_oauth_client_usage("client-a.apps.googleusercontent.com")
            .unwrap();
        assert!(mail.is_empty());
        assert_eq!(calendar, vec!["alice-cal@acme.test"]);
    }
}
