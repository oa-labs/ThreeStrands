//! Windows signing identities: the current-user `MY` certificate
//! store through CryptoAPI/CNG (threestrands-9b9.3).
//!
//! Enumeration opens `MY` read-only, filters every certificate
//! through `signing_candidate`, and offers only identities whose
//! private key is an NCrypt key (probed silently, so listing
//! candidates never prompts). `WindowsSigner` hashes the
//! signed-attributes SET in Rust and calls `NCryptSignHash`
//! (`BCRYPT_PKCS1_PADDING_INFO` with SHA-256 for RSA; raw `r||s`
//! converted to DER for ECDSA). Private keys never leave the OS
//! store, and the signer holds no OS handles between calls: the
//! store is reopened and the key reacquired per signature, so a
//! removed smartcard or a PIN prompt is handled fresh each time.
//! The certificate chain comes from `CertGetCertificateChain`
//! with the root excluded.
//!
//! Only the `imp` module touches FFI, behind
//! `cfg(target_os = "windows")`. The pure helpers above it
//! (raw-`r||s`-to-DER, digests, key-kind derivation) compile and
//! are tested on every platform; the orchestrator compile-checks
//! the FFI for `x86_64-pc-windows-msvc`.
//!
//! Nothing here logs certificate contents, addresses,
//! fingerprints (above debug), signature bytes, or digests; error
//! messages are static literals.

use cms::der::asn1::ObjectIdentifier;
use cms::der::Decode;
use sha2::{Digest, Sha256, Sha384};
use x509_cert::Certificate;

use crate::smime::sign::SigningKeyKind;

#[cfg(target_os = "windows")]
use crate::smime::sign::SigningIdentityStore;

const OID_RSA_ENCRYPTION: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.2.840.113549.1.1.1");
const OID_EC_PUBLIC_KEY: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.2.840.10045.2.1");
const OID_CURVE_P256: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.2.840.10045.3.1.7");
const OID_CURVE_P384: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.3.132.0.34");

/// RSA moduli below this many bits are not offered for signing
/// (mirrors `sign.rs`).
const MIN_RSA_BITS: usize = 2048;

/// Convert an NCrypt raw ECDSA signature (`r || s`, each half the
/// curve's coordinate size, big-endian) to the DER
/// `Ecdsa-Sig-Value` CMS expects: two INTEGERs in a SEQUENCE, each
/// stripped of leading zeros and given a `0x00` prefix when its
/// top bit is set. `None` for empty or odd-length input; a half of
/// all zeros encodes as INTEGER 0. Never panics on untrusted
/// lengths.
#[allow(
    dead_code,
    reason = "used by the Windows FFI below; tested on every platform"
)]
pub(crate) fn ecdsa_raw_to_der(raw: &[u8]) -> Option<Vec<u8>> {
    if raw.is_empty() || raw.len() % 2 != 0 {
        return None;
    }
    let half = raw.len() / 2;
    let mut content = der_integer(&raw[..half]);
    content.extend_from_slice(&der_integer(&raw[half..]));
    Some(der_tlv(0x30, &content))
}

/// DER INTEGER encoding of an unsigned big-endian magnitude:
/// leading zero bytes stripped (at least one byte kept), `0x00`
/// prefixed when the top bit is set.
fn der_integer(bytes: &[u8]) -> Vec<u8> {
    let first = bytes.iter().position(|b| *b != 0).unwrap_or(bytes.len());
    let significant = &bytes[first..];
    let content: Vec<u8> = if significant.is_empty() {
        vec![0]
    } else if significant[0] & 0x80 != 0 {
        let mut prefixed = Vec::with_capacity(significant.len() + 1);
        prefixed.push(0);
        prefixed.extend_from_slice(significant);
        prefixed
    } else {
        significant.to_vec()
    };
    der_tlv(0x02, &content)
}

fn der_tlv(tag: u8, content: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(content.len() + 5);
    out.push(tag);
    let len = content.len();
    if len < 0x80 {
        out.push(len as u8);
    } else {
        let mut len_bytes = [0u8; 8];
        let mut n = 0usize;
        let mut v = len;
        while v > 0 {
            n += 1;
            len_bytes[8 - n] = (v & 0xff) as u8;
            v >>= 8;
        }
        out.push(0x80 | n as u8);
        out.extend_from_slice(&len_bytes[8 - n..]);
    }
    out.extend_from_slice(content);
    out
}

