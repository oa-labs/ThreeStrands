//! macOS Keychain signing identities (Mail Verification Phase 2,
//! threestrands-9b9.2).
//!
//! Identities come from a Keychain search for the `identity` item
//! class (certificate + private key, refs loaded, no result limit);
//! each leaf is filtered through
//! [`signing_candidate`](super::super::sign::signing_candidate), the
//! same policy the Phase 1 verifier applies to a sender. The
//! certificate chain embedded in outgoing mail is the evaluated
//! `SecTrust` chain with the root dropped (recipients anchor the
//! root themselves); when trust evaluation yields no usable chain
//! the signer falls back to the leaf alone rather than failing.
//! Signing delegates the digest + padding to `SecKey`'s
//! "…Message…" algorithms, so private keys never leave the Keychain
//! and keys that require user presence (Touch ID, smartcard PIN) get
//! their system prompt from the OS.
//!
//! `SecTrustCopyCertificateChain` (macOS 12+) sits behind
//! security-framework's `macos-12` feature, which this project does
//! not enable (no new crate features), and the app's deployment
//! target is macOS 10.15 -- so the evaluated chain is read with the
//! deprecated `SecTrustGetCertificateCount` /
//! `SecTrustGetCertificateAtIndex` pair instead. Both remain
//! functional on current macOS; the deprecation is an API-evolution
//! notice, not a removal.
//!
//! Nothing here logs certificate contents, addresses, fingerprints,
//! digests, or signature bytes; store/signer errors are static
//! literals from `sign.rs`'s error types.
//!
//! Every method may block on an OS prompt (locked Keychain,
//! smartcard PIN) and belongs on a blocking thread; callers must not
//! hold the database or accounts locks across these calls.

use std::ptr;
use std::time::SystemTime;

use cms::der::{Decode, Encode};
use core_foundation::base::TCFType;
use core_foundation::dictionary::CFDictionaryRef;
use core_foundation::string::CFStringRef;
use security_framework::certificate::SecCertificate;
use security_framework::identity::SecIdentity;
use security_framework::item::{ItemClass, ItemSearchOptions, Limit, Reference, SearchResult};
use security_framework::key::{Algorithm, SecKey};
use security_framework::policy::SecPolicy;
use security_framework::trust::SecTrust;
use security_framework_sys::base::SecPolicyRef;
use security_framework_sys::certificate::kSecPolicyAppleSMIME;
use sha2::{Digest, Sha256};
use x509_cert::Certificate;

use crate::smime::policy;
use crate::smime::sign::{
    signing_candidate, NotSignable, SignError, SigningCandidate, SigningIdentityStore,
    SigningKeyKind, SmimeSigner, StoreError,
};
use crate::smime::MAX_CERTIFICATES;

/// `errSecItemNotFound`: a Keychain search with no matches reports
/// this instead of an empty result.
const ERR_SEC_ITEM_NOT_FOUND: i32 = -25300;
/// `errSecInteractionNotAllowed`: the Keychain is locked (or the item
/// needs user authentication) and no prompt may be shown.
const ERR_SEC_INTERACTION_NOT_ALLOWED: i32 = -25308;

extern "C" {
    // security-framework-sys does not declare this public entry point
    // (the same declaration `trust/macos.rs` uses for the verifier).
    fn SecPolicyCreateWithProperties(
        policy_oid: CFStringRef,
        properties: CFDictionaryRef,
    ) -> SecPolicyRef;
}

/// The Apple S/MIME policy with no properties (no email constraint),
/// used to build the certificate chain for a signing identity.
/// `None` when the OS fails to create it.
fn smime_policy() -> Option<SecPolicy> {
    // SAFETY: `kSecPolicyAppleSMIME` is a framework-owned constant
    // string with static lifetime; the NULL properties dictionary
    // means "no policy options".
    let policy_oid = unsafe { kSecPolicyAppleSMIME };
    // SAFETY: following the Create rule, the returned reference is
    // owned by the caller and is wrapped below; a NULL dictionary
    // is documented as valid for this function.
    let policy_ref = unsafe { SecPolicyCreateWithProperties(policy_oid, ptr::null_mut()) };
    if policy_ref.is_null() {
        return None;
    }
    // SAFETY: just checked non-NULL and the Create rule transfers
    // ownership to us.
    Some(unsafe { SecPolicy::wrap_under_create_rule(policy_ref) })
}

/// Lower-case hex SHA-256 of a leaf DER: the fingerprint encoding
/// [`SigningCandidate::fingerprint`] uses.
fn fingerprint_of(leaf_der: &[u8]) -> String {
    hex::encode(Sha256::digest(leaf_der))
}

