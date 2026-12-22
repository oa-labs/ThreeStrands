//! OS signing identity stores (the [`SigningIdentityStore`] backends).
//!
//! Each platform submodule implements [`SigningIdentityStore`] over the
//! OS key store; the platform-neutral candidate policy they share lives
//! in [`signing_candidate`](crate::smime::sign::signing_candidate).
//! `macos` searches the Keychain for identities; `windows` uses the
//! current-user `MY` store with NCrypt signing (its pure helpers build
//! and are tested on every platform); on Linux there is no system
//! store with private keys, so `app_store` holds PKCS#12 imports in
//! the secret store and `software` signs with them. The Linux-only
//! modules compile with `cfg(any(target_os = "linux", test))` so the
//! parser and store are unit-tested on every platform; only the
//! `platform_store` wiring itself is Linux-only.

#[cfg(any(target_os = "linux", test))]
pub mod app_store;
#[cfg(target_os = "macos")]
pub mod macos;
#[cfg(any(target_os = "linux", test))]
pub mod software;
pub mod windows;

use crate::smime::sign::SigningIdentityStore;

/// This platform's signing identity store, or `None` where no backend
/// exists yet. `sign::platform_store` delegates here, mirroring
/// `trust::platform_verifier`.
#[allow(unreachable_code)]
pub fn platform_store() -> Option<Box<dyn SigningIdentityStore>> {
    #[cfg(target_os = "macos")]
    return Some(Box::new(macos::MacosIdentityStore::new()));
    #[cfg(target_os = "windows")]
    return windows::platform_store();
    #[cfg(target_os = "linux")]
    return Some(Box::new(app_store::AppIdentityStore::keychain()));
    None
}
