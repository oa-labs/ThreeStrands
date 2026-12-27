//! First-class JSON CLI and reactive NDJSON event-stream client
//! (`docs/cli-and-events-design.md`).
//!
//! The router here owns only dispatch: global options come from
//! [`args`], core commands parse in [`core_cmds`], domain commands
//! delegate to [`mail_cmds`]/[`workspace_cmds`] (subtask `.3`), help
//! text comes from [`help`], and every action runs over the local
//! socket via [`client`] with output shaped by [`format`]. A
//! non-CLI invocation returns `None` so the desktop, daemon, token,
//! and MCP-helper entry points continue untouched.

pub(crate) mod args;
pub(crate) mod client;
pub(crate) mod core_cmds;
#[cfg(test)]
mod e2e_tests;
pub(crate) mod format;
pub(crate) mod help;
pub(crate) mod mail_cmds;
pub(crate) mod workspace_cmds;

use std::io::Write;
use std::path::Path;

use serde_json::Value;

use crate::cli::args::{
    canonical_cli_command, extract_global_options, suggest_word, CliAction, CliError,
    GlobalOptions, CLI_COMMANDS, EXIT_OK,
};

/// Brief fallback usage lines, used when the per-command help text
/// (subtask `.3`) has no entry for a command yet.
fn brief_usage(cmd: &str) -> String {
    match cmd {
        "status" => "Usage: threestrands status".to_string(),
        "accounts" => "Usage: threestrands accounts [list]".to_string(),
        "sync" => "Usage: threestrands sync <status|now|flush> [--account <ACCOUNT>]".to_string(),
        "proposals" => {
            "Usage: threestrands proposals <list|get|cancel|assistants> [...]".to_string()
        }
        "tool" => {
            "Usage: threestrands tool <list|schema <NAME>|call <NAME> [--args <JSON>|--args-file <PATH>|--stdin]>"
                .to_string()
        }
        "events" => {
            "Usage: threestrands events [--topic <TOPIC>]... [--account <ACCOUNT>] [--limit <N>] [--timeout <SECS>]"
                .to_string()
        }
        other => format!("Usage: threestrands {other} ..."),
    }
}

/// Whether one argument opens a mail composer or a calendar file,
/// mirroring the check in `launch_args` (Windows/Linux launch
/// arguments): a `mailto:` link, or an `.ics` path/`file:` URL.
#[cfg(any(target_os = "windows", target_os = "linux"))]
fn is_mailto_or_calendar_arg(arg: &str) -> bool {
    if crate::mail_links::is_mailto(arg) {
        return true;
    }
    // A one-letter scheme is a Windows drive, not a URL.
    let path = match url::Url::parse(arg) {
        Ok(url) if url.scheme() == "file" => match url.to_file_path() {
            Ok(path) => path,
            Err(()) => return false,
        },
        Ok(url) if url.scheme().len() > 1 => return false,
        _ => Path::new(arg).to_path_buf(),
    };
    crate::calendar_files::is_calendar_file(&path)
}

/// Runs `threestrands help [topic]`: prints top-level or per-command
/// help without a token or socket (exit 0). An unknown topic is a
/// usage error (exit 2) with a `did you mean` suggestion drawn from
/// the words `help::command_help` accepts.
fn run_help_command(
    rest: &[String],
    globals: &GlobalOptions,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    if rest.is_empty() {
        return print_help(out, None, "");
    }
    let topic = rest.join(" ");
    if help::command_help(Some(&topic)).is_some() {
        return print_help(out, Some(&topic), &topic);
    }
    let mut candidates: Vec<&str> = CLI_COMMANDS.to_vec();
    candidates.extend([
        "account", "draft", "task", "note", "cal", "contact", "meeting", "proposal", "event",
        "tools", "help",
    ]);
    let mut message = format!("unknown help topic '{topic}'");
    if let Some(suggestion) = suggest_word(&rest[0], &candidates) {
        message.push_str(&format!(" (did you mean '{suggestion}'?)"));
    }
    let error = CliError::usage(message);
    format::write_error(err, &error, globals);
    error.exit_code
}

