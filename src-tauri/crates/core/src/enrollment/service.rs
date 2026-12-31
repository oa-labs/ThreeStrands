//! The enrollment protocol over the transports: inspecting a connector,
//! genesis, requests and grants, the sweep that applies control objects,
//! rotation, key catch-up, and recovery-phrase joining.

use std::sync::Arc;

use chrono::Utc;
use futures::future::join_all;
use futures::stream::{self, StreamExt};
use serde::Serialize;
use serde_bytes::ByteBuf;
use threestrands_sync_envelope::limits::{MLDSA_PUBLIC_KEY_LEN, MLKEM_PUBLIC_KEY_LEN};
use threestrands_sync_envelope::{
    compute_cid, decode_signed_enrollment_grant, decode_signed_enrollment_rejection,
    decode_signed_enrollment_request, decode_signed_key_rotation, encode_signed_enrollment_grant,
    encode_signed_enrollment_rejection, encode_signed_enrollment_request,
    encode_signed_key_rotation, enrollment_fingerprint, generate_recovery_seed,
    mldsa_verifying_key_from_seed, mlkem_encapsulation_key_from_seed, recovery_hybrid_signing_key,
    recovery_mldsa_seed, recovery_mlkem_seed, recovery_phrase_from_seed, recovery_seed_from_phrase,
    recovery_x25519_secret, sign_enrollment_grant, sign_enrollment_rejection,
    sign_enrollment_request, sign_key_rotation, try_open_sealed_box, verify_enrollment_grant,
    verify_enrollment_rejection, verify_enrollment_request, verify_key_rotation,
    verify_rotation_anchor, verify_rotation_link, EnrollmentGrant, EnrollmentRejection,
    EnrollmentRequest, HybridVerifyingKey, KeyRotation, RequestId, RosterEntry, RotationProof,
    SignedEnrollmentGrant, SignedEnrollmentRequest, SignedKeyRotation, X25519PublicKey,
};
use threestrands_sync_envelope::{protocol_marker_cid, LEGACY_PROTOCOL_MARKERS, PROTOCOL_MARKER};
use threestrands_sync_transport::{Cid as TransportCid, SyncTransport, TransportError};

use crate::db::{Database, DatabaseError, DbResult};
use crate::replicated_sync::{
    decode_id, encode_id, random_id, x25519_public_bytes, DeviceIdentity, LocalKeys,
};

use super::crypto::{
    adopt_epoch_key, decode_self_consistent_rotation, hybrid_verifying_key_from_bytes,
    is_self_consistent_rotation, kem_recipient_from_bytes, open_earlier_epoch_keys,
    roster_entry_mldsa, roster_entry_mlkem, roster_entry_recipient, roster_entry_verifying_key,
    roster_entry_x25519, seal_earlier_epoch_keys, seal_to, store_earlier_epoch_keys, EpochKeyStore,
};
use super::deferred::{Deferral, DeferredControlObjects, RetryPolicy};
use super::join_codes;
use super::{EnrollmentError, EnrollmentResult, EnrollmentStatus};

pub(super) fn now_ms() -> i64 {
    Utc::now().timestamp_millis()
}

impl Database {
    /// Whether this device should rotate to resolve a collision at
    /// `key_epoch` with the rotation `incoming_cid`: it initiated the
    /// rotation it holds for that epoch, that rotation's content address is
    /// the greater of the two, and nothing has rotated past the epoch yet.
    pub(super) fn must_rotate_after_collision(
        &self,
        identity: &DeviceIdentity,
        key_epoch: u32,
        incoming_cid: &str,
    ) -> DbResult<bool> {
        if self.active_epoch()? != key_epoch {
            return Ok(false);
        }
        let own_rotation = self.epoch_source_control_object(key_epoch)?;
        let Some((own_cid, bytes)) = own_rotation else {
            return Ok(false);
        };
        let initiated_here = decode_signed_key_rotation(&bytes).is_ok_and(|signed| {
            signed.rotation.initiator_device_id == identity.device_id
                && signed.rotation.key_epoch == key_epoch
        });
        Ok(initiated_here && own_cid.as_str() > incoming_cid)
    }

    pub(super) fn adopt_roster(&self, roster: &[RosterEntry]) -> EnrollmentResult<()> {
        for entry in roster {
            let verifying_key = roster_entry_verifying_key(entry)?;
            let recipient = roster_entry_recipient(entry)?;
            let device_id = *entry.device_id.as_bytes();
            self.trust_roster_device_keys(
                &device_id,
                verifying_key.ed25519(),
                &recipient.x25519_public,
                &recipient.mlkem_public,
                verifying_key.mldsa_bytes(),
            )?;
            if entry.status == "revoked" {
                self.revoke_device(&device_id)?;
            }
        }
        Ok(())
    }
}

// ============================ Publishing helpers ============================

/// Publishes a control object (a rotation, grant, request, rejection, or
/// announcement) to every transport now, and records it as a local object
/// so anti-entropy repair keeps delivering it: to a transport that failed
/// just now, and to any connector added later. A control object that never
/// reaches storage would otherwise be lost silently — a rotation lost that
/// way leaves every other device without the new epoch's key.
async fn publish_control_object(
    database: &Database,
    transports: &[Arc<dyn SyncTransport>],
    bytes: &[u8],
) -> EnrollmentResult<String> {
    let cid = compute_cid(bytes);
    database.store_control_object(&cid, bytes)?;
    publish_to_all(transports, bytes).await;
    Ok(cid)
}

/// Puts `bytes` on every transport, best effort, without recording it for
/// repair. Tests use it to plant objects no device would publish.
pub(super) async fn publish_to_all(transports: &[Arc<dyn SyncTransport>], bytes: &[u8]) -> String {
    let cid = compute_cid(bytes);
    let locator = TransportCid(cid.clone());
    for transport in transports {
        let _ = transport.put_object(&locator, bytes).await;
    }
    cid
}

// ============================ Genesis and joining ============================

/// Whether the configured transports already hold a sync space, as far as
/// a device that has not enrolled yet can tell.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum SyncSpacePresence {
    /// The current protocol marker or a self-consistently signed Protocol 6
    /// key-rotation object paired with that marker exists on at least one
    /// transport, so another device already started a space here.
    Existing,
    /// Every transport was checked completely and holds neither a protocol
    /// marker nor a self-consistently signed key rotation.
    None,
    /// No transport is configured, or at least one could not be checked
    /// completely, and no current or legacy space was found on the ones
    /// that could.
    Unknown,
    /// A legacy protocol marker (Protocols 2–5) exists without the current
    /// marker, or a self-consistent rotation exists without the current
    /// marker: a group created by an earlier test build, which this version
    /// can neither join nor share a connector with.
    Legacy,
}

const INSPECT_FETCH_CONCURRENCY: usize = 16;

pub const EXISTING_SPACE_REFUSAL: &str =
    "A sync group already exists in this connector. Join it with a join code, its recovery phrase, or approval from another device, or confirm that you want a separate new group.";

pub const LEGACY_SPACE_REFUSAL: &str =
    "This connector holds a sync group this version of ThreeStrands can't use: either it was created by an earlier test version, or a shared folder hasn't finished syncing yet. If you just set up sync on another device, wait for your sync app to finish, then try again. Otherwise update every device, delete this connector's files (Connectors → Delete files and disconnect), add it again, and create a new sync group.";

/// What one transport holds, as far as a scan can tell.
enum TransportSpace {
    Current,
    Legacy,
    Empty,
    Unknown,
}

/// Read-only scan for an existing sync space, stopping at the first one
/// found. Used to steer a not-yet-enrolled device toward joining instead
/// of starting a second, disconnected space in the same location, and to
/// recognize a group created by an earlier, incompatible build.
pub async fn inspect_sync_space(transports: &[Arc<dyn SyncTransport>]) -> SyncSpacePresence {
    let mut incomplete = transports.is_empty();
    let mut legacy = false;
    for transport in transports {
        match inspect_transport(transport.as_ref()).await {
            TransportSpace::Current => return SyncSpacePresence::Existing,
            TransportSpace::Legacy => legacy = true,
            TransportSpace::Empty => {}
            TransportSpace::Unknown => incomplete = true,
        }
    }
    if legacy {
        SyncSpacePresence::Legacy
    } else if incomplete {
        SyncSpacePresence::Unknown
    } else {
        SyncSpacePresence::None
    }
}

