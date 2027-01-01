//! Typed fetch helpers over the [`ImapSession`] trait, plus the on-disk body
//! cache the read path serves from.
//!
//! `docs/imap-design.md` ("What gets synced" / "Bodies"): a message body never
//! changes in IMAP, so `BODY.PEEK[]` is fetched once per stable message id and
//! cached; a flag change never re-downloads it, and a copy of the same message
//! in a second mailbox is not fetched again. Three rules shape this module:
//!
//! 1. **`BODY.PEEK` only.** Every fetch here uses `BODY.PEEK[...]`, never
//!    `BODY[...]`, so reading or syncing a message never sets `\Seen` on the
//!    server (guiding rule 3). The command strings live in one place
//!    ([`IDENTITY_ITEMS`], [`BODY_ITEMS`]) and a test asserts neither contains
//!    a non-peek `BODY[`.
//! 2. **Identity first, body once.** The cheap identity pass fetches
//!    `UID FLAGS RFC822.SIZE` plus the four header fields; the stable id is
//!    resolved from those (and sticky reuse); only then, and only if the body
//!    is not already cached and its advertised size fits, is a bounded
//!    `BODY.PEEK[]` fetched. One extra byte detects unadvertised oversize.
//! 3. **Keep the `imap-next` swap cheap.** These helpers go THROUGH the
//!    existing `ImapSession` trait rather than widening it. async-imap's
//!    `Fetch` exposes `X-GM-MSGID` when requested by a capability-aware session.
//!    All ingest paths resolve it through the persistent identity store. RFC
//!    8474 `EMAILID` remains unavailable on this library's live path.
//!
//! ### EMAILID (RFC 8474), investigated
//!
//! `imap-proto` 0.17 parses `EMAILID`/`THREADID` into
//! `AttributeValue::EmailId` / `ThreadId`, but async-imap 0.12's `Fetch` type
//! exposes no accessor for them and keeps its parsed attributes private, so a
//! live `uid_fetch` cannot read an EMAILID back without either forking
//! async-imap or re-parsing the raw wire bytes it does not hand out. The
//! original implementation shipped the header-hash fallback on the live route
//! and kept the OBJECTID path as a pure parser unit-tested with a
//! synthetic response, ready for the day the trait is backed by `imap-next`
//! (which exposes attributes) — the swap stays local to the session impl.

use std::collections::{HashMap, HashSet};

use super::bodystructure::{self, BodyPartTree, EagerPartRequest, PartEncoding};
#[cfg(test)]
use super::identity::derive_message_id;
use super::identity::IdentityInputs;
use super::policy;
use super::session::{flag_to_wire, ImapSession};
#[cfg(test)]
use super::ImapStateStore;
use crate::provider::ProviderError;
use async_imap::imap_proto::{MessageSection, SectionPath};

/// The identity/flags pass: cheap, no body. `BODY.PEEK[HEADER.FIELDS (...)]`
/// returns only those four headers and never sets `\Seen`.
pub const IDENTITY_ITEMS: &str =
    "(UID FLAGS RFC822.SIZE BODY.PEEK[HEADER.FIELDS (MESSAGE-ID DATE FROM SUBJECT)])";

/// The identity-and-threading pass: the same cheap, `\Seen`-safe
/// `BODY.PEEK[HEADER.FIELDS (...)]` as [`IDENTITY_ITEMS`] but also carrying the
/// two threading headers (`IN-REPLY-TO`, `REFERENCES`). Every ingest tier uses
/// this pass, so threading comes from wire headers and only a missing header
/// needs a cached body as evidence. The hash inputs
/// ([`derive_message_id`](super::derive_message_id):
/// message-id/date/from/subject/size) are unchanged, so the same message keeps
/// ONE stable id whether it is fetched via this pass or [`IDENTITY_ITEMS`].
pub const INDEX_IDENTITY_ITEMS: &str =
    "(UID FLAGS RFC822.SIZE BODY.PEEK[HEADER.FIELDS (MESSAGE-ID IN-REPLY-TO REFERENCES DATE FROM SUBJECT)])";

/// A bounded full-body pass, with one sentinel byte beyond the cache ceiling
/// to detect oversize instead of silently truncating. PEEK never sets `\Seen`.
pub static BODY_ITEMS: std::sync::LazyLock<String> =
    std::sync::LazyLock::new(|| format!("(UID BODY.PEEK[]<0.{}>)", policy::MAX_RAW_FETCH_BYTES));

/// Minimal `RFC822.SIZE` fetch item for choosing whole-message vs
/// `BODYSTRUCTURE` text-first fetching on a cache miss.
pub const RFC822_SIZE_ITEMS: &str = "(UID RFC822.SIZE)";

/// Bounded `BODYSTRUCTURE` + header fetch item. Always uses `BODY.PEEK`.
pub static BODYSTRUCTURE_HEADER_ITEMS: std::sync::LazyLock<String> =
    std::sync::LazyLock::new(|| {
        format!(
            "(UID BODYSTRUCTURE BODY.PEEK[HEADER]<0.{}>)",
            policy::MAX_HEADER_SECTION_FETCH_BYTES
        )
    });

/// Build a single PEEK-only `UID FETCH` item list for all eager parts.
pub fn eager_part_fetch_items(requests: &[EagerPartRequest]) -> String {
    let mut parts = Vec::with_capacity(requests.len() + 1);
    parts.push("UID".to_string());
    for req in requests {
        let sentinel = req.wire_limit.saturating_add(1);
        parts.push(format!("BODY.PEEK[{}]<0.{sentinel}>", req.section));
    }
    format!("({})", parts.join(" "))
}

/// Build a bounded PEEK-only `UID FETCH` item list for one lazy attachment.
pub fn attachment_part_fetch_items(section: &str) -> String {
    format!(
        "(UID BODY.PEEK[{section}]<0.{}>)",
        policy::MAX_LAZY_ATTACHMENT_FETCH_BYTES
    )
}

fn find_matching_fetch<'a>(
    fetches: &'a [async_imap::types::Fetch],
    uid: u32,
) -> Option<&'a async_imap::types::Fetch> {
    fetches
        .iter()
        .find(|fetch| fetch.uid == Some(uid))
        .or_else(|| fetches.iter().find(|fetch| fetch.uid.is_none()))
}

/// Fetch only `RFC822.SIZE` for a single UID.
pub async fn fetch_rfc822_size(
    session: &mut dyn ImapSession,
    uid: u32,
) -> Result<Option<usize>, ProviderError> {
    let fetches = session
        .uid_fetch(&uid.to_string(), RFC822_SIZE_ITEMS)
        .await?;
    Ok(find_matching_fetch(&fetches, uid)
        .and_then(|fetch| fetch.size)
        .map(|size| size as usize))
}

/// Fetch `BODYSTRUCTURE` and bounded message headers for `uid`.
///
/// Returns `Ok(None)` when the server omits `BODYSTRUCTURE`, returns an
/// unusable tree, or returns headers over [`policy::MAX_HEADER_SECTION_BYTES`],
/// so callers fall back cleanly to bounded `BODY.PEEK[]`.
pub async fn fetch_bodystructure_and_header(
    session: &mut dyn ImapSession,
    uid: u32,
) -> Result<Option<(BodyPartTree, Vec<u8>)>, ProviderError> {
    let fetches = session
        .uid_fetch(&uid.to_string(), &BODYSTRUCTURE_HEADER_ITEMS)
        .await?;
    let Some(fetch) = find_matching_fetch(&fetches, uid) else {
        return Ok(None);
    };
    let Some(headers) = fetch.header() else {
        return Ok(None);
    };
    if policy::check_header_section_bytes(headers.len()).is_err() {
        log::warn!("imap lazy fetch: UID {uid} header section exceeded limit; falling back");
        return Ok(None);
    }
    let Some(bs) = fetch.bodystructure() else {
        return Ok(None);
    };
    match bodystructure::from_imap_bodystructure(bs) {
        Ok(tree) => Ok(Some((tree, headers.to_vec()))),
        Err(error) => {
            log::warn!("imap lazy fetch: UID {uid} unusable BODYSTRUCTURE ({error}); falling back");
            Ok(None)
        }
    }
}

/// Fetch and transfer-decode the selected eager text/inline parts in one
/// `UID FETCH` round trip. Oversize or undecodable individual parts are
/// omitted (staying lazy) rather than cached truncated or failing the message.
pub async fn fetch_eager_parts(
    session: &mut dyn ImapSession,
    uid: u32,
    requests: &[EagerPartRequest],
) -> Result<HashMap<String, Vec<u8>>, ProviderError> {
    if requests.is_empty() {
        return Ok(HashMap::new());
    }
    let items = eager_part_fetch_items(requests);
    let fetches = session.uid_fetch(&uid.to_string(), &items).await?;
    let Some(fetch) = find_matching_fetch(&fetches, uid) else {
        return Ok(HashMap::new());
    };
    let mut out = HashMap::with_capacity(requests.len());
    for req in requests {
        let Ok(components) = bodystructure::parse_section_components(&req.section) else {
            continue;
        };
        let path = SectionPath::Part(components, None);
        let Some(raw) = fetch.section(&path).or_else(|| {
            // Single-part messages returned as `BODY[1]` are handled above;
            // some servers omit the section on degenerate responses, so never
            // guess across multiple requested parts.
            (requests.len() == 1)
                .then(|| fetch.section(&SectionPath::Full(MessageSection::Text)))
                .flatten()
        }) else {
            continue;
        };
        if raw.len() > req.wire_limit {
            log::warn!(
                "imap lazy fetch: skipping eager part {} on UID {uid} ({} bytes > {} limit)",
                req.section,
                raw.len(),
                req.wire_limit
            );
            continue;
        }
        match bodystructure::decode_part_bytes(raw, &req.encoding) {
            Ok(decoded) => {
                out.insert(req.section.clone(), decoded);
            }
            Err(error) => {
                log::warn!(
                    "imap lazy fetch: failed to decode part {} on UID {uid}: {error}",
                    req.section
                );
            }
        }
    }
    Ok(out)
}

/// Fetch `BODYSTRUCTURE` and bounded headers for many UIDs in one round trip.
///
/// Matches strictly by `fetch.uid`; invalid, oversize, or missing UIDs are
/// omitted so callers fall back to whole-message `BODY.PEEK[]`. If a
/// multi-UID response omits `UID`, ownership is never guessed: missing UIDs
/// fall back to the single-UID fetch.
pub async fn fetch_bodystructure_and_header_batch(
    session: &mut dyn ImapSession,
    uids: &[u32],
) -> Result<HashMap<u32, (BodyPartTree, Vec<u8>)>, ProviderError> {
    if uids.is_empty() {
        return Ok(HashMap::new());
    }
    if uids.len() == 1 {
        let uid = uids[0];
        return Ok(match fetch_bodystructure_and_header(session, uid).await? {
            Some(pair) => HashMap::from([(uid, pair)]),
            None => HashMap::new(),
        });
    }
    let wanted: HashSet<u32> = uids.iter().copied().collect();
    let fetches = session
        .uid_fetch(&policy::uid_ranges(uids), &BODYSTRUCTURE_HEADER_ITEMS)
        .await?;
    let mut out: HashMap<u32, (BodyPartTree, Vec<u8>)> = HashMap::new();
    let mut omitted_uid = false;
    for fetch in &fetches {
        match fetch.uid {
            Some(uid) if wanted.contains(&uid) => {
                if out.contains_key(&uid) {
                    continue;
                }
                let Some(headers) = fetch.header() else {
                    continue;
                };
                if policy::check_header_section_bytes(headers.len()).is_err() {
                    log::warn!(
                        "imap lazy fetch: UID {uid} header section exceeded limit; falling back"
                    );
                    continue;
                }
                let Some(bs) = fetch.bodystructure() else {
                    continue;
                };
                match bodystructure::from_imap_bodystructure(bs) {
                    Ok(tree) => {
                        out.insert(uid, (tree, headers.to_vec()));
                    }
                    Err(error) => {
                        log::warn!(
                            "imap lazy fetch: UID {uid} unusable BODYSTRUCTURE ({error}); falling back"
                        );
                    }
                }
            }
            Some(_) => {}
            None => {
                omitted_uid = true;
            }
        }
    }
    if omitted_uid {
        for &uid in uids {
            if !out.contains_key(&uid) {
                if let Some(pair) = fetch_bodystructure_and_header(session, uid).await? {
                    out.insert(uid, pair);
                }
            }
        }
    }
    Ok(out)
}

