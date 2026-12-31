//! Join codes: an enrolled device hands a new one a single pasteable code
//! carrying connector settings, their credentials, and a one-time
//! invitation to the group's keys. See `threestrands_sync_envelope`'s
//! `join_code` module for the code format and the signed objects.
//!
//! Flow:
//! 1. **Create** (inviter): publish a signed [`Invitation`] sealing the
//!    current epoch key to the invite X25519 key, record it (CID, expiry,
//!    invite public key — never the secret or the code text), return the
//!    code.
//! 2. **Redeem** (joiner): fetch the invitation by the code's CID, verify
//!    it against the code, open the epoch key, adopt the roster, and publish
//!    an [`InvitationRedemption`] signed by the invite key and the device
//!    key. The joiner can read at once.
//! 3. **Admit** (inviter, next cycle): the first valid redemption of an
//!    open, unexpired invitation is trusted and the inviter rotates the
//!    epoch. Every device applies that rotation through the existing path,
//!    admitting the joiner. Later redemptions are rejected. Expired and
//!    cancelled invitations also rotate, so a leaked code only ever opens
//!    data written before its invitation closed. Expired and cancelled
//!    invitation objects are deleted at once; a redeemed one stays until the
//!    code's expiry so members that sync later can verify the redemption.
//!
//! The inviter's clock is the one enforced; the joiner's expiry check is a
//! courtesy. Only the inviting device can admit.

use std::future::Future;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use futures::stream::{self, FuturesUnordered, StreamExt};

use serde::{Deserialize, Serialize};
use serde_bytes::ByteBuf;
use threestrands_sync_envelope::limits::{MLDSA_PUBLIC_KEY_LEN, MLKEM_PUBLIC_KEY_LEN};
use threestrands_sync_envelope::{
    compute_cid, decode_join_code, decode_signed_invitation, encode_join_code,
    encode_signed_invitation, encode_signed_invitation_redemption, generate_invite_secret,
    invite_hybrid_signing_key, invite_mldsa_seed, invite_mlkem_seed, invite_x25519_secret,
    is_valid_mldsa_public_key, is_valid_mlkem_public_key, mldsa_verifying_key_from_seed,
    mlkem_encapsulation_key_from_seed, sign_invitation, sign_invitation_redemption,
    try_open_sealed_box, verify_invitation, verify_invitation_redemption, HybridVerifyingKey,
    Invitation, InvitationRedemption, JoinCode, JoinConnector, SignedInvitation,
    SignedInvitationRedemption, VerifyingKey, X25519PublicKey, JOIN_CODE_VERSION,
};
use threestrands_sync_transport::{Cid as TransportCid, SyncTransport, TransportError};

use super::crypto::{
    adopt_epoch_key, open_earlier_epoch_keys, roster_entry_recipient, roster_entry_verifying_key,
    seal_earlier_epoch_keys, seal_to, EpochKeyStore,
};
use super::service::{protocol_marker_missing, require_not_started};
use super::{EnrollmentError, EnrollmentResult};
use crate::db::{
    rfc3339_from_ms, Database, DatabaseError, JoinCodeEnrollmentCommit, JoinCodeRosterEntry,
};
use crate::replicated_sync::{
    decode_id, encode_id, x25519_public_bytes, ConfiguredTransport, DeviceIdentity, LocalKeys,
};
use crate::sync_connectors::{
    Connector, ConnectorCredentials, ConnectorTarget, FolderConfig, TransportConfig,
    TransportSecrets, FOLDER_KIND, S3_KIND,
};

/// Shortest and longest join-code lifetime Settings may request, in hours.
/// The UI offers 1 hour, 24 hours, and 7 days.
pub const MIN_JOIN_CODE_HOURS: u32 = 1;
pub const MAX_JOIN_CODE_HOURS: u32 = 7 * 24;

/// How long a redemption whose invitation this device hasn't seen yet is
/// retried on later sweeps (the invitation may still be syncing in), after
/// which it is ignored for good: the longest code lifetime plus a day.
const REDEMPTION_RETRY_WINDOW_MS: i64 = (MAX_JOIN_CODE_HOURS as i64 + 24) * 3_600_000;

// ================================ API types ==================================

/// One connector to include in a new join code.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JoinCodeConnectorChoice {
    pub instance_id: String,
    pub include_credentials: bool,
}

/// A join code this device created, as Settings lists it. Never includes
/// the code text, which this device doesn't keep.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OutstandingJoinCode {
    pub invitation_cid: String,
    pub created_at: String,
    pub expires_at: String,
    /// `open`, `redeemed`, `expired`, or `cancelled`.
    pub status: String,
    pub redeemed_by_device_id: Option<String>,
    pub redeemed_by_name: Option<String>,
    /// Redemptions refused because the code was already used, expired, or
    /// cancelled.
    pub rejected_attempts: i64,
}

/// What a pasted join code contains, before anything is saved.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct JoinCodePreview {
    pub inviter_name: String,
    pub expires_at: String,
    /// By this device's clock.
    pub expired: bool,
    pub connectors: Vec<JoinCodeConnectorPreview>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct JoinCodeConnectorPreview {
    pub index: usize,
    pub kind: String,
    /// `false` for a connector kind this app version doesn't know; it is
    /// skipped when joining.
    pub supported: bool,
    pub location: String,
    pub label: Option<String>,
    pub credentials_included: bool,
    /// A shared folder: this device must choose its own copy.
    pub needs_folder: bool,
    pub folder_name: Option<String>,
    /// Credentials were left out of the code and this kind requires them.
    pub needs_credentials: bool,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JoinFolderChoice {
    pub connector_index: usize,
    pub path: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JoinCredentialsChoice {
    pub connector_index: usize,
    pub credentials: ConnectorCredentials,
}

/// Something Settings should tell the user about a join code.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct JoinCodeNotice {
    pub redemption_cid: String,
    /// `joined`: a device joined with a join code. `rejectedAttempt`: a
    /// device tried a code of ours that was already used, expired, or
    /// cancelled.
    pub kind: String,
    pub device_id: String,
    pub device_name: String,
    pub inviter_device_id: Option<String>,
    pub inviter_name: Option<String>,
    pub at: String,
}

/// A folder connector carries only a name hint: paths differ per device.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct FolderHint {
    folder_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    label: Option<String>,
}

