//! PKCS#12 (`.p12`/`.pfx`) import parsing for Linux S/MIME signing
//! identities: parse and decrypt a user-supplied file into the
//! certificate chain plus the PKCS#8 private key, which the app
//! identity store then keeps in the OS secret store.
//!
//! Supported layout (OpenSSL 3 defaults): `AuthenticatedSafe`
//! ContentInfos of `id-data` (plain `SafeContents`) and
//! `id-encryptedData` (PBES2-encrypted `SafeContents`), PBES2 with
//! PBKDF2 (HMAC-SHA1/256/384/512) and AES-128/192/256-CBC, and a
//! PKCS#12 MAC (`HMAC` with the `pkcs12` crate's KDF, SHA-1/256/384/
//! 512) over the AuthenticatedSafe content. Legacy PKCS#12 PBE and
//! PBES1 encryption (3DES/RC2/RC4/DES) is refused with a re-export
//! hint; enveloped (public-key privacy mode) content and PBMAC1 are
//! unsupported. Iteration counts are capped, bag and chain counts
//! are bounded, and nothing here panics on file data or logs key
//! material, certificates, or passwords.

use cms::content_info::ContentInfo;
use cms::der::asn1::{Any, ObjectIdentifier, OctetString};
use cms::der::{Decode, Encode};
use cms::encrypted_data::EncryptedData;
use cms::spki::AlgorithmIdentifierOwned;
use sha1::Sha1;
use sha2::{Sha256, Sha384, Sha512};
use x509_cert::Certificate;

use crate::smime::sign::SigningKeyKind;

const OID_DATA: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.2.840.113549.1.7.1");
const OID_ENCRYPTED_DATA: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.2.840.113549.1.7.6");
const OID_PBES2: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.2.840.113549.1.5.13");
const OID_PBMAC1: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.2.840.113549.1.5.14");
const OID_SHA1: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.3.14.3.2.26");
const OID_SHA256: ObjectIdentifier = ObjectIdentifier::new_unwrap("2.16.840.1.101.3.4.2.1");
const OID_SHA384: ObjectIdentifier = ObjectIdentifier::new_unwrap("2.16.840.1.101.3.4.2.2");
const OID_SHA512: ObjectIdentifier = ObjectIdentifier::new_unwrap("2.16.840.1.101.3.4.2.3");
const OID_RSA_ENCRYPTION: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.2.840.113549.1.1.1");
const OID_EC_PUBLIC_KEY: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.2.840.10045.2.1");
const OID_CURVE_P256: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.2.840.10045.3.1.7");
const OID_CURVE_P384: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.3.132.0.34");
const OID_X509_CERTIFICATE: ObjectIdentifier =
    ObjectIdentifier::new_unwrap("1.2.840.113549.1.9.22.1");

/// PKCS#12 PBE OIDs (`1.2.840.113549.1.12.1.1` .. `.6`, RC4/3DES/RC2)
/// and PBES1 OIDs: the legacy schemes ThreeStrands refuses.
const LEGACY_PBE_OIDS: [&str; 11] = [
    "1.2.840.113549.1.12.1.1",
    "1.2.840.113549.1.12.1.2",
    "1.2.840.113549.1.12.1.3",
    "1.2.840.113549.1.12.1.4",
    "1.2.840.113549.1.12.1.5",
    "1.2.840.113549.1.12.1.6",
    "1.2.840.113549.1.5.1",
    "1.2.840.113549.1.5.3",
    "1.2.840.113549.1.5.4",
    "1.2.840.113549.1.5.10",
    "1.2.840.113549.1.5.11",
];

/// Largest PKCS#12 file accepted (256 KiB, checked before any work).
const MAX_PKCS12_BYTES: usize = 256 * 1024;
/// Most `SafeBag`s accepted across all ContentInfos.
const MAX_BAGS: usize = 64;
/// Most ContentInfos in the AuthenticatedSafe. Each encrypted one costs
/// a full PBKDF2 run, so the count bounds the import's total work.
const MAX_CONTENT_INFOS: usize = 8;
/// Most certificates in an imported chain (leaf + intermediates).
const MAX_CHAIN_DEPTH: usize = 8;
/// PBKDF2 and PKCS#12-KDF iteration counts must lie in
/// `1..=MAX_ITERATIONS`.
const MAX_ITERATIONS: i32 = 2_000_000;
/// RSA keys below this many bits are not supported.
const MIN_RSA_BITS: usize = 2048;

/// One imported signing identity: the certificate chain (leaf
/// first, then intermediates; a self-signed root present in the
/// file is dropped) and the private key as PKCS#8 DER.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImportedIdentity {
    pub chain: Vec<Vec<u8>>,
    pub key_der: Vec<u8>,
    pub key_kind: SigningKeyKind,
}

/// Why a PKCS#12 file was refused. Messages are static literals:
/// they never embed file bytes, passwords, or key material.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum Pkcs12Error {
    #[error("This isn't a certificate file.")]
    TooLarge,
    #[error("This file is damaged or isn't a certificate file.")]
    Malformed,
    #[error("This file uses a format ThreeStrands can't read.")]
    Unsupported,
    #[error("The password is wrong, or the file is damaged.")]
    WrongPassword,
    #[error("This file uses an unusually high iteration count.")]
    TooManyIterations,
    #[error(
        "This file uses older encryption that ThreeStrands can't read. \
         Export it again with AES-256 encryption (for example, \
         openssl pkcs12 -export without -legacy)."
    )]
    LegacyEncryption,
    #[error("The file has no private key.")]
    NoPrivateKey,
    #[error("The file contains more than one private key.")]
    MultiplePrivateKeys,
    #[error("The file's certificate doesn't match its private key.")]
    KeyMismatch,
    #[error("The file's private key type isn't supported for signing.")]
    UnsupportedKey,
    #[error("The file contains too many items.")]
    TooManyItems,
}

fn check_iterations(iterations: i64) -> Result<i32, Pkcs12Error> {
    if iterations < 1 {
        return Err(Pkcs12Error::Malformed);
    }
    if iterations > i64::from(MAX_ITERATIONS) {
        return Err(Pkcs12Error::TooManyIterations);
    }
    Ok(iterations as i32)
}

