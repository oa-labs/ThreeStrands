//! App-layer adapter around [`threestrands_smime`].
//!
//! Connects the extracted `threestrands-smime` crate to the app's
//! keychain (for Linux PKCS#12 imports) and IMAP RFC 5322 ingest path
//! (`provider::imap::rfc822::to_raw_message`), while re-exporting the
//! crate's public API so existing `crate::smime::…` paths stay intact.

pub use threestrands_smime::*;

#[cfg(any(target_os = "linux", test, feature = "test-support"))]
mod app_store_adapter {
    use threestrands_smime::identity::app_store::{AppIdentityStore, SecretSlot};
    use threestrands_smime::sign::StoreError;

    use crate::keychain::KeychainDomain;

    /// Account name of the single secret-store entry holding every
    /// imported identity.
    const ACCOUNT: &str = "identities";
    const NO_SECRET_STORE_MESSAGE: &str = "No secret store is available to hold the signing key";

    /// The production slot: `keychain.rs` under
    /// [`KeychainDomain::SmimeSigning`]. A missing or unavailable
    /// Secret Service surfaces as one clear [`StoreError`].
    pub struct KeychainSlot;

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

    /// The store backed by the OS secret store (Secret Service on
    /// Linux, through `keychain.rs`).
    pub fn app_identity_store() -> AppIdentityStore<KeychainSlot> {
        AppIdentityStore::new(KeychainSlot)
    }
}

#[cfg(any(target_os = "linux", test, feature = "test-support"))]
pub use app_store_adapter::app_identity_store;

/// This platform's signing identity store, or `None` where no
/// backend exists yet: macOS Keychain, Windows `MY` store, or Linux
/// imported PKCS#12 identities stored in the OS secret store.
#[allow(unreachable_code)]
pub fn platform_store() -> Option<Box<dyn threestrands_smime::sign::SigningIdentityStore>> {
    #[cfg(target_os = "linux")]
    return Some(Box::new(app_identity_store()));
    threestrands_smime::identity::os_platform_store()
}

/// Unwrap an opaque-signed message to its inner MIME entity bytes,
/// enforcing the app's IMAP raw-message byte limit.
#[cfg_attr(not(test), allow(dead_code))]
pub fn unwrap_opaque(raw: &[u8]) -> Result<Vec<u8>, SmimeError> {
    threestrands_smime::unwrap_opaque_with_limit(
        raw,
        crate::provider::imap::policy::MAX_RAW_MESSAGE_BYTES,
    )
}

/// Unwrap an opaque-signed message into a `RawMessage` through the
/// existing `provider::imap::rfc822::to_raw_message` path, so the
/// IMAP policy limits (raw size, MIME depth, part count) apply to the
/// inner tree exactly as they do to ordinary mail.
pub fn opaque_to_raw_message(
    raw: &[u8],
    id: &str,
    label_ids: Vec<String>,
) -> Result<crate::mime::RawMessage, SmimeError> {
    threestrands_smime::opaque_to_raw_message_with(
        raw,
        crate::provider::imap::policy::MAX_RAW_MESSAGE_BYTES,
        |effective| crate::provider::imap::rfc822::to_raw_message(effective, id, label_ids),
    )
}

/// The ingest conversion for raw bytes that become a stored,
/// displayed [`crate::mime::RawMessage`]: an outermost opaque-signed
/// message is unwrapped (outer identity headers win) and marked
/// `smime_unwrapped`; anything else — including an opaque message
/// whose unwrapping fails — takes the plain `rfc822` path unchanged,
/// so the message shows its `.p7m` attachment exactly as before this
/// stage. Encrypted messages are never unwrapped (Phase 3).
pub fn to_raw_message_for_ingest(
    raw: &[u8],
    id: &str,
    label_ids: Vec<String>,
) -> Result<crate::mime::RawMessage, crate::provider::ProviderError> {
    if detect::detect(raw) == SmimeKind::OpaqueSigned {
        if let Ok(mut message) = opaque_to_raw_message(raw, id, label_ids.clone()) {
            message.smime_unwrapped = true;
            return Ok(message);
        }
    }
    crate::provider::imap::rfc822::to_raw_message(raw, id, label_ids)
}

#[cfg(test)]
mod tests {
    use super::*;

    const OPAQUE_RSA: &[u8] = include_bytes!("../../smime/src/fixtures/opaque-rsa.eml");

    #[test]
    fn platform_store_matches_platform() {
        #[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
        assert!(platform_store().is_some());
        #[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
        assert!(platform_store().is_none());
    }

    #[test]
    fn opaque_fixture_converts_through_rfc822_and_normalizes() {
        let raw = opaque_to_raw_message(OPAQUE_RSA, "fixture-opaque", vec!["INBOX".into()])
            .expect("inner converts to RawMessage");
        let normalized = crate::mime::normalize(&raw).expect("inner normalizes");
        assert_eq!(normalized.subject, "Opaque S/MIME fixture");
        assert!(normalized.body_text.contains("Opaque plain body."));
        assert!(normalized.body_html.contains("<p>Opaque"));
    }

    #[test]
    fn ingest_helper_unwraps_opaque_and_marks_it() {
        let raw = to_raw_message_for_ingest(OPAQUE_RSA, "ingest-opaque", vec!["INBOX".into()])
            .expect("opaque fixture ingests");
        assert!(raw.smime_unwrapped);
        let normalized = crate::mime::normalize(&raw).expect("inner normalizes");
        assert_eq!(normalized.subject, "Opaque S/MIME fixture");
        assert!(normalized.body_text.contains("Opaque plain body."));
    }

    #[test]
    fn ingest_helper_falls_back_to_the_plain_parse_when_unwrap_fails() {
        let broken: &[u8] = b"From: Alice Example <alice@example.com>\r\n\
To: Bob <bob@example.com>\r\nSubject: Broken opaque\r\n\
Content-Type: application/pkcs7-mime; smime-type=signed-data\r\n\
Content-Transfer-Encoding: base64\r\n\r\n!!!not-a-cms-blob!!!\r\n";
        assert_eq!(detect::detect(broken), SmimeKind::OpaqueSigned);
        let raw = to_raw_message_for_ingest(broken, "ingest-broken", vec![])
            .expect("plain parse still succeeds");
        assert!(!raw.smime_unwrapped);
        assert_eq!(raw.payload.mime_type, "application/pkcs7-mime");

        let plain: &[u8] = b"From: Alice <alice@example.com>\r\nSubject: Hi\r\n\r\nbody\r\n";
        let raw = to_raw_message_for_ingest(plain, "ingest-plain", vec![]).expect("plain ingests");
        assert!(!raw.smime_unwrapped);
    }

    fn deep_entity(depth: usize) -> Vec<u8> {
        if depth == 0 {
            return b"Content-Type: text/plain\r\n\r\ndeep leaf".to_vec();
        }
        let boundary = format!("deep-{depth}");
        let mut out = format!(
            "Content-Type: multipart/mixed; boundary=\"{boundary}\"\r\n\r\n--{boundary}\r\n"
        )
        .into_bytes();
        out.extend_from_slice(&deep_entity(depth - 1));
        out.extend_from_slice(format!("\r\n--{boundary}--").as_bytes());
        out
    }

    #[test]
    fn rfc822_rejects_overdeep_unwrapped_inner_entity() {
        let inner = deep_entity(40);
        let err = crate::provider::imap::rfc822::to_raw_message(&inner, "test-deep", vec![])
            .expect_err("over-deep inner must be refused");
        let _ = err;
    }
}
