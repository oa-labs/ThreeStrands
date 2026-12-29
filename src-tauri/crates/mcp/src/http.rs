//! Optional loopback-only Streamable HTTP MCP listener for remote
//! assistants such as Grok Bot behind a user-managed HTTPS tunnel
//! (Cloudflare Tunnel, Tailscale Funnel, etc.).
//!
//! Security contract:
//! - Binds strictly to loopback (`127.0.0.1` or `::1`); non-loopback
//!   addresses are refused before opening a socket.
//! - Every request to `/mcp` requires a valid, unrevoked capability
//!   token via `Authorization: Bearer <token>`. Tokens are capped at
//!   `read_only` / `read_organize` and verified live against SQLite on
//!   every request, so revoking a token takes effect immediately.
//! - Non-loopback `Origin` headers are rejected (`403`) to defend
//!   against browser CSRF / DNS rebinding. No CORS headers are emitted.
//!   Missing `Origin` with a non-loopback `Host` header is allowed so
//!   HTTPS tunnels work out of the box.
//! - Every tool call routes through [`host::execute_tool_call`],
//!   sharing the semaphore, access-level gate, account visibility,
//!   response size bound, and `mcp_activity` audit log with stdio MCP
//!   and the CLI.

use std::collections::HashMap;
use std::convert::Infallible;
use std::net::SocketAddr;
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};

use bytes::Bytes;
use http::{header, HeaderMap, HeaderValue, Method, Request, Response, StatusCode};
use http_body_util::{BodyExt as _, Full, Limited};
use hyper::body::Incoming;
use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper_util::rt::TokioIo;
use serde_json::{json, Map, Value};
use tokio::net::TcpListener;
use tokio::sync::Mutex as AsyncMutex;
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

use crate::db::mcp::VerifiedMcpToken;
use crate::mcp::host::{self, BaseContext, SessionAuth, ToolCallExecution, ToolContext};
use crate::mcp::policy::{allow_session, MAX_CLIENT_NAME_CHARS};

/// HTTP route serving the MCP Streamable HTTP endpoint.
pub const MCP_HTTP_PATH: &str = "/mcp";
/// Streaming cap on one incoming HTTP request body (1 MiB).
const MAX_HTTP_BODY_BYTES: usize = 1024 * 1024;
/// Bound on the `Authorization` header length.
const MAX_AUTH_HEADER_BYTES: usize = 4096;
/// Bound on the `Mcp-Session-Id` header length.
const MAX_SESSION_ID_BYTES: usize = 128;
/// Idle HTTP sessions older than this are evicted before accepting new ones.
const SESSION_IDLE_TTL: Duration = Duration::from_secs(2 * 60 * 60);

const HEADER_MCP_SESSION_ID: &str = "mcp-session-id";
const HEADER_MCP_PROTOCOL_VERSION: &str = "mcp-protocol-version";

type HttpBody = Full<Bytes>;

struct HttpSession {
    token_id: String,
    context: ToolContext,
    protocol_version: String,
    last_seen: Instant,
}

#[derive(Clone)]
struct HttpState {
    base: BaseContext,
    sessions: Arc<AsyncMutex<HashMap<String, HttpSession>>>,
}

/// Live loopback Streamable HTTP MCP server handle.
pub struct McpHttpServer {
    bound_addr: SocketAddr,
    shutdown: CancellationToken,
    task: Option<JoinHandle<()>>,
    sessions: Arc<AsyncMutex<HashMap<String, HttpSession>>>,
}

impl McpHttpServer {
    /// Binds and starts the Streamable HTTP MCP server on `bind_addr`.
    /// Refuses non-loopback IP addresses.
    pub async fn start(bind_addr: SocketAddr, base: BaseContext) -> std::io::Result<Self> {
        if !bind_addr.ip().is_loopback() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "HTTP MCP listener must bind to a loopback address (127.0.0.1 or ::1)",
            ));
        }
        let listener = TcpListener::bind(bind_addr).await?;
        let bound_addr = listener.local_addr()?;
        let shutdown = CancellationToken::new();
        let sessions = Arc::new(AsyncMutex::new(HashMap::new()));
        let state = HttpState {
            base,
            sessions: sessions.clone(),
        };
        let shutdown_task = shutdown.clone();
        let task = tokio::spawn(async move {
            accept_loop(listener, state, shutdown_task).await;
        });
        Ok(Self {
            bound_addr,
            shutdown,
            task: Some(task),
            sessions,
        })
    }

    pub fn bound_addr(&self) -> SocketAddr {
        self.bound_addr
    }

    pub fn endpoint_url(&self) -> String {
        match self.bound_addr {
            SocketAddr::V4(addr) => format!("http://{addr}{MCP_HTTP_PATH}"),
            SocketAddr::V6(addr) => format!("http://{addr}{MCP_HTTP_PATH}"),
        }
    }

    pub async fn active_session_count(&self) -> usize {
        self.sessions.lock().await.len()
    }

    /// Drops every HTTP session authenticated by `token_id`.
    pub async fn disconnect_token(&self, token_id: &str) -> usize {
        let mut guard = self.sessions.lock().await;
        let before = guard.len();
        guard.retain(|_, session| session.token_id != token_id);
        before.saturating_sub(guard.len())
    }

    /// Stops accepting new connections and clears live sessions.
    pub async fn shutdown(mut self) {
        self.shutdown.cancel();
        if let Some(task) = self.task.take() {
            let _ = tokio::time::timeout(Duration::from_secs(2), task).await;
        }
        self.sessions.lock().await.clear();
    }
}

