//! Device-local records for expiring attachment share links and the
//! sharing privacy check. Nothing here replicates or transfers with
//! settings: another device cannot see or stop these links.
//!
//! Timestamps are RFC 3339 UTC strings in one fixed format (see
//! `attachment_sharing`), so text comparison in SQL is chronological.

use rusqlite::{params, OptionalExtension, Row};

use super::{Database, DatabaseError, DbResult};

/// Where a shared copy came from. Mail attachments share today; note
/// attachments are reserved so they can share through the same rows later.
pub(crate) const SOURCE_KIND_MAIL_ATTACHMENT: &str = "mail_attachment";
pub(crate) const SOURCE_KIND_NOTE_ATTACHMENT: &str = "note_attachment";

/// One uploaded copy behind every link issued for it. `expires_at` is the
/// latest expiry of any link issued, so cleanup can delete the copy only
/// once every link to it has stopped working.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SharedAttachmentLink {
    pub id: String,
    pub object_key: String,
    pub filename: String,
    pub size: i64,
    pub source_kind: String,
    pub source_message_id: Option<String>,
    pub source_attachment_id: Option<String>,
    pub source_note_attachment_id: Option<String>,
    pub created_at: String,
    pub expires_at: String,
    pub deleted_at: Option<String>,
}

impl SharedAttachmentLink {
    fn validate(&self) -> DbResult<()> {
        let invalid = |message: &str| DatabaseError::invalid(message.to_string());
        if self.id.trim().is_empty() || self.object_key.trim().is_empty() {
            return Err(invalid("A shared link needs an id and an object key."));
        }
        if self.filename.trim().is_empty() {
            return Err(invalid("A shared link needs a file name."));
        }
        if self.size < 0 {
            return Err(invalid("A shared link size cannot be negative."));
        }
        let source_ok = match self.source_kind.as_str() {
            SOURCE_KIND_MAIL_ATTACHMENT => {
                self.source_message_id
                    .as_deref()
                    .is_some_and(|v| !v.trim().is_empty())
                    && self
                        .source_attachment_id
                        .as_deref()
                        .is_some_and(|v| !v.trim().is_empty())
            }
            SOURCE_KIND_NOTE_ATTACHMENT => self
                .source_note_attachment_id
                .as_deref()
                .is_some_and(|v| !v.trim().is_empty()),
            _ => false,
        };
        if !source_ok {
            return Err(invalid("A shared link needs a valid source."));
        }
        if self.created_at.trim().is_empty() || self.expires_at.trim().is_empty() {
            return Err(invalid("A shared link needs creation and expiry times."));
        }
        Ok(())
    }
}

/// The stored result of the sharing privacy check for one destination and
/// credential pair. A record only counts while all three tied values
/// match the current destination and credentials; `attachment_sharing`
/// derives readiness from that, and saving a changed destination or
/// credentials clears the row outright.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PrivacyCheckRecord {
    pub destination_json: String,
    pub credential_id: String,
    pub credential_fingerprint: String,
    pub state: String,
    pub message: Option<String>,
    pub checked_at: String,
    /// For a ready result, whether links leave the download name out
    /// (`"stored"`) or carry it (`"in_link"`); `None` for a failed
    /// result, or a ready one recorded before this was checked.
    pub link_download_name: Option<String>,
}

pub(crate) const PRIVACY_STATE_READY: &str = "ready";
pub(crate) const PRIVACY_STATE_FAILED: &str = "failed";
/// Values of `PrivacyCheckRecord::link_download_name`; they match
/// `s3_transport::LinkDownloadName::as_str`.
pub(crate) const LINK_NAME_STORED: &str = "stored";
pub(crate) const LINK_NAME_IN_LINK: &str = "in_link";

impl PrivacyCheckRecord {
    pub(crate) fn matches(
        &self,
        destination_json: &str,
        credential_id: &str,
        credential_fingerprint: &str,
    ) -> bool {
        self.destination_json == destination_json
            && self.credential_id == credential_id
            && self.credential_fingerprint == credential_fingerprint
    }
}

const LINK_COLUMNS: &str = "id, object_key, filename, size, source_kind, \
     source_message_id, source_attachment_id, source_note_attachment_id, \
     created_at, expires_at, deleted_at";

