//! Schema migration v160: add `draft_follow_up` proposal kind for the
//! Unanswered Sent Follow-Up Inbox Assistant.

use super::error;

pub(super) fn to_v160(tx: &rusqlite::Transaction) -> Result<(), String> {
    // SQLite cannot change a CHECK constraint in place, so rebuild the table
    // preserving all rows, constraints (including v131's `expired` state), and
    // indexes. Nothing references `inbox_agent_proposals`, so dropping it
    // cascades nowhere.
    tx.execute_batch(
        "CREATE TABLE inbox_agent_proposals_v160 (
             id TEXT PRIMARY KEY,
             agent_id TEXT NOT NULL,
             account_id TEXT NOT NULL REFERENCES accounts(email) ON DELETE CASCADE,
             thread_id TEXT NOT NULL REFERENCES threads(id) ON DELETE CASCADE,
             thread_revision TEXT NOT NULL,
             kind TEXT NOT NULL CHECK(kind IN ('archive_with_summary','archive_as_resolved','archive_as_expired','draft_reply','sender_hygiene','digest_item','draft_follow_up')),
             state TEXT NOT NULL CHECK(state IN ('pending','accepted','dismissed','superseded','expired')),
             headline TEXT NOT NULL,
             reason TEXT NOT NULL,
             payload_json TEXT NOT NULL,
             evidence_json TEXT NOT NULL,
             created_at INTEGER NOT NULL,
             updated_at INTEGER NOT NULL
         );
         INSERT INTO inbox_agent_proposals_v160(
             id, agent_id, account_id, thread_id, thread_revision, kind, state,
             headline, reason, payload_json, evidence_json, created_at, updated_at)
             SELECT id, agent_id, account_id, thread_id, thread_revision, kind, state,
                    headline, reason, payload_json, evidence_json, created_at, updated_at
             FROM inbox_agent_proposals;
         DROP TABLE inbox_agent_proposals;
         ALTER TABLE inbox_agent_proposals_v160 RENAME TO inbox_agent_proposals;
         CREATE INDEX IF NOT EXISTS inbox_agent_proposals_state ON inbox_agent_proposals(state, agent_id, created_at DESC);
         CREATE INDEX IF NOT EXISTS inbox_agent_proposals_thread ON inbox_agent_proposals(thread_id, state);
         CREATE UNIQUE INDEX IF NOT EXISTS inbox_agent_proposals_unique_active
             ON inbox_agent_proposals(agent_id, thread_id, thread_revision)
             WHERE state IN ('pending', 'dismissed', 'expired');",
    )
    .map_err(error)?;
    Ok(())
}