/// Writes help for `topic` (per-command text when available, else
/// the brief usage line for `fallback`) and returns the exit code.
fn print_help(out: &mut dyn Write, topic: Option<&str>, fallback: &str) -> i32 {
    let rendered = match help::command_help(topic) {
        Some(text) => text.to_string(),
        None => brief_usage(topic.unwrap_or(fallback)),
    };
    let result = if rendered.ends_with('\n') {
        out.write_all(rendered.as_bytes())
    } else {
        writeln!(out, "{rendered}")
    };
    match result {
        Ok(()) => EXIT_OK,
        Err(error) if error.kind() == std::io::ErrorKind::BrokenPipe => EXIT_OK,
        Err(_) => 1,
    }
}

/// Routes one command word to its parser. `args` is everything
/// after the command word.
fn parse_command(cmd: &str, args: &[String]) -> Result<CliAction, CliError> {
    match cmd {
        "status" => core_cmds::parse_status(args),
        "accounts" => core_cmds::parse_accounts(args),
        "sync" => core_cmds::parse_sync(args),
        "proposals" => core_cmds::parse_proposals(args),
        "tool" => core_cmds::parse_tool(args),
        "events" => core_cmds::parse_events(args),
        "mail" => mail_cmds::parse_mail(args),
        "drafts" => mail_cmds::parse_drafts(args),
        "tasks" => workspace_cmds::parse_tasks(args),
        "notes" => workspace_cmds::parse_notes(args),
        "calendar" => workspace_cmds::parse_calendar(args),
        "contacts" => workspace_cmds::parse_contacts(args),
        "meetings" => workspace_cmds::parse_meetings(args),
        other => Err(CliError::usage(format!("unknown CLI command '{other}'"))),
    }
}

/// Finishes one RPC result: JSON/text output on success, a
/// structured or plain error on failure. Broken output pipes exit
/// quietly with success, like other Unix filters.
fn finish_value(
    result: Result<Value, CliError>,
    globals: &GlobalOptions,
    out: &mut dyn Write,
    err: &mut dyn Write,
    render: impl Fn(&Value) -> String,
) -> i32 {
    match result {
        Ok(data) => {
            let text = render(&data);
            match format::write_output(out, globals, &data, &text) {
                Ok(()) => EXIT_OK,
                Err(error) if error.kind() == std::io::ErrorKind::BrokenPipe => EXIT_OK,
                Err(error) => {
                    let failure =
                        CliError::runtime("io_error", format!("could not write output: {error}"));
                    format::write_error(err, &failure, globals);
                    failure.exit_code
                }
            }
        }
        Err(error) => {
            format::write_error(err, &error, globals);
            error.exit_code
        }
    }
}

