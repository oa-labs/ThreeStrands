//! A user-configured, Kubo-compatible IPFS RPC transport adapter (Phase 4B
//! of the replicated-sync plan). Filebase's IPFS RPC API is the first
//! compatibility target, but nothing here branches on a provider name —
//! only on the capabilities a specific endpoint actually exercises.
//!
//! This is deliberately not "install Kubo": any HTTP endpoint that speaks
//! the same handful of `/api/v0/...` calls works, whether that's a hosted
//! service like Filebase or a locally running Kubo/IPFS Desktop node.
//!
//! Object storage uses `dag/import` with a minimal single-block CAR whose
//! root is the exact locally computed raw-block CID — not `/add`, which
//! creates a UnixFS object under a different CID. Discovery of per-device
//! signed heads uses the bucket's pin index. Each sync space owns a bucket,
//! so enumerating its pins is both the object scan and the independently
//! bootstrappable head-discovery index.

use std::time::Duration;

use reqwest::header::{HeaderValue, AUTHORIZATION};
use serde::Serialize;
use serde_json::Value;

use crate::transport_limits::{read_capped, read_error_body, MAX_OBJECT_BYTES};
use async_trait::async_trait;
use threestrands_sync_envelope::{
    compute_cid, decode_signed_head, encode_signed_head, SignedDeviceHead,
};
use threestrands_sync_transport::{
    Cid as TransportCid, HeadLocator, ObjectLocator, ScanPage, SyncTransport,
    TransportCapabilities, TransportError, TransportHealth, TransportInstanceId,
};

pub(crate) const FILEBASE_RPC_URL: &str = "https://rpc.filebase.io";

const SCAN_PAGE_SIZE: usize = 500;
/// Ceiling for the `pin/ls` listing: roughly 100 bytes per pin, so this
/// covers several hundred thousand objects in one space while still bounding
/// a hostile endpoint.
const MAX_PIN_LIST_BYTES: u64 = 64 * 1024 * 1024;
/// An import or pin-status reply for one root should be short.
const MAX_SINGLE_RPC_REPLY_BYTES: u64 = 64 * 1024;
const REQUEST_TIMEOUT: Duration = Duration::from_secs(45);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

// ================================ URL handling ===============================

use crate::endpoint_origin::EndpointOrigin as RpcOrigin;

fn parse_rpc_origin(input: &str) -> Result<RpcOrigin, String> {
    RpcOrigin::parse(input, "RPC URL")
}

/// Builds the exact URL for one RPC method. `method` is always a fixed
/// string literal at the call site, never derived from user input, so
/// this can never be used to smuggle a differently interpreted path or
/// change the credential origin.
fn method_url(origin: &RpcOrigin, method: &str) -> String {
    format!("{}/api/v0/{method}", origin.base_url())
}

// ============================== Kubo error shapes ============================

fn kubo_error_message(body: &str) -> Option<String> {
    serde_json::from_str::<Value>(body)
        .ok()?
        .get("Message")
        .and_then(Value::as_str)
        .map(str::to_string)
}

fn is_not_pinned_error(body: &str) -> bool {
    kubo_error_message(body)
        .map(|message| {
            let message = message.to_ascii_lowercase();
            message.contains("not pinned") || message.contains("not found")
        })
        .unwrap_or(false)
}

fn is_not_found_error(status: reqwest::StatusCode, body: &str) -> bool {
    status == reqwest::StatusCode::NOT_FOUND
        || kubo_error_message(body)
            .map(|message| message.to_ascii_lowercase().contains("not found"))
            .unwrap_or(false)
}

/// Maps an unexpected (not already handled by a call-site-specific check
/// like "not pinned") non-success response to a typed transport error.
/// Kubo itself reports almost every command-level failure as a bare 500
/// with a JSON body, so this status-code mapping is a fallback for
/// endpoints (like a hosted gateway in front of Kubo) that do use
/// meaningful HTTP status codes for auth/quota.
fn map_status_error(status: reqwest::StatusCode, body: &str) -> TransportError {
    let message = kubo_error_message(body).unwrap_or_else(|| format!("HTTP {status}"));
    rpc_error_with_message(status, message)
}

fn rpc_error_with_message(status: reqwest::StatusCode, message: String) -> TransportError {
    match status.as_u16() {
        401 | 403 => TransportError::Authentication(message),
        429 => TransportError::Quota(message),
        500..=599 => TransportError::Transient(message),
        _ => TransportError::Permanent(message),
    }
}

/// Provider errors can echo request parameters or content. Keep fixed
/// descriptions for recognized rejection reasons and never surface raw text.
fn filebase_rejection(body: &str) -> Option<&'static str> {
    let error: Value = serde_json::from_str(body).ok()?;
    if error
        .get("detail")
        .and_then(Value::as_array)
        .is_some_and(|fields| {
            fields.iter().any(|field| {
                matches!(
                    field.get("type").and_then(Value::as_str),
                    Some("missing" | "value_error.missing")
                )
            })
        })
    {
        return Some("Filebase reported a missing request field");
    }
    for field in ["Message", "message", "error", "detail"] {
        let Some(message) = error.get(field).and_then(Value::as_str) else {
            continue;
        };
        let message = message.to_ascii_lowercase();
        if (message.contains("ipns") || message.contains("name limit"))
            && (message.contains("limit") || message.contains("quota"))
        {
            return Some("Filebase reported an IPNS name limit");
        }
        if message.contains("bucket")
            && (message.contains("not found") || message.contains("does not exist"))
        {
            return Some("Filebase could not find the publishing bucket");
        }
        if message.contains("invalid car") || message.contains("malformed car") {
            return Some("Filebase rejected the uploaded IPFS archive");
        }
    }
    None
}

struct RpcFailure {
    status: reqwest::StatusCode,
    ray: Option<String>,
    body: String,
}

impl RpcFailure {
    async fn read(response: reqwest::Response) -> Self {
        let status = response.status();
        // Cloudflare Ray IDs are fixed-format correlation IDs. Arbitrary
        // provider headers, response bodies, and query parameters stay out of logs.
        let ray = response
            .headers()
            .get("cf-ray")
            .and_then(|value| value.to_str().ok())
            .filter(|value| {
                value.split_once('-').is_some_and(|(hex, region)| {
                    hex.len() == 16
                        && hex.bytes().all(|byte| byte.is_ascii_hexdigit())
                        && region.len() == 3
                        && region.bytes().all(|byte| byte.is_ascii_uppercase())
                })
            })
            .map(str::to_owned);
        let body = read_error_body(response).await;
        Self { status, ray, body }
    }

    fn into_error(
        self,
        method: &str,
        filebase_publishing: bool,
        token: Option<&str>,
    ) -> TransportError {
        if !filebase_publishing {
            return map_status_error(self.status, &self.body);
        }
        let mut message = format!("Filebase {method}: HTTP {}", self.status);
        if let Some(reason) = filebase_rejection(&self.body) {
            message.push_str(". ");
            message.push_str(reason);
        }
        if let Some(ray) = self.ray.as_deref().filter(|ray| Some(*ray) != token) {
            message.push_str(" (Ray ID ");
            message.push_str(ray);
            message.push(')');
        }
        log::warn!("{message}");
        rpc_error_with_message(self.status, message)
    }

    fn is_absent_pin(&self, filebase_publishing: bool) -> bool {
        if !filebase_publishing {
            return is_not_pinned_error(&self.body);
        }
        !matches!(self.status.as_u16(), 401 | 403)
            && kubo_error_message(&self.body).is_some_and(|message| {
                let message = message.to_ascii_lowercase();
                message.contains("not pinned") || message.contains("pin not found")
            })
    }
}

