//! Device-local persistence for Tier-2 organization channels:
//! - `org_subscriptions`: employee subscriptions to admin-signed org channels
//! - `managed_org_channels`: admin-owned org channels for signing/publishing
//!
//! Secret material (`read_key`, admin Ed25519 `signing_key`, and read-only
//! source credentials) lives strictly in the OS keychain under
//! `app.threestrands.org-channel`, never in SQLite.

use chrono::Utc;
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};

use super::google_oauth_clients::{google_oauth_client_usage_on, upsert_google_oauth_client_in_tx};
use super::organizations::ensure_organization;
use super::{serialization_error, Database, DatabaseError, DbResult};

#[derive(Debug, Clone, Copy)]
pub struct OrgOAuthClientUpsert<'a> {
    pub client_id: &'a str,
    pub display_name: &'a str,
    pub project_id: Option<&'a str>,
}

#[derive(Debug, Clone, Copy)]
pub enum OrgSubscriptionImportOutcome<'a> {
    Applied {
        manifest_org_name: &'a str,
        used_verify_key_hex: &'a str,
        used_mldsa_verify_key_hash_hex: Option<&'a str>,
        pending_verify_key_hex: Option<&'a str>,
        pending_mldsa_verify_key_hash_hex: Option<&'a str>,
        revision: u64,
        logo_png: Option<&'a [u8]>,
        manifest_clients: &'a [OrgOAuthClientUpsert<'a>],
    },
    UpToDate {
        inline_org_name: &'a str,
        inline_client: Option<OrgOAuthClientUpsert<'a>>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OrgSubscriptionCommitResult {
    pub primary_client_id: Option<String>,
    pub retired_client_ids: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrgSourceMeta {
    pub kind: String,
    pub config_json: String,
    #[serde(default)]
    pub has_secrets: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OrgSubscriptionRecord {
    pub org_id: String,
    pub org_name: String,
    pub verify_key_hex: String,
    pub mldsa_verify_key_hash_hex: Option<String>,
    pub pending_verify_key_hex: Option<String>,
    pub pending_mldsa_verify_key_hash_hex: Option<String>,
    pub has_read_key: bool,
    pub sources: Vec<OrgSourceMeta>,
    pub poll_interval_secs: u32,
    pub last_revision: u64,
    pub last_polled_at: Option<String>,
    pub last_applied_at: Option<String>,
    pub last_error: Option<String>,
    pub created_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ManagedOrgChannelRecord {
    pub org_id: String,
    pub org_name: String,
    pub verify_key_hex: String,
    pub mldsa_verify_key_hash_hex: Option<String>,
    pub has_read_key: bool,
    pub sources: Vec<OrgSourceMeta>,
    pub poll_interval_secs: u32,
    pub published_revision: u64,
    pub last_published_at: Option<String>,
    pub client_ids: Vec<String>,
    pub created_at: String,
}

fn subscription_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<OrgSubscriptionRecord> {
    let sources_json: String = row.get(7)?;
    let sources = serde_json::from_str(&sources_json).map_err(|err| {
        rusqlite::Error::FromSqlConversionFailure(7, rusqlite::types::Type::Text, Box::new(err))
    })?;
    let poll_raw: i64 = row.get(8)?;
    let rev_raw: i64 = row.get(9)?;
    Ok(OrgSubscriptionRecord {
        org_id: row.get(0)?,
        org_name: row.get(1)?,
        verify_key_hex: row.get(2)?,
        mldsa_verify_key_hash_hex: row.get(3)?,
        pending_verify_key_hex: row.get(4)?,
        pending_mldsa_verify_key_hash_hex: row.get(5)?,
        has_read_key: row.get::<_, i64>(6)? != 0,
        sources,
        poll_interval_secs: poll_raw.max(0) as u32,
        last_revision: rev_raw.max(0) as u64,
        last_polled_at: row.get(10)?,
        last_applied_at: row.get(11)?,
        last_error: row.get(12)?,
        created_at: row.get(13)?,
    })
}

fn managed_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<ManagedOrgChannelRecord> {
    let sources_json: String = row.get(5)?;
    let sources = serde_json::from_str(&sources_json).map_err(|err| {
        rusqlite::Error::FromSqlConversionFailure(5, rusqlite::types::Type::Text, Box::new(err))
    })?;
    let client_ids_json: String = row.get(9)?;
    let client_ids = serde_json::from_str(&client_ids_json).map_err(|err| {
        rusqlite::Error::FromSqlConversionFailure(9, rusqlite::types::Type::Text, Box::new(err))
    })?;
    let poll_raw: i64 = row.get(6)?;
    let rev_raw: i64 = row.get(7)?;
    Ok(ManagedOrgChannelRecord {
        org_id: row.get(0)?,
        org_name: row.get(1)?,
        verify_key_hex: row.get(2)?,
        mldsa_verify_key_hash_hex: row.get(3)?,
        has_read_key: row.get::<_, i64>(4)? != 0,
        sources,
        poll_interval_secs: poll_raw.max(0) as u32,
        published_revision: rev_raw.max(0) as u64,
        last_published_at: row.get(8)?,
        client_ids,
        created_at: row.get(10)?,
    })
}

const SUB_COLUMNS: &str = "org_id, org_name, verify_key_hex, mldsa_verify_key_hash_hex, pending_verify_key_hex, pending_mldsa_verify_key_hash_hex, has_read_key, sources_json, poll_interval_secs, last_revision, last_polled_at, last_applied_at, last_error, created_at";
const MANAGED_COLUMNS: &str = "org_id, org_name, verify_key_hex, mldsa_verify_key_hash_hex, has_read_key, sources_json, poll_interval_secs, published_revision, last_published_at, client_ids_json, created_at";

impl Database {
    pub fn list_org_subscriptions(&self) -> DbResult<Vec<OrgSubscriptionRecord>> {
        self.with_connection(|connection| {
            let mut stmt = connection.prepare(&format!(
                "SELECT {SUB_COLUMNS} FROM org_subscriptions ORDER BY created_at ASC, org_name ASC, org_id ASC"
            ))?;
            let rows = stmt.query_map([], subscription_from_row)?;
            Ok(rows.collect::<Result<Vec<_>, _>>()?)
        })
    }

    pub fn get_org_subscription(&self, org_id: &str) -> DbResult<Option<OrgSubscriptionRecord>> {
        self.with_connection(|connection| {
            Ok(connection
                .query_row(
                    &format!("SELECT {SUB_COLUMNS} FROM org_subscriptions WHERE org_id = ?1"),
                    [org_id],
                    subscription_from_row,
                )
                .optional()?)
        })
    }

    #[allow(clippy::too_many_arguments)]
    pub fn upsert_org_subscription(
        &self,
        org_id: &str,
        org_name: &str,
        verify_key_hex: &str,
        mldsa_verify_key_hash_hex: Option<&str>,
        has_read_key: bool,
        sources: &[OrgSourceMeta],
        poll_interval_secs: u32,
    ) -> DbResult<OrgSubscriptionRecord> {
        let sources_json = serde_json::to_string(sources).map_err(serialization_error)?;
        let now = Utc::now().to_rfc3339();
        self.with_connection(|connection| {
            connection.execute(
                "INSERT INTO org_subscriptions(
                     org_id, org_name, verify_key_hex, mldsa_verify_key_hash_hex,
                     pending_verify_key_hex, pending_mldsa_verify_key_hash_hex, has_read_key,
                     sources_json, poll_interval_secs, last_revision, last_polled_at,
                     last_applied_at, last_error, created_at
                 ) VALUES (?1, ?2, ?3, ?4, NULL, NULL, ?5, ?6, ?7, 0, NULL, NULL, NULL, ?8)
                 ON CONFLICT(org_id) DO UPDATE SET
                     org_name = excluded.org_name,
                     verify_key_hex = excluded.verify_key_hex,
                     mldsa_verify_key_hash_hex = excluded.mldsa_verify_key_hash_hex,
                     pending_verify_key_hex = CASE
                         WHEN org_subscriptions.verify_key_hex = excluded.verify_key_hex
                          AND org_subscriptions.mldsa_verify_key_hash_hex IS excluded.mldsa_verify_key_hash_hex
                         THEN org_subscriptions.pending_verify_key_hex END,
                     pending_mldsa_verify_key_hash_hex = CASE
                         WHEN org_subscriptions.verify_key_hex = excluded.verify_key_hex
                          AND org_subscriptions.mldsa_verify_key_hash_hex IS excluded.mldsa_verify_key_hash_hex
                         THEN org_subscriptions.pending_mldsa_verify_key_hash_hex END,
                     has_read_key = excluded.has_read_key,
                     sources_json = excluded.sources_json,
                     poll_interval_secs = excluded.poll_interval_secs,
                     last_error = NULL",
                params![
                    org_id,
                    org_name,
                    verify_key_hex,
                    mldsa_verify_key_hash_hex,
                    i64::from(has_read_key),
                    sources_json,
                    i64::from(poll_interval_secs),
                    now,
                ],
            )?;
            connection
                .query_row(
                    &format!("SELECT {SUB_COLUMNS} FROM org_subscriptions WHERE org_id = ?1"),
                    [org_id],
                    subscription_from_row,
                )
                .map_err(DatabaseError::from)
        })
    }

    #[allow(clippy::too_many_arguments)]
    pub fn commit_org_subscription_import(
        &self,
        org_id: &str,
        org_name: &str,
        verify_key_hex: &str,
        mldsa_verify_key_hash_hex: Option<&str>,
        has_read_key: bool,
        sources: &[OrgSourceMeta],
        poll_interval_secs: u32,
        outcome: OrgSubscriptionImportOutcome<'_>,
    ) -> DbResult<OrgSubscriptionCommitResult> {
        let sources_json = serde_json::to_string(sources).map_err(serialization_error)?;
        let now = Utc::now().to_rfc3339();
        self.with_transaction(|tx| {
            let existing = tx
                .query_row(
                    &format!("SELECT {SUB_COLUMNS} FROM org_subscriptions WHERE org_id = ?1"),
                    [org_id],
                    subscription_from_row,
                )
                .optional()?;

            if let Some(sub) = existing.as_ref() {
                let matches_current = verify_key_hex == sub.verify_key_hex
                    && mldsa_verify_key_hash_hex == sub.mldsa_verify_key_hash_hex.as_deref();
                let matches_pending = sub.pending_verify_key_hex.as_deref() == Some(verify_key_hex)
                    && sub.pending_mldsa_verify_key_hash_hex.as_deref() == mldsa_verify_key_hash_hex;
                if !matches_current && !matches_pending {
                    return Err(DatabaseError::invalid(
                        "This join code has a different signing key from your saved organization.",
                    ));
                }
                if let OrgSubscriptionImportOutcome::Applied { revision, .. } = outcome {
                    if sub.last_revision > revision {
                        return Err(DatabaseError::invalid(
                            "The organization manifest revision is older than the last applied revision (possible rollback).",
                        ));
                    }
                }
            }

            tx.execute(
                "INSERT INTO org_subscriptions(
                     org_id, org_name, verify_key_hex, mldsa_verify_key_hash_hex,
                     pending_verify_key_hex, pending_mldsa_verify_key_hash_hex, has_read_key,
                     sources_json, poll_interval_secs, last_revision, last_polled_at,
                     last_applied_at, last_error, created_at
                 ) VALUES (?1, ?2, ?3, ?4, NULL, NULL, ?5, ?6, ?7, 0, NULL, NULL, NULL, ?8)
                 ON CONFLICT(org_id) DO UPDATE SET
                     org_name = excluded.org_name,
                     verify_key_hex = excluded.verify_key_hex,
                     mldsa_verify_key_hash_hex = excluded.mldsa_verify_key_hash_hex,
                     pending_verify_key_hex = CASE
                         WHEN org_subscriptions.verify_key_hex = excluded.verify_key_hex
                          AND org_subscriptions.mldsa_verify_key_hash_hex IS excluded.mldsa_verify_key_hash_hex
                         THEN org_subscriptions.pending_verify_key_hex END,
                     pending_mldsa_verify_key_hash_hex = CASE
                         WHEN org_subscriptions.verify_key_hex = excluded.verify_key_hex
                          AND org_subscriptions.mldsa_verify_key_hash_hex IS excluded.mldsa_verify_key_hash_hex
                         THEN org_subscriptions.pending_mldsa_verify_key_hash_hex END,
                     has_read_key = excluded.has_read_key,
                     sources_json = excluded.sources_json,
                     poll_interval_secs = excluded.poll_interval_secs,
                     last_error = NULL",
                params![
                    org_id,
                    org_name,
                    verify_key_hex,
                    mldsa_verify_key_hash_hex,
                    i64::from(has_read_key),
                    sources_json,
                    i64::from(poll_interval_secs),
                    now,
                ],
            )?;

            let mut retired_client_ids = Vec::new();
            let primary_client_id = match outcome {
                OrgSubscriptionImportOutcome::Applied {
                    manifest_org_name,
                    used_verify_key_hex,
                    used_mldsa_verify_key_hash_hex,
                    pending_verify_key_hex,
                    pending_mldsa_verify_key_hash_hex,
                    revision,
                    logo_png,
                    manifest_clients,
                } if existing.as_ref().is_none_or(|sub| sub.last_revision < revision) => {
                    let mut active_ids = Vec::with_capacity(manifest_clients.len());
                    for client in manifest_clients {
                        upsert_google_oauth_client_in_tx(
                            tx,
                            client.client_id,
                            client.display_name,
                            client.project_id,
                            Some((org_id, manifest_org_name)),
                            &now,
                        )?;
                        active_ids.push(client.client_id.to_string());
                    }

                    let existing_clients: Vec<String> = {
                        let mut stmt = tx.prepare(
                            "SELECT client_id FROM google_oauth_clients
                             WHERE org_id = ?1
                             ORDER BY created_at ASC, display_name ASC, client_id ASC",
                        )?;
                        let rows = stmt.query_map([org_id], |row| row.get(0))?;
                        rows.collect::<Result<Vec<_>, _>>()?
                    };
                    for existing_id in existing_clients {
                        if active_ids.contains(&existing_id) {
                            continue;
                        }
                        let (mail, cal) = google_oauth_client_usage_on(tx, &existing_id)?;
                        if mail.is_empty() && cal.is_empty() {
                            tx.execute(
                                "DELETE FROM google_oauth_clients WHERE client_id = ?1",
                                [&existing_id],
                            )?;
                            retired_client_ids.push(existing_id);
                        }
                    }

                    tx.execute(
                        "UPDATE org_subscriptions
                         SET org_name = ?1,
                             verify_key_hex = ?2,
                             mldsa_verify_key_hash_hex = ?3,
                             pending_verify_key_hex = ?4,
                             pending_mldsa_verify_key_hash_hex = ?5,
                             last_revision = ?6,
                             last_polled_at = ?7,
                             last_applied_at = ?7,
                             last_error = NULL,
                             logo_png = ?9
                         WHERE org_id = ?8 AND last_revision < ?6",
                        params![
                            manifest_org_name,
                            used_verify_key_hex,
                            used_mldsa_verify_key_hash_hex,
                            pending_verify_key_hex,
                            pending_mldsa_verify_key_hash_hex,
                            revision as i64,
                            now,
                            org_id,
                            logo_png,
                        ],
                    )?;
                    ensure_organization(tx, org_id, manifest_org_name)?;
                    active_ids.into_iter().next()
                }
                OrgSubscriptionImportOutcome::UpToDate {
                    inline_org_name,
                    inline_client: Some(client),
                } => {
                    upsert_google_oauth_client_in_tx(
                        tx,
                        client.client_id,
                        client.display_name,
                        client.project_id,
                        Some((org_id, inline_org_name)),
                        &now,
                    )?;
                    tx.execute(
                        "UPDATE org_subscriptions SET last_polled_at = ?1, last_error = NULL WHERE org_id = ?2",
                        params![now, org_id],
                    )?;
                    ensure_organization(tx, org_id, org_name)?;
                    Some(client.client_id.to_string())
                }
                _ => {
                    let first_client = tx
                        .query_row(
                            "SELECT client_id FROM google_oauth_clients
                             WHERE org_id = ?1
                             ORDER BY created_at ASC, display_name ASC, client_id ASC
                             LIMIT 1",
                            [org_id],
                            |row| row.get::<_, String>(0),
                        )
                        .optional()?;
                    tx.execute(
                        "UPDATE org_subscriptions SET last_polled_at = ?1, last_error = NULL WHERE org_id = ?2",
                        params![now, org_id],
                    )?;
                    ensure_organization(tx, org_id, org_name)?;
                    first_client
                }
            };

            Ok(OrgSubscriptionCommitResult {
                primary_client_id,
                retired_client_ids,
            })
        })
    }

    pub fn record_org_subscription_poll_ok(&self, org_id: &str) -> DbResult<()> {
        let now = Utc::now().to_rfc3339();
        self.with_connection(|connection| {
            connection.execute(
                "UPDATE org_subscriptions SET last_polled_at = ?1, last_error = NULL WHERE org_id = ?2",
                params![now, org_id],
            )?;
            Ok(())
        })
    }

    #[allow(clippy::too_many_arguments)]
    pub fn record_org_subscription_applied(
        &self,
        org_id: &str,
        org_name: &str,
        verify_key_hex: &str,
        mldsa_verify_key_hash_hex: Option<&str>,
        pending_verify_key_hex: Option<&str>,
        pending_mldsa_verify_key_hash_hex: Option<&str>,
        revision: u64,
        logo_png: Option<&[u8]>,
    ) -> DbResult<OrgSubscriptionRecord> {
        let now = Utc::now().to_rfc3339();
        self.with_connection(|connection| {
            let tx = connection.unchecked_transaction()?;
            tx.execute(
                "UPDATE org_subscriptions
                 SET org_name = ?1,
                     verify_key_hex = ?2,
                     mldsa_verify_key_hash_hex = ?3,
                     pending_verify_key_hex = ?4,
                     pending_mldsa_verify_key_hash_hex = ?5,
                     last_revision = ?6,
                     last_polled_at = ?7,
                     last_applied_at = ?7,
                     last_error = NULL,
                     logo_png = ?9
                 WHERE org_id = ?8 AND last_revision < ?6",
                params![
                    org_name,
                    verify_key_hex,
                    mldsa_verify_key_hash_hex,
                    pending_verify_key_hex,
                    pending_mldsa_verify_key_hash_hex,
                    revision as i64,
                    now,
                    org_id,
                    logo_png,
                ],
            )?;
            let record = tx.query_row(
                &format!("SELECT {SUB_COLUMNS} FROM org_subscriptions WHERE org_id = ?1"),
                [org_id],
                subscription_from_row,
            )?;
            ensure_organization(&tx, org_id, &record.org_name)?;
            tx.commit()?;
            Ok(record)
        })
    }

    pub fn record_org_subscription_error(&self, org_id: &str, error_message: &str) -> DbResult<()> {
        let now = Utc::now().to_rfc3339();
        self.with_connection(|connection| {
            connection.execute(
                "UPDATE org_subscriptions SET last_polled_at = ?1, last_error = ?2 WHERE org_id = ?3",
                params![now, error_message, org_id],
            )?;
            Ok(())
        })
    }

    pub fn delete_org_subscription(&self, org_id: &str) -> DbResult<()> {
        self.with_connection(|connection| {
            let changed =
                connection.execute("DELETE FROM org_subscriptions WHERE org_id = ?1", [org_id])?;
            if changed == 0 {
                return Err(DatabaseError::NotFound("Organization subscription"));
            }
            Ok(())
        })
    }

    pub fn list_managed_org_channels(&self) -> DbResult<Vec<ManagedOrgChannelRecord>> {
        self.with_connection(|connection| {
            let mut stmt = connection.prepare(&format!(
                "SELECT {MANAGED_COLUMNS} FROM managed_org_channels ORDER BY created_at ASC, org_name ASC, org_id ASC"
            ))?;
            let rows = stmt.query_map([], managed_from_row)?;
            Ok(rows.collect::<Result<Vec<_>, _>>()?)
        })
    }

    pub fn get_managed_org_channel(
        &self,
        org_id: &str,
    ) -> DbResult<Option<ManagedOrgChannelRecord>> {
        self.with_connection(|connection| {
            Ok(connection
                .query_row(
                    &format!(
                        "SELECT {MANAGED_COLUMNS} FROM managed_org_channels WHERE org_id = ?1"
                    ),
                    [org_id],
                    managed_from_row,
                )
                .optional()?)
        })
    }

    #[allow(clippy::too_many_arguments)]
    pub fn insert_managed_org_channel(
        &self,
        org_id: &str,
        org_name: &str,
        verify_key_hex: &str,
        mldsa_verify_key_hash_hex: Option<&str>,
        has_read_key: bool,
        sources: &[OrgSourceMeta],
        poll_interval_secs: u32,
        client_ids: &[String],
        logo_png: Option<&[u8]>,
    ) -> DbResult<ManagedOrgChannelRecord> {
        let sources_json = serde_json::to_string(sources).map_err(serialization_error)?;
        let client_ids_json = serde_json::to_string(client_ids).map_err(serialization_error)?;
        let now = Utc::now().to_rfc3339();
        self.with_connection(|connection| {
            let tx = connection.unchecked_transaction()?;
            ensure_organization(&tx, org_id, org_name)?;
            tx.execute(
                "INSERT INTO managed_org_channels(
                     org_id, org_name, verify_key_hex, mldsa_verify_key_hash_hex, has_read_key,
                     sources_json, poll_interval_secs, published_revision, last_published_at,
                     client_ids_json, created_at
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 0, NULL, ?8, ?9)",
                params![
                    org_id,
                    org_name,
                    verify_key_hex,
                    mldsa_verify_key_hash_hex,
                    i64::from(has_read_key),
                    sources_json,
                    i64::from(poll_interval_secs),
                    client_ids_json,
                    now,
                ],
            )?;
            if let Some(logo) = logo_png {
                tx.execute(
                    "UPDATE organizations SET logo_png = ?2 WHERE org_id = ?1",
                    params![org_id, logo],
                )?;
            }
            let record = tx
                .query_row(
                    &format!("SELECT {MANAGED_COLUMNS} FROM managed_org_channels WHERE org_id = ?1"),
                    [org_id],
                    managed_from_row,
                )
                ?;
            tx.commit()?;
            Ok(record)
        })
    }

    pub fn record_managed_org_publish(
        &self,
        org_id: &str,
        org_name: &str,
        next_verify_key_hex: &str,
        next_mldsa_verify_key_hash_hex: Option<&str>,
        revision: u64,
        client_ids: &[String],
    ) -> DbResult<ManagedOrgChannelRecord> {
        let client_ids_json = serde_json::to_string(client_ids).map_err(serialization_error)?;
        let now = Utc::now().to_rfc3339();
        self.with_connection(|connection| {
            let changed = connection.execute(
                "UPDATE managed_org_channels
                 SET org_name = ?1,
                     verify_key_hex = ?2,
                     mldsa_verify_key_hash_hex = ?3,
                     published_revision = ?4,
                     last_published_at = ?5,
                     client_ids_json = ?6
                 WHERE org_id = ?7",
                params![
                    org_name,
                    next_verify_key_hex,
                    next_mldsa_verify_key_hash_hex,
                    revision as i64,
                    now,
                    client_ids_json,
                    org_id
                ],
            )?;
            if changed == 0 {
                return Err(DatabaseError::NotFound("Managed organization channel"));
            }
            connection
                .query_row(
                    &format!(
                        "SELECT {MANAGED_COLUMNS} FROM managed_org_channels WHERE org_id = ?1"
                    ),
                    [org_id],
                    managed_from_row,
                )
                .map_err(DatabaseError::from)
        })
    }

    pub fn delete_managed_org_channel(&self, org_id: &str) -> DbResult<()> {
        self.with_connection(|connection| {
            let changed = connection.execute(
                "DELETE FROM managed_org_channels WHERE org_id = ?1",
                [org_id],
            )?;
            if changed == 0 {
                return Err(DatabaseError::NotFound("Managed organization channel"));
            }
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn org_subscriptions_track_revisions_key_rotation_errors_and_delete() {
        let database = Database::open_memory();
        let sources = vec![OrgSourceMeta {
            kind: "https".to_string(),
            config_json: r#"{"url":"https://org.example/org.cbor"}"#.to_string(),
            has_secrets: true,
        }];
        let sub = database
            .upsert_org_subscription(
                "org-1",
                "Acme",
                "aa".repeat(32).as_str(),
                None,
                true,
                &sources,
                3600,
            )
            .unwrap();
        assert_eq!(sub.last_revision, 0);
        assert!(sub.has_read_key);

        database
            .record_org_subscription_error("org-1", "offline")
            .unwrap();
        assert_eq!(
            database
                .get_org_subscription("org-1")
                .unwrap()
                .unwrap()
                .last_error
                .as_deref(),
            Some("offline")
        );

        let applied = database
            .record_org_subscription_applied(
                "org-1",
                "Acme Corp",
                &"bb".repeat(32),
                Some(&"dd".repeat(32)),
                Some(&"cc".repeat(32)),
                Some(&"ee".repeat(32)),
                3,
                None,
            )
            .unwrap();
        assert_eq!(applied.org_name, "Acme Corp");
        assert_eq!(applied.verify_key_hex, "bb".repeat(32));
        assert_eq!(
            applied.mldsa_verify_key_hash_hex.as_deref(),
            Some("dd".repeat(32).as_str())
        );
        assert_eq!(
            applied.pending_verify_key_hex.as_deref(),
            Some("cc".repeat(32).as_str())
        );
        assert_eq!(
            applied.pending_mldsa_verify_key_hash_hex.as_deref(),
            Some("ee".repeat(32).as_str())
        );
        assert_eq!(applied.last_revision, 3);
        assert_eq!(applied.last_error, None);
        assert!(applied.last_applied_at.is_some());

        database.record_org_subscription_poll_ok("org-1").unwrap();
        database.delete_org_subscription("org-1").unwrap();
        assert!(database.list_org_subscriptions().unwrap().is_empty());
    }

    #[test]
    fn managed_org_channels_track_publishes_and_key_rotation() {
        let database = Database::open_memory();
        let sources = vec![OrgSourceMeta {
            kind: "folder".to_string(),
            config_json: r#"{"path":"/tmp/org"}"#.to_string(),
            has_secrets: false,
        }];
        let created = database
            .insert_managed_org_channel(
                "org-2",
                "Northwind",
                &"11".repeat(32),
                Some(&"33".repeat(32)),
                false,
                &sources,
                1800,
                &["c1.apps.googleusercontent.com".to_string()],
                None,
            )
            .unwrap();
        assert_eq!(created.published_revision, 0);
        assert_eq!(created.client_ids, vec!["c1.apps.googleusercontent.com"]);

        let published = database
            .record_managed_org_publish(
                "org-2",
                "Northwind Corp",
                &"22".repeat(32),
                Some(&"44".repeat(32)),
                1,
                &["c2.apps.googleusercontent.com".to_string()],
            )
            .unwrap();
        assert_eq!(published.published_revision, 1);
        assert_eq!(published.verify_key_hex, "22".repeat(32));
        assert_eq!(
            published.mldsa_verify_key_hash_hex.as_deref(),
            Some("44".repeat(32).as_str())
        );
        assert_eq!(published.client_ids, vec!["c2.apps.googleusercontent.com"]);
        assert!(published.last_published_at.is_some());

        database.delete_managed_org_channel("org-2").unwrap();
        assert!(database.list_managed_org_channels().unwrap().is_empty());
    }

    #[test]
    fn commit_org_subscription_import_refuses_downgrading_hybrid_to_v1() {
        let database = Database::open_memory();
        let sources = vec![OrgSourceMeta {
            kind: "folder".to_string(),
            config_json: r#"{"path":"/tmp/org"}"#.to_string(),
            has_secrets: false,
        }];
        let verify_hex = "aa".repeat(32);
        let hash_hex = "bb".repeat(32);
        database
            .upsert_org_subscription(
                "org-hybrid",
                "Hybrid",
                &verify_hex,
                Some(&hash_hex),
                false,
                &sources,
                900,
            )
            .unwrap();
        let err = database
            .commit_org_subscription_import(
                "org-hybrid",
                "Hybrid",
                &verify_hex,
                None,
                false,
                &sources,
                900,
                OrgSubscriptionImportOutcome::UpToDate {
                    inline_org_name: "Hybrid",
                    inline_client: None,
                },
            )
            .unwrap_err();
        assert!(err.to_string().contains("different signing key"), "{err}");
    }

    #[test]
    fn commit_org_subscription_import_rolls_back_all_tables_on_client_insert_failure() {
        let database = Database::open_memory();
        database
            .test_with_connection(|conn| {
                conn.execute_batch(
                    "CREATE TRIGGER fail_oauth_insert
                     BEFORE INSERT ON google_oauth_clients
                     BEGIN
                         SELECT RAISE(ABORT, 'injected oauth client insert failure');
                     END;",
                )?;
                Ok(())
            })
            .unwrap();

        let sources = vec![OrgSourceMeta {
            kind: "folder".to_string(),
            config_json: r#"{"path":"/tmp/org"}"#.to_string(),
            has_secrets: false,
        }];
        let clients = [OrgOAuthClientUpsert {
            client_id: "rollback-test.apps.googleusercontent.com",
            display_name: "Acme",
            project_id: Some("acme-proj"),
        }];
        let verify_hex = "aa".repeat(32);
        let err = database
            .commit_org_subscription_import(
                "org-rollback",
                "Acme",
                &verify_hex,
                None,
                false,
                &sources,
                900,
                OrgSubscriptionImportOutcome::Applied {
                    manifest_org_name: "Acme",
                    used_verify_key_hex: &verify_hex,
                    used_mldsa_verify_key_hash_hex: None,
                    pending_verify_key_hex: None,
                    pending_mldsa_verify_key_hash_hex: None,
                    revision: 1,
                    logo_png: None,
                    manifest_clients: &clients,
                },
            )
            .unwrap_err();
        assert!(
            err.to_string()
                .contains("injected oauth client insert failure"),
            "{err}"
        );
        assert!(database.list_org_subscriptions().unwrap().is_empty());
        assert!(database.list_google_oauth_clients().unwrap().is_empty());
        assert!(database.list_organizations().unwrap().is_empty());
    }
}
