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
    insert_opt_i64, insert_opt_str, read_bounded_file, read_bounded_stdin, ArgCursor, CliAction,
    CliError,
};

fn usage(message: impl Into<String>) -> CliError {
    CliError::usage(message)
}

fn require_non_empty(value: String, flag: &str) -> Result<String, CliError> {
    if value.trim().is_empty() {
        Err(usage(format!("missing value for {flag}")))
    } else {
        Ok(value)
    }
}

fn tool_call(tool: &str, args: Map<String, Value>) -> CliAction {
    CliAction::ToolCall {
        tool: tool.to_string(),
        args: Value::Object(args),
    }
}

/// `status` takes no arguments and maps to the RPC `ping`.
pub(crate) fn parse_status(args: &[String]) -> Result<CliAction, CliError> {
    if let Some(extra) = args.first() {
        return Err(usage(format!("status takes no arguments, got '{extra}'")));
    }
    Ok(CliAction::Ping)
}

/// `accounts [list]` maps to the `list_accounts` tool (its input
/// schema is empty, per `mail_read`).
pub(crate) fn parse_accounts(args: &[String]) -> Result<CliAction, CliError> {
    match args.first().map(String::as_str) {
        None => Ok(tool_call("list_accounts", Map::new())),
        Some("list") => match args.get(1) {
            None => Ok(tool_call("list_accounts", Map::new())),
            Some(extra) => Err(usage(format!(
                "accounts list takes no arguments, got '{extra}'"
            ))),
        },
        Some(only) => Err(usage(format!(
            "unknown accounts command '{only}'; expected 'list'"
        ))),
    }
}

/// `sync status|now [--catch-up]|flush [--account <A>]` maps to
/// `sync_status`, `sync_now`, and `flush_mutations` — each takes an
/// optional `accountId`, and `sync now` takes optional `catchUp`
/// (see `tools/sync.rs`).
pub(crate) fn parse_sync(args: &[String]) -> Result<CliAction, CliError> {
    let mut cursor = ArgCursor::new(args);
    let Some(subcommand) = cursor.next_arg() else {
        return Err(usage("sync requires a subcommand: status, now, or flush"));
    };
    let tool = match subcommand {
        "status" => "sync_status",
        "now" => "sync_now",
        "flush" => "flush_mutations",
        other => {
            return Err(usage(format!(
                "unknown sync command '{other}'; expected status, now, or flush"
            )));
        }
    };
    let mut account: Option<String> = None;
    let mut catch_up = false;
    while let Some(arg) = cursor.next_arg() {
        if let Some(value) = cursor.take_value(arg, "--account")? {
            account = Some(require_non_empty(value, "--account")?);
            continue;
        }
        if arg == "--catch-up" && subcommand == "now" {
            if catch_up {
                return Err(usage("duplicate flag --catch-up for sync now"));
            }
            catch_up = true;
            continue;
        }
        return Err(usage(format!(
            "unknown argument '{arg}' for sync {subcommand}"
        )));
    }
    let mut map = Map::new();
    insert_opt_str(&mut map, "accountId", account);
    if catch_up {
        map.insert("catchUp".to_string(), Value::Bool(true));
    }
    Ok(tool_call(tool, map))
}

/// `proposals list [--source all|mcp|inbox_assistants]
/// [--state pending|resolved|all] [--account <A>] [--limit <N>]
/// [--offset <N>]`, `proposals get <ID>`, `proposals cancel <ID>`,
/// and `proposals assistants [--account <A>]`, matching
/// `tools/proposals.rs` (`list_proposals`, `get_proposal`,
/// `cancel_proposal`, `list_inbox_assistants`).
pub(crate) fn parse_proposals(args: &[String]) -> Result<CliAction, CliError> {
    let mut cursor = ArgCursor::new(args);
    let Some(subcommand) = cursor.next_arg() else {
        return Err(usage(
            "proposals requires a subcommand: list, get, cancel, or assistants",
        ));
    };
    match subcommand {
        "list" => parse_proposals_list(&mut cursor),
        "get" => {
            let id = take_single_id(&mut cursor, "proposals get")?;
            let mut map = Map::new();
            map.insert("proposalId".to_string(), Value::String(id));
            Ok(tool_call("get_proposal", map))
        }
        "cancel" => {
            let id = take_single_id(&mut cursor, "proposals cancel")?;
            let mut map = Map::new();
            map.insert("proposalId".to_string(), Value::String(id));
            Ok(tool_call("cancel_proposal", map))
        }
        "assistants" => {
            let mut account: Option<String> = None;
            while let Some(arg) = cursor.next_arg() {
                if let Some(value) = cursor.take_value(arg, "--account")? {
                    account = Some(require_non_empty(value, "--account")?);
                    continue;
                }
                return Err(usage(format!(
                    "unknown argument '{arg}' for proposals assistants"
                )));
            }
            let mut map = Map::new();
            insert_opt_str(&mut map, "accountId", account);
            Ok(tool_call("list_inbox_assistants", map))
        }
        other => Err(usage(format!(
            "unknown proposals command '{other}'; expected list, get, cancel, or assistants"
        ))),
    }
}

