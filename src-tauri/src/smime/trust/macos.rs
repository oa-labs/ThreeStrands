//! S/MIME signer trust through Security.framework
//! (`SecPolicyCreateWithProperties(kSecPolicyAppleSMIME)`,
//! `SecTrustCreateWithCertificates`, `SecTrustEvaluateWithError`).
//!
//! Stage 3b (threestrands-u2z.7). The verifier holds only DER bytes
//! (Core Foundation objects are not `Send`/`Sync`) and builds fresh
//! Security.framework objects per call. Revocation and network fetch
//! stay at the OS defaults for explicit checks; automatic checks
//! disable network fetch. Validity is evaluated against the
//! caller-supplied instant, never a sender-chosen `signingTime`.
//! The Apple S/MIME policy carries no email address: the
//! platform-neutral layer matches `From` against the SAN itself.

use std::ptr;
use std::time::{SystemTime, UNIX_EPOCH};

use core_foundation::base::TCFType;
use core_foundation::date::CFDate;
use core_foundation::dictionary::CFDictionaryRef;
use core_foundation::string::CFStringRef;
use security_framework::certificate::SecCertificate;
use security_framework::policy::SecPolicy;
use security_framework::trust::SecTrust;
use security_framework_sys::base::SecPolicyRef;
use security_framework_sys::certificate::kSecPolicyAppleSMIME;

use super::{SmimeTrustVerifier, TrustResult};

/// Not exported by `security-framework-sys`; see `SecBase.h`.
const ERR_SEC_CERTIFICATE_EXPIRED: i64 = -67818;
/// Not exported by `security-framework-sys`; see `SecBase.h`.
const ERR_SEC_CERTIFICATE_NOT_VALID_YET: i64 = -67819;
/// `errSecCertificateRevoked` from `security-framework-sys`.
const ERR_SEC_CERTIFICATE_REVOKED: i64 = -67820;

extern "C" {
    // security-framework-sys does not declare this public entry point.
    fn SecPolicyCreateWithProperties(
        policy_oid: CFStringRef,
        properties: CFDictionaryRef,
    ) -> SecPolicyRef;
}

/// Maps a `SecTrustEvaluateWithError` OSStatus to a trust outcome.
/// Everything unrecognized (not trusted, chain/EKU/usage failures)
/// is an untrusted issuer; callers must not treat it as trusted.
fn trust_result_for_os_status(code: i64) -> TrustResult {
    match code {
        ERR_SEC_CERTIFICATE_REVOKED => TrustResult::Revoked,
        ERR_SEC_CERTIFICATE_EXPIRED | ERR_SEC_CERTIFICATE_NOT_VALID_YET => TrustResult::Expired,
        _ => TrustResult::UntrustedIssuer,
    }
}

/// The Apple S/MIME policy with no properties (no email constraint).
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

/// Seconds between the Unix epoch and the Core Foundation epoch
/// (2001-01-01), the base of `CFAbsoluteTime`.
const CF_EPOCH_OFFSET_FROM_UNIX: f64 = 978_307_200.0;

fn cf_date(time: SystemTime) -> CFDate {
    let unix_seconds = match time.duration_since(UNIX_EPOCH) {
        Ok(elapsed) => elapsed.as_secs_f64(),
        Err(error) => -error.duration().as_secs_f64(),
    };
    CFDate::new(unix_seconds - CF_EPOCH_OFFSET_FROM_UNIX)
}

/// Security.framework verifier. Holds only DER bytes for optional
/// pinned trust anchors (empty in production, where the system
/// anchors apply); everything else is built per call.
struct MacosTrustVerifier {
    anchors_der: Vec<Vec<u8>>,
}

impl MacosTrustVerifier {
    fn production() -> Self {
        Self {
            anchors_der: Vec::new(),
        }
    }

    /// Test-only constructor pinning trust anchors, so tests are
    /// deterministic and independent of the login keychain.
    #[cfg(test)]
    fn with_test_anchors(anchors_der: Vec<Vec<u8>>) -> Self {
        Self { anchors_der }
    }
}

pub(super) fn verifier() -> Box<dyn SmimeTrustVerifier> {
    Box::new(MacosTrustVerifier::production())
}

