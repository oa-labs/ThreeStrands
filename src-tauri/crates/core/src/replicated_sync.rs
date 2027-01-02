//! The replicated-sync engine: keys, transports, and the push/pull cycle
//! that replicates this device's replica state (`sync_state.rs`) with its
//! peers'.
//!
//! Each device keeps one sealed, encrypted snapshot of its whole replica
//! on every connector and a signed head pointing at it. A push seals a new
//! snapshot when the replica changed, delivers it, points each connector's
//! head at it once that connector has all of it, and deletes the previous
//! snapshot there. A pull merges each peer's latest snapshot that is newer
//! than the one last merged from it, then materializes whatever changed.
//! There is no log to replay, walk, or compact: a device offline for any
//! length of time just merges its peers' current states.
//!
//! Entirely inert unless [`Database::replicated_sync_active`] is true (the
//! Settings beta toggle, or the `THREESTRANDS_REPLICATED_SYNC` environment
//! override). Mutation commands in `commands/` reach the replica through
//! `Database::record_local_entity_write` and
//! `Database::record_local_entity_deletion` in `sync_projection.rs`.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

#[cfg(test)]
use crate::db::replicated_sync::ensure_space_and_device;
use crate::keychain::{self, KeychainDomain};
use chrono::Utc;
use rand::Rng;
#[cfg(test)]
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use threestrands_sync_core::{EntityType, ENTITY_EXISTENCE_FIELD};
use threestrands_sync_envelope::limits::{
    MLDSA_PUBLIC_KEY_LEN, MLDSA_SEED_LEN, MLKEM_PUBLIC_KEY_LEN, MLKEM_SEED_LEN,
};
use threestrands_sync_envelope::os_rng;
use threestrands_sync_envelope::{
    compute_cid, generate_mldsa_seed, generate_mlkem_seed, message_key_epoch,
    mldsa_verifying_key_from_seed, mlkem_encapsulation_key_from_seed, open_snapshot, seal_snapshot,
    sign_device_head, verify_device_head, DeviceHead, DeviceId as EnvelopeDeviceId,
    HybridSigningKey, HybridVerifyingKey, ObjectKind, OpenParams, SealParams, SignedDeviceHead,
    SigningKey, VerifyingKey,
};
use threestrands_sync_transport::{
    Cid as TransportCid, HeadLocator, SyncTransport, TransportError, TransportHealth,
    TransportInstanceId,
};

use crate::{
    backoff::retry_at,
    db::{Database, DbResult},
    error::{AppError, AppResult},
    error_text::display,
    s3_transport::{S3Config, S3Credentials, S3ProbeReport, S3Transport},
    sync_connectors::{
        is_known_kind, Connector, ConnectorCredentials, ConnectorTarget, FolderConfig,
        TransportConfig, TransportSecrets, S3_KIND,
    },
};

/// The single local sync space Phase 2 supports. Multiple concurrent spaces
/// are not a product concept yet; this is simply a stable primary key.
pub const SPACE_ID: &str = "default";

/// Whether the replicated-sync engine is active. Disabled by default so this
/// entire phase ships inert; set `THREESTRANDS_REPLICATED_SYNC=1` (or any
/// other non-empty value other than `0`/`false`) to exercise it.
pub fn enabled() -> bool {
    parse_flag(
        std::env::var("THREESTRANDS_REPLICATED_SYNC")
            .ok()
            .as_deref(),
    )
}

fn parse_flag(value: Option<&str>) -> bool {
    match value.map(str::trim) {
        None | Some("") => false,
        Some(value) => !value.eq_ignore_ascii_case("0") && !value.eq_ignore_ascii_case("false"),
    }
}

impl Database {
    /// Whether replicated sync is active for this device: the hard
    /// `THREESTRANDS_REPLICATED_SYNC` env-var override (dev/CI), or the
    /// persisted "Enable replicated sync" Settings toggle a user turned on
    /// themselves. Reuses `sync_spaces.enabled`, which every earlier phase
    /// reserved for exactly this without ever wiring it up.
    pub fn replicated_sync_active(&self) -> DbResult<bool> {
        Ok(enabled() || self.beta_features_enabled()?)
    }
}

/// The outcome of checking whether a resolved, validated entity is ready to
/// materialize into application tables. Mirrors the plan's projection
/// contract: "Materialize parent entities before dependent entities... A
/// calendar selection that arrives before its calendar account remains
/// pending and is retried after the account materializes." Reuses the exact
/// same dependency check `sync_projection::upsert_synced_calendar_selection`
/// performs. Used by `materialize_one_entity`
/// while projecting a merged peer snapshot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProjectionReadiness {
    Ready,
    Pending { reason: String },
}

/// One entity a pull projected into the application tables during a sync
/// cycle: the entity itself, plus its parent note for note attachments,
/// whose own id names a file rather than the note the views refresh.
/// Returned by [`Database::materialize_touched_entities`] so a sync cycle
/// can tell the frontend exactly which notes and tasks a peer changed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectedEntity {
    pub entity_type: EntityType,
    pub entity_id: String,
    pub note_id: Option<String>,
}

/// One candidate value still in a field's frontier — a write from some
/// device that has not (yet) been superseded.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FrontierConflictCandidate {
    pub operation_id: String,
    pub device_id: String,
    pub value: Option<Value>,
}

/// One field whose frontier currently has more than one member: a genuine
/// concurrent write, not arrival-order noise. The conflict review UI works
/// over exactly these — see [`Database::list_frontier_conflicts`] and
/// [`Database::resolve_frontier_conflict`].
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FrontierConflict {
    pub entity_type: String,
    pub entity_id: String,
    pub field: String,
    pub candidates: Vec<FrontierConflictCandidate>,
}

impl Database {
    /// Enqueues `entity_id` as a creation if the graph has no operation for
    /// it yet; a no-op otherwise. `record_replicated_write` already treats
    /// "no prior operation" as creation and writes `_entity=true` plus
    /// every field in `payload`, so this is just that call guarded by the
    /// existence check.
    fn reconcile_one_entity(
        &self,
        entity_type: EntityType,
        entity_id: &str,
        payload: Value,
    ) -> Result<bool, String> {
        if self.entity_recorded(entity_type, entity_id)? {
            return Ok(false);
        }
        let fields: BTreeSet<String> = payload
            .as_object()
            .map(|object| object.keys().cloned().collect())
            .unwrap_or_default();
        match self.record_replicated_write(entity_type, entity_id, &fields, &payload) {
            Ok(()) => Ok(true),
            Err(crate::db::DatabaseError::Validation(reason)) => {
                log::warn!(
                    target: "replicated_sync",
                    "skipping backlog reconciliation for {} {}: {reason}",
                    entity_type.as_str(),
                    entity_id
                );
                Ok(false)
            }
            Err(error) => Err(error.into()),
        }
    }

    /// Repairs the one durability gap `record_replicated_write` leaves open:
    /// a mutation command's app-table write (`create_task`, `create_snippet`,
    /// ...) and its enqueue call remain two separate statements — so every
    /// existing mutation call site can keep calling them exactly as before —
    /// which means a crash in the narrow window between them would silently
    /// leave that one entity permanently un-enqueued, since nothing else
    /// ever retries a "local row exists, graph never heard about it" gap.
    ///
    /// This sweep closes it: enumerate every local entity and enqueue
    /// any one the graph has never seen. A no-op for anything already
    /// recorded, so it is safe and cheap to run on every sync cycle, not
    /// just at startup — `ReplicatedSync::sync_once` does exactly that.
    /// Portable preferences are intentionally not covered here: their
    /// readable snapshot and replica write commit in one transaction (see
    /// `update_synced_preferences`), so there is no gap to reconcile.
    ///
    /// Does not check [`enabled`] itself — like `record_replicated_write`,
    /// that is the caller's job (`ReplicatedSync::sync_once` already gates
    /// on it), so this stays directly callable from a test without an
    /// environment variable to fiddle with.
    pub fn reconcile_replicated_sync_backlog(&self) -> Result<usize, String> {
        let mut repaired = 0usize;
        if self.outbox()?.iter().any(|o| o.schedule.is_some()) {
            if let Ok(owner) = crate::scheduled_send::keychain_identity(false) {
                self.refresh_schedule_reports(&owner, chrono::Utc::now().timestamp_millis())?;
            }
        }
        for task in self.list_tasks(None, None)? {
            if self.reconcile_one_entity(
                EntityType::Task,
                &task.id,
                serde_json::to_value(&task).map_err(display)?,
            )? {
                repaired += 1;
            }
        }
        for goal in self.list_goals(None)? {
            if self.reconcile_one_entity(
                EntityType::Goal,
                &goal.id,
                serde_json::to_value(&goal).map_err(display)?,
            )? {
                repaired += 1;
            }
        }
        let library = self.signature_library()?;
        for item in library.signatures {
            if self.reconcile_one_entity(
                EntityType::Signature,
                &item.id,
                crate::signatures::signature_sync_payload(&item)?,
            )? {
                repaired += 1;
            }
        }
        for item in library.defaults {
            if self.reconcile_one_entity(
                EntityType::SignatureDefaults,
                &item.id,
                serde_json::to_value(&item).map_err(display)?,
            )? {
                repaired += 1;
            }
        }
        for snippet in self.list_snippets()? {
            let payload = serde_json::to_value(&snippet).map_err(display)?;
            if let Err(reason) = EntityType::Snippet.validate_payload(&payload) {
                log::warn!(
                    target: "replicated_sync",
                    "skipping legacy snippet {} during backlog reconciliation: {reason}",
                    snippet.id
                );
                continue;
            }
            if self.reconcile_one_entity(EntityType::Snippet, &snippet.id, payload)? {
                repaired += 1;
            }
        }
        self.publish_dirty_notes()?;
        for (id, payload) in self.note_sync_payloads()? {
            if self.reconcile_one_entity(EntityType::Note, &id, payload)? {
                repaired += 1;
            }
        }
        for (id, payload) in self.note_attachment_sync_payloads()? {
            if self.reconcile_one_entity(EntityType::NoteAttachment, &id, payload)? {
                repaired += 1;
            }
        }
        for (id, payload) in self.task_attachment_sync_payloads()? {
            if self.reconcile_one_entity(EntityType::TaskAttachment, &id, payload)? {
                repaired += 1;
            }
        }
        for contact in self.list_saved_contact_profiles()? {
            repaired += usize::from(
                self.reconcile_one_entity(
                    EntityType::Contact,
                    &contact.id,
                    serde_json::to_value(crate::models::ContactRecord::from(&contact))
                        .map_err(display)?,
                )?,
            );
        }
        for id in self.list_contact_group_ids()? {
            if let Some(record) = self.contact_group_record(&id)? {
                repaired += usize::from(self.reconcile_one_entity(
                    EntityType::ContactGroup,
                    &id,
                    record,
                )?);
            }
        }
        for split in self.list_split_inboxes()? {
            if self.reconcile_one_entity(
                EntityType::SplitInbox,
                &split.id,
                serde_json::to_value(&split).map_err(display)?,
            )? {
                repaired += 1;
            }
        }
        self.publish_dirty_snoozes()?;
        for record in self.list_snooze_records(None)? {
            if self.reconcile_one_entity(
                EntityType::ConversationSnooze,
                &record.id,
                json!({"schedule": record}),
            )? {
                repaired += 1;
            }
        }
        self.publish_dirty_offered_holds()?;
        for record in self.list_offered_hold_records()? {
            if self.reconcile_one_entity(
                EntityType::OfferedTimeHold,
                &record.id,
                json!({"hold": record}),
            )? {
                repaired += 1;
            }
        }
        for rule in self.list_sender_rules()? {
            if self.reconcile_one_entity(EntityType::SenderRule, &rule.id, rule.sync_payload())? {
                repaired += 1;
            }
        }
        for record in self.list_sender_confirmations()? {
            if self.reconcile_one_entity(
                EntityType::SenderConfirmation,
                &record.id,
                json!({"pattern": record}),
            )? {
                repaired += 1;
            }
        }
        for account in self.list_accounts()? {
            let payload = json!({
                "email": account.email,
                "displayName": account.display_name,
                "nickname": account.nickname,
                "color": account.color,
                "provider": self.replicated_mail_provider(&account)?,
                "sortOrder": account.sort_order,
            });
            if self.reconcile_one_entity(
                EntityType::MailAccount,
                &account.email.to_ascii_lowercase(),
                payload,
            )? {
                repaired += 1;
            }
        }
        for account in self.list_calendar_accounts()? {
            let email = account.email.to_ascii_lowercase();
            if self.reconcile_one_entity(
                EntityType::CalendarAccount,
                &email,
                json!({ "email": account.email, "sortOrder": account.sort_order, "provider": account.provider }),
            )? {
                repaired += 1;
            }
            if self.calendar_selection(&account.email)?.is_some()
                || self
                    .availability_calendar_selection(&account.email)?
                    .is_some()
            {
                let payload = self.calendar_selection_payload(&account.email)?;
                if self.reconcile_one_entity(EntityType::CalendarSelection, &email, payload)? {
                    repaired += 1;
                }
            }
        }
        // An untouched installation default is not a choice this device
        // made. Seeding it would assert a concurrent write the moment a fresh
        // device joins, conflicting with whatever the space already agreed
        // on. An explicit choice — including switching back
        // to unlimited — is recorded by the `set_retention_days` command.
        if let Some(days) = self.chosen_retention_days()? {
            if self.reconcile_one_entity(EntityType::Retention, "mail", json!({ "days": days }))? {
                repaired += 1;
            }
        }
        Ok(repaired)
    }

