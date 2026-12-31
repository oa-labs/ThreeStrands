//! Raw RFC 5322 bodies live in a rebuildable SQLite cache beside the primary
//! database. Its connection and journal are independent of mail metadata.

use super::imap::ImapStateStore;
use super::maintenance::sidecar_path;
use super::recovery::{restrict_to_owner, OpenError};
use super::{Database, DatabaseError, DbResult};
use rusqlite::types::ToSqlOutput;
use rusqlite::{params, Connection, ErrorCode, OptionalExtension, Transaction};
use std::{
    collections::HashMap,
    io,
    path::Path,
    sync::{Mutex, MutexGuard},
};

const CACHE_SUFFIX: &str = ".imap-cache";

pub(super) struct ImapBodyStore(Mutex<Connection>);

impl ImapBodyStore {
    pub(super) fn open(primary: &Path) -> Result<Self, OpenError> {
        let path = sidecar_path(primary, CACHE_SUFFIX);
        let open = || -> rusqlite::Result<Self> {
            let connection = Connection::open(&path)?;
            restrict_to_owner(&path);
            // The rollback journal is removed on commit. Secure deletes and
            // page reclamation for account purges stay in this file.
            connection.execute_batch(
                "PRAGMA journal_mode = DELETE;
                 PRAGMA synchronous = FULL;
                 PRAGMA auto_vacuum = FULL;",
            )?;
            Self::initialize(connection)
        };
        let result = match open() {
            Err(error)
                if matches!(
                    error.sqlite_error_code(),
                    Some(ErrorCode::DatabaseCorrupt | ErrorCode::NotADatabase)
                ) =>
            {
                log::warn!("Rebuilding corrupt IMAP body cache: {error}");
                Self::discard(primary)?;
                open()
            }
            result => result,
        };
        result.map_err(|error| OpenError::Other(format!("Unable to open IMAP body cache: {error}")))
    }

    pub(super) fn discard(primary: &Path) -> Result<(), OpenError> {
        let path = sidecar_path(primary, CACHE_SUFFIX);
        for file in [&path, &sidecar_path(&path, "-journal")] {
            if let Err(error) = std::fs::remove_file(file) {
                if error.kind() != io::ErrorKind::NotFound {
                    return Err(OpenError::Other(format!(
                        "Unable to clear IMAP body cache: {error}"
                    )));
                }
            }
        }
        Ok(())
    }

    #[cfg(any(test, feature = "test-support"))]
    pub(super) fn open_memory() -> Self {
        Self::initialize(Connection::open_in_memory().unwrap()).unwrap()
    }

    fn initialize(connection: Connection) -> rusqlite::Result<Self> {
        connection.execute_batch(
            "PRAGMA secure_delete = ON;
             CREATE TABLE IF NOT EXISTS bodies (
                 account_id TEXT NOT NULL,
                 message_id TEXT NOT NULL,
                 raw BLOB NOT NULL,
                 size INTEGER NOT NULL,
                 fetched_at INTEGER NOT NULL,
                 PRIMARY KEY (account_id, message_id)
             );
             CREATE TABLE IF NOT EXISTS partial_bodies (
                 account_id TEXT NOT NULL,
                 message_id TEXT NOT NULL,
                 headers BLOB NOT NULL,
                 structure_json TEXT NOT NULL,
                 size INTEGER NOT NULL,
                 fetched_at INTEGER NOT NULL,
                 PRIMARY KEY (account_id, message_id)
             );
             CREATE TABLE IF NOT EXISTS body_parts (
                 account_id TEXT NOT NULL,
                 message_id TEXT NOT NULL,
                 section TEXT NOT NULL,
                 data BLOB NOT NULL,
                 size INTEGER NOT NULL,
                 fetched_at INTEGER NOT NULL,
                 PRIMARY KEY (account_id, message_id, section)
             );",
        )?;
        Ok(Self(Mutex::new(connection)))
    }