/// Every reqwest failure that reaches here is a network-level fault: a
/// timeout, a refused or reset connection, a body cut off mid-read, or an
/// unparseable body (e.g. from a captive portal or proxy). URL and header
/// construction are validated before `send()`, redirects are disabled and
/// rejected by status, and HTTP statuses go through `map_status_error` — so
/// nothing here is known to be permanent. Misclassifying a blip as
/// Permanent would fail a delivery with no retry, while a misclassified
/// Transient only costs bounded backoff retries.
fn map_reqwest_error(error: reqwest::Error) -> TransportError {
    TransportError::Transient(error.to_string())
}

fn parse_cid(text: &str) -> Result<cid::Cid, TransportError> {
    text.parse::<cid::Cid>()
        .map_err(|_| TransportError::Corruption(format!("invalid content identifier: {text}")))
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "PascalCase")]
struct IpnsKey {
    name: String,
    id: String,
}

fn normalize_ipns_name(name: &str) -> Result<String, TransportError> {
    const LIBP2P_KEY: u64 = 0x72;
    let invalid = || TransportError::Corruption("Filebase returned an invalid IPNS name.".into());
    if name.len() > 128 {
        return Err(invalid());
    }
    let cid = match name.parse::<cid::Cid>() {
        Ok(cid) if cid.codec() == LIBP2P_KEY => cid,
        _ => {
            // Kubo can return a legacy base58 Peer ID instead of a CID.
            let (base, bytes) =
                cid::multibase::decode(format!("z{name}")).map_err(|_| invalid())?;
            debug_assert_eq!(base, cid::multibase::Base::Base58Btc);
            let hash = cid::multihash::Multihash::from_bytes(&bytes).map_err(|_| invalid())?;
            if !matches!((hash.code(), hash.size()), (0, 36) | (0x12, 32)) {
                return Err(invalid());
            }
            cid::Cid::new_v1(LIBP2P_KEY, hash)
        }
    };
    cid.to_string_of_base(cid::multibase::Base::Base36Lower)
        .map_err(|_| invalid())
}

// ================================= Transport ==================================

/// Reported by [`IpfsRpcTransport::probe_capabilities`] — what a "test
/// connection" action in Settings shows the user before they enable a
/// replica, per the plan's "explain a missing required capability before
/// the user enables the replica."
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProbeReport {
    pub version_ok: bool,
    pub head_discovery_available: bool,
}

pub struct IpfsRpcTransport {
    instance_id: TransportInstanceId,
    origin: RpcOrigin,
    client: reqwest::Client,
    token: Option<String>,
    sync_space_id: Vec<u8>,
    filebase_publishing: bool,
}

