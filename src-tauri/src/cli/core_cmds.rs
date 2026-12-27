//! Parsers for the core CLI commands: `status`, `accounts`,
//! `sync`, `proposals`, `tool`, and `events`
//! (`docs/cli-and-events-design.md`).
//!
//! Each parser turns its argument slice (global options already
//! stripped, subcommand word already consumed by the router) into a
//! pure [`CliAction`] whose tool names and argument keys match the
//! MCP tool schemas exactly (`src-tauri/src/mcp/tools/{sync,
//! proposals,mail_read}.rs`): `accountId`, `proposalId`, `source`,
//! `state`, `limit`, `offset`. Malformed input is a usage
//! [`CliError`] (exit 2), never a panic.

use serde_json::{Map, Value};

use crate::cli::args::{
    insert_opt_bool, insert_opt_i64, insert_opt_str, read_bounded_file, read_bounded_stdin,
    require_non_empty, set_once, suggest_word, take_bool_flag, take_i64_flag, take_str_flag,
    take_u64_flag, ArgCursor, CliAction, CliError,
};

fn usage(message: impl Into<String>) -> CliError {
    CliError::usage(message)
}

/// Spellings of the account flag shared by the core parsers.
const ACCOUNT_FLAGS: &[&str] = &["--account", "--account-id", "-a"];

/// Whether `token` looks like a flag (as opposed to a positional,
/// including the lone `-` stdin shorthand). After `--` every token
/// is positional regardless.
fn is_flag_like(token: &str) -> bool {
    token.len() > 1 && token.starts_with('-')
}

/// Builds the usage error for an unrecognized subcommand word,
/// appending a `did you mean` suggestion when one is close.
fn unknown_subcommand(context: &str, other: &str, expected: &str, candidates: &[&str]) -> CliError {
    let suggestion = suggest_word(other, candidates)
        .map(|candidate| format!(" (did you mean '{candidate}'?)"))
        .unwrap_or_default();
    usage(format!(
        "unknown {context} command '{other}'; expected {expected}{suggestion}"
    ))
}

fn tool_call(tool: &str, args: Map<String, Value>) -> CliAction {
    CliAction::ToolCall {
        tool: tool.to_string(),
        args: Value::Object(args),
    }
}

/// `status` takes no arguments and maps to the RPC `ping`.
pub(crate) fn parse_status(args: &[String]) -> Result<CliAction, CliError> {
    let mut after_separator = false;
    for extra in args {
        if !after_separator && extra == "--" {
            after_separator = true;
            continue;
        }
        return Err(usage(format!("status takes no arguments, got '{extra}'")));
    }
    Ok(CliAction::Ping)
}

/// `accounts [list]` (or `ls`) maps to the `list_accounts` tool
/// (its input schema is empty, per `mail_read`).
pub(crate) fn parse_accounts(args: &[String]) -> Result<CliAction, CliError> {
    let mut subcommand: Option<&str> = None;
    let mut after_separator = false;
    for arg in args {
        if !after_separator && arg == "--" {
            after_separator = true;
            continue;
        }
        if !after_separator && is_flag_like(arg) {
            return Err(usage(format!("unknown flag '{arg}' for accounts")));
        }
        match subcommand {
            None => subcommand = Some(arg.as_str()),
            Some("list" | "ls") => {
                return Err(usage(format!(
                    "accounts list takes no arguments, got '{arg}'"
                )));
            }
            Some(other) => {
                return Err(unknown_subcommand(
                    "accounts",
                    other,
                    "'list' or 'ls'",
                    &["list", "ls"],
                ));
            }
        }
    }
    match subcommand {
        None | Some("list" | "ls") => Ok(tool_call("list_accounts", Map::new())),
        Some(only) => Err(unknown_subcommand(
            "accounts",
            only,
            "'list' or 'ls'",
            &["list", "ls"],
        )),
    }
}