fn row_to_link(row: &Row<'_>) -> rusqlite::Result<SharedAttachmentLink> {
    Ok(SharedAttachmentLink {
        id: row.get(0)?,
        object_key: row.get(1)?,
        filename: row.get(2)?,
        size: row.get(3)?,
        source_kind: row.get(4)?,
        source_message_id: row.get(5)?,
        source_attachment_id: row.get(6)?,
        source_note_attachment_id: row.get(7)?,
        created_at: row.get(8)?,
        expires_at: row.get(9)?,
        deleted_at: row.get(10)?,
    })
}

impl Database {
    pub(crate) fn insert_shared_link(&self, link: &SharedAttachmentLink) -> DbResult<()> {
        link.validate()?;
        self.with_connection(|connection| {
            connection.execute(
                "INSERT INTO shared_attachment_links(id, object_key, filename, size, \
                 source_kind, source_message_id, source_attachment_id, \
                 source_note_attachment_id, created_at, expires_at, deleted_at) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
                params![
                    link.id,
                    link.object_key,
                    link.filename,
                    link.size,
                    link.source_kind,
                    link.source_message_id,
                    link.source_attachment_id,
                    link.source_note_attachment_id,
                    link.created_at,
                    link.expires_at,
                    link.deleted_at,
                ],
            )?;
            Ok(())
        })
    }

    pub(crate) fn shared_link(&self, id: &str) -> DbResult<Option<SharedAttachmentLink>> {
        self.with_connection(|connection| {
            Ok(connection
                .query_row(
                    &format!("SELECT {LINK_COLUMNS} FROM shared_attachment_links WHERE id = ?1"),
                    [id],
                    row_to_link,
                )
                .optional()?)
        })
    }

    /// The still-stored copy for one mail attachment, if any. A second
    /// share of the same attachment reuses this copy instead of uploading
    /// again.
    pub(crate) fn stored_shared_link_for_mail_attachment(
        &self,
        message_id: &str,
        attachment_id: &str,
    ) -> DbResult<Option<SharedAttachmentLink>> {
        self.with_connection(|connection| {
            Ok(connection
                .query_row(
                    &format!(
                        "SELECT {LINK_COLUMNS} FROM shared_attachment_links \
                         WHERE source_kind = ?1 AND source_message_id = ?2 \
                           AND source_attachment_id = ?3 AND deleted_at IS NULL \
                         ORDER BY created_at DESC, id DESC LIMIT 1"
                    ),
                    params![SOURCE_KIND_MAIL_ATTACHMENT, message_id, attachment_id],
                    row_to_link,
                )
                .optional()?)
        })
    }

    /// Rows to show in the Shared Links list: everything still stored,
    /// plus copies deleted at or after `retained_after` (30 days), newest
    /// first. No URLs: the list copies a fresh link on demand instead.
    pub(crate) fn list_shared_links(
        &self,
        retained_after: &str,
    ) -> DbResult<Vec<SharedAttachmentLink>> {
        self.with_connection(|connection| {
            let mut statement = connection.prepare(&format!(
                "SELECT {LINK_COLUMNS} FROM shared_attachment_links \
                 WHERE deleted_at IS NULL OR deleted_at >= ?1 \
                 ORDER BY created_at DESC, id DESC"
            ))?;
            let rows = statement.query_map([retained_after], row_to_link)?;
            Ok(rows.collect::<Result<Vec<_>, _>>()?)
        })
    }

    /// Stored copies whose latest issued link has expired. Cleanup
    /// deletes each object and marks the row; a failed delete leaves the
    /// row here for the next run.
    pub(crate) fn expired_shared_links(&self, now: &str) -> DbResult<Vec<SharedAttachmentLink>> {
        self.with_connection(|connection| {
            let mut statement = connection.prepare(&format!(
                "SELECT {LINK_COLUMNS} FROM shared_attachment_links \
                 WHERE deleted_at IS NULL AND expires_at <= ?1 \
                 ORDER BY expires_at, id"
            ))?;
            let rows = statement.query_map([now], row_to_link)?;
            Ok(rows.collect::<Result<Vec<_>, _>>()?)
        })
    }

    /// Every shared file that still has a copy in storage, oldest first.
    /// Changing the publishing destination stops these through the old
    /// destination before switching: their keys belong to it, so another
    /// one could never delete them.
    pub(crate) fn stored_shared_links(&self) -> DbResult<Vec<SharedAttachmentLink>> {
        self.with_connection(|connection| {
            let mut statement = connection.prepare(&format!(
                "SELECT {LINK_COLUMNS} FROM shared_attachment_links \
                 WHERE deleted_at IS NULL ORDER BY created_at, id"
            ))?;
            let rows = statement.query_map([], row_to_link)?;
            Ok(rows.collect::<Result<Vec<_>, _>>()?)
        })
    }

