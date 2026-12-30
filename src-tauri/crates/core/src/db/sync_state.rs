//! This device's replica state, stored in SQLite: the local side of
//! state-based replicated sync (see `threestrands_sync_core::state`).
//!
//! - `sync_values`: every surviving value, one row per field per write that
//!   still holds it (several rows while a field is in conflict).
//! - `sync_context`: the causal context, the highest write counter seen from
//!   each device.
//! - `sync_local_state`: whether the state changed since this device last
//!   sealed a snapshot of it, and that snapshot's sequence.
//!
//! Local writes go straight to SQL. Merging a peer's snapshot loads the
//! whole state, merges it with `ReplicaState::merge`, and writes back only
//! the fields that changed, all in one transaction so a concurrent local
//! write can't be lost. Synchronized data is small (tasks, snippets,
//! preferences, account metadata), so loading it whole is cheap.

use std::collections::{BTreeMap, BTreeSet};

use chrono::Utc;
use rusqlite::{params, OptionalExtension, Transaction};
use serde_json::Value;
use threestrands_sync_core::{
    Dot, EntityType, FieldKey, ReplicaState, StateValue, ENTITY_EXISTENCE_FIELD,
};
use threestrands_sync_envelope::{
    limits, DeviceId as EnvelopeDeviceId, ReplicaSnapshot, SequenceEntry, SnapshotField,
    SnapshotValue, PROTOCOL_VERSION,
};

use super::replicated_sync::ensure_space_and_device;
use super::synced_preferences::{
    is_meeting_summary_choice, meeting_summary_winner, MEETING_SUMMARY_INSTRUCTIONS,
};
use super::{serialization_error, Database, DatabaseError, DbResult};
use crate::replicated_sync::{decode_id, encode_id, FrontierConflict, FrontierConflictCandidate};

/// Records that the replica changed, so the next push seals a new snapshot.
/// `local` is true for a write made on this device, which is also what the
/// device list shows as this device's latest change.
fn mark_changed(tx: &Transaction, local: bool) -> DbResult<()> {
    tx.execute("INSERT OR IGNORE INTO sync_local_state(id) VALUES (1)", [])?;
    tx.execute(
        "UPDATE sync_local_state SET dirty=1, generation=generation+1 WHERE id=1",
        [],
    )?;
    if local {
        tx.execute(
            "UPDATE sync_local_state SET last_change_at=?1 WHERE id=1",
            params![Utc::now().to_rfc3339()],
        )?;
    }
    Ok(())
}

/// Marks the replica clean only if it is still the generation captured by
/// the snapshot whose sealed objects are being stored.
pub fn clear_dirty_if_generation(tx: &Transaction, generation: i64) -> DbResult<()> {
    tx.execute(
        "UPDATE sync_local_state SET dirty=0 WHERE id=1 AND generation=?1",
        params![generation],
    )?;
    Ok(())
}

fn entity_has_values(tx: &Transaction, entity_type: EntityType, entity_id: &str) -> DbResult<bool> {
    Ok(tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM sync_values WHERE entity_type=?1 AND entity_id=?2)",
        params![entity_type.as_str(), entity_id],
        |row| row.get(0),
    )?)
}

fn clock_to_i64(value: u64, label: &str) -> DbResult<i64> {
    if value > limits::MAX_LOGICAL_CLOCK {
        return Err(DatabaseError::invalid(format!(
            "Sync {label} exceeds the protocol limit"
        )));
    }
    i64::try_from(value)
        .map_err(|_| DatabaseError::invalid(format!("Sync {label} exceeds the protocol limit")))
}

fn i64_to_clock(value: i64, label: &str) -> DbResult<u64> {
    u64::try_from(value)
        .map_err(|_| DatabaseError::corrupt(format!("Stored sync {label} is negative")))
}

fn store_value(tx: &Transaction, key: &FieldKey, value: &StateValue) -> DbResult<()> {
    tx.execute(
        "INSERT INTO sync_values(entity_type, entity_id, field, device_id, counter, lamport, value) VALUES (?1,?2,?3,?4,?5,?6,?7)",
        params![
            key.entity_type.as_str(),
            key.entity_id,
            key.field,
            encode_id(&value.dot.device_id),
            clock_to_i64(value.dot.counter, "counter")?,
            clock_to_i64(value.lamport, "lamport")?,
            value.value.as_ref().map(Value::to_string),
        ],
    )?;
    Ok(())
}

fn clear_field(tx: &Transaction, key: &FieldKey) -> DbResult<()> {
    tx.execute(
        "DELETE FROM sync_values WHERE entity_type=?1 AND entity_id=?2 AND field=?3",
        params![key.entity_type.as_str(), key.entity_id, key.field],
    )?;
    Ok(())
}