    /// True while the calling thread is applying an already-authenticated
    /// remote (or conflict-resolution) operation. A shared materializer
    /// checks this before calling [`Self::record_replicated_write`] /
    /// [`Self::record_replicated_deletion`] so projecting a remote write
    /// never re-enqueues it as a new local write — the echo-prevention the
    /// plan calls for. Other threads are unaffected, so a local edit made
    /// while a projection runs is still recorded.
    pub fn is_projecting_remote_operation(&self) -> bool {
        projecting_threads(self).contains_key(&std::thread::current().id())
    }

    /// Runs `work` with remote-projection suppression engaged for the
    /// calling thread. `work` is synchronous, so the projection cannot hop
    /// threads. Always restores the previous state afterward, including
    /// when `work` returns an error or panics.
    /// Wraps `materialize_touched_entities`'s projection of a merged snapshot.
    pub fn with_remote_projection<R, E>(
        &self,
        work: impl FnOnce() -> Result<R, E>,
    ) -> Result<R, E> {
        struct Projection<'a> {
            database: &'a Database,
            thread: std::thread::ThreadId,
        }
        impl Drop for Projection<'_> {
            fn drop(&mut self) {
                let mut threads = projecting_threads(self.database);
                if let Some(depth) = threads.get_mut(&self.thread) {
                    *depth -= 1;
                    if *depth == 0 {
                        threads.remove(&self.thread);
                    }
                }
            }
        }
        let thread = std::thread::current().id();
        *projecting_threads(self).entry(thread).or_insert(0) += 1;
        let _projection = Projection {
            database: self,
            thread,
        };
        work()
    }

    /// Validates a fully resolved entity payload and checks any known
    /// materialization dependency, without writing anything. Called before
    /// invoking the real per-entity upsert, and retried later on
    /// [`ProjectionReadiness::Pending`] rather than treating a
    /// not-yet-materialized dependency as an error.
    pub fn check_projection_readiness(
        &self,
        entity_type: EntityType,
        payload: &Value,
    ) -> Result<ProjectionReadiness, String> {
        entity_type.validate_payload(payload)?;
        if entity_type == EntityType::CalendarSelection {
            let account_id = payload
                .get("accountId")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let known = self
                .list_calendar_accounts()?
                .iter()
                .any(|account| account.email == account_id);
            if !known {
                return Ok(ProjectionReadiness::Pending {
                    reason: format!("calendar account {account_id} has not materialized yet"),
                });
            }
        }
        Ok(ProjectionReadiness::Ready)
    }
}

pub fn random_id() -> [u8; 16] {
    let mut bytes = [0u8; 16];
    os_rng().fill_bytes(&mut bytes);
    bytes
}

pub fn encode_id(bytes: &[u8; 16]) -> String {
    hex_encode(bytes)
}

pub fn decode_id(hex: &str) -> Result<[u8; 16], String> {
    let bytes = hex_decode(hex)?;
    bytes
        .try_into()
        .map_err(|_| "Invalid replicated-sync identifier".to_string())
}

pub use hex::encode as hex_encode;

pub fn hex_decode(hex: &str) -> Result<Vec<u8>, String> {
    hex::decode(hex).map_err(|_| "Invalid replicated-sync hex value".to_string())
}

// ============================== Key material ==============================

const SIGNING_KEY_ENTRY: &str = "device-signing-key";
const X25519_KEY_ENTRY: &str = "device-x25519-key";
const MLKEM_KEY_ENTRY: &str = "device-mlkem-seed";
const MLDSA_KEY_ENTRY: &str = "device-mldsa-seed";

fn epoch_key_entry(key_epoch: u32) -> String {
    format!("epoch-key-{key_epoch}")
}

/// The minimal single-device key material push/pull need to seal and open
/// messages for real: a hybrid Ed25519 + ML-DSA-65 device signing key, the
/// active epoch's symmetric key, and every earlier epoch's key this device
/// holds, all kept in the OS keychain. Snapshots are sealed only under the
/// active epoch; earlier keys exist to open history sealed before a rotation.
/// The X25519 and ML-KEM device keys stay on [`DeviceIdentity`] — only
/// enrollment/rotation sealed-box handling needs them, not ordinary push/pull.
pub struct LocalKeys {
    pub signing_key: HybridSigningKey,
    pub k_epoch: [u8; 32],
    pub key_epoch: u32,
    pub earlier_epoch_keys: BTreeMap<u32, [u8; 32]>,
    pub device_id: EnvelopeDeviceId,
    pub sync_space_id: Vec<u8>,
}

impl LocalKeys {
    /// The key for `key_epoch`, whether active or earlier, or `None` if this
    /// device never received it.
    pub fn epoch_key(&self, key_epoch: u32) -> Option<&[u8; 32]> {
        if key_epoch == self.key_epoch {
            Some(&self.k_epoch)
        } else {
            self.earlier_epoch_keys.get(&key_epoch)
        }
    }
}

/// This device's identity — always available once replicated sync is turned
/// on, regardless of enrollment state. Enough to sign and publish an
/// enrollment request/grant/rotation object; not enough to seal or open an
/// ordinary snapshot, which additionally needs an active epoch key (see
/// [`Database::local_replicated_keys`]).
pub struct DeviceIdentity {
    pub signing_key: SigningKey,
    pub verifying_key: VerifyingKey,
    pub mldsa_seed: [u8; MLDSA_SEED_LEN],
    pub mldsa_public: [u8; MLDSA_PUBLIC_KEY_LEN],
    pub x25519_secret: [u8; 32],
    pub mlkem_seed: [u8; MLKEM_SEED_LEN],
    pub mlkem_public: [u8; MLKEM_PUBLIC_KEY_LEN],
    pub device_id: EnvelopeDeviceId,
    pub sync_space_id: Vec<u8>,
}

impl DeviceIdentity {
    pub fn hybrid_signing_key(&self) -> HybridSigningKey {
        HybridSigningKey::from_parts(self.signing_key.clone(), self.mldsa_seed)
    }

    pub fn hybrid_verifying_key(&self) -> HybridVerifyingKey {
        HybridVerifyingKey::from_parts(self.verifying_key, self.mldsa_public)
            .expect("device identity ML-DSA public key is derived from its seed")
    }
}

impl Database {
    /// Loads (provisioning on first use) this device's signing, ML-DSA-65,
    /// X25519, and ML-KEM-768 keys and trusts them for itself. Touches the OS
    /// keychain — never call this from a test.
    pub fn local_device_identity(&self) -> Result<DeviceIdentity, String> {
        let device_id = self.local_sync_device_id()?;
        let signing_key = load_or_create_signing_key()?;
        let mldsa_seed = load_or_create_device_mldsa_seed()?;
        let x25519_secret = load_or_create_device_x25519_secret()?;
        let mlkem_seed = load_or_create_device_mlkem_seed()?;
        let verifying_key = signing_key.verifying_key();
        let mldsa_public = mldsa_public_bytes(&mldsa_seed);
        let x25519_public = x25519_public_bytes(&x25519_secret);
        let mlkem_public = mlkem_public_bytes(&mlkem_seed);
        self.trust_device_keys(
            &device_id,
            &verifying_key,
            &x25519_public,
            &mlkem_public,
            &mldsa_public,
        )?;
        self.ensure_self_device_name(&encode_id(&device_id))?;
        Ok(DeviceIdentity {
            verifying_key,
            signing_key,
            mldsa_seed,
            mldsa_public,
            x25519_secret,
            mlkem_seed,
            mlkem_public,
            device_id: EnvelopeDeviceId::from_bytes(device_id),
            sync_space_id: SPACE_ID.as_bytes().to_vec(),
        })
    }

    #[cfg(target_os = "android")]
    pub fn require_mobile_sync_keys(&self) -> Result<(), String> {
        for name in [
            SIGNING_KEY_ENTRY,
            MLDSA_KEY_ENTRY,
            X25519_KEY_ENTRY,
            MLKEM_KEY_ENTRY,
        ] {
            if keychain::get(KeychainDomain::ReplicatedSync, name)?.is_none() {
                return Err("Device key is missing".into());
            }
        }
        let _ = self.local_replicated_keys()?;
        Ok(())
    }

    /// Loads this device's full replicated-sync key material, additionally
    /// requiring that enrollment has already supplied an epoch key for the
    /// sync space's current `active_epoch` — see `enrollment.rs`. Returns an
    /// error (not a panic or a silently generated fresh epoch) if this
    /// device has not completed enrollment yet; callers treat that as "skip
    /// push/pull this cycle," not a hard failure.
    pub fn local_replicated_keys(&self) -> Result<LocalKeys, String> {
        let identity = self.local_device_identity()?;
        let active_epoch = self.active_epoch()?;
        let k_epoch = load_epoch_key(active_epoch)?.ok_or_else(|| {
            "This device has not completed replicated-sync enrollment yet".to_string()
        })?;
        let earlier_epochs = self.epochs_before(active_epoch)?;
        let mut earlier_epoch_keys = BTreeMap::new();
        for key_epoch in earlier_epochs {
            if let Some(key) = load_epoch_key(key_epoch)? {
                earlier_epoch_keys.insert(key_epoch, key);
            }
        }
        Ok(LocalKeys {
            signing_key: identity.hybrid_signing_key(),
            k_epoch,
            key_epoch: active_epoch,
            earlier_epoch_keys,
            device_id: identity.device_id,
            sync_space_id: identity.sync_space_id,
        })
    }
}

fn load_or_create_signing_key() -> Result<SigningKey, String> {
    match keychain::get(KeychainDomain::ReplicatedSync, SIGNING_KEY_ENTRY)? {
        Some(hex) => {
            let bytes: [u8; 32] = hex_decode(&hex)?
                .try_into()
                .map_err(|_| "Stored device signing key is invalid".to_string())?;
            Ok(SigningKey::from_bytes(&bytes))
        }
        None => {
            let mut seed = [0u8; 32];
            os_rng().fill_bytes(&mut seed);
            keychain::set(
                KeychainDomain::ReplicatedSync,
                SIGNING_KEY_ENTRY,
                &hex_encode(&seed),
            )?;
            Ok(SigningKey::from_bytes(&seed))
        }
    }
}

pub fn x25519_public_bytes(secret: &[u8; 32]) -> [u8; 32] {
    threestrands_sync_envelope::X25519PublicKey::from(
        &threestrands_sync_envelope::X25519StaticSecret::from(*secret),
    )
    .to_bytes()
}

