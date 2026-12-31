//! Protocol 6 hybrid Ed25519 + ML-DSA-65 signatures and v2 org channel columns.
//!
//! Adds the mandatory ML-DSA-65 public-key columns for Replicated Sync
//! (Protocol 6) and the nullable pinned ML-DSA-65 verifying-key hash columns
//! for Tier-2 organization channels (preserving existing v1 subscriptions and
//! managed channels untouched).
//!
//! A Protocol 5 sync group carries no ML-DSA-65 device or recovery keys, so an
//! enrolled device leaves it cleanly on upgrade (matching `to_v145` and
//! `Database::leave_sync_space`, including `task_attachment_objects` and
//! `task_attachments`): local data, connectors, and the beta toggle stay, the
//! user is told once, and the sync loop forgets the old keys (including
//! `device-mldsa-seed`) via `sync_pending_keychain_cleanup`.

use chrono::Utc;

use super::error;

pub(super) fn to_v172(tx: &rusqlite::Transaction) -> Result<(), String> {
    for (table, column, definition) in [
        ("sync_devices", "mldsa_public", "BLOB"),
        ("sync_spaces", "recovery_mldsa_public", "BLOB"),
        (
            "replicated_sync_enrollment_requests",
            "mldsa_public",
            "BLOB",
        ),
        (
            "replicated_sync_invitation_redemptions",
            "mldsa_public",
            "BLOB",
        ),
        ("replicated_sync_invitations", "invite_mldsa_public", "BLOB"),
        ("org_subscriptions", "mldsa_verify_key_hash_hex", "TEXT"),
        (
            "org_subscriptions",
            "pending_mldsa_verify_key_hash_hex",
            "TEXT",
        ),
        ("managed_org_channels", "mldsa_verify_key_hash_hex", "TEXT"),
    ] {
        let exists: bool = tx
            .query_row(
                &format!(
                    "SELECT EXISTS(SELECT 1 FROM pragma_table_info('{table}') WHERE name='{column}')"
                ),
                [],
                |row| row.get(0),
            )
            .map_err(error)?;
        if !exists {
            tx.execute_batch(&format!(
                "ALTER TABLE {table} ADD COLUMN {column} {definition};"
            ))
            .map_err(error)?;
        }
    }
    let was_enrolled: bool = tx
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM sync_epoch_history)",
            [],
            |row| row.get(0),
        )
        .map_err(error)?;
    if !was_enrolled {
        // A request to join a protocol 5 group can never complete now.
        tx.execute("DELETE FROM replicated_sync_enrollment_requests", [])
            .map_err(error)?;
        return Ok(());
    }
    let highest_epoch: i64 = tx
        .query_row(
            "SELECT MAX(COALESCE((SELECT MAX(key_epoch) FROM sync_epoch_history), 0),
                        COALESCE((SELECT MAX(active_epoch) FROM sync_spaces), 0))",
            [],
            |row| row.get(0),
        )
        .map_err(error)?;
    tx.execute(
        "INSERT OR REPLACE INTO sync_pending_keychain_cleanup(id, highest_epoch) VALUES (1, ?1)",
        [highest_epoch],
    )
    .map_err(error)?;
    tx.execute(
        "INSERT OR IGNORE INTO sync_notices(kind, created_at) VALUES ('protocol_reset', ?1)",
        [Utc::now().to_rfc3339()],
    )
    .map_err(error)?;
    tx.execute_batch(
        "DELETE FROM scheduled_send_summaries;
         DELETE FROM sync_deliveries;
         DELETE FROM sync_values;
         DELETE FROM sync_context;
         DELETE FROM sync_objects;
         DELETE FROM sync_epoch_history;
         DELETE FROM replicated_sync_enrollment_requests;
         DELETE FROM replicated_sync_invitation_redemptions;
         DELETE FROM replicated_sync_invitations;
         DELETE FROM sync_control_objects_seen;
         DELETE FROM sync_device_labels;
         DELETE FROM sync_devices;
         DELETE FROM sync_remote_states;
         DELETE FROM sync_local_state;
         DELETE FROM sync_retired_objects;
         DELETE FROM sync_head_publications;
         DELETE FROM note_attachment_objects;
         DELETE FROM note_attachments WHERE id NOT IN (SELECT id FROM note_attachment_data);
         UPDATE note_attachments SET sealed_by=NULL, index_cid=NULL,
             fetch_attempts=0, fetch_after=NULL, fetch_error=NULL;
         DELETE FROM task_attachment_objects;
         DELETE FROM task_attachments WHERE id NOT IN (SELECT id FROM task_attachment_data);
         UPDATE task_attachments SET sealed_by=NULL, index_cid=NULL,
             fetch_attempts=0, fetch_after=NULL, fetch_error=NULL;
         UPDATE sync_spaces SET active_epoch=0, lamport=0, recovery_public_key=NULL,
             recovery_x25519_public=NULL, recovery_mlkem_public=NULL,
             recovery_mldsa_public=NULL, last_error=NULL;",
    )
    .map_err(error)?;
    Ok(())
}
