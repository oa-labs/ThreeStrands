//! X.509 path validation for S/MIME signers (`rustls-webpki`) against
//! caller-supplied trust anchors: the Linux backend's engine.
//!
//! This module compiles on Linux and under `cfg(test)` everywhere, so
//! its tests run on every platform. The Linux backend (`linux.rs`)
//! loads the system roots once and hands them here as [`Anchors`]; the
//! platform-neutral checks in [`super::super::policy`] (Email
//! Protection EKU presence on the leaf, KeyUsage for signing, the
//! `From:` address against the leaf's `rfc822Name` SAN, leaf validity)
//! have already run by the time a survivor reaches this module, and
//! the caller's `From:` matching stays there — this module receives
//! no address and performs no identity matching of its own.
//!
//! Webpki checks the EKU on the leaf and on every intermediate in
//! the built path, and enforces `BasicConstraints`,
//! path-length, validity-window and name-constraint rules along the
//! chain. The EKU check is `required_if_present`: a certificate
//! whose EKU extension is present must list Email Protection, while
//! an absent extension is unconstrained (RFC 5280) and passes. The
//! leaf still cannot slip through without the extension in the
//! assembled verifier, because the platform-neutral policy layer
//! requires explicit Email Protection on the leaf before the trust
//! store is consulted. `required` would instead reject every chain
//! whose intermediate carries no EKU extension — including the
//! committed fixtures — which neither macOS nor Windows does.
//! Webpki does not implement `rfc822Name` name constraints: an
//! `rfc822Name` permitted/excluded subtree (and any other name form
//! webpki does not understand) fails closed, so a leaf under an
//! `rfc822Name`-constrained intermediate reports
//! [`TrustResult::UntrustedIssuer`], never trusted. That is
//! acceptable: accepting it would mean guessing at a constraint the
//! library cannot evaluate.
//!
//! No CRLs are supplied (there is no OS revocation service on Linux
//! for S/MIME the way macOS/Windows offer one), so revocation is not
//! checked here; the [`TrustResult::Revoked`] mapping below is kept
//! for completeness should a revocation source ever be passed in.
//! Validity is always evaluated at the supplied instant — the
//! strict current-time rule — never at a sender-chosen `signingTime`
//! or `Date:`.

use std::time::SystemTime;

use rustls_pki_types::{CertificateDer, TrustAnchor, UnixTime};

use super::TrustResult;

/// DER value bytes (no tag/length) of the Email Protection EKU OID
/// `1.3.6.1.5.5.7.3.4` (`id-kp-emailProtection`), passed to
/// [`webpki::KeyUsage::required_if_present`].
const EMAIL_PROTECTION_EKU: &[u8] = &[0x2b, 0x06, 0x01, 0x05, 0x05, 0x07, 0x03, 0x04];