// ================================= Helpers ===================================

fn folder_name(path: &str) -> String {
    std::path::Path::new(path)
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.to_string())
}

fn new_instance_id(kind: &str) -> String {
    format!("{kind}-{}", uuid::Uuid::new_v4())
}

/// Puts `bytes` on every transport; returns the instance ids that accepted.
async fn put_everywhere(
    transports: &[Arc<dyn SyncTransport>],
    cid: &str,
    bytes: &[u8],
) -> Vec<String> {
    let mut accepted = Vec::new();
    for transport in transports {
        if transport
            .put_object(&TransportCid(cid.to_string()), bytes)
            .await
            .is_ok()
        {
            accepted.push(transport.instance_id().0);
        }
    }
    accepted
}

async fn delete_everywhere(transports: &[Arc<dyn SyncTransport>], cid: &str) {
    for transport in transports {
        // Best effort: a provider deletion, not a logical one.
        let _ = transport
            .delete_object(&TransportCid(cid.to_string()))
            .await;
    }
}

// ================================== Create ===================================

struct InvitationPublication {
    database: Arc<Database>,
    cid: TransportCid,
    bytes: Vec<u8>,
    expires_at_ms: i64,
    foreground_complete: AtomicBool,
}

#[derive(PartialEq, Eq)]
enum InvitationAvailability {
    Available,
    Closed,
    Unknown,
}

struct InvitationCopy {
    name: String,
    transport: Option<Arc<dyn SyncTransport>>,
    result: Result<(), TransportError>,
}

impl InvitationPublication {
    fn availability(&self) -> InvitationAvailability {
        if crate::sync_policy::now_ms() > self.expires_at_ms {
            return InvitationAvailability::Closed;
        }
        // A redeemed invitation stays available until expiry so other
        // devices can verify the redemption.
        match self.database.has_publishable_invitation(&self.cid.0) {
            Ok(true) => InvitationAvailability::Available,
            Ok(false) => InvitationAvailability::Closed,
            Err(error) => {
                log::warn!(target: "replicated_sync", "checking whether an invitation is still open failed: {error}");
                InvitationAvailability::Unknown
            }
        }
    }

    async fn put(&self, transport: &dyn SyncTransport) -> Result<(), TransportError> {
        transport
            .put_object(&self.cid, &self.bytes)
            .await
            .map(|_| ())
    }

    async fn first_attempt(
        self: Arc<Self>,
        name: String,
        open: impl Future<Output = Option<Arc<dyn SyncTransport>>>,
    ) -> InvitationCopy {
        let transport = open.await.filter(|_| {
            !self.foreground_complete.load(Ordering::Acquire)
                || self.availability() == InvitationAvailability::Available
        });
        let result = match &transport {
            Some(transport) => self.put(transport.as_ref()).await,
            None => Err(TransportError::Permanent("Connector unavailable".into())),
        };
        InvitationCopy {
            name,
            transport,
            result,
        }
    }

    async fn finish_copy(&self, copy: InvitationCopy) {
        let Some(transport) = copy.transport else {
            return;
        };
        let mut result = copy.result;
        let mut attempts = 0;
        loop {
            match self.availability() {
                // Cancellation, expiry, or leaving can race a PUT that is
                // already in flight. Remove the copy after that PUT settles.
                InvitationAvailability::Closed => {
                    let _ = transport.delete_object(&self.cid).await;
                    return;
                }
                InvitationAvailability::Unknown => return,
                InvitationAvailability::Available => {}
            }
            if !matches!(result, Err(ref error) if error.is_retryable()) {
                return;
            }
            attempts += 1;
            let retry_delay = crate::backoff::retry_delay_secs(attempts) as u64;
            let remaining_ms = self
                .expires_at_ms
                .saturating_sub(crate::sync_policy::now_ms())
                .saturating_add(1)
                .max(0) as u64;
            tokio::time::sleep(
                Duration::from_secs(retry_delay).min(Duration::from_millis(remaining_ms)),
            )
            .await;
            if self.availability() == InvitationAvailability::Available {
                result = self.put(transport.as_ref()).await;
            }
        }
    }
}

