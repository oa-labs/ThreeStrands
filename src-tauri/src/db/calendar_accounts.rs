//! Calendar account persistence. Calendar OAuth credentials stay in the OS
//! keychain; SQLite stores only the identities needed to discover them again.

use super::{Database, DatabaseError, DbResult};
use crate::models::CalendarAccount;
use chrono::Utc;
use rusqlite::{params, OptionalExtension};
use serde_json::Value;

fn calendar_account_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<CalendarAccount> {
    Ok(CalendarAccount {
        email: row.get(0)?,
        connected_at: row.get(1)?,
        status: row.get(2)?,
        sort_order: row.get(3)?,
        provider: row.get(4)?,
        oauth_client_id: row.get(5)?,
        oauth_client_name: row.get(6)?,
        oauth_client_missing: false,
    })
}

impl Database {
    pub fn list_calendar_accounts(&self) -> DbResult<Vec<CalendarAccount>> {
        self.with_connection(|connection| {
            let mut statement = connection.prepare(
                "SELECT ca.email, ca.connected_at, ca.status, ca.sort_order, ca.provider, ca.oauth_client_id, c.display_name
                 FROM calendar_accounts ca
                 LEFT JOIN google_oauth_clients c ON c.client_id = ca.oauth_client_id
                 ORDER BY ca.sort_order, ca.email",
            )?;
            let rows = statement.query_map([], calendar_account_from_row)?;
            Ok(rows.collect::<Result<Vec<_>, _>>()?)
        })
    }

    pub fn get_calendar_account(&self, email: &str) -> DbResult<Option<CalendarAccount>> {
        self.with_connection(|connection| {
            Ok(connection
                .query_row(
                    "SELECT ca.email, ca.connected_at, ca.status, ca.sort_order, ca.provider, ca.oauth_client_id, c.display_name
                     FROM calendar_accounts ca
                     LEFT JOIN google_oauth_clients c ON c.client_id = ca.oauth_client_id
                     WHERE ca.email = ?1",
                    [email],
                    calendar_account_from_row,
                )
                .optional()?)
        })
    }

    pub fn calendar_account_oauth_client_id(&self, email: &str) -> DbResult<Option<String>> {
        self.with_connection(|connection| {
            Ok(connection
                .query_row(
                    "SELECT oauth_client_id FROM calendar_accounts WHERE email = ?1",
                    [email],
                    |row| row.get::<_, Option<String>>(0),
                )
                .optional()?
                .flatten())
        })
    }

    pub fn adopt_calendar_account(&self, email: &str) -> DbResult<()> {
        self.with_connection(|connection| {
            connection.execute(
                // A new account goes last; reconnecting one keeps its place and
                // preserves any existing OAuth client binding.
                "INSERT INTO calendar_accounts(email, connected_at, status, sort_order)
                 VALUES (?1, ?2, 'connected', (SELECT COALESCE(MAX(sort_order), -1) + 1 FROM calendar_accounts))
                 ON CONFLICT(email) DO UPDATE SET connected_at = excluded.connected_at, status='connected'",
                params![email, Utc::now().to_rfc3339()],
            )?;
            Ok(())
        })
    }

    pub fn adopt_calendar_account_with_client(
        &self,
        email: &str,
        oauth_client_id: Option<&str>,
    ) -> DbResult<()> {
        self.with_connection(|connection| {
            connection.execute(
                "INSERT INTO calendar_accounts(email, connected_at, status, sort_order, oauth_client_id)
                 VALUES (?1, ?2, 'connected', (SELECT COALESCE(MAX(sort_order), -1) + 1 FROM calendar_accounts), ?3)
                 ON CONFLICT(email) DO UPDATE SET
                     connected_at = excluded.connected_at,
                     status = 'connected',
                     oauth_client_id = excluded.oauth_client_id",
                params![email, Utc::now().to_rfc3339(), oauth_client_id],
            )?;
            Ok(())
        })
    }

    #[cfg(test)]
    pub fn set_calendar_account_oauth_client(
        &self,
        email: &str,
        oauth_client_id: Option<&str>,
    ) -> DbResult<()> {
        let changed = self.with_connection(|connection| {
            Ok(connection.execute(
                "UPDATE calendar_accounts SET oauth_client_id = ?1 WHERE email = ?2",
                params![oauth_client_id, email],
            )?)
        })?;
        if changed == 0 {
            return Err(DatabaseError::NotFound("Calendar account"));
        }
        Ok(())
    }

