//! A software [`SmimeSigner`] over an imported PKCS#8 private key.
//!
//! Linux has no OS store holding private keys, so a PKCS#12 import
//! (see [`crate::smime::pkcs12`]) keeps the decrypted PKCS#8 key in
//! the secret store and this signer uses it directly: RSA PKCS#1
//! v1.5 + SHA-256, ECDSA P-256 + SHA-256, and ECDSA P-384 + SHA-384,
//! returning CMS-format signature bytes (raw RSA signature; DER
//! `Ecdsa-Sig-Value` for ECDSA). [`signed_data`] re-checks the key
//! kind against the leaf certificate, so a mismatched chain/key
//! pair fails closed there rather than producing rejected mail.

use cms::der::asn1::ObjectIdentifier;
use cms::der::Decode;
use sha2::{Digest, Sha256};

use crate::smime::sign::{SignError, SigningKeyKind, SmimeSigner};

const OID_RSA_ENCRYPTION: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.2.840.113549.1.1.1");
const OID_EC_PUBLIC_KEY: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.2.840.10045.2.1");
const OID_CURVE_P256: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.2.840.10045.3.1.7");
const OID_CURVE_P384: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.3.132.0.34");

const MIN_RSA_BITS: usize = 2048;

enum SoftwareKey {
    Rsa(rsa::PrivateKey),
    EcP256(p256::ecdsa::SigningKey),
    EcP384(p384::ecdsa::SigningKey),
}

/// Signs with a PKCS#8 private key held in memory (the imported
/// Linux identity). The key bytes are parsed once at construction;
/// signing never touches the password or the PKCS#12 file again.
pub struct SoftwareSigner {
    chain: Vec<Vec<u8>>,
    kind: SigningKeyKind,
    key: SoftwareKey,
}

impl SoftwareSigner {
    /// Parses `key_der` (PKCS#8 DER) and pairs it with `chain`
    /// (leaf first, then intermediates, no root). Anything other
    /// than RSA ≥ 2048-bit, EC P-256, or EC P-384 is
    /// [`SignError::UnsupportedKey`].
    pub fn new(chain: Vec<Vec<u8>>, key_der: &[u8]) -> Result<Self, SignError> {
        use rsa::pkcs8::DecodePrivateKey;
        use rsa::traits::PublicKeyParts as _;
        let info = pkcs12::safe_bag::PrivateKeyInfo::from_der(key_der)
            .map_err(|_| SignError::UnsupportedKey)?;
        let (kind, key) = match info.algorithm.oid {
            OID_RSA_ENCRYPTION => {
                let private = rsa::PrivateKey::from_pkcs8_der(key_der)
                    .map_err(|_| SignError::UnsupportedKey)?;
                if private.n().bit_width() < MIN_RSA_BITS as u32 {
                    return Err(SignError::UnsupportedKey);
                }
                (SigningKeyKind::Rsa, SoftwareKey::Rsa(private))
            }
            OID_EC_PUBLIC_KEY => {
                let curve: ObjectIdentifier = info
                    .algorithm
                    .parameters
                    .as_ref()
                    .ok_or(SignError::UnsupportedKey)
                    .and_then(|params| params.decode_as().map_err(|_| SignError::UnsupportedKey))?;
                match curve {
                    OID_CURVE_P256 => {
                        let key =
                            <p256::ecdsa::SigningKey as DecodePrivateKey>::from_pkcs8_der(key_der)
                                .map_err(|_| SignError::UnsupportedKey)?;
                        (SigningKeyKind::EcP256, SoftwareKey::EcP256(key))
                    }
                    OID_CURVE_P384 => {
                        let key =
                            <p384::ecdsa::SigningKey as DecodePrivateKey>::from_pkcs8_der(key_der)
                                .map_err(|_| SignError::UnsupportedKey)?;
                        (SigningKeyKind::EcP384, SoftwareKey::EcP384(key))
                    }
                    _ => return Err(SignError::UnsupportedKey),
                }
            }
            _ => return Err(SignError::UnsupportedKey),
        };
        Ok(Self { chain, kind, key })
    }
}

impl SmimeSigner for SoftwareSigner {
    fn certificate_chain(&self) -> &[Vec<u8>] {
        &self.chain
    }

    fn key_kind(&self) -> SigningKeyKind {
        self.kind
    }

    fn sign(&self, message: &[u8]) -> Result<Vec<u8>, SignError> {
        use rsa::pkcs1v15::Pkcs1v15Sign;
        match &self.key {
            SoftwareKey::Rsa(private) => {
                let hashed = Sha256::digest(message);
                private
                    .sign(Pkcs1v15Sign::new::<Sha256>(), &hashed)
                    .map_err(|_| SignError::Signer("software signer failed"))
            }
            SoftwareKey::EcP256(key) => {
                use p256::ecdsa::signature::Signer as _;
                let signature: p256::ecdsa::Signature = key.sign(message);
                Ok(signature.to_der().as_bytes().to_vec())
            }
            SoftwareKey::EcP384(key) => {
                use p384::ecdsa::signature::Signer as _;
                let signature: p384::ecdsa::Signature = key.sign(message);
                Ok(signature.to_der().as_bytes().to_vec())
            }
        }
    }
}