    /// Whether any shared file still has a copy in storage. Changing the
    /// publishing destination waits for these: their keys belong to the
    /// current destination, so another one could never delete them.
    pub(crate) fn has_stored_shared_links(&self) -> DbResult<bool> {
        self.with_connection(|connection| {
            Ok(connection.query_row(
                "SELECT EXISTS(SELECT 1 FROM shared_attachment_links WHERE deleted_at IS NULL)",
                [],
                |row| row.get(0),
            )?)
        })
    }

    /// Records that the stored copy is gone. Returns whether a live row
    /// was changed; already-deleted rows stay as they are.
    pub(crate) fn mark_shared_link_deleted(&self, id: &str, deleted_at: &str) -> DbResult<bool> {
        self.with_connection(|connection| {
            let changed = connection.execute(
                "UPDATE shared_attachment_links SET deleted_at = ?2 \
                 WHERE id = ?1 AND deleted_at IS NULL",
                params![id, deleted_at],
            )?;
            Ok(changed > 0)
        })
    }

    /// Raises the stored expiry to `expires_at` when a newly issued link
    /// outlives it, so cleanup waits for the longest-lived link.
    pub(crate) fn raise_shared_link_expiry(&self, id: &str, expires_at: &str) -> DbResult<()> {
        self.with_connection(|connection| {
            connection.execute(
                "UPDATE shared_attachment_links SET expires_at = ?2 \
                 WHERE id = ?1 AND expires_at < ?2",
                params![id, expires_at],
            )?;
            Ok(())
        })
    }

    /// Drops rows deleted before `deleted_before` (30 days ago). Returns
    /// how many rows were purged.
    pub(crate) fn purge_shared_links_deleted_before(
        &self,
        deleted_before: &str,
    ) -> DbResult<usize> {
        self.with_connection(|connection| {
            let purged = connection.execute(
                "DELETE FROM shared_attachment_links \
                 WHERE deleted_at IS NOT NULL AND deleted_at < ?1",
                [deleted_before],
            )?;
            Ok(purged)
        })
    }

    pub(crate) fn shared_link_privacy_check(&self) -> DbResult<Option<PrivacyCheckRecord>> {
        self.with_connection(|connection| {
            Ok(connection
                .query_row(
                    "SELECT destination_json, credential_id, credential_fingerprint, \
                     state, message, checked_at, link_download_name \
                     FROM attachment_sharing_privacy WHERE id = 1",
                    [],
                    |row| {
                        Ok(PrivacyCheckRecord {
                            destination_json: row.get(0)?,
                            credential_id: row.get(1)?,
                            credential_fingerprint: row.get(2)?,
                            state: row.get(3)?,
                            message: row.get(4)?,
                            checked_at: row.get(5)?,
                            link_download_name: row.get(6)?,
                        })
                    },
                )
                .optional()?)
        })
    }

    pub(crate) fn store_shared_link_privacy_check(
        &self,
        record: &PrivacyCheckRecord,
    ) -> DbResult<()> {
        if record.destination_json.trim().is_empty()
            || record.credential_id.trim().is_empty()
            || record.credential_fingerprint.trim().is_empty()
            || record.checked_at.trim().is_empty()
        {
            return Err(DatabaseError::invalid(
                "A privacy check result needs its destination and credentials.",
            ));
        }
        if record.state != PRIVACY_STATE_READY && record.state != PRIVACY_STATE_FAILED {
            return Err(DatabaseError::invalid("Invalid privacy check state."));
        }
        if record
            .link_download_name
            .as_deref()
            .is_some_and(|name| name != LINK_NAME_STORED && name != LINK_NAME_IN_LINK)
        {
            return Err(DatabaseError::invalid("Invalid share link download name."));
        }
        self.with_connection(|connection| {
            connection.execute(
                "INSERT INTO attachment_sharing_privacy(id, destination_json, \
                 credential_id, credential_fingerprint, state, message, checked_at, \
                 link_download_name) \
                 VALUES (1, ?1, ?2, ?3, ?4, ?5, ?6, ?7) \
                 ON CONFLICT(id) DO UPDATE SET \
                     destination_json = excluded.destination_json, \
                     credential_id = excluded.credential_id, \
                     credential_fingerprint = excluded.credential_fingerprint, \
                     state = excluded.state, \
                     message = excluded.message, \
                     checked_at = excluded.checked_at, \
                     link_download_name = excluded.link_download_name",
                params![
                    record.destination_json,
                    record.credential_id,
                    record.credential_fingerprint,
                    record.state,
                    record.message,
                    record.checked_at,
                    record.link_download_name,
                ],
            )?;
            Ok(())
        })
    }

