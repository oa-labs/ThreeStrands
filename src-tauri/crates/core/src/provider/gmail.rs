use std::{sync::Arc, time::Duration};

use async_trait::async_trait;
use rand::RngExt;
use reqwest::{
    header::{HeaderValue, AUTHORIZATION},
    Method, RequestBuilder, StatusCode,
};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use tokio::time::sleep;

use crate::{
    auth::{AccessTokenError, OAuthCredential},
    mime::RawMessage,
    models::Label,
    provider::{
        Delivery, DeliveryReceipt, FetchedServerDraft, LabelModel, MailFetch, MailMutate,
        MailProvider, MailSend, MailSync, ProviderCapabilities, ProviderError, ProviderResult,
        ServerDraft, SyncBatch, SyncCursor, ThreadPage,
    },
};

mod quota;

const API: &str = "https://gmail.googleapis.com/gmail/v1/users/me";
/// Replays of a request Gmail refused for a reason that may pass.
const RETRIES: u32 = 4;

#[derive(Debug, Serialize, Deserialize)]
pub struct GmailSignature {
    #[serde(rename(deserialize = "sendAsEmail"))]
    pub address: String,
    #[serde(default, rename(deserialize = "signature"))]
    pub html: String,
}

#[derive(Deserialize)]
struct SendAsList {
    #[serde(default, rename = "sendAs")]
    addresses: Vec<GmailSignature>,
}

#[derive(Clone)]
pub struct GmailClient {
    http: reqwest::Client,
    auth: OAuthCredential,
    /// The account's quota budget, shared with every other client for it.
    quota: Arc<quota::QuotaGate>,
    /// The Gmail API base every request is built from. Always `API` outside
    /// tests; tests point it at a loopback stand-in.
    api: Arc<str>,
    cached_identities: Vec<crate::provider::SendingIdentity>,
    /// Tests only: when set, retry waits are recorded here instead of slept,
    /// so the retry loop runs without real (or racy paused-clock) delays.
    #[cfg(test)]
    recorded_waits: Option<Arc<std::sync::Mutex<Vec<Duration>>>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GmailSendAs {
    send_as_email: String,
    #[serde(default)]
    display_name: String,
    #[serde(default)]
    reply_to_address: String,
    #[serde(default)]
    is_primary: bool,
    #[serde(default)]
    is_default: bool,
    #[serde(default)]
    verification_status: String,
}

impl GmailClient {
    pub fn with_cached_identities(
        mut self,
        identities: Vec<crate::provider::SendingIdentity>,
    ) -> Self {
        self.cached_identities = identities;
        self
    }

    pub async fn sending_identities(
        &self,
        account: &str,
    ) -> ProviderResult<Vec<crate::provider::SendingIdentity>> {
        #[derive(Deserialize)]
        struct Response {
            #[serde(default, rename = "sendAs")]
            addresses: Vec<GmailSendAs>,
        }
        let request = self.request(Method::GET, format!("{}/settings/sendAs", self.api)).await?
            .query(&[("fields", "sendAs(sendAsEmail,displayName,replyToAddress,isPrimary,isDefault,verificationStatus)")]);
        let response: Response = self.json(request, false).await?;
        Self::accepted_identities(account, response.addresses)
    }

    fn accepted_identities(
        account: &str,
        addresses: Vec<GmailSendAs>,
    ) -> ProviderResult<Vec<crate::provider::SendingIdentity>> {
        let primary = addresses
            .iter()
            .find(|identity| {
                identity.is_primary && identity.send_as_email.eq_ignore_ascii_case(account)
            })
            .ok_or_else(|| {
                ProviderError::Authentication(
                    "Gmail sending addresses do not match this account. Reconnect it.".into(),
                )
            })?;
        let primary_name = primary.display_name.clone();
        let primary_reply = primary.reply_to_address.trim();
        if !primary_reply.is_empty() {
            crate::provider::imap::validate_envelope_address(primary_reply)?;
        }
        let mut identities = vec![crate::provider::SendingIdentity {
            address: account.to_string(),
            display_name: None,
            reply_to: (!primary_reply.is_empty()).then(|| primary_reply.to_string()),
            is_default: primary.is_default,
        }];
        let mut seen = std::collections::BTreeSet::from([account.to_ascii_lowercase()]);
        for identity in addresses {
            if identity.is_primary || identity.verification_status != "accepted" {
                continue;
            }
            let address = identity.send_as_email.trim();
            if crate::provider::imap::validate_envelope_address(address).is_err()
                || !seen.insert(address.to_ascii_lowercase())
            {
                continue;
            }
            let reply_to = identity.reply_to_address.trim();
            if !reply_to.is_empty() {
                crate::provider::imap::validate_envelope_address(reply_to)?;
            }
            let name = if identity.display_name.trim().is_empty() {
                primary_name.trim()
            } else {
                identity.display_name.trim()
            };
            identities.push(crate::provider::SendingIdentity {
                address: address.to_string(),
                display_name: (!name.is_empty() && !name.contains(['\r', '\n', '\0']))
                    .then(|| name.to_string()),
                reply_to: (!reply_to.is_empty()).then(|| reply_to.to_string()),
                is_default: identity.is_default,
            });
        }
        if identities
            .iter()
            .filter(|identity| identity.is_default)
            .count()
            > 1
        {
            return Err(ProviderError::InvalidOperation(
                "Gmail returned multiple default sending addresses".into(),
            ));
        }
        Ok(identities)
    }

    /// Read only: the existing gmail.modify grant authorizes this endpoint.
    pub async fn list_signatures(&self) -> ProviderResult<Vec<GmailSignature>> {
        let request = self
            .request(Method::GET, format!("{}/settings/sendAs", self.api))
            .await?
            .query(&[("fields", "sendAs(sendAsEmail,signature)")]);
        let response: SendAsList = self.json(request, false).await?;
        Ok(response
            .addresses
            .into_iter()
            .filter(|item| !item.html.trim().is_empty())
            .collect())
    }

