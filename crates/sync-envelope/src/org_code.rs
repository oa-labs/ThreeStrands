//! Organization join codes (`TSORG1-`).
//!
//! An organization join code distributes a team's shared Google Desktop OAuth
//! client (Tier 1) and/or a forward-compatible read-only admin-signed channel
//! pointer (Tier 2), while keeping each employee's personal replicated sync
//! group (`TSJOIN1-`) separate.
//!
//! Code text: `TSORG1-` + base64url(no padding) of
//! `canonical_dag_cbor(OrgJoinCode) || first 4 bytes of SHA-256(cbor)`.
//! Like `TSJOIN1-`, this is a persistent cross-version wire format: optional
//! fields omit defaults (`skip_serializing_if`) and unknown fields are ignored
//! within v1 (`no #[serde(deny_unknown_fields)]`).

use base64::Engine;
use serde::{Deserialize, Serialize};
use serde_bytes::ByteBuf;
use sha2::{Digest, Sha256};

use crate::limits::{
    MAX_ORG_CODE_CHARS, MAX_ORG_CREDENTIAL_FIELD_CHARS, MAX_ORG_DOMAINS, MAX_ORG_DOMAIN_CHARS,
    MAX_ORG_NAME_CHARS, MAX_ORG_PROJECT_ID_CHARS, MAX_ORG_SOURCES, MAX_ORG_SOURCE_CONFIG_BYTES,
    MAX_ORG_SOURCE_KIND_BYTES, MAX_ORG_SOURCE_SECRETS_BYTES, MLDSA_PUBLIC_KEY_LEN,
    ORG_MLDSA_VERIFY_KEY_HASH_LEN,
};
use crate::{canonical_dag_cbor, decode_canonical_dag_cbor};

pub const ORG_CODE_PREFIX: &str = "TSORG1-";
pub const ORG_CODE_VERSION: u16 = 1;
pub const ORG_CODE_PREFIX_V2: &str = "TSORG2-";
pub const ORG_CODE_VERSION_V2: u16 = 2;
pub const ORG_ID_LEN: usize = 16;
pub const ORG_VERIFY_KEY_LEN: usize = 32;
pub const ORG_READ_KEY_LEN: usize = 32;

const ORG_MLDSA_VERIFY_KEY_HASH_DOMAIN: &[u8] = b"threestrands/org-channel/mldsa65-key-hash/v2";

/// Every org join code prefix starts with this, followed by the version digit
/// and a hyphen — so `TSORG3-…` is recognized as "newer", not "garbage".
const ORG_CODE_FAMILY: &str = "TSORG";
const CHECKSUM_LEN: usize = 4;

/// Computes the domain-separated SHA-256 hash of an organization channel's
/// ML-DSA-65 verifying key, pinned in `TSORG2-` codes and
/// `OrgManifest::next_mldsa_verify_key_hash`.
pub fn org_mldsa_verify_key_hash(
    mldsa_public: &[u8; MLDSA_PUBLIC_KEY_LEN],
) -> [u8; ORG_MLDSA_VERIFY_KEY_HASH_LEN] {
    let mut hasher = Sha256::new();
    hasher.update(ORG_MLDSA_VERIFY_KEY_HASH_DOMAIN);
    hasher.update(mldsa_public);
    hasher.finalize().into()
}

/// Generates a random 16-byte stable organization identifier.
pub fn generate_org_id() -> [u8; ORG_ID_LEN] {
    let mut id = [0u8; ORG_ID_LEN];
    rand::Rng::fill_bytes(&mut crate::os_rng(), &mut id);
    id
}

/// Inline Google Desktop OAuth client bundled in an organization join code.
/// Deliberately carries no URL fields (`auth_uri`, `token_uri`,
/// `redirect_uris`) so imported credentials cannot redirect OAuth flows.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OrgGoogleOAuth {
    pub client_id: String,
    pub client_secret: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_name: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub domains: Vec<String>,
}

impl std::fmt::Debug for OrgGoogleOAuth {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OrgGoogleOAuth")
            .field("client_id", &self.client_id)
            .field("client_secret", &"<redacted>")
            .field("project_id", &self.project_id)
            .field("display_name", &self.display_name)
            .field("domains", &self.domains)
            .finish()
    }
}

/// One read-only manifest source carried by a Tier-2 [`OrgChannel`].
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OrgSource {
    pub kind: String,
    pub config_json: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub secrets_json: Option<String>,
}