    fn connection(&self) -> DbResult<MutexGuard<'_, Connection>> {
        self.0.lock().map_err(|_| DatabaseError::ConnectionPoisoned)
    }

    /// Copy one body at a time and durably commit the destination before the
    /// primary migration can drop the source. A retry after either commit
    /// boundary can reuse rows already copied into the cache.
    pub(super) fn copy_legacy(&self, source: &Transaction<'_>) -> DbResult<()> {
        let has_legacy: bool = source.query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table' AND name='imap_bodies')",
            [],
            |row| row.get(0),
        )?;
        let version: i64 = source.pragma_query_value(None, "user_version", |row| row.get(0))?;
        if version == 0 {
            // A new primary must never inherit a previous file's namespace.
            self.connection()?.execute_batch(
                "DELETE FROM bodies;
                 DELETE FROM partial_bodies;
                 DELETE FROM body_parts;",
            )?;
        }
        if !has_legacy {
            return Ok(());
        }
        let mut connection = self.connection()?;
        let destination = connection.transaction()?;
        {
            let mut select = source
                .prepare("SELECT account_id, message_id, raw, size, fetched_at FROM imap_bodies")?;
            let mut rows = select.query([])?;
            let mut insert = destination.prepare(
                "INSERT INTO bodies (account_id, message_id, raw, size, fetched_at)
                 VALUES (?1, ?2, ?3, ?4, ?5) ON CONFLICT(account_id, message_id) DO NOTHING",
            )?;
            while let Some(row) = rows.next()? {
                insert.execute(params![
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    ToSqlOutput::Borrowed(row.get_ref(2)?),
                    row.get::<_, i64>(3)?,
                    row.get::<_, i64>(4)?,
                ])?;
            }
        }
        destination.commit()?;
        Ok(())
    }

    pub(super) fn put(
        &self,
        account: &str,
        message_id: &str,
        raw: &[u8],
        fetched_at: i64,
    ) -> DbResult<()> {
        let mut connection = self.connection()?;
        let transaction = connection.transaction()?;
        transaction.execute(
            "INSERT INTO bodies (account_id, message_id, raw, size, fetched_at)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(account_id, message_id) DO UPDATE SET
                 raw = excluded.raw, size = excluded.size, fetched_at = excluded.fetched_at",
            params![account, message_id, raw, raw.len() as i64, fetched_at],
        )?;
        transaction.execute(
            "DELETE FROM partial_bodies WHERE account_id = ?1 AND message_id = ?2",
            params![account, message_id],
        )?;
        transaction.execute(
            "DELETE FROM body_parts WHERE account_id = ?1 AND message_id = ?2",
            params![account, message_id],
        )?;
        transaction.commit()?;
        Ok(())
    }

    pub(super) fn put_batch(&self, account: &str, entries: &[(&str, &[u8], i64)]) -> DbResult<()> {
        if entries.is_empty() {
            return Ok(());
        }
        let mut connection = self.connection()?;
        let transaction = connection.transaction()?;
        {
            let mut insert = transaction.prepare_cached(
                "INSERT INTO bodies (account_id, message_id, raw, size, fetched_at)
                 VALUES (?1, ?2, ?3, ?4, ?5)
                 ON CONFLICT(account_id, message_id) DO UPDATE SET
                     raw = excluded.raw, size = excluded.size, fetched_at = excluded.fetched_at",
            )?;
            let mut drop_partial = transaction.prepare_cached(
                "DELETE FROM partial_bodies WHERE account_id = ?1 AND message_id = ?2",
            )?;
            let mut drop_parts = transaction.prepare_cached(
                "DELETE FROM body_parts WHERE account_id = ?1 AND message_id = ?2",
            )?;
            for &(message_id, raw, fetched_at) in entries {
                insert.execute(params![
                    account,
                    message_id,
                    raw,
                    raw.len() as i64,
                    fetched_at
                ])?;
                drop_partial.execute(params![account, message_id])?;
                drop_parts.execute(params![account, message_id])?;
            }
        }
        transaction.commit()?;
        Ok(())
    }

    pub(super) fn put_partial(
        &self,
        account: &str,
        message_id: &str,
        headers: &[u8],
        structure_json: &str,
        parts: &[(&str, &[u8])],
        size: i64,
        fetched_at: i64,
    ) -> DbResult<()> {
        let mut connection = self.connection()?;
        let transaction = connection.transaction()?;
        transaction.execute(
            "INSERT INTO partial_bodies (account_id, message_id, headers, structure_json, size, fetched_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT(account_id, message_id) DO UPDATE SET
                 headers = excluded.headers,
                 structure_json = excluded.structure_json,
                 size = excluded.size,
                 fetched_at = excluded.fetched_at",
            params![account, message_id, headers, structure_json, size, fetched_at],
        )?;
        transaction.execute(
            "DELETE FROM body_parts WHERE account_id = ?1 AND message_id = ?2",
            params![account, message_id],
        )?;
        {
            let mut insert_part = transaction.prepare_cached(
                "INSERT INTO body_parts (account_id, message_id, section, data, size, fetched_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            )?;
            for &(section, data) in parts {
                insert_part.execute(params![
                    account,
                    message_id,
                    section,
                    data,
                    data.len() as i64,
                    fetched_at
                ])?;
            }
        }
        transaction.commit()?;
        Ok(())
    }

    pub(super) fn put_part(
        &self,
        account: &str,
        message_id: &str,
        section: &str,
        data: &[u8],
        fetched_at: i64,
    ) -> DbResult<()> {
        self.connection()?.execute(
            "INSERT INTO body_parts (account_id, message_id, section, data, size, fetched_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT(account_id, message_id, section) DO UPDATE SET
                 data = excluded.data, size = excluded.size, fetched_at = excluded.fetched_at",
            params![
                account,
                message_id,
                section,
                data,
                data.len() as i64,
                fetched_at
            ],
        )?;
        Ok(())
    }

    pub(super) fn get_part(
        &self,
        account: &str,
        message_id: &str,
        section: &str,
    ) -> DbResult<Option<Vec<u8>>> {
        Ok(self
            .connection()?
            .query_row(
                "SELECT data FROM body_parts WHERE account_id = ?1 AND message_id = ?2 AND section = ?3",
                params![account, message_id, section],
                |row| row.get(0),
            )
            .optional()?)
    }

    pub(super) fn has_part(
        &self,
        account: &str,
        message_id: &str,
        section: &str,
    ) -> DbResult<bool> {
        Ok(self.connection()?.query_row(
            "SELECT EXISTS(
                 SELECT 1 FROM body_parts
                 WHERE account_id = ?1 AND message_id = ?2 AND section = ?3
             )",
            params![account, message_id, section],
            |row| row.get(0),
        )?)
    }

    pub(super) fn get_partial(
        &self,
        account: &str,
        message_id: &str,
    ) -> DbResult<Option<CachedPartialBody>> {
        let connection = self.connection()?;
        let row = connection
            .query_row(
                "SELECT headers, structure_json, size, fetched_at
                 FROM partial_bodies WHERE account_id = ?1 AND message_id = ?2",
                params![account, message_id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )
            .optional()?;
        let Some((headers, structure_json, size, fetched_at)) = row else {
            return Ok(None);
        };
        let mut statement = connection.prepare_cached(
            "SELECT section, data FROM body_parts WHERE account_id = ?1 AND message_id = ?2",
        )?;
        let rows = statement.query_map(params![account, message_id], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, Vec<u8>>(1)?))
        })?;
        let mut parts = HashMap::new();
        for entry in rows {
            let (section, data) = entry?;
            parts.insert(section, data);
        }
        Ok(Some(CachedPartialBody {
            headers,
            structure_json,
            parts,
            size,
            fetched_at,
        }))
    }
}