/// Inspects one transport using marker-first checks before falling back to
/// scanning objects with bounded concurrency:
/// 1. Check the current Protocol 6 marker CID directly (1 `GET`).
/// 2. Check the first scan page (empty short-circuit) and probe legacy
///    protocol markers (Protocols 2–5) in parallel. On a single complete
///    page, only probe legacy markers whose CID appears in the listing.
/// 3. If neither marker was found, fall back to a bounded-concurrency scan
///    for a self-consistent Protocol 6 rotation (covering markerless legacy
///    groups and mid-sync shared folders).
///
/// Only a definite absence counts as empty or legacy; any unexpected
/// marker bytes or non-`NotFound` fetch error yields `Unknown` so a flaky
/// connector is never mistaken for one to delete.
async fn inspect_transport(transport: &dyn SyncTransport) -> TransportSpace {
    let current_marker_cid = TransportCid(protocol_marker_cid());
    match transport.get_object(&current_marker_cid).await {
        Ok(marker) if marker == PROTOCOL_MARKER => return TransportSpace::Current,
        Ok(_) => return TransportSpace::Unknown,
        Err(TransportError::NotFound) => {}
        Err(_) => return TransportSpace::Unknown,
    }

    let first_page = match transport.scan(None).await {
        Ok(Some(page)) => {
            if page.objects.is_empty() && page.next_cursor.is_none() {
                return TransportSpace::Empty;
            }
            Some(page)
        }
        Ok(None) => None,
        Err(_) => return TransportSpace::Unknown,
    };

    let legacy_markers: Vec<(TransportCid, &[u8])> = LEGACY_PROTOCOL_MARKERS
        .iter()
        .copied()
        .map(|marker| (TransportCid(compute_cid(marker)), marker))
        .collect();
    let single_complete_page = first_page
        .as_ref()
        .filter(|page| page.next_cursor.is_none());
    let markers_to_probe: Vec<(TransportCid, &[u8])> = match single_complete_page {
        Some(page) => legacy_markers
            .into_iter()
            .filter(|(cid, _)| page.objects.iter().any(|locator| locator.cid == *cid))
            .collect(),
        None => legacy_markers,
    };

    let mut incomplete = false;
    let marker_futs: Vec<_> = markers_to_probe
        .iter()
        .map(|(cid, _)| transport.get_object(cid))
        .collect();
    let marker_results = join_all(marker_futs).await;
    for (result, (_, expected)) in marker_results.into_iter().zip(markers_to_probe.iter()) {
        match result {
            Ok(bytes) if bytes.as_slice() == *expected => return TransportSpace::Legacy,
            Ok(_) => incomplete = true,
            Err(TransportError::NotFound) => {}
            Err(_) => incomplete = true,
        }
    }

    let mut next_page = first_page;
    while let Some(page) = next_page {
        let cids: Vec<TransportCid> = page
            .objects
            .iter()
            .map(|locator| locator.cid.clone())
            .collect();
        let mut fetches = stream::iter(cids)
            .map(|cid| async move { transport.get_object(&cid).await })
            .buffer_unordered(INSPECT_FETCH_CONCURRENCY);
        while let Some(result) = fetches.next().await {
            match result {
                Ok(bytes) if is_self_consistent_rotation(&bytes) => {
                    drop(fetches);
                    return match transport.get_object(&current_marker_cid).await {
                        Ok(marker) if marker == PROTOCOL_MARKER => TransportSpace::Current,
                        Err(TransportError::NotFound) => TransportSpace::Legacy,
                        _ => TransportSpace::Unknown,
                    };
                }
                Ok(_) => {}
                Err(_) => incomplete = true,
            }
        }
        drop(fetches);
        next_page = match page.next_cursor {
            Some(cursor) => match transport.scan(Some(&cursor)).await {
                Ok(page) => page,
                Err(_) => return TransportSpace::Unknown,
            },
            None => None,
        };
    }
    if incomplete {
        TransportSpace::Unknown
    } else {
        TransportSpace::Empty
    }
}

pub const RECOVERY_INCOMPLETE: &str =
    "Some of this sync group's files haven't reached this connector yet, so joining now would leave part of its history unreadable. Wait for your sync app to finish, then try again.";

/// The newest key epoch any listed, still-active device's verified head
/// says it's using, on any transport. Heads that can't be fetched or
/// verified are skipped.
async fn newest_epoch_in_heads(
    transports: &[Arc<dyn SyncTransport>],
    roster: &[RosterEntry],
) -> u32 {
    let locators: Vec<threestrands_sync_transport::HeadLocator> = roster
        .iter()
        .filter(|entry| entry.status == "active")
        .map(|entry| threestrands_sync_transport::HeadLocator {
            device_id: entry.device_id,
            remote_id: None,
        })
        .collect();
    let mut newest = 0;
    for transport in transports {
        let Ok(heads) = transport.resolve_heads(&locators).await else {
            continue;
        };
        for signed in heads {
            let verified = roster
                .iter()
                .find(|entry| entry.device_id == signed.head.device_id)
                .and_then(|entry| roster_entry_verifying_key(entry).ok())
                .is_some_and(|key| {
                    threestrands_sync_envelope::verify_device_head(&key, &signed).is_ok()
                });
            if verified {
                newest = newest.max(signed.head.epoch);
            }
        }
    }
    newest
}

/// Refuses to set up or join sync over a connector that holds a group from
/// an earlier, incompatible build.
async fn refuse_legacy_space(transports: &[Arc<dyn SyncTransport>]) -> EnrollmentResult<()> {
    if inspect_sync_space(transports).await == SyncSpacePresence::Legacy {
        return Err(EnrollmentError::LegacySpace);
    }
    Ok(())
}

/// Whether every transport definitely lacks the protocol marker. Where a
/// group is known to exist (an invitation was just found), that means the
/// group is from an earlier, incompatible build. Cheaper than a full
/// [`inspect_sync_space`] scan.
pub async fn protocol_marker_missing(transports: &[Arc<dyn SyncTransport>]) -> bool {
    let cid = TransportCid(protocol_marker_cid());
    for transport in transports {
        match transport.get_object(&cid).await {
            Err(TransportError::NotFound) => {}
            _ => return false,
        }
    }
    !transports.is_empty()
}

/// Stores the protocol marker on every transport now, and records it as a
/// local object so repair delivers it to any connector added later.
pub async fn publish_protocol_marker(
    database: &Database,
    transports: &[Arc<dyn SyncTransport>],
) -> EnrollmentResult<()> {
    database.ensure_protocol_marker_object()?;
    let cid = TransportCid(protocol_marker_cid());
    for transport in transports {
        if let Err(error) = transport.put_object(&cid, PROTOCOL_MARKER).await {
            log::debug!(target: "replicated_sync", "storing the protocol marker on {} failed: {error}", transport.instance_id().0);
        }
    }
    Ok(())
}

/// Starts a brand-new sync space on this device: generates its own device
/// keys, a fresh epoch-0 key, and a recovery seed, publishes a genesis
/// [`KeyRotation`] (epoch 0, sealed to itself and to the recovery hybrid
/// keys, and anchored by a recovery Ed25519 signature) so a later
/// recovery-phrase import has something to find and trust, and returns
/// the recovery phrase. **The phrase is shown to the caller exactly
/// once and is never persisted anywhere** — only its derived public
/// keys are kept, in `sync_spaces`.
///
/// Refuses, before any side effect, when a space already exists on a
/// configured transport unless `allow_existing_space` records the user's
/// explicit choice to start a separate one anyway.
pub async fn begin_genesis(
    database: &Database,
    identity: &DeviceIdentity,
    epoch_keys: &dyn EpochKeyStore,
    transports: &[Arc<dyn SyncTransport>],
    allow_existing_space: bool,
) -> EnrollmentResult<String> {
    require_not_started(database)?;
    match inspect_sync_space(transports).await {
        SyncSpacePresence::Legacy => return Err(EnrollmentError::LegacySpace),
        SyncSpacePresence::Existing if !allow_existing_space => {
            return Err(EnrollmentError::ExistingSpace)
        }
        _ => {}
    }
    database.set_beta_features_enabled(true)?;
    // The marker goes out before the genesis rotation, so a device that
    // inspects this connector never sees the group without it.
    publish_protocol_marker(database, transports).await?;

    let seed = generate_recovery_seed();
    let phrase = recovery_phrase_from_seed(&seed);
    let recovery_x25519_public = X25519PublicKey::from(&recovery_x25519_secret(&seed)).to_bytes();
    let recovery_mlkem_public = mlkem_encapsulation_key_from_seed(&recovery_mlkem_seed(&seed));
    let recovery_signing_key = recovery_hybrid_signing_key(&seed);
    let recovery_vk = recovery_signing_key.verifying_key();
    let recovery_ed25519_public = recovery_vk.ed25519().to_bytes();
    let recovery_mldsa_public = *recovery_vk.mldsa_bytes();
    database.set_recovery_public_keys(
        &recovery_ed25519_public,
        &recovery_x25519_public,
        &recovery_mlkem_public,
        &recovery_mldsa_public,
    )?;

    let identity_recipient = threestrands_sync_envelope::KemRecipient::new(
        x25519_public_bytes(&identity.x25519_secret),
        identity.mlkem_public,
    );
    let recovery_recipient = threestrands_sync_envelope::KemRecipient::new(
        recovery_x25519_public,
        recovery_mlkem_public,
    );
    let mut k_epoch = [0u8; 32];
    rand::Rng::fill_bytes(&mut threestrands_sync_envelope::os_rng(), &mut k_epoch);

    let rotation = KeyRotation {
        key_epoch: 0,
        initiator_device_id: identity.device_id,
        roster: vec![RosterEntry {
            device_id: identity.device_id,
            ed25519_public: ByteBuf::from(identity.verifying_key.to_bytes().to_vec()),
            x25519_public: ByteBuf::from(identity_recipient.x25519_public.to_vec()),
            mlkem_public: ByteBuf::from(identity.mlkem_public.to_vec()),
            mldsa_public: ByteBuf::from(identity.mldsa_public.to_vec()),
            status: "active".to_string(),
        }],
        sealed_stanzas: vec![
            ByteBuf::from(seal_to(&identity_recipient, &k_epoch)?),
            ByteBuf::from(seal_to(&recovery_recipient, &k_epoch)?),
        ],
        recovery_ed25519_public: ByteBuf::from(recovery_ed25519_public.to_vec()),
        recovery_x25519_public: ByteBuf::from(recovery_x25519_public.to_vec()),
        recovery_mlkem_public: ByteBuf::from(recovery_mlkem_public.to_vec()),
        recovery_mldsa_public: ByteBuf::from(recovery_mldsa_public.to_vec()),
        created_at_ms: now_ms(),
    };
    // The anchor is the only proof a recovering device can check without a
    // roster: no one without the phrase can make it.
    let signed = sign_key_rotation(
        &identity.hybrid_signing_key(),
        rotation,
        RotationProof::Genesis {
            recovery_signing_key: &recovery_signing_key,
        },
    )?;
    let bytes = encode_signed_key_rotation(&signed)?;
    let cid = publish_control_object(database, transports, &bytes).await?;

    epoch_keys.store(0, &k_epoch)?;
    database.set_active_epoch(0)?;
    database.record_epoch_activation(0, &cid)?;
    database.mark_control_object_seen(&cid, "key_rotation")?;

    Ok(phrase)
}