/// Parses and decrypts one PKCS#12 file. See the module docs for
/// the supported layout and limits; every refusal is a
/// [`Pkcs12Error`], never a panic, on arbitrary file bytes.
pub fn parse_pkcs12(der: &[u8], password: &str) -> Result<ImportedIdentity, Pkcs12Error> {
    if der.len() > MAX_PKCS12_BYTES {
        return Err(Pkcs12Error::TooLarge);
    }
    let pfx = pkcs12::Pfx::from_der(der).map_err(|_| Pkcs12Error::Malformed)?;
    // Integrity is required: a file without MacData is refused
    // rather than trusted (the password would be unverifiable).
    let mac_data = pfx.mac_data.as_ref().ok_or(Pkcs12Error::Malformed)?;
    let mac_iterations = check_iterations(i64::from(mac_data.iterations))?;
    if pfx.auth_safe.content_type != OID_DATA {
        return Err(Pkcs12Error::Unsupported);
    }
    let auth_safe_octets: OctetString = pfx
        .auth_safe
        .content
        .decode_as()
        .map_err(|_| Pkcs12Error::Malformed)?;
    let auth_safe_bytes = auth_safe_octets.as_bytes();
    verify_mac(mac_data, auth_safe_bytes, password, mac_iterations)?;

    let infos: Vec<ContentInfo> =
        Vec::from_der(auth_safe_bytes).map_err(|_| Pkcs12Error::Malformed)?;
    if infos.len() > MAX_CONTENT_INFOS {
        return Err(Pkcs12Error::TooManyItems);
    }
    let mut collected = Collected::default();
    for info in &infos {
        if info.content_type == OID_DATA {
            let octets: OctetString = info
                .content
                .decode_as()
                .map_err(|_| Pkcs12Error::Malformed)?;
            let bags: Vec<pkcs12::SafeBag> =
                Vec::from_der(octets.as_bytes()).map_err(|_| Pkcs12Error::Malformed)?;
            collected.add_bags(bags, password)?;
        } else if info.content_type == OID_ENCRYPTED_DATA {
            let encrypted: EncryptedData = info
                .content
                .decode_as()
                .map_err(|_| Pkcs12Error::Malformed)?;
            let eci = &encrypted.enc_content_info;
            if eci.content_type != OID_DATA {
                return Err(Pkcs12Error::Unsupported);
            }
            let ciphertext = eci
                .encrypted_content
                .as_ref()
                .ok_or(Pkcs12Error::Malformed)?;
            let plaintext = decrypt_pbes2(&eci.content_enc_alg, ciphertext.as_bytes(), password)?;
            let bags: Vec<pkcs12::SafeBag> =
                Vec::from_der(&plaintext).map_err(|_| Pkcs12Error::Malformed)?;
            collected.add_bags(bags, password)?;
        } else {
            // EnvelopedData (public-key privacy mode), SignedData in
            // the AuthenticatedSafe, and anything else: unsupported.
            return Err(Pkcs12Error::Unsupported);
        }
    }
    collected.finish()
}

/// Constant-time equality for MAC comparison (lengths are digest
/// sizes, but compare lengths without an early exit either way).
fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    let mut diff = a.len() ^ b.len();
    let longest = a.len().max(b.len());
    for i in 0..longest {
        let x = a.get(i).copied().unwrap_or(0);
        let y = b.get(i).copied().unwrap_or(0);
        diff |= usize::from(x ^ y);
    }
    diff == 0
}

/// One PKCS#12-KDF + HMAC computation. `zero_length` selects
/// OpenSSL's no-password convention (a zero-length KDF password
/// input instead of the BMPString encoding of ""). Generated per
/// digest because the `Hmac<D>` bounds are concrete-type specific.
macro_rules! compute_mac_for {
    ($name:ident, $d:ty) => {
        fn $name(
            password: &str,
            zero_length: bool,
            salt: &[u8],
            iterations: i32,
            data: &[u8],
        ) -> Option<Vec<u8>> {
            use pbkdf2::hmac::Mac as _;
            let key_len = <$d as pbkdf2::hmac::digest::OutputSizeUser>::output_size();
            let key = if zero_length {
                pkcs12::kdf::derive_key::<$d>(
                    &[],
                    salt,
                    pkcs12::kdf::Pkcs12KeyType::Mac,
                    iterations,
                    key_len,
                )
                .ok()?
            } else {
                pkcs12::kdf::derive_key_utf8::<$d>(
                    password,
                    salt,
                    pkcs12::kdf::Pkcs12KeyType::Mac,
                    iterations,
                    key_len,
                )
                .ok()?
            };
            let mut mac =
                <pbkdf2::hmac::Hmac<$d> as pbkdf2::hmac::digest::KeyInit>::new_from_slice(&key)
                    .ok()?;
            mac.update(data);
            Some(mac.finalize().into_bytes().as_slice().to_vec())
        }
    };
}
compute_mac_for!(compute_mac_sha1, Sha1);
compute_mac_for!(compute_mac_sha256, Sha256);
compute_mac_for!(compute_mac_sha384, Sha384);
compute_mac_for!(compute_mac_sha512, Sha512);

fn compute_mac(
    oid: &ObjectIdentifier,
    password: &str,
    zero_length: bool,
    salt: &[u8],
    iterations: i32,
    data: &[u8],
) -> Option<Vec<u8>> {
    if *oid == OID_SHA1 {
        compute_mac_sha1(password, zero_length, salt, iterations, data)
    } else if *oid == OID_SHA256 {
        compute_mac_sha256(password, zero_length, salt, iterations, data)
    } else if *oid == OID_SHA384 {
        compute_mac_sha384(password, zero_length, salt, iterations, data)
    } else if *oid == OID_SHA512 {
        compute_mac_sha512(password, zero_length, salt, iterations, data)
    } else {
        None
    }
}

/// Verifies the PFX MAC over the AuthenticatedSafe content bytes.
/// PBMAC1 files are refused as unsupported (never panicked on).
/// An empty password also tries the zero-length KDF input, per
/// OpenSSL's no-password convention.
fn verify_mac(
    mac_data: &pkcs12::MacData,
    data: &[u8],
    password: &str,
    iterations: i32,
) -> Result<(), Pkcs12Error> {
    let oid = mac_data.mac.algorithm.oid;
    if oid == OID_PBMAC1 {
        return Err(Pkcs12Error::Unsupported);
    }
    let salt = mac_data.mac_salt.as_bytes();
    let expected = mac_data.mac.digest.as_bytes();
    let matches = |computed: Option<Vec<u8>>| {
        computed.is_some_and(|actual| constant_time_eq(&actual, expected))
    };
    if !matches!(oid, OID_SHA1 | OID_SHA256 | OID_SHA384 | OID_SHA512) {
        return Err(Pkcs12Error::Unsupported);
    }
    if matches(compute_mac(&oid, password, false, salt, iterations, data)) {
        return Ok(());
    }
    if password.is_empty() && matches(compute_mac(&oid, password, true, salt, iterations, data)) {
        return Ok(());
    }
    Err(Pkcs12Error::WrongPassword)
}

fn is_legacy_pbe(oid: &ObjectIdentifier) -> bool {
    LEGACY_PBE_OIDS.contains(&oid.to_string().as_str())
}

fn aes_cbc_decrypt(key: &[u8], iv: &[u8], ciphertext: &[u8]) -> Option<Vec<u8>> {
    use cbc::cipher::block_padding::Pkcs7;
    use cbc::cipher::{BlockModeDecrypt, KeyIvInit};
    match key.len() {
        16 => cbc::Decryptor::<aes::Aes128>::new_from_slices(key, iv)
            .ok()?
            .decrypt_padded_vec::<Pkcs7>(ciphertext)
            .ok(),
        24 => cbc::Decryptor::<aes::Aes192>::new_from_slices(key, iv)
            .ok()?
            .decrypt_padded_vec::<Pkcs7>(ciphertext)
            .ok(),
        32 => cbc::Decryptor::<aes::Aes256>::new_from_slices(key, iv)
            .ok()?
            .decrypt_padded_vec::<Pkcs7>(ciphertext)
            .ok(),
        _ => None,
    }
}