/// One `sync_values` row: entity type, entity id, field, device, counter,
/// lamport, and the JSON value.
type ValueRow = (String, String, String, String, i64, i64, Option<String>);

fn load_state(tx: &Transaction) -> DbResult<ReplicaState> {
    let context: BTreeMap<[u8; 16], u64> = {
        let mut statement = tx.prepare("SELECT device_id, counter FROM sync_context")?;
        let rows = statement
            .query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        rows.into_iter()
            .map(|(device, counter)| {
                Ok((
                    decode_id(&device).map_err(DatabaseError::Corrupt)?,
                    i64_to_clock(counter, "counter")?,
                ))
            })
            .collect::<DbResult<_>>()?
    };
    let mut fields: BTreeMap<FieldKey, Vec<StateValue>> = BTreeMap::new();
    let rows: Vec<ValueRow> = {
        let mut statement =
            tx.prepare("SELECT entity_type, entity_id, field, device_id, counter, lamport, value FROM sync_values")?;
        let rows = statement
            .query_map([], |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                    row.get(5)?,
                    row.get(6)?,
                ))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        rows
    };
    for (entity_type, entity_id, field, device, counter, lamport, value) in rows {
        let key = FieldKey {
            entity_type: entity_type
                .parse::<EntityType>()
                .map_err(|e| DatabaseError::corrupt(e.to_string()))?,
            entity_id,
            field,
        };
        fields.entry(key).or_default().push(StateValue {
            dot: Dot {
                device_id: decode_id(&device).map_err(DatabaseError::Corrupt)?,
                counter: i64_to_clock(counter, "counter")?,
            },
            lamport: i64_to_clock(lamport, "lamport")?,
            value: value
                .map(|json| serde_json::from_str(&json))
                .transpose()
                .map_err(serialization_error)?,
        });
    }
    ReplicaState::from_parts(context, fields).map_err(|error| {
        DatabaseError::corrupt(format!("The local sync state is inconsistent: {error:?}"))
    })
}

/// Turns a peer's opened snapshot into a mergeable state, refusing one that
/// isn't well formed.
pub fn snapshot_to_state(snapshot: &ReplicaSnapshot) -> Result<ReplicaState, String> {
    let context = snapshot
        .context
        .iter()
        .map(|entry| (*entry.device_id.as_bytes(), entry.sequence))
        .collect();
    let fields = snapshot.fields.iter().map(|field| {
        let key = FieldKey {
            entity_type: field.entity_type,
            entity_id: field.entity_id.clone(),
            field: field.field.clone(),
        };
        let values = field
            .values
            .iter()
            .map(|value| StateValue {
                dot: Dot {
                    device_id: *value.device_id.as_bytes(),
                    counter: value.counter,
                },
                lamport: value.lamport,
                // DAG-CBOR encodes both `None` and `Some(Value::Null)` as
                // CBOR null and decodes it as `None`, while never-written
                // fields are absent from `snapshot.fields` entirely.
                // Normalizing `None` to `Some(Value::Null)` keeps local and
                // peer replica states identical without changing wire bytes.
                value: Some(value.value.clone().unwrap_or(Value::Null)),
            })
            .collect();
        (key, values)
    });
    ReplicaState::from_parts(context, fields)
        .map_err(|error| format!("A peer's snapshot is malformed: {error:?}"))
}

