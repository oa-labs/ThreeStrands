//! A user-configured S3-compatible object storage transport adapter (AWS
//! S3, Cloudflare R2, Backblaze B2, Wasabi, MinIO, ...). Nothing here
//! branches on a provider name: presets that fill in an endpoint and
//! region live in the Settings UI only.
//!
//! Requests use SigV4 authorization headers and the app's own `reqwest`
//! client, so this adapter keeps the same
//! origin validation, no-redirect policy, and typed error mapping as the
//! other adapters.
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

use signing::Credentials;

const S3_PATH_ESCAPE: &percent_encoding::AsciiSet = &percent_encoding::NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'_')
    .remove(b'.')
    .remove(b'~')
    .remove(b'/');

#[derive(Clone, Copy, Debug)]
pub(super) enum UrlStyle {
    Path,
    VirtualHost,
}

#[derive(Clone, Debug)]
pub(super) struct Bucket {
    base_url: url::Url,
    region: String,
}

impl Bucket {
    pub(super) fn new(
        mut endpoint: url::Url,
        style: UrlStyle,
        name: String,
        region: String,
    ) -> Result<Self, String> {
        if !matches!(endpoint.scheme(), "http" | "https") {
            return Err("unsupported endpoint scheme".to_string());
        }
        let host = endpoint
            .host_str()
            .map(str::to_owned)
            .ok_or_else(|| "endpoint is missing a host".to_string())?;
        let base_url = match style {
            UrlStyle::Path => endpoint
                .join(&format!("{name}/"))
                .map_err(|error| error.to_string())?,
            UrlStyle::VirtualHost => {
                endpoint
                    .set_host(Some(&format!("{name}.{host}")))
                    .map_err(|error| error.to_string())?;
                endpoint
            }
        };
        Ok(Self { base_url, region })
    }

    pub(super) fn base_url(&self) -> &url::Url {
        &self.base_url
    }

    pub(super) fn region(&self) -> &str {
        &self.region
    }

    pub(super) fn object_url(&self, key: &str) -> Result<url::Url, url::ParseError> {
        let encoded = percent_encoding::utf8_percent_encode(key, S3_PATH_ESCAPE).to_string();
        self.base_url.join(&encoded)
    }
}

fn validate_credentials(credentials: &S3Credentials) -> Result<Credentials, String> {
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
        return Ok(Credentials::new_with_token(key, secret, token));
    }
    Ok(Credentials::new(key, secret))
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
    bucket: Bucket,
    credentials: Credentials,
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
        // Validate dot segments before building and signing the URL.
        let url = self.s3.object_url(key)?;
        let disposition =
            (download_name == LinkDownloadName::InLink).then(|| content_disposition(filename));
        let extra_query: Vec<(&str, &str)> = disposition
            .as_deref()
            .map(|value| vec![("response-content-disposition", value)])
            .unwrap_or_default();
        signing::presign_get(
            url,
            &self.s3.credentials,
            self.s3.bucket.region(),
            chrono::Utc::now(),
            expiry_seconds,
            &extra_query,
        )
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
        let bucket = Bucket::new(
            endpoint,
            style,
            validated.bucket.clone(),
            validated.region.clone(),
        )
        .map_err(|error| TransportError::Permanent(format!("Invalid bucket endpoint: {error}")))?;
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
            chrono::Utc::now(),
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
        let max_keys_str = max_keys.to_string();
        let mut pairs = vec![
            ("list-type", "2"),
            ("encoding-type", "url"),
            ("prefix", prefix),
            ("max-keys", max_keys_str.as_str()),
        ];
        if let Some(start_after) = start_after {
            pairs.push(("start-after", start_after));
        }
        let mut url = self.bucket.base_url().clone();
        signing::set_query(&mut url, pairs.into_iter());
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
mod config_tests;

/// A minimal, in-memory, S3-compatible server implementing exactly the
/// subset this adapter uses — path-style `PUT`/`GET`/`DELETE` object,
/// `ListObjectsV2`, and `GetBucketVersioning` — with fault injection. It
/// recomputes every request's SigV4 header signature from the
/// configured credentials, so a wrong secret or a mangled signed header
/// fails exactly as it would against a real service.
#[cfg(test)]
pub(crate) mod fake_server;

#[cfg(test)]
mod transport_tests;

#[cfg(test)]
mod publishing_tests;