/// Decrypts one PBES2 blob (an `EncryptedData` content or an
/// `EncryptedPrivateKeyInfo`): PBKDF2 with HMAC-SHA1/256/384/512,
/// the password as UTF-8 bytes, AES-CBC with PKCS#7 padding.
/// Legacy PBE/PBES1 schemes map to [`Pkcs12Error::LegacyEncryption`];
/// anything else unsupported maps to [`Pkcs12Error::Unsupported`].
fn decrypt_pbes2(
    alg: &AlgorithmIdentifierOwned,
    ciphertext: &[u8],
    password: &str,
) -> Result<Vec<u8>, Pkcs12Error> {
    if alg.oid != OID_PBES2 {
        if is_legacy_pbe(&alg.oid) {
            return Err(Pkcs12Error::LegacyEncryption);
        }
        return Err(Pkcs12Error::Unsupported);
    }
    let params_any = alg.parameters.as_ref().ok_or(Pkcs12Error::Unsupported)?;
    let params: pkcs5::pbes2::Parameters = params_any
        .decode_as()
        .map_err(|_| Pkcs12Error::Unsupported)?;
    let pbkdf2_params = match &params.kdf {
        pkcs5::pbes2::Kdf::Pbkdf2(p) => p,
        _ => return Err(Pkcs12Error::Unsupported),
    };
    let iterations = check_iterations(i64::from(pbkdf2_params.iteration_count))?;
    let (key_len, iv) = match params.encryption {
        pkcs5::pbes2::EncryptionScheme::Aes128Cbc { iv } => (16usize, iv),
        pkcs5::pbes2::EncryptionScheme::Aes192Cbc { iv } => (24usize, iv),
        pkcs5::pbes2::EncryptionScheme::Aes256Cbc { iv } => (32usize, iv),
        _ => return Err(Pkcs12Error::Unsupported),
    };
    if let Some(declared) = pbkdf2_params.key_length {
        if usize::from(declared) != key_len {
            return Err(Pkcs12Error::Unsupported);
        }
    }
    let mut key = vec![0u8; key_len];
    let salt = pbkdf2_params.salt.as_bytes();
    let password_bytes = password.as_bytes();
    match pbkdf2_params.prf {
        pkcs5::pbes2::Pbkdf2Prf::HmacWithSha1 => {
            pbkdf2::pbkdf2_hmac::<Sha1>(password_bytes, salt, iterations as u32, &mut key)
        }
        pkcs5::pbes2::Pbkdf2Prf::HmacWithSha256 => {
            pbkdf2::pbkdf2_hmac::<Sha256>(password_bytes, salt, iterations as u32, &mut key)
        }
        pkcs5::pbes2::Pbkdf2Prf::HmacWithSha384 => {
            pbkdf2::pbkdf2_hmac::<Sha384>(password_bytes, salt, iterations as u32, &mut key)
        }
        pkcs5::pbes2::Pbkdf2Prf::HmacWithSha512 => {
            pbkdf2::pbkdf2_hmac::<Sha512>(password_bytes, salt, iterations as u32, &mut key)
        }
        pkcs5::pbes2::Pbkdf2Prf::HmacWithSha224 => return Err(Pkcs12Error::Unsupported),
        _ => return Err(Pkcs12Error::Unsupported),
    }
    // The MAC has already authenticated the password, so a padding
    // failure here means the file is damaged.
    aes_cbc_decrypt(&key, &iv, ciphertext).ok_or(Pkcs12Error::WrongPassword)
}

/// Decodes one `SafeBag` value. The `pkcs12` crate returns
/// `bag_value` as the full `[0]` EXPLICIT TLV, while its encoder
/// expects the inner DER, so try the value directly and then with
/// the explicit wrapper stripped (the wire form OpenSSL emits).
fn decode_bag_value<T>(value: &[u8]) -> Result<T, Pkcs12Error>
where
    T: for<'a> Decode<'a>,
{
    if let Ok(decoded) = T::from_der(value) {
        return Ok(decoded);
    }
    let wrapped = Any::from_der(value).map_err(|_| Pkcs12Error::Malformed)?;
    T::from_der(wrapped.value()).map_err(|_| Pkcs12Error::Malformed)
}

/// The inner DER of a `keyBag` value, unwrapping the `[0]` if the
/// crate's TLV capture left it on.
fn bag_value_inner(value: &[u8]) -> Vec<u8> {
    if pkcs12::safe_bag::PrivateKeyInfo::from_der(value).is_ok() {
        return value.to_vec();
    }
    match Any::from_der(value) {
        Ok(wrapped) => wrapped.value().to_vec(),
        Err(_) => value.to_vec(),
    }
}

/// Certificates and private keys collected from every SafeContents.
#[derive(Default)]
struct Collected {
    certs: Vec<Vec<u8>>,
    keys: Vec<Vec<u8>>,
    bag_count: usize,
}

impl Collected {
    fn add_bags(&mut self, bags: Vec<pkcs12::SafeBag>, password: &str) -> Result<(), Pkcs12Error> {
        for bag in &bags {
            self.bag_count += 1;
            if self.bag_count > MAX_BAGS {
                return Err(Pkcs12Error::TooManyItems);
            }
            if bag.bag_id == pkcs12::PKCS_12_CERT_BAG_OID {
                let cert_bag: pkcs12::CertBag = decode_bag_value(&bag.bag_value)?;
                if cert_bag.cert_id == OID_X509_CERTIFICATE {
                    self.certs.push(cert_bag.cert_value.as_bytes().to_vec());
                }
            } else if bag.bag_id == pkcs12::PKCS_12_PKCS8_KEY_BAG_OID {
                if !self.keys.is_empty() {
                    return Err(Pkcs12Error::MultiplePrivateKeys);
                }
                let epki: pkcs12::pbe_params::EncryptedPrivateKeyInfo =
                    decode_bag_value(&bag.bag_value)?;
                let plaintext = decrypt_pbes2(
                    &epki.encryption_algorithm,
                    epki.encrypted_data.as_bytes(),
                    password,
                )?;
                self.keys.push(plaintext);
            } else if bag.bag_id == pkcs12::PKCS_12_KEY_BAG_OID {
                self.keys.push(bag_value_inner(&bag.bag_value));
            }
            // CRL bags, secret bags, and unknown bag types carry
            // nothing a signing identity needs and are ignored.
        }
        Ok(())
    }