/// Starts this device as a joiner: bootstraps its own device keys and
/// publishes a signed enrollment request. Returns the request's fingerprint
/// for display — the same value an approving device must see and confirm.
pub async fn publish_enrollment_request(
    database: &Database,
    identity: &DeviceIdentity,
    transports: &[Arc<dyn SyncTransport>],
) -> EnrollmentResult<String> {
    refuse_legacy_space(transports).await?;
    database.set_beta_features_enabled(true)?;
    let x25519_public = x25519_public_bytes(&identity.x25519_secret);
    let fingerprint = enrollment_fingerprint(
        identity.verifying_key.as_bytes(),
        &x25519_public,
        &identity.mlkem_public,
        &identity.mldsa_public,
    );

    let request_id = RequestId::from_bytes(random_id());
    let request = EnrollmentRequest {
        request_id,
        device_id: identity.device_id,
        ed25519_public: ByteBuf::from(identity.verifying_key.to_bytes().to_vec()),
        x25519_public: ByteBuf::from(x25519_public.to_vec()),
        mlkem_public: ByteBuf::from(identity.mlkem_public.to_vec()),
        mldsa_public: ByteBuf::from(identity.mldsa_public.to_vec()),
        created_at_ms: now_ms(),
    };
    let signed = sign_enrollment_request(&identity.hybrid_signing_key(), request)?;
    let bytes = encode_signed_enrollment_request(&signed)?;
    let cid = publish_control_object(database, transports, &bytes).await?;
    database.mark_control_object_seen(&cid, "enrollment_request")?;

    database.record_enrollment_request(
        "outgoing",
        &encode_id(request_id.as_bytes()),
        &encode_id(identity.device_id.as_bytes()),
        &identity.verifying_key.to_bytes(),
        &x25519_public,
        &identity.mlkem_public,
        &identity.mldsa_public,
        &fingerprint,
    )?;
    Ok(fingerprint)
}

// ============================ The periodic sweep ============================

/// Scans every transport for new enrollment-request, grant, and rotation
/// objects, applying what it safely can:
/// - A new request from an unrecognized device is recorded for the human to
///   review (never auto-approved).
/// - A grant matching one of our own pending outgoing requests is staged
///   for human fingerprint confirmation (never auto-imported).
/// - A rotation signed by a device we already trust is applied immediately
///   — no new trust decision is involved, since the signer is already
///   authenticated by our existing roster.
///
/// Returns whether this device must rotate to resolve an epoch collision
/// (see [`RotationOutcome::Collision`]); the caller does so once it has
/// loaded its keys.
pub async fn run_enrollment_sweep(
    database: &Database,
    identity: &DeviceIdentity,
    epoch_keys: &dyn EpochKeyStore,
    transports: &[Arc<dyn SyncTransport>],
) -> EnrollmentResult<bool> {
    run_enrollment_sweep_with(
        database,
        identity,
        epoch_keys,
        transports,
        now_ms(),
        &RetryPolicy::DEFAULT,
    )
    .await
}

/// [`run_enrollment_sweep`] with the clock and retry policy supplied, so
/// tests can drive many sweeps without sleeping.
///
/// Objects that can't be verified yet (unknown sender or invitation) are
/// tracked by CID in `database.deferred_control_objects` with backoff, and
/// are not fetched again until due. After the policy's horizon, or if their
/// own timestamp is in the future, or if too many are already tracked, they
/// are marked seen as ignored.
///
/// "Ignored" lasts only while this device's trusted devices and known
/// invitations stay the same. When they change (checked before and after
/// each sweep, and on the first sweep of a launch) the ignored rows and the
/// retry state are cleared, so an object given up on for want of context is
/// evaluated again once that context exists. An attacker who can only write
/// to the bucket cannot trigger that.
pub async fn run_enrollment_sweep_with(
    database: &Database,
    identity: &DeviceIdentity,
    epoch_keys: &dyn EpochKeyStore,
    transports: &[Arc<dyn SyncTransport>],
    now_ms: i64,
    policy: &RetryPolicy,
) -> EnrollmentResult<bool> {
    reevaluate_if_trust_changed(database)?;
    for cid in lock_deferred(database).take_expired(now_ms, policy) {
        log::debug!(target: "replicated_sync", "giving up on control object {cid}: retry horizon passed");
        database.mark_control_object_seen(&cid, "ignored")?;
    }
    // Objects arrive in content-address order, so a join-code redemption
    // can come before the invitation it names. Objects deferred this sweep
    // are tried again once the whole sweep has run, if anything was
    // applied meanwhile, rather than waiting for the next cycle. Only
    // their CIDs are held; the bytes are fetched again.
    let mut attempted: Vec<(usize, String)> = Vec::new();
    let mut progressed = false;
    let mut must_rotate = false;
    for (index, transport) in transports.iter().enumerate() {
        let mut cursor: Option<String> = None;
        loop {
            let Some(page) = transport.scan(cursor.as_deref()).await? else {
                break;
            };
            for locator in &page.objects {
                let cid = &locator.cid.0;
                if database.seen_control_object(cid)? {
                    continue;
                }
                if lock_deferred(database).is_waiting(cid, now_ms) {
                    continue;
                }
                let Ok(bytes) = transport.get_object(&locator.cid).await else {
                    continue;
                };
                match try_apply_control_object(database, identity, epoch_keys, cid, &bytes, now_ms)?
                {
                    ControlObject::Applied => {
                        lock_deferred(database).forget(cid);
                        database.mark_control_object_seen(cid, "control")?;
                        progressed = true;
                    }
                    // Not recognized as a control object at all (most
                    // objects are sealed snapshots) — still mark
                    // seen so we never re-fetch it.
                    ControlObject::NotControl => database.mark_control_object_seen(cid, "other")?,
                    // Missing context (an invitation, or the announcement
                    // of the sender): retry with backoff, up to a limit.
                    ControlObject::RetryLater {
                        kind,
                        created_at_ms,
                    } => {
                        let verdict =
                            lock_deferred(database).defer(cid, created_at_ms, now_ms, policy);
                        match verdict {
                            Deferral::Retry => attempted.push((index, cid.clone())),
                            Deferral::GiveUp(reason) => {
                                log::debug!(target: "replicated_sync", "ignoring {kind} control object {cid}: {reason}");
                                database.mark_control_object_seen(cid, "ignored")?;
                            }
                        }
                    }
                    // Left unseen until this device has rotated past the
                    // colliding epoch, so a crash before the rotation is
                    // published can't lose it.
                    ControlObject::RotateToResolve => must_rotate = true,
                }
            }
            cursor = page.next_cursor;
            if cursor.is_none() {
                break;
            }
        }
    }
    if progressed {
        for (index, cid) in attempted {
            let Ok(bytes) = transports[index]
                .get_object(&TransportCid(cid.clone()))
                .await
            else {
                continue;
            };
            match try_apply_control_object(database, identity, epoch_keys, &cid, &bytes, now_ms)? {
                ControlObject::Applied => {
                    lock_deferred(database).forget(&cid);
                    database.mark_control_object_seen(&cid, "control")?;
                }
                ControlObject::RotateToResolve => must_rotate = true,
                ControlObject::NotControl | ControlObject::RetryLater { .. } => {}
            }
        }
    }
    reevaluate_if_trust_changed(database)?;
    Ok(must_rotate)
}

