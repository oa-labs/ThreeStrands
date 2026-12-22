//! S/MIME signing identities and per-identity signing preferences.
//! The settings and compose UI (a later bead) reads candidates and
//! preferences here; signing itself happens in the queue/schedule
//! paths, never from these commands.

use std::time::SystemTime;

use serde::Serialize;
use tauri::State;

use crate::{AppError, AppResult, AppState};

/// One signable certificate for an address, as the UI shows it.
/// Carries metadata only — never key material or certificate bytes
/// beyond the fingerprint the preference pins.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SigningCandidateView {
    pub fingerprint: String,
    pub subject: String,
    pub issuer: String,
    pub not_before: String,
    pub not_after: String,
    pub key_kind: &'static str,
}

impl From<&crate::smime::sign::SigningCandidate> for SigningCandidateView {
    fn from(candidate: &crate::smime::sign::SigningCandidate) -> Self {
        use crate::smime::sign::SigningKeyKind;
        Self {
            fingerprint: candidate.fingerprint.clone(),
            subject: candidate.subject.clone(),
            issuer: candidate.issuer.clone(),
            not_before: rfc3339(candidate.not_before),
            not_after: rfc3339(candidate.not_after),
            key_kind: match candidate.key_kind {
                SigningKeyKind::Rsa => "rsa",
                SigningKeyKind::EcP256 => "ecdsaP256",
                SigningKeyKind::EcP384 => "ecdsaP384",
            },
        }
    }
}

fn rfc3339(instant: SystemTime) -> String {
    chrono::DateTime::<chrono::Utc>::from(instant).to_rfc3339()
}

/// The signing identities available for one sending address, and
/// whether this platform has an identity store at all. A platform
/// with a store but no certificate for the address answers
/// `storeAvailable: true` with no candidates — the UI words that as
/// "No signing certificate for this address", distinct from no
/// store.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SigningIdentities {
    pub store_available: bool,
    pub candidates: Vec<SigningCandidateView>,
}

#[tauri::command]
pub(crate) async fn signing_identities(address: String) -> AppResult<SigningIdentities> {
    // Enumerating the OS key store can block on a system prompt, so
    // it runs on a blocking thread, never on the async runtime.
    tokio::task::spawn_blocking(move || {
        let store = crate::smime::sign::platform_store();
        crate::smime::sign::signing_identities(store.as_deref(), &address, SystemTime::now())
            .map(|(store_available, candidates)| SigningIdentities {
                store_available,
                candidates: candidates.iter().map(SigningCandidateView::from).collect(),
            })
            .map_err(|error| AppError::message(error.to_string()))
    })
    .await
    .map_err(|error| AppError::message(format!("Signing identity lookup failed: {error}")))?
}

/// The signing preference for one sending identity. An identity the
/// user never configured reads as the default: don't sign, no pin.
#[tauri::command(async)]
pub(crate) fn get_signing_preferences(
    account: String,
    address: String,
    state: State<'_, AppState>,
) -> AppResult<crate::db::SigningPreference> {
    match state.database.signing_preference(&account, &address)? {
        Some(preference) => Ok(preference),
        None => Ok(crate::db::SigningPreference {
            account_id: account,
            address: crate::db::signing_preferences::signing_address_key(&address),
            sign_by_default: false,
            certificate_fingerprint: None,
        }),
    }
}

/// Stores the signing preference for one sending identity (sign by
/// default, and optionally the pinned certificate fingerprint) and
/// returns what was stored.
#[tauri::command(async)]
pub(crate) fn set_signing_preferences(
    account: String,
    address: String,
    sign_by_default: bool,
    certificate_fingerprint: Option<String>,
    state: State<'_, AppState>,
) -> AppResult<crate::db::SigningPreference> {
    Ok(state.database.set_signing_preference(
        &account,
        &address,
        sign_by_default,
        certificate_fingerprint.as_deref(),
    )?)
}
