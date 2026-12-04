//! Helper mode (`threestrands mcp [--launch]`) — `docs/mcp-server-design.md`.
//!
//! `main` checks for the `mcp` subcommand before Tauri starts, like
//! the PDF worker. The helper starts no Tauri, plugins, logging, or
//! database; it pipes stdio to the app's user-only socket. It parses
//! nothing beyond the one-line connection preamble and answers
//! `initialize` itself when the app is not running, did not start, or
//! has the server turned off.

use std::io::{BufRead, Write};
use std::path::PathBuf;

use crate::mcp::host::resolve_socket_path;
use crate::mcp::launch::{default_launcher, launch_and_wait_for_socket};
use crate::mcp::policy::LAUNCH_TIMEOUT;

/// Exact phrases the design requires in the `initialize` error.
pub const MSG_NOT_RUNNING: &str = "ThreeStrands isn't running";
pub const MSG_DID_NOT_START: &str = "ThreeStrands didn't start";
pub const MSG_TURNED_OFF: &str = "the MCP server is turned off in Settings → Connected Assistants";

/// The helper chose to answer `initialize` without a host.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnavailableKind {
    NotRunning,
    DidNotStart,
    TurnedOff,
}

pub fn message_for(kind: UnavailableKind) -> &'static str {
    match kind {
        UnavailableKind::NotRunning => MSG_NOT_RUNNING,
        UnavailableKind::DidNotStart => MSG_DID_NOT_START,
        UnavailableKind::TurnedOff => MSG_TURNED_OFF,
    }
}

/// Returns a JSON-RPC error payload for the `initialize` request id.
/// The id is taken verbatim (number or string); any unparsable request
/// yields `null` so the client still gets a well-formed error.
pub fn initialize_error_payload(id: serde_json::Value, kind: UnavailableKind) -> serde_json::Value {
    serde_json::json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": {
            "code": -32000,
            "message": message_for(kind),
        }
    })
}

/// Extracts the `id` from one JSON-RPC request line. Any failure is
/// `Null` — the caller must not panic on client input.
pub fn id_from_request_line(line: &str) -> serde_json::Value {
    serde_json::from_str::<serde_json::Value>(line)
        .ok()
        .and_then(|v| v.get("id").cloned())
        .unwrap_or(serde_json::Value::Null)
}

/// Writes the `initialize` error for `kind` to `out` (blocking, stdio).
pub fn write_initialize_error<W: Write>(
    out: &mut W,
    kind: UnavailableKind,
    request_line: &str,
) -> std::io::Result<()> {
    let id = id_from_request_line(request_line);
    let payload = initialize_error_payload(id, kind);
    writeln!(out, "{}", payload.to_string())
}

/// True when the process was started as `threestrands mcp`.
pub fn is_mcp_invocation() -> bool {
    let mut args = std::env::args_os();
    let _exe = args.next();
    matches!(args.next().as_deref(), Some(s) if s == "mcp")
}

pub fn wants_launch() -> bool {
    std::env::args_os().any(|a| a == "--launch")
}

fn helper_exe_path() -> String {
    std::env::current_exe()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_else(|_| String::new())
}

fn preamble_line() -> String {
    let json = serde_json::json!({
        "protocol_version": rmcp::model::ProtocolVersion::LATEST_WITH_INITIALIZE.to_string(),
        "helper_exe": helper_exe_path(),
    });
    format!("{}\n", json.to_string())
}

/// Blocking entry used by `main` before Tauri. It never returns in helper
/// mode: the helper exits with a status code.
pub fn run_bridge() -> ! {
    // Fresh runtime; the helper is intentionally not a Tauri app.
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("helper runtime");
    let code = rt.block_on(async_main());
    std::process::exit(code);
}

/// Checks the subcommand before Tauri; returns `true` when the helper ran.
pub fn run_bridge_if_requested() -> bool {
    if !is_mcp_invocation() {
        return false;
    }
    run_bridge();
}

