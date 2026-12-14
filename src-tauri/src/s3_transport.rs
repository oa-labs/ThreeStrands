//! A user-configured S3-compatible object storage transport adapter (AWS
//! S3, Cloudflare R2, Backblaze B2, Wasabi, MinIO, ...). Nothing here
//! branches on a provider name: presets that fill in an endpoint and
//! region live in the Settings UI only.
//!
//! Requests use SigV4 authorization headers and the app's own `reqwest`
//! client, so this adapter keeps the same
//! origin validation, no-redirect policy, and typed error mapping as the
//! IPFS RPC adapter.
//!
//! Object layout beneath the configured bucket and optional prefix mirrors
//! the sync folder's corpus exactly, so a user can copy a folder corpus
//! into a bucket (or back) with ordinary tools and either adapter reads it:
//!
//! ```text
//! <prefix>/threestrands-sync/objects/<cid[..2]>/<cid>.block
//! <prefix>/threestrands-sync/heads/<hex device id>.head
//! ```
//!
//! Unlike the folder adapter this never writes a `format-v1` marker: an
//! object store has no directory to mark, and the folder adapter creates
//! its own marker when it opens a copied corpus.

use crate::transport_validation::sanitize_cid;
use std::time::Duration;

use async_trait::async_trait;
use base64::Engine;
use md5::{Digest, Md5};
use rand::Rng;
use rusty_s3::{S3Action, UrlStyle};
use serde::{Deserialize, Serialize};
use threestrands_sync_envelope::os_rng;

use threestrands_sync_envelope::{
    compute_cid, decode_signed_head, encode_signed_head, DeviceId, SignedDeviceHead,
};
use threestrands_sync_transport::{
    Cid, HeadLocator, ObjectLocator, ScanPage, SyncTransport, TransportCapabilities,
    TransportError, TransportHealth, TransportInstanceId,
};

use crate::endpoint_origin::{is_loopback_host, EndpointOrigin};
use crate::transport_limits::{read_capped, read_error_body, MAX_OBJECT_BYTES};

mod listing;
mod signing;

const CORPUS_DIR_NAME: &str = "threestrands-sync";
const SCAN_PAGE_SIZE: usize = 500;
const REQUEST_TIMEOUT: Duration = Duration::from_secs(60);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const MAX_PREFIX_CHARS: usize = 256;
const MAX_REGION_CHARS: usize = 64;
const MAX_ACCESS_KEY_CHARS: usize = 256;
const MAX_SECRET_CHARS: usize = 1024;
const MAX_SESSION_TOKEN_CHARS: usize = 8192;
/// Bounds how much of a provider's error message is surfaced, so a verbose
/// server can't flood Settings or the transport's `last_error`.
const MAX_ERROR_MESSAGE_CHARS: usize = 300;
/// Largest `ListObjectsV2` page read into memory. A compliant page holds
/// at most 1,000 keys (1,024 bytes each, URL-encoded in the XML), so 8 MiB
/// is generous headroom that still bounds a hostile endpoint: the body is
/// streamed against this cap before any XML is parsed.
const MAX_LIST_RESPONSE_BYTES: u64 = 8 * 1024 * 1024;
const MAX_S3_KEY_BYTES: usize = 1024;
const MAX_CORPUS_LIST_KEY_BYTES: usize = 32 * 1024 * 1024;
/// Largest `GetBucketVersioning` reply read. The real document is one
/// status element; anything bigger is not a versioning answer.
const MAX_VERSIONING_RESPONSE_BYTES: u64 = 64 * 1024;
/// Bounds the aggregate work of [`S3Transport::list_all_corpus_keys`]: a
/// server that always claims truncation must not keep the app fetching
/// pages and accumulating keys forever. The page cap binds for trickle
/// listings (one advancing key per page); the key cap binds first for
/// full pages and keeps the accumulated list's memory bounded.
const MAX_CORPUS_LIST_PAGES: usize = 1024;
const MAX_CORPUS_LIST_KEYS: usize = 256 * 1024;
/// Largest file a share link can upload, in one signed `PUT`. Separate
/// from `MAX_OBJECT_BYTES`, which also bounds sync reads and stays at
/// 8 MiB. 25 MiB covers the largest mail attachment the parser keeps
/// and the largest note attachment; anything bigger would need
/// multipart upload.
pub(crate) const MAX_SHARED_OBJECT_BYTES: u64 = 25 * 1024 * 1024;
/// Longest expiry SigV4 presigning allows: seven days.
pub(crate) const MAX_PRESIGN_EXPIRY_SECONDS: u64 = 604_800;
const SHARE_CACHE_CONTROL: &str = "private, no-store";
const PRIVACY_CHECK_FILENAME: &str = "threestrands-privacy-check.txt";
const PRIVACY_CHECK_EXPIRY_SECONDS: u64 = 300;
pub(crate) const SESSION_TOKEN_SHARE_MESSAGE: &str =
    "Share links need a long-lived access key. This destination uses temporary \
     credentials with a session token, whose links would stop working when the \
     session ends. Use a long-lived access key instead.";

// ================================ Configuration ==============================

/// The non-secret, persisted configuration for one S3 connector — what
/// `sync_transports.config_json` holds for `kind='s3'`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct S3Config {
    pub endpoint: String,
    pub region: String,
    pub bucket: String,
    #[serde(default)]
    pub prefix: String,
    #[serde(default)]
    pub path_style: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

impl S3Config {
    /// `bucket/prefix` as shown to the user — never a credential.
    pub fn display_location(&self) -> String {
        let prefix = self.prefix.trim_matches('/');
        if prefix.is_empty() {
            format!("{} · {}", self.endpoint.trim_end_matches('/'), self.bucket)
        } else {
            format!(
                "{} · {}/{}",
                self.endpoint.trim_end_matches('/'),
                self.bucket,
                prefix
            )
        }
    }
}

/// The secret half of an S3 connector. Lives only in the OS keychain; its
/// `Debug` output is redacted so it can't leak through a stray `{:?}`.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct S3Credentials {
    pub access_key_id: String,
    pub secret_access_key: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_token: Option<String>,
}

impl S3Credentials {
    /// Whether these credentials carry a session token (temporary
    /// credentials). Share links refuse them: a link signed with them
    /// stops working when the session ends.
    pub(crate) fn has_session_token(&self) -> bool {
        self.session_token
            .as_deref()
            .map(str::trim)
            .is_some_and(|token| !token.is_empty())
    }
}

impl std::fmt::Debug for S3Credentials {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("S3Credentials")
            .field("access_key_id", &"<redacted>")
            .field("secret_access_key", &"<redacted>")
            .field(
                "session_token",
                &self.session_token.as_ref().map(|_| "<redacted>"),
            )
            .finish()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct ValidatedConfig {
    origin: EndpointOrigin,
    region: String,
    bucket: String,
    /// Normalized: no leading or trailing slash; empty when unset.
    prefix: String,
    path_style: bool,
}

fn validate_config(config: &S3Config) -> Result<ValidatedConfig, String> {
    let origin = EndpointOrigin::parse(&config.endpoint, "Endpoint URL")?;
    let region = validate_region(&config.region)?;
    let bucket = validate_bucket(&config.bucket)?;
    let prefix = validate_prefix(&config.prefix)?;
    let host_is_address = is_loopback_host(&origin.host)
        || origin
            .host
            .trim_start_matches('[')
            .trim_end_matches(']')
            .parse::<std::net::IpAddr>()
            .is_ok();
    if !config.path_style && host_is_address {
        return Err(
            "Use path-style addressing for an IP address or localhost endpoint".to_string(),
        );
    }
    Ok(ValidatedConfig {
        origin,
        region,
        bucket,
        prefix,
        path_style: config.path_style,
    })
}

fn validate_region(region: &str) -> Result<String, String> {
    let region = region.trim();
    if region.is_empty() {
        return Err("Region is required (use \"auto\" if your provider says so)".to_string());
    }
    if region.len() > MAX_REGION_CHARS
        || !region
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return Err(
            "Region may contain only letters, digits, hyphens, and underscores".to_string(),
        );
    }
    Ok(region.to_string())
}

/// The S3 bucket naming rules: 3–63 characters of lowercase letters,
/// digits, dots, and hyphens, beginning and ending with a letter or digit,
/// with no consecutive dots, and not shaped like an IPv4 address.
fn validate_bucket(bucket: &str) -> Result<String, String> {
    let bucket = bucket.trim();
    let valid_chars = bucket
        .chars()
        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '.' || c == '-');
    let valid_ends = bucket
        .chars()
        .next()
        .is_some_and(|c| c.is_ascii_alphanumeric())
        && bucket
            .chars()
            .last()
            .is_some_and(|c| c.is_ascii_alphanumeric());
    if !(3..=63).contains(&bucket.len()) || !valid_chars || !valid_ends || bucket.contains("..") {
        return Err(
            "Bucket names are 3–63 lowercase letters, digits, dots, or hyphens, starting and ending with a letter or digit"
                .to_string(),
        );
    }
    if bucket.parse::<std::net::Ipv4Addr>().is_ok() {
        return Err("A bucket name can't be an IP address".to_string());
    }
    Ok(bucket.to_string())
}

/// An optional folder inside the bucket: slash-separated segments of
/// letters, digits, `.`, `_`, and `-`. Refuses anything that could climb
/// out of the configured prefix or collide with another key's meaning.
fn validate_prefix(prefix: &str) -> Result<String, String> {
    let trimmed = prefix.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        return Ok(String::new());
    }
    if trimmed.len() > MAX_PREFIX_CHARS {
        return Err(format!(
            "Folder prefix must be at most {MAX_PREFIX_CHARS} characters"
        ));
    }
    if trimmed.starts_with('/') {
        return Err("Folder prefix must not start with a slash".to_string());
    }
    for segment in trimmed.split('/') {
        if segment.is_empty() {
            return Err("Folder prefix must not contain empty segments (\"//\")".to_string());
        }
        if segment == "." || segment == ".." {
            return Err("Folder prefix must not contain \".\" or \"..\" segments".to_string());
        }
        if !segment
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '_' || c == '-')
        {
            return Err(
                "Folder prefix may contain only letters, digits, \".\", \"_\", \"-\", and \"/\""
                    .to_string(),
            );
        }
    }
    Ok(trimmed.to_string())
}

fn validate_credentials(credentials: &S3Credentials) -> Result<rusty_s3::Credentials, String> {
    let key = credentials.access_key_id.trim();
    let secret = credentials.secret_access_key.trim();
    let token = credentials
        .session_token
        .as_deref()
        .map(str::trim)
        .filter(|token| !token.is_empty());
    let printable = |value: &str| value.chars().all(|c| c.is_ascii_graphic());
    if key.is_empty()
        || key.len() > MAX_ACCESS_KEY_CHARS
        || !printable(key)
        || key.contains(['/', ','])
    {
        return Err(
            "Access key ID is missing or contains characters an access key never has".to_string(),
        );
    }
    if secret.is_empty() || secret.len() > MAX_SECRET_CHARS || !printable(secret) {
        return Err(
            "Secret access key is missing or contains spaces or control characters".to_string(),
        );
    }
    if let Some(token) = token {
        if token.len() > MAX_SESSION_TOKEN_CHARS || !printable(token) {
            return Err("Session token contains spaces or control characters".to_string());
        }
        return Ok(rusty_s3::Credentials::new_with_token(key, secret, token));
    }
    Ok(rusty_s3::Credentials::new(key, secret))
}

/// `Content-Disposition: attachment` for a download under its original
/// name, following RFC 6266 and RFC 8187. The name goes through
/// `normalize_filename` first, so CR, LF, and other controls can never
/// reach the header. The quoted ASCII fallback replaces every non-ASCII
/// character, quote, backslash, and control with `_`; the extended
/// `filename*` carries the name percent-encoded UTF-8.
pub(crate) fn content_disposition(filename: &str) -> String {
    let normalized = crate::attachment_security::normalize_filename(filename);
    let mut fallback = String::with_capacity(normalized.len());
    for character in normalized.chars() {
        if character.is_ascii()
            && !character.is_ascii_control()
            && character != '"'
            && character != '\\'
        {
            fallback.push(character);
        } else {
            fallback.push('_');
        }
    }
    let fallback = if fallback.is_empty() {
        "attachment".to_string()
    } else {
        fallback
    };
    let mut encoded = String::new();
    for byte in normalized.bytes() {
        if is_attr_char(byte) {
            encoded.push(byte as char);
        } else {
            encoded.push_str(&format!("%{byte:02X}"));
        }
    }
    format!(r#"attachment; filename="{fallback}"; filename*=UTF-8''{encoded}"#)
}

/// RFC 8187 `attr-char`: the characters allowed unencoded in `filename*`.
fn is_attr_char(byte: u8) -> bool {
    byte.is_ascii_alphanumeric()
        || matches!(
            byte,
            b'!' | b'#' | b'$' | b'&' | b'+' | b'-' | b'.' | b'^' | b'_' | b'`' | b'|' | b'~'
        )
}

/// Where a share link's download name comes from, as the privacy check
/// found for a destination.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LinkDownloadName {
    /// The provider serves the stored `Content-Disposition` unchanged, so
    /// links leave the name out and stay short.
    Stored,
    /// Links repeat the name as a `response-content-disposition`
    /// override. The default whenever the provider's behavior is unknown.
    InLink,
}

impl LinkDownloadName {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Stored => "stored",
            Self::InLink => "in_link",
        }
    }

    pub(crate) fn parse(value: &str) -> Option<Self> {
        match value {
            "stored" => Some(Self::Stored),
            "in_link" => Some(Self::InLink),
            _ => None,
        }
    }
}

/// Which step of the share privacy check failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PrivacyCheckStep {
    Upload,
    UnsignedEndpoint,
    UnsignedPublicUrl,
    PresignedGet,
    ContentDisposition,
    DeleteTestObject,
}

impl PrivacyCheckStep {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Upload => "uploading the privacy-check test file",
            Self::UnsignedEndpoint => {
                "checking that the test file is not public at the storage endpoint"
            }
            Self::UnsignedPublicUrl => {
                "checking that the test file is not public at its public address"
            }
            Self::PresignedGet => "downloading the test file through a signed link",
            Self::ContentDisposition => {
                "checking that a signed link downloads the file as an attachment"
            }
            Self::DeleteTestObject => "deleting the privacy-check test file",
        }
    }
}

/// A failed privacy check, naming the step. Messages never carry the
/// secret key, a signature, or a session token.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PrivacyCheckFailure {
    pub step: PrivacyCheckStep,
    pub message: String,
}

impl PrivacyCheckFailure {
    fn new(step: PrivacyCheckStep, message: String) -> Self {
        Self { step, message }
    }
}

impl std::fmt::Display for PrivacyCheckFailure {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            formatter,
            "Privacy check failed while {}: {}",
            self.step.label(),
            self.message
        )
    }
}

impl std::error::Error for PrivacyCheckFailure {}

// ================================ Error mapping ==============================

/// Extracts the text of the first `<tag>…</tag>` element. S3 error bodies
/// are small, flat documents; only `Code` and `Message` are ever read, so
/// echoed request details (`StringToSign`, `CanonicalRequest`, the access
/// key id) in a verbose error never reach the user.
fn xml_element<'a>(body: &'a str, tag: &str) -> Option<&'a str> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let start = body.find(&open)? + open.len();
    let end = start + body[start..].find(&close)?;
    Some(body[start..end].trim())
}