/// Records a local write within the caller's transaction, allowing a native
/// preference save to commit its replica and readable snapshot together.
pub fn record_replicated_write_in_transaction(
    tx: &Transaction,
    entity_type: EntityType,
    entity_id: &str,
    fields: &BTreeSet<String>,
    payload: &Value,
) -> DbResult<()> {
    if entity_id.is_empty() || entity_id.len() > limits::MAX_ENTITY_ID_BYTES {
        return Err(DatabaseError::invalid(
            "Synchronized record id exceeds the snapshot limit",
        ));
    }
    let mut pending_fields: Vec<(String, Option<Value>)> = Vec::new();
    for field in fields.iter().filter(|field| *field != "*") {
        if field.is_empty() || field.len() > limits::MAX_FIELD_NAME_BYTES {
            return Err(DatabaseError::invalid(format!(
                "Synchronized field name '{field}' exceeds the snapshot limit"
            )));
        }
        let value = payload.get(field).cloned().unwrap_or(Value::Null);
        if is_clearable_text_field(entity_type.as_str(), field) && value.is_null() {
            continue;
        }
        if threestrands_sync_protocol::json_value_bytes(&value) > limits::MAX_VALUE_BYTES {
            return Err(DatabaseError::invalid(format!(
                "Synchronized field '{field}' exceeds the snapshot limit"
            )));
        }
        pending_fields.push((field.clone(), Some(value)));
    }
    let device_id = ensure_space_and_device(tx)?;
    let device_hex = encode_id(&device_id);
    let creating = !entity_has_values(tx, entity_type, entity_id)?;
    tx.execute(
        "INSERT OR IGNORE INTO sync_context(device_id, counter) VALUES (?1, 0)",
        params![device_hex],
    )?;
    let current_counter: i64 = tx.query_row(
        "SELECT counter FROM sync_context WHERE device_id=?1",
        params![device_hex],
        |row| row.get(0),
    )?;
    if current_counter < 0 || current_counter as u64 >= limits::MAX_LOGICAL_CLOCK {
        return Err(DatabaseError::corrupt(
            "Local sync write counter has reached the protocol limit",
        ));
    }
    let counter: i64 = tx.query_row(
        "UPDATE sync_context SET counter = counter + 1 WHERE device_id=?1 RETURNING counter",
        params![device_hex],
        |row| row.get(0),
    )?;
    let max_lamport = limits::MAX_LOGICAL_CLOCK as i64;
    let lamport: i64 = tx.query_row(
        "UPDATE sync_spaces
         SET lamport = CASE
             WHEN lamport < 0 THEN 1
             WHEN lamport < ?2 THEN lamport + 1
             ELSE ?2
         END
         WHERE id=?1
         RETURNING lamport",
        params![crate::replicated_sync::SPACE_ID, max_lamport],
        |row| row.get(0),
    )?;
    let dot = Dot {
        device_id,
        counter: counter as u64,
    };
    let mut values: Vec<(String, Option<Value>)> = Vec::with_capacity(pending_fields.len() + 1);
    if creating {
        values.push((ENTITY_EXISTENCE_FIELD.to_string(), Some(Value::Bool(true))));
    }
    values.extend(pending_fields);
    for (field, value) in values {
        let key = FieldKey {
            entity_type,
            entity_id: entity_id.to_string(),
            field,
        };
        clear_field(tx, &key)?;
        store_value(
            tx,
            &key,
            &StateValue {
                dot,
                lamport: lamport as u64,
                value,
            },
        )?;
    }
    mark_changed(tx, true)
}

/// Records deletion atomically with the corresponding application-table mutation.
pub fn record_replicated_deletion_in_transaction(
    tx: &Transaction,
    entity_type: EntityType,
    entity_id: &str,
) -> DbResult<()> {
    ensure_space_and_device(tx)?;
    tx.execute(
        "DELETE FROM sync_values WHERE entity_type=?1 AND entity_id=?2",
        params![entity_type.as_str(), entity_id],
    )?;
    mark_changed(tx, true)
}

impl Database {
    /// Records a local write (creation or update) into the replica, in one
    /// transaction: one new write whose value replaces each named field's
    /// values. Creating an entity (no values yet) also writes `_entity =
    /// true`. A no-op while a remote projection is being applied (see
    /// [`Self::with_remote_projection`]), so materializing a merged value
    /// never echoes back as a new local write.
    ///
    /// `fields` names the changed fields; each one's value is read from the
    /// complete `payload` (see `Database::record_local_entity_write`).
    pub fn record_replicated_write(
        &self,
        entity_type: EntityType,
        entity_id: &str,
        fields: &BTreeSet<String>,
        payload: &Value,
    ) -> DbResult<()> {
        if self.is_projecting_remote_operation() {
            return Ok(());
        }
        self.with_transaction(|tx| {
            record_replicated_write_in_transaction(tx, entity_type, entity_id, fields, payload)
        })
    }

    /// Records a local deletion: every value of the entity is removed. No
    /// tombstone is kept; the causal context is what stops a peer's older
    /// copy from bringing it back.
    pub fn record_replicated_deletion(
        &self,
        entity_type: EntityType,
        entity_id: &str,
    ) -> DbResult<()> {
        if self.is_projecting_remote_operation() {
            return Ok(());
        }
        self.with_transaction(|tx| {
            record_replicated_deletion_in_transaction(tx, entity_type, entity_id)
        })
    }

    /// True once the replica holds any value for this entity.
    pub fn entity_recorded(&self, entity_type: EntityType, entity_id: &str) -> DbResult<bool> {
        self.with_transaction(|tx| entity_has_values(tx, entity_type, entity_id))
    }

    /// The whole local replica state.
    #[cfg(test)]
    pub fn load_replica_state(&self) -> DbResult<ReplicaState> {
        self.with_transaction(load_state)
    }