/// Creates a join code for `choices`, valid for `expires_in_hours`.
pub async fn create_join_code<F>(
    database: &Arc<Database>,
    identity: &DeviceIdentity,
    keys: &LocalKeys,
    choices: &[JoinCodeConnectorChoice],
    expires_in_hours: u32,
    now_ms: i64,
    open_transport: impl Fn(ConfiguredTransport) -> F,
) -> EnrollmentResult<String>
where
    F: Future<Output = Option<Arc<dyn SyncTransport>>> + Send + 'static,
{
    if !(MIN_JOIN_CODE_HOURS..=MAX_JOIN_CODE_HOURS).contains(&expires_in_hours) {
        return Err(EnrollmentError::Invalid(format!(
            "A join code can last from {MIN_JOIN_CODE_HOURS} hour to {} days",
            MAX_JOIN_CODE_HOURS / 24
        )));
    }
    if choices.is_empty() {
        return Err(EnrollmentError::Invalid(
            "Choose at least one connector to include in the join code".to_string(),
        ));
    }
    let rows = database
        .configured_transports()
        .map_err(|error| EnrollmentError::Connector(error.to_string()))?;
    let mut connectors = Vec::with_capacity(choices.len());
    let mut selected_ids = Vec::with_capacity(choices.len());
    for choice in choices {
        let row = rows
            .iter()
            .find(|row| row.instance_id == choice.instance_id)
            .ok_or_else(|| {
                EnrollmentError::Connector(
                    "One of the chosen connectors no longer exists".to_string(),
                )
            })?;
        let config = row.config().ok_or_else(|| {
            EnrollmentError::Connector(
                "One of the chosen connectors can't be read by this version of ThreeStrands"
                    .to_string(),
            )
        })?;
        let config_json = match &config {
            TransportConfig::Folder(folder) => serde_json::to_string(&FolderHint {
                folder_name: folder_name(&folder.path),
                label: config.label().map(str::to_string),
            })
            .map_err(crate::db::serialization_error)?,
            _ => config
                .to_config_json()
                .map_err(EnrollmentError::Connector)?,
        };
        let secrets_json = if choice.include_credentials {
            TransportSecrets::load(config.kind(), &row.instance_id)
                .map_err(EnrollmentError::Keychain)?
                .map(|secrets| secrets.to_portable_json())
                .transpose()
                .map_err(EnrollmentError::Connector)?
        } else {
            None
        };
        connectors.push(JoinConnector {
            kind: config.kind().to_string(),
            config_json,
            secrets_json,
        });
        selected_ids.push(row.instance_id.clone());
    }

    let secret = generate_invite_secret();
    let expires_at_ms = now_ms + i64::from(expires_in_hours) * 3_600_000;
    let mut code = JoinCode {
        version: JOIN_CODE_VERSION,
        invite_secret: ByteBuf::from(secret.to_vec()),
        // Placeholder until the invitation is signed: validating the
        // code first catches oversized fields before generating the invitation keys.
        invitation_cid: compute_cid(b"placeholder"),
        inviter_name: database.self_device_name(identity)?,
        expires_at_ms,
        connectors,
    };
    encode_join_code(&code)?;

    let (recovery_ed25519, recovery_x25519, recovery_mlkem, recovery_mldsa) = database
        .recovery_public_keys()?
        .ok_or(EnrollmentError::MissingRecoveryKeys)?;
    let invite_signing_key = invite_hybrid_signing_key(&secret);
    let invite_vk = invite_signing_key.verifying_key();
    let invite_x25519_public = X25519PublicKey::from(&invite_x25519_secret(&secret)).to_bytes();
    let invite_mlkem_public = mlkem_encapsulation_key_from_seed(&invite_mlkem_seed(&secret));
    let invite_recipient =
        threestrands_sync_envelope::KemRecipient::new(invite_x25519_public, invite_mlkem_public);
    let invitation = Invitation {
        inviter_device_id: identity.device_id,
        invite_ed25519_public: ByteBuf::from(invite_vk.ed25519().to_bytes().to_vec()),
        invite_mldsa_public: ByteBuf::from(invite_vk.mldsa_bytes().to_vec()),
        invite_x25519_public: ByteBuf::from(invite_x25519_public.to_vec()),
        invite_mlkem_public: ByteBuf::from(invite_mlkem_public.to_vec()),
        key_epoch: keys.key_epoch,
        sealed_epoch_key: ByteBuf::from(seal_to(&invite_recipient, &keys.k_epoch)?),
        roster: database.full_roster_snapshot()?,
        recovery_ed25519_public: ByteBuf::from(recovery_ed25519.to_vec()),
        recovery_x25519_public: ByteBuf::from(recovery_x25519.to_vec()),
        recovery_mlkem_public: ByteBuf::from(recovery_mlkem.to_vec()),
        recovery_mldsa_public: ByteBuf::from(recovery_mldsa.to_vec()),
        created_at_ms: now_ms,
        expires_at_ms,
        earlier_epoch_keys: seal_earlier_epoch_keys(keys, &invite_recipient)?,
    };
    let signed = sign_invitation(&identity.hybrid_signing_key(), invitation)?;
    let bytes = encode_signed_invitation(&signed)?;
    let cid = compute_cid(&bytes);
    code.invitation_cid = cid.clone();
    let encoded = encode_join_code(&code)?;
    let publication = Arc::new(InvitationPublication {
        database: Arc::clone(database),
        cid: TransportCid(cid.clone()),
        bytes,
        expires_at_ms,
        foreground_complete: AtomicBool::new(false),
    });
    let mut selected = FuturesUnordered::new();
    let remaining = FuturesUnordered::new();
    for row in rows {
        let is_selected = selected_ids.contains(&row.instance_id);
        if !is_selected && !row.enabled {
            continue;
        }
        let name = row
            .config()
            .map(|config| {
                config
                    .label()
                    .map(str::to_string)
                    .unwrap_or_else(|| config.location())
            })
            .unwrap_or_else(|| row.instance_id.clone());
        let attempt = Arc::clone(&publication).first_attempt(name, open_transport(row));
        if is_selected {
            selected.push(attempt);
        } else {
            remaining.push(attempt);
        }
    }

    let mut completed = Vec::new();
    while let Some(copy) = selected.next().await {
        if copy.result.is_err() {
            completed.push(copy);
            continue;
        }
        let recorded = database.record_outgoing_invitation(
            &cid,
            &encode_id(identity.device_id.as_bytes()),
            &code.inviter_name,
            &invite_vk.ed25519().to_bytes(),
            invite_vk.mldsa_bytes(),
            now_ms,
            expires_at_ms,
        );
        let committed = recorded.is_ok();
        if !committed {
            // Without a local record, undo this write as well.
            completed.push(copy);
        }
        publication
            .foreground_complete
            .store(true, Ordering::Release);
        // Keep polling already-started writes so their final result can
        // be cleaned up if this invitation closes before they finish.
        let pending = stream::select(selected, stream::iter(completed));
        tokio::spawn(async move {
            if committed {
                stream::select(pending, remaining)
                    .for_each_concurrent(None, |copy| publication.finish_copy(copy))
                    .await;
            } else {
                pending
                    .for_each_concurrent(None, |copy| publication.finish_copy(copy))
                    .await;
            }
        });
        recorded?;
        return Ok(encoded);
    }

    // A failed request can have saved the object before its response was
    // lost. Clean up every attempted location even if none confirmed it.
    let failures = completed
        .iter()
        .map(|copy| copy.name.as_str())
        .collect::<Vec<_>>()
        .join(", ");
    stream::iter(completed)
        .for_each_concurrent(None, |copy| publication.finish_copy(copy))
        .await;
    Err(EnrollmentError::InvitationPublishFailed(failures))
}

// ================================== Preview ==================================

fn connector_preview(index: usize, connector: &JoinConnector) -> JoinCodeConnectorPreview {
    let credentials_included = connector.secrets_json.is_some();
    let unsupported = JoinCodeConnectorPreview {
        index,
        kind: connector.kind.clone(),
        supported: false,
        location: String::new(),
        label: None,
        credentials_included,
        needs_folder: false,
        folder_name: None,
        needs_credentials: false,
    };
    if connector.kind == FOLDER_KIND {
        let Ok(hint) = serde_json::from_str::<FolderHint>(&connector.config_json) else {
            return unsupported;
        };
        return JoinCodeConnectorPreview {
            supported: true,
            location: hint.folder_name.clone(),
            label: hint.label,
            needs_folder: true,
            folder_name: Some(hint.folder_name),
            ..unsupported
        };
    }
    let Some(config) = TransportConfig::from_row(&connector.kind, &connector.config_json) else {
        return unsupported;
    };
    JoinCodeConnectorPreview {
        supported: true,
        location: config.location(),
        label: config.label().map(str::to_string),
        needs_credentials: connector.kind == S3_KIND && !credentials_included,
        ..unsupported
    }
}

