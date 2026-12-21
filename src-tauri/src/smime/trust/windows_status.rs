//! Pure outcome mapping for the Windows CryptoAPI trust backend.
//!
//! `windows.rs` does the FFI; this module owns the decision that turns a
//! `CERT_CHAIN_POLICY_STATUS.dwError` plus the chain context's
//! `TrustStatus.dwErrorStatus` bits into a [`TrustResult`], so the mapping
//! can be unit-tested on every platform. The bit values are copied from
//! `wincrypt.h` and defined locally; a Windows-only test below asserts
//! they still equal the `windows` crate's constants.

use super::TrustResult;

/// `CERT_TRUST_IS_NOT_TIME_VALID` from `wincrypt.h`: a certificate in the
/// chain is outside its validity window at the evaluation time.
pub(super) const CERT_TRUST_IS_NOT_TIME_VALID: u32 = 0x0000_0001;

/// `CERT_TRUST_IS_REVOKED` from `wincrypt.h`: a certificate in the chain
/// has been revoked.
pub(super) const CERT_TRUST_IS_REVOKED: u32 = 0x0000_0004;

/// Map the policy result and the chain's aggregate error bits to a trust
/// outcome.
///
/// A zero policy error is trusted: `CertVerifyCertificateChainPolicy` is
/// run with `CERT_CHAIN_POLICY_IGNORE_ALL_REV_UNKNOWN_FLAGS`, so unknown
/// or offline revocation information does not by itself fail the policy
/// (the soft-fail the plan's "OS default" revocation calls for). On a
/// policy failure the chain bits decide, revoked before expired; every
/// other failure (untrusted root, partial chain, wrong usage, bad
/// signature, name constraints, cyclic) is an untrusted issuer.
pub(super) fn outcome_from_statuses(policy_error: u32, chain_error_status: u32) -> TrustResult {
    if policy_error == 0 {
        return TrustResult::Trusted;
    }
    if chain_error_status & CERT_TRUST_IS_REVOKED != 0 {
        return TrustResult::Revoked;
    }
    if chain_error_status & CERT_TRUST_IS_NOT_TIME_VALID != 0 {
        return TrustResult::Expired;
    }
    TrustResult::UntrustedIssuer
}

#[cfg(test)]
mod tests {
    use super::super::TrustResult;
    use super::{outcome_from_statuses, CERT_TRUST_IS_NOT_TIME_VALID, CERT_TRUST_IS_REVOKED};

    /// A representative nonzero policy error (`CERT_E_UNTRUSTEDROOT`).
    const POLICY_FAILED: u32 = 0x800B_0109;

    #[test]
    fn local_bit_values_match_wincrypt() {
        assert_eq!(CERT_TRUST_IS_NOT_TIME_VALID, 0x0000_0001);
        assert_eq!(CERT_TRUST_IS_REVOKED, 0x0000_0004);
    }

    #[test]
    fn policy_success_is_trusted() {
        assert_eq!(outcome_from_statuses(0, 0), TrustResult::Trusted);
    }

    #[test]
    fn policy_success_soft_fails_unknown_revocation_bits() {
        // Revocation-unknown/offline bits may be set on the chain while
        // the policy (run with IGNORE_ALL_REV_UNKNOWN) still passes.
        const REVOCATION_UNKNOWN_OR_OFFLINE: u32 = 0x0100_0040;
        assert_eq!(
            outcome_from_statuses(0, REVOCATION_UNKNOWN_OR_OFFLINE),
            TrustResult::Trusted
        );
    }

    #[test]
    fn revoked_chain_bit_maps_to_revoked() {
        assert_eq!(
            outcome_from_statuses(POLICY_FAILED, CERT_TRUST_IS_REVOKED),
            TrustResult::Revoked
        );
    }

    #[test]
    fn not_time_valid_chain_bit_maps_to_expired() {
        assert_eq!(
            outcome_from_statuses(POLICY_FAILED, CERT_TRUST_IS_NOT_TIME_VALID),
            TrustResult::Expired
        );
    }

    #[test]
    fn revoked_takes_precedence_over_expired() {
        assert_eq!(
            outcome_from_statuses(
                POLICY_FAILED,
                CERT_TRUST_IS_REVOKED | CERT_TRUST_IS_NOT_TIME_VALID
            ),
            TrustResult::Revoked
        );
    }

    #[test]
    fn other_chain_bits_map_to_untrusted_issuer() {
        // Untrusted root, partial chain, not valid for usage, bad
        // signature, cyclic, explicit distrust: none is expired/revoked.
        for bits in [
            0,
            0x0000_0008,
            0x0000_0010,
            0x0000_0020,
            0x0000_0080,
            0x0001_0000,
            0x0400_0000,
            u32::MAX & !(CERT_TRUST_IS_REVOKED | CERT_TRUST_IS_NOT_TIME_VALID),
        ] {
            assert_eq!(
                outcome_from_statuses(POLICY_FAILED, bits),
                TrustResult::UntrustedIssuer,
                "chain bits {bits:#x}"
            );
        }
    }

    #[cfg(all(test, target_os = "windows"))]
    #[test]
    fn local_constants_equal_windows_crate_constants() {
        use windows::Win32::Security::Cryptography::{
            CERT_TRUST_IS_NOT_TIME_VALID as CRATE_NOT_TIME_VALID,
            CERT_TRUST_IS_REVOKED as CRATE_REVOKED,
        };
        assert_eq!(CERT_TRUST_IS_NOT_TIME_VALID, CRATE_NOT_TIME_VALID);
        assert_eq!(CERT_TRUST_IS_REVOKED, CRATE_REVOKED);
    }
}
