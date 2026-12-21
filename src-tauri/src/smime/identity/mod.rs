//! OS signing identity stores (the [`SigningIdentityStore`] backends).
//!
//! `windows` — the current-user `MY` store with NCrypt signing —
//! lands in threestrands-9b9.3. The macOS Keychain backend
//! (`macos`) lands in threestrands-9b9.2 and registers its branch in
//! [`platform_store`] below.

pub mod windows;

use crate::smime::sign::SigningIdentityStore;

/// This platform's signing identity store, or `None` where no
/// backend exists yet. `sign::platform_store` delegates here,
/// mirroring `trust::platform_verifier`.
#[allow(unreachable_code)]
pub fn platform_store() -> Option<Box<dyn SigningIdentityStore>> {
    #[cfg(target_os = "windows")]
    return windows::platform_store();
    None
}