/// The one place that revives ignored control objects: when the digest of
/// trusted devices and known invitations differs from the last one seen
/// (or none has been, as on a fresh launch), clears the `ignored` rows and
/// the in-memory retry state.
fn reevaluate_if_trust_changed(database: &Database) -> EnrollmentResult<()> {
    let digest = database.trust_state_digest()?;
    let mut deferred = lock_deferred(database);
    if deferred.trust_digest == Some(digest) {
        return Ok(());
    }
    deferred.trust_digest = Some(digest);
    deferred.reset();
    database.clear_ignored_control_objects()?;
    Ok(())
}

fn lock_deferred(database: &Database) -> std::sync::MutexGuard<'_, DeferredControlObjects> {
    database
        .deferred_control_objects
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

enum ControlObject {
    Applied,
    NotControl,
    /// Couldn't be verified for want of context. `created_at_ms` is the
    /// object's own (unauthenticated) timestamp.
    RetryLater {
        kind: &'static str,
        created_at_ms: i64,
    },
    RotateToResolve,
}

fn try_apply_control_object(
    database: &Database,
    identity: &DeviceIdentity,
    epoch_keys: &dyn EpochKeyStore,
    cid: &str,
    bytes: &[u8],
    now_ms: i64,
) -> EnrollmentResult<ControlObject> {
    if let Ok(signed) = decode_signed_enrollment_request(bytes) {
        apply_incoming_request(database, identity, signed)?;
        return Ok(ControlObject::Applied);
    }
    if let Ok(signed) = decode_signed_enrollment_grant(bytes) {
        match apply_key_share(database, identity, epoch_keys, &signed, cid)? {
            KeyShare::Applied => return Ok(ControlObject::Applied),
            KeyShare::UnknownSender => {
                return Ok(ControlObject::RetryLater {
                    kind: "grant",
                    created_at_ms: signed.grant.created_at_ms,
                })
            }
            KeyShare::Other => {}
        }
        apply_incoming_grant(database, identity, epoch_keys, signed)?;
        return Ok(ControlObject::Applied);
    }
    if let Ok(signed) = decode_signed_enrollment_rejection(bytes) {
        let rejected_at_ms = signed.rejection.rejected_at_ms;
        return Ok(if apply_incoming_rejection(database, signed)? {
            ControlObject::Applied
        } else {
            ControlObject::RetryLater {
                kind: "rejection",
                created_at_ms: rejected_at_ms,
            }
        });
    }
    if let Ok(signed) = decode_signed_key_rotation(bytes) {
        let created_at_ms = signed.rotation.created_at_ms;
        return Ok(
            match apply_incoming_rotation(database, identity, epoch_keys, signed, cid)? {
                RotationOutcome::Done => ControlObject::Applied,
                RotationOutcome::UnknownInitiator => ControlObject::RetryLater {
                    kind: "rotation",
                    created_at_ms,
                },
                RotationOutcome::Collision => ControlObject::RotateToResolve,
            },
        );
    }
    if let Ok(signed) = threestrands_sync_envelope::decode_signed_invitation(bytes) {
        join_codes::apply_incoming_invitation(database, identity, signed, cid)?;
        return Ok(ControlObject::Applied);
    }
    if let Ok(signed) = threestrands_sync_envelope::decode_signed_invitation_redemption(bytes) {
        let created_at_ms = signed.redemption.created_at_ms;
        return Ok(
            match join_codes::apply_incoming_redemption(database, identity, signed, cid, now_ms)? {
                join_codes::JoinObjectOutcome::Done => ControlObject::Applied,
                join_codes::JoinObjectOutcome::RetryLater => ControlObject::RetryLater {
                    kind: "redemption",
                    created_at_ms,
                },
            },
        );
    }
    Ok(ControlObject::NotControl)
}

fn apply_incoming_request(
    database: &Database,
    identity: &DeviceIdentity,
    signed: SignedEnrollmentRequest,
) -> EnrollmentResult<()> {
    if signed.request.device_id == identity.device_id {
        return Ok(()); // our own request, not an incoming one to review
    }
    let Ok(verifying_key) = hybrid_verifying_key_from_bytes(
        &signed.request.ed25519_public,
        &signed.request.mldsa_public,
    ) else {
        return Ok(());
    };
    if verify_enrollment_request(&verifying_key, &signed).is_err() {
        log::debug!(target: "replicated_sync", "ignoring enrollment request with an invalid signature");
        return Ok(());
    }
    let fingerprint = enrollment_fingerprint(
        &signed.request.ed25519_public,
        &signed.request.x25519_public,
        &signed.request.mlkem_public,
        &signed.request.mldsa_public,
    );
    database.record_enrollment_request(
        "incoming",
        &encode_id(signed.request.request_id.as_bytes()),
        &encode_id(signed.request.device_id.as_bytes()),
        &signed.request.ed25519_public,
        &signed.request.x25519_public,
        &signed.request.mlkem_public,
        &signed.request.mldsa_public,
        &fingerprint,
    )?;
    Ok(())
}

fn apply_incoming_grant(
    database: &Database,
    identity: &DeviceIdentity,
    epoch_keys: &dyn EpochKeyStore,
    signed: SignedEnrollmentGrant,
) -> EnrollmentResult<()> {
    let request_id_hex = encode_id(signed.grant.request_id.as_bytes());

    // This grant may be addressed to another device that received the same
    // request. Clear our copy only when an already trusted active peer signed
    // it and the roster names the exact requester keys we recorded.
    let unresolved_incoming = database.unresolved_incoming_request(&request_id_hex)?;
    if !signed.grant.signed_by_recovery {
        let trusted_approver = database
            .device_verifying_key(&encode_id(signed.grant.approver_device_id.as_bytes()))?;
        let approver_active = database
            .device_status_and_key(&encode_id(signed.grant.approver_device_id.as_bytes()))?
            .is_some_and(|(status, _)| status == "active");
        let approver_verifies = approver_active
            && trusted_approver
                .map(|key| verify_enrollment_grant(&key, &signed).is_ok())
                .unwrap_or(false);
        let approved_requester = signed.grant.roster.iter().find(|entry| {
            entry.status == "active"
                && unresolved_incoming.as_ref().is_none_or(
                    |(
                        requester_id,
                        requester_ed25519,
                        requester_x25519,
                        requester_mlkem,
                        requester_mldsa,
                    )| {
                        encode_id(entry.device_id.as_bytes()) == *requester_id
                            && entry.ed25519_public.as_slice() == requester_ed25519
                            && entry.x25519_public.as_slice() == requester_x25519
                            && entry.mlkem_public.as_slice() == requester_mlkem
                            && entry.mldsa_public.as_slice() == requester_mldsa
                    },
                )
        });
        if approver_verifies {
            if let Some(entry) = approved_requester {
                if let Some((requester_id, _, _, _, _)) = unresolved_incoming {
                    if encode_id(entry.device_id.as_bytes()) == requester_id {
                        database.approve_unresolved_incoming_request(&request_id_hex)?;
                    }
                } else {
                    // A peer may have been offline until after both objects
                    // were published. Keep an approved marker so a grant
                    // scanned before its request cannot resurrect a stale
                    // pending notice when that request is seen later.
                    let requester_id = encode_id(entry.device_id.as_bytes());
                    let requester_ed25519 = entry.ed25519_public.as_slice();
                    if let (Ok(requester_x25519), Ok(requester_mlkem), Ok(requester_mldsa)) = (
                        roster_entry_x25519(entry),
                        roster_entry_mlkem(entry),
                        roster_entry_mldsa(entry),
                    ) {
                        let fingerprint = enrollment_fingerprint(
                            requester_ed25519,
                            &requester_x25519,
                            &requester_mlkem,
                            &requester_mldsa,
                        );
                        database.record_approved_incoming_request(
                            &request_id_hex,
                            &requester_id,
                            requester_ed25519,
                            &requester_x25519,
                            &requester_mlkem,
                            &requester_mldsa,
                            &fingerprint,
                        )?;
                    }
                }
            }
        }
    }

    let matches_our_request = database.unresolved_outgoing_request(&request_id_hex)?;
    if matches_our_request.is_none() {
        // Not addressed to any request of ours. The only other reason to
        // apply a grant is a recovery-signed roster announcement — a
        // device that just recovery-imported broadcasting its own
        // membership (see `join_with_recovery_phrase`). Applied the same
        // way a trusted rotation is: automatically, no staging, since the
        // recovery key is our root trust anchor already on file.
        if !signed.grant.signed_by_recovery {
            return Ok(());
        }
        let Some((recovery_ed25519, _, _, recovery_mldsa)) = database.recovery_public_keys()?
        else {
            return Ok(());
        };
        let Ok(verifying_key) = HybridVerifyingKey::from_bytes(&recovery_ed25519, &recovery_mldsa)
        else {
            return Ok(());
        };
        if verify_enrollment_grant(&verifying_key, &signed).is_err() {
            return Ok(());
        }
        database.adopt_roster(&signed.grant.roster)?;
        if let Some(bytes) = try_open_sealed_box(
            &identity.x25519_secret,
            &identity.mlkem_seed,
            &signed.grant.sealed_epoch_key,
        ) {
            if let Ok(k_epoch) = bytes.try_into() {
                epoch_keys.store(signed.grant.key_epoch, &k_epoch)?;
            }
        }
        return Ok(());
    }

    // Self-consistency only: the embedded approver key in the grant's own
    // roster, or the recovery key already known to this device. Either
    // way, importing still requires an explicit human confirmation step —
    // see `confirm_and_import_grant`.
    let verifies = if signed.grant.signed_by_recovery {
        database
            .recovery_public_keys()?
            .and_then(|(ed25519, _, _, mldsa)| {
                HybridVerifyingKey::from_bytes(&ed25519, &mldsa).ok()
            })
            .map(|verifying_key| verify_enrollment_grant(&verifying_key, &signed).is_ok())
            .unwrap_or(false)
    } else {
        signed
            .grant
            .roster
            .iter()
            .find(|entry| entry.device_id == signed.grant.approver_device_id)
            .and_then(|entry| roster_entry_verifying_key(entry).ok())
            .map(|verifying_key| verify_enrollment_grant(&verifying_key, &signed).is_ok())
            .unwrap_or(false)
    };
    if !verifies {
        return Ok(());
    }
    // Only stage it if it is actually addressed to us: it must open with
    // our own hybrid keys.
    if try_open_sealed_box(
        &identity.x25519_secret,
        &identity.mlkem_seed,
        &signed.grant.sealed_epoch_key,
    )
    .is_none()
    {
        return Ok(());
    }

    // `enrollment_status` re-derives the approver's fingerprint from the
    // staged CBOR for display, so nothing further to compute here.
    let grant_cbor = encode_signed_enrollment_grant(&signed)?;
    database.stage_enrollment_grant(&request_id_hex, &grant_cbor)?;
    Ok(())
}