impl Database {
    /// The caller has retired sync when changing the account or its mailbox
    /// namespace. Keep body operations excluded until the change finishes.
    /// Purge only after all primary statements succeed, and commit the purge
    /// before publishing new metadata. If the primary commit then fails, the
    /// old namespace can safely refetch its bodies.
    pub(super) fn with_imap_body_invalidation(
        &self,
        account: &str,
        work: impl FnOnce(&Transaction<'_>) -> DbResult<bool>,
    ) -> DbResult<()> {
        let cache = self.imap_bodies.connection()?;
        self.with_transaction(|tx| {
            if work(tx)? {
                cache.execute("DELETE FROM bodies WHERE account_id = ?1", [account])?;
                cache.execute(
                    "DELETE FROM partial_bodies WHERE account_id = ?1",
                    [account],
                )?;
                cache.execute("DELETE FROM body_parts WHERE account_id = ?1", [account])?;
            }
            Ok(())
        })
    }
}

/// One cached message and its original cache metadata.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CachedBody {
    pub raw: Vec<u8>,
    pub size: i64,
    pub fetched_at: i64,
}

/// One partially cached message (`BODYSTRUCTURE` + headers + downloaded parts).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CachedPartialBody {
    pub headers: Vec<u8>,
    pub structure_json: String,
    pub parts: HashMap<String, Vec<u8>>,
    pub size: i64,
    pub fetched_at: i64,
}

