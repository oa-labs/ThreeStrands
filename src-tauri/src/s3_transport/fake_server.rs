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
    let (Some(date), Some(authorization)) = (header("x-amz-date"), header("authorization")) else {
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
    let expected = action.sign_with_time(std::time::Duration::from_secs(expires_secs), &timestamp);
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