    pub fn reorder_calendar_accounts(&self, ordered_emails: &[String]) -> DbResult<()> {
        self.with_transaction(|transaction| {
            for (index, email) in ordered_emails.iter().enumerate() {
                transaction.execute(
                    "UPDATE calendar_accounts SET sort_order = ?1 WHERE email = ?2",
                    params![index as i64, email],
                )?;
            }
            Ok(())
        })
    }

    pub fn remove_calendar_account(&self, email: &str) -> DbResult<()> {
        self.with_transaction(|transaction| {
            transaction.execute("DELETE FROM note_event_cache WHERE account = ?1", [email])?;
            // Tasks and goals at this address go with the calendar account,
            // matched without regard to case, unless a mail account at the
            // same address still owns them; tasks that supported a deleted
            // goal are unlinked the way deleting the goal itself would.
            transaction.execute(
                "UPDATE tasks SET goal_id = NULL
                 WHERE goal_id IN (
                     SELECT id FROM goals
                     WHERE lower(account_id) = lower(?1)
                       AND NOT EXISTS (SELECT 1 FROM accounts WHERE lower(email) = lower(?1))
                 )",
                [email],
            )?;
            let removed_task_ids: Vec<String> = {
                let mut statement = transaction.prepare(
                    "SELECT id FROM tasks
                     WHERE lower(account_id) = lower(?1)
                       AND NOT EXISTS (SELECT 1 FROM accounts WHERE lower(email) = lower(?1))",
                )?;
                let rows = statement.query_map([email], |row| row.get(0))?;
                rows.collect::<Result<_, _>>()?
            };
            for task_id in &removed_task_ids {
                super::task_attachments::delete_task_attachments_for_task(
                    transaction,
                    task_id,
                    false,
                )?;
            }
            transaction.execute(
                "DELETE FROM tasks
                 WHERE lower(account_id) = lower(?1)
                   AND NOT EXISTS (SELECT 1 FROM accounts WHERE lower(email) = lower(?1))",
                [email],
            )?;
            transaction.execute(
                "DELETE FROM goals
                 WHERE lower(account_id) = lower(?1)
                   AND NOT EXISTS (SELECT 1 FROM accounts WHERE lower(email) = lower(?1))",
                [email],
            )?;
            transaction.execute("DELETE FROM calendar_accounts WHERE email = ?1", [email])?;
            Ok(())
        })
    }

    /// Whether any calendar account is signed in on this device.
    pub fn has_connected_calendar_account(&self) -> DbResult<bool> {
        self.with_connection(|connection| {
            Ok(connection.query_row(
                "SELECT EXISTS(SELECT 1 FROM calendar_accounts WHERE status='connected')",
                [],
                |row| row.get(0),
            )?)
        })
    }

    pub fn disconnect_calendar_account_locally(&self, email: &str) -> DbResult<()> {
        let changed = self.with_connection(|connection| {
            Ok(connection.execute(
                "UPDATE calendar_accounts SET status='needs_reauth' WHERE email=?1",
                [email],
            )?)
        })?;
        if changed == 0 {
            return Err(DatabaseError::NotFound("Calendar account"));
        }
        Ok(())
    }

    /// Records that Google rejected this account's saved sign-in, so Settings
    /// offers Reconnect. A missing row is not an error worth failing the
    /// caller over.
    pub fn mark_calendar_account_needs_reauth(&self, email: &str) -> DbResult<()> {
        self.with_connection(|connection| {
            connection.execute(
                "UPDATE calendar_accounts SET status='needs_reauth' WHERE email=?1",
                [email],
            )?;
            Ok(())
        })
    }

    /// `None` means the account has never chosen calendars, so callers should
    /// initialize the common default (primary only). `Some(vec![])` is an
    /// intentional empty selection and must remain an empty schedule.
    pub fn calendar_selection(&self, email: &str) -> DbResult<Option<Vec<String>>> {
        self.with_connection(|connection| {
            let initialized = connection
                .query_row(
                    "SELECT selection_initialized FROM calendar_accounts WHERE email = ?1",
                    [email],
                    |row| row.get::<_, bool>(0),
                )
                .optional()?
                .ok_or(DatabaseError::NotFound("Calendar account"))?;
            if !initialized {
                return Ok(None);
            }
            let mut statement = connection.prepare(
                "SELECT calendar_id FROM calendar_selections
                 WHERE account_id = ?1 ORDER BY calendar_id",
            )?;
            let rows = statement.query_map([email], |row| row.get(0))?;
            Ok(Some(rows.collect::<Result<Vec<_>, _>>()?))
        })
    }

