//! S/MIME signer trust through CryptoAPI (`CertGetCertificateChain` with the Email Protection EKU,
//! `CertVerifyCertificateChainPolicy(CERT_CHAIN_POLICY_BASE)`).
//!
//! Stage 3c (threestrands-u2z.8). The verifier is stateless: it stores no
//! handles between calls and builds a fresh in-memory store holding the
//! presented intermediates on every [`SmimeTrustVerifier::evaluate`].
//! Revocation follows the plan's "OS default" read as a chain-wide check
//! excluding the root, soft-failing when revocation status is unknown or
//! offline (see `windows_status.rs`).

use std::ptr;
use std::time::{SystemTime, UNIX_EPOCH};

use windows::core::PSTR;
use windows::Win32::Foundation::FILETIME;
use windows::Win32::Security::Cryptography::{
    szOID_PKIX_KP_EMAIL_PROTECTION, CertAddEncodedCertificateToStore, CertCloseStore,
    CertCreateCertificateContext, CertFreeCertificateChain, CertFreeCertificateContext,
    CertGetCertificateChain, CertOpenStore, CertVerifyCertificateChainPolicy,
    CERT_CHAIN_CACHE_ONLY_URL_RETRIEVAL, CERT_CHAIN_CONTEXT, CERT_CHAIN_DISABLE_AIA,
    CERT_CHAIN_PARA, CERT_CHAIN_POLICY_BASE, CERT_CHAIN_POLICY_IGNORE_ALL_REV_UNKNOWN_FLAGS,
    CERT_CHAIN_POLICY_PARA, CERT_CHAIN_POLICY_STATUS, CERT_CHAIN_REVOCATION_ACCUMULATIVE_TIMEOUT,
    CERT_CHAIN_REVOCATION_CHECK_CACHE_ONLY, CERT_CHAIN_REVOCATION_CHECK_CHAIN_EXCLUDE_ROOT,
    CERT_CONTEXT, CERT_QUERY_ENCODING_TYPE, CERT_STORE_ADD_ALWAYS,
    CERT_STORE_DEFER_CLOSE_UNTIL_LAST_FREE_FLAG, CERT_STORE_PROV_MEMORY, CERT_USAGE_MATCH,
    CTL_USAGE, HCERTSTORE, PKCS_7_ASN_ENCODING, USAGE_MATCH_TYPE_AND, X509_ASN_ENCODING,
};

use super::windows_status::outcome_from_statuses;
use super::{SmimeTrustVerifier, TrustResult};

/// The DER encoding accepted for presented certificates.
fn cert_encoding() -> CERT_QUERY_ENCODING_TYPE {
    X509_ASN_ENCODING | PKCS_7_ASN_ENCODING
}

/// Convert an instant to the `FILETIME` `CertGetCertificateChain` expects
/// (100-ns intervals since 1601-01-01). Returns `None` outside the
/// representable Windows range instead of wrapping.
fn filetime_from_system_time(now: SystemTime) -> Option<FILETIME> {
    // 100-ns intervals between 1601-01-01 and 1970-01-01.
    const UNIX_EPOCH_OFFSET: i128 = 11_644_473_600 * 10_000_000;
    let since_unix: i128 = match now.duration_since(UNIX_EPOCH) {
        Ok(d) => (d.as_secs() as i128)
            .checked_mul(10_000_000)?
            .checked_add((d.subsec_nanos() / 100) as i128)?,
        Err(e) => {
            let d = e.duration();
            let magnitude = (d.as_secs() as i128)
                .checked_mul(10_000_000)?
                .checked_add((d.subsec_nanos() / 100) as i128)?;
            magnitude.checked_neg()?
        }
    };
    let total = UNIX_EPOCH_OFFSET.checked_add(since_unix)?;
    if total < 0 || total > u64::MAX as i128 {
        return None;
    }
    let total = total as u64;
    Some(FILETIME {
        dwLowDateTime: u32::try_from(total & 0xFFFF_FFFF).ok()?,
        dwHighDateTime: u32::try_from(total >> 32).ok()?,
    })
}

/// RAII guard for a `CertCreateCertificateContext` handle.
struct CertContextGuard {
    ptr: *mut CERT_CONTEXT,
}

impl Drop for CertContextGuard {
    fn drop(&mut self) {
        if !self.ptr.is_null() {
            // SAFETY: `ptr` is a live certificate context from
            // `CertCreateCertificateContext`, freed exactly once here.
            let _ = unsafe { CertFreeCertificateContext(Some(self.ptr)) };
        }
    }
}

