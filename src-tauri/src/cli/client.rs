//! Local socket client for the CLI and events protocols
//! (`docs/cli-and-events-design.md`): one NDJSON request/response
//! over the profile-scoped `mcp.sock` (Unix) or named pipe
//! (Windows) the MCP host already serves, authenticated by the
//! `THREESTRANDS_MCP_TOKEN` capability token read from the
//! environment only.
//!
//! The token is never accepted from CLI arguments and never logged
//! or included in an error message (host error text is scrubbed of
//! it defensively). Responses are read with a hard byte cap enforced
//! as bytes arrive, so a misbehaving peer cannot grow memory
//! without bound.

use std::future::Future;
use std::io::Write as StdWrite;
use std::path::Path;
use std::time::Duration;

use serde_json::Value;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt};

use crate::cli::args::{CliError, GlobalOptions};
use crate::cli::format;
use crate::mcp::bridge::ENV_MCP_TOKEN;
use crate::mcp::transport;

/// Hard cap on one response/event line from the host (8 MiB, enforced
/// while reading). Tool payloads are host-capped far below this;
/// `list_tools` schemas are the largest legitimate lines.
const MAX_RESPONSE_LINE_BYTES: usize = 8 * 1024 * 1024;
/// How long one RPC response may take. Tool calls can queue behind
/// the host semaphore for up to its 120 s approval bound, so this
/// sits comfortably above that.
const RPC_RESPONSE_TIMEOUT: Duration = Duration::from_secs(180);
/// How long the events handshake ack may take.
const EVENTS_ACK_TIMEOUT: Duration = Duration::from_secs(10);
/// Hard cap on the serialized events filter line (matches host cap).
const MAX_EVENTS_FILTER_BYTES: usize = 16 * 1024;

fn connection_closed(context: &str) -> CliError {
    CliError::runtime(
        "connection_closed",
        format!("connection closed unexpectedly by ThreeStrands{context}"),
    )
}

/// Message for a missing/unreachable daemon. Names both remedies:
/// the headless daemon and enabling Connected Assistants.
fn not_running_message(detail: &str) -> String {
    if detail.trim().is_empty() {
        "could not connect to ThreeStrands; is it running? Start \
         'threestrands daemon' or turn on Connected Assistants in Settings"
            .to_string()
    } else {
        format!(
            "could not connect to ThreeStrands ({detail}); is it running? Start \
             'threestrands daemon' or turn on Connected Assistants in Settings"
        )
    }
}

/// The socket endpoint for a profile data directory: a socket path
/// on Unix, the scoped pipe name on Windows.
#[cfg(unix)]
type Endpoint = std::path::PathBuf;
#[cfg(windows)]
type Endpoint = String;
#[cfg(not(any(unix, windows)))]
type Endpoint = std::path::PathBuf;

#[cfg(unix)]
fn endpoint_for_data_dir(data_dir: &Path) -> Result<Endpoint, CliError> {
    Ok(crate::mcp::host::socket_path_from_data_dir(data_dir))
}

#[cfg(windows)]
fn endpoint_for_data_dir(data_dir: &Path) -> Result<Endpoint, CliError> {
    transport::pipe_name_for_data_dir(data_dir).map_err(|error| {
        CliError::runtime(
            "error",
            format!("could not resolve the ThreeStrands pipe: {error}"),
        )
    })
}

#[cfg(not(any(unix, windows)))]
fn endpoint_for_data_dir(data_dir: &Path) -> Result<Endpoint, CliError> {
    Ok(crate::mcp::host::socket_path_from_data_dir(data_dir))
}

/// Resolves profile/environment token input (already read) into the
/// token to send. Pure, so the refusal paths are testable without
/// mutating the process environment. The returned token is trimmed;
/// the raw value is never included in an error.
fn token_from_value(value: Option<String>) -> Result<String, CliError> {
    match value {
        Some(raw) => {
            let token = raw.trim().to_string();
            if token.is_empty() {
                Err(missing_token_error())
            } else {
                Ok(token)
            }
        }
        None => Err(missing_token_error()),
    }
}