impl std::fmt::Debug for OrgSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OrgSource")
            .field("kind", &self.kind)
            .field("config_json", &self.config_json)
            .field(
                "secrets_json",
                &self.secrets_json.as_ref().map(|_| "<redacted>"),
            )
            .finish()
    }
}

/// Read-only admin-signed channel descriptor (reserved for Tier 2).
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OrgChannel {
    pub verify_key: ByteBuf,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mldsa_verify_key_hash: Option<ByteBuf>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub read_key: Option<ByteBuf>,
    pub sources: Vec<OrgSource>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub poll_interval_secs: Option<u32>,
}

impl std::fmt::Debug for OrgChannel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OrgChannel")
            .field("verify_key", &self.verify_key)
            .field("mldsa_verify_key_hash", &self.mldsa_verify_key_hash)
            .field("read_key", &self.read_key.as_ref().map(|_| "<redacted>"))
            .field("sources", &self.sources)
            .field("poll_interval_secs", &self.poll_interval_secs)
            .finish()
    }
}

impl OrgChannel {
    /// Returns the admin Ed25519 verifying key as a fixed array; validated to
    /// [`ORG_VERIFY_KEY_LEN`] bytes on encode and decode.
    pub fn verify_key(&self) -> [u8; ORG_VERIFY_KEY_LEN] {
        self.verify_key
            .as_slice()
            .try_into()
            .expect("validated at encode/decode")
    }

    /// Returns the pinned ML-DSA-65 verifying-key hash for `TSORG2-` channels.
    pub fn mldsa_verify_key_hash(&self) -> Option<[u8; ORG_MLDSA_VERIFY_KEY_HASH_LEN]> {
        self.mldsa_verify_key_hash
            .as_ref()
            .and_then(|bytes| bytes.as_slice().try_into().ok())
    }

    /// Returns the optional AEAD read key as a fixed array; validated to
    /// [`ORG_READ_KEY_LEN`] bytes on encode and decode.
    pub fn read_key(&self) -> Option<[u8; ORG_READ_KEY_LEN]> {
        self.read_key.as_ref().map(|bytes| {
            bytes
                .as_slice()
                .try_into()
                .expect("validated at encode/decode")
        })
    }
}

/// Decoded contents of a `TSORG1-` organization join code.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OrgJoinCode {
    pub version: u16,
    pub org_id: ByteBuf,
    pub org_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub google_oauth: Option<OrgGoogleOAuth>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channel: Option<OrgChannel>,
}

impl OrgJoinCode {
    /// Returns the organization ID as a fixed array; validated to
    /// [`ORG_ID_LEN`] bytes on encode and decode.
    pub fn org_id(&self) -> [u8; ORG_ID_LEN] {
        self.org_id
            .as_slice()
            .try_into()
            .expect("validated at encode/decode")
    }
}

/// Why a pasted organization join code couldn't be read.
#[derive(thiserror::Error, Debug, Clone, PartialEq, Eq)]
pub enum OrgCodeError {
    #[error("This isn't a ThreeStrands organization join code.")]
    NotAnOrgCode,
    #[error("This organization join code is incomplete or mistyped. Copy it again.")]
    Incomplete,
    #[error("This organization join code was made by a newer version of ThreeStrands. Update this app, then paste it again.")]
    NewerVersion,
    #[error("This organization join code is damaged. Ask your administrator for a new one.")]
    Malformed,
    #[error("This organization join code is longer than any real organization join code.")]
    TooLong,
    #[error("This organization join code exceeds a limit: {0}")]
    LimitExceeded(&'static str),
}

#[derive(Deserialize)]
struct VersionProbe {
    version: u16,
}

pub(crate) fn validate_trimmed_text(
    value: &str,
    max_chars: usize,
    label: &'static str,
) -> Result<(), OrgCodeError> {
    if value.is_empty() || value.trim() != value || value.chars().any(char::is_control) {
        return Err(OrgCodeError::Malformed);
    }
    if value.chars().count() > max_chars {
        return Err(OrgCodeError::LimitExceeded(label));
    }
    Ok(())
}

fn validate_credential_field(value: &str, label: &'static str) -> Result<(), OrgCodeError> {
    if value.is_empty()
        || value.chars().any(char::is_whitespace)
        || value.chars().any(char::is_control)
    {
        return Err(OrgCodeError::Malformed);
    }
    if value.chars().count() > MAX_ORG_CREDENTIAL_FIELD_CHARS {
        return Err(OrgCodeError::LimitExceeded(label));
    }
    Ok(())
}

fn is_valid_domain_hint(domain: &str) -> bool {
    if domain.is_empty() || !domain.is_ascii() || !domain.contains('.') {
        return false;
    }
    domain.split('.').all(|label| {
        !label.is_empty()
            && !label.starts_with('-')
            && !label.ends_with('-')
            && label
                .bytes()
                .all(|b| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'-'))
    })
}