    /// Merges a peer's state into this replica and returns every entity
    /// whose values changed, for materializing. Lamport time moves past
    /// every merged value, so this device's next write outranks what it has
    /// seen.
    pub fn merge_replica_state(
        &self,
        remote: &ReplicaState,
    ) -> DbResult<Vec<(EntityType, String)>> {
        self.with_transaction(|tx| {
            for counter in remote.context().values() {
                clock_to_i64(*counter, "counter")?;
            }
            for value in remote.fields().values().flatten() {
                clock_to_i64(value.dot.counter, "counter")?;
                clock_to_i64(value.lamport, "lamport")?;
            }
            let mut local = load_state(tx)?;
            let context_before = local.context().clone();
            let changed = local.merge(remote);
            for key in &changed {
                clear_field(tx, key)?;
                for value in local.values(key) {
                    store_value(tx, key, value)?;
                }
            }
            // A pulled binding can change the meaning of an existing label ID
            // before the next scheduled mailbox listing. Wake just its catalog.
            let changed_imap_accounts: BTreeSet<_> = changed.iter()
                .filter(|key| key.entity_type == EntityType::MailAccount
                    && super::imap::label_replica::affects_imap_catalog(&key.field))
                .map(|key| &key.entity_id)
                .collect();
            for account in changed_imap_accounts {
                tx.execute(
                    "DELETE FROM imap_mailbox_sync_state WHERE lower(account_id)=?1 AND mailbox=?2",
                    params![account, super::imap::ImapStateStore::CATALOG_SWEEP_KEY],
                )?;
            }
            if local.context() != &context_before {
                for (device, counter) in local.context() {
                    tx.execute(
                        "INSERT INTO sync_context(device_id, counter) VALUES (?1, ?2)
                         ON CONFLICT(device_id) DO UPDATE SET counter = MAX(counter, excluded.counter)",
                        params![encode_id(device), clock_to_i64(*counter, "counter")?],
                    )?;
                }
            }
            let newest_lamport = remote.fields().values().flatten().map(|value| value.lamport).max().unwrap_or(0);
            tx.execute(
                "UPDATE sync_spaces SET lamport = MAX(lamport, ?2) WHERE id=?1",
                params![crate::replicated_sync::SPACE_ID, clock_to_i64(newest_lamport, "lamport")?],
            )?;
            if !changed.is_empty() || local.context() != &context_before {
                mark_changed(tx, false)?;
            }
            let mut touched: Vec<(EntityType, String)> =
                changed.into_iter().map(|key| (key.entity_type, key.entity_id)).collect();
            touched.dedup();
            Ok(touched)
        })
    }

    /// Takes a snapshot and records the replica generation it represents.
    /// Dirty is cleared only after the sealed objects are stored, and only
    /// when no write has advanced this generation in the meantime.
    pub fn take_local_snapshot(
        &self,
        device_id: EnvelopeDeviceId,
        state_sequence: u64,
        created_at_ms: i64,
    ) -> DbResult<(ReplicaSnapshot, i64)> {
        self.with_transaction(|tx| {
            tx.execute("INSERT OR IGNORE INTO sync_local_state(id) VALUES (1)", [])?;
            let state = load_state(tx)?;
            let generation = tx.query_row(
                "SELECT generation FROM sync_local_state WHERE id=1",
                [],
                |row| row.get(0),
            )?;
            Ok((
                snapshot_of(&state, device_id, state_sequence, created_at_ms),
                generation,
            ))
        })
    }

    pub fn mark_replica_changed(&self) -> DbResult<()> {
        self.with_transaction(|tx| mark_changed(tx, false))
    }
}

fn snapshot_of(
    state: &ReplicaState,
    device_id: EnvelopeDeviceId,
    state_sequence: u64,
    created_at_ms: i64,
) -> ReplicaSnapshot {
    ReplicaSnapshot {
        protocol_version: PROTOCOL_VERSION,
        device_id,
        state_sequence,
        created_at_ms,
        context: state
            .context()
            .iter()
            .filter(|(_, counter)| **counter > 0)
            .map(|(device, counter)| SequenceEntry {
                device_id: EnvelopeDeviceId::from_bytes(*device),
                sequence: *counter,
            })
            .collect(),
        fields: state
            .fields()
            .iter()
            .map(|(key, values)| SnapshotField {
                entity_type: key.entity_type,
                entity_id: key.entity_id.clone(),
                field: key.field.clone(),
                values: values
                    .iter()
                    .map(|value| SnapshotValue {
                        device_id: EnvelopeDeviceId::from_bytes(value.dot.device_id),
                        counter: value.dot.counter,
                        lamport: value.lamport,
                        value: value.value.clone(),
                    })
                    .collect(),
            })
            .collect(),
    }
}

