//! `threestrands daemon [--profile <NAME> | --profile-dir <DIR>]`: runs
//! the Tauri-free [`crate::core_runtime::CoreRuntime`] headlessly — no
//! window, no WebView — serving token-authenticated MCP sessions until
//! SIGINT/SIGTERM (`docs/core-runtime-headless-auth-design.md`). `main`
//! checks for it before Tauri starts, after the help text, the
//! `profiles` listing, `token`, and the MCP helper.
//!
//! The stored `mcp_settings.enabled` is left untouched: the daemon
//! auto-starts its listener in memory while honoring the access level,
//! visible accounts, and domain toggles. It warns on stderr when the
//! profile has no active MCP tokens yet. Signal handling reuses crates
//! already in the tree — `libc` `sigaction` on Unix, and
//! `SetConsoleCtrlHandler` from kernel32 on Windows — so no dependency
//! or lockfile changes were needed.

use std::net::SocketAddr;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use crate::core_runtime::{CoreRuntime, CoreRuntimeOptions, RuntimeMode};
use crate::db::mcp::MIN_MCP_HTTP_PORT;
use crate::profiles::{default_base_data_dir, resolve_existing_profile, ActiveProfile};
use crate::runtime_events::{AppEventSink, BroadcastEventSink};

const USAGE: &str = "Usage: threestrands [--profile <NAME> | --profile-dir <DIR>] daemon \
                      [--profile <NAME> | --profile-dir <DIR>] [--http <ADDR|PORT>]";

#[derive(Debug, Default, PartialEq, Eq)]
struct DaemonRequest {
    http_bind: Option<SocketAddr>,
}

fn parse_http_bind(raw: &str) -> Result<SocketAddr, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("missing value for --http".to_string());
    }
    let addr: SocketAddr = if let Ok(port) = trimmed.parse::<u16>() {
        SocketAddr::from(([127, 0, 0, 1], port))
    } else if let Some(port_str) = trimmed.strip_prefix("localhost:") {
        let port = port_str
            .parse::<u16>()
            .map_err(|_| format!("invalid --http port in '{trimmed}'"))?;
        SocketAddr::from(([127, 0, 0, 1], port))
    } else {
        trimmed.parse::<SocketAddr>().map_err(|_| {
            format!("invalid --http address '{trimmed}' (use 127.0.0.1:<PORT>, [::1]:<PORT>, or <PORT>)")
        })?
    };
    if !addr.ip().is_loopback() {
        return Err(format!(
            "--http address '{addr}' must be a loopback address (127.0.0.1 or ::1)"
        ));
    }
    if addr.port() < MIN_MCP_HTTP_PORT {
        return Err(format!(
            "--http port must be between {MIN_MCP_HTTP_PORT} and 65535"
        ));
    }
    Ok(addr)
}

/// The exact warning printed when the profile has no active tokens.
const NO_TOKENS_WARNING: &str =
    "warning: no active MCP tokens exist for this profile; create one with \
     'threestrands token create --name <label>' before connecting headless";

/// Set by the OS signal handler; polled by [`wait_for_signal`].
static SIGNALLED: AtomicBool = AtomicBool::new(false);

/// Installs the SIGINT/SIGTERM handler, which only sets [`SIGNALLED`]
/// (async-signal-safe) and leaves the runtime to notice within one
/// poll interval and shut down cleanly.
#[cfg(unix)]
fn install_signal_handlers() {
    extern "C" fn on_signal(_signal: i32) {
        SIGNALLED.store(true, Ordering::SeqCst);
    }
    // SAFETY: the handler only performs an atomic store, and
    // `sigaction` with a null `oldact` simply installs it.
    unsafe {
        for signal in [libc::SIGINT, libc::SIGTERM] {
            let mut action: libc::sigaction = std::mem::zeroed();
            action.sa_sigaction = on_signal as *const () as usize;
            action.sa_flags = 0;
            libc::sigaction(signal, &action, std::ptr::null_mut());
        }
    }
}