/// Parses pasted code text without side effects.
pub fn preview_join_code(text: &str, now_ms: i64) -> EnrollmentResult<JoinCodePreview> {
    let code = decode_join_code(text)?;
    Ok(JoinCodePreview {
        inviter_name: code.inviter_name.clone(),
        expires_at: rfc3339_from_ms(code.expires_at_ms),
        expired: now_ms > code.expires_at_ms,
        connectors: code
            .connectors
            .iter()
            .enumerate()
            .map(|(index, connector)| connector_preview(index, connector))
            .collect(),
    })
}

// ================================== Redeem ===================================

/// The connectors a code describes, completed with this device's folder
/// choices and any credentials the code left out. Unsupported kinds are
/// skipped.
pub fn prepare_join_connectors(
    code: &JoinCode,
    folders: &[JoinFolderChoice],
    credentials: Vec<JoinCredentialsChoice>,
) -> EnrollmentResult<Vec<(TransportConfig, Option<TransportSecrets>)>> {
    let mut provided: std::collections::HashMap<usize, ConnectorCredentials> = credentials
        .into_iter()
        .map(|choice| (choice.connector_index, choice.credentials))
        .collect();
    let mut prepared = Vec::new();
    for (index, connector) in code.connectors.iter().enumerate() {
        let config = if connector.kind == FOLDER_KIND {
            let Ok(hint) = serde_json::from_str::<FolderHint>(&connector.config_json) else {
                continue;
            };
            let choice = folders
                .iter()
                .find(|choice| choice.connector_index == index)
                .ok_or_else(|| {
                    EnrollmentError::Invalid(format!(
                        "Choose this device's copy of the shared folder \"{}\".",
                        hint.folder_name
                    ))
                })?;
            TransportConfig::Folder(FolderConfig {
                path: choice.path.clone(),
                label: hint.label,
            })
        } else {
            match TransportConfig::from_row(&connector.kind, &connector.config_json) {
                Some(config) => config,
                None => continue,
            }
        };
        let secrets = match (provided.remove(&index), &connector.secrets_json) {
            (Some(credentials), _) => Some(
                credentials
                    .into_secrets()
                    .map_err(EnrollmentError::Connector)?,
            ),
            (None, Some(json)) => Some(
                TransportSecrets::from_portable_json(&connector.kind, json)
                    .map_err(EnrollmentError::Connector)?,
            ),
            (None, None) => None,
        };
        config
            .validate("join", secrets.as_ref())
            .map_err(EnrollmentError::Connector)?;
        prepared.push((config, secrets));
    }
    if prepared.is_empty() {
        return Err(EnrollmentError::Connector(
            "None of the connectors in this join code work with this version of ThreeStrands. Update this app, then paste it again."
                .to_string(),
        ));
    }
    Ok(prepared)
}

/// An invitation fetched by the code's CID and verified against the code.
pub struct OpenedInvitation {
    signed: SignedInvitation,
    k_epoch: [u8; 32],
    earlier_epoch_keys: Vec<(u32, [u8; 32])>,
}

/// Checks fetched bytes against the code: exactly the CID it names, signed
/// by the inviter in its own roster, carrying the invite keys the code's
/// secret derives, and sealing an epoch key that secret opens.
pub fn verify_fetched_invitation(
    bytes: &[u8],
    code: &JoinCode,
) -> EnrollmentResult<OpenedInvitation> {
    let damaged = || EnrollmentError::InvitationDamaged;
    if compute_cid(bytes) != code.invitation_cid {
        return Err(damaged());
    }
    let signed = decode_signed_invitation(bytes).map_err(|_| damaged())?;
    let invitation = &signed.invitation;
    let inviter = invitation
        .roster
        .iter()
        .find(|entry| entry.device_id == invitation.inviter_device_id && entry.status == "active")
        .ok_or_else(damaged)?;
    let inviter_key = roster_entry_verifying_key(inviter).map_err(|_| damaged())?;
    verify_invitation(&inviter_key, &signed).map_err(|_| damaged())?;
    let secret = code.invite_secret();
    let expected_vk = invite_hybrid_signing_key(&secret).verifying_key();
    let expected_ed25519 = expected_vk.ed25519().to_bytes();
    let expected_mldsa = mldsa_verifying_key_from_seed(&invite_mldsa_seed(&secret));
    let x25519_secret = invite_x25519_secret(&secret);
    let mlkem_seed = invite_mlkem_seed(&secret);
    let expected_x25519 = X25519PublicKey::from(&x25519_secret).to_bytes();
    let expected_mlkem = mlkem_encapsulation_key_from_seed(&mlkem_seed);
    if invitation.invite_ed25519_public.as_slice() != expected_ed25519
        || invitation.invite_mldsa_public.as_slice() != expected_mldsa
        || invitation.invite_x25519_public.as_slice() != expected_x25519
        || invitation.invite_mlkem_public.as_slice() != expected_mlkem
    {
        return Err(damaged());
    }
    let k_epoch: [u8; 32] = try_open_sealed_box(
        &x25519_secret.to_bytes(),
        &mlkem_seed,
        &invitation.sealed_epoch_key,
    )
    .and_then(|bytes| bytes.try_into().ok())
    .ok_or_else(damaged)?;
    let earlier_epoch_keys = open_earlier_epoch_keys(
        &x25519_secret.to_bytes(),
        &mlkem_seed,
        &invitation.earlier_epoch_keys,
    )
    .ok_or_else(damaged)?;
    Ok(OpenedInvitation {
        signed,
        k_epoch,
        earlier_epoch_keys,
    })
}