/// The digest `NCryptSignHash` signs for `kind`: SHA-256 for RSA
/// and P-256, SHA-384 for P-384, matching `sign.rs`. Windows
/// hashes in Rust because `NCryptSignHash` signs a digest, unlike
/// macOS `SecKey` "…Message…" algorithms.
#[allow(
    dead_code,
    reason = "used by the Windows FFI below; tested on every platform"
)]
pub(crate) fn digest_for(kind: SigningKeyKind, message: &[u8]) -> Vec<u8> {
    match kind {
        SigningKeyKind::Rsa | SigningKeyKind::EcP256 => Sha256::digest(message).to_vec(),
        SigningKeyKind::EcP384 => Sha384::digest(message).to_vec(),
    }
}

/// Fixed coordinate size (bytes) of an EC signing key, or `None`
/// for RSA. NCrypt returns ECDSA signatures as `r || s` with each
/// half padded to this size.
#[allow(
    dead_code,
    reason = "used by the Windows FFI below; tested on every platform"
)]
fn ec_coord_len(kind: SigningKeyKind) -> Option<usize> {
    match kind {
        SigningKeyKind::Rsa => None,
        SigningKeyKind::EcP256 => Some(32),
        SigningKeyKind::EcP384 => Some(48),
    }
}

/// Whether two lower/upper-case hex SHA-256 fingerprints name the
/// same certificate. Empty input never matches.
#[allow(
    dead_code,
    reason = "used by the Windows FFI below; tested on every platform"
)]
pub(crate) fn fingerprint_matches(a: &str, b: &str) -> bool {
    !a.is_empty() && a.eq_ignore_ascii_case(b)
}

/// The supported signing key kind of a leaf certificate, or `None`
/// when the certificate does not parse, the key is RSA below
/// [`MIN_RSA_BITS`], or the key is not RSA / EC P-256 / EC P-384.
/// Mirrors `sign.rs::key_kind_of_cert` (which `signed_data`
/// rechecks at signing time) without its validity/address policy,
/// which `signing_candidate` owns: `signer()` receives only a
/// fingerprint, so address and instant are unavailable there.
#[allow(
    dead_code,
    reason = "used by the Windows FFI below; tested on every platform"
)]
pub(crate) fn key_kind_of_leaf(leaf_der: &[u8]) -> Option<SigningKeyKind> {
    let cert = Certificate::from_der(leaf_der).ok()?;
    let spki = cert.tbs_certificate().subject_public_key_info();
    match spki.algorithm.oid {
        OID_RSA_ENCRYPTION => {
            if rsa_bit_width(&cert) < MIN_RSA_BITS {
                return None;
            }
            Some(SigningKeyKind::Rsa)
        }
        OID_EC_PUBLIC_KEY => {
            let params = spki.algorithm.parameters.as_ref()?;
            let curve_oid: ObjectIdentifier = params.decode_as().ok()?;
            match curve_oid {
                OID_CURVE_P256 => Some(SigningKeyKind::EcP256),
                OID_CURVE_P384 => Some(SigningKeyKind::EcP384),
                _ => None,
            }
        }
        _ => None,
    }
}

/// Bit width of an RSA modulus, read from the PKCS#1 public key in
/// the certificate SPKI. Mirrors `sign.rs`; returns 0 when the
/// structure does not parse (callers treat that as not signable).
fn rsa_bit_width(cert: &Certificate) -> usize {
    let Some(der) = spki_key_bytes(cert) else {
        return 0;
    };
    let Some((_, seq_body)) = read_tlv(&der, 0) else {
        return 0;
    };
    let Some((_, modulus)) = read_tlv(seq_body, 0) else {
        return 0;
    };
    match modulus.iter().position(|b| *b != 0) {
        None => 0,
        Some(first) => (modulus.len() - first) * 8 - modulus[first].leading_zeros() as usize,
    }
}

fn spki_key_bytes(cert: &Certificate) -> Option<Vec<u8>> {
    cert.tbs_certificate()
        .subject_public_key_info()
        .subject_public_key
        .as_bytes()
        .map(|bytes| bytes.to_vec())
}