fn decode_eager_parts_from_fetch(
    fetch: &async_imap::types::Fetch,
    uid: u32,
    requests: &[EagerPartRequest],
) -> HashMap<String, Vec<u8>> {
    let mut out = HashMap::with_capacity(requests.len());
    for req in requests {
        let Ok(components) = bodystructure::parse_section_components(&req.section) else {
            continue;
        };
        let path = SectionPath::Part(components, None);
        let Some(raw) = fetch.section(&path).or_else(|| {
            (requests.len() == 1)
                .then(|| fetch.section(&SectionPath::Full(MessageSection::Text)))
                .flatten()
        }) else {
            continue;
        };
        if raw.len() > req.wire_limit {
            log::warn!(
                "imap lazy fetch: skipping eager part {} on UID {uid} ({} bytes > {} limit)",
                req.section,
                raw.len(),
                req.wire_limit
            );
            continue;
        }
        match bodystructure::decode_part_bytes(raw, &req.encoding) {
            Ok(decoded) => {
                out.insert(req.section.clone(), decoded);
            }
            Err(error) => {
                log::warn!(
                    "imap lazy fetch: failed to decode part {} on UID {uid}: {error}",
                    req.section
                );
            }
        }
    }
    out
}

/// Fetch eager parts for many UIDs, grouping by `(section, wire_limit)`
/// signature so each group needs one `UID FETCH` per planned batch. Decoding
/// always uses each UID's own requests (encodings may differ within a group).
/// UIDs with no requests cost no round trip.
pub async fn fetch_eager_parts_batch(
    session: &mut dyn ImapSession,
    requests: &[(u32, &[EagerPartRequest])],
) -> Result<HashMap<u32, HashMap<String, Vec<u8>>>, ProviderError> {
    let mut groups: Vec<(Vec<(String, usize)>, Vec<(u32, &[EagerPartRequest])>)> = Vec::new();
    for &(uid, reqs) in requests {
        if reqs.is_empty() {
            continue;
        }
        let signature: Vec<(String, usize)> = reqs
            .iter()
            .map(|req| (req.section.clone(), req.wire_limit))
            .collect();
        match groups.iter_mut().find(|(sig, _)| *sig == signature) {
            Some((_, members)) => members.push((uid, reqs)),
            None => groups.push((signature, vec![(uid, reqs)])),
        }
    }

    let mut out: HashMap<u32, HashMap<String, Vec<u8>>> = HashMap::new();
    for (_, members) in &groups {
        let sizes: Vec<usize> = members
            .iter()
            .map(|(_, reqs)| {
                reqs.iter()
                    .fold(0usize, |acc, req| acc.saturating_add(req.octets))
            })
            .collect();
        let batches = policy::plan_body_batches(
            &sizes,
            policy::BODY_BATCH_MAX_BYTES,
            policy::BODY_BATCH_MAX_MESSAGES,
        );
        for batch in batches {
            let batch_members: Vec<(u32, &[EagerPartRequest])> =
                batch.iter().map(|&idx| members[idx]).collect();
            if batch_members.len() == 1 {
                let (uid, reqs) = batch_members[0];
                out.insert(uid, fetch_eager_parts(session, uid, reqs).await?);
                continue;
            }
            let batch_uids: Vec<u32> = batch_members.iter().map(|(uid, _)| *uid).collect();
            let wanted: HashSet<u32> = batch_uids.iter().copied().collect();
            let by_uid: HashMap<u32, &[EagerPartRequest]> = batch_members.iter().copied().collect();
            let items = eager_part_fetch_items(batch_members[0].1);
            let fetches = session
                .uid_fetch(&policy::uid_ranges(&batch_uids), &items)
                .await?;
            let mut omitted_uid = false;
            for fetch in &fetches {
                match fetch.uid {
                    Some(uid) if wanted.contains(&uid) => {
                        if out.contains_key(&uid) {
                            continue;
                        }
                        if let Some(reqs) = by_uid.get(&uid) {
                            let decoded = decode_eager_parts_from_fetch(fetch, uid, reqs);
                            out.insert(uid, decoded);
                        }
                    }
                    Some(_) => {}
                    None => {
                        omitted_uid = true;
                    }
                }
            }
            if omitted_uid {
                for (uid, reqs) in &batch_members {
                    if !out.contains_key(uid) {
                        out.insert(*uid, fetch_eager_parts(session, *uid, reqs).await?);
                    }
                }
            }
        }
    }
    Ok(out)
}

/// Lazily fetch and transfer-decode one attachment section with bounded wire
/// and decoded size checks.
pub async fn fetch_attachment_part(
    session: &mut dyn ImapSession,
    uid: u32,
    section: &str,
    encoding: &PartEncoding,
) -> Result<Option<Vec<u8>>, ProviderError> {
    let components = bodystructure::parse_section_components(section)?;
    let items = attachment_part_fetch_items(section);
    let fetches = session.uid_fetch(&uid.to_string(), &items).await?;
    let Some(fetch) = find_matching_fetch(&fetches, uid) else {
        return Ok(None);
    };
    let path = SectionPath::Part(components, None);
    let Some(raw) = fetch.section(&path) else {
        return Ok(None);
    };
    policy::check_lazy_attachment_wire_bytes(raw.len())?;
    let decoded = bodystructure::decode_part_bytes(raw, encoding)?;
    if decoded.len() > threestrands_mail_mime::MAX_ATTACHMENT_BYTES {
        return Err(ProviderError::PermanentClientRejection(format!(
            "attachment is {} bytes, over the {} MB local limit",
            decoded.len(),
            threestrands_mail_mime::MAX_ATTACHMENT_BYTES / 1024 / 1024
        )));
    }
    Ok(Some(decoded))
}

/// Outcome of attempting a `BODYSTRUCTURE` text-first fetch (with automatic
/// whole-message `BODY.PEEK[]` fallback for S/MIME or unusable structures).
pub(super) enum PartialFetchOutcome {
    Partial {
        cached: crate::db::imap::CachedPartialBody,
    },
    Full {
        raw: Vec<u8>,
    },
    TooLarge(usize),
    Missing,
}

/// Fetch a message via `BODYSTRUCTURE` + headers + eager text/inline parts,
/// storing the result in the sidecar cache. Falls back to bounded
/// `BODY.PEEK[]` for S/MIME containers or missing/unusable `BODYSTRUCTURE`.
pub(super) async fn fetch_partial_or_fallback(
    session: &mut dyn ImapSession,
    cache: &BodyCache,
    uid: u32,
    message_id: &str,
    advertised_size: usize,
    fetched_at: i64,
) -> Result<PartialFetchOutcome, ProviderError> {
    if let Some((tree, headers)) = fetch_bodystructure_and_header(session, uid).await? {
        if !bodystructure::is_smime(&tree) {
            let eager = bodystructure::select_eager_parts(&tree);
            let parts = fetch_eager_parts(session, uid, &eager).await?;
            let structure_json = serde_json::to_string(&tree).map_err(|error| {
                ProviderError::Other(format!("failed to serialize BODYSTRUCTURE: {error}"))
            })?;
            let size = headers
                .len()
                .saturating_add(structure_json.len())
                .saturating_add(parts.values().map(Vec::len).sum::<usize>())
                as i64;
            let cache_clone = cache.clone();
            let id = message_id.to_owned();
            let headers_clone = headers.clone();
            let structure_clone = structure_json.clone();
            let parts_clone = parts.clone();
            crate::mail_work::run(move || {
                let refs: Vec<(&str, &[u8])> = parts_clone
                    .iter()
                    .map(|(k, v)| (k.as_str(), v.as_slice()))
                    .collect();
                cache_clone
                    .put_partial(
                        &id,
                        &headers_clone,
                        &structure_clone,
                        &refs,
                        size,
                        fetched_at,
                    )
                    .map_err(db_to_provider)
            })
            .await?;
            return Ok(PartialFetchOutcome::Partial {
                cached: crate::db::imap::CachedPartialBody {
                    headers,
                    structure_json,
                    parts,
                    size,
                    fetched_at,
                },
            });
        }
    }

    // Fallback: S/MIME message or unusable/missing BODYSTRUCTURE.
    if advertised_size > 0 && policy::check_raw_message_bytes(advertised_size).is_err() {
        return Ok(PartialFetchOutcome::TooLarge(advertised_size));
    }
    let mut fetcher = SessionBodyFetcher { session };
    match fetcher.read_for_sync(uid).await? {
        BodyRead::Bytes(raw) => {
            if policy::check_raw_message_bytes(raw.len()).is_err() {
                return Ok(PartialFetchOutcome::TooLarge(raw.len()));
            }
            let cache_clone = cache.clone();
            let id = message_id.to_owned();
            let raw_clone = raw.clone();
            crate::mail_work::run(move || {
                cache_clone
                    .put(&id, &raw_clone, fetched_at)
                    .map_err(db_to_provider)
            })
            .await?;
            Ok(PartialFetchOutcome::Full { raw })
        }
        BodyRead::TooLarge(size) => Ok(PartialFetchOutcome::TooLarge(size)),
        BodyRead::Missing => Ok(PartialFetchOutcome::Missing),
    }
}

/// Batched [`fetch_partial_or_fallback`] for a chunk of new messages.
///
/// Each item is `(uid, message_id, advertised_size, read_threading)`. Items
/// are processed in `BODY_BATCH_MAX_MESSAGES` chunks: one batched
/// `BODYSTRUCTURE`+header fetch, one batched eager-part fetch per signature
/// group for the non-S/MIME candidates (written to the cache in a single
/// `mail_work::run`), and batched whole-message `BODY.PEEK[]` for the
/// S/MIME / missing-BODYSTRUCTURE fallback. Advertised-oversize fallbacks are
/// skipped without re-entering lazy fetching. Returns the cached message IDs
/// (in item order) and threading headers where `read_threading` was set.
pub(super) async fn fetch_partial_batch_or_fallback(
    session: &mut dyn ImapSession,
    cache: &BodyCache,
    items: &[(u32, String, usize, bool)],
    fetched_at: i64,
) -> Result<
    (
        Vec<String>,
        HashMap<String, super::rfc822::ThreadingHeaders>,
    ),
    ProviderError,
