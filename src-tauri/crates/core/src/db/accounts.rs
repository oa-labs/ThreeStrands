//! Account persistence.

#[path = "accounts/switch_to_imap.rs"]
pub mod switch_to_imap;
pub(super) use switch_to_imap::canonical_gmail_id;

pub(super) fn gmail_imap_converted_on(
    connection: &rusqlite::Connection,
    account: &str,
) -> DbResult<bool> {
    Ok(connection
        .query_row(
            "SELECT gmail_imap_converted FROM accounts WHERE email=?1 AND provider='imap'",
            [account],
            |row| row.get(0),
        )
        .optional()?
        .unwrap_or(false))
}

use super::serialization_error;
use super::DatabaseError;
use super::{Database, DbResult};
use crate::models::{Account, MailProviderKind};
use chrono::Utc;
use rusqlite::{params, OptionalExtension};
use serde_json::{json, Value};

impl Database {
    pub fn is_gmail_imap_conversion(&self, account: &str) -> DbResult<bool> {
        self.with_connection(|connection| gmail_imap_converted_on(connection, account))
    }

    /// Replication advertises the original setup for a converted mailbox.
    /// A peer already connected keeps its own installed provider.
    pub fn replicated_mail_provider<'a>(&self, account: &'a Account) -> DbResult<&'a str> {
        if account.provider == "imap" && self.is_gmail_imap_conversion(&account.email)? {
            Ok("gmail")
        } else {
            Ok(&account.provider)
        }
    }

    /// The account the compose pipeline defaults to and the legacy
    /// single-account commands (`google_auth_status`, `connect_google`,
    /// `disconnect_google`) act on: the first row in `accounts`, or the
    /// pre-connect placeholder key before anything has been connected.
    ///
    /// Derived rather than cached so it cannot drift from the account
    /// catalog — this is the same rule startup used when it built a distinct
    /// "primary" credential from `list_accounts().next()`.
    pub fn primary_account_id(&self) -> String {
        // An account only available from another device cannot send here,
        // so it is the default only when nothing is set up on this device.
        self.list_accounts()
            .ok()
            .and_then(|accounts| {
                let fallback = accounts.first().map(|account| account.email.clone());
                accounts
                    .into_iter()
                    .find(|account| account.on_this_device)
                    .map(|account| account.email)
                    .or(fallback)
            })
            .unwrap_or_else(|| crate::auth::LEGACY_KEY.to_string())
    }

    pub fn list_accounts(&self) -> DbResult<Vec<Account>> {
        self.with_read_snapshot(|connection| {
            let mut statement = connection.prepare(
                "SELECT a.email, a.display_name, a.color, a.status, a.provider, a.sort_order, a.connected_at, a.last_synced_at, a.nickname, a.on_this_device, a.oauth_client_id, CASE WHEN a.provider = 'imap' THEN COALESCE(mc.display_name, c.display_name) ELSE COALESCE(c.display_name, mc.display_name) END
                 FROM accounts a
                 LEFT JOIN google_oauth_clients c ON c.client_id = a.oauth_client_id
                 LEFT JOIN microsoft_oauth_clients mc ON mc.client_id = a.oauth_client_id
                 ORDER BY a.sort_order",
            )?;
            let rows = statement.query_map([], account_from_row)?;
            let mut accounts = rows.collect::<Result<Vec<_>, _>>()?;
            for account in &mut accounts {
                enrich_label_model(connection, account)?;
            }
            Ok(accounts)
        })
    }

    /// Ensures an account exists and folds pre-multi-account state onto it.
    ///
    /// `provider` is the service the account just authorized through. Setup
    /// and reconnect keep the existing provider's mailbox identity namespace.
    pub fn adopt_mail_account(&self, email: &str, provider: MailProviderKind) -> DbResult<Account> {
        self.with_transaction(|transaction| {
            adopt_mail_account_on(transaction, email, provider, None)
        })?;
        self.get_account(email)?
            .ok_or(DatabaseError::NotFound("Account"))
    }

    /// Like [`Self::adopt_mail_account`], additionally recording an explicit
    /// device-local Google OAuth client binding.
    pub fn adopt_mail_account_with_client(
        &self,
        email: &str,
        provider: MailProviderKind,
        oauth_client_id: Option<&str>,
    ) -> DbResult<Account> {
        let binding = oauth_client_id.map(|id| Some(id));
        self.with_transaction(|transaction| {
            adopt_mail_account_on(transaction, email, provider, binding)
        })?;
        self.get_account(email)?
            .ok_or(DatabaseError::NotFound("Account"))
    }

    /// Re-adopt a mail account and explicitly set or clear its OAuth client
    /// binding (`None` clears `accounts.oauth_client_id` to SQL `NULL`).
    pub fn replace_mail_account_client(
        &self,
        email: &str,
        provider: MailProviderKind,
        oauth_client_id: Option<&str>,
    ) -> DbResult<Account> {
        self.with_transaction(|transaction| {
            adopt_mail_account_on(transaction, email, provider, Some(oauth_client_id))
        })?;
        self.get_account(email)?
            .ok_or(DatabaseError::NotFound("Account"))
    }

    pub fn account_oauth_client_id(&self, email: &str) -> DbResult<Option<String>> {
        self.with_read_connection(|connection| {
            Ok(connection
                .query_row(
                    "SELECT oauth_client_id FROM accounts WHERE email = ?1",
                    [email],
                    |row| row.get::<_, Option<String>>(0),
                )
                .optional()?
                .flatten())
        })
    }

    pub fn set_account_oauth_client(
        &self,
        email: &str,
        oauth_client_id: Option<&str>,
    ) -> DbResult<()> {
        let changed = self.with_connection(|connection| {
            Ok(connection.execute(
                "UPDATE accounts SET oauth_client_id = ?1 WHERE email = ?2",
                params![oauth_client_id, email],
            )?)
        })?;
        if changed == 0 {
            return Err(DatabaseError::NotFound("Account"));
        }
        Ok(())
    }

    /// Persist a tested new IMAP connection and its server settings together,
    /// leaving any existing OAuth client binding unchanged.
    pub fn adopt_tested_imap_account(
        &self,
        email: &str,
        settings: &crate::provider::imap::ImapAccountSettings,
    ) -> DbResult<Account> {
        self.adopt_tested_imap_account_inner(email, settings, None)
    }

    /// Persist a tested new IMAP connection, its server settings, and its
    /// explicit OAuth client binding atomically in one transaction.
    pub fn adopt_tested_imap_account_with_client(
        &self,
        email: &str,
        settings: &crate::provider::imap::ImapAccountSettings,
        oauth_client_id: Option<&str>,
    ) -> DbResult<Account> {
        self.adopt_tested_imap_account_inner(email, settings, Some(oauth_client_id))
    }

    fn adopt_tested_imap_account_inner(
        &self,
        email: &str,
        settings: &crate::provider::imap::ImapAccountSettings,
        oauth_client_id: Option<Option<&str>>,
    ) -> DbResult<Account> {
        self.with_transaction(|transaction| {
            adopt_mail_account_on(transaction, email, MailProviderKind::Imap, oauth_client_id)?;
            super::imap::label_edits::retire_changed_connection_bindings(
                transaction,
                email,
                settings,
            )?;
            super::imap::write_settings_row(transaction, email, settings)
        })?;
        self.get_account(email)?
            .ok_or(DatabaseError::NotFound("Account"))
    }

    /// Adopts a Gmail account — the shorthand most tests want.
    #[cfg(any(test, feature = "test-support"))]
    pub fn adopt_account(&self, email: &str) -> DbResult<Account> {
        self.adopt_mail_account(email, MailProviderKind::Gmail)
    }

    /// Reads one account's non-secret IMAP settings, or `None` for a Gmail
    /// account (or an IMAP account not yet set up on this device). The
    /// password is never here — it lives only in the keychain.
    pub fn imap_account_settings(
        &self,
        email: &str,
    ) -> DbResult<Option<crate::provider::imap::ImapAccountSettings>> {
        self.with_read_connection(|connection| super::imap::read_settings_row(connection, email))
    }

    /// The account's ordered, validated, login-anchored sending identities,
    /// WITH display names — the same list the From picker and the account
    /// Sending panel read (`docs/imap-design.md`, "Identities"). Built by the
    /// one shared [`crate::provider::imap::account_identities`] builder from
    /// the account's local identity list: Gmail uses its verified server cache;
    /// IMAP uses its stored settings (login first, deduped, hostile entries
    /// dropped). Until discovery, Gmail falls back to `[account]`. Offline
    /// safe — no provider call.
    ///
    /// Distinct from [`crate::db::sending_addresses_for_account`], which
    /// returns a NORMALIZED set for "is this From mine" membership tests; this
    /// returns the ORDERED display list the UI renders.
    pub fn account_sending_identities(
        &self,
        account_id: &str,
    ) -> DbResult<Vec<crate::provider::SendingIdentity>> {
        use rusqlite::OptionalExtension;
        self.with_read_snapshot(|connection| {
            if let Some(identities) =
                super::gmail_identities::cached_gmail_identities(connection, account_id)?
            {
                return Ok(identities);
            }
            let stored: Vec<crate::provider::imap::Identity> = connection
                .query_row(
                    "SELECT identities_json FROM imap_account_settings WHERE account_id = ?1",
                    [account_id],
                    |row| row.get::<_, String>(0),
                )
                .optional()?
                .and_then(|json| serde_json::from_str(&json).ok())
                .unwrap_or_default();
            Ok(crate::provider::imap::account_identities(
                account_id, &stored,
            ))
        })
    }

    /// Inserts or replaces one account's non-secret IMAP settings. Called by
    /// the "test and save" setup command after a successful connection test.
    pub fn save_imap_account_settings(
        &self,
        email: &str,
        settings: &crate::provider::imap::ImapAccountSettings,
    ) -> DbResult<()> {
        self.with_connection(|connection| {
            super::imap::write_settings_row(connection, email, settings)
        })
    }

    /// Commit a tested connection change. UIDs belong to one server/login;
    /// matching UIDVALIDITY on a different endpoint cannot validate old UIDs.
    /// The caller retires sync and holds the correspondence gate first.
    pub fn save_imap_connection_settings(
        &self,
        email: &str,
        settings: &crate::provider::imap::ImapAccountSettings,
    ) -> DbResult<()> {
        self.with_imap_body_invalidation(email, |tx| {
            let previous = super::imap::read_settings_row(tx, email)?
                .ok_or(DatabaseError::NotFound("IMAP settings"))?;
            let mailbox_changed = previous.imap_host != settings.imap_host
                || previous.imap_port != settings.imap_port
                || previous.imap_username != settings.imap_username;
            if mailbox_changed {
                // Keep ThreeStrands-owned workflow records and drafts, but
                // rebuild mail and cursors against the new mailbox namespace.
                tx.execute("DELETE FROM message_metadata WHERE id IN
                    (SELECT m.id FROM messages m JOIN threads t ON t.id=m.thread_id WHERE t.account_id=?1)", [email])?;
                tx.execute("DELETE FROM thread_search WHERE thread_id IN
                    (SELECT id FROM threads WHERE account_id=?1)", [email])?;
                for table in ["threads", "sync_state", "sync_recovery_threads", "sync_recovery", "quarantined_messages"] {
                    tx.execute(&format!("DELETE FROM {table} WHERE account_id=?1"), [email])?;
                }
                // Never replay an old server's pending changes on a new one.
                tx.execute("UPDATE mutations SET state='failed',
                    last_error='Mail server changed. Apply this change again after syncing.'
                    WHERE account_id=?1 AND state IN ('pending','running')", [email])?;
                purge_imap_cache(tx, email)?;
                tx.execute("INSERT INTO sync_state(account_id) VALUES (?1)", [email])?;
                tx.execute("UPDATE accounts SET last_synced_at=NULL WHERE email=?1", [email])?;
            } else if previous.smtp_host != settings.smtp_host
                || previous.smtp_port != settings.smtp_port
                || previous.smtp_username != settings.smtp_username
            {
                tx.execute("DELETE FROM imap_sent_copy_detection WHERE account_id=?1", [email])?;
            }
            super::imap::label_edits::retire_changed_connection_bindings(tx, email, settings)?;
            super::imap::write_settings_row(tx, email, settings)?;
            Ok(mailbox_changed)
        })
    }

    pub fn get_account(&self, email: &str) -> DbResult<Option<Account>> {
        self.with_read_snapshot(|connection| {
            let account = connection
                .query_row(
                    "SELECT a.email, a.display_name, a.color, a.status, a.provider, a.sort_order, a.connected_at, a.last_synced_at, a.nickname, a.on_this_device, a.oauth_client_id, CASE WHEN a.provider = 'imap' THEN COALESCE(mc.display_name, c.display_name) ELSE COALESCE(c.display_name, mc.display_name) END
                     FROM accounts a
                     LEFT JOIN google_oauth_clients c ON c.client_id = a.oauth_client_id
                     LEFT JOIN microsoft_oauth_clients mc ON mc.client_id = a.oauth_client_id
                     WHERE a.email = ?1",
                    [email],
                    account_from_row,
                )
                .optional()?;
            Ok(match account {
                Some(mut account) => {
                    enrich_label_model(connection, &mut account)?;
                    Some(account)
                }
                None => None,
            })
        })
    }

    /// The catalog's spelling of `email`, matched without regard to ASCII
    /// case. Synchronized mail-account ids are lowercased, while an IMAP
    /// address keeps the case it was typed with, so a synced deletion must
    /// resolve the stored spelling before it can remove the account's rows.
    pub fn catalogued_account_email(&self, email: &str) -> DbResult<Option<String>> {
        self.with_read_connection(|connection| {
            Ok(connection
                .query_row(
                    "SELECT email FROM accounts WHERE lower(email) = lower(?1)
                     ORDER BY email = ?1 DESC LIMIT 1",
                    [email],
                    |row| row.get(0),
                )
                .optional()?)
        })
    }

    /// Atomically records that an account's OAuth grant is unusable and
    /// releases any in-flight mutations back to the durable queue. Claiming
    /// is status-gated, so those mutations remain paused until reconnecting
    /// changes the account back to `connected`.
    pub fn mark_account_needs_reauth(&self, email: &str, error: &str) -> DbResult<()> {
        self.with_transaction(|transaction| {
            transaction.execute(
                "UPDATE accounts SET status = 'needs_reauth' WHERE email = ?1",
                [email],
            )?;
            transaction.execute(
                "UPDATE mutations
                 SET state = 'pending', last_error = ?2, next_attempt_at = NULL
                 WHERE account_id = ?1 AND state = 'running'",
                params![email, error],
            )?;
            transaction.execute(
                "UPDATE sync_state SET last_error = ?2 WHERE account_id = ?1",
                params![email, error],
            )?;
            Ok(())
        })
    }

    pub fn account_needs_reauth(&self, email: &str) -> DbResult<bool> {
        self.with_read_connection(|connection| {
            let status: Option<bool> = connection
                .query_row(
                    "SELECT status = 'needs_reauth' FROM accounts WHERE email = ?1",
                    [email],
                    |row| row.get(0),
                )
                .optional()?;
            Ok(status.unwrap_or(false))
        })
    }

    /// Wipes every trace of an account: credentials are revoked by the
    /// caller only after this commits, so a failure here leaves the account
    /// fully intact rather than stripped of credentials but still listed.
    pub fn remove_account(&self, email: &str) -> DbResult<()> {
        self.with_imap_body_invalidation(email, |transaction| {
            // thread_search is an FTS5 virtual table with no FK to threads, so
            // it needs an explicit delete; messages cascade from threads.
            transaction.execute(
                "DELETE FROM thread_search WHERE thread_id IN
                    (SELECT id FROM threads WHERE account_id = ?1)",
                [email],
            )?;
            purge_mail_traces(transaction, email)?;
            purge_outgoing_mail(transaction, email)?;
            transaction.execute(
                "DELETE FROM scheduled_send_summaries WHERE json_valid(report)
                 AND lower(json_extract(report, '$.account'))=lower(?1)",
                [email],
            )?;
            transaction.execute(
                "DELETE FROM signature_defaults WHERE json_valid(payload)
                 AND lower(json_extract(payload, '$.account')) = lower(?1)",
                [email],
            )?;
            transaction.execute("DELETE FROM threads WHERE account_id = ?1", [email])?;
            transaction.execute("DELETE FROM mutations WHERE account_id = ?1", [email])?;
            transaction.execute(
                "DELETE FROM gmail_sending_identities WHERE account_id = ?1",
                [email],
            )?;
            transaction.execute(
                "DELETE FROM conversation_snoozes WHERE account_id = ?1",
                [email],
            )?;
            transaction.execute("DELETE FROM snooze_aliases WHERE account_id = ?1", [email])?;
            transaction.execute(
                "DELETE FROM offered_time_holds WHERE account_id = ?1",
                [email],
            )?;
            // Tasks and goals at this address belong to the account, but a
            // calendar account at the same address can own them too: those a
            // calendar account still owns stay, matched without regard to
            // case, and tasks that supported a deleted goal are unlinked the
            // way deleting the goal itself would unlink them.
            transaction.execute(
                "UPDATE tasks SET goal_id = NULL
                 WHERE goal_id IN (
                     SELECT id FROM goals
                     WHERE lower(account_id) = lower(?1)
                       AND NOT EXISTS (SELECT 1 FROM calendar_accounts WHERE lower(email) = lower(?1))
                 )",
                [email],
            )?;
            let removed_task_ids: Vec<String> = {
                let mut statement = transaction.prepare(
                    "SELECT id FROM tasks WHERE lower(account_id) = lower(?1)
                       AND NOT EXISTS (SELECT 1 FROM calendar_accounts WHERE lower(email) = lower(?1))",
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
                "DELETE FROM tasks WHERE lower(account_id) = lower(?1)
                   AND NOT EXISTS (SELECT 1 FROM calendar_accounts WHERE lower(email) = lower(?1))",
                [email],
            )?;
            transaction.execute(
                "DELETE FROM goals WHERE lower(account_id) = lower(?1)
                   AND NOT EXISTS (SELECT 1 FROM calendar_accounts WHERE lower(email) = lower(?1))",
                [email],
            )?;
            transaction.execute("DELETE FROM sync_state WHERE account_id = ?1", [email])?;
            transaction.execute("DELETE FROM pinned_contacts WHERE account_id = ?1", [email])?;
            transaction.execute(
                "DELETE FROM sync_recovery_threads WHERE account_id = ?1",
                [email],
            )?;
            transaction.execute("DELETE FROM sync_recovery WHERE account_id = ?1", [email])?;
            transaction.execute(
                "DELETE FROM quarantined_messages WHERE account_id = ?1",
                [email],
            )?;
            transaction.execute("DELETE FROM triage_events WHERE account_id = ?1", [email])?;
            // The assistant's audit rows for this account go with it: they
            // name the account and its threads, so keeping them would keep
            // the removed account's traces.
            transaction.execute("DELETE FROM mcp_activity WHERE account_id = ?1", [email])?;
            transaction.execute(
                "DELETE FROM mcp_proposals WHERE lower(account_id) = lower(?1)",
                [email],
            )?;
            transaction.execute("DELETE FROM split_inboxes WHERE account_id = ?1", [email])?;
            transaction.execute(
                "DELETE FROM signing_preferences WHERE lower(account_id) = lower(?1)",
                [email],
            )?;
            transaction.execute(
                "DELETE FROM sender_rules WHERE lower(account_id) = lower(?1)",
                [email],
            )?;
            transaction.execute(
                "DELETE FROM sender_rule_actions WHERE lower(account_id) = lower(?1)",
                [email],
            )?;
            transaction.execute(
                "DELETE FROM sender_delivery_patterns WHERE lower(account_id) = lower(?1)",
                [email],
            )?;
            transaction.execute(
                "DELETE FROM inbox_agent_run_usage
                 WHERE run_id IN (SELECT id FROM inbox_agent_runs WHERE account_id = ?1)",
                [email],
            )?;
            transaction.execute(
                "DELETE FROM inbox_agent_runs WHERE account_id = ?1",
                [email],
            )?;
            transaction.execute(
                "UPDATE inbox_agent_configs SET account_id = NULL WHERE account_id = ?1",
                [email],
            )?;
            purge_imap_cache(transaction, email)?;
            transaction.execute(
                "DELETE FROM imap_account_settings WHERE account_id = ?1",
                [email],
            )?;
            transaction.execute("DELETE FROM accounts WHERE email = ?1", [email])?;
            Ok(true)
        })
    }

    /// Removes provider-owned/cache state on this installation while keeping
    /// Three Strands-owned workflow records and the synchronized catalog row.
    pub fn disconnect_account_locally(&self, email: &str) -> DbResult<()> {
        self.with_imap_body_invalidation(email, |transaction| {
            transaction.execute(
                "DELETE FROM inbox_agent_proposals WHERE account_id=?1",
                [email],
            )?;
            transaction.execute(
                "DELETE FROM mcp_proposals WHERE lower(account_id) = lower(?1)",
                [email],
            )?;
            transaction.execute(
                "DELETE FROM inbox_agent_run_usage
                 WHERE run_id IN (SELECT id FROM inbox_agent_runs WHERE account_id = ?1)",
                [email],
            )?;
            transaction.execute("DELETE FROM inbox_agent_runs WHERE account_id=?1", [email])?;
            transaction.execute(
                "UPDATE inbox_agent_configs SET account_id = NULL WHERE account_id = ?1",
                [email],
            )?;
            transaction.execute(
                "DELETE FROM thread_search WHERE thread_id IN (SELECT id FROM threads WHERE account_id=?1)",
                [email],
            )?;
            purge_mail_traces(transaction, email)?;
            for table in ["threads", "mutations", "sync_state", "pinned_contacts", "sync_recovery_threads", "sync_recovery", "quarantined_messages", "triage_events"] {
                transaction.execute(&format!("DELETE FROM {table} WHERE account_id=?1"), [email])?;
            }
            // Keep non-secret connection settings for reconnecting, but no mail.
            purge_imap_cache(transaction, email)?;
            // A local disconnect is "don't use this account here": the
            // synchronized catalog row stays, listed as available to set up.
            transaction.execute(
                "UPDATE accounts SET status='needs_reauth',last_synced_at=NULL,on_this_device=0 WHERE email=?1",
                [email],
            )?;
            transaction.execute("INSERT OR IGNORE INTO sync_state(account_id) VALUES(?1)", [email])?;
            Ok(true)
        })
    }

    pub fn set_account_color(&self, email: &str, color: &str) -> DbResult<()> {
        let changed = self.with_connection(|connection| {
            Ok(connection.execute(
                "UPDATE accounts SET color = ?1 WHERE email = ?2",
                params![color, email],
            )?)
        })?;
        if changed == 0 {
            return Err(DatabaseError::NotFound("Account"));
        }
        Ok(())
    }

    pub fn set_account_display_name(
        &self,
        email: &str,
        display_name: Option<&str>,
    ) -> DbResult<()> {
        let normalized = display_name.map(str::trim);
        if normalized
            .is_some_and(|name| name.chars().count() > 200 || name.chars().any(char::is_control))
        {
            return Err(DatabaseError::invalid(
                "Sender name must be 200 characters or fewer and cannot contain control characters",
            ));
        }
        let changed = self.with_connection(|connection| {
            Ok(connection.execute(
                "UPDATE accounts SET display_name = ?1 WHERE email = ?2",
                params![normalized, email],
            )?)
        })?;
        if changed == 0 {
            return Err(DatabaseError::NotFound("Account"));
        }
        Ok(())
    }

    pub fn reorder_accounts(&self, ordered_emails: &[String]) -> DbResult<()> {
        self.with_transaction(|transaction| {
            for (index, email) in ordered_emails.iter().enumerate() {
                transaction.execute(
                    "UPDATE accounts SET sort_order = ?1 WHERE email = ?2",
                    params![index as i64, email],
                )?;
            }
            Ok(())
        })
    }

    pub fn set_account_nickname(&self, email: &str, nickname: Option<&str>) -> DbResult<()> {
        let normalized = nickname.map(str::trim).filter(|name| !name.is_empty());
        if normalized
            .is_some_and(|name| name.chars().count() > 200 || name.chars().any(char::is_control))
        {
            return Err(DatabaseError::invalid(
                "Account nickname must be 200 characters or fewer and cannot contain control characters",
            ));
        }
        let changed = self.with_connection(|connection| {
            Ok(connection.execute(
                "UPDATE accounts SET nickname = ?1 WHERE email = ?2",
                params![normalized, email],
            )?)
        })?;
        if changed == 0 {
            return Err(DatabaseError::NotFound("Account"));
        }
        Ok(())
    }
}

fn adopt_mail_account_on(
    transaction: &rusqlite::Transaction<'_>,
    email: &str,
    provider: MailProviderKind,
    oauth_client_id: Option<Option<&str>>,
) -> DbResult<()> {
    let existing_provider: Option<String> = transaction
        .query_row(
            "SELECT provider FROM accounts WHERE email = ?1",
            [email],
            |row| row.get(0),
        )
        .optional()?;
    if let Some(existing_provider) = existing_provider {
        if existing_provider != provider.as_str() {
            return Err(DatabaseError::invalid(
                "This address is already set up with a different mail connection.",
            ));
        }
        match oauth_client_id {
            Some(client_id) => {
                transaction.execute(
                    "UPDATE accounts SET status = 'connected', on_this_device = 1, oauth_client_id = ?2 WHERE email = ?1",
                    params![email, client_id],
                )?;
            }
            None => {
                transaction.execute(
                    "UPDATE accounts SET status = 'connected', on_this_device = 1 WHERE email = ?1",
                    [email],
                )?;
            }
        }
    } else {
        let sort_order: i64 = transaction.query_row(
            "SELECT COALESCE(MAX(sort_order), -1) + 1 FROM accounts",
            [],
            |row| row.get(0),
        )?;
        let color = ACCOUNT_COLORS[(sort_order as usize) % ACCOUNT_COLORS.len()];
        transaction.execute(
            "INSERT INTO accounts(email, color, status, provider, sort_order, connected_at, oauth_client_id)
             VALUES (?1, ?2, 'connected', ?3, ?4, ?5, ?6)",
            params![
                email,
                color,
                provider.as_str(),
                sort_order,
                Utc::now().to_rfc3339(),
                oauth_client_id.flatten(),
            ],
        )?;
    }
    for table in ["mutations", "threads", "triage_events"] {
        transaction.execute(
            &format!("UPDATE {table} SET account_id = ?1 WHERE account_id = 'default'"),
            [email],
        )?;
    }
    // Older builds recreated the legacy placeholder row on every
    // launch. If this account already has real sync state, discard
    // only that placeholder; otherwise rekey it so first-connect
    // cursors and errors retain their original behavior.
    transaction.execute(
        "DELETE FROM sync_state
         WHERE account_id = 'default'
           AND account_id <> ?1
           AND EXISTS (
               SELECT 1 FROM sync_state AS existing
               WHERE existing.account_id = ?1
           )",
        [email],
    )?;
    transaction.execute(
        "UPDATE sync_state SET account_id = ?1 WHERE account_id = 'default'",
        [email],
    )?;
    transaction.execute(
        "INSERT OR IGNORE INTO sync_state(account_id) VALUES (?1)",
        [email],
    )?;
    Ok(())
}

// These provider caches have no foreign keys to the account catalog.
/// Mail-derived rows keyed by a message or thread id rather than the
/// account, with no foreign key for the thread delete to cascade through.
/// Runs before the account's threads are deleted, while they still say
/// which ids belong to it.
fn purge_mail_traces(transaction: &rusqlite::Transaction<'_>, account: &str) -> DbResult<()> {
    transaction.execute(
        "DELETE FROM message_metadata WHERE id IN
            (SELECT m.id FROM messages m JOIN threads t ON t.id = m.thread_id
              WHERE t.account_id = ?1)",
        [account],
    )?;
    transaction.execute(
        "DELETE FROM unsubscribe_requests WHERE thread_id IN
            (SELECT id FROM threads WHERE account_id = ?1)",
        [account],
    )?;
    // The verdict cascades from its message too, but purge it with the
    // other per-message traces so removal never depends on cascade order.
    transaction.execute(
        "DELETE FROM message_verification WHERE message_id IN
            (SELECT m.id FROM messages m JOIN threads t ON t.id = m.thread_id
              WHERE t.account_id = ?1)",
        [account],
    )?;
    transaction.execute(
        "DELETE FROM message_smime_verification WHERE message_id IN
            (SELECT m.id FROM messages m JOIN threads t ON t.id = m.thread_id
              WHERE t.account_id = ?1)",
        [account],
    )?;
    // Harvested trusted-signer certificates are keyed by account, not
    // by message (they outlive their source message), so purge by
    // account here: they must not outlive the account either.
    transaction.execute(
        "DELETE FROM smime_certificates WHERE account_id = ?1",
        [account],
    )?;
    // The AI activity log has no account column; it keeps the token counts
    // but forgets which of this account's conversations a request was about.
    transaction.execute(
        "UPDATE ai_activity SET subject = NULL WHERE subject IN
            (SELECT subject FROM threads WHERE account_id = ?1)",
        [account],
    )?;
    Ok(())
}

/// Mail the user was writing or sending from the account: drafts, the
/// outbox (which holds each message's full encoded copy). Attachment files are removed by the
/// caller's attachment cleanup once these rows no longer retain them.
fn purge_outgoing_mail(transaction: &rusqlite::Transaction<'_>, account: &str) -> DbResult<()> {
    for (table, column) in [
        ("outbox_messages", "account"),
        ("draft_server_links", "account"),
        ("draft_server_deletions", "account"),
        ("draft_handoffs", "account"),
    ] {
        transaction.execute(
            &format!("DELETE FROM {table} WHERE lower({column}) = lower(?1)"),
            [account],
        )?;
    }
    for (table, column, path) in [
        ("drafts", "payload", "$.account"),
        ("discarded_drafts", "payload", "$.account"),
    ] {
        transaction.execute(
            &format!(
                "DELETE FROM {table} WHERE json_valid({column})
                   AND lower(json_extract({column}, '{path}')) = lower(?1)"
            ),
            [account],
        )?;
    }
    Ok(())
}

fn purge_imap_cache(transaction: &rusqlite::Transaction<'_>, account: &str) -> DbResult<()> {
    for table in [
        "imap_locations",
        "imap_message_identities",
        "imap_label_snapshots",
        "imap_server_capabilities",
        "imap_mailboxes",
        "imap_threads",
        "imap_thread_aliases",
        "imap_gmail_threads",
        "imap_gmail_message_threads",
        "imap_change_journal",
        "imap_sync_state",
        "imap_message_tokens",
        "imap_mailbox_sync_state",
        "imap_hot_threads",
        "imap_copy_intents",
        "imap_sent_copy_detection",
        // The LOCAL search-pin table (run 3): provider-internal rebuildable
        // state keyed by account. Drop it with the other IMAP caches so a
        // removed/disconnected account leaves no pins behind.
        "imap_search_pins",
        // The local label-catalog cache (run 2b-1) is provider-neutral
        // rebuildable cache state keyed by account; drop it alongside the
        // IMAP caches so a removed/disconnected account leaves none behind.
        "account_labels",
    ] {
        transaction.execute(
            &format!("DELETE FROM {table} WHERE account_id = ?1"),
            [account],
        )?;
    }
    Ok(())
}

/// Assigned to newly connected accounts in rotation, so each has a distinct
/// color for switcher/thread-row indicators without asking the user to pick
/// one up front.
const ACCOUNT_COLORS: [&str; 8] = [
    "#4285F4", "#34A853", "#EA4335", "#FBBC05", "#9C27B0", "#00ACC1", "#FF7043", "#5C6BC0",
];

fn account_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Account> {
    Ok(Account {
        email: row.get(0)?,
        display_name: row.get(1)?,
        nickname: row.get(8)?,
        color: row.get(2)?,
        status: row.get(3)?,
        provider: row.get(4)?,
        // Defaults to the Gmail many-to-many model; `enrich_label_model`
        // overrides it for an IMAP account from its saved label_storage.
        label_model: crate::provider::LabelModel::default(),
        sort_order: row.get(5)?,
        connected_at: row.get(6)?,
        last_synced_at: row.get(7)?,
        on_this_device: row.get(9)?,
        oauth_client_id: row.get(10)?,
        oauth_client_name: row.get(11)?,
        oauth_client_missing: false,
        // Filled in by `enrich_label_model` alongside the label model.
        imap_auth_method: None,
    })
}

/// Fills in an account's label model from its provider and, for IMAP, its
/// saved `label_storage`. Read on the same connection the account was loaded
/// on. A Gmail account, or an IMAP account not yet set up on this device,
/// keeps the default Gmail model.
fn enrich_label_model(connection: &rusqlite::Connection, account: &mut Account) -> DbResult<()> {
    if MailProviderKind::parse(&account.provider) != Some(MailProviderKind::Imap) {
        return Ok(());
    }
    if let Some(settings) = super::imap::read_settings_row(connection, &account.email)? {
        account.imap_auth_method = Some(settings.auth_method);
        account.label_model = super::imap::native_label_model_on(connection, &account.email)?
            .unwrap_or_else(|| crate::provider::imap::label_model_for(settings.label_storage));
    }
    Ok(())
}

impl Database {
    /// Stores a mail account another device added or changed. A new one is
    /// offered here as available, not set up on this device.
    pub fn upsert_synced_account(&self, value: &Value) -> DbResult<()> {
        let item: Account = serde_json::from_value(json!({
            "email": value["email"],
            "displayName": value.get("displayName").cloned().unwrap_or(Value::Null),
            "nickname": value.get("nickname").cloned().unwrap_or(Value::Null),
            "color": value["color"],
            "status": "needs_reauth",
            "provider": value["provider"],
            "sortOrder": value["sortOrder"],
            "connectedAt": Utc::now().to_rfc3339(),
            "lastSyncedAt": null,
        }))
        .map_err(serialization_error)?;
        self.with_connection(|connection| {
            connection.execute(
                // A new account from another device is offered here, not
                // reported as broken: it stays "available" until the user
                // sets it up on this device. Replicated metadata cannot replace
                // a locally configured provider or reinterpret its cached IDs.
                "INSERT INTO accounts(email,display_name,color,status,provider,sort_order,connected_at,nickname,on_this_device)
                 VALUES(?1,?2,?3,'needs_reauth',?4,?5,?6,?7,0)
                 ON CONFLICT(email) DO UPDATE SET
                    display_name=excluded.display_name,nickname=excluded.nickname,
                    color=excluded.color,sort_order=excluded.sort_order,
                    provider=CASE WHEN accounts.on_this_device=1 THEN accounts.provider
                                  ELSE excluded.provider END",
                params![item.email, item.display_name, item.color, item.provider, item.sort_order, item.connected_at, item.nickname],
            )?;
            Ok(())
        })
    }
}

/// Settings import: moves existing accounts after the `count` imported ones.
pub(super) fn shift_account_order(connection: &rusqlite::Connection, count: i64) -> DbResult<()> {
    connection.execute("UPDATE accounts SET sort_order = sort_order + ?1", [count])?;
    Ok(())
}

/// Settings import: adds an account from the file as `needs_reauth`, or
/// updates one already here, which keeps its connection status. Choosing an
/// account sets it up on this device; leaving it out never disconnects one
/// already set up.
pub(super) fn upsert_imported_account(
    connection: &rusqlite::Connection,
    account: &crate::transfer::TransferAccount,
    connected_at: &str,
    on_this_device: bool,
) -> DbResult<()> {
    connection.execute(
        "INSERT INTO accounts(
             email, display_name, color, status, provider, sort_order, connected_at, last_synced_at, nickname, on_this_device
         ) VALUES (?1, ?2, ?3, 'needs_reauth', ?4, ?5, ?6, NULL, ?7, ?8)
         ON CONFLICT(email) DO UPDATE SET
             display_name = excluded.display_name,
             nickname = excluded.nickname,
             color = excluded.color,
             sort_order = excluded.sort_order,
             -- Choosing an account adds it here; leaving it
             -- out never disconnects one already set up.
             on_this_device = MAX(on_this_device, excluded.on_this_device)",
        params![
            account.email,
            account.display_name,
            account.color,
            account.provider,
            account.sort_order,
            connected_at,
            account.nickname,
            on_this_device,
        ],
    )?;
    Ok(())
}

#[cfg(test)]
#[path = "tests/accounts.rs"]
mod tests;