fn provider_message(status: reqwest::StatusCode, body: &str) -> String {
    let code = xml_element(body, "Code");
    let message = xml_element(body, "Message");
    let text = match (code, message) {
        (Some(code), Some(message)) if !message.is_empty() => format!("{code}: {message}"),
        (Some(code), _) => code.to_string(),
        _ => format!("HTTP {status}"),
    };
    text.chars().take(MAX_ERROR_MESSAGE_CHARS).collect()
}

/// Maps a non-success S3 response to a typed transport error.
fn map_status_error(status: reqwest::StatusCode, body: &str) -> TransportError {
    let code = xml_element(body, "Code").unwrap_or_default();
    let message = provider_message(status, body);
    match code {
        "RequestTimeTooSkewed" => {
            return TransportError::Authentication(
                "This device's clock differs too much from the storage server's. Check the system date and time."
                    .to_string(),
            )
        }
        "InvalidAccessKeyId" | "SignatureDoesNotMatch" | "AccessDenied" | "ExpiredToken" | "InvalidToken"
        | "TokenRefreshRequired" => return TransportError::Authentication(message),
        "SlowDown" | "ServiceUnavailable" => return TransportError::Quota(message),
        "NoSuchBucket" => return TransportError::Permanent(format!("The bucket does not exist ({message})")),
        _ => {}
    }
    match status.as_u16() {
        300..=399 => TransportError::Permanent(
            "The storage endpoint redirected the request; redirects are never followed. Check the region and path-style setting."
                .to_string(),
        ),
        401 | 403 => TransportError::Authentication(message),
        429 => TransportError::Quota(message),
        500..=599 => TransportError::Transient(message),
        _ => TransportError::Permanent(message),
    }
}

/// Every reqwest failure that reaches here is network-level (timeout,
/// refused or reset connection, truncated body). Strip the URL to keep
/// private endpoint and object paths out of errors.
fn map_reqwest_error(error: reqwest::Error) -> TransportError {
    TransportError::Transient(error.without_url().to_string())
}

fn is_not_found(status: reqwest::StatusCode, body: &str) -> bool {
    status == reqwest::StatusCode::NOT_FOUND
        || matches!(xml_element(body, "Code"), Some("NoSuchKey" | "NotFound"))
}

// ================================= Transport =================================

/// What "Test Connection" reports before the user saves a connector, so a
/// missing permission is explained up front instead of surfacing later as
/// a stuck enrollment.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct S3ProbeReport {
    /// Whether the endpoint answered at all (any HTTP response).
    pub reachable: bool,
    pub can_list: bool,
    pub can_write: bool,
    pub can_read: bool,
    pub can_delete: bool,
    /// `Some(true)` when bucket versioning is enabled — deleted and
    /// replaced objects then keep old versions until lifecycle rules remove
    /// them. `None` when the key may not read the versioning setting.
    pub versioning_enabled: Option<bool>,
    /// The first failure, in plain language, if any check failed.
    pub error: Option<String>,
}

pub struct S3Transport {
    instance_id: TransportInstanceId,
    bucket: rusty_s3::Bucket,
    credentials: rusty_s3::Credentials,
    /// `<prefix>/threestrands-sync` (or just `threestrands-sync`), with no
    /// trailing slash. Every key this adapter touches starts with it.
    root: String,
    client: reqwest::Client,
}

/// A publishing destination has its own credentials and a dedicated folder.
/// It can only write or delete one generated note page at a time.
pub(crate) struct S3PublicationTransport {
    s3: S3Transport,
    prefix: String,
}

impl S3PublicationTransport {
    pub(crate) fn validate_destination(config: &mut S3Config) -> Result<(), String> {
        let validated = validate_config(config)?;
        if !validated.origin.base_url().starts_with("https://") {
            return Err("The publishing endpoint must use HTTPS.".into());
        }
        if validated.prefix.is_empty()
            || validated
                .prefix
                .split('/')
                .any(|part| part == CORPUS_DIR_NAME)
        {
            return Err("Choose a dedicated publishing folder outside any sync folder.".into());
        }
        config.endpoint = validated.origin.base_url();
        config.bucket = validated.bucket;
        config.region = validated.region;
        config.prefix = validated.prefix;
        config.label = None;
        Ok(())
    }

    pub(crate) fn new(
        config: &S3Config,
        credentials: &S3Credentials,
    ) -> Result<Self, TransportError> {
        let mut config = config.clone();
        Self::validate_destination(&mut config).map_err(TransportError::Permanent)?;
        Ok(Self {
            prefix: config.prefix.clone(),
            s3: S3Transport::new("note-publishing", &config, credentials)?,
        })
    }

    /// A transport against a local fake S3 server, whose HTTP loopback
    /// endpoint the production constructor refuses. Lets other modules'
    /// tests drive sharing against the fake server.
    #[cfg(test)]
    pub(crate) fn for_test(
        config: &S3Config,
        credentials: &S3Credentials,
    ) -> Result<Self, TransportError> {
        Ok(Self {
            prefix: config.prefix.trim_matches('/').to_string(),
            s3: S3Transport::new("note-publishing", config, credentials)?,
        })
    }

    fn key(&self, page_id: uuid::Uuid) -> String {
        format!("{}/{page_id}.html", self.prefix)
    }

    pub(crate) async fn publish(
        &self,
        page_id: uuid::Uuid,
        html: &[u8],
    ) -> Result<(), TransportError> {
        self.s3
            .put_storage_object(
                &self.key(page_id),
                html,
                "text/html; charset=utf-8",
                Some("no-store"),
                None,
                MAX_OBJECT_BYTES,
            )
            .await
    }

    pub(crate) async fn unpublish(&self, page_id: uuid::Uuid) -> Result<(), TransportError> {
        self.s3.delete_key(&self.key(page_id)).await
    }

    /// Sibling of the publishing prefix: `<prefix>-shared-files`. A
    /// sibling, not a subfolder, because published notes live under a
    /// publicly readable prefix — a shared file there could be fetched
    /// at its permanent address with the signature stripped off.
    pub(crate) fn shared_prefix(&self) -> String {
        format!("{}-shared-files", self.prefix)
    }

    /// The object key for one shared file: a random UUID with no file
    /// name or extension, so the URL reveals nothing about the file.
    pub(crate) fn shared_key(&self, id: uuid::Uuid) -> String {
        format!("{}/{id}", self.shared_prefix())
    }

    /// Whether this destination's credentials carry a session token.
    pub(crate) fn has_session_token(&self) -> bool {
        self.s3.has_session_token()
    }

    fn refuse_session_token(&self) -> Result<(), TransportError> {
        if self.has_session_token() {
            return Err(TransportError::Authentication(
                SESSION_TOKEN_SHARE_MESSAGE.to_string(),
            ));
        }
        Ok(())
    }

    /// Accepts only keys this destination's shared-files folder owns:
    /// `<prefix>-shared-files/<uuid>` with nothing after the UUID.
    fn validate_shared_key(&self, key: &str) -> Result<(), TransportError> {
        let invalid = || TransportError::Permanent("Invalid shared-file key".to_string());
        let rest = key
            .strip_prefix(&format!("{}/", self.shared_prefix()))
            .ok_or_else(invalid)?;
        uuid::Uuid::parse_str(rest).map_err(|_| invalid())?;
        Ok(())
    }

    /// Uploads one file to the shared-files folder in a single signed
    /// `PUT` and returns its object key. The file name travels only in
    /// the signed `Content-Disposition` header.
    pub(crate) async fn upload_shared(
        &self,
        id: uuid::Uuid,
        bytes: &[u8],
        filename: &str,
    ) -> Result<String, TransportError> {
        let key = self.shared_key(id);
        self.upload_shared_key(&key, bytes, filename).await?;
        Ok(key)
    }

    async fn upload_shared_key(
        &self,
        key: &str,
        bytes: &[u8],
        filename: &str,
    ) -> Result<(), TransportError> {
        self.validate_shared_key(key)?;
        self.refuse_session_token()?;
        let disposition = content_disposition(filename);
        self.s3
            .put_storage_object(
                key,
                bytes,
                "application/octet-stream",
                Some(SHARE_CACHE_CONTROL),
                Some(&disposition),
                MAX_SHARED_OBJECT_BYTES,
            )
            .await
    }

    /// Deletes one shared file. Deleting an absent key succeeds.
    pub(crate) async fn delete_shared(&self, key: &str) -> Result<(), TransportError> {
        self.validate_shared_key(key)?;
        self.s3.delete_key(key).await
    }

    /// A presigned `GET` for one shared file. With
    /// [`LinkDownloadName::InLink`] the link repeats the stored
    /// `Content-Disposition` as a `response-content-disposition` query
    /// override, for providers that ignore stored metadata; with
    /// [`LinkDownloadName::Stored`] it leaves the override out, which
    /// roughly halves the link, because the privacy check found that the
    /// provider serves the stored header unchanged.
    pub(crate) fn presign_shared(
        &self,
        key: &str,
        filename: &str,
        expiry_seconds: u64,
        download_name: LinkDownloadName,
    ) -> Result<url::Url, TransportError> {
        self.validate_shared_key(key)?;
        self.refuse_session_token()?;
        if expiry_seconds == 0 || expiry_seconds > MAX_PRESIGN_EXPIRY_SECONDS {
            return Err(TransportError::Permanent(format!(
                "Share link lifetime must be between 1 and {MAX_PRESIGN_EXPIRY_SECONDS} seconds"
            )));
        }
        // Validate before rusty-s3 builds the URL: its signing unwraps
        // the object URL, and a key this builder would normalize must be
        // refused here instead.
        self.s3.object_url(key)?;
        let disposition =
            (download_name == LinkDownloadName::InLink).then(|| content_disposition(filename));
        let mut action = self.s3.bucket.get_object(Some(&self.s3.credentials), key);
        if let Some(disposition) = disposition.as_deref() {
            action
                .query_mut()
                .insert("response-content-disposition", disposition);
        }
        Ok(action.sign(Duration::from_secs(expiry_seconds)))
    }

    async fn unsigned_get_status(
        &self,
        url: &url::Url,
    ) -> Result<reqwest::StatusCode, TransportError> {
        let response = self
            .s3
            .client
            .get(url.clone())
            .send()
            .await
            .map_err(map_reqwest_error)?;
        Ok(response.status())
    }

    /// The public download address matching a shared key, when
    /// `public_base_url` ends with the publishing prefix — or `None`
    /// when no such address can be derived from settings.
    fn derived_public_shared_url(
        &self,
        public_base_url: &str,
        key: &str,
    ) -> Result<Option<url::Url>, PrivacyCheckFailure> {
        let trimmed = public_base_url.trim().trim_end_matches('/');
        let suffix = format!("/{}", self.prefix);
        if trimmed != self.prefix && !trimmed.ends_with(&suffix) {
            return Ok(None);
        }
        let base = trimmed[..trimmed.len() - self.prefix.len()].trim_end_matches('/');
        let id = key.rsplit('/').next().unwrap_or_default();
        let derived = format!("{base}/{}/{id}", self.shared_prefix());
        url::Url::parse(&derived).map(Some).map_err(|_| {
            PrivacyCheckFailure::new(
                PrivacyCheckStep::UnsignedPublicUrl,
                "the public address of the shared-files folder could not be determined."
                    .to_string(),
            )
        })
    }

    /// Proves a share link would expire — that the test object cannot be
    /// downloaded without a signature, at either the storage endpoint
    /// or (when it can be derived) its public address, and that a
    /// signed link downloads it as an attachment. On success it reports
    /// whether links can leave the download name out. The test object is
    /// deleted on every path. Sharing is never made public as a
    /// fallback; any failure refuses the share.
    pub(crate) async fn privacy_check(
        &self,
        public_base_url: Option<&str>,
    ) -> Result<LinkDownloadName, PrivacyCheckFailure> {
        let id = uuid::Uuid::new_v4();
        let key = self.shared_key(id);
        let payload = format!("threestrands privacy check {id}").into_bytes();

        let upload = self
            .upload_shared_key(&key, &payload, PRIVACY_CHECK_FILENAME)
            .await;
        if let Err(error) = upload {
            // A failed PUT may still have stored the object at a lenient
            // provider; try to remove it, but report the upload failure.
            let _ = self.s3.delete_key(&key).await;
            return Err(PrivacyCheckFailure::new(
                PrivacyCheckStep::Upload,
                format!("{error}"),
            ));
        }

        let checked = self
            .privacy_check_uploaded(&key, &payload, public_base_url)
            .await;

        match self.s3.delete_key(&key).await {
            Ok(()) => checked,
            Err(error) => match checked {
                Ok(_) => Err(PrivacyCheckFailure::new(
                    PrivacyCheckStep::DeleteTestObject,
                    format!("{error}"),
                )),
                Err(failure) => Err(failure),
            },
        }
    }

    async fn privacy_check_uploaded(
        &self,
        key: &str,
        payload: &[u8],
        public_base_url: Option<&str>,
    ) -> Result<LinkDownloadName, PrivacyCheckFailure> {
        let endpoint_url = self.s3.object_url(key).map_err(|error| {
            PrivacyCheckFailure::new(PrivacyCheckStep::UnsignedEndpoint, format!("{error}"))
        })?;
        let status = self
            .unsigned_get_status(&endpoint_url)
            .await
            .map_err(|error| {
                PrivacyCheckFailure::new(PrivacyCheckStep::UnsignedEndpoint, format!("{error}"))
            })?;
        if status.is_success() {
            return Err(PrivacyCheckFailure::new(
                PrivacyCheckStep::UnsignedEndpoint,
                format!(
                    "an unsigned request downloaded the test file from the storage \
                     endpoint (HTTP {}). Make the {} folder private; share links are \
                     never made public as a fallback.",
                    status.as_u16(),
                    self.shared_prefix()
                ),
            ));
        }

        if let Some(public_base_url) = public_base_url {
            if let Some(public_url) = self.derived_public_shared_url(public_base_url, key)? {
                let status = self
                    .unsigned_get_status(&public_url)
                    .await
                    .map_err(|error| {
                        PrivacyCheckFailure::new(
                            PrivacyCheckStep::UnsignedPublicUrl,
                            format!("{error}"),
                        )
                    })?;
                if status.is_success() {
                    return Err(PrivacyCheckFailure::new(
                        PrivacyCheckStep::UnsignedPublicUrl,
                        format!(
                            "an unsigned request downloaded the test file at its public \
                             address (HTTP {}). The whole bucket may be public through a \
                             custom domain or public address; make the {} folder \
                             private there.",
                            status.as_u16(),
                            self.shared_prefix()
                        ),
                    ));
                }
            }
        }

        // Try the short link first: no download-name override. If the
        // provider serves the stored header back unchanged, links can
        // leave the name out. Anything else falls back to the override,
        // which must still download the file as an attachment.
        let stored = self
            .privacy_check_signed_get(key, payload, LinkDownloadName::Stored)
            .await?;
        let expected = content_disposition(PRIVACY_CHECK_FILENAME);
        if stored.as_deref().map(str::trim) == Some(expected.as_str()) {
            return Ok(LinkDownloadName::Stored);
        }
        let disposition = self
            .privacy_check_signed_get(key, payload, LinkDownloadName::InLink)
            .await?;
        let is_attachment = disposition.as_deref().is_some_and(|value| {
            value
                .trim_start()
                .to_ascii_lowercase()
                .starts_with("attachment")
        });
        if !is_attachment {
            return Err(PrivacyCheckFailure::new(
                PrivacyCheckStep::ContentDisposition,
                "a signed link did not download the test file as an attachment. \
                 The storage provider may be ignoring the download name."
                    .to_string(),
            ));
        }
        Ok(LinkDownloadName::InLink)
    }