    fn finish(self) -> Result<ImportedIdentity, Pkcs12Error> {
        if self.keys.is_empty() {
            return Err(Pkcs12Error::NoPrivateKey);
        }
        if self.keys.len() > 1 {
            return Err(Pkcs12Error::MultiplePrivateKeys);
        }
        let key_der = self
            .keys
            .into_iter()
            .next()
            .ok_or(Pkcs12Error::NoPrivateKey)?;
        let (key_kind, key_public_bytes) = key_kind_and_public_bytes(&key_der)?;

        // Parse every bag certificate once (deduplicated by DER);
        // an unparseable cert bag means the file is damaged.
        let mut certs: Vec<(Vec<u8>, Certificate)> = Vec::new();
        for der in &self.certs {
            if certs.iter().any(|(seen, _)| seen == der) {
                continue;
            }
            let cert = Certificate::from_der(der).map_err(|_| Pkcs12Error::Malformed)?;
            certs.push((der.clone(), cert));
        }
        let leaf_index = certs
            .iter()
            .position(|(_, cert)| cert_matches_key(cert, key_kind, &key_public_bytes))
            .ok_or(Pkcs12Error::KeyMismatch)?;

        // Chain: from the leaf, follow issuer → subject links
        // through the bag certificates; stop at a self-signed root
        // (never included) or when no issuer is in the file.
        let mut chain: Vec<usize> = vec![leaf_index];
        let mut current = leaf_index;
        loop {
            let (subject, issuer) = name_ders(&certs[current].1)?;
            if subject == issuer {
                break;
            }
            let next = certs
                .iter()
                .enumerate()
                .find(|(idx, (_, cert))| {
                    !chain.contains(idx)
                        && name_ders(cert).is_ok_and(|(subject, _)| subject == issuer)
                })
                .map(|(idx, _)| idx);
            let Some(next) = next else {
                break;
            };
            let (next_subject, next_issuer) = name_ders(&certs[next].1)?;
            if next_subject == next_issuer {
                break; // the root: not part of the presented chain
            }
            if chain.len() >= MAX_CHAIN_DEPTH {
                return Err(Pkcs12Error::TooManyItems);
            }
            chain.push(next);
            current = next;
        }

        Ok(ImportedIdentity {
            chain: chain.into_iter().map(|i| certs[i].0.clone()).collect(),
            key_der,
            key_kind,
        })
    }
}

fn name_ders(cert: &Certificate) -> Result<(Vec<u8>, Vec<u8>), Pkcs12Error> {
    let tbs = cert.tbs_certificate();
    let subject = tbs.subject().to_der().map_err(|_| Pkcs12Error::Malformed)?;
    let issuer = tbs.issuer().to_der().map_err(|_| Pkcs12Error::Malformed)?;
    Ok((subject, issuer))
}

/// The signing kind of a PKCS#8 private key and its public-key
/// bytes in certificate SPKI form (PKCS#1 DER for RSA, SEC1 point
/// for EC), for matching against a certificate's SPKI.
fn key_kind_and_public_bytes(key_der: &[u8]) -> Result<(SigningKeyKind, Vec<u8>), Pkcs12Error> {
    use rsa::pkcs8::DecodePrivateKey;
    use rsa::traits::PublicKeyParts as _;
    let info = pkcs12::safe_bag::PrivateKeyInfo::from_der(key_der)
        .map_err(|_| Pkcs12Error::UnsupportedKey)?;
    match info.algorithm.oid {
        OID_RSA_ENCRYPTION => {
            let private = rsa::PrivateKey::from_pkcs8_der(key_der)
                .map_err(|_| Pkcs12Error::UnsupportedKey)?;
            if private.n().bit_width() < MIN_RSA_BITS as u32 {
                return Err(Pkcs12Error::UnsupportedKey);
            }
            use rsa::pkcs1::EncodeRsaPublicKey as _;
            let public = private
                .to_public_key()
                .to_pkcs1_der()
                .map_err(|_| Pkcs12Error::UnsupportedKey)?;
            Ok((SigningKeyKind::Rsa, public.as_bytes().to_vec()))
        }
        OID_EC_PUBLIC_KEY => {
            let curve: ObjectIdentifier = info
                .algorithm
                .parameters
                .as_ref()
                .ok_or(Pkcs12Error::UnsupportedKey)
                .and_then(|params| params.decode_as().map_err(|_| Pkcs12Error::UnsupportedKey))?;
            match curve {
                OID_CURVE_P256 => {
                    let key =
                        <p256::ecdsa::SigningKey as DecodePrivateKey>::from_pkcs8_der(key_der)
                            .map_err(|_| Pkcs12Error::UnsupportedKey)?;
                    Ok((
                        SigningKeyKind::EcP256,
                        key.verifying_key().to_sec1_point(false).as_bytes().to_vec(),
                    ))
                }
                OID_CURVE_P384 => {
                    let key =
                        <p384::ecdsa::SigningKey as DecodePrivateKey>::from_pkcs8_der(key_der)
                            .map_err(|_| Pkcs12Error::UnsupportedKey)?;
                    Ok((
                        SigningKeyKind::EcP384,
                        key.verifying_key().to_sec1_point(false).as_bytes().to_vec(),
                    ))
                }
                _ => Err(Pkcs12Error::UnsupportedKey),
            }
        }
        _ => Err(Pkcs12Error::UnsupportedKey),
    }
}

/// Whether `cert`'s SPKI algorithm, curve (for EC), and public-key
/// bytes match the parsed private key.
fn cert_matches_key(cert: &Certificate, key_kind: SigningKeyKind, key_public_bytes: &[u8]) -> bool {
    let spki = cert.tbs_certificate().subject_public_key_info();
    let Some(cert_public) = spki.subject_public_key.as_bytes() else {
        return false;
    };
    if cert_public != key_public_bytes {
        return false;
    }
    match key_kind {
        SigningKeyKind::Rsa => spki.algorithm.oid == OID_RSA_ENCRYPTION,
        SigningKeyKind::EcP256 | SigningKeyKind::EcP384 => {
            if spki.algorithm.oid != OID_EC_PUBLIC_KEY {
                return false;
            }
            let want = if key_kind == SigningKeyKind::EcP256 {
                OID_CURVE_P256
            } else {
                OID_CURVE_P384
            };
            let Some(params) = spki.algorithm.parameters.as_ref() else {
                return false;
            };
            params
                .decode_as::<ObjectIdentifier>()
                .is_ok_and(|curve| curve == want)
        }
    }
}

/// Test fixtures: builds OpenSSL-3-layout PFX files (an encrypted
/// SafeContents holding the cert bags, a data SafeContents holding
/// the shrouded key bag, PBES2/PBKDF2-HMAC-SHA256/AES-256-CBC, MAC
/// SHA-256) plus rcgen certificate helpers. Nothing here is
/// committed key material: every key is generated in-process.
#[cfg(test)]
pub(crate) mod test_support {
    use std::time::{Duration, SystemTime, UNIX_EPOCH};