#[cfg(windows)]
extern "system" {
    fn SetConsoleCtrlHandler(
        handler: Option<unsafe extern "system" fn(u32) -> i32>,
        add: i32,
    ) -> i32;
}

#[cfg(windows)]
unsafe extern "system" fn on_console_ctrl(_ctrl_type: u32) -> i32 {
    SIGNALLED.store(true, Ordering::SeqCst);
    1 // TRUE: the event is handled; the daemon shuts down itself.
}

#[cfg(windows)]
fn install_signal_handlers() {
    // SAFETY: the handler only performs an atomic store.
    unsafe {
        SetConsoleCtrlHandler(Some(on_console_ctrl), 1);
    }
}

#[cfg(not(any(unix, windows)))]
fn install_signal_handlers() {}

/// Waits until a termination signal arrives (or one arrived before
/// the wait began, which the initial check catches).
async fn wait_for_signal() {
    loop {
        if SIGNALLED.load(Ordering::SeqCst) {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
}

/// Parses a `threestrands daemon …` invocation: profile selection
/// flags (before or after `daemon`) and optional `--http <ADDR|PORT>`.
fn parse_daemon_request(args: &[String]) -> Option<Result<DaemonRequest, String>> {
    let mut seen_named = false;
    let mut seen_dir = false;
    let mut found = false;
    let mut http_bind: Option<SocketAddr> = None;
    let mut leading_error: Option<String> = None;
    let mut index = 1;
    while index < args.len() {
        let arg = args[index].clone();
        if found && (arg == "--http" || arg.starts_with("--http=")) {
            if http_bind.is_some() {
                return Some(Err("--http may only be specified once".to_string()));
            }
            let value = if let Some(inline) = arg.strip_prefix("--http=") {
                index += 1;
                inline.to_string()
            } else {
                let Some(next) = args.get(index + 1) else {
                    return Some(Err("missing value after --http".to_string()));
                };
                index += 2;
                next.clone()
            };
            match parse_http_bind(&value) {
                Ok(addr) => http_bind = Some(addr),
                Err(message) => return Some(Err(message)),
            }
            continue;
        }
        let (inline_value, is_dir, flag) = if let Some(value) = arg.strip_prefix("--profile-dir=") {
            (Some(value.to_string()), true, "--profile-dir")
        } else if let Some(value) = arg.strip_prefix("--profile=") {
            (Some(value.to_string()), false, "--profile")
        } else if arg == "--profile-dir" {
            (None, true, "--profile-dir")
        } else if arg == "--profile" {
            (None, false, "--profile")
        } else if arg == "daemon" && !found {
            if let Some(error) = leading_error.take() {
                return Some(Err(error));
            }
            found = true;
            index += 1;
            continue;
        } else if !found {
            return None;
        } else {
            return Some(Err(format!(
                "unknown argument '{arg}' for 'threestrands daemon'"
            )));
        };
        let value = match inline_value {
            Some(value) => {
                index += 1;
                value
            }
            None => {
                let Some(next) = args.get(index + 1) else {
                    if found {
                        return Some(Err(format!("missing value after {flag}")));
                    }
                    return None;
                };
                index += 2;
                next.clone()
            }
        };
        if value.trim().is_empty() {
            let message = format!("missing value for {flag}");
            if found {
                return Some(Err(message));
            }
            if leading_error.is_none() {
                leading_error = Some(message);
            }
        }
        if is_dir {
            if seen_named {
                let message = "Specify either --profile or --profile-dir, not both.".to_string();
                if found {
                    return Some(Err(message));
                }
                if leading_error.is_none() {
                    leading_error = Some(message);
                }
            }
            seen_dir = true;
        } else {
            if seen_dir {
                let message = "Specify either --profile or --profile-dir, not both.".to_string();
                if found {
                    return Some(Err(message));
                }
                if leading_error.is_none() {
                    leading_error = Some(message);
                }
            }
            seen_named = true;
        }
    }
    found.then_some(Ok(DaemonRequest { http_bind }))
}

/// The MCP endpoint a client connects to for `data_dir`: the socket
/// path on Unix, the scoped pipe name on Windows.
fn endpoint_display(data_dir: &Path) -> String {
    #[cfg(unix)]
    {
        crate::mcp::host::socket_path_from_data_dir(data_dir)
            .to_string_lossy()
            .into_owned()
    }
    #[cfg(windows)]
    {
        match crate::mcp::transport::pipe_name_for_data_dir(data_dir) {
            Ok(name) => name,
            Err(_) => "<named pipe unavailable>".to_string(),
        }
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = data_dir;
        String::new()
    }
}

/// Runs the headless runtime until a termination signal: starts the
/// MCP listener even though the stored setting may be off (the
/// in-memory settings handed to the host carry `enabled = true`),
/// warns when no active tokens exist, then shuts down cleanly.
async fn serve_forever(
    profile: ActiveProfile,
    endpoint: String,
    http_bind: Option<SocketAddr>,
) -> i32 {
    let profile_name = profile.name.clone();
    let events: Arc<dyn AppEventSink> = Arc::new(BroadcastEventSink::new());
    let core = match CoreRuntime::start(
        profile,
        events,
        CoreRuntimeOptions {
            mode: RuntimeMode::Daemon,
            auto_start_mcp: true,
            initial_foreground: false,
        },
    ) {
        Ok(core) => core,
        Err(error) => {
            eprintln!("error: could not start the ThreeStrands daemon: {error}");
            return 1;
        }
    };
    core.initialize_global_ai();
    if let Err(error) = core.start_mcp_host(None).await {
        eprintln!("error: could not start the MCP listener: {error}");
        core.shutdown().await;
        return 1;
    }
    let http_endpoint = if let Some(addr) = http_bind {
        match core.start_mcp_http_listener(addr, None).await {
            Ok(bound) => Some(format!("http://{bound}/mcp")),
            Err(error) => {
                eprintln!("error: could not start the HTTP MCP listener on {addr}: {error}");
                core.shutdown().await;
                return 1;
            }
        }
    } else {
        core.mcp_slot.http_endpoint_url().await
    };
    match core.database.count_active_mcp_tokens() {
        Ok(0) => eprintln!("{NO_TOKENS_WARNING}"),
        Ok(_) => {}
        Err(error) => eprintln!("warning: could not count MCP tokens: {error}"),
    }
    eprintln!("threestrands daemon: profile \"{profile_name}\" ready at {endpoint}");
    if let Some(url) = http_endpoint {
        eprintln!(
            "threestrands daemon: HTTP MCP endpoint listening at {url} (Bearer token required)"
        );
    }
    wait_for_signal().await;
    core.shutdown().await;
    0
}

/// Runs a `daemon` invocation against the registry under
/// `base_data_dir`. `None` when the arguments are not a `daemon`
/// invocation; otherwise the exit code (2 for a malformed invocation
/// or an unresolvable profile selection, 1 when the runtime cannot
/// start, 0 after a clean signal-driven shutdown).
pub fn run_daemon_request(args: &[String], base_data_dir: &Path) -> Option<i32> {
    let request = match parse_daemon_request(args)? {
        Ok(request) => request,
        Err(message) => {
            eprintln!("error: {message}");
            eprintln!("{USAGE}");
            return Some(2);
        }
    };
    let profile = match resolve_existing_profile(base_data_dir, args) {
        Ok(profile) => profile,
        Err(error) => {
            eprintln!("error: {error}");
            eprintln!("{USAGE}");
            return Some(2);
        }
    };
    if let Err(error) = crate::keychain::initialize_scope(profile.keychain_scope.clone()) {
        eprintln!("ThreeStrands keychain scope error: {error}");
        return Some(2);
    }
    let endpoint = endpoint_display(&profile.data_dir);
    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(error) => {
            eprintln!("error: could not start the daemon runtime: {error}");
            return Some(1);
        }
    };
    // Handlers go in before the runtime starts, so a signal during
    // startup is remembered and the wait below returns at once.
    install_signal_handlers();
    let code =
        runtime.block_on(async move { serve_forever(profile, endpoint, request.http_bind).await });
    Some(code)
}

/// Becomes the headless daemon and exits when the process was started
/// as `threestrands daemon`. `main` calls this after the help check,
/// the `profiles` listing, `token`, and the MCP helper, before Tauri.
pub fn run_daemon_if_requested() {
    let args: Vec<String> = std::env::args_os()
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect();
    if let Some(code) = run_daemon_request(&args, &default_base_data_dir()) {
        std::process::exit(code);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::mcp::{McpAccessLevel, McpActivityOutcome};
    use rmcp::{
        model::{CallToolRequestParams, CallToolResult, ContentBlock},
        service::{RoleClient, RunningService},
        ServiceExt,
    };
    use tokio::io::AsyncWriteExt as _;

    fn args(rest: &[&str]) -> Vec<String> {
        std::iter::once("threestrands")
            .chain(rest.iter().copied())
            .map(String::from)
            .collect()
    }

    #[test]
    fn only_a_leading_daemon_argument_is_a_request() {
        assert_eq!(parse_daemon_request(&args(&[])), None);
        assert_eq!(parse_daemon_request(&args(&["--profile", "Work"])), None);
        assert_eq!(parse_daemon_request(&args(&["token", "list"])), None);
        assert_eq!(parse_daemon_request(&args(&["mcp"])), None);
        assert_eq!(
            parse_daemon_request(&args(&["daemon"])),
            Some(Ok(DaemonRequest::default()))
        );
        assert_eq!(
            parse_daemon_request(&args(&["daemon", "--http", "8787"])),
            Some(Ok(DaemonRequest {
                http_bind: Some("127.0.0.1:8787".parse().unwrap())
            }))
        );
        assert_eq!(
            parse_daemon_request(&args(&["daemon", "--http=localhost:9000"])),
            Some(Ok(DaemonRequest {
                http_bind: Some("127.0.0.1:9000".parse().unwrap())
            }))
        );
        assert_eq!(
            parse_daemon_request(&args(&["daemon", "--http", "[::1]:8787"])),
            Some(Ok(DaemonRequest {
                http_bind: Some("[::1]:8787".parse().unwrap())
            }))
        );
    }

    #[test]
    fn daemon_accepts_bare_profile_flags_in_both_forms() {
        for invocation in [
            args(&["daemon", "--profile", "Work"]),
            args(&["daemon", "--profile=Work"]),
            args(&["daemon", "--profile-dir", "/tmp/p"]),
            args(&["daemon", "--profile-dir=/tmp/p"]),
            // Leading profile flags before `daemon` parse the same.
            args(&["--profile", "Work", "daemon"]),
            args(&["--profile=Work", "daemon"]),
            args(&["--profile-dir", "/tmp/p", "daemon"]),
            args(&["--profile-dir=/tmp/p", "daemon"]),
        ] {
            assert_eq!(
                parse_daemon_request(&invocation),
                Some(Ok(DaemonRequest::default())),
                "{invocation:?}"
            );
        }
    }

    #[test]
    fn daemon_rejects_unknown_flags_missing_values_and_both_profiles() {
        for invocation in [
            args(&["daemon", "--bogus"]),
            args(&["daemon", "extra"]),
            args(&["daemon", "--json"]),
            args(&["daemon", "--profile"]),
            args(&["daemon", "--profile-dir"]),
            args(&["daemon", "--profile="]),
            args(&["daemon", "--http"]),
            args(&["daemon", "--http="]),
            args(&["daemon", "--http", "0.0.0.0:8787"]),
            args(&["daemon", "--http", "80"]),
            args(&["daemon", "--http", "8787", "--http", "8788"]),
            args(&["daemon", "--profile", "A", "--profile-dir", "B"]),
            args(&["daemon", "--profile-dir", "B", "--profile", "A"]),
            args(&["--profile", "A", "daemon", "--profile-dir", "B"]),
            args(&["--profile-dir", "B", "daemon", "--profile", "A"]),
            args(&["--profile", "A", "--profile-dir", "B", "daemon"]),
            args(&["daemon", "--profile", "A", "extra"]),
        ] {
            let result = parse_daemon_request(&invocation).unwrap();
            assert!(result.is_err(), "expected error for {invocation:?}");
        }
        // Malformed leading profile flags without `daemon` pass through.
        assert_eq!(parse_daemon_request(&args(&["--profile"])), None);
        assert_eq!(
            parse_daemon_request(&args(&["--profile", "A", "--profile-dir", "B", "status"])),
            None
        );
        let conflicting =
            parse_daemon_request(&args(&["daemon", "--profile", "A", "--profile-dir", "B"]))
                .unwrap()
                .unwrap_err();
        assert!(conflicting.contains("not both"), "{conflicting}");
    }

    #[test]
    fn malformed_daemon_arguments_exit_with_code_2_and_usage() {
        let temp = crate::test_util::TempDir::named("dcli-args");
        let base = temp.path().join("base");
        let code = run_daemon_request(&args(&["daemon", "--bogus"]), &base);
        assert_eq!(code, Some(2));
        let code = run_daemon_request(&args(&["daemon", "--profile", "NoSuch"]), &base);
        assert_eq!(code, Some(2), "an unknown named profile is refused");
        assert_eq!(run_daemon_request(&args(&["profiles"]), &base), None);
    }

    #[test]
    fn no_tokens_warning_matches_the_contract_wording() {
        assert_eq!(
            NO_TOKENS_WARNING,
            "warning: no active MCP tokens exist for this profile; create one with \
             'threestrands token create --name <label>' before connecting headless"
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn unix_sigterm_sets_signalled_and_wakes_wait_for_signal() {
        SIGNALLED.store(false, Ordering::SeqCst);
        install_signal_handlers();
        let waiter = tokio::spawn(wait_for_signal());
        // SAFETY: sending SIGTERM to our own process triggers the
        // handler we just installed, which only sets SIGNALLED.
        let rc = unsafe { libc::kill(std::process::id() as libc::pid_t, libc::SIGTERM) };
        assert_eq!(rc, 0, "kill(self, SIGTERM) must succeed");
        tokio::time::timeout(std::time::Duration::from_secs(2), waiter)
            .await
            .expect("SIGTERM must wake wait_for_signal")
            .unwrap();
        assert!(SIGNALLED.load(Ordering::SeqCst));
        SIGNALLED.store(false, Ordering::SeqCst);
    }

    fn text_of(result: &CallToolResult) -> String {
        result
            .content
            .iter()
            .next()
            .map(|block| match block {
                ContentBlock::Text(text) => text.text.clone(),
                other => format!("{other:?}"),
            })
            .unwrap_or_default()
    }

    async fn call_tool(
        client: &RunningService<RoleClient, ()>,
        name: &'static str,
        arguments: serde_json::Value,
    ) -> CallToolResult {
        let object = arguments.as_object().cloned().unwrap_or_default();
        tokio::time::timeout(
            std::time::Duration::from_secs(10),
            client
                .peer()
                .call_tool(CallToolRequestParams::new(name).with_arguments(object)),
        )
        .await
        .expect("the call must answer promptly headless, not wait for a GUI approval")
        .unwrap()
    }

    /// End to end over a real Unix socket: mint a `read_only` token
    /// with the token CLI helper, start the headless runtime, connect
    /// with the bridge preamble carrying the token, read without any
    /// GUI approval, see writes refused, and shut down cleanly with
    /// the socket removed.
    #[cfg(unix)]
    #[tokio::test(flavor = "multi_thread")]
    async fn headless_daemon_serves_token_sessions_over_the_unix_socket() {
        let temp = crate::test_util::TempDir::named("dcli");
        let data_dir = temp.path().join("p");
        let profile = ActiveProfile {
            id: "dcli-test".to_string(),
            name: "Dcli Test".to_string(),
            base_data_dir: data_dir.clone(),
            data_dir: data_dir.clone(),
            keychain_scope: crate::keychain::KeychainScope::Default,
            is_default_storage: false,
            is_custom_dir: true,
        };

        let created =
            crate::token_cli::mint_token(&profile, "e2e-worker", McpAccessLevel::ReadOnly).unwrap();

        let events: Arc<dyn AppEventSink> = Arc::new(BroadcastEventSink::new());
        let runtime = CoreRuntime::start(
            profile.clone(),
            events,
            CoreRuntimeOptions {
                mode: RuntimeMode::Daemon,
                auto_start_mcp: true,
                initial_foreground: false,
            },
        )
        .unwrap();
        assert!(runtime.start_mcp_host(None).await.unwrap());
        assert!(
            !runtime.database.mcp_settings().unwrap().enabled,
            "auto-start must not rewrite the stored desktop setting"
        );

        // Seed one visible account and thread straight into the
        // runtime database, as sync would.
        runtime.database.adopt_account("you@example.com").unwrap();
        let messages = vec![crate::db::test_support::message(
            "dcli-m1",
            "e2e-t1",
            "2026-03-05T14:15:00Z",
            "headless body",
        )];
        runtime
            .database
            .upsert_thread("you@example.com", &messages)
            .unwrap();
        let thread_id = "you@example.com:e2e-t1".to_string();

        let socket_path = crate::mcp::host::socket_path_from_data_dir(&data_dir);
        assert!(socket_path.exists(), "the headless listener is bound");

        let mut stream = tokio::net::UnixStream::connect(&socket_path).await.unwrap();
        let preamble =
            crate::mcp::bridge::preamble_line_with_token("dcli-test", Some(&created.raw_token));
        stream.write_all(preamble.as_bytes()).await.unwrap();
        stream.flush().await.unwrap();
        let client = tokio::time::timeout(std::time::Duration::from_secs(10), ().serve(stream))
            .await
            .expect("the rmcp handshake must complete headless")
            .unwrap();

        let accounts = call_tool(&client, "list_accounts", serde_json::json!({})).await;
        assert_ne!(accounts.is_error, Some(true), "{}", text_of(&accounts));
        let accounts_json = serde_json::to_string(&accounts.structured_content).unwrap();
        assert!(
            accounts_json.contains("you@example.com"),
            "the token session lists the seeded account: {accounts_json}"
        );

        let threads = call_tool(
            &client,
            "list_threads",
            serde_json::json!({ "view": "inbox" }),
        )
        .await;
        assert_ne!(threads.is_error, Some(true), "{}", text_of(&threads));
        let threads_json = serde_json::to_string(&threads.structured_content).unwrap();
        assert!(
            threads_json.contains("e2e-t1"),
            "the token session lists the seeded thread: {threads_json}"
        );

        let refused = call_tool(
            &client,
            "update_threads",
            serde_json::json!({ "threadIds": [thread_id], "archive": true }),
        )
        .await;
        assert_eq!(refused.is_error, Some(true), "{}", text_of(&refused));
        assert!(
            text_of(&refused).contains("read_only"),
            "the read_only cap binds: {}",
            text_of(&refused)
        );

        // The reads audited as Ok under the token label, with no
        // approval ever enrolled and no secret in the audit rows.
        let rows = runtime.database.mcp_activity(10).unwrap();
        assert!(
            rows.iter().any(|row| row.client_name == "token:e2e-worker"
                && row.tool_name == "list_accounts"
                && row.outcome == McpActivityOutcome::Ok),
            "token reads audited by label: {rows:?}"
        );
        for row in &rows {
            let serialized = serde_json::to_string(row).unwrap();
            assert!(
                !serialized.contains(&created.raw_token),
                "audit leaked the raw token"
            );
        }

        let _ = client.cancel().await;
        runtime.shutdown().await;
        assert!(!socket_path.exists(), "shutdown removes mcp.sock");
        drop(runtime);
        assert!(crate::profiles::ProfileLock::acquire(&data_dir).is_ok());
    }
}