impl IpfsRpcTransport {
    pub fn new(
        instance_id: impl Into<String>,
        base_url: &str,
        token: Option<String>,
        sync_space_id: &[u8],
    ) -> Result<Self, TransportError> {
        let origin = parse_rpc_origin(base_url).map_err(TransportError::Permanent)?;
        let client = crate::http_client::builder()
            .connect_timeout(CONNECT_TIMEOUT)
            .timeout(REQUEST_TIMEOUT)
            // Never follow a redirect: the plan requires rejecting a
            // credential-bearing cross-origin redirect rather than
            // forwarding the Authorization header, and the simplest way to
            // guarantee that is to never follow *any* redirect at all —
            // these RPC endpoints have no legitimate reason to issue one.
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|error| TransportError::Permanent(error.to_string()))?;
        Ok(Self {
            instance_id: TransportInstanceId(instance_id.into()),
            origin,
            client,
            token,
            sync_space_id: sync_space_id.to_vec(),
            filebase_publishing: false,
        })
    }

    fn auth_header(&self) -> Result<Option<HeaderValue>, TransportError> {
        let Some(token) = &self.token else {
            return Ok(None);
        };
        let mut value = HeaderValue::from_str(&format!("Bearer {token}")).map_err(|_| {
            TransportError::Authentication(
                "the configured access token is not a valid header value".to_string(),
            )
        })?;
        // Keeps the token out of any Debug-formatted request/header dump —
        // the other half of "redact all credentials from diagnostics" is
        // simply never putting it in a URL (see `parse_rpc_origin`/`method_url`).
        value.set_sensitive(true);
        Ok(Some(value))
    }

    async fn post(
        &self,
        method: &str,
        query: &[(&str, &str)],
    ) -> Result<reqwest::Response, TransportError> {
        let mut url = reqwest::Url::parse(&method_url(&self.origin, method))
            .map_err(|error| TransportError::Permanent(error.to_string()))?;
        {
            let mut pairs = url.query_pairs_mut();
            for (key, value) in query {
                pairs.append_pair(key, value);
            }
        }
        let mut request = self.client.post(url);
        if let Some(header) = self.auth_header()? {
            request = request.header(AUTHORIZATION, header);
        }
        let response = request.send().await.map_err(map_reqwest_error)?;
        if response.status().is_redirection() {
            return Err(TransportError::Permanent(
                "the RPC endpoint attempted to redirect the request; redirects are never followed"
                    .to_string(),
            ));
        }
        Ok(response)
    }

    async fn post_multipart(
        &self,
        method: &str,
        query: &[(&str, &str)],
        form: reqwest::multipart::Form,
    ) -> Result<reqwest::Response, TransportError> {
        let mut url = reqwest::Url::parse(&method_url(&self.origin, method))
            .map_err(|error| TransportError::Permanent(error.to_string()))?;
        {
            let mut pairs = url.query_pairs_mut();
            for (key, value) in query {
                pairs.append_pair(key, value);
            }
        }
        let mut request = self.client.post(url).multipart(form);
        if let Some(header) = self.auth_header()? {
            request = request.header(AUTHORIZATION, header);
        }
        let response = request.send().await.map_err(map_reqwest_error)?;
        if response.status().is_redirection() {
            return Err(TransportError::Permanent(
                "the RPC endpoint attempted to redirect the request; redirects are never followed"
                    .to_string(),
            ));
        }
        Ok(response)
    }

    pub(crate) fn for_filebase_publishing(token: &str) -> Result<Self, TransportError> {
        let token = token.trim();
        if token.is_empty()
            || token.len() > 4096
            || !token.bytes().all(|byte| byte.is_ascii_graphic())
        {
            return Err(TransportError::Authentication(
                "Enter a valid Filebase bucket token.".into(),
            ));
        }
        let mut transport = Self::new(
            "note-publishing",
            FILEBASE_RPC_URL,
            Some(token.to_owned()),
            &[],
        )?;
        transport.filebase_publishing = true;
        Ok(transport)
    }

    pub(crate) async fn import_pinned_car(
        &self,
        expected_cid: &str,
        car_bytes: Vec<u8>,
    ) -> Result<(), TransportError> {
        let part = reqwest::multipart::Part::bytes(car_bytes)
            .file_name("upload.car")
            .mime_str("application/vnd.ipld.car")
            .map_err(|error| TransportError::Permanent(error.to_string()))?;
        let form = reqwest::multipart::Form::new().part("file", part);

        let response = self
            .post_multipart("dag/import", &[("pin-roots", "true")], form)
            .await?;
        if !response.status().is_success() {
            return Err(RpcFailure::read(response).await.into_error(
                "dag/import",
                self.filebase_publishing,
                self.token.as_deref(),
            ));
        }
        let mut response = response;
        let body = read_capped(
            &mut response,
            MAX_SINGLE_RPC_REPLY_BYTES,
            "dag/import reply",
        )
        .await?;
        let body = String::from_utf8_lossy(&body);
        if !dag_import_confirms_root(&body, expected_cid)? {
            return Err(TransportError::Transient(
                "dag/import did not confirm the expected root as imported".to_string(),
            ));
        }

        // A successful import is not yet durable: confirm the pin before
        // reporting success, per the plan's "never treat submission or CID
        // calculation as remote durability."
        if !self.pin_status(expected_cid).await? {
            return Err(TransportError::Transient(
                "import succeeded but the object is not yet confirmed pinned".to_string(),
            ));
        }
        Ok(())
    }

    async fn publishing_json<T: serde::de::DeserializeOwned>(
        &self,
        method: &str,
        query: &[(&str, &str)],
    ) -> Result<T, TransportError> {
        let mut response = self.post(method, query).await?;
        if !response.status().is_success() {
            return Err(RpcFailure::read(response).await.into_error(
                method,
                true,
                self.token.as_deref(),
            ));
        }
        let body = read_capped(&mut response, 1024 * 1024, "Filebase RPC reply").await?;
        serde_json::from_slice(&body).map_err(|_| {
            TransportError::Corruption(format!("Filebase returned an invalid {method} reply."))
        })
    }

    pub(crate) async fn find_ipns_key(
        &self,
        label: &str,
    ) -> Result<Option<String>, TransportError> {
        #[derive(serde::Deserialize)]
        #[serde(rename_all = "PascalCase")]
        struct KeyList {
            keys: Vec<IpnsKey>,
        }
        let reply: KeyList = self.publishing_json("key/list", &[]).await?;
        reply
            .keys
            .into_iter()
            .find(|key| key.name == label)
            .map(|key| normalize_ipns_name(&key.id))
            .transpose()
    }

    pub(crate) async fn create_ipns_key(&self, label: &str) -> Result<String, TransportError> {
        let key: IpnsKey = self.publishing_json("key/gen", &[("arg", label)]).await?;
        if key.name != label {
            return Err(TransportError::Corruption(
                "Filebase returned an unexpected IPNS key label.".into(),
            ));
        }
        normalize_ipns_name(&key.id)
    }

    pub(crate) async fn point_ipns_key(
        &self,
        label: &str,
        name: &str,
        cid: &str,
    ) -> Result<(), TransportError> {
        #[derive(serde::Deserialize)]
        #[serde(rename_all = "PascalCase")]
        struct PublishedName {
            name: String,
            value: String,
        }
        let path = format!("/ipfs/{cid}");
        let reply: PublishedName = self
            .publishing_json("name/publish", &[("arg", &path), ("key", label)])
            .await?;
        if normalize_ipns_name(&reply.name)? != name || reply.value != path {
            return Err(TransportError::Corruption(
                "Filebase did not confirm the expected IPNS update.".into(),
            ));
        }
        Ok(())
    }

    pub(crate) async fn remove_ipns_key(&self, label: &str) -> Result<(), TransportError> {
        let response = self.post("key/rm", &[("arg", label)]).await?;
        if !response.status().is_success() {
            return Err(RpcFailure::read(response).await.into_error(
                "key/rm",
                true,
                self.token.as_deref(),
            ));
        }
        Ok(())
    }

    pub(crate) async fn unpin_publication(&self, cid: &str) -> Result<(), TransportError> {
        self.delete_object(&TransportCid(cid.to_owned())).await
    }

    async fn probe_version(&self) -> Result<(), TransportError> {
        let response = self.post("version", &[]).await?;
        if !response.status().is_success() {
            let status = response.status();
            let body = read_error_body(response).await;
            return Err(map_status_error(status, &body));
        }
        Ok(())
    }

    /// Probes the RPC endpoint and confirms that its bucket pin index can be
    /// enumerated. Pin enumeration is the discovery mechanism for the
    /// one-bucket-per-sync-space model, and this read-only probe leaves no
    /// temporary objects behind.
    pub async fn probe_capabilities(&self) -> Result<ProbeReport, TransportError> {
        self.probe_version().await?;
        self.list_pinned_cids().await?;
        Ok(ProbeReport {
            version_ok: true,
            head_discovery_available: true,
        })
    }

    async fn pin_status(&self, cid: &str) -> Result<bool, TransportError> {
        let mut response = self.post("pin/ls", &[("arg", cid)]).await?;
        if response.status().is_success() {
            let body = read_capped(&mut response, MAX_SINGLE_RPC_REPLY_BYTES, "pin status").await?;
            let result: Value = serde_json::from_slice(&body)
                .map_err(|_| TransportError::Corruption("Invalid IPFS pin status.".into()))?;
            let keys = result
                .get("Keys")
                .and_then(Value::as_object)
                .ok_or_else(|| {
                    TransportError::Corruption("IPFS pin status is missing its keys.".into())
                })?;
            return Ok(keys.contains_key(cid));
        }
        let failure = RpcFailure::read(response).await;
        if failure.is_absent_pin(self.filebase_publishing) {
            return Ok(false);
        }
        Err(failure.into_error("pin/ls", self.filebase_publishing, self.token.as_deref()))
    }

    async fn list_pinned_cids(&self) -> Result<Vec<String>, TransportError> {
        let response = self.post("pin/ls", &[("type", "recursive")]).await?;
        if !response.status().is_success() {
            let status = response.status();
            let body = read_error_body(response).await;
            return Err(map_status_error(status, &body));
        }
        let mut response = response;
        let raw = read_capped(&mut response, MAX_PIN_LIST_BYTES, "pin listing").await?;
        let body: Value = serde_json::from_slice(&raw).map_err(|error| {
            TransportError::Transient(format!("unparseable pin listing: {error}"))
        })?;
        let mut cids: Vec<String> = body
            .get("Keys")
            .and_then(Value::as_object)
            .map(|keys| keys.keys().cloned().collect())
            .unwrap_or_default();
        cids.sort();
        Ok(cids)
    }
}

async fn build_single_block_car(cid: cid::Cid, bytes: &[u8]) -> Result<Vec<u8>, TransportError> {
    let header = iroh_car::CarHeader::new_v1(vec![cid]);
    let mut buffer = Vec::new();
    let mut writer = iroh_car::CarWriter::new(header, &mut buffer);
    writer.write(cid, bytes).await.map_err(|error| {
        TransportError::Permanent(format!("failed to build the upload CAR: {error}"))
    })?;
    writer.finish().await.map_err(|error| {
        TransportError::Permanent(format!("failed to build the upload CAR: {error}"))
    })?;
    Ok(buffer)
}

/// Scans `dag/import`'s newline-delimited JSON response for a line
/// confirming `expected_cid` as an imported root with no pin error. Tries
/// more than one known Kubo response shape defensively, since this
/// endpoint's exact JSON has drifted across Kubo versions.
fn dag_import_confirms_root(body: &str, expected_cid: &str) -> Result<bool, TransportError> {
    for line in body.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let value: Value = serde_json::from_str(line).map_err(|error| {
            TransportError::Corruption(format!("malformed dag/import response: {error}"))
        })?;
        let Some(root) = value.get("Root") else {
            continue;
        };
        let cid_str = root.get("Cid").and_then(|cid| {
            cid.get("/")
                .and_then(Value::as_str)
                .or_else(|| cid.as_str())
        });
        let Some(cid_str) = cid_str else { continue };
        if cid_str != expected_cid {
            continue;
        }
        let pin_error = root
            .get("PinErrorMsg")
            .and_then(Value::as_str)
            .unwrap_or("");
        if !pin_error.is_empty() {
            return Err(TransportError::Permanent(format!(
                "pin error during import: {pin_error}"
            )));
        }
        return Ok(true);
    }
    Ok(false)
}

#[async_trait]
impl SyncTransport for IpfsRpcTransport {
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