impl Drop for McpHttpServer {
    fn drop(&mut self) {
        self.shutdown.cancel();
        if let Some(task) = self.task.take() {
            task.abort();
        }
    }
}

async fn accept_loop(listener: TcpListener, state: HttpState, shutdown: CancellationToken) {
    loop {
        tokio::select! {
            _ = shutdown.cancelled() => break,
            accepted = listener.accept() => {
                match accepted {
                    Ok((stream, _peer)) => {
                        let io = TokioIo::new(stream);
                        let state = state.clone();
                        let shutdown_conn = shutdown.clone();
                        tokio::spawn(async move {
                            let service = service_fn(move |req| {
                                let state = state.clone();
                                async move {
                                    Ok::<_, Infallible>(handle_request(req, state).await)
                                }
                            });
                            let conn = http1::Builder::new().serve_connection(io, service);
                            tokio::select! {
                                _ = shutdown_conn.cancelled() => {}
                                result = conn => {
                                    if let Err(error) = result {
                                        log::debug!(target: "mcp", "HTTP connection ended: {error}");
                                    }
                                }
                            }
                        });
                    }
                    Err(error) => {
                        if shutdown.is_cancelled() {
                            break;
                        }
                        log::warn!(target: "mcp", "HTTP accept failed: {error}");
                        tokio::time::sleep(Duration::from_millis(50)).await;
                    }
                }
            }
        }
    }
}

fn empty_response(status: StatusCode) -> Response<HttpBody> {
    Response::builder()
        .status(status)
        .body(Full::new(Bytes::new()))
        .unwrap_or_else(|_| Response::new(Full::new(Bytes::new())))
}

fn json_response(
    status: StatusCode,
    payload: &Value,
    session_id: Option<&str>,
    protocol_version: Option<&str>,
) -> Response<HttpBody> {
    let bytes = serde_json::to_vec(payload).unwrap_or_else(|_| b"{}".to_vec());
    let mut builder = Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, "application/json");
    if let Some(id) = session_id {
        if let Ok(value) = HeaderValue::from_str(id) {
            builder = builder.header(HEADER_MCP_SESSION_ID, value);
        }
    }
    if let Some(version) = protocol_version {
        if let Ok(value) = HeaderValue::from_str(version) {
            builder = builder.header(HEADER_MCP_PROTOCOL_VERSION, value);
        }
    }
    builder
        .body(Full::new(Bytes::from(bytes)))
        .unwrap_or_else(|_| empty_response(StatusCode::INTERNAL_SERVER_ERROR))
}

fn unauthorized_response() -> Response<HttpBody> {
    let mut response = json_response(
        StatusCode::UNAUTHORIZED,
        &json!({ "error": "invalid or missing bearer token" }),
        None,
        None,
    );
    response.headers_mut().insert(
        header::WWW_AUTHENTICATE,
        HeaderValue::from_static("Bearer realm=\"threestrands\""),
    );
    response
}

fn method_not_allowed() -> Response<HttpBody> {
    let mut response = empty_response(StatusCode::METHOD_NOT_ALLOWED);
    response
        .headers_mut()
        .insert(header::ALLOW, HeaderValue::from_static("POST, DELETE"));
    response
}

fn rpc_ok(id: Value, result: Value) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "result": result,
    })
}

fn rpc_error(id: Value, code: i64, message: impl Into<String>) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": {
            "code": code,
            "message": message.into(),
        },
    })
}

/// Defends against browser CSRF / DNS rebinding: if `Origin` is present,
/// only loopback origins are accepted. Absent `Origin` is allowed so
/// non-browser clients and HTTPS tunnels work.
fn origin_allowed(headers: &HeaderMap) -> bool {
    let Some(raw) = headers.get(header::ORIGIN) else {
        return true;
    };
    let Ok(text) = raw.to_str() else {
        return false;
    };
    let Ok(parsed) = url::Url::parse(text) else {
        return false;
    };
    let Some(host) = parsed.host_str() else {
        return false;
    };
    matches!(
        host.to_ascii_lowercase().as_str(),
        "localhost" | "127.0.0.1" | "::1" | "[::1]"
    )
}

