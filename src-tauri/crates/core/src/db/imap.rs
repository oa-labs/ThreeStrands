//! The IMAP provider's persistent state, scoped to one account per handle:
//! the mailbox catalog and UID locations, threading and its journal, sync
//! cadence, search pins, copy intents, the body cache, and the account's
//! non-secret settings row. Only the IMAP provider reads these tables.

use std::{
    collections::{BTreeSet, HashMap},
    sync::Arc,
};

mod identity;

pub use super::imap_bodies::{BodyCache, CachedBody, CachedMessageBody, CachedPartialBody};

use rusqlite::OptionalExtension;

use super::{Database, DatabaseError, DbResult};
use crate::provider::imap::{
    plan, policy, AttachmentDownloadMode, ImapAccountSettings, LabelStorage, SecurityMode,
};

/// One IMAP mailbox's catalog row: its LIST wire name, hierarchy delimiter,
/// special-use attribute, and the UID counters a resync compares against.
///
/// Mirrors the `imap_mailboxes` columns in `docs/imap-design.md`. The
/// permanent-flags list is stored as its JSON text exactly as the server
/// listed it, and `permanent_keywords` records whether `PERMANENTFLAGS`
/// contained `\*` (so the account can store arbitrary keyword labels).
/// Names retain modified UTF-7 to preserve existing location coordinates and
/// dynamic label IDs. User-label display names are decoded at the UI boundary.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImapMailbox {
    pub name: String,
    pub delimiter: Option<String>,
    pub special_use: Option<String>,
    pub uidvalidity: i64,
    pub uidnext: i64,
    pub highestmodseq: Option<i64>,
    /// Unknown until a writable SELECT reports PERMANENTFLAGS.
    pub permanent_flags_json: Option<String>,
    pub permanent_keywords: Option<bool>,
}

/// Where one message copy lives: a `(mailbox, uidvalidity, uid)` coordinate
/// mapped to the stable cross-account message id, with that copy's flags and
/// optional CONDSTORE modseq. Mirrors the `imap_locations` columns.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImapLocation {
    pub mailbox: String,
    pub uidvalidity: i64,
    pub uid: i64,
    pub message_id: String,
    pub flags_json: String,
    pub modseq: Option<i64>,
}

pub struct MailboxLocation {
    pub location: ImapLocation,
    pub labels: Option<Vec<String>>,
}

pub struct UidAcquisitionState {
    pub messages: HashMap<u32, String>,
    pub pinned: BTreeSet<u32>,
    pub pin_count: usize,
}

/// A narrow, account-scoped handle onto the IMAP provider's persistent state.
///
/// Constructed when the IMAP provider is built (phase 2) and handed only the
/// account it serves, so one account's provider can never read another's UID
/// map. Every method is a thin wrapper over the shared [`Database`]
/// connection. Only the IMAP provider reads these tables; it reaches this
/// store through the `provider::imap` re-export.
#[derive(Clone)]
pub struct ImapStateStore {
    database: Arc<Database>,
    account_id: String,
    /// Set when a write changed the mailbox catalog or the keyword labels the
    /// account shows. Clones share it, so the provider can take it after a
    /// round that ran on a worker thread.
    labels_changed: Arc<std::sync::atomic::AtomicBool>,
}

#[path = "imap/label_edits.rs"]
pub mod label_edits;

#[path = "imap/label_replica.rs"]
pub mod label_replica;

#[path = "imap/thread_repair.rs"]
pub mod thread_repair;

impl ImapStateStore {
    pub fn set_native_labels(&self, supported: bool) -> DbResult<()> {
        self.database.with_connection(|c| {
            c.execute("INSERT INTO imap_server_capabilities(account_id,native_labels,native_labels_seen) VALUES(?1,?2,?2)
                ON CONFLICT(account_id) DO UPDATE SET native_labels=excluded.native_labels,
                    native_labels_seen=MAX(native_labels_seen,excluded.native_labels_seen)
                WHERE native_labels<>excluded.native_labels",
                rusqlite::params![self.account_id, supported])?;
            Ok(())
        })
    }

    #[cfg(test)]
    pub fn native_labels(&self) -> DbResult<bool> {
        self.database.with_connection(|c| {
            Ok(native_label_model_on(c, &self.account_id)?
                == Some(crate::provider::LabelModel::ImapNativeLabels))
        })
    }

    /// Native semantics remain sticky if a server temporarily loses support:
    /// user-label removal must never fall back to deleting a folder copy.
    pub fn uses_native_labels(&self) -> DbResult<bool> {
        self.database
            .with_connection(|c| Ok(native_label_model_on(c, &self.account_id)?.is_some()))
    }