/// `sync [status]|now [--catch-up]|flush [--account <A>]` maps to
/// `sync_status`, `sync_now`, and `flush_mutations` — each takes an
/// optional `accountId`, and `sync now` takes optional `catchUp`
/// (see `tools/sync.rs`). Bare `sync` defaults to `sync status`.
pub(crate) fn parse_sync(args: &[String]) -> Result<CliAction, CliError> {
    let mut cursor = ArgCursor::new(args);
    let mut subcommand: Option<String> = None;
    let mut account: Option<String> = None;
    let mut catch_up: Option<bool> = None;
    let mut after_separator = false;
    while let Some(arg) = cursor.next_arg() {
        if !after_separator && arg == "--" {
            after_separator = true;
            continue;
        }
        if !after_separator {
            if let Some(value) = take_str_flag(&mut cursor, arg, ACCOUNT_FLAGS)? {
                set_once(
                    &mut account,
                    require_non_empty(value, "--account")?,
                    "--account",
                )?;
                continue;
            }
            if let Some(flag) = take_bool_flag(&mut cursor, arg, &["--catch-up"])? {
                set_once(&mut catch_up, flag, "--catch-up")?;
                continue;
            }
            if is_flag_like(arg) {
                return Err(usage(format!("unknown flag '{arg}' for sync")));
            }
        }
        match &subcommand {
            None => subcommand = Some(arg.to_string()),
            Some(existing) => {
                return Err(usage(format!(
                    "unknown argument '{arg}' for sync {existing}"
                )));
            }
        }
    }
    let subcommand = subcommand.as_deref().unwrap_or("status");
    let tool = match subcommand {
        "status" => "sync_status",
        "now" => "sync_now",
        "flush" => "flush_mutations",
        other => {
            return Err(unknown_subcommand(
                "sync",
                other,
                "status, now, or flush",
                &["status", "now", "flush"],
            ));
        }
    };
    if catch_up.is_some() && subcommand != "now" {
        return Err(usage(format!(
            "unknown flag '--catch-up' for sync {subcommand}"
        )));
    }
    let mut map = Map::new();
    insert_opt_str(&mut map, "accountId", account);
    insert_opt_bool(&mut map, "catchUp", catch_up);
    Ok(tool_call(tool, map))
}

/// `proposals list [--source all|mcp|inbox_assistants]
/// [--state pending|resolved|all] [--account <A>] [--limit <N>]
/// [--offset <N>]`, `proposals get <ID>`, `proposals cancel <ID>`,
/// and `proposals assistants [--account <A>]`, matching
/// `tools/proposals.rs` (`list_proposals`, `get_proposal`,
/// `cancel_proposal`, `list_inbox_assistants`).
pub(crate) fn parse_proposals(args: &[String]) -> Result<CliAction, CliError> {
    // Bare `proposals` (or flags with no subcommand word) defaults
    // to `list`; `ls` aliases `list`.
    match args.first().map(String::as_str) {
        None => parse_proposals_list(&mut ArgCursor::new(args)),
        Some("list" | "ls") => parse_proposals_list(&mut ArgCursor::new(&args[1..])),
        Some("get") => {
            let id = take_single_id(&mut ArgCursor::new(&args[1..]), "proposals get")?;
            let mut map = Map::new();
            map.insert("proposalId".to_string(), Value::String(id));
            Ok(tool_call("get_proposal", map))
        }
        Some("cancel") => {
            let id = take_single_id(&mut ArgCursor::new(&args[1..]), "proposals cancel")?;
            let mut map = Map::new();
            map.insert("proposalId".to_string(), Value::String(id));
            Ok(tool_call("cancel_proposal", map))
        }
        Some("assistants") => parse_proposals_assistants(&mut ArgCursor::new(&args[1..])),
        Some(other) if !is_flag_like(other) && other != "--" => Err(unknown_subcommand(
            "proposals",
            other,
            "list, get, cancel, or assistants",
            &["list", "ls", "get", "cancel", "assistants"],
        )),
        Some(_) => parse_proposals_list(&mut ArgCursor::new(args)),
    }
}

fn parse_proposals_assistants(cursor: &mut ArgCursor<'_>) -> Result<CliAction, CliError> {
    let mut account: Option<String> = None;
    let mut after_separator = false;
    while let Some(arg) = cursor.next_arg() {
        if !after_separator && arg == "--" {
            after_separator = true;
            continue;
        }
        if !after_separator {
            if let Some(value) = take_str_flag(cursor, arg, ACCOUNT_FLAGS)? {
                set_once(
                    &mut account,
                    require_non_empty(value, "--account")?,
                    "--account",
                )?;
                continue;
            }
        }
        return Err(usage(format!(
            "unknown argument '{arg}' for proposals assistants"
        )));
    }
    let mut map = Map::new();
    insert_opt_str(&mut map, "accountId", account);
    Ok(tool_call("list_inbox_assistants", map))
}

