//! Account-scoped identity reservations. These may commit before acquisition:
//! like the body cache, they are reusable after an interrupted round, but never
//! advance the sync cursor, create a location, or imply a delivered message.

use std::collections::BTreeSet;

use rusqlite::{params, OptionalExtension, Transaction};

use super::ImapStateStore;
use crate::db::{DatabaseError, DbResult};
use crate::provider::imap::{
    identity::{external_message_id, header_identity, IdentityInputs},
    policy,
};

const HEADER_NAMESPACE: &str = "header-hash";

impl ImapStateStore {
    pub(crate) fn gmail_message_id(&self, message_id: &str) -> DbResult<Option<u64>> {
        self.database.with_connection(|c| {
            let mut query = c.prepare(
                "SELECT DISTINCT external_id FROM imap_message_identities
                WHERE account_id=?1 AND message_id=?2 AND namespace='gmail-message-id'",
            )?;
            let ids = query
                .query_map(params![self.account_id, message_id], |r| {
                    r.get::<_, String>(0)
                })?
                .collect::<Result<Vec<_>, _>>()?;
            match ids.as_slice() {
                [] => Ok(None),
                [id] => u64::from_str_radix(id, 16)
                    .map(Some)
                    .map_err(|_| DatabaseError::invalid("Invalid stored message identity")),
                _ => Err(DatabaseError::invalid(
                    "Conflicting stored message identities",
                )),
            }
        })
    }
    /// Resolve and reserve identity in one transaction for every ingest tier.
    /// Header evidence is many-to-many and is never used to bind a newly seen
    /// authoritative server ID to an existing message. Exact locations can teach
    /// new namespaces; server mappings then survive moves and UIDVALIDITY resets.
    pub(crate) fn resolve_message_identity(
        &self,
        mailbox: &str,
        uidvalidity: i64,
        uid: i64,
        inputs: &IdentityInputs,
    ) -> DbResult<String> {
        let resolved = self.resolve_message_identities(mailbox, uidvalidity, [(uid, inputs)])?;
        Ok(resolved.into_iter().next().expect("one UID was resolved"))
    }

    /// Reserve a UID chunk in one transaction. Conflicts commit the evidence
    /// and the successfully processed prefix, as in single-UID resolution.
    /// A database failure rolls the entire chunk back.
    pub(crate) fn resolve_message_identities<'a>(
        &self,
        mailbox: &str,
        uidvalidity: i64,
        rows: impl IntoIterator<Item = (i64, &'a IdentityInputs)>,
    ) -> DbResult<Vec<String>> {
        let resolved = self.database.with_transaction(|tx| {
            let mut ids = Vec::new();
            for (uid, inputs) in rows {
                match self.resolve_message_identity_on(tx, mailbox, uidvalidity, uid, inputs)? {
                    Ok(id) => ids.push(id),
                    Err(conflict) => return Ok(Err(conflict)),
                }
            }
            Ok(Ok(ids))
        })?;
        resolved.map_err(DatabaseError::invalid)
    }