    pub fn native_label_model(&self) -> DbResult<Option<crate::provider::LabelModel>> {
        self.database
            .with_connection(|c| native_label_model_on(c, &self.account_id))
    }
    /// A tracked Inbox location establishes membership. Native labels can
    /// also establish it when there is only a copy in another mailbox.
    pub fn inbox_thread_ids(&self) -> DbResult<Vec<String>> {
        self.database.with_connection(|c| {
            let mut query = c.prepare("SELECT DISTINCT t.thread_id FROM imap_threads t
                LEFT JOIN imap_label_snapshots s ON s.account_id=t.account_id AND s.message_id=t.message_id
                WHERE t.account_id=?1
                  AND EXISTS(SELECT 1 FROM imap_locations live WHERE live.account_id=t.account_id AND live.message_id=t.message_id)
                  AND ((s.labels_json IS NOT NULL AND EXISTS(SELECT 1 FROM json_each(s.labels_json) WHERE lower(value)=lower(?2)))
                    OR EXISTS(SELECT 1 FROM imap_locations l
                        WHERE l.account_id=t.account_id AND l.message_id=t.message_id AND lower(l.mailbox)='inbox'))
                ORDER BY t.thread_id")?;
            let rows = query.query_map(rusqlite::params![self.account_id, "\\Inbox"], |row| row.get(0))?;
            rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
        })
    }
    /// Complete server label membership, independent of local folder windows.
    pub fn message_labels(&self, message_id: &str) -> DbResult<Option<Vec<String>>> {
        self.database.with_connection(|c| {
            let json: Option<String> = c.query_row(
                "SELECT labels_json FROM imap_label_snapshots WHERE account_id=?1 AND message_id=?2",
                rusqlite::params![self.account_id, message_id], |row| row.get(0),
            ).optional()?;
            json.map(|value| serde_json::from_str(&value).map_err(super::serialization_error)).transpose()
        })
    }
    /// Local declarations and custom flags observed on any synced copy.
    pub fn known_keywords(&self) -> DbResult<Vec<String>> {
        self.database.with_connection(|c| {
            let mut query = c.prepare(
                "SELECT substr(label_id,4) FROM account_labels WHERE account_id=?1 AND label_id GLOB 'kw:*'
                 UNION
                 SELECT flag.value FROM imap_locations, json_each(imap_locations.flags_json) AS flag
                   WHERE account_id=?1 AND flag.type='text' AND substr(flag.value,1,1) NOT IN ('$',char(92))",
            )?;
            let rows = query.query_map([&self.account_id], |row| row.get(0))?;
            rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
        })
    }

    /// Binds a store to one account's rows in the shared database.
    pub fn new(database: Arc<Database>, account_id: impl Into<String>) -> Self {
        Self {
            database,
            account_id: account_id.into(),
            labels_changed: Default::default(),
        }
    }

    fn note_labels_changed(&self) {
        self.labels_changed
            .store(true, std::sync::atomic::Ordering::Relaxed);
    }

    /// Whether the catalog or keyword labels changed since the last take.
    pub fn take_labels_changed(&self) -> bool {
        self.labels_changed
            .swap(false, std::sync::atomic::Ordering::Relaxed)
    }

    /// The account this store is scoped to.
    pub fn account_id(&self) -> &str {
        &self.account_id
    }

    /// Persist BEFORE COPY and retain until its destination location is
    /// durable. INSERT OR IGNORE preserves the original identity on retries.
    pub fn begin_copy(&self, message: &str, destination: &str, identity: &str) -> DbResult<()> {
        self.database.with_connection(|connection| {
            connection.execute(
                "INSERT OR IGNORE INTO imap_copy_intents
                    (account_id, message_id, destination, identity_id) VALUES (?1, ?2, ?3, ?4)",
                rusqlite::params![self.account_id, message, destination, identity],
            )?;
            Ok(())
        })
    }

    pub fn pending_copy_identity(
        &self,
        message: &str,
        destination: &str,
    ) -> DbResult<Option<String>> {
        use rusqlite::OptionalExtension;
        self.database.with_connection(|connection| {
            Ok(connection
                .query_row(
                    "SELECT identity_id FROM imap_copy_intents
                 WHERE account_id = ?1 AND message_id = ?2 AND destination = ?3",
                    rusqlite::params![self.account_id, message, destination],
                    |row| row.get(0),
                )
                .optional()?)
        })
    }

    pub fn complete_copy(&self, message: &str, destination: &str) -> DbResult<()> {
        self.database.with_connection(|connection| {
            connection.execute(
                "DELETE FROM imap_copy_intents
                 WHERE account_id = ?1 AND message_id = ?2 AND destination = ?3",
                rusqlite::params![self.account_id, message, destination],
            )?;
            Ok(())
        })
    }

    /// The per-device Sent-copy detection result for this account, if decided:
    /// `Some(true)` the server saves its own Sent copy (we never APPEND),
    /// `Some(false)` it does not (we APPEND), `None` not yet decided (first
    /// send). LOCAL state only — never exported in the settings transfer. See
    /// `docs/imap-design.md` ("Sending").
    pub fn sent_copy_detection(&self) -> DbResult<Option<bool>> {
        use rusqlite::OptionalExtension;
        self.database.with_connection(|connection| {
            Ok(connection
                .query_row(
                    "SELECT server_saves_sent FROM imap_sent_copy_detection
                     WHERE account_id = ?1",
                    rusqlite::params![self.account_id],
                    |row| row.get::<_, i64>(0),
                )
                .optional()?
                .map(|flag| flag != 0))
        })
    }

    /// Record the per-device Sent-copy detection result (idempotent upsert).
    /// `decided_at` is a millisecond timestamp. Overwrites a prior decision so
    /// run 5's "reset then re-detect" lands a fresh result.
    pub fn set_sent_copy_detection(
        &self,
        server_saves_sent: bool,
        decided_at: i64,
    ) -> DbResult<()> {
        self.database.with_connection(|connection| {
            connection.execute(
                "INSERT INTO imap_sent_copy_detection(account_id, server_saves_sent, decided_at)
                 VALUES (?1, ?2, ?3)
                 ON CONFLICT(account_id) DO UPDATE SET
                     server_saves_sent = excluded.server_saves_sent,
                     decided_at = excluded.decided_at",
                rusqlite::params![self.account_id, server_saves_sent as i64, decided_at],
            )?;
            Ok(())
        })
    }

    /// Clear this account's Sent-copy detection result, so the next send
    /// re-detects from scratch. Backs run 5's "reset" button. Deleting an
    /// absent row is a harmless no-op.
    pub fn clear_sent_copy_detection(&self) -> DbResult<()> {
        self.database.with_connection(|connection| {
            connection.execute(
                "DELETE FROM imap_sent_copy_detection WHERE account_id = ?1",
                rusqlite::params![self.account_id],
            )?;
            Ok(())
        })
    }

    /// The shared database handle, for the sibling body cache
    /// ([`crate::provider::imap::BodyCache`]) and other IMAP persistence.
    pub fn database(&self) -> &Arc<Database> {
        &self.database
    }

    /// The stable message id already recorded for one `(mailbox, uidvalidity,
    /// uid)` coordinate, if any. This is the sticky-id lookup `resolve_and_cache_body`
    /// does before deriving: a message we already know keeps its id even if the
    /// server later begins advertising OBJECTID.
    pub fn location_message_id(
        &self,
        mailbox: &str,
        uidvalidity: i64,
        uid: i64,
    ) -> DbResult<Option<String>> {
        self.database.with_connection(|connection| {
            Ok(connection
                .query_row(
                    "SELECT message_id FROM imap_locations
                     WHERE account_id = ?1 AND mailbox = ?2 AND uidvalidity = ?3 AND uid = ?4",
                    rusqlite::params![self.account_id, mailbox, uidvalidity, uid],
                    |row| row.get(0),
                )
                .optional()?)
        })
    }

    /// Inserts or updates one mailbox's catalog row. Unknown write capabilities
    /// from read-only discovery preserve values learned by a writable SELECT.
    pub fn upsert_mailbox(&self, mailbox: &ImapMailbox) -> DbResult<()> {
        self.database.with_connection(|connection| {
            connection.execute(
                "INSERT INTO imap_mailboxes
                    (account_id, name, delimiter, special_use, uidvalidity, uidnext,
                     highestmodseq, permanent_flags_json, permanent_keywords)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
                 ON CONFLICT(account_id, name) DO UPDATE SET
                     delimiter = excluded.delimiter,
                     special_use = excluded.special_use,
                     uidvalidity = excluded.uidvalidity,
                     uidnext = excluded.uidnext,
                     highestmodseq = excluded.highestmodseq,
                     permanent_flags_json = COALESCE(excluded.permanent_flags_json, imap_mailboxes.permanent_flags_json),
                     permanent_keywords = COALESCE(excluded.permanent_keywords, imap_mailboxes.permanent_keywords)",
                rusqlite::params![
                    self.account_id,
                    mailbox.name,
                    mailbox.delimiter,
                    mailbox.special_use,
                    mailbox.uidvalidity,
                    mailbox.uidnext,
                    mailbox.highestmodseq,
                    mailbox.permanent_flags_json,
                    mailbox.permanent_keywords.map(i64::from),
                ],
            )?;
            Ok(())
        })
    }

    /// CATALOG-ONLY upsert: insert or update ONLY a mailbox's catalog
    /// attributes — NAME, DELIMITER, SPECIAL_USE — never its counter or
    /// write-capability columns (`uidvalidity`, `uidnext`, `highestmodseq`,
    /// `permanent_flags_json`, `permanent_keywords`).
    ///
    /// This is the round-time catalog refresh (Slice 5b-1 run 3, item 3): a
    /// periodic `LIST` notices a mailbox created after account setup (a new
    /// Sent/Trash/Junk) and records it so the plan can pick it up. A NEW row is
    /// born with ZERO counters, exactly as discovery's first pass leaves a
    /// freshly-listed mailbox (the sync round then fills them from EXAMINE);
    /// an EXISTING row keeps every counter and capability it already learned,
    /// because `upsert_mailbox` would overwrite them and `ImapMailbox` cannot
    /// carry "leave unchanged". `\Noselect` entries must never be passed here
    /// (the caller filters them); this method does not re-check.
    pub fn upsert_mailbox_catalog(
        &self,
        name: &str,
        delimiter: Option<&str>,
        special_use: Option<&str>,
    ) -> DbResult<()> {
        let changed = self.database.with_connection(|connection| {
            let rows = connection.execute(
                "INSERT INTO imap_mailboxes
                    (account_id, name, delimiter, special_use, uidvalidity, uidnext,
                     highestmodseq, permanent_flags_json, permanent_keywords)
                 VALUES (?1, ?2, ?3, ?4, 0, 0, NULL, NULL, NULL)
                 ON CONFLICT(account_id, name) DO UPDATE SET
                     delimiter = excluded.delimiter,
                     special_use = excluded.special_use
                 WHERE imap_mailboxes.delimiter IS NOT excluded.delimiter
                    OR imap_mailboxes.special_use IS NOT excluded.special_use",
                rusqlite::params![self.account_id, name, delimiter, special_use],
            )?;
            Ok(rows > 0)
        })?;
        if changed {
            self.note_labels_changed();
        }
        Ok(())
    }

    /// WRITE-CAPABILITY-ONLY update: set a mailbox's learned writable
    /// `PERMANENTFLAGS` (and the keyword wildcard) and nothing else. It is a
    /// single-statement `UPDATE`, so it can neither seed counters for a mailbox
    /// the catalog does not know (no row, no effect) nor overwrite
    /// `uidvalidity`/`uidnext`/`highestmodseq` with a stale value read earlier
    /// — the sync gate trusts those columns. Returns whether a row matched.
    pub fn set_mailbox_write_capabilities(
        &self,
        name: &str,
        permanent_flags_json: &str,
        permanent_keywords: bool,
    ) -> DbResult<bool> {
        self.database.with_connection(|connection| {
            let changed = connection.execute(
                "UPDATE imap_mailboxes
                    SET permanent_flags_json = ?3, permanent_keywords = ?4
                  WHERE account_id = ?1 AND name = ?2",
                rusqlite::params![
                    self.account_id,
                    name,
                    permanent_flags_json,
                    i64::from(permanent_keywords),
                ],
            )?;
            Ok(changed > 0)
        })
    }

    /// This account's mailboxes, ordered by name for a stable listing.
    pub fn mailboxes(&self) -> DbResult<Vec<ImapMailbox>> {
        self.database.with_connection(|connection| {
            let mut statement = connection.prepare(
                "SELECT name, delimiter, special_use, uidvalidity, uidnext,
                        highestmodseq, permanent_flags_json, permanent_keywords
                 FROM imap_mailboxes WHERE account_id = ?1 ORDER BY name",
            )?;
            let rows = statement
                .query_map([&self.account_id], |row| {
                    Ok(ImapMailbox {
                        name: row.get(0)?,
                        delimiter: row.get(1)?,
                        special_use: row.get(2)?,
                        uidvalidity: row.get(3)?,
                        uidnext: row.get(4)?,
                        highestmodseq: row.get(5)?,
                        permanent_flags_json: row.get(6)?,
                        permanent_keywords: row.get::<_, Option<i64>>(7)?.map(|value| value != 0),
                    })
                })?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
    }

    /// Inserts or replaces one UID's location row.
    pub fn upsert_location(&self, location: &ImapLocation) -> DbResult<()> {
        self.database.with_connection(|connection| {
            connection.execute(
                "INSERT INTO imap_locations
                    (account_id, mailbox, uidvalidity, uid, message_id, flags_json, modseq)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
                 ON CONFLICT(account_id, mailbox, uidvalidity, uid) DO UPDATE SET
                     message_id = excluded.message_id,
                     flags_json = excluded.flags_json,
                     modseq = excluded.modseq",
                rusqlite::params![
                    self.account_id,
                    location.mailbox,
                    location.uidvalidity,
                    location.uid,
                    location.message_id,
                    location.flags_json,
                    location.modseq,
                ],
            )?;
            Ok(())
        })
    }

    /// Every place a given stable message id is currently stored, so a
    /// message with copies in several mailboxes resolves to all its UIDs.
    pub fn locations_for_message(&self, message_id: &str) -> DbResult<Vec<ImapLocation>> {
        self.database.with_connection(|connection| {
            let mut statement = connection.prepare(
                "SELECT mailbox, uidvalidity, uid, message_id, flags_json, modseq
                 FROM imap_locations
                 WHERE account_id = ?1 AND message_id = ?2
                 ORDER BY mailbox, uid",
            )?;
            let rows = statement
                .query_map(rusqlite::params![self.account_id, message_id], |row| {
                    Ok(ImapLocation {
                        mailbox: row.get(0)?,
                        uidvalidity: row.get(1)?,
                        uid: row.get(2)?,
                        message_id: row.get(3)?,
                        flags_json: row.get(4)?,
                        modseq: row.get(5)?,
                    })
                })?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
    }

    /// Drops every location in one mailbox: used on a `UIDVALIDITY` reset,
    /// which invalidates that mailbox's UIDs without touching cached bodies
    /// (keyed by the stable message id) or any other mailbox's rows.
    #[cfg(test)]
    pub fn drop_mailbox_locations(&self, mailbox: &str) -> DbResult<()> {
        self.database.with_connection(|connection| {
            connection.execute(
                "DELETE FROM imap_locations WHERE account_id = ?1 AND mailbox = ?2",
                rusqlite::params![self.account_id, mailbox],
            )?;
            Ok(())
        })
    }

    /// Every location row in one mailbox, ordered by UID. The sync round reads
    /// this to build its local view for the delta.
    pub fn locations_in_mailbox(&self, mailbox: &str) -> DbResult<Vec<ImapLocation>> {
        self.database.with_connection(|connection| {
            let mut statement = connection.prepare(
                "SELECT mailbox, uidvalidity, uid, message_id, flags_json, modseq
                 FROM imap_locations
                 WHERE account_id = ?1 AND mailbox = ?2
                 ORDER BY uid",
            )?;
            let rows = statement
                .query_map(rusqlite::params![self.account_id, mailbox], |row| {
                    Ok(ImapLocation {
                        mailbox: row.get(0)?,
                        uidvalidity: row.get(1)?,
                        uid: row.get(2)?,
                        message_id: row.get(3)?,
                        flags_json: row.get(4)?,
                        modseq: row.get(5)?,
                    })
                })?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
    }

    /// Load the local delta inputs for one mailbox in one query.
    pub fn mailbox_locations_with_labels(&self, mailbox: &str) -> DbResult<Vec<MailboxLocation>> {
        self.database.with_read_connection(|connection| {
            let mut query = connection.prepare_cached(
                "SELECT l.mailbox, l.uidvalidity, l.uid, l.message_id, l.flags_json, l.modseq, s.labels_json
                 FROM imap_locations l
                 LEFT JOIN imap_label_snapshots s ON s.account_id=l.account_id AND s.message_id=l.message_id
                 WHERE l.account_id=?1 AND l.mailbox=?2
                 ORDER BY l.uid",
            )?;
            let mut rows = query.query(rusqlite::params![self.account_id, mailbox])?;
            let mut locations = Vec::new();
            while let Some(row) = rows.next()? {
                let labels: Option<String> = row.get(6)?;
                locations.push(MailboxLocation {
                    location: ImapLocation {
                        mailbox: row.get(0)?, uidvalidity: row.get(1)?, uid: row.get(2)?,
                        message_id: row.get(3)?, flags_json: row.get(4)?, modseq: row.get(5)?,
                    },
                    labels: labels.map(|json| serde_json::from_str(&json).map_err(super::serialization_error)).transpose()?,
                });
            }
            Ok(locations)
        })
    }

    /// Only the requested UIDs are needed for a search acquisition.
    pub fn uid_acquisition_state(
        &self,
        mailbox: &str,
        uidvalidity: i64,
        uids: &[u32],
    ) -> DbResult<UidAcquisitionState> {
        let uids = serde_json::to_string(uids).map_err(super::serialization_error)?;
        self.database.with_read_snapshot(|connection| {
            let mut query = connection.prepare_cached(
                "SELECT ids.value, l.message_id, p.uid IS NOT NULL
                 FROM json_each(?4) ids
                 LEFT JOIN imap_locations l ON l.account_id=?1 AND l.mailbox=?2 AND l.uidvalidity=?3 AND l.uid=ids.value
                 LEFT JOIN imap_search_pins p ON p.account_id=?1 AND p.mailbox=?2 AND p.uidvalidity=?3 AND p.uid=ids.value",
            )?;
            let mut rows = query.query(rusqlite::params![self.account_id, mailbox, uidvalidity, uids])?;
            let mut messages = HashMap::new();
            let mut pinned = BTreeSet::new();
            while let Some(row) = rows.next()? {
                let uid = row.get(0)?;
                if let Some(message) = row.get::<_, Option<String>>(1)? {
                    messages.insert(uid, message);
                }
                if row.get(2)? {
                    pinned.insert(uid);
                }
            }
            let pin_count: i64 = connection.query_row(
                "SELECT COUNT(*) FROM imap_search_pins WHERE account_id=?1", [&self.account_id], |row| row.get(0),
            )?;
            Ok(UidAcquisitionState { messages, pinned, pin_count: pin_count as usize })
        })
    }

    pub fn location_uidvalidity(&self, mailbox: &str) -> DbResult<Option<i64>> {
        self.database.with_connection(|connection| {
            Ok(connection
                .query_row(
                    "SELECT uidvalidity FROM imap_locations
                 WHERE account_id=?1 AND mailbox=?2 ORDER BY uidvalidity, uid LIMIT 1",
                    rusqlite::params![self.account_id, mailbox],
                    |row| row.get(0),
                )
                .optional()?)
        })
    }

    /// Delete one UID's location row (expunged by another client). Bodies and
    /// thread rows are untouched; a thread whose last location is gone resolves
    /// to no messages and `fetch_thread` reports it absent.
    pub fn delete_location(&self, mailbox: &str, uidvalidity: i64, uid: i64) -> DbResult<()> {
        self.database.with_connection(|connection| {
            connection.execute(
                "DELETE FROM imap_locations
                 WHERE account_id = ?1 AND mailbox = ?2 AND uidvalidity = ?3 AND uid = ?4",
                rusqlite::params![self.account_id, mailbox, uidvalidity, uid],
            )?;
            Ok(())
        })
    }

    // -----------------------------------------------------------------------
    // Slice 5a live-sync state: generation, change journal, thread grouping,
    // and merge aliases (schema v58). These back the at-least-once sync cursor
    // and local threading; see `docs/imap-design.md` ("Sync" / "Threading").
    // -----------------------------------------------------------------------

    /// The account's current sync generation (0 before any sync round).
    pub fn generation(&self) -> DbResult<u64> {
        self.database.with_connection(|connection| {
            let generation: i64 = connection
                .query_row(
                    "SELECT generation FROM imap_sync_state WHERE account_id = ?1",
                    [&self.account_id],
                    |row| row.get(0),
                )
                .optional()?
                .unwrap_or(0);
            Ok(generation as u64)
        })
    }

    /// Which local thread a message belongs to, if it has been threaded.
    pub fn thread_of_message(&self, message_id: &str) -> DbResult<Option<String>> {
        self.database.with_connection(|connection| {
            Ok(connection
                .query_row(
                    "SELECT thread_id FROM imap_threads
                     WHERE account_id = ?1 AND message_id = ?2",
                    rusqlite::params![self.account_id, message_id],
                    |row| row.get(0),
                )
                .optional()?)
        })
    }

    /// Existing thread assignments, restricted to the messages touched by a round.
    pub fn threads_for_messages(
        &self,
        messages: &BTreeSet<&str>,
    ) -> DbResult<HashMap<String, String>> {
        if messages.is_empty() {
            return Ok(HashMap::new());
        }
        let ids = serde_json::to_string(messages).map_err(super::serialization_error)?;
        self.database.with_read_connection(|connection| {
            let mut query = connection.prepare_cached(
                "SELECT t.message_id, t.thread_id FROM json_each(?2) ids
                 CROSS JOIN imap_threads t ON t.account_id=?1 AND t.message_id=ids.value",
            )?;
            let rows = query.query_map(rusqlite::params![self.account_id, ids], |row| {
                Ok((row.get(0)?, row.get(1)?))
            })?;
            Ok(rows.collect::<Result<_, _>>()?)
        })
    }

    pub fn aliases_for_threads(
        &self,
        threads: &BTreeSet<String>,
    ) -> DbResult<HashMap<String, String>> {
        if threads.is_empty() {
            return Ok(HashMap::new());
        }
        self.database.with_read_snapshot(|connection| {
            threads
                .iter()
                .map(|id| Ok((id.clone(), self.resolve_thread_alias_conn(connection, id)?)))
                .collect()
        })
    }

    /// Return the threads that already inherit hotness, or are being marked
    /// hot by this round. Check each surviving alias family at most once.
    pub fn journalable_threads(
        &self,
        changed: BTreeSet<String>,
        newly_hot: &BTreeSet<String>,
    ) -> DbResult<Vec<String>> {
        if changed.is_empty() {
            return Ok(Vec::new());
        }
        self.database.with_read_snapshot(|connection| {
            let mut family_hot = HashMap::new();
            let mut journaled = Vec::new();
            for id in changed {
                if newly_hot.contains(&id) {
                    journaled.push(id);
                    continue;
                }
                let resolved = self.resolve_thread_alias_conn(connection, &id)?;
                if newly_hot.contains(&resolved) {
                    journaled.push(id);
                    continue;
                }
                let already_hot = match family_hot.entry(resolved.clone()) {
                    std::collections::hash_map::Entry::Occupied(hot) => *hot.get(),
                    std::collections::hash_map::Entry::Vacant(hot) => {
                        *hot.insert(self.is_resolved_thread_family_hot(connection, &resolved)?)
                    }
                };
                if already_hot {
                    journaled.push(id);
                }
            }
            Ok(journaled)
        })
    }

    /// Reserve a local conversation for an authoritative Gmail thread. Like
    /// message identity reservations, this can survive a retried fetch. It
    /// publishes no locations or thread members by itself.
    #[cfg(test)]
    pub fn resolve_gmail_thread(&self, message_id: &str, external: u64) -> DbResult<String> {
        let threads = self.resolve_gmail_threads(&[(message_id, Some(external))], false)?;
        Ok(threads
            .into_iter()
            .next()
            .flatten()
            .expect("observed thread was resolved"))
    }

    /// Reserve authoritative Gmail assignments for a whole UID chunk. For
    /// messages without current evidence, keep an existing Gmail assignment.
    pub fn resolve_gmail_threads(
        &self,
        messages: &[(&str, Option<u64>)],
        known_gmail: bool,
    ) -> DbResult<Vec<Option<String>>> {
        if !known_gmail && messages.iter().all(|(_, observed)| observed.is_none()) {
            return Ok(vec![None; messages.len()]);
        }
        let resolve = |connection: &rusqlite::Connection| -> DbResult<Option<Vec<Option<String>>>> {
            let mut threads = Vec::with_capacity(messages.len());
            let mut assigned = connection.prepare_cached(
                "SELECT t.thread_id FROM imap_threads t
                 WHERE t.account_id=?1 AND t.message_id=?2 AND EXISTS(
                     SELECT 1 FROM imap_gmail_threads g WHERE g.account_id=t.account_id AND g.thread_id=t.thread_id)",
            )?;
            for &(message, external) in messages {
                let thread = match external {
                    Some(external) => {
                        match self.resolve_gmail_thread_on(connection, message, external)? {
                            Some(id) => Some(id),
                            // Preserve conflicting evidence and earlier reservations.
                            None => return Ok(None),
                        }
                    }
                    None if known_gmail => assigned
                        .query_row(rusqlite::params![self.account_id, message], |row| {
                            row.get(0)
                        })
                        .optional()?,
                    None => None,
                };
                threads.push(thread);
            }
            Ok(Some(threads))
        };
        let threads = if messages.iter().any(|(_, observed)| observed.is_some()) {
            self.database.with_transaction(|tx| resolve(tx))?
        } else {
            self.database.with_read_snapshot(resolve)?
        };
        threads.ok_or_else(|| {
            DatabaseError::invalid("Conflicting Gmail conversation evidence for this message.")
        })
    }

    fn resolve_gmail_thread_on(
        &self,
        transaction: &rusqlite::Connection,
        message_id: &str,
        external: u64,
    ) -> DbResult<Option<String>> {
        let external = format!("{external:x}");
        let existing = transaction
            .query_row(
                "SELECT thread_id FROM imap_threads WHERE account_id=?1 AND message_id=?2",
                rusqlite::params![self.account_id, message_id],
                |row| row.get::<_, String>(0),
            )
            .optional()?
            .map(|thread| self.resolve_thread_alias_conn(transaction, &thread))
            .transpose()?;
        let bound = transaction.query_row(
                "SELECT thread_id FROM imap_gmail_threads WHERE account_id=?1 AND gmail_thread_id=?2",
                rusqlite::params![self.account_id, external],
                |row| row.get::<_, String>(0),
            ).optional()?;
        let conflicted =
            thread_repair::record_evidence(transaction, &self.account_id, message_id, &external)?;
        // Existing grouping remains visible until a complete, verified
        // repair can update the provider and the application together.
        if let Some(existing) = existing {
            return Ok(Some(existing));
        }
        if conflicted {
            return Ok(None);
        }
        if let Some(bound) = bound {
            return Ok(Some(bound));
        }
        let thread_id = if super::accounts::gmail_imap_converted_on(transaction, &self.account_id)?
        {
            external.clone()
        } else {
            crate::provider::imap::gmail_thread_id(&self.account_id, &external)
        };
        thread_repair::bind_thread(transaction, &self.account_id, &external, &thread_id)?;
        super::snoozes::register_gmail_thread_alias(
            transaction,
            &self.account_id,
            &external,
            &thread_id,
        )?;
        Ok(Some(thread_id))
    }

    pub fn bound_gmail_thread(&self, external: u64) -> DbResult<Option<String>> {
        self.database.with_connection(|c| {
            Ok(c.query_row(
                "SELECT thread_id FROM imap_gmail_threads WHERE account_id=?1 AND gmail_thread_id=?2",
                rusqlite::params![self.account_id, format!("{external:x}")],
                |row| row.get(0),
            ).optional()?)
        })
    }

    pub fn gmail_thread_lookup_id(&self, thread: &str) -> DbResult<Option<u64>> {
        self.database.with_connection(|c| {
            let bound: Option<String> = c.query_row(
                "SELECT gmail_thread_id FROM imap_gmail_threads WHERE account_id=?1 AND thread_id=?2",
                rusqlite::params![self.account_id, thread],
                |row| row.get(0),
            ).optional()?;
            if let Some(external) = bound {
                return u64::from_str_radix(&external, 16).map(Some)
                    .map_err(|_| DatabaseError::corrupt("Invalid stored Gmail thread ID"));
            }
            // Tasks and snoozes can arrive from a Gmail API peer before this
            // device has acquired the thread. The caller still verifies the
            // ID with X-GM-THRID on the same authenticated mailbox.
            if super::accounts::gmail_imap_converted_on(c, &self.account_id)? {
                return Ok(super::accounts::canonical_gmail_id(thread));
            }
            Ok(None)
        })
    }

    /// The stable message ids currently grouped under one thread id.
    pub fn messages_in_thread(&self, thread_id: &str) -> DbResult<Vec<String>> {
        self.database.with_connection(|connection| {
            let mut statement = connection.prepare(
                "SELECT message_id FROM imap_threads
                 WHERE account_id = ?1 AND thread_id = ?2 ORDER BY message_id",
            )?;
            let rows = statement
                .query_map(rusqlite::params![self.account_id, thread_id], |row| {
                    row.get(0)
                })?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
    }

    /// Resolve an id through the alias chain to the surviving thread id. A
    /// thread never merged resolves to itself. Bounded against a cyclic or
    /// self-referential alias so a corrupt row cannot loop forever.
    pub fn resolve_thread_alias(&self, thread_id: &str) -> DbResult<String> {
        self.database
            .with_connection(|connection| self.resolve_thread_alias_conn(connection, thread_id))
    }

    /// All durable hot-thread markers for baseline recovery, including retired
    /// aliases and threads with no remaining locations. Those ids must reach
    /// the engine to reconcile merges and deletions even after journal pruning.
    pub fn hot_thread_ids(&self) -> DbResult<Vec<String>> {
        self.database.with_connection(|connection| {
            let mut statement = connection.prepare(
                "SELECT thread_id FROM imap_hot_threads
                 WHERE account_id = ?1 ORDER BY thread_id",
            )?;
            let rows = statement
                .query_map([&self.account_id], |row| row.get(0))?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
    }

    /// Every thread id recorded in the change journal with a generation
    /// strictly greater than `since`, de-duplicated. This is the poll scan:
    /// `poll(cursor=g)` returns these.
    pub fn journal_since(&self, since: u64) -> DbResult<Vec<String>> {
        self.database.with_connection(|connection| {
            let mut statement = connection.prepare(
                "SELECT DISTINCT thread_id FROM imap_change_journal
                 WHERE account_id = ?1 AND generation > ?2 ORDER BY thread_id",
            )?;
            let rows = statement
                .query_map(rusqlite::params![self.account_id, since as i64], |row| {
                    row.get(0)
                })?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
    }

    /// Every `(message_id, thread_id, created_generation)` row for this
    /// account, ordered by message id. The sync round reads this to rebuild
    /// the threader's prior state — including each thread's PERSISTED creation
    /// generation, so a merge picks the genuinely older thread rather than a
    /// hash ordering.
    #[cfg(test)]
    pub fn all_message_threads(&self) -> DbResult<Vec<(String, String, u64)>> {
        self.database.with_connection(|connection| {
            let mut statement = connection.prepare(
                "SELECT message_id, thread_id, created_generation FROM imap_threads
                 WHERE account_id = ?1 ORDER BY message_id",
            )?;
            let rows = statement
                .query_map([&self.account_id], |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, i64>(2)? as u64,
                    ))
                })?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
    }

    /// The threads (and their messages) that share ANY token with the incoming
    /// batch's tokens — the targeted seed set for the new loader. Given the set
    /// of tokens the incoming messages carry, this returns every existing
    /// `(message_id, thread_id, created_generation, token)` row whose token is
    /// in that set OR whose thread is reached through one of those matches,
    /// resolving thread ids through the alias chain. It reads ONLY
    /// `imap_message_tokens` + `imap_threads` + `imap_thread_aliases`; it never
    /// reads from the raw body cache.
    ///
    /// The join is done in two steps so the alias resolution stays in Rust
    /// (the alias chain is bounded there): first find the DISTINCT message ids
    /// that carry any batch token, then read every token of every thread those
    /// messages belong to, so a seeded thread is seeded with ALL of its tokens
    /// (not only the ones the batch happened to mention). This matters for a
    /// merge: a late linker that references thread A's token must also see
    /// thread B's tokens to merge them, which it does because A and B are
    /// pulled in whole once any of their tokens matches.
    ///
    /// Returns `(thread_id -> (created_generation, [token, …]))`, thread ids
    /// already resolved to their alias survivors and token lists
    /// de-duplicated, ready to hand to [`threading::ThreadState::seed`].
    pub fn seed_state_for_tokens(
        &self,
        batch_tokens: &[String],
    ) -> DbResult<std::collections::BTreeMap<String, (u64, Vec<String>)>> {
        use std::collections::{BTreeMap, BTreeSet};
        if batch_tokens.is_empty() {
            return Ok(BTreeMap::new());
        }
        // De-duplicate the batch tokens for a stable, bounded IN-list.
        let unique: BTreeSet<&str> = batch_tokens.iter().map(String::as_str).collect();

        self.database.with_connection(|connection| {
            // Step 1: messages that carry any batch token, and their threads.
            // Resolve each thread through the alias chain in Rust. CROSS JOIN
            // preserves the selective outer lookup: SQLite may otherwise
            // reorder these joins into an account-wide message or alias scan.
            let mut threads: BTreeSet<String> = BTreeSet::new();
            // SQLite caps bound variables per statement (32,766 in the bundled
            // build, 999 in older ones), and an initial sync threads thousands
            // of messages in one round, so query the token set in chunks.
            let unique_tokens: Vec<&str> = unique.iter().copied().collect();
            for chunk in unique_tokens.chunks(policy::TOKEN_QUERY_CHUNK) {
                let placeholders = std::iter::repeat_n("?", chunk.len())
                    .collect::<Vec<_>>()
                    .join(",");
                let sql = format!(
                    "SELECT DISTINCT t.thread_id
                     FROM imap_message_tokens mt INDEXED BY imap_message_tokens_by_token
                     CROSS JOIN imap_threads t
                       ON t.account_id = mt.account_id AND t.message_id = mt.message_id
                     WHERE mt.account_id = ?1 AND mt.token IN ({placeholders})
                       AND NOT EXISTS (
                            SELECT 1 FROM imap_gmail_threads g
                            WHERE g.account_id=t.account_id AND g.thread_id=t.thread_id
                       )",
                );
                let mut statement = connection.prepare(&sql)?;
                let mut params: Vec<&dyn rusqlite::ToSql> = Vec::with_capacity(chunk.len() + 1);
                params.push(&self.account_id);
                for token in chunk {
                    params.push(token);
                }
                let rows = statement
                    .query_map(params.as_slice(), |row| row.get::<_, String>(0))?
                    .collect::<Result<Vec<_>, _>>()?;
                for thread in rows {
                    threads.insert(self.resolve_thread_alias_conn(connection, &thread)?);
                }
            }
            if threads.is_empty() {
                return Ok(BTreeMap::new());
            }

            // Step 2: visit only the matched thread families. Reverse aliases
            // and message membership both have account-scoped indexes, so a
            // reply does not scan unrelated mail or resolve every stored row.
            // CROSS JOIN keeps the family on the outer side of each lookup;
            // UNION also terminates traversal if persisted aliases are cyclic.
            let mut out: BTreeMap<String, (u64, Vec<String>)> = BTreeMap::new();
            let mut dedup: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();

            let mut statement = connection.prepare(
                "WITH RECURSIVE family(thread_id) AS (
                     VALUES (?2)
                     UNION
                     SELECT a.old_id FROM family f
                     CROSS JOIN imap_thread_aliases a ON a.new_id = f.thread_id
                     WHERE a.account_id = ?1
                 )
                 SELECT t.message_id, t.created_generation, mt.token
                 FROM family f
                 CROSS JOIN imap_threads t
                   ON t.account_id = ?1 AND t.thread_id = f.thread_id
                 LEFT JOIN imap_message_tokens mt
                   ON mt.account_id = t.account_id AND mt.message_id = t.message_id",
            )?;
            for thread_id in threads {
                let rows =
                    statement.query_map(rusqlite::params![self.account_id, thread_id], |row| {
                        Ok((
                            row.get::<_, String>(0)?,
                            row.get::<_, i64>(1)? as u64,
                            row.get::<_, Option<String>>(2)?,
                        ))
                    })?;
                for row in rows {
                    let (message_id, created, token) = row?;
                    let entry = out
                        .entry(thread_id.clone())
                        .or_insert((created, Vec::new()));
                    entry.0 = entry.0.min(created);
                    let bucket = dedup.entry(thread_id.clone()).or_default();
                    // Retain the stable-id anchor even for a legacy member
                    // that has no persisted tokens yet.
                    bucket.insert(message_id);
                    if let Some(token) = token {
                        bucket.insert(token);
                    }
                }
            }
            for (thread_id, tokens) in dedup {
                if let Some(entry) = out.get_mut(&thread_id) {
                    entry.1 = tokens.into_iter().collect();
                }
            }
            Ok(out)
        })
    }

    /// Resolve an alias chain on an already-held connection (so the targeted
    /// seed can resolve many ids without reopening the guard per id). Mirrors
    /// [`resolve_thread_alias`], bounded against a cyclic alias.
    fn resolve_thread_alias_conn(
        &self,
        connection: &rusqlite::Connection,
        thread_id: &str,
    ) -> DbResult<String> {
        let mut current = thread_id.to_string();
        let mut query = connection.prepare_cached(
            "SELECT new_id FROM imap_thread_aliases WHERE account_id=?1 AND old_id=?2",
        )?;
        for _ in 0..64 {
            let next: Option<String> = query
                .query_row(rusqlite::params![self.account_id, current], |row| {
                    row.get(0)
                })
                .optional()?;
            match next {
                Some(new_id) if new_id != current => current = new_id,
                _ => break,
            }
        }
        Ok(current)
    }

    /// Whether this account's one-time token backfill has completed. A row that
    /// does not exist yet (brand-new account, no sync round) reports `true`:
    /// such an account has no token-less threads, so there is nothing to
    /// backfill. An existing (pre-v59) account's row defaults to `false` until
    /// the backfill finishes.
    pub fn tokens_backfilled(&self) -> DbResult<bool> {
        self.database.with_connection(|connection| {
            let done: Option<i64> = connection
                .query_row(
                    "SELECT tokens_backfilled FROM imap_sync_state WHERE account_id = ?1",
                    [&self.account_id],
                    |row| row.get(0),
                )
                .optional()?;
            // No row => brand-new account => nothing to backfill => done.
            Ok(done.map(|value| value != 0).unwrap_or(true))
        })
    }

    /// Mark this account's token backfill complete. Creates the sync-state row
    /// if it does not exist yet (so an account whose only state is token rows
    /// still records completion), leaving the generation at its default.
    pub fn mark_tokens_backfilled(&self) -> DbResult<()> {
        self.database.with_connection(|connection| {
            connection.execute(
                "INSERT INTO imap_sync_state (account_id, generation, tokens_backfilled)
                 VALUES (?1, 0, 1)
                 ON CONFLICT(account_id) DO UPDATE SET tokens_backfilled = 1",
                [&self.account_id],
            )?;
            Ok(())
        })
    }

    /// Message ids that have a thread row but NO token row yet — the backfill's
    /// work queue, bounded to `limit` for a crash-resumable, bounded-batch
    /// sweep. Ordered by message id so progress is deterministic across runs.
    pub fn messages_missing_tokens(&self, limit: usize) -> DbResult<Vec<String>> {
        self.database.with_connection(|connection| {
            let mut statement = connection.prepare(
                "SELECT t.message_id FROM imap_threads t
                 WHERE t.account_id = ?1
                   AND NOT EXISTS (
                     SELECT 1 FROM imap_message_tokens mt
                     WHERE mt.account_id = t.account_id AND mt.message_id = t.message_id)
                 ORDER BY t.message_id
                 LIMIT ?2",
            )?;
            let rows = statement
                .query_map(rusqlite::params![self.account_id, limit as i64], |row| {
                    row.get::<_, String>(0)
                })?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
    }

    /// Write the token rows for one backfilled message, idempotently. Each call
    /// is its own transaction so a crash mid-backfill leaves each completed
    /// message whole and the sweep resumes from `messages_missing_tokens`.
    pub fn write_message_tokens(&self, message_id: &str, tokens: &[String]) -> DbResult<()> {
        self.database.with_transaction(|transaction| {
            for token in tokens {
                transaction.execute(
                    "INSERT OR IGNORE INTO imap_message_tokens
                        (account_id, message_id, token) VALUES (?1, ?2, ?3)",
                    rusqlite::params![self.account_id, message_id, token],
                )?;
            }
            Ok(())
        })
    }

    /// Thread ids currently located in a given mailbox (via the location ->
    /// thread join). Used by `list_inbox`. Returned sorted and de-duplicated.
    #[cfg(test)]
    pub fn thread_ids_in_mailbox(&self, mailbox: &str) -> DbResult<Vec<String>> {
        self.database.with_connection(|connection| {
            let mut statement = connection.prepare(
                "SELECT DISTINCT t.thread_id
                 FROM imap_locations l JOIN imap_threads t
                   ON t.account_id = l.account_id AND t.message_id = l.message_id
                 WHERE l.account_id = ?1 AND l.mailbox = ?2
                 ORDER BY t.thread_id",
            )?;
            let rows = statement
                .query_map(rusqlite::params![self.account_id, mailbox], |row| {
                    row.get(0)
                })?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
    }

    // -----------------------------------------------------------------------
    // Slice 5b-1 multi-mailbox state: per-mailbox cadence counters, hot
    // threads (schema v60).
    // -----------------------------------------------------------------------

    /// The stored `(last_exists, last_uidnext, last_sweep_at)` cadence counters
    /// for one mailbox, or `None` if it was never synced. `backfill_low_uid` is
    /// read separately via [`Self::sent_backfill_low_uid`].
    pub fn mailbox_sync_state(&self, mailbox: &str) -> DbResult<Option<(i64, i64, i64)>> {
        self.database.with_connection(|connection| {
            Ok(connection
                .query_row(
                    "SELECT last_exists, last_uidnext, last_sweep_at
                     FROM imap_mailbox_sync_state
                     WHERE account_id = ?1 AND mailbox = ?2",
                    rusqlite::params![self.account_id, mailbox],
                    |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
                )
                .optional()?)
        })
    }

    /// The CONDSTORE watermark `(uidvalidity, highestmodseq)` this mailbox was
    /// last reconciled to, or `None` when it has none (never synced, or the
    /// server reported no `HIGHESTMODSEQ`).
    pub fn mailbox_modseq(&self, mailbox: &str) -> DbResult<Option<(i64, i64)>> {
        self.database.with_connection(|connection| {
            Ok(connection
                .query_row(
                    "SELECT modseq_uidvalidity, highestmodseq
                     FROM imap_mailbox_sync_state
                     WHERE account_id = ?1 AND mailbox = ?2
                       AND modseq_uidvalidity IS NOT NULL AND highestmodseq IS NOT NULL",
                    rusqlite::params![self.account_id, mailbox],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .optional()?)
        })
    }

    /// The reserved `imap_mailbox_sync_state` pseudo-mailbox key that carries
    /// the ACCOUNT-level periodic catalog-refresh clock (item 3). It uses a
    /// control character no real IMAP mailbox name contains, so it never
    /// collides with a mailbox and — because the sync plan is built from
    /// `imap_mailboxes`, not this table — never appears in the plan.
    pub(super) const CATALOG_SWEEP_KEY: &str = "\u{0}catalog-sweep";

    /// Whether the account is due for a periodic catalog refresh (`LIST` +
    /// catalog-only upsert), given `now` (unix seconds). Never refreshed before
    /// (no sentinel row) is always due — this is the "at baseline" case. The
    /// cadence reuses [`policy::folder_sweep_due`] /
    /// [`policy::FOLDER_SWEEP_INTERVAL_SECS`].
    pub fn catalog_refresh_due(&self, now: i64) -> DbResult<bool> {
        let last = self
            .mailbox_sync_state(Self::CATALOG_SWEEP_KEY)?
            .map(|(_, _, last_sweep_at)| last_sweep_at);
        Ok(match last {
            Some(last_sweep_at) => policy::folder_sweep_due(last_sweep_at, now),
            None => true,
        })
    }

    /// Record that a catalog refresh ran at `now`, so the next one is not due
    /// until the sweep interval elapses. Stored on the reserved sentinel row.
    pub fn record_catalog_refresh(&self, now: i64) -> DbResult<()> {
        self.database.with_connection(|connection| {
            connection.execute(
                "INSERT INTO imap_mailbox_sync_state
                    (account_id, mailbox, last_exists, last_uidnext, last_sweep_at)
                 VALUES (?1, ?2, 0, 0, ?3)
                 ON CONFLICT(account_id, mailbox) DO UPDATE SET
                     last_sweep_at = excluded.last_sweep_at",
                rusqlite::params![self.account_id, Self::CATALOG_SWEEP_KEY, now],
            )?;
            Ok(())
        })
    }

    /// TEST-ONLY: make the next catalog refresh DUE by clearing the sentinel
    /// sweep clock. The fake provider pins `now` to a constant, so after the
    /// baseline records the sweep clock a second refresh would never be due;
    /// tests that exercise the catalog refresh (vanished-mailbox retirement)
    /// use this to re-arm it.
    #[cfg(test)]
    pub fn force_catalog_refresh_due_for_test(&self) {
        self.database
            .with_connection(|connection| {
                connection.execute(
                    "DELETE FROM imap_mailbox_sync_state WHERE account_id = ?1 AND mailbox = ?2",
                    rusqlite::params![self.account_id, Self::CATALOG_SWEEP_KEY],
                )?;
                Ok(())
            })
            .expect("clear catalog sweep sentinel");
    }

    /// Retire catalog rows for mailboxes that VANISHED from the server (item 5
    /// / fact 5). Call this ONLY after a SUCCESSFUL `LIST`, passing the exact
    /// set of selectable mailbox names the server returned. Any catalog row
    /// whose name is absent from `present` (and is not INBOX) is a mailbox the
    /// user deleted on the server (a Proton label/folder); left in place it
    /// fails EXAMINE forever and, under the coverage-epoch grace, holds the
    /// epoch open forever so truly-expunged hot threads are never garbage-
    /// collected. For each retired mailbox, in ONE transaction, this:
    ///   * deletes its `imap_mailboxes` catalog row,
    ///   * deletes its `imap_mailbox_sync_state` row,
    ///   * deletes its `imap_locations`,
    ///   * journals every HOT thread that lost a location (so the engine
    ///     re-ingests it: a hot thread left with no locations then flows
    ///     through the existing emptied-thread grace in `fetch_thread`).
    ///
    /// Bodies and threading tokens are untouched — a mailbox that re-appears
    /// later is simply re-added and its messages re-sync normally.
    ///
    /// SAFETY (all tested): never retires on an EMPTY `present` while the
    /// catalog is non-empty (an empty LIST is treated by the caller as a
    /// failure and must not reach here, but this guards it too); never retires
    /// INBOX; and because the whole thing is one transaction, a failure writes
    /// nothing. Returns the retired mailbox names (sorted) for logging.
    pub fn retire_vanished_mailboxes(&self, present: &[String]) -> DbResult<Vec<String>> {
        let retired = self.retire_vanished_mailboxes_inner(present)?;
        if !retired.is_empty() {
            self.note_labels_changed();
        }
        Ok(retired)
    }

    fn retire_vanished_mailboxes_inner(&self, present: &[String]) -> DbResult<Vec<String>> {
        let present_set: std::collections::BTreeSet<&str> =
            present.iter().map(String::as_str).collect();
        let mailboxes_to_retire = |connection: &rusqlite::Connection| -> DbResult<Vec<String>> {
            let catalog: Vec<String> = {
                let mut statement = connection.prepare(
                    "SELECT name FROM imap_mailboxes WHERE account_id = ?1 ORDER BY name",
                )?;
                let rows = statement
                    .query_map([&self.account_id], |row| row.get::<_, String>(0))?
                    .collect::<Result<Vec<_>, _>>()?;
                rows
            };
            // SAFETY: an empty present-set against a non-empty catalog is a
            // failure signal, never "everything vanished" — retire nothing.
            if present.is_empty() && !catalog.is_empty() {
                return Ok(Vec::new());
            }
            Ok(catalog
                .into_iter()
                .filter(|name| !name.eq_ignore_ascii_case(plan::INBOX))
                .filter(|name| !present_set.contains(name.as_str()))
                .collect())
        };

        // Read-only fast path: skip the writer lock when no catalog row vanished.
        let candidate_retire = self.database.with_read_connection(mailboxes_to_retire)?;
        if candidate_retire.is_empty() {
            return Ok(Vec::new());
        }

        self.database.with_transaction(|transaction| {
            let to_retire = mailboxes_to_retire(transaction)?;
            if to_retire.is_empty() {
                return Ok(Vec::new());
            }

            // Hot threads that will lose a location: gather BEFORE deleting the
            // locations, resolving each through the alias chain so a merge
            // survivor is journaled. We journal exactly the hot ones (cold
            // threads are never reported to the engine).
            let retired_json =
                serde_json::to_string(&to_retire).map_err(super::serialization_error)?;
            let affected_hot: Vec<String> = {
                let mut statement = transaction.prepare_cached(
                    "WITH RECURSIVE
                         seed(thread_id) AS (
                             SELECT DISTINCT t.thread_id
                             FROM json_each(?2) m
                             CROSS JOIN imap_locations l
                               ON l.account_id = ?1 AND l.mailbox = m.value
                             CROSS JOIN imap_threads t
                               ON t.account_id = l.account_id AND t.message_id = l.message_id
                         ),
                         resolved(thread_id, depth) AS (
                             SELECT thread_id, 0 FROM seed
                             UNION ALL
                             SELECT a.new_id, r.depth + 1
                             FROM resolved r
                             CROSS JOIN imap_thread_aliases a
                               ON a.account_id = ?1 AND a.old_id = r.thread_id
                             WHERE a.new_id != r.thread_id AND r.depth < 64
                         ),
                         survivors(thread_id) AS (
                             SELECT DISTINCT r.thread_id
                             FROM resolved r
                             LEFT JOIN imap_thread_aliases a
                               ON a.account_id = ?1 AND a.old_id = r.thread_id AND a.new_id != r.thread_id
                             WHERE a.old_id IS NULL OR r.depth = 64
                         ),
                         family(survivor_id, member_id) AS (
                             SELECT thread_id, thread_id FROM survivors
                             UNION
                             SELECT f.survivor_id, a.old_id
                             FROM family f
                             CROSS JOIN imap_thread_aliases a
                               ON a.account_id = ?1 AND a.new_id = f.member_id
                         )
                     SELECT DISTINCT f.survivor_id
                     FROM family f
                     CROSS JOIN imap_hot_threads h
                       ON h.account_id = ?1 AND h.thread_id = f.member_id",
                )?;
                let rows = statement
                    .query_map(rusqlite::params![self.account_id, retired_json], |row| {
                        row.get::<_, String>(0)
                    })?
                    .collect::<Result<Vec<_>, _>>()?;
                rows
            };

            // Delete catalog row, sync-state row and locations for each retired
            // mailbox.
            for mailbox in &to_retire {
                transaction.execute(
                    "DELETE FROM imap_locations WHERE account_id = ?1 AND mailbox = ?2",
                    rusqlite::params![self.account_id, mailbox],
                )?;
                transaction.execute(
                    "DELETE FROM imap_mailbox_sync_state WHERE account_id = ?1 AND mailbox = ?2",
                    rusqlite::params![self.account_id, mailbox],
                )?;
                transaction.execute(
                    "DELETE FROM imap_mailboxes WHERE account_id = ?1 AND name = ?2",
                    rusqlite::params![self.account_id, mailbox],
                )?;
            }

            // Journal the affected hot threads under a bumped generation so the
            // engine re-ingests them (a thread that lost its only location then
            // flows through the emptied-thread grace). Only bump when there is
            // something to journal — a retirement that touched no hot thread is
            // a catalog-only change the engine need not see.
            if !affected_hot.is_empty() {
                let current: i64 = transaction
                    .query_row(
                        "SELECT generation FROM imap_sync_state WHERE account_id = ?1",
                        [&self.account_id],
                        |row| row.get(0),
                    )
                    .optional()?
                    .unwrap_or(0);
                let next = current + 1;
                transaction.execute(
                    "INSERT INTO imap_sync_state (account_id, generation, tokens_backfilled)
                     VALUES (?1, ?2, 1)
                     ON CONFLICT(account_id) DO UPDATE SET generation = excluded.generation",
                    rusqlite::params![self.account_id, next],
                )?;
                let mut journal_insert = transaction.prepare_cached(
                    "INSERT OR IGNORE INTO imap_change_journal
                        (account_id, generation, thread_id) VALUES (?1, ?2, ?3)",
                )?;
                for thread_id in &affected_hot {
                    journal_insert.execute(rusqlite::params![self.account_id, next, thread_id])?;
                }
            }

            let mut retired = to_retire;
            retired.sort();
            Ok(retired)
        })
    }

    /// The Sent backfill watermark for one mailbox: the lowest UID acquired so
    /// far WHILE the backfill is incomplete, or `None` once the whole Sent
    /// window is acquired (and `None` too when the mailbox has no sync-state
    /// row yet). It is the pending marker [`policy::sent_backfill_incomplete`]
    /// reads: a non-NULL value means cadence gating must NOT skip the mailbox,
    /// because EXISTS/UIDNEXT being unchanged does not mean there is nothing
    /// left to ACQUIRE. Returns `Ok(Some(None))` to mean "row exists, marker
    /// NULL" vs `Ok(None)` for "no row": the outer Option is row presence, the
    /// inner is the nullable column — flattened by the caller to "is there
    /// pending work", so the two collapse to the same answer (not pending).
    pub fn sent_backfill_low_uid(&self, mailbox: &str) -> DbResult<Option<i64>> {
        self.database.with_connection(|connection| {
            Ok(connection
                .query_row(
                    "SELECT backfill_low_uid
                     FROM imap_mailbox_sync_state
                     WHERE account_id = ?1 AND mailbox = ?2",
                    rusqlite::params![self.account_id, mailbox],
                    |row| row.get::<_, Option<i64>>(0),
                )
                .optional()?
                .flatten())
        })
    }

    /// Whether any mailbox still has an incomplete chunked backfill (a
    /// non-NULL watermark, see [`Self::sent_backfill_low_uid`]).
    pub fn any_backfill_incomplete(&self) -> DbResult<bool> {
        self.database.with_connection(|connection| {
            Ok(connection.query_row(
                "SELECT EXISTS(
                         SELECT 1 FROM imap_mailbox_sync_state
                         WHERE account_id = ?1 AND backfill_low_uid IS NOT NULL
                     )",
                [&self.account_id],
                |row| row.get::<_, bool>(0),
            )?)
        })
    }

    // -----------------------------------------------------------------------
    // Phase 5 run 3: search pins (schema v70). A search-acquired location is
    // PINNED so the next poll's delta does not age it out of the window and
    // delete it (`docs/imap-design.md`, "Server search"; the brief). Scoped
    // exactly like `imap_locations`: (mailbox, uidvalidity, uid).
    // -----------------------------------------------------------------------

    /// The pinned UIDs for one `(mailbox, uidvalidity)`, as the delta's pin
    /// input. Only pins under the CURRENT incarnation matter — a reset renumbers
    /// UIDs, and the caller drops the old incarnation's pins — so the lookup is
    /// scoped by uidvalidity. Returned ascending for a stable set.
    pub fn snoozed_uids(&self, mailbox: &str, uidvalidity: i64) -> DbResult<Vec<u32>> {
        self.database.with_connection(|connection| {
            let mut statement = connection.prepare("SELECT DISTINCT l.uid FROM imap_locations l
                JOIN imap_threads t ON t.account_id=l.account_id AND t.message_id=l.message_id
                JOIN conversation_snoozes s ON s.account_id=t.account_id AND json_extract(s.record_json,'$.providerThreadId')=t.thread_id
                WHERE l.account_id=?1 AND l.mailbox=?2 AND l.uidvalidity=?3 AND json_extract(s.record_json,'$.state')='active' ORDER BY l.uid")?;
            let rows = statement.query_map(rusqlite::params![self.account_id, mailbox, uidvalidity], |row| row.get::<_, i64>(0).map(|uid| uid as u32))?.collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
    }

    pub fn pinned_uids(&self, mailbox: &str, uidvalidity: i64) -> DbResult<Vec<u32>> {
        self.database.with_connection(|connection| {
            let mut statement = connection.prepare(
                "SELECT uid FROM imap_search_pins
                 WHERE account_id = ?1 AND mailbox = ?2 AND uidvalidity = ?3
                 ORDER BY uid",
            )?;
            let rows = statement
                .query_map(
                    rusqlite::params![self.account_id, mailbox, uidvalidity],
                    |row| row.get::<_, i64>(0).map(|u| u as u32),
                )?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
    }

    /// How many pins this account holds in total (across every mailbox and
    /// incarnation). The acquisition cap ([`policy::MAX_SEARCH_PINS`]) is
    /// per-account, so this is what the cap is measured against.
    #[cfg(test)]
    pub fn search_pin_count(&self) -> DbResult<usize> {
        self.database.with_connection(|connection| {
            let count: i64 = connection.query_row(
                "SELECT COUNT(*) FROM imap_search_pins WHERE account_id = ?1",
                [&self.account_id],
                |row| row.get(0),
            )?;
            Ok(count as usize)
        })
    }

    /// Whether a specific `(mailbox, uidvalidity, uid)` is already pinned. The
    /// acquire path uses this to tell a re-acquire (refresh in place, does not
    /// count against the cap) from a genuinely new pin.
    #[cfg(test)]
    pub fn is_pinned(&self, mailbox: &str, uidvalidity: i64, uid: i64) -> DbResult<bool> {
        self.database.with_connection(|connection| {
            let exists: bool = connection.query_row(
                "SELECT EXISTS(SELECT 1 FROM imap_search_pins
                    WHERE account_id = ?1 AND mailbox = ?2 AND uidvalidity = ?3 AND uid = ?4)",
                rusqlite::params![self.account_id, mailbox, uidvalidity, uid],
                |row| row.get(0),
            )?;
            Ok(exists)
        })
    }

    /// Insert or refresh one pin's `pinned_at`. Re-acquiring an already-pinned
    /// UID refreshes its timestamp (resetting the TTL) rather than inserting a
    /// duplicate. Used by the acquire round, in that round's transaction.
    #[cfg(test)]
    pub fn upsert_pin(
        &self,
        mailbox: &str,
        uidvalidity: i64,
        uid: i64,
        pinned_at: i64,
    ) -> DbResult<()> {
        self.database.with_connection(|connection| {
            connection.execute(
                "INSERT INTO imap_search_pins
                    (account_id, mailbox, uidvalidity, uid, pinned_at)
                 VALUES (?1, ?2, ?3, ?4, ?5)
                 ON CONFLICT(account_id, mailbox, uidvalidity, uid) DO UPDATE SET
                     pinned_at = excluded.pinned_at",
                rusqlite::params![self.account_id, mailbox, uidvalidity, uid, pinned_at],
            )?;
            Ok(())
        })
    }

    /// Every pin in one `(mailbox, uidvalidity)` whose `pinned_at` is at or
    /// before `cutoff` — the TTL-expired pins the sync round releases. The
    /// caller computes the cutoff with
    /// [`policy::search_pin_cutoff`] and releases each returned UID so its
    /// location follows normal window rules again. Returned ascending.
    pub fn expired_pins(&self, mailbox: &str, uidvalidity: i64, cutoff: i64) -> DbResult<Vec<u32>> {
        self.database.with_connection(|connection| {
            let mut statement = connection.prepare(
                "SELECT uid FROM imap_search_pins
                 WHERE account_id = ?1 AND mailbox = ?2 AND uidvalidity = ?3
                   AND pinned_at <= ?4
                 ORDER BY uid",
            )?;
            let rows = statement
                .query_map(
                    rusqlite::params![self.account_id, mailbox, uidvalidity, cutoff],
                    |row| row.get::<_, i64>(0).map(|u| u as u32),
                )?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
    }

    // -----------------------------------------------------------------------
    // Slice 5b-2 fair-scheduling + emptied-hot-thread grace state (schema v62).
    // -----------------------------------------------------------------------

    /// Last attempt's logical order, including failed attempts. Zero means no
    /// attempt recorded since the scheduler upgrade; independent of wall time.
    pub fn mailbox_last_attempt(&self, mailbox: &str) -> DbResult<i64> {
        self.database.with_connection(|connection| {
            Ok(connection
                .query_row(
                    "SELECT last_attempt FROM imap_mailbox_sync_state
                     WHERE account_id = ?1 AND mailbox = ?2",
                    rusqlite::params![self.account_id, mailbox],
                    |row| row.get(0),
                )
                .optional()?
                .unwrap_or(0))
        })
    }

    /// Rotate a mailbox before attempting network work, even if it fails or
    /// the connection drops. Only scheduling metadata changes: no generation,
    /// cadence counters or successful-coverage stamp is advanced.
    pub fn record_mailbox_attempt(&self, mailbox: &str) -> DbResult<()> {
        self.database.with_transaction(|transaction| {
            let next: i64 = transaction.query_row(
                "SELECT COALESCE(MAX(last_attempt), 0) + 1
                 FROM imap_mailbox_sync_state WHERE account_id = ?1",
                [&self.account_id],
                |row| row.get(0),
            )?;
            // A never-successful mailbox must not count as visited in epoch 0.
            transaction.execute(
                "INSERT INTO imap_mailbox_sync_state
                     (account_id, mailbox, last_attempt, visited_in_epoch)
                 VALUES (?1, ?2, ?3, -1)
                 ON CONFLICT(account_id, mailbox) DO UPDATE SET
                     last_attempt = excluded.last_attempt",
                rusqlite::params![self.account_id, mailbox, next],
            )?;
            Ok(())
        })
    }

    /// Last successful visit time (zero before the first success), including
    /// cadence-gate visits. Kept separate from the full-sweep clock and used
    /// to break scheduling ties for pre-upgrade rows without attempt ordering.
    pub fn mailbox_last_visited_at(&self, mailbox: &str) -> DbResult<i64> {
        self.database.with_connection(|connection| {
            Ok(connection
                .query_row(
                    "SELECT last_visited_at FROM imap_mailbox_sync_state
                     WHERE account_id = ?1 AND mailbox = ?2",
                    rusqlite::params![self.account_id, mailbox],
                    |row| row.get::<_, i64>(0),
                )
                .optional()?
                .unwrap_or(0))
        })
    }

    /// The COVERAGE EPOCH a mailbox was last successfully visited in (0 if
    /// never / no row). The scheduler prefers mailboxes whose value is below
    /// the current epoch so a coverage epoch completes deterministically.
    pub fn mailbox_visited_in_epoch(&self, mailbox: &str) -> DbResult<i64> {
        self.database.with_connection(|connection| {
            Ok(connection
                .query_row(
                    "SELECT visited_in_epoch FROM imap_mailbox_sync_state
                     WHERE account_id = ?1 AND mailbox = ?2",
                    rusqlite::params![self.account_id, mailbox],
                    |row| row.get::<_, i64>(0),
                )
                .optional()?
                .unwrap_or(0))
        })
    }

    /// The account's count of completed COVERAGE EPOCHS (0 before any / no
    /// row). A coverage epoch completes when every currently-synced mailbox
    /// (INBOX + all `synced_now` plan entries) has been successfully visited in
    /// the current epoch — measured ACROSS polls, since one poll's folder
    /// budget may be smaller than the synced-mailbox set. The emptied-hot-
    /// thread grace is measured in completed epochs, so a mailbox that is never
    /// successfully visited holds the epoch open and the grace never advances
    /// (safe: it never deletes data early). The name stays `complete_walks`;
    /// its meaning is "completed coverage epochs".
    pub fn complete_walks(&self) -> DbResult<u64> {
        self.database.with_connection(|connection| {
            let walks: i64 = connection
                .query_row(
                    "SELECT complete_walks FROM imap_sync_state WHERE account_id = ?1",
                    [&self.account_id],
                    |row| row.get(0),
                )
                .optional()?
                .unwrap_or(0);
            Ok(walks as u64)
        })
    }

    /// Advance the COVERAGE EPOCH if (and only if) every currently-synced
    /// mailbox has been successfully visited in the CURRENT epoch — i.e. its
    /// `imap_mailbox_sync_state.visited_in_epoch` equals the current
    /// `complete_walks` value. Call once at the END of each poll, passing the
    /// capped synced set (INBOX + every real entry allowed by the sync cap).
    ///
    /// Coverage is across polls: a per-poll folder budget smaller than the
    /// synced set means no single poll visits every folder, but each poll
    /// stamps the folders it DID visit with the current epoch, so the epoch
    /// completes once the union of visits over successive polls covers
    /// everything. When it completes this bumps `complete_walks` and, in the
    /// SAME transaction, journals every emptied hot thread whose grace has now
    /// expired so the engine re-fetches it and gets `NotFound`. The generation
    /// is bumped ONLY when at least one thread's grace expired — an epoch that
    /// completes with nothing newly expired is still a bookkeeping-only commit.
    ///
    /// A mailbox not yet visited in the current epoch (a folder that errored,
    /// or one newly added to the plan) holds the epoch open; this returns the
    /// unchanged generation and records nothing beyond leaving the counter put.
    /// Returns `(generation, outstanding)` where `outstanding` names the
    /// mailboxes still unvisited this epoch (empty when the epoch advanced), so
    /// the caller can log a rate-limited warning. Creates the sync-state row if
    /// absent.
    pub fn advance_coverage_epoch_if_complete(
        &self,
        synced_mailboxes: &[String],
    ) -> DbResult<(u64, Vec<String>)> {
        self.database.with_transaction(|transaction| {
            // Ensure the sync-state row exists (new account => epoch 0).
            transaction.execute(
                "INSERT OR IGNORE INTO imap_sync_state (account_id, generation, tokens_backfilled, complete_walks)
                 VALUES (?1, 0, 1, 0)",
                [&self.account_id],
            )?;
            let epoch: i64 = transaction.query_row(
                "SELECT complete_walks FROM imap_sync_state WHERE account_id = ?1",
                [&self.account_id],
                |row| row.get(0),
            )?;
            let current_gen: i64 = transaction.query_row(
                "SELECT generation FROM imap_sync_state WHERE account_id = ?1",
                [&self.account_id],
                |row| row.get(0),
            )?;

            // Which synced mailboxes have NOT been visited in the current epoch?
            let mut outstanding: Vec<String> = Vec::new();
            for mailbox in synced_mailboxes {
                let visited: Option<i64> = transaction
                    .query_row(
                        "SELECT visited_in_epoch FROM imap_mailbox_sync_state
                         WHERE account_id = ?1 AND mailbox = ?2",
                        rusqlite::params![self.account_id, mailbox],
                        |row| row.get(0),
                    )
                    .optional()?;
                if visited != Some(epoch) {
                    outstanding.push(mailbox.clone());
                }
            }
            if !outstanding.is_empty() {
                // Coverage incomplete: hold the epoch open, bump nothing.
                return Ok((current_gen as u64, outstanding));
            }

            // Coverage complete: advance the epoch.
            let next_epoch = epoch + 1;
            transaction.execute(
                "UPDATE imap_sync_state SET complete_walks = ?2 WHERE account_id = ?1",
                rusqlite::params![self.account_id, next_epoch],
            )?;

            // Emptied hot threads whose grace has now expired: journal them so
            // the engine re-fetches and deletes. The grace boundary (measured
            // in completed epochs) is
            // `completed_epochs - emptied_at_walk >= EMPTIED_THREAD_GRACE_WALKS`.
            let expired: Vec<String> = {
                let threshold = next_epoch - policy::EMPTIED_THREAD_GRACE_WALKS as i64;
                let mut statement = transaction.prepare(
                    "SELECT thread_id FROM imap_hot_threads
                     WHERE account_id = ?1
                       AND emptied_at_walk IS NOT NULL
                       AND expiry_journaled = 0
                       AND emptied_at_walk <= ?2
                     ORDER BY thread_id",
                )?;
                let rows = statement
                    .query_map(rusqlite::params![self.account_id, threshold], |row| {
                        row.get::<_, String>(0)
                    })?
                    .collect::<Result<Vec<_>, _>>()?;
                rows
            };
            if expired.is_empty() {
                // Epoch advanced but nothing newly expired — do NOT bump the
                // generation or touch the journal (bookkeeping-only commit).
                return Ok((current_gen as u64, Vec::new()));
            }
            // Something expired: bump the generation and journal each expired
            // thread under the new generation, in this same transaction.
            let next_gen = current_gen + 1;
            transaction.execute(
                "UPDATE imap_sync_state SET generation = ?2 WHERE account_id = ?1",
                rusqlite::params![self.account_id, next_gen],
            )?;
            for thread_id in &expired {
                transaction.execute(
                    "INSERT OR IGNORE INTO imap_change_journal
                        (account_id, generation, thread_id) VALUES (?1, ?2, ?3)",
                    rusqlite::params![self.account_id, next_gen, thread_id],
                )?;
                transaction.execute(
                    "UPDATE imap_hot_threads SET expiry_journaled = 1
                     WHERE account_id = ?1 AND thread_id = ?2",
                    rusqlite::params![self.account_id, thread_id],
                )?;
            }
            Ok((next_gen as u64, Vec::new()))
        })
    }

    /// The emptied-marker for a hot thread: `Ok(Some(walk))` when the thread is
    /// currently marked empty (observed with zero locations at that complete-
    /// walk count), `Ok(None)` when it is not marked empty (or is not a hot
    /// thread). Resolves the id through the alias chain so the survivor's
    /// marker is read.
    pub fn hot_thread_emptied_at_walk(&self, thread_id: &str) -> DbResult<Option<u64>> {
        self.database.with_connection(|connection| {
            let resolved = self.resolve_thread_alias_conn(connection, thread_id)?;
            Ok(connection
                .query_row(
                    "SELECT emptied_at_walk FROM imap_hot_threads
                     WHERE account_id = ?1 AND thread_id = ?2",
                    rusqlite::params![self.account_id, resolved],
                    |row| row.get::<_, Option<i64>>(0),
                )
                .optional()?
                .flatten()
                .map(|value| value as u64))
        })
    }

    /// Mark a hot thread first-observed-empty at `walk` IF it has no marker
    /// yet; a thread already marked keeps its ORIGINAL (earlier) walk, so the
    /// grace is counted from when it was first seen empty, not re-observed.
    /// A no-op for a thread with no `imap_hot_threads` row (a cold thread is
    /// never journaled, so the grace never applies to it). Resolves aliases.
    pub fn mark_hot_thread_emptied(&self, thread_id: &str, walk: u64) -> DbResult<()> {
        self.database.with_connection(|connection| {
            let resolved = self.resolve_thread_alias_conn(connection, thread_id)?;
            connection.execute(
                "UPDATE imap_hot_threads SET emptied_at_walk = ?3, expiry_journaled = 0
                 WHERE account_id = ?1 AND thread_id = ?2 AND emptied_at_walk IS NULL",
                rusqlite::params![self.account_id, resolved, walk as i64],
            )?;
            Ok(())
        })
    }

    /// Clear a hot thread's emptied-marker (it regained a location). Resolves
    /// aliases; a no-op when there is no marker or no row.
    pub fn clear_hot_thread_emptied(&self, thread_id: &str) -> DbResult<()> {
        self.database.with_connection(|connection| {
            let resolved = self.resolve_thread_alias_conn(connection, thread_id)?;
            connection.execute(
                "UPDATE imap_hot_threads SET emptied_at_walk = NULL, expiry_journaled = 0
                 WHERE account_id = ?1 AND thread_id = ?2",
                rusqlite::params![self.account_id, resolved],
            )?;
            Ok(())
        })
    }

    /// Whether a thread is currently marked hot (has, or ever had, a location
    /// in INBOX or Sent).
    pub fn is_thread_hot(&self, thread_id: &str) -> DbResult<bool> {
        self.database
            .with_connection(|connection| self.is_thread_hot_conn(connection, thread_id))
    }

    /// A merge inherits hotness from any member, including a marker left on
    /// a retired id by an earlier version. The reverse traversal is indexed
    /// and UNION makes corrupt cycles finite.
    fn is_thread_hot_conn(
        &self,
        connection: &rusqlite::Connection,
        thread_id: &str,
    ) -> DbResult<bool> {
        let resolved = self.resolve_thread_alias_conn(connection, thread_id)?;
        self.is_resolved_thread_family_hot(connection, &resolved)
    }

    fn is_resolved_thread_family_hot(
        &self,
        connection: &rusqlite::Connection,
        thread_id: &str,
    ) -> DbResult<bool> {
        Ok(connection
            .prepare_cached(
                "WITH RECURSIVE family(thread_id) AS (
                 VALUES (?2)
                 UNION
                 SELECT a.old_id FROM family f
                 CROSS JOIN imap_thread_aliases a ON a.new_id = f.thread_id
                 WHERE a.account_id = ?1
             )
             SELECT EXISTS (
                 SELECT 1 FROM family f
                 CROSS JOIN imap_hot_threads h
                   ON h.account_id = ?1 AND h.thread_id = f.thread_id
             )",
            )?
            .query_row(rusqlite::params![self.account_id, thread_id], |row| {
                row.get(0)
            })?)
    }

    /// Apply one sync round's writes in a SINGLE transaction. This is the
    /// at-least-once anchor: locations, flag updates, deletions, thread
    /// assignments, aliases, the journal append AND the generation bump all
    /// commit together, so a round that fails before this call leaves durable
    /// state exactly as the previous round left it (body-cache puts aside,
    /// which are rebuildable and deduplicated by stable id).
    ///
    /// Each newly-assigned thread records a `created_generation` so thread age
    /// is a persisted fact, not a hash ordering: a thread's creation
    /// generation is the minimum across its messages, and an existing thread
    /// keeps its earliest. Returns the new generation.
    ///
    /// An empty round (nothing changed) is a no-op that returns the CURRENT
    /// generation without bumping it or writing the journal — see
    /// [`SyncRoundWrite::is_empty`].
    pub fn commit_sync_round(&self, round: &SyncRoundWrite) -> DbResult<u64> {
        // A custom flag on a located message is a keyword label. Compare the
        // keyword set only for rounds that carry one, so quiet rounds do not
        // scan every location.
        let carries_keyword = round
            .locations
            .iter()
            .any(|location| has_keyword_flag(&location.flags_json));
        let before = carries_keyword
            .then(|| self.known_keywords().ok().map(BTreeSet::from_iter))
            .flatten();
        let generation = self.commit_sync_round_inner(round)?;
        if let Some(before) = before {
            if self
                .known_keywords()
                .map_or(true, |after| BTreeSet::from_iter(after) != before)
            {
                self.note_labels_changed();
            }
        }
        Ok(generation)
    }

    fn commit_sync_round_inner(&self, round: &SyncRoundWrite) -> DbResult<u64> {
        self.database.with_transaction(|transaction| {
            let current: i64 = transaction
                .query_row(
                    "SELECT generation FROM imap_sync_state WHERE account_id = ?1",
                    [&self.account_id],
                    |row| row.get(0),
                )
                .optional()?
                .unwrap_or(0);

            // Idle round: do not bump the generation or touch the journal.
            if round.is_empty() {
                // Still persist per-mailbox cadence counters so an unchanged
                // folder records that it was examined/swept — this does NOT
                // move the generation (item 4).
                Self::apply_mailbox_state_row(transaction, &self.account_id, round)?;
                // Pins are metadata and may be written on an otherwise-empty
                // round (a TTL-release-only round, or a re-pin that found the
                // location already current).
                Self::apply_pins(transaction, &self.account_id, round)?;
                return Ok(current as u64);
            }

            let next = current + 1;
            for (message_id, labels) in &round.label_snapshots {
                transaction.execute("INSERT INTO imap_label_snapshots VALUES(?1,?2,?3)
                    ON CONFLICT(account_id,message_id) DO UPDATE SET labels_json=excluded.labels_json",
                    rusqlite::params![self.account_id, message_id,
                        serde_json::to_string(labels).map_err(super::serialization_error)?])?;
            }
            // A brand-new account's row is born `tokens_backfilled = 1`: this
            // run writes tokens at assignment, so a new account never has
            // token-less threads and must not trigger the upgrade backfill. An
            // existing row keeps whatever the migration/backfill left.
            transaction.execute(
                "INSERT INTO imap_sync_state (account_id, generation, tokens_backfilled)
                 VALUES (?1, ?2, 1)
                 ON CONFLICT(account_id) DO UPDATE SET generation = excluded.generation",
                rusqlite::params![self.account_id, next],
            )?;

            // Location writes (new mail + flag updates) and deletions, so the
            // next round's local view already reflects this round even if a
            // LATER round fails: everything a round decides is applied together.
            for location in &round.locations {
                transaction.execute(
                    "INSERT INTO imap_locations
                        (account_id, mailbox, uidvalidity, uid, message_id, flags_json, modseq)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
                     ON CONFLICT(account_id, mailbox, uidvalidity, uid) DO UPDATE SET
                         message_id = excluded.message_id,
                         flags_json = excluded.flags_json,
                         modseq = excluded.modseq",
                    rusqlite::params![
                        self.account_id,
                        location.mailbox,
                        location.uidvalidity,
                        location.uid,
                        location.message_id,
                        location.flags_json,
                        location.modseq,
                    ],
                )?;
            }
            for (mailbox, uidvalidity, uid) in &round.deletions {
                transaction.execute(
                    "DELETE FROM imap_locations
                     WHERE account_id = ?1 AND mailbox = ?2 AND uidvalidity = ?3 AND uid = ?4",
                    rusqlite::params![self.account_id, mailbox, uidvalidity, uid],
                )?;
            }

            for (message_id, thread_id) in &round.thread_assignments {
                // A thread's creation generation is the earliest generation any
                // of its messages was assigned: an existing thread keeps its
                // recorded minimum; a brand-new thread is created at `next`.
                let existing: Option<i64> = transaction
                    .query_row(
                        "SELECT MIN(created_generation) FROM imap_threads
                         WHERE account_id = ?1 AND thread_id = ?2",
                        rusqlite::params![self.account_id, thread_id],
                        |row| row.get(0),
                    )
                    .optional()?
                    .flatten();
                let created = existing.unwrap_or(next);
                transaction.execute(
                    "INSERT INTO imap_threads (account_id, message_id, thread_id, created_generation)
                     VALUES (?1, ?2, ?3, ?4)
                     ON CONFLICT(account_id, message_id) DO UPDATE SET
                         thread_id = excluded.thread_id",
                    rusqlite::params![self.account_id, message_id, thread_id, created],
                )?;
            }
            // Persisted threading tokens for each newly-assigned message, in
            // the SAME transaction as the assignment so a failed round writes
            // no tokens. Keyed by message id (not thread id), so a merge that
            // re-points threads below leaves these rows correct.
            for (message_id, tokens) in &round.message_tokens {
                for token in tokens {
                    transaction.execute(
                        "INSERT OR IGNORE INTO imap_message_tokens
                            (account_id, message_id, token) VALUES (?1, ?2, ?3)",
                        rusqlite::params![self.account_id, message_id, token],
                    )?;
                }
            }
            for (old_id, new_id) in &round.aliases {
                // Move pre-existing members as well as this round's assignments.
                // Alias order follows merge order, so chained merges move again.
                transaction.execute(
                    "UPDATE imap_threads SET thread_id = ?3
                     WHERE account_id = ?1 AND thread_id = ?2",
                    rusqlite::params![self.account_id, old_id, new_id],
                )?;
                transaction.execute(
                    "INSERT INTO imap_thread_aliases (account_id, old_id, new_id)
                     VALUES (?1, ?2, ?3)
                     ON CONFLICT(account_id, old_id) DO UPDATE SET new_id = excluded.new_id",
                    rusqlite::params![self.account_id, old_id, new_id],
                )?;
            }
            // Hot threads: a location in INBOX or Sent appeared this round.
            // Inserted in the SAME transaction as that location (item 5), so a
            // failed round records neither. Idempotent on the PK, and resolve
            // through the alias chain so a survivor of a merge stays hot.
            for thread_id in &round.hot_threads {
                let resolved = self.resolve_thread_alias_conn(transaction, thread_id)?;
                transaction.execute(
                    "INSERT OR IGNORE INTO imap_hot_threads (account_id, thread_id)
                     VALUES (?1, ?2)",
                    rusqlite::params![self.account_id, resolved],
                )?;
            }
            // Resolve hotness AFTER all aliases and newly-hot markers are in
            // place. Both ids of a hot merge must reach the engine, even when
            // the survivor was cold before this transaction. Materialize its
            // inherited marker in the same atomic round as the merge.
            let mut changed: std::collections::BTreeSet<String> =
                round.changed_threads.iter().cloned().collect();
            for (old_id, new_id) in &round.aliases {
                let survivor = self.resolve_thread_alias_conn(transaction, new_id)?;
                if self.is_resolved_thread_family_hot(transaction, &survivor)? {
                    transaction.execute(
                        "INSERT OR IGNORE INTO imap_hot_threads (account_id, thread_id)
                         VALUES (?1, ?2)",
                        rusqlite::params![self.account_id, survivor],
                    )?;
                    changed.insert(old_id.clone());
                    changed.insert(new_id.clone());
                    changed.insert(survivor);
                }
            }
            for thread_id in changed {
                transaction.execute(
                    "INSERT OR IGNORE INTO imap_change_journal
                        (account_id, generation, thread_id) VALUES (?1, ?2, ?3)",
                    rusqlite::params![self.account_id, next, thread_id],
                )?;
            }
            // Per-mailbox cadence counters, in the same atomic round.
            Self::apply_mailbox_state_row(transaction, &self.account_id, round)?;
            Self::apply_pins(transaction, &self.account_id, round)?;
            Ok(next as u64)
        })
    }

    /// Persist a batch of LIST-STATUS skip rounds in ONE transaction: for
    /// each round, upsert its `imap_mailbox_sync_state` row (counters, sweep
    /// and visit clocks, coverage-epoch stamp) and apply its CONDSTORE
    /// modseq watermark, exactly as an idle round's mailbox state is written
    /// by [`Self::commit_sync_round`]. A skip batch exists because LIST-STATUS
    /// proved each folder unchanged without examining it, so — like an idle
    /// round — it must never bump `imap_sync_state.generation` or write
    /// journal rows; the folders' coverage stamps are what let the epoch
    /// complete.
    ///
    /// Every round must be empty ([`SyncRoundWrite::is_empty`]): a round
    /// carrying content writes is a programming error here (content commits
    /// through `commit_sync_round`, one mailbox at a time), and the whole
    /// batch is refused — and rolled back — rather than partly applied. An
    /// empty slice is a no-op. Rounds without `mailbox_state` have no folder
    /// row to stamp and are skipped.
    pub fn record_skipped_mailboxes(&self, rounds: &[SyncRoundWrite]) -> DbResult<()> {
        if rounds.is_empty() {
            return Ok(());
        }
        self.database.with_transaction(|transaction| {
            for round in rounds {
                if !round.is_empty() {
                    return Err(DatabaseError::invalid(
                        "record_skipped_mailboxes only accepts empty skip rounds",
                    ));
                }
                Self::apply_mailbox_state_row(transaction, &self.account_id, round)?;
            }
            Ok(())
        })
    }

    /// Upsert one round's per-mailbox cadence row — counters, sweep/visit
    /// clocks and coverage stamp — plus its Sent backfill watermark and
    /// CONDSTORE modseq, inside the caller's transaction. Shared by both
    /// `commit_sync_round` branches (an idle round writes ONLY this row; a
    /// content round writes it in the same atomic commit as its locations)
    /// and by [`Self::record_skipped_mailboxes`]. A round without
    /// `mailbox_state` writes nothing.
    fn apply_mailbox_state_row(
        connection: &rusqlite::Connection,
        account_id: &str,
        round: &SyncRoundWrite,
    ) -> rusqlite::Result<()> {
        if let Some((
            mailbox,
            last_exists,
            last_uidnext,
            last_sweep_at,
            last_visited_at,
            visited_in_epoch,
        )) = &round.mailbox_state
        {
            connection.execute(
                "INSERT INTO imap_mailbox_sync_state
                    (account_id, mailbox, last_exists, last_uidnext, last_sweep_at, last_visited_at, visited_in_epoch)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
                 ON CONFLICT(account_id, mailbox) DO UPDATE SET
                     last_exists = excluded.last_exists,
                     last_uidnext = excluded.last_uidnext,
                     last_sweep_at = excluded.last_sweep_at,
                     last_visited_at = excluded.last_visited_at,
                     visited_in_epoch = excluded.visited_in_epoch",
                rusqlite::params![
                    account_id,
                    mailbox,
                    last_exists,
                    last_uidnext,
                    last_sweep_at,
                    last_visited_at,
                    visited_in_epoch
                ],
            )?;
            Self::apply_sent_backfill_low_uid(connection, account_id, mailbox, round)?;
            Self::apply_mailbox_modseq(connection, account_id, mailbox, round)?;
        }
        Ok(())
    }

    /// Apply a round's optional Sent backfill watermark to the mailbox's
    /// `imap_mailbox_sync_state` row (already upserted by the caller). A `None`
    /// request leaves the column untouched; `Some(value)` sets it (NULL marks
    /// the backfill complete, a UID marks it in progress at that low-water
    /// mark). Runs inside the round's transaction, so the watermark commits
    /// atomically with the chunk's locations.
    fn apply_sent_backfill_low_uid(
        connection: &rusqlite::Connection,
        account_id: &str,
        mailbox: &str,
        round: &SyncRoundWrite,
    ) -> rusqlite::Result<()> {
        if let Some(value) = round.sent_backfill_low_uid {
            connection.execute(
                "UPDATE imap_mailbox_sync_state SET backfill_low_uid = ?3
                 WHERE account_id = ?1 AND mailbox = ?2",
                rusqlite::params![account_id, mailbox, value],
            )?;
        }
        Ok(())
    }

    /// Record the round's CONDSTORE watermark on its `mailbox_state` row. A
    /// round without one clears it, so the next visit compares flags in full.
    fn apply_mailbox_modseq(
        connection: &rusqlite::Connection,
        account_id: &str,
        mailbox: &str,
        round: &SyncRoundWrite,
    ) -> rusqlite::Result<()> {
        let (uidvalidity, modseq) = round.mailbox_modseq.unzip();
        connection.execute(
            "UPDATE imap_mailbox_sync_state SET modseq_uidvalidity = ?3, highestmodseq = ?4
             WHERE account_id = ?1 AND mailbox = ?2",
            rusqlite::params![account_id, mailbox, uidvalidity, modseq],
        )?;
        Ok(())
    }

    /// Apply a round's search-pin writes (schema v70) in the round's
    /// transaction: insert-or-refresh each `pin_upserts` entry (re-pinning
    /// refreshes `pinned_at`, resetting the TTL) and delete each `pin_releases`
    /// entry. Pins commit atomically with the locations they protect, so a
    /// failed acquire round records neither. Releases run AFTER upserts so a
    /// round that both re-pins and releases the same UID (never expected) ends
    /// released rather than pinned — the conservative choice.
    fn apply_pins(
        connection: &rusqlite::Connection,
        account_id: &str,
        round: &SyncRoundWrite,
    ) -> rusqlite::Result<()> {
        for (mailbox, uidvalidity, uid, pinned_at) in &round.pin_upserts {
            connection.execute(
                "INSERT INTO imap_search_pins
                    (account_id, mailbox, uidvalidity, uid, pinned_at)
                 VALUES (?1, ?2, ?3, ?4, ?5)
                 ON CONFLICT(account_id, mailbox, uidvalidity, uid) DO UPDATE SET
                     pinned_at = excluded.pinned_at",
                rusqlite::params![account_id, mailbox, uidvalidity, uid, pinned_at],
            )?;
        }
        for (mailbox, uidvalidity, uid) in &round.pin_releases {
            connection.execute(
                "DELETE FROM imap_search_pins
                 WHERE account_id = ?1 AND mailbox = ?2 AND uidvalidity = ?3 AND uid = ?4",
                rusqlite::params![account_id, mailbox, uidvalidity, uid],
            )?;
        }
        Ok(())
    }

    pub fn thread_aliases(&self) -> DbResult<Vec<(String, String)>> {
        let old_ids = self.database.with_connection(|connection| {
            let mut statement = connection.prepare(
                "SELECT old_id FROM imap_thread_aliases WHERE account_id = ?1 ORDER BY old_id",
            )?;
            let rows = statement.query_map([&self.account_id], |row| row.get::<_, String>(0))?;
            Ok(rows.collect::<Result<Vec<_>, _>>()?)
        })?;
        old_ids
            .into_iter()
            .map(|old| {
                let canonical = self.resolve_thread_alias(&old)?;
                Ok((old, canonical))
            })
            .collect()
    }

    /// A thread's persisted creation generation (the minimum across its
    /// messages), used to decide which of two threads is older on a merge. A
    /// thread with no rows yet returns `None`.
    #[cfg(test)]
    pub fn thread_created_generation(&self, thread_id: &str) -> DbResult<Option<u64>> {
        self.database.with_connection(|connection| {
            let created: Option<i64> = connection
                .query_row(
                    "SELECT MIN(created_generation) FROM imap_threads
                     WHERE account_id = ?1 AND thread_id = ?2",
                    rusqlite::params![self.account_id, thread_id],
                    |row| row.get(0),
                )
                .optional()?
                .flatten();
            Ok(created.map(|value| value as u64))
        })
    }

    /// Prune journal rows older than the retention bound relative to the
    /// current generation, so the journal does not grow without limit. A
    /// cursor pointing at a pruned generation is answered with
    /// `InvalidCursor` by [`policy::journal_cursor_is_answerable`].
    pub fn prune_journal(&self) -> DbResult<()> {
        self.database.with_connection(|connection| {
            let current: i64 = connection
                .query_row(
                    "SELECT generation FROM imap_sync_state WHERE account_id = ?1",
                    [&self.account_id],
                    |row| row.get(0),
                )
                .optional()?
                .unwrap_or(0);
            let oldest_kept = current.saturating_sub(policy::JOURNAL_RETENTION_GENERATIONS as i64);
            connection.execute(
                "DELETE FROM imap_change_journal
                 WHERE account_id = ?1 AND generation < ?2",
                rusqlite::params![self.account_id, oldest_kept],
            )?;
            Ok(())
        })
    }
}

pub(super) fn native_label_model_on(
    c: &rusqlite::Connection,
    account: &str,
) -> DbResult<Option<crate::provider::LabelModel>> {
    let mut support: Option<bool> = c.query_row("SELECT native_labels FROM imap_server_capabilities WHERE account_id=?1 AND native_labels_seen=1",
        [account], |row| row.get(0)).optional()?;
    // Upgraded accounts may already have authoritative snapshots from before
    // capability caching existed. Keep their native semantics, but wait for
    // fresh negotiation before advertising writable labels.
    if support.is_none()
        && c.query_row(
            "SELECT EXISTS(SELECT 1 FROM imap_label_snapshots WHERE account_id=?1)",
            [account],
            |row| row.get::<_, bool>(0),
        )?
    {
        support = Some(false);
    }
    Ok(support.map(|supported| {
        if supported {
            crate::provider::LabelModel::ImapNativeLabels
        } else {
            crate::provider::LabelModel::ImapNoUserLabels
        }
    }))
}

/// The writes one sync round applies atomically through
/// [`ImapStateStore::commit_sync_round`].
///
/// Every mutation a round makes to durable sync state is carried here and
/// applied in a SINGLE transaction, so a round that fails part-way (a dropped
/// connection on a later batch) leaves NOTHING written: the next round sees the
/// same prior state and redoes the work. Body-cache puts are the one exception
/// — they happen eagerly during fetch because the cache is rebuildable and is
/// keyed by the stable id, so a re-fetched body is deduplicated, never
/// double-counted.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SyncRoundWrite {
    /// Complete authoritative label sets observed during this atomic round.
    pub label_snapshots: Vec<(String, Vec<String>)>,
    /// Location rows to insert or update (new mail and flag changes alike).
    pub locations: Vec<ImapLocation>,
    /// `(mailbox, uidvalidity, uid)` location rows to delete (expunged).
    pub deletions: Vec<(String, i64, i64)>,
    /// `(message_id, thread_id)` rows to upsert into `imap_threads`.
    pub thread_assignments: Vec<(String, String)>,
    /// `(message_id, [token, …])` rows to upsert into `imap_message_tokens`:
    /// the exact token set the threader used for each newly-assigned message
    /// (its stable id, normalized `Message-ID`, and capped ancestry). Written
    /// in the SAME transaction as the assignment, so a failed round leaves no
    /// token rows (the at-least-once contract). A message already carrying
    /// tokens from an earlier round need not reappear here.
    pub message_tokens: Vec<(String, Vec<String>)>,
    /// `(old_id, new_id)` merge aliases to record.
    pub aliases: Vec<(String, String)>,
    /// Thread ids whose content or labels changed this round, appended to the
    /// journal under the new generation.
    pub changed_threads: Vec<String>,
    /// Thread ids that became (or are confirmed) HOT this round — a location in
    /// INBOX or Sent appeared. Inserted into `imap_hot_threads` in the SAME
    /// transaction as the location that makes them hot (Slice 5b-1).
    pub hot_threads: Vec<String>,
    /// Optional per-mailbox cadence state to persist this round:
    /// `(mailbox, last_exists, last_uidnext, last_sweep_at, last_visited_at,
    /// visited_in_epoch)`. Written even for an otherwise-empty round (an
    /// unchanged folder still records that it was examined / visited), WITHOUT
    /// bumping the generation. `last_visited_at` is the VISIT clock the fair
    /// scheduler (Slice 5b-2) orders by: it advances every time the mailbox is
    /// examined, INCLUDING a cadence-gate no-op visit, whereas `last_sweep_at`
    /// advances only on a full sweep — so least-recently-visited ordering never
    /// starves a mailbox the cadence gate keeps skipping. `visited_in_epoch` is
    /// the COVERAGE-EPOCH this mailbox was last successfully visited in; a
    /// coverage epoch completes (advancing `complete_walks`) only when every
    /// currently-synced mailbox has been visited in the current epoch, so
    /// coverage is measured ACROSS polls — a budget that cannot visit every
    /// folder in one poll still completes an epoch over several.
    pub mailbox_state: Option<(String, i64, i64, i64, i64, i64)>,
    /// Optional Sent backfill watermark write, applied to the SAME
    /// `imap_mailbox_sync_state` row as `mailbox_state` and in the SAME
    /// transaction as this round's acquired chunk (so progress is exactly as
    /// crash-safe as the locations it accompanies). The outer `Option` is
    /// "touch the column?"; the inner is the nullable value:
    /// `None` → leave `backfill_low_uid` unchanged;
    /// `Some(Some(uid))` → set it to `uid` (backfill still in progress, this
    /// is the lowest UID acquired so far); `Some(None)` → set it NULL (the
    /// whole Sent window is acquired, backfill complete). Requires
    /// `mailbox_state` to be set for the same mailbox (the watermark lives on
    /// that row); ignored otherwise.
    pub sent_backfill_low_uid: Option<Option<i64>>,
    /// The CONDSTORE watermark `(uidvalidity, highestmodseq)` this round
    /// reconciled the mailbox to, written to the `mailbox_state` row in the
    /// same transaction. `None` clears it. Ignored without `mailbox_state`.
    pub mailbox_modseq: Option<(i64, i64)>,
    /// Search pins to insert or refresh this round (schema v70, Phase 5 run 3):
    /// `(mailbox, uidvalidity, uid, pinned_at)`. Written in the SAME
    /// transaction as the acquired locations they protect, so a failed acquire
    /// round records neither the location nor its pin. Re-pinning an existing
    /// UID refreshes its `pinned_at` (resetting the TTL). Like `mailbox_state`,
    /// a pin write is METADATA and is deliberately NOT counted by [`is_empty`]:
    /// pinning alone does not bump the generation.
    pub pin_upserts: Vec<(String, i64, i64, i64)>,
    /// Search pins to release this round: `(mailbox, uidvalidity, uid)`. The
    /// delta reports a pinned UID deleted when the server expunged it; its pin
    /// is released here in the same transaction as the location deletion. TTL
    /// release also goes through this. Not counted by [`is_empty`].
    pub pin_releases: Vec<(String, i64, i64)>,
}

/// Whether a location's flag array holds a custom keyword (neither a system
/// flag nor a `$` keyword).
fn has_keyword_flag(flags_json: &str) -> bool {
    serde_json::from_str::<Vec<serde_json::Value>>(flags_json)
        .unwrap_or_default()
        .iter()
        .filter_map(serde_json::Value::as_str)
        .any(|flag| !flag.starts_with('$') && !flag.starts_with('\\'))
}

impl SyncRoundWrite {
    /// Whether this round changed anything that must bump the generation /
    /// touch the journal. An idle poll (no new mail, no flag change, no
    /// deletion, no threading effect, no newly-hot thread) is empty — the
    /// provider skips the generation/journal work. `mailbox_state` is
    /// DELIBERATELY not counted here: persisting a folder's cadence counters is
    /// not a content change and must not bump the generation (item 4 / idle
    /// rounds), so it is written separately in `commit_sync_round`. Pin
    /// upserts/releases are likewise metadata (schema v70) and are not counted:
    /// a round that only (re)pins or TTL-releases does not bump the generation.
    pub fn is_empty(&self) -> bool {
        self.label_snapshots.is_empty()
            && self.locations.is_empty()
            && self.deletions.is_empty()
            && self.thread_assignments.is_empty()
            && self.aliases.is_empty()
            && self.changed_threads.is_empty()
            && self.hot_threads.is_empty()
    }
}

/// Writes (insert-or-replace) one account's settings row on a connection,
/// reused by the store's `save` and by the settings-transfer import so the
/// column list lives in exactly one place.
pub fn write_settings_row(
    connection: &rusqlite::Connection,
    account_id: &str,
    settings: &ImapAccountSettings,
) -> DbResult<()> {
    let mailbox_overrides = serde_json::to_string(&settings.mailbox_overrides)
        .map_err(crate::db::serialization_error)?;
    let identities =
        serde_json::to_string(&settings.identities).map_err(crate::db::serialization_error)?;
    let pins = serde_json::to_string(&settings.pinned_fingerprints)
        .map_err(crate::db::serialization_error)?;
    connection.execute(
        "INSERT INTO imap_account_settings(
             account_id, imap_host, imap_port, imap_security, imap_username,
             smtp_host, smtp_port, smtp_security, smtp_username,
             mailbox_overrides_json, archive_mailbox, label_storage, label_container,
             identities_json, pinned_fingerprints_json, server_saves_sent,
             attachment_download_mode, auth_method)
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18)
         ON CONFLICT(account_id) DO UPDATE SET
             imap_host = excluded.imap_host,
             imap_port = excluded.imap_port,
             imap_security = excluded.imap_security,
             imap_username = excluded.imap_username,
             smtp_host = excluded.smtp_host,
             smtp_port = excluded.smtp_port,
             smtp_security = excluded.smtp_security,
             smtp_username = excluded.smtp_username,
             mailbox_overrides_json = excluded.mailbox_overrides_json,
             archive_mailbox = excluded.archive_mailbox,
             label_storage = excluded.label_storage,
             label_container = excluded.label_container,
             identities_json = excluded.identities_json,
             pinned_fingerprints_json = excluded.pinned_fingerprints_json,
             server_saves_sent = excluded.server_saves_sent,
             attachment_download_mode = excluded.attachment_download_mode,
             auth_method = excluded.auth_method",
        rusqlite::params![
            account_id,
            settings.imap_host,
            settings.imap_port as i64,
            settings.imap_security.as_str(),
            settings.imap_username,
            settings.smtp_host,
            settings.smtp_port as i64,
            settings.smtp_security.as_str(),
            settings.smtp_username,
            mailbox_overrides,
            settings.archive_mailbox,
            settings.label_storage.as_str(),
            settings.label_container,
            identities,
            pins,
            settings.server_saves_sent as i64,
            settings.attachment_download_mode.as_str(),
            settings.auth_method.as_str(),
        ],
    )?;
    Ok(())
}

/// Reads one account's settings row on a connection, or `None` when absent.
pub fn read_settings_row(
    connection: &rusqlite::Connection,
    account_id: &str,
) -> DbResult<Option<ImapAccountSettings>> {
    let row = connection
        .query_row(
            "SELECT imap_host, imap_port, imap_security, imap_username,
                    smtp_host, smtp_port, smtp_security, smtp_username,
                    mailbox_overrides_json, archive_mailbox, label_storage, label_container,
                    identities_json, pinned_fingerprints_json, server_saves_sent,
                    attachment_download_mode, auth_method
             FROM imap_account_settings WHERE account_id = ?1",
            [account_id],
            |row| {
                Ok(RawSettingsRow {
                    imap_host: row.get(0)?,
                    imap_port: row.get::<_, i64>(1)?,
                    imap_security: row.get(2)?,
                    imap_username: row.get(3)?,
                    smtp_host: row.get(4)?,
                    smtp_port: row.get::<_, i64>(5)?,
                    smtp_security: row.get(6)?,
                    smtp_username: row.get(7)?,
                    mailbox_overrides_json: row.get(8)?,
                    archive_mailbox: row.get(9)?,
                    label_storage: row.get(10)?,
                    label_container: row.get(11)?,
                    identities_json: row.get(12)?,
                    pinned_fingerprints_json: row.get(13)?,
                    server_saves_sent: row.get::<_, i64>(14)? != 0,
                    attachment_download_mode: row.get(15)?,
                    auth_method: row.get(16)?,
                })
            },
        )
        .optional()?;
    match row {
        None => Ok(None),
        Some(raw) => raw
            .into_settings()
            .map(Some)
            .map_err(crate::db::DatabaseError::corrupt),
    }
}

/// The raw column values before JSON/enum decoding, so the `query_row` closure
/// stays a pure `rusqlite` read and all fallible parsing happens after.
struct RawSettingsRow {
    imap_host: String,
    imap_port: i64,
    imap_security: String,
    imap_username: String,
    smtp_host: String,
    smtp_port: i64,
    smtp_security: String,
    smtp_username: String,
    mailbox_overrides_json: String,
    archive_mailbox: Option<String>,
    label_storage: String,
    label_container: Option<String>,
    identities_json: String,
    pinned_fingerprints_json: String,
    server_saves_sent: bool,
    attachment_download_mode: String,
    auth_method: String,
}

impl RawSettingsRow {
    fn into_settings(self) -> Result<ImapAccountSettings, String> {
        let imap_security = SecurityMode::parse(&self.imap_security)
            .ok_or_else(|| format!("unknown IMAP security mode: {}", self.imap_security))?;
        let smtp_security = SecurityMode::parse(&self.smtp_security)
            .ok_or_else(|| format!("unknown SMTP security mode: {}", self.smtp_security))?;
        let label_storage = LabelStorage::parse(&self.label_storage)
            .ok_or_else(|| format!("unknown label storage: {}", self.label_storage))?;
        let attachment_download_mode =
            AttachmentDownloadMode::parse(&self.attachment_download_mode).ok_or_else(|| {
                format!(
                    "unknown attachment download mode: {}",
                    self.attachment_download_mode
                )
            })?;
        let auth_method = crate::provider::imap::ImapAuthMethod::parse(&self.auth_method)
            .ok_or_else(|| format!("unknown IMAP auth method: {}", self.auth_method))?;
        let imap_port = u16::try_from(self.imap_port)
            .map_err(|_| format!("IMAP port out of range: {}", self.imap_port))?;
        let smtp_port = u16::try_from(self.smtp_port)
            .map_err(|_| format!("SMTP port out of range: {}", self.smtp_port))?;
        let mailbox_overrides =
            serde_json::from_str(&self.mailbox_overrides_json).map_err(|e| e.to_string())?;
        let identities = serde_json::from_str(&self.identities_json).map_err(|e| e.to_string())?;
        let pinned_fingerprints =
            serde_json::from_str(&self.pinned_fingerprints_json).map_err(|e| e.to_string())?;
        Ok(ImapAccountSettings {
            imap_host: self.imap_host,
            imap_port,
            imap_security,
            imap_username: self.imap_username,
            smtp_host: self.smtp_host,
            smtp_port,
            smtp_security,
            smtp_username: self.smtp_username,
            mailbox_overrides,
            archive_mailbox: self.archive_mailbox,
            label_storage,
            label_container: self.label_container,
            identities,
            pinned_fingerprints,
            server_saves_sent: self.server_saves_sent,
            attachment_download_mode,
            auth_method,
        })
    }
}

#[cfg(test)]
#[path = "tests/imap.rs"]
mod tests;
