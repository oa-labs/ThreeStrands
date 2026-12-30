//! S/MIME signing identities and per-identity signing preferences.
//! The settings and compose UI (a later bead) reads candidates and
//! preferences here; signing itself happens in the queue/schedule
//! paths, never from these commands.

use std::time::SystemTime;

use serde::Serialize;
use tauri::State;

use crate::{run_database_task, AppError, AppResult, AppState};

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

fn key_kind_str(kind: crate::smime::sign::SigningKeyKind) -> &'static str {
    use crate::smime::sign::SigningKeyKind;
    match kind {
        SigningKeyKind::Rsa => "rsa",
        SigningKeyKind::EcP256 => "ecdsaP256",
        SigningKeyKind::EcP384 => "ecdsaP384",
    }
}

impl From<&crate::smime::sign::SigningCandidate> for SigningCandidateView {
    fn from(candidate: &crate::smime::sign::SigningCandidate) -> Self {
        Self {
            fingerprint: candidate.fingerprint.clone(),
            subject: candidate.subject.clone(),
            issuer: candidate.issuer.clone(),
            not_before: rfc3339(candidate.not_before),
            not_after: rfc3339(candidate.not_after),
            key_kind: key_kind_str(candidate.key_kind),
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
    /// Whether the store holds imported identities the user can add
    /// and remove (Linux PKCS#12 imports), as opposed to an
    /// enumerate-only OS store. The settings UI shows import/remove
    /// controls only when true.
    pub manages_identities: bool,
    pub candidates: Vec<SigningCandidateView>,
}

#[tauri::command]
pub(crate) async fn signing_identities(address: String) -> AppResult<SigningIdentities> {
    // Enumerating the OS key store can block on a system prompt, so
    // it runs on a blocking thread, never on the async runtime.
    tokio::task::spawn_blocking(move || {
        let store = crate::smime::platform_store();
        let manages_identities = store.as_ref().is_some_and(|s| s.manages_identities());
        crate::smime::sign::signing_identities(store.as_deref(), &address, SystemTime::now())
            .map(|(store_available, candidates)| SigningIdentities {
                store_available,
                manages_identities,
                candidates: candidates.iter().map(SigningCandidateView::from).collect(),
            })
            .map_err(|error| AppError::message(error.to_string()))
    })
    .await
    .map_err(|error| AppError::message(format!("Signing identity lookup failed: {error}")))?
}

use crate::provider::imap::signing_route::{self, Route};

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SigningView {
    #[serde(flatten)]
    preference: crate::db::SigningPreference,
    signing_route: Route,
}

/// The signing preference for one sending identity. An identity the
/// user never configured reads as the default: don't sign, no pin.
#[tauri::command]
pub(crate) async fn get_signing_preferences(
    account: String,
    address: String,
    state: State<'_, AppState>,
) -> AppResult<SigningView> {
    let signing_route = signing_route::inspect(&state.database, &account)
        .await
        .map_err(AppError::message)?;
    let database = state.database.clone();
    let account_for_read = account.clone();
    let address_for_read = address.clone();
    let preference = match run_database_task(move || {
        database.signing_preference(&account_for_read, &address_for_read)
    })
    .await?
    {
        Some(preference) => preference,
        None => crate::db::SigningPreference {
            account_id: account,
            address: crate::db::signing_preferences::signing_address_key(&address),
            sign_by_default: false,
            certificate_fingerprint: None,
        },
    };
    Ok(SigningView {
        preference,
        signing_route,
    })
}

/// Stores the signing preference for one sending identity (sign by
/// default, and optionally the pinned certificate fingerprint) and
/// returns what was stored.
#[tauri::command]
pub(crate) async fn set_signing_preferences(
    account: String,
    address: String,
    sign_by_default: bool,
    certificate_fingerprint: Option<String>,
    state: State<'_, AppState>,
) -> AppResult<SigningView> {
    let database = state.database.clone();
    run_database_task(move || -> AppResult<SigningView> {
        let signing_route =
            signing_route::current(&database, &account).map_err(AppError::message)?;
        if sign_by_default
            && signing_route == Route::ProtonBridge
            && !database
                .signing_preference(&account, &address)?
                .is_some_and(|p| p.sign_by_default)
        {
            return Err(AppError::message(signing_route::BLOCKED));
        }
        let preference = database.set_signing_preference(
            &account,
            &address,
            sign_by_default,
            certificate_fingerprint.as_deref(),
        )?;
        Ok(SigningView {
            preference,
            signing_route,
        })
    })
    .await
}

/// Largest PKCS#12 file the picker accepts, matching the parser's
/// own limit.
#[cfg(any(target_os = "linux", test))]
const MAX_IDENTITY_FILE_BYTES: u64 = 256 * 1024;

/// The file chosen for import, held between the picker and the
/// password prompt: one pending slot under a random token, replaced
/// by each new pick. The bytes never leave the process until
/// [`import_signing_identity`] stores the decrypted identity.
#[cfg(any(target_os = "linux", test))]
struct PendingIdentity {
    token: String,
    der: Vec<u8>,
}

#[cfg(any(target_os = "linux", test))]
static PENDING_IDENTITY: std::sync::Mutex<Option<PendingIdentity>> = std::sync::Mutex::new(None);

/// The picked PKCS#12 file, from the user's point of view: an opaque
/// token for the import call plus the file name the prompt shows.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ChosenSigningIdentityFile {
    pub token: String,
    pub file_name: String,
}

/// A signing identity imported from a PKCS#12 file: the leaf's
/// candidate metadata plus every address it can sign for.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ImportedSigningIdentityView {
    pub fingerprint: String,
    pub subject: String,
    pub issuer: String,
    pub not_before: String,
    pub not_after: String,
    pub key_kind: &'static str,
    pub addresses: Vec<String>,
}