/// Owned trust anchors built from root-certificate DER.
///
/// Roots that fail to parse as a trust anchor are skipped silently:
/// system bundles can contain a stale or malformed entry, and one bad
/// root must neither poison the store nor fail the whole load.
pub(super) struct Anchors(Vec<TrustAnchor<'static>>);

impl Anchors {
    /// Build anchors from root DER bytes, skipping any root that
    /// [`webpki::anchor_from_trusted_cert`] rejects.
    pub(super) fn from_roots<'a>(roots: impl IntoIterator<Item = &'a [u8]>) -> Self {
        let mut anchors = Vec::new();
        for der in roots {
            let cert = CertificateDer::from(der);
            if let Ok(anchor) = webpki::anchor_from_trusted_cert(&cert) {
                anchors.push(anchor.to_owned());
            }
        }
        Self(anchors)
    }

    /// Whether no usable root was loaded.
    pub(super) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

/// Validate `leaf_der` against `anchors`, building a path through
/// `intermediates_der` (every non-leaf certificate the message
/// carried), at the instant `now`.
///
/// Fail-closed throughout: an unparsable leaf, an empty anchor set,
/// an instant before the Unix epoch (which cannot be represented for
/// webpki), and every webpki error other than the validity-window
/// and revocation ones below map to a non-trusted outcome. This
/// function never panics on certificate bytes: they come from an
/// untrusted message.
pub(super) fn validate(
    anchors: &Anchors,
    leaf_der: &[u8],
    intermediates_der: &[Vec<u8>],
    now: SystemTime,
) -> TrustResult {
    if anchors.is_empty() {
        return TrustResult::Unavailable;
    }
    let Ok(elapsed) = now.duration_since(SystemTime::UNIX_EPOCH) else {
        return TrustResult::Unavailable;
    };
    let time = UnixTime::since_unix_epoch(elapsed);

    let leaf = CertificateDer::from(leaf_der);
    let Ok(end_entity) = webpki::EndEntityCert::try_from(&leaf) else {
        return TrustResult::UntrustedIssuer;
    };
    let intermediates: Vec<CertificateDer<'_>> = intermediates_der
        .iter()
        .map(|der| CertificateDer::from(der.as_slice()))
        .collect();

    match end_entity.verify_for_usage(
        webpki::ALL_VERIFICATION_ALGS,
        &anchors.0,
        &intermediates,
        time,
        // `required_if_present`, not `required`: see the module docs
        // (an absent EKU extension on an intermediate is unconstrained).
        webpki::KeyUsage::required_if_present(EMAIL_PROTECTION_EKU),
        None,
        None,
    ) {
        Ok(_) => TrustResult::Trusted,
        Err(webpki::Error::CertExpired { .. } | webpki::Error::CertNotValidYet { .. }) => {
            TrustResult::Expired
        }
        Err(webpki::Error::CertRevoked) => TrustResult::Revoked,
        Err(_) => TrustResult::UntrustedIssuer,
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, SystemTime};

    use cms::der::Decode as _;
    use rcgen::{
        BasicConstraints, CertificateParams, DnType, ExtendedKeyUsagePurpose, GeneralSubtree, IsCa,
        Issuer, KeyPair, KeyUsagePurpose, NameConstraints, SanType,
    };
    use rustls_pki_types::{pem::PemObject as _, CertificateDer};
    use x509_cert::Certificate;

    use super::{validate, Anchors};
    use crate::smime::TrustResult;

    const ROOT_PEM: &[u8] = include_bytes!("../fixtures/test-root-ca.pem");
    const INTERMEDIATE_PEM: &[u8] = include_bytes!("../fixtures/test-intermediate-ca.pem");
    const LEAF_PEM: &[u8] = include_bytes!("../fixtures/test-leaf.pem");
    const LEAF_EC_PEM: &[u8] = include_bytes!("../fixtures/test-leaf-ec.pem");
    const LEAF_TLS_PEM: &[u8] = include_bytes!("../fixtures/test-leaf-tls.pem");

    /// The validity window of a test certificate, read back from its
    /// DER so evaluation instants derive from the certificate itself
    /// rather than from hard-coded dates.
    fn validity_of(der: &[u8]) -> (SystemTime, SystemTime) {
        let cert = Certificate::from_der(der).expect("test certificate parses");
        let meta = crate::smime::policy::certificate_metadata(&cert, der);
        (meta.not_before, meta.not_after)
    }

    /// An instant inside `der`'s validity window (its midpoint).
    fn valid_now(der: &[u8]) -> SystemTime {
        let (not_before, not_after) = validity_of(der);
        let span = not_after
            .duration_since(not_before)
            .expect("not_after is after not_before");
        not_before + span / 2
    }

    fn fixture_der(pem: &[u8]) -> Vec<u8> {
        let mut iter = <CertificateDer<'static>>::pem_slice_iter(pem);
        let cert = iter
            .next()
            .expect("fixture PEM has a certificate")
            .expect("fixture PEM decodes");
        cert.to_vec()
    }

    struct Chain {
        root_der: Vec<u8>,
        intermediate_der: Vec<u8>,
        leaf_der: Vec<u8>,
    }

    impl Chain {
        fn anchors(&self) -> Anchors {
            Anchors::from_roots([self.root_der.as_slice()])
        }

        fn intermediates(&self) -> Vec<Vec<u8>> {
            vec![self.intermediate_der.clone()]
        }

        fn evaluate(&self, now: SystemTime) -> TrustResult {
            validate(&self.anchors(), &self.leaf_der, &self.intermediates(), now)
        }
    }

    #[derive(Clone)]
    struct ChainOpts {
        leaf_eku: ExtendedKeyUsagePurpose,
        intermediate_eku: Option<ExtendedKeyUsagePurpose>,
        intermediate_constraints: Option<NameConstraints>,
        leaf_sans: Vec<SanType>,
    }

    impl Default for ChainOpts {
        fn default() -> Self {
            Self {
                leaf_eku: ExtendedKeyUsagePurpose::EmailProtection,
                intermediate_eku: Some(ExtendedKeyUsagePurpose::EmailProtection),
                intermediate_constraints: None,
                leaf_sans: vec![
                    SanType::Rfc822Name("alice@example.com".try_into().expect("valid IA5 SAN")),
                    SanType::DnsName("alice.example.com".try_into().expect("valid IA5 SAN")),
                ],
            }
        }
    }

    fn ca_params(
        cn: &str,
        eku: Option<ExtendedKeyUsagePurpose>,
        constraints: Option<NameConstraints>,
        not_before: SystemTime,
        not_after: SystemTime,
    ) -> CertificateParams {
        let mut params = CertificateParams::new(vec![]).expect("rcgen CA params");
        params.distinguished_name.push(DnType::CommonName, cn);
        params.not_before = not_before.into();
        params.not_after = not_after.into();
        params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
        params.key_usages = vec![
            KeyUsagePurpose::DigitalSignature,
            KeyUsagePurpose::KeyCertSign,
            KeyUsagePurpose::CrlSign,
        ];
        if let Some(eku) = eku {
            params.extended_key_usages = vec![eku];
        }
        params.name_constraints = constraints;
        params.use_authority_key_identifier_extension = true;
        params
    }

    /// A root -> intermediate -> leaf chain. All three certificates
    /// share a validity window around the current instant; tests
    /// derive their evaluation instants from the leaf's parsed
    /// validity (see [`validity_of`]), never from hard-coded dates.
    fn make_chain(opts: &ChainOpts) -> Chain {
        let now = SystemTime::now();
        let not_before = now
            .checked_sub(Duration::from_secs(86_400))
            .expect("test window starts after the epoch");
        let not_after = now
            .checked_add(Duration::from_secs(365 * 86_400))
            .expect("test window ends in range");

        let root_key = KeyPair::generate().expect("root key");
        let root_params = ca_params("Test Root", None, None, not_before, not_after);
        let root_cert = root_params.self_signed(&root_key).expect("root self-signs");
        let root_issuer = Issuer::new(root_params, root_key);

        let intermediate_key = KeyPair::generate().expect("intermediate key");
        let intermediate_params = ca_params(
            "Test Intermediate",
            opts.intermediate_eku.clone(),
            opts.intermediate_constraints.clone(),
            not_before,
            not_after,
        );
        let intermediate_cert = intermediate_params
            .signed_by(&intermediate_key, &root_issuer)
            .expect("intermediate is signed by the root");
        let intermediate_issuer = Issuer::new(intermediate_params, intermediate_key);

        let leaf_key = KeyPair::generate().expect("leaf key");
        let mut leaf_params = CertificateParams::new(vec![]).expect("rcgen leaf params");
        leaf_params
            .distinguished_name
            .push(DnType::CommonName, "Test Leaf");
        leaf_params.not_before = not_before.into();
        leaf_params.not_after = not_after.into();
        leaf_params.subject_alt_names = opts.leaf_sans.clone();
        leaf_params.key_usages = vec![
            KeyUsagePurpose::DigitalSignature,
            KeyUsagePurpose::ContentCommitment,
        ];
        leaf_params.extended_key_usages = vec![opts.leaf_eku.clone()];
        leaf_params.use_authority_key_identifier_extension = true;
        let leaf_cert = leaf_params
            .signed_by(&leaf_key, &intermediate_issuer)
            .expect("leaf is signed by the intermediate");

        Chain {
            root_der: root_cert.der().to_vec(),
            intermediate_der: intermediate_cert.der().to_vec(),
            leaf_der: leaf_cert.der().to_vec(),
        }
    }

    fn make_root_der() -> Vec<u8> {
        let now = SystemTime::now();
        let not_before = now
            .checked_sub(Duration::from_secs(86_400))
            .expect("test window starts after the epoch");
        let not_after = now
            .checked_add(Duration::from_secs(365 * 86_400))
            .expect("test window ends in range");
        let key = KeyPair::generate().expect("root key");
        ca_params("Unrelated Root", None, None, not_before, not_after)
            .self_signed(&key)
            .expect("unrelated root self-signs")
            .der()
            .to_vec()
    }

    #[test]
    fn root_intermediate_leaf_with_email_protection_is_trusted() {
        let chain = make_chain(&ChainOpts::default());
        assert_eq!(
            chain.evaluate(valid_now(&chain.leaf_der)),
            TrustResult::Trusted
        );
    }

    #[test]
    fn after_leaf_not_after_is_expired_and_before_not_before_is_expired() {
        let chain = make_chain(&ChainOpts::default());
        let (not_before, not_after) = validity_of(&chain.leaf_der);

        let after = not_after
            .checked_add(Duration::from_secs(86_400))
            .expect("after-expiry instant in range");
        assert_eq!(chain.evaluate(after), TrustResult::Expired);

        let before = not_before
            .checked_sub(Duration::from_secs(86_400))
            .expect("before-validity instant after the epoch");
        assert_eq!(chain.evaluate(before), TrustResult::Expired);
    }

    #[test]
    fn leaf_with_server_auth_only_eku_is_untrusted() {
        let opts = ChainOpts {
            leaf_eku: ExtendedKeyUsagePurpose::ServerAuth,
            ..ChainOpts::default()
        };
        let chain = make_chain(&opts);
        assert_eq!(
            chain.evaluate(valid_now(&chain.leaf_der)),
            TrustResult::UntrustedIssuer
        );
    }

    #[test]
    fn intermediate_whose_eku_excludes_email_protection_is_untrusted() {
        let opts = ChainOpts {
            intermediate_eku: Some(ExtendedKeyUsagePurpose::ServerAuth),
            ..ChainOpts::default()
        };
        let chain = make_chain(&opts);
        assert_eq!(
            chain.evaluate(valid_now(&chain.leaf_der)),
            TrustResult::UntrustedIssuer
        );
    }

    #[test]
    fn intermediate_without_eku_extension_is_trusted() {
        // An absent EKU extension is unconstrained (RFC 5280), as in
        // the committed fixtures; only a present extension that
        // excludes Email Protection fails (previous test).
        let opts = ChainOpts {
            intermediate_eku: None,
            ..ChainOpts::default()
        };
        let chain = make_chain(&opts);
        assert_eq!(
            chain.evaluate(valid_now(&chain.leaf_der)),
            TrustResult::Trusted
        );
    }

    #[test]
    fn leaf_signed_by_an_unrelated_root_is_untrusted() {
        let chain = make_chain(&ChainOpts::default());
        let unrelated_root = make_root_der();
        let anchors = Anchors::from_roots([unrelated_root.as_slice()]);
        assert_eq!(
            validate(
                &anchors,
                &chain.leaf_der,
                &chain.intermediates(),
                valid_now(&chain.leaf_der),
            ),
            TrustResult::UntrustedIssuer
        );
    }

    #[test]
    fn missing_intermediate_is_untrusted() {
        let chain = make_chain(&ChainOpts::default());
        assert_eq!(
            validate(
                &chain.anchors(),
                &chain.leaf_der,
                &[],
                valid_now(&chain.leaf_der),
            ),
            TrustResult::UntrustedIssuer
        );
    }

    #[test]
    fn permitted_dns_subtree_excluding_the_leaf_dns_san_is_untrusted() {
        let opts = ChainOpts {
            intermediate_constraints: Some(NameConstraints {
                permitted_subtrees: vec![GeneralSubtree::DnsName("example.org".to_string())],
                excluded_subtrees: vec![],
            }),
            ..ChainOpts::default()
        };
        let chain = make_chain(&opts);
        assert_eq!(
            chain.evaluate(valid_now(&chain.leaf_der)),
            TrustResult::UntrustedIssuer
        );
    }

    #[test]
    fn rfc822_name_constraint_fails_closed() {
        // Webpki does not implement rfc822Name constraints; a leaf
        // under an intermediate with an rfc822Name permitted subtree
        // must report untrusted, never trusted (see module docs).
        let opts = ChainOpts {
            intermediate_constraints: Some(NameConstraints {
                permitted_subtrees: vec![GeneralSubtree::Rfc822Name("example.com".to_string())],
                excluded_subtrees: vec![],
            }),
            ..ChainOpts::default()
        };
        let chain = make_chain(&opts);
        assert_eq!(
            chain.evaluate(valid_now(&chain.leaf_der)),
            TrustResult::UntrustedIssuer
        );
    }

    #[test]
    fn committed_fixtures_validate() {
        let root = fixture_der(ROOT_PEM);
        let intermediate = fixture_der(INTERMEDIATE_PEM);
        let anchors = Anchors::from_roots([root.as_slice()]);
        let intermediates = vec![intermediate];

        for leaf_pem in [LEAF_PEM, LEAF_EC_PEM] {
            let leaf = fixture_der(leaf_pem);
            assert_eq!(
                validate(&anchors, &leaf, &intermediates, valid_now(&leaf)),
                TrustResult::Trusted
            );
        }

        let tls_leaf = fixture_der(LEAF_TLS_PEM);
        assert_eq!(
            validate(&anchors, &tls_leaf, &intermediates, valid_now(&tls_leaf)),
            TrustResult::UntrustedIssuer
        );
    }

    #[test]
    fn garbage_and_truncated_der_is_never_trusted() {
        let chain = make_chain(&ChainOpts::default());
        let now = valid_now(&chain.leaf_der);

        // Garbage and truncated leaf DER.
        assert_eq!(
            validate(
                &chain.anchors(),
                b"not a certificate",
                &chain.intermediates(),
                now,
            ),
            TrustResult::UntrustedIssuer
        );
        let truncated_leaf = &chain.leaf_der[..chain.leaf_der.len() / 2];
        assert_eq!(
            validate(
                &chain.anchors(),
                truncated_leaf,
                &chain.intermediates(),
                now,
            ),
            TrustResult::UntrustedIssuer
        );

        // Garbage and truncated intermediate DER.
        assert_eq!(
            validate(&chain.anchors(), &chain.leaf_der, &[b"junk".to_vec()], now,),
            TrustResult::UntrustedIssuer
        );
        let truncated_intermediate =
            chain.intermediate_der[..chain.intermediate_der.len() / 2].to_vec();
        assert_eq!(
            validate(
                &chain.anchors(),
                &chain.leaf_der,
                &[truncated_intermediate],
                now,
            ),
            TrustResult::UntrustedIssuer
        );

        // Garbage and truncated roots are skipped; with no usable
        // anchor left the trust store is unavailable, never trusted.
        let truncated_root = &chain.root_der[..chain.root_der.len() / 2];
        let no_anchors = Anchors::from_roots([b"junk".as_slice(), truncated_root]);
        assert_eq!(
            validate(&no_anchors, &chain.leaf_der, &chain.intermediates(), now),
            TrustResult::Unavailable
        );

        // A garbage root beside a valid one does not poison the store.
        let mixed = Anchors::from_roots([b"junk".as_slice(), chain.root_der.as_slice()]);
        assert_eq!(
            validate(&mixed, &chain.leaf_der, &chain.intermediates(), now),
            TrustResult::Trusted
        );

        // An instant before the Unix epoch cannot be evaluated.
        let before_epoch = SystemTime::UNIX_EPOCH
            .checked_sub(Duration::from_secs(1))
            .expect("one second before the epoch is representable");
        assert_eq!(
            validate(
                &chain.anchors(),
                &chain.leaf_der,
                &chain.intermediates(),
                before_epoch,
            ),
            TrustResult::Unavailable
        );
    }
}
