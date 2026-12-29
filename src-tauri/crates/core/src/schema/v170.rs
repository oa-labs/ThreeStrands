//! Reproject existing conflicts whose unset value may have won under the
//! previous Replicated Sync policy.

use super::error;

pub(super) fn to_v170(tx: &rusqlite::Transaction) -> Result<(), String> {
    tx.execute(
        "INSERT OR IGNORE INTO pending_entity_materializations(entity_type, entity_id, reason, updated_at)
         SELECT entity_type, entity_id, 'Reapply replicated text with unset values', ?1
         FROM sync_values
         WHERE (entity_type = 'contact' AND field = 'location')
            OR (entity_type = 'mail_account' AND field = 'displayName')
         GROUP BY entity_type, entity_id
         HAVING SUM(value IS NULL OR value = 'null') > 0
            AND SUM(value IS NOT NULL AND value <> 'null') > 0",
        [chrono::Utc::now().to_rfc3339()],
    )
    .map_err(error)?;
    Ok(())
}