/// Whether a computed fingerprint matches a caller-supplied one.
/// Comparison is case-insensitive (a pin saved from UI text may be
/// either case); anything else -- different length, non-hex -- is a
/// miss, never an error.
fn fingerprint_matches(computed: &str, requested: &str) -> bool {
    computed.eq_ignore_ascii_case(requested)
}

/// The `SecKey` signature algorithm for a signing key kind. The
/// "Message" variants hash the input (the signed-attributes DER)
/// internally, which is exactly the `SmimeSigner::sign` contract.
fn algorithm_for(kind: SigningKeyKind) -> Algorithm {
    match kind {
        SigningKeyKind::Rsa => Algorithm::RSASignatureMessagePKCS1v15SHA256,
        SigningKeyKind::EcP256 => Algorithm::ECDSASignatureMessageX962SHA256,
        SigningKeyKind::EcP384 => Algorithm::ECDSASignatureMessageX962SHA384,
    }
}

/// Whether `cert` is self-signed (subject == issuer), by DER
/// comparison of the two names. Unencodable names fail closed.
fn is_self_signed(cert: &Certificate) -> bool {
    let tbs = cert.tbs_certificate();
    match (tbs.subject().to_der(), tbs.issuer().to_der()) {
        (Ok(subject), Ok(issuer)) => subject == issuer,
        _ => false,
    }
}

/// Drop the root from an evaluated chain (leaf first): the last
/// certificate goes only when it is self-signed and something
/// remains without it, so a lone self-signed leaf still yields a
/// chain of one. Unparseable trailing certificates are kept --
/// `signed_data` re-validates every chain member.
fn chain_without_root(chain: &[Vec<u8>]) -> Vec<Vec<u8>> {
    if chain.len() <= 1 {
        return chain.to_vec();
    }
    let root_is_self_signed = chain
        .last()
        .and_then(|der| Certificate::from_der(der).ok())
        .is_some_and(|last| is_self_signed(&last));
    if root_is_self_signed {
        chain[..chain.len() - 1].to_vec()
    } else {
        chain.to_vec()
    }
}

/// DER-encode one ECDSA integer (non-negative, from a raw signature
/// half): leading zero bytes are stripped (keeping at least one),
/// and a `0x00` is prepended when the high bit is set so the value
/// stays positive.
fn der_integer(value: &[u8]) -> Vec<u8> {
    let first_significant = value.iter().position(|byte| *byte != 0);
    let significant: &[u8] = match first_significant {
        Some(index) => value.get(index..).unwrap_or(&[]),
        None => value.last().map_or(&[], |last| std::slice::from_ref(last)),
    };
    // `value` is a raw signature half and never empty in practice;
    // an empty half encodes as the integer zero rather than failing.
    let significant = if significant.is_empty() {
        &[0]
    } else {
        significant
    };
    let padded = significant.first().is_some_and(|byte| byte & 0x80 != 0);
    let mut encoded = vec![
        0x02,
        u8::try_from(significant.len() + usize::from(padded)).unwrap_or(u8::MAX),
    ];
    if padded {
        encoded.push(0x00);
    }
    encoded.extend_from_slice(significant);
    encoded
}

/// Normalize an ECDSA signature from `SecKey` to CMS format (DER
/// `Ecdsa-Sig-Value`). The `…MessageX962…` algorithms already return
/// DER, which passes through after a header sanity check; a raw
/// `r||s` of the curve's size is converted. Anything else is refused
/// instead of being embedded as a signature no verifier accepts.
/// RSA signatures are returned unchanged.
fn cms_ecdsa_signature(bytes: &[u8], kind: SigningKeyKind) -> Result<Vec<u8>, SignError> {
    let raw_len = match kind {
        SigningKeyKind::Rsa => return Ok(bytes.to_vec()),
        SigningKeyKind::EcP256 => 64,
        SigningKeyKind::EcP384 => 96,
    };
    if bytes.len() == raw_len {
        let half = raw_len / 2;
        let Some((r, s)) = bytes.split_at_checked(half) else {
            return Err(SignError::Signer("unexpected ECDSA signature encoding"));
        };
        let mut body = der_integer(r);
        body.extend_from_slice(&der_integer(s));
        // P-256 bodies are ≤ 70 bytes and P-384 ≤ 102, so the
        // short-form length always suffices; refuse rather than
        // emit a long-form length this helper does not encode.
        let Ok(len) = u8::try_from(body.len()) else {
            return Err(SignError::Signer("unexpected ECDSA signature encoding"));
        };
        let mut der = vec![0x30, len];
        der.extend_from_slice(&body);
        return Ok(der);
    }
    // Already DER: SEQUENCE tag with a short-form length covering
    // exactly the remaining bytes.
    let is_der_sequence = matches!(
        bytes,
        [0x30, len, ..] if *len < 0x80 && usize::from(*len) + 2 == bytes.len()
    );
    if is_der_sequence {
        return Ok(bytes.to_vec());
    }
    Err(SignError::Signer("unexpected ECDSA signature encoding"))
}