/// Runs one parsed action against the client and returns its exit
/// code. `ToolSchema` resolves the named tool from `list_tools`
/// locally, as the action contract in `args` specifies.
fn execute_action(
    client: &client::CliClient,
    action: CliAction,
    globals: &GlobalOptions,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    match action {
        CliAction::Ping => finish_value(client.ping(), globals, out, err, format::render_ping_text),
        CliAction::ListTools => finish_value(
            client.list_tools(),
            globals,
            out,
            err,
            format::render_tools_text,
        ),
        CliAction::ToolSchema { name } => match client.list_tools() {
            Ok(data) => {
                let found = data
                    .get("tools")
                    .and_then(Value::as_array)
                    .and_then(|tools| {
                        tools.iter().find(|tool| {
                            tool.get("name").and_then(Value::as_str) == Some(name.as_str())
                        })
                    })
                    .cloned();
                match found {
                    Some(tool) => {
                        let text = format::render_tool_schema_text(&tool);
                        match format::write_output(out, globals, &tool, &text) {
                            Ok(()) => EXIT_OK,
                            Err(error) if error.kind() == std::io::ErrorKind::BrokenPipe => EXIT_OK,
                            Err(error) => {
                                let failure = CliError::runtime(
                                    "io_error",
                                    format!("could not write output: {error}"),
                                );
                                format::write_error(err, &failure, globals);
                                failure.exit_code
                            }
                        }
                    }
                    None => {
                        let failure =
                            CliError::runtime("not_found", format!("unknown tool: {name}"));
                        format::write_error(err, &failure, globals);
                        failure.exit_code
                    }
                }
            }
            Err(error) => {
                format::write_error(err, &error, globals);
                error.exit_code
            }
        },
        CliAction::ToolCall { tool, args } => {
            let tool_name = tool.clone();
            finish_value(client.call_tool(&tool, args), globals, out, err, |data| {
                format::render_tool_text(&tool_name, data)
            })
        }
        CliAction::Events {
            topics,
            account,
            limit,
            timeout_secs,
        } => match client.subscribe_events(
            &topics,
            account.as_deref(),
            limit,
            timeout_secs,
            globals,
            out,
        ) {
            Ok(code) => code,
            Err(error) => {
                format::write_error(err, &error, globals);
                error.exit_code
            }
        },
        CliAction::Help { topic } => {
            print_help(out, topic.as_deref(), topic.as_deref().unwrap_or_default())
        }
    }
}