fn load_or_create_device_x25519_secret() -> Result<[u8; 32], String> {
    match keychain::get(KeychainDomain::ReplicatedSync, X25519_KEY_ENTRY)? {
        Some(hex) => hex_decode(&hex)?
            .try_into()
            .map_err(|_| "Stored device X25519 key is invalid".to_string()),
        None => {
            let mut secret = [0u8; 32];
            os_rng().fill_bytes(&mut secret);
            keychain::set(
                KeychainDomain::ReplicatedSync,
                X25519_KEY_ENTRY,
                &hex_encode(&secret),
            )?;
            Ok(secret)
        }
    }
}

pub fn mlkem_public_bytes(seed: &[u8; MLKEM_SEED_LEN]) -> [u8; MLKEM_PUBLIC_KEY_LEN] {
    mlkem_encapsulation_key_from_seed(seed)
}

fn load_or_create_device_mlkem_seed() -> Result<[u8; MLKEM_SEED_LEN], String> {
    match keychain::get(KeychainDomain::ReplicatedSync, MLKEM_KEY_ENTRY)? {
        Some(hex) => hex_decode(&hex)?
            .try_into()
            .map_err(|_| "Stored device ML-KEM seed is invalid".to_string()),
        None => {
            let seed = generate_mlkem_seed();
            keychain::set(
                KeychainDomain::ReplicatedSync,
                MLKEM_KEY_ENTRY,
                &hex_encode(&seed),
            )?;
            Ok(seed)
        }
    }
}

pub fn mldsa_public_bytes(seed: &[u8; MLDSA_SEED_LEN]) -> [u8; MLDSA_PUBLIC_KEY_LEN] {
    mldsa_verifying_key_from_seed(seed)
}

fn load_or_create_device_mldsa_seed() -> Result<[u8; MLDSA_SEED_LEN], String> {
    match keychain::get(KeychainDomain::ReplicatedSync, MLDSA_KEY_ENTRY)? {
        Some(hex) => hex_decode(&hex)?
            .try_into()
            .map_err(|_| "Stored device ML-DSA seed is invalid".to_string()),
        None => {
            let seed = generate_mldsa_seed();
            keychain::set(
                KeychainDomain::ReplicatedSync,
                MLDSA_KEY_ENTRY,
                &hex_encode(&seed),
            )?;
            Ok(seed)
        }
    }
}

/// Reads a previously stored epoch key from the keychain, or `None` if this
/// device has never received (or generated, at genesis) that epoch.
pub fn load_epoch_key(key_epoch: u32) -> Result<Option<[u8; 32]>, String> {
    keychain::get(KeychainDomain::ReplicatedSync, &epoch_key_entry(key_epoch))?
        .map(|hex| {
            hex_decode(&hex)?
                .try_into()
                .map_err(|_| "Stored epoch key is invalid".to_string())
        })
        .transpose()
}

fn delete_keychain_entry(name: &str) -> Result<(), String> {
    keychain::delete(KeychainDomain::ReplicatedSync, name)
}

/// Removes every epoch key up to `highest_epoch` and this device's own
/// signing, X25519, and ML-KEM keys, so the next identity load provisions a
/// fresh device. Keeps going past a failure so one stuck entry does not
/// leave the rest behind, then reports the first failure.
pub fn forget_sync_space_keys(highest_epoch: u32) -> Result<(), String> {
    let mut first_error = None;
    let entries = (0..=highest_epoch).map(epoch_key_entry).chain([
        SIGNING_KEY_ENTRY.to_string(),
        MLDSA_KEY_ENTRY.to_string(),
        X25519_KEY_ENTRY.to_string(),
        MLKEM_KEY_ENTRY.to_string(),
    ]);
    for name in entries {
        if let Err(error) = delete_keychain_entry(&name) {
            first_error.get_or_insert(error);
        }
    }
    first_error.map_or(Ok(()), Err)
}

/// Persists an epoch key this device just generated (genesis) or received
/// and opened (enrollment grant, rotation).
pub fn store_epoch_key(key_epoch: u32, key: &[u8; 32]) -> Result<(), String> {
    keychain::set(
        KeychainDomain::ReplicatedSync,
        &epoch_key_entry(key_epoch),
        &hex_encode(key),
    )
}

// ================================ Sealing ==================================

/// What a device head's `state_cid` actually points to: not a chunk's CID
/// directly (a multi-chunk snapshot has several, and there is no way to
/// derive the rest from just one), but this small, unauthenticated index
/// listing every chunk CID in order. It needs no signature of its own:
/// every chunk is independently AEAD-authenticated, every chunk in one
/// message shares an authenticated hash of the complete reassembled
/// plaintext, and the reassembled snapshot carries its author's signature —
/// a forged or corrupted index can only ever make `open_snapshot` fail,
/// never make a wrong snapshot succeed.
/// Most chunks one sealed snapshot may list. A snapshot holds at most
/// `MAX_COMPRESSED_BYTES` (about 17 chunks of `MAX_CHUNK_PLAINTEXT_BYTES`).
const MAX_CHUNKS_PER_SNAPSHOT: usize = 64;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ChunkIndex {
    pub chunk_cids: Vec<String>,
}

impl Database {
    /// Seals a new snapshot of this replica when it changed since the last
    /// one, or was sealed under an older epoch (so a key rotation re-seals
    /// everything under the new key): builds its encrypted chunks and chunk
    /// index, stores them, schedules delivery to every transport in
    /// `transports`, and retires the previous snapshot's objects. Pure local
    /// bookkeeping — no network I/O. Returns whether it sealed one.
    pub fn seal_local_state(
        &self,
        keys: &LocalKeys,
        transports: &[TransportInstanceId],
    ) -> Result<bool, String> {
        let (dirty, sequence, sealed_epoch) = self.local_state_status()?;
        if !dirty && sequence > 0 && sealed_epoch == Some(keys.key_epoch) {
            return Ok(false);
        }
        let next = sequence
            .checked_add(1)
            .filter(|&n| n <= threestrands_sync_envelope::limits::MAX_LOGICAL_CLOCK)
            .ok_or_else(|| {
                "Local snapshot state sequence has reached the protocol limit".to_string()
            })?;
        let (snapshot, snapshot_generation) =
            self.take_local_snapshot(keys.device_id, next, crate::sync_policy::now_ms())?;
        let sealed = match seal_snapshot(
            snapshot,
            &SealParams {
                sync_space_id: &keys.sync_space_id,
                k_epoch: &keys.k_epoch,
                key_epoch: keys.key_epoch,
                object_kind: ObjectKind::Snapshot,
                signing_key: &keys.signing_key,
            },
        ) {
            Ok(sealed) => sealed,
            Err(error) => {
                self.mark_replica_changed()?;
                return Err(display(error));
            }
        };
        let stored = self.store_sealed_snapshot(
            &sealed.chunks,
            next,
            keys.key_epoch,
            transports,
            snapshot_generation,
        );
        if let Err(error) = stored {
            self.mark_replica_changed()?;
            return Err(String::from(error));
        }
        Ok(true)
    }

    /// Deletes this device's superseded snapshot objects from a transport
    /// whose head now names `head_sequence`. Best effort: a failed delete is
    /// retried next time; an object already gone counts as deleted.
    async fn delete_retired_objects(
        &self,
        transport: &dyn SyncTransport,
        head_sequence: u64,
    ) -> Result<(), String> {
        let instance_id = transport.instance_id().0;
        let retired = self.retired_objects(&instance_id, head_sequence)?;
        for cid in retired {
            match transport.delete_object(&TransportCid(cid.clone())).await {
                Ok(()) | Err(TransportError::NotFound) => {
                    self.forget_retired_object(&cid, &instance_id)?;
                }
                Err(error) => {
                    log::debug!(target: "replicated_sync", "deleting an old snapshot object from {instance_id} failed: {error}")
                }
            }
        }
        Ok(())
    }
}

// =============================== Delivery ===================================

/// A failed delivery is retried this many times (with exponential backoff)
/// before it is treated as settled-failed rather than pending.
const MAX_DELIVERY_ATTEMPTS: i64 = 20;

pub struct DeliveryItem {
    pub cid: String,
    pub bytes: Vec<u8>,
    pub attempts: i64,
}

impl Database {
    fn record_delivery_failure(
        &self,
        cid: &str,
        transport_instance_id: &str,
        attempts: i64,
        error: &TransportError,
    ) -> DbResult<()> {
        let next_attempts = attempts + 1;
        let (state, retry_timestamp) =
            if error.is_retryable() && next_attempts < MAX_DELIVERY_ATTEMPTS {
                (
                    "pending",
                    Some(retry_at(
                        next_attempts.max(0).try_into().unwrap_or(u32::MAX),
                    )),
                )
            } else {
                ("failed", None)
            };
        self.store_delivery_failure(
            cid,
            transport_instance_id,
            state,
            next_attempts,
            retry_timestamp,
            &error.to_string(),
        )
    }
}

/// The result of one push cycle.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct PushOutcome {
    pub sealed_snapshot: bool,
    pub delivered: usize,
    pub failed: usize,
}

/// Seals a new snapshot if the replica changed, then attempts delivery of
/// every pending object to every transport concurrently, then publishes
/// each transport's head. Never holds a SQLite transaction across a
/// `put_object` call: sealing commits first, and each delivery outcome is
/// recorded in its own short transaction after the network call returns.
pub async fn push_local_state(
    database: &Database,
    keys: &LocalKeys,
    transports: &[Arc<dyn SyncTransport>],
) -> Result<PushOutcome, String> {
    let instance_ids: Vec<TransportInstanceId> = transports
        .iter()
        .map(|transport| transport.instance_id())
        .collect();
    // A file that can't be sealed waits for the next cycle; it never holds
    // up the rest of the replica.
    if let Err(error) = seal_note_attachments(database, keys, &instance_ids) {
        log::warn!(target: "replicated_sync", "sealing note attachments failed: {error}");
    }
    if let Err(error) = seal_task_attachments(database, keys, &instance_ids) {
        log::warn!(target: "replicated_sync", "sealing task attachments failed: {error}");
    }
    let sealed_snapshot = database.seal_local_state(keys, &instance_ids)?;

    let mut delivered = 0usize;
    let mut failed = 0usize;
    let mut tasks = tokio::task::JoinSet::new();
    for transport in transports {
        let transport = Arc::clone(transport);
        let items = database.pending_delivery_items(&transport.instance_id().0)?;
        tasks.spawn(async move {
            let mut outcomes = Vec::with_capacity(items.len());
            for item in items {
                let cid = TransportCid(item.cid.clone());
                let result = transport.put_object(&cid, &item.bytes).await;
                outcomes.push((item, transport.instance_id(), result));
            }
            outcomes
        });
    }
    while let Some(result) = tasks.join_next().await {
        let outcomes = result.map_err(display)?;
        for (item, instance_id, outcome) in outcomes {
            match outcome {
                Ok(locator) => {
                    database.record_delivery_success(
                        &item.cid,
                        &instance_id.0,
                        locator.remote_id.as_deref(),
                    )?;
                    delivered += 1;
                }
                Err(error) => {
                    database.record_delivery_failure(
                        &item.cid,
                        &instance_id.0,
                        item.attempts,
                        &error,
                    )?;
                    failed += 1;
                }
            }
        }
    }

    publish_local_head(database, keys, transports).await;
    Ok(PushOutcome {
        sealed_snapshot,
        delivered,
        failed,
    })
}