/// Read one DER TLV at `offset`: `(tag, content)`. Definite
/// lengths only (short form and up to 4 length bytes), as in
/// `sign.rs`.
fn read_tlv(bytes: &[u8], offset: usize) -> Option<(u8, &[u8])> {
    let tag = *bytes.get(offset)?;
    let first_len = *bytes.get(offset + 1)?;
    let (len, header_len) = if first_len < 0x80 {
        (usize::from(first_len), 2usize)
    } else {
        let nbytes = usize::from(first_len & 0x7f);
        if nbytes == 0 || nbytes > 4 {
            return None;
        }
        let mut len = 0usize;
        for i in 0..nbytes {
            len = (len << 8) | usize::from(*bytes.get(offset + 2 + i)?);
        }
        (len, 2 + nbytes)
    };
    let start = offset.checked_add(header_len)?;
    let end = start.checked_add(len)?;
    Some((tag, bytes.get(start..end)?))
}

/// This platform's store: the Windows `MY` store backend.
#[cfg(target_os = "windows")]
pub(crate) fn platform_store() -> Option<Box<dyn SigningIdentityStore>> {
    imp::platform_store()
}

#[cfg(target_os = "windows")]
mod imp {
    use std::ffi::c_void;
    use std::ptr;
    use std::time::SystemTime;

    use sha2::{Digest, Sha256};
    use windows::core::BOOL;
    use windows::Win32::Foundation::NTE_SILENT_CONTEXT;
    use windows::Win32::Security::Cryptography::{
        CertCloseStore, CertCreateCertificateContext, CertEnumCertificatesInStore,
        CertFreeCertificateChain, CertFreeCertificateContext, CertGetCertificateChain,
        CertOpenStore, CryptAcquireCertificatePrivateKey, CryptReleaseContext, NCryptFreeObject,
        NCryptSignHash, BCRYPT_PKCS1_PADDING_INFO, BCRYPT_SHA256_ALGORITHM, CERT_CHAIN_CONTEXT,
        CERT_CHAIN_PARA, CERT_CONTEXT, CERT_KEY_SPEC, CERT_NCRYPT_KEY_SPEC, CERT_OPEN_STORE_FLAGS,
        CERT_QUERY_ENCODING_TYPE, CERT_STORE_PROV_SYSTEM_W, CERT_STORE_READONLY_FLAG,
        CERT_SYSTEM_STORE_CURRENT_USER, CRYPT_ACQUIRE_FLAGS, CRYPT_ACQUIRE_PREFER_NCRYPT_KEY_FLAG,
        CRYPT_ACQUIRE_SILENT_FLAG, HCERTSTORE, HCRYPTPROV_OR_NCRYPT_KEY_HANDLE, NCRYPT_FLAGS,
        NCRYPT_HANDLE, NCRYPT_KEY_HANDLE, PKCS_7_ASN_ENCODING, X509_ASN_ENCODING,
    };

    use super::{
        digest_for, ec_coord_len, ecdsa_raw_to_der, fingerprint_matches, key_kind_of_leaf,
    };
    use crate::smime::sign::{
        signing_candidate, SignError, SigningCandidate, SigningIdentityStore, SigningKeyKind,
        SmimeSigner, StoreError,
    };

    /// Bounds enumeration of a pathological store.
    const MAX_ENUMERATED_CERTIFICATES: usize = 512;
    /// Bounds chain elements read from an OS chain context.
    const MAX_CHAIN_ELEMENTS: usize = 64;
    /// Bounds the signature buffer sized by `NCryptSignHash`
    /// (an 8192-bit RSA signature is 1024 bytes).
    const MAX_SIGNATURE_BYTES: u32 = 8192;