pub(crate) fn validate_google_oauth(oauth: &OrgGoogleOAuth) -> Result<(), OrgCodeError> {
    validate_credential_field(&oauth.client_id, "OAuth client ID")?;
    validate_credential_field(&oauth.client_secret, "OAuth client secret")?;
    if let Some(project_id) = oauth.project_id.as_deref() {
        validate_trimmed_text(project_id, MAX_ORG_PROJECT_ID_CHARS, "project ID")?;
    }
    if let Some(display_name) = oauth.display_name.as_deref() {
        validate_trimmed_text(display_name, MAX_ORG_NAME_CHARS, "OAuth display name")?;
    }
    if oauth.domains.len() > MAX_ORG_DOMAINS {
        return Err(OrgCodeError::LimitExceeded("domain hint count"));
    }
    for domain in &oauth.domains {
        if domain.len() > MAX_ORG_DOMAIN_CHARS {
            return Err(OrgCodeError::LimitExceeded("domain hint"));
        }
        if !is_valid_domain_hint(domain) {
            return Err(OrgCodeError::Malformed);
        }
    }
    Ok(())
}

fn validate_channel(channel: &OrgChannel) -> Result<(), OrgCodeError> {
    if channel.verify_key.len() != ORG_VERIFY_KEY_LEN {
        return Err(OrgCodeError::Malformed);
    }
    if channel
        .read_key
        .as_ref()
        .is_some_and(|key| key.len() != ORG_READ_KEY_LEN)
    {
        return Err(OrgCodeError::Malformed);
    }
    if channel.sources.is_empty() {
        return Err(OrgCodeError::Malformed);
    }
    if channel.sources.len() > MAX_ORG_SOURCES {
        return Err(OrgCodeError::LimitExceeded("source count"));
    }
    for source in &channel.sources {
        if source.kind.is_empty()
            || source.kind.chars().any(char::is_whitespace)
            || source.kind.chars().any(char::is_control)
        {
            return Err(OrgCodeError::Malformed);
        }
        if source.kind.len() > MAX_ORG_SOURCE_KIND_BYTES {
            return Err(OrgCodeError::LimitExceeded("source kind"));
        }
        if source.config_json.len() > MAX_ORG_SOURCE_CONFIG_BYTES {
            return Err(OrgCodeError::LimitExceeded("source config"));
        }
        if source
            .secrets_json
            .as_ref()
            .is_some_and(|secrets| secrets.len() > MAX_ORG_SOURCE_SECRETS_BYTES)
        {
            return Err(OrgCodeError::LimitExceeded("source secrets"));
        }
    }
    if channel.poll_interval_secs == Some(0) {
        return Err(OrgCodeError::Malformed);
    }
    Ok(())
}

fn validate_org_code(code: &OrgJoinCode) -> Result<(), OrgCodeError> {
    match code.version {
        ORG_CODE_VERSION => {
            if code
                .channel
                .as_ref()
                .is_some_and(|ch| ch.mldsa_verify_key_hash.is_some())
            {
                return Err(OrgCodeError::Malformed);
            }
        }
        ORG_CODE_VERSION_V2 => {
            let Some(channel) = code.channel.as_ref() else {
                return Err(OrgCodeError::Malformed);
            };
            if channel
                .mldsa_verify_key_hash
                .as_ref()
                .is_none_or(|hash| hash.len() != ORG_MLDSA_VERIFY_KEY_HASH_LEN)
            {
                return Err(OrgCodeError::Malformed);
            }
        }
        _ => return Err(OrgCodeError::Malformed),
    }
    if code.org_id.len() != ORG_ID_LEN {
        return Err(OrgCodeError::Malformed);
    }
    validate_trimmed_text(&code.org_name, MAX_ORG_NAME_CHARS, "organization name")?;
    if code.google_oauth.is_none() && code.channel.is_none() {
        return Err(OrgCodeError::Malformed);
    }
    if let Some(oauth) = code.google_oauth.as_ref() {
        validate_google_oauth(oauth)?;
    }
    if let Some(channel) = code.channel.as_ref() {
        validate_channel(channel)?;
    }
    Ok(())
}