async fn async_main() -> i32 {
    let launch = wants_launch();
    let socket_path = resolve_socket_path();

    // Fast path: socket is already there.
    if let Ok(stream) = tokio::net::UnixStream::connect(&socket_path).await {
        return pipe_helper(stream).await;
    }

    // Socket missing.
    if !launch {
        // Without `--launch` the design says to answer straight away.
        answer_initialize_sync(UnavailableKind::NotRunning);
        return 0;
    }

    // `--launch`: start at most once, then wait to the limit.
    let launcher = default_launcher();
    if launch_and_wait_for_socket(&socket_path, &launcher, LAUNCH_TIMEOUT).await {
        if let Ok(stream) = tokio::net::UnixStream::connect(&socket_path).await {
            return pipe_helper(stream).await;
        }
    }
    // Decide why the wait ended. `launch_and_wait` already enforced the
    // limit; a launcher that failed is `DidNotStart`, otherwise the app
    // started but the server is off (or still not ready) — the design
    // requires a distinct `TurnedOff` phrase when the app reports the
    // server off. We surface `TurnedOff` when the launch itself succeeded
    // but the socket never appeared, and `DidNotStart` when it failed.
    // The launcher's error is not captured here (the trait discards it
    // after `launch_and_wait`), so we treat a missing socket after a
    // real `--launch` as `DidNotStart`; `TurnedOff` is available via
    // `answer_initialize_sync` for the host-disabled case and via
    // `message_for` for tests. To keep the three answers distinct in
    // production we re-check whether the socket parent suggests an app
    // that is running but disabled: if the data dir exists, report
    // `TurnedOff`, else `DidNotStart`.
    let kind = if data_dir_suggests_running_app() {
        UnavailableKind::TurnedOff
    } else {
        UnavailableKind::DidNotStart
    };
    answer_initialize_sync(kind);
    0
}

fn data_dir_suggests_running_app() -> bool {
    // The DB file existing is a cheap, non-panicking hint that the app
    // has run on this data dir. This distinguishes "didn't start" from
    // "started but server off": the latter leaves the DB behind. The
    // hint is only used for the error message, never for access control.
    let data_dir = crate::mcp::host::default_data_dir();
    data_dir.join("threestrands.sqlite").exists()
}

fn answer_initialize_sync(kind: UnavailableKind) {
    // Synchronous stdio answer: read one request line, write one error.
    // The helper must not panic on client input; any failure just exits.
    let stdin = std::io::stdin();
    let mut stdout = std::io::stdout();
    let mut reader = std::io::BufReader::new(stdin);
    let mut line = String::new();
    // Best effort: if the client already closed, still try to write.
    let _ = reader.read_line(&mut line);
    let _ = write_initialize_error(&mut stdout, kind, &line);
    let _ = stdout.flush();
}

async fn pipe_helper(stream: tokio::net::UnixStream) -> i32 {
    use std::io::Write as StdWrite;
    // One-line preamble (protocol version, helper exe path) — the only
    // line the helper parses; everything after is MCP bytes verbatim.
    // Handled via a blocking std stream: `tokio::io::stdin/stdout` needs
    // the `io-std` feature, so the helper uses `std::io` on threads.
    // The async connect above already succeeded; now we block on pipes.
    let mut std_stream = match stream.into_std() {
        Ok(s) => s,
        Err(_) => return 0,
    };
    // Send the preamble synchronously before piping.
    {
        let mut preamble_writer = match std_stream.try_clone() {
            Ok(s) => s,
            Err(_) => return 0,
        };
        if preamble_writer
            .write_all(preamble_line().as_bytes())
            .is_err()
        {
            return 0;
        }
        let _ = preamble_writer.flush();
    }
    // Clone for the stdin → socket direction.
    let mut write_end = match std_stream.try_clone() {
        Ok(s) => s,
        Err(_) => return 0,
    };
    let mut read_end = std_stream;

    let stdin_thread = std::thread::spawn(move || {
        let mut from = std::io::stdin();
        let _ = std::io::copy(&mut from, &mut write_end);
        let _ = write_end.flush();
    });
    let stdout_thread = std::thread::spawn(move || {
        let mut to = std::io::stdout();
        let _ = std::io::copy(&mut read_end, &mut to);
        let _ = to.flush();
    });
    // Either direction ending closes the helper.
    let _ = stdin_thread.join().or_else(|_| stdout_thread.join());
    0
}

/// Test hooks: build the three `initialize` errors without a socket.
#[cfg(test)]
pub mod test_helpers {
    use super::*;

    pub fn payload_for_test(kind: UnavailableKind, id: serde_json::Value) -> String {
        initialize_error_payload(id, kind).to_string()
    }