pub(crate) fn missing_token_error() -> CliError {
    CliError::runtime(
        "unauthorized",
        format!(
            "{ENV_MCP_TOKEN} is not set; create a token with \
             'threestrands token create' (or in Settings -> Connected Assistants) \
             and set {ENV_MCP_TOKEN} in the environment"
        ),
    )
}

/// Reads the capability token from the environment only.
pub(crate) fn token_from_env() -> Result<String, CliError> {
    token_from_value(std::env::var(ENV_MCP_TOKEN).ok())
}

fn helper_exe_path() -> String {
    match std::env::current_exe() {
        Ok(path) => {
            let text = path.to_string_lossy().into_owned();
            if text.trim().is_empty() {
                "threestrands".to_string()
            } else {
                text
            }
        }
        Err(_) => "threestrands".to_string(),
    }
}

/// The one-line preamble for `mode` (`"cli"` or `"events"`), as the
/// host's `Preamble::parse_line` expects. The token travels only in
/// this line over the user-only socket.
pub(crate) fn preamble_json(mode: &str, token: &str, helper_exe: &str) -> Value {
    serde_json::json!({
        "protocol_version": rmcp::model::ProtocolVersion::LATEST_WITH_INITIALIZE.to_string(),
        "helper_exe": helper_exe,
        "token": token,
        "mode": mode,
    })
}

/// Replaces any (unexpected) verbatim occurrence of the token in
/// host-supplied error text, so an error can never echo the secret
/// back to the terminal or a log.
fn redact_token(token: &str, message: &str) -> String {
    if token.is_empty() || !message.contains(token) {
        message.to_string()
    } else {
        message.replace(token, "[redacted]")
    }
}

/// Maps a host error `code` onto a `&'static str` for [`CliError`].
/// Unknown codes collapse to `"error"`; the host message is kept.
fn static_code(code: &str) -> &'static str {
    match code {
        "unauthorized" => "unauthorized",
        "refused" => "refused",
        "not_found" => "not_found",
        "bad_request" => "bad_request",
        "timeout" => "timeout",
        _ => "error",
    }
}

fn malformed_response() -> CliError {
    CliError::runtime(
        "error",
        "malformed response from the ThreeStrands daemon".to_string(),
    )
}

/// Builds the [`CliError`] for a host envelope value with
/// `ok: false` (or an unusable envelope).
fn error_from_response(value: &Value, token: &str) -> CliError {
    let Some(object) = value.as_object() else {
        return malformed_response();
    };
    match object.get("ok") {
        Some(Value::Bool(false)) => {
            let code = object
                .get("code")
                .and_then(Value::as_str)
                .unwrap_or("error");
            let message = object
                .get("error")
                .and_then(Value::as_str)
                .unwrap_or("ThreeStrands reported an error");
            CliError::runtime(static_code(code), redact_token(token, message))
        }
        _ => malformed_response(),
    }
}

/// Extracts the `data` payload of a successful RPC envelope.
fn data_from_response(value: &Value, token: &str) -> Result<Value, CliError> {
    let Some(object) = value.as_object() else {
        return Err(malformed_response());
    };
    match object.get("ok") {
        Some(Value::Bool(true)) => Ok(object.get("data").cloned().unwrap_or(Value::Null)),
        _ => Err(error_from_response(value, token)),
    }
}