> {
    let mut stored: HashSet<String> = HashSet::new();
    let mut threading_headers: HashMap<String, super::rfc822::ThreadingHeaders> = HashMap::new();

    struct PartialCandidate {
        uid: u32,
        message_id: String,
        read_threading: bool,
        tree: BodyPartTree,
        headers: Vec<u8>,
    }

    for chunk in items.chunks(policy::BODY_BATCH_MAX_MESSAGES) {
        let uids: Vec<u32> = chunk.iter().map(|(uid, _, _, _)| *uid).collect();
        let bs_map = fetch_bodystructure_and_header_batch(session, &uids).await?;

        let mut partials: Vec<PartialCandidate> = Vec::new();
        let mut fallback: Vec<&(u32, String, usize, bool)> = Vec::new();
        for item in chunk {
            match bs_map.get(&item.0) {
                Some((tree, headers)) if !bodystructure::is_smime(tree) => {
                    partials.push(PartialCandidate {
                        uid: item.0,
                        message_id: item.1.clone(),
                        read_threading: item.3,
                        tree: tree.clone(),
                        headers: headers.clone(),
                    });
                }
                _ => fallback.push(item),
            }
        }

        if !partials.is_empty() {
            let eager_owned: Vec<Vec<EagerPartRequest>> = partials
                .iter()
                .map(|candidate| bodystructure::select_eager_parts(&candidate.tree))
                .collect();
            let requests: Vec<(u32, &[EagerPartRequest])> = partials
                .iter()
                .zip(&eager_owned)
                .map(|(candidate, eager)| (candidate.uid, eager.as_slice()))
                .collect();
            let parts_by_uid = fetch_eager_parts_batch(session, &requests).await?;

            struct PartialEntry {
                message_id: String,
                headers: Vec<u8>,
                structure_json: String,
                parts: HashMap<String, Vec<u8>>,
                size: i64,
            }
            let mut entries: Vec<PartialEntry> = Vec::with_capacity(partials.len());
            for candidate in &partials {
                let structure_json = serde_json::to_string(&candidate.tree).map_err(|error| {
                    ProviderError::Other(format!("failed to serialize BODYSTRUCTURE: {error}"))
                })?;
                let parts = parts_by_uid
                    .get(&candidate.uid)
                    .cloned()
                    .unwrap_or_default();
                let size = candidate
                    .headers
                    .len()
                    .saturating_add(structure_json.len())
                    .saturating_add(parts.values().map(Vec::len).sum::<usize>())
                    as i64;
                if candidate.read_threading {
                    threading_headers.insert(
                        candidate.message_id.clone(),
                        parse_threading_headers(&candidate.headers),
                    );
                }
                stored.insert(candidate.message_id.clone());
                entries.push(PartialEntry {
                    message_id: candidate.message_id.clone(),
                    headers: candidate.headers.clone(),
                    structure_json,
                    parts,
                    size,
                });
            }
            let cache_clone = cache.clone();
            crate::mail_work::run(move || {
                for entry in &entries {
                    let refs: Vec<(&str, &[u8])> = entry
                        .parts
                        .iter()
                        .map(|(k, v)| (k.as_str(), v.as_slice()))
                        .collect();
                    cache_clone
                        .put_partial(
                            &entry.message_id,
                            &entry.headers,
                            &entry.structure_json,
                            &refs,
                            entry.size,
                            fetched_at,
                        )
                        .map_err(db_to_provider)?;
                }
                Ok::<(), ProviderError>(())
            })
            .await?;
        }

        let mut fetchable: Vec<&(u32, String, usize, bool)> = Vec::new();
        for item in fallback {
            let (_, message_id, advertised_size, _) = item;
            if *advertised_size > 0 && policy::check_raw_message_bytes(*advertised_size).is_err() {
                log::warn!(
                    "imap sync: skipping body for {message_id} ({advertised_size} bytes over cache limit)"
                );
                continue;
            }
            fetchable.push(item);
        }
        if !fetchable.is_empty() {
            let sizes: Vec<usize> = fetchable.iter().map(|item| item.2).collect();
            let batches = policy::plan_body_batches(
                &sizes,
                policy::BODY_BATCH_MAX_BYTES,
                policy::BODY_BATCH_MAX_MESSAGES,
            );
            for batch in batches {
                let batch_items: Vec<&(u32, String, usize, bool)> =
                    batch.iter().map(|&idx| fetchable[idx]).collect();
                let batch_uids: Vec<u32> = batch_items.iter().map(|item| item.0).collect();
                let mut reads = {
                    let mut fetcher = SessionBodyFetcher {
                        session: &mut *session,
                    };
                    fetcher.read_batch_for_sync(&batch_uids).await?
                };
                let mut to_store: Vec<(String, Vec<u8>, bool)> = Vec::new();
                let mut missing_message_id: Option<String> = None;
                for item in batch_items {
                    match reads.remove(&item.0).unwrap_or(BodyRead::Missing) {
                        BodyRead::TooLarge(size) => {
                            log::warn!(
                                "imap sync: skipping body for {} ({size} bytes over cache limit)",
                                item.1
                            );
                        }
                        BodyRead::Bytes(raw) => {
                            if policy::check_raw_message_bytes(raw.len()).is_err() {
                                log::warn!(
                                    "imap sync: skipping body for {} ({} bytes over cache limit)",
                                    item.1,
                                    raw.len()
                                );
                                continue;
                            }
                            to_store.push((item.1.clone(), raw, item.3));
                        }
                        BodyRead::Missing => {
                            missing_message_id.get_or_insert_with(|| item.1.clone());
                        }
                    }
                }
                if !to_store.is_empty() {
                    for (message_id, raw, read_threading) in &to_store {
                        if *read_threading {
                            threading_headers.insert(
                                message_id.clone(),
                                threading_headers_from_header_section(raw),
                            );
                        }
                        stored.insert(message_id.clone());
                    }
                    let cache_clone = cache.clone();
                    crate::mail_work::run(move || {
                        let entries: Vec<(&str, &[u8], i64)> = to_store
                            .iter()
                            .map(|(message_id, raw, _)| {
                                (message_id.as_str(), raw.as_slice(), fetched_at)
                            })
                            .collect();
                        cache_clone.put_batch(&entries).map_err(db_to_provider)
                    })
                    .await?;
                }
                if let Some(message_id) = missing_message_id {
                    return Err(ProviderError::TransientTransport(format!(
                        "no body returned for {message_id}; treating as a dropped fetch"
                    )));
                }
            }
        }
    }

    let mut cached: Vec<String> = Vec::new();
    let mut seen: HashSet<&str> = HashSet::new();
    for item in items {
        if stored.contains(&item.1) && seen.insert(item.1.as_str()) {
            cached.push(item.1.clone());
        }
    }
    Ok((cached, threading_headers))
}

/// One message's identity/flags row from the cheap pass.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IdentityRow {
    pub uid: u32,
    pub flags: Vec<String>,
    pub inputs: IdentityInputs,
    pub labels: Option<Vec<String>>,
}

/// Decode raw `X-GM-LABELS` values from the wire: imap-proto retains
/// quoted-string escapes, so decode only the two IMAP quoted specials;
/// atom system labels such as `\Inbox` stay untouched. Sorted/deduped.
pub(super) fn decode_gmail_labels<'a>(labels: impl IntoIterator<Item = &'a str>) -> Vec<String> {
    let mut labels: Vec<String> = labels
        .into_iter()
        .map(|label| {
            let mut chars = label.chars().peekable();
            let mut out = String::new();
            while let Some(ch) = chars.next() {
                if ch == '\\' && chars.peek().is_some_and(|ch| matches!(ch, '\\' | '"')) {
                    if let Some(escaped) = chars.next() {
                        out.push(escaped);
                    }
                } else {
                    out.push(ch);
                }
            }
            out
        })
        .collect();
    labels.sort();
    labels.dedup();
    labels
}

pub(super) fn server_labels(fetch: &async_imap::types::Fetch) -> Option<Vec<String>> {
    fetch
        .gmail_labels()
        .map(|labels| decode_gmail_labels(labels.iter().map(|label| label.as_ref())))
}

/// Parse the four identity headers out of a `BODY.PEEK[HEADER.FIELDS (...)]`
/// block into [`IdentityInputs`] (minus any EMAILID, which the caller supplies
/// separately). Unfolds continuation lines; never panics on hostile bytes.
pub fn parse_identity_headers(header_block: &[u8], rfc822_size: u32) -> IdentityInputs {
    let text = String::from_utf8_lossy(header_block);
    let mut inputs = IdentityInputs {
        rfc822_size,
        ..Default::default()
    };
    let mut headers: Vec<(String, String)> = Vec::new();
    for line in text.split('\n') {
        let line = line.strip_suffix('\r').unwrap_or(line);
        if line.is_empty() {
            continue;
        }
        if line.starts_with([' ', '\t']) {
            if let Some(last) = headers.last_mut() {
                last.1.push(' ');
                last.1.push_str(line.trim());
            }
            continue;
        }
        if let Some((name, value)) = line.split_once(':') {
            headers.push((name.trim().to_ascii_lowercase(), value.trim().to_string()));
        }
    }
    for (name, value) in headers {
        match name.as_str() {
            "message-id" => inputs.message_id = Some(value),
            "date" => inputs.date = Some(value),
            "from" => inputs.from = Some(value),
            "subject" => inputs.subject = Some(value),
            _ => {}
        }
    }
    inputs
}

/// Fetch just the flags for a UID set with [`FLAGS_ITEMS`] — no body, no
/// headers, no size. Returns `(uid, wire flags)` per responded UID. The
/// per-poll flag sweep uses this so it never re-fetches headers for a whole
/// window of messages.
pub async fn fetch_flags_only(
    session: &mut dyn ImapSession,
    uid_set: &str,
) -> Result<Vec<(u32, Vec<String>, Option<Vec<String>>)>, ProviderError> {
    let fetches = session.uid_fetch(uid_set, FLAGS_ITEMS).await?;
    let mut rows = Vec::with_capacity(fetches.len());
    for fetch in &fetches {
        let Some(uid) = fetch.uid else {
            continue;
        };
        let flags = fetch.flags().map(|flag| flag_to_wire(&flag)).collect();
        rows.push((uid, flags, server_labels(fetch)));
    }
    Ok(rows)
}

/// Fetch flags (and Gmail labels) only for messages in `uid_set` whose
/// modseq is above `modseq` (RFC 7162 `CHANGEDSINCE`). Requires CONDSTORE.
pub async fn fetch_flags_changed_since(
    session: &mut dyn ImapSession,
    uid_set: &str,
    modseq: u64,
) -> Result<Vec<(u32, Vec<String>, Option<Vec<String>>)>, ProviderError> {
    let items = format!("{FLAGS_ITEMS} (CHANGEDSINCE {modseq})");
    let fetches = session.uid_fetch(uid_set, &items).await?;
    let mut rows = Vec::with_capacity(fetches.len());
    for fetch in &fetches {
        let Some(uid) = fetch.uid else {
            continue;
        };
        let flags = fetch.flags().map(|flag| flag_to_wire(&flag)).collect();
        rows.push((uid, flags, server_labels(fetch)));
    }
    Ok(rows)
}

/// Collect identity rows for a UID set via the cheap identity pass. EMAILID is
/// not read here (async-imap's `Fetch` cannot surface it). The session requests
/// X-GM-MSGID only when advertised; headers remain the ordinary IMAP fallback.
pub async fn fetch_identity(
    session: &mut dyn ImapSession,
    uid_set: &str,
) -> Result<Vec<IdentityRow>, ProviderError> {
    let fetches = session.uid_fetch(uid_set, IDENTITY_ITEMS).await?;
    let mut rows = Vec::with_capacity(fetches.len());
    for fetch in &fetches {
        let Some(uid) = fetch.uid else {
            // A FETCH without a UID is not addressable; skip rather than guess.
            continue;
        };
        let flags = fetch.flags().map(|flag| flag_to_wire(&flag)).collect();
        let header_block = fetch.header().unwrap_or_default();
        let mut inputs = parse_identity_headers(header_block, fetch.size.unwrap_or(0));
        inputs.gmail_message_id = fetch.gmail_msg_id().copied();
        rows.push(IdentityRow {
            uid,
            flags,
            inputs,
            labels: server_labels(fetch),
        });
    }
    Ok(rows)
}