fn parse_proposals_list(cursor: &mut ArgCursor<'_>) -> Result<CliAction, CliError> {
    let mut source: Option<String> = None;
    let mut state: Option<String> = None;
    let mut account: Option<String> = None;
    let mut limit: Option<i64> = None;
    let mut offset: Option<i64> = None;
    let mut after_separator = false;
    while let Some(arg) = cursor.next_arg() {
        if !after_separator && arg == "--" {
            after_separator = true;
            continue;
        }
        if !after_separator {
            if let Some(value) = take_str_flag(cursor, arg, &["--source"])? {
                let value = require_non_empty(value, "--source")?;
                if !matches!(value.as_str(), "all" | "mcp" | "inbox_assistants") {
                    return Err(usage(format!(
                        "invalid --source '{value}'; expected all, mcp, or inbox_assistants"
                    )));
                }
                set_once(&mut source, value, "--source")?;
                continue;
            }
            if let Some(value) = take_str_flag(cursor, arg, &["--state"])? {
                let value = require_non_empty(value, "--state")?;
                if !matches!(value.as_str(), "pending" | "resolved" | "all") {
                    return Err(usage(format!(
                        "invalid --state '{value}'; expected pending, resolved, or all"
                    )));
                }
                set_once(&mut state, value, "--state")?;
                continue;
            }
            if let Some(value) = take_str_flag(cursor, arg, ACCOUNT_FLAGS)? {
                set_once(
                    &mut account,
                    require_non_empty(value, "--account")?,
                    "--account",
                )?;
                continue;
            }
            if let Some(value) = take_i64_flag(cursor, arg, &["--limit", "-n"])? {
                if value < 0 {
                    return Err(usage("--limit must not be negative"));
                }
                set_once(&mut limit, value, "--limit")?;
                continue;
            }
            if let Some(value) = take_i64_flag(cursor, arg, &["--offset"])? {
                if value < 0 {
                    return Err(usage("--offset must not be negative"));
                }
                set_once(&mut offset, value, "--offset")?;
                continue;
            }
        }
        return Err(usage(format!(
            "unknown argument '{arg}' for proposals list"
        )));
    }
    let mut map = Map::new();
    insert_opt_str(&mut map, "source", source);
    insert_opt_str(&mut map, "state", state);
    insert_opt_str(&mut map, "accountId", account);
    insert_opt_i64(&mut map, "limit", limit);
    insert_opt_i64(&mut map, "offset", offset);
    Ok(tool_call("list_proposals", map))
}

/// `proposals get|cancel <ID>`: exactly one positional id, no flags.
fn take_single_id(cursor: &mut ArgCursor<'_>, command: &str) -> Result<String, CliError> {
    let mut id: Option<String> = None;
    let mut after_separator = false;
    while let Some(arg) = cursor.next_arg() {
        if !after_separator && arg == "--" {
            after_separator = true;
            continue;
        }
        if !after_separator && is_flag_like(arg) {
            return Err(usage(format!("unknown argument '{arg}' for {command}")));
        }
        if id.is_some() {
            return Err(usage(format!("{command} takes exactly one proposal id")));
        }
        id = Some(require_non_empty(arg.to_string(), "proposal id")?);
    }
    id.ok_or_else(|| usage(format!("{command} requires a proposal id")))
}