    /// None means primary only. An explicit empty list disables availability
    /// checks for this account without changing the visible calendars.
    pub fn availability_calendar_selection(&self, email: &str) -> DbResult<Option<Vec<String>>> {
        self.with_connection(|connection| {
            let value: Option<String> = connection
                .query_row(
                    "SELECT availability_calendar_ids FROM calendar_accounts WHERE email=?1",
                    [email],
                    |row| row.get(0),
                )
                .optional()?
                .ok_or(DatabaseError::NotFound("Calendar account"))?;
            value
                .map(|value| {
                    serde_json::from_str(&value).map_err(|_| {
                        DatabaseError::corrupt("Invalid availability calendar selection")
                    })
                })
                .transpose()
        })
    }

    pub fn set_availability_calendar_selection(&self, email: &str, ids: &[String]) -> DbResult<()> {
        let value = serde_json::to_string(ids)
            .map_err(|_| DatabaseError::invalid("Invalid availability calendar selection"))?;
        self.with_connection(|connection| {
            if connection.execute(
                "UPDATE calendar_accounts SET availability_calendar_ids=?1 WHERE email=?2",
                params![value, email],
            )? == 0
            {
                return Err(DatabaseError::NotFound("Calendar account"));
            }
            Ok(())
        })
    }

    pub(crate) fn calendar_selection_payload(&self, email: &str) -> DbResult<Value> {
        let mut payload = serde_json::json!({ "accountId": email, "calendarIds": self.calendar_selection(email)?.unwrap_or_default() });
        if let Some(ids) = self.availability_calendar_selection(email)? {
            payload["availabilityCalendarIds"] = serde_json::json!(ids);
        }
        Ok(payload)
    }

    pub fn set_calendar_selection(&self, email: &str, calendar_ids: &[String]) -> DbResult<()> {
        self.with_transaction(|transaction| {
            let changed = transaction.execute(
                "UPDATE calendar_accounts SET selection_initialized = 1 WHERE email = ?1",
                [email],
            )?;
            if changed == 0 {
                return Err(DatabaseError::NotFound("Calendar account"));
            }
            transaction.execute(
                "DELETE FROM calendar_selections WHERE account_id = ?1",
                [email],
            )?;
            for calendar_id in calendar_ids {
                transaction.execute(
                    "INSERT INTO calendar_selections(account_id, calendar_id) VALUES (?1, ?2)",
                    params![email, calendar_id],
                )?;
            }
            Ok(())
        })
    }
}

/// Settings import: adds a calendar account from the file as
/// `needs_reauth`, or updates one already here, which keeps its status,
/// connection, and OAuth client binding. The row is matched without regard
/// to case, as the account's other device-local state is keyed by its
/// stored spelling. Selected and availability calendars are written only
/// for a new row or one that never chose calendars here, so an import
/// never overrides this device's choices.
pub(super) fn upsert_imported_calendar_account(
    connection: &rusqlite::Connection,
    account: &crate::transfer::TransferCalendarAccount,
    connected_at: &str,
) -> DbResult<()> {
    let existing: Option<(String, bool)> = connection
        .query_row(
            "SELECT email, selection_initialized FROM calendar_accounts
             WHERE lower(email) = lower(?1)",
            [&account.email],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    let availability = account
        .availability_calendar_ids
        .as_ref()
        .map(serde_json::to_string)
        .transpose()
        .map_err(|_| DatabaseError::invalid("Invalid availability calendar selection"))?;
    match existing {
        None => {
            connection.execute(
                "INSERT INTO calendar_accounts(
                     email, connected_at, status, sort_order, provider,
                     selection_initialized, availability_calendar_ids
                 ) VALUES (?1, ?2, 'needs_reauth', ?3, ?4, ?5, ?6)",
                params![
                    account.email,
                    connected_at,
                    account.sort_order,
                    account.provider,
                    account.calendar_ids.is_some(),
                    availability,
                ],
            )?;
            if let Some(ids) = &account.calendar_ids {
                for calendar_id in ids {
                    connection.execute(
                        "INSERT INTO calendar_selections(account_id, calendar_id)
                         VALUES (?1, ?2)",
                        params![account.email, calendar_id],
                    )?;
                }
            }
        }
        Some((email, initialized)) => {
            connection.execute(
                "UPDATE calendar_accounts SET sort_order = ?1 WHERE email = ?2",
                params![account.sort_order, email],
            )?;
            if !initialized {
                if let Some(ids) = &account.calendar_ids {
                    connection.execute(
                        "DELETE FROM calendar_selections WHERE account_id = ?1",
                        [&email],
                    )?;
                    for calendar_id in ids {
                        connection.execute(
                            "INSERT INTO calendar_selections(account_id, calendar_id)
                             VALUES (?1, ?2)",
                            params![email, calendar_id],
                        )?;
                    }
                    connection.execute(
                        "UPDATE calendar_accounts SET selection_initialized = 1
                         WHERE email = ?1",
                        [&email],
                    )?;
                }
                if availability.is_some() {
                    connection.execute(
                        "UPDATE calendar_accounts
                         SET availability_calendar_ids = ?1 WHERE email = ?2",
                        params![availability, email],
                    )?;
                }
            }
        }
    }
    Ok(())
}