    pub fn new(auth: OAuthCredential) -> Self {
        let quota = quota::for_account(&auth.key());
        Self {
            http: crate::http_client::builder()
                .connect_timeout(Duration::from_secs(10))
                .timeout(Duration::from_secs(45))
                .build()
                .expect("valid Gmail HTTP client configuration"),
            auth,
            quota,
            api: API.into(),
            cached_identities: Vec::new(),
            #[cfg(test)]
            recorded_waits: None,
        }
    }

    /// Sleeps between retry attempts.
    async fn wait(&self, delay: Duration) {
        #[cfg(test)]
        if let Some(recorded) = &self.recorded_waits {
            recorded.lock().unwrap().push(delay);
            return;
        }
        sleep(delay).await;
    }

    #[cfg(test)]
    fn with_api_base(mut self, api: &str) -> Self {
        self.api = api.into();
        // Test credentials share one account key; a quota pause in one test
        // must not stall another running alongside it.
        self.quota = Arc::new(quota::QuotaGate::new());
        self
    }

    /// Gmail's quota cost of `request`, from its method and its path below
    /// the API base.
    fn quota_cost(&self, request: &RequestBuilder) -> u32 {
        let Some(Ok(request)) = request.try_clone().map(RequestBuilder::build) else {
            return quota::cost(&Method::GET, "");
        };
        let url = request.url().as_str();
        let path = url.strip_prefix(&*self.api).unwrap_or(url);
        quota::cost(request.method(), path)
    }

    async fn access_token(&self) -> ProviderResult<String> {
        self.auth.access_token().await.map_err(|error| match error {
            AccessTokenError::ReauthenticationRequired(message) => {
                ProviderError::ReauthenticationRequired(message)
            }
            AccessTokenError::Transient(message) => ProviderError::Authentication(message),
        })
    }

    async fn request(&self, method: Method, url: String) -> ProviderResult<RequestBuilder> {
        let token = self.access_token().await?;
        Ok(self.http.request(method, url).bearer_auth(token))
    }

    /// Rebuilds `request` with a replacement for the bearer token Gmail just
    /// rejected. Replaces the header rather than appending a second one.
    async fn reauthorize(&self, request: RequestBuilder) -> ProviderResult<RequestBuilder> {
        let (client, request) = request.build_split();
        let mut request =
            request.map_err(|error| ProviderError::InvalidOperation(error.to_string()))?;
        if let Some(rejected) = request
            .headers()
            .get(AUTHORIZATION)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.strip_prefix("Bearer "))
        {
            self.auth.expire_access_token(rejected);
        }
        let mut authorization =
            HeaderValue::from_str(&format!("Bearer {}", self.access_token().await?))
                .map_err(|error| ProviderError::Authentication(error.to_string()))?;
        authorization.set_sensitive(true);
        request.headers_mut().insert(AUTHORIZATION, authorization);
        Ok(RequestBuilder::from_parts(client, request))
    }

    async fn send(
        &self,
        request: RequestBuilder,
        history: bool,
    ) -> ProviderResult<reqwest::Response> {
        self.send_with_retries(request, history, RETRIES, false)
            .await
    }

    /// Like [`send`](Self::send), but never replays a request Gmail may
    /// already have applied. A rejected token is still replayed once, because
    /// Gmail refuses those before doing anything. For creates, which would
    /// otherwise be duplicated.
    async fn send_without_replay(
        &self,
        request: RequestBuilder,
    ) -> ProviderResult<reqwest::Response> {
        self.send_with_retries(request, false, 0, false).await
    }

    async fn send_with_retries(
        &self,
        mut request: RequestBuilder,
        history: bool,
        retries: u32,
        id_lookup: bool,
    ) -> ProviderResult<reqwest::Response> {
        let mut reauthorized = false;
        let mut attempt = 0;
        let cost = self.quota_cost(&request);
        while attempt <= retries {
            // Every attempt is charged, including replays: Gmail counts them.
            self.quota.acquire(cost).await;
            let cloned = request.try_clone().ok_or_else(|| {
                ProviderError::InvalidOperation("Unable to retry Gmail request".into())
            })?;
            let response = match cloned.send().await {
                Ok(response) => response,
                Err(error) => {
                    // Reqwest reports dropped connections as request errors too.
                    if !error.is_request() && !error.is_timeout() {
                        return Err(ProviderError::InvalidOperation(error.to_string()));
                    }
                    if attempt < retries {
                        self.wait(retry_delay(attempt, false) + jitter()).await;
                        attempt += 1;
                        continue;
                    }
                    return Err(ProviderError::TransientTransport(error.to_string()));
                }
            };
            if response.status().is_success() {
                return Ok(response);
            }
            if history && response.status() == StatusCode::NOT_FOUND {
                return Err(ProviderError::InvalidCursor);
            }
            if response.status() == StatusCode::NOT_FOUND {
                return Err(ProviderError::NotFound);
            }
            let status = response.status();
            if status == StatusCode::UNAUTHORIZED && !reauthorized {
                // Google can revoke or rotate an access token before its
                // local expiry. Replay once with a refreshed token; only a
                // rejection of that token proves the grant itself unusable.
                reauthorized = true;
                request = self.reauthorize(request).await?;
                continue;
            }
            let retry_after = retry_after(&response);
            let body = response.text().await.unwrap_or_default();
            let quota_limited = status == StatusCode::TOO_MANY_REQUESTS
                || (status == StatusCode::FORBIDDEN && is_quota_error(&body));
            if quota_limited {
                // The limit is per account, so hold back every client for
                // it, not only this request. A per-minute limit rarely clears
                // within a shorter Retry-After, so that only lengthens the
                // backoff.
                let backoff = retry_delay(attempt, true);
                let delay = retry_after.map_or(backoff, |after| after.max(backoff));
                self.quota.pause(delay + jitter());
                if attempt == retries {
                    return Err(ProviderError::RetryableServer(gmail_error_detail(
                        status, &body,
                    )));
                }
                attempt += 1;
                continue;
            }
            if status == StatusCode::REQUEST_TIMEOUT
                || status == StatusCode::SERVICE_UNAVAILABLE
                || status.is_server_error()
            {
                if attempt == retries {
                    return Err(ProviderError::RetryableServer(gmail_error_detail(
                        status, &body,
                    )));
                }
                let delay = retry_after.unwrap_or_else(|| retry_delay(attempt, false));
                self.wait(delay + jitter()).await;
                attempt += 1;
                continue;
            }
            let detail = gmail_error_detail(status, &body);
            if id_lookup && is_invalid_identifier(status, &body) {
                // The request's only variable is the identifier, and Gmail's
                // structured error says that identifier is itself invalid, so
                // no such object can exist.
                return Err(ProviderError::NotFound);
            }
            return Err(classify_client_rejection(status, detail));
        }
        Err(ProviderError::RetryableServer(
            "retry budget exhausted".into(),
        ))
    }