/// Reads one bounded NDJSON line: at most `max_bytes`, enforced as
/// bytes arrive (never after a whole line is buffered). `Ok(None)`
/// is EOF (clean close or connection reset) with no complete line
/// read; a final unterminated line at a clean EOF still counts.
/// Invalid UTF-8 and oversize lines are errors, never panics.
async fn read_bounded_line<R>(reader: &mut R, max_bytes: usize) -> Result<Option<String>, CliError>
where
    R: tokio::io::AsyncBufRead + Unpin,
{
    let mut buf: Vec<u8> = Vec::new();
    loop {
        let available = match reader.fill_buf().await {
            Ok(available) => available,
            // A daemon closing a socket with unread request bytes in flight
            // (e.g. Connected Assistants disabled, or a session aborted on
            // token revocation) sends ECONNRESET on Linux instead of EOF.
            // Callers map `None` to `connection_closed` with remediation text.
            Err(error) if error.kind() == std::io::ErrorKind::ConnectionReset => {
                return Ok(None);
            }
            Err(error) => {
                return Err(CliError::runtime(
                    "error",
                    format!("could not read from the ThreeStrands daemon: {error}"),
                ));
            }
        };
        if available.is_empty() {
            break;
        }
        match available.iter().position(|byte| *byte == b'\n') {
            Some(end) => {
                let take = end + 1;
                if buf.len() + take > max_bytes {
                    return Err(CliError::runtime(
                        "error",
                        format!("response exceeds the maximum size of {max_bytes} bytes"),
                    ));
                }
                buf.extend_from_slice(&available[..take]);
                reader.consume(take);
                break;
            }
            None => {
                if buf.len() + available.len() > max_bytes {
                    return Err(CliError::runtime(
                        "error",
                        format!("response exceeds the maximum size of {max_bytes} bytes"),
                    ));
                }
                let len = available.len();
                buf.extend_from_slice(available);
                reader.consume(len);
            }
        }
    }
    if buf.is_empty() {
        return Ok(None);
    }
    if buf.last() == Some(&b'\n') {
        buf.pop();
        if buf.last() == Some(&b'\r') {
            buf.pop();
        }
    }
    String::from_utf8(buf).map(Some).map_err(|_| {
        CliError::runtime(
            "error",
            "response from the ThreeStrands daemon is not valid UTF-8",
        )
    })
}

async fn write_json_line<W>(writer: &mut W, value: &Value) -> Result<(), CliError>
where
    W: tokio::io::AsyncWrite + Unpin,
{
    let mut line = serde_json::to_string(value).map_err(|error| {
        CliError::runtime("error", format!("could not encode the request: {error}"))
    })?;
    line.push('\n');
    let write_error = |error: std::io::Error| {
        CliError::runtime(
            "error",
            not_running_message(&format!("could not write to the daemon: {error}")),
        )
    };
    writer
        .write_all(line.as_bytes())
        .await
        .map_err(write_error)?;
    writer.flush().await.map_err(write_error)
}

/// Connects and sends the preamble for `mode`, returning the split
/// reader/writer halves (reader buffered for bounded line reads).
async fn connect_with_preamble(
    endpoint: &Endpoint,
    token: &str,
    helper_exe: &str,
    mode: &str,
) -> Result<
    (
        tokio::io::BufReader<tokio::io::ReadHalf<transport::Stream>>,
        tokio::io::WriteHalf<transport::Stream>,
    ),
    CliError,
> {
    let stream = transport::connect(endpoint)
        .await
        .map_err(|error| CliError::runtime("error", not_running_message(&error.to_string())))?;
    let (read_half, mut write_half) = tokio::io::split(stream);
    write_json_line(&mut write_half, &preamble_json(mode, token, helper_exe)).await?;
    Ok((tokio::io::BufReader::new(read_half), write_half))
}

/// One CLI RPC round trip on a fresh connection: preamble, one
/// request line, one bounded response line, `data` extracted.
async fn rpc_once(
    endpoint: &Endpoint,
    token: &str,
    helper_exe: &str,
    request: &Value,
) -> Result<Value, CliError> {
    let (mut reader, mut writer) =
        connect_with_preamble(endpoint, token, helper_exe, "cli").await?;
    write_json_line(&mut writer, request).await?;
    let line = match tokio::time::timeout(
        RPC_RESPONSE_TIMEOUT,
        read_bounded_line(&mut reader, MAX_RESPONSE_LINE_BYTES),
    )
    .await
    {
        Ok(result) => result?,
        Err(_elapsed) => {
            return Err(CliError::runtime(
                "error",
                "timed out waiting for the ThreeStrands daemon to respond",
            ));
        }
    };
    let Some(line) = line else {
        return Err(connection_closed(
            " before responding; verify Connected Assistants is enabled or restart 'threestrands daemon'",
        ));
    };
    let value: Value = serde_json::from_str(&line).map_err(|_| malformed_response())?;
    data_from_response(&value, token)
}