    use cms::content_info::{CmsVersion, ContentInfo};
    use cms::der::asn1::{Any, AnyRef, ObjectIdentifier, OctetString};
    use cms::der::Encode;
    use cms::encrypted_data::EncryptedData;
    use cms::enveloped_data::EncryptedContentInfo;
    use cms::spki::AlgorithmIdentifierOwned;
    use pbkdf2::hmac::digest::KeyInit as _;
    use pbkdf2::hmac::{Hmac, Mac as _};
    use sha2::Sha256;

    pub(crate) const OID_DATA_STR: &str = "1.2.840.113549.1.7.1";
    const OID_ENCRYPTED_DATA_STR: &str = "1.2.840.113549.1.7.6";
    const OID_PBES2_STR: &str = "1.2.840.113549.1.5.13";
    const OID_PBKDF2_STR: &str = "1.2.840.113549.1.5.12";
    const OID_HMAC_SHA256_STR: &str = "1.2.840.113549.2.9";
    const OID_AES256_CBC_STR: &str = "2.16.840.1.101.3.4.1.42";
    const OID_SHA256_STR: &str = "2.16.840.1.101.3.4.2.1";
    const OID_LEGACY_3DES_STR: &str = "1.2.840.113549.1.12.1.3";

    /// Knobs for the negative-path PFX shapes.
    #[derive(Clone)]
    pub(crate) struct PfxOptions {
        /// Iteration count written into the PBES2 parameters (the
        /// builder always encrypts with 2048; the parser must
        /// refuse an over-cap written count before deriving).
        pub pbkdf2_iterations_written: u32,
        /// Iteration count written into MacData.
        pub mac_iterations_written: i32,
        /// Derive the MAC key from a zero-length password input
        /// (OpenSSL's no-password convention) instead of the
        /// BMPString encoding.
        pub mac_zero_length_password: bool,
        pub tamper_mac: bool,
        /// Write the key bag with a legacy PKCS#12 PBE algorithm.
        pub legacy_key_bag: bool,
    }

    impl Default for PfxOptions {
        fn default() -> Self {
            Self {
                pbkdf2_iterations_written: 2048,
                mac_iterations_written: 2048,
                mac_zero_length_password: false,
                tamper_mac: false,
                legacy_key_bag: false,
            }
        }
    }

    /// One private key bag for the built file.
    pub(crate) enum TestKey {
        /// `pkcs8ShroudedKeyBag` (PBES2-encrypted PKCS#8).
        Shrouded(Vec<u8>),
        /// Plain `keyBag` (bare PKCS#8).
        Plain(Vec<u8>),
    }

    fn oid(text: &str) -> ObjectIdentifier {
        text.parse().expect("test OID literal")
    }

    fn octet_string(bytes: &[u8]) -> OctetString {
        OctetString::new(bytes).expect("test octet string")
    }