// ============================== Key catch-up ==============================

/// What a received grant turned out to be, as a key share.
pub(super) enum KeyShare {
    /// A key share for this device from a trusted member: applied (or, from
    /// a revoked member or with a bad signature, deliberately ignored).
    Applied,
    /// Sealed to this device by a member it hasn't heard of yet: retry once
    /// the announcement that introduces that member arrives.
    UnknownSender,
    /// An ordinary enrollment grant, or not addressed to this device.
    Other,
}

/// A key share is a grant an enrolled member publishes to an enrolled
/// peer it sees lagging behind on key epochs (see
/// [`share_keys_with_lagging_peers`]): the sender's current and earlier
/// epoch keys, sealed to that peer. It needs no human confirmation, for
/// the same reason a rotation doesn't: it comes from a device this one
/// already trusts, and only hands over keys the group already uses. That
/// catches a device up when a rotation was never sealed to it — because the
/// rotating device hadn't heard of it yet, or because it joined by recovery
/// phrase before that rotation reached its connector.
pub(super) fn apply_key_share(
    database: &Database,
    identity: &DeviceIdentity,
    epoch_keys: &dyn EpochKeyStore,
    signed: &SignedEnrollmentGrant,
    cid: &str,
) -> EnrollmentResult<KeyShare> {
    let grant = &signed.grant;
    if grant.signed_by_recovery {
        return Ok(KeyShare::Other);
    }
    let enrolled = database.has_epoch_history()?;
    let answers_our_request =
        database.outgoing_request_open(&encode_id(grant.request_id.as_bytes()))?;
    if !enrolled || answers_our_request {
        return Ok(KeyShare::Other);
    }
    let Some(current) = try_open_sealed_box(
        &identity.x25519_secret,
        &identity.mlkem_seed,
        &grant.sealed_epoch_key,
    ) else {
        return Ok(KeyShare::Other);
    };
    let sender_id = encode_id(grant.approver_device_id.as_bytes());
    let sender = database.device_status_and_key(&sender_id)?;
    let Some((status, _)) = sender else {
        return Ok(KeyShare::UnknownSender);
    };
    let verified = status == "active"
        && database
            .device_verifying_key(&sender_id)?
            .is_some_and(|key| verify_enrollment_grant(&key, signed).is_ok());
    let Ok(current): Result<[u8; 32], _> = current.try_into() else {
        return Ok(KeyShare::Applied);
    };
    let Some(earlier) = open_earlier_epoch_keys(
        &identity.x25519_secret,
        &identity.mlkem_seed,
        &grant.earlier_epoch_keys,
    ) else {
        return Ok(KeyShare::Applied);
    };
    if !verified {
        log::debug!(target: "replicated_sync", "ignoring key share {cid}: sender is inactive or its signature is invalid");
        return Ok(KeyShare::Applied);
    }
    database.adopt_roster(&grant.roster)?;
    if adopt_epoch_key(epoch_keys, grant.key_epoch, &current)? {
        database.record_epoch_activation(grant.key_epoch, cid)?;
    }
    store_earlier_epoch_keys(database, epoch_keys, &earlier, cid)?;
    database.advance_active_epoch(grant.key_epoch)?;
    Ok(KeyShare::Applied)
}

/// Publishes a key share to every trusted, active peer whose latest head
/// says it is on an older key epoch than this device, once per peer per
/// epoch. A peer that is merely slow to apply a rotation gets a copy of
/// keys it would have received anyway; one the rotation was never sealed to
/// gets the only copy. See [`apply_key_share`].
pub async fn share_keys_with_lagging_peers(
    database: &Database,
    keys: &LocalKeys,
    transports: &[Arc<dyn SyncTransport>],
) -> EnrollmentResult<usize> {
    let lagging = database.peers_behind_epoch(keys.key_epoch)?;
    if lagging.is_empty() {
        return Ok(0);
    }
    let (recovery_ed25519, recovery_x25519, recovery_mlkem, recovery_mldsa) = database
        .recovery_public_keys()?
        .ok_or(EnrollmentError::MissingRecoveryKeys)?;
    let roster = database.full_roster_snapshot()?;
    for (device_id, x25519_public, mlkem_public) in &lagging {
        let recipient = kem_recipient_from_bytes(x25519_public, mlkem_public)?;
        let share = EnrollmentGrant {
            request_id: RequestId::from_bytes(random_id()),
            approver_device_id: keys.device_id,
            signed_by_recovery: false,
            key_epoch: keys.key_epoch,
            sealed_epoch_key: ByteBuf::from(seal_to(&recipient, &keys.k_epoch)?),
            roster: roster.clone(),
            recovery_ed25519_public: ByteBuf::from(recovery_ed25519.to_vec()),
            recovery_x25519_public: ByteBuf::from(recovery_x25519.to_vec()),
            recovery_mlkem_public: ByteBuf::from(recovery_mlkem.to_vec()),
            recovery_mldsa_public: ByteBuf::from(recovery_mldsa.to_vec()),
            created_at_ms: now_ms(),
            earlier_epoch_keys: seal_earlier_epoch_keys(keys, &recipient)?,
        };
        let signed = sign_enrollment_grant(&keys.signing_key, share)?;
        let bytes = encode_signed_enrollment_grant(&signed)?;
        let cid = publish_control_object(database, transports, &bytes).await?;
        database.mark_control_object_seen(&cid, "key_share")?;
        database.record_keys_shared(device_id, keys.key_epoch)?;
    }
    Ok(lagging.len())
}

/// Existing members honor rejections only from a currently trusted active
/// peer. A joining device can verify the response signature as informational
/// status before it has a roster of its own. Missing requests are retried
/// after the rest of the sweep so object ordering cannot leave peers stale.
fn apply_incoming_rejection(
    database: &Database,
    signed: threestrands_sync_envelope::SignedEnrollmentRejection,
) -> EnrollmentResult<bool> {
    let request_id = encode_id(signed.rejection.request_id.as_bytes());
    let rejector_id = encode_id(signed.rejection.rejector_device_id.as_bytes());
    let Ok(embedded_key) = hybrid_verifying_key_from_bytes(
        &signed.rejection.rejector_ed25519_public,
        &signed.rejection.rejector_mldsa_public,
    ) else {
        return Ok(true);
    };
    let is_trusted_peer = database
        .device_status_and_key(&rejector_id)?
        .is_some_and(|(status, _)| status == "active")
        && database
            .device_verifying_key(&rejector_id)?
            .is_some_and(|trusted| trusted == embedded_key);

    let request_direction = database.enrollment_request_direction(&request_id)?;
    let Some(direction) = request_direction else {
        return Ok(false);
    };
    // Existing devices only honor decisions from a peer already in their
    // trusted roster. A joining device has no roster yet, so it can verify
    // the signature as an informational response; a later approval grant
    // still takes precedence and enables explicit fingerprint review.
    if (direction == "incoming" && !is_trusted_peer)
        || verify_enrollment_rejection(&embedded_key, &signed).is_err()
    {
        log::debug!(target: "replicated_sync", "ignoring enrollment rejection from an untrusted or unverifiable rejector");
        return Ok(true);
    }

    // A published grant is the approval decision and cannot be undone by a
    // later rejection. Until a grant arrives, rejection resolves both the
    // joiner's outgoing request and every peer's incoming copy.
    database.mark_pending_request_rejected(&request_id)?;
    Ok(true)
}