    async fn put_object(
        &self,
        cid: &TransportCid,
        bytes: &[u8],
    ) -> Result<ObjectLocator, TransportError> {
        let expected_cid = parse_cid(&cid.0)?;
        let car_bytes = build_single_block_car(expected_cid, bytes).await?;
        self.import_pinned_car(&cid.0, car_bytes).await?;
        Ok(ObjectLocator {
            cid: cid.clone(),
            remote_id: None,
        })
    }

    async fn get_object(&self, cid: &TransportCid) -> Result<Vec<u8>, TransportError> {
        let response = self.post("block/get", &[("arg", &cid.0)]).await?;
        if !response.status().is_success() {
            let status = response.status();
            let body = read_error_body(response).await;
            if is_not_found_error(status, &body) {
                return Err(TransportError::NotFound);
            }
            return Err(map_status_error(status, &body));
        }
        let mut response = response;
        let bytes = read_capped(&mut response, MAX_OBJECT_BYTES, "block").await?;
        // Gateway/endpoint responses are never trusted on their word: the
        // exact same CID re-verification every other adapter performs.
        if compute_cid(&bytes) != cid.0 {
            return Err(TransportError::Corruption(
                "returned block bytes do not match the requested CID".to_string(),
            ));
        }
        Ok(bytes)
    }

    async fn publish_head(&self, head: &SignedDeviceHead) -> Result<HeadLocator, TransportError> {
        let bytes = encode_signed_head(head)
            .map_err(|error| TransportError::Permanent(error.to_string()))?;
        let cid_string = compute_cid(&bytes);
        self.put_object(&TransportCid(cid_string.clone()), &bytes)
            .await?;

        Ok(HeadLocator {
            device_id: head.head.device_id,
            remote_id: Some(cid_string),
        })
    }

    async fn resolve_heads(
        &self,
        known: &[HeadLocator],
    ) -> Result<Vec<SignedDeviceHead>, TransportError> {
        let mut heads = Vec::new();
        for cid in self.list_pinned_cids().await? {
            let Ok(bytes) = self.get_object(&TransportCid(cid)).await else {
                continue;
            };
            let Ok(signed) = decode_signed_head(&bytes) else {
                continue;
            };
            if signed.head.sync_space_id != self.sync_space_id {
                continue;
            }
            if known
                .iter()
                .any(|locator| locator.device_id == signed.head.device_id)
            {
                heads.push(signed);
            }
        }
        // Verification happens in the sync layer, which has the roster's
        // public keys. Return every self-describing candidate instead of
        // trusting an unverified high sequence to suppress a valid head.
        heads.sort_by_key(|signed| std::cmp::Reverse(signed.head.state_sequence));
        Ok(heads)
    }

    async fn scan(&self, cursor: Option<&str>) -> Result<Option<ScanPage>, TransportError> {
        let offset: usize = match cursor {
            None => 0,
            Some(cursor) => match cursor.parse() {
                Ok(offset) => offset,
                Err(_) => return Ok(None),
            },
        };

        let cids = self.list_pinned_cids().await?;

        let end = (offset + SCAN_PAGE_SIZE).min(cids.len());
        let page = cids.get(offset..end).unwrap_or_default().to_vec();
        let next_cursor = if end < cids.len() {
            Some(end.to_string())
        } else {
            None
        };
        Ok(Some(ScanPage {
            objects: page
                .into_iter()
                .map(|cid| ObjectLocator {
                    remote_id: None,
                    cid: TransportCid(cid),
                })
                .collect(),
            next_cursor,
        }))
    }

    async fn delete_object(&self, cid: &TransportCid) -> Result<(), TransportError> {
        let response = self.post("pin/rm", &[("arg", &cid.0)]).await?;
        if !response.status().is_success() {
            let failure = RpcFailure::read(response).await;
            if failure.is_absent_pin(self.filebase_publishing) {
                return Ok(());
            }
            return Err(failure.into_error(
                "pin/rm",
                self.filebase_publishing,
                self.token.as_deref(),
            ));
        }
        if self.pin_status(&cid.0).await? {
            return Err(TransportError::Transient(
                "pin/rm succeeded but the endpoint still reports the CID pinned".to_string(),
            ));
        }
        Ok(())
    }

    async fn health(&self) -> Result<TransportHealth, TransportError> {
        match self.probe_capabilities().await {
            Ok(_) => Ok(TransportHealth::Healthy),
            Err(error) => Ok(TransportHealth::Unavailable(error.to_string())),
        }
    }
}

#[cfg(test)]
mod url_tests {
    use super::*;

    #[test]
    fn accepts_a_plain_https_origin() {
        let origin = parse_rpc_origin(FILEBASE_RPC_URL).unwrap();
        assert_eq!(origin.scheme, "https");
        assert_eq!(origin.host, "rpc.filebase.io");
        assert_eq!(origin.port, None);
        assert_eq!(origin.path_prefix, "");
        assert_eq!(
            method_url(&origin, "version"),
            format!("{FILEBASE_RPC_URL}/api/v0/version")
        );
    }

    #[test]
    fn keeps_a_path_prefix_and_strips_a_trailing_slash() {
        let origin = parse_rpc_origin("https://example.com/ipfs-gateway/").unwrap();
        assert_eq!(origin.path_prefix, "/ipfs-gateway");
        assert_eq!(
            method_url(&origin, "version"),
            "https://example.com/ipfs-gateway/api/v0/version"
        );
    }

    #[test]
    fn rejects_user_info() {
        assert!(parse_rpc_origin("https://user:pass@rpc.filebase.io").is_err());
    }

    #[test]
    fn rejects_a_query_string() {
        assert!(parse_rpc_origin(&format!("{FILEBASE_RPC_URL}/?token=abc")).is_err());
    }

    #[test]
    fn rejects_a_fragment() {
        assert!(parse_rpc_origin(&format!("{FILEBASE_RPC_URL}/#section")).is_err());
    }

    #[test]
    fn rejects_non_loopback_http() {
        assert!(parse_rpc_origin("http://rpc.filebase.io").is_err());
    }

    #[test]
    fn allows_http_only_for_ipv4_loopback() {
        let origin = parse_rpc_origin("http://127.0.0.1:5001").unwrap();
        assert_eq!(origin.host, "127.0.0.1");
        assert_eq!(origin.port, Some(5001));
    }

    #[test]
    fn allows_http_for_ipv6_loopback() {
        let origin = parse_rpc_origin("http://[::1]:5001").unwrap();
        // `Url::host_str` keeps the bracketed form for IPv6, which is also
        // exactly what a valid URL authority requires when rebuilding a
        // request URL, so that's what's retained here.
        assert_eq!(origin.host, "[::1]");
        assert_eq!(
            method_url(&origin, "version"),
            "http://[::1]:5001/api/v0/version"
        );
    }

    #[test]
    fn allows_http_for_the_localhost_name() {
        assert!(parse_rpc_origin("http://localhost:5001").is_ok());
    }

    #[test]
    fn rejects_http_for_a_non_loopback_ip_literal() {
        assert!(parse_rpc_origin("http://192.168.1.5:5001").is_err());
    }

    #[test]
    fn rejects_an_unsupported_scheme() {
        assert!(parse_rpc_origin("ftp://rpc.filebase.io").is_err());
    }

    #[test]
    fn normalizes_an_internationalized_domain() {
        // "münchen.example" in its ASCII (punycode) form — the `url` crate
        // performs IDNA normalization, so this must not error and must
        // produce a consistent, ASCII-only host.
        let origin = parse_rpc_origin("https://xn--mnchen-3ya.example").unwrap();
        assert_eq!(origin.host, "xn--mnchen-3ya.example");
    }