pub const INVITATION_NOT_FOUND: &str = "Couldn't find this join code's invitation in its connectors. If it uses a shared folder, check that you chose the right folder and that your sync app has finished downloading, then try again.";
pub const CREDENTIALS_REJECTED: &str = "Storage rejected the credentials for this join code's connector. Check the access key, or ask for a new join code.";
pub const STORAGE_UNREACHABLE: &str =
    "Couldn't reach this join code's storage. Check your connection, then try again.";

/// Fetches and verifies the invitation from the first transport that has
/// it. When none does, the error says why, most specific first: an object
/// that doesn't match the code, storage that rejected the credentials,
/// storage that couldn't be reached, or simply no invitation there.
pub async fn find_invitation(
    code: &JoinCode,
    transports: &[Arc<dyn SyncTransport>],
) -> EnrollmentResult<OpenedInvitation> {
    let mut mismatch = None;
    let mut credentials_rejected = false;
    let mut unreachable = false;
    for transport in transports {
        let bytes = match transport
            .get_object(&TransportCid(code.invitation_cid.clone()))
            .await
        {
            Ok(bytes) => bytes,
            Err(TransportError::Authentication(_)) => {
                credentials_rejected = true;
                continue;
            }
            Err(TransportError::Transient(_) | TransportError::Quota(_)) => {
                unreachable = true;
                continue;
            }
            Err(_) => continue,
        };
        match verify_fetched_invitation(&bytes, code) {
            Ok(opened) => return Ok(opened),
            Err(error) => mismatch = Some(error),
        }
    }
    Err(mismatch.unwrap_or(if credentials_rejected {
        EnrollmentError::CredentialsRejected
    } else if unreachable {
        EnrollmentError::StorageUnreachable
    } else {
        EnrollmentError::InvitationNotFound
    }))
}

struct ValidatedRosterEntry {
    device_id: [u8; 16],
    verifying_key: VerifyingKey,
    mldsa_public: [u8; MLDSA_PUBLIC_KEY_LEN],
    x25519_public: [u8; 32],
    mlkem_public: [u8; MLKEM_PUBLIC_KEY_LEN],
    revoked: bool,
}

struct ValidatedInvitationKeys {
    roster: Vec<ValidatedRosterEntry>,
    recovery_ed25519: [u8; 32],
    recovery_x25519: [u8; 32],
    recovery_mlkem: [u8; MLKEM_PUBLIC_KEY_LEN],
    recovery_mldsa: [u8; MLDSA_PUBLIC_KEY_LEN],
}

fn validate_invitation_keys(invitation: &Invitation) -> EnrollmentResult<ValidatedInvitationKeys> {
    let mut roster = Vec::with_capacity(invitation.roster.len());
    for entry in &invitation.roster {
        let verifying_key = roster_entry_verifying_key(entry)?;
        let recipient = roster_entry_recipient(entry)?;
        roster.push(ValidatedRosterEntry {
            device_id: *entry.device_id.as_bytes(),
            verifying_key: *verifying_key.ed25519(),
            mldsa_public: *verifying_key.mldsa_bytes(),
            x25519_public: recipient.x25519_public,
            mlkem_public: recipient.mlkem_public,
            revoked: entry.status == "revoked",
        });
    }
    let recovery_ed25519: [u8; 32] = invitation
        .recovery_ed25519_public
        .as_slice()
        .try_into()
        .map_err(|_| EnrollmentError::MalformedKey("Invalid recovery key"))?;
    let recovery_x25519: [u8; 32] = invitation
        .recovery_x25519_public
        .as_slice()
        .try_into()
        .map_err(|_| EnrollmentError::MalformedKey("Invalid recovery key"))?;
    let recovery_mlkem: [u8; MLKEM_PUBLIC_KEY_LEN] = invitation
        .recovery_mlkem_public
        .as_slice()
        .try_into()
        .map_err(|_| EnrollmentError::MalformedKey("Invalid recovery key"))?;
    if !is_valid_mlkem_public_key(&recovery_mlkem) {
        return Err(EnrollmentError::MalformedKey("Invalid recovery key"));
    }
    let recovery_mldsa: [u8; MLDSA_PUBLIC_KEY_LEN] = invitation
        .recovery_mldsa_public
        .as_slice()
        .try_into()
        .map_err(|_| EnrollmentError::MalformedKey("Invalid recovery key"))?;
    if !is_valid_mldsa_public_key(&recovery_mldsa) {
        return Err(EnrollmentError::MalformedKey("Invalid recovery key"));
    }
    Ok(ValidatedInvitationKeys {
        roster,
        recovery_ed25519,
        recovery_x25519,
        recovery_mlkem,
        recovery_mldsa,
    })
}

async fn publish_redemption(
    database: &Database,
    identity: &DeviceIdentity,
    code: &JoinCode,
    transports: &[Arc<dyn SyncTransport>],
    now_ms: i64,
) -> EnrollmentResult<String> {
    let self_x25519_public = x25519_public_bytes(&identity.x25519_secret);
    let redemption = InvitationRedemption {
        invitation_cid: code.invitation_cid.clone(),
        device_id: identity.device_id,
        ed25519_public: ByteBuf::from(identity.verifying_key.to_bytes().to_vec()),
        x25519_public: ByteBuf::from(self_x25519_public.to_vec()),
        mlkem_public: ByteBuf::from(identity.mlkem_public.to_vec()),
        mldsa_public: ByteBuf::from(identity.mldsa_public.to_vec()),
        device_name: database.self_device_name(identity)?,
        created_at_ms: now_ms,
    };
    let signed = sign_invitation_redemption(
        &invite_hybrid_signing_key(&code.invite_secret()),
        &identity.hybrid_signing_key(),
        redemption,
    )?;
    let bytes = encode_signed_invitation_redemption(&signed)?;
    let redemption_cid = compute_cid(&bytes);
    if put_everywhere(transports, &redemption_cid, &bytes)
        .await
        .is_empty()
    {
        return Err(EnrollmentError::PublishFailed(
            "Couldn't reach any of this join code's connectors to finish joining. Try again.",
        ));
    }
    Ok(redemption_cid)
}

