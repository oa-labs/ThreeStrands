//! Fetching message bodies and attachment bytes ([`MailFetch`]), from the body
//! cache or, on a miss, the server.

use async_trait::async_trait;

use crate::provider::{MailFetch, ProviderError, ProviderResult};
use crate::{mail_work, mime::RawMessage};

use crate::provider::imap::fetch::SessionBodyFetcher;
use crate::provider::imap::labels::merge_label_sets;
use crate::provider::imap::rfc822::attachment_bytes_from_raw;
use crate::provider::imap::session::{with_session, ImapSession};

use super::{db_err, ImapProvider, INBOX};

impl ImapProvider {
    /// Fetch a single message's body by locating one of its UIDs and running a
    /// bounded `BODY.PEEK[]`. Used by `fetch_thread`/`fetch_message` on a cache
    /// miss. The body is cached for next time.
    pub(super) async fn fetch_body_from_server(
        &self,
        session: &mut dyn ImapSession,
        message_id: &str,
    ) -> ProviderResult<Option<Vec<u8>>> {
        let locations = self
            .store
            .locations_for_message(message_id)
            .map_err(db_err)?;
        if locations.is_empty() {
            return Ok(None);
        }
        // Best live location: prefer INBOX, then Sent, then any other mailbox.
        let plan = self.sync_plan().await?;
        let rank = |mailbox: &str| -> u8 {
            if mailbox.eq_ignore_ascii_case(INBOX) {
                0
            } else if matches!(
                plan.entry_for(mailbox).and_then(|e| e.role),
                Some(crate::provider::imap::MailboxRole::Sent)
            ) {
                1
            } else {
                2
            }
        };
        let mut ordered = locations;
        ordered.sort_by_key(|l| rank(&l.mailbox));
        let location = ordered.into_iter().next().expect("non-empty");

        // Per-mailbox UIDVALIDITY check before fetching (generalized from the
        // INBOX-only c77fa3f check): EXAMINE the location's mailbox and confirm
        // its UIDVALIDITY still matches before trusting the stored UID.
        let status = session.examine(&location.mailbox).await?;
        if status.uid_validity.map(i64::from) != Some(location.uidvalidity) {
            return Err(ProviderError::TransientTransport(format!(
                "{} UIDVALIDITY changed; sync must refresh locations before fetching",
                location.mailbox
            )));
        }
        let mut fetcher = SessionBodyFetcher { session };
        use crate::provider::imap::fetch::BodyFetcher;
        let raw = fetcher.fetch_raw_body(location.uid as u32).await?;
        let Some(raw) = raw else { return Ok(None) };
        let cache = self.cache.clone();
        let id = message_id.to_owned();
        let now = (self.now)();
        mail_work::run(move || {
            cache.put(&id, &raw, now).map_err(db_err)?;
            Ok(Some(raw))
        })
        .await
    }

    pub(super) async fn cached_body(&self, message_id: &str) -> ProviderResult<Option<Vec<u8>>> {
        let cache = self.cache.clone();
        let id = message_id.to_owned();
        mail_work::run(move || {
            cache
                .get(&id)
                .map(|body| body.map(|cached| cached.raw))
                .map_err(db_err)
        })
        .await
    }

    /// The exact raw bytes for `message_id`: the body cache's copy when it
    /// has one (no server round trip), else a bounded `BODY.PEEK[]` fetch
    /// that fills the cache as it goes. Shared by `attachment_bytes` and
    /// `raw_message`.
    pub(super) async fn raw_body(&self, message_id: &str) -> ProviderResult<Vec<u8>> {
        match self.cached_body(message_id).await? {
            Some(raw) => Ok(raw),
            None => {
                let session = self.open_session().await?;
                with_session(session, |mut session| async move {
                    let session = &mut **session;
                    self.fetch_body_from_server(session, message_id).await
                })
                .await?
                .ok_or(ProviderError::NotFound)
            }
        }
    }
}

#[async_trait]
impl MailFetch for ImapProvider {
    async fn fetch_message(&self, id: &str) -> ProviderResult<RawMessage> {
        let locations = self.store.locations_for_message(id).map_err(db_err)?;
        if locations.is_empty() {
            return Err(ProviderError::NotFound);
        }
        let plan = self.sync_plan().await?;
        let mut per_copy: Vec<Vec<String>> = locations
            .iter()
            .map(|location| {
                let flags: Vec<String> =
                    serde_json::from_str(&location.flags_json).unwrap_or_default();
                plan.labels_for_copy(&location.mailbox, &flags)
            })
            .collect();
        // Thread-wide dynamic (`folder:`/`lf:`) union, so a single message read
        // carries the thread's user/label-folder labels even when they live on
        // another message of the thread (fact 1).
        if let Some(thread) = self.store.thread_of_message(id).map_err(db_err)? {
            let resolved = self.store.resolve_thread_alias(&thread).map_err(db_err)?;
            let mut thread_dynamic: Vec<String> = Vec::new();
            for message_id in self.store.messages_in_thread(&resolved).map_err(db_err)? {
                for location in self
                    .store
                    .locations_for_message(&message_id)
                    .map_err(db_err)?
                {
                    let flags: Vec<String> =
                        serde_json::from_str(&location.flags_json).unwrap_or_default();
                    for lid in plan.labels_for_copy(&location.mailbox, &flags) {
                        if (lid.starts_with("kw:")
                            || plan.entry_for(&location.mailbox).is_some_and(|entry| {
                                entry.role.is_none()
                                    && !entry.is_inbox
                                    && entry.location_label_id.as_deref() == Some(&lid)
                            }))
                            && !thread_dynamic.contains(&lid)
                        {
                            thread_dynamic.push(lid);
                        }
                    }
                }
            }
            thread_dynamic.sort();
            per_copy.push(thread_dynamic);
        }
        let label_ids = merge_label_sets(&per_copy);
        let raw = match self.cached_body(id).await? {
            Some(raw) => raw,
            None => {
                let session = self.open_session().await?;
                with_session(session, |mut session| async move {
                    let session = &mut **session;
                    self.fetch_body_from_server(session, id).await
                })
                .await?
                .ok_or(ProviderError::NotFound)?
            }
        };
        let message_id = id.to_owned();
        let mut message = mail_work::run(move || {
            crate::smime::to_raw_message_for_ingest(&raw, &message_id, label_ids)
        })
        .await?;
        if let Some(thread) = self.store.thread_of_message(id).map_err(db_err)? {
            message.thread_id = self.store.resolve_thread_alias(&thread).map_err(db_err)?;
        }
        Ok(message)
    }

    async fn attachment_bytes(&self, message: &str, handle: &str) -> ProviderResult<Vec<u8>> {
        // Re-slice the attachment out of the cached raw bytes by MIME section.
        let raw = self.raw_body(message).await?;
        let handle = handle.to_owned();
        mail_work::run(move || {
            attachment_bytes_from_raw(&raw, &handle)?.ok_or(ProviderError::NotFound)
        })
        .await
    }

    async fn raw_message(&self, id: &str) -> ProviderResult<Vec<u8>> {
        self.raw_body(id).await
    }
}