    async fn json<T: DeserializeOwned>(
        &self,
        request: RequestBuilder,
        history: bool,
    ) -> ProviderResult<T> {
        self.json_with_retries(request, history, RETRIES).await
    }

    async fn json_with_retries<T: DeserializeOwned>(
        &self,
        request: RequestBuilder,
        history: bool,
        retries: u32,
    ) -> ProviderResult<T> {
        self.json_lookup(request, history, retries, false).await
    }

    /// `id_lookup` marks a GET whose only variable is an object id, so a
    /// structured "invalid id" answer reports [`ProviderError::NotFound`].
    async fn json_lookup<T: DeserializeOwned>(
        &self,
        request: RequestBuilder,
        history: bool,
        retries: u32,
        id_lookup: bool,
    ) -> ProviderResult<T> {
        let body = self
            .send_with_retries(request, history, retries, id_lookup)
            .await?
            .bytes()
            .await
            .map_err(|error| {
                ProviderError::RetryableServer(format!("reading Gmail's response failed: {error}"))
            })?;
        // Gmail answers 204 with no body when a `fields` mask leaves nothing
        // to return, such as listing drafts for an account that has none.
        let body: &[u8] = if body.is_empty() { b"{}" } else { &body };
        // Keep serde's reason (missing field, line and column); reqwest's
        // own decode error drops it.
        serde_json::from_slice(body).map_err(|error| {
            ProviderError::RetryableServer(format!(
                "Gmail returned an unreadable response: {error}"
            ))
        })
    }
}

/// Whether a Gmail error body structurally says the request's identifier is
/// invalid: a 400 whose error status is `INVALID_ARGUMENT` or whose first
/// error item's reason is `invalidArgument`. Any other 400, such as
/// `failedPrecondition`, says nothing about whether the object exists.
fn is_invalid_identifier(status: StatusCode, body: &str) -> bool {
    #[derive(Deserialize)]
    struct Reply {
        error: ErrorBody,
    }
    #[derive(Deserialize)]
    struct ErrorBody {
        #[serde(default)]
        status: String,
        #[serde(default)]
        errors: Vec<ErrorItem>,
    }
    #[derive(Deserialize)]
    struct ErrorItem {
        #[serde(default)]
        reason: String,
    }
    if status != StatusCode::BAD_REQUEST {
        return false;
    }
    let Ok(Reply { error }) = serde_json::from_str::<Reply>(body) else {
        return false;
    };
    error.status == "INVALID_ARGUMENT"
        || error
            .errors
            .iter()
            .any(|item| item.reason == "invalidArgument")
}

