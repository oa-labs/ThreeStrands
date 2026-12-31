//! Centralized, profile-scoped OS keychain access.
//!
//! Every secret stored by ThreeStrands (mail/calendar OAuth tokens, IMAP
//! passwords, OAuth client secrets, AI API keys, scheduled-send device IDs,
//! note publishing credentials, org channel keys, and replicated-sync keys)
//! goes through this module so a named profile isolates all secrets under its
//! own keychain namespace while the default profile keeps the exact legacy
//! service names.

use std::borrow::Cow;
use std::sync::OnceLock;

/// Active profile scope for the running process.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum KeychainScope {
    Default,
    Profile(String),
}

const MAX_PROFILE_ID_LEN: usize = 32;

impl KeychainScope {
    /// Validates a profile identifier and constructs a profile-scoped
    /// keychain namespace.
    ///
    /// Identifiers must be 1..=32 ASCII characters starting with `[a-z0-9]`,
    /// containing only `[a-z0-9_-]`, and never `"default"` (which is reserved
    /// for [`KeychainScope::Default`]).
    pub fn profile(id: &str) -> Result<Self, String> {
        let mut bytes = id.bytes();
        let Some(first) = bytes.next() else {
            return Err("Profile id cannot be empty".into());
        };
        if id.len() > MAX_PROFILE_ID_LEN {
            return Err(format!(
                "Profile id must be at most {MAX_PROFILE_ID_LEN} characters"
            ));
        }
        if !(first.is_ascii_lowercase() || first.is_ascii_digit()) {
            return Err("Profile id must start with a lowercase letter or digit".into());
        }
        if !bytes.all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_') {
            return Err(
                "Profile id may only contain lowercase letters, digits, '-' and '_'".into(),
            );
        }
        if id == "default" {
            return Err("Profile id 'default' is reserved".into());
        }
        Ok(Self::Profile(id.to_string()))
    }

    /// Returns the OS keychain service name for `domain` within this scope.
    pub fn service_name(&self, domain: KeychainDomain) -> Cow<'static, str> {
        match self {
            Self::Default => Cow::Borrowed(domain.base_service()),
            Self::Profile(id) => {
                Cow::Owned(format!("app.threestrands.profile.{id}.{}", domain.suffix()))
            }
        }
    }
}

/// Every distinct credential domain stored in the OS keychain.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum KeychainDomain {
    Mail,
    Calendar,
    OAuthClient,
    SendingDevice,
    NotePublishing,
    OrgChannel,
    ReplicatedSync,
    ReplicatedSyncS3,
    SmimeSigning,
}

impl KeychainDomain {
    /// Legacy service name used by [`KeychainScope::Default`].
    pub const fn base_service(self) -> &'static str {
        match self {
            Self::Mail => "app.threestrands.mail",
            Self::Calendar => "app.threestrands.calendar",
            Self::OAuthClient => "app.threestrands.oauth-client",
            Self::SendingDevice => "app.threestrands.sending-device",
            Self::NotePublishing => "app.threestrands.note-publishing",
            Self::OrgChannel => "app.threestrands.org-channel",
            Self::ReplicatedSync => "app.threestrands.replicated-sync",
            Self::ReplicatedSyncS3 => "app.threestrands.replicated-sync.s3",
            Self::SmimeSigning => "app.threestrands.smime-signing",
        }
    }

    const fn suffix(self) -> &'static str {
        match self {
            Self::Mail => "mail",
            Self::Calendar => "calendar",
            Self::OAuthClient => "oauth-client",
            Self::SendingDevice => "sending-device",
            Self::NotePublishing => "note-publishing",
            Self::OrgChannel => "org-channel",
            Self::ReplicatedSync => "replicated-sync",
            Self::ReplicatedSyncS3 => "replicated-sync.s3",
            Self::SmimeSigning => "smime-signing",
        }
    }
}

static ACTIVE_SCOPE: OnceLock<KeychainScope> = OnceLock::new();

/// Sets the process-wide keychain scope once at startup. Calling it again with
/// the same scope is a no-op; attempting to switch to a different scope returns
/// an error.
pub fn initialize_scope(scope: KeychainScope) -> Result<(), String> {
    if let Some(existing) = ACTIVE_SCOPE.get() {
        return if *existing == scope {
            Ok(())
        } else {
            Err("Keychain scope was already initialized with a different profile".into())
        };
    }
    match ACTIVE_SCOPE.set(scope.clone()) {
        Ok(()) => Ok(()),
        Err(_) => match ACTIVE_SCOPE.get() {
            Some(existing) if *existing == scope => Ok(()),
            _ => Err("Keychain scope was already initialized with a different profile".into()),
        },
    }
}