    /// Downloads the privacy-check test file through a signed link and
    /// returns its `Content-Disposition`, after checking that the link
    /// worked and returned the uploaded bytes.
    async fn privacy_check_signed_get(
        &self,
        key: &str,
        payload: &[u8],
        download_name: LinkDownloadName,
    ) -> Result<Option<String>, PrivacyCheckFailure> {
        let presigned = self
            .presign_shared(
                key,
                PRIVACY_CHECK_FILENAME,
                PRIVACY_CHECK_EXPIRY_SECONDS,
                download_name,
            )
            .map_err(|error| {
                PrivacyCheckFailure::new(
                    PrivacyCheckStep::PresignedGet,
                    format!("the storage provider does not support signed links: {error}"),
                )
            })?;
        let mut response = self
            .s3
            .client
            .get(presigned)
            .send()
            .await
            .map_err(|error| {
                PrivacyCheckFailure::new(PrivacyCheckStep::PresignedGet, format!("{error}"))
            })?;
        let status = response.status();
        let disposition = response
            .headers()
            .get("content-disposition")
            .and_then(|value| value.to_str().ok())
            .map(str::to_owned);
        if !status.is_success() {
            return Err(PrivacyCheckFailure::new(
                PrivacyCheckStep::PresignedGet,
                format!(
                    "a signed link was refused (HTTP {}). The storage provider may \
                     not support signed links.",
                    status.as_u16()
                ),
            ));
        }
        let bytes = read_capped(&mut response, payload.len() as u64, "privacy check object")
            .await
            .map_err(|error| {
                PrivacyCheckFailure::new(PrivacyCheckStep::PresignedGet, format!("{error}"))
            })?;
        if bytes != payload {
            return Err(PrivacyCheckFailure::new(
                PrivacyCheckStep::PresignedGet,
                "a signed link returned different bytes than were uploaded.".to_string(),
            ));
        }
        Ok(disposition)
    }
}