pub async fn reject_enrollment_request(
    database: &Database,
    identity: &DeviceIdentity,
    request_id_hex: &str,
    transports: &[Arc<dyn SyncTransport>],
) -> EnrollmentResult<()> {
    let exists = database.incoming_request_pending(request_id_hex)?;
    if !exists {
        return Err(EnrollmentError::RequestNotPending);
    }
    let rejection = EnrollmentRejection {
        request_id: RequestId::from_bytes(
            decode_id(request_id_hex).map_err(EnrollmentError::MalformedId)?,
        ),
        rejector_device_id: identity.device_id,
        rejector_ed25519_public: ByteBuf::from(identity.verifying_key.to_bytes().to_vec()),
        rejector_mldsa_public: ByteBuf::from(identity.mldsa_public.to_vec()),
        rejected_at_ms: now_ms(),
    };
    let signed = sign_enrollment_rejection(&identity.hybrid_signing_key(), rejection)?;
    let bytes = encode_signed_enrollment_rejection(&signed)?;
    let cid = publish_control_object(database, transports, &bytes).await?;
    database.mark_control_object_seen(&cid, "enrollment_rejection")?;
    database.reject_pending_incoming_request(request_id_hex)?;
    Ok(())
}

/// Whether a rotation was applied (or deliberately ignored), or names an
/// initiator this device hasn't heard of yet and should be retried.
pub(super) enum RotationOutcome {
    Done,
    UnknownInitiator,
    /// Another device created this epoch with a different key at the same
    /// time as this one, and this device is the one that resolves it: it
    /// rotates again, sealing a fresh key to the merged roster, so every
    /// device converges on the next epoch (and reseals under it). Exactly
    /// one of the two initiators does this — the one whose rotation has the
    /// greater content address — so they don't collide again.
    Collision,
}

pub(super) fn apply_incoming_rotation(
    database: &Database,
    identity: &DeviceIdentity,
    epoch_keys: &dyn EpochKeyStore,
    signed: SignedKeyRotation,
    cid: &str,
) -> EnrollmentResult<RotationOutcome> {
    // A rotation is only auto-applied when its signer is already in our
    // roster: no new trust decision, just an authenticated update to an
    // existing one. A genesis/recovery-only rotation (signer not yet
    // trusted) is picked up by `join_with_recovery_phrase` instead.
    //
    // A signer this device has never heard of is usually a member that
    // joined while it was away: the announcement that introduces it can be
    // scanned after this rotation, in the same sweep or a later one. Such a
    // rotation is retried rather than dropped, or this device would never
    // receive that epoch's key. A signer that is known but revoked is
    // ignored for good.
    let roster = database.known_device_roster()?;
    let Some((_, verifying_key)) = roster
        .iter()
        .find(|(device_id, _)| *device_id == signed.rotation.initiator_device_id)
    else {
        let known_but_revoked =
            database.device_known(&encode_id(signed.rotation.initiator_device_id.as_bytes()))?;
        return Ok(if known_but_revoked {
            RotationOutcome::Done
        } else {
            RotationOutcome::UnknownInitiator
        });
    };
    if verify_key_rotation(verifying_key, &signed).is_err() {
        log::debug!(target: "replicated_sync", "ignoring rotation {cid}: invalid signature");
        return Ok(RotationOutcome::Done);
    }
    apply_rotation_common(database, identity, epoch_keys, &signed, cid)
}

fn apply_rotation_common(
    database: &Database,
    identity: &DeviceIdentity,
    epoch_keys: &dyn EpochKeyStore,
    signed: &SignedKeyRotation,
    cid: &str,
) -> EnrollmentResult<RotationOutcome> {
    database.adopt_roster(&signed.rotation.roster)?;
    join_codes::note_admission_if_listed(database, identity, &signed.rotation.roster)?;
    let recovery_mlkem: [u8; MLKEM_PUBLIC_KEY_LEN] = signed
        .rotation
        .recovery_mlkem_public
        .as_slice()
        .try_into()
        .map_err(|_| EnrollmentError::MalformedKey("Invalid recovery key"))?;
    let recovery_mldsa: [u8; MLDSA_PUBLIC_KEY_LEN] = signed
        .rotation
        .recovery_mldsa_public
        .as_slice()
        .try_into()
        .map_err(|_| EnrollmentError::MalformedKey("Invalid recovery key"))?;
    database.set_recovery_public_keys(
        signed
            .rotation
            .recovery_ed25519_public
            .as_slice()
            .try_into()
            .map_err(|_| EnrollmentError::MalformedKey("Invalid recovery key"))?,
        signed
            .rotation
            .recovery_x25519_public
            .as_slice()
            .try_into()
            .map_err(|_| EnrollmentError::MalformedKey("Invalid recovery key"))?,
        &recovery_mlkem,
        &recovery_mldsa,
    )?;

    // Try every sealed stanza with our own hybrid keys. Anonymous stanzas
    // mean we cannot know in advance which one, if any, is addressed to us.
    let mut opened: Option<[u8; 32]> = None;
    for stanza in &signed.rotation.sealed_stanzas {
        if let Some(bytes) =
            try_open_sealed_box(&identity.x25519_secret, &identity.mlkem_seed, stanza)
        {
            if let Ok(key) = bytes.try_into() {
                opened = Some(key);
                break;
            }
        }
    }
    if let Some(k_epoch) = opened {
        if !adopt_epoch_key(epoch_keys, signed.rotation.key_epoch, &k_epoch)? {
            return Ok(
                if database.must_rotate_after_collision(identity, signed.rotation.key_epoch, cid)? {
                    RotationOutcome::Collision
                } else {
                    RotationOutcome::Done
                },
            );
        }
        // Rotations are scanned in content-address order, not epoch order,
        // so a device catching up can meet an older rotation after a newer
        // one. Keep its key for opening that epoch's history, but never move
        // the active epoch backwards.
        database.advance_active_epoch(signed.rotation.key_epoch)?;
        database.record_epoch_activation(signed.rotation.key_epoch, cid)?;
    }
    Ok(RotationOutcome::Done)
}

/// The joining device's explicit action after visually comparing
/// [`enrollment_fingerprint`] on both screens: imports a staged grant,
/// adopting the epoch key and the whole roster it carries.
pub async fn confirm_and_import_grant(
    database: &Database,
    identity: &DeviceIdentity,
    epoch_keys: &dyn EpochKeyStore,
    request_id_hex: &str,
) -> EnrollmentResult<()> {
    let grant_cbor = database.staged_enrollment_grant(request_id_hex)?;
    let signed = decode_signed_enrollment_grant(&grant_cbor)?;
    let k_epoch_bytes = try_open_sealed_box(
        &identity.x25519_secret,
        &identity.mlkem_seed,
        &signed.grant.sealed_epoch_key,
    )
    .ok_or(EnrollmentError::NotSealedToThisDevice(
        "This grant was not sealed to this device",
    ))?;
    let k_epoch: [u8; 32] = k_epoch_bytes
        .try_into()
        .map_err(|_| EnrollmentError::MalformedKey("Invalid sealed epoch key"))?;
    let earlier = open_earlier_epoch_keys(
        &identity.x25519_secret,
        &identity.mlkem_seed,
        &signed.grant.earlier_epoch_keys,
    )
    .ok_or(EnrollmentError::NotSealedToThisDevice(
        "This grant's earlier keys were not sealed to this device",
    ))?;

    database.adopt_roster(&signed.grant.roster)?;
    let recovery_ed25519: [u8; 32] = signed
        .grant
        .recovery_ed25519_public
        .as_slice()
        .try_into()
        .map_err(|_| EnrollmentError::MalformedKey("Invalid recovery key"))?;
    let recovery_x25519: [u8; 32] = signed
        .grant
        .recovery_x25519_public
        .as_slice()
        .try_into()
        .map_err(|_| EnrollmentError::MalformedKey("Invalid recovery key"))?;
    let recovery_mlkem: [u8; MLKEM_PUBLIC_KEY_LEN] = signed
        .grant
        .recovery_mlkem_public
        .as_slice()
        .try_into()
        .map_err(|_| EnrollmentError::MalformedKey("Invalid recovery key"))?;
    let recovery_mldsa: [u8; MLDSA_PUBLIC_KEY_LEN] = signed
        .grant
        .recovery_mldsa_public
        .as_slice()
        .try_into()
        .map_err(|_| EnrollmentError::MalformedKey("Invalid recovery key"))?;
    database.set_recovery_public_keys(
        &recovery_ed25519,
        &recovery_x25519,
        &recovery_mlkem,
        &recovery_mldsa,
    )?;

    epoch_keys.store(signed.grant.key_epoch, &k_epoch)?;
    database.set_active_epoch(signed.grant.key_epoch)?;
    let source_cid = compute_cid(&grant_cbor);
    database.record_epoch_activation(signed.grant.key_epoch, &source_cid)?;
    store_earlier_epoch_keys(database, epoch_keys, &earlier, &source_cid)?;

    database.set_enrollment_request_status(request_id_hex, "completed")?;
    Ok(())
}

// ============================ Approving a peer ============================