/// Returns the active keychain scope, defaulting to [`KeychainScope::Default`]
/// when `initialize_scope` has not been called (e.g., in unit tests).
pub fn active_scope() -> &'static KeychainScope {
    ACTIVE_SCOPE.get().unwrap_or(&KeychainScope::Default)
}

/// Returns the active OS keychain service name for `domain`.
pub fn service_name(domain: KeychainDomain) -> Cow<'static, str> {
    active_scope().service_name(domain)
}

/// Error returned when reading a secret fails, distinguishing a genuinely
/// absent entry (`missing == true`) from a backend error such as a locked
/// keychain.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeychainReadError {
    pub missing: bool,
    pub message: String,
}

#[cfg(not(target_os = "android"))]
mod platform {
    use std::sync::LazyLock;

    use super::KeychainReadError;
    use crate::error_text::display;
    use keyring_core::{Entry, Error};

    // Links `keyring-core` with the exact platform stores `keyring`'s `v1`
    // feature used on macOS and Windows, and libdbus Secret Service on Linux
    // instead of the zbus store (RUSTSEC-2026-0724). All stores search by the
    // same `service` and `username` attributes in the `default` collection
    // with label `keyring:{user}@{service}`, so stored credentials still load.
    // Unit tests use keyring-core's in-memory mock store instead: they must
    // not touch the OS keychain, which headless CI lacks (no Secret Service
    // on Linux) and a dev machine's would leak state between tests.
    static STORE: LazyLock<Result<(), Error>> = LazyLock::new(|| {
        #[cfg(test)]
        let store: std::sync::Arc<keyring_core::CredentialStore> =
            keyring_core::mock::Store::new()?;
        #[cfg(not(test))]
        #[cfg(target_os = "macos")]
        let store = apple_native_keyring_store::keychain::Store::new()?;
        #[cfg(not(test))]
        #[cfg(target_os = "windows")]
        let store = windows_native_keyring_store::Store::new()?;
        #[cfg(not(test))]
        #[cfg(target_os = "linux")]
        let store = dbus_secret_service_keyring_store::Store::new()?;
        keyring_core::set_default_store(store);
        Ok(())
    });

    #[cfg(test)]
    pub(super) fn friendly_error_for_test(error: Error) -> String {
        friendly_error(error)
    }

    fn friendly_error(error: Error) -> String {
        match error {
            Error::NoDefaultStore | Error::NoStorageAccess(_) => {
                #[cfg(target_os = "linux")]
                {
                    format!(
                        "Could not access your system keyring. Make sure a Secret Service keyring (such as GNOME Keyring or KWallet) is installed, running, and unlocked. ({})",
                        display(error)
                    )
                }
                #[cfg(target_os = "macos")]
                {
                    format!(
                        "Could not access the macOS Keychain. Unlock your login keychain and choose Allow or Always Allow when macOS prompts for access. ({})",
                        display(error)
                    )
                }
                #[cfg(target_os = "windows")]
                {
                    format!(
                        "Could not access Windows Credential Manager. ({})",
                        display(error)
                    )
                }
                #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
                {
                    display(error)
                }
            }
            other => display(other),
        }
    }

    fn entry(service: &str, account: &str) -> Result<Entry, String> {
        if STORE.is_err() {
            return Err(friendly_error(Error::NoDefaultStore));
        }
        Entry::new(service, account).map_err(friendly_error)
    }

    pub(super) fn get_distinguishing_missing(
        service: &str,
        account: &str,
    ) -> Result<String, KeychainReadError> {
        let entry = entry(service, account).map_err(|message| KeychainReadError {
            missing: false,
            message,
        })?;
        entry.get_password().map_err(|error| KeychainReadError {
            missing: matches!(error, Error::NoEntry),
            message: friendly_error(error),
        })
    }

    pub(super) fn set(service: &str, account: &str, value: &str) -> Result<(), String> {
        entry(service, account)?
            .set_password(value)
            .map_err(friendly_error)
    }

    pub(super) fn delete(service: &str, account: &str) -> Result<(), String> {
        match entry(service, account)?.delete_credential() {
            Ok(()) | Err(Error::NoEntry) => Ok(()),
            Err(error) => Err(friendly_error(error)),
        }
    }
}

#[cfg(target_os = "android")]
mod platform {
    use super::KeychainReadError;
    use std::sync::{Arc, OnceLock};