/// Either a whole raw RFC 5322 message or a partial `BODYSTRUCTURE` entry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CachedMessageBody {
    Full(CachedBody),
    Partial(CachedPartialBody),
}

/// Account-scoped, rebuildable body cache. Stable IDs let copies in several
/// mailboxes share a body, including across UIDVALIDITY resets.
#[derive(Clone)]
pub struct BodyCache {
    store: ImapStateStore,
}

impl BodyCache {
    pub fn new(store: ImapStateStore) -> Self {
        Self { store }
    }

    fn cache(&self) -> &ImapBodyStore {
        &self.store.database().imap_bodies
    }

    /// Store or replace a message body by stable ID.
    pub fn put(&self, message_id: &str, raw: &[u8], fetched_at: i64) -> DbResult<()> {
        self.cache()
            .put(self.store.account_id(), message_id, raw, fetched_at)
    }

    /// Store or replace a batch of message bodies in a single transaction.
    pub fn put_batch(&self, entries: &[(&str, &[u8], i64)]) -> DbResult<()> {
        self.cache().put_batch(self.store.account_id(), entries)
    }

    /// Store or replace a partial message (`BODYSTRUCTURE` + headers + eager parts).
    pub fn put_partial(
        &self,
        message_id: &str,
        headers: &[u8],
        structure_json: &str,
        parts: &[(&str, &[u8])],
        size: i64,
        fetched_at: i64,
    ) -> DbResult<()> {
        self.cache().put_partial(
            self.store.account_id(),
            message_id,
            headers,
            structure_json,
            parts,
            size,
            fetched_at,
        )
    }

    /// Cache one transfer-decoded MIME part for a partial message.
    pub fn put_part(
        &self,
        message_id: &str,
        section: &str,
        data: &[u8],
        fetched_at: i64,
    ) -> DbResult<()> {
        self.cache().put_part(
            self.store.account_id(),
            message_id,
            section,
            data,
            fetched_at,
        )
    }

    pub fn get_part(&self, message_id: &str, section: &str) -> DbResult<Option<Vec<u8>>> {
        self.cache()
            .get_part(self.store.account_id(), message_id, section)
    }

    pub fn has_part(&self, message_id: &str, section: &str) -> DbResult<bool> {
        self.cache()
            .has_part(self.store.account_id(), message_id, section)
    }

    pub fn get_partial(&self, message_id: &str) -> DbResult<Option<CachedPartialBody>> {
        self.cache()
            .get_partial(self.store.account_id(), message_id)
    }