    pub(super) fn platform_store() -> Option<Box<dyn SigningIdentityStore>> {
        Some(Box::new(WindowsSigningIdentityStore))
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

    /// RAII guard for a certificate context. Enumeration keeps
    /// every guard alive until all DER bytes are copied out, so
    /// the `pPrevCertContext` chain never dangles.
    struct CertGuard {
        ptr: *mut CERT_CONTEXT,
    }

    impl Drop for CertGuard {
        fn drop(&mut self) {
            if !self.ptr.is_null() {
                let _ = unsafe { CertFreeCertificateContext(Some(self.ptr)) };
            }
        }
    }

    /// RAII guard for a `CertGetCertificateChain` context.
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

    /// RAII guard for an acquired private key handle. Frees via
    /// NCrypt or the legacy CSP only when the OS said the caller
    /// owns the handle (`pfCallerFreeProvOrNcKey`).
    struct KeyGuard {
        handle: HCRYPTPROV_OR_NCRYPT_KEY_HANDLE,
        ncrypt: bool,
        caller_free: bool,
    }

    impl Drop for KeyGuard {
        fn drop(&mut self) {
            if !self.caller_free {
                return;
            }
            if self.ncrypt {
                let _ = unsafe { NCryptFreeObject(NCRYPT_HANDLE(self.handle.0)) };
            } else {
                let _ = unsafe { CryptReleaseContext(self.handle.0, 0) };
            }
        }
    }

    /// Open the current-user `MY` store read-only (`CertOpenStore`
    /// with the system provider, `CERT_SYSTEM_STORE_CURRENT_USER`,
    /// and the store name `MY`).
    fn open_my_store() -> Result<StoreGuard, StoreError> {
        let name: Vec<u16> = "MY".encode_utf16().chain(std::iter::once(0)).collect();
        let flags =
            CERT_OPEN_STORE_FLAGS(CERT_SYSTEM_STORE_CURRENT_USER | CERT_STORE_READONLY_FLAG.0);
        // SAFETY: `CERT_STORE_PROV_SYSTEM_W` selects the system
        // store provider; for it `pvPara` is a pointer to the
        // NUL-terminated wide store name, valid for the call.
        // A null result is reported as an unavailable store.
        let handle = unsafe {
            CertOpenStore(
                CERT_STORE_PROV_SYSTEM_W,
                CERT_QUERY_ENCODING_TYPE(0),
                None,
                flags,
                Some(name.as_ptr().cast::<c_void>()),
            )
        }
        .map_err(|_| StoreError::Unavailable)?;
        Ok(StoreGuard { handle })
    }

    /// Every certificate context in the store, capped at
    /// [`MAX_ENUMERATED_CERTIFICATES`]. Guards stay alive in the
    /// returned vector; each context is freed exactly once when
    /// the vector drops.
    fn enumerate_contexts(store: &StoreGuard) -> Vec<CertGuard> {
        let mut contexts = Vec::new();
        let mut prev: *mut CERT_CONTEXT = ptr::null_mut();
        loop {
            // SAFETY: `prev` is null (first call) or a live context
            // owned by an entry in `contexts`, which outlives the
            // call; the store handle is live for the whole loop.
            // A null return ends enumeration (including the
            // normal CRYPT_E_NOT_FOUND end-of-store signal).
            let ctx = unsafe {
                CertEnumCertificatesInStore(
                    store.handle,
                    if prev.is_null() { None } else { Some(prev) },
                )
            };
            if ctx.is_null() {
                break;
            }
            contexts.push(CertGuard { ptr: ctx });
            prev = ctx;
            if contexts.len() >= MAX_ENUMERATED_CERTIFICATES {
                break;
            }
        }
        contexts
    }

    /// Copy of a context's encoded certificate bytes, or `None`
    /// for a null/empty context.
    fn der_bytes(ptr: *const CERT_CONTEXT) -> Option<Vec<u8>> {
        if ptr.is_null() {
            return None;
        }
        // SAFETY: `ptr` is a live certificate context owned by a
        // guard that outlives this read; `pbCertEncoded` /
        // `cbCertEncoded` describe its encoded bytes for as long
        // as the context lives.
        let (encoded, len) = unsafe { ((*ptr).pbCertEncoded, (*ptr).cbCertEncoded) };
        if encoded.is_null() || len == 0 {
            return None;
        }
        // SAFETY: `encoded` points at `len` readable bytes owned
        // by the live context; copied out before it can be freed.
        Some(unsafe { std::slice::from_raw_parts(encoded, len as usize) }.to_vec())
    }

    /// Certificate context for DER bytes we already hold (chain
    /// building), or `None` when the bytes are not a certificate.
    fn cert_context(der: &[u8]) -> Option<CertGuard> {
        if der.is_empty() || u32::try_from(der.len()).is_err() {
            return None;
        }
        // SAFETY: `der` is valid for reads for the call and its
        // length fits the expected u32. A null result means the
        // bytes are not a certificate.
        let ptr =
            unsafe { CertCreateCertificateContext(X509_ASN_ENCODING | PKCS_7_ASN_ENCODING, der) };
        if ptr.is_null() {
            None
        } else {
            Some(CertGuard { ptr })
        }
    }

    /// Acquire a certificate's private key as an NCrypt handle
    /// (`CryptAcquireCertificatePrivateKey` with
    /// `CRYPT_ACQUIRE_PREFER_NCRYPT_KEY_FLAG`). Fails closed when
    /// the OS returns a legacy-CSP handle instead (guard still
    /// frees it correctly on the error path). With `silent`, no
    /// UI is shown — used only to probe key presence while
    /// listing candidates; the signing path acquires without it
    /// so PIN/consent prompts can appear on the blocking thread.
    fn acquire_key(cert_ptr: *const CERT_CONTEXT, silent: bool) -> Result<KeyGuard, AcquireError> {
        let mut flags = CRYPT_ACQUIRE_PREFER_NCRYPT_KEY_FLAG.0;
        if silent {
            flags |= CRYPT_ACQUIRE_SILENT_FLAG.0;
        }
        let mut handle = HCRYPTPROV_OR_NCRYPT_KEY_HANDLE(0);
        let mut spec = CERT_KEY_SPEC(0);
        let mut caller_free = BOOL(0);
        // SAFETY: `cert_ptr` is a live context owned by a guard
        // that outlives the call; the out-pointers are valid for
        // their writes for the call.
        let result = unsafe {
            CryptAcquireCertificatePrivateKey(
                cert_ptr,
                CRYPT_ACQUIRE_FLAGS(flags),
                None,
                &mut handle,
                Some(&mut spec),
                Some(&mut caller_free),
            )
        };
        result.map_err(|error| {
            if error.code() == NTE_SILENT_CONTEXT {
                AcquireError::NeedsInteraction
            } else {
                AcquireError::Unavailable
            }
        })?;
        let guard = KeyGuard {
            handle,
            ncrypt: spec == CERT_NCRYPT_KEY_SPEC,
            caller_free: caller_free.as_bool(),
        };
        if !guard.ncrypt {
            return Err(AcquireError::Unavailable);
        }
        Ok(guard)
    }

    /// Why a private key could not be acquired.
    #[derive(Debug)]
    enum AcquireError {
        /// The key exists but its provider needs UI (a smartcard
        /// PIN, a consent prompt) to open it, which a silent
        /// acquire refuses: the signing path will show that UI.
        NeedsInteraction,
        /// No usable NCrypt key: missing, a legacy-CSP handle, or
        /// any other OS error.
        Unavailable,
    }

    /// Certificate chain for `leaf_der` from
    /// `CertGetCertificateChain` (default engine, the `MY` store
    /// as the additional store, current time, no revocation
    /// check), leaf first with the root excluded. Falls back to
    /// the leaf alone when the OS builds no chain: recipients
    /// with the intermediates locally can still verify, and
    /// `signed_data` remains the guard against malformed chains.
    fn build_chain(leaf_der: &[u8], store: &StoreGuard) -> Vec<Vec<u8>> {
        let fallback = || vec![leaf_der.to_vec()];
        let Some(leaf_ctx) = cert_context(leaf_der) else {
            return fallback();
        };
        let para = CERT_CHAIN_PARA {
            cbSize: u32::try_from(core::mem::size_of::<CERT_CHAIN_PARA>()).unwrap_or(u32::MAX),
            ..Default::default()
        };
        let mut chain_ptr: *mut CERT_CHAIN_CONTEXT = ptr::null_mut();
        // SAFETY: `leaf_ctx.ptr` is a live context owned by its
        // guard, which outlives the call; `para` is valid for
        // reads; `chain_ptr` is valid for the one pointer write;
        // the store handle is live. A null time means the
        // current system time; flags 0 means no revocation check
        // (chain building only — recipients decide trust).
        let result = unsafe {
            CertGetCertificateChain(
                None,
                leaf_ctx.ptr,
                None,
                Some(store.handle),
                &para,
                0,
                None,
                &mut chain_ptr,
            )
        };
        // Guard first so a returned-but-failed call's context (if
        // the OS set one) is still freed exactly once.
        let _chain = ChainGuard { ptr: chain_ptr };
        if result.is_err() || chain_ptr.is_null() {
            return fallback();
        }
        let mut ders = Vec::new();
        // SAFETY: `chain_ptr` is the non-null chain context just
        // built and is owned by `_chain`, which outlives these
        // reads. Only DER bytes are copied out before it drops.
        // Every pointer is null-checked before dereference and
        // the element count is capped.
        unsafe {
            if (*chain_ptr).cChain == 0 || (*chain_ptr).rgpChain.is_null() {
                return fallback();
            }
            let simple = *(*chain_ptr).rgpChain;
            if simple.is_null() || (*simple).rgpElement.is_null() {
                return fallback();
            }
            let count = ((*simple).cElement as usize).min(MAX_CHAIN_ELEMENTS);
            for i in 0..count {
                let element = *(*simple).rgpElement.add(i);
                if element.is_null() {
                    continue;
                }
                if let Some(der) = der_bytes((*element).pCertContext) {
                    ders.push(der);
                }
            }
        }
        // The simple chain runs leaf → root; recipients anchor
        // the root themselves, so drop it when a chain longer
        // than the leaf alone was built.
        if ders.len() > 1 {
            ders.pop();
        }
        if ders.is_empty() {
            fallback()
        } else {
            ders
        }
    }

    /// Sign a Rust-computed digest with `NCryptSignHash`. RSA
    /// uses `BCRYPT_PKCS1_PADDING_INFO` naming SHA-256 (RSA here
    /// is always SHA-256 per the Phase 2 algorithm rules); ECDSA
    /// takes no padding info and returns raw `r || s`. The
    /// signature size comes from a first call with a null output
    /// buffer, whose result is ignored beyond the reported size:
    /// the OS may answer it with a buffer-too-small error while
    /// still writing the required size.
    fn ncrypt_sign(
        key: &KeyGuard,
        kind: SigningKeyKind,
        digest: &[u8],
    ) -> Result<Vec<u8>, SignError> {
        let padding = BCRYPT_PKCS1_PADDING_INFO {
            pszAlgId: BCRYPT_SHA256_ALGORITHM,
        };
        let padding_ptr = match kind {
            SigningKeyKind::Rsa => {
                Some(&padding as *const BCRYPT_PKCS1_PADDING_INFO as *const c_void)
            }
            SigningKeyKind::EcP256 | SigningKeyKind::EcP384 => None,
        };
        let key_handle = NCRYPT_KEY_HANDLE(key.handle.0);
        let failed = || SignError::Signer("signing operation failed");
        let mut size: u32 = 0;
        // SAFETY: `key_handle` is a live NCrypt key owned by
        // `key`; `padding_ptr` (when present) points at `padding`,
        // valid for both calls; `digest` is valid for reads; a
        // null signature buffer with `&mut size` is the
        // documented size query.
        let _ = unsafe {
            NCryptSignHash(
                key_handle,
                padding_ptr,
                digest,
                None,
                &mut size,
                NCRYPT_FLAGS(0),
            )
        };
        if size == 0 || size > MAX_SIGNATURE_BYTES {
            return Err(failed());
        }
        let mut signature = vec![0u8; size as usize];
        let mut written: u32 = 0;
        // SAFETY: as above, plus `signature` is a valid writable
        // buffer of exactly the queried size and `written` is
        // valid for its write.
        unsafe {
            NCryptSignHash(
                key_handle,
                padding_ptr,
                digest,
                Some(&mut signature),
                &mut written,
                NCRYPT_FLAGS(0),
            )
        }
        .map_err(|_| failed())?;
        if written == 0 || written > size {
            return Err(failed());
        }
        signature.truncate(written as usize);
        Ok(signature)
    }

    /// The `MY` store backend. Stateless: every call opens the
    /// store afresh, so the store is `Send`/`Sync` and no OS
    /// handle outlives a call.
    struct WindowsSigningIdentityStore;

    impl SigningIdentityStore for WindowsSigningIdentityStore {
        fn identities_for(
            &self,
            address: &str,
            now: SystemTime,
        ) -> Result<Vec<SigningCandidate>, StoreError> {
            let store = open_my_store()?;
            let contexts = enumerate_contexts(&store);
            let mut candidates = Vec::new();
            for ctx in &contexts {
                let Some(der) = der_bytes(ctx.ptr) else {
                    continue;
                };
                let Ok(candidate) = signing_candidate(&der, address, now) else {
                    continue;
                };
                // An identity is a certificate *with* a usable
                // private key. Probe silently so listing
                // candidates can never prompt. A key that only
                // needs interaction (a smartcard PIN) is still a
                // candidate: the signing path acquires it with UI.
                match acquire_key(ctx.ptr, true) {
                    Ok(_) | Err(AcquireError::NeedsInteraction) => {}
                    Err(AcquireError::Unavailable) => continue,
                }
                candidates.push(candidate);
            }
            candidates.sort_by(|a, b| b.not_after.cmp(&a.not_after));
            Ok(candidates)
        }

        fn signer(&self, fingerprint: &str) -> Result<Box<dyn SmimeSigner>, StoreError> {
            let store = open_my_store()?;
            let contexts = enumerate_contexts(&store);
            let mut found: Option<(Vec<u8>, *mut CERT_CONTEXT)> = None;
            for ctx in &contexts {
                let Some(der) = der_bytes(ctx.ptr) else {
                    continue;
                };
                let fingerprint_of = hex::encode(Sha256::digest(&der));
                if fingerprint_matches(&fingerprint_of, fingerprint) {
                    found = Some((der, ctx.ptr));
                    break;
                }
            }
            let Some((leaf_der, ctx_ptr)) = found else {
                return Err(StoreError::NotFound);
            };
            let Some(key_kind) = key_kind_of_leaf(&leaf_der) else {
                return Err(StoreError::Backend(
                    "signing certificate has an unsupported key",
                ));
            };
            // Probe without `silent`: resolving a signer is part
            // of a send the user asked for, on a blocking thread,
            // so a key-access prompt here is expected behaviour.
            // The guard drops (freeing the probe handle) at once;
            // `sign` reacquires per signature.
            acquire_key(ctx_ptr, false)
                .map_err(|_| StoreError::Backend("signing private key is not available"))?;
            let chain = build_chain(&leaf_der, &store);
            Ok(Box::new(WindowsSigner {
                chain,
                key_kind,
                leaf_der,
            }))
        }
    }

    /// A resolved signing identity. Holds only owned DER bytes
    /// and the key kind — no OS handles — so it is safe to move
    /// to the blocking thread that signs. Each signature
    /// reopens the store and reacquires the key.
    struct WindowsSigner {
        chain: Vec<Vec<u8>>,
        key_kind: SigningKeyKind,
        leaf_der: Vec<u8>,
    }

    impl SmimeSigner for WindowsSigner {
        fn certificate_chain(&self) -> &[Vec<u8>] {
            &self.chain
        }

        fn key_kind(&self) -> SigningKeyKind {
            self.key_kind
        }

        fn sign(&self, message: &[u8]) -> Result<Vec<u8>, SignError> {
            let digest = digest_for(self.key_kind, message);
            let store = open_my_store()
                .map_err(|_| SignError::Signer("signing identity store is unavailable"))?;
            let contexts = enumerate_contexts(&store);
            let ctx_ptr = contexts
                .iter()
                .find_map(|ctx| {
                    let der = der_bytes(ctx.ptr)?;
                    (der == self.leaf_der).then_some(ctx.ptr)
                })
                .ok_or(SignError::Signer(
                    "signing certificate is no longer available",
                ))?;
            let key = acquire_key(ctx_ptr, false)
                .map_err(|_| SignError::Signer("signing private key is not available"))?;
            let signature = ncrypt_sign(&key, self.key_kind, &digest)?;
            match self.key_kind {
                SigningKeyKind::Rsa => Ok(signature),
                SigningKeyKind::EcP256 | SigningKeyKind::EcP384 => {
                    let expected = ec_coord_len(self.key_kind)
                        .ok_or(SignError::Signer("unsupported signing key"))?
                        * 2;
                    if signature.len() != expected {
                        return Err(SignError::Signer("unexpected ECDSA signature size"));
                    }
                    ecdsa_raw_to_der(&signature)
                        .ok_or(SignError::Signer("unexpected ECDSA signature size"))
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use base64::Engine as _;

    use super::{
        digest_for, ec_coord_len, ecdsa_raw_to_der, fingerprint_matches, key_kind_of_leaf,
    };
    use crate::smime::sign::SigningKeyKind;

    const LEAF_PEM: &[u8] = include_bytes!("../fixtures/test-leaf.pem");
    const LEAF_EC_PEM: &[u8] = include_bytes!("../fixtures/test-leaf-ec.pem");
    const LEAF_1024_PEM: &[u8] = include_bytes!("../fixtures/test-leaf-1024.pem");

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
    fn raw_to_der_strips_leading_zeros_and_prefixes_high_bit() {
        // r = 00 01 -> INTEGER 01; s = 7f 80 -> INTEGER 7f 80
        // (first significant byte 0x7f is positive, no prefix).
        assert_eq!(
            ecdsa_raw_to_der(&[0x00, 0x01, 0x7f, 0x80]),
            Some(vec![0x30, 0x07, 0x02, 0x01, 0x01, 0x02, 0x02, 0x7f, 0x80])
        );
        // Leading zero stripped, then 0x80 needs the 0x00 prefix.
        assert_eq!(
            ecdsa_raw_to_der(&[0x00, 0x80, 0x01, 0x02]),
            Some(vec![
                0x30, 0x08, 0x02, 0x02, 0x00, 0x80, 0x02, 0x02, 0x01, 0x02
            ])
        );
        // Both halves all zero -> INTEGER 0 each.
        assert_eq!(
            ecdsa_raw_to_der(&[0x00, 0x00, 0x00, 0x00]),
            Some(vec![0x30, 0x06, 0x02, 0x01, 0x00, 0x02, 0x01, 0x00])
        );
        // Single-byte halves with the top bit set get the prefix.
        assert_eq!(
            ecdsa_raw_to_der(&[0x80, 0xff]),
            Some(vec![
                0x30, 0x08, 0x02, 0x02, 0x00, 0x80, 0x02, 0x02, 0x00, 0xff
            ])
        );
    }

    #[test]
    fn raw_to_der_full_width_p256_halves() {
        // 32-byte halves of 0xff: each INTEGER is 33 bytes
        // (00-prefixed), SEQUENCE content is 70 bytes (0x46).
        let raw = [0xffu8; 64];
        let mut expected = vec![0x30, 0x46, 0x02, 0x21, 0x00];
        expected.extend_from_slice(&[0xffu8; 32]);
        expected.extend_from_slice(&[0x02, 0x21, 0x00]);
        expected.extend_from_slice(&[0xffu8; 32]);
        assert_eq!(ecdsa_raw_to_der(&raw), Some(expected));
    }

    #[test]
    fn raw_to_der_rejects_empty_and_odd_lengths() {
        assert_eq!(ecdsa_raw_to_der(&[]), None);
        assert_eq!(ecdsa_raw_to_der(&[0x01]), None);
        assert_eq!(ecdsa_raw_to_der(&[0x01, 0x02, 0x03]), None);
    }

    #[test]
    fn digest_vectors_match_sha2() {
        // Published SHA-2 test vectors for "" and "abc".
        assert_eq!(
            hex::encode(digest_for(SigningKeyKind::Rsa, b"")),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            hex::encode(digest_for(SigningKeyKind::EcP256, b"abc")),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(
            hex::encode(digest_for(SigningKeyKind::EcP384, b"abc")),
            "cb00753f45a35e8bb5a03d699ac65007272c32ab0eded1631a8b605a43ff5bed8086072ba1e7cc2358baeca134c825a7"
        );
    }

    #[test]
    fn coord_lengths_per_key_kind() {
        assert_eq!(ec_coord_len(SigningKeyKind::Rsa), None);
        assert_eq!(ec_coord_len(SigningKeyKind::EcP256), Some(32));
        assert_eq!(ec_coord_len(SigningKeyKind::EcP384), Some(48));
    }

    #[test]
    fn fingerprint_matching_is_case_insensitive() {
        assert!(fingerprint_matches("ab12cd", "AB12CD"));
        assert!(fingerprint_matches("ab12cd", "ab12cd"));
        assert!(!fingerprint_matches("ab12cd", "ab12ce"));
        assert!(!fingerprint_matches("", ""));
        assert!(!fingerprint_matches("ab12cd", ""));
    }

    #[test]
    fn key_kind_of_fixture_leaves() {
        assert_eq!(
            key_kind_of_leaf(&pem_der(LEAF_PEM)),
            Some(SigningKeyKind::Rsa)
        );
        assert_eq!(
            key_kind_of_leaf(&pem_der(LEAF_EC_PEM)),
            Some(SigningKeyKind::EcP256)
        );
        // 1024-bit RSA is below the signing floor.
        assert_eq!(key_kind_of_leaf(&pem_der(LEAF_1024_PEM)), None);
    }

    #[test]
    fn key_kind_of_garbage_is_none_and_never_panics() {
        assert_eq!(key_kind_of_leaf(&[]), None);
        assert_eq!(key_kind_of_leaf(b"this is not a certificate"), None);
        let leaf = pem_der(LEAF_PEM);
        assert_eq!(key_kind_of_leaf(&leaf[..leaf.len() / 2]), None);
        assert_eq!(key_kind_of_leaf(&leaf[..10]), None);
    }
}