/// Extracts a trimmed Bearer token from `Authorization`, bounded in length.
fn extract_bearer_token(headers: &HeaderMap) -> Option<String> {
    let raw = headers.get(header::AUTHORIZATION)?;
    if raw.len() > MAX_AUTH_HEADER_BYTES {
        return None;
    }
    let text = raw.to_str().ok()?;
    if text.len() < 7 || !text[..7].eq_ignore_ascii_case("bearer ") {
        return None;
    }
    let token = text[7..].trim();
    if token.is_empty() {
        return None;
    }
    Some(token.to_string())
}

fn extract_session_id(headers: &HeaderMap) -> Result<Option<String>, ()> {
    let Some(raw) = headers.get(HEADER_MCP_SESSION_ID) else {
        return Ok(None);
    };
    if raw.len() > MAX_SESSION_ID_BYTES {
        return Err(());
    }
    let text = raw.to_str().map_err(|_| ())?.trim();
    if text.is_empty() {
        return Err(());
    }
    Ok(Some(text.to_string()))
}

fn is_json_content_type(headers: &HeaderMap) -> bool {
    let Some(raw) = headers.get(header::CONTENT_TYPE) else {
        return false;
    };
    let Ok(text) = raw.to_str() else {
        return false;
    };
    let essence = text.split(';').next().unwrap_or("").trim();
    essence.eq_ignore_ascii_case("application/json")
}

fn negotiate_protocol_version(params: Option<&Map<String, Value>>) -> String {
    let requested = params
        .and_then(|map| map.get("protocolVersion"))
        .and_then(Value::as_str);
    if let Some(requested) = requested {
        if rmcp::model::ProtocolVersion::KNOWN_VERSIONS
            .iter()
            .any(|known| known.to_string() == requested)
        {
            return requested.to_string();
        }
    }
    rmcp::model::ProtocolVersion::LATEST_WITH_INITIALIZE.to_string()
}

fn clamp_label(raw: Option<&str>, fallback: &str) -> String {
    let Some(text) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return fallback.to_string();
    };
    text.chars().take(MAX_CLIENT_NAME_CHARS).collect()
}

fn settings_enabled(settings: &Arc<RwLock<crate::db::mcp::McpSettings>>) -> bool {
    settings.read().map(|guard| guard.enabled).unwrap_or(false)
}