#[cfg(any(target_os = "linux", test))]
async fn choose_signing_identity_file_impl() -> AppResult<Option<ChosenSigningIdentityFile>> {
    use std::io::Read as _;
    let Some(file) = rfd::AsyncFileDialog::new()
        .set_title("Import Signing Certificate")
        .add_filter("PKCS #12", &["p12", "pfx"])
        .pick_file()
        .await
    else {
        return Ok(None);
    };
    let path = file.path().to_path_buf();
    let file_name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    let der = tokio::task::spawn_blocking(move || -> AppResult<Vec<u8>> {
        let mut opened = std::fs::File::open(&path)
            .map_err(|error| AppError::message(format!("Could not read the file: {error}")))?;
        let mut bytes = Vec::new();
        opened
            .by_ref()
            .take(MAX_IDENTITY_FILE_BYTES + 1)
            .read_to_end(&mut bytes)
            .map_err(|error| AppError::message(format!("Could not read the file: {error}")))?;
        if bytes.len() as u64 > MAX_IDENTITY_FILE_BYTES {
            return Err(AppError::message("This isn't a certificate file."));
        }
        Ok(bytes)
    })
    .await
    .map_err(|error| {
        AppError::message(format!("Reading the certificate file failed: {error}"))
    })??;
    let token = uuid::Uuid::new_v4().simple().to_string();
    let mut pending = PENDING_IDENTITY
        .lock()
        .map_err(|_| AppError::message("Choosing the certificate file failed"))?;
    *pending = Some(PendingIdentity {
        token: token.clone(),
        der,
    });
    Ok(Some(ChosenSigningIdentityFile { token, file_name }))
}

/// Picks a PKCS#12 file to import and holds it for
/// [`import_signing_identity`]. `None` when the picker is
/// cancelled. Linux only: other platforms' stores already hold
/// the user's identities.
#[tauri::command]
pub(crate) async fn choose_signing_identity_file() -> AppResult<Option<ChosenSigningIdentityFile>> {
    #[cfg(any(target_os = "linux", test))]
    return choose_signing_identity_file_impl().await;
    #[cfg(not(any(target_os = "linux", test)))]
    Err(AppError::message(
        "Importing a signing certificate is only available on Linux.",
    ))
}

#[cfg(any(target_os = "linux", test))]
fn import_pending_identity(token: &str, password: &str) -> AppResult<ImportedSigningIdentityView> {
    let der = {
        let pending = PENDING_IDENTITY
            .lock()
            .map_err(|_| AppError::message("Importing the signing certificate failed"))?;
        match pending.as_ref().filter(|p| p.token == token) {
            Some(picked) => picked.der.clone(),
            None => return Err(AppError::message("Choose the certificate file again.")),
        }
    };
    let store = crate::smime::app_identity_store();
    let imported = store
        .import(&der, password, SystemTime::now())
        .map_err(|error| AppError::message(error.to_string()))?;
    // Success consumes the pick; a refusal (wrong password above)
    // keeps it so the user can retry without re-picking the file.
    if let Ok(mut pending) = PENDING_IDENTITY.lock() {
        if pending.as_ref().is_some_and(|p| p.token == token) {
            *pending = None;
        }
    }
    let candidate = &imported.candidate;
    Ok(ImportedSigningIdentityView {
        fingerprint: candidate.fingerprint.clone(),
        subject: candidate.subject.clone(),
        issuer: candidate.issuer.clone(),
        not_before: rfc3339(candidate.not_before),
        not_after: rfc3339(candidate.not_after),
        key_kind: key_kind_str(candidate.key_kind),
        addresses: imported.addresses,
    })
}

/// Imports the picked PKCS#12 file with `password` into the app
/// signing store. Runs the parser and store write on a blocking
/// thread. An unknown token asks the user to pick the file again;
/// a wrong password keeps the pick for a retry.
#[tauri::command]
pub(crate) async fn import_signing_identity(
    token: String,
    password: String,
) -> AppResult<ImportedSigningIdentityView> {
    #[cfg(any(target_os = "linux", test))]
    {
        tokio::task::spawn_blocking(move || import_pending_identity(&token, &password))
            .await
            .map_err(|error| {
                AppError::message(format!("Importing the signing certificate failed: {error}"))
            })?
    }
    #[cfg(not(any(target_os = "linux", test)))]
    {
        let _ = (token, password);
        Err(AppError::message(
            "Importing a signing certificate is only available on Linux.",
        ))
    }
}

/// Removes an imported signing identity from the app store, then
/// clears any signing-preference pin on its fingerprint in every
/// account so later sends auto-pick another identity.
#[tauri::command]
pub(crate) async fn remove_signing_identity(
    fingerprint: String,
    state: State<'_, AppState>,
) -> AppResult<()> {
    #[cfg(any(target_os = "linux", test))]
    {
        let stored_fingerprint = fingerprint.clone();
        tokio::task::spawn_blocking(move || {
            crate::smime::app_identity_store()
                .remove(&stored_fingerprint)
                .map_err(|error| AppError::message(error.to_string()))
        })
        .await
        .map_err(|error| {
            AppError::message(format!("Removing the signing identity failed: {error}"))
        })??;
        let database = state.database.clone();
        run_database_task(move || database.clear_signing_certificate_pin(&fingerprint)).await?;
        Ok(())
    }
    #[cfg(not(any(target_os = "linux", test)))]
    {
        let _ = (fingerprint, &state);
        Err(AppError::message(
            "Importing a signing certificate is only available on Linux.",
        ))
    }
}