    fn any_of<T: Encode>(value: &T) -> Any {
        let der = value.to_der().expect("test DER encodes");
        AnyRef::try_from(der.as_slice())
            .expect("test DER is a valid ANY")
            .into()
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

    /// PBES2/PBKDF2-HMAC-SHA256/AES-256-CBC encryption with fixed
    /// salt/IV; always derives with 2048 iterations (the written
    /// count is a separate knob for refusal tests).
    fn pbes2_encrypt(
        password: &str,
        plaintext: &[u8],
        written_iterations: u32,
    ) -> (AlgorithmIdentifierOwned, Vec<u8>) {
        use cbc::cipher::block_padding::Pkcs7;
        use cbc::cipher::{BlockModeEncrypt, KeyIvInit};
        let salt = [0x11u8; 16];
        let iv = [0x22u8; 16];
        let mut key = [0u8; 32];
        pbkdf2::pbkdf2_hmac::<Sha256>(password.as_bytes(), &salt, 2048, &mut key);
        let ciphertext = cbc::Encryptor::<aes::Aes256>::new_from_slices(&key, &iv)
            .expect("test AES key/IV")
            .encrypt_padded_vec::<Pkcs7>(plaintext);
        let pbkdf2_params = pkcs12::pbe_params::Pbkdf2Params {
            salt: octet_string(&salt),
            iteration_count: written_iterations,
            key_length: None,
            prf: AlgorithmIdentifierOwned {
                oid: oid(OID_HMAC_SHA256_STR),
                parameters: None,
            },
        };
        let pbes2_params = pkcs12::pbe_params::Pbes2Params {
            kdf: AlgorithmIdentifierOwned {
                oid: oid(OID_PBKDF2_STR),
                parameters: Some(any_of(&pbkdf2_params)),
            },
            encryption: AlgorithmIdentifierOwned {
                oid: oid(OID_AES256_CBC_STR),
                parameters: Some(any_of(&octet_string(&iv))),
            },
        };
        (
            AlgorithmIdentifierOwned {
                oid: oid(OID_PBES2_STR),
                parameters: Some(any_of(&pbes2_params)),
            },
            ciphertext,
        )
    }

    fn safe_contents_der(bags: &[pkcs12::SafeBag]) -> Vec<u8> {
        let mut body = Vec::new();
        for bag in bags {
            body.extend_from_slice(&bag.to_der().expect("test SafeBag encodes"));
        }
        der_tlv(0x30, &body)
    }

    fn cert_bag(cert_der: &[u8]) -> pkcs12::SafeBag {
        let cert_bag = pkcs12::CertBag {
            cert_id: oid("1.2.840.113549.1.9.22.1"),
            cert_value: octet_string(cert_der),
        };
        pkcs12::SafeBag {
            bag_id: pkcs12::PKCS_12_CERT_BAG_OID,
            bag_value: cert_bag.to_der().expect("test CertBag encodes"),
            bag_attributes: None,
        }
    }

    fn key_bag(key: &TestKey, password: &str, opts: &PfxOptions) -> pkcs12::SafeBag {
        match key {
            TestKey::Plain(pkcs8_der) => pkcs12::SafeBag {
                bag_id: pkcs12::PKCS_12_KEY_BAG_OID,
                bag_value: pkcs8_der.clone(),
                bag_attributes: None,
            },
            TestKey::Shrouded(pkcs8_der) => {
                let epki = if opts.legacy_key_bag {
                    let legacy_params = pkcs12::pbe_params::Pkcs12PbeParams {
                        salt: octet_string(&[0x33u8; 8]),
                        iterations: 2048,
                    };
                    pkcs12::pbe_params::EncryptedPrivateKeyInfo {
                        encryption_algorithm: AlgorithmIdentifierOwned {
                            oid: oid(OID_LEGACY_3DES_STR),
                            parameters: Some(any_of(&legacy_params)),
                        },
                        encrypted_data: octet_string(&[0xaau8; 32]),
                    }
                } else {
                    let (alg, ciphertext) =
                        pbes2_encrypt(password, pkcs8_der, opts.pbkdf2_iterations_written);
                    pkcs12::pbe_params::EncryptedPrivateKeyInfo {
                        encryption_algorithm: alg,
                        encrypted_data: octet_string(&ciphertext),
                    }
                };
                pkcs12::SafeBag {
                    bag_id: pkcs12::PKCS_12_PKCS8_KEY_BAG_OID,
                    bag_value: epki.to_der().expect("test EncryptedPrivateKeyInfo encodes"),
                    bag_attributes: None,
                }
            }
        }
    }

    /// Builds a complete PFX with the given options.
    pub(crate) fn build_pfx_with(
        certs: &[Vec<u8>],
        keys: &[TestKey],
        password: &str,
        opts: &PfxOptions,
    ) -> Vec<u8> {
        let mut infos: Vec<ContentInfo> = Vec::new();
        if !certs.is_empty() {
            let bags: Vec<_> = certs.iter().map(|c| cert_bag(c)).collect();
            let (alg, ciphertext) = pbes2_encrypt(
                password,
                &safe_contents_der(&bags),
                opts.pbkdf2_iterations_written,
            );
            let encrypted = EncryptedData {
                version: CmsVersion::V0,
                enc_content_info: EncryptedContentInfo {
                    content_type: oid(OID_DATA_STR),
                    content_enc_alg: alg,
                    encrypted_content: Some(octet_string(&ciphertext)),
                },
                unprotected_attrs: None,
            };
            infos.push(ContentInfo {
                content_type: oid(OID_ENCRYPTED_DATA_STR),
                content: any_of(&encrypted),
            });
        }
        if !keys.is_empty() {
            let bags: Vec<_> = keys.iter().map(|k| key_bag(k, password, opts)).collect();
            let octets = octet_string(&safe_contents_der(&bags));
            infos.push(ContentInfo {
                content_type: oid(OID_DATA_STR),
                content: any_of(&octets),
            });
        }
        let mut auth_safe_body = Vec::new();
        for info in &infos {
            auth_safe_body.extend_from_slice(&info.to_der().expect("test ContentInfo encodes"));
        }
        let auth_safe_der = der_tlv(0x30, &auth_safe_body);

        let mac_salt = [0x5au8; 16];
        let mac_key = if opts.mac_zero_length_password {
            pkcs12::kdf::derive_key::<Sha256>(
                &[],
                &mac_salt,
                pkcs12::kdf::Pkcs12KeyType::Mac,
                2048,
                32,
            )
            .expect("test MAC key")
        } else {
            pkcs12::kdf::derive_key_utf8::<Sha256>(
                password,
                &mac_salt,
                pkcs12::kdf::Pkcs12KeyType::Mac,
                2048,
                32,
            )
            .expect("test MAC key")
        };
        let mut mac = Hmac::<Sha256>::new_from_slice(&mac_key).expect("test HMAC key");
        mac.update(&auth_safe_der);
        let mut digest = mac.finalize().into_bytes().as_slice().to_vec();
        if opts.tamper_mac {
            digest[0] ^= 0xff;
        }
        let mac_data = pkcs12::MacData {
            mac: pkcs12::DigestInfo {
                algorithm: AlgorithmIdentifierOwned {
                    oid: oid(OID_SHA256_STR),
                    parameters: None,
                },
                digest: octet_string(&digest),
            },
            mac_salt: octet_string(&mac_salt),
            iterations: opts.mac_iterations_written,
        };
        let pfx = pkcs12::Pfx {
            version: pkcs12::pfx::Version::V3,
            auth_safe: ContentInfo {
                content_type: oid(OID_DATA_STR),
                content: any_of(&octet_string(&auth_safe_der)),
            },
            mac_data: Some(mac_data),
        };
        pfx.to_der().expect("test PFX encodes")
    }

    /// Builds a PFX with the default (OpenSSL 3) options.
    pub(crate) fn build_pfx(certs: &[Vec<u8>], keys: &[TestKey], password: &str) -> Vec<u8> {
        build_pfx_with(certs, keys, password, &PfxOptions::default())
    }

    pub(crate) fn at(secs: u64) -> SystemTime {
        UNIX_EPOCH + Duration::from_secs(secs)
    }

    pub(crate) fn test_now() -> SystemTime {
        at(1_900_000_000)
    }

    fn base_params() -> rcgen::CertificateParams {
        let mut params = rcgen::CertificateParams::new(vec![]).expect("rcgen params");
        params.not_before = at(1_700_000_000).into();
        params.not_after = at(2_000_000_000).into();
        params
    }

    fn signable_params(email: &str) -> rcgen::CertificateParams {
        use rcgen::{DnType, ExtendedKeyUsagePurpose, KeyUsagePurpose, SanType};
        let mut params = base_params();
        params.distinguished_name = rcgen::DistinguishedName::new();
        params
            .distinguished_name
            .push(DnType::CommonName, "Test Signer");
        params.subject_alt_names = vec![SanType::Rfc822Name(email.try_into().expect("IA5 SAN"))];
        params.key_usages = vec![
            KeyUsagePurpose::DigitalSignature,
            KeyUsagePurpose::ContentCommitment,
        ];
        params.extended_key_usages = vec![ExtendedKeyUsagePurpose::EmailProtection];
        params
    }

    /// A self-signed signable certificate for `email`.
    pub(crate) fn signable_cert(key: &rcgen::KeyPair, email: &str) -> Vec<u8> {
        signable_params(email)
            .self_signed(key)
            .expect("rcgen self-signed cert")
            .der()
            .to_vec()
    }

    /// A certificate for `email` whose EKU is TLS-server only.
    pub(crate) fn tls_only_cert(key: &rcgen::KeyPair, email: &str) -> Vec<u8> {
        use rcgen::ExtendedKeyUsagePurpose;
        let mut params = signable_params(email);
        params.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth];
        params
            .self_signed(key)
            .expect("rcgen TLS cert")
            .der()
            .to_vec()
    }

    /// A certificate with no SAN extension at all.
    pub(crate) fn no_san_cert(key: &rcgen::KeyPair) -> Vec<u8> {
        let mut params = signable_params("unused@example.com");
        params.subject_alt_names = Vec::new();
        params
            .self_signed(key)
            .expect("rcgen no-SAN cert")
            .der()
            .to_vec()
    }

    /// A signable leaf issued by `issuer`.
    pub(crate) fn leaf_signed_by(
        key: &rcgen::KeyPair,
        issuer: &rcgen::Issuer<'static, rcgen::KeyPair>,
        email: &str,
    ) -> Vec<u8> {
        signable_params(email)
            .signed_by(key, issuer)
            .expect("rcgen issued leaf")
            .der()
            .to_vec()
    }

    fn ca_params(cn: &str) -> rcgen::CertificateParams {
        use rcgen::{BasicConstraints, DnType, IsCa, KeyUsagePurpose};
        let mut params = base_params();
        params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
        params.distinguished_name = rcgen::DistinguishedName::new();
        params
            .distinguished_name
            .push(DnType::CommonName, cn.to_string());
        params.key_usages = vec![
            KeyUsagePurpose::DigitalSignature,
            KeyUsagePurpose::KeyCertSign,
            KeyUsagePurpose::CrlSign,
        ];
        params
    }