    pub fn get(&self, message_id: &str) -> DbResult<Option<CachedBody>> {
        Ok(self.cache().connection()?.query_row(
            "SELECT raw, size, fetched_at FROM bodies WHERE account_id = ?1 AND message_id = ?2",
            params![self.store.account_id(), message_id],
            |row| Ok(CachedBody { raw: row.get(0)?, size: row.get(1)?, fetched_at: row.get(2)? }),
        ).optional()?)
    }

    /// Look up either a full raw body (preferred) or a partial cached entry.
    pub fn get_cached(&self, message_id: &str) -> DbResult<Option<CachedMessageBody>> {
        if let Some(full) = self.get(message_id)? {
            return Ok(Some(CachedMessageBody::Full(full)));
        }
        Ok(self
            .get_partial(message_id)?
            .map(CachedMessageBody::Partial))
    }

    /// Read only keys for one UID chunk. A cached body's bytes are needed
    /// later, when the engine actually loads the message for normalization.
    pub fn cached_message_ids(
        &self,
        message_ids: &[String],
    ) -> DbResult<std::collections::HashSet<String>> {
        let ids = serde_json::to_string(message_ids).map_err(super::serialization_error)?;
        let connection = self.cache().connection()?;
        let mut query = connection.prepare_cached(
            "SELECT b.message_id FROM json_each(?2) AS ids
             CROSS JOIN bodies b ON b.account_id = ?1 AND b.message_id = ids.value
             UNION
             SELECT p.message_id FROM json_each(?2) AS ids
             CROSS JOIN partial_bodies p ON p.account_id = ?1 AND p.message_id = ids.value",
        )?;
        let rows = query.query_map(params![self.store.account_id(), ids], |row| row.get(0))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Check for a body without reading its bytes.
    #[cfg(test)]
    pub fn contains(&self, message_id: &str) -> DbResult<bool> {
        Ok(self.cache().connection()?.query_row(
            "SELECT EXISTS(SELECT 1 FROM bodies WHERE account_id = ?1 AND message_id = ?2)
                 OR EXISTS(SELECT 1 FROM partial_bodies WHERE account_id = ?1 AND message_id = ?2)",
            params![self.store.account_id(), message_id],
            |row| row.get(0),
        )?)
    }

    #[cfg(test)]
    pub fn deny_raw_reads_for_test(&self) -> DbResult<()> {
        use rusqlite::hooks::{AuthAction, AuthContext, Authorization};
        self.cache()
            .connection()?
            .authorizer(Some(|context: AuthContext<'_>| match context.action {
                AuthAction::Read {
                    table_name: "bodies",
                    column_name: "raw",
                } => Authorization::Deny,
                _ => Authorization::Allow,
            }))?;
        Ok(())
    }

    #[cfg(test)]
    pub fn total_size(&self) -> DbResult<i64> {
        Ok(self.cache().connection()?.query_row(
            "SELECT COALESCE((SELECT SUM(size) FROM bodies WHERE account_id = ?1), 0)
                  + COALESCE((SELECT SUM(LENGTH(headers) + LENGTH(structure_json)) FROM partial_bodies WHERE account_id = ?1), 0)
                  + COALESCE((SELECT SUM(size) FROM body_parts WHERE account_id = ?1), 0)",
            [self.store.account_id()],
            |row| row.get(0),
        )?)
    }

    #[cfg(test)]
    pub fn clear(&self) -> DbResult<()> {
        let connection = self.cache().connection()?;
        connection.execute(
            "DELETE FROM bodies WHERE account_id = ?1",
            [self.store.account_id()],
        )?;
        connection.execute(
            "DELETE FROM partial_bodies WHERE account_id = ?1",
            [self.store.account_id()],
        )?;
        connection.execute(
            "DELETE FROM body_parts WHERE account_id = ?1",
            [self.store.account_id()],
        )?;
        Ok(())
    }
}

#[cfg(test)]
#[path = "tests/imap_bodies.rs"]
mod tests;