/// Search the default Keychain search list for every identity item.
/// A search with no matches is an empty list, not an error; a locked
/// Keychain reports [`StoreError::Unavailable`].
fn search_identities() -> Result<Vec<SecIdentity>, StoreError> {
    let results = ItemSearchOptions::new()
        .class(ItemClass::identity())
        .load_refs(true)
        .limit(Limit::All)
        .search();
    let results = match results {
        Ok(results) => results,
        Err(error) if error.code() == ERR_SEC_ITEM_NOT_FOUND => return Ok(Vec::new()),
        Err(error) if error.code() == ERR_SEC_INTERACTION_NOT_ALLOWED => {
            return Err(StoreError::Unavailable);
        }
        Err(_) => return Err(StoreError::Backend("keychain search failed")),
    };
    let mut identities = Vec::new();
    for result in results {
        if let SearchResult::Ref(Reference::Identity(identity)) = result {
            identities.push(identity);
        }
    }
    Ok(identities)
}

/// Build the chain to embed for `leaf`: its evaluated `SecTrust`
/// chain with the root dropped. Network fetching of intermediates is
/// disabled -- signing must not silently reach the network, and a
/// leaf-only chain still signs (recipients anchor intermediates
/// themselves). Any failure (no policy, trust creation, empty or
/// over-long evaluated chain) falls back to the leaf alone.
fn build_chain(leaf: &SecCertificate) -> Vec<Vec<u8>> {
    let evaluated = smime_policy().and_then(|policy| {
        let mut trust =
            SecTrust::create_with_certificates(std::slice::from_ref(leaf), &[policy]).ok()?;
        // Best-effort: chain building below works without it.
        let _ = trust.set_network_fetch_allowed(false);
        // The evaluation result decides trust, which the recipient
        // judges; here we only need the chain trustd built, and a
        // partially built chain (untrusted root) embeds as well as
        // a trusted one, so the outcome is deliberately ignored.
        let _ = trust.evaluate_with_error();
        #[allow(deprecated)]
        let count = trust.certificate_count();
        let count = usize::try_from(count).ok()?;
        if count == 0 || count > MAX_CERTIFICATES {
            return None;
        }
        let mut ders = Vec::with_capacity(count);
        for index in 0..count {
            #[allow(deprecated)]
            let certificate = trust.certificate_at_index(index as isize);
            ders.push(certificate?.to_der());
        }
        if ders.is_empty() {
            None
        } else {
            Some(ders)
        }
    });
    match evaluated {
        Some(chain) => chain_without_root(&chain),
        None => vec![leaf.to_der()],
    }
}

/// A `SecKey` signing identity resolved from the Keychain. Holds the
/// chain DERs and the opaque `SecKey` ref; the private key itself
/// never leaves the OS store.
struct MacosSigner {
    chain: Vec<Vec<u8>>,
    kind: SigningKeyKind,
    key: SecKey,
}

impl SmimeSigner for MacosSigner {
    fn certificate_chain(&self) -> &[Vec<u8>] {
        &self.chain
    }

    fn key_kind(&self) -> SigningKeyKind {
        self.kind
    }

    fn sign(&self, message: &[u8]) -> Result<Vec<u8>, SignError> {
        let signature = self
            .key
            .create_signature(algorithm_for(self.kind), message)
            .map_err(|_| SignError::Signer("keychain signing failed"))?;
        cms_ecdsa_signature(&signature, self.kind)
    }
}

/// [`SigningIdentityStore`] over the macOS Keychain. Stateless: each
/// call searches the Keychain afresh, so identities added or removed
/// since the last call are picked up and no `SecIdentity` refs are
/// held across calls.
pub struct MacosIdentityStore;

impl MacosIdentityStore {
    pub fn new() -> Self {
        Self
    }
}

impl Default for MacosIdentityStore {
    fn default() -> Self {
        Self::new()
    }
}