/// Runs a CLI request against `base_data_dir`'s profile registry,
/// writing to `out`/`err`. `None` when the arguments are not a CLI
/// invocation (including no command at all); otherwise the exit
/// code. The token is read from the environment only.
pub(crate) fn run_cli_request(
    args: &[String],
    base_data_dir: &Path,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> Option<i32> {
    let token = client::token_from_env().ok();
    run_cli_request_with_token(args, base_data_dir, token, out, err)
}

/// [`run_cli_request`] with the already-resolved token (`None` =
/// missing/blank env token). Split out so tests can inject a minted
/// token without mutating the process environment.
fn run_cli_request_with_token(
    args: &[String],
    base_data_dir: &Path,
    token: Option<String>,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> Option<i32> {
    let (globals, rest) = match extract_global_options(args) {
        Ok(parsed) => parsed,
        Err(error) => {
            // The failure happens before the globals are complete;
            // recover just the output-mode flags so a `--json`
            // caller still gets a structured error.
            let fallback = GlobalOptions {
                json: args.iter().any(|arg| arg == "--json" || arg == "-j"),
                compact: args.iter().any(|arg| arg == "--compact"),
                help: args.iter().any(|arg| arg == "-h" || arg == "--help"),
                ..Default::default()
            };
            format::write_error(err, &error, &fallback);
            return Some(error.exit_code);
        }
    };
    if rest.is_empty() {
        // No command word: a plain launch (the `--help`/`--version`
        // forms are handled by `cli_help` before this runs).
        // `--json`/`--compact` without a command is a usage error
        // instead of silently opening the GUI.
        if globals.json || globals.compact {
            let error = CliError::usage("--json/--compact require a command");
            format::write_error(err, &error, &globals);
            return Some(error.exit_code);
        }
        return None;
    }
    let first = rest[0].clone();
    // The non-socket entry points own these invocations (they run
    // before the CLI router in `main`, but may also follow global
    // flags like `--profile Work`), as do macOS `-psn_*` bundle
    // launch arguments.
    if matches!(first.as_str(), "daemon" | "token" | "mcp" | "profiles")
        || first.starts_with("-psn_")
    {
        return None;
    }
    #[cfg(any(target_os = "windows", target_os = "linux"))]
    if rest.iter().all(|arg| is_mailto_or_calendar_arg(arg)) {
        return None;
    }
    let Some(cmd) = canonical_cli_command(&first) else {
        // Unknown word: refuse with a usage error instead of
        // silently launching the GUI.
        let mut candidates: Vec<&str> = CLI_COMMANDS.to_vec();
        candidates.extend(["daemon", "token", "mcp", "profiles", "help"]);
        let noun = if first.starts_with('-') {
            "flag"
        } else {
            "command"
        };
        let mut message = format!("unknown {noun} '{first}'");
        if let Some(suggestion) = suggest_word(&first, &candidates) {
            message.push_str(&format!(" (did you mean '{suggestion}'?)"));
        }
        message.push_str("\nRun 'threestrands --help' for usage.");
        let error = CliError::usage(message);
        format::write_error(err, &error, &globals);
        return Some(error.exit_code);
    };
    if cmd == "help" {
        return Some(run_help_command(&rest[1..], &globals, out, err));
    }
    if globals.help {
        return Some(print_help(out, Some(cmd), cmd));
    }
    let action = match parse_command(cmd, &rest[1..]) {
        Ok(action) => action,
        Err(error) => {
            format::write_error(err, &error, &globals);
            return Some(error.exit_code);
        }
    };
    if let CliAction::Help { topic } = &action {
        return Some(print_help(out, topic.as_deref(), &cmd));
    }
    let token = match token {
        Some(token) => token,
        None => {
            let error = client::missing_token_error();
            format::write_error(err, &error, &globals);
            return Some(error.exit_code);
        }
    };
    let client = match client::CliClient::from_token(base_data_dir, args, token) {
        Ok(client) => client,
        Err(error) => {
            format::write_error(err, &error, &globals);
            return Some(error.exit_code);
        }
    };
    Some(execute_action(&client, action, &globals, out, err))
}

/// Entry point called from `main` (via `lib::run_cli_if_requested`)
/// before the desktop app starts. Exits the process with the CLI
/// exit code when the invocation is a CLI command; a no-op
/// otherwise, leaving daemon/token/mcp/desktop handling untouched.
pub fn run_cli_if_requested() {
    let args: Vec<String> = std::env::args_os()
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect();
    let base_data_dir = crate::profiles::default_base_data_dir();
    let mut stdout = std::io::stdout().lock();
    let mut stderr = std::io::stderr().lock();
    if let Some(code) = run_cli_request(&args, &base_data_dir, &mut stdout, &mut stderr) {
        let _ = stdout.flush();
        let _ = stderr.flush();
        std::process::exit(code);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;
    #[cfg(unix)]
    use std::path::PathBuf;

    fn s(items: &[&str]) -> Vec<String> {
        items.iter().map(|v| (*v).to_string()).collect()
    }

    fn run(args: &[String], base: &Path, token: Option<String>) -> (Option<i32>, String, String) {
        let mut out: Vec<u8> = Vec::new();
        let mut err: Vec<u8> = Vec::new();
        let code = run_cli_request_with_token(args, base, token, &mut out, &mut err);
        (
            code,
            String::from_utf8(out).unwrap(),
            String::from_utf8(err).unwrap(),
        )
    }

    #[test]
    fn non_cli_invocations_return_none() {
        let base = Path::new("/tmp/tscli-router-none");
        for args in [
            s(&["threestrands"]),
            s(&["threestrands", "--help"]),
            s(&["threestrands", "daemon"]),
            s(&["threestrands", "token", "list"]),
            s(&["threestrands", "mcp"]),
            s(&["threestrands", "profiles"]),
            s(&["threestrands", "--profile", "Work"]),
        ] {
            let (code, out, err) = run(&args, base, None);
            assert_eq!(code, None, "{args:?}");
            assert!(out.is_empty() && err.is_empty(), "{args:?}: {out} {err}");
        }
        let (code, _, _) = run(&[], base, None);
        assert_eq!(code, None);
        // Non-socket entry points and macOS bundle arguments pass
        // through even behind global flags.
        for args in [
            s(&["threestrands", "--profile", "Work", "token", "list"]),
            s(&["threestrands", "--profile=Work", "daemon"]),
            s(&["threestrands", "-psn_0_12345"]),
        ] {
            let (code, out, err) = run(&args, base, None);
            assert_eq!(code, None, "{args:?}");
            assert!(out.is_empty() && err.is_empty(), "{args:?}: {out} {err}");
        }
    }

    #[test]
    fn unknown_commands_and_flags_exit_2_with_a_suggestion() {
        let base = Path::new("/tmp/tscli-router-unknown");
        let (code, out, err) = run(&s(&["threestrands", "statsu"]), base, None);
        assert_eq!(code, Some(2));
        assert!(out.is_empty());
        assert!(err.contains("unknown command 'statsu'"), "{err}");
        assert!(err.contains("did you mean 'status'?"), "{err}");
        assert!(err.contains("threestrands --help"), "{err}");

        let (code, _, err) = run(&s(&["threestrands", "--bogus"]), base, None);
        assert_eq!(code, Some(2));
        assert!(err.contains("unknown flag '--bogus'"), "{err}");

        // The error honors the JSON envelope (via `--json` and `-j`).
        for flag in ["--json", "-j", "--compact"] {
            let (code, out, err) = run(&s(&["threestrands", flag, "bogus"]), base, None);
            assert_eq!(code, Some(2), "{flag}: {err}");
            assert!(out.is_empty(), "{flag}");
            let parsed: Value = serde_json::from_str(&err).unwrap();
            assert_eq!(parsed["ok"], Value::Bool(false), "{flag}: {err}");
            assert_eq!(parsed["code"], "bad_request", "{flag}: {err}");
        }
    }

    #[test]
    fn json_or_compact_without_a_command_is_a_usage_error() {
        let base = Path::new("/tmp/tscli-router-empty");
        for flag in ["--json", "-j", "--compact"] {
            let (code, out, err) = run(&s(&["threestrands", flag]), base, None);
            assert_eq!(code, Some(2), "{flag}: {err}");
            assert!(out.is_empty(), "{flag}");
            assert!(err.contains("require a command"), "{flag}: {err}");
        }
        let (code, _, err) = run(&s(&["threestrands", "--json"]), base, None);
        assert_eq!(code, Some(2));
        let parsed: Value = serde_json::from_str(&err).unwrap();
        assert_eq!(parsed["code"], "bad_request", "{err}");
    }

    #[test]
    fn help_command_prints_topic_help_without_a_token() {
        let base = Path::new("/tmp/tscli-router-help-cmd");
        let (code, out, err) = run(&s(&["threestrands", "help"]), base, None);
        assert_eq!(code, Some(0), "{err}");
        assert!(out.contains("Commands:"), "{out}");
        assert!(err.is_empty(), "{err}");

        for (args, needle) in [
            (s(&["threestrands", "help", "mail"]), "mail list"),
            (s(&["threestrands", "help", "cal"]), "calendar list"),
            (s(&["threestrands", "help", "task"]), "tasks list"),
            (s(&["threestrands", "--help", "cal"]), "calendar list"),
            (s(&["threestrands", "cal", "--help"]), "calendar list"),
        ] {
            let (code, out, err) = run(&args, base, None);
            assert_eq!(code, Some(0), "{args:?}: {err}");
            assert!(out.contains(needle), "{args:?}: {out}");
            assert!(err.is_empty(), "{args:?}: {err}");
        }

        let (code, out, err) = run(&s(&["threestrands", "help", "bogus"]), base, None);
        assert_eq!(code, Some(2));
        assert!(out.is_empty());
        assert!(err.contains("unknown help topic 'bogus'"), "{err}");

        let (code, _, err) = run(&s(&["threestrands", "help", "statsu"]), base, None);
        assert_eq!(code, Some(2));
        assert!(err.contains("did you mean 'status'?"), "{err}");
    }

    #[test]
    fn help_falls_back_to_a_brief_usage_line_without_a_token() {
        let base = Path::new("/tmp/tscli-router-help");
        for args in [
            s(&["threestrands", "status", "--help"]),
            s(&["threestrands", "--help", "status"]),
            s(&["threestrands", "sync", "-h"]),
        ] {
            let (code, out, err) = run(&args, base, None);
            assert_eq!(code, Some(0), "{args:?}: {err}");
            assert!(!out.trim().is_empty(), "{args:?}: empty help");
            assert!(err.is_empty(), "{args:?}: {err}");
        }
        let (_, out, _) = run(&s(&["threestrands", "status", "--help"]), base, None);
        assert!(out.contains("status"), "{out}");
    }

    #[test]
    fn usage_errors_exit_2_in_plain_and_json_modes() {
        let base = Path::new("/tmp/tscli-router-usage");
        let (code, out, err) = run(&s(&["threestrands", "sync", "bogus"]), base, None);
        assert_eq!(code, Some(2));
        assert!(out.is_empty());
        assert!(err.starts_with("error: "), "{err}");

        let (code, out, err) = run(&s(&["threestrands", "--json", "sync", "bogus"]), base, None);
        assert_eq!(code, Some(2));
        assert!(out.is_empty());
        let parsed: Value = serde_json::from_str(&err).unwrap();
        assert_eq!(parsed["ok"], Value::Bool(false));
        assert_eq!(parsed["code"], "bad_request");

        // A global-options failure (conflicting profiles) still
        // honors --json for the error envelope.
        let (code, _, err) = run(
            &s(&[
                "threestrands",
                "--json",
                "--profile",
                "A",
                "--profile-dir",
                "/tmp/b",
                "status",
            ]),
            base,
            None,
        );
        assert_eq!(code, Some(2));
        let parsed: Value = serde_json::from_str(&err).unwrap();
        assert_eq!(parsed["code"], "bad_request", "{err}");
    }

    #[test]
    fn missing_token_is_unauthorized_after_parsing() {
        let base = Path::new("/tmp/tscli-router-token");
        let (code, out, err) = run(&s(&["threestrands", "status"]), base, None);
        assert_eq!(code, Some(1));
        assert!(out.is_empty());
        assert!(err.contains("THREESTRANDS_MCP_TOKEN"), "{err}");

        let (code, _, err) = run(&s(&["threestrands", "--json", "status"]), base, None);
        assert_eq!(code, Some(1));
        let parsed: Value = serde_json::from_str(&err).unwrap();
        assert_eq!(parsed["code"], "unauthorized");
    }

    #[cfg(unix)]
    fn short_temp_dir(prefix: &str) -> PathBuf {
        // Under /tmp (not $TMPDIR's long macOS temp path) so the
        // socket path stays well inside the sun_path limit.
        let dir = PathBuf::from(format!(
            "/tmp/{prefix}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[cfg(unix)]
    fn test_base(data_dir: &Path) -> crate::mcp::host::BaseContext {
        use std::sync::{Arc, RwLock};
        let database = Arc::new(crate::db::Database::open(&data_dir.join("test.sqlite")).unwrap());
        let root = data_dir.join("attachments");
        std::fs::create_dir_all(&root).unwrap();
        let correspondence = crate::correspondence::Correspondence {
            sending_identity: Arc::new(crate::scheduled_send::keychain_identity),
            accounts: Arc::new(tokio::sync::Mutex::new(std::collections::HashMap::new())),
            database: database.clone(),
            root,
            gate: Arc::new(tokio::sync::RwLock::new(())),
            edits: Arc::new(tokio::sync::Mutex::new(())),
            scheduling: Arc::new(tokio::sync::Mutex::new(())),
            draft_pushes: Arc::new(tokio::sync::Mutex::new(())),
            draft_events: Arc::new(|_| {}),
            draft_pull_requested: Arc::default(),
        };
        crate::mcp::host::BaseContext {
            database,
            correspondence,
            auth_config: crate::auth::AuthConfig::default(),
            recording: None,
            events: None,
            replicated_sync: None,
            settings: Arc::new(RwLock::new(crate::db::mcp::McpSettings::default())),
            approvals: Arc::new(crate::mcp::approval::ApprovalRegistry::new()),
        }
    }

    /// Starts a real `McpHost` on a short `/tmp` socket with one
    /// visible account and a minted `read_organize` token.
    #[cfg(unix)]
    fn start_test_host(
        prefix: &str,
    ) -> (
        PathBuf,
        crate::mcp::host::McpHost,
        String,
        std::sync::Arc<crate::runtime_events::BroadcastEventSink>,
    ) {
        let dir = short_temp_dir(prefix);
        let mut base = test_base(&dir);
        base.settings.write().unwrap().enabled = true;
        base.database.adopt_account("you@example.com").unwrap();
        let created = base
            .database
            .create_mcp_token(
                "cli-router",
                crate::db::mcp::McpAccessLevel::ReadOrganize,
                None,
            )
            .unwrap();
        let sink = std::sync::Arc::new(crate::runtime_events::BroadcastEventSink::new());
        base.events = Some(sink.clone());
        let socket_path = crate::mcp::host::socket_path_from_data_dir(&dir);
        let host = crate::mcp::host::McpHost::start_at(socket_path, base).unwrap();
        (dir, host, created.raw_token, sink)
    }

    /// Runs the router on a blocking thread (the client builds its
    /// own runtime) so the host's multi-thread runtime stays live.
    #[cfg(unix)]
    async fn run_via_router(
        args: Vec<String>,
        base: PathBuf,
        token: Option<String>,
    ) -> (Option<i32>, String, String) {
        tokio::task::spawn_blocking(move || run(&args, &base, token))
            .await
            .expect("router task")
    }

    #[cfg(unix)]
    #[tokio::test(flavor = "multi_thread")]
    async fn router_serves_core_commands_over_a_real_socket() {
        let (dir, host, raw_token, _sink) = start_test_host("tscli-router");
        let token = || Some(raw_token.clone());

        let (code, out, err) = run_via_router(
            s(&["threestrands", "--json", "status"]),
            dir.clone(),
            token(),
        )
        .await;
        assert_eq!(code, Some(0), "{err}");
        let ping: Value = serde_json::from_str(&out).unwrap();
        assert_eq!(ping["version"], env!("CARGO_PKG_VERSION"), "{out}");
        assert_eq!(ping["tokenLabel"], "cli-router", "{out}");
        assert!(ping["toolCount"].as_u64().unwrap_or(0) >= 50, "{out}");

        let (code, out, err) =
            run_via_router(s(&["threestrands", "accounts"]), dir.clone(), token()).await;
        assert_eq!(code, Some(0), "{err}");
        assert!(out.contains("you@example.com"), "{out}");

        let (code, out, err) = run_via_router(
            s(&[
                "threestrands",
                "--json",
                "--compact",
                "tool",
                "call",
                "list_accounts",
            ]),
            dir.clone(),
            token(),
        )
        .await;
        assert_eq!(code, Some(0), "{err}");
        assert_eq!(out.trim().lines().count(), 1, "{out}");
        let accounts: Value = serde_json::from_str(&out).unwrap();
        assert_eq!(accounts["accounts"][0]["email"], "you@example.com", "{out}");

        let (code, out, err) =
            run_via_router(s(&["threestrands", "tool", "list"]), dir.clone(), token()).await;
        assert_eq!(code, Some(0), "{err}");
        assert!(out.contains("list_accounts"), "{out}");

        let (code, out, err) = run_via_router(
            s(&["threestrands", "tool", "schema", "list_accounts"]),
            dir.clone(),
            token(),
        )
        .await;
        assert_eq!(code, Some(0), "{err}");
        assert!(out.contains("Input:"), "{out}");

        let (code, out, err) = run_via_router(
            s(&["threestrands", "--json", "tool", "schema", "no_such_tool"]),
            dir.clone(),
            token(),
        )
        .await;
        assert_eq!(code, Some(1), "{out} {err}");
        let parsed: Value = serde_json::from_str(&err).unwrap();
        assert_eq!(parsed["code"], "not_found", "{err}");

        let (code, out, err) = run_via_router(
            s(&["threestrands", "--json", "tool", "call", "no_such_tool"]),
            dir.clone(),
            token(),
        )
        .await;
        assert_eq!(code, Some(1), "{out} {err}");
        let parsed: Value = serde_json::from_str(&err).unwrap();
        assert_eq!(parsed["code"], "not_found", "{err}");

        let (code, _, err) =
            run_via_router(s(&["threestrands", "sync", "status"]), dir.clone(), token()).await;
        assert_eq!(code, Some(0), "{err}");

        let (code, out, err) = run_via_router(
            s(&["threestrands", "proposals", "list"]),
            dir.clone(),
            token(),
        )
        .await;
        assert_eq!(code, Some(0), "{err}");
        assert!(out.contains("No proposals found."), "{out}");

        // A bogus token is refused by the host and never echoed.
        let bogus = "ts_tok_bogus_router_value";
        let (code, out, err) = run_via_router(
            s(&["threestrands", "--json", "status"]),
            dir.clone(),
            Some(bogus.to_string()),
        )
        .await;
        assert_eq!(code, Some(1), "{out}");
        assert!(out.is_empty());
        assert!(!err.contains(bogus), "{err}");
        let parsed: Value = serde_json::from_str(&err).unwrap();
        assert_eq!(parsed["code"], "unauthorized", "{err}");

        host.shutdown().await;
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[tokio::test(flavor = "multi_thread")]
    async fn router_events_limit_streams_ndjson_over_a_real_socket() {
        use crate::runtime_events::AppEventSink as _;
        let (dir, host, raw_token, sink) = start_test_host("tscli-events");
        let task = tokio::task::spawn_blocking({
            let dir = dir.clone();
            move || {
                run(
                    &s(&[
                        "threestrands",
                        "--json",
                        "events",
                        "--topic",
                        "drafts.changed",
                        "--limit",
                        "1",
                        "--timeout",
                        "10",
                    ]),
                    &dir,
                    Some(raw_token),
                )
            }
        });
        // Wait until the subscription session exists, then emit.
        for _ in 0..500 {
            if host.active_session_count() >= 1 {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        sink.emit_json("drafts-changed", serde_json::Value::Null);
        let (code, out, err) = tokio::time::timeout(std::time::Duration::from_secs(15), task)
            .await
            .expect("events router must finish once the limit is reached")
            .expect("router task");
        assert_eq!(code, Some(0), "{err}");
        assert_eq!(out.trim().lines().count(), 1, "{out}");
        let event: Value = serde_json::from_str(out.trim()).unwrap();
        assert_eq!(event["type"], "drafts.changed", "{out}");

        host.shutdown().await;
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[tokio::test(flavor = "multi_thread")]
    async fn router_events_timeout_exits_124() {
        let (dir, host, raw_token, _sink) = start_test_host("tscli-timeout");
        let (code, out, err) = run_via_router(
            s(&[
                "threestrands",
                "events",
                "--topic",
                "drafts.changed",
                "--timeout",
                "1",
            ]),
            dir.clone(),
            Some(raw_token),
        )
        .await;
        assert_eq!(code, Some(124), "{out} {err}");
        assert!(out.is_empty(), "{out}");
        assert!(err.contains("timed out"), "{err}");

        host.shutdown().await;
        let _ = std::fs::remove_dir_all(&dir);
    }
}