/// `tool list`, `tool schema <NAME>`, and
/// `tool call <NAME> [--args <JSON> | --args-file <PATH> | --stdin]`
/// (arguments default to `{}`).
pub(crate) fn parse_tool(args: &[String]) -> Result<CliAction, CliError> {
    let mut cursor = ArgCursor::new(args);
    let mut subcommand: Option<String> = None;
    let mut after_separator = false;
    while let Some(arg) = cursor.next_arg() {
        if !after_separator && arg == "--" {
            after_separator = true;
            continue;
        }
        if !after_separator && is_flag_like(arg) {
            return Err(usage(format!("unknown flag '{arg}' for tool")));
        }
        subcommand = Some(arg.to_string());
        break;
    }
    // Bare `tool` defaults to `list`; `ls` aliases `list`.
    match subcommand.as_deref() {
        None => Ok(CliAction::ListTools),
        Some("list" | "ls") => {
            let mut seen_separator = after_separator;
            while let Some(extra) = cursor.next_arg() {
                if !seen_separator && extra == "--" {
                    seen_separator = true;
                    continue;
                }
                return Err(usage(format!(
                    "tool list takes no arguments, got '{extra}'"
                )));
            }
            Ok(CliAction::ListTools)
        }
        Some("schema") => {
            let name = take_single_name(&mut cursor, "tool schema")?;
            Ok(CliAction::ToolSchema { name })
        }
        Some("call") => parse_tool_call(&mut cursor),
        Some(other) => Err(unknown_subcommand(
            "tool",
            other,
            "list, schema, or call",
            &["list", "ls", "schema", "call"],
        )),
    }
}

fn take_single_name(cursor: &mut ArgCursor<'_>, command: &str) -> Result<String, CliError> {
    let mut name: Option<String> = None;
    let mut after_separator = false;
    while let Some(arg) = cursor.next_arg() {
        if !after_separator && arg == "--" {
            after_separator = true;
            continue;
        }
        if !after_separator && is_flag_like(arg) {
            return Err(usage(format!("unknown argument '{arg}' for {command}")));
        }
        if name.is_some() {
            return Err(usage(format!("{command} takes exactly one tool name")));
        }
        name = Some(require_non_empty(arg.to_string(), "tool name")?);
    }
    name.ok_or_else(|| usage(format!("{command} requires a tool name")))
}

fn parse_tool_call(cursor: &mut ArgCursor<'_>) -> Result<CliAction, CliError> {
    // Collect the raw inputs first so a mutual-exclusion error is
    // reported before any file/stdin is read.
    let mut name: Option<String> = None;
    let mut inline_args: Option<String> = None;
    let mut args_file: Option<String> = None;
    let mut from_stdin: Option<bool> = None;
    let mut after_separator = false;
    while let Some(arg) = cursor.next_arg() {
        if !after_separator && arg == "--" {
            after_separator = true;
            continue;
        }
        if !after_separator {
            if let Some(flag) = take_bool_flag(cursor, arg, &["--stdin"])? {
                set_once(&mut from_stdin, flag, "--stdin")?;
                continue;
            }
            if let Some(value) = cursor.take_value(arg, "--args")? {
                set_once(&mut inline_args, value, "--args")?;
                continue;
            }
            if let Some(value) = cursor.take_value(arg, "--args-file")? {
                set_once(
                    &mut args_file,
                    require_non_empty(value, "--args-file")?,
                    "--args-file",
                )?;
                continue;
            }
            if is_flag_like(arg) {
                return Err(usage(format!("unknown argument '{arg}' for tool call")));
            }
        }
        if name.is_some() {
            return Err(usage("tool call takes exactly one tool name"));
        }
        name = Some(require_non_empty(arg.to_string(), "tool name")?);
    }
    let name = name.ok_or_else(|| usage("tool call requires a tool name"))?;
    // `--args -` is the stdin shorthand: it counts as the stdin
    // source, so it conflicts with `--args-file` and `--stdin`.
    let stdin_requested = from_stdin == Some(true);
    let args_is_stdin = inline_args.as_deref() == Some("-");
    let source_count = usize::from(inline_args.is_some() && !args_is_stdin)
        + usize::from(args_file.is_some())
        + usize::from(stdin_requested)
        + usize::from(args_is_stdin);
    if source_count > 1 {
        return Err(usage("specify only one of --args, --args-file, or --stdin"));
    }
    let text = if args_is_stdin {
        Some(read_bounded_stdin("--args")?)
    } else if let Some(inline) = inline_args {
        Some(inline)
    } else if let Some(path) = args_file {
        Some(read_bounded_file(&path, "--args-file")?)
    } else if stdin_requested {
        Some(read_bounded_stdin("--stdin")?)
    } else {
        None
    };
    let arguments = match text {
        Some(text) => parse_tool_args_text(&text)?,
        None => Map::new(),
    };
    Ok(CliAction::ToolCall {
        tool: name,
        args: Value::Object(arguments),
    })
}