/// Collect identity and threading rows for a UID set via [`INDEX_IDENTITY_ITEMS`], pairing
/// each identity row with the threading headers (`IN-REPLY-TO`, `REFERENCES`,
/// and the `Message-ID` for the threader) parsed from the SAME header block.
/// For a mailbox synced index-only (no body fetched) these headers are the
/// threading inputs; the hash inputs in [`IdentityRow`] are identical to
/// [`fetch_identity`], so the stable id is the same.
pub async fn fetch_identity_index<S: ImapSession + ?Sized>(
    session: &mut S,
    uid_set: &str,
) -> Result<Vec<(IdentityRow, super::rfc822::ThreadingHeaders)>, ProviderError> {
    let fetches = session.uid_fetch(uid_set, INDEX_IDENTITY_ITEMS).await?;
    let mut rows = Vec::with_capacity(fetches.len());
    for fetch in &fetches {
        let Some(uid) = fetch.uid else {
            continue;
        };
        let flags = fetch.flags().map(|flag| flag_to_wire(&flag)).collect();
        let header_block = fetch.header().unwrap_or_default();
        let mut inputs = parse_identity_headers(header_block, fetch.size.unwrap_or(0));
        inputs.gmail_message_id = fetch.gmail_msg_id().copied();
        let threading = parse_threading_headers(header_block);
        rows.push((
            IdentityRow {
                uid,
                flags,
                inputs,
                labels: server_labels(fetch),
            },
            threading,
        ));
    }
    Ok(rows)
}

/// Parse `Message-ID`, `In-Reply-To` and `References` out of a
/// `BODY.PEEK[HEADER.FIELDS (...)]` block into [`ThreadingHeaders`]. Unfolds
/// continuation lines; panic-free on hostile bytes. Mirrors the header parsing
/// `parse_identity_headers` does, but keeps the threading triple rather than
/// the identity quad.
pub fn parse_threading_headers(header_block: &[u8]) -> super::rfc822::ThreadingHeaders {
    let text = String::from_utf8_lossy(header_block);
    let mut headers: Vec<(String, String)> = Vec::new();
    for line in text.split('\n') {
        let line = line.strip_suffix('\r').unwrap_or(line);
        if line.is_empty() {
            continue;
        }
        if line.starts_with([' ', '\t']) {
            if let Some(last) = headers.last_mut() {
                last.1.push(' ');
                last.1.push_str(line.trim());
            }
            continue;
        }
        if let Some((name, value)) = line.split_once(':') {
            headers.push((name.trim().to_ascii_lowercase(), value.trim().to_string()));
        }
    }
    let mut out = super::rfc822::ThreadingHeaders::default();
    for (name, value) in headers {
        match name.as_str() {
            "message-id" => out.message_id = Some(value),
            "in-reply-to" => out.in_reply_to = Some(value),
            "references" => out.references = Some(value),
            _ => {}
        }
    }
    out
}

/// [`parse_threading_headers`] over the header section of a whole RFC 5322
/// message: everything before the first empty line, or all of `raw` when there
/// is none. Uses the same parser as the wire header pass, so values keep the
/// wire form (`<id@host>`) and never need a full MIME parse.
pub fn threading_headers_from_header_section(raw: &[u8]) -> super::rfc822::ThreadingHeaders {
    let end = raw
        .iter()
        .enumerate()
        .find_map(|(index, &byte)| {
            let rest = &raw[index + 1..];
            (byte == b'\n' && (rest.starts_with(b"\n") || rest.starts_with(b"\r\n")))
                .then_some(index + 1)
        })
        .unwrap_or(raw.len());
    parse_threading_headers(&raw[..end])
}

/// A bounded wire read distinguishes policy limits from server rejections.
/// The oversized literal is never cloned into an owned body.
pub enum BodyRead {
    Missing,
    Bytes(Vec<u8>),
    TooLarge(usize),
}

/// The whole-body wire seam: fetch one UID's body with `BODY.PEEK[]`.
/// Production caching goes through [`cache_body`] and the test-only
/// [`resolve_and_cache_body`] uses the same trait.
///
/// This is a NARROW seam over [`ImapSession`], not a widening of it: the real
/// implementation ([`SessionBodyFetcher`]) wraps an `ImapSession` and calls its
/// `uid_fetch`. async-imap's `Fetch` cannot be constructed outside its crate,
/// so this trait is also what lets the body cache be unit-tested with a counting
/// fake that returns bytes directly — proving "fetched once" without a server.
#[async_trait::async_trait]
pub trait BodyFetcher: Send {
    /// Return the raw RFC 5322 bytes for `uid`, or `None` if the server gave
    /// no body. Must use a bounded `BODY.PEEK[]` request so it never sets
    /// `\Seen` or requests an unbounded literal when RFC822.SIZE is missing.
    async fn fetch_raw_body(&mut self, uid: u32) -> Result<Option<Vec<u8>>, ProviderError>;

    async fn read_for_sync(&mut self, uid: u32) -> Result<BodyRead, ProviderError> {
        Ok(match self.fetch_raw_body(uid).await? {
            Some(raw) => BodyRead::Bytes(raw),
            None => BodyRead::Missing,
        })
    }

    async fn read_batch_for_sync(
        &mut self,
        uids: &[u32],
    ) -> Result<HashMap<u32, BodyRead>, ProviderError> {
        let mut results = HashMap::with_capacity(uids.len());
        for &uid in uids {
            results.insert(uid, self.read_for_sync(uid).await?);
        }
        Ok(results)
    }
}

/// The production [`BodyFetcher`]: `BODY.PEEK[]` over a real [`ImapSession`].
pub struct SessionBodyFetcher<'a> {
    pub session: &'a mut dyn ImapSession,
}

#[async_trait::async_trait]
impl BodyFetcher for SessionBodyFetcher<'_> {
    async fn fetch_raw_body(&mut self, uid: u32) -> Result<Option<Vec<u8>>, ProviderError> {
        match self.read_for_sync(uid).await? {
            BodyRead::Missing => Ok(None),
            BodyRead::Bytes(raw) => Ok(Some(raw)),
            BodyRead::TooLarge(size) => {
                policy::check_raw_message_bytes(size)?;
                unreachable!("TooLarge always exceeds the raw body limit")
            }
        }
    }

    async fn read_for_sync(&mut self, uid: u32) -> Result<BodyRead, ProviderError> {
        let fetches = self
            .session
            .uid_fetch(&uid.to_string(), &BODY_ITEMS)
            .await?;
        let body = fetches
            .iter()
            .find(|fetch| fetch.uid == Some(uid) && fetch.body().is_some())
            .and_then(|fetch| fetch.body())
            // Some servers omit UID in the single-UID response. Never accept
            // a different UID's body as this message.
            .or_else(|| {
                fetches
                    .iter()
                    .filter(|fetch| fetch.uid.is_none())
                    .find_map(|fetch| fetch.body())
            });
        Ok(match body {
            Some(bytes) if policy::check_raw_message_bytes(bytes.len()).is_err() => {
                BodyRead::TooLarge(bytes.len())
            }
            Some(bytes) => BodyRead::Bytes(bytes.to_vec()),
            None => BodyRead::Missing,
        })
    }

    async fn read_batch_for_sync(
        &mut self,
        uids: &[u32],
    ) -> Result<HashMap<u32, BodyRead>, ProviderError> {
        if uids.is_empty() {
            return Ok(HashMap::new());
        }
        if uids.len() == 1 {
            let uid = uids[0];
            return Ok(HashMap::from([(uid, self.read_for_sync(uid).await?)]));
        }

        let set = policy::uid_ranges(uids);
        let fetches = self.session.uid_fetch(&set, &BODY_ITEMS).await?;
        let wanted: HashSet<u32> = uids.iter().copied().collect();
        let mut out: HashMap<u32, BodyRead> = HashMap::with_capacity(wanted.len());
        let mut omitted_uid_body = false;

        for fetch in &fetches {
            let Some(bytes) = fetch.body() else {
                continue;
            };
            match fetch.uid {
                Some(uid) if wanted.contains(&uid) => {
                    out.entry(uid).or_insert_with(|| {
                        if policy::check_raw_message_bytes(bytes.len()).is_err() {
                            BodyRead::TooLarge(bytes.len())
                        } else {
                            BodyRead::Bytes(bytes.to_vec())
                        }
                    });
                }
                Some(_) => {}
                None => {
                    // Never guess which UID a UID-less response belongs to in a
                    // multi-UID batch; fall back to single-UID fetches below.
                    omitted_uid_body = true;
                }
            }
        }

        if omitted_uid_body && out.len() < wanted.len() {
            for &uid in uids {
                if !out.contains_key(&uid) {
                    out.insert(uid, self.read_for_sync(uid).await?);
                }
            }
        }

        for &uid in uids {
            out.entry(uid).or_insert(BodyRead::Missing);
        }
        Ok(out)
    }
}

pub use crate::db::imap::BodyCache;

fn db_to_provider(error: crate::db::DatabaseError) -> ProviderError {
    ProviderError::Other(error.to_string())
}

/// A FLAGS-only fetch item: no body, no header fields, no RFC822.SIZE. Used by
/// the per-poll flag sweep, which only needs each UID's current flags and must
/// not re-fetch headers for up to a full window of messages every poll.
/// [`IDENTITY_ITEMS`] remains the lighter pass for move and label reconciliation;
/// new-mail ingest uses [`INDEX_IDENTITY_ITEMS`]. `UID` is implicit in a
/// `UID FETCH` response but asked for so the response always carries it.
pub const FLAGS_ITEMS: &str = "(UID FLAGS)";

#[cfg(test)]
/// The outcome of resolving a message's id and caching its body WITHOUT
/// writing its location row — the location is deferred to the atomic round
/// commit so a mid-round failure writes nothing durable.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResolvedBody {
    /// The stable message id (sticky if already recorded, else derived).
    pub message_id: String,
    /// True when the body was skipped because it is oversize/understated: the
    /// message is still recorded (location + thread) but has no cached body,
    /// and the reason is logged. False when the body is cached (or was already).
    pub body_skipped: bool,
}

/// Resolve a message's stable id and cache its body exactly once.
///
/// 1. Resolve through account-scoped persistent identity mappings. Exact
///    locations teach new server IDs without re-keying known messages.
/// 2. Reuse authoritative server IDs across folders/resets; use the header
///    fallback only when there is no known ambiguity. Stop on conflicts.
/// 3. If the body is not cached, `BODY.PEEK[]` once and store it. A second
///    call for the same message, OR a second copy of it in another mailbox,
///    resolves to the same id and performs NO second body fetch.
///
/// It does NOT write the `imap_locations` row: the location write belongs to
/// the caller's atomic round commit. It also NEVER returns a
/// policy rejection for an oversize message: such a message is recorded with
/// `body_skipped = true` and a logged reason so one bad message cannot wedge a
/// round (SLICE5A_FIXES item 2). Genuine server/auth/transport errors from
/// the body fetch still propagate.
///
/// `fetched_at` is caller-supplied for deterministic tests.
#[cfg(test)]
pub async fn resolve_and_cache_body(
    body_fetcher: &mut dyn BodyFetcher,
    store: &ImapStateStore,
    cache: &BodyCache,
    mailbox: &str,
    uidvalidity: i64,
    row: &IdentityRow,
    fetched_at: i64,
) -> Result<ResolvedBody, ProviderError> {
    let uid = row.uid as i64;

    let store = store.clone();
    let body_cache = cache.clone();
    let mailbox = mailbox.to_owned();
    let inputs = row.inputs.clone();
    let (message_id, cached) = crate::mail_work::run(move || {
        let message_id = store
            .resolve_message_identity(&mailbox, uidvalidity, uid, &inputs)
            .map_err(db_to_provider)?;
        let cached = body_cache.contains(&message_id).map_err(db_to_provider)?;
        Ok((message_id, cached))
    })
    .await?;

    let body_cached = cached
        || matches!(
            cache_body(body_fetcher, cache, row, &message_id, fetched_at, false).await?,
            CachedBody::Stored(_)
        );
    Ok(ResolvedBody {
        message_id,
        body_skipped: !body_cached,
    })
}