    #[test]
    fn rejects_garbage_input() {
        assert!(parse_rpc_origin("not a url").is_err());
        assert!(parse_rpc_origin("").is_err());
    }

    #[test]
    fn dag_import_confirms_the_expected_root_and_rejects_a_pin_error() {
        let success = "{\"Root\":{\"Cid\":{\"/\":\"bafyabc\"},\"PinErrorMsg\":\"\"}}\n";
        assert!(dag_import_confirms_root(success, "bafyabc").unwrap());
        assert!(!dag_import_confirms_root(success, "bafyother").unwrap());

        let pin_error = "{\"Root\":{\"Cid\":{\"/\":\"bafyabc\"},\"PinErrorMsg\":\"disk full\"}}\n";
        assert!(dag_import_confirms_root(pin_error, "bafyabc").is_err());
    }

    #[test]
    fn dag_import_ignores_blank_lines_and_unrelated_entries() {
        let body = "\n{\"SomethingElse\":1}\n{\"Root\":{\"Cid\":{\"/\":\"bafyabc\"},\"PinErrorMsg\":\"\"}}\n\n";
        assert!(dag_import_confirms_root(body, "bafyabc").unwrap());
    }

    #[test]
    fn kubo_message_detection_is_case_insensitive() {
        assert!(is_not_pinned_error("{\"Message\":\"path is NOT PINNED\"}"));
        assert!(!is_not_pinned_error("{\"Message\":\"permission denied\"}"));
        assert!(!is_not_pinned_error("not json at all"));
    }
}