    fn resolve_message_identity_on(
        &self,
        tx: &Transaction<'_>,
        mailbox: &str,
        uidvalidity: i64,
        uid: i64,
        inputs: &IdentityInputs,
    ) -> DbResult<Result<String, &'static str>> {
        let server_ids = inputs.server_identities();
        for (_, token) in &server_ids {
            if token.len() > policy::MAX_EXTERNAL_ID_BYTES
                || token
                    .chars()
                    .any(|ch| ch.is_control() || ch.is_whitespace())
            {
                return Ok(Err("Invalid IMAP external message identity"));
            }
        }
        let header_id = header_identity(&self.account_id, inputs);
        let sticky: Option<String> = tx
            .prepare_cached(
                "SELECT message_id FROM imap_locations
                 WHERE account_id=?1 AND mailbox=?2 AND uidvalidity=?3 AND uid=?4",
            )?
            .query_row(params![self.account_id, mailbox, uidvalidity, uid], |row| {
                row.get(0)
            })
            .optional()?;
        if sticky.is_none() && server_ids.is_empty() {
            let ambiguous: bool = tx
                .prepare_cached(
                    "SELECT
                    (SELECT COUNT(DISTINCT message_id) FROM imap_message_identities
                        WHERE account_id=?1 AND namespace=?2 AND external_id=?3) > 1
                    OR EXISTS(SELECT 1 FROM imap_message_identities
                        WHERE account_id=?1 AND namespace=?2 AND external_id=?3 AND message_id<>?3)
                    OR EXISTS(SELECT 1 FROM imap_message_identities
                        WHERE account_id=?1 AND message_id=?3 AND namespace<>?2)",
                )?
                .query_row(
                    params![self.account_id, HEADER_NAMESPACE, header_id],
                    |row| row.get(0),
                )?;
            if ambiguous {
                return Ok(Err("IMAP message identity is ambiguous without a server ID; message acquisition was stopped"));
            }
        }
        let mut candidates = BTreeSet::<String>::new();
        for (namespace, token) in &server_ids {
            let mut query = tx.prepare_cached(
                "SELECT message_id FROM imap_message_identities
                    WHERE account_id=?1 AND namespace=?2 AND external_id=?3",
            )?;
            for value in
                query.query_map(params![self.account_id, namespace, token], |row| row.get(0))?
            {
                candidates.insert(value?);
            }
        }
        if let Some(id) = &sticky {
            candidates.insert(id.clone());
        }
        if candidates.len() > 1 {
            // Preserve all conflicting candidates for each observed strong key.
            // No caller receives a guessed ID, and no existing row is replaced.
            for (namespace, token) in &server_ids {
                for candidate in &candidates {
                    tx.prepare_cached(
                        "INSERT OR IGNORE INTO imap_message_identities VALUES (?1,?2,?3,?4)",
                    )?
                    .execute(params![
                        self.account_id,
                        namespace,
                        token,
                        candidate
                    ])?;
                }
            }
            return Ok(Err(
                "Conflicting IMAP message identities; message acquisition was stopped",
            ));
        }
        let id = match candidates.into_iter().next() {
            Some(id) => id,
            None if server_ids.is_empty() => header_id.clone(),
            // New server-identified messages use deterministic IDs on every
            // fresh device, independent of which duplicate header arrives
            // first. Existing exact locations still keep their recorded ID.
            None if server_ids[0].0 == "gmail-message-id"
                && crate::db::accounts::gmail_imap_converted_on(tx, &self.account_id)? =>
            {
                server_ids[0].1.clone()
            }
            None => external_message_id(&self.account_id, server_ids[0].0, &server_ids[0].1),
        };
        let mut conflict = false;
        for (namespace, token) in &server_ids {
            let different: bool = tx
                .prepare_cached(
                    "SELECT EXISTS(
                    SELECT 1 FROM imap_message_identities
                    WHERE account_id=?1 AND message_id=?2 AND namespace=?3 AND external_id<>?4)",
                )?
                .query_row(params![self.account_id, id, namespace, token], |row| {
                    row.get(0)
                })?;
            conflict |= different;
            tx.prepare_cached(
                "INSERT OR IGNORE INTO imap_message_identities VALUES (?1,?2,?3,?4)",
            )?
            .execute(params![self.account_id, namespace, token, id])?;
        }
        tx.prepare_cached("INSERT OR IGNORE INTO imap_message_identities VALUES (?1,?2,?3,?4)")?
            .execute(params![self.account_id, HEADER_NAMESPACE, header_id, id])?;
        if conflict {
            Ok(Err("Conflicting IMAP server identities for a known message; message acquisition was stopped"))
        } else {
            Ok(Ok(id))
        }
    }
}

#[cfg(test)]
mod tests;