fn parse_proposals_list(cursor: &mut ArgCursor<'_>) -> Result<CliAction, CliError> {
    let mut source: Option<String> = None;
    let mut state: Option<String> = None;
    let mut account: Option<String> = None;
    let mut limit: Option<i64> = None;
    let mut offset: Option<i64> = None;
    while let Some(arg) = cursor.next_arg() {
        if let Some(value) = cursor.take_value(arg, "--source")? {
            let value = require_non_empty(value, "--source")?;
            if !matches!(value.as_str(), "all" | "mcp" | "inbox_assistants") {
                return Err(usage(format!(
                    "invalid --source '{value}'; expected all, mcp, or inbox_assistants"
                )));
            }
            source = Some(value);
            continue;
        }
        if let Some(value) = cursor.take_value(arg, "--state")? {
            let value = require_non_empty(value, "--state")?;
            if !matches!(value.as_str(), "pending" | "resolved" | "all") {
                return Err(usage(format!(
                    "invalid --state '{value}'; expected pending, resolved, or all"
                )));
            }
            state = Some(value);
            continue;
        }
        if let Some(value) = cursor.take_value(arg, "--account")? {
            account = Some(require_non_empty(value, "--account")?);
            continue;
        }
        if let Some(value) = cursor.take_i64(arg, "--limit")? {
            if value < 0 {
                return Err(usage("--limit must not be negative"));
            }
            limit = Some(value);
            continue;
        }
        if let Some(value) = cursor.take_i64(arg, "--offset")? {
            if value < 0 {
                return Err(usage("--offset must not be negative"));
            }
            offset = Some(value);
            continue;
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
    while let Some(arg) = cursor.next_arg() {
        if arg.starts_with("--") {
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
    let Some(subcommand) = cursor.next_arg() else {
        return Err(usage("tool requires a subcommand: list, schema, or call"));
    };
    match subcommand {
        "list" => {
            if let Some(extra) = cursor.next_arg() {
                return Err(usage(format!(
                    "tool list takes no arguments, got '{extra}'"
                )));
            }
            Ok(CliAction::ListTools)
        }
        "schema" => {
            let name = take_single_name(&mut cursor, "tool schema")?;
            Ok(CliAction::ToolSchema { name })
        }
        "call" => parse_tool_call(&mut cursor),
        other => Err(usage(format!(
            "unknown tool command '{other}'; expected list, schema, or call"
        ))),
    }
}

fn take_single_name(cursor: &mut ArgCursor<'_>, command: &str) -> Result<String, CliError> {
    let mut name: Option<String> = None;
    while let Some(arg) = cursor.next_arg() {
        if arg.starts_with("--") {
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
    let mut from_stdin = false;
    while let Some(arg) = cursor.next_arg() {
        if arg == "--stdin" {
            from_stdin = true;
            continue;
        }
        if let Some(value) = cursor.take_value(arg, "--args")? {
            inline_args = Some(value);
            continue;
        }
        if let Some(value) = cursor.take_value(arg, "--args-file")? {
            args_file = Some(require_non_empty(value, "--args-file")?);
            continue;
        }
        if arg.starts_with("--") {
            return Err(usage(format!("unknown argument '{arg}' for tool call")));
        }
        if name.is_some() {
            return Err(usage("tool call takes exactly one tool name"));
        }
        name = Some(require_non_empty(arg.to_string(), "tool name")?);
    }
    let name = name.ok_or_else(|| usage("tool call requires a tool name"))?;
    let source_count = usize::from(inline_args.is_some())
        + usize::from(args_file.is_some())
        + usize::from(from_stdin);
    if source_count > 1 {
        return Err(usage("specify only one of --args, --args-file, or --stdin"));
    }
    let text = if let Some(inline) = inline_args {
        Some(inline)
    } else if let Some(path) = args_file {
        Some(read_bounded_file(&path, "--args-file")?)
    } else if from_stdin {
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
    while let Some(arg) = cursor.next_arg() {
        if let Some(value) = cursor.take_value(arg, "--topic")? {
            topics.push(require_non_empty(value, "--topic")?);
            continue;
        }
        if let Some(value) = cursor.take_value(arg, "--account")? {
            account = Some(require_non_empty(value, "--account")?);
            continue;
        }
        if let Some(value) = cursor.take_u64(arg, "--limit")? {
            limit = Some(value);
            continue;
        }
        if let Some(value) = cursor.take_u64(arg, "--timeout")? {
            timeout_secs = Some(value);
            continue;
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
        for args in [s(&[]), s(&["list"])] {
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
        usage_err(&parse_sync(&[]));
        usage_err(&parse_sync(&s(&["bogus"])));
        usage_err(&parse_sync(&s(&["status", "extra"])));
        usage_err(&parse_sync(&s(&["now", "--bogus", "x"])));
        usage_err(&parse_sync(&s(&["now", "--account"])));
        usage_err(&parse_sync(&s(&["now", "--account="])));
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
        usage_err(&parse_proposals(&[]));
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
        usage_err(&parse_tool(&[]));
        usage_err(&parse_tool(&s(&["bogus"])));
        usage_err(&parse_tool(&s(&["list", "extra"])));
        usage_err(&parse_tool(&s(&["schema"])));
        usage_err(&parse_tool(&s(&["schema", "a", "b"])));
        usage_err(&parse_tool(&s(&["call"])));
        usage_err(&parse_tool(&s(&["call", "a", "b"])));
        usage_err(&parse_tool(&s(&["call", "sync_now", "--bogus", "x"])));
        usage_err(&parse_tool(&s(&["call", "sync_now", "--args", "not json"])));
        usage_err(&parse_tool(&s(&["call", "sync_now", "--args", "[1,2]"])));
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
    }
}