/// Publishes this device's signed head to every transport where it's due,
/// best-effort: one transport failing to accept the head never blocks
/// publishing to the others, and never fails the push cycle.
///
/// Each transport's head names this device's current snapshot only once
/// that transport has every one of its objects, so a reader never follows
/// a head to a snapshot that isn't there yet; until then the transport
/// keeps its previous head, whose snapshot is still stored. Once a head
/// names the new snapshot, the old one's objects are deleted from that
/// transport. A head is due when its content (everything except the
/// publication time) changed since it was last published there, or once
/// the heartbeat interval has passed.
async fn publish_local_head(
    database: &Database,
    keys: &LocalKeys,
    transports: &[Arc<dyn SyncTransport>],
) {
    let now = crate::sync_policy::now_ms();
    for transport in transports {
        let instance_id = transport.instance_id();
        let Ok(Some((state_sequence, state_cid))) = database.delivered_state_head(&instance_id.0)
        else {
            continue;
        };
        let head = DeviceHead {
            sync_space_id: keys.sync_space_id.clone(),
            device_id: keys.device_id,
            epoch: keys.key_epoch,
            state_sequence,
            state_cid: Some(state_cid),
            published_at_ms: now,
        };
        let content = json!({ "epoch": head.epoch, "stateSequence": head.state_sequence, "stateCid": head.state_cid }).to_string();
        if !database
            .head_publication_due(&instance_id.0, &content, now)
            .unwrap_or(true)
        {
            continue;
        }
        let Ok(signed) = sign_device_head(&keys.signing_key, head) else {
            continue;
        };
        match transport.publish_head(&signed).await {
            Ok(_) => {
                if let Err(error) = database.record_head_publication(&instance_id.0, &content, now)
                {
                    log::debug!(target: "replicated_sync", "recording the head publication to {} failed: {error}", instance_id.0);
                }
                if let Err(error) = database
                    .delete_retired_objects(transport.as_ref(), state_sequence)
                    .await
                {
                    log::debug!(target: "replicated_sync", "retiring old snapshot objects on {} failed: {error}", instance_id.0);
                }
            }
            Err(error) => log::debug!(
                target: "replicated_sync",
                "publishing the device head to {} failed: {error}",
                instance_id.0
            ),
        }
    }
}

/// The per-thread projection depths. The map holds plain counters that are
/// always left consistent, so a poisoned lock is safe to recover.
fn projecting_threads(
    database: &Database,
) -> std::sync::MutexGuard<'_, std::collections::HashMap<std::thread::ThreadId, usize>> {
    database
        .replicated_sync_projecting
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

impl Database {
    pub fn materialize_touched_entities(
        &self,
        touched: &[(EntityType, String)],
    ) -> Result<Vec<ProjectedEntity>, String> {
        let mut projected = Vec::new();
        self.collect_materialized_entities(touched, &mut projected)?;
        Ok(projected)
    }

    fn collect_materialized_entities(
        &self,
        touched: &[(EntityType, String)],
        projected: &mut Vec<ProjectedEntity>,
    ) -> Result<(), String> {
        // A merged snapshot is acknowledged even when an individual local
        // projection cannot yet be applied. Keep those entities durable and
        // retry them on every pull cycle, even when the peer has no newer
        // snapshot to send.
        let mut pending: Vec<(EntityType, String)> = touched.to_vec();
        pending.extend(self.pending_entity_materializations()?);
        pending.sort_by(|a, b| a.1.cmp(&b.1));
        pending.dedup();
        if pending.is_empty() {
            return Ok(());
        }
        // Contact merges transfer unique email ownership. Apply deleted
        // profiles before retained profiles, regardless of identifier order.
        let mut contact_deletions = std::collections::BTreeSet::new();
        for (entity_type, entity_id) in &pending {
            if *entity_type == EntityType::Contact
                && self
                    .resolve_field_winner(*entity_type, entity_id, ENTITY_EXISTENCE_FIELD)?
                    .and_then(|value| value.as_bool())
                    != Some(true)
            {
                contact_deletions.insert(entity_id.clone());
            }
        }
        pending.sort_by_key(|(kind, id)| {
            !(*kind == EntityType::Contact && contact_deletions.contains(id))
        });
        self.with_remote_projection(|| {
            // Two passes: a dependency that materializes within this same
            // batch (e.g. a calendar account and its selection arriving
            // together) becomes ready on the second pass.
            let mut failed_this_batch = Vec::<(EntityType, String)>::new();
            for _ in 0..2 {
                let mut still_pending = Vec::new();
                for (entity_type, entity_id) in &pending {
                    let key=(*entity_type,entity_id.clone());
                    if failed_this_batch.contains(&key) {
                        still_pending.push(key);
                        continue;
                    }
                    match self.materialize_one_entity(*entity_type, entity_id) {
                        Ok((ProjectionReadiness::Ready, note_id, renamed_notes)) => {
                            projected.push(ProjectedEntity {
                                entity_type: *entity_type,
                                entity_id: entity_id.clone(),
                                note_id,
                            });
                            projected.extend(renamed_notes.into_iter().filter(|id| id != entity_id).map(|id| ProjectedEntity {
                                entity_type: EntityType::Note,
                                entity_id: id,
                                note_id: None,
                            }));
                            self.clear_pending_entity_materialization(*entity_type,entity_id)?;
                        }
                        Ok((ProjectionReadiness::Pending { reason }, _, _)) => {
                            self.remember_pending_entity_materialization(*entity_type,entity_id,&reason)?;
                            still_pending.push(key);
                        }
                        Err(error) => {
                            log::warn!(target:"replicated_sync", "materializing remote {} {} failed; queued for retry: {error}",entity_type.as_str(),entity_id);
                            self.remember_pending_entity_materialization(*entity_type,entity_id,&error)?;
                            failed_this_batch.push(key.clone());
                            still_pending.push(key);
                        }
                    }
                }
                let done = still_pending.len() == pending.len();
                pending = still_pending;
                if pending.is_empty() || done {
                    break;
                }
            }
            Ok(())
        })
    }

    fn materialize_one_entity(
        &self,
        entity_type: EntityType,
        entity_id: &str,
    ) -> Result<(ProjectionReadiness, Option<String>, Vec<String>), String> {
        let exists = self
            .resolve_field_winner(entity_type, entity_id, ENTITY_EXISTENCE_FIELD)?
            .and_then(|value| value.as_bool())
            .unwrap_or(false);
        if !exists {
            // Read the parent note before the file's row goes, while it
            // still names the note whose views need to refresh.
            let note_id = if entity_type == EntityType::NoteAttachment {
                self.note_attachment(entity_id)
                    .ok()
                    .flatten()
                    .map(|attachment| attachment.note_id)
            } else {
                None
            };
            let renamed =
                self.materialize_entity_with_note_changes(entity_type, entity_id, None, true)?;
            return Ok((ProjectionReadiness::Ready, note_id, renamed));
        }

        let mut payload = serde_json::Map::new();
        for field in self.known_fields(entity_type, entity_id)? {
            if field == ENTITY_EXISTENCE_FIELD {
                continue;
            }
            if let Some(value) = self.resolve_field_winner(entity_type, entity_id, &field)? {
                payload.insert(field, value);
            }
        }
        let payload = Value::Object(payload);
        let payload = match entity_type {
            EntityType::Signature => crate::signatures::selected_signature_payload(&payload)?,
            _ => payload,
        };
        let readiness = self.check_projection_readiness(entity_type, &payload)?;
        let renamed = if readiness == ProjectionReadiness::Ready {
            self.materialize_entity_with_note_changes(
                entity_type,
                entity_id,
                Some(&payload),
                false,
            )?
        } else {
            Vec::new()
        };
        let note_id = if entity_type == EntityType::NoteAttachment {
            payload
                .get("noteId")
                .and_then(Value::as_str)
                .map(str::to_string)
        } else {
            None
        };
        Ok((readiness, note_id, renamed))
    }
}

/// Fetches, verifies, opens, and merges one peer's snapshot named by its
/// verified head, then materializes whatever it changed. Every fetched
/// object's bytes are checked against the CID they were requested by
/// before being parsed or decrypted, the snapshot is opened with the key
/// for the epoch its header names, and it must be the head's own author and
/// sequence. Merging is idempotent, so a crash after merging only means the
/// next pull merges the same snapshot again, harmlessly.
async fn pull_device_state(
    database: &Database,
    transport: &dyn SyncTransport,
    verifying_key: &HybridVerifyingKey,
    keys: &LocalKeys,
    signed_head: &SignedDeviceHead,
    projected: &mut Vec<ProjectedEntity>,
) -> Result<(), String> {
    let head = &signed_head.head;
    let author_hex = encode_id(head.device_id.as_bytes());
    let index_cid = head
        .state_cid
        .clone()
        .ok_or_else(|| format!("Device {author_hex}'s head names no snapshot"))?;
    let index_bytes = transport
        .get_object(&TransportCid(index_cid.clone()))
        .await
        .map_err(display)?;
    if compute_cid(&index_bytes) != index_cid {
        return Err("Fetched chunk index bytes do not match the requested CID".to_string());
    }
    let index: ChunkIndex = serde_json::from_slice(&index_bytes).map_err(display)?;
    if index.chunk_cids.is_empty() || index.chunk_cids.len() > MAX_CHUNKS_PER_SNAPSHOT {
        return Err("A snapshot's chunk index is malformed".to_string());
    }
    let mut chunks = Vec::with_capacity(index.chunk_cids.len());
    for chunk_cid in &index.chunk_cids {
        let bytes = transport
            .get_object(&TransportCid(chunk_cid.clone()))
            .await
            .map_err(display)?;
        if bytes.len() > threestrands_sync_envelope::limits::MAX_CHUNK_WIRE_BYTES {
            return Err("A fetched snapshot chunk exceeds the maximum chunk size".to_string());
        }
        if &compute_cid(&bytes) != chunk_cid {
            return Err("Fetched chunk bytes do not match the requested CID".to_string());
        }
        chunks.push(bytes);
    }
    let key_epoch = chunks
        .first()
        .ok_or_else(|| "A chunk index lists no chunks".to_string())
        .and_then(|chunk| message_key_epoch(chunk).map_err(display))?;
    let k_epoch = keys
        .epoch_key(key_epoch)
        .ok_or_else(|| format!("This device doesn't have the key for sync epoch {key_epoch}"))?;
    let snapshot = open_snapshot(
        &chunks,
        &OpenParams {
            sync_space_id: &keys.sync_space_id,
            k_epoch,
            key_epoch,
            verifying_key,
        },
    )
    .map_err(display)?;
    if snapshot.device_id != head.device_id || snapshot.state_sequence != head.state_sequence {
        return Err(format!(
            "Device {author_hex}'s head and snapshot disagree about which snapshot it is"
        ));
    }
    let remote = crate::db::sync_state::snapshot_to_state(&snapshot)?;
    let touched = database.merge_replica_state(&remote)?;
    database.record_merged_state(&author_hex, snapshot.state_sequence)?;
    database.collect_materialized_entities(&touched, projected)
}

// ============================ Note attachments ==============================

/// Lists one note attachment's sealed parts: each part's chunk CIDs, in
/// order. Stored as a plain object like a snapshot's [`ChunkIndex`]; the
/// attachment's replicated record names it by CID, and every chunk is
/// authenticated on its own.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AttachmentIndex {
    pub parts: Vec<Vec<String>>,
}

/// Most chunks one sealed attachment part may list. A part holds at most
/// `MAX_ATTACHMENT_PART_BYTES`, about 13 chunks.
const MAX_CHUNKS_PER_ATTACHMENT_PART: usize = 64;

/// Most bytes of other devices' files one sync cycle downloads; the rest
/// wait for the next cycle. One file is always tried, whatever its size.
const MAX_ATTACHMENT_FETCH_BYTES_PER_CYCLE: u64 = 64 * 1024 * 1024;

/// Seals one note file for the group: split into parts, each sealed and
/// signed by this device, plus the index listing them.
pub fn seal_note_attachment(
    keys: &LocalKeys,
    id: &str,
    bytes: &[u8],
) -> Result<crate::db::note_attachments::SealedAttachment, String> {
    seal_attachment(keys, id, bytes)
}