pub fn encode_org_code(code: &OrgJoinCode) -> Result<String, OrgCodeError> {
    validate_org_code(code)?;
    let prefix = match code.version {
        ORG_CODE_VERSION => ORG_CODE_PREFIX,
        ORG_CODE_VERSION_V2 => ORG_CODE_PREFIX_V2,
        _ => return Err(OrgCodeError::Malformed),
    };
    let mut payload = canonical_dag_cbor(code).map_err(|_| OrgCodeError::Malformed)?;
    let checksum = Sha256::digest(&payload);
    payload.extend_from_slice(&checksum[..CHECKSUM_LEN]);
    let text = format!(
        "{prefix}{}",
        base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(payload)
    );
    if text.len() > MAX_ORG_CODE_CHARS {
        return Err(OrgCodeError::TooLong);
    }
    Ok(text)
}

/// Decodes pasted organization join code text. Whitespace and line breaks
/// anywhere in it (inserted by chat/email clients) are ignored.
pub fn decode_org_code(text: &str) -> Result<OrgJoinCode, OrgCodeError> {
    let compact: String = text.chars().filter(|c| !c.is_whitespace()).collect();
    if compact.len() > MAX_ORG_CODE_CHARS {
        return Err(OrgCodeError::TooLong);
    }
    let (prefix_version, body) = if let Some(body) = compact.strip_prefix(ORG_CODE_PREFIX) {
        (ORG_CODE_VERSION, body)
    } else if let Some(body) = compact.strip_prefix(ORG_CODE_PREFIX_V2) {
        (ORG_CODE_VERSION_V2, body)
    } else {
        let newer = compact
            .strip_prefix(ORG_CODE_FAMILY)
            .and_then(|rest| rest.split_once('-'))
            .is_some_and(|(version, _)| {
                version
                    .parse::<u16>()
                    .is_ok_and(|version| version > ORG_CODE_VERSION_V2)
            });
        return Err(if newer {
            OrgCodeError::NewerVersion
        } else {
            OrgCodeError::NotAnOrgCode
        });
    };
    let payload = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(body)
        .map_err(|_| OrgCodeError::Incomplete)?;
    if payload.len() <= CHECKSUM_LEN {
        return Err(OrgCodeError::Incomplete);
    }
    let (cbor, checksum) = payload.split_at(payload.len() - CHECKSUM_LEN);
    if Sha256::digest(cbor)[..CHECKSUM_LEN] != *checksum {
        return Err(OrgCodeError::Incomplete);
    }
    let probe: VersionProbe =
        decode_canonical_dag_cbor(cbor).map_err(|_| OrgCodeError::Malformed)?;
    if probe.version > ORG_CODE_VERSION_V2 {
        return Err(OrgCodeError::NewerVersion);
    }
    if probe.version != prefix_version {
        return Err(OrgCodeError::Malformed);
    }
    let code: OrgJoinCode = decode_canonical_dag_cbor(cbor).map_err(|_| OrgCodeError::Malformed)?;
    validate_org_code(&code)?;
    Ok(code)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn static_sample() -> OrgJoinCode {
        OrgJoinCode {
            version: ORG_CODE_VERSION,
            org_id: ByteBuf::from(vec![0x42; ORG_ID_LEN]),
            org_name: "Acme Workspace".to_string(),
            google_oauth: Some(OrgGoogleOAuth {
                client_id: "123456-abc.apps.googleusercontent.com".to_string(),
                client_secret: "GOCSPX-example-desktop-secret".to_string(),
                project_id: Some("acme-mail-desktop".to_string()),
                display_name: None,
                domains: vec!["acme.example".to_string()],
            }),
            channel: None,
        }
    }

    fn hybrid_sample() -> OrgJoinCode {
        OrgJoinCode {
            version: ORG_CODE_VERSION,
            org_id: ByteBuf::from(vec![0x99; ORG_ID_LEN]),
            org_name: "Northwind Org".to_string(),
            google_oauth: Some(OrgGoogleOAuth {
                client_id: "987654-xyz.apps.googleusercontent.com".to_string(),
                client_secret: "GOCSPX-hybrid-secret".to_string(),
                project_id: Some("northwind-mail".to_string()),
                display_name: Some("Northwind Mail".to_string()),
                domains: vec![
                    "northwind.example".to_string(),
                    "sub.northwind.example".to_string(),
                ],
            }),
            channel: Some(OrgChannel {
                verify_key: ByteBuf::from(vec![0x11; ORG_VERIFY_KEY_LEN]),
                mldsa_verify_key_hash: None,
                read_key: Some(ByteBuf::from(vec![0x22; ORG_READ_KEY_LEN])),
                sources: vec![
                    OrgSource {
                        kind: "https".to_string(),
                        config_json: r#"{"url":"https://config.northwind.example/org.cbor"}"#
                            .to_string(),
                        secrets_json: Some(r#"{"bearer":"readonly-token"}"#.to_string()),
                    },
                    OrgSource {
                        kind: "s3".to_string(),
                        config_json: r#"{"bucket":"nw-org","prefix":"cfg"}"#.to_string(),
                        secrets_json: None,
                    },
                ],
                poll_interval_secs: Some(3_600),
            }),
        }
    }

    #[test]
    fn round_trips_static_hybrid_and_channel_only_codes_and_ignores_whitespace() {
        for sample in [
            static_sample(),
            hybrid_sample(),
            OrgJoinCode {
                version: ORG_CODE_VERSION,
                org_id: ByteBuf::from(vec![0x77; ORG_ID_LEN]),
                org_name: "Channel Only".to_string(),
                google_oauth: None,
                channel: hybrid_sample().channel,
            },
        ] {
            let encoded = encode_org_code(&sample).unwrap();
            assert!(encoded.starts_with(ORG_CODE_PREFIX));
            assert_eq!(decode_org_code(&encoded).unwrap(), sample);

            // Wrap lines/whitespace just like email or Slack does.
            let wrapped: String = encoded
                .as_bytes()
                .chunks(24)
                .map(|chunk| std::str::from_utf8(chunk).unwrap())
                .collect::<Vec<_>>()
                .join("\n  ");
            assert_eq!(decode_org_code(&wrapped).unwrap(), sample);
        }
    }

    #[test]
    fn unknown_fields_within_v1_decode_cleanly_for_forward_compatibility() {
        #[derive(Serialize)]
        struct FutureOrgOAuth {
            client_id: String,
            client_secret: String,
            future_oauth_field: String,
        }
        #[derive(Serialize)]
        struct FutureOrgChannel {
            verify_key: ByteBuf,
            sources: Vec<OrgSource>,
            future_channel_field: u64,
        }
        #[derive(Serialize)]
        struct FutureOrgJoinCode {
            version: u16,
            org_id: ByteBuf,
            org_name: String,
            google_oauth: Option<FutureOrgOAuth>,
            channel: Option<FutureOrgChannel>,
            future_top_level_field: String,
        }

        let future = FutureOrgJoinCode {
            version: ORG_CODE_VERSION,
            org_id: ByteBuf::from(vec![0x55; ORG_ID_LEN]),
            org_name: "Future Org".to_string(),
            google_oauth: Some(FutureOrgOAuth {
                client_id: "123.apps.googleusercontent.com".to_string(),
                client_secret: "GOCSPX-future".to_string(),
                future_oauth_field: "ignored".to_string(),
            }),
            channel: Some(FutureOrgChannel {
                verify_key: ByteBuf::from(vec![0x33; ORG_VERIFY_KEY_LEN]),
                sources: vec![OrgSource {
                    kind: "https".to_string(),
                    config_json: r#"{"url":"https://org.example/manifest"}"#.to_string(),
                    secrets_json: None,
                }],
                future_channel_field: 7,
            }),
            future_top_level_field: "extra".to_string(),
        };

        let cbor = canonical_dag_cbor(&future).unwrap();
        let checksum = Sha256::digest(&cbor);
        let mut payload = cbor;
        payload.extend_from_slice(&checksum[..CHECKSUM_LEN]);
        let encoded = format!(
            "{ORG_CODE_PREFIX}{}",
            base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(payload)
        );

        let decoded = decode_org_code(&encoded).unwrap();
        assert_eq!(decoded.org_name, "Future Org");
        assert_eq!(
            decoded.google_oauth.as_ref().unwrap().client_id,
            "123.apps.googleusercontent.com"
        );
        assert_eq!(
            decoded.channel.as_ref().unwrap().verify_key(),
            [0x33; ORG_VERIFY_KEY_LEN]
        );
    }

    #[test]
    fn recognizes_newer_versions_other_codes_and_corruption() {
        assert_eq!(
            decode_org_code("not a code"),
            Err(OrgCodeError::NotAnOrgCode)
        );
        assert_eq!(
            decode_org_code("TSJOIN1-abcdef"),
            Err(OrgCodeError::NotAnOrgCode)
        );
        assert_eq!(
            decode_org_code("TSORG3-abcdef"),
            Err(OrgCodeError::NewerVersion)
        );

        // Inner version 3 behind TSORG1- prefix also triggers NewerVersion.
        #[derive(Serialize)]
        struct V3 {
            version: u16,
        }
        let cbor = canonical_dag_cbor(&V3 { version: 3 }).unwrap();
        let checksum = Sha256::digest(&cbor);
        let mut payload = cbor;
        payload.extend_from_slice(&checksum[..CHECKSUM_LEN]);
        let v3_code = format!(
            "{ORG_CODE_PREFIX}{}",
            base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(payload)
        );
        assert_eq!(decode_org_code(&v3_code), Err(OrgCodeError::NewerVersion));

        // Prefix/inner version mismatch is refused as Malformed.
        let v1_bytes = canonical_dag_cbor(&static_sample()).unwrap();
        let v1_checksum = Sha256::digest(&v1_bytes);
        let mut v1_payload = v1_bytes;
        v1_payload.extend_from_slice(&v1_checksum[..CHECKSUM_LEN]);
        let smuggled_v1 = format!(
            "{ORG_CODE_PREFIX_V2}{}",
            base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(v1_payload)
        );
        assert_eq!(decode_org_code(&smuggled_v1), Err(OrgCodeError::Malformed));

        let encoded = encode_org_code(&static_sample()).unwrap();
        assert_eq!(
            decode_org_code(&encoded[..encoded.len() - 3]),
            Err(OrgCodeError::Incomplete)
        );
        let mut flipped = encoded.into_bytes();
        let last = flipped.len() - 1;
        flipped[last] = if flipped[last] == b'A' { b'B' } else { b'A' };
        let flipped = String::from_utf8(flipped).unwrap();
        assert_eq!(decode_org_code(&flipped), Err(OrgCodeError::Incomplete));
    }

    #[test]
    fn rejects_invalid_contents_even_with_valid_checksum() {
        let mut bad = static_sample();
        bad.google_oauth = None;
        bad.channel = None;
        assert_eq!(encode_org_code(&bad), Err(OrgCodeError::Malformed));

        let mut bad_id = static_sample();
        bad_id.org_id = ByteBuf::from(vec![0x01; 8]);
        assert_eq!(encode_org_code(&bad_id), Err(OrgCodeError::Malformed));

        let mut bad_secret = static_sample();
        bad_secret.google_oauth.as_mut().unwrap().client_secret = "has space".to_string();
        assert_eq!(encode_org_code(&bad_secret), Err(OrgCodeError::Malformed));

        let mut bad_domain = static_sample();
        bad_domain.google_oauth.as_mut().unwrap().domains = vec!["Acme.COM".to_string()];
        assert_eq!(encode_org_code(&bad_domain), Err(OrgCodeError::Malformed));

        let mut bad_channel = hybrid_sample();
        bad_channel.channel.as_mut().unwrap().verify_key = ByteBuf::from(vec![0x11; 16]);
        assert_eq!(encode_org_code(&bad_channel), Err(OrgCodeError::Malformed));

        let mut empty_sources = hybrid_sample();
        empty_sources.channel.as_mut().unwrap().sources.clear();
        assert_eq!(
            encode_org_code(&empty_sources),
            Err(OrgCodeError::Malformed)
        );
    }

    #[test]
    fn enforces_limits_below_at_and_above() {
        let mut at_name_limit = static_sample();
        at_name_limit.org_name = "a".repeat(MAX_ORG_NAME_CHARS);
        assert!(encode_org_code(&at_name_limit).is_ok());

        let mut over_name_limit = static_sample();
        over_name_limit.org_name = "a".repeat(MAX_ORG_NAME_CHARS + 1);
        assert_eq!(
            encode_org_code(&over_name_limit),
            Err(OrgCodeError::LimitExceeded("organization name"))
        );

        let mut at_domains = static_sample();
        at_domains.google_oauth.as_mut().unwrap().domains = (0..MAX_ORG_DOMAINS)
            .map(|i| format!("org{i}.example"))
            .collect();
        assert!(encode_org_code(&at_domains).is_ok());

        let mut over_domains = static_sample();
        over_domains.google_oauth.as_mut().unwrap().domains = (0..=MAX_ORG_DOMAINS)
            .map(|i| format!("org{i}.example"))
            .collect();
        assert_eq!(
            encode_org_code(&over_domains),
            Err(OrgCodeError::LimitExceeded("domain hint count"))
        );

        let mut at_config = hybrid_sample();
        at_config.channel.as_mut().unwrap().sources[0].config_json =
            "x".repeat(MAX_ORG_SOURCE_CONFIG_BYTES);
        assert!(encode_org_code(&at_config).is_ok());

        let mut over_config = hybrid_sample();
        over_config.channel.as_mut().unwrap().sources[0].config_json =
            "x".repeat(MAX_ORG_SOURCE_CONFIG_BYTES + 1);
        assert_eq!(
            encode_org_code(&over_config),
            Err(OrgCodeError::LimitExceeded("source config"))
        );

        let mut over_sources = hybrid_sample();
        let src = over_sources.channel.as_ref().unwrap().sources[1].clone();
        over_sources.channel.as_mut().unwrap().sources = vec![src; MAX_ORG_SOURCES + 1];
        assert_eq!(
            encode_org_code(&over_sources),
            Err(OrgCodeError::LimitExceeded("source count"))
        );

        let too_long_text = format!("{ORG_CODE_PREFIX}{}", "A".repeat(MAX_ORG_CODE_CHARS));
        assert_eq!(decode_org_code(&too_long_text), Err(OrgCodeError::TooLong));
    }

    #[test]
    fn round_trips_v2_hybrid_code_and_rejects_mismatched_hash_presence() {
        let mut v2 = hybrid_sample();
        v2.version = ORG_CODE_VERSION_V2;
        v2.channel.as_mut().unwrap().mldsa_verify_key_hash =
            Some(ByteBuf::from(vec![0xab; ORG_MLDSA_VERIFY_KEY_HASH_LEN]));
        let encoded = encode_org_code(&v2).unwrap();
        assert!(encoded.starts_with(ORG_CODE_PREFIX_V2));
        let decoded = decode_org_code(&encoded).unwrap();
        assert_eq!(decoded, v2);
        assert_eq!(
            decoded.channel.as_ref().unwrap().mldsa_verify_key_hash(),
            Some([0xab; ORG_MLDSA_VERIFY_KEY_HASH_LEN])
        );

        // v2 without channel or without mldsa_verify_key_hash is malformed.
        let mut v2_no_ch = static_sample();
        v2_no_ch.version = ORG_CODE_VERSION_V2;
        assert_eq!(encode_org_code(&v2_no_ch), Err(OrgCodeError::Malformed));

        let mut v2_no_hash = v2.clone();
        v2_no_hash.channel.as_mut().unwrap().mldsa_verify_key_hash = None;
        assert_eq!(encode_org_code(&v2_no_hash), Err(OrgCodeError::Malformed));

        let mut v2_short_hash = v2.clone();
        v2_short_hash
            .channel
            .as_mut()
            .unwrap()
            .mldsa_verify_key_hash =
            Some(ByteBuf::from(vec![0xab; ORG_MLDSA_VERIFY_KEY_HASH_LEN - 1]));
        assert_eq!(
            encode_org_code(&v2_short_hash),
            Err(OrgCodeError::Malformed)
        );

        // v1 must not carry mldsa_verify_key_hash.
        let mut v1_with_hash = hybrid_sample();
        v1_with_hash.channel.as_mut().unwrap().mldsa_verify_key_hash =
            Some(ByteBuf::from(vec![0xab; ORG_MLDSA_VERIFY_KEY_HASH_LEN]));
        assert_eq!(encode_org_code(&v1_with_hash), Err(OrgCodeError::Malformed));
    }

    #[test]
    fn debug_output_redacts_secrets_and_read_key() {
        let formatted = format!("{:?}", hybrid_sample());
        assert!(!formatted.contains("GOCSPX-hybrid-secret"));
        assert!(!formatted.contains("readonly-token"));
        assert!(!formatted.contains("[34, 34"));
        assert!(formatted.contains("<redacted>"));
        assert!(formatted.contains("northwind.example"));
    }
}