/// The existing-device side of enrollment: after a human has compared
/// fingerprints and approved an incoming request, builds and publishes a
/// grant carrying the current roster and the active epoch key sealed to the
/// requester's hybrid public keys.
pub async fn approve_enrollment_request(
    database: &Database,
    identity: &DeviceIdentity,
    keys: &LocalKeys,
    request_id_hex: &str,
    transports: &[Arc<dyn SyncTransport>],
) -> EnrollmentResult<()> {
    let (
        requester_device_id,
        requester_ed25519,
        requester_x25519,
        requester_mlkem,
        requester_mldsa,
    ) = database.pending_incoming_request(request_id_hex)?;
    let requester_recipient = kem_recipient_from_bytes(&requester_x25519, &requester_mlkem)?;
    let requester_vk = hybrid_verifying_key_from_bytes(&requester_ed25519, &requester_mldsa)?;
    let requester_device_id_bytes =
        decode_id(&requester_device_id).map_err(DatabaseError::Corrupt)?;

    // The approved device must appear in its own grant's roster (and in
    // every roster snapshot this device hands out from now on), so trust
    // it locally before building the snapshot below.
    database.trust_device_keys(
        &requester_device_id_bytes,
        requester_vk.ed25519(),
        &requester_recipient.x25519_public,
        &requester_recipient.mlkem_public,
        requester_vk.mldsa_bytes(),
    )?;

    let roster = database.full_roster_snapshot()?;
    let (recovery_ed25519, recovery_x25519, recovery_mlkem, recovery_mldsa) = database
        .recovery_public_keys()?
        .ok_or(EnrollmentError::MissingRecoveryKeys)?;

    let grant = EnrollmentGrant {
        request_id: RequestId::from_bytes(
            decode_id(request_id_hex).map_err(EnrollmentError::MalformedId)?,
        ),
        approver_device_id: identity.device_id,
        signed_by_recovery: false,
        key_epoch: keys.key_epoch,
        sealed_epoch_key: ByteBuf::from(seal_to(&requester_recipient, &keys.k_epoch)?),
        roster,
        recovery_ed25519_public: ByteBuf::from(recovery_ed25519.to_vec()),
        recovery_x25519_public: ByteBuf::from(recovery_x25519.to_vec()),
        recovery_mlkem_public: ByteBuf::from(recovery_mlkem.to_vec()),
        recovery_mldsa_public: ByteBuf::from(recovery_mldsa.to_vec()),
        created_at_ms: now_ms(),
        earlier_epoch_keys: seal_earlier_epoch_keys(keys, &requester_recipient)?,
    };
    let signed = sign_enrollment_grant(&identity.hybrid_signing_key(), grant)?;
    let bytes = encode_signed_enrollment_grant(&signed)?;
    let cid = publish_control_object(database, transports, &bytes).await?;
    database.mark_control_object_seen(&cid, "enrollment_grant")?;

    database.set_enrollment_request_status(request_id_hex, "approved")?;
    Ok(())
}

// ============================ Rotation and revocation ============================

/// Rotates to a fresh epoch, sealing it to every currently active device
/// (optionally omitting one to revoke it) plus the recovery key. Every
/// other device picks this up on its next sweep via
/// [`run_enrollment_sweep`].
pub async fn rotate_epoch(
    database: &Database,
    identity: &DeviceIdentity,
    keys: &LocalKeys,
    epoch_keys: &dyn EpochKeyStore,
    transports: &[Arc<dyn SyncTransport>],
    revoke_device_id_hex: Option<&str>,
) -> EnrollmentResult<()> {
    // Keys loaded before another rotation landed would build the epoch that
    // rotation already created, under a different key.
    if database.active_epoch()? != keys.key_epoch {
        return Err(EnrollmentError::EpochChanged);
    }
    let (recovery_ed25519, recovery_x25519, recovery_mlkem, recovery_mldsa) = database
        .recovery_public_keys()?
        .ok_or(EnrollmentError::MissingRecoveryKeys)?;

    if let Some(hex) = revoke_device_id_hex {
        let device_id = decode_id(hex).map_err(EnrollmentError::MalformedId)?;
        database.revoke_device(&device_id)?;
    }

    // The published roster carries every device, including anyone just
    // revoked, so a device that missed this rotation still learns the
    // revocation explicitly the next time it applies this object. Only
    // the still-active subset receives a sealed stanza for the new key.
    let roster = database.full_roster_snapshot()?;
    let active_recipients: Vec<&RosterEntry> = roster
        .iter()
        .filter(|entry| entry.status == "active")
        .collect();

    let mut k_epoch = [0u8; 32];
    rand::Rng::fill_bytes(&mut threestrands_sync_envelope::os_rng(), &mut k_epoch);
    let next_epoch = keys.key_epoch + 1;

    let mut sealed_stanzas = Vec::with_capacity(active_recipients.len() + 1);
    for entry in &active_recipients {
        let recipient = roster_entry_recipient(entry)?;
        sealed_stanzas.push(ByteBuf::from(seal_to(&recipient, &k_epoch)?));
    }
    let recovery_recipient =
        threestrands_sync_envelope::KemRecipient::new(recovery_x25519, recovery_mlkem);
    sealed_stanzas.push(ByteBuf::from(seal_to(&recovery_recipient, &k_epoch)?));

    let rotation = KeyRotation {
        key_epoch: next_epoch,
        initiator_device_id: identity.device_id,
        roster,
        sealed_stanzas,
        recovery_ed25519_public: ByteBuf::from(recovery_ed25519.to_vec()),
        recovery_x25519_public: ByteBuf::from(recovery_x25519.to_vec()),
        recovery_mlkem_public: ByteBuf::from(recovery_mlkem.to_vec()),
        recovery_mldsa_public: ByteBuf::from(recovery_mldsa.to_vec()),
        created_at_ms: now_ms(),
    };
    // The link proves this rotation comes from a holder of the epoch it
    // replaces, which is what lets a recovering device follow the chain.
    let signed = sign_key_rotation(
        &identity.hybrid_signing_key(),
        rotation,
        RotationProof::Successor {
            previous_k_epoch: &keys.k_epoch,
        },
    )?;
    let bytes = encode_signed_key_rotation(&signed)?;
    let cid = publish_control_object(database, transports, &bytes).await?;
    database.mark_control_object_seen(&cid, "key_rotation")?;

    epoch_keys.store(next_epoch, &k_epoch)?;
    database.advance_active_epoch(next_epoch)?;
    database.record_epoch_activation(next_epoch, &cid)?;
    Ok(())
}

// ============================ Recovery-phrase import ============================

/// A rotation a recovery-phrase join found: it verifies against its own
/// initiator, names the phrase's recovery keys, and opens with the recovery
/// secret. None of that makes it trustworthy — anyone who can write to the
/// connector can make one — until [`select_recovery_chain`] links it to the
/// recovery-anchored genesis.
pub(super) struct RecoveryCandidate {
    pub(super) signed: SignedKeyRotation,
    pub(super) cid: String,
    pub(super) k_epoch: [u8; 32],
}

/// Picks the group's chain of rotations out of everything a recovery join
/// found, by epoch:
///
/// - **Epoch 0:** the one rotation whose recovery anchor verifies under
///   the phrase-derived Ed25519 key. None is [`EnrollmentError::NoRecoverableRotation`];
///   more than one is [`EnrollmentError::AmbiguousRecoveryGroup`].
/// - **Epoch n + 1:** any rotation whose epoch link verifies under the key
///   of a rotation accepted at epoch n. Only a member holding `K_n` can
///   make one, so a rotation planted by someone who can only write to the
///   connector never links.
/// - **Several at one epoch** happen when two members rotate at once. The
///   chain is the longest one these links form, so a rotation the chain
///   continues from wins over a dead end. At the tip, the rotation with the
///   greater content address wins: that is the one whose initiator rotates
///   again to settle the collision (see
///   [`Database::must_rotate_after_collision`]), so the chain continues from
///   it. A rotation whose link verifies under more than one parent (only
///   possible when two parents share a key) follows the parent with the
///   greater content address.
///
/// Returns the chain from epoch 0 to its tip. Linking stops at the first
/// epoch with no linked rotation.
pub(super) fn select_recovery_chain(
    recovery_vk: &HybridVerifyingKey,
    mut candidates: std::collections::BTreeMap<u32, Vec<RecoveryCandidate>>,
) -> EnrollmentResult<Vec<RecoveryCandidate>> {
    let mut anchored: Vec<RecoveryCandidate> = candidates
        .remove(&0)
        .unwrap_or_default()
        .into_iter()
        .filter(|candidate| verify_rotation_anchor(recovery_vk, &candidate.signed).is_ok())
        .collect();
    let genesis = match anchored.len() {
        0 => return Err(EnrollmentError::NoRecoverableRotation),
        1 => anchored.remove(0),
        _ => return Err(EnrollmentError::AmbiguousRecoveryGroup),
    };

    // Each layer holds the rotations linked at one epoch, with the index of
    // the rotation they link to in the layer before.
    let mut layers: Vec<Vec<(RecoveryCandidate, usize)>> = vec![vec![(genesis, 0)]];
    for epoch in 1..=u32::MAX {
        let Some(at_epoch) = candidates.remove(&epoch) else {
            break;
        };
        let previous = layers.last().expect("the genesis layer is always present");
        let layer: Vec<(RecoveryCandidate, usize)> = at_epoch
            .into_iter()
            .filter_map(|candidate| {
                let parent = previous
                    .iter()
                    .enumerate()
                    .filter(|(_, (parent, _))| {
                        verify_rotation_link(&parent.k_epoch, &candidate.signed).is_ok()
                    })
                    .max_by(|(_, (a, _)), (_, (b, _))| a.cid.cmp(&b.cid))
                    .map(|(index, _)| index)?;
                Some((candidate, parent))
            })
            .collect();
        if layer.is_empty() {
            break;
        }
        layers.push(layer);
    }

    let mut chain = Vec::with_capacity(layers.len());
    let mut index = layers
        .last()
        .expect("the genesis layer is always present")
        .iter()
        .enumerate()
        .max_by(|(_, (a, _)), (_, (b, _))| a.cid.cmp(&b.cid))
        .map(|(index, _)| index)
        .expect("every layer holds at least one rotation");
    while let Some(mut layer) = layers.pop() {
        let (candidate, parent) = layer.swap_remove(index);
        chain.push(candidate);
        index = parent;
    }
    chain.reverse();
    Ok(chain)
}

