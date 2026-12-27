//! Helper mode (`threestrands mcp [--launch]`) — `docs/mcp-server-design.md`.
//!
//! `main` checks for the `mcp` subcommand before Tauri starts, like
//! the PDF worker. The helper starts no Tauri, plugins, logging, or
//! database; it pipes stdio to the app's user-only socket. It parses
//! nothing beyond the one-line connection preamble and answers
//! `initialize` itself when the app is not running, did not start, or
//! has the server turned off.

use std::io::{BufRead, Write};
#[cfg(test)]
use std::path::PathBuf;

#[cfg(unix)]
use crate::mcp::host::{default_data_dir, socket_path_from_data_dir};
use crate::mcp::launch::{launch_and_wait_for_socket, LaunchOutcome, SystemLauncher};
use crate::mcp::policy::LAUNCH_TIMEOUT;
use crate::mcp::transport::{self, Stream};

/// Exact phrases the design requires in the `initialize` error.
/// The no-launch answer never distinguishes "not running" from
/// "turned off": a missing socket covers both.
pub const MSG_NOT_RUNNING: &str =
    "ThreeStrands isn't running, or Connected Assistants is turned off in its Settings";
pub const MSG_DID_NOT_START: &str = "ThreeStrands didn't start";
pub const MSG_TURNED_OFF: &str = "the MCP server is turned off in Settings → Connected Assistants";

/// Environment variable carrying the device-local MCP capability token
/// for headless sessions. The token is read only here, never from CLI
/// argv (visible in `ps`), and sent in the one-line JSON preamble over
/// the user-only socket. It is never logged or printed.
pub const ENV_MCP_TOKEN: &str = "THREESTRANDS_MCP_TOKEN";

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

/// Index of the `mcp` word in `args` (program first), allowing
/// leading `--profile`/`--profile-dir` flags (either form) before
/// it, so `--profile Work mcp` reaches the helper like `mcp` does.
/// `None` when the invocation is not an MCP helper launch.
fn mcp_token_index(args: &[String]) -> Option<usize> {
    let mut index = 1;
    while index < args.len() {
        let arg = args[index].as_str();
        if arg == "--profile" || arg == "--profile-dir" {
            index += 2;
        } else if arg.starts_with("--profile=") || arg.starts_with("--profile-dir=") {
            index += 1;
        } else {
            break;
        }
    }
    match args.get(index).map(String::as_str) {
        Some("mcp") => Some(index),
        _ => None,
    }
}

/// True when the process was started as `threestrands mcp`.
pub fn is_mcp_invocation() -> bool {
    let args: Vec<String> = std::env::args_os()
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect();
    mcp_token_index(&args).is_some()
}

pub fn wants_launch() -> bool {
    std::env::args_os().any(|a| a == "--launch")
}

fn helper_exe_path() -> String {
    std::env::current_exe()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_else(|_| String::new())
}

pub(crate) fn preamble_line_with_token(exe: &str, token: Option<&str>) -> String {
    let mut json = serde_json::json!({
        "protocol_version": rmcp::model::ProtocolVersion::LATEST_WITH_INITIALIZE.to_string(),
        "helper_exe": exe,
    });
    if let Some(token) = token {
        json["token"] = serde_json::Value::String(token.to_string());
    }
    format!("{}\n", json.to_string())
}

