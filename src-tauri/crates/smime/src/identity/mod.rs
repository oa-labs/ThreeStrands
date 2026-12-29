//! OS signing identity stores (the [`SigningIdentityStore`] backends).
//!
//! Each platform submodule implements [`SigningIdentityStore`] over the
//! OS key store; the platform-neutral candidate policy they share lives
//! in [`signing_candidate`](crate::sign::signing_candidate).
//! `macos` searches the Keychain for identities; `windows` uses the
//! current-user `MY` store with NCrypt signing (its pure helpers build
//! and are tested on every platform); on Linux there is no system
//! store with private keys, so `app_store` holds PKCS#12 imports in
//! the secret store and `software` signs with them. The Linux-only
//! modules compile with `cfg(any(target_os = "linux", test, feature = "pkcs12-import"))`
//! so the parser and store are unit-tested on every platform; the
//! keychain wiring itself lives in the app crate.

#[cfg(any(target_os = "linux", test, feature = "pkcs12-import"))]
pub mod app_store;
#[cfg(target_os = "macos")]
pub mod macos;
#[cfg(any(target_os = "linux", test, feature = "pkcs12-import"))]
pub mod software;
pub mod windows;

use crate::sign::SigningIdentityStore;

/// This platform's OS-provided signing identity store (macOS Keychain
/// or Windows `MY` store), or `None` elsewhere. The app crate layers
/// Linux's keychain-backed `AppIdentityStore` on top.
#[allow(unreachable_code)]
pub fn os_platform_store() -> Option<Box<dyn SigningIdentityStore>> {
    #[cfg(target_os = "macos")]
    return Some(Box::new(macos::MacosIdentityStore::new()));
    #[cfg(target_os = "windows")]
    return windows::platform_store();
    None
}