impl Database {
    /// The fields that currently hold any value for an entity.
    pub fn known_fields(&self, entity_type: EntityType, entity_id: &str) -> DbResult<Vec<String>> {
        self.with_connection(|connection| {
            let mut statement = connection.prepare(
                "SELECT DISTINCT field FROM sync_values WHERE entity_type=?1 AND entity_id=?2",
            )?;
            let rows = statement
                .query_map(params![entity_type.as_str(), entity_id], |row| row.get(0))?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
    }

    /// A field's working value: the surviving value with the greatest
    /// `(lamport, device, counter)`. Lowercase hex of equal-length device
    /// ids orders exactly like the bytes, so SQL can rank them directly.
    pub fn resolve_field_winner(
        &self,
        entity_type: EntityType,
        entity_id: &str,
        field: &str,
    ) -> DbResult<Option<Value>> {
        if is_portable_meeting_summary_field(entity_type.as_str(), entity_id, field) {
            return self.with_connection(meeting_summary_winner);
        }
        if entity_type == EntityType::ConversationSnooze && field == "schedule" {
            return self
                .with_connection(|connection| conversation_snooze_winner(connection, entity_id));
        }
        let winner: Option<Option<String>> = self.with_connection(|connection| {
            Ok(connection
                .query_row(
                    "SELECT value FROM sync_values WHERE entity_type=?1 AND entity_id=?2 AND field=?3
                     ORDER BY CASE WHEN ?4 THEN value IS NOT NULL AND value <> 'null' ELSE 0 END DESC,
                              lamport DESC, device_id DESC, counter DESC LIMIT 1",
                    params![entity_type.as_str(), entity_id, field, is_clearable_text_field(entity_type.as_str(), field)],
                    |row| row.get(0),
                )
                .optional()?)
        })?;
        match winner {
            None => Ok(None),
            Some(None) => Ok(Some(Value::Null)),
            Some(Some(json)) => serde_json::from_str(&json)
                .map(Some)
                .map_err(serialization_error),
        }
    }

    /// Every field currently in conflict: more than one surviving value, and
    /// the values differ. Concurrent writes that agree on the value leave
    /// nothing to choose between, so they aren't reported; the next write to
    /// the field collapses them as usual. See
    /// [`Self::resolve_frontier_conflict`].
    pub fn list_frontier_conflicts(&self) -> Result<Vec<FrontierConflict>, String> {
        self.with_connection(|connection| {
            let keys: Vec<(String, String, String)> = {
                let mut statement = connection.prepare(
                    "SELECT entity_type, entity_id, field FROM sync_values
                     GROUP BY entity_type, entity_id, field HAVING COUNT(*) > 1",
                )?;
                let rows = statement
                    .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?
                    .collect::<Result<Vec<_>, _>>()?;
                rows
            };
            let mut conflicts = Vec::with_capacity(keys.len());
            for (entity_type, entity_id, field) in keys {
                if entity_type == EntityType::MailAccount.as_str()
                    && super::imap::label_replica::is_imap_label_field(&field)
                {
                    continue;
                }
                let candidates: Vec<(String, i64, Option<String>)> = {
                    let mut statement = connection.prepare(
                        "SELECT device_id, counter, value FROM sync_values WHERE entity_type=?1 AND entity_id=?2 AND field=?3
                         ORDER BY device_id, counter",
                    )?;
                    let rows = statement
                        .query_map(params![entity_type, entity_id, field], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?
                        .collect::<Result<Vec<_>, _>>()?;
                    rows
                };
                let mut resolved = Vec::with_capacity(candidates.len());
                for (device_id, counter, value) in candidates {
                    resolved.push(FrontierConflictCandidate {
                        operation_id: format!("{device_id}:{counter}"),
                        device_id,
                        value: value.map(|json| serde_json::from_str(&json)).transpose().map_err(serialization_error)?,
                    });
                }
                if is_portable_meeting_summary_field(&entity_type, &entity_id, &field) {
                    let mut seen = BTreeSet::new();
                    resolved.retain(|candidate| {
                        candidate.value.as_ref().is_some_and(|value| {
                            is_meeting_summary_choice(value) && seen.insert(value.to_string())
                        })
                    });
                }
                if is_clearable_text_field(&entity_type, &field) {
                    resolved.retain(|candidate| candidate.value.as_ref().is_some_and(|value| !value.is_null()));
                }
                let Some(first) = resolved.first() else { continue };
                if resolved.iter().all(|candidate| {
                    same_frontier_value(
                        entity_type.as_str(),
                        &field,
                        &candidate.value,
                        &first.value,
                    )
                }) {
                    continue;
                }
                conflicts.push(FrontierConflict { entity_type, entity_id, field, candidates: resolved });
            }
            Ok(conflicts)
        })
        .map_err(String::from)
    }

    /// Resolves a field conflict: an ordinary local write of the chosen
    /// candidate's value, which replaces every value the field holds.
    /// `chosen_operation_id` is a candidate's `operation_id`
    /// (`"<device>:<counter>"`) from [`Self::list_frontier_conflicts`].
    pub fn resolve_frontier_conflict(
        &self,
        entity_type: EntityType,
        entity_id: &str,
        field: &str,
        chosen_operation_id: &str,
    ) -> DbResult<()> {
        if entity_type == EntityType::MailAccount
            && super::imap::label_replica::is_imap_label_field(field)
        {
            return Err(DatabaseError::invalid(
                "Editing device and IMAP label bindings cannot be resolved as account preferences.",
            ));
        }
        let (device_id, counter) = chosen_operation_id
            .split_once(':')
            .and_then(|(device, counter)| Some((device.to_string(), counter.parse::<i64>().ok()?)))
            .ok_or_else(|| DatabaseError::invalid("That conflict choice is invalid"))?;
        let stored: Option<String> = self
            .with_connection(|connection| {
                Ok(connection.query_row(
                    "SELECT value FROM sync_values WHERE entity_type=?1 AND entity_id=?2 AND field=?3 AND device_id=?4 AND counter=?5",
                    params![entity_type.as_str(), entity_id, field, device_id, counter],
                    |row| row.get(0),
                )?)
            })
            .map_err(|_| DatabaseError::invalid("That conflict was already resolved elsewhere"))?;
        let mut payload = serde_json::Map::new();
        if let Some(json) = stored {
            payload.insert(
                field.to_string(),
                serde_json::from_str(&json).map_err(serialization_error)?,
            );
        }
        if is_portable_meeting_summary_field(entity_type.as_str(), entity_id, field)
            && !payload.get(field).is_some_and(is_meeting_summary_choice)
        {
            return Err(DatabaseError::invalid("That conflict choice is invalid"));
        }
        if is_clearable_text_field(entity_type.as_str(), field)
            && payload.get(field).is_none_or(Value::is_null)
        {
            return Err(DatabaseError::invalid("That conflict choice is invalid"));
        }
        self.record_replicated_write(
            entity_type,
            entity_id,
            &BTreeSet::from([field.to_string()]),
            &Value::Object(payload),
        )?;
        // The chosen value may not be the one this device was showing, so
        // apply the entity's settled values here too, as a merge would.
        self.materialize_touched_entities(&[(entity_type, entity_id.to_string())])
            .map(|_| ())
            .map_err(DatabaseError::Corrupt)
    }

    /// Whether the replica changed since the last sealed snapshot, that
    /// snapshot's sequence, and the epoch it was sealed under.
    pub fn local_state_status(&self) -> DbResult<(bool, u64, Option<u32>)> {
        self.with_transaction(|tx| {
            tx.execute("INSERT OR IGNORE INTO sync_local_state(id) VALUES (1)", [])?;
            let (dirty, state_sequence, sealed_epoch): (bool, i64, Option<u32>) = tx.query_row(
                "SELECT dirty, state_sequence, sealed_epoch FROM sync_local_state WHERE id=1",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )?;
            Ok((
                dirty,
                i64_to_clock(state_sequence, "state sequence")?,
                sealed_epoch,
            ))
        })
    }
}

// Unset values from older devices yield to text, including explicit clears.
fn is_clearable_text_field(entity_type: &str, field: &str) -> bool {
    (entity_type == EntityType::Contact.as_str() && field == "location")
        || (entity_type == EntityType::MailAccount.as_str() && field == "displayName")
}

fn is_portable_meeting_summary_field(entity_type: &str, entity_id: &str, field: &str) -> bool {
    entity_type == EntityType::Preferences.as_str()
        && entity_id == "portable"
        && field == MEETING_SUMMARY_INSTRUCTIONS
}

fn snooze_schedule_until(value: &Value) -> Option<chrono::DateTime<chrono::Utc>> {
    let until = value.get("until")?.as_str()?;
    chrono::DateTime::parse_from_rfc3339(until)
        .ok()
        .map(|date| date.with_timezone(&chrono::Utc))
}

fn snooze_state_rank(value: &Value) -> Option<u8> {
    match value.get("state")?.as_str()? {
        "active" => Some(0),
        "returned" => Some(1),
        "cancelled" => Some(2),
        _ => None,
    }
}

fn conversation_snooze_winner(
    connection: &rusqlite::Connection,
    entity_id: &str,
) -> DbResult<Option<Value>> {
    let mut statement = connection.prepare(
        "SELECT value FROM sync_values
         WHERE entity_type='conversation_snooze' AND entity_id=?1 AND field='schedule'
         ORDER BY lamport DESC, device_id DESC, counter DESC",
    )?;
    let rows = statement
        .query_map([entity_id], |row| row.get::<_, Option<String>>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    if rows.is_empty() {
        return Ok(None);
    }
    let parsed: Vec<Option<Value>> = rows
        .into_iter()
        .map(|raw| {
            raw.map(|json| serde_json::from_str(&json))
                .transpose()
                .map_err(serialization_error)
        })
        .collect::<DbResult<_>>()?;
    let first = &parsed[0];
    let first_until = first.as_ref().and_then(snooze_schedule_until);
    if let Some(target_until) = first_until {
        let same_schedule = parsed.iter().all(|value| {
            value.as_ref().is_some_and(|v| {
                snooze_schedule_until(v) == Some(target_until) && snooze_state_rank(v).is_some()
            })
        });
        if same_schedule {
            let mut best = first.as_ref();
            let mut best_rank = best.and_then(snooze_state_rank).unwrap_or(0);
            for candidate in parsed.iter().skip(1) {
                if let Some(val) = candidate.as_ref() {
                    let rank = snooze_state_rank(val).unwrap_or(0);
                    if rank > best_rank {
                        best_rank = rank;
                        best = Some(val);
                    }
                }
            }
            return Ok(best.cloned());
        }
    }
    Ok(first.clone())
}

/// Both `None` (from older/partial writes or CBOR-decoded null on the wire)
/// and `Some(Value::Null)` (from local JSON writes) represent an unset/null
/// field value and render identically as `null` in the UI, so two concurrent
/// null/unset values must not be reported as a conflict. `None` vs a non-null
/// value still reports a conflict. Keeping this check in `same_frontier_value`
/// also clears any pre-existing `NULL` vs `"null"` rows in upgraded databases.
fn same_frontier_value(
    entity_type: &str,
    field: &str,
    left: &Option<Value>,
    right: &Option<Value>,
) -> bool {
    // Nothing a person would choose between: any device's sealed copy of a
    // note's file is as good as another's, and a note's creation time
    // differs only when two devices imported it from files with different
    // modification times. The working value stands.
    if entity_type == EntityType::NoteAttachment.as_str()
        || entity_type == EntityType::TaskAttachment.as_str()
        || (entity_type == EntityType::Note.as_str() && field == "createdAt")
    {
        return true;
    }
    if entity_type == EntityType::ConversationSnooze.as_str() && field == "schedule" {
        if let (Some(l), Some(r)) = (left.as_ref(), right.as_ref()) {
            if let (Some(until_l), Some(until_r), Some(_), Some(_)) = (
                snooze_schedule_until(l),
                snooze_schedule_until(r),
                snooze_state_rank(l),
                snooze_state_rank(r),
            ) {
                if until_l == until_r {
                    return true;
                }
            }
        }
    }
    if left.as_ref().is_none_or(Value::is_null) && right.as_ref().is_none_or(Value::is_null) {
        return true;
    }
    left == right
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn record_replicated_write_rejects_oversized_ids_fields_and_values_without_mutating_state() {
        let db = Database::open_memory();
        db.set_beta_features_enabled(true).unwrap();

        let bad_id = "i".repeat(limits::MAX_ENTITY_ID_BYTES + 1);
        assert!(matches!(
            db.record_replicated_write(
                EntityType::Snippet,
                "",
                &BTreeSet::from(["name".to_string()]),
                &json!({"name": "ok"}),
            ),
            Err(DatabaseError::Validation(_))
        ));
        assert!(matches!(
            db.record_replicated_write(
                EntityType::Snippet,
                &bad_id,
                &BTreeSet::from(["name".to_string()]),
                &json!({"name": "ok"}),
            ),
            Err(DatabaseError::Validation(_))
        ));

        let bad_field = "f".repeat(limits::MAX_FIELD_NAME_BYTES + 1);
        assert!(matches!(
            db.record_replicated_write(
                EntityType::Snippet,
                "s1",
                &BTreeSet::from([bad_field.clone()]),
                &json!({ (bad_field): "ok" }),
            ),
            Err(DatabaseError::Validation(_))
        ));

        let emoji_over = "😀".repeat(30_000);
        assert!(matches!(
            db.record_replicated_write(
                EntityType::Snippet,
                "s1",
                &BTreeSet::from(["name".to_string(), "body".to_string()]),
                &json!({"name": "big", "body": emoji_over}),
            ),
            Err(DatabaseError::Validation(_))
        ));

        let state = db.load_replica_state().unwrap();
        assert!(state.fields().is_empty());
        assert!(state.context().is_empty());
        let local_state_rows: i64 = db
            .test_connection()
            .unwrap()
            .query_row("SELECT COUNT(*) FROM sync_local_state", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(local_state_rows, 0);

        // A valid write still records cleanly afterward.
        db.record_replicated_write(
            EntityType::Snippet,
            "s1",
            &BTreeSet::from(["name".to_string(), "body".to_string()]),
            &json!({"name": "ok", "body": "hello"}),
        )
        .unwrap();
        assert_eq!(
            db.resolve_field_winner(EntityType::Snippet, "s1", "body")
                .unwrap(),
            Some(json!("hello"))
        );
    }

    #[test]
    fn logical_clock_boundaries_saturate_lamport_and_refuse_overflow() {
        let db = Database::open_memory();
        db.set_beta_features_enabled(true).unwrap();
        db.record_replicated_write(
            EntityType::Snippet,
            "s1",
            &BTreeSet::from(["name".to_string()]),
            &json!({"name": "local"}),
        )
        .unwrap();

        let peer = [0xabu8; 16];
        let key = FieldKey {
            entity_type: EntityType::Snippet,
            entity_id: "s1".to_string(),
            field: "name".to_string(),
        };

        // Direct merge with counter or lamport above MAX_LOGICAL_CLOCK is
        // refused cleanly without mutating SQLite.
        let bad_counter = ReplicaState::from_parts(
            BTreeMap::from([(peer, limits::MAX_LOGICAL_CLOCK + 1)]),
            [(
                key.clone(),
                vec![StateValue {
                    dot: Dot {
                        device_id: peer,
                        counter: limits::MAX_LOGICAL_CLOCK + 1,
                    },
                    lamport: 1,
                    value: Some(json!("bad")),
                }],
            )],
        )
        .unwrap();
        assert!(matches!(
            db.merge_replica_state(&bad_counter),
            Err(DatabaseError::Validation(_))
        ));
        assert!(!db
            .load_replica_state()
            .unwrap()
            .context()
            .contains_key(&peer));

        let bad_lamport = ReplicaState::from_parts(
            BTreeMap::from([(peer, 1)]),
            [(
                key.clone(),
                vec![StateValue {
                    dot: Dot {
                        device_id: peer,
                        counter: 1,
                    },
                    lamport: u64::MAX,
                    value: Some(json!("bad")),
                }],
            )],
        )
        .unwrap();
        assert!(matches!(
            db.merge_replica_state(&bad_lamport),
            Err(DatabaseError::Validation(_))
        ));
        assert!(!db
            .load_replica_state()
            .unwrap()
            .context()
            .contains_key(&peer));

        // Merging a peer value at lamport = i64::MAX saturates local lamport
        // instead of overflowing SQLite INTEGER to REAL, and snapshots still validate.
        let max_lamport = ReplicaState::from_parts(
            BTreeMap::from([(peer, 1)]),
            [(
                key.clone(),
                vec![StateValue {
                    dot: Dot {
                        device_id: peer,
                        counter: 1,
                    },
                    lamport: limits::MAX_LOGICAL_CLOCK,
                    value: Some(json!("from-peer")),
                }],
            )],
        )
        .unwrap();
        db.merge_replica_state(&max_lamport).unwrap();

        db.record_replicated_write(
            EntityType::Snippet,
            "s1",
            &BTreeSet::from(["name".to_string()]),
            &json!({"name": "resolved"}),
        )
        .unwrap();
        let (lamport_type, lamport_val): (String, i64) = db
            .test_connection()
            .unwrap()
            .query_row(
                "SELECT typeof(lamport), lamport FROM sync_spaces WHERE id=?1",
                params![crate::replicated_sync::SPACE_ID],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!(lamport_type, "integer");
        assert_eq!(lamport_val, i64::MAX);
        let (snapshot, _) = db
            .take_local_snapshot(EnvelopeDeviceId::from_bytes([1u8; 16]), 1, 0)
            .unwrap();
        threestrands_sync_envelope::validate_snapshot(&snapshot).unwrap();
        assert_eq!(
            db.resolve_field_winner(EntityType::Snippet, "s1", "name")
                .unwrap(),
            Some(json!("resolved"))
        );

        // Local counter at MAX_LOGICAL_CLOCK refuses further writes cleanly.
        db.test_connection()
            .unwrap()
            .execute(
                "UPDATE sync_context SET counter=?1 WHERE device_id IN (SELECT device_id FROM sync_devices WHERE is_self=1)",
                params![i64::MAX],
            )
            .unwrap();
        assert!(matches!(
            db.record_replicated_write(
                EntityType::Snippet,
                "s1",
                &BTreeSet::from(["name".to_string()]),
                &json!({"name": "overflow"}),
            ),
            Err(DatabaseError::Corrupt(_))
        ));

        // record_merged_state refuses state_sequence above MAX_LOGICAL_CLOCK.
        assert!(matches!(
            db.record_merged_state(&encode_id(&peer), limits::MAX_LOGICAL_CLOCK + 1),
            Err(DatabaseError::Validation(_))
        ));
    }
}