    pub(crate) fn clear_shared_link_privacy_check(&self) -> DbResult<()> {
        self.with_connection(|connection| {
            connection.execute("DELETE FROM attachment_sharing_privacy WHERE id = 1", [])?;
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn link(id: &str, message_id: &str, attachment_id: &str) -> SharedAttachmentLink {
        SharedAttachmentLink {
            id: id.to_string(),
            object_key: format!("notes-shared-files/{id}"),
            filename: "report.pdf".to_string(),
            size: 42,
            source_kind: SOURCE_KIND_MAIL_ATTACHMENT.to_string(),
            source_message_id: Some(message_id.to_string()),
            source_attachment_id: Some(attachment_id.to_string()),
            source_note_attachment_id: None,
            created_at: "2026-01-01T00:00:00Z".to_string(),
            expires_at: "2026-01-04T00:00:00Z".to_string(),
            deleted_at: None,
        }
    }

    #[test]
    fn stored_copy_lookup_finds_only_live_rows_for_the_source() {
        let database = Database::open_memory();
        let mut first = link("id-1", "m1", "a1");
        first.created_at = "2026-01-01T00:00:00Z".to_string();
        let mut second = link("id-2", "m1", "a1");
        second.created_at = "2026-01-02T00:00:00Z".to_string();
        database.insert_shared_link(&first).unwrap();
        database.insert_shared_link(&second).unwrap();
        database
            .insert_shared_link(&link("id-3", "m2", "a1"))
            .unwrap();

        // Newest live copy for the source wins.
        assert_eq!(
            database
                .stored_shared_link_for_mail_attachment("m1", "a1")
                .unwrap()
                .unwrap()
                .id,
            "id-2"
        );
        assert!(database
            .stored_shared_link_for_mail_attachment("m1", "missing")
            .unwrap()
            .is_none());

        database
            .mark_shared_link_deleted("id-2", "2026-01-03T00:00:00Z")
            .unwrap();
        assert_eq!(
            database
                .stored_shared_link_for_mail_attachment("m1", "a1")
                .unwrap()
                .unwrap()
                .id,
            "id-1"
        );
    }

    #[test]
    fn stored_copies_are_reported_until_every_one_is_deleted() {
        let database = Database::open_memory();
        assert!(!database.has_stored_shared_links().unwrap());
        assert!(database.stored_shared_links().unwrap().is_empty());
        database
            .insert_shared_link(&link("id-1", "m1", "a1"))
            .unwrap();
        assert!(database.has_stored_shared_links().unwrap());
        let stored: Vec<String> = database
            .stored_shared_links()
            .unwrap()
            .iter()
            .map(|row| row.id.clone())
            .collect();
        assert_eq!(stored, vec!["id-1"]);
        database
            .mark_shared_link_deleted("id-1", "2026-01-05T00:00:00Z")
            .unwrap();
        assert!(!database.has_stored_shared_links().unwrap());
        assert!(database.stored_shared_links().unwrap().is_empty());
    }

    #[test]
    fn invalid_sources_are_refused_at_insert() {
        let database = Database::open_memory();
        let mut no_message = link("id-1", "m1", "a1");
        no_message.source_message_id = None;
        assert!(database.insert_shared_link(&no_message).is_err());

        let mut unknown_kind = link("id-2", "m1", "a1");
        unknown_kind.source_kind = "carrier_pigeon".to_string();
        assert!(database.insert_shared_link(&unknown_kind).is_err());
    }

    #[test]
    fn expiry_raise_only_extends_and_delete_is_recorded_once() {
        let database = Database::open_memory();
        database
            .insert_shared_link(&link("id-1", "m1", "a1"))
            .unwrap();

        database
            .raise_shared_link_expiry("id-1", "2026-01-02T00:00:00Z")
            .unwrap();
        assert_eq!(
            database.shared_link("id-1").unwrap().unwrap().expires_at,
            "2026-01-04T00:00:00Z"
        );
        database
            .raise_shared_link_expiry("id-1", "2026-01-08T00:00:00Z")
            .unwrap();
        assert_eq!(
            database.shared_link("id-1").unwrap().unwrap().expires_at,
            "2026-01-08T00:00:00Z"
        );

        assert!(database
            .mark_shared_link_deleted("id-1", "2026-01-05T00:00:00Z")
            .unwrap());
        assert!(!database
            .mark_shared_link_deleted("id-1", "2026-01-06T00:00:00Z")
            .unwrap());
        assert_eq!(
            database
                .shared_link("id-1")
                .unwrap()
                .unwrap()
                .deleted_at
                .as_deref(),
            Some("2026-01-05T00:00:00Z")
        );
    }

    #[test]
    fn cleanup_queries_select_only_expired_live_rows_and_purge_old_deletions() {
        let database = Database::open_memory();
        let mut expired = link("expired", "m1", "a1");
        expired.created_at = "2026-01-01T00:00:00Z".to_string();
        expired.expires_at = "2026-01-02T00:00:00Z".to_string();
        let mut live = link("live", "m2", "a1");
        live.created_at = "2026-01-03T00:00:00Z".to_string();
        live.expires_at = "2026-02-01T00:00:00Z".to_string();
        let mut deleted = link("deleted", "m3", "a1");
        deleted.created_at = "2026-01-02T00:00:00Z".to_string();
        deleted.expires_at = "2026-01-02T00:00:00Z".to_string();
        deleted.deleted_at = Some("2025-12-01T00:00:00Z".to_string());
        database.insert_shared_link(&expired).unwrap();
        database.insert_shared_link(&live).unwrap();
        database.insert_shared_link(&deleted).unwrap();

        let due: Vec<String> = database
            .expired_shared_links("2026-01-10T00:00:00Z")
            .unwrap()
            .iter()
            .map(|row| row.id.clone())
            .collect();
        assert_eq!(due, vec!["expired"]);

        // The list keeps live rows and deletions inside the retention
        // window (deleted on or after the cutoff); a cutoff after the
        // December deletion drops it.
        let listed: Vec<String> = database
            .list_shared_links("2025-11-30T00:00:00Z")
            .unwrap()
            .iter()
            .map(|row| row.id.clone())
            .collect();
        assert_eq!(listed, vec!["live", "deleted", "expired"]);
        let listed: Vec<String> = database
            .list_shared_links("2026-01-01T00:00:00Z")
            .unwrap()
            .iter()
            .map(|row| row.id.clone())
            .collect();
        assert_eq!(listed, vec!["live", "expired"]);

        assert_eq!(
            database
                .purge_shared_links_deleted_before("2025-12-31T00:00:00Z")
                .unwrap(),
            1
        );
        assert!(database.shared_link("deleted").unwrap().is_none());
        assert!(database.shared_link("live").unwrap().is_some());
    }

    #[test]
    fn privacy_check_round_trips_matches_and_clears() {
        let database = Database::open_memory();
        let record = PrivacyCheckRecord {
            destination_json: "{\"dest\":1}".to_string(),
            credential_id: "cred-1".to_string(),
            credential_fingerprint: "fp-1".to_string(),
            state: PRIVACY_STATE_READY.to_string(),
            message: None,
            checked_at: "2026-01-01T00:00:00Z".to_string(),
            link_download_name: Some(LINK_NAME_STORED.to_string()),
        };
        assert!(database.shared_link_privacy_check().unwrap().is_none());
        database.store_shared_link_privacy_check(&record).unwrap();
        let stored = database.shared_link_privacy_check().unwrap().unwrap();
        assert_eq!(stored, record);
        assert!(stored.matches("{\"dest\":1}", "cred-1", "fp-1"));
        assert!(!stored.matches("{\"dest\":2}", "cred-1", "fp-1"));
        assert!(!stored.matches("{\"dest\":1}", "cred-2", "fp-1"));
        assert!(!stored.matches("{\"dest\":1}", "cred-1", "fp-2"));

        database.clear_shared_link_privacy_check().unwrap();
        assert!(database.shared_link_privacy_check().unwrap().is_none());

        let mut bad = record.clone();
        bad.state = "maybe".to_string();
        assert!(database.store_shared_link_privacy_check(&bad).is_err());

        let mut bad_name = record.clone();
        bad_name.link_download_name = Some("short".to_string());
        assert!(database.store_shared_link_privacy_check(&bad_name).is_err());
        assert!(database.shared_link_privacy_check().unwrap().is_none());

        // The other value, and none at all (a failed check, or a ready
        // check recorded before links could leave the name out), round-trip.
        for name in [Some(LINK_NAME_IN_LINK.to_string()), None] {
            let mut other = record.clone();
            other.link_download_name = name;
            database.store_shared_link_privacy_check(&other).unwrap();
            assert_eq!(database.shared_link_privacy_check().unwrap(), Some(other));
        }
    }
}