/// Runs one async client operation on a fresh current-thread
/// runtime. The CLI process owns no runtime of its own (it runs
/// before the desktop/daemon paths), so one short-lived runtime per
/// invocation is the honest shape.
fn block_on<F, T>(future: F) -> Result<T, CliError>
where
    F: Future<Output = Result<T, CliError>>,
{
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|error| {
            CliError::runtime("error", format!("could not start the CLI runtime: {error}"))
        })?;
    runtime.block_on(future)
}

/// Socket client holding the resolved endpoint and the env token.
/// The token is sent only in the preamble line; it is never
/// formatted into a message, log, or error.
pub(crate) struct CliClient {
    endpoint: Endpoint,
    token: String,
    helper_exe: String,
}

impl CliClient {
    /// Client for an explicit endpoint (tests) — the token comes
    /// from the caller, never from CLI arguments.
    #[allow(dead_code)] // Test-only construction; the router uses from_token.
    pub(crate) fn with_endpoint(endpoint: Endpoint, token: String) -> Self {
        Self {
            endpoint,
            token,
            helper_exe: helper_exe_path(),
        }
    }

    /// Client for the profile selected by `args` (the full argv,
    /// `--profile`/`--profile-dir` included) under `base_data_dir`,
    /// with `token` already resolved from the environment.
    pub(crate) fn from_token(
        base_data_dir: &Path,
        args: &[String],
        token: String,
    ) -> Result<Self, CliError> {
        let data_dir =
            crate::profiles::resolve_mcp_data_dir(base_data_dir, args).map_err(CliError::usage)?;
        Ok(Self {
            endpoint: endpoint_for_data_dir(&data_dir)?,
            token,
            helper_exe: helper_exe_path(),
        })
    }

    /// Client reading the token from `THREESTRANDS_MCP_TOKEN`.
    #[allow(dead_code)] // The router injects the env token via from_token.
    pub(crate) fn from_env(base_data_dir: &Path, args: &[String]) -> Result<Self, CliError> {
        Self::from_token(base_data_dir, args, token_from_env()?)
    }

    fn rpc(&self, request: Value) -> Result<Value, CliError> {
        let endpoint = self.endpoint.clone();
        let token = self.token.clone();
        let helper_exe = self.helper_exe.clone();
        block_on(async move { rpc_once(&endpoint, &token, &helper_exe, &request).await })
    }

    /// `status`: the host `ping` payload (version, access level,
    /// token label, tool count, event topics).
    pub(crate) fn ping(&self) -> Result<Value, CliError> {
        self.rpc(serde_json::json!({ "op": "ping" }))
    }

    /// `tool list` / `tool schema`: the `{"tools":[...]}` payload.
    pub(crate) fn list_tools(&self) -> Result<Value, CliError> {
        self.rpc(serde_json::json!({ "op": "list_tools" }))
    }

    /// One tool call; `arguments` must be a JSON object (the host
    /// refuses anything else as `bad_request`).
    pub(crate) fn call_tool(&self, name: &str, arguments: Value) -> Result<Value, CliError> {
        let arguments = match arguments {
            Value::Null => serde_json::Map::new(),
            Value::Object(object) => object,
            _ => {
                return Err(CliError::runtime(
                    "bad_request",
                    "tool arguments must be a JSON object",
                ));
            }
        };
        self.rpc(serde_json::json!({
            "op": "call",
            "tool": name,
            "arguments": Value::Object(arguments),
        }))
    }

    /// Streams events to `out`, flushing each line immediately.
    ///
    /// Sends the filter line, requires an `ok: true` ack, then
    /// forwards each event as a single line — compact JSON in JSON
    /// mode, a concise human-readable line otherwise. Returns the
    /// process exit code: `0` when `limit` is reached, the stream
    /// ends, or the output pipe breaks; [`CliError::timeout`]
    /// (exit 124) when `timeout_secs` elapses first.
    pub(crate) fn subscribe_events(
        &self,
        topics: &[String],
        account: Option<&str>,
        limit: Option<u64>,
        timeout_secs: Option<u64>,
        globals: &GlobalOptions,
        out: &mut dyn StdWrite,
    ) -> Result<i32, CliError> {
        let endpoint = self.endpoint.clone();
        let token = self.token.clone();
        let helper_exe = self.helper_exe.clone();
        let topics: Vec<String> = topics.to_vec();
        let account: Option<String> = account.map(str::to_string);
        let json_mode = format::is_json_mode(globals);
        block_on(async move {
            subscribe_events_once(
                &endpoint,
                &token,
                &helper_exe,
                &topics,
                account.as_deref(),
                limit,
                timeout_secs,
                json_mode,
                out,
            )
            .await
        })
    }
}