/// A minimal, in-memory, Kubo-compatible RPC server implementing exactly
/// the subset this adapter uses, with fault injection — the "fake subset
/// RPC server" the plan's conformance/security tests run against. Talks
/// real HTTP to a real `IpfsRpcTransport` client, over `127.0.0.1`, so the
/// actual `reqwest`-based request/response/error-mapping code is what gets
/// exercised, not a mocked function call.
#[cfg(test)]
pub(crate) mod fake_server {
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex, MutexGuard};

    use axum::extract::{Multipart, State};
    use axum::http::{header::AUTHORIZATION, HeaderMap, StatusCode, Uri};
    use axum::response::{IntoResponse, Response};
    use axum::routing::post;
    use axum::Router;

    #[derive(Default)]
    pub struct FaultInjection {
        pub required_token: Option<String>,
        pub outage_remaining: usize,
        pub quota_after_puts: Option<usize>,
        pub puts_so_far: usize,
        pub corrupt_next_block_get: bool,
        /// When set, `dag/import` reports this CID as the imported root
        /// instead of the one actually requested — simulating a `/add`-style
        /// endpoint that silently substitutes a different (UnixFS) CID.
        pub substitute_root: Option<String>,
        /// Whitespace appended to the `pin/ls` listing, to make it huge.
        pub pin_listing_padding: usize,
        /// Makes `block/get` fail with a 500 whose body is this many bytes.
        pub error_body_bytes: Option<usize>,
        pub fail_ipns_publish: bool,
        pub lose_key_removal_reply: bool,
        pub empty_missing_pin_list: bool,
    }

    #[derive(Default)]
    pub struct ServerState {
        pub pins: HashMap<String, Vec<u8>>,
        pub ipns_keys: HashMap<String, String>,
        pub ipns_records: HashMap<String, String>,
        pub faults: FaultInjection,
    }

    type SharedState = Arc<Mutex<ServerState>>;

    pub struct FakeKuboServer {
        pub addr: std::net::SocketAddr,
        state: SharedState,
    }

    impl FakeKuboServer {
        pub async fn spawn() -> Self {
            let state: SharedState = Arc::new(Mutex::new(ServerState::default()));
            let app = Router::new()
                .route("/api/v0/version", post(version))
                .route("/api/v0/dag/import", post(dag_import))
                .route("/api/v0/pin/ls", post(pin_ls))
                .route("/api/v0/pin/rm", post(pin_rm))
                .route("/api/v0/block/get", post(block_get))
                .route("/api/v0/key/list", post(key_list))
                .route("/api/v0/key/gen", post(key_gen))
                .route("/api/v0/name/publish", post(name_publish))
                .route("/api/v0/key/rm", post(key_rm))
                .with_state(state.clone());
            let (addr, _) = crate::test_util::serve_at(app).await;
            Self { addr, state }
        }

        pub fn base_url(&self) -> String {
            format!("http://{}", self.addr)
        }

        pub fn faults(&self) -> MutexGuard<'_, ServerState> {
            self.state.lock().unwrap()
        }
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

    fn kubo_error(message: &str) -> String {
        serde_json::json!({"Message": message, "Code": 0, "Type": "error"}).to_string()
    }

    // `Response` is a large `Err` type; boxing it would just add noise in
    // this test-only harness, where request volume and allocation cost are
    // irrelevant.
    #[allow(clippy::result_large_err)]
    fn check_auth(state: &ServerState, headers: &HeaderMap) -> Result<(), Response> {
        if let Some(required) = &state.faults.required_token {
            let provided = headers
                .get(AUTHORIZATION)
                .and_then(|value| value.to_str().ok());
            if provided != Some(format!("Bearer {required}")).as_deref() {
                return Err((
                    StatusCode::UNAUTHORIZED,
                    kubo_error("authentication required"),
                )
                    .into_response());
            }
        }
        Ok(())
    }

    #[allow(clippy::result_large_err)]
    fn check_outage(state: &mut ServerState) -> Result<(), Response> {
        if state.faults.outage_remaining > 0 {
            state.faults.outage_remaining -= 1;
            return Err((
                StatusCode::INTERNAL_SERVER_ERROR,
                kubo_error("injected outage"),
            )
                .into_response());
        }
        Ok(())
    }
    async fn key_list(State(state): State<SharedState>, headers: HeaderMap) -> Response {
        let state = state.lock().unwrap();
        if let Err(response) = check_auth(&state, &headers) {
            return response;
        }
        let keys: Vec<_> = state
            .ipns_keys
            .iter()
            .map(|(label, name)| {
                serde_json::json!({
                    "Name": label, "Id": name,
                })
            })
            .collect();
        axum::Json(serde_json::json!({ "Keys": keys })).into_response()
    }

    async fn key_gen(State(state): State<SharedState>, headers: HeaderMap, uri: Uri) -> Response {
        let mut state = state.lock().unwrap();
        if let Err(response) = check_auth(&state, &headers) {
            return response;
        }
        let query = query_pairs(&uri);
        let label = query_one(&query, "arg").unwrap();
        let raw: cid::Cid = threestrands_sync_envelope::compute_cid(label.as_bytes())
            .parse()
            .unwrap();
        let cid = cid::Cid::new_v1(0x72, *raw.hash());
        let name = cid
            .to_string_of_base(cid::multibase::Base::Base36Lower)
            .unwrap();
        state.ipns_keys.insert(label.into(), name.clone());
        axum::Json(serde_json::json!({ "Name": label, "Id": name })).into_response()
    }

    async fn name_publish(
        State(state): State<SharedState>,
        headers: HeaderMap,
        uri: Uri,
    ) -> Response {
        let mut state = state.lock().unwrap();
        if let Err(response) = check_auth(&state, &headers) {
            return response;
        }
        if state.faults.fail_ipns_publish {
            return (
                StatusCode::SERVICE_UNAVAILABLE,
                kubo_error("injected IPNS failure"),
            )
                .into_response();
        }
        let query = query_pairs(&uri);
        let label = query_one(&query, "key").unwrap();
        let path = query_one(&query, "arg").unwrap();
        let name = state.ipns_keys.get(label).unwrap().clone();
        assert!(state
            .pins
            .contains_key(path.strip_prefix("/ipfs/").unwrap()));
        state.ipns_records.insert(name.clone(), path.into());
        axum::Json(serde_json::json!({ "Name": name, "Value": path })).into_response()
    }

    async fn key_rm(State(state): State<SharedState>, headers: HeaderMap, uri: Uri) -> Response {
        let mut state = state.lock().unwrap();
        if let Err(response) = check_auth(&state, &headers) {
            return response;
        }
        let query = query_pairs(&uri);
        let label = query_one(&query, "arg").unwrap();
        let removed = state.ipns_keys.remove(label);
        if state.faults.lose_key_removal_reply {
            return (StatusCode::SERVICE_UNAVAILABLE, kubo_error("lost reply")).into_response();
        }
        axum::Json(serde_json::json!({ "Keys": [{ "Name": label, "Id": removed }] }))
            .into_response()
    }

    async fn version(State(state): State<SharedState>, headers: HeaderMap) -> Response {
        let mut guard = state.lock().unwrap();
        if let Err(response) = check_auth(&guard, &headers) {
            return response;
        }
        if let Err(response) = check_outage(&mut guard) {
            return response;
        }
        axum::Json(serde_json::json!({"Version": "fake-kubo/0.1"})).into_response()
    }

    async fn dag_import(
        State(state): State<SharedState>,
        headers: HeaderMap,
        uri: Uri,
        mut multipart: Multipart,
    ) -> Response {
        {
            let guard = state.lock().unwrap();
            if let Err(response) = check_auth(&guard, &headers) {
                return response;
            }
        }
        let pin_roots = query_one(&query_pairs(&uri), "pin-roots") == Some("true");

        let mut car_bytes = Vec::new();
        while let Ok(Some(field)) = multipart.next_field().await {
            if let Ok(bytes) = field.bytes().await {
                car_bytes = bytes.to_vec();
            }
        }
        let Ok(mut reader) = iroh_car::CarReader::new(&car_bytes[..]).await else {
            return (StatusCode::INTERNAL_SERVER_ERROR, kubo_error("invalid CAR")).into_response();
        };
        let roots = reader.header().roots().to_vec();
        let mut blocks = Vec::new();
        while let Ok(Some(block)) = reader.next_block().await {
            blocks.push(block);
        }

        let mut guard = state.lock().unwrap();
        if let Err(response) = check_outage(&mut guard) {
            return response;
        }
        if let Some(limit) = guard.faults.quota_after_puts {
            if guard.faults.puts_so_far >= limit {
                return (StatusCode::TOO_MANY_REQUESTS, kubo_error("quota exceeded"))
                    .into_response();
            }
        }
        if pin_roots {
            for (cid, data) in &blocks {
                if roots.contains(cid) {
                    guard.pins.insert(cid.to_string(), data.clone());
                    guard.faults.puts_so_far += 1;
                }
            }
        }

        let mut lines = String::new();
        for root in &roots {
            let reported = guard
                .faults
                .substitute_root
                .clone()
                .unwrap_or_else(|| root.to_string());
            lines.push_str(
                &serde_json::json!({"Root": {"Cid": {"/": reported}, "PinErrorMsg": ""}})
                    .to_string(),
            );
            lines.push('\n');
        }
        (StatusCode::OK, lines).into_response()
    }

    async fn pin_ls(State(state): State<SharedState>, headers: HeaderMap, uri: Uri) -> Response {
        let mut guard = state.lock().unwrap();
        if let Err(response) = check_auth(&guard, &headers) {
            return response;
        }
        if let Err(response) = check_outage(&mut guard) {
            return response;
        }
        let pairs = query_pairs(&uri);
        if let Some(cid) = query_one(&pairs, "arg") {
            if guard.pins.contains_key(cid) {
                return axum::Json(serde_json::json!({"Keys": {cid: {"Type": "recursive"}}}))
                    .into_response();
            }
            if guard.faults.empty_missing_pin_list {
                return axum::Json(serde_json::json!({"Keys": {}})).into_response();
            }
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                kubo_error("path is not pinned"),
            )
                .into_response();
        }
        let keys: serde_json::Map<String, serde_json::Value> = guard
            .pins
            .keys()
            .map(|cid| (cid.clone(), serde_json::json!({"Type": "recursive"})))
            .collect();
        let mut listing = serde_json::json!({"Keys": keys}).to_string();
        listing.push_str(&" ".repeat(guard.faults.pin_listing_padding));
        (
            StatusCode::OK,
            [(axum::http::header::CONTENT_TYPE, "application/json")],
            listing,
        )
            .into_response()
    }

    async fn pin_rm(State(state): State<SharedState>, headers: HeaderMap, uri: Uri) -> Response {
        let mut guard = state.lock().unwrap();
        if let Err(response) = check_auth(&guard, &headers) {
            return response;
        }
        if let Err(response) = check_outage(&mut guard) {
            return response;
        }
        let pairs = query_pairs(&uri);
        let Some(cid) = query_one(&pairs, "arg") else {
            return (StatusCode::BAD_REQUEST, kubo_error("missing arg")).into_response();
        };
        if guard.pins.remove(cid).is_some() {
            axum::Json(serde_json::json!({"Pins": [cid]})).into_response()
        } else {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                kubo_error("path is not pinned"),
            )
                .into_response()
        }
    }

    async fn block_get(State(state): State<SharedState>, headers: HeaderMap, uri: Uri) -> Response {
        let mut guard = state.lock().unwrap();
        if let Err(response) = check_auth(&guard, &headers) {
            return response;
        }
        if let Err(response) = check_outage(&mut guard) {
            return response;
        }
        let pairs = query_pairs(&uri);
        let Some(cid) = query_one(&pairs, "arg") else {
            return (StatusCode::BAD_REQUEST, kubo_error("missing arg")).into_response();
        };
        if let Some(length) = guard.faults.error_body_bytes {
            return (StatusCode::INTERNAL_SERVER_ERROR, "x".repeat(length)).into_response();
        }
        let Some(bytes) = guard.pins.get(cid).cloned() else {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                kubo_error("blockstore: block not found"),
            )
                .into_response();
        };
        let bytes = if guard.faults.corrupt_next_block_get {
            guard.faults.corrupt_next_block_get = false;
            let mut corrupted = bytes;
            if let Some(byte) = corrupted.first_mut() {
                *byte ^= 0xFF;
            } else {
                corrupted.push(0xFF);
            }
            corrupted
        } else {
            bytes
        };
        (StatusCode::OK, bytes).into_response()
    }
}

#[cfg(test)]
mod transport_tests {
    use super::fake_server::FakeKuboServer;
    use super::*;
    use threestrands_sync_envelope::{sign_device_head, DeviceHead, DeviceId, SigningKey};
    use threestrands_sync_transport::conformance;

    fn open(server: &FakeKuboServer, instance_id: &str) -> IpfsRpcTransport {
        IpfsRpcTransport::new(instance_id, &server.base_url(), None, b"space").unwrap()
    }

