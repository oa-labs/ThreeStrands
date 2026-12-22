//! App-held signing identities (Linux): PKCS#12 imports kept in
//! the OS secret store.
//!
//! Linux has no system store holding private keys, so the user
//! imports a `.p12`/`.pfx` file once (see [`crate::smime::pkcs12`])
//! and this store keeps the certificate chain plus the decrypted
//! PKCS#8 private key as one JSON value in a single secret-slot
//! entry (`KeychainDomain::SmimeSigning`, account `identities`):
//! `{"version":1,"identities":[{"chain":["<base64 DER>",...],
//! "key":"<base64 PKCS#8>","importedAt":"<RFC 3339>"}]}`.
//! [`SoftwareSigner`](super::software::SoftwareSigner) signs with
//! the imported key; everything after the store (candidate policy,
//! auto-pick/pin, signing at queue/schedule time) is the shared
//! Phase 2 path. An unreadable stored value fails closed: import
//! and remove refuse rather than overwrite and destroy stored keys.

use std::sync::Mutex;
use std::time::SystemTime;

use base64::Engine as _;
use serde::{Deserialize, Serialize};

use crate::keychain::KeychainDomain;
use crate::smime::pkcs12::{parse_pkcs12, Pkcs12Error};
use crate::smime::policy;
use crate::smime::sign::{
    fingerprint_hex, signing_candidate, NotSignable, SigningCandidate, SigningIdentityStore,
    SmimeSigner, StoreError,
};
use x509_cert::der::Decode;
use x509_cert::Certificate;

use super::software::SoftwareSigner;

/// Account name of the single secret-store entry holding every
/// imported identity.
const ACCOUNT: &str = "identities";
/// Stored JSON schema version; anything else is refused.
const STORE_VERSION: u32 = 1;
/// Most imported signing identities kept at once.
const MAX_IDENTITIES: usize = 16;
const CORRUPT_MESSAGE: &str = "stored signing identities are unreadable";
const NO_SECRET_STORE_MESSAGE: &str = "No secret store is available to hold the signing key";

/// One string-valued secret entry: the seam between
/// [`AppIdentityStore`] and the OS secret store, so tests can use
/// an in-memory slot. `Ok(None)` means the entry is absent.
pub trait SecretSlot: Send + Sync {
    fn get(&self) -> Result<Option<String>, StoreError>;
    fn set(&self, value: &str) -> Result<(), StoreError>;
    fn delete(&self) -> Result<(), StoreError>;
}

/// The production slot: `keychain.rs` under
/// [`KeychainDomain::SmimeSigning`]. A missing or unavailable
/// Secret Service surfaces as one clear [`StoreError`].
pub(crate) struct KeychainSlot;

impl SecretSlot for KeychainSlot {
    fn get(&self) -> Result<Option<String>, StoreError> {
        crate::keychain::get(KeychainDomain::SmimeSigning, ACCOUNT)
            .map_err(|_| StoreError::Backend(NO_SECRET_STORE_MESSAGE))
    }

    fn set(&self, value: &str) -> Result<(), StoreError> {
        crate::keychain::set(KeychainDomain::SmimeSigning, ACCOUNT, value)
            .map_err(|_| StoreError::Backend(NO_SECRET_STORE_MESSAGE))
    }

    fn delete(&self) -> Result<(), StoreError> {
        crate::keychain::delete(KeychainDomain::SmimeSigning, ACCOUNT)
            .map_err(|_| StoreError::Backend(NO_SECRET_STORE_MESSAGE))
    }
}

#[derive(Serialize, Deserialize)]
struct StoredStore {
    version: u32,
    identities: Vec<StoredIdentity>,
}

#[derive(Serialize, Deserialize)]
struct StoredIdentity {
    chain: Vec<String>,
    key: String,
    #[serde(rename = "importedAt")]
    imported_at: String,
}

struct LoadedIdentity {
    chain: Vec<Vec<u8>>,
    key_der: Vec<u8>,
    imported_at: String,
}