/// Seals one file (a note's or a task's) for the group.
fn seal_attachment(
    keys: &LocalKeys,
    id: &str,
    bytes: &[u8],
) -> Result<crate::db::note_attachments::SealedAttachment, String> {
    use threestrands_sync_envelope::limits::{MAX_ATTACHMENT_PARTS, MAX_ATTACHMENT_PART_BYTES};
    let attachment_id = decode_id(id)?;
    let slices: Vec<&[u8]> = if bytes.is_empty() {
        vec![bytes]
    } else {
        bytes.chunks(MAX_ATTACHMENT_PART_BYTES).collect()
    };
    let parts = u32::try_from(slices.len())
        .ok()
        .filter(|parts| *parts <= MAX_ATTACHMENT_PARTS)
        .ok_or("The file is too large to sync")?;
    let mut objects = Vec::new();
    let mut index = AttachmentIndex { parts: Vec::new() };
    for (position, slice) in slices.into_iter().enumerate() {
        let sealed = threestrands_sync_envelope::seal_attachment_part(
            &threestrands_sync_envelope::AttachmentPart {
                protocol_version: threestrands_sync_envelope::PROTOCOL_VERSION,
                attachment_id: attachment_id.to_vec(),
                part: position as u32,
                parts,
                bytes: slice.to_vec(),
            },
            &SealParams {
                sync_space_id: &keys.sync_space_id,
                k_epoch: &keys.k_epoch,
                key_epoch: keys.key_epoch,
                object_kind: ObjectKind::AttachmentPart,
                signing_key: &keys.signing_key,
            },
        )
        .map_err(display)?;
        let mut cids = Vec::with_capacity(sealed.chunks.len());
        for chunk in sealed.chunks {
            let cid = compute_cid(&chunk);
            cids.push(cid.clone());
            objects.push((cid, "attachment_chunk", chunk));
        }
        index.parts.push(cids);
    }
    let index_bytes = serde_json::to_vec(&index).map_err(display)?;
    let index_cid = compute_cid(&index_bytes);
    objects.push((index_cid.clone(), "attachment_index", index_bytes));
    Ok(crate::db::note_attachments::SealedAttachment {
        sealed_by: encode_id(keys.device_id.as_bytes()),
        index_cid,
        objects,
    })
}

/// Seals every task file this device holds that the group doesn't have
/// yet, and schedules it for delivery.
pub fn seal_task_attachments(
    database: &Database,
    keys: &LocalKeys,
    transports: &[TransportInstanceId],
) -> Result<usize, String> {
    let mut sealed = 0;
    for id in database.task_attachments_to_seal()? {
        let Some((_, bytes)) = database.task_attachment_bytes(&id)? else {
            continue;
        };
        let objects = seal_attachment(keys, &id, &bytes)?;
        database.store_sealed_task_attachment(&id, &objects, transports)?;
        sealed += 1;
    }
    Ok(sealed)
}

/// Seals every file this device holds that the group doesn't have yet, and
/// schedules it for delivery. Pure local work, like sealing a snapshot.
pub fn seal_note_attachments(
    database: &Database,
    keys: &LocalKeys,
    transports: &[TransportInstanceId],
) -> Result<usize, String> {
    let mut sealed = 0;
    for id in database.note_attachments_to_seal()? {
        let Some((_, bytes)) = database.note_attachment_bytes(&id)? else {
            continue;
        };
        let objects = seal_note_attachment(keys, &id, &bytes)?;
        database.store_sealed_note_attachment(&id, &objects, transports)?;
        sealed += 1;
    }
    Ok(sealed)
}

/// Fetches `cid` from the first transport that has it, checking the bytes
/// are the ones the CID names.
async fn fetch_verified_object(
    transports: &[Arc<dyn SyncTransport>],
    cid: &str,
) -> Result<Vec<u8>, String> {
    let mut last_error = "No connector holds this file yet".to_string();
    for transport in transports {
        match transport.get_object(&TransportCid(cid.to_string())).await {
            Ok(bytes) if compute_cid(&bytes) == cid => return Ok(bytes),
            Ok(_) => last_error = "Fetched bytes do not match the requested CID".to_string(),
            Err(error) => last_error = error.to_string(),
        }
    }
    Err(last_error)
}

/// Downloads, opens, and reassembles one note file another device sealed.
async fn fetch_note_attachment(
    database: &Database,
    keys: &LocalKeys,
    transports: &[Arc<dyn SyncTransport>],
    fetch: &crate::db::note_attachments::AttachmentFetch,
) -> Result<Vec<u8>, String> {
    fetch_attachment(database, keys, transports, fetch).await
}

/// Downloads, opens, and reassembles one file (a note's or a task's)
/// another device sealed. Every object is checked against its CID, every
/// part against its signer and position; the caller checks the result's
/// size and hash against the record.
async fn fetch_attachment(
    database: &Database,
    keys: &LocalKeys,
    transports: &[Arc<dyn SyncTransport>],
    fetch: &crate::db::note_attachments::AttachmentFetch,
) -> Result<Vec<u8>, String> {
    use threestrands_sync_envelope::limits::MAX_ATTACHMENT_PARTS;
    let verifying_key = if fetch.sealed_by == encode_id(keys.device_id.as_bytes()) {
        keys.signing_key.verifying_key()
    } else {
        database
            .device_verifying_key(&fetch.sealed_by)?
            .ok_or("The device that added this file isn't known here")?
    };
    let index: AttachmentIndex =
        serde_json::from_slice(&fetch_verified_object(transports, &fetch.index_cid).await?)
            .map_err(display)?;
    let parts = index.parts.len();
    if parts == 0
        || parts > MAX_ATTACHMENT_PARTS as usize
        || index
            .parts
            .iter()
            .any(|cids| cids.is_empty() || cids.len() > MAX_CHUNKS_PER_ATTACHMENT_PART)
    {
        return Err("The file's index is malformed".to_string());
    }
    let attachment_id = decode_id(&fetch.id)?;
    let mut bytes = Vec::with_capacity(fetch.size as usize);
    for (position, cids) in index.parts.iter().enumerate() {
        let mut chunks = Vec::with_capacity(cids.len());
        for cid in cids {
            let bytes = fetch_verified_object(transports, cid).await?;
            if bytes.len() > threestrands_sync_envelope::limits::MAX_CHUNK_WIRE_BYTES {
                return Err("A fetched file chunk exceeds the maximum chunk size".to_string());
            }
            chunks.push(bytes);
        }
        let key_epoch = message_key_epoch(&chunks[0]).map_err(display)?;
        let k_epoch = keys.epoch_key(key_epoch).ok_or_else(|| {
            format!("This device doesn't have the key for sync epoch {key_epoch}")
        })?;
        let part = threestrands_sync_envelope::open_attachment_part(
            &chunks,
            &OpenParams {
                sync_space_id: &keys.sync_space_id,
                k_epoch,
                key_epoch,
                verifying_key: &verifying_key,
            },
        )
        .map_err(display)?;
        if part.attachment_id != attachment_id
            || part.part as usize != position
            || part.parts as usize != parts
        {
            return Err("A part of the file belongs elsewhere".to_string());
        }
        bytes.extend_from_slice(&part.bytes);
        if bytes.len() as u64 > fetch.size {
            return Err("The file is larger than its description".to_string());
        }
    }
    Ok(bytes)
}

/// Downloads other devices' files this device doesn't have, up to a byte
/// budget per cycle. A failure is recorded and retried later with backoff;
/// it never fails the sync cycle. Collects parent note IDs as bytes land.
pub async fn fetch_note_attachments(
    database: &Database,
    keys: &LocalKeys,
    transports: &[Arc<dyn SyncTransport>],
    stored_notes: &mut Vec<String>,
) {
    let pending = match database.note_attachments_to_fetch() {
        Ok(pending) => pending,
        Err(error) => {
            log::warn!(target: "replicated_sync", "listing note attachments to download failed: {error}");
            return;
        }
    };
    let mut fetched_bytes = 0u64;
    for fetch in pending {
        if fetched_bytes > 0 && fetched_bytes + fetch.size > MAX_ATTACHMENT_FETCH_BYTES_PER_CYCLE {
            break;
        }
        let result = match fetch_note_attachment(database, keys, transports, &fetch).await {
            Ok(bytes) => {
                fetched_bytes += bytes.len() as u64;
                database
                    .store_fetched_note_attachment(&fetch, &bytes)
                    .map_err(String::from)
            }
            Err(error) => Err(error),
        };
        match result {
            Ok(Some(note_id)) => stored_notes.push(note_id),
            Ok(None) => {}
            Err(error) => {
                log::debug!(target: "replicated_sync", "downloading note attachment {} failed: {error}", fetch.id);
                if let Err(error) = database.record_note_attachment_fetch_failure(&fetch.id, &error)
                {
                    log::warn!(target: "replicated_sync", "recording a note attachment download failure failed: {error}");
                }
            }
        }
    }
}

/// Downloads other devices' task files this device doesn't have, up to a
/// byte budget per cycle. A failure is recorded and retried later with
/// backoff; it never fails the sync cycle. Counts files as bytes land.
pub async fn fetch_task_attachments(
    database: &Database,
    keys: &LocalKeys,
    transports: &[Arc<dyn SyncTransport>],
    stored: &mut usize,
) {
    let pending = match database.task_attachments_to_fetch() {
        Ok(pending) => pending,
        Err(error) => {
            log::warn!(target: "replicated_sync", "listing task attachments to download failed: {error}");
            return;
        }
    };
    let mut fetched_bytes = 0u64;
    for fetch in pending {
        if fetched_bytes > 0 && fetched_bytes + fetch.size > MAX_ATTACHMENT_FETCH_BYTES_PER_CYCLE {
            break;
        }
        let result = match fetch_attachment(database, keys, transports, &fetch).await {
            Ok(bytes) => {
                fetched_bytes += bytes.len() as u64;
                database
                    .store_fetched_task_attachment(&fetch, &bytes)
                    .map_err(String::from)
            }
            Err(error) => Err(error),
        };
        match result {
            Ok(true) => *stored += 1,
            Ok(false) => {}
            Err(error) => {
                log::debug!(target: "replicated_sync", "downloading task attachment {} failed: {error}", fetch.id);
                if let Err(error) = database.record_task_attachment_fetch_failure(&fetch.id, &error)
                {
                    log::warn!(target: "replicated_sync", "recording a task attachment download failure failed: {error}");
                }
            }
        }
    }
}

/// The result of one pull cycle.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct PullOutcome {
    pub merged_states: usize,
    pub failed_transports: usize,
    /// Entities projected from peers' snapshots during this pull,
    /// including pending projections a retry landed. Empty on an idle
    /// pull that merged nothing new.
    pub projected: Vec<ProjectedEntity>,
}

/// The frontend invalidation a pull earned: the notes a peer touched or
/// projected (a note file names its parent note), and whether any task,
/// goal, or task file changed. A peer merge that only grows a field's
/// frontier still counts: the note's conflict state changed even when
/// its winning value did not, and the views show that state.
fn workspace_change_sets(
    projected: &[ProjectedEntity],
    fetched_note_ids: &[String],
    task_files_fetched: bool,
) -> (BTreeSet<String>, bool) {
    let mut note_ids: BTreeSet<String> = fetched_note_ids.iter().cloned().collect();
    let mut tasks_changed = task_files_fetched;
    for entity in projected {
        match entity.entity_type {
            EntityType::Note => {
                note_ids.insert(entity.entity_id.clone());
            }
            EntityType::NoteAttachment => {
                if let Some(note_id) = &entity.note_id {
                    note_ids.insert(note_id.clone());
                }
            }
            EntityType::Task | EntityType::Goal | EntityType::TaskAttachment => {
                tasks_changed = true;
            }
            _ => {}
        }
    }
    (note_ids, tasks_changed)
}

/// Emits `workspace-data-changed` for a pull's changes: notes carry the
/// touched note ids so views can refresh just those, tasks carry the
/// bare kind the task views already match on. An idle pull (no note ids
/// and no task change) emits nothing.
fn emit_workspace_data_changed(
    events: &Option<Arc<dyn crate::runtime_events::AppEventSink>>,
    note_ids: &BTreeSet<String>,
    tasks_changed: bool,
) {
    if !note_ids.is_empty() {
        crate::runtime_events::emit_event_opt(
            events,
            "workspace-data-changed",
            &json!({ "kind": "notes", "noteIds": note_ids }),
        );
    }
    if tasks_changed {
        crate::runtime_events::emit_event_opt(
            events,
            "workspace-data-changed",
            &json!({ "kind": "tasks" }),
        );
    }
}