/// Joins an existing sync space using only a recovery phrase — no peer
/// device needs to be online.
///
/// The recovery public keys travel in cleartext in every rotation, so a
/// rotation that opens with the phrase-derived recovery secret could have
/// been sealed by anyone who can write to the connector. Trust comes from
/// the chain instead (see [`select_recovery_chain`]): a genesis anchored by
/// the phrase's recovery Ed25519 key, then rotations each linked by a
/// holder of the epoch before. Rotations naming recovery keys other than
/// the phrase's are ignored, and the keys this device stores are always
/// the phrase-derived ones.
///
/// It keeps every chained epoch's key, which is what lets this device open
/// history sealed before the latest rotation, and adopts the roster and
/// active epoch of the chain's tip.
pub async fn join_with_recovery_phrase(
    database: &Database,
    identity: &DeviceIdentity,
    epoch_keys: &dyn EpochKeyStore,
    phrase: &str,
    transports: &[Arc<dyn SyncTransport>],
) -> EnrollmentResult<()> {
    require_not_started(database)?;
    refuse_legacy_space(transports).await?;
    database.set_beta_features_enabled(true)?;
    let seed = recovery_seed_from_phrase(phrase).map_err(EnrollmentError::InvalidRecoveryPhrase)?;
    let recovery_secret = recovery_x25519_secret(&seed);
    let recovery_secret_bytes = recovery_secret.to_bytes();
    let recovery_mlkem_seed_bytes = recovery_mlkem_seed(&seed);
    let recovery_mldsa_seed_bytes = recovery_mldsa_seed(&seed);
    let recovery_x25519_public = X25519PublicKey::from(&recovery_secret).to_bytes();
    let recovery_mlkem_public = mlkem_encapsulation_key_from_seed(&recovery_mlkem_seed_bytes);
    let recovery_mldsa_public = mldsa_verifying_key_from_seed(&recovery_mldsa_seed_bytes);
    let recovery_signing_key = recovery_hybrid_signing_key(&seed);
    let recovery_vk = recovery_signing_key.verifying_key();
    let recovery_ed25519_public = recovery_vk.ed25519();

    let mut candidates: std::collections::BTreeMap<u32, Vec<RecoveryCandidate>> =
        std::collections::BTreeMap::new();
    for transport in transports {
        let mut cursor: Option<String> = None;
        loop {
            let Some(page) = transport.scan(cursor.as_deref()).await? else {
                break;
            };
            for locator in &page.objects {
                let Ok(bytes) = transport.get_object(&locator.cid).await else {
                    continue;
                };
                let Some(signed) = decode_self_consistent_rotation(&bytes) else {
                    continue;
                };
                if signed.rotation.recovery_ed25519_public.as_slice()
                    != recovery_ed25519_public.as_bytes()
                    || signed.rotation.recovery_x25519_public.as_slice() != recovery_x25519_public
                    || signed.rotation.recovery_mlkem_public.as_slice() != recovery_mlkem_public
                    || signed.rotation.recovery_mldsa_public.as_slice() != recovery_mldsa_public
                {
                    continue;
                }
                let Some(k_epoch_bytes) =
                    signed.rotation.sealed_stanzas.iter().find_map(|stanza| {
                        try_open_sealed_box(
                            &recovery_secret_bytes,
                            &recovery_mlkem_seed_bytes,
                            stanza,
                        )
                    })
                else {
                    continue;
                };
                let Ok(k_epoch): Result<[u8; 32], _> = k_epoch_bytes.try_into() else {
                    continue;
                };
                let at_epoch = candidates.entry(signed.rotation.key_epoch).or_default();
                if at_epoch
                    .iter()
                    .any(|candidate| candidate.cid == locator.cid.0)
                {
                    continue; // the same object on another connector
                }
                at_epoch.push(RecoveryCandidate {
                    signed,
                    cid: locator.cid.0.clone(),
                    k_epoch,
                });
            }
            cursor = page.next_cursor;
            if cursor.is_none() {
                break;
            }
        }
    }
    let newest_found = candidates.keys().next_back().copied();
    let found_every_epoch = newest_found
        .is_some_and(|newest| (0..=newest).all(|epoch| candidates.contains_key(&epoch)));
    let chain = select_recovery_chain(&recovery_vk, candidates)?;
    let tip = chain.last().expect("a selected chain is never empty");
    let tip_epoch = tip.signed.rotation.key_epoch;
    let tip_key = tip.k_epoch;
    // Joining without every epoch's key is permanent: the missing epoch's
    // rotation was sealed only to the members of the time and the recovery
    // key, and this device won't keep the phrase. Epochs are consecutive,
    // and every device's head names the epoch it's on, so a rotation that
    // hasn't reached this connector yet shows up as an epoch no rotation
    // was found for below a newer one, or as a newer epoch in use than the
    // chain reaches. Either way, wait rather than join incomplete. A
    // rotation right after the tip that doesn't link is not a gap: it is
    // ignored, since only the chain is trusted.
    let newest_in_use = newest_epoch_in_heads(transports, &tip.signed.rotation.roster).await;
    if !found_every_epoch || newest_in_use > tip_epoch {
        return Err(EnrollmentError::RecoveryIncomplete);
    }

    database.adopt_roster(&tip.signed.rotation.roster)?;
    database.set_recovery_public_keys(
        &recovery_ed25519_public.to_bytes(),
        &recovery_x25519_public,
        &recovery_mlkem_public,
        &recovery_mldsa_public,
    )?;
    // Trust ourselves alongside the recovered roster — a fresh device
    // recovering has no prior self-entry there.
    let self_x25519_public = x25519_public_bytes(&identity.x25519_secret);
    database.trust_device_keys(
        identity.device_id.as_bytes(),
        &identity.verifying_key,
        &self_x25519_public,
        &identity.mlkem_public,
        &identity.mldsa_public,
    )?;
    for link in &chain {
        epoch_keys.store(link.signed.rotation.key_epoch, &link.k_epoch)?;
        database.record_epoch_activation(link.signed.rotation.key_epoch, &link.cid)?;
    }
    database.set_active_epoch(tip_epoch)?;

    // Broadcast our own membership so every other device (which has no
    // pending request matching this — nothing asked it to expect us) learns
    // about and trusts us too. Signed by the recovery key, not a peer, so
    // every device that already knows the recovery public key applies it
    // immediately — see `apply_incoming_grant`.
    let self_recipient =
        threestrands_sync_envelope::KemRecipient::new(self_x25519_public, identity.mlkem_public);
    let announcement = EnrollmentGrant {
        request_id: RequestId::from_bytes(random_id()),
        approver_device_id: identity.device_id,
        signed_by_recovery: true,
        key_epoch: tip_epoch,
        sealed_epoch_key: ByteBuf::from(seal_to(&self_recipient, &tip_key)?),
        roster: database.full_roster_snapshot()?,
        recovery_ed25519_public: ByteBuf::from(recovery_ed25519_public.to_bytes().to_vec()),
        recovery_x25519_public: ByteBuf::from(recovery_x25519_public.to_vec()),
        recovery_mlkem_public: ByteBuf::from(recovery_mlkem_public.to_vec()),
        recovery_mldsa_public: ByteBuf::from(recovery_mldsa_public.to_vec()),
        created_at_ms: now_ms(),
        earlier_epoch_keys: vec![],
    };
    database.ensure_protocol_marker_object()?;
    let signed_announcement = sign_enrollment_grant(&recovery_signing_key, announcement)?;
    let announcement_bytes = encode_signed_enrollment_grant(&signed_announcement)?;
    let announcement_cid =
        publish_control_object(database, transports, &announcement_bytes).await?;
    database.mark_control_object_seen(&announcement_cid, "enrollment_grant")?;
    Ok(())
}

pub(super) fn require_not_started(database: &Database) -> EnrollmentResult<()> {
    if !matches!(database.enrollment_status()?, EnrollmentStatus::NotStarted) {
        return Err(EnrollmentError::AlreadyEnrolled);
    }
    Ok(())
}