    /// A self-signed root CA: `(cert DER, issuer for signing below it)`.
    pub(crate) fn make_root_ca(cn: &str) -> (Vec<u8>, rcgen::Issuer<'static, rcgen::KeyPair>) {
        let params = ca_params(cn);
        let key = ec256_key();
        let der = params
            .self_signed(&key)
            .expect("rcgen root CA")
            .der()
            .to_vec();
        (der, rcgen::Issuer::new(params, key))
    }

    /// The issuer handle for a CA certificate with these params
    /// (for signing leaves below an intermediate).
    pub(crate) fn ca_issuer(
        key: rcgen::KeyPair,
        cn: &str,
    ) -> rcgen::Issuer<'static, rcgen::KeyPair> {
        rcgen::Issuer::new(ca_params(cn), key)
    }

    /// A CA certificate for `key` issued by `issuer`.
    pub(crate) fn make_ca_signed_by(
        key: &rcgen::KeyPair,
        issuer: &rcgen::Issuer<'static, rcgen::KeyPair>,
        cn: &str,
    ) -> Vec<u8> {
        ca_params(cn)
            .signed_by(key, issuer)
            .expect("rcgen intermediate CA")
            .der()
            .to_vec()
    }

    /// One shared RSA-2048 key from a fixed seed (rcgen cannot
    /// generate RSA keys), as in the `sign.rs` tests.
    pub(crate) fn rsa_key() -> rcgen::KeyPair {
        use rand::SeedableRng as _;
        use rsa::pkcs8::EncodePrivateKey as _;
        static KEY: std::sync::OnceLock<Vec<u8>> = std::sync::OnceLock::new();
        let der = KEY.get_or_init(|| {
            let mut rng = rand::rngs::StdRng::seed_from_u64(0x5eed_5eed);
            let private = rsa::PrivateKey::new(&mut rng, 2048).expect("test RSA 2048 key");
            private
                .to_pkcs8_der()
                .expect("test RSA PKCS#8")
                .as_bytes()
                .to_vec()
        });
        let pkcs8 = <_>::from(der.as_slice());
        rcgen::KeyPair::from_pkcs8_der_and_sign_algo(&pkcs8, &rcgen::PKCS_RSA_SHA256)
            .expect("rcgen accepts the test RSA key")
    }

    pub(crate) fn ec256_key() -> rcgen::KeyPair {
        rcgen::KeyPair::generate_for(&rcgen::PKCS_ECDSA_P256_SHA256).expect("P-256 key")
    }

    pub(crate) fn ec384_key() -> rcgen::KeyPair {
        rcgen::KeyPair::generate_for(&rcgen::PKCS_ECDSA_P384_SHA384).expect("P-384 key")
    }

    /// The PKCS#8 DER of an rcgen key.
    pub(crate) fn pkcs8(key: &rcgen::KeyPair) -> Vec<u8> {
        key.serialize_der()
    }
}

#[cfg(test)]
mod tests {
    use super::test_support::*;
    use super::*;
    use crate::smime::identity::software::SoftwareSigner;
    use crate::smime::sign::{wrap_signed, SmimeSigner as _};
    use crate::smime::trust::MockTrustVerifier;
    use crate::smime::{verify, SmimeKind, SmimeOutcome};

    const PASSWORD: &str = "test-password";
    const SIMPLE: &[u8] = b"From: Alice Example <alice@example.com>\r\n\
To: Bob <bob@example.com>\r\n\
Subject: signed hi\r\n\
Message-ID: <pkcs12-test-1@example.com>\r\n\
MIME-Version: 1.0\r\n\
Content-Type: text/plain; charset=utf-8\r\n\
Content-Transfer-Encoding: 7bit\r\n\r\n\
Hello signed world.\r\n";

    fn assert_signs_and_verifies(imported: &ImportedIdentity) {
        let signer = SoftwareSigner::new(imported.chain.clone(), &imported.key_der)
            .expect("software signer builds");
        assert_eq!(signer.key_kind(), imported.key_kind);
        let wrapped = wrap_signed(SIMPLE, &signer, test_now()).expect("wrap signs");
        let report = verify(&wrapped, &MockTrustVerifier::trusted(), test_now(), true);
        assert_eq!(report.kind, SmimeKind::DetachedSigned, "{report:?}");
        assert_eq!(report.outcome, SmimeOutcome::Trusted, "{report:?}");
    }

    fn pfx_for(key: &rcgen::KeyPair, email: &str) -> Vec<u8> {
        let cert = signable_cert(key, email);
        build_pfx(&[cert], &[TestKey::Shrouded(pkcs8(key))], PASSWORD)
    }

    #[test]
    fn imports_rsa_p256_and_p384_and_signs() {
        let rsa = rsa_key();
        let imported =
            parse_pkcs12(&pfx_for(&rsa, "alice@example.com"), PASSWORD).expect("RSA PFX parses");
        assert_eq!(imported.key_kind, SigningKeyKind::Rsa);
        assert_eq!(imported.chain.len(), 1);
        assert_signs_and_verifies(&imported);

        let p256 = ec256_key();
        let imported =
            parse_pkcs12(&pfx_for(&p256, "alice@example.com"), PASSWORD).expect("P-256 PFX parses");
        assert_eq!(imported.key_kind, SigningKeyKind::EcP256);
        assert_signs_and_verifies(&imported);

        let p384 = ec384_key();
        let imported =
            parse_pkcs12(&pfx_for(&p384, "alice@example.com"), PASSWORD).expect("P-384 PFX parses");
        assert_eq!(imported.key_kind, SigningKeyKind::EcP384);
        assert_signs_and_verifies(&imported);
    }

    #[test]
    fn chain_includes_intermediate_and_drops_root() {
        let (root_der, root_issuer) = make_root_ca("Test Root");
        let intermediate_key = ec256_key();
        let intermediate_der =
            make_ca_signed_by(&intermediate_key, &root_issuer, "Test Intermediate");
        let intermediate_issuer = ca_issuer(intermediate_key, "Test Intermediate");
        let leaf_key = rsa_key();
        let leaf_der = leaf_signed_by(&leaf_key, &intermediate_issuer, "alice@example.com");

        // Bags in scrambled order: chain building follows links.
        let pfx = build_pfx(
            &[root_der.clone(), leaf_der.clone(), intermediate_der.clone()],
            &[TestKey::Shrouded(pkcs8(&leaf_key))],
            PASSWORD,
        );
        let imported = parse_pkcs12(&pfx, PASSWORD).expect("chained PFX parses");
        assert_eq!(imported.chain, vec![leaf_der, intermediate_der]);
        assert_signs_and_verifies(&imported);
    }

    #[test]
    fn plain_key_bag_is_accepted() {
        let key = ec256_key();
        let cert = signable_cert(&key, "alice@example.com");
        let pfx = build_pfx(&[cert], &[TestKey::Plain(pkcs8(&key))], PASSWORD);
        let imported = parse_pkcs12(&pfx, PASSWORD).expect("plain keyBag parses");
        assert_eq!(imported.key_kind, SigningKeyKind::EcP256);
        assert_signs_and_verifies(&imported);
    }