/// Collect changes at each committed write and deliver one notification per
/// workspace even if a timeout drops the cycle during a later network read.
struct WorkspaceInvalidation {
    events: Option<Arc<dyn crate::runtime_events::AppEventSink>>,
    pull: PullOutcome,
    fetched_notes: Vec<String>,
    fetched_task_files: usize,
}

impl WorkspaceInvalidation {
    fn new(events: Option<Arc<dyn crate::runtime_events::AppEventSink>>) -> Self {
        Self {
            events,
            pull: PullOutcome::default(),
            fetched_notes: Vec::new(),
            fetched_task_files: 0,
        }
    }
}

impl Drop for WorkspaceInvalidation {
    fn drop(&mut self) {
        if self.events.is_none() {
            return;
        }
        let (note_ids, tasks_changed) = workspace_change_sets(
            &self.pull.projected,
            &self.fetched_notes,
            self.fetched_task_files > 0,
        );
        emit_workspace_data_changed(&self.events, &note_ids, tasks_changed);
    }
}

/// Resolves every known device's head through every enabled transport
/// independently, and merges each peer's snapshot that is newer than the
/// one last merged from it. One failing transport is recorded and skipped —
/// never allowed to block pulling from the others. This device's own head,
/// and heads from devices that aren't trusted and active, are skipped.
pub async fn pull_from_transports(
    database: &Database,
    keys: &LocalKeys,
    transports: &[Arc<dyn SyncTransport>],
) -> Result<PullOutcome, String> {
    let mut outcome = PullOutcome::default();
    pull_with_projection(database, keys, transports, &mut outcome).await?;
    Ok(outcome)
}

async fn pull_with_projection(
    database: &Database,
    keys: &LocalKeys,
    transports: &[Arc<dyn SyncTransport>],
    outcome: &mut PullOutcome,
) -> Result<(), String> {
    let roster = database.known_device_roster()?;
    let locators: Vec<HeadLocator> = roster
        .iter()
        .map(|(device_id, _)| HeadLocator {
            device_id: *device_id,
            remote_id: None,
        })
        .collect();

    for transport in transports {
        let heads = match transport.resolve_heads(&locators).await {
            Ok(heads) => heads,
            Err(_) => {
                outcome.failed_transports += 1;
                continue;
            }
        };
        for signed_head in heads {
            if signed_head.head.device_id == keys.device_id {
                continue;
            }
            let Some((_, verifying_key)) = roster
                .iter()
                .find(|(device_id, _)| *device_id == signed_head.head.device_id)
            else {
                continue;
            };
            if verify_device_head(verifying_key, &signed_head).is_err() {
                continue;
            }
            if signed_head.head.sync_space_id.as_slice() != keys.sync_space_id.as_slice() {
                continue;
            }
            database.record_head_observation(&signed_head.head, crate::sync_policy::now_ms())?;
            let author_hex = encode_id(signed_head.head.device_id.as_bytes());
            if signed_head.head.state_sequence <= database.merged_state_sequence(&author_hex)? {
                continue;
            }
            match pull_device_state(
                database,
                transport.as_ref(),
                verifying_key,
                keys,
                &signed_head,
                &mut outcome.projected,
            )
            .await
            {
                Ok(()) => outcome.merged_states += 1,
                Err(error) => {
                    log::warn!(
                        target: "replicated_sync",
                        "pulling device {author_hex}'s snapshot from transport {} failed: {error}",
                        transport.instance_id().0
                    );
                    outcome.failed_transports += 1;
                }
            }
        }
    }

    // Retry projections left pending by an earlier merged snapshot. This is
    // independent of head sequence so an unchanged peer can still converge
    // after a local ownership conflict is resolved.
    database.collect_materialized_entities(&[], &mut outcome.projected)?;

    let instance_ids: Vec<TransportInstanceId> = transports
        .iter()
        .map(|transport| transport.instance_id())
        .collect();
    database.enqueue_repair_deliveries(&instance_ids)?;
    Ok(())
}

// ================================= Health ===================================

/// Each configured transport's current health, for the replicator's
/// aggregation and the Settings UI. A transport whose `health()` call
/// itself errors is reported as `Unavailable` rather than propagating the
/// error — health reporting must never be the thing that fails.
pub async fn transport_health(
    transports: &[Arc<dyn SyncTransport>],
) -> Vec<(TransportInstanceId, TransportHealth)> {
    let mut results = Vec::with_capacity(transports.len());
    for transport in transports {
        let health = match transport.health().await {
            Ok(health) => health,
            Err(error) => TransportHealth::Unavailable(error.to_string()),
        };
        results.push((transport.instance_id(), health));
    }
    results
}

// ============================ Transport config ==============================

/// One configured transport instance's persisted row — a durable record of
/// "the user selected this folder," independent of whatever live
/// `Arc<dyn SyncTransport>` gets constructed from it at startup or on
/// demand.
pub struct ConfiguredTransport {
    pub instance_id: String,
    pub kind: String,
    pub config_json: String,
    pub enabled: bool,
    pub last_success_at: Option<String>,
    pub last_error: Option<String>,
}

impl Database {
    /// Refuses adding or updating a connector whose backing storage matches a
    /// different configured connector row.
    fn reject_duplicate_target(
        &self,
        instance_id: &str,
        config: &TransportConfig,
    ) -> Result<(), String> {
        let target = config.target();
        let duplicate = self.configured_transports()?.into_iter().any(|row| {
            row.instance_id != instance_id
                && row
                    .config()
                    .is_some_and(|existing| existing.target() == target)
        });
        if duplicate {
            return Err(config.duplicate_target_error().to_string());
        }
        Ok(())
    }

    /// Removes duplicate connector rows pointing at the same folder or S3
    /// bucket/prefix without touching any corpus files on disk or remotely.
    /// Returns the number of duplicate rows removed.
    pub fn deduplicate_transports(&self) -> Result<usize, String> {
        let rows = self.configured_transports()?;
        if rows.len() < 2 {
            return Ok(0);
        }
        let mut group_indices: std::collections::HashMap<ConnectorTarget, usize> =
            std::collections::HashMap::new();
        let mut groups: Vec<Vec<(usize, ConfiguredTransport, TransportConfig)>> = Vec::new();
        for (original_index, row) in rows.into_iter().enumerate() {
            let Some(config) = row.config() else {
                continue;
            };
            let target = config.target();
            if let Some(&group_index) = group_indices.get(&target) {
                groups[group_index].push((original_index, row, config));
            } else {
                let group_index = groups.len();
                group_indices.insert(target, group_index);
                groups.push(vec![(original_index, row, config)]);
            }
        }
        let mut removed = 0usize;
        for group in groups {
            if group.len() < 2 {
                continue;
            }
            let Some(winner_pos) = group
                .iter()
                .enumerate()
                .max_by_key(|(_, (original_index, row, config))| {
                    let has_valid_secrets = if row.kind == S3_KIND {
                        TransportSecrets::load(&row.kind, &row.instance_id)
                            .ok()
                            .flatten()
                            .is_some()
                    } else {
                        true
                    };
                    (
                        row.enabled,
                        has_valid_secrets,
                        config.label().is_some(),
                        row.last_success_at.as_deref(),
                        row.last_error.is_none(),
                        std::cmp::Reverse(*original_index),
                    )
                })
                .map(|(pos, _)| pos)
            else {
                continue;
            };
            for (pos, (_, row, _)) in group.into_iter().enumerate() {
                if pos == winner_pos {
                    continue;
                }
                self.remove_transport(&row.instance_id)?;
                removed += 1;
            }
        }
        Ok(removed)
    }

    /// Persists (or reconfigures, if `instance_id` already exists) one
    /// connector: validates it, writes its non-secret config to
    /// `sync_transports`, then stores `secrets` in the OS keychain — or,
    /// with `None`, clears any secret a previous configuration left.
    pub fn add_transport(
        &self,
        instance_id: &str,
        config: &TransportConfig,
        secrets: Option<&TransportSecrets>,
    ) -> Result<(), String> {
        config.validate(instance_id, secrets)?;
        self.reject_duplicate_target(instance_id, config)?;
        let config_json = config.to_config_json()?;
        self.upsert_transport_row(instance_id, config.kind(), &config_json)?;
        match secrets {
            Some(secrets) => secrets.store(instance_id),
            None => TransportSecrets::delete(config.kind(), instance_id),
        }
    }

    /// Persists (or reconfigures) a folder transport instance. Only the
    /// path is stored — no credential, no content.
    pub fn add_folder_transport(
        &self,
        instance_id: &str,
        path: &std::path::Path,
    ) -> Result<(), String> {
        let config = TransportConfig::Folder(FolderConfig {
            path: path.to_string_lossy().into_owned(),
            label: None,
        });
        self.add_transport(instance_id, &config, None)
    }

    /// Persists (or reconfigures) an S3-compatible storage transport
    /// instance, validated before anything is written.
    pub fn add_s3_transport(
        &self,
        instance_id: &str,
        config: &crate::s3_transport::S3Config,
        credentials: &crate::s3_transport::S3Credentials,
    ) -> Result<(), String> {
        self.add_transport(
            instance_id,
            &TransportConfig::S3(config.clone()),
            Some(&TransportSecrets::S3(credentials.clone())),
        )
    }

    /// Changes an existing connector's config (for example its name) and,
    /// when `secrets` is given, replaces its stored secret — keeping its
    /// delivery ledger, enabled state, and last-success time. The kind
    /// can't change; remove and re-add for that.
    pub fn update_transport_config(
        &self,
        instance_id: &str,
        config: &TransportConfig,
        secrets: Option<&TransportSecrets>,
    ) -> Result<(), String> {
        let existing = self
            .configured_transports()?
            .into_iter()
            .find(|row| row.instance_id == instance_id)
            .ok_or_else(|| "That connector no longer exists".to_string())?;
        if existing.kind != config.kind() {
            return Err(
                "A connector's kind can't be changed; remove it and add a new one".to_string(),
            );
        }
        let stored;
        let effective_secrets = match secrets {
            Some(secrets) => Some(secrets),
            None => {
                stored = TransportSecrets::load(config.kind(), instance_id)?;
                stored.as_ref()
            }
        };
        config.validate(instance_id, effective_secrets)?;
        self.reject_duplicate_target(instance_id, config)?;
        let config_json = config.to_config_json()?;
        self.set_transport_config_json(instance_id, &config_json)?;
        match secrets {
            Some(secrets) => secrets.store(instance_id),
            None => Ok(()),
        }
    }

    /// Forgets a configured transport instance, its delivery ledger rows,
    /// and its keychain secret, if its kind has one. Does not touch the
    /// remote corpus itself — the caller deletes that first (through the
    /// live connector) if the user asked for that.
    pub fn remove_transport(&self, instance_id: &str) -> Result<(), String> {
        let kind = self
            .configured_transports()?
            .into_iter()
            .find(|row| row.instance_id == instance_id)
            .map(|row| row.kind);
        self.delete_transport_rows(instance_id)?;
        match kind {
            Some(kind) if is_known_kind(&kind) => TransportSecrets::delete(&kind, instance_id),
            // No row, or a kind this version doesn't know: clear every
            // secret this instance id could have.
            _ => TransportSecrets::delete_every_kind(instance_id),
        }
    }
}

impl ConfiguredTransport {
    /// This row's typed config, or `None` for an unknown kind or malformed
    /// JSON.
    pub fn config(&self) -> Option<TransportConfig> {
        TransportConfig::from_row(&self.kind, &self.config_json)
    }

    /// Opens this row's live connector, loading its secret from the
    /// keychain. `None` if it's misconfigured, of an unknown kind, or its
    /// storage can't be opened.
    pub async fn open_connector(&self) -> Option<Connector> {
        Connector::open_persisted(&self.instance_id, &self.config()?)
            .await
            .ok()
    }
}

/// Builds the live transport for one configured row, or `None` if it's
/// disabled, misconfigured, or of an unknown kind.
pub async fn build_transport_from_row(row: &ConfiguredTransport) -> Option<Arc<dyn SyncTransport>> {
    if !row.enabled {
        return None;
    }
    Some(row.open_connector().await?.into_transport())
}