impl SmimeTrustVerifier for MacosTrustVerifier {
    fn evaluate(
        &self,
        leaf_der: &[u8],
        intermediates_der: &[Vec<u8>],
        now: SystemTime,
        allow_network: bool,
    ) -> TrustResult {
        let leaf = match SecCertificate::from_der(leaf_der) {
            Ok(certificate) => certificate,
            Err(_) => return TrustResult::UntrustedIssuer,
        };
        let mut certificates = vec![leaf];
        for der in intermediates_der {
            // Unparseable embedded certificates are skipped; trustd
            // simply will not find a chain through them.
            if let Ok(certificate) = SecCertificate::from_der(der) {
                certificates.push(certificate);
            }
        }

        let Some(policy) = smime_policy() else {
            return TrustResult::Unavailable;
        };
        let mut trust = match SecTrust::create_with_certificates(&certificates, &[policy]) {
            Ok(trust) => trust,
            Err(_) => return TrustResult::Unavailable,
        };
        if trust.set_trust_verify_date(&cf_date(now)).is_err() {
            return TrustResult::Unavailable;
        }
        // Automatic evaluation must not fetch over the network:
        // trustd would tell the issuer (and the sender) the message
        // was checked. Failing to disable fetch fails closed.
        if !allow_network && trust.set_network_fetch_allowed(false).is_err() {
            return TrustResult::Unavailable;
        }
        if !self.anchors_der.is_empty() {
            let anchors: Vec<SecCertificate> = self
                .anchors_der
                .iter()
                .filter_map(|der| SecCertificate::from_der(der).ok())
                .collect();
            if anchors.is_empty()
                || trust.set_anchor_certificates(&anchors).is_err()
                || trust.set_trust_anchor_certificates_only(true).is_err()
            {
                return TrustResult::Unavailable;
            }
        }

        match trust.evaluate_with_error() {
            Ok(()) => TrustResult::Trusted,
            Err(error) => trust_result_for_os_status(error.code() as i64),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, SystemTime};

    use base64::Engine as _;
    use x509_cert::Certificate;

    use super::{trust_result_for_os_status, MacosTrustVerifier};
    use crate::smime::trust::{SmimeTrustVerifier, TrustResult};

    const ROOT_CA_PEM: &[u8] = include_bytes!("../fixtures/test-root-ca.pem");
    const INTERMEDIATE_CA_PEM: &[u8] = include_bytes!("../fixtures/test-intermediate-ca.pem");
    const LEAF_PEM: &[u8] = include_bytes!("../fixtures/test-leaf.pem");
    const LEAF_EC_PEM: &[u8] = include_bytes!("../fixtures/test-leaf-ec.pem");
    const LEAF_TLS_PEM: &[u8] = include_bytes!("../fixtures/test-leaf-tls.pem");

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

    fn root_der() -> Vec<u8> {
        pem_der(ROOT_CA_PEM)
    }

    fn intermediate_der() -> Vec<u8> {
        pem_der(INTERMEDIATE_CA_PEM)
    }

    /// A verifier trusting only the fixture root.
    fn anchored() -> MacosTrustVerifier {
        MacosTrustVerifier::with_test_anchors(vec![root_der()])
    }

    /// The leaf's validity window, read with x509-cert so tests
    /// never hard-code dates from the fixtures.
    fn validity_window(leaf_der: &[u8]) -> (SystemTime, SystemTime) {
        use cms::der::Decode as _;
        let certificate = Certificate::from_der(leaf_der).expect("fixture leaf parses as X.509");
        let validity = certificate.tbs_certificate().validity();
        (
            validity.not_before.to_system_time(),
            validity.not_after.to_system_time(),
        )
    }

    fn inside_validity(leaf_der: &[u8]) -> SystemTime {
        let (not_before, not_after) = validity_window(leaf_der);
        let span = not_after
            .duration_since(not_before)
            .expect("validity window is positive");
        not_before + span / 2
    }

    fn after_validity(leaf_der: &[u8]) -> SystemTime {
        validity_window(leaf_der).1 + Duration::from_secs(86_400)
    }

    fn before_validity(leaf_der: &[u8]) -> SystemTime {
        validity_window(leaf_der).0 - Duration::from_secs(86_400)
    }

    #[test]
    fn os_status_mapping() {
        assert_eq!(trust_result_for_os_status(-67820), TrustResult::Revoked);
        assert_eq!(trust_result_for_os_status(-67818), TrustResult::Expired);
        assert_eq!(trust_result_for_os_status(-67819), TrustResult::Expired);
        assert_eq!(
            trust_result_for_os_status(-67843),
            TrustResult::UntrustedIssuer
        );
        assert_eq!(
            trust_result_for_os_status(-50),
            TrustResult::UntrustedIssuer
        );
        assert_eq!(trust_result_for_os_status(0), TrustResult::UntrustedIssuer);
    }

    #[test]
    fn trusted_chain_within_validity() {
        let leaf = pem_der(LEAF_PEM);
        let result =
            anchored().evaluate(&leaf, &[intermediate_der()], inside_validity(&leaf), true);
        assert_eq!(result, TrustResult::Trusted);
    }

    #[test]
    fn expired_leaf_reports_expired() {
        let leaf = pem_der(LEAF_PEM);
        let result = anchored().evaluate(&leaf, &[intermediate_der()], after_validity(&leaf), true);
        assert_eq!(result, TrustResult::Expired);
    }

    #[test]
    fn not_yet_valid_leaf_reports_expired() {
        let leaf = pem_der(LEAF_PEM);
        let result =
            anchored().evaluate(&leaf, &[intermediate_der()], before_validity(&leaf), true);
        assert_eq!(result, TrustResult::Expired);
    }

    #[test]
    fn tls_eku_leaf_is_not_trusted() {
        let leaf = pem_der(LEAF_TLS_PEM);
        let result =
            anchored().evaluate(&leaf, &[intermediate_der()], inside_validity(&leaf), true);
        assert_eq!(result, TrustResult::UntrustedIssuer);
    }

    #[test]
    fn ec_leaf_is_trusted() {
        let leaf = pem_der(LEAF_EC_PEM);
        let result =
            anchored().evaluate(&leaf, &[intermediate_der()], inside_validity(&leaf), true);
        assert_eq!(result, TrustResult::Trusted);
    }

    #[test]
    fn test_chain_is_untrusted_via_system_roots() {
        let leaf = pem_der(LEAF_PEM);
        let verifier = MacosTrustVerifier::production();
        let result = verifier.evaluate(&leaf, &[intermediate_der()], inside_validity(&leaf), true);
        assert_eq!(result, TrustResult::UntrustedIssuer);
    }

    #[test]
    fn missing_intermediate_is_untrusted() {
        let leaf = pem_der(LEAF_PEM);
        let result = anchored().evaluate(&leaf, &[], inside_validity(&leaf), true);
        assert_eq!(result, TrustResult::UntrustedIssuer);
    }

    #[test]
    fn garbage_inputs_are_not_trusted_and_do_not_panic() {
        let verifier = anchored();
        let garbage = b"this is not a certificate".to_vec();
        assert_eq!(
            verifier.evaluate(&garbage, &[intermediate_der()], SystemTime::now(), true),
            TrustResult::UntrustedIssuer
        );

        let leaf = pem_der(LEAF_PEM);
        let truncated = &leaf[..leaf.len() / 2];
        assert_eq!(
            verifier.evaluate(truncated, &[intermediate_der()], SystemTime::now(), true),
            TrustResult::UntrustedIssuer
        );

        // Garbage intermediates are skipped, so with no usable chain
        // the leaf stays untrusted rather than trusted.
        assert_eq!(
            verifier.evaluate(&leaf, &[garbage], inside_validity(&leaf), true),
            TrustResult::UntrustedIssuer
        );
    }

    #[test]
    fn offline_evaluation_still_trusts_a_presented_chain() {
        let leaf = pem_der(LEAF_PEM);
        let verifier = anchored();
        let now = inside_validity(&leaf);
        assert_eq!(
            verifier.evaluate(&leaf, &[intermediate_der()], now, false),
            TrustResult::Trusted
        );
        assert_eq!(
            verifier.evaluate(&leaf, &[], now, false),
            TrustResult::UntrustedIssuer
        );
    }
}