/// RAII guard for a `CertOpenStore` handle.
struct StoreGuard {
    handle: HCERTSTORE,
}

impl Drop for StoreGuard {
    fn drop(&mut self) {
        // SAFETY: `handle` is a live certificate store from
        // `CertOpenStore`, closed exactly once here.
        let _ = unsafe { CertCloseStore(Some(self.handle), 0) };
    }
}

/// RAII guard for a `CertGetCertificateChain` handle.
struct ChainGuard {
    ptr: *mut CERT_CHAIN_CONTEXT,
}

impl Drop for ChainGuard {
    fn drop(&mut self) {
        if !self.ptr.is_null() {
            // SAFETY: `ptr` is a live chain context from
            // `CertGetCertificateChain`, freed exactly once here.
            unsafe { CertFreeCertificateChain(self.ptr) };
        }
    }
}

/// Windows CryptoAPI trust verifier. Stateless (and therefore `Send` +
/// `Sync`): every call builds its own store, leaf context, and chain.
#[derive(Clone, Copy, Debug, Default)]
struct CryptoApiTrustVerifier;

pub(super) fn verifier() -> Box<dyn SmimeTrustVerifier> {
    Box::new(CryptoApiTrustVerifier)
}

impl SmimeTrustVerifier for CryptoApiTrustVerifier {
    fn evaluate(
        &self,
        leaf_der: &[u8],
        intermediates_der: &[Vec<u8>],
        now: SystemTime,
        allow_network: bool,
    ) -> TrustResult {
        // Malformed or oversized DER can never be a trusted leaf. The
        // length check also keeps the `windows` crate's internal
        // slice-length conversion from ever being handed > u32::MAX.
        if leaf_der.is_empty() || u32::try_from(leaf_der.len()).is_err() {
            return TrustResult::UntrustedIssuer;
        }
        let Some(filetime) = filetime_from_system_time(now) else {
            return TrustResult::Unavailable;
        };

        // SAFETY: `leaf_der` is valid for reads for the call and its
        // length fits the expected u32. A null result means the bytes
        // are not a certificate.
        let leaf_ptr = unsafe { CertCreateCertificateContext(cert_encoding(), leaf_der) };
        if leaf_ptr.is_null() {
            return TrustResult::UntrustedIssuer;
        }
        // Declared first so it drops last, after the chain and the store
        // that may reference it.
        let leaf = CertContextGuard { ptr: leaf_ptr };

        // SAFETY: `CERT_STORE_PROV_MEMORY` with a null `pvPara` creates
        // a new empty in-memory store; the defer-close flag keeps the
        // store alive until contexts taken from it are freed.
        let store_result = unsafe {
            CertOpenStore(
                CERT_STORE_PROV_MEMORY,
                CERT_QUERY_ENCODING_TYPE(0),
                None,
                CERT_STORE_DEFER_CLOSE_UNTIL_LAST_FREE_FLAG,
                None,
            )
        };
        let store_handle = match store_result {
            Ok(handle) => handle,
            Err(_) => return TrustResult::Unavailable,
        };
        let store = StoreGuard {
            handle: store_handle,
        };

        for intermediate in intermediates_der {
            if intermediate.is_empty() || u32::try_from(intermediate.len()).is_err() {
                continue;
            }
            // SAFETY: `store.handle` is a live store, `intermediate` is
            // valid for reads for the call with a u32-fitting length, and
            // no certificate context is requested back. Failures are
            // skipped by design: an unusable presented intermediate
            // simply cannot help build the chain.
            let _ = unsafe {
                CertAddEncodedCertificateToStore(
                    Some(store.handle),
                    cert_encoding(),
                    intermediate,
                    CERT_STORE_ADD_ALWAYS,
                    None,
                )
            };
        }

        let chain_para_size = match u32::try_from(core::mem::size_of::<CERT_CHAIN_PARA>()) {
            Ok(size) => size,
            Err(_) => return TrustResult::Unavailable,
        };
        let policy_para_size = match u32::try_from(core::mem::size_of::<CERT_CHAIN_POLICY_PARA>()) {
            Ok(size) => size,
            Err(_) => return TrustResult::Unavailable,
        };
        let policy_status_size =
            match u32::try_from(core::mem::size_of::<CERT_CHAIN_POLICY_STATUS>()) {
                Ok(size) => size,
                Err(_) => return TrustResult::Unavailable,
            };

        // SAFETY: `CertGetCertificateChain` only reads the OID strings
        // during the call and neither mutates nor frees them, so the
        // shared `szOID_PKIX_KP_EMAIL_PROTECTION` literal can back the
        // `PSTR` array `CTL_USAGE` requires. `usage_identifiers` lives
        // until the call returns.
        let mut usage_identifiers = [PSTR(szOID_PKIX_KP_EMAIL_PROTECTION.0.cast_mut())];
        let requested_usage = CERT_USAGE_MATCH {
            dwType: USAGE_MATCH_TYPE_AND,
            Usage: CTL_USAGE {
                cUsageIdentifier: 1,
                rgpszUsageIdentifier: usage_identifiers.as_mut_ptr(),
            },
        };
        let chain_para = CERT_CHAIN_PARA {
            cbSize: chain_para_size,
            RequestedUsage: requested_usage,
            ..Default::default()
        };

        // Automatic evaluation stays offline: cache-only URL
        // retrieval and revocation, and no AIA fetch, so checking a
        // certificate cannot tell its issuer the message was opened.
        // Explicit checks keep the OS defaults above.
        let mut chain_flags = CERT_CHAIN_REVOCATION_CHECK_CHAIN_EXCLUDE_ROOT
            | CERT_CHAIN_REVOCATION_ACCUMULATIVE_TIMEOUT;
        if !allow_network {
            chain_flags |= CERT_CHAIN_CACHE_ONLY_URL_RETRIEVAL
                | CERT_CHAIN_DISABLE_AIA
                | CERT_CHAIN_REVOCATION_CHECK_CACHE_ONLY;
        }

        let mut chain_ptr: *mut CERT_CHAIN_CONTEXT = ptr::null_mut();
        // SAFETY: `leaf.ptr` is a live context owned by `leaf`, which
        // outlives the call; `filetime`, the memory store, and
        // `chain_para` (with its usage array) are valid for reads for
        // the call; `chain_ptr` is valid for the one pointer write. The
        // default chain engine is used (null engine handle).
        let chain_result = unsafe {
            CertGetCertificateChain(
                None,
                leaf.ptr,
                Some(&filetime),
                Some(store.handle),
                &chain_para,
                chain_flags,
                None,
                &mut chain_ptr,
            )
        };
        // Guard first so a returned-but-failed call's context (if the OS
        // set one) is still freed exactly once below.
        let chain = ChainGuard { ptr: chain_ptr };
        if chain_result.is_err() || chain_ptr.is_null() {
            return TrustResult::Unavailable;
        }

        // SAFETY: `chain.ptr` is the non-null chain context just built
        // and is owned by `chain`, which outlives this read. Only the
        // aggregate status word is copied out before the guard frees it.
        let chain_error_status = unsafe { (*chain.ptr).TrustStatus.dwErrorStatus };

        let policy_para = CERT_CHAIN_POLICY_PARA {
            cbSize: policy_para_size,
            dwFlags: CERT_CHAIN_POLICY_IGNORE_ALL_REV_UNKNOWN_FLAGS,
            pvExtraPolicyPara: ptr::null_mut(),
        };
        let mut policy_status = CERT_CHAIN_POLICY_STATUS {
            cbSize: policy_status_size,
            dwError: 0,
            lChainIndex: 0,
            lElementIndex: 0,
            pvExtraPolicyStatus: ptr::null_mut(),
        };
        // SAFETY: `CERT_CHAIN_POLICY_BASE` is a valid policy OID,
        // `chain.ptr` is the live owned chain context, `policy_para` is
        // valid for reads, and `policy_status` is valid for the status
        // write with its `cbSize` preset.
        let policy_ok = unsafe {
            CertVerifyCertificateChainPolicy(
                CERT_CHAIN_POLICY_BASE,
                chain.ptr,
                &policy_para,
                &mut policy_status,
            )
        };
        if !policy_ok.as_bool() {
            // The status was not written, so its zeroed `dwError` must
            // not be mistaken for a policy pass.
            return TrustResult::Unavailable;
        }

        // Guards drop here in reverse declaration order: chain, store,
        // then leaf.
        outcome_from_statuses(policy_status.dwError, chain_error_status)
    }
}