/// Builds the live transport for every enabled configured row. A row whose
/// transport fails to open (folder missing, permission denied, endpoint
/// URL no longer valid, ...) is skipped rather than failing the whole set
/// — its own health will report `Unavailable` on the next status check.
pub async fn build_configured_transports(database: &Database) -> Vec<Arc<dyn SyncTransport>> {
    let mut transports: Vec<Arc<dyn SyncTransport>> = Vec::new();
    let Ok(rows) = database.configured_transports() else {
        return transports;
    };
    for row in rows {
        if let Some(transport) = build_transport_from_row(&row).await {
            transports.push(transport);
        }
    }
    transports
}

// ============================== Engine ======================================

const SYNC_INTERVAL: std::time::Duration = std::time::Duration::from_secs(30);

/// One transport instance's status for the Settings UI: identity, live
/// health, delivery ledger counts, and a best-effort storage estimate.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReplicatedSyncTransportStatus {
    pub instance_id: String,
    /// `"folder"` or `"s3"`.
    pub kind: String,
    /// The user-chosen name, if any.
    pub label: Option<String>,
    /// A folder's path or an S3 endpoint with its bucket and prefix —
    /// never a credential.
    pub location: String,
    /// Whether "delete files and disconnect" can remove this connector's
    /// synchronized data.
    pub supports_delete_data: bool,
    /// An S3 connector's non-secret settings, so Settings can re-test
    /// replacement credentials against the same bucket. Never credentials.
    pub s3_config: Option<S3Config>,
    pub health: String,
    /// Whether this instance can currently discover other devices'
    /// signed heads on its own (a folder's `heads/` directory) — `false` means "storage-only": still a
    /// valid write/read replica, but it cannot bootstrap a new device by
    /// itself.
    pub head_discovery: bool,
    pub pending: i64,
    pub delivered: i64,
    pub failed: i64,
    pub last_success_at: Option<String>,
    pub last_error: Option<String>,
    pub storage_bytes: Option<u64>,
}

/// What "Test Connection" reports for a candidate S3 connector.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct S3ConnectionTest {
    #[serde(flatten)]
    pub checks: S3ProbeReport,
    /// Whether this bucket and prefix already hold a sync group; `None`
    /// when the key couldn't list and read, so nothing could be checked.
    pub space_presence: Option<crate::enrollment::SyncSpacePresence>,
}

#[cfg(test)]
type TestSyncOnceHook = Arc<
    dyn Fn() -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<(), String>> + Send>>
        + Send
        + Sync,
>;

/// Owns the replicated-sync background cycle: a cheaply `Clone`-able handle
/// held directly in `AppState`, constructed once, cloned into commands and
/// the background task.
#[derive(Clone)]
pub struct ReplicatedSync {
    database: Arc<Database>,
    gate: Arc<tokio::sync::Mutex<()>>,
    runtime: Arc<std::sync::OnceLock<tokio::runtime::Handle>>,
    events: Arc<std::sync::OnceLock<Arc<dyn crate::runtime_events::AppEventSink>>>,
    #[cfg(test)]
    test_sync_once: Option<TestSyncOnceHook>,
}

impl ReplicatedSync {
    pub fn new(database: Arc<Database>) -> Self {
        Self {
            database,
            gate: Arc::new(tokio::sync::Mutex::new(())),
            runtime: Arc::new(std::sync::OnceLock::new()),
            events: Arc::new(std::sync::OnceLock::new()),
            #[cfg(test)]
            test_sync_once: None,
        }
    }

    /// The sink workspace invalidation reports through. Set once — here
    /// at construction, or by [`Self::spawn`] for the periodic loop —
    /// and shared by every clone, so manual and periodic cycles emit
    /// alike. Without a sink (tests, mobile) emission is a no-op.
    pub fn with_event_sink(self, events: Arc<dyn crate::runtime_events::AppEventSink>) -> Self {
        let _ = self.events.set(events);
        self
    }

    fn event_sink(&self) -> Option<Arc<dyn crate::runtime_events::AppEventSink>> {
        self.events.get().cloned()
    }

    #[cfg(test)]
    pub fn with_test_sync_once(mut self, hook: TestSyncOnceHook) -> Self {
        self.test_sync_once = Some(hook);
        self
    }

    /// Runtime handle captured when `spawn` started, so synchronous
    /// callers (blocking Tauri commands and `spawn_blocking` tasks) can
    /// still schedule an immediate sync kick without an ambient runtime.
    pub fn runtime_handle(&self) -> Option<tokio::runtime::Handle> {
        self.runtime.get().cloned()
    }

    #[cfg(test)]
    pub fn set_runtime_handle_for_test(&self, handle: tokio::runtime::Handle) {
        let _ = self.runtime.set(handle);
    }

    /// Every configured transport's current status, for the Settings UI.
    pub async fn status(&self) -> Result<Vec<ReplicatedSyncTransportStatus>, String> {
        let database = self.database.clone();
        let rows = crate::run_database_task(move || -> Result<_, String> {
            let rows = database
                .configured_transports()
                .map_err(|error| error.to_string())?;
            Ok(rows
                .into_iter()
                .map(|row| {
                    let counts = database
                        .delivery_counts(&row.instance_id)
                        .unwrap_or((0, 0, 0));
                    (row, counts)
                })
                .collect::<Vec<_>>())
        })
        .await?;
        let mut statuses = Vec::with_capacity(rows.len());
        for (row, (pending, delivered, failed)) in rows {
            let config = row.config();

            let mut health = "unavailable: not configured".to_string();
            let mut head_discovery = false;
            let mut storage_bytes = None;
            if row.enabled {
                if let Some(connector) = row.open_connector().await {
                    let transport = connector.transport();
                    health = match transport.health().await {
                        Ok(TransportHealth::Healthy) => "healthy".to_string(),
                        Ok(TransportHealth::Degraded(message)) => format!("degraded: {message}"),
                        Ok(TransportHealth::Unavailable(message)) => {
                            format!("unavailable: {message}")
                        }
                        Err(error) => format!("unavailable: {error}"),
                    };
                    head_discovery = transport.capabilities().head_discovery;
                    storage_bytes = connector.corpus_size_bytes().await;
                }
            }

            statuses.push(ReplicatedSyncTransportStatus {
                instance_id: row.instance_id,
                kind: row.kind,
                label: config
                    .as_ref()
                    .and_then(|config| config.label())
                    .map(str::to_string),
                location: config
                    .as_ref()
                    .map(TransportConfig::location)
                    .unwrap_or_default(),
                supports_delete_data: config
                    .as_ref()
                    .is_some_and(TransportConfig::supports_delete_data),
                s3_config: match &config {
                    Some(TransportConfig::S3(s3)) => Some(s3.clone()),
                    _ => None,
                },
                health,
                head_discovery,
                pending,
                delivered,
                failed,
                last_success_at: row.last_success_at,
                last_error: row.last_error,
                storage_bytes,
            });
        }
        Ok(statuses)
    }

    /// "Test Connection" for a candidate S3 connector, persisting nothing:
    /// the permission checklist, plus — when the key can list and read —
    /// whether the bucket and prefix already hold a sync group. `Err` only
    /// when the config or credentials are invalid before any request.
    pub async fn probe_s3(
        &self,
        config: &S3Config,
        credentials: &S3Credentials,
    ) -> AppResult<S3ConnectionTest> {
        let transport = S3Transport::new("probe", config, credentials)?;
        let checks = transport.probe().await;
        let space_presence = if checks.can_list && checks.can_read {
            let transports: Vec<Arc<dyn SyncTransport>> = vec![Arc::new(transport)];
            Some(crate::enrollment::inspect_sync_space(&transports).await)
        } else {
            None
        };
        Ok(S3ConnectionTest {
            checks,
            space_presence,
        })
    }

    /// Renames a connector (`label`: `None` keeps the name, a blank string
    /// clears it) and/or replaces its credentials, keeping its delivery
    /// ledger. Credentials of the wrong kind, or for a folder, are refused.
    pub fn update_connector(
        &self,
        instance_id: &str,
        label: Option<&str>,
        credentials: Option<ConnectorCredentials>,
    ) -> Result<(), String> {
        let row = self
            .database
            .configured_transports()?
            .into_iter()
            .find(|row| row.instance_id == instance_id)
            .ok_or_else(|| "That connector no longer exists".to_string())?;
        let mut config = row.config().ok_or_else(|| {
            "This connector's settings can't be read by this version of ThreeStrands".to_string()
        })?;
        if let Some(label) = label {
            config.set_label(Some(label));
        }
        let secrets = credentials
            .map(ConnectorCredentials::into_secrets)
            .transpose()?;
        self.database
            .update_transport_config(instance_id, &config, secrets.as_ref())
    }

    /// Runs one push-then-pull cycle against every configured transport,
    /// plus the enrollment/rotation control-object sweep. A no-op if the
    /// feature is disabled or nothing is configured yet. Serialized against
    /// concurrent calls (the periodic loop and a manual "sync now" click)
    /// by `gate`.
    pub async fn sync_once(&self) -> Result<(), String> {
        Box::pin(self.sync_once_inner()).await
    }

