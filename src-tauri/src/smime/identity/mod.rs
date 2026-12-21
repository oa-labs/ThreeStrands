//! OS-backed signing identities (Mail Verification Phase 2).
//!
//! Each platform submodule implements
//! [`SigningIdentityStore`](crate::smime::sign::SigningIdentityStore)
//! over the OS key store; the platform-neutral candidate policy both
//! stores share lives in
//! [`signing_candidate`](crate::smime::sign::signing_candidate).
//! macOS searches the Keychain for identities (threestrands-9b9.2);
//! the Windows "MY" store lands separately (threestrands-9b9.3).

#[cfg(target_os = "macos")]
pub mod macos;
