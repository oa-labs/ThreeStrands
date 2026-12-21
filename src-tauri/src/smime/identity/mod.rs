//! OS signing identity stores (the [`SigningIdentityStore`] backends).
//!
//! Each platform submodule implements [`SigningIdentityStore`] over the
//! OS key store; the platform-neutral candidate policy they share lives
//! in [`signing_candidate`](crate::smime::sign::signing_candidate).
//! `macos` searches the Keychain for identities; `windows` uses the
//! current-user `MY` store with NCrypt signing (its pure helpers build
//! and are tested on every platform).

#[cfg(target_os = "macos")]
pub mod macos;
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
    None
}