/// What [`cache_body`] did with one uncached body.
#[cfg(test)]
#[derive(Debug, PartialEq, Eq)]
pub(super) enum CachedBody {
    /// Over the cache limit: the message syncs from its headers alone.
    Skipped,
    /// Stored. Carries the body's own threading headers when the caller asked
    /// for them, parsed from the bytes already in memory.
    Stored(Option<super::rfc822::ThreadingHeaders>),
}

/// Fetch and store one uncached body. Oversize messages still participate in
/// the UID round using their headers. With `read_threading`, a stored body's
/// threading headers come back too, so a sparse wire header block can be
/// completed without reading the body back out of the cache.
#[cfg(test)]
pub(super) async fn cache_body(
    body_fetcher: &mut dyn BodyFetcher,
    cache: &BodyCache,
    row: &IdentityRow,
    message_id: &str,
    fetched_at: i64,
    read_threading: bool,
) -> Result<CachedBody, ProviderError> {
    // Advertised oversize: skip the body, record the message anyway.
    if policy::check_raw_message_bytes(row.inputs.rfc822_size as usize).is_err() {
        log::warn!(
            "imap sync: skipping body for {message_id} (advertised {} bytes over cache limit)",
            row.inputs.rfc822_size
        );
        return Ok(CachedBody::Skipped);
    }

    match body_fetcher.read_for_sync(row.uid).await {
        Ok(BodyRead::TooLarge(size)) => {
            log::warn!("imap sync: skipping body for {message_id} ({size} bytes over cache limit)");
            Ok(CachedBody::Skipped)
        }
        Ok(BodyRead::Bytes(raw)) => {
            // A body larger than the limit despite an honest advertised size
            // (understated/absent): skip it, do not fail the round.
            if policy::check_raw_message_bytes(raw.len()).is_err() {
                log::warn!(
                    "imap sync: skipping body for {message_id} ({} bytes over cache limit)",
                    raw.len()
                );
                return Ok(CachedBody::Skipped);
            }
            let cache = cache.clone();
            let message_id = message_id.to_owned();
            crate::mail_work::run(move || {
                let threading = read_threading.then(|| threading_headers_from_header_section(&raw));
                cache
                    .put(&message_id, &raw, fetched_at)
                    .map_err(db_to_provider)?;
                Ok(CachedBody::Stored(threading))
            })
            .await
        }
        Ok(BodyRead::Missing) => {
            // The server listed this UID in UID SEARCH ALL but returned no
            // body. That is anomalous — most often a connection dropped
            // mid-fetch (async-imap ends the fetch stream on EOF without an
            // error). Treat it as TRANSIENT so the round rolls back and
            // retries, rather than silently recording a permanently body-less
            // message. A genuine oversize was already handled above, before
            // the fetch, so it never reaches here.
            Err(ProviderError::TransientTransport(format!(
                "no body returned for {message_id}; treating as a dropped fetch"
            )))
        }
        // Preserve genuine server/auth/transport failures. Only the explicit
        // local TooLarge result is safe to skip.
        Err(error) => Err(error),
    }
}

/// One uncached message scheduled for batched body fetching during sync.
pub(super) struct PendingBodyFetch<'a> {
    pub uid: u32,
    pub message_id: &'a str,
    pub advertised_size: usize,
    pub read_threading: bool,
}