impl LoadedIdentity {
    fn fingerprint(&self) -> Option<String> {
        self.chain.first().map(|leaf| fingerprint_hex(leaf))
    }
}

fn corrupt() -> StoreError {
    StoreError::Backend(CORRUPT_MESSAGE)
}

/// What a successful import returns: the candidate metadata for
/// the leaf (for the identity the user picked) plus every
/// `rfc822Name` SAN address the certificate can sign for.
#[derive(Clone, Debug)]
pub struct ImportedSigningIdentity {
    pub candidate: SigningCandidate,
    pub addresses: Vec<String>,
}

/// Why an import was refused.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ImportError {
    #[error(transparent)]
    Pkcs12(#[from] Pkcs12Error),
    #[error(transparent)]
    NotSignable(#[from] NotSignable),
    #[error(transparent)]
    Store(#[from] StoreError),
    #[error("You can keep up to 16 signing certificates. Remove one first.")]
    TooManyIdentities,
}

/// The Linux signing identity store over one secret slot. Every
/// operation takes the lock so read-modify-write cycles (import,
/// remove) are serialized; slot I/O is a single small entry.
pub struct AppIdentityStore<S: SecretSlot> {
    slot: S,
    lock: Mutex<()>,
}

impl AppIdentityStore<KeychainSlot> {
    /// The store backed by the OS secret store (Secret Service on
    /// Linux, through `keychain.rs`).
    pub fn keychain() -> Self {
        Self {
            slot: KeychainSlot,
            lock: Mutex::new(()),
        }
    }
}

impl<S: SecretSlot> AppIdentityStore<S> {
    pub fn new(slot: S) -> Self {
        Self {
            slot,
            lock: Mutex::new(()),
        }
    }

    fn load(&self) -> Result<Vec<LoadedIdentity>, StoreError> {
        let Some(raw) = self.slot.get()? else {
            return Ok(Vec::new());
        };
        let stored: StoredStore = serde_json::from_str(&raw).map_err(|_| corrupt())?;
        if stored.version != STORE_VERSION {
            return Err(corrupt());
        }
        let mut loaded = Vec::with_capacity(stored.identities.len());
        for entry in stored.identities {
            if entry.chain.is_empty() {
                return Err(corrupt());
            }
            let mut chain = Vec::with_capacity(entry.chain.len());
            for part in &entry.chain {
                chain.push(
                    base64::engine::general_purpose::STANDARD
                        .decode(part)
                        .map_err(|_| corrupt())?,
                );
            }
            let key_der = base64::engine::general_purpose::STANDARD
                .decode(&entry.key)
                .map_err(|_| corrupt())?;
            loaded.push(LoadedIdentity {
                chain,
                key_der,
                imported_at: entry.imported_at,
            });
        }
        Ok(loaded)
    }

    fn save(&self, identities: &[LoadedIdentity]) -> Result<(), StoreError> {
        if identities.is_empty() {
            return self.slot.delete();
        }
        let stored = StoredStore {
            version: STORE_VERSION,
            identities: identities
                .iter()
                .map(|identity| StoredIdentity {
                    chain: identity
                        .chain
                        .iter()
                        .map(|der| base64::engine::general_purpose::STANDARD.encode(der))
                        .collect(),
                    key: base64::engine::general_purpose::STANDARD.encode(&identity.key_der),
                    imported_at: identity.imported_at.clone(),
                })
                .collect(),
        };
        let raw = serde_json::to_string(&stored).map_err(|_| corrupt())?;
        self.slot.set(&raw)
    }

    /// Imports one PKCS#12 file's bytes: parses and decrypts it,
    /// requires the leaf to be a signing candidate for at least
    /// one of its SAN addresses at `now` (the refusal carries that
    /// candidate check's reason), then stores it — replacing any
    /// entry with the same leaf fingerprint. At most
    /// [`MAX_IDENTITIES`] identities are kept. Parsing happens
    /// before the lock; the stored value is only rewritten after
    /// a successful load, so a corrupt entry refuses the import
    /// instead of being overwritten.
    pub fn import(
        &self,
        der: &[u8],
        password: &str,
        now: SystemTime,
    ) -> Result<ImportedSigningIdentity, ImportError> {
        let imported = parse_pkcs12(der, password)?;
        let leaf = imported
            .chain
            .first()
            .ok_or(NotSignable::MalformedCertificate)?;
        let cert = Certificate::from_der(leaf).map_err(|_| NotSignable::MalformedCertificate)?;
        let addresses = policy::san_emails(&cert);
        let mut first_failure = NotSignable::EmailMismatch;
        let mut candidate = None;
        for (index, address) in addresses.iter().enumerate() {
            match signing_candidate(leaf, address, now) {
                Ok(found) => {
                    candidate = Some(found);
                    break;
                }
                Err(error) => {
                    if index == 0 {
                        first_failure = error;
                    }
                }
            }
        }
        let candidate = candidate.ok_or(ImportError::NotSignable(first_failure))?;

        let _guard = self.lock.lock().map_err(|_| corrupt())?;
        let mut identities = self.load()?;
        let fingerprint = fingerprint_hex(leaf);
        identities.retain(|identity| {
            identity
                .fingerprint()
                .is_none_or(|existing| !existing.eq_ignore_ascii_case(&fingerprint))
        });
        if identities.len() >= MAX_IDENTITIES {
            return Err(ImportError::TooManyIdentities);
        }
        identities.push(LoadedIdentity {
            chain: imported.chain,
            key_der: imported.key_der,
            imported_at: chrono::DateTime::<chrono::Utc>::from(now).to_rfc3339(),
        });
        self.save(&identities)?;
        Ok(ImportedSigningIdentity {
            candidate,
            addresses,
        })
    }

    /// Removes the identity with `fingerprint` (case-insensitive),
    /// deleting the secret entry when the last one goes. Returns
    /// whether an entry was present. A corrupt stored value
    /// refuses the removal rather than being overwritten.
    pub fn remove(&self, fingerprint: &str) -> Result<bool, StoreError> {
        let _guard = self.lock.lock().map_err(|_| corrupt())?;
        let mut identities = self.load()?;
        let before = identities.len();
        identities.retain(|identity| {
            identity
                .fingerprint()
                .is_none_or(|existing| !existing.eq_ignore_ascii_case(fingerprint))
        });
        let removed = identities.len() != before;
        if removed {
            self.save(&identities)?;
        }
        Ok(removed)
    }
}

impl<S: SecretSlot> SigningIdentityStore for AppIdentityStore<S> {
    fn identities_for(
        &self,
        address: &str,
        now: SystemTime,
    ) -> Result<Vec<SigningCandidate>, StoreError> {
        let _guard = self.lock.lock().map_err(|_| corrupt())?;
        let identities = self.load()?;
        let mut candidates = Vec::new();
        for identity in &identities {
            let Some(leaf) = identity.chain.first() else {
                continue;
            };
            if let Ok(candidate) = signing_candidate(leaf, address, now) {
                candidates.push(candidate);
            }
        }
        Ok(candidates)
    }

    fn signer(&self, fingerprint: &str) -> Result<Box<dyn SmimeSigner>, StoreError> {
        let _guard = self.lock.lock().map_err(|_| corrupt())?;
        let identities = self.load()?;
        let identity = identities
            .iter()
            .find(|identity| {
                identity
                    .fingerprint()
                    .is_some_and(|existing| existing.eq_ignore_ascii_case(fingerprint))
            })
            .ok_or(StoreError::NotFound)?;
        let signer = SoftwareSigner::new(identity.chain.clone(), &identity.key_der)
            .map_err(|_| StoreError::Backend("the stored signing key is unreadable"))?;
        Ok(Box::new(signer))
    }

    fn manages_identities(&self) -> bool {
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::smime::pkcs12::test_support::*;
    use crate::smime::pkcs12::Pkcs12Error;
    use crate::smime::sign::{sign_for_send, NotSignable};
    use crate::smime::trust::MockTrustVerifier;
    use crate::smime::{verify, SmimeOutcome};

    const PASSWORD: &str = "test-password";
    const SIMPLE: &[u8] = b"From: Alice Example <alice@example.com>\r\n\
To: Bob <bob@example.com>\r\n\
Subject: signed hi\r\n\
Message-ID: <app-store-test-1@example.com>\r\n\
MIME-Version: 1.0\r\n\
Content-Type: text/plain; charset=utf-8\r\n\
Content-Transfer-Encoding: 7bit\r\n\r\n\
Hello signed world.\r\n";

    #[derive(Default)]
    struct MemorySlot {
        value: Mutex<Option<String>>,
    }

    impl MemorySlot {
        fn stored(&self) -> Option<String> {
            self.value.lock().expect("slot lock").clone()
        }
        fn preset(&self, value: &str) {
            *self.value.lock().expect("slot lock") = Some(value.to_string());
        }
        fn identity_count(&self) -> usize {
            let raw = self.stored().expect("a stored value");
            let parsed: serde_json::Value = serde_json::from_str(&raw).expect("stored JSON");
            assert_eq!(parsed["version"], 1);
            parsed["identities"]
                .as_array()
                .expect("identities array")
                .len()
        }
    }

    impl SecretSlot for MemorySlot {
        fn get(&self) -> Result<Option<String>, StoreError> {
            Ok(self.stored())
        }
        fn set(&self, value: &str) -> Result<(), StoreError> {
            *self.value.lock().expect("slot lock") = Some(value.to_string());
            Ok(())
        }
        fn delete(&self) -> Result<(), StoreError> {
            *self.value.lock().expect("slot lock") = None;
            Ok(())
        }
    }

    fn pfx_for(key: &rcgen::KeyPair, email: &str) -> Vec<u8> {
        let cert = signable_cert(key, email);
        build_pfx(&[cert], &[TestKey::Shrouded(pkcs8(key))], PASSWORD)
    }

    #[test]
    fn import_sign_round_trip_and_address_filtering() {
        let slot = MemorySlot::default();
        let store = AppIdentityStore::new(slot);
        assert!(store.manages_identities());

        let key = rsa_key();
        let imported = store
            .import(&pfx_for(&key, "alice@example.com"), PASSWORD, test_now())
            .expect("import succeeds");
        assert_eq!(imported.addresses, vec!["alice@example.com".to_string()]);
        assert_eq!(
            imported.candidate.key_kind,
            crate::smime::sign::SigningKeyKind::Rsa
        );

        let for_alice = store
            .identities_for("alice@example.com", test_now())
            .expect("identities for alice");
        assert_eq!(for_alice, vec![imported.candidate.clone()]);
        assert!(store
            .identities_for("bob@example.com", test_now())
            .expect("identities for bob")
            .is_empty());

        let wrapped = sign_for_send(SIMPLE, Some(&store), "alice@example.com", None, test_now())
            .expect("signs through the store");
        let report = verify(&wrapped, &MockTrustVerifier::trusted(), test_now(), true);
        assert_eq!(report.outcome, SmimeOutcome::Trusted, "{report:?}");
    }

    #[test]
    fn non_signable_certificates_are_refused_without_storing() {
        let slot = MemorySlot::default();
        let store = AppIdentityStore::new(slot);

        let key = ec256_key();
        let tls_pfx = build_pfx(
            &[tls_only_cert(&key, "alice@example.com")],
            &[TestKey::Shrouded(pkcs8(&key))],
            PASSWORD,
        );
        assert_eq!(
            store.import(&tls_pfx, PASSWORD, test_now()).err(),
            Some(ImportError::NotSignable(NotSignable::WrongExtendedKeyUsage))
        );
        assert_eq!(store.slot.stored(), None, "refusal stores nothing");

        let no_san_pfx = build_pfx(
            &[no_san_cert(&key)],
            &[TestKey::Shrouded(pkcs8(&key))],
            PASSWORD,
        );
        assert_eq!(
            store.import(&no_san_pfx, PASSWORD, test_now()).err(),
            Some(ImportError::NotSignable(NotSignable::EmailMismatch))
        );
        assert_eq!(store.slot.stored(), None, "refusal stores nothing");
    }

    #[test]
    fn wrong_password_import_leaves_store_empty() {
        let slot = MemorySlot::default();
        let store = AppIdentityStore::new(slot);
        let key = ec256_key();
        assert_eq!(
            store
                .import(&pfx_for(&key, "alice@example.com"), "wrong", test_now())
                .err(),
            Some(ImportError::Pkcs12(Pkcs12Error::WrongPassword))
        );
        assert_eq!(store.slot.stored(), None);
    }

    #[test]
    fn reimport_replaces_and_cap_is_enforced() {
        let slot = MemorySlot::default();
        let store = AppIdentityStore::new(slot);
        let key = rsa_key();

        let first = pfx_for(&key, "user0@example.com");
        store
            .import(&first, PASSWORD, test_now())
            .expect("first import");
        store
            .import(&first, PASSWORD, test_now())
            .expect("re-import replaces");
        assert_eq!(store.slot.identity_count(), 1);

        for index in 1..16 {
            let email = format!("user{index}@example.com");
            store
                .import(&pfx_for(&key, &email), PASSWORD, test_now())
                .expect("import under the cap");
        }
        assert_eq!(store.slot.identity_count(), 16);

        let seventeenth = pfx_for(&key, "user16@example.com");
        assert_eq!(
            store.import(&seventeenth, PASSWORD, test_now()).err(),
            Some(ImportError::TooManyIdentities)
        );
        assert_eq!(store.slot.identity_count(), 16);

        // Re-importing an existing leaf still works at the cap.
        store
            .import(&first, PASSWORD, test_now())
            .expect("re-import at the cap replaces");
        assert_eq!(store.slot.identity_count(), 16);
    }

    #[test]
    fn corrupt_store_refuses_import_and_remove_without_overwriting() {
        for preset in ["not json", r#"{"version":2,"identities":[]}"#] {
            let slot = MemorySlot::default();
            slot.preset(preset);
            let store = AppIdentityStore::new(slot);
            let key = ec256_key();
            let imported = store.import(&pfx_for(&key, "alice@example.com"), PASSWORD, test_now());
            assert!(
                matches!(imported, Err(ImportError::Store(_))),
                "corrupt store refuses import: {preset}"
            );
            assert_eq!(store.slot.stored().as_deref(), Some(preset));
            let unknown = "0".repeat(64);
            assert!(
                store.remove(&unknown).is_err(),
                "corrupt store refuses remove"
            );
            assert_eq!(store.slot.stored().as_deref(), Some(preset));
            assert!(store
                .identities_for("alice@example.com", test_now())
                .is_err());
        }
    }

    #[test]
    fn remove_drops_one_and_deletes_the_entry_when_empty() {
        let slot = MemorySlot::default();
        let store = AppIdentityStore::new(slot);
        let alice_key = ec256_key();
        let bob_key = ec256_key();
        let alice = store
            .import(
                &pfx_for(&alice_key, "alice@example.com"),
                PASSWORD,
                test_now(),
            )
            .expect("alice import");
        let bob = store
            .import(&pfx_for(&bob_key, "bob@example.com"), PASSWORD, test_now())
            .expect("bob import");
        assert_eq!(store.slot.identity_count(), 2);

        assert!(store
            .remove(&alice.candidate.fingerprint)
            .expect("remove alice"));
        assert!(store
            .identities_for("alice@example.com", test_now())
            .expect("alice identities")
            .is_empty());
        assert_eq!(
            store
                .identities_for("bob@example.com", test_now())
                .expect("bob identities"),
            vec![bob.candidate.clone()]
        );
        assert!(!store
            .remove(&alice.candidate.fingerprint)
            .expect("remove again is a no-op"));

        assert!(store
            .remove(&bob.candidate.fingerprint.to_uppercase())
            .expect("remove bob"));
        assert_eq!(store.slot.stored(), None, "last removal deletes the entry");
    }
}