impl Database {
    /// Stores a calendar account another device added or reordered.
    pub(crate) fn upsert_synced_calendar(&self, value: &Value) -> DbResult<()> {
        let email = value
            .get("email")
            .and_then(Value::as_str)
            .ok_or_else(|| DatabaseError::corrupt("Invalid calendar account"))?;
        // Devices from before calendar ordering send no sortOrder: a new
        // account then goes last and an existing one keeps its place.
        let sort_order = value.get("sortOrder").and_then(Value::as_i64);
        self.with_connection(|connection| {
            connection.execute(
                "INSERT INTO calendar_accounts(email,connected_at,status,sort_order)
                 VALUES(?1,?2,'needs_reauth',COALESCE(?3,(SELECT COALESCE(MAX(sort_order),-1)+1 FROM calendar_accounts)))
                 ON CONFLICT(email) DO UPDATE SET sort_order=COALESCE(?3,sort_order)",
                params![email, Utc::now().to_rfc3339(), sort_order],
            )?;
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn calendar_accounts_are_independent_from_mail_accounts() {
        let database = Database::open_memory();
        database
            .adopt_calendar_account("calendar@example.com")
            .unwrap();

        assert!(database.list_accounts().unwrap().is_empty());
        assert_eq!(
            database.list_calendar_accounts().unwrap()[0].email,
            "calendar@example.com"
        );

        database
            .remove_calendar_account("calendar@example.com")
            .unwrap();
        assert!(database.list_calendar_accounts().unwrap().is_empty());
    }

    #[test]
    fn marking_needs_reauth_flips_status_and_tolerates_a_missing_row() {
        let database = Database::open_memory();
        database
            .adopt_calendar_account("calendar@example.com")
            .unwrap();
        database
            .mark_calendar_account_needs_reauth("calendar@example.com")
            .unwrap();
        assert_eq!(
            database.list_calendar_accounts().unwrap()[0].status,
            "needs_reauth"
        );
        // A row that is already gone must not fail the listing that found it.
        database
            .mark_calendar_account_needs_reauth("gone@example.com")
            .unwrap();
    }

    fn owned_task(database: &Database, account_id: &str, title: &str) -> crate::models::ThreadTask {
        database
            .create_task(&crate::models::CreateTaskRequest {
                account_id: account_id.into(),
                thread_id: None,
                source_message_id: None,
                subject_snapshot: None,
                title: title.into(),
                notes: None,
                kind: "action".into(),
                due_kind: "none".into(),
                due_value: None,
                time_zone: None,
                repeat_interval_days: None,
                evidence_text: None,
                goal_id: None,
            })
            .unwrap()
    }

    fn owned_goal(database: &Database, account_id: &str, title: &str) -> crate::models::Goal {
        database
            .create_goal(&crate::models::CreateGoalRequest {
                account_id: account_id.into(),
                title: title.into(),
                notes: None,
                horizon: "quarter".into(),
                period: "2026-Q4".into(),
                parent_goal_id: None,
            })
            .unwrap()
    }

    #[test]
    fn removing_a_calendar_account_deletes_its_tasks_and_goals_unless_a_mail_account_shares_the_address(
    ) {
        let database = Database::open_memory();
        database.adopt_calendar_account("cal@example.com").unwrap();
        database
            .adopt_calendar_account("shared@example.com")
            .unwrap();
        // The mail account spells the shared address with capitals.
        database.adopt_account("Shared@Example.com").unwrap();
        let cal_task = owned_task(&database, "cal@example.com", "Calendar task");
        let cal_goal = owned_goal(&database, "cal@example.com", "Calendar goal");
        let shared_task = owned_task(&database, "shared@example.com", "Shared task");
        let shared_goal = owned_goal(&database, "shared@example.com", "Shared goal");

        database.remove_calendar_account("cal@example.com").unwrap();

        assert!(database.get_task(&cal_task.id).unwrap().is_none());
        assert!(!database
            .list_goals(None)
            .unwrap()
            .iter()
            .any(|goal| goal.id == cal_goal.id));
        assert_eq!(database.list_goals(None).unwrap().len(), 1);
        assert_eq!(database.list_goals(None).unwrap()[0].id, shared_goal.id);
        assert!(database.get_task(&shared_task.id).unwrap().is_some());

        database
            .remove_calendar_account("shared@example.com")
            .unwrap();

        assert!(database.list_calendar_accounts().unwrap().is_empty());
        assert!(database
            .get_account("Shared@Example.com")
            .unwrap()
            .is_some());
        assert!(database.get_task(&shared_task.id).unwrap().is_some());
        assert_eq!(database.list_goals(None).unwrap()[0].id, shared_goal.id);
    }

    #[test]
    fn calendar_accounts_keep_their_chosen_order_through_a_reconnect() {
        let database = Database::open_memory();
        for email in ["home@example.com", "side@example.com", "work@example.com"] {
            database.adopt_calendar_account(email).unwrap();
        }
        let emails = |database: &Database| -> Vec<String> {
            database
                .list_calendar_accounts()
                .unwrap()
                .into_iter()
                .map(|account| account.email)
                .collect()
        };
        assert_eq!(
            emails(&database),
            ["home@example.com", "side@example.com", "work@example.com"]
        );

        database
            .reorder_calendar_accounts(&[
                "work@example.com".into(),
                "home@example.com".into(),
                "side@example.com".into(),
            ])
            .unwrap();
        assert_eq!(
            emails(&database),
            ["work@example.com", "home@example.com", "side@example.com"]
        );

        // Reconnecting refreshes the connection without moving the account.
        database
            .disconnect_calendar_account_locally("work@example.com")
            .unwrap();
        database.adopt_calendar_account("work@example.com").unwrap();
        assert_eq!(
            emails(&database),
            ["work@example.com", "home@example.com", "side@example.com"]
        );

        database.adopt_calendar_account("new@example.com").unwrap();
        assert_eq!(
            emails(&database).last().map(String::as_str),
            Some("new@example.com")
        );
    }

    #[test]
    fn availability_selection_is_independent_persistent_and_preserved_on_reconnect() {
        let database = Database::open_memory();
        database
            .adopt_calendar_account("calendar@example.com")
            .unwrap();
        database
            .set_calendar_selection(
                "calendar@example.com",
                &["holidays".into(), "shared".into()],
            )
            .unwrap();
        assert_eq!(
            database
                .availability_calendar_selection("calendar@example.com")
                .unwrap(),
            None
        );
        database
            .set_availability_calendar_selection(
                "calendar@example.com",
                &["calendar@example.com".into()],
            )
            .unwrap();
        database
            .set_calendar_selection("calendar@example.com", &[])
            .unwrap();
        database
            .adopt_calendar_account("calendar@example.com")
            .unwrap();
        assert_eq!(
            database
                .availability_calendar_selection("calendar@example.com")
                .unwrap(),
            Some(vec!["calendar@example.com".into()])
        );
        assert_eq!(
            database.calendar_selection("calendar@example.com").unwrap(),
            Some(vec![])
        );
        database
            .set_availability_calendar_selection("calendar@example.com", &[])
            .unwrap();
        assert_eq!(
            database
                .availability_calendar_selection("calendar@example.com")
                .unwrap(),
            Some(vec![])
        );
        assert_eq!(
            database
                .calendar_selection_payload("calendar@example.com")
                .unwrap()["availabilityCalendarIds"],
            serde_json::json!([])
        );
    }

    #[test]
    fn calendar_selection_distinguishes_default_from_explicitly_empty() {
        let database = Database::open_memory();
        database
            .adopt_calendar_account("calendar@example.com")
            .unwrap();
        assert_eq!(
            database.calendar_selection("calendar@example.com").unwrap(),
            None
        );

        database
            .set_calendar_selection("calendar@example.com", &["primary@example.com".to_string()])
            .unwrap();
        assert_eq!(
            database.calendar_selection("calendar@example.com").unwrap(),
            Some(vec!["primary@example.com".to_string()])
        );

        database
            .set_calendar_selection("calendar@example.com", &[])
            .unwrap();
        assert_eq!(
            database.calendar_selection("calendar@example.com").unwrap(),
            Some(vec![])
        );
    }
}