impl SigningIdentityStore for MacosIdentityStore {
    fn identities_for(
        &self,
        address: &str,
        now: SystemTime,
    ) -> Result<Vec<SigningCandidate>, StoreError> {
        let identities = search_identities()?;
        let mut candidates = Vec::new();
        for identity in &identities {
            // An identity whose certificate cannot be copied cannot
            // be evaluated; skip it rather than failing the listing
            // for the identities that can.
            let Ok(certificate) = identity.certificate() else {
                continue;
            };
            let leaf_der = certificate.to_der();
            if let Ok(candidate) = signing_candidate(&leaf_der, address, now) {
                candidates.push(candidate);
            }
        }
        Ok(candidates)
    }

    fn signer(&self, fingerprint: &str) -> Result<Box<dyn SmimeSigner>, StoreError> {
        let identities = search_identities()?;
        for identity in identities {
            let Ok(certificate) = identity.certificate() else {
                continue;
            };
            let leaf_der = certificate.to_der();
            if !fingerprint_matches(&fingerprint_of(&leaf_der), fingerprint) {
                continue;
            }
            // The fingerprint names exactly one leaf; re-run the
            // candidate policy against the leaf's own first SAN
            // address at signing time to learn its key kind (and to
            // refuse a pin that has since expired or otherwise
            // become unusable, instead of signing with a certificate
            // every recipient would reject).
            let parsed = Certificate::from_der(&leaf_der)
                .map_err(|_| StoreError::Backend("signing certificate is malformed"))?;
            let address =
                policy::san_emails(&parsed)
                    .into_iter()
                    .next()
                    .ok_or(StoreError::Backend(
                        "signing certificate has no email address",
                    ))?;
            let candidate = signing_candidate(&leaf_der, &address, SystemTime::now()).map_err(
                |err| match err {
                    NotSignable::Expired | NotSignable::NotYetValid => {
                        StoreError::Backend("signing certificate is not currently valid")
                    }
                    _ => StoreError::Backend("signing certificate is not usable for signing"),
                },
            )?;
            let key = identity.private_key().map_err(|error| {
                if error.code() == ERR_SEC_INTERACTION_NOT_ALLOWED {
                    StoreError::Unavailable
                } else {
                    StoreError::Backend("signing private key is unavailable")
                }
            })?;
            return Ok(Box::new(MacosSigner {
                chain: build_chain(&certificate),
                kind: candidate.key_kind,
                key,
            }));
        }
        Err(StoreError::NotFound)
    }
}

#[cfg(test)]
mod tests {
    use std::time::SystemTime;

    use base64::Engine as _;

    use super::{
        algorithm_for, chain_without_root, cms_ecdsa_signature, fingerprint_matches,
        MacosIdentityStore,
    };
    use crate::smime::sign::{SigningIdentityStore, SigningKeyKind};

    const ROOT_CA_PEM: &[u8] = include_bytes!("../fixtures/test-root-ca.pem");
    const INTERMEDIATE_CA_PEM: &[u8] = include_bytes!("../fixtures/test-intermediate-ca.pem");
    const LEAF_PEM: &[u8] = include_bytes!("../fixtures/test-leaf.pem");

    fn pem_der(pem: &[u8]) -> Vec<u8> {
        let text = std::str::from_utf8(pem).expect("fixture PEM is UTF-8");
        let base64: String = text
            .lines()
            .filter(|line| !line.starts_with("-----"))
            .collect();
        base64::engine::general_purpose::STANDARD
            .decode(base64)
            .expect("fixture PEM body is valid base64")
    }

    #[test]
    fn fingerprint_matching_is_case_insensitive_only() {
        let computed = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
        assert!(fingerprint_matches(computed, computed));
        assert!(fingerprint_matches(
            computed,
            "0123456789ABCDEF0123456789ABCDEF0123456789ABCDEF0123456789ABCDEF"
        ));
        assert!(!fingerprint_matches(computed, "00"));
        assert!(!fingerprint_matches(computed, ""));
        assert!(!fingerprint_matches(
            computed,
            "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdeg"
        ));
        assert!(!fingerprint_matches(computed, &format!(" {computed}")));
    }

    #[test]
    fn algorithm_selection_covers_every_key_kind() {
        assert!(matches!(
            algorithm_for(SigningKeyKind::Rsa),
            security_framework::key::Algorithm::RSASignatureMessagePKCS1v15SHA256
        ));
        assert!(matches!(
            algorithm_for(SigningKeyKind::EcP256),
            security_framework::key::Algorithm::ECDSASignatureMessageX962SHA256
        ));
        assert!(matches!(
            algorithm_for(SigningKeyKind::EcP384),
            security_framework::key::Algorithm::ECDSASignatureMessageX962SHA384
        ));
    }

