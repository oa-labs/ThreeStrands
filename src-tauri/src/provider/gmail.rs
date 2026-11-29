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
    pub(crate) fn with_cached_identities(
        mut self,
        identities: Vec<crate::provider::SendingIdentity>,
    ) -> Self {
        self.cached_identities = identities;
        self
    }

    pub(crate) async fn sending_identities(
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
                Err(_) if attempt < retries => {
                    self.wait(retry_delay(attempt, false) + jitter()).await;
                    attempt += 1;
                    continue;
                }
                Err(error) => {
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
    messages: Vec<RawMessage>,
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
            .messages)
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

#[async_trait]
impl MailFetch for GmailClient {
    async fn fetch_message(&self, id: &str) -> ProviderResult<RawMessage> {
        let request = self
            .request(
                Method::GET,
                format!("{}/messages/{id}?format=full", self.api),
            )
            .await?;
        self.json(request, false).await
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cursor_persisted_before_paging_existed_still_parses() {
        // Databases in the field hold a bare historyId. Upgrading must not
        // read that as a paging position or force a full resynchronization.
        let position = HistoryPosition::parse(&SyncCursor::new("12345"));
        assert_eq!(position.history_id, "12345");
        assert_eq!(position.page, None);
        assert_eq!(position.encode(), SyncCursor::new("12345"));
    }

    #[test]
    fn a_mid_round_cursor_round_trips_its_page_token() {
        let cursor = HistoryPosition {
            history_id: "12345".into(),
            page: Some("tok-2".into()),
        }
        .encode();
        assert_eq!(cursor, SyncCursor::new("12345 tok-2"));
        let parsed = HistoryPosition::parse(&cursor);
        assert_eq!(parsed.history_id, "12345");
        assert_eq!(parsed.page.as_deref(), Some("tok-2"));
    }

    #[test]
    fn a_history_round_keeps_its_start_until_the_final_page() {
        let start = HistoryPosition::parse(&SyncCursor::new("100"));

        let second = start.after_page("250".into(), Some("tok-2".into()));
        assert_eq!(
            second,
            HistoryPosition {
                history_id: "100".into(),
                page: Some("tok-2".into()),
            },
            "a page token must be replayed with the startHistoryId that issued it"
        );

        let third = second.after_page("260".into(), Some("tok-3".into()));
        assert_eq!(third.history_id, "100");
        assert_eq!(third.page.as_deref(), Some("tok-3"));

        let done = third.after_page("261".into(), None);
        assert_eq!(done.encode(), SyncCursor::new("261"));
    }

    #[test]
    fn capabilities_report_server_search_provided_threads_and_gmail_labels() {
        // Gmail returns conversation ids and many-to-many labels; callers
        // rely on these to skip local threading and offer label toggles.
        let client = GmailClient::new(OAuthCredential::in_memory_for_test(
            "http://127.0.0.1:9/token",
            crate::auth::Tokens {
                access_token: "access".into(),
                refresh_token: Some("refresh".into()),
                expires_at: u64::MAX,
            },
        ));
        let capabilities = client.capabilities();
        assert!(capabilities.server_search);
        assert!(capabilities.provided_threads);
        assert_eq!(capabilities.label_model, LabelModel::GmailLabels);
        // Gmail stores the sent copy server-side, so an uncertain send is
        // resolved by find_sent_copy and delivery stays verifiable — the
        // reconcile path must keep Gmail on its existing error branch, never
        // the IMAP `unverifiable` outcome.
        assert!(capabilities.verifiable_delivery);
        // Gmail saves the sent copy itself during submission, so the engine
        // must NOT create a separate Sent-copy job for it.
        assert!(!capabilities.client_saves_sent_copy);
    }

    mod unauthorized_replay {
        use std::sync::{Arc, Mutex as StdMutex};

        use axum::{
            extract::State,
            http::{HeaderMap, StatusCode as HttpStatus},
            routing::{get, post},
            Router,
        };

        use super::*;
        use crate::auth::Tokens;

        #[derive(Clone, Default)]
        struct Seen {
            /// Every Authorization header on each Gmail request, in order.
            api: Arc<StdMutex<Vec<Vec<String>>>>,
            token_refreshes: Arc<StdMutex<usize>>,
        }

        /// Gmail stand-in accepting only `accepted`, plus a token endpoint
        /// that answers every refresh with `invalid_grant`.
        async fn serve(accepted: Option<&'static str>) -> (String, Seen) {
            let seen = Seen::default();
            let router = Router::new()
                .route(
                    "/api",
                    get(
                        move |State(seen): State<Seen>, headers: HeaderMap| async move {
                            let values = headers
                                .get_all(AUTHORIZATION)
                                .iter()
                                .map(|value| value.to_str().unwrap().to_string())
                                .collect::<Vec<_>>();
                            let ok =
                                accepted.is_some_and(|token| values == [format!("Bearer {token}")]);
                            seen.api.lock().unwrap().push(values);
                            if ok {
                                (HttpStatus::OK, "{}")
                            } else {
                                (HttpStatus::UNAUTHORIZED, r#"{"error":{"code":401}}"#)
                            }
                        },
                    ),
                )
                .route(
                    "/token",
                    post(|State(seen): State<Seen>| async move {
                        *seen.token_refreshes.lock().unwrap() += 1;
                        (HttpStatus::BAD_REQUEST, r#"{"error":"invalid_grant"}"#)
                    }),
                )
                .with_state(seen.clone());
            let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
                .await
                .unwrap();
            let address = listener.local_addr().unwrap();
            tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
            (format!("http://{address}"), seen)
        }

        fn client(base: &str, cached_access_token: &str) -> GmailClient {
            GmailClient::new(OAuthCredential::in_memory_for_test(
                &format!("{base}/token"),
                Tokens {
                    access_token: cached_access_token.into(),
                    refresh_token: Some("refresh".into()),
                    expires_at: u64::MAX,
                },
            ))
        }

        #[tokio::test]
        async fn a_rejected_token_is_replaced_once_and_the_request_replayed() {
            let (base, seen) = serve(Some("fresh")).await;
            // Another request already refreshed past the token this one
            // carried, so the replay uses the cached replacement.
            let client = client(&base, "fresh");
            let request = client.http.get(format!("{base}/api")).bearer_auth("stale");

            client.send(request, false).await.unwrap();

            assert_eq!(
                *seen.api.lock().unwrap(),
                vec![
                    vec!["Bearer stale".to_string()],
                    vec!["Bearer fresh".to_string()]
                ],
                "the replay must replace, not append, the Authorization header"
            );
            assert_eq!(*seen.token_refreshes.lock().unwrap(), 0);
        }

        #[tokio::test]
        async fn a_401_refreshes_before_asking_for_reconnection() {
            let (base, seen) = serve(None).await;
            let client = client(&base, "revoked");
            let request = client
                .request(Method::GET, format!("{base}/api"))
                .await
                .unwrap();

            let error = client.send(request, false).await.unwrap_err();

            assert!(
                error.requires_reauthentication(),
                "unexpected error: {error}"
            );
            assert_eq!(*seen.token_refreshes.lock().unwrap(), 1);
            assert_eq!(seen.api.lock().unwrap().len(), 1);
        }

        #[tokio::test]
        async fn a_401_on_the_replacement_token_requires_reconnection() {
            let (base, seen) = serve(None).await;
            let client = client(&base, "fresh");
            let request = client.http.get(format!("{base}/api")).bearer_auth("stale");

            let error = client.send(request, false).await.unwrap_err();

            assert!(
                error.requires_reauthentication(),
                "unexpected error: {error}"
            );
            assert_eq!(seen.api.lock().unwrap().len(), 2, "replays at most once");
        }
    }

    /// Sync and label requests go to the configured API base like delivery
    /// does, so a stand-in server can observe every Gmail call.
    mod api_base {
        use std::sync::{Arc, Mutex as StdMutex};

        use axum::{
            extract::{RawQuery, State},
            routing::get,
            Json, Router,
        };
        use serde_json::json;

        use super::*;
        use crate::auth::Tokens;

        async fn serve() -> (String, Arc<StdMutex<Vec<String>>>) {
            let seen = Arc::new(StdMutex::new(Vec::new()));
            let router = Router::new()
                .route(
                    "/threads",
                    get(|State(seen): State<Arc<StdMutex<Vec<String>>>>, RawQuery(query): RawQuery| async move {
                        seen.lock().unwrap().push(format!("/threads?{}", query.unwrap_or_default()));
                        Json(json!({"threads": [{"id": "t1"}, {"id": "t2"}], "nextPageToken": "p2"}))
                    }),
                )
                .route(
                    "/labels",
                    get(|State(seen): State<Arc<StdMutex<Vec<String>>>>| async move {
                        seen.lock().unwrap().push("/labels".into());
                        Json(json!({"labels": [{"id": "Label_1", "name": "Receipts", "type": "user"}]}))
                    }),
                )
                .with_state(seen.clone());
            let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
                .await
                .unwrap();
            let address = listener.local_addr().unwrap();
            tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
            (format!("http://{address}"), seen)
        }

        fn client(base: &str) -> GmailClient {
            GmailClient::new(OAuthCredential::in_memory_for_test(
                &format!("{base}/token"),
                Tokens {
                    access_token: "access".into(),
                    refresh_token: Some("refresh".into()),
                    expires_at: u64::MAX,
                },
            ))
            .with_api_base(base)
        }

        #[tokio::test]
        async fn signatures_are_read_with_existing_authorization_and_keep_primary_and_alias_html() {
            use axum::http::HeaderMap;
            let router = Router::new().route("/settings/sendAs", get(|headers: HeaderMap, RawQuery(query): RawQuery| async move {
                assert_eq!(headers.get("authorization").unwrap(), "Bearer access");
                assert!(query.unwrap().contains("fields=sendAs"));
                Json(json!({"sendAs": [
                    {"sendAsEmail": "me@example.com", "signature": "<p><b>Alex</b></p>"},
                    {"sendAsEmail": "alias@example.com", "signature": "<table><tr><td>Team</td></tr></table>"},
                    {"sendAsEmail": "empty@example.com", "signature": "  "},
                    {"sendAsEmail": "unset@example.com"}
                ]}))
            }));
            let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
                .await
                .unwrap();
            let base = format!("http://{}", listener.local_addr().unwrap());
            tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
            let signatures = client(&base).list_signatures().await.unwrap();
            assert_eq!(signatures.len(), 2);
            assert_eq!(signatures[0].address, "me@example.com");
            assert_eq!(signatures[1].html, "<table><tr><td>Team</td></tr></table>");
            assert_eq!(
                serde_json::to_value(&signatures[0]).unwrap(),
                json!({"address": "me@example.com", "html": "<p><b>Alex</b></p>"})
            );
        }

        #[tokio::test]
        async fn signatures_report_missing_permissions_instead_of_an_empty_library() {
            let router = Router::new().route(
                "/settings/sendAs",
                get(|| async {
                    (
                        StatusCode::FORBIDDEN,
                        Json(json!({"error": {"message": "Insufficient permission"}})),
                    )
                }),
            );
            let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
                .await
                .unwrap();
            let base = format!("http://{}", listener.local_addr().unwrap());
            tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
            assert!(matches!(
                client(&base).list_signatures().await.unwrap_err(),
                ProviderError::PermanentClientRejection(_)
            ));
        }

        #[tokio::test]
        async fn inbox_listing_and_labels_use_the_configured_api_base() {
            let (base, seen) = serve().await;
            let client = client(&base);

            let page = client.list_inbox(None).await.unwrap();
            let labels = client.list_labels().await.unwrap();

            assert_eq!(page.thread_ids, ["t1", "t2"]);
            assert_eq!(page.next.as_deref(), Some("p2"));
            assert_eq!(labels[0].id, "Label_1");
            assert_eq!(labels[0].kind, "user");
            assert_eq!(
                *seen.lock().unwrap(),
                ["/threads?maxResults=100&labelIds=INBOX", "/labels"]
            );
        }
    }

    mod delivery {
        use std::{
            collections::HashMap,
            sync::{Arc, Mutex as StdMutex},
        };

        use axum::{
            extract::{Path, Query, State},
            http::StatusCode as HttpStatus,
            routing::{get, post},
            Json, Router,
        };

        use super::*;
        use crate::auth::Tokens;

        const OPERATION: &str = "op-1";
        const SENDER: &str = "me@example.com";

        #[derive(Clone, Default)]
        struct Stub {
            send_status: Arc<StdMutex<Option<(u16, String)>>>,
            send_bodies: Arc<StdMutex<Vec<serde_json::Value>>>,
            search: Arc<StdMutex<serde_json::Value>>,
            searches: Arc<StdMutex<Vec<String>>>,
            messages: Arc<StdMutex<HashMap<String, (u16, serde_json::Value)>>>,
        }

        async fn serve(stub: Stub) -> String {
            let router = Router::new()
                .route(
                    "/messages/send",
                    post(
                        |State(stub): State<Stub>, Json(body): Json<serde_json::Value>| async move {
                            stub.send_bodies.lock().unwrap().push(body);
                            let (status, body) =
                                stub.send_status.lock().unwrap().clone().unwrap();
                            (HttpStatus::from_u16(status).unwrap(), body)
                        },
                    ),
                )
                .route(
                    "/messages",
                    get(
                        |State(stub): State<Stub>,
                         Query(query): Query<HashMap<String, String>>| async move {
                            stub.searches
                                .lock()
                                .unwrap()
                                .push(query.get("q").cloned().unwrap_or_default());
                            Json(stub.search.lock().unwrap().clone())
                        },
                    ),
                )
                .route(
                    "/messages/{id}",
                    get(|State(stub): State<Stub>, Path(id): Path<String>| async move {
                        let (status, body) = stub
                            .messages
                            .lock()
                            .unwrap()
                            .get(&id)
                            .cloned()
                            .unwrap_or((404, serde_json::json!({"error": {"code": 404}})));
                        (HttpStatus::from_u16(status).unwrap(), Json(body))
                    }),
                )
                .with_state(stub);
            let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
                .await
                .unwrap();
            let address = listener.local_addr().unwrap();
            tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
            format!("http://{address}")
        }

        fn client(base: &str) -> GmailClient {
            GmailClient::new(OAuthCredential::in_memory_for_test(
                &format!("{base}/token"),
                Tokens {
                    access_token: "token".into(),
                    refresh_token: Some("refresh".into()),
                    expires_at: u64::MAX,
                },
            ))
            .with_api_base(base)
        }

        async fn send_with(status: u16, body: &str) -> Result<DeliveryReceipt, (bool, String)> {
            let stub = Stub::default();
            *stub.send_status.lock().unwrap() = Some((status, body.to_string()));
            let base = serve(stub.clone()).await;
            let delivery = client(&base).prepare_delivery().await.unwrap();
            let result = delivery.send_once(b"raw message", Some("thread-9")).await;
            assert_eq!(
                stub.send_bodies.lock().unwrap().len(),
                1,
                "send is non-idempotent and must be attempted exactly once"
            );
            result
        }

        #[tokio::test]
        async fn an_accepted_send_returns_the_gmail_receipt() {
            let stub = Stub::default();
            *stub.send_status.lock().unwrap() =
                Some((200, r#"{"id":"m-1","threadId":"t-1"}"#.into()));
            let base = serve(stub.clone()).await;
            let delivery = client(&base).prepare_delivery().await.unwrap();

            let receipt = delivery.send_once(b"hello", Some("t-1")).await.unwrap();

            assert_eq!(receipt.provider_message_id, "m-1");
            assert_eq!(receipt.thread_id.as_deref(), Some("t-1"));
            let bodies = stub.send_bodies.lock().unwrap();
            assert_eq!(
                bodies[0],
                serde_json::json!({"raw": "aGVsbG8", "threadId": "t-1"}),
                "raw is URL-safe base64 without padding and the thread is attached"
            );
        }

        #[tokio::test]
        async fn a_400_rejection_is_a_definite_failure() {
            let (definite, message) = send_with(400, r#"{"error":{"code":400}}"#)
                .await
                .unwrap_err();
            assert!(
                definite,
                "an explicit client rejection proves nothing was sent"
            );
            assert!(message.contains("HTTP 400"), "{message}");
            assert!(message.contains("Restore the draft"), "{message}");
        }

        #[tokio::test]
        async fn a_408_timeout_is_uncertain() {
            let (definite, message) = send_with(408, "").await.unwrap_err();
            assert!(!definite, "a request timeout may follow acceptance");
            assert!(message.contains("HTTP 408"), "{message}");
            assert!(message.contains("Delivery is uncertain"), "{message}");
        }

        #[tokio::test]
        async fn a_503_server_error_is_uncertain() {
            let (definite, message) = send_with(503, "").await.unwrap_err();
            assert!(!definite, "a server error may follow acceptance");
            assert!(message.contains("HTTP 503"), "{message}");
            assert!(message.contains("Delivery is uncertain"), "{message}");
        }

        #[tokio::test]
        async fn a_malformed_success_body_is_uncertain() {
            let (definite, message) = send_with(200, "not json").await.unwrap_err();
            assert!(
                !definite,
                "Gmail answered 2xx, so the message may have been sent"
            );
            assert!(message.contains("could not be read"), "{message}");

            let (definite, _) = send_with(200, r#"{"id":"m-1"}"#).await.unwrap_err();
            assert!(!definite, "a 2xx body missing threadId is also unreadable");
        }

        #[tokio::test]
        async fn a_transport_failure_is_uncertain() {
            // Reserve a loopback port, then close it so the connection is refused.
            let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
                .await
                .unwrap();
            let base = format!("http://{}", listener.local_addr().unwrap());
            drop(listener);
            let delivery = client(&base).prepare_delivery().await.unwrap();

            let (definite, message) = delivery.send_once(b"raw", None).await.unwrap_err();

            assert!(
                !definite,
                "a transport failure cannot prove the send did not land"
            );
            assert!(message.contains("Check sent mail"), "{message}");
        }

        fn message(id: &str, message_id: &str, from: &str, labels: &[&str]) -> serde_json::Value {
            serde_json::json!({
                "id": id,
                "threadId": format!("thread-{id}"),
                "labelIds": labels,
                "payload": {
                    "headers": [
                        {"name": "Message-ID", "value": message_id},
                        {"name": "From", "value": from},
                    ],
                },
            })
        }

        async fn find_with(
            candidates: &[(&str, u16, serde_json::Value)],
        ) -> (ProviderResult<Option<DeliveryReceipt>>, Stub) {
            let stub = Stub::default();
            *stub.search.lock().unwrap() = if candidates.is_empty() {
                serde_json::json!({"resultSizeEstimate": 0})
            } else {
                serde_json::json!({
                    "messages": candidates
                        .iter()
                        .map(|(id, _, _)| serde_json::json!({"id": id, "threadId": format!("thread-{id}")}))
                        .collect::<Vec<_>>(),
                })
            };
            for (id, status, body) in candidates {
                stub.messages
                    .lock()
                    .unwrap()
                    .insert(id.to_string(), (*status, body.clone()));
            }
            let base = serve(stub.clone()).await;
            let result = client(&base).find_sent_copy(OPERATION, SENDER).await;
            (result, stub)
        }

        #[tokio::test]
        async fn a_verified_sent_copy_is_found() {
            let (result, stub) = find_with(&[(
                "m-1",
                200,
                message(
                    "m-1",
                    "<op-1@threestrands.local>",
                    "Me <ME@example.com>",
                    &["SENT"],
                ),
            )])
            .await;

            let receipt = result.unwrap().expect("verified copy");
            assert_eq!(receipt.provider_message_id, "m-1");
            assert_eq!(receipt.thread_id.as_deref(), Some("thread-m-1"));
            assert_eq!(
                *stub.searches.lock().unwrap(),
                vec!["in:sent rfc822msgid:op-1@threestrands.local".to_string()]
            );
        }

        #[tokio::test]
        async fn an_empty_search_finds_no_sent_copy() {
            let (result, _) = find_with(&[]).await;
            assert!(result.unwrap().is_none());
        }

        #[tokio::test]
        async fn search_hits_that_fail_verification_are_not_a_sent_copy() {
            let candidates = [
                (
                    "wrong-id",
                    message("wrong-id", "<op-2@threestrands.local>", SENDER, &["SENT"]),
                ),
                (
                    "wrong-sender",
                    message(
                        "wrong-sender",
                        "<op-1@threestrands.local>",
                        "other@example.com",
                        &["SENT"],
                    ),
                ),
                (
                    "two-senders",
                    message(
                        "two-senders",
                        "<op-1@threestrands.local>",
                        "me@example.com, other@example.com",
                        &["SENT"],
                    ),
                ),
                (
                    "not-sent",
                    message("not-sent", "<op-1@threestrands.local>", SENDER, &["INBOX"]),
                ),
            ];
            for (id, body) in candidates {
                let (result, _) = find_with(&[(id, 200, body)]).await;
                assert!(
                    result.unwrap().is_none(),
                    "candidate {id} must not verify as the sent copy"
                );
            }
        }

        #[tokio::test]
        async fn verification_skips_unverified_hits_before_a_verified_one() {
            let (result, _) = find_with(&[
                (
                    "decoy",
                    200,
                    message("decoy", "<op-1@threestrands.local>", SENDER, &["DRAFT"]),
                ),
                (
                    "real",
                    200,
                    message("real", "op-1@threestrands.local", SENDER, &["SENT"]),
                ),
            ])
            .await;
            assert_eq!(result.unwrap().unwrap().provider_message_id, "real");
        }

        #[tokio::test]
        async fn a_candidate_that_cannot_be_fetched_is_an_error_not_absence() {
            let (result, _) =
                find_with(&[("vanished", 404, serde_json::json!({"error": {"code": 404}}))]).await;
            assert!(
                matches!(result, Err(ProviderError::NotFound)),
                "unexpected result: {:?}",
                result.map(|found| found.map(|r| r.provider_message_id))
            );
        }
    }

    #[test]
    fn gmail_errors_read_as_status_message_and_reason() {
        let quota = r#"{
  "error": {
    "code": 403,
    "message": "Quota exceeded for quota metric 'Total Query Cost' and limit 'Units per minute per user'.",
    "errors": [
      {
        "message": "Quota exceeded for quota metric 'Total Query Cost' and limit 'Units per minute per user'.",
        "domain": "usageLimits",
        "reason": "rateLimitExceeded"
      }
    ],
    "status": "PERMISSION_DENIED"
  }
}"#;
        assert_eq!(
            gmail_error_detail(StatusCode::FORBIDDEN, quota),
            "403 Forbidden: Quota exceeded for quota metric 'Total Query Cost' and limit 'Units per minute per user'. (rateLimitExceeded)"
        );
        // Only the item carries a message, or only a reason.
        assert_eq!(
            gmail_error_detail(
                StatusCode::BAD_REQUEST,
                r#"{"error":{"errors":[{"message":"Invalid id value","reason":"invalidArgument"}]}}"#
            ),
            "400 Bad Request: Invalid id value (invalidArgument)"
        );
        assert_eq!(
            gmail_error_detail(
                StatusCode::FORBIDDEN,
                r#"{"error":{"errors":[{"reason":"insufficientPermissions"}]}}"#
            ),
            "403 Forbidden: insufficientPermissions"
        );
    }

    #[test]
    fn a_reply_that_is_not_gmail_error_json_stays_on_one_short_line() {
        assert_eq!(
            gmail_error_detail(StatusCode::BAD_GATEWAY, ""),
            "502 Bad Gateway"
        );
        assert_eq!(
            gmail_error_detail(
                StatusCode::SERVICE_UNAVAILABLE,
                "<html>\n  <body>Down</body>\n</html>"
            ),
            "503 Service Unavailable: <html> <body>Down</body> </html>"
        );
        let long = "é".repeat(MAX_RAW_ERROR_CHARS + 50);
        let detail = gmail_error_detail(StatusCode::INTERNAL_SERVER_ERROR, &long);
        assert!(detail.ends_with('…'));
        assert_eq!(
            detail.chars().filter(|c| *c == 'é').count(),
            MAX_RAW_ERROR_CHARS
        );
        assert!(
            !gmail_error_detail(StatusCode::FORBIDDEN, r#"{"error":{"message":"a\nb"}}"#)
                .contains('\n')
        );
    }

    #[test]
    fn recognizes_gmail_quota_errors_returned_as_forbidden() {
        assert!(is_quota_error(
            r#"{"error":{"errors":[{"reason":"rateLimitExceeded"}]}}"#
        ));
        assert!(is_quota_error(
            r#"{"error":{"message":"Quota exceeded for quota metric 'Total Query Cost'"}}"#
        ));
        assert!(!is_quota_error(
            r#"{"error":{"errors":[{"reason":"insufficientPermissions"}]}}"#
        ));
    }

    #[test]
    fn every_client_for_an_account_spends_one_quota_budget() {
        let credential = || {
            OAuthCredential::in_memory_for_test(
                "http://127.0.0.1:9/token",
                crate::auth::Tokens {
                    access_token: "token".into(),
                    refresh_token: None,
                    expires_at: u64::MAX,
                },
            )
        };
        // Sync, message opens, attachments, and sending each build their own
        // client; they must not each get a full budget.
        assert!(Arc::ptr_eq(
            &GmailClient::new(credential()).quota,
            &GmailClient::new(credential()).quota
        ));
    }

    #[test]
    fn quota_retries_wait_for_the_usage_window() {
        assert_eq!(retry_delay(0, true), Duration::from_secs(15));
        assert_eq!(retry_delay(2, true), Duration::from_secs(60));
        assert_eq!(retry_delay(2, false), Duration::from_secs(4));
    }

    #[test]
    fn only_temporary_authentication_errors_retry_mutations() {
        assert!(ProviderError::TransientTransport("offline".into()).retry_mutation());
        assert!(ProviderError::RetryableServer("503".into()).retry_mutation());
        assert!(
            ProviderError::Authentication("token endpoint unavailable".into()).retry_mutation()
        );
        assert!(
            ProviderError::ReauthenticationRequired("invalid_grant".into())
                .requires_reauthentication()
        );
        assert!(
            !ProviderError::ReauthenticationRequired("401".into()).retry_mutation(),
            "persistent authentication failures must pause instead of rescheduling"
        );
        assert!(!ProviderError::InvalidOperation("bad label".into()).retry_mutation());
        assert!(
            !ProviderError::PermanentClientRejection("permission denied".into()).retry_mutation()
        );
    }

    #[test]
    fn persistent_unauthorized_response_requires_reauthentication() {
        assert!(matches!(
            classify_client_rejection(StatusCode::UNAUTHORIZED, "401".into()),
            ProviderError::ReauthenticationRequired(_)
        ));
    }

    #[test]
    fn spam_message_modify_payload_adds_spam_and_removes_inbox() {
        let ids = vec!["message-1".to_string(), "message-2".to_string()];
        let add = vec!["SPAM".to_string()];
        let remove = vec!["INBOX".to_string()];
        let payload = serde_json::to_value(BatchModifyRequest {
            ids: &ids,
            add_label_ids: &add,
            remove_label_ids: &remove,
        })
        .unwrap();

        assert_eq!(
            payload,
            serde_json::json!({
                "ids": ["message-1", "message-2"],
                "addLabelIds": ["SPAM"],
                "removeLabelIds": ["INBOX"],
            }),
        );
        assert!(message_modify_url(API, &ids)
            .unwrap()
            .ends_with("/messages/batchModify"));
        assert!(message_modify_url(API, &ids[..1])
            .unwrap()
            .ends_with("/messages/message-1/modify"));
    }

    mod thread_fetch_errors {
        use axum::{
            extract::{Path, State},
            http::StatusCode as HttpStatus,
            routing::get,
            Router,
        };
        use std::sync::{Arc, Mutex as StdMutex};

        use super::*;
        use crate::auth::Tokens;

        const INVALID_ID: &str = r#"{"error":{"code":400,"message":"Invalid id value","errors":[{"message":"Invalid id value","domain":"global","reason":"invalidArgument"}],"status":"INVALID_ARGUMENT"}}"#;
        const FAILED_PRECONDITION: &str = r#"{"error":{"code":400,"message":"Precondition check failed.","errors":[{"message":"Precondition check failed.","domain":"global","reason":"failedPrecondition"}],"status":"FAILED_PRECONDITION"}}"#;

        async fn serve(status: u16, body: &'static str) -> String {
            let reply = Arc::new(StdMutex::new((status, body)));
            let router = Router::new()
                .route(
                    "/threads/{id}",
                    get(
                        |State(reply): State<Arc<StdMutex<(u16, &'static str)>>>,
                         Path(_): Path<String>| async move {
                            let (status, body) = *reply.lock().unwrap();
                            (HttpStatus::from_u16(status).unwrap(), body)
                        },
                    ),
                )
                .with_state(reply);
            let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
                .await
                .unwrap();
            let address = listener.local_addr().unwrap();
            tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
            format!("http://{address}")
        }

        async fn fetch(status: u16, body: &'static str) -> ProviderResult<Vec<RawMessage>> {
            let base = serve(status, body).await;
            GmailClient::new(OAuthCredential::in_memory_for_test(
                &format!("{base}/token"),
                Tokens {
                    access_token: "token".into(),
                    refresh_token: Some("refresh".into()),
                    expires_at: u64::MAX,
                },
            ))
            .with_api_base(&base)
            .fetch_thread("t-1")
            .await
        }

        #[tokio::test]
        async fn a_404_and_the_structured_invalid_id_answer_say_the_thread_is_gone() {
            assert!(matches!(
                fetch(404, "{}").await,
                Err(ProviderError::NotFound)
            ));
            assert!(matches!(
                fetch(400, INVALID_ID).await,
                Err(ProviderError::NotFound)
            ));
        }

        #[tokio::test]
        async fn other_400s_do_not_say_the_thread_is_gone() {
            for body in [FAILED_PRECONDITION, "not json", "{}"] {
                assert!(
                    matches!(
                        fetch(400, body).await,
                        Err(ProviderError::InvalidOperation(_))
                    ),
                    "{body}"
                );
            }
            assert!(matches!(
                fetch(422, INVALID_ID).await,
                Err(ProviderError::InvalidOperation(_))
            ));
        }

        #[test]
        fn only_a_400_with_an_invalid_argument_error_names_the_identifier_invalid() {
            assert!(is_invalid_identifier(StatusCode::BAD_REQUEST, INVALID_ID));
            assert!(!is_invalid_identifier(
                StatusCode::BAD_REQUEST,
                FAILED_PRECONDITION
            ));
            assert!(!is_invalid_identifier(StatusCode::FORBIDDEN, INVALID_ID));
            // Message wording alone proves nothing without the structured reason.
            assert!(!is_invalid_identifier(
                StatusCode::BAD_REQUEST,
                r#"{"error":{"message":"Invalid id value"}}"#
            ));
        }
    }

    /// The retry loop in `send_with_retries`, driven through a scripted raw
    /// HTTP server. Backoff waits are recorded, not slept (the client's
    /// request timeouts make a paused tokio clock race the socket).
    mod request_retries {
        use std::sync::{
            atomic::{AtomicUsize, Ordering},
            Arc,
        };

        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        use super::*;
        use crate::auth::Tokens;

        #[derive(Clone, Copy)]
        enum Step {
            /// Close the connection without answering: a transport error.
            Drop,
            Reply {
                status: u16,
                retry_after: Option<&'static str>,
                body: &'static str,
            },
        }

        const OK: Step = Step::Reply {
            status: 200,
            retry_after: None,
            body: r#"{"messages":[]}"#,
        };

        fn failure(status: u16, retry_after: Option<&'static str>) -> Step {
            Step::Reply {
                status,
                retry_after,
                body: "{}",
            }
        }

        /// Answers each connection with the next step, repeating the last
        /// one once the script runs out. Returns the base URL and the number
        /// of requests received.
        async fn serve(script: Vec<Step>) -> (String, Arc<AtomicUsize>) {
            let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
                .await
                .unwrap();
            let base = format!("http://{}", listener.local_addr().unwrap());
            let attempts = Arc::new(AtomicUsize::new(0));
            let counter = attempts.clone();
            tokio::spawn(async move {
                loop {
                    let (mut stream, _) = listener.accept().await.unwrap();
                    let index = counter.fetch_add(1, Ordering::SeqCst);
                    let step = script[index.min(script.len() - 1)];
                    let mut seen = Vec::new();
                    let mut chunk = [0_u8; 1024];
                    while !seen.windows(4).any(|window| window == b"\r\n\r\n") {
                        match stream.read(&mut chunk).await {
                            Ok(0) | Err(_) => break,
                            Ok(read) => seen.extend_from_slice(&chunk[..read]),
                        }
                    }
                    let Step::Reply {
                        status,
                        retry_after,
                        body,
                    } = step
                    else {
                        continue; // dropping the stream closes it unanswered
                    };
                    let retry_after = retry_after
                        .map(|value| format!("Retry-After: {value}\r\n"))
                        .unwrap_or_default();
                    let reply = format!(
                        "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\n{retry_after}Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    let _ = stream.write_all(reply.as_bytes()).await;
                }
            });
            (base, attempts)
        }

        fn client(base: &str) -> GmailClient {
            GmailClient::new(OAuthCredential::in_memory_for_test(
                &format!("{base}/token"),
                Tokens {
                    access_token: "token".into(),
                    refresh_token: Some("refresh".into()),
                    expires_at: u64::MAX,
                },
            ))
            .with_api_base(base)
        }

        /// A client whose retry waits are recorded instead of slept.
        fn recording_client(base: &str) -> (GmailClient, Arc<std::sync::Mutex<Vec<Duration>>>) {
            let waits = Arc::new(std::sync::Mutex::new(Vec::new()));
            let mut client = client(base);
            client.recorded_waits = Some(waits.clone());
            (client, waits)
        }

        /// Each wait is the backoff plus under 250 ms of jitter.
        fn assert_waits(waits: &[Duration], seconds: &[u64]) {
            assert_eq!(waits.len(), seconds.len(), "{waits:?}");
            for (wait, base) in waits.iter().zip(seconds) {
                let base = Duration::from_secs(*base);
                assert!(
                    *wait >= base && *wait < base + Duration::from_millis(250),
                    "waited {wait:?}, expected {base:?} plus jitter"
                );
            }
        }

        /// Runs one thread fetch against `script`; returns its result, the
        /// attempts made and the waits between them.
        async fn fetch(
            script: Vec<Step>,
        ) -> (ProviderResult<Vec<RawMessage>>, usize, Vec<Duration>) {
            let (base, attempts) = serve(script).await;
            let (client, waits) = recording_client(&base);
            let result = client.fetch_thread("t-1").await;
            let waits = waits.lock().unwrap().clone();
            (result, attempts.load(Ordering::SeqCst), waits)
        }

        #[test]
        fn retry_after_is_whole_seconds_clamped_to_one_to_sixty() {
            let seconds = |value| parse_retry_after(Some(value)).map(|delay| delay.as_secs());
            assert_eq!(seconds("0"), Some(1)); // below the floor
            assert_eq!(seconds("1"), Some(1)); // exact lower limit
            assert_eq!(seconds("7"), Some(7)); // inside
            assert_eq!(seconds("60"), Some(60)); // exact upper limit
            assert_eq!(seconds("61"), Some(60)); // above the ceiling
            assert_eq!(seconds("999999999999"), Some(60));
            for unusable in ["soon", "-5", "1.5", "", "Wed, 21 Oct 2026 07:28:00 GMT"] {
                assert_eq!(seconds(unusable), None, "{unusable:?}");
            }
            assert_eq!(parse_retry_after(None), None);
        }

        #[tokio::test]
        async fn a_server_error_is_retried_after_the_backoff_and_then_succeeds() {
            let (result, attempts, waits) = fetch(vec![failure(503, None), OK]).await;
            assert!(result.is_ok());
            assert_eq!(attempts, 2);
            assert_waits(&waits, &[1]);
        }

        #[tokio::test]
        async fn retries_run_out_after_five_attempts_and_surface_the_last_error() {
            let (result, attempts, waits) = fetch(vec![failure(500, None)]).await;
            assert_eq!(attempts, 5, "one try plus RETRIES retries");
            match result {
                Err(ProviderError::RetryableServer(detail)) => {
                    assert!(detail.contains("500"), "{detail}")
                }
                other => panic!("expected RetryableServer, got {other:?}"),
            }
            assert_waits(&waits, &[1, 2, 4, 8]);
        }

        #[tokio::test]
        async fn the_wait_follows_retry_after_clamped_to_one_to_sixty_seconds() {
            for (header, expected) in [
                ("0", 1),
                ("1", 1),
                ("7", 7),
                ("60", 60),
                ("61", 60),
                ("3600", 60),
            ] {
                let (result, attempts, waits) = fetch(vec![failure(503, Some(header)), OK]).await;
                assert!(result.is_ok(), "{header}");
                assert_eq!(attempts, 2, "{header}");
                assert_waits(&waits, &[expected]);
            }
        }

        #[tokio::test]
        async fn a_missing_or_garbage_retry_after_falls_back_to_the_doubling_backoff() {
            for header in [None, Some("soon")] {
                let (result, attempts, waits) =
                    fetch(vec![failure(503, header), failure(503, header), OK]).await;
                assert!(result.is_ok(), "{header:?}");
                assert_eq!(attempts, 3, "{header:?}");
                assert_waits(&waits, &[1, 2]);
            }
        }

        #[tokio::test]
        async fn a_dropped_connection_is_retried_and_then_succeeds() {
            let (result, attempts, waits) = fetch(vec![Step::Drop, OK]).await;
            assert!(result.is_ok());
            assert_eq!(attempts, 2);
            assert_waits(&waits, &[1]);
        }

        #[tokio::test]
        async fn transport_errors_that_never_clear_surface_as_transient_after_all_retries() {
            let (result, attempts, waits) = fetch(vec![Step::Drop]).await;
            assert_eq!(attempts, 5);
            assert!(matches!(result, Err(ProviderError::TransientTransport(_))));
            assert_waits(&waits, &[1, 2, 4, 8]);
        }

        #[tokio::test]
        async fn a_history_404_is_an_invalid_cursor_without_retrying() {
            let (base, attempts) = serve(vec![failure(404, None)]).await;
            let (client, waits) = recording_client(&base);
            let result = client.poll(&SyncCursor::new("12345")).await;
            assert!(matches!(result, Err(ProviderError::InvalidCursor)));
            assert_eq!(attempts.load(Ordering::SeqCst), 1);
            assert!(waits.lock().unwrap().is_empty());
        }

        #[tokio::test]
        async fn a_404_outside_history_is_not_found_without_retrying() {
            let (result, attempts, waits) = fetch(vec![failure(404, None)]).await;
            assert!(matches!(result, Err(ProviderError::NotFound)));
            assert_eq!(attempts, 1);
            assert!(waits.is_empty());
        }

        #[tokio::test]
        async fn a_request_that_must_not_be_replayed_is_sent_once_whatever_the_failure() {
            for step in [failure(503, Some("1")), failure(429, None), Step::Drop] {
                let (base, attempts) = serve(vec![step, OK]).await;
                let (client, waits) = recording_client(&base);
                let request = client
                    .request(Method::POST, format!("{base}/labels"))
                    .await
                    .unwrap();
                let result = client.send_without_replay(request).await;
                assert!(result.is_err());
                assert_eq!(attempts.load(Ordering::SeqCst), 1);
                assert!(waits.lock().unwrap().is_empty());
            }
        }
    }

    mod server_drafts {
        use std::{
            collections::HashMap,
            sync::{Arc, Mutex as StdMutex},
        };

        use axum::{
            extract::{Path, Query, State},
            http::{Method as HttpMethod, StatusCode as HttpStatus},
            routing::{any, get},
            Json, Router,
        };

        use super::*;
        use crate::auth::Tokens;

        #[derive(Clone, Default)]
        struct Stub {
            /// (method, path, query or JSON body) per request.
            seen: Arc<StdMutex<Vec<(String, String, serde_json::Value)>>>,
            /// Status for the next responses, in order; 200 once exhausted.
            statuses: Arc<StdMutex<Vec<u16>>>,
        }

        impl Stub {
            fn next_status(&self) -> HttpStatus {
                let mut statuses = self.statuses.lock().unwrap();
                let status = if statuses.is_empty() {
                    200
                } else {
                    statuses.remove(0)
                };
                HttpStatus::from_u16(status).unwrap()
            }
        }

        async fn serve(stub: Stub) -> String {
            let router = Router::new()
                .route(
                    "/drafts",
                    get(|State(stub): State<Stub>, Query(query): Query<HashMap<String, String>>| async move {
                        stub.seen.lock().unwrap().push(("GET".into(), "/drafts".into(), serde_json::json!(query)));
                        let page = if query.get("pageToken").map(String::as_str) == Some("p2") {
                            serde_json::json!({"drafts": [{"id": "d-8", "message": {"id": "m-8"}}]})
                        } else {
                            serde_json::json!({"drafts": [{"id": "d-7", "message": {"id": "m-7"}}], "nextPageToken": "p2"})
                        };
                        (stub.next_status(), Json(page))
                    })
                    .post(|State(stub): State<Stub>, Json(body): Json<serde_json::Value>| async move {
                        stub.seen.lock().unwrap().push(("POST".into(), "/drafts".into(), body));
                        (stub.next_status(), Json(serde_json::json!({"id": "d-1", "message": {"id": "m-1"}})))
                    }),
                )
                .route(
                    "/drafts/{id}",
                    any(|State(stub): State<Stub>, method: HttpMethod, Path(id): Path<String>, Query(query): Query<HashMap<String, String>>, body: String| async move {
                        let body = serde_json::from_str(&body).unwrap_or(serde_json::json!(query));
                        stub.seen.lock().unwrap().push((method.to_string(), format!("/drafts/{id}"), body));
                        use base64::Engine;
                        let raw = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(b"Subject: Hi\r\n\r\nBody");
                        (stub.next_status(), Json(serde_json::json!({"id": id, "message": {"id": "m-2", "threadId": "t-3", "raw": raw}})))
                    }),
                )
                .with_state(stub);
            let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
                .await
                .unwrap();
            let address = listener.local_addr().unwrap();
            tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
            format!("http://{address}")
        }

        fn client(base: &str) -> GmailClient {
            GmailClient::new(OAuthCredential::in_memory_for_test(
                &format!("{base}/token"),
                Tokens {
                    access_token: "token".into(),
                    refresh_token: Some("refresh".into()),
                    expires_at: u64::MAX,
                },
            ))
            .with_api_base(base)
        }

        fn raw_of(body: &serde_json::Value) -> Vec<u8> {
            use base64::Engine;
            base64::engine::general_purpose::URL_SAFE_NO_PAD
                .decode(body["message"]["raw"].as_str().unwrap())
                .unwrap()
        }

        #[tokio::test]
        async fn gmail_keeps_server_drafts() {
            assert!(client("http://127.0.0.1:9").server_drafts());
        }

        #[tokio::test]
        async fn create_and_update_send_the_raw_message_in_its_thread() {
            let stub = Stub::default();
            let gmail = client(&serve(stub.clone()).await);
            let created = gmail
                .create_server_draft(b"Subject: Hi\r\n\r\nBody", Some("t-9"))
                .await
                .unwrap();
            assert_eq!(
                created,
                ServerDraft {
                    id: "d-1".into(),
                    version: Some("m-1".into())
                }
            );
            let updated = gmail
                .update_server_draft("d-1", b"Subject: Hi\r\n\r\nEdited", None)
                .await
                .unwrap();
            assert_eq!(
                updated,
                ServerDraft {
                    id: "d-1".into(),
                    version: Some("m-2".into())
                }
            );

            let seen = stub.seen.lock().unwrap().clone();
            assert_eq!(
                (seen[0].0.as_str(), seen[0].1.as_str()),
                ("POST", "/drafts")
            );
            assert_eq!(raw_of(&seen[0].2), b"Subject: Hi\r\n\r\nBody");
            assert_eq!(seen[0].2["message"]["threadId"], "t-9");
            assert_eq!(
                (seen[1].0.as_str(), seen[1].1.as_str()),
                ("PUT", "/drafts/d-1")
            );
            assert_eq!(seen[1].2["id"], "d-1");
            assert_eq!(raw_of(&seen[1].2), b"Subject: Hi\r\n\r\nEdited");
            assert!(seen[1].2["message"].get("threadId").is_none());
        }

        #[tokio::test]
        async fn a_failed_create_is_never_replayed() {
            let stub = Stub::default();
            stub.statuses.lock().unwrap().push(503);
            let gmail = client(&serve(stub.clone()).await);
            let result = gmail.create_server_draft(b"raw", None).await;
            assert!(
                matches!(result, Err(ProviderError::RetryableServer(_))),
                "{result:?}"
            );
            assert_eq!(
                stub.seen.lock().unwrap().len(),
                1,
                "a replayed create could leave two drafts"
            );
        }

        #[tokio::test]
        async fn a_quota_rejection_holds_back_every_request_on_the_account() {
            let stub = Stub::default();
            stub.statuses.lock().unwrap().push(429);
            let gmail = client(&serve(stub.clone()).await);
            assert!(gmail.quota.paused_for().is_zero());
            let result = gmail.create_server_draft(b"raw", None).await;
            assert!(
                matches!(result, Err(ProviderError::RetryableServer(_))),
                "{result:?}"
            );
            // The create is not replayed, but the account still backs off for
            // Gmail's usage window before its next request of any kind.
            assert_eq!(stub.seen.lock().unwrap().len(), 1);
            assert!(
                gmail.quota.paused_for() >= Duration::from_secs(14),
                "{:?}",
                gmail.quota.paused_for()
            );
        }

        #[tokio::test]
        async fn other_rejections_do_not_pause_the_account() {
            let stub = Stub::default();
            stub.statuses.lock().unwrap().push(503);
            let gmail = client(&serve(stub.clone()).await);
            let _ = gmail.create_server_draft(b"raw", None).await;
            assert!(gmail.quota.paused_for().is_zero());
        }

        #[tokio::test]
        async fn updates_and_deletes_report_a_draft_deleted_on_the_server() {
            let stub = Stub::default();
            stub.statuses.lock().unwrap().extend([404, 404]);
            let gmail = client(&serve(stub.clone()).await);
            assert!(matches!(
                gmail.update_server_draft("gone", b"raw", None).await,
                Err(ProviderError::NotFound)
            ));
            assert!(matches!(
                gmail.delete_server_draft("gone").await,
                Err(ProviderError::NotFound)
            ));
            let seen = stub.seen.lock().unwrap().clone();
            assert_eq!(
                (seen[1].0.as_str(), seen[1].1.as_str()),
                ("DELETE", "/drafts/gone")
            );
        }

        #[tokio::test]
        async fn listing_follows_every_page_and_reports_versions() {
            let stub = Stub::default();
            let gmail = client(&serve(stub.clone()).await);
            let listed = gmail.list_server_drafts().await.unwrap();
            assert_eq!(
                listed,
                [
                    ServerDraft {
                        id: "d-7".into(),
                        version: Some("m-7".into())
                    },
                    ServerDraft {
                        id: "d-8".into(),
                        version: Some("m-8".into())
                    },
                ]
            );
            let seen = stub.seen.lock().unwrap().clone();
            assert_eq!(seen[1].2["pageToken"], "p2");
        }

        #[tokio::test]
        async fn a_refused_listing_is_not_replayed() {
            // The draft pull's own schedule retries, with backoff.
            let stub = Stub::default();
            stub.statuses.lock().unwrap().push(503);
            let gmail = client(&serve(stub.clone()).await);
            assert!(matches!(
                gmail.list_server_drafts().await,
                Err(ProviderError::RetryableServer(_))
            ));
            assert_eq!(stub.seen.lock().unwrap().len(), 1);
        }

        #[tokio::test]
        async fn an_account_with_no_drafts_lists_none() {
            // Gmail sends 204 and no body when the fields mask leaves nothing.
            let stub = Stub::default();
            stub.statuses.lock().unwrap().push(204);
            let gmail = client(&serve(stub.clone()).await);
            assert_eq!(gmail.list_server_drafts().await.unwrap(), []);
            assert_eq!(stub.seen.lock().unwrap().len(), 1);
        }

        #[tokio::test]
        async fn an_empty_reply_where_a_draft_is_required_names_what_is_missing() {
            let stub = Stub::default();
            stub.statuses.lock().unwrap().push(204);
            let gmail = client(&serve(stub.clone()).await);
            let error = gmail
                .update_server_draft("d-1", b"raw", None)
                .await
                .unwrap_err();
            assert!(
                matches!(&error, ProviderError::RetryableServer(detail) if detail.contains("missing field `id`")),
                "{error:?}"
            );
        }

        #[tokio::test]
        async fn fetching_returns_the_raw_message_and_thread() {
            let stub = Stub::default();
            let gmail = client(&serve(stub.clone()).await);
            let fetched = gmail.fetch_server_draft("d-1").await.unwrap();
            assert_eq!(fetched.raw, b"Subject: Hi\r\n\r\nBody");
            assert_eq!(fetched.thread_id.as_deref(), Some("t-3"));
            assert_eq!(
                fetched.draft,
                ServerDraft {
                    id: "d-1".into(),
                    version: Some("m-2".into())
                }
            );
            assert_eq!(stub.seen.lock().unwrap()[0].2["format"], "raw");
        }

        #[tokio::test]
        async fn the_version_check_reads_no_content_and_reports_a_deleted_draft() {
            let stub = Stub::default();
            let gmail = client(&serve(stub.clone()).await);
            assert_eq!(
                gmail.server_draft_version("d-1").await.unwrap().as_deref(),
                Some("m-2")
            );
            assert_eq!(stub.seen.lock().unwrap()[0].2["format"], "minimal");
            stub.statuses.lock().unwrap().push(404);
            assert_eq!(gmail.server_draft_version("gone").await.unwrap(), None);
        }

        #[tokio::test]
        async fn find_searches_drafts_by_exact_message_id() {
            let stub = Stub::default();
            let gmail = client(&serve(stub.clone()).await);
            let found = gmail
                .find_server_draft("draft-1@threestrands.local")
                .await
                .unwrap();
            assert_eq!(
                found,
                Some(ServerDraft {
                    id: "d-7".into(),
                    version: Some("m-7".into())
                })
            );
            let seen = stub.seen.lock().unwrap().clone();
            assert_eq!(seen[0].2["q"], "rfc822msgid:draft-1@threestrands.local");
        }
    }

    #[test]
    fn empty_message_batch_has_no_modify_url() {
        assert_eq!(message_modify_url(API, &[]), None);
    }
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
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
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