fn classify_client_rejection(status: StatusCode, detail: String) -> ProviderError {
    if status == StatusCode::UNAUTHORIZED {
        // `send` has already replayed once with a refreshed token, so this
        // 401 persisted across a refresh. Treat it as a revoked/invalid
        // credential and require a fresh grant.
        ProviderError::ReauthenticationRequired(detail)
    } else if status == StatusCode::BAD_REQUEST || status == StatusCode::UNPROCESSABLE_ENTITY {
        ProviderError::InvalidOperation(detail)
    } else {
        ProviderError::PermanentClientRejection(detail)
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Profile {
    history_id: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ThreadList {
    #[serde(default)]
    threads: Vec<ThreadRef>,
    next_page_token: Option<String>,
}

#[derive(Deserialize)]
struct ThreadRef {
    id: String,
}

#[derive(Deserialize)]
struct GmailThread {
    #[serde(default)]
    messages: Vec<GmailMessage>,
}

#[derive(Deserialize)]
#[serde(transparent)]
struct GmailMessage(RawMessage);

impl From<GmailMessage> for RawMessage {
    fn from(GmailMessage(mut message): GmailMessage) -> Self {
        message.decode_body_charset = true;
        message
    }
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct HistoryList {
    #[serde(default)]
    history: Vec<HistoryRecord>,
    history_id: String,
    next_page_token: Option<String>,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct HistoryRecord {
    #[serde(default)]
    messages: Vec<HistoryMessage>,
    #[serde(default)]
    messages_added: Vec<HistoryContainer>,
    #[serde(default)]
    messages_deleted: Vec<HistoryContainer>,
    #[serde(default)]
    labels_added: Vec<HistoryContainer>,
    #[serde(default)]
    labels_removed: Vec<HistoryContainer>,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct HistoryContainer {
    message: HistoryMessage,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct HistoryMessage {
    thread_id: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ModifyRequest<'a> {
    add_label_ids: &'a [String],
    remove_label_ids: &'a [String],
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct BatchModifyRequest<'a> {
    ids: &'a [String],
    add_label_ids: &'a [String],
    remove_label_ids: &'a [String],
}

fn message_modify_url(api: &str, ids: &[String]) -> Option<String> {
    match ids {
        [] => None,
        [id] => Some(format!("{api}/messages/{id}/modify")),
        _ => Some(format!("{api}/messages/batchModify")),
    }
}

#[derive(Deserialize)]
struct LabelList {
    #[serde(default)]
    labels: Vec<GmailLabel>,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct GmailLabel {
    #[serde(default)]
    id: String,
    name: String,
    #[serde(default)]
    r#type: String,
}

impl From<GmailLabel> for Label {
    fn from(value: GmailLabel) -> Self {
        Self {
            id: value.id,
            name: value.name,
            kind: value.r#type.to_ascii_lowercase(),
        }
    }
}

#[async_trait]
impl MailSync for GmailClient {
    async fn refresh_sending_identities(
        &self,
        account: &str,
    ) -> ProviderResult<Option<Vec<crate::provider::SendingIdentity>>> {
        self.sending_identities(account).await.map(Some)
    }

    async fn baseline_cursor(&self) -> ProviderResult<SyncCursor> {
        let request = self
            .request(Method::GET, format!("{}/profile", self.api))
            .await?;
        Ok(SyncCursor::new(
            self.json::<Profile>(request, false).await?.history_id,
        ))
    }

    async fn list_inbox(&self, page: Option<&str>) -> ProviderResult<ThreadPage> {
        let mut request = self
            .request(
                Method::GET,
                format!("{}/threads?maxResults=100&labelIds=INBOX", self.api),
            )
            .await?;
        if let Some(page) = page {
            request = request.query(&[("pageToken", page)]);
        }
        let result: ThreadList = self.json(request, false).await?;
        Ok(ThreadPage {
            thread_ids: result.threads.into_iter().map(|thread| thread.id).collect(),
            next: result.next_page_token,
        })
    }

    async fn search(&self, query: &str, page: Option<&str>) -> ProviderResult<ThreadPage> {
        let mut request = self
            .request(Method::GET, format!("{}/threads", self.api))
            .await?
            .query(&[
                ("maxResults", "100"),
                ("includeSpamTrash", "true"),
                ("q", query),
            ]);
        if let Some(page) = page {
            request = request.query(&[("pageToken", page)]);
        }
        let result: ThreadList = self.json(request, false).await?;
        Ok(ThreadPage {
            thread_ids: result.threads.into_iter().map(|thread| thread.id).collect(),
            next: result.next_page_token,
        })
    }

    async fn fetch_thread(&self, id: &str) -> ProviderResult<Vec<RawMessage>> {
        let request = self
            .request(
                Method::GET,
                format!("{}/threads/{id}?format=full", self.api),
            )
            .await?;
        Ok(self
            .json_lookup::<GmailThread>(request, false, RETRIES, true)
            .await?
            .messages
            .into_iter()
            .map(RawMessage::from)
            .collect())
    }

    async fn poll(&self, cursor: &SyncCursor) -> ProviderResult<SyncBatch> {
        let position = HistoryPosition::parse(cursor);
        let mut request = self
            .request(
                Method::GET,
                format!(
                    "{}/history?startHistoryId={}&maxResults=100",
                    self.api, position.history_id
                ),
            )
            .await?;
        if let Some(page) = position.page.as_deref() {
            request = request.query(&[("pageToken", page)]);
        }
        let result: HistoryList = self.json(request, true).await?;
        let mut ids = Vec::new();
        for record in result.history {
            ids.extend(record.messages.into_iter().map(|item| item.thread_id));
            for item in record
                .messages_added
                .into_iter()
                .chain(record.messages_deleted)
                .chain(record.labels_added)
                .chain(record.labels_removed)
            {
                ids.push(item.message.thread_id);
            }
        }
        ids.sort();
        ids.dedup();
        let more = result.next_page_token.is_some();
        Ok(SyncBatch {
            changed_threads: ids,
            cursor: position
                .after_page(result.history_id, result.next_page_token)
                .encode(),
            more,
        })
    }
}

/// Decoded length of a base64url string of `encoded_len` unpadded
/// characters, or `None` when the length is impossible (`len % 4 == 1`).
/// Modelled on `mime::decode_attachment_data`'s arithmetic so oversize
/// input is refused before anything is decoded.
fn decoded_base64url_len(encoded_len: usize) -> Option<usize> {
    let trailing_bytes = match encoded_len % 4 {
        0 => 0,
        2 => 1,
        3 => 2,
        _ => return None,
    };
    (encoded_len / 4)
        .checked_mul(3)
        .and_then(|length| length.checked_add(trailing_bytes))
}

/// Decode Gmail's `raw` field (`format=raw`) into the exact RFC 5322 wire
/// bytes. Accepts padded or unpadded base64url. The decoded length is
/// derived from the encoded length and refused over `max_bytes` BEFORE
/// decoding, so an oversize payload is never decoded. (The JSON reply
/// itself is still read whole, as for every Gmail call, so callers should
/// skip messages whose `sizeEstimate` is over their own limit before
/// fetching.) A missing
/// field, invalid base64url, and an empty message are typed errors,
/// never panics. Production passes IMAP's `MAX_RAW_MESSAGE_BYTES`, the
/// one raw-size policy both providers share.
fn decode_raw_message(raw: Option<&str>, max_bytes: usize) -> ProviderResult<Vec<u8>> {
    use base64::Engine;

    let invalid =
        || ProviderError::Other("Gmail returned invalid base64url raw message data".into());
    let oversize = || {
        ProviderError::PermanentClientRejection(format!(
            "raw message is over the {max_bytes}-byte ({} MiB) limit",
            max_bytes / 1024 / 1024
        ))
    };
    let data = raw.ok_or_else(|| {
        ProviderError::RetryableServer("Gmail returned a message without its raw content".into())
    })?;
    let encoded = data.trim_end_matches('=');
    if encoded.is_empty() || encoded.contains('=') {
        return Err(invalid());
    }
    let decoded_len = decoded_base64url_len(encoded.len()).ok_or_else(invalid)?;
    if decoded_len > max_bytes {
        return Err(oversize());
    }
    let bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(encoded)
        .map_err(|error| {
            ProviderError::Other(format!("Invalid Gmail base64url raw message: {error}"))
        })?;
    if bytes.len() > max_bytes {
        return Err(oversize());
    }
    Ok(bytes)
}

#[async_trait]
impl MailFetch for GmailClient {
    async fn fetch_message(&self, id: &str) -> ProviderResult<RawMessage> {
        let request = self
            .request(
                Method::GET,
                format!("{}/messages/{id}?format=full", self.api),
            )
            .await?;
        self.json::<GmailMessage>(request, false)
            .await
            .map(Into::into)
    }

    async fn attachment_bytes(&self, message: &str, handle: &str) -> ProviderResult<Vec<u8>> {
        #[derive(Deserialize)]
        struct Body {
            data: String,
        }
        let request = self
            .request(
                Method::GET,
                format!("{}/messages/{message}/attachments/{handle}", self.api),
            )
            .await?;
        let body: Body = self.json(request, false).await?;
        crate::mime::decode_attachment_data(&body.data).map_err(ProviderError::Other)
    }

    async fn raw_message(&self, id: &str) -> ProviderResult<Vec<u8>> {
        #[derive(Deserialize)]
        struct Body {
            #[serde(default)]
            raw: Option<String>,
        }
        let request = self
            .request(
                Method::GET,
                format!("{}/messages/{id}?format=raw", self.api),
            )
            .await?;
        let body: Body = self.json(request, false).await?;
        decode_raw_message(
            body.raw.as_deref(),
            crate::provider::imap::policy::MAX_RAW_MESSAGE_BYTES,
        )
    }
}

/// Gmail's sync position: a `historyId`, plus the page token when a polling
/// round spans several pages. Encoded as `historyId` alone in the common
/// single-page case so that cursors already persisted by earlier versions
/// keep parsing.
#[derive(Debug, PartialEq)]
struct HistoryPosition {
    history_id: String,
    page: Option<String>,
}

impl HistoryPosition {
    /// Where the next `history.list` request resumes after one page. Gmail
    /// page tokens belong to the `startHistoryId` that produced them, so a
    /// mid-round position keeps the round's original start. Only the final
    /// page's newest history id, reported on every page, starts the next
    /// round; adopting it early would pair a page token with a start it was
    /// never issued for.
    fn after_page(&self, newest_history_id: String, next_page: Option<String>) -> Self {
        match next_page {
            Some(page) => Self {
                history_id: self.history_id.clone(),
                page: Some(page),
            },
            None => Self {
                history_id: newest_history_id,
                page: None,
            },
        }
    }

    fn parse(cursor: &SyncCursor) -> Self {
        match cursor.as_str().split_once(' ') {
            Some((history_id, page)) => Self {
                history_id: history_id.to_string(),
                page: Some(page.to_string()),
            },
            None => Self {
                history_id: cursor.as_str().to_string(),
                page: None,
            },
        }
    }

    fn encode(&self) -> SyncCursor {
        match &self.page {
            Some(page) => SyncCursor::new(format!("{} {page}", self.history_id)),
            None => SyncCursor::new(&self.history_id),
        }
    }
}

#[async_trait]
impl MailMutate for GmailClient {
    async fn modify_thread(
        &self,
        id: &str,
        add: &[String],
        remove: &[String],
    ) -> ProviderResult<()> {
        let request = self
            .request(Method::POST, format!("{}/threads/{id}/modify", self.api))
            .await?
            .json(&ModifyRequest {
                add_label_ids: add,
                remove_label_ids: remove,
            });
        self.send(request, false).await?;
        Ok(())
    }

    async fn modify_messages(
        &self,
        ids: &[String],
        add: &[String],
        remove: &[String],
    ) -> ProviderResult<()> {
        let url = message_modify_url(&self.api, ids)
            .ok_or_else(|| ProviderError::InvalidOperation("No Gmail messages to modify".into()))?;
        let request = self.request(Method::POST, url).await?;
        let request = if ids.len() == 1 {
            request.json(&ModifyRequest {
                add_label_ids: add,
                remove_label_ids: remove,
            })
        } else {
            request.json(&BatchModifyRequest {
                ids,
                add_label_ids: add,
                remove_label_ids: remove,
            })
        };
        self.send(request, false).await?;
        Ok(())
    }

    async fn list_labels(&self) -> ProviderResult<Vec<Label>> {
        let request = self
            .request(Method::GET, format!("{}/labels", self.api))
            .await?;
        Ok(self
            .json::<LabelList>(request, false)
            .await?
            .labels
            .into_iter()
            .map(Into::into)
            .collect())
    }

    async fn create_label(&self, name: &str) -> ProviderResult<Label> {
        let request = self
            .request(Method::POST, format!("{}/labels", self.api))
            .await?
            .json(&serde_json::json!({ "name": name }));
        Ok(self.json::<GmailLabel>(request, false).await?.into())
    }

    async fn update_label(&self, id: &str, name: &str) -> ProviderResult<Label> {
        let request = self
            .request(Method::PATCH, format!("{}/labels/{id}", self.api))
            .await?
            .json(&serde_json::json!({ "name": name }));
        Ok(self.json::<GmailLabel>(request, false).await?.into())
    }

    async fn delete_label(&self, id: &str) -> ProviderResult<()> {
        let request = self
            .request(Method::DELETE, format!("{}/labels/{id}", self.api))
            .await?;
        self.send(request, false).await?;
        Ok(())
    }
}

fn retry_after(response: &reqwest::Response) -> Option<Duration> {
    parse_retry_after(
        response
            .headers()
            .get(reqwest::header::RETRY_AFTER)
            .and_then(|value| value.to_str().ok()),
    )
}

/// `Retry-After` in whole seconds, clamped to 1-60 s. The HTTP-date form and
/// anything else unparseable count as absent.
fn parse_retry_after(value: Option<&str>) -> Option<Duration> {
    value
        .and_then(|value| value.parse::<u64>().ok())
        .map(|seconds| Duration::from_secs(seconds.clamp(1, 60)))
}

fn retry_delay(attempt: u32, quota_limited: bool) -> Duration {
    let base = if quota_limited { 15 } else { 1 };
    Duration::from_secs((base * (1_u64 << attempt.min(5))).min(60))
}

/// Small random delay added on top of a computed backoff so that multiple
/// accounts (or app instances) recovering from the same outage don't retry
/// in lockstep. Kept separate from `retry_delay` so that function's
/// exact-value tests stay deterministic.
fn jitter() -> Duration {
    Duration::from_millis(rand::rng().random_range(0..250))
}

/// The longest raw reply kept when Gmail's answer isn't its error JSON.
const MAX_RAW_ERROR_CHARS: usize = 300;

/// Gmail's error reply as one readable line: the HTTP status, Google's
/// message, and its reason (such as `rateLimitExceeded`) when it gives one,
/// instead of the JSON it arrived in. A reply that isn't Google's error JSON
/// is kept, collapsed onto one line and shortened.
fn gmail_error_detail(status: StatusCode, body: &str) -> String {
    #[derive(Deserialize)]
    struct Reply {
        error: ErrorBody,
    }
    #[derive(Deserialize)]
    struct ErrorBody {
        #[serde(default)]
        message: String,
        #[serde(default)]
        errors: Vec<ErrorItem>,
    }
    #[derive(Deserialize)]
    struct ErrorItem {
        #[serde(default)]
        message: String,
        #[serde(default)]
        reason: String,
    }
    let one_line = |text: &str| text.split_whitespace().collect::<Vec<_>>().join(" ");
    let described = match serde_json::from_str::<Reply>(body) {
        Ok(Reply { error }) => {
            let message = Some(error.message.as_str())
                .into_iter()
                .chain(error.errors.iter().map(|item| item.message.as_str()))
                .map(one_line)
                .find(|message| !message.is_empty());
            let reason = error
                .errors
                .iter()
                .map(|item| item.reason.trim())
                .find(|reason| !reason.is_empty());
            match (message, reason) {
                (Some(message), Some(reason)) => format!("{message} ({reason})"),
                (Some(message), None) => message,
                (None, Some(reason)) => reason.to_string(),
                (None, None) => String::new(),
            }
        }
        Err(_) => {
            let raw = one_line(body);
            match raw.char_indices().nth(MAX_RAW_ERROR_CHARS) {
                Some((cut, _)) => format!("{}…", &raw[..cut]),
                None => raw,
            }
        }
    };
    if described.is_empty() {
        status.to_string()
    } else {
        format!("{status}: {described}")
    }
}

fn is_quota_error(body: &str) -> bool {
    let normalized = body.to_ascii_lowercase();
    normalized.contains("ratelimitexceeded")
        || normalized.contains("user_rate_limit_exceeded")
        || normalized.contains("quota exceeded")
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SentMessage {
    id: String,
    thread_id: String,
}

impl From<SentMessage> for DeliveryReceipt {
    fn from(value: SentMessage) -> Self {
        Self {
            provider_message_id: value.id,
            thread_id: Some(value.thread_id),
        }
    }
}

/// A Gmail delivery permit: the `messages/send` request with its bearer token
/// already attached, so nothing that can fail for authorization reasons
/// remains between claiming the outbox row and the send itself.
struct GmailDelivery {
    request: RequestBuilder,
    quota: Arc<quota::QuotaGate>,
}

#[async_trait]
impl Delivery for GmailDelivery {
    // Send is non-idempotent: never route this through the retrying helper.
    async fn send_once(
        self: Box<Self>,
        raw: &[u8],
        thread: Option<&str>,
    ) -> Result<DeliveryReceipt, (bool, String)> {
        use base64::Engine;
        let mut body =
            serde_json::json!({"raw":base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(raw)});
        if let Some(thread) = thread {
            body["threadId"] = thread.into();
        }
        self.quota
            .acquire(quota::cost(&Method::POST, "/messages/send"))
            .await;
        let response = self.request.json(&body).send().await.map_err(|_| {
            (
                false,
                "Connection ended during delivery. Check sent mail before sending again.".into(),
            )
        })?;
        if !response.status().is_success() {
            let status = response.status();
            if status == StatusCode::TOO_MANY_REQUESTS {
                self.quota.pause(retry_delay(0, true));
            }
            // A server error or timeout can follow acceptance; only explicit client rejection is definite.
            let definite = status.is_client_error() && status != StatusCode::REQUEST_TIMEOUT;
            return Err((
                definite,
                format!(
                    "Gmail returned HTTP {}. {}",
                    status.as_u16(),
                    if definite {
                        "Restore the draft and retry after resolving the error."
                    } else {
                        "Delivery is uncertain; check sent mail."
                    }
                ),
            ));
        }
        response
            .json::<SentMessage>()
            .await
            .map(Into::into)
            .map_err(|_| {
                (
                    false,
                    "Gmail accepted the request but its result could not be read. Check sent mail."
                        .into(),
                )
            })
    }
}

#[async_trait]
impl MailSend for GmailClient {
    async fn identities(
        &self,
        account: &str,
    ) -> ProviderResult<Vec<crate::provider::SendingIdentity>> {
        if self
            .cached_identities
            .first()
            .is_some_and(|primary| primary.address.eq_ignore_ascii_case(account))
        {
            return Ok(self.cached_identities.clone());
        }
        Ok(vec![crate::provider::SendingIdentity {
            address: account.to_string(),
            ..Default::default()
        }])
    }

    async fn validate_sending_identity(&self, account: &str, sender: &str) -> ProviderResult<()> {
        if sender.eq_ignore_ascii_case(account) {
            return Ok(());
        }
        let identities = self.sending_identities(account).await?;
        if identities
            .iter()
            .any(|identity| identity.address.eq_ignore_ascii_case(sender))
        {
            return Ok(());
        }
        Err(ProviderError::PermanentClientRejection(format!("{sender} is no longer a verified Gmail sending address. Return this message to Drafts and choose a current sending address.")))
    }

    async fn sender_identity(&self) -> ProviderResult<String> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Identity {
            email_address: String,
        }
        let request = self
            .request(Method::GET, format!("{}/profile", self.api))
            .await?;
        Ok(self.json::<Identity>(request, false).await?.email_address)
    }

    async fn prepare_delivery(&self) -> ProviderResult<Box<dyn Delivery>> {
        Ok(Box::new(GmailDelivery {
            request: self
                .request(Method::POST, format!("{}/messages/send", self.api))
                .await?
                .timeout(Duration::from_secs(60)),
            quota: self.quota.clone(),
        }))
    }

    async fn find_sent_copy(
        &self,
        operation: &str,
        expected_sender: &str,
    ) -> ProviderResult<Option<DeliveryReceipt>> {
        #[derive(Deserialize)]
        struct Found {
            #[serde(default)]
            messages: Vec<SentMessage>,
        }
        let request = self
            .request(Method::GET, format!("{}/messages", self.api))
            .await?
            .query(&[(
                "q",
                format!("in:sent rfc822msgid:{operation}@threestrands.local"),
            )]);
        let matches: Found = self.json(request, false).await?;
        // Verify the message identity and sender, rather than relying on search alone.
        for candidate in matches.messages {
            let message = self.fetch_message(&candidate.id).await?;
            let matches_id = message.payload.headers.iter().any(|h| {
                h.name.eq_ignore_ascii_case("Message-ID")
                    && h.value.trim().trim_matches(['<', '>'])
                        == format!("{operation}@threestrands.local")
            });
            let matches_sender = message
                .payload
                .headers
                .iter()
                .filter(|h| h.name.eq_ignore_ascii_case("From"))
                .any(|h| {
                    crate::correspondence::addresses(&h.value).is_ok_and(|list| {
                        list.len() == 1 && list[0].1.eq_ignore_ascii_case(expected_sender)
                    })
                });
            if matches_id && matches_sender && message.label_ids.iter().any(|l| l == "SENT") {
                return Ok(Some(candidate.into()));
            }
        }
        Ok(None)
    }

    fn server_drafts(&self) -> bool {
        true
    }

    async fn find_server_draft(&self, message_id: &str) -> ProviderResult<Option<ServerDraft>> {
        let request = self
            .request(Method::GET, format!("{}/drafts", self.api))
            .await?
            .query(&[
                ("q", format!("rfc822msgid:{message_id}")),
                ("maxResults", "1".into()),
            ]);
        let found: DraftList = self.json(request, false).await?;
        Ok(found.drafts.into_iter().next().map(Into::into))
    }

    async fn create_server_draft(
        &self,
        raw: &[u8],
        thread: Option<&str>,
    ) -> ProviderResult<ServerDraft> {
        let request = self
            .request(Method::POST, format!("{}/drafts", self.api))
            .await?
            .json(&draft_body(None, raw, thread));
        // A replayed create would leave a second draft behind.
        let response = self.send_without_replay(request).await?;
        let created: DraftRef = response
            .json()
            .await
            .map_err(|error| ProviderError::RetryableServer(error.to_string()))?;
        Ok(created.into())
    }

    async fn update_server_draft(
        &self,
        id: &str,
        raw: &[u8],
        thread: Option<&str>,
    ) -> ProviderResult<ServerDraft> {
        let request = self
            .request(Method::PUT, format!("{}/drafts/{id}", self.api))
            .await?
            .json(&draft_body(Some(id), raw, thread));
        let updated: DraftRef = self.json(request, false).await?;
        Ok(updated.into())
    }

    async fn delete_server_draft(&self, id: &str) -> ProviderResult<()> {
        let request = self
            .request(Method::DELETE, format!("{}/drafts/{id}", self.api))
            .await?;
        self.send(request, false).await?;
        Ok(())
    }

    async fn list_server_drafts(&self) -> ProviderResult<Vec<ServerDraft>> {
        let mut drafts = Vec::new();
        let mut page: Option<String> = None;
        loop {
            let mut request = self
                .request(Method::GET, format!("{}/drafts", self.api))
                .await?
                .query(&[
                    ("maxResults", "500"),
                    ("fields", "drafts(id,message(id)),nextPageToken"),
                ]);
            if let Some(page) = &page {
                request = request.query(&[("pageToken", page)]);
            }
            // One attempt: listing runs on a schedule that backs off after a
            // failure, so the next scheduled pull is the retry. Retrying here
            // would only send Gmail more requests it is refusing.
            let listed: DraftList = self.json_with_retries(request, false, 0).await?;
            drafts.extend(listed.drafts.into_iter().map(ServerDraft::from));
            match listed.next_page_token {
                Some(next) => page = Some(next),
                None => return Ok(drafts),
            }
        }
    }

    async fn fetch_server_draft(&self, id: &str) -> ProviderResult<FetchedServerDraft> {
        let request = self
            .request(Method::GET, format!("{}/drafts/{id}", self.api))
            .await?
            .query(&[("format", "raw")]);
        let fetched: DraftRef = self.json(request, false).await?;
        let raw = fetched
            .message
            .as_ref()
            .and_then(|message| message.raw.as_deref())
            .ok_or_else(|| {
                ProviderError::RetryableServer("Gmail returned a draft without its content".into())
            })?;
        let raw = crate::mime::decode_attachment_data(raw).map_err(ProviderError::Other)?;
        let thread_id = fetched
            .message
            .as_ref()
            .and_then(|message| message.thread_id.clone());
        Ok(FetchedServerDraft {
            draft: fetched.into(),
            thread_id,
            raw,
        })
    }

    async fn server_draft_version(&self, id: &str) -> ProviderResult<Option<String>> {
        let request = self
            .request(Method::GET, format!("{}/drafts/{id}", self.api))
            .await?
            .query(&[("format", "minimal"), ("fields", "id,message(id)")]);
        match self.json::<DraftRef>(request, false).await {
            Ok(found) => Ok(ServerDraft::from(found).version),
            Err(ProviderError::NotFound) => Ok(None),
            Err(error) => Err(error),
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct DraftList {
    #[serde(default)]
    drafts: Vec<DraftRef>,
    next_page_token: Option<String>,
}

#[derive(Deserialize)]
struct DraftRef {
    id: String,
    #[serde(default)]
    message: Option<DraftMessage>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct DraftMessage {
    id: String,
    #[serde(default)]
    thread_id: Option<String>,
    #[serde(default)]
    raw: Option<String>,
}

impl From<DraftRef> for ServerDraft {
    fn from(value: DraftRef) -> Self {
        Self {
            id: value.id,
            version: value.message.map(|message| message.id),
        }
    }
}

fn draft_body(id: Option<&str>, raw: &[u8], thread: Option<&str>) -> serde_json::Value {
    use base64::Engine;
    let mut message =
        serde_json::json!({"raw": base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(raw)});
    if let Some(thread) = thread {
        message["threadId"] = thread.into();
    }
    let mut body = serde_json::json!({"message": message});
    if let Some(id) = id {
        body["id"] = id.into();
    }
    body
}

impl MailProvider for GmailClient {
    fn capabilities(&self) -> ProviderCapabilities {
        ProviderCapabilities {
            send_supported: true,
            server_search: true,
            // Gmail returns conversation ids, so threading is not computed
            // locally.
            provided_threads: true,
            label_model: LabelModel::GmailLabels,
            // Gmail stores the sent message server-side, so an uncertain send
            // is confirmed by `find_sent_copy`. Delivery stays verifiable.
            verifiable_delivery: true,
            // Gmail saves the sent copy itself during submission; the engine
            // never runs a separate Sent-copy job for it.
            client_saves_sent_copy: false,
        }
    }
}

#[cfg(test)]
mod alias_tests {
    use super::*;
    use crate::auth::Tokens;
    use serde_json::json;
    fn aliases(value: serde_json::Value) -> Vec<GmailSendAs> {
        serde_json::from_value(value).unwrap()
    }
    #[test]
    fn aliases_require_verification_preserve_plus_addresses_and_reject_wrong_account() {
        let response = json!([
            {"sendAsEmail":"you@example.com","isPrimary":true,"displayName":"Primary"},
            {"sendAsEmail":"waiting@example.org","verificationStatus":"pending","isDefault":true},
            {"sendAsEmail":"work@example.org","verificationStatus":"accepted","displayName":"Work","isDefault":true,"replyToAddress":"replies@example.org"},
            {"sendAsEmail":"you+tag@example.com","verificationStatus":"accepted"},
            {"sendAsEmail":"WORK@example.org","verificationStatus":"accepted"},
            {"sendAsEmail":"bad\r\nBcc: x@example.com","verificationStatus":"accepted"}
        ]);
        let list =
            GmailClient::accepted_identities("you@example.com", aliases(response.clone())).unwrap();
        assert_eq!(
            list.iter()
                .map(|item| item.address.as_str())
                .collect::<Vec<_>>(),
            vec!["you@example.com", "work@example.org", "you+tag@example.com"]
        );
        assert!(list[1].is_default);
        assert_eq!(list[1].reply_to.as_deref(), Some("replies@example.org"));
        assert_eq!(list[2].display_name.as_deref(), Some("Primary"));
        assert!(GmailClient::accepted_identities("other@example.com", aliases(response)).is_err());
    }

    #[tokio::test]
    async fn discovery_uses_existing_grant_and_revoked_alias_fails_before_delivery() {
        use axum::{extract::RawQuery, http::HeaderMap, routing::get, Json, Router};
        let app=Router::new().route("/settings/sendAs",get(|headers:HeaderMap,RawQuery(query):RawQuery|async move {
            assert_eq!(headers.get("authorization").unwrap(),"Bearer token");
            let query=query.unwrap(); assert!(query.contains("verificationStatus")); assert!(!query.contains("smtpMsa"));
            Json(json!({"sendAs":[{"sendAsEmail":"you@example.com","isPrimary":true,"isDefault":true},{"sendAsEmail":"work@example.org","verificationStatus":"pending"}]}))
        }));
        let (base, server) = crate::test_util::serve(app).await;
        let client = GmailClient::new(OAuthCredential::in_memory_for_test(
            &format!("{base}/token"),
            Tokens {
                access_token: "token".into(),
                refresh_token: None,
                expires_at: u64::MAX,
            },
        ))
        .with_api_base(&base);
        assert_eq!(
            client
                .sending_identities("you@example.com")
                .await
                .unwrap()
                .len(),
            1
        );
        assert!(matches!(
            client
                .validate_sending_identity("you@example.com", "work@example.org")
                .await,
            Err(ProviderError::PermanentClientRejection(_))
        ));
        let offline = GmailClient::new(OAuthCredential::in_memory_for_test(
            "http://127.0.0.1:9/token",
            Tokens {
                access_token: "token".into(),
                refresh_token: None,
                expires_at: u64::MAX,
            },
        ));
        assert!(offline
            .validate_sending_identity("you@example.com", "you@example.com")
            .await
            .is_ok());
        assert_eq!(
            offline.identities("you@example.com").await.unwrap().len(),
            1
        );
        server.abort();
    }
}

#[cfg(test)]
#[path = "gmail_tests.rs"]
mod tests;
