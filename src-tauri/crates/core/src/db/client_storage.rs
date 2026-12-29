//! Local frontend UI preferences and state stored in SQLite instead of
//! WebView `localStorage`.
//!
//! Keeping these entries inside `threestrands.sqlite` makes every profile
//! folder self-contained and ensures preferences survive WebView data store
//! resets across OS versions.

use std::collections::BTreeMap;

use chrono::Utc;
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};

use super::{Database, DatabaseError, DbResult};

const MIGRATED_SETTING_KEY: &str = "client_storage_migrated_v1";
const KEY_PREFIX: &str = "threestrands.";
const MAX_KEY_BYTES: usize = 256;
const MAX_VALUE_BYTES: usize = 512 * 1024;
const MAX_BATCH_UPDATES: usize = 256;
const MAX_LEGACY_MIGRATION_ENTRIES: usize = 512;

/// Initial snapshot loaded at startup and passed into the WebView bootstrap
/// script so UI preferences (theme, font, layout) are available synchronously
/// before first paint.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ClientStorageSnapshot {
    pub entries: BTreeMap<String, String>,
    pub migrated: bool,
}

/// One key update from the WebView: `Some(value)` upserts, `None` deletes.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClientStorageUpdate {
    pub key: String,
    pub value: Option<String>,
}

fn is_valid_key(key: &str) -> bool {
    !key.is_empty()
        && key.len() <= MAX_KEY_BYTES
        && key.starts_with(KEY_PREFIX)
        && !key.bytes().any(|byte| byte == 0)
}

fn validate_key(key: &str) -> DbResult<()> {
    if !is_valid_key(key) {
        return Err(DatabaseError::invalid(
            "Invalid client storage key: must start with 'threestrands.' and be at most 256 bytes",
        ));
    }
    Ok(())
}

fn validate_value(value: &str) -> DbResult<()> {
    if value.len() > MAX_VALUE_BYTES {
        return Err(DatabaseError::invalid(format!(
            "Client storage value exceeds {MAX_VALUE_BYTES} bytes"
        )));
    }
    Ok(())
}

impl Database {
    /// Loads every persisted frontend key-value entry along with whether the
    /// one-time legacy `localStorage` import has already completed.
    pub fn load_client_storage(&self) -> DbResult<ClientStorageSnapshot> {
        self.with_read_snapshot(|connection| {
            let mut statement =
                connection.prepare("SELECT key, value FROM client_storage ORDER BY key")?;
            let mut rows = statement.query([])?;
            let mut entries = BTreeMap::new();
            while let Some(row) = rows.next()? {
                let key: String = row.get(0)?;
                let value: String = row.get(1)?;
                entries.insert(key, value);
            }
            let migrated: Option<String> = connection
                .query_row(
                    "SELECT value FROM compose_settings WHERE key = ?1",
                    [MIGRATED_SETTING_KEY],
                    |row| row.get(0),
                )
                .optional()?;
            Ok(ClientStorageSnapshot {
                entries,
                migrated: migrated.as_deref() == Some("1"),
            })
        })
    }

    /// Atomically applies a batch of frontend storage updates (`Some` to
    /// upsert, `None` to remove).
    pub fn apply_client_storage_updates(&self, updates: &[ClientStorageUpdate]) -> DbResult<()> {
        if updates.is_empty() {
            return Ok(());
        }
        if updates.len() > MAX_BATCH_UPDATES {
            return Err(DatabaseError::invalid(format!(
                "Client storage batch exceeds {MAX_BATCH_UPDATES} updates"
            )));
        }
        for update in updates {
            validate_key(&update.key)?;
            if let Some(value) = &update.value {
                validate_value(value)?;
            }
        }
        let now = Utc::now().to_rfc3339();
        self.with_transaction(|transaction| {
            for update in updates {
                match &update.value {
                    Some(value) => {
                        transaction.execute(
                            "INSERT INTO client_storage(key, value, updated_at)
                             VALUES (?1, ?2, ?3)
                             ON CONFLICT(key) DO UPDATE SET
                                 value = excluded.value,
                                 updated_at = excluded.updated_at",
                            params![update.key, value, now],
                        )?;
                    }
                    None => {
                        transaction
                            .execute("DELETE FROM client_storage WHERE key = ?1", [&update.key])?;
                    }
                }
            }
            Ok(())
        })
    }