    async fn sync_once_inner(&self) -> Result<(), String> {
        #[cfg(test)]
        if let Some(hook) = &self.test_sync_once {
            return hook().await;
        }
        if !self.database.replicated_sync_active()? {
            return Ok(());
        }
        let _guard = self.gate.lock().await;
        // Finish leaving a group from an earlier, incompatible build: the
        // schema migration left that group but couldn't reach the keychain.
        // Forgetting the device keys too means this device joins its next
        // group as a fresh identity.
        if let Some(highest_epoch) = self.database.pending_keychain_cleanup()? {
            forget_sync_space_keys(highest_epoch)?;
            self.database.clear_pending_keychain_cleanup()?;
        }
        // Best-effort: catch up any entity a crash left un-enqueued before
        // doing anything else, so it is never more than one cycle behind
        // even with no transport configured yet.
        if let Err(error) = self.database.reconcile_replicated_sync_backlog() {
            log::warn!(target: "replicated_sync", "backlog reconciliation failed: {error}");
        }
        match self.database.deduplicate_transports() {
            Ok(0) => {}
            Ok(removed) => {
                log::info!(target: "replicated_sync", "removed {removed} duplicate sync connector(s)")
            }
            Err(error) => {
                log::warn!(target: "replicated_sync", "deduplicating sync connectors failed: {error}")
            }
        }
        let transports = build_configured_transports(&self.database).await;
        if transports.is_empty() {
            return Ok(());
        }
        let identity = self.database.local_device_identity()?;
        let must_rotate = match crate::enrollment::run_enrollment_sweep(
            &self.database,
            &identity,
            &crate::enrollment::KeychainEpochKeyStore,
            &transports,
        )
        .await
        {
            Ok(must_rotate) => must_rotate,
            Err(error) => {
                log::warn!(target: "replicated_sync", "enrollment sweep failed: {error}");
                false
            }
        };

        // A device that has not finished enrollment yet (no epoch key)
        // still benefits from the sweep above; it just has nothing to
        // push/pull until a grant or genesis supplies one.
        let mut keys = match self.database.local_replicated_keys() {
            Ok(keys) => keys,
            Err(error) => {
                log::debug!(
                    target: "replicated_sync",
                    "local replicated-sync keys are unavailable; skipping push/pull this cycle: {error}"
                );
                return Ok(());
            }
        };
        // Another device created our active epoch with a different key at
        // the same moment, and this device is the one that resolves it. If
        // the rotation fails, the colliding object stays unseen and the next
        // cycle tries again.
        if must_rotate {
            match crate::enrollment::rotate_epoch(
                &self.database,
                &identity,
                &keys,
                &crate::enrollment::KeychainEpochKeyStore,
                &transports,
                None,
            )
            .await
            {
                Ok(()) => keys = self.database.local_replicated_keys()?,
                Err(error) => {
                    log::warn!(target: "replicated_sync", "rotating to resolve an epoch collision failed: {error}")
                }
            }
        }
        // Admit or refuse join-code redemptions and expire old codes; a
        // closed invitation rotates the epoch, so reload the keys after.
        match crate::enrollment::process_join_codes(
            &self.database,
            &identity,
            &keys,
            &crate::enrollment::KeychainEpochKeyStore,
            &transports,
            Utc::now().timestamp_millis(),
        )
        .await
        {
            Ok(true) => keys = self.database.local_replicated_keys()?,
            Ok(false) => {}
            Err(error) => {
                log::warn!(target: "replicated_sync", "join code processing failed: {error}")
            }
        }
        self.database
            .record_self_device_name_if_missing(&encode_id(identity.device_id.as_bytes()))?;
        self.database.acknowledge_imap_label_editors()?;
        self.database.ensure_protocol_marker_object()?;

        let mut invalidation = WorkspaceInvalidation::new(self.event_sink());
        let push_result = push_local_state(&self.database, &keys, &transports).await;
        let pull_result =
            pull_with_projection(&self.database, &keys, &transports, &mut invalidation.pull).await;
        // Files whose note was deleted on another device while they were
        // being added go before anything downloads them.
        match self.database.delete_orphaned_note_attachments() {
            Ok(0) => {}
            Ok(removed) => {
                log::info!(target: "replicated_sync", "removed {removed} note files whose note was deleted")
            }
            Err(error) => {
                log::warn!(target: "replicated_sync", "removing orphaned note files failed: {error}")
            }
        }
        // Files whose task was deleted on another device while they were
        // being added go before anything downloads them.
        match self.database.delete_orphaned_task_attachments() {
            Ok(0) => {}
            Ok(removed) => {
                log::info!(target: "replicated_sync", "removed {removed} task files whose task was deleted")
            }
            Err(error) => {
                log::warn!(target: "replicated_sync", "removing orphaned task files failed: {error}")
            }
        }
        // Android v1 displays file references and does not need their bytes.
        #[cfg(desktop)]
        {
            fetch_note_attachments(
                &self.database,
                &keys,
                &transports,
                &mut invalidation.fetched_notes,
            )
            .await;
            fetch_task_attachments(
                &self.database,
                &keys,
                &transports,
                &mut invalidation.fetched_task_files,
            )
            .await;
        }
        if let Err(error) =
            crate::enrollment::share_keys_with_lagging_peers(&self.database, &keys, &transports)
                .await
        {
            log::warn!(target: "replicated_sync", "sharing keys with lagging devices failed: {error}");
        }

        for (instance_id, health) in transport_health(&transports).await {
            let recorded = match health {
                TransportHealth::Healthy => self.database.set_transport_success(&instance_id.0),
                TransportHealth::Degraded(message) | TransportHealth::Unavailable(message) => {
                    self.database.set_transport_error(&instance_id.0, &message)
                }
            };
            if let Err(error) = recorded {
                log::warn!(
                    target: "replicated_sync",
                    "recording health for transport {} failed: {error}",
                    instance_id.0
                );
            }
        }

        let _push = push_result?;
        pull_result?;
        #[cfg(target_os = "android")]
        {
            if invalidation.pull.failed_transports > 0 {
                return Err("Some changes could not be downloaded. Retry sync and check that both apps are up to date.".into());
            }
            if _push.failed > 0 {
                return Err(
                    "Some changes could not be uploaded. They are still saved on this device."
                        .into(),
                );
            }
        }
        Ok(())
    }

    /// Starts a brand-new sync space on this device and returns the
    /// recovery phrase, shown to the user exactly once. Refused when a
    /// configured transport already holds a space, unless the user
    /// explicitly chose to start a separate one.
    pub async fn begin_genesis(&self, allow_existing_space: bool) -> AppResult<String> {
        let _guard = self.gate.lock().await;
        let identity = self.database.local_device_identity()?;
        let transports = build_configured_transports(&self.database).await;
        crate::enrollment::begin_genesis(
            &self.database,
            &identity,
            &crate::enrollment::KeychainEpochKeyStore,
            &transports,
            allow_existing_space,
        )
        .await
        .map_err(AppError::from)
    }

    /// Whether the configured transports already hold a sync space, so
    /// Settings can steer a new device toward joining it.
    pub async fn inspect_sync_space(&self) -> crate::enrollment::SyncSpacePresence {
        let transports = build_configured_transports(&self.database).await;
        crate::enrollment::inspect_sync_space(&transports).await
    }

    /// Publishes a signed enrollment request for this (new) device and
    /// returns its fingerprint for display.
    pub async fn request_enrollment(&self) -> AppResult<String> {
        let _guard = self.gate.lock().await;
        let identity = self.database.local_device_identity()?;
        let transports = build_configured_transports(&self.database).await;
        crate::enrollment::publish_enrollment_request(&self.database, &identity, &transports)
            .await
            .map_err(AppError::from)
    }

    /// Approves a pending incoming request, publishing a grant.
    pub async fn approve_enrollment_request(&self, request_id_hex: &str) -> AppResult<()> {
        let _guard = self.gate.lock().await;
        let identity = self.database.local_device_identity()?;
        let keys = self.database.local_replicated_keys()?;
        let transports = build_configured_transports(&self.database).await;
        crate::enrollment::approve_enrollment_request(
            &self.database,
            &identity,
            &keys,
            request_id_hex,
            &transports,
        )
        .await
        .map_err(AppError::from)
    }

    /// Rejects an incoming request and publishes the signed group-wide
    /// decision to every configured connector.
    pub async fn reject_enrollment_request(&self, request_id_hex: &str) -> AppResult<()> {
        let _guard = self.gate.lock().await;
        let identity = self.database.local_device_identity()?;
        let transports = build_configured_transports(&self.database).await;
        crate::enrollment::reject_enrollment_request(
            &self.database,
            &identity,
            request_id_hex,
            &transports,
        )
        .await
        .map_err(AppError::from)
    }

    /// Imports a staged grant after the user confirms its fingerprint.
    pub async fn confirm_enrollment(&self, request_id_hex: &str) -> AppResult<()> {
        let _guard = self.gate.lock().await;
        let identity = self.database.local_device_identity()?;
        crate::enrollment::confirm_and_import_grant(
            &self.database,
            &identity,
            &crate::enrollment::KeychainEpochKeyStore,
            request_id_hex,
        )
        .await
        .map_err(AppError::from)
    }

    /// Rotates the active epoch, optionally revoking a device. This and the
    /// other commands that change enrollment or keys hold the sync gate, so
    /// they never interleave with a cycle that has already loaded the
    /// current epoch's keys (or with that cycle's own rotations).
    pub async fn rotate_epoch(&self, revoke_device_id_hex: Option<&str>) -> AppResult<()> {
        let _guard = self.gate.lock().await;
        let identity = self.database.local_device_identity()?;
        let keys = self.database.local_replicated_keys()?;
        let transports = build_configured_transports(&self.database).await;
        crate::enrollment::rotate_epoch(
            &self.database,
            &identity,
            &keys,
            &crate::enrollment::KeychainEpochKeyStore,
            &transports,
            revoke_device_id_hex,
        )
        .await
        .map_err(AppError::from)
    }

    /// Leaves the sync space on this device only; see
    /// [`Database::leave_sync_space`]. Holds the sync gate so a cycle in
    /// flight finishes before the log it is using disappears.
    pub async fn leave_sync_space(&self) -> AppResult<()> {
        let _guard = self.gate.lock().await;
        let highest_epoch = self.database.leave_sync_space()?;
        forget_sync_space_keys(highest_epoch).map_err(|error| {
            AppError::message(format!("Left the sync group, but some keys could not be removed from the keychain: {error}"))
        })
    }

    /// Creates a join code for the chosen connectors. Requires this device
    /// to be enrolled.
    pub async fn create_join_code(
        &self,
        connectors: &[crate::enrollment::JoinCodeConnectorChoice],
        expires_in_hours: u32,
    ) -> AppResult<String> {
        let _guard = self.gate.lock().await;
        let identity = self.database.local_device_identity()?;
        let keys = self.database.local_replicated_keys().map_err(|_| {
            "This device must belong to a sync group before it can invite another device"
                .to_string()
        })?;
        crate::enrollment::create_join_code(
            &self.database,
            &identity,
            &keys,
            connectors,
            expires_in_hours,
            Utc::now().timestamp_millis(),
            |row| async move { build_transport_from_row(&row).await },
        )
        .await
        .map_err(AppError::from)
    }

    /// Cancels an open join code and rotates keys. Holds the sync gate so
    /// the rotation never races a cycle's own.
    pub async fn cancel_join_code(&self, invitation_cid: &str) -> AppResult<()> {
        let _guard = self.gate.lock().await;
        let identity = self.database.local_device_identity()?;
        let keys = self.database.local_replicated_keys()?;
        let transports = build_configured_transports(&self.database).await;
        crate::enrollment::cancel_join_code(
            &self.database,
            &identity,
            &keys,
            &crate::enrollment::KeychainEpochKeyStore,
            &transports,
            invitation_cid,
        )
        .await
        .map_err(AppError::from)
    }

    /// Joins a sync group with a pasted join code, setting up its
    /// connectors on this device.
    pub async fn join_with_code(
        &self,
        code: &str,
        folders: &[crate::enrollment::JoinFolderChoice],
        credentials: Vec<crate::enrollment::JoinCredentialsChoice>,
    ) -> AppResult<()> {
        let _guard = self.gate.lock().await;
        let identity = self.database.local_device_identity()?;
        crate::enrollment::join_with_code(
            &self.database,
            &identity,
            &crate::enrollment::KeychainEpochKeyStore,
            code,
            folders,
            credentials,
            Utc::now().timestamp_millis(),
        )
        .await
        .map_err(AppError::from)
    }

    /// Joins an existing sync space using only a recovery phrase.
    pub async fn join_with_recovery_phrase(&self, phrase: &str) -> AppResult<()> {
        let _guard = self.gate.lock().await;
        let identity = self.database.local_device_identity()?;
        let transports = build_configured_transports(&self.database).await;
        crate::enrollment::join_with_recovery_phrase(
            &self.database,
            &identity,
            &crate::enrollment::KeychainEpochKeyStore,
            phrase,
            &transports,
        )
        .await
        .map_err(AppError::from)
    }

    /// Spawns the periodic push/pull loop. Only ever does real work when
    /// [`enabled`] is true and at least one transport is configured;
    /// otherwise `sync_once` returns immediately, so this is cheap to
    /// spawn unconditionally at startup. `on_synced` runs after every
    /// successful cycle, so the app can react to entities a pull removed.
    pub fn spawn<F>(
        self,
        events: Arc<dyn crate::runtime_events::AppEventSink>,
        on_synced: F,
    ) -> tokio::task::JoinHandle<()>
    where
        F: Fn() + Send + Sync + 'static,
    {
        let _ = self.runtime.set(tokio::runtime::Handle::current());
        let _ = self.events.set(events.clone());
        tokio::spawn(async move {
            let mut interval = tokio::time::interval(SYNC_INTERVAL);
            let mut was_active = false;
            loop {
                // `interval` ticks immediately once, so a device catches up
                // on startup instead of waiting for the first 30-second tick.
                interval.tick().await;
                let active = self.database.replicated_sync_active().unwrap_or(false);
                // While the feature is off, `sync_once` does nothing, so a
                // status event would only make every listener re-read (and
                // re-save) preferences for no change. The tick right after
                // it turns off still reports, so status views settle.
                if !should_report_cycle(was_active, active) {
                    continue;
                }
                was_active = active;
                match self.sync_once().await {
                    Ok(()) => on_synced(),
                    Err(error) => {
                        log::warn!(target: "replicated_sync", "periodic sync failed: {error}")
                    }
                }
                events.emit_json("replicated-sync-status", serde_json::Value::Null);
            }
        })
    }
}

/// Whether a periodic cycle should run its callback and status event: always
/// while the feature is active, plus the first tick after it turns off.
fn should_report_cycle(was_active: bool, active: bool) -> bool {
    active || was_active
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod replicator_tests;

#[cfg(test)]
mod config_tests;

#[cfg(test)]
mod reconciliation_tests;

#[cfg(test)]
mod frontier_conflict_tests;