#[allow(clippy::too_many_arguments)]
fn persist_redemption_local(
    database: &Database,
    identity: &DeviceIdentity,
    epoch_keys: &dyn EpochKeyStore,
    code: &JoinCode,
    opened: &OpenedInvitation,
    validated: &ValidatedInvitationKeys,
    redemption_cid: &str,
    now_ms: i64,
) -> EnrollmentResult<()> {
    let invitation = &opened.signed.invitation;
    let self_x25519_public = x25519_public_bytes(&identity.x25519_secret);
    epoch_keys.store(invitation.key_epoch, &opened.k_epoch)?;
    let mut activated_epochs = vec![invitation.key_epoch];
    for (key_epoch, key) in &opened.earlier_epoch_keys {
        if adopt_epoch_key(epoch_keys, *key_epoch, key)? {
            activated_epochs.push(*key_epoch);
        }
    }
    let roster: Vec<JoinCodeRosterEntry<'_>> = validated
        .roster
        .iter()
        .map(|entry| JoinCodeRosterEntry {
            device_id: &entry.device_id,
            verifying_key: &entry.verifying_key,
            x25519_public: &entry.x25519_public,
            mlkem_public: &entry.mlkem_public,
            mldsa_public: &entry.mldsa_public,
            revoked: entry.revoked,
        })
        .collect();
    database.commit_join_code_enrollment(JoinCodeEnrollmentCommit {
        self_device_id: identity.device_id.as_bytes(),
        self_verifying_key: &identity.verifying_key,
        self_x25519_public: &self_x25519_public,
        self_mlkem_public: &identity.mlkem_public,
        self_mldsa_public: &identity.mldsa_public,
        roster: &roster,
        recovery_ed25519: &validated.recovery_ed25519,
        recovery_x25519: &validated.recovery_x25519,
        recovery_mlkem: &validated.recovery_mlkem,
        recovery_mldsa: &validated.recovery_mldsa,
        active_epoch: invitation.key_epoch,
        activated_epochs: &activated_epochs,
        invitation_cid: &code.invitation_cid,
        inviter_device_id: &encode_id(invitation.inviter_device_id.as_bytes()),
        inviter_name: &code.inviter_name,
        now_ms,
        expires_at_ms: code.expires_at_ms,
        redemption_cid,
    })?;
    Ok(())
}

fn deduplicate_prepared_connectors(
    prepared: Vec<(TransportConfig, Option<TransportSecrets>)>,
) -> Vec<(TransportConfig, Option<TransportSecrets>)> {
    let mut seen = std::collections::HashSet::<ConnectorTarget>::new();
    prepared
        .into_iter()
        .filter(|(config, _)| seen.insert(config.target()))
        .collect()
}

pub(super) enum JoinConnectorRollback {
    Added(String),
    Updated {
        instance_id: String,
        kind: String,
        config_json: String,
        enabled: bool,
        previous_secrets: Option<TransportSecrets>,
    },
}

/// Undoes connector changes from a failed join, newest first. Every entry
/// (and both the row and secret of an updated connector) is attempted even
/// if an earlier step fails; returns `Err` describing every failure so
/// callers never treat an incomplete rollback as a clean one.
pub(super) fn rollback_join_connectors(
    database: &Database,
    rollbacks: Vec<JoinConnectorRollback>,
) -> Result<(), String> {
    let mut failures = Vec::new();
    for rollback in rollbacks.into_iter().rev() {
        match rollback {
            JoinConnectorRollback::Added(instance_id) => {
                if let Err(error) = database.remove_transport(&instance_id) {
                    failures.push(format!("removing added connector {instance_id}: {error}"));
                }
            }
            JoinConnectorRollback::Updated {
                instance_id,
                kind,
                config_json,
                enabled,
                previous_secrets,
            } => {
                if let Err(error) =
                    database.restore_transport_row(&instance_id, &kind, &config_json, enabled)
                {
                    failures.push(format!("restoring connector row {instance_id}: {error}"));
                }
                let secret_result = match previous_secrets {
                    Some(secrets) => secrets.store(&instance_id),
                    None => TransportSecrets::delete(&kind, &instance_id),
                };
                if let Err(error) = secret_result {
                    failures.push(format!(
                        "restoring credentials for connector {instance_id}: {error}"
                    ));
                }
            }
        }
    }
    if failures.is_empty() {
        Ok(())
    } else {
        Err(failures.join("; "))
    }
}

/// Runs [`rollback_join_connectors`] after a join failure and builds the
/// error to return: the original error if rollback succeeded, or an error
/// naming both failures when rollback left work undone.
fn rollback_after_join_failure(
    database: &Database,
    rollbacks: Vec<JoinConnectorRollback>,
    error: EnrollmentError,
) -> EnrollmentError {
    match rollback_join_connectors(database, rollbacks) {
        Ok(()) => error,
        Err(rollback_error) => {
            log::error!(
                target: "replicated_sync",
                "join-code connector rollback failed after error ({error}): {rollback_error}"
            );
            EnrollmentError::Connector(format!(
                "The join failed ({error}) and restoring the previous connectors also failed: {rollback_error}. Check your connectors in Settings before trying again."
            ))
        }
    }
}

