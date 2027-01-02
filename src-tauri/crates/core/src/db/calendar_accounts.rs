//! Calendar account persistence. Calendar OAuth credentials stay in the OS
//! keychain; SQLite stores only the identities needed to discover them again.

use super::{Database, DatabaseError, DbResult};
use crate::models::{CalendarAccount, CalendarProviderKind};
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
                "SELECT ca.email, ca.connected_at, ca.status, ca.sort_order, ca.provider, ca.oauth_client_id, CASE WHEN ca.provider = 'microsoft' THEN mc.display_name ELSE c.display_name END
                 FROM calendar_accounts ca
                 LEFT JOIN google_oauth_clients c ON ca.provider = 'google' AND c.client_id = ca.oauth_client_id
                 LEFT JOIN microsoft_oauth_clients mc ON ca.provider = 'microsoft' AND mc.client_id = ca.oauth_client_id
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
                    "SELECT ca.email, ca.connected_at, ca.status, ca.sort_order, ca.provider, ca.oauth_client_id, CASE WHEN ca.provider = 'microsoft' THEN mc.display_name ELSE c.display_name END
                     FROM calendar_accounts ca
                     LEFT JOIN google_oauth_clients c ON ca.provider = 'google' AND c.client_id = ca.oauth_client_id
                     LEFT JOIN microsoft_oauth_clients mc ON ca.provider = 'microsoft' AND mc.client_id = ca.oauth_client_id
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

    /// Case-insensitive lookup of `(provider, oauth_client_id)`, matching
    /// [`Self::adopt_calendar_account_with_provider`]'s identity check so
    /// interactive OAuth guards refuse a cross-provider row before writing
    /// a token regardless of email casing.
    pub fn calendar_account_provider_and_client(
        &self,
        email: &str,
    ) -> DbResult<Option<(String, Option<String>)>> {
        self.with_connection(|connection| {
            Ok(connection
                .query_row(
                    "SELECT provider, oauth_client_id FROM calendar_accounts WHERE lower(email) = lower(?1)",
                    [email],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .optional()?)
        })
    }

    pub fn get_calendar_account_ignoring_case(
        &self,
        email: &str,
    ) -> DbResult<Option<CalendarAccount>> {
        self.with_connection(|connection| {
            Ok(connection
                .query_row(
                    "SELECT ca.email, ca.connected_at, ca.status, ca.sort_order, ca.provider, ca.oauth_client_id, CASE WHEN ca.provider = 'microsoft' THEN mc.display_name ELSE c.display_name END
                     FROM calendar_accounts ca
                     LEFT JOIN google_oauth_clients c ON ca.provider = 'google' AND c.client_id = ca.oauth_client_id
                     LEFT JOIN microsoft_oauth_clients mc ON ca.provider = 'microsoft' AND mc.client_id = ca.oauth_client_id
                     WHERE lower(ca.email) = lower(?1)",
                    [email],
                    calendar_account_from_row,
                )
                .optional()?)
        })
    }

    pub fn adopt_calendar_account(&self, email: &str) -> DbResult<()> {
        self.with_transaction(|transaction| {
            // A new account goes last; reconnecting one (matched without
            // regard to case) keeps its stored spelling, place, provider,
            // and OAuth client binding.
            let now = Utc::now().to_rfc3339();
            let updated = transaction.execute(
                "UPDATE calendar_accounts
                 SET connected_at = ?2, status = 'connected'
                 WHERE lower(email) = lower(?1)",
                params![email, now],
            )?;
            if updated == 0 {
                transaction.execute(
                    "INSERT INTO calendar_accounts(email, connected_at, status, sort_order)
                     VALUES (?1, ?2, 'connected', (SELECT COALESCE(MAX(sort_order), -1) + 1 FROM calendar_accounts))",
                    params![email, now],
                )?;
            }
            Ok(())
        })
    }

    pub fn adopt_calendar_account_with_client(
        &self,
        email: &str,
        oauth_client_id: Option<&str>,
    ) -> DbResult<()> {
        self.adopt_calendar_account_with_provider(
            email,
            CalendarProviderKind::Google,
            oauth_client_id,
        )
    }

    /// Connects (or reconnects) `email` as `provider`, matched without
    /// regard to case. A row already connected under a different provider
    /// is refused rather than overwritten: its credential belongs to the
    /// other service, so adopting it here would silently rebind the
    /// address. A same-provider reconnect refreshes the connection time,
    /// status, and OAuth client binding in place, keeping its place in
    /// the chosen order; a new account goes last.
    pub fn adopt_calendar_account_with_provider(
        &self,
        email: &str,
        provider: CalendarProviderKind,
        oauth_client_id: Option<&str>,
    ) -> DbResult<()> {
        self.with_transaction(|transaction| {
            let existing_provider: Option<String> = transaction
                .query_row(
                    "SELECT provider FROM calendar_accounts WHERE lower(email) = lower(?1)",
                    [email],
                    |row| row.get(0),
                )
                .optional()?;
            let now = Utc::now().to_rfc3339();
            match &existing_provider {
                Some(existing) => {
                    if CalendarProviderKind::parse(existing) != Some(provider) {
                        return Err(DatabaseError::invalid(format!(
                            "Calendar account {email} is already connected as a {existing} calendar account and cannot be reconnected as a {} calendar account.",
                            provider.as_str()
                        )));
                    }
                    transaction.execute(
                        "UPDATE calendar_accounts
                         SET connected_at = ?2, status = 'connected', oauth_client_id = ?3
                         WHERE lower(email) = lower(?1)",
                        params![email, now, oauth_client_id],
                    )?;
                }
                None => {
                    transaction.execute(
                        "INSERT INTO calendar_accounts(email, connected_at, status, sort_order, provider, oauth_client_id)
                         VALUES (?1, ?2, 'connected', (SELECT COALESCE(MAX(sort_order), -1) + 1 FROM calendar_accounts), ?3, ?4)",
                        params![email, now, provider.as_str(), oauth_client_id],
                    )?;
                }
            }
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

    pub fn calendar_selection_payload(&self, email: &str) -> DbResult<Value> {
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
    let existing: Option<(String, bool, String)> = connection
        .query_row(
            "SELECT email, selection_initialized, provider FROM calendar_accounts
             WHERE lower(email) = lower(?1)",
            [&account.email],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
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
        Some((email, initialized, existing_provider)) => {
            connection.execute(
                "UPDATE calendar_accounts SET sort_order = ?1 WHERE email = ?2",
                params![account.sort_order, email],
            )?;
            // Selections are provider-specific calendar ids: copying them
            // onto a row connected through a different provider would
            // point this device at calendars that do not exist there.
            if !initialized && existing_provider == account.provider {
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
    pub fn upsert_synced_calendar(&self, value: &Value) -> DbResult<()> {
        let email = value
            .get("email")
            .and_then(Value::as_str)
            .ok_or_else(|| DatabaseError::corrupt("Invalid calendar account"))?;
        // Devices from before calendar ordering send no sortOrder: a new
        // account then goes last and an existing one keeps its place.
        let sort_order = value.get("sortOrder").and_then(Value::as_i64);
        // Devices from before providers existed send no provider, and an
        // explicit null reads the same way: both mean the stored default.
        // A present provider must be one this build understands, and an
        // existing row keeps its own provider whatever arrives later.
        let provider = match value.get("provider") {
            None | Some(Value::Null) => CalendarProviderKind::Google.as_str(),
            Some(Value::String(provider)) => CalendarProviderKind::parse(provider)
                .ok_or_else(|| DatabaseError::corrupt("Invalid calendar account provider"))?
                .as_str(),
            Some(_) => return Err(DatabaseError::corrupt("Invalid calendar account provider")),
        };
        self.with_connection(|connection| {
            connection.execute(
                "INSERT INTO calendar_accounts(email,connected_at,status,sort_order,provider)
                 VALUES(?1,?2,'needs_reauth',COALESCE(?3,(SELECT COALESCE(MAX(sort_order),-1)+1 FROM calendar_accounts)),?4)
                 ON CONFLICT(email) DO UPDATE SET sort_order=COALESCE(?3,sort_order)",
                params![email, Utc::now().to_rfc3339(), sort_order, provider],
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

    #[test]
    fn oauth_client_name_resolves_strictly_by_provider() {
        let database = Database::open_memory();
        // The same client id string exists in both catalogs under
        // different names: each account must resolve its own provider's.
        database
            .upsert_google_oauth_client("shared-client", "Google Name", None)
            .unwrap();
        database
            .upsert_microsoft_oauth_client("shared-client", "common", "Microsoft Name")
            .unwrap();
        database
            .upsert_google_oauth_client("google-only-client", "Google Only", None)
            .unwrap();

        database
            .adopt_calendar_account_with_provider(
                "g@example.com",
                CalendarProviderKind::Google,
                Some("shared-client"),
            )
            .unwrap();
        database
            .adopt_calendar_account_with_provider(
                "m@example.com",
                CalendarProviderKind::Microsoft,
                Some("shared-client"),
            )
            .unwrap();
        // A Microsoft account bound to a Google-only client id resolves
        // no name rather than the Google client's.
        database
            .adopt_calendar_account_with_provider(
                "cross@example.com",
                CalendarProviderKind::Microsoft,
                Some("google-only-client"),
            )
            .unwrap();

        let accounts = database.list_calendar_accounts().unwrap();
        let by_email = |email: &str| {
            accounts
                .iter()
                .find(|account| account.email == email)
                .unwrap()
        };
        assert_eq!(
            by_email("g@example.com").oauth_client_name.as_deref(),
            Some("Google Name")
        );
        assert_eq!(
            by_email("m@example.com").oauth_client_name.as_deref(),
            Some("Microsoft Name")
        );
        assert_eq!(by_email("cross@example.com").oauth_client_name, None);
        assert_eq!(
            database
                .get_calendar_account("m@example.com")
                .unwrap()
                .unwrap()
                .oauth_client_name
                .as_deref(),
            Some("Microsoft Name")
        );
    }

    #[test]
    fn adopting_under_a_different_provider_refuses_to_overwrite() {
        let database = Database::open_memory();
        database
            .adopt_calendar_account_with_provider(
                "person@example.com",
                CalendarProviderKind::Google,
                Some("google-client"),
            )
            .unwrap();
        database
            .adopt_calendar_account_with_provider(
                "outlook@example.com",
                CalendarProviderKind::Microsoft,
                Some("microsoft-client"),
            )
            .unwrap();

        // Both directions refuse, including through a case variant.
        let err = database
            .adopt_calendar_account_with_provider(
                "PERSON@example.com",
                CalendarProviderKind::Microsoft,
                Some("microsoft-client"),
            )
            .unwrap_err()
            .to_string();
        assert!(err.contains("already connected as a google"), "{err}");
        assert!(database
            .adopt_calendar_account_with_client("outlook@example.com", Some("google-client"))
            .is_err());
        assert!(database
            .adopt_calendar_account_with_provider(
                "Outlook@Example.com",
                CalendarProviderKind::Google,
                None,
            )
            .is_err());

        // The refused attempts left both rows untouched.
        let google = database
            .get_calendar_account("person@example.com")
            .unwrap()
            .unwrap();
        assert_eq!(google.provider, "google");
        assert_eq!(google.oauth_client_id.as_deref(), Some("google-client"));
        let microsoft = database
            .get_calendar_account("outlook@example.com")
            .unwrap()
            .unwrap();
        assert_eq!(microsoft.provider, "microsoft");
        assert_eq!(
            microsoft.oauth_client_id.as_deref(),
            Some("microsoft-client")
        );
        assert_eq!(database.list_calendar_accounts().unwrap().len(), 2);
    }

    #[test]
    fn same_provider_reconnect_keeps_sort_order_and_updates_client() {
        let database = Database::open_memory();
        database
            .adopt_calendar_account_with_provider(
                "first@example.com",
                CalendarProviderKind::Google,
                Some("old-google-client"),
            )
            .unwrap();
        database
            .adopt_calendar_account_with_provider(
                "outlook@example.com",
                CalendarProviderKind::Microsoft,
                Some("old-microsoft-client"),
            )
            .unwrap();
        database
            .adopt_calendar_account_with_provider(
                "last@example.com",
                CalendarProviderKind::Google,
                None,
            )
            .unwrap();
        database
            .disconnect_calendar_account_locally("outlook@example.com")
            .unwrap();

        database
            .adopt_calendar_account_with_provider(
                "Outlook@Example.com",
                CalendarProviderKind::Microsoft,
                Some("new-microsoft-client"),
            )
            .unwrap();
        database
            .adopt_calendar_account_with_client("first@example.com", Some("new-google-client"))
            .unwrap();

        let accounts = database.list_calendar_accounts().unwrap();
        assert_eq!(
            accounts
                .iter()
                .map(|account| (account.email.as_str(), account.sort_order))
                .collect::<Vec<_>>(),
            [
                ("first@example.com", 0),
                ("outlook@example.com", 1),
                ("last@example.com", 2),
            ]
        );
        let reconnected = accounts
            .iter()
            .find(|account| account.email == "outlook@example.com")
            .unwrap();
        assert_eq!(reconnected.status, "connected");
        assert_eq!(reconnected.provider, "microsoft");
        assert_eq!(
            reconnected.oauth_client_id.as_deref(),
            Some("new-microsoft-client")
        );
        assert_eq!(
            accounts[0].oauth_client_id.as_deref(),
            Some("new-google-client")
        );
    }

    #[test]
    fn upsert_synced_calendar_records_provider_and_never_overwrites_it() {
        let database = Database::open_memory();

        database
            .upsert_synced_calendar(&serde_json::json!({
                "email": "outlook@example.com", "provider": "microsoft", "sortOrder": 0
            }))
            .unwrap();
        database
            .upsert_synced_calendar(&serde_json::json!({"email": "plain@example.com"}))
            .unwrap();
        assert_eq!(
            database
                .get_calendar_account("outlook@example.com")
                .unwrap()
                .unwrap()
                .provider,
            "microsoft"
        );
        assert_eq!(
            database
                .get_calendar_account("plain@example.com")
                .unwrap()
                .unwrap()
                .provider,
            "google"
        );

        // An invalid provider is corrupt data, not a silent default, and
        // neither a later Google payload nor a later Microsoft payload
        // rewrites an existing row's provider.
        let err = database
            .upsert_synced_calendar(&serde_json::json!({
                "email": "bogus@example.com", "provider": "exchange"
            }))
            .unwrap_err()
            .to_string();
        assert!(err.contains("provider"), "{err}");
        assert!(database
            .get_calendar_account("bogus@example.com")
            .unwrap()
            .is_none());

        database
            .upsert_synced_calendar(&serde_json::json!({
                "email": "outlook@example.com", "provider": "google"
            }))
            .unwrap();
        database
            .upsert_synced_calendar(&serde_json::json!({
                "email": "plain@example.com", "provider": "microsoft"
            }))
            .unwrap();
        assert_eq!(
            database
                .get_calendar_account("outlook@example.com")
                .unwrap()
                .unwrap()
                .provider,
            "microsoft"
        );
        assert_eq!(
            database
                .get_calendar_account("plain@example.com")
                .unwrap()
                .unwrap()
                .provider,
            "google"
        );
    }

    #[test]
    fn provider_and_client_lookup_ignores_email_case() {
        let database = Database::open_memory();
        database
            .adopt_calendar_account_with_provider(
                "User@Outlook.com",
                CalendarProviderKind::Microsoft,
                Some("ms-client"),
            )
            .unwrap();
        assert_eq!(
            database
                .calendar_account_provider_and_client("user@outlook.com")
                .unwrap(),
            Some(("microsoft".to_string(), Some("ms-client".to_string())))
        );
        assert_eq!(
            database
                .calendar_account_provider_and_client("missing@outlook.com")
                .unwrap(),
            None
        );
    }

    #[test]
    fn adopt_calendar_account_reconnects_case_variants_without_duplicating() {
        let database = Database::open_memory();
        database
            .adopt_calendar_account_with_client("User@Example.com", Some("google-client"))
            .unwrap();
        database
            .mark_calendar_account_needs_reauth("User@Example.com")
            .unwrap();
        database.adopt_calendar_account("user@example.com").unwrap();
        let accounts = database.list_calendar_accounts().unwrap();
        assert_eq!(accounts.len(), 1);
        assert_eq!(accounts[0].email, "User@Example.com");
        assert_eq!(accounts[0].status, "connected");
        assert_eq!(
            accounts[0].oauth_client_id.as_deref(),
            Some("google-client")
        );
        assert_eq!(
            database
                .get_calendar_account_ignoring_case("USER@example.com")
                .unwrap()
                .map(|account| account.email),
            Some("User@Example.com".to_string())
        );
    }
}