async fn handle_request(req: Request<Incoming>, state: HttpState) -> Response<HttpBody> {
    if req.uri().path() != MCP_HTTP_PATH {
        return json_response(
            StatusCode::NOT_FOUND,
            &json!({ "error": "not found" }),
            None,
            None,
        );
    }

    if !origin_allowed(req.headers()) {
        return json_response(
            StatusCode::FORBIDDEN,
            &json!({ "error": "cross-origin requests are not allowed" }),
            None,
            None,
        );
    }

    if !matches!(req.method(), &Method::POST | &Method::DELETE) {
        return method_not_allowed();
    }

    let Some(raw_token) = extract_bearer_token(req.headers()) else {
        return unauthorized_response();
    };
    let database = state.base.database.clone();
    let verified: Option<VerifiedMcpToken> =
        match crate::run_database_task(move || database.verify_mcp_token(&raw_token)).await {
            Ok(Some(grant)) => Some(grant),
            Ok(None) | Err(_) => None,
        };
    let Some(grant) = verified else {
        return unauthorized_response();
    };

    if !settings_enabled(&state.base.settings) {
        return json_response(
            StatusCode::SERVICE_UNAVAILABLE,
            &json!({ "error": "MCP server is disabled" }),
            None,
            None,
        );
    }

    let header_session_id = match extract_session_id(req.headers()) {
        Ok(id) => id,
        Err(()) => {
            return json_response(
                StatusCode::BAD_REQUEST,
                &json!({ "error": "invalid Mcp-Session-Id header" }),
                None,
                None,
            );
        }
    };

    if req.method() == Method::DELETE {
        let Some(session_id) = header_session_id else {
            return json_response(
                StatusCode::BAD_REQUEST,
                &json!({ "error": "missing Mcp-Session-Id header" }),
                None,
                None,
            );
        };
        let mut guard = state.sessions.lock().await;
        let removed = matches!(
            guard.get(&session_id),
            Some(session) if session.token_id == grant.id
        );
        if removed {
            guard.remove(&session_id);
            return empty_response(StatusCode::NO_CONTENT);
        }
        return json_response(
            StatusCode::NOT_FOUND,
            &json!({ "error": "session not found" }),
            None,
            None,
        );
    }

    // POST /mcp
    if !is_json_content_type(req.headers()) {
        return json_response(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            &json!({ "error": "Content-Type must be application/json" }),
            None,
            None,
        );
    }

    let body_bytes = match Limited::new(req.into_body(), MAX_HTTP_BODY_BYTES)
        .collect()
        .await
    {
        Ok(collected) => collected.to_bytes(),
        Err(error) => {
            if error
                .downcast_ref::<http_body_util::LengthLimitError>()
                .is_some()
            {
                return json_response(
                    StatusCode::PAYLOAD_TOO_LARGE,
                    &json!({ "error": "request body exceeds 1 MiB limit" }),
                    None,
                    None,
                );
            }
            return json_response(
                StatusCode::BAD_REQUEST,
                &rpc_error(Value::Null, -32700, "could not read request body"),
                None,
                None,
            );
        }
    };

    let parsed: Value = match serde_json::from_slice(&body_bytes) {
        Ok(value) => value,
        Err(_) => {
            return json_response(
                StatusCode::BAD_REQUEST,
                &rpc_error(Value::Null, -32700, "invalid JSON"),
                None,
                None,
            );
        }
    };

    let Some(object) = parsed.as_object() else {
        return json_response(
            StatusCode::BAD_REQUEST,
            &rpc_error(Value::Null, -32600, "expected a JSON-RPC object"),
            None,
            None,
        );
    };

    let Some(method) = object.get("method").and_then(Value::as_str) else {
        // Responses/notifications without a method are acknowledged cleanly.
        if object.get("id").is_none() {
            return empty_response(StatusCode::ACCEPTED);
        }
        return json_response(
            StatusCode::BAD_REQUEST,
            &rpc_error(
                object.get("id").cloned().unwrap_or(Value::Null),
                -32600,
                "missing method",
            ),
            None,
            None,
        );
    };

    // JSON-RPC notification (no `id`): verify session ownership if provided.
    let Some(id) = object.get("id").cloned() else {
        if let Some(session_id) = header_session_id {
            let mut guard = state.sessions.lock().await;
            let Some(session) = guard.get_mut(&session_id) else {
                return json_response(
                    StatusCode::NOT_FOUND,
                    &json!({ "error": "session not found" }),
                    None,
                    None,
                );
            };
            if session.token_id != grant.id {
                return json_response(
                    StatusCode::NOT_FOUND,
                    &json!({ "error": "session not found" }),
                    None,
                    None,
                );
            }
            session.last_seen = Instant::now();
        }
        return empty_response(StatusCode::ACCEPTED);
    };

    let params = object.get("params").and_then(Value::as_object);

    if method == "initialize" {
        let protocol_version = negotiate_protocol_version(params);
        let client_info = params
            .and_then(|map| map.get("clientInfo"))
            .and_then(Value::as_object);
        let client_name = clamp_label(
            client_info
                .and_then(|info| info.get("name"))
                .and_then(Value::as_str),
            "http-client",
        );
        let client_version = clamp_label(
            client_info
                .and_then(|info| info.get("version"))
                .and_then(Value::as_str),
            "unknown",
        );
        let session_id = uuid::Uuid::new_v4().to_string();
        let context = ToolContext::for_token_session(
            &state.base,
            session_id.clone(),
            grant.clone(),
            client_name,
            client_version,
        );
        {
            let mut guard = state.sessions.lock().await;
            let now = Instant::now();
            guard.retain(|_, session| now.duration_since(session.last_seen) < SESSION_IDLE_TTL);
            if !allow_session(guard.len()) {
                return json_response(
                    StatusCode::SERVICE_UNAVAILABLE,
                    &rpc_error(id, -32000, "too many active MCP sessions"),
                    None,
                    None,
                );
            }
            guard.insert(
                session_id.clone(),
                HttpSession {
                    token_id: grant.id,
                    context,
                    protocol_version: protocol_version.clone(),
                    last_seen: now,
                },
            );
        }
        let mut init_result =
            serde_json::to_value(host::server_config()).unwrap_or_else(|_| json!({}));
        if let Some(map) = init_result.as_object_mut() {
            map.insert(
                "protocolVersion".to_string(),
                Value::String(protocol_version.clone()),
            );
        }
        return json_response(
            StatusCode::OK,
            &rpc_ok(id, init_result),
            Some(&session_id),
            Some(&protocol_version),
        );
    }

    // All non-initialize methods: validate session if `Mcp-Session-Id` is
    // provided, or run statelessly with an ephemeral token context otherwise.
    let (context, protocol_version, echo_session_id) = if let Some(session_id) = header_session_id {
        let mut guard = state.sessions.lock().await;
        let Some(session) = guard.get_mut(&session_id) else {
            return json_response(
                StatusCode::NOT_FOUND,
                &json!({ "error": "session not found" }),
                None,
                None,
            );
        };
        if session.token_id != grant.id {
            return json_response(
                StatusCode::NOT_FOUND,
                &json!({ "error": "session not found" }),
                None,
                None,
            );
        }
        session.last_seen = Instant::now();
        if let Ok(mut auth) = session.context.session_auth.write() {
            *auth = SessionAuth::Token(grant);
        }
        (
            session.context.clone(),
            session.protocol_version.clone(),
            Some(session_id),
        )
    } else {
        let ctx = ToolContext::for_token_session(
            &state.base,
            uuid::Uuid::new_v4().to_string(),
            grant,
            "http-stateless".to_string(),
            "unknown".to_string(),
        );
        (
            ctx,
            rmcp::model::ProtocolVersion::LATEST_WITH_INITIALIZE.to_string(),
            None,
        )
    };

    let response_body = dispatch_rpc(&context, method, params, id).await;
    json_response(
        StatusCode::OK,
        &response_body,
        echo_session_id.as_deref(),
        Some(&protocol_version),
    )
}