/// The whole join: parse, check, open the code's connectors, verify the
/// invitation, publish the redemption, then persist connectors, keys, and
/// enrollment state. Nothing is saved to local connectors unless the
/// redemption publishes; any later persistence failure removes added
/// connectors and restores reused ones (rows and keychain secrets) to their
/// prior state, and reports any rollback failure it couldn't undo.
pub async fn join_with_code(
    database: &Database,
    identity: &DeviceIdentity,
    epoch_keys: &dyn EpochKeyStore,
    text: &str,
    folders: &[JoinFolderChoice],
    credentials: Vec<JoinCredentialsChoice>,
    now_ms: i64,
) -> EnrollmentResult<()> {
    let code = decode_join_code(text)?;
    require_not_started(database)?;
    if now_ms > code.expires_at_ms {
        return Err(EnrollmentError::JoinCodeExpired);
    }
    let prepared =
        deduplicate_prepared_connectors(prepare_join_connectors(&code, folders, credentials)?);
    let mut opened_connectors = Vec::with_capacity(prepared.len());
    let mut transports: Vec<Arc<dyn SyncTransport>> = Vec::with_capacity(prepared.len());
    let mut open_error = None;
    for (config, secrets) in prepared {
        let instance_id = new_instance_id(config.kind());
        match Connector::open(&instance_id, &config, secrets.clone()).await {
            Ok(connector) => {
                transports.push(connector.into_transport());
                opened_connectors.push((instance_id, config, secrets));
            }
            Err(error) => open_error = Some(EnrollmentError::Connector(error)),
        }
    }
    if transports.is_empty() {
        return Err(open_error.unwrap_or_else(|| {
            EnrollmentError::Connector(
                "Couldn't open any of this join code's connectors".to_string(),
            )
        }));
    }
    let opened = find_invitation(&code, &transports).await?;
    if protocol_marker_missing(&transports).await {
        return Err(EnrollmentError::LegacySpace);
    }
    let validated = validate_invitation_keys(&opened.signed.invitation)?;
    let redemption_cid = publish_redemption(database, identity, &code, &transports, now_ms).await?;

    // Clear pre-existing duplicates so reusing a matching row won't be
    // rejected by duplicate-target checks against a stale second row.
    database
        .deduplicate_transports()
        .map_err(EnrollmentError::Connector)?;
    let existing_rows = database
        .configured_transports()
        .map_err(|error| EnrollmentError::Connector(error.to_string()))?;

    let mut rollbacks: Vec<JoinConnectorRollback> = Vec::with_capacity(opened_connectors.len());
    for (instance_id, config, secrets) in &opened_connectors {
        if let Some(existing_row) = existing_rows.iter().find(|row| {
            row.config()
                .is_some_and(|existing| existing.same_target(config))
        }) {
            let mut merged_config = config.clone();
            if let Some(existing_label) = existing_row
                .config()
                .and_then(|existing| existing.label().map(str::to_string))
            {
                merged_config.set_label(Some(&existing_label));
            }
            // Back up the secret before touching the connector. A keychain
            // read error is not "no secret": overwriting now could destroy
            // credentials we cannot restore.
            let previous_secrets =
                match TransportSecrets::load(&existing_row.kind, &existing_row.instance_id) {
                    Ok(secrets) => secrets,
                    Err(error) => {
                        return Err(rollback_after_join_failure(
                            database,
                            rollbacks,
                            EnrollmentError::Keychain(error),
                        ));
                    }
                };
            // Record rollback before add_transport: it updates the DB row
            // before the keychain, so even a failed call can have written
            // part of this connector.
            rollbacks.push(JoinConnectorRollback::Updated {
                instance_id: existing_row.instance_id.clone(),
                kind: existing_row.kind.clone(),
                config_json: existing_row.config_json.clone(),
                enabled: existing_row.enabled,
                previous_secrets,
            });
            if let Err(error) =
                database.add_transport(&existing_row.instance_id, &merged_config, secrets.as_ref())
            {
                return Err(rollback_after_join_failure(
                    database,
                    rollbacks,
                    EnrollmentError::Connector(error),
                ));
            }
        } else {
            // Likewise, a failed add_transport may have inserted the row
            // before its secret write failed; record it so rollback removes it.
            rollbacks.push(JoinConnectorRollback::Added(instance_id.clone()));
            if let Err(error) = database.add_transport(instance_id, config, secrets.as_ref()) {
                return Err(rollback_after_join_failure(
                    database,
                    rollbacks,
                    EnrollmentError::Connector(error),
                ));
            }
        }
    }
    if let Err(error) = persist_redemption_local(
        database,
        identity,
        epoch_keys,
        &code,
        &opened,
        &validated,
        &redemption_cid,
        now_ms,
    ) {
        return Err(rollback_after_join_failure(database, rollbacks, error));
    }
    Ok(())
}

// =============================== Sweep hooks =================================

/// What the enrollment sweep should do with one join-code control object.
pub(super) enum JoinObjectOutcome {
    /// Handled (or deliberately ignored): mark it seen.
    Done,
    /// Its invitation hasn't reached this device yet: look again next sweep.
    RetryLater,
}

/// Another device's invitation: remembered (with its invite public key) so
/// this device can recognize the joiner's redemption and show who joined.
/// Only invitations signed by a device already in this device's roster
/// count.
pub(super) fn apply_incoming_invitation(
    database: &Database,
    identity: &DeviceIdentity,
    signed: SignedInvitation,
    cid: &str,
) -> EnrollmentResult<()> {
    let invitation = &signed.invitation;
    if invitation.inviter_device_id == identity.device_id {
        return Ok(());
    }
    let roster = database.known_device_roster()?;
    let Some((_, inviter_key)) = roster
        .iter()
        .find(|(device_id, _)| *device_id == invitation.inviter_device_id)
    else {
        return Ok(());
    };
    if verify_invitation(inviter_key, &signed).is_err() {
        log::debug!(target: "replicated_sync", "ignoring invitation {cid}: invalid signature");
        return Ok(());
    }
    database.record_observed_invitation(
        cid,
        &encode_id(invitation.inviter_device_id.as_bytes()),
        &invitation.invite_ed25519_public,
        &invitation.invite_mldsa_public,
        invitation.created_at_ms,
        invitation.expires_at_ms,
    )?;
    Ok(())
}

/// A joiner's redemption. The inviter queues it for [`process_join_codes`]
/// to admit or reject; every other group member records it so it can show
/// who joined once the admission rotation arrives.
pub(super) fn apply_incoming_redemption(
    database: &Database,
    identity: &DeviceIdentity,
    signed: SignedInvitationRedemption,
    cid: &str,
    now_ms: i64,
) -> EnrollmentResult<JoinObjectOutcome> {
    let redemption = &signed.redemption;
    if redemption.device_id == identity.device_id {
        return Ok(JoinObjectOutcome::Done);
    }
    let invitation = database.invitation_for_redemption(&redemption.invitation_cid)?;
    let Some((direction, Some(invite_ed), Some(invite_ml), inviter_device_id)) = invitation else {
        let still_syncing = invitation.is_none()
            && now_ms
                < redemption
                    .created_at_ms
                    .saturating_add(REDEMPTION_RETRY_WINDOW_MS);
        return Ok(if still_syncing {
            JoinObjectOutcome::RetryLater
        } else {
            JoinObjectOutcome::Done
        });
    };
    if direction == "incoming" {
        return Ok(JoinObjectOutcome::Done);
    }
    let Ok(invite_ed): Result<[u8; 32], _> = invite_ed.try_into() else {
        return Ok(JoinObjectOutcome::Done);
    };
    let Ok(invite_ml): Result<[u8; MLDSA_PUBLIC_KEY_LEN], _> = invite_ml.try_into() else {
        return Ok(JoinObjectOutcome::Done);
    };
    let Ok(invite_key) = HybridVerifyingKey::from_bytes(&invite_ed, &invite_ml) else {
        return Ok(JoinObjectOutcome::Done);
    };
    if verify_invitation_redemption(&invite_key, &signed).is_err() {
        log::debug!(target: "replicated_sync", "ignoring redemption {cid}: invalid signature");
        return Ok(JoinObjectOutcome::Done);
    }
    let state = if direction == "outgoing" {
        "pending"
    } else {
        "observed"
    };
    database.record_redemption(crate::db::RedemptionRecord {
        redemption_cid: cid,
        invitation_cid: &redemption.invitation_cid,
        inviter_device_id: &inviter_device_id,
        device_id: &encode_id(redemption.device_id.as_bytes()),
        ed25519_public: &redemption.ed25519_public,
        x25519_public: &redemption.x25519_public,
        mlkem_public: &redemption.mlkem_public,
        mldsa_public: &redemption.mldsa_public,
        device_name: &redemption.device_name,
        created_at_ms: redemption.created_at_ms,
        state,
        received_at_ms: now_ms,
    })?;
    Ok(JoinObjectOutcome::Done)
}