/// Parses one `--args`/`--args-file`/`--stdin` payload: must be a
/// JSON object (the RPC `arguments` shape).
fn parse_tool_args_text(text: &str) -> Result<Map<String, Value>, CliError> {
    let value: Value =
        serde_json::from_str(text).map_err(|_| usage("tool arguments are not valid JSON"))?;
    match value {
        Value::Object(object) => Ok(object),
        _ => Err(usage("tool arguments must be a JSON object")),
    }
}

/// `events [--topic <T>]... [--account <A>] [--limit <N>]
/// [--timeout <SECS>]`. Topic names are passed through to the host,
/// which owns the canonical-topic check; the parser only requires
/// non-empty values.
pub(crate) fn parse_events(args: &[String]) -> Result<CliAction, CliError> {
    let mut cursor = ArgCursor::new(args);
    let mut topics: Vec<String> = Vec::new();
    let mut account: Option<String> = None;
    let mut limit: Option<u64> = None;
    let mut timeout_secs: Option<u64> = None;
    let mut after_separator = false;
    while let Some(arg) = cursor.next_arg() {
        if !after_separator && arg == "--" {
            after_separator = true;
            continue;
        }
        if !after_separator {
            if let Some(value) = cursor.take_value(arg, "--topic")? {
                topics.push(require_non_empty(value, "--topic")?);
                continue;
            }
            if let Some(value) = take_str_flag(&mut cursor, arg, ACCOUNT_FLAGS)? {
                set_once(
                    &mut account,
                    require_non_empty(value, "--account")?,
                    "--account",
                )?;
                continue;
            }
            if let Some(value) = take_u64_flag(&mut cursor, arg, &["--limit", "-n"])? {
                set_once(&mut limit, value, "--limit")?;
                continue;
            }
            if let Some(value) = take_u64_flag(&mut cursor, arg, &["--timeout"])? {
                set_once(&mut timeout_secs, value, "--timeout")?;
                continue;
            }
        }
        return Err(usage(format!("unknown argument '{arg}' for events")));
    }
    Ok(CliAction::Events {
        topics,
        account,
        limit,
        timeout_secs,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn s(items: &[&str]) -> Vec<String> {
        items.iter().map(|v| (*v).to_string()).collect()
    }

    fn call(parsed: &Result<CliAction, CliError>) -> (&str, Value) {
        match parsed {
            Ok(CliAction::ToolCall { tool, args }) => (tool.as_str(), args.clone()),
            other => panic!("expected ToolCall, got {other:?}"),
        }
    }

    fn usage_err(parsed: &Result<CliAction, CliError>) -> CliError {
        match parsed {
            Err(error) => {
                assert_eq!(error.exit_code, 2, "{}", error.message);
                assert_eq!(error.code, "bad_request");
                error.clone()
            }
            Ok(action) => panic!("expected usage error, got {action:?}"),
        }
    }

    #[test]
    fn status_maps_to_ping_only_without_arguments() {
        assert_eq!(parse_status(&[]).unwrap(), CliAction::Ping);
        usage_err(&parse_status(&s(&["extra"])));
        usage_err(&parse_status(&s(&["--bogus"])));
    }

    #[test]
    fn accounts_defaults_to_list_and_rejects_everything_else() {
        for args in [s(&[]), s(&["list"]), s(&["ls"])] {
            let parsed = parse_accounts(&args).unwrap();
            assert_eq!(call(&Ok(parsed)), ("list_accounts", json!({})));
        }
        usage_err(&parse_accounts(&s(&["bogus"])));
        usage_err(&parse_accounts(&s(&["list", "extra"])));
    }

    #[test]
    fn sync_maps_subcommands_and_account_flag() {
        assert_eq!(
            call(&parse_sync(&s(&["status"]))),
            ("sync_status", json!({}))
        );
        assert_eq!(
            call(&parse_sync(&s(&["status", "--account", "you@example.com"]))),
            ("sync_status", json!({"accountId": "you@example.com"}))
        );
        assert_eq!(
            call(&parse_sync(&s(&["now", "--account=you@example.com"]))),
            ("sync_now", json!({"accountId": "you@example.com"}))
        );
        assert_eq!(
            call(&parse_sync(&s(&["flush", "--account", "you@example.com"]))),
            ("flush_mutations", json!({"accountId": "you@example.com"}))
        );
        // Bare `sync` defaults to `sync status`.
        assert_eq!(call(&parse_sync(&[])), ("sync_status", json!({})));
        assert_eq!(
            call(&parse_sync(&s(&["--account", "you@example.com"]))),
            ("sync_status", json!({"accountId": "you@example.com"}))
        );
        usage_err(&parse_sync(&s(&["bogus"])));
        usage_err(&parse_sync(&s(&["status", "extra"])));
        usage_err(&parse_sync(&s(&["now", "--bogus", "x"])));
        usage_err(&parse_sync(&s(&["now", "--account"])));
        usage_err(&parse_sync(&s(&["now", "--account="])));
        // Account flag spellings and duplicate rejection.
        for args in [
            s(&["status", "-a", "you@example.com"]),
            s(&["status", "--account-id", "you@example.com"]),
            s(&["status", "-a=you@example.com"]),
        ] {
            assert_eq!(
                call(&parse_sync(&args)),
                ("sync_status", json!({"accountId": "you@example.com"})),
                "{args:?}"
            );
        }
        usage_err(&parse_sync(&s(&["status", "--account", "a", "-a", "b"])));
        usage_err(&parse_sync(&s(&[
            "status",
            "--account",
            "a",
            "--account-id=b",
        ])));
        // Unknown single-dash flags are flags, not positionals.
        usage_err(&parse_sync(&s(&["status", "-x"])));
        // A typo'd subcommand suggests the closest match.
        let typo = usage_err(&parse_sync(&s(&["statsu"])));
        assert!(
            typo.message.contains("did you mean 'status'?"),
            "{}",
            typo.message
        );
    }

    #[test]
    fn proposals_list_maps_every_flag_to_the_schema() {
        assert_eq!(
            call(&parse_proposals(&s(&["list"]))),
            ("list_proposals", json!({}))
        );
        assert_eq!(
            call(&parse_proposals(&s(&[
                "list",
                "--source",
                "mcp",
                "--state=all",
                "--account",
                "you@example.com",
                "--limit",
                "25",
                "--offset=5",
            ]))),
            (
                "list_proposals",
                json!({
                    "source": "mcp", "state": "all", "accountId": "you@example.com",
                    "limit": 25, "offset": 5,
                })
            )
        );
        usage_err(&parse_proposals(&s(&["list", "--source", "bogus"])));
        usage_err(&parse_proposals(&s(&["list", "--state", "bogus"])));
        usage_err(&parse_proposals(&s(&["list", "--limit", "-1"])));
        usage_err(&parse_proposals(&s(&["list", "--offset", "nope"])));
        usage_err(&parse_proposals(&s(&["list", "--bogus", "x"])));
        // `ls` aliases `list`; `-n`/`--account-id` spellings work;
        // duplicate scalar flags are refused.
        assert_eq!(
            call(&parse_proposals(&s(&[
                "ls",
                "-n",
                "5",
                "--account-id=you@example.com"
            ]))),
            (
                "list_proposals",
                json!({"accountId": "you@example.com", "limit": 5})
            )
        );
        assert_eq!(
            call(&parse_proposals(&s(&["--limit", "5"]))),
            ("list_proposals", json!({"limit": 5}))
        );
        usage_err(&parse_proposals(&s(&["list", "--limit", "1", "-n", "2"])));
        usage_err(&parse_proposals(&s(&[
            "list",
            "--source",
            "mcp",
            "--source=all",
        ])));
        usage_err(&parse_proposals(&s(&[
            "list", "--state", "all", "--state", "pending",
        ])));
        usage_err(&parse_proposals(&s(&[
            "list", "--offset", "1", "--offset", "2",
        ])));
        usage_err(&parse_proposals(&s(&["list", "--limit"])));
        usage_err(&parse_proposals(&s(&["list", "--limit", "--json"])));
        usage_err(&parse_proposals(&s(&["get", "-x"])));
        let typo = usage_err(&parse_proposals(&s(&["lst"])));
        assert!(
            typo.message.contains("did you mean 'list'?"),
            "{}",
            typo.message
        );
    }

    #[test]
    fn proposals_get_cancel_and_assistants_match_the_schema() {
        assert_eq!(
            call(&parse_proposals(&s(&["get", "p-1"]))),
            ("get_proposal", json!({"proposalId": "p-1"}))
        );
        assert_eq!(
            call(&parse_proposals(&s(&["cancel", "p-1"]))),
            ("cancel_proposal", json!({"proposalId": "p-1"}))
        );
        assert_eq!(
            call(&parse_proposals(&s(&["assistants"]))),
            ("list_inbox_assistants", json!({}))
        );
        assert_eq!(
            call(&parse_proposals(&s(&[
                "assistants",
                "--account=you@example.com"
            ]))),
            (
                "list_inbox_assistants",
                json!({"accountId": "you@example.com"})
            )
        );
        // Bare `proposals` defaults to `proposals list`.
        assert_eq!(call(&parse_proposals(&[])), ("list_proposals", json!({})));
        usage_err(&parse_proposals(&s(&["bogus"])));
        usage_err(&parse_proposals(&s(&["get"])));
        usage_err(&parse_proposals(&s(&["get", "p-1", "p-2"])));
        usage_err(&parse_proposals(&s(&["cancel", "--proposalId", "p-1"])));
    }

    #[test]
    fn tool_list_schema_and_call_map_to_actions() {
        assert_eq!(parse_tool(&s(&["list"])).unwrap(), CliAction::ListTools);
        assert_eq!(
            parse_tool(&s(&["schema", "list_accounts"])).unwrap(),
            CliAction::ToolSchema {
                name: "list_accounts".to_string()
            }
        );
        assert_eq!(
            call(&parse_tool(&s(&["call", "list_accounts"]))),
            ("list_accounts", json!({}))
        );
        assert_eq!(
            call(&parse_tool(&s(&[
                "call",
                "sync_now",
                "--args",
                "{\"catchUp\":true}"
            ]))),
            ("sync_now", json!({"catchUp": true}))
        );
        assert_eq!(
            call(&parse_tool(&s(&[
                "call",
                "sync_now",
                "--args={\"accountId\":\"a@b.c\"}"
            ]))),
            ("sync_now", json!({"accountId": "a@b.c"}))
        );
        assert_eq!(parse_tool(&[]).unwrap(), CliAction::ListTools);
        assert_eq!(parse_tool(&s(&["ls"])).unwrap(), CliAction::ListTools);
        usage_err(&parse_tool(&s(&["bogus"])));
        usage_err(&parse_tool(&s(&["list", "extra"])));
        usage_err(&parse_tool(&s(&["schema"])));
        usage_err(&parse_tool(&s(&["schema", "a", "b"])));
        usage_err(&parse_tool(&s(&["call"])));
        usage_err(&parse_tool(&s(&["call", "a", "b"])));
        usage_err(&parse_tool(&s(&["call", "sync_now", "--bogus", "x"])));
        usage_err(&parse_tool(&s(&["call", "sync_now", "--args", "not json"])));
        usage_err(&parse_tool(&s(&["call", "sync_now", "--args", "[1,2]"])));
        // Duplicate scalar flags, unknown single-dash flags, and
        // `--args -` conflicts (all refused before stdin is read).
        usage_err(&parse_tool(&s(&[
            "call", "sync_now", "--args", "{}", "--args", "{}",
        ])));
        usage_err(&parse_tool(&s(&["call", "sync_now", "-x"])));
        usage_err(&parse_tool(&s(&[
            "call", "sync_now", "--args", "-", "--stdin",
        ])));
        usage_err(&parse_tool(&s(&[
            "call",
            "sync_now",
            "--args",
            "-",
            "--args-file",
            "/tmp/x.json",
        ])));
        usage_err(&parse_tool(&s(&[
            "call",
            "sync_now",
            "--stdin",
            "--stdin=false",
        ])));
        assert_eq!(
            call(&parse_tool(&s(&["call", "sync_now", "--stdin=false"]))),
            ("sync_now", json!({}))
        );
        let typo = usage_err(&parse_tool(&s(&["lst"])));
        assert!(
            typo.message.contains("did you mean 'list'?"),
            "{}",
            typo.message
        );
    }

    #[test]
    fn tool_call_args_sources_are_mutually_exclusive_before_reading() {
        // --stdin must not be consumed here: the exclusivity error
        // has to win without touching stdin.
        usage_err(&parse_tool(&s(&[
            "call", "sync_now", "--args", "{}", "--stdin",
        ])));
        usage_err(&parse_tool(&s(&[
            "call",
            "sync_now",
            "--args-file",
            "/tmp/x.json",
            "--args",
            "{}",
        ])));
        usage_err(&parse_tool(&s(&[
            "call",
            "sync_now",
            "--args-file",
            "/tmp/x.json",
            "--stdin",
        ])));
    }

    #[test]
    fn tool_call_reads_args_from_a_bounded_file() {
        let path = std::env::temp_dir().join(format!(
            "tscli-args-{}-{}.json",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        std::fs::write(&path, "{\"accountId\":\"you@example.com\"}").unwrap();
        let parsed = parse_tool(&s(&[
            "call",
            "sync_now",
            "--args-file",
            path.to_str().unwrap(),
        ]));
        let _ = std::fs::remove_file(&path);
        assert_eq!(
            call(&parsed),
            ("sync_now", json!({"accountId": "you@example.com"}))
        );

        let missing = parse_tool(&s(&[
            "call",
            "sync_now",
            "--args-file",
            "/tmp/tscli-args-definitely-missing.json",
        ]));
        match missing {
            Err(error) => assert_eq!(error.code, "io_error", "{}", error.message),
            Ok(action) => panic!("expected io error, got {action:?}"),
        }
    }

    #[test]
    fn events_collects_repeatable_topics_and_options() {
        assert_eq!(
            parse_events(&[]).unwrap(),
            CliAction::Events {
                topics: Vec::new(),
                account: None,
                limit: None,
                timeout_secs: None,
            }
        );
        assert_eq!(
            parse_events(&s(&[
                "--topic",
                "mail.changed",
                "--topic=snooze.woke",
                "--account=you@example.com",
                "--limit",
                "3",
                "--timeout=10",
            ]))
            .unwrap(),
            CliAction::Events {
                topics: s(&["mail.changed", "snooze.woke"]),
                account: Some("you@example.com".to_string()),
                limit: Some(3),
                timeout_secs: Some(10),
            }
        );
        usage_err(&parse_events(&s(&["--limit", "-1"])));
        usage_err(&parse_events(&s(&["--timeout", "soon"])));
        usage_err(&parse_events(&s(&["--topic"])));
        usage_err(&parse_events(&s(&["--bogus", "x"])));
        usage_err(&parse_events(&s(&["positional"])));
        assert_eq!(
            parse_events(&s(&["-n", "3", "--account-id=you@example.com"])).unwrap(),
            CliAction::Events {
                topics: Vec::new(),
                account: Some("you@example.com".to_string()),
                limit: Some(3),
                timeout_secs: None,
            }
        );
        usage_err(&parse_events(&s(&["--account", "a", "-a", "b"])));
        usage_err(&parse_events(&s(&["--timeout", "1", "--timeout", "2"])));
        usage_err(&parse_events(&s(&["--limit", "1", "-n", "2"])));
        usage_err(&parse_events(&s(&["-x"])));
    }

    #[test]
    fn sync_now_supports_catch_up_and_rejects_misuse() {
        assert_eq!(
            parse_sync(&s(&["now", "--catch-up", "--account=you@example.com"])).unwrap(),
            CliAction::ToolCall {
                tool: "sync_now".to_string(),
                args: serde_json::json!({
                    "accountId": "you@example.com",
                    "catchUp": true,
                }),
            }
        );
        usage_err(&parse_sync(&s(&["now", "--catch-up", "--catch-up"])));
        usage_err(&parse_sync(&s(&["status", "--catch-up"])));
        usage_err(&parse_sync(&s(&["flush", "--catch-up"])));
        assert_eq!(
            call(&parse_sync(&s(&["now", "--catch-up=false"]))),
            ("sync_now", json!({"catchUp": false}))
        );
        assert_eq!(
            call(&parse_sync(&s(&["now", "--catch-up=true"]))),
            ("sync_now", json!({"catchUp": true}))
        );
    }
}