    /// Bridge implemented by the Android Tauri shell (`mobile.rs`) so
    /// `threestrands-core` never depends on Tauri directly.
    pub trait AndroidSecretStore: Send + Sync + 'static {
        fn read_secret(&self, service: &str, account: &str) -> Result<Option<String>, String>;
        fn write_secret(&self, service: &str, account: &str, value: &str) -> Result<(), String>;
        fn delete_secret(&self, service: &str, account: &str) -> Result<(), String>;
    }

    static ANDROID_STORE: OnceLock<Arc<dyn AndroidSecretStore>> = OnceLock::new();

    pub fn register_android_secret_store(store: Arc<dyn AndroidSecretStore>) {
        let _ = ANDROID_STORE.set(store);
    }

    fn android_store() -> Result<&'static Arc<dyn AndroidSecretStore>, String> {
        ANDROID_STORE
            .get()
            .ok_or_else(|| "Android services are unavailable".into())
    }

    pub(super) fn get_distinguishing_missing(
        service: &str,
        account: &str,
    ) -> Result<String, KeychainReadError> {
        let value = android_store()
            .and_then(|store| store.read_secret(service, account))
            .map_err(|message| KeychainReadError {
                missing: false,
                message,
            })?;
        value.ok_or_else(|| KeychainReadError {
            missing: true,
            message: "No matching entry found in secure storage".into(),
        })
    }

    pub(super) fn set(service: &str, account: &str, value: &str) -> Result<(), String> {
        android_store()?.write_secret(service, account, value)
    }

    pub(super) fn delete(service: &str, account: &str) -> Result<(), String> {
        android_store()?.delete_secret(service, account)
    }
}

/// Reads a secret for `(domain, account)`, returning `Err(KeychainReadError)`
/// so callers can distinguish a missing entry from a locked/unavailable store.
pub fn get_distinguishing_missing(
    domain: KeychainDomain,
    account: &str,
) -> Result<String, KeychainReadError> {
    let service = service_name(domain);
    platform::get_distinguishing_missing(&service, account)
}

/// Reads a secret for `(domain, account)`, returning `Ok(None)` when absent.
pub fn get(domain: KeychainDomain, account: &str) -> Result<Option<String>, String> {
    match get_distinguishing_missing(domain, account) {
        Ok(value) => Ok(Some(value)),
        Err(error) if error.missing => Ok(None),
        Err(error) => Err(error.message),
    }
}

/// Stores or replaces a secret for `(domain, account)`.
pub fn set(domain: KeychainDomain, account: &str, value: &str) -> Result<(), String> {
    let service = service_name(domain);
    platform::set(&service, account, value)
}

/// Deletes a secret for `(domain, account)` in the active scope. Missing entries succeed.
pub fn delete(domain: KeychainDomain, account: &str) -> Result<(), String> {
    delete_for_scope(active_scope(), domain, account)
}