/// Fetch and cache uncached bodies in size- and count-bounded batches.
///
/// Small and medium messages (`1..=BODY_BATCH_MAX_BYTES`) are grouped into
/// pipelined `UID FETCH <set> BODY.PEEK[]` round trips and committed to the
/// body cache in one transaction per batch. Large (`> BODY_BATCH_MAX_BYTES`)
/// and unknown-size (`0`) messages fetch solo. Advertised-oversize messages
/// (`> MAX_RAW_MESSAGE_BYTES`) are skipped before any wire fetch. Returns the
/// stored message IDs and any in-memory threading headers requested via
/// `read_threading`.
#[cfg(test)]
pub(super) async fn cache_bodies(
    body_fetcher: &mut dyn BodyFetcher,
    cache: &BodyCache,
    pending: &[PendingBodyFetch<'_>],
    fetched_at: i64,
) -> Result<
    (
        Vec<String>,
        HashMap<String, super::rfc822::ThreadingHeaders>,
    ),
    ProviderError,
> {
    let (stored, threading, _overflow) =
        cache_bodies_with_overflow(body_fetcher, cache, pending, fetched_at).await?;
    Ok((stored, threading))
}

/// Same as `cache_bodies`, also returning any pending indices whose actual
/// body exceeded [`policy::MAX_RAW_MESSAGE_BYTES`] so the caller can fall back
/// to `BODYSTRUCTURE` text-first fetching instead of dropping the message.
pub(super) async fn cache_bodies_with_overflow(
    body_fetcher: &mut dyn BodyFetcher,
    cache: &BodyCache,
    pending: &[PendingBodyFetch<'_>],
    fetched_at: i64,
) -> Result<
    (
        Vec<String>,
        HashMap<String, super::rfc822::ThreadingHeaders>,
        Vec<(u32, String, usize, bool)>,
    ),
    ProviderError,
> {
    if pending.is_empty() {
        return Ok((Vec::new(), HashMap::new(), Vec::new()));
    }

    let mut eligible: Vec<&PendingBodyFetch<'_>> = Vec::with_capacity(pending.len());
    let mut overflow: Vec<(u32, String, usize, bool)> = Vec::new();
    for item in pending {
        if policy::check_raw_message_bytes(item.advertised_size).is_err() {
            log::warn!(
                "imap sync: body for {} advertised {} bytes over cache limit; marking for BODYSTRUCTURE fallback",
                item.message_id,
                item.advertised_size
            );
            overflow.push((
                item.uid,
                item.message_id.to_owned(),
                item.advertised_size,
                item.read_threading,
            ));
            continue;
        }
        eligible.push(item);
    }
    if eligible.is_empty() {
        return Ok((Vec::new(), HashMap::new(), overflow));
    }

    let sizes: Vec<usize> = eligible.iter().map(|item| item.advertised_size).collect();
    let batches = policy::plan_body_batches(
        &sizes,
        policy::BODY_BATCH_MAX_BYTES,
        policy::BODY_BATCH_MAX_MESSAGES,
    );

    let mut stored_ids = Vec::with_capacity(eligible.len());
    let mut threading_headers = HashMap::new();

    for batch in batches {
        let uids: Vec<u32> = batch.iter().map(|&idx| eligible[idx].uid).collect();
        let mut reads = body_fetcher.read_batch_for_sync(&uids).await?;

        let mut to_store: Vec<(String, Vec<u8>, bool)> = Vec::with_capacity(batch.len());
        let mut missing_message_id: Option<String> = None;

        for &idx in &batch {
            let item = eligible[idx];
            match reads.remove(&item.uid).unwrap_or(BodyRead::Missing) {
                BodyRead::TooLarge(size) => {
                    log::warn!(
                        "imap sync: body for {} ({size} bytes) over cache limit; marking for BODYSTRUCTURE fallback",
                        item.message_id
                    );
                    overflow.push((
                        item.uid,
                        item.message_id.to_owned(),
                        size,
                        item.read_threading,
                    ));
                }
                BodyRead::Bytes(raw) => {
                    if policy::check_raw_message_bytes(raw.len()).is_err() {
                        log::warn!(
                            "imap sync: body for {} ({} bytes) over cache limit; marking for BODYSTRUCTURE fallback",
                            item.message_id,
                            raw.len()
                        );
                        overflow.push((
                            item.uid,
                            item.message_id.to_owned(),
                            raw.len(),
                            item.read_threading,
                        ));
                        continue;
                    }
                    to_store.push((item.message_id.to_owned(), raw, item.read_threading));
                }
                BodyRead::Missing => {
                    missing_message_id.get_or_insert_with(|| item.message_id.to_owned());
                }
            }
        }

        if !to_store.is_empty() {
            let cache = cache.clone();
            let (batch_ids, batch_threading) = crate::mail_work::run(move || {
                let mut batch_threading = HashMap::new();
                let mut batch_ids = Vec::with_capacity(to_store.len());
                for (message_id, raw, read_threading) in &to_store {
                    if *read_threading {
                        batch_threading.insert(
                            message_id.clone(),
                            threading_headers_from_header_section(raw),
                        );
                    }
                    batch_ids.push(message_id.clone());
                }
                let entries: Vec<(&str, &[u8], i64)> = to_store
                    .iter()
                    .map(|(message_id, raw, _)| (message_id.as_str(), raw.as_slice(), fetched_at))
                    .collect();
                cache.put_batch(&entries).map_err(db_to_provider)?;
                Ok((batch_ids, batch_threading))
            })
            .await?;
            stored_ids.extend(batch_ids);
            threading_headers.extend(batch_threading);
        }

        if let Some(message_id) = missing_message_id {
            return Err(ProviderError::TransientTransport(format!(
                "no body returned for {message_id}; treating as a dropped fetch"
            )));
        }
    }

    Ok((stored_ids, threading_headers, overflow))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::Database;
    use crate::provider::imap::ImapLocation;
    use async_trait::async_trait;
    use std::sync::Arc;

    #[test]
    fn the_fetch_item_lists_are_peek_only() {
        let eager = eager_part_fetch_items(&[EagerPartRequest {
            section: "1.2".into(),
            wire_limit: policy::MAX_LAZY_TEXT_PART_WIRE_BYTES,
            encoding: PartEncoding::QuotedPrintable,
            octets: 42,
        }]);
        let attachment = attachment_part_fetch_items("2");
        for items in [
            IDENTITY_ITEMS,
            INDEX_IDENTITY_ITEMS,
            BODY_ITEMS.as_str(),
            BODYSTRUCTURE_HEADER_ITEMS.as_str(),
            eager.as_str(),
            attachment.as_str(),
        ] {
            assert!(items.contains("BODY.PEEK["), "{items} must use BODY.PEEK");
            // No non-peek BODY[ fetch anywhere — that would set \Seen.
            assert!(
                !items.replace("BODY.PEEK[", "").contains("BODY["),
                "{items} must never contain a non-peek BODY["
            );
        }
    }

    #[test]
    fn the_index_identity_pass_carries_the_threading_headers() {
        // The index-tier pass adds IN-REPLY-TO and REFERENCES to the identity
        // quad so a body-less mailbox still threads from headers.
        for field in [
            "MESSAGE-ID",
            "IN-REPLY-TO",
            "REFERENCES",
            "DATE",
            "FROM",
            "SUBJECT",
        ] {
            assert!(
                INDEX_IDENTITY_ITEMS.contains(field),
                "{field} must be in the index identity pass"
            );
        }
    }

    #[test]
    fn parse_threading_headers_unfolds_and_extracts_the_triple() {
        let block = b"Message-ID: <m@x>\r\nIn-Reply-To: <p@x>\r\nReferences: <a@x>\r\n <b@x>\r\nSubject: hi\r\n\r\n";
        let headers = parse_threading_headers(block);
        assert_eq!(headers.message_id.as_deref(), Some("<m@x>"));
        assert_eq!(headers.in_reply_to.as_deref(), Some("<p@x>"));
        assert_eq!(headers.references.as_deref(), Some("<a@x> <b@x>"));
    }

    #[test]
    fn the_flags_only_item_fetches_no_body_at_all() {
        // SLICE5A_FIXES item 3: the per-poll flag sweep must not re-fetch
        // bodies or headers — FLAGS_ITEMS carries no BODY whatsoever.
        assert_eq!(FLAGS_ITEMS, "(UID FLAGS)");
        assert!(
            !FLAGS_ITEMS.contains("BODY"),
            "the flag sweep item has no BODY"
        );
        assert!(
            !FLAGS_ITEMS.contains("RFC822"),
            "and no RFC822.SIZE / headers"
        );
    }

    #[test]
    fn identity_headers_parse_and_unfold() {
        let block = b"Message-ID: <abc@x>\r\nSubject: Hello\r\n world\r\nFrom: a@b.com\r\nDate: Mon, 06 Oct 2025 09:00:00 +0000\r\n\r\n";
        let inputs = parse_identity_headers(block, 4242);
        assert_eq!(inputs.message_id.as_deref(), Some("<abc@x>"));
        assert_eq!(inputs.subject.as_deref(), Some("Hello world"));
        assert_eq!(inputs.from.as_deref(), Some("a@b.com"));
        assert_eq!(inputs.rfc822_size, 4242);
    }

    fn store() -> ImapStateStore {
        ImapStateStore::new(Arc::new(Database::open_memory()), "me@example.com")
    }

    // A fake body fetcher that counts calls and serves one fixed body, so
    // "body fetched exactly once" is directly observable. It implements the
    // narrow BodyFetcher seam rather than ImapSession, because async-imap's
    // Fetch cannot be constructed outside its crate.
    struct CountingBodyFetcher {
        body: Vec<u8>,
        fetches: usize,
    }

    #[async_trait]
    impl BodyFetcher for CountingBodyFetcher {
        async fn fetch_raw_body(&mut self, _uid: u32) -> Result<Option<Vec<u8>>, ProviderError> {
            self.fetches += 1;
            Ok(Some(self.body.clone()))
        }
    }

    /// Resolve and cache the body, then record the location the way the
    /// sync round's commit does, returning the resolved id.
    async fn resolve_and_record(
        fetcher: &mut dyn BodyFetcher,
        store: &ImapStateStore,
        cache: &BodyCache,
        mailbox: &str,
        uidvalidity: i64,
        row: &IdentityRow,
    ) -> ResolvedBody {
        let resolved = resolve_and_cache_body(fetcher, store, cache, mailbox, uidvalidity, row, 1)
            .await
            .unwrap();
        store
            .upsert_location(&ImapLocation {
                mailbox: mailbox.to_string(),
                uidvalidity,
                uid: row.uid as i64,
                message_id: resolved.message_id.clone(),
                flags_json: serde_json::to_string(&row.flags).unwrap(),
                modseq: None,
            })
            .unwrap();
        resolved
    }

    fn row(uid: u32, message_id: &str) -> IdentityRow {
        IdentityRow {
            labels: None,
            uid,
            flags: vec!["\\Seen".into()],
            inputs: IdentityInputs {
                message_id: Some(message_id.into()),
                ..Default::default()
            },
        }
    }

    async fn scripted_session(
        exchanges: Vec<(String, String)>,
    ) -> (
        super::super::session::AsyncImapSession<tokio::io::DuplexStream>,
        tokio::task::JoinHandle<()>,
    ) {
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
        let (client, server) = tokio::io::duplex(4096);
        let task = tokio::spawn(async move {
            let mut server = BufReader::new(server);
            server.get_mut().write_all(b"* OK ready\r\n").await.unwrap();
            let exchanges = std::iter::once((
                "LOGIN \"user\" \"password\"".to_owned(),
                "{tag} OK logged in\r\n".to_owned(),
            ))
            .chain(exchanges);
            for (expected, response) in exchanges {
                let mut command = String::new();
                server.read_line(&mut command).await.unwrap();
                let (tag, command) = command.trim_end().split_once(' ').unwrap();
                assert_eq!(command, expected);
                server
                    .get_mut()
                    .write_all(response.replace("{tag}", tag).as_bytes())
                    .await
                    .unwrap();
            }
        });
        let session = async_imap::Client::new(client)
            .login("user", "password")
            .await
            .unwrap();
        (super::super::session::AsyncImapSession::new(session), task)
    }

    #[tokio::test]
    async fn wire_fetch_uses_bounded_peek_and_persists_wire_flags() {
        let headers = "Message-ID: <wire@example.com>\r\nSubject: Wire\r\n\r\n";
        let body = "Subject: Wire\r\n\r\nbody";
        let (mut session, server) = scripted_session(vec![
            (format!("UID FETCH 7 {IDENTITY_ITEMS}"), format!(
                "* 1 FETCH (UID 7 FLAGS (\\Seen \\Answered \\Flagged \\Deleted \\Draft \\Recent Project $Forwarded) RFC822.SIZE {} BODY[HEADER.FIELDS (MESSAGE-ID DATE FROM SUBJECT)] {{{}}}\r\n{headers})\r\n{{tag}} OK done\r\n", body.len(), headers.len()
            )),
            (format!("UID FETCH 7 {}", BODY_ITEMS.as_str()), format!(
                "* 1 FETCH (UID 7 BODY[]<0> {{{}}}\r\n{body})\r\n{{tag}} OK done\r\n", body.len()
            )),
        ]).await;
        let rows = fetch_identity(&mut session, "7").await.unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(
            rows[0].inputs.message_id.as_deref(),
            Some("<wire@example.com>")
        );
        assert_eq!(
            rows[0].flags,
            [
                "\\Seen",
                "\\Answered",
                "\\Flagged",
                "\\Deleted",
                "\\Draft",
                "\\Recent",
                "Project",
                "$Forwarded"
            ]
        );
        assert_eq!(
            BODY_ITEMS.as_str(),
            format!("(UID BODY.PEEK[]<0.{}>)", policy::MAX_RAW_MESSAGE_BYTES + 1)
        );
        let store = store();
        let cache = BodyCache::new(store.clone());
        let mut fetcher = SessionBodyFetcher {
            session: &mut session,
        };
        let id = resolve_and_record(&mut fetcher, &store, &cache, "INBOX", 1, &rows[0])
            .await
            .message_id;
        assert_eq!(cache.get(&id).unwrap().unwrap().raw, body.as_bytes());
        let locations = store.locations_for_message(&id).unwrap();
        let stored_flags: Vec<String> = serde_json::from_str(&locations[0].flags_json).unwrap();
        assert_eq!(stored_flags, rows[0].flags);
        server.await.unwrap();
    }

    #[tokio::test]
    async fn advertised_size_is_checked_before_any_body_request() {
        for size in [
            policy::MAX_RAW_MESSAGE_BYTES - 1,
            policy::MAX_RAW_MESSAGE_BYTES,
            policy::MAX_RAW_MESSAGE_BYTES + 1,
        ] {
            let store = store();
            let cache = BodyCache::new(store.clone());
            let mut fetcher = CountingBodyFetcher {
                body: b"Subject: Small\r\n\r\nbody".to_vec(),
                fetches: 0,
            };
            let mut row = row(7, "<size@example.com>");
            row.inputs.rfc822_size = size as u32;
            let id = derive_message_id(store.account_id(), &row.inputs);
            let resolved =
                resolve_and_cache_body(&mut fetcher, &store, &cache, "INBOX", 1, &row, 1)
                    .await
                    .unwrap();
            if size > policy::MAX_RAW_MESSAGE_BYTES {
                assert!(resolved.body_skipped);
                assert_eq!(fetcher.fetches, 0);
                assert!(!cache.contains(&id).unwrap());
            } else {
                assert!(!resolved.body_skipped);
                assert_eq!(fetcher.fetches, 1);
                assert!(cache.contains(&id).unwrap());
            }
        }
    }

    #[tokio::test]
    async fn wire_body_size_boundary_accepts_complete_messages_and_rejects_the_sentinel() {
        for (size, uid_attribute) in [
            (policy::MAX_RAW_MESSAGE_BYTES - 1, "UID 7 "),
            (policy::MAX_RAW_MESSAGE_BYTES, "UID 7 "),
            (policy::MAX_RAW_FETCH_BYTES, "UID 7 "),
            (policy::MAX_RAW_FETCH_BYTES, ""),
        ] {
            let body = "a".repeat(size);
            let response = format!(
                "* 1 FETCH ({uid_attribute}BODY[]<0> {{{size}}}\r\n{body})\r\n{{tag}} OK done\r\n"
            );
            drop(body);
            let (mut session, server) = scripted_session(vec![(
                format!("UID FETCH 7 {}", BODY_ITEMS.as_str()),
                response,
            )])
            .await;
            let mut fetcher = SessionBodyFetcher {
                session: &mut session,
            };
            let result = fetcher.fetch_raw_body(7).await;
            if size > policy::MAX_RAW_MESSAGE_BYTES {
                assert!(matches!(
                    result,
                    Err(ProviderError::PermanentClientRejection(_))
                ));
            } else {
                assert_eq!(result.unwrap().unwrap().len(), size);
            }
            server.await.unwrap();
        }
    }

    #[tokio::test]
    async fn understated_or_missing_size_cannot_cache_an_oversize_body() {
        let store = store();
        let cache = BodyCache::new(store.clone());
        let mut fetcher = CountingBodyFetcher {
            body: vec![b'a'; policy::MAX_RAW_FETCH_BYTES],
            fetches: 0,
        };
        for advertised in [0, 10] {
            let mut row = row(7, "<size@example.com>");
            row.inputs.rfc822_size = advertised;
            let resolved =
                resolve_and_cache_body(&mut fetcher, &store, &cache, "INBOX", 1, &row, 1)
                    .await
                    .unwrap();
            assert!(resolved.body_skipped);
            assert_eq!(cache.total_size().unwrap(), 0);
        }
        assert_eq!(fetcher.fetches, 2);
    }

    #[tokio::test]
    async fn resolve_and_cache_body_skips_an_oversize_message_without_erroring() {
        // SLICE5A_FIXES item 2 core: resolve_and_cache_body never returns a
        // policy rejection — an oversize message is reported body_skipped so a
        // single bad message cannot abort/wedge a round. It also writes NO
        // location (deferred to the atomic round commit).
        let store = store();
        let cache = BodyCache::new(store.clone());

        // Advertised oversize: no body fetched, skipped, no location written.
        let mut fetcher = CountingBodyFetcher {
            body: b"small".to_vec(),
            fetches: 0,
        };
        let mut big = row(7, "<huge@x>");
        big.inputs.rfc822_size = (policy::MAX_RAW_MESSAGE_BYTES + 1) as u32;
        let resolved = resolve_and_cache_body(&mut fetcher, &store, &cache, "INBOX", 1, &big, 1)
            .await
            .unwrap();
        assert!(resolved.body_skipped, "advertised-oversize is skipped");
        assert_eq!(
            fetcher.fetches, 0,
            "no body request for an advertised-oversize message"
        );
        assert!(
            !cache.contains(&resolved.message_id).unwrap(),
            "body not cached"
        );
        assert!(
            store.location_message_id("INBOX", 1, 7).unwrap().is_none(),
            "no location written — that is deferred to the atomic round commit"
        );

        // Understated size: the body IS fetched, found oversize, and skipped —
        // still no error, still no cached body.
        let mut understated = CountingBodyFetcher {
            body: vec![b'a'; policy::MAX_RAW_FETCH_BYTES],
            fetches: 0,
        };
        let mut sneaky = row(8, "<sneaky@x>");
        sneaky.inputs.rfc822_size = 10; // lies
        let resolved =
            resolve_and_cache_body(&mut understated, &store, &cache, "INBOX", 1, &sneaky, 1)
                .await
                .unwrap();
        assert!(resolved.body_skipped, "understated oversize is skipped");
        assert_eq!(understated.fetches, 1, "the body was fetched then rejected");
        assert!(!cache.contains(&resolved.message_id).unwrap());
    }

    #[tokio::test]
    async fn an_empty_body_for_a_known_uid_is_treated_as_a_dropped_fetch() {
        // async-imap ends a fetch stream on a graceful mid-round connection
        // close WITHOUT an error, so an empty body for a UID the server listed
        // must be treated as TRANSIENT (the round rolls back and retries),
        // never a silent permanent body-skip. A genuine oversize is handled
        // BEFORE the fetch, so it never reaches this arm.
        struct EmptyFetcher;
        #[async_trait]
        impl BodyFetcher for EmptyFetcher {
            async fn fetch_raw_body(
                &mut self,
                _uid: u32,
            ) -> Result<Option<Vec<u8>>, ProviderError> {
                Ok(None)
            }
        }
        let store = store();
        let cache = BodyCache::new(store.clone());
        let mut fetcher = EmptyFetcher;
        let row = row(5, "<x@x>");
        let result =
            resolve_and_cache_body(&mut fetcher, &store, &cache, "INBOX", 1, &row, 1).await;
        assert!(
            matches!(result, Err(ProviderError::TransientTransport(_))),
            "an empty body for a known UID is a dropped fetch, not a skip: {result:?}"
        );
    }

    #[tokio::test]
    async fn resolve_and_cache_body_propagates_a_transport_error() {
        // A transport/auth failure from the body fetch DOES abort (so the
        // round rolls back): only policy rejections are swallowed as skips.
        struct FailingFetcher;
        #[async_trait]
        impl BodyFetcher for FailingFetcher {
            async fn fetch_raw_body(
                &mut self,
                _uid: u32,
            ) -> Result<Option<Vec<u8>>, ProviderError> {
                Err(ProviderError::TransientTransport("dropped".into()))
            }
        }
        let store = store();
        let cache = BodyCache::new(store.clone());
        let mut fetcher = FailingFetcher;
        let row = row(9, "<x@x>");
        let result =
            resolve_and_cache_body(&mut fetcher, &store, &cache, "INBOX", 1, &row, 1).await;
        assert!(matches!(result, Err(ProviderError::TransientTransport(_))));
    }

    #[tokio::test]
    async fn resolve_and_cache_body_preserves_a_permanent_server_rejection() {
        struct RejectedFetcher;
        #[async_trait]
        impl BodyFetcher for RejectedFetcher {
            async fn fetch_raw_body(&mut self, _: u32) -> Result<Option<Vec<u8>>, ProviderError> {
                Err(ProviderError::PermanentClientRejection(
                    "server refused fetch".into(),
                ))
            }
        }
        let store = store();
        let cache = BodyCache::new(store.clone());
        let result = resolve_and_cache_body(
            &mut RejectedFetcher,
            &store,
            &cache,
            "INBOX",
            1,
            &row(9, "<x@x>"),
            1,
        )
        .await;
        assert!(matches!(
            result,
            Err(ProviderError::PermanentClientRejection(_))
        ));
        assert_eq!(cache.total_size().unwrap(), 0);
    }

    #[tokio::test]
    async fn one_message_in_two_mailboxes_is_one_id_two_locations_one_body() {
        // The harness-seeded case, at the unit level with the counting fake:
        // the same Message-ID in INBOX and Sent collapses to one id with two
        // location rows and exactly one body fetch.
        let store = store();
        let cache = BodyCache::new(store.clone());
        let mut fetcher = CountingBodyFetcher {
            body: b"Subject: Bcc to self\r\nMessage-ID: <shared@x>\r\n\r\nbody".to_vec(),
            fetches: 0,
        };
        let shared = row(10, "<shared@x>");
        let mut in_sent = shared.clone();
        in_sent.uid = 20; // a different UID in the Sent mailbox

        let id_inbox = resolve_and_record(&mut fetcher, &store, &cache, "INBOX", 1, &shared)
            .await
            .message_id;
        let id_sent = resolve_and_record(&mut fetcher, &store, &cache, "Sent", 1, &in_sent)
            .await
            .message_id;

        assert_eq!(id_inbox, id_sent, "one message id for both copies");
        assert_eq!(fetcher.fetches, 1, "body fetched exactly once");
        let locations = store.locations_for_message(&id_inbox).unwrap();
        let mailboxes: Vec<_> = locations.iter().map(|l| l.mailbox.as_str()).collect();
        assert_eq!(mailboxes, vec!["INBOX", "Sent"]);
        assert!(cache.contains(&id_inbox).unwrap());
        assert_eq!(cache.total_size().unwrap(), fetcher.body.len() as i64);
    }

    #[tokio::test]
    async fn a_second_call_for_the_same_message_does_not_refetch_the_body() {
        let store = store();
        let cache = BodyCache::new(store.clone());
        let mut fetcher = CountingBodyFetcher {
            body: b"Subject: x\r\nMessage-ID: <a@x>\r\n\r\nbody".to_vec(),
            fetches: 0,
        };
        let r = row(5, "<a@x>");
        resolve_and_record(&mut fetcher, &store, &cache, "INBOX", 1, &r).await;
        resolve_and_record(&mut fetcher, &store, &cache, "INBOX", 1, &r).await;
        assert_eq!(fetcher.fetches, 1);
    }

    #[tokio::test]
    async fn a_sticky_id_is_reused_even_if_the_inputs_would_now_derive_differently() {
        // Pre-seed a location with a known id, then resolve with
        // inputs that WOULD derive a different id (as if the server began
        // advertising OBJECTID). The recorded id must win.
        let store = store();
        let cache = BodyCache::new(store.clone());
        store
            .upsert_location(&ImapLocation {
                mailbox: "INBOX".into(),
                uidvalidity: 1,
                uid: 7,
                message_id: "imap:me@example.com:STICKY".into(),
                flags_json: "[]".into(),
                modseq: None,
            })
            .unwrap();
        let mut fetcher = CountingBodyFetcher {
            body: b"Subject: x\r\n\r\nbody".to_vec(),
            fetches: 0,
        };
        let mut r = row(7, "<would-derive-differently@x>");
        r.inputs.email_id = Some("NEWOBJECTID".into());
        let id = resolve_and_cache_body(&mut fetcher, &store, &cache, "INBOX", 1, &r, 1)
            .await
            .unwrap()
            .message_id;
        assert_eq!(
            id, "imap:me@example.com:STICKY",
            "the recorded id is reused"
        );
    }

    #[test]
    fn a_uidvalidity_reset_drops_locations_but_keeps_the_cached_body() {
        // Bodies are keyed by stable id, so drop_mailbox_locations must not
        // disturb the cache.
        let store = store();
        let cache = BodyCache::new(store.clone());
        store
            .upsert_location(&ImapLocation {
                mailbox: "INBOX".into(),
                uidvalidity: 1,
                uid: 1,
                message_id: "imap:me@example.com:keep".into(),
                flags_json: "[]".into(),
                modseq: None,
            })
            .unwrap();
        cache
            .put("imap:me@example.com:keep", b"raw bytes", 42)
            .unwrap();

        store.drop_mailbox_locations("INBOX").unwrap();

        assert!(
            store
                .locations_for_message("imap:me@example.com:keep")
                .unwrap()
                .is_empty(),
            "the location was dropped on the UIDVALIDITY reset"
        );
        let body = cache.get("imap:me@example.com:keep").unwrap().unwrap();
        assert_eq!(body.raw, b"raw bytes");
        assert_eq!(body.size, 9);
        assert_eq!(body.fetched_at, 42);
    }

    #[test]
    fn the_cache_is_account_scoped() {
        let database = Arc::new(Database::open_memory());
        let mine = BodyCache::new(ImapStateStore::new(database.clone(), "me@example.com"));
        let theirs = BodyCache::new(ImapStateStore::new(database, "other@example.com"));
        theirs
            .put("imap:other@example.com:x", b"secret", 1)
            .unwrap();
        assert!(mine.get("imap:other@example.com:x").unwrap().is_none());
        assert_eq!(mine.total_size().unwrap(), 0);
        assert_eq!(theirs.total_size().unwrap(), 6);
    }

    #[tokio::test]
    async fn session_read_batch_for_sync_handles_out_of_order_unsolicited_oversize_and_missing() {
        let body1 = "Subject: One\r\n\r\none";
        let body2 = "Subject: Two\r\n\r\ntwo";
        let body_unsolicited = "Subject: Extra\r\n\r\nextra";
        let huge = "x".repeat(policy::MAX_RAW_FETCH_BYTES);
        let response = format!(
            concat!(
                "* 99 FETCH (UID 99 BODY[]<0> {{{u_len}}}\r\n{u_body})\r\n",
                "* 5 FETCH (UID 5 FLAGS (\\Seen))\r\n",
                "* 5 FETCH (UID 5 BODY[]<0> {{{b5_len}}}\r\n{b5})\r\n",
                "* 1 FETCH (UID 1 BODY[]<0> {{{b1_len}}}\r\n{b1})\r\n",
                "* 2 FETCH (UID 2 BODY[]<0> {{{huge_len}}}\r\n{huge})\r\n",
                "{{tag}} OK done\r\n",
            ),
            u_len = body_unsolicited.len(),
            u_body = body_unsolicited,
            b5_len = body2.len(),
            b5 = body2,
            b1_len = body1.len(),
            b1 = body1,
            huge_len = huge.len(),
            huge = huge,
        );
        drop(huge);

        let (mut session, server) = scripted_session(vec![(
            format!("UID FETCH 1:2,5,8 {}", BODY_ITEMS.as_str()),
            response,
        )])
        .await;
        let mut fetcher = SessionBodyFetcher {
            session: &mut session,
        };
        let mut results = fetcher.read_batch_for_sync(&[1, 2, 5, 8]).await.unwrap();
        server.await.unwrap();

        assert!(
            matches!(results.remove(&1), Some(BodyRead::Bytes(raw)) if raw == body1.as_bytes())
        );
        assert!(matches!(
            results.remove(&2),
            Some(BodyRead::TooLarge(size)) if size == policy::MAX_RAW_FETCH_BYTES
        ));
        assert!(
            matches!(results.remove(&5), Some(BodyRead::Bytes(raw)) if raw == body2.as_bytes())
        );
        assert!(matches!(results.remove(&8), Some(BodyRead::Missing)));
        assert!(results.is_empty());
    }

    #[tokio::test]
    async fn session_read_batch_for_sync_falls_back_when_uid_is_omitted() {
        let body1 = "Subject: One\r\n\r\none";
        let body2 = "Subject: Two\r\n\r\ntwo";
        let (mut session, server) = scripted_session(vec![
            (
                format!("UID FETCH 1:2 {}", BODY_ITEMS.as_str()),
                format!(
                    "* 1 FETCH (BODY[]<0> {{{}}}\r\n{body1})\r\n{{tag}} OK done\r\n",
                    body1.len()
                ),
            ),
            (
                format!("UID FETCH 1 {}", BODY_ITEMS.as_str()),
                format!(
                    "* 1 FETCH (BODY[]<0> {{{}}}\r\n{body1})\r\n{{tag}} OK done\r\n",
                    body1.len()
                ),
            ),
            (
                format!("UID FETCH 2 {}", BODY_ITEMS.as_str()),
                format!(
                    "* 2 FETCH (BODY[]<0> {{{}}}\r\n{body2})\r\n{{tag}} OK done\r\n",
                    body2.len()
                ),
            ),
        ])
        .await;
        let mut fetcher = SessionBodyFetcher {
            session: &mut session,
        };
        let mut results = fetcher.read_batch_for_sync(&[1, 2]).await.unwrap();
        server.await.unwrap();

        assert!(
            matches!(results.remove(&1), Some(BodyRead::Bytes(raw)) if raw == body1.as_bytes())
        );
        assert!(
            matches!(results.remove(&2), Some(BodyRead::Bytes(raw)) if raw == body2.as_bytes())
        );
    }

    #[tokio::test]
    async fn cache_bodies_skips_oversize_extracts_threading_and_errors_on_missing() {
        struct MapFetcher {
            responses: HashMap<u32, BodyRead>,
            batch_calls: Vec<Vec<u32>>,
        }

        #[async_trait]
        impl BodyFetcher for MapFetcher {
            async fn fetch_raw_body(
                &mut self,
                _uid: u32,
            ) -> Result<Option<Vec<u8>>, ProviderError> {
                unreachable!("cache_bodies uses read_batch_for_sync")
            }

            async fn read_batch_for_sync(
                &mut self,
                uids: &[u32],
            ) -> Result<HashMap<u32, BodyRead>, ProviderError> {
                self.batch_calls.push(uids.to_vec());
                let mut out = HashMap::new();
                for &uid in uids {
                    if let Some(read) = self.responses.remove(&uid) {
                        out.insert(uid, read);
                    }
                }
                Ok(out)
            }
        }

        let store = store();
        let cache = BodyCache::new(store.clone());

        // Advertised oversize (UID 4) is skipped without reaching the fetcher.
        // UID 2 has understated oversize (BodyRead::TooLarge) and is skipped without failing.
        // UID 1 and UID 3 are valid; UID 1 requests threading header parsing.
        let mut responses = HashMap::new();
        responses.insert(
            1,
            BodyRead::Bytes(
                b"Message-ID: <1@x>\r\nIn-Reply-To: <0@x>\r\nReferences: <0@x>\r\n\r\nbody1"
                    .to_vec(),
            ),
        );
        responses.insert(2, BodyRead::TooLarge(policy::MAX_RAW_FETCH_BYTES));
        responses.insert(
            3,
            BodyRead::Bytes(b"Message-ID: <3@x>\r\n\r\nbody3".to_vec()),
        );

        let mut fetcher = MapFetcher {
            responses,
            batch_calls: Vec::new(),
        };
        let pending = vec![
            PendingBodyFetch {
                uid: 1,
                message_id: "id-1",
                advertised_size: 100,
                read_threading: true,
            },
            PendingBodyFetch {
                uid: 2,
                message_id: "id-2",
                advertised_size: 100,
                read_threading: false,
            },
            PendingBodyFetch {
                uid: 3,
                message_id: "id-3",
                advertised_size: 100,
                read_threading: false,
            },
            PendingBodyFetch {
                uid: 4,
                message_id: "id-4",
                advertised_size: policy::MAX_RAW_MESSAGE_BYTES + 1,
                read_threading: false,
            },
        ];

        let (stored, threading) = cache_bodies(&mut fetcher, &cache, &pending, 77)
            .await
            .unwrap();
        assert_eq!(fetcher.batch_calls, vec![vec![1, 2, 3]]);
        assert_eq!(stored, vec!["id-1".to_string(), "id-3".to_string()]);
        assert_eq!(threading.len(), 1);
        assert_eq!(threading["id-1"].in_reply_to.as_deref(), Some("<0@x>"));
        assert!(cache.contains("id-1").unwrap());
        assert!(!cache.contains("id-2").unwrap());
        assert!(cache.contains("id-3").unwrap());
        assert!(!cache.contains("id-4").unwrap());

        // Partial missing in a batch still caches valid bodies received in that batch,
        // then returns TransientTransport so the sync round rolls back and retries.
        let mut partial_responses = HashMap::new();
        partial_responses.insert(
            5,
            BodyRead::Bytes(b"Message-ID: <5@x>\r\n\r\nbody5".to_vec()),
        );
        partial_responses.insert(6, BodyRead::Missing);
        let mut partial_fetcher = MapFetcher {
            responses: partial_responses,
            batch_calls: Vec::new(),
        };
        let partial_pending = vec![
            PendingBodyFetch {
                uid: 5,
                message_id: "id-5",
                advertised_size: 50,
                read_threading: false,
            },
            PendingBodyFetch {
                uid: 6,
                message_id: "id-6",
                advertised_size: 50,
                read_threading: false,
            },
        ];
        let err = cache_bodies(&mut partial_fetcher, &cache, &partial_pending, 88)
            .await
            .unwrap_err();
        assert!(matches!(err, ProviderError::TransientTransport(_)));
        assert!(cache.contains("id-5").unwrap());
        assert!(!cache.contains("id-6").unwrap());
    }

    // Optional live coverage against the Dovecot test container. GATED on
    // `DOVECOT_TEST_FP` so the default `cargo test` never needs docker, exactly
    // like the Slice 1/3 live tests:
    //   scripts/dovecot-test-server.sh up
    //   DOVECOT_TEST_FP="$(scripts/dovecot-test-server.sh fingerprint)" \
    //     cargo test --lib provider::imap::fetch::tests::live_ -- --nocapture
    //   scripts/dovecot-test-server.sh down
    //
    // Proves end to end: (1) BODY.PEEK[] fetches a body and `\Seen` is still
    // absent afterwards (guiding rule 3); (2) the harness-seeded message whose
    // Message-ID is in BOTH INBOX and Sent collapses to ONE id with TWO
    // locations and ONE cached body.
    mod live {
        use super::*;
        use crate::provider::imap::connection::{self, ConnectionConfig, TlsMode};
        use crate::provider::imap::session::ImapSession;
        use crate::provider::imap::tls::parse_sha256_fingerprint;

        const HOST: &str = "127.0.0.1";
        const PORT: u16 = 11143;
        const USER: &str = "test@threestrands.test";
        const PASSWORD: &str = "testpassword";

        async fn connect() -> Option<connection::ConnectedSession> {
            let fp_str = std::env::var("DOVECOT_TEST_FP").ok()?;
            let fp = parse_sha256_fingerprint(&fp_str)
                .expect("DOVECOT_TEST_FP must be a 64-hex-digit SHA-256 fingerprint");
            let config = ConnectionConfig {
                host: HOST.to_string(),
                port: PORT,
                tls_mode: TlsMode::StartTls,
                pinned_fingerprint: Some(fp),
            };
            Some(
                connection::connect(&config, USER, PASSWORD)
                    .await
                    .expect("live IMAP login against the Dovecot harness should succeed"),
            )
        }

        /// Flags use their IMAP wire spelling, including the system prefix.
        fn mentions_seen(flags: &[String]) -> bool {
            flags.iter().any(|f| f.eq_ignore_ascii_case("\\Seen"))
        }

        #[tokio::test]
        async fn live_body_peek_never_sets_seen() {
            let Some(mut session) = connect().await else {
                eprintln!("skipping: DOVECOT_TEST_FP not set (Dovecot container absent)");
                return;
            };
            // EXAMINE keeps the mailbox read-only; SELECT would be fine too,
            // the point is the FETCH, not the SELECT.
            session.select("INBOX").await.expect("SELECT INBOX");
            let uids = session.uid_search("ALL").await.expect("UID SEARCH ALL");
            assert!(!uids.is_empty(), "the harness seeds INBOX messages");
            let uid = uids[0];

            // Flags before the body fetch — Seen must be absent on fresh mail.
            let before = fetch_identity(&mut session, &uid.to_string())
                .await
                .expect("identity pass");
            assert!(
                before.iter().all(|r| !mentions_seen(&r.flags)),
                "seeded mail must start unseen: {before:?}"
            );

            // A full BODY.PEEK[] fetch.
            let mut fetcher = SessionBodyFetcher {
                session: &mut session,
            };
            let body = fetcher.fetch_raw_body(uid).await.expect("BODY.PEEK[]");
            assert!(body.is_some(), "the server returns a body");

            // Flags AFTER the peek — still unseen. A plain BODY[] would have
            // set \Seen here; BODY.PEEK[] must not.
            let after = fetch_identity(&mut session, &uid.to_string())
                .await
                .expect("identity pass after peek");
            assert!(
                after.iter().all(|r| !mentions_seen(&r.flags)),
                "BODY.PEEK[] must not set \\Seen: {after:?}"
            );
            let _ = session.logout().await;
        }

        #[tokio::test]
        async fn live_two_seeded_copies_collapse_to_one_id_and_one_body() {
            let Some(mut session) = connect().await else {
                eprintln!("skipping: DOVECOT_TEST_FP not set (Dovecot container absent)");
                return;
            };
            let store = ImapStateStore::new(Arc::new(Database::open_memory()), USER);
            let cache = BodyCache::new(store.clone());

            // Walk INBOX then Sent, resolving and recording every
            // message. The seeded shared Message-ID lives in both.
            let mut ids = std::collections::BTreeSet::new();
            for mailbox in ["INBOX", "Sent"] {
                let status = session.select(mailbox).await.expect("SELECT");
                let uidvalidity = status.uid_validity.unwrap_or(0) as i64;
                let uids = session.uid_search("ALL").await.expect("UID SEARCH ALL");
                let set = uids
                    .iter()
                    .map(u32::to_string)
                    .collect::<Vec<_>>()
                    .join(",");
                let rows = fetch_identity(&mut session, &set)
                    .await
                    .expect("identity pass");
                for row in rows {
                    // SessionBodyFetcher borrows the session mutably only for
                    // the body fetch, released before the next loop turn.
                    let mut fetcher = SessionBodyFetcher {
                        session: &mut session,
                    };
                    let id = resolve_and_record(
                        &mut fetcher,
                        &store,
                        &cache,
                        mailbox,
                        uidvalidity,
                        &row,
                    )
                    .await
                    .message_id;
                    ids.insert(id);
                }
            }
            let _ = session.logout().await;

            // The shared-Message-ID copy resolves to one id with two locations.
            let shared = ids
                .iter()
                .find(|id| store.locations_for_message(id).unwrap().len() == 2)
                .expect("the seeded shared Message-ID must have exactly two locations");
            let locations = store.locations_for_message(shared).unwrap();
            let mailboxes: std::collections::BTreeSet<_> =
                locations.iter().map(|l| l.mailbox.as_str()).collect();
            assert!(
                mailboxes.contains("INBOX") && mailboxes.contains("Sent"),
                "the two copies are in INBOX and Sent: {mailboxes:?}"
            );
            // One id, one cached body — the second copy did not refetch.
            assert!(
                cache.contains(shared).unwrap(),
                "the shared message's body is cached once"
            );
        }
    }
}