async fn dispatch_rpc(
    context: &ToolContext,
    method: &str,
    params: Option<&Map<String, Value>>,
    id: Value,
) -> Value {
    match method {
        "ping" => rpc_ok(id, json!({})),
        "tools/list" => {
            let tools = host::visible_tool_definitions(context);
            let result = rmcp::model::ListToolsResult::with_all_items(tools);
            match serde_json::to_value(result) {
                Ok(value) => rpc_ok(id, value),
                Err(error) => rpc_error(id, -32603, format!("failed to serialize tools: {error}")),
            }
        }
        "tools/call" => {
            let Some(name) = params
                .and_then(|map| map.get("name"))
                .and_then(Value::as_str)
            else {
                return rpc_error(id, -32602, "tools/call requires params.name");
            };
            let arguments = match params.and_then(|map| map.get("arguments")) {
                None | Some(Value::Null) => None,
                Some(Value::Object(map)) => Some(map.clone()),
                Some(_) => {
                    return rpc_error(id, -32602, "params.arguments must be an object");
                }
            };
            match host::execute_tool_call(context, name, arguments).await {
                ToolCallExecution::UnknownTool => {
                    rpc_error(id, -32601, format!("unknown tool: {name}"))
                }
                ToolCallExecution::GateRefused { message } => {
                    let result =
                        rmcp::model::CallToolResult::error(vec![rmcp::model::ContentBlock::text(
                            message,
                        )]);
                    match serde_json::to_value(result) {
                        Ok(value) => rpc_ok(id, value),
                        Err(error) => rpc_error(id, -32603, error.to_string()),
                    }
                }
                ToolCallExecution::QueueTimeout => {
                    let result = crate::mcp::tools::queue_timeout(name);
                    match serde_json::to_value(result) {
                        Ok(value) => rpc_ok(id, value),
                        Err(error) => rpc_error(id, -32603, error.to_string()),
                    }
                }
                ToolCallExecution::Completed { result, .. } => match serde_json::to_value(result) {
                    Ok(value) => rpc_ok(id, value),
                    Err(error) => rpc_error(id, -32603, error.to_string()),
                },
            }
        }
        "prompts/list" => {
            let prompts = crate::mcp::prompts::prompt_definitions();
            let result = rmcp::model::ListPromptsResult::with_all_items(prompts);
            match serde_json::to_value(result) {
                Ok(value) => rpc_ok(id, value),
                Err(error) => {
                    rpc_error(id, -32603, format!("failed to serialize prompts: {error}"))
                }
            }
        }
        "prompts/get" => {
            let Some(name) = params
                .and_then(|map| map.get("name"))
                .and_then(Value::as_str)
            else {
                return rpc_error(id, -32602, "prompts/get requires params.name");
            };
            let arguments = match params.and_then(|map| map.get("arguments")) {
                None | Some(Value::Null) => None,
                Some(Value::Object(map)) => Some(map.clone()),
                Some(_) => {
                    return rpc_error(id, -32602, "params.arguments must be an object");
                }
            };
            match crate::mcp::prompts::get_prompt(name, arguments) {
                Ok(result) => match serde_json::to_value(result) {
                    Ok(value) => rpc_ok(id, value),
                    Err(error) => rpc_error(id, -32603, error.to_string()),
                },
                Err(message) => rpc_error(id, -32602, message),
            }
        }
        other => rpc_error(id, -32601, format!("method not found: {other}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::mcp::{McpAccessLevel, McpSettings};
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

    fn test_base(dir: &std::path::Path, settings: McpSettings) -> BaseContext {
        let database = Arc::new(crate::db::Database::open_memory());
        let root = dir.join("attachments");
        std::fs::create_dir_all(&root).unwrap();
        let correspondence = crate::correspondence::Correspondence {
            sending_identity: Arc::new(crate::scheduled_send::keychain_identity),
            accounts: Arc::new(tokio::sync::Mutex::new(HashMap::new())),
            database: database.clone(),
            root,
            gate: Arc::new(tokio::sync::RwLock::new(())),
            edits: Arc::new(tokio::sync::Mutex::new(())),
            scheduling: Arc::new(tokio::sync::Mutex::new(())),
            draft_pushes: Arc::new(tokio::sync::Mutex::new(())),
            draft_events: Arc::new(|_| {}),
            draft_pull_requested: Arc::default(),
        };
        BaseContext {
            database,
            correspondence,
            auth_config: crate::auth::AuthConfig::default(),
            recording: None,
            events: Some(Arc::new(crate::runtime_events::BroadcastEventSink::new())),
            replicated_sync: None,
            settings: Arc::new(RwLock::new(settings)),
            approvals: Arc::new(crate::mcp::approval::ApprovalRegistry::new()),
        }
    }

    async fn send_raw(
        addr: SocketAddr,
        method: &str,
        path: &str,
        headers: &[(&str, &str)],
        body: &[u8],
    ) -> (u16, HashMap<String, String>, Vec<u8>) {
        let mut stream = tokio::net::TcpStream::connect(addr).await.unwrap();
        let mut req = format!("{method} {path} HTTP/1.1\r\n");
        let has_host = headers.iter().any(|(k, _)| k.eq_ignore_ascii_case("host"));
        if !has_host {
            req.push_str(&format!("Host: {addr}\r\n"));
        }
        req.push_str("Connection: close\r\n");
        for (k, v) in headers {
            req.push_str(&format!("{k}: {v}\r\n"));
        }
        if !body.is_empty() {
            req.push_str(&format!("Content-Length: {}\r\n", body.len()));
        }
        req.push_str("\r\n");
        stream.write_all(req.as_bytes()).await.unwrap();
        if !body.is_empty() {
            stream.write_all(body).await.unwrap();
        }
        stream.flush().await.unwrap();

        let mut buf = Vec::new();
        stream.read_to_end(&mut buf).await.unwrap();
        let split = buf
            .windows(4)
            .position(|w| w == b"\r\n\r\n")
            .expect("HTTP header separator");
        let head = String::from_utf8_lossy(&buf[..split]);
        let mut lines = head.split("\r\n");
        let status_line = lines.next().expect("status line");
        let status: u16 = status_line
            .split_whitespace()
            .nth(1)
            .expect("status code")
            .parse()
            .unwrap();
        let mut resp_headers = HashMap::new();
        for line in lines {
            if let Some((k, v)) = line.split_once(':') {
                resp_headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
            }
        }
        (status, resp_headers, buf[split + 4..].to_vec())
    }

    #[tokio::test]
    async fn refuses_non_loopback_bind_address() {
        let dir = crate::test_util::TempDir::named("mcp-http-nonloop");
        let base = test_base(dir.path(), McpSettings::default());
        let addr: SocketAddr = "0.0.0.0:8787".parse().unwrap();
        let err = McpHttpServer::start(addr, base).await.err().unwrap();
        assert_eq!(err.kind(), std::io::ErrorKind::InvalidInput);
    }

    #[tokio::test]
    async fn enforces_auth_origin_content_type_size_and_paths() {
        let dir = crate::test_util::TempDir::named("mcp-http-sec");
        let base = test_base(
            dir.path(),
            McpSettings {
                enabled: true,
                access_level: McpAccessLevel::ReadOrganize,
                ..Default::default()
            },
        );
        let token = base
            .database
            .create_mcp_token("GrokBot", McpAccessLevel::ReadOrganize, None)
            .unwrap();
        let server = McpHttpServer::start("127.0.0.1:0".parse().unwrap(), base.clone())
            .await
            .unwrap();
        let addr = server.bound_addr();
        let auth = format!("Bearer {}", token.raw_token);

        // Wrong path -> 404
        let (status, _, _) = send_raw(addr, "POST", "/other", &[], b"{}").await;
        assert_eq!(status, 404);

        // Cross-origin Origin -> 403
        let (status, _, _) = send_raw(
            addr,
            "POST",
            "/mcp",
            &[("Origin", "https://evil.example"), ("Authorization", &auth)],
            b"{}",
        )
        .await;
        assert_eq!(status, 403);

        // Missing or wrong Bearer token -> 401 with WWW-Authenticate
        let (status, headers, _) = send_raw(
            addr,
            "POST",
            "/mcp",
            &[("Content-Type", "application/json")],
            b"{}",
        )
        .await;
        assert_eq!(status, 401);
        assert!(headers.contains_key("www-authenticate"));

        let (status, _, _) = send_raw(
            addr,
            "POST",
            "/mcp",
            &[
                ("Content-Type", "application/json"),
                ("Authorization", "Bearer ts_tok_bad"),
            ],
            b"{}",
        )
        .await;
        assert_eq!(status, 401);

        // GET -> 405 Allow: POST, DELETE
        let (status, headers, _) =
            send_raw(addr, "GET", "/mcp", &[("Authorization", &auth)], b"").await;
        assert_eq!(status, 405);
        assert_eq!(
            headers.get("allow").map(String::as_str),
            Some("POST, DELETE")
        );

        // Non-JSON Content-Type -> 415
        let (status, _, _) = send_raw(
            addr,
            "POST",
            "/mcp",
            &[("Authorization", &auth), ("Content-Type", "text/plain")],
            b"{}",
        )
        .await;
        assert_eq!(status, 415);

        // Oversized body -> 413
        let huge = vec![b'a'; MAX_HTTP_BODY_BYTES + 16];
        let (status, _, _) = send_raw(
            addr,
            "POST",
            "/mcp",
            &[
                ("Authorization", &auth),
                ("Content-Type", "application/json"),
            ],
            &huge,
        )
        .await;
        assert_eq!(status, 413);

        // Tunneled Host with no Origin is allowed.
        let (status, _, body) = send_raw(
            addr,
            "POST",
            "/mcp",
            &[
                ("Host", "mcp.example.com"),
                ("Authorization", &auth),
                ("Content-Type", "application/json"),
            ],
            br#"{"jsonrpc":"2.0","id":1,"method":"ping"}"#,
        )
        .await;
        assert_eq!(status, 200);
        let parsed: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(parsed["id"], 1);
        assert_eq!(parsed["result"], json!({}));

        server.shutdown().await;
    }

    #[tokio::test]
    async fn full_session_lifecycle_audit_staging_and_revocation() {
        let dir = crate::test_util::TempDir::named("mcp-http-flow");
        let base = test_base(
            dir.path(),
            McpSettings {
                enabled: true,
                access_level: McpAccessLevel::ReadOrganizeSend,
                ..Default::default()
            },
        );
        base.database.adopt_account("you@example.com").unwrap();
        let token = base
            .database
            .create_mcp_token("GrokBot", McpAccessLevel::ReadOrganize, None)
            .unwrap();
        let mut saved = crate::correspondence::Draft {
            id: "draft-http-1".to_string(),
            revision: 1,
            account: "you@example.com".to_string(),
            from: None,
            sign: None,
            mode: "new".to_string(),
            source_id: None,
            thread_id: None,
            reply_id: None,
            references: vec![],
            to: "friend@example.com".to_string(),
            cc: String::new(),
            bcc: String::new(),
            subject: "Hello from GrokBot".to_string(),
            body: "Hi".to_string(),
            body_html: "<p>Hi</p>".to_string(),
            signature: None,
            forwarded_content: None,
            forwarded_edit: None,
            follow_up_task_id: None,
            completes_task_id: None,
            offered_times: vec![],
            attachments: vec![],
            updated_at: 1,
            server_draft: None,
        };
        base.database.insert_draft(&mut saved).unwrap();
        let server = McpHttpServer::start("127.0.0.1:0".parse().unwrap(), base.clone())
            .await
            .unwrap();
        let addr = server.bound_addr();
        let auth = format!("Bearer {}", token.raw_token);

        // 1. initialize
        let init_body = serde_json::to_vec(&json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "protocolVersion": "2025-11-25",
                "clientInfo": { "name": "GrokBot", "version": "1.0" },
                "capabilities": {}
            }
        }))
        .unwrap();
        let (status, headers, body) = send_raw(
            addr,
            "POST",
            "/mcp",
            &[
                ("Authorization", &auth),
                ("Content-Type", "application/json"),
            ],
            &init_body,
        )
        .await;
        assert_eq!(status, 200);
        let session_id = headers
            .get(HEADER_MCP_SESSION_ID)
            .expect("Mcp-Session-Id header")
            .clone();
        let init_json: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(
            init_json["result"]["serverInfo"]["name"],
            "threestrands-mcp"
        );
        assert_eq!(init_json["result"]["protocolVersion"], "2025-11-25");
        assert!(init_json["result"]["instructions"]
            .as_str()
            .unwrap()
            .contains("stageForReview"));

        // 2. notification -> 202
        let (status, _, _) = send_raw(
            addr,
            "POST",
            "/mcp",
            &[
                ("Authorization", &auth),
                ("Content-Type", "application/json"),
                (HEADER_MCP_SESSION_ID, &session_id),
            ],
            br#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
        )
        .await;
        assert_eq!(status, 202);

        // 3. tools/list
        let (status, _, body) = send_raw(
            addr,
            "POST",
            "/mcp",
            &[
                ("Authorization", &auth),
                ("Content-Type", "application/json"),
                (HEADER_MCP_SESSION_ID, &session_id),
            ],
            br#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#,
        )
        .await;
        assert_eq!(status, 200);
        let list_json: Value = serde_json::from_slice(&body).unwrap();
        assert!(!list_json["result"]["tools"].as_array().unwrap().is_empty());

        // 4. prompts/list
        let (status, _, body) = send_raw(
            addr,
            "POST",
            "/mcp",
            &[
                ("Authorization", &auth),
                ("Content-Type", "application/json"),
                (HEADER_MCP_SESSION_ID, &session_id),
            ],
            br#"{"jsonrpc":"2.0","id":3,"method":"prompts/list"}"#,
        )
        .await;
        assert_eq!(status, 200);
        let prompts_json: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(
            prompts_json["result"]["prompts"].as_array().unwrap().len(),
            3
        );

        // 5. send_draft without stageForReview -> actionable refusal
        let call_unstaged = serde_json::to_vec(&json!({
            "jsonrpc": "2.0",
            "id": 4,
            "method": "tools/call",
            "params": {
                "name": "send_draft",
                "arguments": {
                    "draftId": saved.id,
                    "expectedRevision": saved.revision
                }
            }
        }))
        .unwrap();
        let (status, _, body) = send_raw(
            addr,
            "POST",
            "/mcp",
            &[
                ("Authorization", &auth),
                ("Content-Type", "application/json"),
                (HEADER_MCP_SESSION_ID, &session_id),
            ],
            &call_unstaged,
        )
        .await;
        assert_eq!(status, 200);
        let unstaged_json: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(unstaged_json["result"]["isError"], true);
        assert!(unstaged_json["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("stageForReview: true"));

        // 6. send_draft with stageForReview -> staged proposal + audit under token:<label>
        let call_staged = serde_json::to_vec(&json!({
            "jsonrpc": "2.0",
            "id": 5,
            "method": "tools/call",
            "params": {
                "name": "send_draft",
                "arguments": {
                    "draftId": saved.id,
                    "expectedRevision": saved.revision,
                    "stageForReview": true,
                    "reason": "GrokBot draft"
                }
            }
        }))
        .unwrap();
        let (status, _, body) = send_raw(
            addr,
            "POST",
            "/mcp",
            &[
                ("Authorization", &auth),
                ("Content-Type", "application/json"),
                (HEADER_MCP_SESSION_ID, &session_id),
            ],
            &call_staged,
        )
        .await;
        assert_eq!(status, 200);
        let staged_json: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(
            staged_json["result"]["structuredContent"]["status"], "staged_for_review",
            "{staged_json}"
        );
        let activity = base.database.mcp_activity(10).unwrap();
        assert!(activity
            .iter()
            .any(|row| row.client_name == "token:GrokBot"));

        // 7. DELETE /mcp terminates session; reusing it returns 404
        let (status, _, _) = send_raw(
            addr,
            "DELETE",
            "/mcp",
            &[
                ("Authorization", &auth),
                (HEADER_MCP_SESSION_ID, &session_id),
            ],
            b"",
        )
        .await;
        assert_eq!(status, 204);
        let (status, _, _) = send_raw(
            addr,
            "POST",
            "/mcp",
            &[
                ("Authorization", &auth),
                ("Content-Type", "application/json"),
                (HEADER_MCP_SESSION_ID, &session_id),
            ],
            br#"{"jsonrpc":"2.0","id":6,"method":"ping"}"#,
        )
        .await;
        assert_eq!(status, 404);

        // 8. Token revocation immediately yields 401
        assert!(base.database.revoke_mcp_token(&token.token.id).unwrap());
        let (status, _, _) = send_raw(
            addr,
            "POST",
            "/mcp",
            &[
                ("Authorization", &auth),
                ("Content-Type", "application/json"),
            ],
            br#"{"jsonrpc":"2.0","id":7,"method":"ping"}"#,
        )
        .await;
        assert_eq!(status, 401);

        server.shutdown().await;
    }
}