#[allow(clippy::too_many_arguments)]
async fn subscribe_events_once(
    endpoint: &Endpoint,
    token: &str,
    helper_exe: &str,
    topics: &[String],
    account: Option<&str>,
    limit: Option<u64>,
    timeout_secs: Option<u64>,
    json_mode: bool,
    out: &mut dyn StdWrite,
) -> Result<i32, CliError> {
    let mut filter = serde_json::Map::new();
    if !topics.is_empty() {
        filter.insert(
            "topics".to_string(),
            Value::Array(topics.iter().cloned().map(Value::String).collect()),
        );
    }
    if let Some(account) = account {
        filter.insert("account".to_string(), Value::String(account.to_string()));
    }
    let filter_value = Value::Object(filter);
    let filter_bytes = serde_json::to_vec(&filter_value).map_err(|err| {
        CliError::runtime("error", format!("could not encode event filter: {err}"))
    })?;
    if filter_bytes.len() + 1 > MAX_EVENTS_FILTER_BYTES {
        return Err(CliError::usage(format!(
            "event filter exceeds maximum size of {MAX_EVENTS_FILTER_BYTES} bytes"
        )));
    }
    let (mut reader, mut writer) =
        connect_with_preamble(endpoint, token, helper_exe, "events").await?;
    write_json_line(&mut writer, &filter_value).await?;

    let ack_line = match tokio::time::timeout(
        EVENTS_ACK_TIMEOUT,
        read_bounded_line(&mut reader, MAX_RESPONSE_LINE_BYTES),
    )
    .await
    {
        Ok(result) => result?,
        Err(_elapsed) => {
            return Err(CliError::runtime(
                "error",
                not_running_message("timed out waiting for the event stream"),
            ));
        }
    };
    let Some(ack_line) = ack_line else {
        return Err(connection_closed(
            " before subscribing to events; verify Connected Assistants is enabled or restart 'threestrands daemon'",
        ));
    };
    let ack: Value = serde_json::from_str(&ack_line).map_err(|_| malformed_response())?;
    let ack_ok = ack
        .as_object()
        .and_then(|object| object.get("ok"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    if !ack_ok {
        return Err(error_from_response(&ack, token));
    }

    let deadline = match timeout_secs {
        Some(secs) => Some(
            tokio::time::Instant::now()
                .checked_add(Duration::from_secs(secs))
                .ok_or_else(|| CliError::usage("timeout value is too large"))?,
        ),
        None => None,
    };
    let mut count: u64 = 0;
    loop {
        if limit.is_some_and(|limit| count >= limit) {
            return Ok(0);
        }
        let read_future = read_bounded_line(&mut reader, MAX_RESPONSE_LINE_BYTES);
        let line = match deadline {
            Some(deadline) => {
                let Some(remaining) = deadline.checked_duration_since(tokio::time::Instant::now())
                else {
                    return Err(events_timeout(timeout_secs));
                };
                match tokio::time::timeout(remaining, read_future).await {
                    Ok(result) => result?,
                    Err(_elapsed) => return Err(events_timeout(timeout_secs)),
                }
            }
            None => read_future.await?,
        };
        let Some(line) = line else {
            return Err(connection_closed(" while streaming events"));
        };
        let rendered = if json_mode {
            let value = serde_json::from_str::<Value>(&line).map_err(|_| malformed_response())?;
            value.to_string()
        } else {
            format::render_event_line(&line)
        };
        match writeln!(out, "{rendered}").and_then(|()| out.flush()) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::BrokenPipe => return Ok(0),
            Err(error) => {
                return Err(CliError::runtime(
                    "io_error",
                    format!("could not write event: {error}"),
                ))
            }
        }
        count += 1;
    }
}

fn events_timeout(timeout_secs: Option<u64>) -> CliError {
    let secs = timeout_secs.unwrap_or(0);
    CliError::timeout(format!(
        "event stream timed out after {secs}s before the limit was reached"
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::io::Cursor;

    #[test]
    fn missing_or_blank_token_is_unauthorized_without_leaking_anything() {
        for value in [None, Some(String::new()), Some("   ".to_string())] {
            let error = token_from_value(value).unwrap_err();
            assert_eq!(error.code, "unauthorized");
            assert_eq!(error.exit_code, 1);
            assert!(error.message.contains(ENV_MCP_TOKEN), "{}", error.message);
            assert!(
                error.message.contains("threestrands token create"),
                "{}",
                error.message
            );
        }
        assert_eq!(
            token_from_value(Some("  abc123  ".to_string())).unwrap(),
            "abc123"
        );
    }

    #[test]
    fn preamble_line_carries_mode_token_and_version() {
        for mode in ["cli", "events"] {
            let line = preamble_json(mode, "sekret-token", "/bin/threestrands");
            assert_eq!(line["mode"], mode);
            assert_eq!(line["token"], "sekret-token");
            assert_eq!(line["helper_exe"], "/bin/threestrands");
            assert_eq!(
                line["protocol_version"],
                rmcp::model::ProtocolVersion::LATEST_WITH_INITIALIZE.to_string()
            );
            // Round-trips as one JSON line the host would accept.
            let text = format!("{line}\n");
            assert_eq!(text.lines().count(), 1);
            let parsed: Value = serde_json::from_str(text.trim()).unwrap();
            assert_eq!(parsed, line);
        }
    }

    #[tokio::test]
    async fn bounded_line_reads_lines_eof_partial_and_crlf() {
        let mut reader = tokio::io::BufReader::new(Cursor::new(b"one\r\ntwo\nthree".to_vec()));
        assert_eq!(
            read_bounded_line(&mut reader, 64).await.unwrap().as_deref(),
            Some("one")
        );
        assert_eq!(
            read_bounded_line(&mut reader, 64).await.unwrap().as_deref(),
            Some("two")
        );
        assert_eq!(
            read_bounded_line(&mut reader, 64).await.unwrap().as_deref(),
            Some("three")
        );
        assert_eq!(read_bounded_line(&mut reader, 64).await.unwrap(), None);
    }

    struct FailAfter {
        prefix: &'static [u8],
        kind: std::io::ErrorKind,
    }

    impl tokio::io::AsyncRead for FailAfter {
        fn poll_read(
            self: std::pin::Pin<&mut Self>,
            _cx: &mut std::task::Context<'_>,
            buf: &mut tokio::io::ReadBuf<'_>,
        ) -> std::task::Poll<std::io::Result<()>> {
            let me = self.get_mut();
            if !me.prefix.is_empty() {
                buf.put_slice(me.prefix);
                me.prefix = b"";
                return std::task::Poll::Ready(Ok(()));
            }
            std::task::Poll::Ready(Err(std::io::Error::new(me.kind, "injected read failure")))
        }
    }

    #[tokio::test]
    async fn bounded_line_maps_connection_reset_to_closed_and_keeps_other_io_errors() {
        let mut reset_now = tokio::io::BufReader::new(FailAfter {
            prefix: b"",
            kind: std::io::ErrorKind::ConnectionReset,
        });
        assert_eq!(read_bounded_line(&mut reset_now, 64).await.unwrap(), None);

        // Unterminated JSON would be returned as a final line on clean EOF,
        // but a reset mid-line is not a clean EOF and must yield None.
        let mut reset_mid_line = tokio::io::BufReader::new(FailAfter {
            prefix: b"{\"ok\":true}",
            kind: std::io::ErrorKind::ConnectionReset,
        });
        assert_eq!(
            read_bounded_line(&mut reset_mid_line, 64).await.unwrap(),
            None
        );

        let mut broken_pipe = tokio::io::BufReader::new(FailAfter {
            prefix: b"",
            kind: std::io::ErrorKind::BrokenPipe,
        });
        let error = read_bounded_line(&mut broken_pipe, 64).await.unwrap_err();
        assert_eq!(error.code, "error");
        assert!(error.message.contains("could not read"), "{error:?}");
    }

    #[tokio::test]
    async fn bounded_line_refuses_oversize_and_invalid_utf8() {
        let mut reader = tokio::io::BufReader::new(Cursor::new(vec![b'a'; 4096]));
        let error = read_bounded_line(&mut reader, 128).await.unwrap_err();
        assert!(error.message.contains("maximum size"), "{}", error.message);

        let mut reader = tokio::io::BufReader::new(Cursor::new(vec![0xff, 0xfe, b'\n']));
        let error = read_bounded_line(&mut reader, 128).await.unwrap_err();
        assert!(error.message.contains("UTF-8"), "{}", error.message);
    }

    #[test]
    fn rpc_envelope_extracts_data_and_maps_error_codes() {
        let ok = json!({"ok": true, "tool": "list_accounts", "data": {"accounts": []}});
        assert_eq!(
            data_from_response(&ok, "tok").unwrap(),
            json!({"accounts": []})
        );

        for (code, expected) in [
            ("unauthorized", "unauthorized"),
            ("refused", "refused"),
            ("not_found", "not_found"),
            ("bad_request", "bad_request"),
            ("weird_future_code", "error"),
        ] {
            let refusal = json!({"ok": false, "code": code, "error": "nope"});
            let error = data_from_response(&refusal, "tok").unwrap_err();
            assert_eq!(error.code, expected, "{code}");
            assert_eq!(error.message, "nope");
            assert_eq!(error.exit_code, 1);
        }
        assert!(data_from_response(&json!({"data": {}}), "tok").is_err());
        assert!(data_from_response(&json!([1, 2]), "tok").is_err());
    }

    #[test]
    fn host_error_text_never_echoes_the_token() {
        let secret = "ts_tok_super_secret_value";
        let refusal = json!({
            "ok": false, "code": "unauthorized",
            "error": format!("bad token {secret} rejected"),
        });
        let error = data_from_response(&refusal, secret).unwrap_err();
        assert!(!error.message.contains(secret), "{}", error.message);
        assert!(error.message.contains("[redacted]"), "{}", error.message);
    }

    #[cfg(unix)]
    #[test]
    fn missing_socket_error_suggests_daemon_and_connected_assistants() {
        let endpoint = std::path::PathBuf::from(format!(
            "/tmp/tscli-missing-{}-nope/mcp.sock",
            std::process::id()
        ));
        let client = CliClient::with_endpoint(endpoint, "tok".to_string());
        let error = client.ping().unwrap_err();
        assert_eq!(error.exit_code, 1);
        assert!(
            error.message.contains("threestrands daemon"),
            "{}",
            error.message
        );
        assert!(
            error.message.contains("Connected Assistants"),
            "{}",
            error.message
        );
        assert!(!error.message.contains("tok\""), "{}", error.message);
    }

    #[cfg(unix)]
    #[test]
    fn unknown_profile_is_a_usage_error_before_any_connection() {
        let base = std::path::PathBuf::from(format!("/tmp/tscli-prof-{}", std::process::id()));
        let args: Vec<String> = ["threestrands", "status", "--profile", "NoSuchProfileXYZ"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        // No unwrap_err here: CliClient deliberately has no Debug
        // impl, so a derived one could never print its token.
        let error = match CliClient::from_token(&base, &args, "tok".to_string()) {
            Ok(_) => panic!("unknown profile must be refused"),
            Err(error) => error,
        };
        assert_eq!(error.exit_code, 2, "{}", error.message);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn events_mid_stream_eof_malformed_json_oversize_filter_and_huge_timeout_fail_cleanly() {
        use tokio::io::AsyncBufReadExt;
        use tokio::net::UnixListener;

        let path = std::path::PathBuf::from(format!("/tmp/tscli-ev-{}.sock", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let listener = UnixListener::bind(&path).unwrap();

        // Spawn a tiny fake server handling 3 connections:
        // 1) closes before ack
        // 2) acks then closes mid-stream (EOF before --limit 2)
        // 3) acks then sends malformed JSON
        // 4) acks for huge timeout test
        let server = tokio::spawn(async move {
            // 1: drop immediately after preamble + filter
            let (stream, _) = listener.accept().await.unwrap();
            drop(stream);

            // 2: ack then close before limit reached
            let (stream, _) = listener.accept().await.unwrap();
            let (read_half, mut write_half) = tokio::io::split(stream);
            let mut reader = tokio::io::BufReader::new(read_half);
            let mut line = String::new();
            let _ = reader.read_line(&mut line).await;
            line.clear();
            let _ = reader.read_line(&mut line).await;
            write_half
                .write_all(b"{\"ok\":true,\"subscribed\":true,\"topics\":[]}\n")
                .await
                .unwrap();
            write_half.flush().await.unwrap();
            drop(reader);
            drop(write_half);

            // 3: ack then send malformed non-JSON line
            let (stream, _) = listener.accept().await.unwrap();
            let (read_half, mut write_half) = tokio::io::split(stream);
            let mut reader = tokio::io::BufReader::new(read_half);
            let mut line = String::new();
            let _ = reader.read_line(&mut line).await;
            line.clear();
            let _ = reader.read_line(&mut line).await;
            write_half
                .write_all(b"{\"ok\":true,\"subscribed\":true,\"topics\":[]}\nnot-json\n")
                .await
                .unwrap();
            write_half.flush().await.unwrap();
            drop(reader);
            drop(write_half);

            // 4: ack then keep open for huge timeout check
            let (stream, _) = listener.accept().await.unwrap();
            let (read_half, mut write_half) = tokio::io::split(stream);
            let mut reader = tokio::io::BufReader::new(read_half);
            let mut line = String::new();
            let _ = reader.read_line(&mut line).await;
            line.clear();
            let _ = reader.read_line(&mut line).await;
            write_half
                .write_all(b"{\"ok\":true,\"subscribed\":true,\"topics\":[]}\n")
                .await
                .unwrap();
            write_half.flush().await.unwrap();
        });

        let mut out = Vec::new();
        // Oversize filter fails before sending, exit 2.
        let big_account = "a".repeat(MAX_EVENTS_FILTER_BYTES + 64);
        let err = subscribe_events_once(
            &path,
            "tok",
            "test",
            &[],
            Some(&big_account),
            Some(1),
            Some(1),
            true,
            &mut out,
        )
        .await
        .unwrap_err();
        assert_eq!(err.exit_code, 2, "{err:?}");

        // 1: closes before ack (EOF on macOS, ECONNRESET from unread bytes on
        // Linux) -> connection_closed (exit 1).
        let err = subscribe_events_once(
            &path,
            "tok",
            "test",
            &[],
            None,
            Some(1),
            Some(2),
            true,
            &mut out,
        )
        .await
        .unwrap_err();
        assert_eq!(err.code, "connection_closed", "{err:?}");

        // 2: EOF before --limit 2 -> connection_closed (exit 1).
        let err = subscribe_events_once(
            &path,
            "tok",
            "test",
            &[],
            None,
            Some(2),
            Some(2),
            true,
            &mut out,
        )
        .await
        .unwrap_err();
        assert_eq!(err.code, "connection_closed", "{err:?}");

        // 3: non-JSON event line in JSON mode -> malformed response (exit 1), stdout empty.
        out.clear();
        let err = subscribe_events_once(
            &path,
            "tok",
            "test",
            &[],
            None,
            Some(1),
            Some(2),
            true,
            &mut out,
        )
        .await
        .unwrap_err();
        assert_eq!(err.exit_code, 1, "{err:?}");
        assert!(out.is_empty(), "non-JSON must never pollute JSON stdout");

        // 4: huge u64::MAX timeout -> clean usage error (exit 2), never panic.
        let err = subscribe_events_once(
            &path,
            "tok",
            "test",
            &[],
            None,
            Some(1),
            Some(u64::MAX),
            true,
            &mut out,
        )
        .await
        .unwrap_err();
        assert_eq!(err.exit_code, 2, "{err:?}");

        server.await.unwrap();
        let _ = std::fs::remove_file(&path);
    }
}