impl S3Transport {
    pub fn new(
        instance_id: impl Into<String>,
        config: &S3Config,
        credentials: &S3Credentials,
    ) -> Result<Self, TransportError> {
        let validated = validate_config(config).map_err(TransportError::Permanent)?;
        let credentials =
            validate_credentials(credentials).map_err(TransportError::Authentication)?;
        // A trailing slash makes `Url::join` append the bucket to any path
        // prefix instead of replacing it.
        let endpoint = url::Url::parse(&format!("{}/", validated.origin.base_url()))
            .map_err(|error| TransportError::Permanent(format!("Invalid endpoint URL: {error}")))?;
        let style = if validated.path_style {
            UrlStyle::Path
        } else {
            UrlStyle::VirtualHost
        };
        let bucket = rusty_s3::Bucket::new(
            endpoint,
            style,
            validated.bucket.clone(),
            validated.region.clone(),
        )
        .map_err(|error| {
            TransportError::Permanent(format!("Invalid bucket endpoint: {error:?}"))
        })?;
        let root = if validated.prefix.is_empty() {
            CORPUS_DIR_NAME.to_string()
        } else {
            format!("{}/{CORPUS_DIR_NAME}", validated.prefix)
        };
        let client = crate::http_client::builder()
            .connect_timeout(CONNECT_TIMEOUT)
            .timeout(REQUEST_TIMEOUT)
            // Credentials are scoped to the configured endpoint.
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|error| TransportError::Permanent(error.without_url().to_string()))?;
        Ok(Self {
            instance_id: TransportInstanceId(instance_id.into()),
            bucket,
            credentials,
            root,
            client,
        })
    }

    fn object_key(&self, cid: &Cid) -> Result<String, TransportError> {
        let name = sanitize_cid(&cid.0)?;
        Ok(format!("{}/objects/{}/{name}.block", self.root, &name[..2]))
    }

    fn head_key(&self, device_id: &DeviceId) -> String {
        let tag: String = device_id
            .as_bytes()
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        format!("{}/heads/{tag}.head", self.root)
    }

    fn objects_prefix(&self) -> String {
        format!("{}/objects/", self.root)
    }

    /// Parses `<root>/objects/<shard>/<cid>.block` back into a CID, or
    /// `None` for any key that isn't exactly that shape.
    fn cid_from_object_key(&self, key: &str) -> Option<Cid> {
        let rest = key.strip_prefix(&self.objects_prefix())?;
        let (shard, file) = rest.split_once('/')?;
        let name = file.strip_suffix(".block")?;
        let name = sanitize_cid(name).ok()?;
        (shard == &name[..2]).then(|| Cid(name.to_string()))
    }

    /// Signs and sends one request. A redirect is returned as an error.
    /// The caller interprets other HTTP statuses.
    async fn send(
        &self,
        method: reqwest::Method,
        url: url::Url,
        headers: &[(&'static str, String)],
        body: Option<Vec<u8>>,
    ) -> Result<reqwest::Response, TransportError> {
        let mut request_headers = reqwest::header::HeaderMap::new();
        for (name, value) in headers {
            let value = reqwest::header::HeaderValue::from_str(value)
                .map_err(|_| TransportError::Permanent("Invalid S3 request header".to_owned()))?;
            request_headers.insert(*name, value);
        }
        let request_headers = signing::sign_headers(
            &method,
            &url,
            &self.credentials,
            self.bucket.region(),
            jiff::Timestamp::now(),
            request_headers,
            body.as_deref().unwrap_or_default(),
        )?;
        let mut request = self.client.request(method, url).headers(request_headers);
        if let Some(body) = body {
            request = request.body(body);
        }
        let response = request.send().await.map_err(map_reqwest_error)?;
        if response.status().is_redirection() {
            return Err(map_status_error(response.status(), ""));
        }
        Ok(response)
    }

    async fn error_from(response: reqwest::Response) -> TransportError {
        let status = response.status();
        let body = read_error_body(response).await;
        map_status_error(status, &body)
    }

    pub(crate) fn has_session_token(&self) -> bool {
        self.credentials.token().is_some()
    }

    async fn put_key(&self, key: &str, bytes: &[u8]) -> Result<(), TransportError> {
        self.put_storage_object(
            key,
            bytes,
            "application/octet-stream",
            None,
            None,
            MAX_OBJECT_BYTES,
        )
        .await
    }

    async fn put_storage_object(
        &self,
        key: &str,
        bytes: &[u8],
        content_type: &str,
        cache_control: Option<&str>,
        content_disposition: Option<&str>,
        max_bytes: u64,
    ) -> Result<(), TransportError> {
        if bytes.len() as u64 > max_bytes {
            return Err(TransportError::Permanent(format!(
                "object exceeds the storage size limit of {max_bytes} bytes"
            )));
        }
        // Content-MD5 is the integrity check every S3-compatible service
        // honors: the server rejects a body corrupted in transit. Reads are
        // verified independently by CID.
        let md5 = base64::engine::general_purpose::STANDARD.encode(Md5::digest(bytes));
        let mut headers = vec![
            ("content-md5", md5),
            ("content-type", content_type.to_owned()),
        ];
        if let Some(value) = cache_control {
            headers.push(("cache-control", value.to_owned()));
        }
        if let Some(value) = content_disposition {
            headers.push(("content-disposition", value.to_owned()));
        }
        let response = self
            .send(
                reqwest::Method::PUT,
                self.object_url(key)?,
                &headers,
                Some(bytes.to_vec()),
            )
            .await?;
        if !response.status().is_success() {
            return Err(Self::error_from(response).await);
        }
        Ok(())
    }

    fn object_url(&self, key: &str) -> Result<url::Url, TransportError> {
        // The URL builder normalizes dot segments. Reject them before
        // signing a request, including keys returned by a listing.
        if key.starts_with('/') || key.split('/').any(|segment| matches!(segment, "." | "..")) {
            return Err(TransportError::Permanent(
                "Invalid S3 object path".to_owned(),
            ));
        }
        self.bucket
            .object_url(key)
            .map_err(|_| TransportError::Permanent("Invalid S3 object path".to_owned()))
    }

    /// Fetches one key with a hard size cap. `NotFound` for a missing key.
    pub(crate) async fn get_key(&self, key: &str) -> Result<Vec<u8>, TransportError> {
        let url = self.object_url(key)?;
        let mut response = self.send(reqwest::Method::GET, url, &[], None).await?;
        let status = response.status();
        if !status.is_success() {
            let body = read_error_body(response).await;
            if is_not_found(status, &body) {
                return Err(TransportError::NotFound);
            }
            return Err(map_status_error(status, &body));
        }
        read_capped(&mut response, MAX_OBJECT_BYTES, "stored object").await
    }

    async fn delete_key(&self, key: &str) -> Result<(), TransportError> {
        let url = self.object_url(key)?;
        let response = self.send(reqwest::Method::DELETE, url, &[], None).await?;
        let status = response.status();
        if status.is_success() {
            return Ok(());
        }
        let body = read_error_body(response).await;
        // S3 itself answers 204 for an absent key; some compatible services
        // answer 404. Either way the key is gone.
        if is_not_found(status, &body) {
            return Ok(());
        }
        Err(map_status_error(status, &body))
    }

    fn list_url(&self, prefix: &str, start_after: Option<&str>, max_keys: usize) -> url::Url {
        let mut action = self.bucket.list_objects_v2(None);
        action.with_prefix(prefix);
        action.with_max_keys(max_keys);
        if let Some(start_after) = start_after {
            action.with_start_after(start_after);
        }
        let mut url = self.bucket.base_url().clone();
        signing::set_query(&mut url, action.query_mut().iter());
        url
    }

    /// One `ListObjectsV2` page under `prefix`, resuming after
    /// `start_after`. Returns the raw keys with sizes and whether more
    /// pages remain.
    async fn list_page(
        &self,
        prefix: &str,
        start_after: Option<&str>,
        max_keys: usize,
    ) -> Result<(Vec<(String, u64)>, bool), TransportError> {
        let url = self.list_url(prefix, start_after, max_keys);
        let mut response = self.send(reqwest::Method::GET, url, &[], None).await?;
        if !response.status().is_success() {
            return Err(Self::error_from(response).await);
        }
        // Stream the page against its cap before parsing: an unbounded
        // `text()` would buffer a hostile endpoint's whole reply first.
        let bytes = read_capped(&mut response, MAX_LIST_RESPONSE_BYTES, "object listing").await?;
        let body = std::str::from_utf8(&bytes).map_err(|_| {
            TransportError::Corruption(
                "the storage server returned an unreadable object listing".to_owned(),
            )
        })?;
        let parsed = listing::parse_response(body)?;
        if parsed.contents.len() > max_keys {
            return Err(TransportError::Corruption(
                "the storage server returned more objects than requested in one listing page"
                    .to_owned(),
            ));
        }
        if parsed
            .contents
            .iter()
            .any(|content| content.key.len() > MAX_S3_KEY_BYTES)
        {
            return Err(TransportError::Corruption(
                "the storage server returned an oversized object key".to_owned(),
            ));
        }
        let truncated = parsed.next_continuation_token.is_some();
        if truncated
            && parsed
                .contents
                .last()
                .is_none_or(|last| start_after.is_some_and(|start| last.key.as_str() <= start))
        {
            return Err(TransportError::Corruption(
                "the storage server's object listing did not advance".to_owned(),
            ));
        }
        let keys = parsed
            .contents
            .into_iter()
            .map(|content| (content.key, content.size))
            .collect();
        Ok((keys, truncated))
    }

    /// Every key (with its size) under this connector's corpus root.
    ///
    /// The paging loop is bounded aggregate work: each truncated page must
    /// advance the resume key past the previous page's last key, and the
    /// total pages and keys are capped. A server that repeats a page,
    /// truncates an empty page, or fabricates advancing keys forever gets
    /// a `Corruption` error instead of an endless fetch.
    async fn list_all_corpus_keys(&self) -> Result<Vec<(String, u64)>, TransportError> {
        let prefix = format!("{}/", self.root);
        let mut all = Vec::new();
        let mut key_bytes = 0usize;
        let mut start_after = None;
        for _page in 0..MAX_CORPUS_LIST_PAGES {
            let (keys, truncated) = self
                .list_page(&prefix, start_after.as_deref(), 1000)
                .await?;
            start_after = keys.last().map(|(key, _)| key.clone());
            for (key, size) in keys.into_iter().filter(|(key, _)| key.starts_with(&prefix)) {
                key_bytes += key.len();
                if key_bytes > MAX_CORPUS_LIST_KEY_BYTES {
                    return Err(TransportError::Corruption(
                        "the storage server's listing exceeded the aggregate key size limit"
                            .to_owned(),
                    ));
                }
                all.push((key, size));
            }
            if all.len() > MAX_CORPUS_LIST_KEYS {
                return Err(TransportError::Corruption(format!(
                    "the storage server listed more than {MAX_CORPUS_LIST_KEYS} corpus objects"
                )));
            }
            if !truncated {
                return Ok(all);
            }
        }
        Err(TransportError::Corruption(format!(
            "the storage server's object listing has more than {MAX_CORPUS_LIST_PAGES} pages"
        )))
    }

    /// Removes every object under this connector's corpus root — "delete
    /// synchronized data." Never touches a key outside
    /// `<prefix>/threestrands-sync/`, and reports rather than swallows a
    /// partial failure.
    pub async fn delete_all_corpus_data(&self) -> Result<(), TransportError> {
        let mut errors = Vec::new();
        for (key, _) in self.list_all_corpus_keys().await? {
            if let Err(error) = self.delete_key(&key).await {
                errors.push(error.to_string());
            }
        }
        if errors.is_empty() {
            Ok(())
        } else {
            Err(TransportError::Permanent(format!(
                "could not delete every corpus object: {}",
                errors.join("; ")
            )))
        }
    }

    /// Total bytes stored under this connector's corpus root, for the
    /// Settings storage estimate.
    pub async fn corpus_size_bytes(&self) -> Result<u64, TransportError> {
        // Sizes come from the server's XML unchecked; saturate instead of
        // overflowing (a panic in debug builds) on absurd values.
        Ok(self
            .list_all_corpus_keys()
            .await?
            .iter()
            .map(|(_, size)| *size)
            .fold(0u64, u64::saturating_add))
    }

    /// Checks what this key may do: list, then write, read back, and
    /// delete one random object under `<root>/probe/`, then (best-effort)
    /// read the bucket's versioning setting. Stops at the first failed
    /// step, leaving the later checks `false`.
    pub async fn probe(&self) -> S3ProbeReport {
        let mut report = S3ProbeReport::default();

        let url = self.list_url(&format!("{}/", self.root), None, 1);
        let response = match self.send(reqwest::Method::GET, url, &[], None).await {
            Ok(response) => response,
            Err(error) => {
                report.error = Some(error.to_string());
                return report;
            }
        };
        report.reachable = true;
        if !response.status().is_success() {
            report.error = Some(Self::error_from(response).await.to_string());
            return report;
        }
        report.can_list = true;

        let mut nonce = [0u8; 16];
        os_rng().fill_bytes(&mut nonce);
        let nonce_hex: String = nonce.iter().map(|byte| format!("{byte:02x}")).collect();
        let key = format!("{}/probe/{nonce_hex}", self.root);
        let payload = format!("threestrands connection test {nonce_hex}").into_bytes();

        if let Err(error) = self.put_key(&key, &payload).await {
            report.error = Some(error.to_string());
            return report;
        }
        report.can_write = true;

        match self.get_key(&key).await {
            Ok(bytes) if bytes == payload => report.can_read = true,
            Ok(_) => {
                report.error = Some(
                    "The storage server returned different bytes than were written".to_string(),
                );
            }
            Err(error) => report.error = Some(error.to_string()),
        }

        // Always try to clean up, even after a failed read.
        match self.delete_key(&key).await {
            Ok(()) => report.can_delete = true,
            Err(error) => {
                report.error.get_or_insert(error.to_string());
            }
        }

        report.versioning_enabled = self.versioning_enabled().await;
        report
    }

    /// `GetBucketVersioning`: `Some(true)` only for `Enabled` — a
    /// `Suspended` bucket stops creating new versions. `None` if the key
    /// may not read the setting or the server doesn't implement it.
    async fn versioning_enabled(&self) -> Option<bool> {
        let mut url = self.bucket.base_url().clone();
        signing::set_query(&mut url, std::iter::once(("versioning", "")));
        let mut response = self.send(reqwest::Method::GET, url, &[], None).await.ok()?;
        if !response.status().is_success() {
            return None;
        }
        let bytes = read_capped(
            &mut response,
            MAX_VERSIONING_RESPONSE_BYTES,
            "versioning response",
        )
        .await
        .ok()?;
        let body = std::str::from_utf8(&bytes).ok()?;
        Some(xml_element(body, "Status") == Some("Enabled"))
    }
}

#[async_trait]
impl SyncTransport for S3Transport {
    fn instance_id(&self) -> TransportInstanceId {
        self.instance_id.clone()
    }

    fn capabilities(&self) -> TransportCapabilities {
        TransportCapabilities {
            enumeration: true,
            incremental_cursor: true,
            head_discovery: true,
        }
    }

    async fn put_object(&self, cid: &Cid, bytes: &[u8]) -> Result<ObjectLocator, TransportError> {
        let key = self.object_key(cid)?;
        // Idempotent by CID: re-putting the same content-addressed bytes
        // overwrites them with themselves. S3 has strong read-after-write
        // consistency, so a successful PUT is durable and readable.
        self.put_key(&key, bytes).await?;
        Ok(ObjectLocator {
            cid: cid.clone(),
            remote_id: Some(key),
        })
    }

    async fn get_object(&self, cid: &Cid) -> Result<Vec<u8>, TransportError> {
        let key = self.object_key(cid)?;
        let bytes = self.get_key(&key).await?;
        // Storage responses are never trusted on their word.
        if compute_cid(&bytes) != cid.0 {
            return Err(TransportError::Corruption(
                "stored object bytes do not match the requested CID".to_string(),
            ));
        }
        Ok(bytes)
    }

    async fn publish_head(&self, head: &SignedDeviceHead) -> Result<HeadLocator, TransportError> {
        let key = self.head_key(&head.head.device_id);
        let bytes = encode_signed_head(head)
            .map_err(|error| TransportError::Permanent(error.to_string()))?;
        self.put_key(&key, &bytes).await?;
        Ok(HeadLocator {
            device_id: head.head.device_id,
            remote_id: Some(key),
        })
    }

    async fn resolve_heads(
        &self,
        known: &[HeadLocator],
    ) -> Result<Vec<SignedDeviceHead>, TransportError> {
        let mut heads = Vec::new();
        for locator in known {
            match self.get_key(&self.head_key(&locator.device_id)).await {
                // Signature verification happens in the sync layer, which
                // has the roster's public keys. A malformed head stays
                // pending rather than failing the whole resolution.
                Ok(bytes) => {
                    if let Ok(signed) = decode_signed_head(&bytes) {
                        heads.push(signed);
                    }
                }
                Err(TransportError::NotFound) => continue,
                Err(error) => return Err(error),
            }
        }
        Ok(heads)
    }

    async fn scan(&self, cursor: Option<&str>) -> Result<Option<ScanPage>, TransportError> {
        // The cursor is the last key of the previous page, resent as
        // `start-after`: unlike a continuation token it never expires, and
        // it resumes correctly after new objects arrive. Anything that
        // isn't one of our object keys (a different format, a reset
        // corpus) means "fall back to head-based discovery."
        if let Some(cursor) = cursor {
            if !cursor.starts_with(&self.objects_prefix()) {
                return Ok(None);
            }
        }
        let (keys, truncated) = self
            .list_page(&self.objects_prefix(), cursor, SCAN_PAGE_SIZE)
            .await?;
        let next_cursor = if truncated {
            keys.last().map(|(key, _)| key.clone())
        } else {
            None
        };
        let objects = keys
            .iter()
            .filter_map(|(key, _)| {
                self.cid_from_object_key(key).map(|cid| ObjectLocator {
                    cid,
                    remote_id: Some(key.clone()),
                })
            })
            .collect();
        Ok(Some(ScanPage {
            objects,
            next_cursor,
        }))
    }

    async fn delete_object(&self, cid: &Cid) -> Result<(), TransportError> {
        let key = self.object_key(cid)?;
        self.delete_key(&key).await
    }

    async fn health(&self) -> Result<TransportHealth, TransportError> {
        match self.list_page(&format!("{}/", self.root), None, 1).await {
            Ok(_) => Ok(TransportHealth::Healthy),
            Err(error) => Ok(TransportHealth::Unavailable(error.to_string())),
        }
    }
}

#[cfg(test)]
mod config_tests {
    use super::*;

    fn config(endpoint: &str) -> S3Config {
        S3Config {
            endpoint: endpoint.to_string(),
            region: "us-east-1".to_string(),
            bucket: "sync-bucket".to_string(),
            prefix: String::new(),
            path_style: false,
            label: None,
        }
    }

    fn credentials() -> S3Credentials {
        S3Credentials {
            access_key_id: "AKIAEXAMPLE".to_string(),
            secret_access_key: "secret/with+chars".to_string(),
            session_token: None,
        }
    }

    #[test]
    fn accepts_a_typical_aws_config() {
        let validated = validate_config(&config("https://s3.us-east-1.amazonaws.com")).unwrap();
        assert_eq!(validated.bucket, "sync-bucket");
        assert_eq!(validated.prefix, "");
    }

    #[test]
    fn rejects_plaintext_http_to_a_remote_host_but_allows_loopback_path_style() {
        assert!(validate_config(&config("http://s3.example.com")).is_err());
        let mut local = config("http://127.0.0.1:9000");
        local.path_style = true;
        assert!(validate_config(&local).is_ok());
    }

    #[test]
    fn requires_path_style_for_an_address_endpoint() {
        let error = validate_config(&config("http://127.0.0.1:9000")).unwrap_err();
        assert!(error.contains("path-style"), "{error}");
        assert!(validate_config(&config("https://10.0.0.5")).is_err());
    }

    #[test]
    fn rejects_user_info_query_and_fragment_in_the_endpoint() {
        assert!(validate_config(&config("https://key:secret@s3.example.com")).is_err());
        assert!(validate_config(&config("https://s3.example.com/?X-Amz-Signature=abc")).is_err());
        assert!(validate_config(&config("https://s3.example.com/#frag")).is_err());
    }

    #[test]
    fn bucket_names_follow_the_s3_rules() {
        for good in ["abc", "my-sync.bucket", "a1b2c3", &"a".repeat(63)] {
            assert!(validate_bucket(good).is_ok(), "{good}");
        }
        for bad in [
            "ab",
            &"a".repeat(64),
            "Upper",
            "-leading",
            "trailing-",
            "dot..dot",
            "192.168.1.1",
            "under_score",
            "sp ace",
            "",
        ] {
            assert!(validate_bucket(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn prefixes_cannot_climb_or_smuggle_characters() {
        assert_eq!(validate_prefix("").unwrap(), "");
        assert_eq!(validate_prefix("threestrands/").unwrap(), "threestrands");
        assert_eq!(validate_prefix("a/b_c/d-e.f").unwrap(), "a/b_c/d-e.f");
        for bad in [
            "/leading",
            "a//b",
            "../escape",
            "a/../b",
            "a/./b",
            ".",
            "a b",
            "a?b",
            "a%2fb",
            &"a".repeat(257),
        ] {
            assert!(validate_prefix(bad).is_err(), "{bad}");
        }
        assert!(validate_prefix(&"a".repeat(256)).is_ok());
    }

    #[test]
    fn regions_are_plain_tokens() {
        assert!(validate_region("auto").is_ok());
        assert!(validate_region("eu-central-003").is_ok());
        assert!(validate_region("").is_err());
        assert!(validate_region("us east").is_err());
        assert!(validate_region(&"a".repeat(65)).is_err());
    }

    #[test]
    fn credentials_reject_whitespace_and_control_characters() {
        assert!(validate_credentials(&credentials()).is_ok());
        let mut bad = credentials();
        bad.secret_access_key = "has space".to_string();
        assert!(validate_credentials(&bad).is_err());
        let mut bad = credentials();
        bad.access_key_id = String::new();
        assert!(validate_credentials(&bad).is_err());
        let mut bad = credentials();
        bad.access_key_id = "AKIA/INVALID".to_string();
        assert!(validate_credentials(&bad).is_err());
        let mut bad = credentials();
        bad.session_token = Some("tok\nen".to_string());
        assert!(validate_credentials(&bad).is_err());
    }

    #[test]
    fn credentials_debug_output_is_redacted() {
        let mut creds = credentials();
        creds.session_token = Some("session-token-value".to_string());
        let debug = format!("{creds:?}");
        assert!(!debug.contains("AKIAEXAMPLE"));
        assert!(!debug.contains("secret/with+chars"));
        assert!(!debug.contains("session-token-value"));
    }

    #[test]
    fn config_json_round_trips_with_defaults() {
        let parsed: S3Config = serde_json::from_str(
            r#"{"endpoint":"https://s3.example.com","region":"auto","bucket":"b-1"}"#,
        )
        .unwrap();
        assert_eq!(parsed.prefix, "");
        assert!(!parsed.path_style);
        assert_eq!(parsed.label, None);
        let json = serde_json::to_string(&parsed).unwrap();
        assert_eq!(serde_json::from_str::<S3Config>(&json).unwrap(), parsed);
    }

    #[test]
    fn object_and_head_keys_mirror_the_folder_layout() {
        let mut with_prefix = config("https://s3.example.com");
        with_prefix.prefix = "team/threestrands".to_string();
        let transport = S3Transport::new("s3-a", &with_prefix, &credentials()).unwrap();
        let cid = Cid::for_bytes(b"layout");
        let key = transport.object_key(&cid).unwrap();
        assert_eq!(
            key,
            format!(
                "team/threestrands/threestrands-sync/objects/{}/{}.block",
                &cid.0[..2],
                cid.0
            )
        );
        assert_eq!(transport.cid_from_object_key(&key), Some(cid.clone()));

        let device = DeviceId::from_bytes([0xab; 16]);
        assert_eq!(
            transport.head_key(&device),
            format!(
                "team/threestrands/threestrands-sync/heads/{}.head",
                "ab".repeat(16)
            )
        );

        let bare =
            S3Transport::new("s3-b", &config("https://s3.example.com"), &credentials()).unwrap();
        assert!(bare
            .object_key(&cid)
            .unwrap()
            .starts_with("threestrands-sync/objects/"));
    }

    #[test]
    fn object_paths_refuse_keys_that_the_url_builder_would_normalize() {
        let transport =
            S3Transport::new("s3", &config("https://s3.example.com"), &credentials()).unwrap();
        for key in ["/unrelated", "corpus/./example", "corpus/../unrelated"] {
            assert!(transport.object_url(key).is_err());
        }
    }

    #[test]
    fn object_key_parsing_rejects_anything_but_the_exact_shape() {
        let transport =
            S3Transport::new("s3", &config("https://s3.example.com"), &credentials()).unwrap();
        let cid = Cid::for_bytes(b"shape");
        let prefix = transport.objects_prefix();
        let wrong_shard = format!("{prefix}zz/{}.block", cid.0);
        let wrong_suffix = format!("{prefix}{}/{}.tmp", &cid.0[..2], cid.0);
        let nested = format!("{prefix}{}/x/{}.block", &cid.0[..2], cid.0);
        let outside = format!("elsewhere/{}/{}.block", &cid.0[..2], cid.0);
        for key in [wrong_shard, wrong_suffix, nested, outside] {
            assert_eq!(transport.cid_from_object_key(&key), None, "{key}");
        }
    }

    #[test]
    fn error_codes_map_to_typed_errors() {
        use reqwest::StatusCode;
        let body = |code: &str| format!("<Error><Code>{code}</Code><Message>msg</Message></Error>");
        assert!(matches!(
            map_status_error(StatusCode::FORBIDDEN, &body("AccessDenied")),
            TransportError::Authentication(_)
        ));
        assert!(matches!(
            map_status_error(StatusCode::FORBIDDEN, &body("SignatureDoesNotMatch")),
            TransportError::Authentication(_)
        ));
        assert!(matches!(
            map_status_error(StatusCode::FORBIDDEN, &body("InvalidAccessKeyId")),
            TransportError::Authentication(_)
        ));
        match map_status_error(StatusCode::FORBIDDEN, &body("RequestTimeTooSkewed")) {
            TransportError::Authentication(message) => {
                assert!(message.contains("clock"), "{message}")
            }
            other => panic!("unexpected {other:?}"),
        }
        assert!(matches!(
            map_status_error(StatusCode::SERVICE_UNAVAILABLE, &body("SlowDown")),
            TransportError::Quota(_)
        ));
        assert!(matches!(
            map_status_error(StatusCode::TOO_MANY_REQUESTS, ""),
            TransportError::Quota(_)
        ));
        assert!(matches!(
            map_status_error(StatusCode::INTERNAL_SERVER_ERROR, &body("InternalError")),
            TransportError::Transient(_)
        ));
        assert!(matches!(
            map_status_error(StatusCode::MOVED_PERMANENTLY, ""),
            TransportError::Permanent(_)
        ));
        assert!(matches!(
            map_status_error(StatusCode::NOT_FOUND, &body("NoSuchBucket")),
            TransportError::Permanent(_)
        ));
        assert!(matches!(
            map_status_error(StatusCode::BAD_REQUEST, &body("InvalidArgument")),
            TransportError::Permanent(_)
        ));
    }

    #[test]
    fn error_messages_surface_only_code_and_message() {
        let verbose = "<Error><Code>SignatureDoesNotMatch</Code><Message>bad sig</Message>\
            <AWSAccessKeyId>AKIAEXAMPLE</AWSAccessKeyId><StringToSign>AWS4-HMAC-SHA256 secret-ish</StringToSign>\
            <CanonicalRequest>GET /?X-Amz-Security-Token=tok</CanonicalRequest></Error>";
        let message = map_status_error(reqwest::StatusCode::FORBIDDEN, verbose).to_string();
        assert!(message.contains("SignatureDoesNotMatch"));
        assert!(!message.contains("AKIAEXAMPLE"));
        assert!(!message.contains("StringToSign"));
        assert!(!message.contains("X-Amz-Security-Token"));
    }

    #[test]
    fn provider_messages_are_bounded() {
        let long = format!(
            "<Error><Code>X</Code><Message>{}</Message></Error>",
            "m".repeat(5000)
        );
        assert!(
            provider_message(reqwest::StatusCode::BAD_REQUEST, &long)
                .chars()
                .count()
                <= MAX_ERROR_MESSAGE_CHARS
        );
    }
}

/// A minimal, in-memory, S3-compatible server implementing exactly the
/// subset this adapter uses — path-style `PUT`/`GET`/`DELETE` object,
/// `ListObjectsV2`, and `GetBucketVersioning` — with fault injection. It
/// recomputes every request's SigV4 header signature from the
/// configured credentials, so a wrong secret or a mangled signed header
/// fails exactly as it would against a real service.
#[cfg(test)]
pub(crate) mod fake_server {
    use std::collections::BTreeMap;
    use std::sync::{Arc, Mutex, MutexGuard};

    use axum::body::Bytes;
    use axum::extract::{Path, State};
    use axum::http::{HeaderMap, Method, StatusCode, Uri};
    use axum::response::{IntoResponse, Response};
    use axum::routing::get;
    use axum::Router;
    use base64::Engine;
    use md5::{Digest, Md5};

    pub const ACCESS_KEY: &str = "AKIAFAKEEXAMPLE";
    pub const SECRET_KEY: &str = "fake/secret+key";
    pub const REGION: &str = "us-test-1";
    pub const BUCKET: &str = "sync-bucket";

    #[derive(Default)]
    pub struct FaultInjection {
        /// The next N requests fail with this status and S3 error code.
        pub fail_next: Option<(usize, StatusCode, &'static str)>,
        /// `DELETE` always fails with `AccessDenied`.
        pub deny_delete: bool,
        /// `PUT` always fails with `AccessDenied`.
        pub deny_put: bool,
        pub corrupt_next_get: bool,
        pub oversize_next_get: bool,
        pub redirect_next: bool,
        /// Errors echo the full request URI inside `<CanonicalRequest>`,
        /// like a verbose real-world server would.
        pub echo_request_in_errors: bool,
        /// `GetBucketVersioning` status element; `None` answers 403.
        pub versioning_status: Option<&'static str>,
        /// The next listing answers with more bytes than the adapter's
        /// list-page cap.
        pub oversize_list_next: bool,
        /// `GetBucketVersioning` answers with more bytes than its cap.
        pub oversize_versioning: bool,
        /// Every listing page is the same single key, still truncated.
        pub stuck_list_page: bool,
        /// Every listing page fabricates fresh advancing keys, truncated
        /// forever.
        pub infinite_list_pages: bool,
        /// Listing returns one more key than `max-keys` asked for.
        pub extra_list_keys: bool,
        pub list_page_count: usize,
        pub requests: usize,
        /// Object `GET`s without valid credentials answer 200, as a
        /// publicly readable bucket would.
        pub serve_unsigned_object_gets: bool,
        /// Skip this many unsigned object `GET`s (answer 403) before
        /// serving them, so a later unsigned check can be the one that
        /// finds the object public.
        pub unsigned_gets_to_skip: usize,
        /// Object `GET` responses omit `Content-Disposition`, as a
        /// provider that drops stored and override metadata would.
        pub drop_content_disposition: bool,
        /// Object `GET` responses ignore the stored `Content-Disposition`
        /// and send only a `response-content-disposition` override, as a
        /// provider that drops stored metadata would.
        pub ignore_stored_content_disposition: bool,
    }

    #[derive(Default)]
    pub struct ServerState {
        pub objects: BTreeMap<String, Vec<u8>>,
        pub dispositions: BTreeMap<String, String>,
        pub last_put_metadata: Option<(String, String)>,
        pub last_put_content_disposition: Option<String>,
        pub faults: FaultInjection,
        pub session_token: Option<String>,
        addr: Option<std::net::SocketAddr>,
    }

    type SharedState = Arc<Mutex<ServerState>>;

    pub struct FakeS3Server {
        pub addr: std::net::SocketAddr,
        state: SharedState,
    }

    impl FakeS3Server {
        pub async fn spawn() -> Self {
            let state: SharedState = Arc::new(Mutex::new(ServerState::default()));
            // Share uploads legitimately reach 25 MiB, far past axum's
            // 2 MiB default body limit.
            let app = Router::new()
                .route("/{bucket}/", get(bucket_get))
                .route("/{bucket}/{*key}", get(object).put(object).delete(object))
                .layer(axum::extract::DefaultBodyLimit::max(
                    (super::MAX_SHARED_OBJECT_BYTES + 1024 * 1024) as usize,
                ))
                .with_state(state.clone());
            let (addr, _) = crate::test_util::serve_at(app).await;
            state.lock().unwrap().addr = Some(addr);
            Self { addr, state }
        }

        pub fn endpoint(&self) -> String {
            format!("http://{}", self.addr)
        }

        pub fn config(&self, prefix: &str) -> super::S3Config {
            super::S3Config {
                endpoint: self.endpoint(),
                region: REGION.to_string(),
                bucket: BUCKET.to_string(),
                prefix: prefix.to_string(),
                path_style: true,
                label: None,
            }
        }

        pub fn credentials() -> super::S3Credentials {
            super::S3Credentials {
                access_key_id: ACCESS_KEY.to_string(),
                secret_access_key: SECRET_KEY.to_string(),
                session_token: None,
            }
        }

        pub fn state(&self) -> MutexGuard<'_, ServerState> {
            self.state.lock().unwrap()
        }
    }

    fn s3_error(status: StatusCode, code: &str, extra: &str) -> Response {
        (
            status,
            format!("<?xml version=\"1.0\" encoding=\"UTF-8\"?><Error><Code>{code}</Code><Message>injected {code}</Message>{extra}</Error>"),
        )
            .into_response()
    }

    fn query_pairs(uri: &Uri) -> Vec<(String, String)> {
        uri.query()
            .map(|query| {
                url::form_urlencoded::parse(query.as_bytes())
                    .into_owned()
                    .collect()
            })
            .unwrap_or_default()
    }

    fn query_one<'a>(pairs: &'a [(String, String)], key: &str) -> Option<&'a str> {
        pairs
            .iter()
            .find(|(candidate, _)| candidate == key)
            .map(|(_, value)| value.as_str())
    }

    fn verify_signature(
        state: &ServerState,
        addr: std::net::SocketAddr,
        method: &Method,
        uri: &Uri,
        headers: &HeaderMap,
        body: &[u8],
    ) -> bool {
        let header = |name| headers.get(name).and_then(|value| value.to_str().ok());
        let (Some(date), Some(authorization)) = (header("x-amz-date"), header("authorization"))
        else {
            return false;
        };
        if query_pairs(uri)
            .iter()
            .any(|(key, _)| key.starts_with("X-Amz-"))
            || header("x-amz-security-token") != state.session_token.as_deref()
            || header("host") != Some(addr.to_string().as_str())
            || header("x-amz-content-sha256") != Some(crate::signatures::sha256_hex(body).as_str())
        {
            return false;
        }

        let Ok(timestamp) = jiff::civil::DateTime::strptime("%Y%m%dT%H%M%SZ", date)
            .and_then(|datetime| datetime.to_zoned(jiff::tz::TimeZone::UTC))
            .map(|zoned| zoned.timestamp())
        else {
            return false;
        };
        let Some((_, signature_fields)) = authorization.split_once(",SignedHeaders=") else {
            return false;
        };
        let Some((signed_names, _)) = signature_fields.split_once(",Signature=") else {
            return false;
        };
        let mut signed_headers = HeaderMap::new();
        for name in signed_names.split(';') {
            let Ok(name) = axum::http::HeaderName::from_bytes(name.as_bytes()) else {
                return false;
            };
            let Some(value) = headers.get(&name) else {
                return false;
            };
            signed_headers.insert(name, value.clone());
        }
        // Uploaded content metadata must be covered by the authorization.
        if [
            "content-md5",
            "content-type",
            "cache-control",
            "content-disposition",
        ]
        .iter()
        .any(|name| headers.contains_key(*name) && !signed_headers.contains_key(*name))
        {
            return false;
        }

        let Ok(url) = url::Url::parse(&format!("http://{addr}{uri}")) else {
            return false;
        };
        let credentials = match &state.session_token {
            Some(token) => rusty_s3::Credentials::new_with_token(ACCESS_KEY, SECRET_KEY, token),
            None => rusty_s3::Credentials::new(ACCESS_KEY, SECRET_KEY),
        };
        super::signing::sign_headers(
            method,
            &url,
            &credentials,
            REGION,
            timestamp,
            signed_headers,
            body,
        )
        .is_ok_and(|expected| expected.get("authorization") == headers.get("authorization"))
    }

    /// Verifies a presigned `GET`: regenerates the expected signature
    /// with rusty-s3 from the request's own date, expiry, and
    /// `response-content-disposition` override, and compares. An
    /// unsigned request, an expired-window signature, or any tampered
    /// parameter fails.
    fn verify_presigned(state: &ServerState, addr: std::net::SocketAddr, uri: &Uri) -> bool {
        use rusty_s3::S3Action as _;
        let pairs = query_pairs(uri);
        let (Some(date), Some(expires), Some(signature)) = (
            query_one(&pairs, "X-Amz-Date"),
            query_one(&pairs, "X-Amz-Expires"),
            query_one(&pairs, "X-Amz-Signature"),
        ) else {
            return false;
        };
        if query_one(&pairs, "X-Amz-Algorithm") != Some("AWS4-HMAC-SHA256")
            || query_one(&pairs, "X-Amz-SignedHeaders") != Some("host")
            || !expires.parse::<u64>().is_ok_and(|value| value <= 604_800)
        {
            return false;
        }
        let Ok(expires_secs) = expires.parse::<u64>() else {
            return false;
        };
        let Ok(timestamp) = jiff::civil::DateTime::strptime("%Y%m%dT%H%M%SZ", date)
            .and_then(|datetime| datetime.to_zoned(jiff::tz::TimeZone::UTC))
            .map(|zoned| zoned.timestamp())
        else {
            return false;
        };
        // Path-style: /<bucket>/<key...>
        let mut segments = uri.path().trim_start_matches('/').splitn(2, '/');
        let (Some(bucket), Some(key)) = (segments.next(), segments.next()) else {
            return false;
        };
        if bucket != BUCKET || key.is_empty() {
            return false;
        }
        let Ok(endpoint) = format!("http://{addr}/").parse::<url::Url>() else {
            return false;
        };
        let Ok(bucket_obj) = rusty_s3::Bucket::new(
            endpoint,
            rusty_s3::UrlStyle::Path,
            BUCKET.to_string(),
            REGION.to_string(),
        ) else {
            return false;
        };
        let credentials = match &state.session_token {
            Some(token) => rusty_s3::Credentials::new_with_token(ACCESS_KEY, SECRET_KEY, token),
            None => rusty_s3::Credentials::new(ACCESS_KEY, SECRET_KEY),
        };
        let mut action = bucket_obj.get_object(Some(&credentials), key);
        if let Some(override_value) = query_one(&pairs, "response-content-disposition") {
            action
                .query_mut()
                .insert("response-content-disposition", override_value);
        }
        let expected =
            action.sign_with_time(std::time::Duration::from_secs(expires_secs), &timestamp);
        let expected_pairs: Vec<(String, String)> = expected
            .query_pairs()
            .map(|(name, value)| (name.into_owned(), value.into_owned()))
            .collect();
        query_one(&expected_pairs, "X-Amz-Signature") == Some(signature)
    }

    fn is_presigned(uri: &Uri) -> bool {
        query_pairs(uri)
            .iter()
            .any(|(key, _)| key == "X-Amz-Signature")
    }

    /// Shared per-request gatekeeping: counts the request, applies
    /// injected faults, and checks the signature.
    #[allow(clippy::result_large_err)]
    fn gate(
        guard: &mut ServerState,
        addr: std::net::SocketAddr,
        method: &Method,
        uri: &Uri,
        headers: &HeaderMap,
        body: &[u8],
    ) -> Result<(), Response> {
        guard.faults.requests += 1;
        let extra = if guard.faults.echo_request_in_errors {
            format!(
                "<CanonicalRequest>{uri} {:?} {:?}</CanonicalRequest>",
                headers
                    .get("authorization")
                    .and_then(|value| value.to_str().ok()),
                headers
                    .get("x-amz-security-token")
                    .and_then(|value| value.to_str().ok()),
            )
        } else {
            String::new()
        };
        if guard.faults.redirect_next {
            guard.faults.redirect_next = false;
            return Err((
                StatusCode::MOVED_PERMANENTLY,
                [("location", "https://elsewhere.example/")],
                "",
            )
                .into_response());
        }
        if let Some((remaining, status, code)) = guard.faults.fail_next {
            if remaining > 0 {
                guard.faults.fail_next = if remaining > 1 {
                    Some((remaining - 1, status, code))
                } else {
                    None
                };
                return Err(s3_error(status, code, &extra));
            }
        }
        if is_presigned(uri) {
            return if *method == Method::GET && verify_presigned(guard, addr, uri) {
                Ok(())
            } else {
                Err(s3_error(
                    StatusCode::FORBIDDEN,
                    "SignatureDoesNotMatch",
                    &extra,
                ))
            };
        }
        if !verify_signature(guard, addr, method, uri, headers, body) {
            // A publicly readable bucket answers unsigned object GETs.
            // Bucket-level requests (a path with no key) never serve.
            let is_object_get = *method == Method::GET
                && uri
                    .path()
                    .trim_start_matches('/')
                    .split('/')
                    .filter(|segment| !segment.is_empty())
                    .count()
                    >= 2;
            let serve_unsigned = is_object_get
                && guard.faults.serve_unsigned_object_gets
                && guard.faults.unsigned_gets_to_skip == 0;
            if is_object_get
                && guard.faults.serve_unsigned_object_gets
                && guard.faults.unsigned_gets_to_skip > 0
            {
                guard.faults.unsigned_gets_to_skip -= 1;
            }
            if !serve_unsigned {
                return Err(s3_error(
                    StatusCode::FORBIDDEN,
                    "SignatureDoesNotMatch",
                    &extra,
                ));
            }
        }
        Ok(())
    }

    async fn bucket_get(
        State(state): State<SharedState>,
        Path(bucket): Path<String>,
        method: Method,
        uri: Uri,
        headers: HeaderMap,
    ) -> Response {
        let mut guard = state.lock().unwrap();
        let addr = guard.addr.expect("address recorded at spawn");
        if let Err(response) = gate(&mut guard, addr, &method, &uri, &headers, &[]) {
            return response;
        }
        if bucket != BUCKET {
            return s3_error(StatusCode::NOT_FOUND, "NoSuchBucket", "");
        }
        let pairs = query_pairs(&uri);
        if query_one(&pairs, "versioning").is_some() {
            if guard.faults.oversize_versioning {
                return (
                    StatusCode::OK,
                    "a".repeat((super::MAX_VERSIONING_RESPONSE_BYTES + 1) as usize),
                )
                    .into_response();
            }
            return match guard.faults.versioning_status {
                Some(status) => (
                    StatusCode::OK,
                    format!("<VersioningConfiguration xmlns=\"{S3_NS}\"><Status>{status}</Status></VersioningConfiguration>"),
                )
                    .into_response(),
                None => s3_error(StatusCode::FORBIDDEN, "AccessDenied", ""),
            };
        }
        if query_one(&pairs, "list-type") != Some("2") {
            return s3_error(StatusCode::BAD_REQUEST, "InvalidArgument", "");
        }
        let prefix = query_one(&pairs, "prefix").unwrap_or("");
        let start_after = query_one(&pairs, "start-after");
        let max_keys: usize = query_one(&pairs, "max-keys")
            .and_then(|value| value.parse().ok())
            .unwrap_or(1000);
        if guard.faults.oversize_list_next {
            guard.faults.oversize_list_next = false;
            return (
                StatusCode::OK,
                "a".repeat((super::MAX_LIST_RESPONSE_BYTES + 1) as usize),
            )
                .into_response();
        }
        let fault_page: Option<(Vec<String>, bool)> = if guard.faults.stuck_list_page {
            Some((vec![format!("{prefix}stuck")], true))
        } else if guard.faults.infinite_list_pages {
            let page = guard.faults.list_page_count;
            guard.faults.list_page_count += 1;
            Some((
                (0..1000)
                    .map(|index| format!("{prefix}k{:08}", page * 1000 + index))
                    .collect(),
                true,
            ))
        } else if guard.faults.extra_list_keys {
            Some((
                (0..=max_keys)
                    .map(|index| format!("{prefix}x{index:04}"))
                    .collect(),
                false,
            ))
        } else {
            None
        };
        if let Some((keys, truncated)) = fault_page {
            let mut xml = format!("<?xml version=\"1.0\" encoding=\"UTF-8\"?><ListBucketResult xmlns=\"{S3_NS}\"><Name>{BUCKET}</Name><Prefix>{prefix}</Prefix><MaxKeys>{max_keys}</MaxKeys><IsTruncated>{truncated}</IsTruncated>");
            for key in &keys {
                xml.push_str(&format!(
                    "<Contents><Key>{key}</Key><LastModified>2026-01-01T00:00:00.000Z</LastModified><ETag>&quot;etag&quot;</ETag><Size>1</Size><StorageClass>STANDARD</StorageClass></Contents>"
                ));
            }
            if truncated {
                xml.push_str("<NextContinuationToken>opaque-token</NextContinuationToken>");
            }
            xml.push_str("</ListBucketResult>");
            return (StatusCode::OK, xml).into_response();
        }
        let matching: Vec<(&String, &Vec<u8>)> = guard
            .objects
            .iter()
            .filter(|(key, _)| key.starts_with(prefix))
            .filter(|(key, _)| start_after.is_none_or(|after| key.as_str() > after))
            .collect();
        let truncated = matching.len() > max_keys;
        let mut xml = format!("<?xml version=\"1.0\" encoding=\"UTF-8\"?><ListBucketResult xmlns=\"{S3_NS}\"><Name>{BUCKET}</Name><Prefix>{prefix}</Prefix><MaxKeys>{max_keys}</MaxKeys><IsTruncated>{truncated}</IsTruncated>");
        for (key, bytes) in matching.iter().take(max_keys) {
            xml.push_str(&format!(
                "<Contents><Key>{key}</Key><LastModified>2026-01-01T00:00:00.000Z</LastModified><ETag>&quot;etag&quot;</ETag><Size>{}</Size><StorageClass>STANDARD</StorageClass></Contents>",
                bytes.len()
            ));
        }
        if truncated {
            xml.push_str("<NextContinuationToken>opaque-token</NextContinuationToken>");
        }
        xml.push_str("</ListBucketResult>");
        (StatusCode::OK, xml).into_response()
    }

    async fn object(
        State(state): State<SharedState>,
        Path((bucket, key)): Path<(String, String)>,
        method: Method,
        uri: Uri,
        headers: HeaderMap,
        body: Bytes,
    ) -> Response {
        let mut guard = state.lock().unwrap();
        let addr = guard.addr.expect("address recorded at spawn");
        if let Err(response) = gate(&mut guard, addr, &method, &uri, &headers, &body) {
            return response;
        }
        if bucket != BUCKET {
            return s3_error(StatusCode::NOT_FOUND, "NoSuchBucket", "");
        }
        match method {
            Method::PUT => {
                if guard.faults.deny_put {
                    return s3_error(StatusCode::FORBIDDEN, "AccessDenied", "");
                }
                let provided = headers
                    .get("content-md5")
                    .and_then(|value| value.to_str().ok());
                if provided != Some(content_md5(&body).as_str()) {
                    return s3_error(StatusCode::BAD_REQUEST, "BadDigest", "");
                }
                let header = |name| {
                    headers
                        .get(name)
                        .and_then(|value| value.to_str().ok())
                        .unwrap_or_default()
                        .to_owned()
                };
                guard.last_put_metadata = Some((header("content-type"), header("cache-control")));
                guard.last_put_content_disposition = headers
                    .get("content-disposition")
                    .and_then(|value| value.to_str().ok())
                    .map(str::to_owned);
                match headers
                    .get("content-disposition")
                    .and_then(|value| value.to_str().ok())
                {
                    Some(disposition) => {
                        guard
                            .dispositions
                            .insert(key.clone(), disposition.to_owned());
                    }
                    None => {
                        guard.dispositions.remove(&key);
                    }
                }
                guard.objects.insert(key, body.to_vec());
                StatusCode::OK.into_response()
            }
            Method::GET => {
                let Some(bytes) = guard.objects.get(&key).cloned() else {
                    return s3_error(StatusCode::NOT_FOUND, "NoSuchKey", "");
                };
                if guard.faults.oversize_next_get {
                    guard.faults.oversize_next_get = false;
                    return (
                        StatusCode::OK,
                        vec![0u8; (super::MAX_OBJECT_BYTES + 1) as usize],
                    )
                        .into_response();
                }
                if guard.faults.corrupt_next_get {
                    guard.faults.corrupt_next_get = false;
                    let mut corrupted = bytes;
                    match corrupted.first_mut() {
                        Some(byte) => *byte ^= 0xFF,
                        None => corrupted.push(0xFF),
                    }
                    return (StatusCode::OK, corrupted).into_response();
                }
                let mut response = (StatusCode::OK, bytes).into_response();
                if !guard.faults.drop_content_disposition {
                    let pairs = query_pairs(&uri);
                    let disposition = query_one(&pairs, "response-content-disposition")
                        .map(str::to_owned)
                        .or_else(|| {
                            if guard.faults.ignore_stored_content_disposition {
                                None
                            } else {
                                guard.dispositions.get(&key).cloned()
                            }
                        });
                    if let Some(value) = disposition {
                        if let Ok(value) = axum::http::HeaderValue::from_str(&value) {
                            response.headers_mut().insert("content-disposition", value);
                        }
                    }
                }
                response
            }
            Method::DELETE => {
                if guard.faults.deny_delete {
                    return s3_error(StatusCode::FORBIDDEN, "AccessDenied", "");
                }
                guard.objects.remove(&key);
                guard.dispositions.remove(&key);
                StatusCode::NO_CONTENT.into_response()
            }
            _ => s3_error(StatusCode::METHOD_NOT_ALLOWED, "MethodNotAllowed", ""),
        }
    }

    const S3_NS: &str = "http://s3.amazonaws.com/doc/2006-03-01/";

    fn content_md5(bytes: &[u8]) -> String {
        base64::engine::general_purpose::STANDARD.encode(Md5::digest(bytes))
    }

    // The adapter and this fake both hash with the `md-5` crate, so pin a
    // known RFC 1864 value: a crate upgrade must not change what S3 sees.
    #[test]
    fn content_md5_matches_a_known_rfc_1864_value() {
        assert_eq!(content_md5(b"hello world"), "XrY7u+Ae7tCTyyK7j1rNww==");
    }
}

#[cfg(test)]
mod transport_tests {
    use super::fake_server::{FakeS3Server, ACCESS_KEY, SECRET_KEY};
    use super::*;
    use axum::http::StatusCode;
    use threestrands_sync_envelope::{sign_device_head, DeviceHead, SigningKey};
    use threestrands_sync_transport::conformance;

    fn open(server: &FakeS3Server, instance_id: &str, prefix: &str) -> S3Transport {
        S3Transport::new(
            instance_id,
            &server.config(prefix),
            &FakeS3Server::credentials(),
        )
        .unwrap()
    }

    fn signed_head(signing_key: &SigningKey, device: [u8; 16], sequence: u64) -> SignedDeviceHead {
        let head = DeviceHead {
            sync_space_id: b"space".to_vec(),
            device_id: DeviceId::from_bytes(device),
            epoch: 1,
            state_sequence: sequence,
            state_cid: Some(
                "bafkreifzjut3te2nhyekklss27nh3k72ysco7y32koao5eei66wof36n5e".to_string(),
            ),
            published_at_ms: 0,
        };
        sign_device_head(signing_key, head).unwrap()
    }

    /// Asserts nothing secret or signature-bearing leaked into `text`.
    fn assert_no_secrets(text: &str, token: Option<&str>) {
        assert!(!text.contains(SECRET_KEY), "secret leaked: {text}");
        assert!(!text.contains("Signature="), "signature leaked: {text}");
        assert!(
            !text.contains("Credential="),
            "credential scope leaked: {text}"
        );
        if let Some(token) = token {
            assert!(!text.contains(token), "session token leaked: {text}");
        }
    }

    #[tokio::test]
    async fn passes_the_shared_conformance_suite() {
        let server_a = FakeS3Server::spawn().await;
        let server_b = FakeS3Server::spawn().await;
        conformance::run_all(&open(&server_a, "a", ""), &open(&server_b, "b", "")).await;
    }

    #[tokio::test]
    async fn passes_the_shared_conformance_suite_under_a_prefix() {
        let server = FakeS3Server::spawn().await;
        conformance::run_all(
            &open(&server, "a", "team/one"),
            &open(&server, "b", "team/two"),
        )
        .await;
        assert!(server
            .state()
            .objects
            .keys()
            .all(|key| key.starts_with("team/")));
    }

    #[tokio::test]
    async fn a_wrong_secret_is_an_authentication_error_that_leaks_nothing() {
        let server = FakeS3Server::spawn().await;
        server.state().faults.echo_request_in_errors = true;
        let mut credentials = FakeS3Server::credentials();
        credentials.secret_access_key = "the-wrong-secret".to_string();
        let transport = S3Transport::new("s3", &server.config(""), &credentials).unwrap();
        let error = transport
            .put_object(&Cid::for_bytes(b"x"), b"x")
            .await
            .unwrap_err();
        assert!(
            matches!(error, TransportError::Authentication(_)),
            "{error:?}"
        );
        let text = error.to_string();
        assert_no_secrets(&text, None);
        assert!(!text.contains("the-wrong-secret"));
        assert!(!text.contains(ACCESS_KEY));
    }

    #[tokio::test]
    async fn a_session_token_is_signed_and_required_when_configured() {
        let server = FakeS3Server::spawn().await;
        server.state().session_token = Some("session-token-abc".to_string());
        let cid = Cid::for_bytes(b"with token");

        let without = open(&server, "s3", "");
        assert!(matches!(
            without.put_object(&cid, b"with token").await,
            Err(TransportError::Authentication(_))
        ));

        let mut credentials = FakeS3Server::credentials();
        credentials.session_token = Some("session-token-abc".to_string());
        let with = S3Transport::new("s3", &server.config(""), &credentials).unwrap();
        with.put_object(&cid, b"with token").await.unwrap();
        assert_eq!(with.get_object(&cid).await.unwrap(), b"with token");
    }

    #[tokio::test]
    async fn provider_errors_echoing_the_request_never_leak_signatures_or_tokens() {
        let server = FakeS3Server::spawn().await;
        server.state().session_token = Some("session-token-abc".to_string());
        server.state().faults.echo_request_in_errors = true;
        let mut credentials = FakeS3Server::credentials();
        credentials.session_token = Some("session-token-abc".to_string());
        let transport = S3Transport::new("s3", &server.config(""), &credentials).unwrap();

        for (status, code) in [
            (StatusCode::FORBIDDEN, "AccessDenied"),
            (StatusCode::INTERNAL_SERVER_ERROR, "InternalError"),
            (StatusCode::SERVICE_UNAVAILABLE, "SlowDown"),
            (StatusCode::BAD_REQUEST, "InvalidArgument"),
        ] {
            server.state().faults.fail_next = Some((3, status, code));
            let errors = [
                transport
                    .put_object(&Cid::for_bytes(b"e"), b"e")
                    .await
                    .unwrap_err()
                    .to_string(),
                transport
                    .get_object(&Cid::for_bytes(b"e"))
                    .await
                    .unwrap_err()
                    .to_string(),
                transport.scan(None).await.unwrap_err().to_string(),
            ];
            for text in errors {
                assert_no_secrets(&text, Some("session-token-abc"));
            }
        }
        let report = {
            server.state().faults.fail_next = Some((1, StatusCode::FORBIDDEN, "AccessDenied"));
            transport.probe().await
        };
        assert_no_secrets(
            report.error.as_deref().unwrap_or_default(),
            Some("session-token-abc"),
        );
    }

    #[tokio::test]
    async fn network_errors_strip_the_endpoint_url() {
        // Bind then drop a listener so the port is closed.
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        drop(listener);
        let mut config = FakeS3Server::spawn().await.config("");
        config.endpoint = format!("http://{addr}");
        let mut credentials = FakeS3Server::credentials();
        credentials.session_token = Some("session-token-abc".to_string());
        let transport = S3Transport::new("s3", &config, &credentials).unwrap();

        let error = transport
            .get_object(&Cid::for_bytes(b"n"))
            .await
            .unwrap_err();
        assert!(matches!(error, TransportError::Transient(_)), "{error:?}");
        assert_no_secrets(&error.to_string(), Some("session-token-abc"));
        assert!(
            !error.to_string().contains("127.0.0.1"),
            "URL leaked: {error}"
        );

        let report = transport.probe().await;
        assert!(!report.reachable);
        assert_no_secrets(report.error.as_deref().unwrap(), Some("session-token-abc"));
    }

    #[tokio::test]
    async fn rejects_a_redirect_rather_than_following_it() {
        let server = FakeS3Server::spawn().await;
        let transport = open(&server, "s3", "");
        server.state().faults.redirect_next = true;
        let before = server.state().faults.requests;
        let error = transport
            .get_object(&Cid::for_bytes(b"r"))
            .await
            .unwrap_err();
        assert!(matches!(error, TransportError::Permanent(_)), "{error:?}");
        assert!(error.to_string().contains("redirect"));
        assert_eq!(
            server.state().faults.requests,
            before + 1,
            "the redirect must not be followed"
        );
    }

    #[tokio::test]
    async fn corrupted_and_oversized_responses_are_rejected() {
        let server = FakeS3Server::spawn().await;
        let transport = open(&server, "s3", "");
        let cid = Cid::for_bytes(b"integrity");
        transport.put_object(&cid, b"integrity").await.unwrap();

        server.state().faults.corrupt_next_get = true;
        assert!(matches!(
            transport.get_object(&cid).await,
            Err(TransportError::Corruption(_))
        ));

        server.state().faults.oversize_next_get = true;
        assert!(matches!(
            transport.get_object(&cid).await,
            Err(TransportError::Corruption(_))
        ));

        assert_eq!(transport.get_object(&cid).await.unwrap(), b"integrity");
    }

    #[tokio::test]
    async fn refuses_to_upload_an_object_over_the_size_limit() {
        let server = FakeS3Server::spawn().await;
        let transport = open(&server, "s3", "");
        let bytes = vec![0u8; (MAX_OBJECT_BYTES + 1) as usize];
        assert!(matches!(
            transport.put_object(&Cid::for_bytes(&bytes), &bytes).await,
            Err(TransportError::Permanent(_))
        ));
        assert!(server.state().objects.is_empty());
    }

    #[tokio::test]
    async fn throttling_and_outages_are_retryable_not_permanent() {
        let server = FakeS3Server::spawn().await;
        let transport = open(&server, "s3", "");
        let cid = Cid::for_bytes(b"retry");

        server.state().faults.fail_next = Some((1, StatusCode::SERVICE_UNAVAILABLE, "SlowDown"));
        assert!(matches!(
            transport.put_object(&cid, b"retry").await,
            Err(TransportError::Quota(_))
        ));
        server.state().faults.fail_next =
            Some((1, StatusCode::INTERNAL_SERVER_ERROR, "InternalError"));
        assert!(matches!(
            transport.put_object(&cid, b"retry").await,
            Err(TransportError::Transient(_))
        ));
        server.state().faults.fail_next = Some((1, StatusCode::FORBIDDEN, "RequestTimeTooSkewed"));
        match transport.put_object(&cid, b"retry").await {
            Err(TransportError::Authentication(message)) => assert!(message.contains("clock")),
            other => panic!("unexpected {other:?}"),
        }
        transport.put_object(&cid, b"retry").await.unwrap();
    }

    #[tokio::test]
    async fn heads_round_trip_and_skip_missing_or_malformed_ones() {
        let server = FakeS3Server::spawn().await;
        let transport = open(&server, "s3", "p");
        let signing_key = SigningKey::generate(&mut os_rng());

        let head = signed_head(&signing_key, [1; 16], 4);
        transport.publish_head(&head).await.unwrap();
        // Republishing replaces the device's head.
        let newer = signed_head(&signing_key, [1; 16], 5);
        transport.publish_head(&newer).await.unwrap();

        let malformed = DeviceId::from_bytes([2; 16]);
        server
            .state()
            .objects
            .insert(transport.head_key(&malformed), b"not a head".to_vec());

        let known = [
            HeadLocator {
                device_id: DeviceId::from_bytes([1; 16]),
                remote_id: None,
            },
            HeadLocator {
                device_id: malformed,
                remote_id: None,
            },
            HeadLocator {
                device_id: DeviceId::from_bytes([3; 16]),
                remote_id: None,
            },
        ];
        let heads = transport.resolve_heads(&known).await.unwrap();
        assert_eq!(heads.len(), 1);
        assert_eq!(heads[0].head.state_sequence, 5);
    }

    #[tokio::test]
    async fn scan_pages_with_start_after_skips_foreign_keys_and_rejects_unknown_cursors() {
        let server = FakeS3Server::spawn().await;
        let transport = open(&server, "s3", "");
        let mut expected = Vec::new();
        {
            let mut state = server.state();
            for index in 0..(SCAN_PAGE_SIZE + 17) {
                let bytes = format!("scan {index}").into_bytes();
                let cid = Cid::for_bytes(&bytes);
                state
                    .objects
                    .insert(transport.object_key(&cid).unwrap(), bytes);
                expected.push(cid);
            }
            // Keys that must never surface as objects.
            state.objects.insert(
                "threestrands-sync/objects/zz/not-a-cid.block".to_string(),
                vec![1],
            );
            state.objects.insert(
                "threestrands-sync/objects/ab/abcdefghij.tmp".to_string(),
                vec![1],
            );
            state
                .objects
                .insert("threestrands-sync/heads/00.head".to_string(), vec![1]);
            state.objects.insert("unrelated/file".to_string(), vec![1]);
        }

        let mut seen = Vec::new();
        let mut cursor: Option<String> = None;
        let mut pages = 0;
        loop {
            let page = transport.scan(cursor.as_deref()).await.unwrap().unwrap();
            pages += 1;
            seen.extend(page.objects.into_iter().map(|object| object.cid));
            match page.next_cursor {
                Some(next) => cursor = Some(next),
                None => break,
            }
        }
        assert_eq!(pages, 2);
        seen.sort();
        expected.sort();
        assert_eq!(seen, expected);

        assert_eq!(
            transport
                .scan(Some("opaque-continuation-token"))
                .await
                .unwrap(),
            None
        );
        assert_eq!(
            transport
                .scan(Some("threestrands-sync/heads/x"))
                .await
                .unwrap(),
            None
        );
    }

    #[tokio::test]
    async fn deleting_corpus_data_stays_inside_the_prefix() {
        let server = FakeS3Server::spawn().await;
        let transport = open(&server, "s3", "mine");
        for index in 0..3 {
            let bytes = format!("corpus {index}").into_bytes();
            transport
                .put_object(&Cid::for_bytes(&bytes), &bytes)
                .await
                .unwrap();
        }
        transport
            .publish_head(&signed_head(
                &SigningKey::generate(&mut os_rng()),
                [9; 16],
                1,
            ))
            .await
            .unwrap();
        {
            let mut state = server.state();
            state
                .objects
                .insert("mine/other-app/file".to_string(), vec![1]);
            state
                .objects
                .insert("mine-too/threestrands-sync/objects/x".to_string(), vec![1]);
            state
                .objects
                .insert("threestrands-sync/heads/root.head".to_string(), vec![1]);
        }
        let size = transport.corpus_size_bytes().await.unwrap();
        assert!(size > 0);

        transport.delete_all_corpus_data().await.unwrap();

        let remaining: Vec<String> = server.state().objects.keys().cloned().collect();
        assert_eq!(
            remaining,
            vec![
                "mine-too/threestrands-sync/objects/x".to_string(),
                "mine/other-app/file".to_string(),
                "threestrands-sync/heads/root.head".to_string(),
            ]
        );
        assert_eq!(transport.corpus_size_bytes().await.unwrap(), 0);
    }

    #[tokio::test]
    async fn probe_reports_full_access_and_leaves_nothing_behind() {
        let server = FakeS3Server::spawn().await;
        server.state().faults.versioning_status = Some("Suspended");
        let report = open(&server, "s3", "").probe().await;
        assert_eq!(
            report,
            S3ProbeReport {
                reachable: true,
                can_list: true,
                can_write: true,
                can_read: true,
                can_delete: true,
                versioning_enabled: Some(false),
                error: None,
            }
        );
        assert!(server.state().objects.is_empty());
    }

    #[tokio::test]
    async fn probe_reports_versioning_when_enabled_and_unknown_when_denied() {
        let server = FakeS3Server::spawn().await;
        server.state().faults.versioning_status = Some("Enabled");
        assert_eq!(
            open(&server, "s3", "").probe().await.versioning_enabled,
            Some(true)
        );
        server.state().faults.versioning_status = None;
        assert_eq!(
            open(&server, "s3", "").probe().await.versioning_enabled,
            None
        );
    }

    #[tokio::test]
    async fn probe_explains_a_missing_permission() {
        let server = FakeS3Server::spawn().await;
        server.state().faults.deny_delete = true;
        let report = open(&server, "s3", "").probe().await;
        assert!(report.can_list && report.can_write && report.can_read);
        assert!(!report.can_delete);
        assert!(report.error.as_deref().unwrap().contains("AccessDenied"));

        server.state().faults.deny_delete = false;
        server.state().faults.deny_put = true;
        let report = open(&server, "s3", "").probe().await;
        assert!(report.can_list);
        assert!(!report.can_write && !report.can_read);

        let mut credentials = FakeS3Server::credentials();
        credentials.secret_access_key = "wrong".to_string();
        let report = S3Transport::new("s3", &server.config(""), &credentials)
            .unwrap()
            .probe()
            .await;
        assert!(report.reachable);
        assert!(!report.can_list);
    }

    #[tokio::test]
    async fn health_reflects_whether_the_key_can_list() {
        let server = FakeS3Server::spawn().await;
        assert_eq!(
            open(&server, "s3", "").health().await.unwrap(),
            TransportHealth::Healthy
        );
        let mut credentials = FakeS3Server::credentials();
        credentials.secret_access_key = "wrong".to_string();
        let transport = S3Transport::new("s3", &server.config(""), &credentials).unwrap();
        assert!(matches!(
            transport.health().await.unwrap(),
            TransportHealth::Unavailable(_)
        ));
    }

    #[tokio::test]
    async fn an_oversize_listing_page_is_refused_before_parsing() {
        let server = FakeS3Server::spawn().await;
        server.state().faults.oversize_list_next = true;
        let error = open(&server, "s3", "").scan(None).await.unwrap_err();
        assert!(matches!(error, TransportError::Corruption(_)), "{error:?}");
    }

    #[tokio::test]
    async fn a_listing_page_with_more_keys_than_requested_is_refused() {
        let server = FakeS3Server::spawn().await;
        server.state().faults.extra_list_keys = true;
        let error = open(&server, "s3", "").scan(None).await.unwrap_err();
        assert!(matches!(error, TransportError::Corruption(_)), "{error:?}");
    }

    #[tokio::test]
    async fn a_listing_that_does_not_advance_is_refused_instead_of_looping() {
        let server = FakeS3Server::spawn().await;
        server.state().faults.stuck_list_page = true;
        let error = open(&server, "s3", "")
            .corpus_size_bytes()
            .await
            .unwrap_err();
        assert!(matches!(error, TransportError::Corruption(_)), "{error:?}");
        // Two pages fetch at most: the repeat is detected on the second.
        assert!(server.state().faults.requests <= 3);
    }

    #[tokio::test]
    async fn an_infinite_listing_is_bounded_by_the_aggregate_key_cap() {
        let server = FakeS3Server::spawn().await;
        server.state().faults.infinite_list_pages = true;
        let error = open(&server, "s3", "")
            .corpus_size_bytes()
            .await
            .unwrap_err();
        assert!(matches!(error, TransportError::Corruption(_)), "{error:?}");
        assert!(server.state().faults.list_page_count < MAX_CORPUS_LIST_PAGES);
    }

    #[tokio::test]
    async fn an_oversize_versioning_reply_reads_as_unknown() {
        let server = FakeS3Server::spawn().await;
        server.state().faults.versioning_status = Some("Enabled");
        server.state().faults.oversize_versioning = true;
        let report = open(&server, "s3", "").probe().await;
        assert!(report.can_list && report.can_write && report.can_read && report.can_delete);
        assert_eq!(report.versioning_enabled, None);
    }

    #[tokio::test]
    async fn one_failing_connector_never_blocks_another() {
        let healthy = FakeS3Server::spawn().await;
        let failing = FakeS3Server::spawn().await;
        failing.state().faults.fail_next = Some((
            usize::MAX,
            StatusCode::INTERNAL_SERVER_ERROR,
            "InternalError",
        ));
        let cid = Cid::for_bytes(b"independent");
        assert!(open(&failing, "bad", "")
            .put_object(&cid, b"independent")
            .await
            .is_err());
        open(&healthy, "good", "")
            .put_object(&cid, b"independent")
            .await
            .unwrap();
    }

    /// A corpus written by the folder adapter, copied byte for byte into a
    /// bucket, reads back through the S3 adapter — the layouts match.
    #[tokio::test]
    async fn reads_a_corpus_copied_from_a_sync_folder() {
        let folder_dir = crate::test_util::TempDir::named("threestrands-s3-portability");
        let folder_path = folder_dir.path().to_path_buf();
        let folder = crate::sync_folder::SyncFolderTransport::open("folder", &folder_path)
            .await
            .unwrap();
        let mut cids = Vec::new();
        for index in 0..5 {
            let bytes = format!("portable {index}").into_bytes();
            let cid = Cid::for_bytes(&bytes);
            folder.put_object(&cid, &bytes).await.unwrap();
            cids.push(cid);
        }
        let signing_key = SigningKey::generate(&mut os_rng());
        folder
            .publish_head(&signed_head(&signing_key, [7; 16], 3))
            .await
            .unwrap();

        let server = FakeS3Server::spawn().await;
        fn copy_tree(
            dir: &std::path::Path,
            base: &std::path::Path,
            objects: &mut std::collections::BTreeMap<String, Vec<u8>>,
        ) {
            for entry in std::fs::read_dir(dir).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    copy_tree(&path, base, objects);
                } else {
                    let key = path
                        .strip_prefix(base)
                        .unwrap()
                        .to_string_lossy()
                        .replace('\\', "/");
                    objects.insert(key, std::fs::read(&path).unwrap());
                }
            }
        }
        copy_tree(&folder_path, &folder_path, &mut server.state().objects);

        let transport = open(&server, "s3", "");
        for cid in &cids {
            transport.get_object(cid).await.unwrap();
        }
        let mut scanned: Vec<Cid> = transport
            .scan(None)
            .await
            .unwrap()
            .unwrap()
            .objects
            .into_iter()
            .map(|object| object.cid)
            .collect();
        scanned.sort();
        cids.sort();
        assert_eq!(scanned, cids);
        let heads = transport
            .resolve_heads(&[HeadLocator {
                device_id: DeviceId::from_bytes([7; 16]),
                remote_id: None,
            }])
            .await
            .unwrap();
        assert_eq!(heads.len(), 1);
        assert_eq!(heads[0].head.state_sequence, 3);
    }
}

#[cfg(test)]
mod publishing_tests {
    use super::*;

    #[tokio::test]
    async fn note_publishing_writes_and_replaces_one_cache_controlled_html_object() {
        let server = fake_server::FakeS3Server::spawn().await;
        let s3 = S3Transport::new(
            "published-pages",
            &server.config("public-pages"),
            &fake_server::FakeS3Server::credentials(),
        )
        .unwrap();
        let publisher = S3PublicationTransport {
            s3,
            prefix: "public-pages".into(),
        };
        let id = uuid::Uuid::new_v4();
        let key = format!("public-pages/{id}.html");
        let private_key = "public-pages/threestrands-sync/objects/private.block";
        server
            .state()
            .objects
            .insert(private_key.into(), b"private".to_vec());

        publisher.publish(id, b"<h1>March</h1>").await.unwrap();
        assert_eq!(server.state().objects.get(&key).unwrap(), b"<h1>March</h1>");
        assert_eq!(
            server.state().last_put_metadata,
            Some(("text/html; charset=utf-8".into(), "no-store".into()))
        );

        server.state().faults.deny_put = true;
        assert!(publisher.publish(id, b"<h1>April</h1>").await.is_err());
        assert_eq!(server.state().objects.get(&key).unwrap(), b"<h1>March</h1>");
        server.state().faults.deny_put = false;
        publisher.publish(id, b"<h1>April</h1>").await.unwrap();
        assert_eq!(server.state().objects.get(&key).unwrap(), b"<h1>April</h1>");

        publisher.unpublish(id).await.unwrap();
        publisher.unpublish(id).await.unwrap();
        let state = server.state();
        assert_eq!(state.objects.len(), 1);
        assert_eq!(state.objects.get(private_key).unwrap(), b"private");
    }

    fn publisher(server: &fake_server::FakeS3Server, prefix: &str) -> S3PublicationTransport {
        publisher_with_credentials(server, prefix, &fake_server::FakeS3Server::credentials())
    }

    fn publisher_with_credentials(
        server: &fake_server::FakeS3Server,
        prefix: &str,
        credentials: &S3Credentials,
    ) -> S3PublicationTransport {
        let s3 = S3Transport::new("published-pages", &server.config(prefix), credentials).unwrap();
        S3PublicationTransport {
            s3,
            prefix: prefix.into(),
        }
    }

    fn assert_no_secrets(text: &str, token: Option<&str>) {
        assert!(
            !text.contains(fake_server::SECRET_KEY),
            "secret leaked: {text}"
        );
        assert!(!text.contains("Signature="), "signature leaked: {text}");
        assert!(
            !text.contains("Credential="),
            "credential scope leaked: {text}"
        );
        if let Some(token) = token {
            assert!(!text.contains(token), "session token leaked: {text}");
        }
    }

    fn query_value(url: &url::Url, name: &str) -> Option<String> {
        url.query_pairs()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.into_owned())
    }

    #[test]
    fn content_disposition_encodes_download_names() {
        assert_eq!(
            content_disposition("report.pdf"),
            r#"attachment; filename="report.pdf"; filename*=UTF-8''report.pdf"#
        );
        assert_eq!(
            content_disposition("café ☕.pdf"),
            "attachment; filename=\"caf_ _.pdf\"; \
             filename*=UTF-8''caf%C3%A9%20%E2%98%95.pdf"
        );
        assert_eq!(
            content_disposition("my report.pdf"),
            r#"attachment; filename="my report.pdf"; filename*=UTF-8''my%20report.pdf"#
        );
        assert_eq!(
            content_disposition("a\"b;c.txt"),
            r#"attachment; filename="a_b;c.txt"; filename*=UTF-8''a%22b%3Bc.txt"#
        );
        assert_eq!(
            content_disposition("a\\b.txt"),
            r#"attachment; filename="a_b.txt"; filename*=UTF-8''a_b.txt"#
        );
        let crlf = content_disposition("evil\r\nname.txt");
        assert_eq!(
            crlf,
            r#"attachment; filename="evil__name.txt"; filename*=UTF-8''evil__name.txt"#
        );
        assert!(!crlf.contains('\r') && !crlf.contains('\n'));
        assert_eq!(
            content_disposition(""),
            r#"attachment; filename="attachment"; filename*=UTF-8''attachment"#
        );
        let long = content_disposition(&format!("{}.txt", "a".repeat(251)));
        assert!(long.contains("%E2%80%A6"), "{long}");
        assert!(!long.contains(&"a".repeat(250)), "{long}");
    }

    #[test]
    fn shared_keys_are_siblings_of_the_publishing_prefix() {
        let server_config = S3Config {
            endpoint: "https://s3.example.com".into(),
            region: "us-east-1".into(),
            bucket: "sync-bucket".into(),
            prefix: "notes".into(),
            path_style: false,
            label: None,
        };
        let publisher = S3PublicationTransport {
            s3: S3Transport::new(
                "published-pages",
                &server_config,
                &fake_server::FakeS3Server::credentials(),
            )
            .unwrap(),
            prefix: "team/notes".into(),
        };
        assert_eq!(publisher.shared_prefix(), "team/notes-shared-files");
        let id = uuid::Uuid::new_v4();
        let key = publisher.shared_key(id);
        assert_eq!(key, format!("team/notes-shared-files/{id}"));
        assert!(publisher.validate_shared_key(&key).is_ok());
        for foreign in [
            "team/notes/page.html",
            "team/notes-shared-files/not-a-uuid",
            &format!("{key}/extra"),
            &format!("/{key}"),
        ] {
            assert!(publisher.validate_shared_key(foreign).is_err(), "{foreign}");
        }
    }

    #[test]
    fn derived_public_url_replaces_only_the_publishing_prefix() {
        let config = S3Config {
            endpoint: "https://s3.example.com".into(),
            region: "us-east-1".into(),
            bucket: "sync-bucket".into(),
            prefix: "notes".into(),
            path_style: false,
            label: None,
        };
        let publisher = S3PublicationTransport {
            s3: S3Transport::new(
                "published-pages",
                &config,
                &fake_server::FakeS3Server::credentials(),
            )
            .unwrap(),
            prefix: "notes".into(),
        };
        let id = uuid::Uuid::new_v4();
        let key = publisher.shared_key(id);
        assert_eq!(
            publisher
                .derived_public_shared_url("https://pub.example/notes/", &key)
                .unwrap()
                .unwrap()
                .as_str(),
            format!("https://pub.example/notes-shared-files/{id}")
        );
        assert_eq!(
            publisher
                .derived_public_shared_url("https://pub.example/other", &key)
                .unwrap(),
            None
        );
    }

    #[tokio::test]
    async fn upload_shared_signs_the_download_headers() {
        let server = fake_server::FakeS3Server::spawn().await;
        let publisher = publisher(&server, "notes");
        let id = uuid::Uuid::new_v4();
        let key = publisher
            .upload_shared(id, b"hello share", "café.pdf")
            .await
            .unwrap();
        assert_eq!(key, format!("notes-shared-files/{id}"));
        let state = server.state();
        assert_eq!(state.objects.get(&key).unwrap(), b"hello share");
        assert_eq!(
            state.last_put_metadata,
            Some((
                "application/octet-stream".into(),
                "private, no-store".into()
            ))
        );
        assert_eq!(
            state.last_put_content_disposition,
            Some(content_disposition("café.pdf"))
        );
    }

    #[tokio::test]
    async fn shared_uploads_have_their_own_size_limit() {
        assert_eq!(MAX_OBJECT_BYTES, 8 * 1024 * 1024);
        assert_eq!(MAX_SHARED_OBJECT_BYTES, 25 * 1024 * 1024);
        let server = fake_server::FakeS3Server::spawn().await;
        let publisher = publisher(&server, "notes");

        // Above the sync limit, below the share limit: accepted.
        let mid = vec![7u8; (MAX_OBJECT_BYTES + 1) as usize];
        publisher
            .upload_shared(uuid::Uuid::new_v4(), &mid, "mid.bin")
            .await
            .unwrap();
        // Exactly at the share limit: accepted.
        let at = vec![9u8; MAX_SHARED_OBJECT_BYTES as usize];
        publisher
            .upload_shared(uuid::Uuid::new_v4(), &at, "at.bin")
            .await
            .unwrap();
        // One byte over: refused before anything is sent.
        let before = server.state().objects.len();
        let over = vec![11u8; (MAX_SHARED_OBJECT_BYTES + 1) as usize];
        let error = publisher
            .upload_shared(uuid::Uuid::new_v4(), &over, "over.bin")
            .await
            .unwrap_err();
        assert!(matches!(error, TransportError::Permanent(_)), "{error:?}");
        assert_eq!(server.state().objects.len(), before);
    }

    #[tokio::test]
    async fn presigned_links_carry_expiry_and_disposition_and_download() {
        let server = fake_server::FakeS3Server::spawn().await;
        let publisher = publisher(&server, "notes");
        let key = publisher
            .upload_shared(uuid::Uuid::new_v4(), b"download me", "café.pdf")
            .await
            .unwrap();

        for expiry in [86_400_u64, 259_200, 604_800] {
            let url = publisher
                .presign_shared(&key, "café.pdf", expiry, LinkDownloadName::InLink)
                .unwrap();
            assert_eq!(
                query_value(&url, "X-Amz-Expires").as_deref(),
                Some(expiry.to_string().as_str())
            );
            assert_eq!(
                query_value(&url, "response-content-disposition").as_deref(),
                Some(content_disposition("café.pdf").as_str())
            );
            assert!(query_value(&url, "X-Amz-Signature").is_some());
            assert_eq!(query_value(&url, "X-Amz-Security-Token"), None);
        }

        assert!(publisher
            .presign_shared(
                &key,
                "café.pdf",
                MAX_PRESIGN_EXPIRY_SECONDS + 1,
                LinkDownloadName::InLink
            )
            .is_err());
        assert!(publisher
            .presign_shared(&key, "café.pdf", 0, LinkDownloadName::InLink)
            .is_err());
        assert!(publisher
            .presign_shared(
                "notes/other.html",
                "café.pdf",
                86_400,
                LinkDownloadName::InLink
            )
            .is_err());

        let url = publisher
            .presign_shared(&key, "café.pdf", 259_200, LinkDownloadName::InLink)
            .unwrap();
        let response = reqwest::get(url.clone()).await.unwrap();
        assert!(response.status().is_success());
        let disposition = response
            .headers()
            .get("content-disposition")
            .and_then(|value| value.to_str().ok())
            .unwrap()
            .to_owned();
        assert!(disposition.starts_with("attachment"), "{disposition}");
        assert_eq!(response.bytes().await.unwrap().as_ref(), b"download me");

        // A tampered expiry no longer matches the signature.
        let tampered = url::Url::parse(
            &url.as_str()
                .replace("X-Amz-Expires=259200", "X-Amz-Expires=999999"),
        )
        .unwrap();
        let refused = reqwest::get(tampered).await.unwrap();
        assert_eq!(refused.status().as_u16(), 403);
    }

    #[tokio::test]
    async fn stored_name_links_leave_the_override_out_and_stay_signed() {
        let server = fake_server::FakeS3Server::spawn().await;
        let publisher = publisher(&server, "notes");
        let key = publisher
            .upload_shared(uuid::Uuid::new_v4(), b"download me", "café.pdf")
            .await
            .unwrap();
        let long = publisher
            .presign_shared(&key, "café.pdf", 259_200, LinkDownloadName::InLink)
            .unwrap();
        let short = publisher
            .presign_shared(&key, "café.pdf", 259_200, LinkDownloadName::Stored)
            .unwrap();
        assert_eq!(query_value(&short, "response-content-disposition"), None);
        assert_eq!(
            query_value(&short, "X-Amz-Expires").as_deref(),
            Some("259200")
        );
        assert!(short.as_str().len() < long.as_str().len());

        let response = reqwest::get(short.clone()).await.unwrap();
        assert!(response.status().is_success());
        assert_eq!(
            response
                .headers()
                .get("content-disposition")
                .and_then(|value| value.to_str().ok()),
            Some(content_disposition("café.pdf").as_str())
        );
        assert_eq!(response.bytes().await.unwrap().as_ref(), b"download me");

        // Adding an override the link was not signed with is refused.
        let mut tampered = short.clone();
        tampered
            .query_pairs_mut()
            .append_pair("response-content-disposition", "inline");
        assert_eq!(reqwest::get(tampered).await.unwrap().status().as_u16(), 403);
    }

    #[tokio::test]
    async fn delete_shared_removes_only_shared_files() {
        let server = fake_server::FakeS3Server::spawn().await;
        let publisher = publisher(&server, "notes");
        let key = publisher
            .upload_shared(uuid::Uuid::new_v4(), b"bye", "bye.txt")
            .await
            .unwrap();
        publisher.delete_shared(&key).await.unwrap();
        assert!(!server.state().objects.contains_key(&key));
        // Deleting an absent shared file still succeeds.
        publisher.delete_shared(&key).await.unwrap();
        assert!(publisher.delete_shared("notes/page.html").await.is_err());
    }

    #[tokio::test]
    async fn session_token_credentials_are_refused_for_sharing() {
        let server = fake_server::FakeS3Server::spawn().await;
        const TOKEN: &str = "session-token-abc";
        server.state().session_token = Some(TOKEN.to_string());
        let mut credentials = fake_server::FakeS3Server::credentials();
        credentials.session_token = Some(TOKEN.to_string());
        assert!(credentials.has_session_token());
        assert!(!fake_server::FakeS3Server::credentials().has_session_token());

        let publisher = publisher_with_credentials(&server, "notes", &credentials);
        assert!(publisher.has_session_token());

        let error = publisher
            .upload_shared(uuid::Uuid::new_v4(), b"x", "x.txt")
            .await
            .unwrap_err();
        let text = error.to_string();
        assert!(text.contains("long-lived"), "{text}");
        assert_no_secrets(&text, Some(TOKEN));

        let key = publisher.shared_key(uuid::Uuid::new_v4());
        let error = publisher
            .presign_shared(&key, "x.txt", 86_400, LinkDownloadName::Stored)
            .unwrap_err();
        let text = error.to_string();
        assert!(text.contains("long-lived"), "{text}");
        assert_no_secrets(&text, Some(TOKEN));

        let failure = publisher.privacy_check(None).await.unwrap_err();
        assert_eq!(failure.step, PrivacyCheckStep::Upload);
        assert_no_secrets(&failure.to_string(), Some(TOKEN));
        assert!(server.state().objects.is_empty());
    }

    #[tokio::test]
    async fn privacy_check_passes_a_private_bucket_and_cleans_up() {
        let server = fake_server::FakeS3Server::spawn().await;
        let publisher = publisher(&server, "notes");
        assert_eq!(
            publisher.privacy_check(None).await.unwrap(),
            LinkDownloadName::Stored
        );
        assert!(server.state().objects.is_empty());

        let public_base = format!("{}/{}/notes", server.endpoint(), fake_server::BUCKET);
        assert_eq!(
            publisher.privacy_check(Some(&public_base)).await.unwrap(),
            LinkDownloadName::Stored
        );
        assert!(server.state().objects.is_empty());
    }

    #[tokio::test]
    async fn privacy_check_keeps_the_name_in_links_when_stored_headers_are_ignored() {
        let server = fake_server::FakeS3Server::spawn().await;
        server.state().faults.ignore_stored_content_disposition = true;
        let publisher = publisher(&server, "notes");
        assert_eq!(
            publisher.privacy_check(None).await.unwrap(),
            LinkDownloadName::InLink
        );
        assert!(server.state().objects.is_empty());
    }

    #[test]
    fn link_download_name_round_trips_and_refuses_unknown_values() {
        for name in [LinkDownloadName::Stored, LinkDownloadName::InLink] {
            assert_eq!(LinkDownloadName::parse(name.as_str()), Some(name));
        }
        assert_eq!(LinkDownloadName::parse(""), None);
        assert_eq!(LinkDownloadName::parse("Stored"), None);
    }

    #[tokio::test]
    async fn privacy_check_refuses_a_public_endpoint_and_cleans_up() {
        let server = fake_server::FakeS3Server::spawn().await;
        server.state().faults.serve_unsigned_object_gets = true;
        let publisher = publisher(&server, "notes");
        let failure = publisher.privacy_check(None).await.unwrap_err();
        assert_eq!(failure.step, PrivacyCheckStep::UnsignedEndpoint);
        assert_no_secrets(&failure.to_string(), None);
        assert!(server.state().objects.is_empty());
    }

    #[tokio::test]
    async fn privacy_check_refuses_a_public_derived_address_and_cleans_up() {
        let server = fake_server::FakeS3Server::spawn().await;
        server.state().faults.serve_unsigned_object_gets = true;
        // The endpoint check passes; the derived public address serves.
        server.state().faults.unsigned_gets_to_skip = 1;
        let publisher = publisher(&server, "notes");
        let public_base = format!("{}/{}/notes", server.endpoint(), fake_server::BUCKET);
        let failure = publisher
            .privacy_check(Some(&public_base))
            .await
            .unwrap_err();
        assert_eq!(failure.step, PrivacyCheckStep::UnsignedPublicUrl);
        assert_no_secrets(&failure.to_string(), None);
        assert!(server.state().objects.is_empty());
    }

    #[tokio::test]
    async fn privacy_check_refuses_a_missing_disposition_and_cleans_up() {
        let server = fake_server::FakeS3Server::spawn().await;
        server.state().faults.drop_content_disposition = true;
        let publisher = publisher(&server, "notes");
        let failure = publisher.privacy_check(None).await.unwrap_err();
        assert_eq!(failure.step, PrivacyCheckStep::ContentDisposition);
        assert_no_secrets(&failure.to_string(), None);
        assert!(server.state().objects.is_empty());
    }
}