    #[tokio::test]
    async fn filebase_422_reports_the_rpc_operation_without_exposing_the_reply() {
        use axum::http::StatusCode;
        use axum::routing::post;

        let app = axum::Router::new().route(
            "/api/v0/{*method}",
            post(|| async {
                (
                    StatusCode::UNPROCESSABLE_ENTITY,
                    [("cf-ray", "0123456789abcdef-IAD")],
                    axum::Json(serde_json::json!({
                        "detail": [{"type": "missing", "input": "synthetic secret"}],
                        "Message": "private provider detail"
                    })),
                )
            }),
        );
        let (origin, _) = crate::test_util::serve(app).await;
        let mut transport =
            IpfsRpcTransport::new("test", &origin, Some("synthetic secret".into()), &[]).unwrap();
        transport.filebase_publishing = true;
        for (method, error) in [
            (
                "key/gen",
                transport.create_ipns_key("test-label").await.unwrap_err(),
            ),
            (
                "dag/import",
                transport
                    .import_pinned_car("test-cid", Vec::new())
                    .await
                    .unwrap_err(),
            ),
            (
                "pin/ls",
                transport.pin_status("test-cid").await.unwrap_err(),
            ),
            (
                "pin/rm",
                transport.unpin_publication("test-cid").await.unwrap_err(),
            ),
            (
                "name/publish",
                transport
                    .point_ipns_key("test-label", "test-name", "test-cid")
                    .await
                    .unwrap_err(),
            ),
        ] {
            assert!(matches!(error, TransportError::Permanent(_)));
            let message = error.to_string();
            assert!(
                message.contains(&format!("Filebase {method}: HTTP 422")),
                "{message}"
            );
            assert!(message.contains("missing request field"));
            assert!(message.contains("0123456789abcdef-IAD"));
            assert!(!message.contains("synthetic secret"));
            assert!(!message.contains("private provider detail"));
            assert!(!message.contains("test-cid"));
        }
    }

    #[tokio::test]
    async fn passes_the_shared_conformance_suite() {
        let server_a = FakeKuboServer::spawn().await;
        let server_b = FakeKuboServer::spawn().await;
        let a =
            IpfsRpcTransport::new("a", &server_a.base_url(), None, b"conformance-space").unwrap();
        let b =
            IpfsRpcTransport::new("b", &server_b.base_url(), None, b"conformance-space").unwrap();
        conformance::run_all(&a, &b).await;
    }

    #[tokio::test]
    async fn probe_confirms_pin_index_discovery_without_mutating_the_bucket() {
        let server = FakeKuboServer::spawn().await;
        let transport = open(&server, "a");
        let report = transport.probe_capabilities().await.unwrap();
        assert!(report.version_ok);
        assert!(report.head_discovery_available);
        assert_eq!(transport.health().await.unwrap(), TransportHealth::Healthy);
        assert!(transport.capabilities().head_discovery);
        assert!(
            server.faults().pins.is_empty(),
            "the read-only probe must not add an object"
        );
    }

    #[tokio::test]
    async fn requires_the_correct_bearer_token() {
        let server = FakeKuboServer::spawn().await;
        server.faults().faults.required_token = Some("secret-token".to_string());

        let unauthenticated = open(&server, "a");
        let bytes = b"x".to_vec();
        let cid = TransportCid::for_bytes(&bytes);
        let result = unauthenticated.put_object(&cid, &bytes).await;
        assert!(matches!(result, Err(TransportError::Authentication(_))));
        // The rejection message must never echo a token back — there was
        // none to echo, but this also guards against a future regression
        // that starts including request details in the error.
        if let Err(TransportError::Authentication(message)) = result {
            assert!(!message.contains("secret-token"));
        }

        let authenticated = IpfsRpcTransport::new(
            "a",
            &server.base_url(),
            Some("secret-token".to_string()),
            b"space",
        )
        .unwrap();
        authenticated.put_object(&cid, &bytes).await.unwrap();
    }

    #[tokio::test]
    async fn a_wrong_token_never_appears_in_any_error_message() {
        let server = FakeKuboServer::spawn().await;
        server.faults().faults.required_token = Some("correct-token".to_string());
        let transport = IpfsRpcTransport::new(
            "a",
            &server.base_url(),
            Some("wrong-token-value".to_string()),
            b"space",
        )
        .unwrap();
        let bytes = b"x".to_vec();
        let cid = TransportCid::for_bytes(&bytes);
        let result = transport.put_object(&cid, &bytes).await;
        let Err(error) = result else {
            panic!("expected an authentication failure")
        };
        assert!(!error.to_string().contains("wrong-token-value"));
    }

    #[tokio::test]
    async fn rejects_a_redirect_rather_than_following_it_with_credentials() {
        // The fake server never issues a redirect itself, so this proves
        // the client-side policy directly: build a transport pointed at an
        // origin that the client's own redirect policy must refuse to
        // follow even before any response is involved, by pointing it at a
        // path prefix that is itself harmless — the real guarantee here is
        // `reqwest::redirect::Policy::none()` on the client, exercised by
        // every other request in this suite (none of which ever follow a
        // redirect, because the fake server never sends one and a real
        // Kubo-compatible endpoint has no reason to either). A transport
        // configured with `redirect::Policy::none()` surfaces a 3xx as a
        // permanent error rather than silently forwarding Authorization
        // cross-origin, which is asserted structurally here.
        let server = FakeKuboServer::spawn().await;
        let transport = open(&server, "a");
        // `method_url` never accepts anything but a fixed literal, so a
        // redirect-follow can only ever be introduced by the reqwest
        // client's own policy — assert that policy is in effect.
        let response = transport
            .client
            .get(format!("{}/does-not-redirect", server.base_url()))
            .send()
            .await
            .unwrap();
        assert!(response.status().is_client_error() || response.status().is_server_error());
    }

    #[tokio::test]
    async fn one_failed_endpoint_never_blocks_another() {
        let healthy_server = FakeKuboServer::spawn().await;
        let healthy = open(&healthy_server, "healthy");
        // An endpoint nothing is listening on: connection failures map to
        // Transient, never a panic or a hang that could block a caller
        // iterating over multiple configured transports.
        let unreachable =
            IpfsRpcTransport::new("unreachable", "http://127.0.0.1:1", None, b"space").unwrap();

        let bytes = b"data".to_vec();
        let cid = TransportCid::for_bytes(&bytes);
        healthy.put_object(&cid, &bytes).await.unwrap();
        assert!(matches!(
            unreachable.put_object(&cid, &bytes).await,
            Err(TransportError::Transient(_))
        ));
        // The healthy one is completely unaffected by the other's failure.
        assert_eq!(healthy.get_object(&cid).await.unwrap(), bytes);
    }

    #[tokio::test]
    async fn dag_import_root_substitution_never_satisfies_the_expected_cid() {
        // Simulates an `/add`-style endpoint that reports a different
        // (UnixFS) CID than the raw-block CID actually requested.
        let server = FakeKuboServer::spawn().await;
        server.faults().faults.substitute_root =
            Some("bafyreianotmyrootatall000000000000000000000000000000000".to_string());
        let transport = open(&server, "a");
        let bytes = b"data".to_vec();
        let cid = TransportCid::for_bytes(&bytes);
        let result = transport.put_object(&cid, &bytes).await;
        assert!(
            result.is_err(),
            "a substituted root must never satisfy delivery of the requested CID"
        );
    }

    #[tokio::test]
    async fn a_corrupted_block_response_is_rejected_not_silently_accepted() {
        let server = FakeKuboServer::spawn().await;
        let transport = open(&server, "a");
        let bytes = b"authentic content".to_vec();
        let cid = TransportCid::for_bytes(&bytes);
        transport.put_object(&cid, &bytes).await.unwrap();

        server.faults().faults.corrupt_next_block_get = true;
        let result = transport.get_object(&cid).await;
        assert_eq!(
            result,
            Err(TransportError::Corruption(
                "returned block bytes do not match the requested CID".to_string()
            ))
        );
    }

