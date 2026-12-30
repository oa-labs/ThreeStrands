//! The portable preferences replicated across devices, as last materialized
//! here, plus this device's shared name entries inside them.

use std::collections::BTreeSet;

use chrono::Utc;
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};
use threestrands_sync_protocol::EntityType;

use super::{serialization_error, Database, DbResult};
use crate::recording::policy::meeting_summary_instructions_valid;

pub(super) const MEETING_SUMMARY_INSTRUCTIONS: &str = "meetingSummaryInstructions";

/// Older clients also wrote blank defaults when this preference was unset.
/// Only custom text and the explicit default marker carry a choice.
pub(super) fn is_meeting_summary_choice(value: &Value) -> bool {
    match value {
        Value::String(text) => !text.trim().is_empty() && meeting_summary_instructions_valid(text),
        Value::Object(marker) => {
            marker.len() == 1 && marker.get("useDefault") == Some(&Value::Bool(true))
        }
        _ => false,
    }
}

pub(super) fn meeting_summary_winner(connection: &Connection) -> DbResult<Option<Value>> {
    let mut statement = connection.prepare(
        "SELECT value FROM sync_values
         WHERE entity_type='preferences' AND entity_id='portable' AND field=?1
           AND value IS NOT NULL
         ORDER BY lamport DESC, device_id DESC, counter DESC",
    )?;
    let mut rows = statement.query([MEETING_SUMMARY_INSTRUCTIONS])?;
    while let Some(row) = rows.next()? {
        let value = serde_json::from_str(&row.get::<_, String>(0)?).map_err(serialization_error)?;
        if is_meeting_summary_choice(&value) {
            return Ok(Some(value));
        }
    }
    Ok(None)
}

fn repair_legacy_meeting_summary_default(
    connection: &Connection,
    preferences: &mut Value,
) -> DbResult<()> {
    let Some(object) = preferences.as_object_mut() else {
        return Ok(());
    };
    // Only repair an ambiguous default that an older build projected.
    // For normal edits retain the last materialized value as the baseline.
    if object
        .get(MEETING_SUMMARY_INSTRUCTIONS)
        .is_some_and(|value| !is_meeting_summary_choice(value))
    {
        match meeting_summary_winner(connection)? {
            Some(value) => object.insert(MEETING_SUMMARY_INSTRUCTIONS.to_owned(), value),
            None => object.remove(MEETING_SUMMARY_INSTRUCTIONS),
        };
    }
    Ok(())
}

/// Replaces the stored portable preferences with `value`.
fn write_synced_preferences(connection: &Connection, value: &str) -> DbResult<()> {
    connection.execute(
        "INSERT INTO synced_preferences(key,value,updated_at) VALUES('portable',?1,?2)
         ON CONFLICT(key) DO UPDATE SET value=excluded.value,updated_at=excluded.updated_at",
        params![value, Utc::now().to_rfc3339()],
    )?;
    Ok(())
}

impl Database {
    /// Stores portable preferences another device wrote.
    pub fn store_synced_preferences(&self, value: &str) -> DbResult<()> {
        self.with_connection(|connection| write_synced_preferences(connection, value))
    }

    /// The most recently materialized portable preferences, if any device
    /// has synchronized them yet.
    pub fn synced_preferences(&self) -> Result<Option<Value>, String> {
        self.with_connection(|connection| {
            let value = connection
                .query_row(
                    "SELECT value FROM synced_preferences WHERE key='portable'",
                    [],
                    |row| row.get::<_, String>(0),
                )
                .optional()?;
            let Some(value) = value else { return Ok(None) };
            let mut preferences = serde_json::from_str(&value).map_err(serialization_error)?;
            repair_legacy_meeting_summary_default(connection, &mut preferences)?;
            if let Some(object) = preferences.as_object_mut() {
                object.retain(|key, _| !key.starts_with("deviceName:"));
                if object.is_empty() {
                    return Ok(None);
                }
            }
            Ok(Some(preferences))
        })
        .map_err(String::from)
    }

    /// Saves a local portable preference edit. The replica and the snapshot
    /// read by sync-status refreshes commit together, so a completed save
    /// cannot be undone by reading the preceding materialized preferences.
    /// Returns whether a replica write was needed.
    pub fn update_synced_preferences(&self, preferences: Value) -> Result<bool, String> {
        let Value::Object(mut incoming) = preferences else {
            return Err("Synced preferences must be an object".to_string());
        };
        if incoming
            .get(MEETING_SUMMARY_INSTRUCTIONS)
            .is_some_and(|value| !is_meeting_summary_choice(value))
        {
            incoming.remove(MEETING_SUMMARY_INSTRUCTIONS);
        }
        EntityType::Preferences.validate_payload(&Value::Object(incoming.clone()))?;
        if !self.replicated_sync_active()? {
            return Ok(false);
        }
        self.with_transaction(|tx| {
            let stored: Option<String> = tx.query_row(
                "SELECT value FROM synced_preferences WHERE key='portable'",
                [],
                |row| row.get(0),
            ).optional()?;
            let mut current: Value = stored
                .map(|value| serde_json::from_str(&value))
                .transpose()
                .map_err(serialization_error)?
                .unwrap_or_else(|| json!({}));
            repair_legacy_meeting_summary_default(tx, &mut current)?;
            let has_synced_record: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM sync_values WHERE entity_type='preferences' AND entity_id='portable')",
                [],
                |row| row.get(0),
            )?;
            let fields = incoming.iter()
                .filter_map(|(key, value)| {
                    (!has_synced_record || current.get(key) != Some(value)).then_some(key.clone())
                })
                .collect::<BTreeSet<_>>();
            if fields.is_empty() {
                return Ok(false);
            }
            // Retain native-owned device names and fields from newer clients
            // that this frontend does not include in its portable allowlist.
            let mut updated = current.as_object().cloned().unwrap_or_default();
            updated.extend(incoming.clone());
            // This is an explicit local edit, even if another thread is
            // projecting remote entities. It must not be silently suppressed.
            crate::db::sync_state::record_replicated_write_in_transaction(
                tx, EntityType::Preferences, "portable", &fields, &Value::Object(incoming),
            )?;
            write_synced_preferences(tx, &Value::Object(updated).to_string())?;
            Ok(true)
        })
        .map_err(String::from)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn update_synced_preferences_rejects_null_availability_preferences() {
        let db = Database::open_memory();
        assert!(db
            .update_synced_preferences(json!({"availabilityPreferences": null}))
            .is_err());
        assert_eq!(db.synced_preferences().unwrap(), None);
    }
}