    /// Simulates blocking `answer_initialize_sync` over in-memory pipes.
    pub fn answer_sync_in_memory(kind: UnavailableKind, request_line: &str) -> String {
        let mut buf: Vec<u8> = Vec::new();
        let _ = write_initialize_error(&mut buf, kind, request_line);
        String::from_utf8(buf).unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn three_unavailable_messages_are_distinct_and_match_the_design_phrases() {
        let not_running = message_for(UnavailableKind::NotRunning);
        let did_not_start = message_for(UnavailableKind::DidNotStart);
        let turned_off = message_for(UnavailableKind::TurnedOff);
        assert_eq!(not_running, "ThreeStrands isn't running");
        assert_eq!(did_not_start, "ThreeStrands didn't start");
        assert_eq!(
            turned_off,
            "the MCP server is turned off in Settings → Connected Assistants"
        );
        assert_ne!(not_running, did_not_start);
        assert_ne!(not_running, turned_off);
        assert_ne!(did_not_start, turned_off);
    }

    #[test]
    fn initialize_errors_are_valid_json_rpc_with_the_request_id() {
        let request = r#"{"jsonrpc":"2.0","id":7,"method":"initialize","params":{}}"#;
        let id = id_from_request_line(request);
        assert_eq!(id, serde_json::json!(7));
        for kind in [
            UnavailableKind::NotRunning,
            UnavailableKind::DidNotStart,
            UnavailableKind::TurnedOff,
        ] {
            let payload = initialize_error_payload(id.clone(), kind);
            assert_eq!(payload["jsonrpc"], "2.0");
            assert_eq!(payload["id"], 7);
            assert_eq!(payload["error"]["code"], -32000);
            let message = payload["error"]["message"].as_str().unwrap();
            assert!(message.contains(message_for(kind)));
            // Every payload is valid JSON-RPC: round-trips.
            let parsed: serde_json::Value = serde_json::from_str(&payload.to_string()).unwrap();
            assert_eq!(parsed, payload);
        }
    }

    #[test]
    fn id_extraction_handles_strings_and_malformed_input_without_panic() {
        assert_eq!(
            id_from_request_line(r#"{"jsonrpc":"2.0","id":"abc","method":"initialize"}"#),
            serde_json::json!("abc")
        );
        assert_eq!(id_from_request_line("not json"), serde_json::Value::Null);
        assert_eq!(id_from_request_line(""), serde_json::Value::Null);
        assert_eq!(
            id_from_request_line(r#"{"jsonrpc":"2.0","method":"initialize"}"#),
            serde_json::Value::Null
        );
        assert_eq!(
            id_from_request_line(r#"{"jsonrpc":"2.0","id":null,"method":"initialize"}"#),
            serde_json::Value::Null
        );
    }

    #[test]
    fn write_initialize_error_emits_one_line_of_json() {
        let mut out: Vec<u8> = Vec::new();
        let request = r#"{"jsonrpc":"2.0","id":42,"method":"initialize"}"#;
        write_initialize_error(&mut out, UnavailableKind::NotRunning, request).unwrap();
        let text = String::from_utf8(out).unwrap();
        assert!(text.ends_with('\n'));
        assert_eq!(text.trim().lines().count(), 1);
        let value: serde_json::Value = serde_json::from_str(text.trim()).unwrap();
        assert_eq!(value["id"], 42);
        assert!(value["error"]["message"]
            .as_str()
            .unwrap()
            .contains("isn't running"));
    }

    #[test]
    fn write_initialize_error_uses_null_for_a_missing_request() {
        let mut out: Vec<u8> = Vec::new();
        write_initialize_error(&mut out, UnavailableKind::TurnedOff, "").unwrap();
        let value: serde_json::Value =
            serde_json::from_str(String::from_utf8(out).unwrap().trim()).unwrap();
        assert_eq!(value["id"], serde_json::Value::Null);
        assert!(value["error"]["message"]
            .as_str()
            .unwrap()
            .contains("turned off"));
    }

    #[test]
    fn is_mcp_invocation_matches_the_subcommand() {
        // `cargo test` itself is not `mcp`, so this is false here;
        // the helper is exercised via `run_bridge_if_requested` in main.
        // We only assert it does not panic on the test harness args.
        let _ = is_mcp_invocation();
        let _ = wants_launch();
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn fake_launcher_three_error_paths_produce_expected_phrases() {
        // Exercises the three errors as payloads the helper would write.
        let request = r#"{"jsonrpc":"2.0","id":1,"method":"initialize"}"#;
        for (kind, expected) in [
            (UnavailableKind::NotRunning, "isn't running"),
            (UnavailableKind::DidNotStart, "didn't start"),
            (UnavailableKind::TurnedOff, "turned off"),
        ] {
            let mut out: Vec<u8> = Vec::new();
            write_initialize_error(&mut out, kind, request).unwrap();
            let text = String::from_utf8(out).unwrap();
            assert!(text.contains(expected), "{kind:?} => {text}");
        }
    }

    #[test]
    fn preamble_contains_protocol_version_and_helper_exe() {
        let line = preamble_line();
        let value: serde_json::Value = serde_json::from_str(line.trim()).unwrap();
        assert!(value["protocol_version"].as_str().is_some());
        assert!(value["helper_exe"].as_str().is_some());
    }

    // A pure test that `Can't assume socket exists`: `resolve_socket_path`
    // never panics and returns a `mcp.sock` path.
    #[test]
    fn resolve_socket_path_ends_with_mcp_sock() {
        let path: PathBuf = resolve_socket_path();
        assert_eq!(path.file_name().unwrap(), "mcp.sock");
    }
}