    #[test]
    fn wrong_password_and_tampered_mac_are_refused() {
        let key = ec256_key();
        let cert = signable_cert(&key, "alice@example.com");
        let pfx = build_pfx(&[cert.clone()], &[TestKey::Shrouded(pkcs8(&key))], PASSWORD);
        assert_eq!(
            parse_pkcs12(&pfx, "wrong-password"),
            Err(Pkcs12Error::WrongPassword)
        );

        let opts = PfxOptions {
            tamper_mac: true,
            ..PfxOptions::default()
        };
        let tampered = build_pfx_with(&[cert], &[TestKey::Shrouded(pkcs8(&key))], PASSWORD, &opts);
        assert_eq!(
            parse_pkcs12(&tampered, PASSWORD),
            Err(Pkcs12Error::WrongPassword)
        );
    }

    #[test]
    fn empty_password_bmp_and_zero_length_conventions_both_parse() {
        let key = ec256_key();
        let cert = signable_cert(&key, "alice@example.com");

        let bmp = build_pfx(&[cert.clone()], &[TestKey::Shrouded(pkcs8(&key))], "");
        assert!(parse_pkcs12(&bmp, "").is_ok(), "BMPString empty password");
        assert_eq!(parse_pkcs12(&bmp, "x"), Err(Pkcs12Error::WrongPassword));

        let opts = PfxOptions {
            mac_zero_length_password: true,
            ..PfxOptions::default()
        };
        let zero = build_pfx_with(&[cert], &[TestKey::Shrouded(pkcs8(&key))], "", &opts);
        assert!(
            parse_pkcs12(&zero, "").is_ok(),
            "zero-length empty password"
        );
    }

    #[test]
    fn garbage_truncated_and_oversized_inputs_are_refused() {
        assert_eq!(
            parse_pkcs12(b"not a pkcs12 file", PASSWORD),
            Err(Pkcs12Error::Malformed)
        );
        assert_eq!(parse_pkcs12(&[], PASSWORD), Err(Pkcs12Error::Malformed));

        let key = ec256_key();
        let pfx = pfx_for(&key, "alice@example.com");
        let truncated = &pfx[..pfx.len() / 2];
        assert_eq!(
            parse_pkcs12(truncated, PASSWORD),
            Err(Pkcs12Error::Malformed)
        );

        let oversized = vec![0u8; MAX_PKCS12_BYTES + 1];
        assert_eq!(
            parse_pkcs12(&oversized, PASSWORD),
            Err(Pkcs12Error::TooLarge)
        );
    }

    #[test]
    fn iteration_counts_over_the_cap_are_refused() {
        let key = ec256_key();
        let cert = signable_cert(&key, "alice@example.com");

        let opts = PfxOptions {
            pbkdf2_iterations_written: 2_000_001,
            ..PfxOptions::default()
        };
        let pfx = build_pfx_with(
            &[cert.clone()],
            &[TestKey::Shrouded(pkcs8(&key))],
            PASSWORD,
            &opts,
        );
        assert_eq!(
            parse_pkcs12(&pfx, PASSWORD),
            Err(Pkcs12Error::TooManyIterations)
        );

        let opts = PfxOptions {
            mac_iterations_written: 2_000_001,
            ..PfxOptions::default()
        };
        let pfx = build_pfx_with(&[cert], &[TestKey::Shrouded(pkcs8(&key))], PASSWORD, &opts);
        assert_eq!(
            parse_pkcs12(&pfx, PASSWORD),
            Err(Pkcs12Error::TooManyIterations)
        );
    }

    #[test]
    fn legacy_pbe_key_bag_is_refused_with_reexport_hint() {
        let key = ec256_key();
        let cert = signable_cert(&key, "alice@example.com");
        let opts = PfxOptions {
            legacy_key_bag: true,
            ..PfxOptions::default()
        };
        let pfx = build_pfx_with(&[cert], &[TestKey::Shrouded(pkcs8(&key))], PASSWORD, &opts);
        let error = parse_pkcs12(&pfx, PASSWORD).expect_err("legacy PBE refused");
        assert_eq!(error, Pkcs12Error::LegacyEncryption);
        assert!(error.to_string().contains("older encryption"), "{error}");
        assert!(error.to_string().contains("AES-256"), "{error}");
    }

    #[test]
    fn key_certificate_mismatch_no_key_and_two_keys_are_refused() {
        let key_a = ec256_key();
        let key_b = ec256_key();
        let cert_a = signable_cert(&key_a, "alice@example.com");

        let mismatched = build_pfx(
            &[cert_a.clone()],
            &[TestKey::Shrouded(pkcs8(&key_b))],
            PASSWORD,
        );
        assert_eq!(
            parse_pkcs12(&mismatched, PASSWORD),
            Err(Pkcs12Error::KeyMismatch)
        );

        let no_key = build_pfx(&[cert_a.clone()], &[], PASSWORD);
        assert_eq!(
            parse_pkcs12(&no_key, PASSWORD),
            Err(Pkcs12Error::NoPrivateKey)
        );

        let two_keys = build_pfx(
            &[cert_a],
            &[
                TestKey::Shrouded(pkcs8(&key_a)),
                TestKey::Shrouded(pkcs8(&key_b)),
            ],
            PASSWORD,
        );
        assert_eq!(
            parse_pkcs12(&two_keys, PASSWORD),
            Err(Pkcs12Error::MultiplePrivateKeys)
        );
    }

    /// Real-file check: point `THREESTRANDS_P12_FIXTURE` at an
    /// OpenSSL 3 `pkcs12 -export` output (AES-256, no `-legacy`)
    /// and `THREESTRANDS_P12_PASSWORD` at its password; the parsed
    /// identity must sign a message the Phase 1 verifier trusts.
    #[test]
    #[ignore = "needs THREESTRANDS_P12_FIXTURE and THREESTRANDS_P12_PASSWORD"]
    fn imports_openssl_fixture_and_signs() {
        let path = std::env::var("THREESTRANDS_P12_FIXTURE")
            .expect("THREESTRANDS_P12_FIXTURE points at a .p12 file");
        let password = std::env::var("THREESTRANDS_P12_PASSWORD").unwrap_or_default();
        let der = std::fs::read(&path).expect("fixture file reads");
        let imported = parse_pkcs12(&der, &password).expect("OpenSSL fixture parses");
        assert!(!imported.chain.is_empty());
        // The fixture certificate's SAN is the operator's choice, so
        // signing (not Phase 1 trust) is what this check can promise.
        let signer = SoftwareSigner::new(imported.chain.clone(), &imported.key_der)
            .expect("software signer builds");
        let wrapped = wrap_signed(SIMPLE, &signer, test_now()).expect("fixture identity signs");
        assert!(wrapped.windows(16).any(|w| w == b"multipart/signed"));
    }
}
