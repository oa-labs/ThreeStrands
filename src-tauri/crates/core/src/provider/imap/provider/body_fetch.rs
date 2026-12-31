//! Fetching message bodies and attachment bytes ([`MailFetch`]), from the body
//! cache or, on a miss, the server.

use async_trait::async_trait;

use crate::db::imap::{CachedMessageBody, CachedPartialBody};
use crate::provider::{MailFetch, ProviderError, ProviderResult};
use crate::{mail_work, mime::RawMessage};

use crate::provider::imap::bodystructure::{self, BodyPartKind, BodyPartTree};
use crate::provider::imap::fetch::{
    fetch_attachment_part, fetch_partial_or_fallback, fetch_rfc822_size, BodyFetcher, BodyRead,
    PartialFetchOutcome, SessionBodyFetcher,
};
use crate::provider::imap::labels::merge_label_sets;
use crate::provider::imap::policy;
use crate::provider::imap::rfc822::attachment_bytes_from_raw;
use crate::provider::imap::session::{with_session, ImapSession};
use crate::provider::imap::settings::AttachmentDownloadMode;
use crate::provider::imap::ImapLocation;

use super::{db_err, ImapProvider, INBOX};

pub(super) fn cached_to_raw_message(
    cached: CachedMessageBody,
    message_id: &str,
    label_ids: Vec<String>,
) -> ProviderResult<RawMessage> {
    match cached {
        CachedMessageBody::Full(body) => {
            crate::smime::to_raw_message_for_ingest(&body.raw, message_id, label_ids)
        }
        CachedMessageBody::Partial(partial) => {
            let tree: BodyPartTree =
                serde_json::from_str(&partial.structure_json).map_err(|error| {
                    ProviderError::Other(format!("corrupt BODYSTRUCTURE cache: {error}"))
                })?;
            bodystructure::partial_to_raw_message(
                &partial.headers,
                &tree,
                &partial.parts,
                message_id,
                label_ids,
            )
        }
    }
}

impl ImapProvider {
    /// Locate the preferred live copy of `message_id` (INBOX > Sent > other),
    /// `EXAMINE` its mailbox, and verify `UIDVALIDITY` still matches.
    pub(super) async fn best_live_location_and_examine(
        &self,
        session: &mut dyn ImapSession,
        message_id: &str,
    ) -> ProviderResult<Option<ImapLocation>> {
        let locations = self
            .store
            .locations_for_message(message_id)
            .map_err(db_err)?;
        if locations.is_empty() {
            return Ok(None);
        }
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

        let status = session.examine(&location.mailbox).await?;
        if status.uid_validity.map(i64::from) != Some(location.uidvalidity) {
            return Err(ProviderError::TransientTransport(format!(
                "{} UIDVALIDITY changed; sync must refresh locations before fetching",
                location.mailbox
            )));
        }
        Ok(Some(location))
    }