    /// Performs the one-time legacy `localStorage` import if it has not run
    /// yet. Pre-existing SQLite keys are preserved via `INSERT OR IGNORE`, and
    /// subsequent calls are no-ops.
    pub fn migrate_legacy_client_storage(
        &self,
        entries: &BTreeMap<String, String>,
    ) -> DbResult<bool> {
        if entries.len() > MAX_LEGACY_MIGRATION_ENTRIES {
            return Err(DatabaseError::invalid(format!(
                "Legacy client storage migration exceeds {MAX_LEGACY_MIGRATION_ENTRIES} entries"
            )));
        }
        let now = Utc::now().to_rfc3339();
        self.with_transaction(|transaction| {
            let migrated: Option<String> = transaction
                .query_row(
                    "SELECT value FROM compose_settings WHERE key = ?1",
                    [MIGRATED_SETTING_KEY],
                    |row| row.get(0),
                )
                .optional()?;
            if migrated.as_deref() == Some("1") {
                return Ok(false);
            }
            for (key, value) in entries {
                if !is_valid_key(key) || value.len() > MAX_VALUE_BYTES {
                    continue;
                }
                transaction.execute(
                    "INSERT OR IGNORE INTO client_storage(key, value, updated_at)
                     VALUES (?1, ?2, ?3)",
                    params![key, value, now],
                )?;
            }
            transaction.execute(
                "INSERT INTO compose_settings(key, value) VALUES (?1, '1')
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                [MIGRATED_SETTING_KEY],
            )?;
            Ok(true)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_load_starts_unmigrated_and_empty() {
        let database = Database::open_memory();
        let snapshot = database.load_client_storage().unwrap();
        assert!(snapshot.entries.is_empty());
        assert!(!snapshot.migrated);
    }

    #[test]
    fn upserts_overwrites_and_deletes_in_a_single_batch() {
        let database = Database::open_memory();
        database
            .apply_client_storage_updates(&[
                ClientStorageUpdate {
                    key: "threestrands.theme".into(),
                    value: Some("dark".into()),
                },
                ClientStorageUpdate {
                    key: "threestrands.accent".into(),
                    value: Some("amber".into()),
                },
            ])
            .unwrap();
        database
            .apply_client_storage_updates(&[
                ClientStorageUpdate {
                    key: "threestrands.theme".into(),
                    value: Some("light".into()),
                },
                ClientStorageUpdate {
                    key: "threestrands.accent".into(),
                    value: None,
                },
            ])
            .unwrap();

        let snapshot = database.load_client_storage().unwrap();
        assert_eq!(snapshot.entries.len(), 1);
        assert_eq!(
            snapshot
                .entries
                .get("threestrands.theme")
                .map(String::as_str),
            Some("light")
        );
        assert!(!snapshot.entries.contains_key("threestrands.accent"));
    }

    #[test]
    fn rejects_invalid_keys_and_oversized_values() {
        let database = Database::open_memory();
        for bad_key in [
            String::new(),
            "other.key".into(),
            "threestrands.\0bad".into(),
            format!("threestrands.{}", "a".repeat(MAX_KEY_BYTES)),
        ] {
            let err = database
                .apply_client_storage_updates(&[ClientStorageUpdate {
                    key: bad_key,
                    value: Some("x".into()),
                }])
                .unwrap_err();
            assert!(matches!(err, DatabaseError::Validation(_)), "{err}");
        }

        let err = database
            .apply_client_storage_updates(&[ClientStorageUpdate {
                key: "threestrands.theme".into(),
                value: Some("x".repeat(MAX_VALUE_BYTES + 1)),
            }])
            .unwrap_err();
        assert!(matches!(err, DatabaseError::Validation(_)), "{err}");
    }

    #[test]
    fn legacy_migration_is_idempotent_and_preserves_existing_values() {
        let database = Database::open_memory();
        database
            .apply_client_storage_updates(&[ClientStorageUpdate {
                key: "threestrands.theme".into(),
                value: Some("dark".into()),
            }])
            .unwrap();

        let mut legacy = BTreeMap::new();
        legacy.insert("threestrands.theme".into(), "light".into());
        legacy.insert("threestrands.accent".into(), "blue".into());
        legacy.insert("unrelated.key".into(), "ignored".into());

        assert!(database.migrate_legacy_client_storage(&legacy).unwrap());
        let snapshot = database.load_client_storage().unwrap();
        assert!(snapshot.migrated);
        assert_eq!(
            snapshot
                .entries
                .get("threestrands.theme")
                .map(String::as_str),
            Some("dark"),
            "existing SQLite value must win over legacy localStorage"
        );
        assert_eq!(
            snapshot
                .entries
                .get("threestrands.accent")
                .map(String::as_str),
            Some("blue")
        );
        assert!(!snapshot.entries.contains_key("unrelated.key"));

        // Deleting a migrated key and retrying migration does not resurrect it.
        database
            .apply_client_storage_updates(&[ClientStorageUpdate {
                key: "threestrands.accent".into(),
                value: None,
            }])
            .unwrap();
        assert!(!database.migrate_legacy_client_storage(&legacy).unwrap());
        let after = database.load_client_storage().unwrap();
        assert!(!after.entries.contains_key("threestrands.accent"));
    }
}