    #[test]
    fn chain_drops_only_a_trailing_self_signed_root() {
        let leaf = pem_der(LEAF_PEM);
        let intermediate = pem_der(INTERMEDIATE_CA_PEM);
        let root = pem_der(ROOT_CA_PEM);

        // Full evaluated chain: the root (self-signed) is dropped.
        assert_eq!(
            chain_without_root(&[leaf.clone(), intermediate.clone(), root.clone()]),
            vec![leaf.clone(), intermediate.clone()]
        );
        // No root presented: nothing is dropped.
        assert_eq!(
            chain_without_root(&[leaf.clone(), intermediate.clone()]),
            vec![leaf.clone(), intermediate.clone()]
        );
        // A lone self-signed certificate is kept (it is the leaf).
        assert_eq!(chain_without_root(&[root.clone()]), vec![root.clone()]);
        // A lone leaf is kept.
        assert_eq!(chain_without_root(&[leaf.clone()]), vec![leaf.clone()]);
        // An unparseable trailing certificate cannot be judged
        // self-signed, so the chain passes through unchanged.
        let garbage = b"not a certificate".to_vec();
        assert_eq!(
            chain_without_root(&[leaf.clone(), garbage.clone()]),
            vec![leaf, garbage]
        );
        // An empty chain stays empty (`signed_data` refuses it).
        assert!(chain_without_root(&[]).is_empty());
    }

    #[test]
    fn raw_ecdsa_signature_converts_to_der_with_minimal_integers() {
        // r = 0x01, s = 0x02, each left-padded to 32 bytes.
        let mut raw = vec![0u8; 64];
        raw[31] = 0x01;
        raw[63] = 0x02;
        assert_eq!(
            cms_ecdsa_signature(&raw, SigningKeyKind::EcP256).expect("converts"),
            vec![0x30, 0x06, 0x02, 0x01, 0x01, 0x02, 0x01, 0x02]
        );

        // High bit set: a 0x00 pad keeps the integer positive.
        let mut raw = vec![0u8; 64];
        raw[31] = 0x80;
        raw[63] = 0xff;
        assert_eq!(
            cms_ecdsa_signature(&raw, SigningKeyKind::EcP256).expect("converts"),
            vec![0x30, 0x08, 0x02, 0x02, 0x00, 0x80, 0x02, 0x02, 0x00, 0xff]
        );

        // Zero halves encode as the integer zero, not empty integers.
        assert_eq!(
            cms_ecdsa_signature(&[0u8; 96], SigningKeyKind::EcP384).expect("converts"),
            vec![0x30, 0x06, 0x02, 0x01, 0x00, 0x02, 0x01, 0x00]
        );
    }

    #[test]
    fn der_ecdsa_signature_passes_through_and_garbage_is_refused() {
        // The `…MessageX962…` output shape: short-form SEQUENCE
        // whose length covers the rest exactly.
        let der = vec![0x30, 0x06, 0x02, 0x01, 0x01, 0x02, 0x01, 0x02];
        assert_eq!(
            cms_ecdsa_signature(&der, SigningKeyKind::EcP256).expect("passes through"),
            der
        );
        // Wrong raw length and not a DER header.
        assert!(cms_ecdsa_signature(&[0x01, 0x02, 0x03], SigningKeyKind::EcP256).is_err());
        // SEQUENCE tag but the length does not cover the input.
        assert!(
            cms_ecdsa_signature(&[0x30, 0x7f, 0x02, 0x01, 0x01], SigningKeyKind::EcP384).is_err()
        );
        assert!(cms_ecdsa_signature(&[], SigningKeyKind::EcP256).is_err());
    }

    #[test]
    fn rsa_signature_is_returned_unchanged() {
        let signature = vec![0x2au8; 256];
        assert_eq!(
            cms_ecdsa_signature(&signature, SigningKeyKind::Rsa).expect("passthrough"),
            signature
        );
    }

    /// Opt-in only: needs a real S/MIME identity (certificate +
    /// private key) in the developer's login Keychain. Verifies the
    /// search/listing path against the live Keychain without
    /// asserting anything about which identities exist.
    #[test]
    #[ignore = "needs a real S/MIME identity in the login keychain"]
    fn real_keychain_store_lists_without_panicking() {
        let store = MacosIdentityStore::new();
        let found = store
            .identities_for("alice@example.com", SystemTime::now())
            .expect("keychain search succeeds");
        for candidate in &found {
            assert_eq!(candidate.fingerprint.len(), 64);
            assert!(candidate
                .fingerprint
                .chars()
                .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()));
        }
        // An unknown fingerprint resolves to NotFound (or a store
        // error if the Keychain is locked), never a signer.
        assert!(store.signer(&"00".repeat(32)).is_err());
    }
}