    /// Fetch a single message's full raw body by locating one of its UIDs and
    /// running a bounded `BODY.PEEK[]`. Used by `raw_message` on a cache miss.
    pub(super) async fn fetch_body_from_server(
        &self,
        session: &mut dyn ImapSession,
        message_id: &str,
    ) -> ProviderResult<Option<Vec<u8>>> {
        let Some(location) = self
            .best_live_location_and_examine(session, message_id)
            .await?
        else {
            return Ok(None);
        };
        let mut fetcher = SessionBodyFetcher { session };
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

    /// Fetch a message honoring the account's [`AttachmentDownloadMode`],
    /// returning either a full cached body or a partial `BODYSTRUCTURE` entry.
    pub(super) async fn fetch_cached_body_from_server(
        &self,
        session: &mut dyn ImapSession,
        message_id: &str,
    ) -> ProviderResult<Option<CachedMessageBody>> {
        let Some(location) = self
            .best_live_location_and_examine(session, message_id)
            .await?
        else {
            return Ok(None);
        };
        let uid = location.uid as u32;
        let now = (self.now)();
        let mode = self.settings.attachment_download_mode;

        if mode == AttachmentDownloadMode::OnDemand {
            return self
                .finish_partial_fetch(session, uid, message_id, 0, now)
                .await;
        }

        let advertised_size = fetch_rfc822_size(session, uid).await?.unwrap_or(0);
        if policy::should_use_bodystructure(mode, advertised_size) {
            return self
                .finish_partial_fetch(session, uid, message_id, advertised_size, now)
                .await;
        }

        let mut fetcher = SessionBodyFetcher { session };
        match fetcher.read_for_sync(uid).await? {
            BodyRead::Bytes(raw) => {
                let cache = self.cache.clone();
                let id = message_id.to_owned();
                let size = raw.len() as i64;
                let stored = raw.clone();
                mail_work::run(move || {
                    cache.put(&id, &stored, now).map_err(db_err)?;
                    Ok(())
                })
                .await?;
                Ok(Some(CachedMessageBody::Full(crate::db::imap::CachedBody {
                    raw,
                    size,
                    fetched_at: now,
                })))
            }
            BodyRead::TooLarge(size) => {
                self.finish_partial_fetch(session, uid, message_id, size, now)
                    .await
            }
            BodyRead::Missing => Ok(None),
        }
    }

    async fn finish_partial_fetch(
        &self,
        session: &mut dyn ImapSession,
        uid: u32,
        message_id: &str,
        advertised_size: usize,
        now: i64,
    ) -> ProviderResult<Option<CachedMessageBody>> {
        match fetch_partial_or_fallback(session, &self.cache, uid, message_id, advertised_size, now)
            .await?
        {
            PartialFetchOutcome::Partial { cached } => Ok(Some(CachedMessageBody::Partial(cached))),
            PartialFetchOutcome::Full { raw } => {
                let size = raw.len() as i64;
                Ok(Some(CachedMessageBody::Full(crate::db::imap::CachedBody {
                    raw,
                    size,
                    fetched_at: now,
                })))
            }
            PartialFetchOutcome::TooLarge(size) => {
                policy::check_raw_message_bytes(size)?;
                unreachable!("TooLarge always exceeds MAX_RAW_MESSAGE_BYTES")
            }
            PartialFetchOutcome::Missing => Ok(None),
        }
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

    pub(super) async fn cached_message_body(
        &self,
        message_id: &str,
    ) -> ProviderResult<Option<CachedMessageBody>> {
        let cache = self.cache.clone();
        let id = message_id.to_owned();
        mail_work::run(move || cache.get_cached(&id).map_err(db_err)).await
    }

    /// The exact raw bytes for `message_id`: the body cache's copy when it
    /// has one (no server round trip), else a bounded `BODY.PEEK[]` fetch
    /// that fills the cache (superseding any partial entry).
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

    async fn fetch_and_cache_partial_attachment(
        &self,
        session: &mut dyn ImapSession,
        message_id: &str,
        partial: &CachedPartialBody,
        handle: &str,
    ) -> ProviderResult<Vec<u8>> {
        let tree: BodyPartTree =
            serde_json::from_str(&partial.structure_json).map_err(|error| {
                ProviderError::Other(format!("corrupt BODYSTRUCTURE cache: {error}"))
            })?;
        let Some(node) = bodystructure::find_leaf_part(&tree, handle) else {
            return Err(ProviderError::NotFound);
        };
        let BodyPartKind::Leaf {
            encoding, octets, ..
        } = &node.kind
        else {
            return Err(ProviderError::NotFound);
        };
        policy::check_lazy_attachment_wire_bytes(*octets as usize)?;
        if bodystructure::estimated_decoded_size(*octets, encoding)
            > threestrands_mail_mime::MAX_ATTACHMENT_BYTES as u64
        {
            return Err(ProviderError::PermanentClientRejection(format!(
                "attachment exceeds the {} MB local limit",
                threestrands_mail_mime::MAX_ATTACHMENT_BYTES / 1024 / 1024
            )));
        }
        let Some(location) = self
            .best_live_location_and_examine(session, message_id)
            .await?
        else {
            return Err(ProviderError::NotFound);
        };
        let decoded = fetch_attachment_part(session, location.uid as u32, handle, encoding)
            .await?
            .ok_or(ProviderError::NotFound)?;
        let cache = self.cache.clone();
        let id = message_id.to_owned();
        let section = handle.to_owned();
        let bytes = decoded.clone();
        let now = (self.now)();
        mail_work::run(move || cache.put_part(&id, &section, &bytes, now).map_err(db_err)).await?;
        Ok(decoded)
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
        let cached = match self.cached_message_body(id).await? {
            Some(cached) => cached,
            None => {
                let session = self.open_session().await?;
                with_session(session, |mut session| async move {
                    let session = &mut **session;
                    self.fetch_cached_body_from_server(session, id).await
                })
                .await?
                .ok_or(ProviderError::NotFound)?
            }
        };
        let message_id = id.to_owned();
        let mut message =
            mail_work::run(move || cached_to_raw_message(cached, &message_id, label_ids)).await?;
        if let Some(thread) = self.store.thread_of_message(id).map_err(db_err)? {
            message.thread_id = self.store.resolve_thread_alias(&thread).map_err(db_err)?;
        }
        Ok(message)
    }

    async fn attachment_bytes(&self, message: &str, handle: &str) -> ProviderResult<Vec<u8>> {
        // 1. Full cached message: slice locally with zero network traffic.
        if let Some(raw) = self.cached_body(message).await? {
            let handle = handle.to_owned();
            return mail_work::run(move || {
                attachment_bytes_from_raw(&raw, &handle)?.ok_or(ProviderError::NotFound)
            })
            .await;
        }
        // 2. Cached individual part: serve offline with zero network traffic.
        let cache = self.cache.clone();
        let msg_id = message.to_owned();
        let sec = handle.to_owned();
        if let Some(bytes) =
            mail_work::run(move || cache.get_part(&msg_id, &sec).map_err(db_err)).await?
        {
            return Ok(bytes);
        }
        // 3. Partial cache entry: fetch only the requested section and cache it.
        let cache = self.cache.clone();
        let msg_id = message.to_owned();
        if let Some(partial) =
            mail_work::run(move || cache.get_partial(&msg_id).map_err(db_err)).await?
        {
            let session = self.open_session().await?;
            return with_session(session, |mut session| async move {
                let session = &mut **session;
                self.fetch_and_cache_partial_attachment(session, message, &partial, handle)
                    .await
            })
            .await;
        }
        // 4. Complete cache miss: fetch per account policy, then resolve on the same session.
        let session = self.open_session().await?;
        with_session(session, |mut session| async move {
            let session = &mut **session;
            match self
                .fetch_cached_body_from_server(session, message)
                .await?
                .ok_or(ProviderError::NotFound)?
            {
                CachedMessageBody::Full(body) => {
                    let handle = handle.to_owned();
                    mail_work::run(move || {
                        attachment_bytes_from_raw(&body.raw, &handle)?
                            .ok_or(ProviderError::NotFound)
                    })
                    .await
                }
                CachedMessageBody::Partial(partial) => {
                    if let Some(bytes) = partial.parts.get(handle) {
                        return Ok(bytes.clone());
                    }
                    self.fetch_and_cache_partial_attachment(session, message, &partial, handle)
                        .await
                }
            }
        })
        .await
    }

    async fn raw_message(&self, id: &str) -> ProviderResult<Vec<u8>> {
        self.raw_body(id).await
    }
}