/// Deletes a secret for `(domain, account)` in an explicit `scope` (used when
/// deleting an inactive profile without changing the running process's scope).
pub fn delete_for_scope(
    scope: &KeychainScope,
    domain: KeychainDomain,
    account: &str,
) -> Result<(), String> {
    let service = scope.service_name(domain);
    platform::delete(&service, account)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;
    use std::path::Path;

    const ALL_DOMAINS: [KeychainDomain; 9] = [
        KeychainDomain::Mail,
        KeychainDomain::Calendar,
        KeychainDomain::OAuthClient,
        KeychainDomain::SendingDevice,
        KeychainDomain::NotePublishing,
        KeychainDomain::OrgChannel,
        KeychainDomain::ReplicatedSync,
        KeychainDomain::ReplicatedSyncS3,
        KeychainDomain::SmimeSigning,
    ];

    #[test]
    fn default_scope_matches_legacy_service_names() {
        let scope = KeychainScope::Default;
        assert_eq!(
            scope.service_name(KeychainDomain::Mail),
            "app.threestrands.mail"
        );
        assert_eq!(
            scope.service_name(KeychainDomain::Calendar),
            "app.threestrands.calendar"
        );
        assert_eq!(
            scope.service_name(KeychainDomain::OAuthClient),
            "app.threestrands.oauth-client"
        );
        assert_eq!(
            scope.service_name(KeychainDomain::SendingDevice),
            "app.threestrands.sending-device"
        );
        assert_eq!(
            scope.service_name(KeychainDomain::NotePublishing),
            "app.threestrands.note-publishing"
        );
        assert_eq!(
            scope.service_name(KeychainDomain::OrgChannel),
            "app.threestrands.org-channel"
        );
        assert_eq!(
            scope.service_name(KeychainDomain::ReplicatedSync),
            "app.threestrands.replicated-sync"
        );
        assert_eq!(
            scope.service_name(KeychainDomain::ReplicatedSyncS3),
            "app.threestrands.replicated-sync.s3"
        );
        assert_eq!(
            scope.service_name(KeychainDomain::SmimeSigning),
            "app.threestrands.smime-signing"
        );
    }

    #[test]
    fn profile_scope_namespaces_every_domain_distinctly() {
        let scope = KeychainScope::profile("demo_1-video").unwrap();
        let mut names = HashSet::new();
        for domain in ALL_DOMAINS {
            let service = scope.service_name(domain).into_owned();
            assert!(
                service.starts_with("app.threestrands.profile.demo_1-video."),
                "unexpected service name {service}"
            );
            assert_ne!(service, domain.base_service());
            assert!(
                names.insert(service),
                "duplicate service name for {domain:?}"
            );
        }
        assert_eq!(names.len(), ALL_DOMAINS.len());

        let dir_scope = KeychainScope::profile("dir-0123456789abcdef").unwrap();
        assert_eq!(
            dir_scope.service_name(KeychainDomain::Mail),
            "app.threestrands.profile.dir-0123456789abcdef.mail"
        );
    }

    #[test]
    fn profile_scope_rejects_invalid_ids() {
        let too_long = "a".repeat(33);
        for invalid in [
            "",
            "default",
            "../bad",
            "Demo",
            "has space",
            "-leading",
            "_leading",
            "a.b",
            too_long.as_str(),
        ] {
            assert!(
                KeychainScope::profile(invalid).is_err(),
                "expected {invalid:?} to be rejected"
            );
        }
        assert!(KeychainScope::profile(&"a".repeat(32)).is_ok());
    }

    fn collect_rs_files(dir: &Path, out: &mut Vec<std::path::PathBuf>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                collect_rs_files(&path, out);
            } else if path.extension().is_some_and(|ext| ext == "rs") {
                out.push(path);
            }
        }
    }

    #[cfg(not(target_os = "android"))]
    #[test]
    fn friendly_error_explains_missing_default_store() {
        let message = platform::friendly_error_for_test(keyring_core::Error::NoDefaultStore);
        assert!(
            message.contains("keyring")
                || message.contains("Keychain")
                || message.contains("Credential Manager"),
            "expected actionable store error, got: {message}"
        );
    }

    #[cfg(not(target_os = "android"))]
    #[test]
    fn test_store_round_trips_without_os_keychain() {
        // Unit tests run against keyring-core's in-memory mock store, so this
        // passes on headless CI with no Secret Service or other OS keychain.
        let account = "keychain-test-round-trip";
        delete(KeychainDomain::Mail, account).unwrap();
        assert_eq!(get(KeychainDomain::Mail, account).unwrap(), None);
        set(KeychainDomain::Mail, account, "s3cret").unwrap();
        assert_eq!(
            get(KeychainDomain::Mail, account).unwrap(),
            Some("s3cret".to_string())
        );
        delete(KeychainDomain::Mail, account).unwrap();
        assert_eq!(get(KeychainDomain::Mail, account).unwrap(), None);
        // Deleting a missing entry succeeds.
        delete(KeychainDomain::Mail, account).unwrap();
    }

    #[test]
    fn only_keychain_module_uses_keyring_entry() {
        let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
        let self_path = manifest_dir.join("src/keychain.rs");
        let roots = [
            manifest_dir.join("src"),
            manifest_dir.join("../mcp/src"),
            manifest_dir.join("../cli/src"),
            manifest_dir.join("../../src"),
        ];
        let mut files = Vec::new();
        for root in &roots {
            if root.is_dir() {
                collect_rs_files(root, &mut files);
            }
        }
        let mut violations = Vec::new();
        for file in files {
            if file == self_path {
                continue;
            }
            let content = std::fs::read_to_string(&file).unwrap();
            for (index, line) in content.lines().enumerate() {
                let trimmed = line.trim();
                if trimmed.starts_with("//") {
                    continue;
                }
                let forbidden = [
                    "keyring::",
                    "keyring_core",
                    "Entry::new",
                    "apple_native_keyring_store",
                    "windows_native_keyring_store",
                    "dbus_secret_service_keyring_store",
                ];
                if forbidden.iter().any(|needle| trimmed.contains(needle)) {
                    violations.push(format!("{}:{}", file.display(), index + 1));
                }
            }
        }
        assert!(
            violations.is_empty(),
            "Direct keyring access must go through crates/core/src/keychain.rs: {violations:?}"
        );
    }
}