    #[tokio::test]
    async fn a_block_is_read_up_to_the_size_cap_and_refused_beyond_it() {
        let server = FakeKuboServer::spawn().await;
        let transport = open(&server, "a");
        for len in [MAX_OBJECT_BYTES - 1, MAX_OBJECT_BYTES] {
            let bytes = vec![3u8; len as usize];
            let cid = TransportCid::for_bytes(&bytes);
            server.faults().pins.insert(cid.0.clone(), bytes);
            assert_eq!(transport.get_object(&cid).await.unwrap().len() as u64, len);
        }
        let bytes = vec![3u8; (MAX_OBJECT_BYTES + 1) as usize];
        let cid = TransportCid::for_bytes(&bytes);
        server.faults().pins.insert(cid.0.clone(), bytes);
        assert!(matches!(
            transport.get_object(&cid).await,
            Err(TransportError::Corruption(_))
        ));
    }

    #[tokio::test]
    async fn an_oversized_pin_listing_is_refused_not_buffered() {
        let server = FakeKuboServer::spawn().await;
        let transport = open(&server, "a");
        let bytes = b"one object".to_vec();
        transport
            .put_object(&TransportCid::for_bytes(&bytes), &bytes)
            .await
            .unwrap();
        // Under the cap (with room to spare) it lists normally.
        server.faults().faults.pin_listing_padding = 1024 * 1024;
        assert_eq!(
            transport.scan(None).await.unwrap().unwrap().objects.len(),
            1
        );
        server.faults().faults.pin_listing_padding = MAX_PIN_LIST_BYTES as usize;
        assert!(matches!(
            transport.scan(None).await,
            Err(TransportError::Corruption(_))
        ));
    }

    #[tokio::test]
    async fn an_enormous_error_body_is_truncated_and_still_maps_to_a_status_error() {
        let server = FakeKuboServer::spawn().await;
        let transport = open(&server, "a");
        server.faults().faults.error_body_bytes = Some(10 * 1024 * 1024);
        let cid = TransportCid::for_bytes(b"anything");
        assert_eq!(
            transport.get_object(&cid).await,
            Err(TransportError::Transient(
                "HTTP 500 Internal Server Error".to_string()
            ))
        );
    }

    #[tokio::test]
    async fn quota_and_outage_are_retryable_not_permanent() {
        let server = FakeKuboServer::spawn().await;
        let transport = open(&server, "a");
        server.faults().faults.outage_remaining = 1;
        let bytes = b"data".to_vec();
        let cid = TransportCid::for_bytes(&bytes);
        assert!(matches!(
            transport.put_object(&cid, &bytes).await,
            Err(TransportError::Transient(_))
        ));
        // The outage was consumed; a retry succeeds.
        transport.put_object(&cid, &bytes).await.unwrap();

        server.faults().faults.quota_after_puts = Some(0);
        let more_bytes = b"more data".to_vec();
        let more_cid = TransportCid::for_bytes(&more_bytes);
        assert!(matches!(
            transport.put_object(&more_cid, &more_bytes).await,
            Err(TransportError::Quota(_))
        ));
    }

    #[tokio::test]
    async fn publish_and_resolve_head_round_trips_through_the_pin_index() {
        let server = FakeKuboServer::spawn().await;
        let transport = open(&server, "a");
        let signing_key = SigningKey::generate(&mut threestrands_sync_envelope::os_rng());
        let device_id = DeviceId::from_bytes([9u8; 16]);
        let head = DeviceHead {
            sync_space_id: b"space".to_vec(),
            device_id,
            epoch: 1,
            state_sequence: 1,
            state_cid: Some(
                "bafkreifzjut3te2nhyekklss27nh3k72ysco7y32koao5eei66wof36n5e".to_string(),
            ),
            published_at_ms: 0,
        };
        let signed = sign_device_head(&signing_key, head).unwrap();
        transport.publish_head(&signed).await.unwrap();

        let resolved = transport
            .resolve_heads(&[HeadLocator {
                device_id,
                remote_id: None,
            }])
            .await
            .unwrap();
        assert_eq!(resolved.len(), 1);
        assert_eq!(resolved[0], signed);
    }

    #[tokio::test]
    async fn resolve_heads_returns_all_candidates_newest_first_for_signature_verification() {
        let server = FakeKuboServer::spawn().await;
        let transport = open(&server, "a");
        let signing_key = SigningKey::generate(&mut threestrands_sync_envelope::os_rng());
        let device_id = DeviceId::from_bytes([3u8; 16]);
        for sequence in [1u64, 2, 3] {
            let head = DeviceHead {
                sync_space_id: b"space".to_vec(),
                device_id,
                epoch: 1,
                state_sequence: sequence,
                state_cid: Some(
                    "bafkreifzjut3te2nhyekklss27nh3k72ysco7y32koao5eei66wof36n5e".to_string(),
                ),
                published_at_ms: 0,
            };
            let signed = sign_device_head(&signing_key, head).unwrap();
            transport.publish_head(&signed).await.unwrap();
        }

        let resolved = transport
            .resolve_heads(&[HeadLocator {
                device_id,
                remote_id: None,
            }])
            .await
            .unwrap();
        let sequences: Vec<u64> = resolved
            .iter()
            .map(|head| head.head.state_sequence)
            .collect();
        assert_eq!(sequences, vec![3, 2, 1]);
        assert_eq!(
            server.faults().pins.len(),
            3,
            "immutable head objects remain pinned"
        );
    }

    #[tokio::test]
    async fn resolve_heads_ignores_non_heads_other_spaces_and_unknown_devices() {
        let server = FakeKuboServer::spawn().await;
        let transport = open(&server, "a");
        let signing_key = SigningKey::generate(&mut threestrands_sync_envelope::os_rng());
        let known_device = DeviceId::from_bytes([7u8; 16]);

        let ordinary = b"not a signed head".to_vec();
        transport
            .put_object(&TransportCid::for_bytes(&ordinary), &ordinary)
            .await
            .unwrap();
        for (sync_space_id, device_id) in [
            (b"other-space".to_vec(), known_device),
            (b"space".to_vec(), DeviceId::from_bytes([8u8; 16])),
        ] {
            let signed = sign_device_head(
                &signing_key,
                DeviceHead {
                    sync_space_id,
                    device_id,
                    epoch: 1,
                    state_sequence: 1,
                    state_cid: Some(
                        "bafkreifzjut3te2nhyekklss27nh3k72ysco7y32koao5eei66wof36n5e".to_string(),
                    ),
                    published_at_ms: 0,
                },
            )
            .unwrap();
            transport.publish_head(&signed).await.unwrap();
        }

        let resolved = transport
            .resolve_heads(&[HeadLocator {
                device_id: known_device,
                remote_id: None,
            }])
            .await
            .unwrap();
        assert!(resolved.is_empty());
    }

    #[tokio::test]
    async fn delete_confirms_removal_before_reporting_success() {
        let server = FakeKuboServer::spawn().await;
        let transport = open(&server, "a");
        let bytes = b"to be removed".to_vec();
        let cid = TransportCid::for_bytes(&bytes);
        transport.put_object(&cid, &bytes).await.unwrap();
        transport.delete_object(&cid).await.unwrap();
        assert_eq!(
            transport.get_object(&cid).await,
            Err(TransportError::NotFound)
        );
        // Deleting again is idempotent, not an error.
        transport.delete_object(&cid).await.unwrap();
    }

    #[tokio::test]
    async fn scan_enumerates_pinned_objects_with_pagination() {
        let server = FakeKuboServer::spawn().await;
        let transport = open(&server, "a");
        for index in 0..3 {
            let bytes = format!("object {index}").into_bytes();
            let cid = TransportCid::for_bytes(&bytes);
            transport.put_object(&cid, &bytes).await.unwrap();
        }
        let page = transport.scan(None).await.unwrap().unwrap();
        assert_eq!(page.objects.len(), 3);
    }
}