/// On the joiner: once a rotation lists this device as active, its join
/// is complete.
pub(super) fn note_admission_if_listed(
    database: &Database,
    identity: &DeviceIdentity,
    roster: &[threestrands_sync_envelope::RosterEntry],
) -> EnrollmentResult<()> {
    if roster
        .iter()
        .any(|entry| entry.device_id == identity.device_id && entry.status == "active")
    {
        database.mark_incoming_invitations_admitted()?;
    }
    Ok(())
}

// ============================ Inviter maintenance ============================

/// On the inviter, once per sync cycle: admits the first valid redemption
/// of each open, unexpired invitation, rejects the rest, expires old
/// invitations, then rotates once if anything closed. Returns whether it
/// rotated, so the caller reloads its keys.
pub async fn process_join_codes(
    database: &Database,
    identity: &DeviceIdentity,
    keys: &LocalKeys,
    epoch_keys: &dyn EpochKeyStore,
    transports: &[Arc<dyn SyncTransport>],
    now_ms: i64,
) -> EnrollmentResult<bool> {
    let pending = database.pending_redemptions()?;

    let mut rotate = false;
    let mut closed = Vec::new();
    for (
        redemption_cid,
        invitation_cid,
        device_id_hex,
        ed25519_public,
        x25519_public,
        mlkem_public,
        mldsa_public,
        device_name,
    ) in pending
    {
        let (status, expires_at_ms) = database.invitation_status_and_expiry(&invitation_cid)?;
        let already_known = database.device_known(&device_id_hex)?;
        let keys_valid = <[u8; 32]>::try_from(ed25519_public.as_slice())
            .ok()
            .and_then(|bytes| VerifyingKey::from_bytes(&bytes).ok())
            .zip(<[u8; 32]>::try_from(x25519_public.as_slice()).ok())
            .and_then(|(verifying_key, x25519)| {
                let mlkem: [u8; MLKEM_PUBLIC_KEY_LEN] = mlkem_public.as_slice().try_into().ok()?;
                let mldsa: [u8; MLDSA_PUBLIC_KEY_LEN] = mldsa_public.as_slice().try_into().ok()?;
                (is_valid_mlkem_public_key(&mlkem) && is_valid_mldsa_public_key(&mldsa))
                    .then_some((verifying_key, x25519, mlkem, mldsa))
            });
        // A redemption may never take over an existing device id: that
        // would replace a trusted device's keys.
        let admit = status == "open" && now_ms <= expires_at_ms && !already_known;
        match (admit, keys_valid) {
            (true, Some((verifying_key, x25519, mlkem, mldsa))) => {
                let device_id = decode_id(&device_id_hex).map_err(DatabaseError::Corrupt)?;
                database.trust_device_keys(&device_id, &verifying_key, &x25519, &mlkem, &mldsa)?;
                if !device_name.trim().is_empty() {
                    database.materialize_device_name(&device_id_hex, Some(device_name.trim()))?;
                }
                database.admit_redemption(&invitation_cid, &device_id_hex, &redemption_cid)?;
                // The invitation object stays until the code's own expiry
                // so group members that sync later can still verify this
                // redemption; see the cleanup below.
                rotate = true;
            }
            _ => {
                database.reject_redemption(&redemption_cid)?;
            }
        }
    }

    let expired = database.open_invitations_expired_by(now_ms)?;
    for invitation_cid in expired {
        database.expire_invitation(&invitation_cid)?;
        rotate = true;
        closed.push(invitation_cid);
    }

    // Redeemed invitations are deleted once their code would have expired.
    // After the admission rotation the sealed key inside only opens data
    // written before it, so keeping the object that long costs little.
    let redeemed_past_expiry = database.redeemed_invitations_expired_by(now_ms)?;
    closed.extend(redeemed_past_expiry);

    if rotate {
        super::rotate_epoch(database, identity, keys, epoch_keys, transports, None).await?;
    }
    for invitation_cid in closed {
        delete_everywhere(transports, &invitation_cid).await;
        mark_object_deleted(database, &invitation_cid)?;
    }
    Ok(rotate)
}

/// Cancels an open join code: closes it, rotates, and deletes its
/// invitation object.
pub async fn cancel_join_code(
    database: &Database,
    identity: &DeviceIdentity,
    keys: &LocalKeys,
    epoch_keys: &dyn EpochKeyStore,
    transports: &[Arc<dyn SyncTransport>],
    invitation_cid: &str,
) -> EnrollmentResult<()> {
    let changed = database.cancel_open_invitation(invitation_cid)?;
    if changed == 0 {
        return Err(EnrollmentError::JoinCodeNotOpen);
    }
    super::rotate_epoch(database, identity, keys, epoch_keys, transports, None).await?;
    delete_everywhere(transports, invitation_cid).await;
    mark_object_deleted(database, invitation_cid)
}

fn mark_object_deleted(database: &Database, invitation_cid: &str) -> EnrollmentResult<()> {
    database.mark_invitation_object_deleted(invitation_cid)?;
    Ok(())
}

// ============================ Listing and notices ============================