fn preamble_line() -> String {
    let exe = helper_exe_path();
    let token = std::env::var(ENV_MCP_TOKEN)
        .ok()
        .filter(|value| !value.is_empty());
    preamble_line_with_token(&exe, token.as_deref())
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
    let args: Vec<String> = std::env::args_os()
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect();
    let launch = wants_launch();
    #[cfg(unix)]
    let endpoint = match crate::profiles::resolve_mcp_data_dir(
        &crate::profiles::default_base_data_dir(),
        &args,
    ) {
        Ok(dir) => socket_path_from_data_dir(&dir),
        Err(_) => socket_path_from_data_dir(&default_data_dir()),
    };
    #[cfg(windows)]
    let endpoint = match crate::profiles::resolve_mcp_data_dir(
        &crate::profiles::default_base_data_dir(),
        &args,
    ) {
        Ok(dir) => match transport::pipe_name_for_data_dir(&dir) {
            Ok(name) => name,
            Err(_) => {
                answer_initialize_sync(UnavailableKind::DidNotStart);
                return 0;
            }
        },
        Err(_) => match transport::pipe_name() {
            Ok(name) => name,
            Err(_) => {
                answer_initialize_sync(UnavailableKind::DidNotStart);
                return 0;
            }
        },
    };

    // Fast path: the host is already listening.
    if let Ok(stream) = transport::connect(&endpoint).await {
        return pipe_helper(stream).await;
    }

    if !launch {
        // Without `--launch` the design says to answer straight away.
        answer_initialize_sync(UnavailableKind::NotRunning);
        return 0;
    }

    // `--launch`: start at most once, then wait to the limit.
    // The launched app keeps the profile flags (leading or not);
    // only the program, the `mcp` word itself, and `--launch` drop.
    let mcp_index = mcp_token_index(&args);
    let extra_args: Vec<String> = args
        .iter()
        .enumerate()
        .filter(|(index, arg)| {
            *index != 0 && Some(*index) != mcp_index && arg.as_str() != "--launch"
        })
        .map(|(_, arg)| arg.clone())
        .collect();
    let launcher = SystemLauncher::with_args(extra_args);
    match launch_and_wait_for_socket(&endpoint, &launcher, LAUNCH_TIMEOUT).await {
        LaunchOutcome::Connected => match transport::connect(&endpoint).await {
            Ok(stream) => pipe_helper(stream).await,
            Err(_) => {
                answer_initialize_sync(UnavailableKind::TurnedOff);
                0
            }
        },
        LaunchOutcome::LaunchFailed => {
            answer_initialize_sync(UnavailableKind::DidNotStart);
            0
        }
        LaunchOutcome::TimedOut => {
            answer_initialize_sync(UnavailableKind::TurnedOff);
            0
        }
    }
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

/// Pipes the client's stdio to the host stream until either
/// direction ends. The helper then exits as soon as the first side
/// finishes, so an app quit (socket EOF) cannot leave the helper
/// blocked on stdin, and a client disconnect (stdin EOF) cannot
/// leave it blocked on the socket. `main` process-exits on return;
/// the helper threads are detached and die with it.
async fn pipe_helper(stream: Stream) -> i32 {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let (mut read_half, mut write_half) = tokio::io::split(stream);
    // One-line preamble (protocol version, helper exe path) — the only
    // line the helper writes; everything after is MCP bytes verbatim.
    if write_half
        .write_all(preamble_line().as_bytes())
        .await
        .is_err()
    {
        return 0;
    }
    let _ = write_half.flush().await;

    // Socket → stdout: an async reader feeding a blocking writer
    // thread (via a bounded channel) that owns std::io::stdout.
    let (stdout_tx, stdout_rx) = tokio::sync::mpsc::channel::<Vec<u8>>(64);
    std::thread::spawn(move || {
        use std::io::Write as StdWrite;

        let mut out = std::io::stdout();
        let mut rx = stdout_rx;
        while let Some(chunk) = rx.blocking_recv() {
            let _ = out.write_all(&chunk);
            let _ = out.flush();
        }
    });
    let sock_to_stdout = tokio::spawn(async move {
        let mut buf = vec![0u8; 8192];
        loop {
            match read_half.read(&mut buf).await {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    if stdout_tx.send(buf[..n].to_vec()).await.is_err() {
                        break;
                    }
                }
            }
        }
    });

    // Stdin → socket: a blocking reader thread owning std::io::stdin
    // feeding the async writer. Stdin EOF shuts down the socket's
    // write half before we exit, so the host sees the end of the
    // client's byte stream.
    let (stdin_tx, stdin_rx) = tokio::sync::mpsc::channel::<Vec<u8>>(64);
    std::thread::spawn(move || {
        use std::io::Read as StdRead;

        let mut inp = std::io::stdin();
        let mut buf = vec![0u8; 8192];
        loop {
            match inp.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    if stdin_tx.blocking_send(buf[..n].to_vec()).is_err() {
                        break;
                    }
                }
            }
        }
    });
    let stdin_to_sock = tokio::spawn(async move {
        let mut rx = stdin_rx;
        while let Some(chunk) = rx.recv().await {
            if write_half.write_all(&chunk).await.is_err() {
                break;
            }
        }
        let _ = write_half.shutdown().await;
    });

    tokio::select! {
        _ = stdin_to_sock => {}
        _ = sock_to_stdout => {}
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn three_unavailable_messages_are_distinct_and_match_the_design_phrases() {
        let not_running = message_for(UnavailableKind::NotRunning);
        let did_not_start = message_for(UnavailableKind::DidNotStart);
        let turned_off = message_for(UnavailableKind::TurnedOff);
        assert_eq!(
            not_running,
            "ThreeStrands isn't running, or Connected Assistants is turned off in its Settings"
        );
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
    fn leading_profile_flags_precede_mcp() {
        let argv = |rest: &[&str]| -> Vec<String> {
            std::iter::once("threestrands")
                .chain(rest.iter().copied())
                .map(String::from)
                .collect()
        };
        assert_eq!(mcp_token_index(&argv(&["mcp"])), Some(1));
        assert_eq!(mcp_token_index(&argv(&["mcp", "--launch"])), Some(1));
        assert_eq!(
            mcp_token_index(&argv(&["--profile", "Work", "mcp"])),
            Some(3)
        );
        assert_eq!(
            mcp_token_index(&argv(&["--profile=Work", "mcp", "--launch"])),
            Some(2)
        );
        assert_eq!(
            mcp_token_index(&argv(&["--profile-dir", "/tmp/p", "mcp"])),
            Some(3)
        );
        assert_eq!(
            mcp_token_index(&argv(&["--profile-dir=/tmp/p", "mcp"])),
            Some(2)
        );
        assert_eq!(mcp_token_index(&argv(&["--profile", "Work"])), None);
        assert_eq!(
            mcp_token_index(&argv(&["--profile", "Work", "daemon"])),
            None
        );
        assert_eq!(mcp_token_index(&argv(&["daemon"])), None);
        assert_eq!(mcp_token_index(&argv(&[])), None);
        // A profile value that happens to read `mcp` is not the word.
        assert_eq!(mcp_token_index(&argv(&["--profile", "mcp"])), None);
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

    #[test]
    fn preamble_helper_omits_token_when_none_and_includes_it_when_some() {
        assert_eq!(ENV_MCP_TOKEN, "THREESTRANDS_MCP_TOKEN");
        let without = preamble_line_with_token("/bin/helper", None);
        assert!(without.ends_with('\n'));
        let value: serde_json::Value = serde_json::from_str(without.trim()).unwrap();
        assert!(
            value.get("token").is_none(),
            "no token without one: {value}"
        );
        assert_eq!(value["helper_exe"], "/bin/helper");

        let with = preamble_line_with_token("/bin/helper", Some("ts_tok_example"));
        let value: serde_json::Value = serde_json::from_str(with.trim()).unwrap();
        assert_eq!(value["token"], "ts_tok_example");
        assert_eq!(value["helper_exe"], "/bin/helper");
    }

    // A pure test that `Can't assume socket exists`: `resolve_socket_path`
    // never panics and returns a `mcp.sock` path.
    #[cfg(unix)]
    #[test]
    fn resolve_socket_path_ends_with_mcp_sock() {
        let path: PathBuf = crate::mcp::host::resolve_socket_path();
        assert_eq!(path.file_name().unwrap(), "mcp.sock");
    }
}
