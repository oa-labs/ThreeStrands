//! `mail` and `drafts` CLI command parsers.
//!
//! Every parser emits a [`CliAction::ToolCall`] whose JSON argument keys
//! and types match the target MCP tool's real input struct verbatim
//! (verified against `crate::mcp::schema` and
//! `crate::mcp::tools::{mail_read, organize, drafts, send, contacts}`):
//! `list_threads`, `search_threads`, `get_thread`, `get_message`,
//! `get_attachment_text`, `list_labels`, `list_splits` (`EmptyIn`),
//! `update_threads`, `trash_threads`, `snooze_threads`,
//! `unsnooze_threads`, `get_message_trust`, `get_sender_history`,
//! `list_drafts`, `get_draft`, `create_draft`, `update_draft`,
//! `discard_draft`, `send_draft`, `get_send_status`, `cancel_send`,
//! and `list_snippets` (`EmptyIn`).
//!
//! Flags with no field in the target tool schema are refused with a
//! usage error instead of being silently dropped, so the caller never
//! believes a filter or check was applied when it was not:
//! - `mail splits --account` and `drafts snippets --account`:
//!   both tools take `EmptyIn`; visibility is already token-scoped.
//! - `drafts discard --expected-revision`: `DiscardDraftIn` is only
//!   `{draftId}`; the revision check does not exist server-side.
//! - `mail list --label`: `ListThreadsIn` has no label field; the
//!   caller must use `--view` instead.

use chrono::{Datelike, Duration, Local, NaiveDate, TimeZone};
use serde_json::{Map, Value};

use crate::cli::args::{
    default_time_zone, insert_opt_bool, insert_opt_i64, insert_opt_str, parse_local_or_rfc3339,
    require_non_empty, resolve_text_input, set_once, suggest_word, take_bool_flag, take_i64_flag,
    take_str_flag, ArgCursor, CliAction, CliError,
};

fn usage(message: impl Into<String>) -> CliError {
    CliError::usage(message)
}

fn tool_call(tool: &str, map: Map<String, Value>) -> CliAction {
    CliAction::ToolCall {
        tool: tool.to_string(),
        args: Value::Object(map),
    }
}

/// Strips the group name (`mail` / `drafts`) when it is the first
/// token, so dispatch may pass either the full argv tail including
/// the group or the post-group slice (`mod.rs` passes the latter).
/// Only the first token is examined: a value equal to the group name
/// in second position (`notes search notes`) is data, not the group.
fn strip_group<'a>(args: &'a [String], group: &str) -> &'a [String] {
    match args.first() {
        Some(first) if first == group => &args[1..],
        _ => args,
    }
}

fn unknown_flag(token: &str, context: &str) -> CliError {
    usage(format!("unknown flag for {context}: {token}"))
}

/// Builds the usage error for an unrecognized subcommand word,
/// appending a `did you mean` suggestion when one is close.
fn unknown_subcommand(group: &str, other: &str, candidates: &[&str]) -> CliError {
    let suggestion = suggest_word(other, candidates)
        .map(|candidate| format!(" (did you mean '{candidate}'?)"))
        .unwrap_or_default();
    usage(format!("unknown {group} subcommand '{other}'{suggestion}"))
}

/// Rejects negative paging values (`limit`/`offset` must be >= 0,
/// matching the core command parsers).
fn validate_limit_offset(limit: Option<i64>, offset: Option<i64>) -> Result<(), CliError> {
    if limit.is_some_and(|value| value < 0) {
        return Err(usage("--limit must be non-negative"));
    }
    if offset.is_some_and(|value| value < 0) {
        return Err(usage("--offset must be non-negative"));
    }
    Ok(())
}

fn validate_non_negative(value: Option<i64>, flag: &str) -> Result<(), CliError> {
    if value.is_some_and(|value| value < 0) {
        return Err(usage(format!("{flag} must be non-negative")));
    }
    Ok(())
}

/// Collects plain positionals (after `--` everything is positional);
/// any flag token is a usage error naming `context`.
fn collect_positionals(cursor: &mut ArgCursor<'_>, context: &str) -> Result<Vec<String>, CliError> {
    let mut out = Vec::new();
    while let Some(token) = cursor.next_arg() {
        if token == "--" {
            while let Some(rest) = cursor.next_arg() {
                out.push(rest.to_string());
            }
            break;
        }
        if token.starts_with('-') && token.len() > 1 {
            return Err(unknown_flag(token, context));
        }
        out.push(token.to_string());
    }
    Ok(out)
}

fn require_positional_count(
    positionals: &[String],
    count: usize,
    what: &str,
) -> Result<(), CliError> {
    if positionals.len() != count || positionals.iter().any(|value| value.is_empty()) {
        return Err(usage(format!(
            "expected exactly {count} {what} argument(s), got {}",
            positionals.len()
        )));
    }
    Ok(())
}

fn thread_ids_array(ids: &[String]) -> Value {
    Value::Array(ids.iter().cloned().map(Value::String).collect())
}

/// The `ListThreadsIn.view` vocabulary (`mail_read::list_threads`).
fn normalize_view(raw: &str) -> Result<String, CliError> {
    match raw {
        "inbox" | "starred" | "sent" | "snoozed" | "trash" | "today" => Ok(raw.to_string()),
        "all_mail" | "all-mail" | "allMail" | "allmail" | "all" => Ok("all_mail".to_string()),
        other => Err(usage(format!(
            "invalid view '{other}': expected inbox, starred, sent, snoozed, \
             trash, all_mail, or today"
        ))),
    }
}

/// Parses a relative snooze duration (`30m`, `2h`, `3d`) into a
/// span; the total must lie within 1 minute and 365 days.
fn parse_snooze_duration(raw: &str) -> Option<Duration> {
    let value = raw.trim().to_ascii_lowercase();
    let (digits, factor) = if let Some(digits) = value.strip_suffix('d') {
        (digits, 24 * 60)
    } else if let Some(digits) = value.strip_suffix('h') {
        (digits, 60)
    } else if let Some(digits) = value.strip_suffix('m') {
        (digits, 1)
    } else {
        return None;
    };
    if digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let amount: i64 = digits.parse().ok()?;
    let minutes = amount.checked_mul(factor)?;
    if minutes <= 0 || minutes > 365 * 24 * 60 {
        return None;
    }
    Some(Duration::minutes(minutes))
}

/// Resolves a snooze `--until` value to the RFC 3339 string
/// `snooze_threads` requires. Presets mirror the app's
/// `src/snoozeTimes.ts` labels in local time: `later` / `later-today`
/// (now + 3h), `tomorrow` (09:00), `next-week` (next Monday 09:00),
/// and `next-month` (same day next month, clamped, 09:00).
fn resolve_snooze_until(raw: &str) -> Result<String, CliError> {
    let value = raw.trim();
    let preset = value.to_ascii_lowercase().replace('_', "-");
    let now = Local::now();
    let at_nine = |date: NaiveDate| -> Result<String, CliError> {
        let naive = date
            .and_hms_opt(9, 0, 0)
            .ok_or_else(|| usage("could not build snooze preset time"))?;
        match Local.from_local_datetime(&naive) {
            chrono::LocalResult::Single(dt) | chrono::LocalResult::Ambiguous(dt, _) => {
                Ok(dt.to_rfc3339())
            }
            chrono::LocalResult::None => Err(usage(
                "snooze preset time does not exist in local time (DST gap)",
            )),
        }
    };
    match preset.as_str() {
        "later" => Ok((now + Duration::hours(3)).to_rfc3339()),
        "later-today" => {
            let target = now + Duration::hours(3);
            if target.date_naive() != now.date_naive() {
                return Err(usage(
                    "--until 'later-today' would fall tomorrow; use 'later' or 'tomorrow'",
                ));
            }
            Ok(target.to_rfc3339())
        }
        "tomorrow" => at_nine(now.date_naive() + Duration::days(1)),
        "next-week" => {
            // Mirrors snoozeTimes.ts: days until next Monday (never today).
            let js_day = now.weekday().num_days_from_sunday() as i64;
            let add = (8 - js_day) % 7;
            let add = if add == 0 { 7 } else { add };
            at_nine(now.date_naive() + Duration::days(add))
        }
        "next-month" => {
            let date = now.date_naive();
            let (year, month) = if date.month() == 12 {
                (date.year() + 1, 1)
            } else {
                (date.year(), date.month() + 1)
            };
            let (next_year, next_month) = if month == 12 {
                (year + 1, 1)
            } else {
                (year, month + 1)
            };
            let first_after = NaiveDate::from_ymd_opt(next_year, next_month, 1)
                .ok_or_else(|| usage("could not build snooze preset date"))?;
            let last_day = (first_after - Duration::days(1)).day();
            let day = date.day().min(last_day);
            let target = NaiveDate::from_ymd_opt(year, month, day)
                .ok_or_else(|| usage("could not build snooze preset date"))?;
            at_nine(target)
        }
        _ => {
            if let Ok(parsed) = chrono::DateTime::parse_from_rfc3339(value) {
                if parsed.timestamp() <= now.timestamp() {
                    return Err(usage(format!(
                        "invalid --until '{raw}': timestamp must be in the future"
                    )));
                }
                return Ok(value.to_string());
            }
            if let Some(span) = parse_snooze_duration(value) {
                return Ok((now + span).to_rfc3339());
            }
            if let Ok((text, utc)) = parse_local_or_rfc3339(value, &default_time_zone(), "--until")
            {
                if utc.timestamp() <= now.timestamp() {
                    return Err(usage(format!(
                        "invalid --until '{raw}': timestamp must be in the future"
                    )));
                }
                return Ok(text);
            }
            Err(usage(format!(
                "invalid --until '{raw}': expected a future RFC 3339 timestamp, \
                 a local datetime (YYYY-MM-DDTHH:MM), a duration like 30m/2h/3d, \
                 or a preset (later, later-today, tomorrow, next-week, next-month)"
            )))
        }
    }
}

/// `mail list` -> `list_threads` (`ListThreadsIn`).
fn mail_list(rest: &[String]) -> Result<CliAction, CliError> {
    let mut cursor = ArgCursor::new(rest);
    let mut view: Option<String> = None;
    let mut account: Option<String> = None;
    let mut split: Option<String> = None;
    let mut unread: Option<bool> = None;
    let mut starred: Option<bool> = None;
    let mut limit: Option<i64> = None;
    let mut offset: Option<i64> = None;
    let mut positionals: Vec<String> = Vec::new();
    while let Some(token) = cursor.next_arg() {
        if token == "--" {
            while let Some(extra) = cursor.next_arg() {
                positionals.push(extra.to_string());
            }
            break;
        } else if let Some(value) = take_i64_flag(&mut cursor, token, &["--limit", "-n"])? {
            set_once(&mut limit, value, "--limit")?;
        } else if let Some(value) = take_i64_flag(&mut cursor, token, &["--offset"])? {
            set_once(&mut offset, value, "--offset")?;
        } else if let Some(flag) = take_bool_flag(&mut cursor, token, &["--unread"])? {
            set_once(&mut unread, flag, "--unread")?;
        } else if let Some(flag) = take_bool_flag(&mut cursor, token, &["--starred"])? {
            set_once(&mut starred, flag, "--starred")?;
        } else if let Some(value) =
            take_str_flag(&mut cursor, token, &["--account", "--account-id", "-a"])?
        {
            set_once(
                &mut account,
                require_non_empty(value, "--account")?,
                "--account",
            )?;
        } else if let Some(value) =
            take_str_flag(&mut cursor, token, &["--split", "--split-inbox-id"])?
        {
            set_once(&mut split, require_non_empty(value, "--split")?, "--split")?;
        } else if let Some(value) = take_str_flag(&mut cursor, token, &["--view"])? {
            set_once(&mut view, normalize_view(&value)?, "--view")?;
        } else if take_str_flag(&mut cursor, token, &["--label"])?.is_some() {
            return Err(usage(
                "mail list --label is not supported (ListThreadsIn has no label field); use --view instead",
            ));
        } else if token.starts_with('-') && token.len() > 1 {
            return Err(unknown_flag(token, "mail list"));
        } else {
            positionals.push(token.to_string());
        }
    }
    if !positionals.is_empty() {
        return Err(usage("mail list takes no positional arguments"));
    }
    validate_limit_offset(limit, offset)?;
    if starred == Some(true) {
        if let Some(existing) = &view {
            if existing != "starred" {
                return Err(usage("--starred conflicts with --view"));
            }
        }
    }
    let view = view.unwrap_or_else(|| {
        if starred == Some(true) {
            "starred".to_string()
        } else {
            "inbox".to_string()
        }
    });
    let mut map = Map::new();
    // `view` is required by ListThreadsIn's serde contract.
    map.insert("view".to_string(), Value::String(view));
    insert_opt_str(&mut map, "splitInboxId", split);
    insert_opt_str(&mut map, "accountId", account);
    if unread == Some(true) {
        map.insert("unreadOnly".to_string(), Value::Bool(true));
    }
    insert_opt_i64(&mut map, "limit", limit);
    insert_opt_i64(&mut map, "offset", offset);
    Ok(tool_call("list_threads", map))
}

/// `mail search <QUERY>` -> `search_threads` (`SearchThreadsIn`).
fn mail_search(rest: &[String]) -> Result<CliAction, CliError> {
    let mut cursor = ArgCursor::new(rest);
    let mut account: Option<String> = None;
    let mut limit: Option<i64> = None;
    let mut offset: Option<i64> = None;
    let mut include_server: Option<bool> = None;
    let mut include_archived: Option<bool> = None;
    let mut words: Vec<String> = Vec::new();
    while let Some(token) = cursor.next_arg() {
        if token == "--" {
            while let Some(extra) = cursor.next_arg() {
                words.push(extra.to_string());
            }
            break;
        } else if let Some(value) = take_i64_flag(&mut cursor, token, &["--limit", "-n"])? {
            set_once(&mut limit, value, "--limit")?;
        } else if let Some(value) = take_i64_flag(&mut cursor, token, &["--offset"])? {
            set_once(&mut offset, value, "--offset")?;
        } else if let Some(flag) = take_bool_flag(&mut cursor, token, &["--include-server"])? {
            set_once(&mut include_server, flag, "--include-server")?;
        } else if let Some(flag) = take_bool_flag(&mut cursor, token, &["--include-archived"])? {
            set_once(&mut include_archived, flag, "--include-archived")?;
        } else if let Some(value) =
            take_str_flag(&mut cursor, token, &["--account", "--account-id", "-a"])?
        {
            set_once(
                &mut account,
                require_non_empty(value, "--account")?,
                "--account",
            )?;
        } else if token.starts_with('-') && token.len() > 1 {
            return Err(unknown_flag(token, "mail search"));
        } else {
            words.push(token.to_string());
        }
    }
    validate_limit_offset(limit, offset)?;
    let query = words.join(" ");
    if query.trim().is_empty() {
        return Err(usage("mail search requires a <QUERY> argument"));
    }
    let mut map = Map::new();
    map.insert("query".to_string(), Value::String(query));
    insert_opt_str(&mut map, "accountId", account);
    insert_opt_i64(&mut map, "limit", limit);
    insert_opt_i64(&mut map, "offset", offset);
    insert_opt_bool(&mut map, "includeArchived", include_archived);
    insert_opt_bool(&mut map, "includeServer", include_server);
    Ok(tool_call("search_threads", map))
}

/// `mail get <THREAD_ID>` -> `get_thread` (`GetThreadIn`).
fn mail_get(rest: &[String]) -> Result<CliAction, CliError> {
    let mut cursor = ArgCursor::new(rest);
    let mut limit: Option<i64> = None;
    let mut offset: Option<i64> = None;
    let mut thread_id_flag: Option<String> = None;
    let mut positionals: Vec<String> = Vec::new();
    while let Some(token) = cursor.next_arg() {
        if token == "--" {
            while let Some(extra) = cursor.next_arg() {
                positionals.push(extra.to_string());
            }
            break;
        } else if let Some(value) = take_i64_flag(&mut cursor, token, &["--limit", "-n"])? {
            set_once(&mut limit, value, "--limit")?;
        } else if let Some(value) = take_i64_flag(&mut cursor, token, &["--offset"])? {
            set_once(&mut offset, value, "--offset")?;
        } else if let Some(value) = take_str_flag(&mut cursor, token, &["--thread-id"])? {
            set_once(
                &mut thread_id_flag,
                require_non_empty(value, "--thread-id")?,
                "--thread-id",
            )?;
        } else if token.starts_with('-') && token.len() > 1 {
            return Err(unknown_flag(token, "mail get"));
        } else {
            positionals.push(token.to_string());
        }
    }
    validate_limit_offset(limit, offset)?;
    // One positional thread id, or --thread-id (not both when different).
    let thread_id =
        match (thread_id_flag, positionals.len()) {
            (Some(flag), 0) => flag,
            (Some(flag), 1) if flag == positionals[0] => flag,
            (Some(_), 1) => return Err(usage(
                "mail get: specify the thread id either positionally or with --thread-id, not both",
            )),
            (None, 1) => positionals[0].clone(),
            _ => return Err(usage("mail get requires exactly one <THREAD_ID> argument")),
        };
    if thread_id.is_empty() {
        return Err(usage("mail get requires exactly one <THREAD_ID> argument"));
    }
    let mut map = Map::new();
    map.insert("threadId".to_string(), Value::String(thread_id));
    insert_opt_i64(&mut map, "limit", limit);
    insert_opt_i64(&mut map, "offset", offset);
    Ok(tool_call("get_thread", map))
}

/// `mail message <MESSAGE_ID> --thread-id <THREAD_ID>` ->
/// `get_message` (`GetMessageIn` requires both ids). A second
/// positional is also read as the thread id:
/// `mail message <MESSAGE_ID> <THREAD_ID>`.
fn mail_message(rest: &[String]) -> Result<CliAction, CliError> {
    let mut cursor = ArgCursor::new(rest);
    let mut thread_id: Option<String> = None;
    let mut include_quoted: Option<bool> = None;
    let mut positionals: Vec<String> = Vec::new();
    while let Some(token) = cursor.next_arg() {
        if token == "--" {
            while let Some(extra) = cursor.next_arg() {
                positionals.push(extra.to_string());
            }
            break;
        } else if let Some(flag) = take_bool_flag(
            &mut cursor,
            token,
            &["--include-quoted", "--include-quoted-history"],
        )? {
            set_once(&mut include_quoted, flag, "--include-quoted")?;
        } else if let Some(value) = take_str_flag(&mut cursor, token, &["--thread-id"])? {
            set_once(
                &mut thread_id,
                require_non_empty(value, "--thread-id")?,
                "--thread-id",
            )?;
        } else if token.starts_with('-') && token.len() > 1 {
            return Err(unknown_flag(token, "mail message"));
        } else {
            positionals.push(token.to_string());
        }
    }
    if positionals.is_empty() || positionals.iter().any(|value| value.is_empty()) {
        return Err(usage("mail message requires a <MESSAGE_ID> argument"));
    }
    if positionals.len() > 2 {
        return Err(usage(
            "mail message takes at most <MESSAGE_ID> and <THREAD_ID>",
        ));
    }
    if positionals.len() == 2 {
        if thread_id.is_some() {
            return Err(usage(
                "mail message: specify the thread id either positionally or with --thread-id, not both",
            ));
        }
        thread_id = Some(positionals[1].clone());
    }
    let thread_id = thread_id
        .filter(|value| !value.is_empty())
        .ok_or_else(|| usage("mail message requires --thread-id <THREAD_ID>"))?;
    let mut map = Map::new();
    map.insert("threadId".to_string(), Value::String(thread_id));
    map.insert(
        "messageId".to_string(),
        Value::String(positionals[0].clone()),
    );
    insert_opt_bool(&mut map, "includeQuotedHistory", include_quoted);
    Ok(tool_call("get_message", map))
}

/// `mail attachment <MESSAGE_ID> <ATTACHMENT_ID>` ->
/// `get_attachment_text` (`GetAttachmentTextIn`).
fn mail_attachment(rest: &[String]) -> Result<CliAction, CliError> {
    let mut cursor = ArgCursor::new(rest);
    let positionals = collect_positionals(&mut cursor, "mail attachment")?;
    require_positional_count(&positionals, 2, "message and attachment id")?;
    let mut map = Map::new();
    map.insert(
        "messageId".to_string(),
        Value::String(positionals[0].clone()),
    );
    map.insert(
        "attachmentId".to_string(),
        Value::String(positionals[1].clone()),
    );
    Ok(tool_call("get_attachment_text", map))
}

/// `mail labels [--account <A>]` -> `list_labels` (`ListLabelsIn`).
fn mail_labels(rest: &[String]) -> Result<CliAction, CliError> {
    let mut cursor = ArgCursor::new(rest);
    let mut account: Option<String> = None;
    while let Some(token) = cursor.next_arg() {
        if token == "--" {
            return Err(usage("mail labels takes no positional arguments"));
        } else if let Some(value) =
            take_str_flag(&mut cursor, token, &["--account", "--account-id", "-a"])?
        {
            set_once(
                &mut account,
                require_non_empty(value, "--account")?,
                "--account",
            )?;
        } else if token.starts_with('-') && token.len() > 1 {
            return Err(unknown_flag(token, "mail labels"));
        } else {
            return Err(usage("mail labels takes no positional arguments"));
        }
    }
    let mut map = Map::new();
    insert_opt_str(&mut map, "accountId", account);
    Ok(tool_call("list_labels", map))
}

/// `mail splits` -> `list_splits` (`EmptyIn`). `--account` is
/// refused: the tool has no account field, so accepting it would
/// silently return unfiltered data.
fn mail_splits(rest: &[String]) -> Result<CliAction, CliError> {
    let mut cursor = ArgCursor::new(rest);
    while let Some(token) = cursor.next_arg() {
        if token == "--" {
            return Err(usage("mail splits takes no positional arguments"));
        } else if take_str_flag(&mut cursor, token, &["--account", "--account-id", "-a"])?.is_some()
        {
            return Err(usage(
                "mail splits does not accept --account (list_splits takes no account filter)",
            ));
        } else if token.starts_with('-') && token.len() > 1 {
            return Err(unknown_flag(token, "mail splits"));
        } else {
            return Err(usage("mail splits takes no positional arguments"));
        }
    }
    Ok(tool_call("list_splits", Map::new()))
}

fn require_thread_ids(ids: &[String], context: &str) -> Result<(), CliError> {
    if ids.is_empty() || ids.iter().any(|value| value.is_empty()) {
        return Err(usage(format!(
            "{context} requires at least one <THREAD_ID>"
        )));
    }
    Ok(())
}

/// `mail archive|unarchive|read|unread|star|unstar <THREAD_ID>...` ->
/// `update_threads` (`UpdateThreadsIn` booleans).
fn mail_update_threads(rest: &[String], sub: &str) -> Result<CliAction, CliError> {
    let mut cursor = ArgCursor::new(rest);
    let context = format!("mail {sub}");
    let ids = collect_positionals(&mut cursor, &context)?;
    require_thread_ids(&ids, &context)?;
    let (key, value) = match sub {
        "archive" => ("archive", true),
        "unarchive" => ("archive", false),
        "read" => ("read", true),
        "unread" => ("read", false),
        "star" => ("starred", true),
        "unstar" => ("starred", false),
        _ => return Err(unknown_flag(sub, "mail")),
    };
    let mut map = Map::new();
    map.insert("threadIds".to_string(), thread_ids_array(&ids));
    map.insert(key.to_string(), Value::Bool(value));
    Ok(tool_call("update_threads", map))
}

/// Collapses a single-value label flag list, refusing any repeat
/// (`UpdateThreadsIn` holds one id per side).
fn single_label(values: Vec<String>, flag: &str) -> Result<Option<String>, CliError> {
    let mut iter = values.into_iter();
    let Some(first) = iter.next() else {
        return Ok(None);
    };
    if iter.next().is_some() {
        return Err(usage(format!(
            "{flag} may be given only once (update_threads takes a single id)"
        )));
    }
    Ok(Some(first))
}

/// `mail label <THREAD_ID>... [--add <L>]... [--remove <L>]...` ->
/// `update_threads` (`addLabelId` / `removeLabelId`, single each).
fn mail_label(rest: &[String]) -> Result<CliAction, CliError> {
    let mut cursor = ArgCursor::new(rest);
    let mut ids: Vec<String> = Vec::new();
    let mut adds: Vec<String> = Vec::new();
    let mut removes: Vec<String> = Vec::new();
    while let Some(token) = cursor.next_arg() {
        if token == "--" {
            while let Some(extra) = cursor.next_arg() {
                ids.push(extra.to_string());
            }
            break;
        } else if let Some(value) = take_str_flag(
            &mut cursor,
            token,
            &["--add", "--add-label", "--add-label-id"],
        )? {
            adds.push(value);
        } else if let Some(value) = take_str_flag(
            &mut cursor,
            token,
            &["--remove", "--remove-label", "--remove-label-id"],
        )? {
            removes.push(value);
        } else if token.starts_with('-') && token.len() > 1 {
            return Err(unknown_flag(token, "mail label"));
        } else {
            ids.push(token.to_string());
        }
    }
    require_thread_ids(&ids, "mail label")?;
    let add = single_label(adds, "--add")?;
    let remove = single_label(removes, "--remove")?;
    if add.is_none() && remove.is_none() {
        return Err(usage(
            "mail label requires at least one --add <LABEL> or --remove <LABEL>",
        ));
    }
    if add.is_some() && add == remove {
        return Err(usage(
            "mail label: the same label cannot be both added and removed",
        ));
    }
    let mut map = Map::new();
    map.insert("threadIds".to_string(), thread_ids_array(&ids));
    insert_opt_str(&mut map, "addLabelId", add);
    insert_opt_str(&mut map, "removeLabelId", remove);
    Ok(tool_call("update_threads", map))
}

/// `mail trash <THREAD_ID>... [--restore]` -> `trash_threads`
/// (`TrashThreadsIn`); `--restore` emits `trashed: false`.
fn mail_trash(rest: &[String]) -> Result<CliAction, CliError> {
    let mut cursor = ArgCursor::new(rest);
    let mut restore: Option<bool> = None;
    let mut ids: Vec<String> = Vec::new();
    while let Some(token) = cursor.next_arg() {
        if token == "--" {
            while let Some(extra) = cursor.next_arg() {
                ids.push(extra.to_string());
            }
            break;
        } else if let Some(flag) = take_bool_flag(&mut cursor, token, &["--restore"])? {
            set_once(&mut restore, flag, "--restore")?;
        } else if token.starts_with('-') && token.len() > 1 {
            return Err(unknown_flag(token, "mail trash"));
        } else {
            ids.push(token.to_string());
        }
    }
    require_thread_ids(&ids, "mail trash")?;
    let mut map = Map::new();
    map.insert("threadIds".to_string(), thread_ids_array(&ids));
    if restore == Some(true) {
        map.insert("trashed".to_string(), Value::Bool(false));
    }
    Ok(tool_call("trash_threads", map))
}

/// `mail snooze <THREAD_ID>... --until <ISO_OR_PRESET>` ->
/// `snooze_threads` (`SnoozeThreadsIn`).
fn mail_snooze(rest: &[String]) -> Result<CliAction, CliError> {
    let mut cursor = ArgCursor::new(rest);
    let mut until_raw: Option<String> = None;
    let mut ids: Vec<String> = Vec::new();
    while let Some(token) = cursor.next_arg() {
        if token == "--" {
            while let Some(extra) = cursor.next_arg() {
                ids.push(extra.to_string());
            }
            break;
        } else if let Some(value) = take_str_flag(&mut cursor, token, &["--until"])? {
            set_once(&mut until_raw, value, "--until")?;
        } else if token.starts_with('-') && token.len() > 1 {
            return Err(unknown_flag(token, "mail snooze"));
        } else {
            ids.push(token.to_string());
        }
    }
    require_thread_ids(&ids, "mail snooze")?;
    let until_raw = until_raw
        .filter(|value| !value.is_empty())
        .ok_or_else(|| usage("mail snooze requires --until <ISO_OR_PRESET>"))?;
    let until = resolve_snooze_until(&until_raw)?;
    let mut map = Map::new();
    map.insert("threadIds".to_string(), thread_ids_array(&ids));
    map.insert("until".to_string(), Value::String(until));
    Ok(tool_call("snooze_threads", map))
}

/// `mail unsnooze <THREAD_ID>...` -> `unsnooze_threads`.
fn mail_unsnooze(rest: &[String]) -> Result<CliAction, CliError> {
    let mut cursor = ArgCursor::new(rest);
    let ids = collect_positionals(&mut cursor, "mail unsnooze")?;
    require_thread_ids(&ids, "mail unsnooze")?;
    let mut map = Map::new();
    map.insert("threadIds".to_string(), thread_ids_array(&ids));
    Ok(tool_call("unsnooze_threads", map))
}

/// `mail trust <MESSAGE_ID>` -> `get_message_trust`
/// (`GetMessageTrustIn` in `mcp/tools/contacts.rs`).
fn mail_trust(rest: &[String]) -> Result<CliAction, CliError> {
    let mut cursor = ArgCursor::new(rest);
    let positionals = collect_positionals(&mut cursor, "mail trust")?;
    require_positional_count(&positionals, 1, "message id")?;
    let mut map = Map::new();
    map.insert(
        "messageId".to_string(),
        Value::String(positionals[0].clone()),
    );
    Ok(tool_call("get_message_trust", map))
}

/// `mail sender-history <EMAIL> --account <A> [--limit <N>]` ->
/// `get_sender_history` (`GetSenderHistoryIn` requires both
/// `accountId` and `email`).
pub(crate) fn mail_sender_history(rest: &[String]) -> Result<CliAction, CliError> {
    sender_history_with_context(rest, "mail sender-history")
}

/// Shared parser for `mail sender-history` and `contacts sender-history`.
pub(crate) fn sender_history_with_context(
    rest: &[String],
    context: &str,
) -> Result<CliAction, CliError> {
    let mut cursor = ArgCursor::new(rest);
    let mut account: Option<String> = None;
    let mut limit: Option<i64> = None;
    let mut positionals: Vec<String> = Vec::new();
    while let Some(token) = cursor.next_arg() {
        if token == "--" {
            while let Some(extra) = cursor.next_arg() {
                positionals.push(extra.to_string());
            }
            break;
        } else if let Some(value) = take_i64_flag(&mut cursor, token, &["--limit", "-n"])? {
            set_once(&mut limit, value, "--limit")?;
        } else if let Some(value) =
            take_str_flag(&mut cursor, token, &["--account", "--account-id", "-a"])?
        {
            set_once(
                &mut account,
                require_non_empty(value, "--account")?,
                "--account",
            )?;
        } else if token.starts_with('-') && token.len() > 1 {
            return Err(unknown_flag(token, context));
        } else {
            positionals.push(token.to_string());
        }
    }
    if positionals.is_empty()
        || positionals.len() > 2
        || positionals.iter().any(|value| value.is_empty())
    {
        return Err(usage(format!(
            "{context} requires <EMAIL> and --account <ACCOUNT>"
        )));
    }
    let positional_account = positionals.get(1).cloned();
    let account = match (account, positional_account) {
        (Some(flag), Some(pos)) if flag != pos => {
            return Err(usage(format!(
                "{context}: specify the account either positionally or with --account, not both"
            )))
        }
        (Some(flag), _) => Some(flag),
        (None, pos) => pos,
    };
    validate_limit_offset(limit, None)?;
    let account = account
        .filter(|value| !value.is_empty())
        .ok_or_else(|| usage(format!("{context} requires --account <ACCOUNT>")))?;
    let mut map = Map::new();
    map.insert("accountId".to_string(), Value::String(account));
    map.insert("email".to_string(), Value::String(positionals[0].clone()));
    insert_opt_i64(&mut map, "limit", limit);
    Ok(tool_call("get_sender_history", map))
}

/// Parses `mail <subcommand> ...`. Accepts args with or without the
/// leading `mail` token (see [`strip_group`]). A bare `mail` (or a
/// leading flag) defaults to the read-only `list`; `ls` aliases it.
#[allow(dead_code)]
pub fn parse_mail(args: &[String]) -> Result<CliAction, CliError> {
    let args = strip_group(args, "mail");
    let Some((sub, rest)) = args.split_first() else {
        return mail_list(&[]);
    };
    match sub.as_str() {
        "-h" | "--help" => Ok(CliAction::Help {
            topic: Some("mail".to_string()),
        }),
        "list" | "ls" => mail_list(rest),
        "search" => mail_search(rest),
        "get" => mail_get(rest),
        "message" => mail_message(rest),
        "attachment" => mail_attachment(rest),
        "labels" => mail_labels(rest),
        "splits" => mail_splits(rest),
        "archive" | "unarchive" | "read" | "unread" | "star" | "unstar" => {
            mail_update_threads(rest, sub)
        }
        "label" => mail_label(rest),
        "trash" => mail_trash(rest),
        "snooze" => mail_snooze(rest),
        "unsnooze" => mail_unsnooze(rest),
        "trust" => mail_trust(rest),
        "sender-history" => mail_sender_history(rest),
        other if other.starts_with('-') => mail_list(args),
        other => Err(unknown_subcommand(
            "mail",
            other,
            &[
                "list",
                "ls",
                "search",
                "get",
                "message",
                "attachment",
                "labels",
                "splits",
                "archive",
                "unarchive",
                "read",
                "unread",
                "star",
                "unstar",
                "label",
                "trash",
                "snooze",
                "unsnooze",
                "trust",
                "sender-history",
            ],
        )),
    }
}

fn join_recipients(values: Vec<String>) -> Option<String> {
    let kept: Vec<String> = values
        .into_iter()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
        .collect();
    if kept.is_empty() {
        None
    } else {
        Some(kept.join(", "))
    }
}

/// `CreateDraftIn.mode` vocabulary (drafts tool validation).
fn normalize_draft_mode(raw: &str) -> Result<String, CliError> {
    match raw {
        "new" | "reply" | "forward" => Ok(raw.to_string()),
        "replyAll" | "reply-all" | "reply_all" | "replyall" => Ok("replyAll".to_string()),
        other => Err(usage(format!(
            "invalid --mode '{other}': expected new, reply, replyAll, or forward"
        ))),
    }
}

fn normalize_body_format(raw: &str) -> Result<String, CliError> {
    match raw {
        "text" | "markdown" => Ok(raw.to_string()),
        other => Err(usage(format!(
            "invalid --body-format '{other}': expected text or markdown"
        ))),
    }
}

/// Shared `drafts create` / `drafts update` fields. `to`/`cc`/`bcc`
/// are single strings in both schemas, so repeats join with `, `.
#[derive(Default)]
struct DraftEditFields {
    account: Option<String>,
    from: Option<String>,
    mode: Option<String>,
    thread_id: Option<String>,
    message_id: Option<String>,
    reply_to: Option<String>,
    to: Vec<String>,
    cc: Vec<String>,
    bcc: Vec<String>,
    subject: Option<String>,
    body_inline: Option<String>,
    body_file: Option<String>,
    body_stdin: Option<bool>,
    body_format: Option<String>,
    expected_revision: Option<i64>,
    positionals: Vec<String>,
}

fn collect_draft_fields(
    rest: &[String],
    context: &str,
    create: bool,
) -> Result<DraftEditFields, CliError> {
    let mut cursor = ArgCursor::new(rest);
    let mut fields = DraftEditFields::default();
    while let Some(token) = cursor.next_arg() {
        if token == "--" {
            while let Some(extra) = cursor.next_arg() {
                fields.positionals.push(extra.to_string());
            }
            break;
        }
        if let Some(value) = take_str_flag(&mut cursor, token, &["--to"])? {
            fields.to.push(value);
            continue;
        }
        if let Some(value) = take_str_flag(&mut cursor, token, &["--cc"])? {
            fields.cc.push(value);
            continue;
        }
        if let Some(value) = take_str_flag(&mut cursor, token, &["--bcc"])? {
            fields.bcc.push(value);
            continue;
        }
        if let Some(value) = take_str_flag(&mut cursor, token, &["--subject"])? {
            set_once(&mut fields.subject, value, "--subject")?;
            continue;
        }
        if let Some(value) = take_str_flag(&mut cursor, token, &["--body"])? {
            set_once(&mut fields.body_inline, value, "--body")?;
            continue;
        }
        if let Some(value) = take_str_flag(&mut cursor, token, &["--body-file"])? {
            set_once(&mut fields.body_file, value, "--body-file")?;
            continue;
        }
        if let Some(flag) = take_bool_flag(&mut cursor, token, &["--body-stdin"])? {
            set_once(&mut fields.body_stdin, flag, "--body-stdin")?;
            continue;
        }
        if let Some(value) = take_str_flag(&mut cursor, token, &["--body-format", "--format"])? {
            set_once(
                &mut fields.body_format,
                normalize_body_format(&value)?,
                "--body-format",
            )?;
            continue;
        }
        if !create {
            if let Some(value) =
                take_i64_flag(&mut cursor, token, &["--expected-revision", "--revision"])?
            {
                set_once(&mut fields.expected_revision, value, "--expected-revision")?;
                continue;
            }
        }
        if create {
            if let Some(value) =
                take_str_flag(&mut cursor, token, &["--account", "--account-id", "-a"])?
            {
                set_once(
                    &mut fields.account,
                    require_non_empty(value, "--account")?,
                    "--account",
                )?;
                continue;
            }
            if let Some(value) = take_str_flag(&mut cursor, token, &["--from"])? {
                set_once(&mut fields.from, value, "--from")?;
                continue;
            }
            if let Some(value) = take_str_flag(&mut cursor, token, &["--mode"])? {
                set_once(&mut fields.mode, normalize_draft_mode(&value)?, "--mode")?;
                continue;
            }
            if let Some(value) = take_str_flag(&mut cursor, token, &["--thread-id"])? {
                set_once(
                    &mut fields.thread_id,
                    require_non_empty(value, "--thread-id")?,
                    "--thread-id",
                )?;
                continue;
            }
            if let Some(value) = take_str_flag(&mut cursor, token, &["--message-id"])? {
                set_once(
                    &mut fields.message_id,
                    require_non_empty(value, "--message-id")?,
                    "--message-id",
                )?;
                continue;
            }
            if let Some(value) = take_str_flag(&mut cursor, token, &["--reply-to"])? {
                set_once(&mut fields.reply_to, value, "--reply-to")?;
                continue;
            }
        }
        if token.starts_with('-') && token.len() > 1 {
            return Err(unknown_flag(token, context));
        }
        fields.positionals.push(token.to_string());
    }
    validate_non_negative(fields.expected_revision, "--expected-revision")?;
    Ok(fields)
}

fn insert_draft_edit_fields(
    map: &mut Map<String, Value>,
    fields: DraftEditFields,
) -> Result<(), CliError> {
    insert_opt_str(map, "to", join_recipients(fields.to));
    insert_opt_str(map, "cc", join_recipients(fields.cc));
    insert_opt_str(map, "bcc", join_recipients(fields.bcc));
    insert_opt_str(map, "subject", fields.subject);
    let body = resolve_text_input(
        fields.body_inline,
        fields.body_file,
        fields.body_stdin.unwrap_or(false),
        "body",
    )?;
    insert_opt_str(map, "body", body);
    insert_opt_str(map, "bodyFormat", fields.body_format);
    Ok(())
}

/// `drafts list` -> `list_drafts` (`ListDraftsIn`).
fn drafts_list(rest: &[String]) -> Result<CliAction, CliError> {
    let mut cursor = ArgCursor::new(rest);
    let mut account: Option<String> = None;
    let mut limit: Option<i64> = None;
    let mut offset: Option<i64> = None;
    while let Some(token) = cursor.next_arg() {
        if token == "--" {
            return Err(usage("drafts list takes no positional arguments"));
        } else if let Some(value) = take_i64_flag(&mut cursor, token, &["--limit", "-n"])? {
            set_once(&mut limit, value, "--limit")?;
        } else if let Some(value) = take_i64_flag(&mut cursor, token, &["--offset"])? {
            set_once(&mut offset, value, "--offset")?;
        } else if let Some(value) =
            take_str_flag(&mut cursor, token, &["--account", "--account-id", "-a"])?
        {
            set_once(
                &mut account,
                require_non_empty(value, "--account")?,
                "--account",
            )?;
        } else if token.starts_with('-') && token.len() > 1 {
            return Err(unknown_flag(token, "drafts list"));
        } else {
            return Err(usage("drafts list takes no positional arguments"));
        }
    }
    validate_limit_offset(limit, offset)?;
    let mut map = Map::new();
    insert_opt_str(&mut map, "accountId", account);
    insert_opt_i64(&mut map, "limit", limit);
    insert_opt_i64(&mut map, "offset", offset);
    Ok(tool_call("list_drafts", map))
}

/// `drafts get <DRAFT_ID>` -> `get_draft` (`GetDraftIn`).
fn drafts_get(rest: &[String]) -> Result<CliAction, CliError> {
    let mut cursor = ArgCursor::new(rest);
    let positionals = collect_positionals(&mut cursor, "drafts get")?;
    require_positional_count(&positionals, 1, "draft id")?;
    let mut map = Map::new();
    map.insert("draftId".to_string(), Value::String(positionals[0].clone()));
    Ok(tool_call("get_draft", map))
}

/// `drafts create [...]` -> `create_draft` (`CreateDraftIn`).
/// `--reply-to <ID>` fills `threadId` when the id carries the
/// `account:provider` thread form, otherwise `messageId`; explicit
/// `--thread-id` / `--message-id` win for their slot.
fn drafts_create(rest: &[String]) -> Result<CliAction, CliError> {
    let mut fields = collect_draft_fields(rest, "drafts create", true)?;
    if !fields.positionals.is_empty() {
        return Err(usage("drafts create takes no positional arguments"));
    }
    if let Some(reply_to) = fields.reply_to.take() {
        if reply_to.is_empty() {
            return Err(usage("missing value for --reply-to"));
        }
        if reply_to.contains(':') {
            if fields.thread_id.is_some() {
                return Err(usage("--reply-to conflicts with --thread-id"));
            }
            fields.thread_id = Some(reply_to);
        } else {
            if fields.message_id.is_some() {
                return Err(usage("--reply-to conflicts with --message-id"));
            }
            fields.message_id = Some(reply_to);
        }
    }
    let mode = fields.mode.clone().unwrap_or_else(|| "new".to_string());
    if mode != "new" {
        let has_thread = fields
            .thread_id
            .as_deref()
            .is_some_and(|value| !value.is_empty());
        let has_message_and_account = fields
            .message_id
            .as_deref()
            .is_some_and(|value| !value.is_empty())
            && fields
                .account
                .as_deref()
                .is_some_and(|value| !value.is_empty());
        if !has_thread && !has_message_and_account {
            return Err(usage(format!(
                "drafts create --mode {mode} requires --thread-id, or --message-id with --account"
            )));
        }
    }
    let mut map = Map::new();
    // `mode` is required by CreateDraftIn's serde contract.
    map.insert("mode".to_string(), Value::String(mode));
    insert_opt_str(&mut map, "threadId", fields.thread_id.clone());
    insert_opt_str(&mut map, "messageId", fields.message_id.clone());
    insert_opt_str(&mut map, "accountId", fields.account.clone());
    insert_opt_str(&mut map, "from", fields.from.clone());
    insert_draft_edit_fields(&mut map, fields)?;
    Ok(tool_call("create_draft", map))
}

/// `drafts update <DRAFT_ID> --expected-revision <N> [...]` ->
/// `update_draft` (`UpdateDraftIn`).
fn drafts_update(rest: &[String]) -> Result<CliAction, CliError> {
    let fields = collect_draft_fields(rest, "drafts update", false)?;
    require_positional_count(&fields.positionals, 1, "draft id")?;
    let expected_revision = fields
        .expected_revision
        .ok_or_else(|| usage("drafts update requires --expected-revision <N>"))?;
    let draft_id = fields.positionals[0].clone();
    let mut map = Map::new();
    map.insert("draftId".to_string(), Value::String(draft_id));
    insert_opt_i64(&mut map, "expectedRevision", Some(expected_revision));
    insert_draft_edit_fields(&mut map, fields)?;
    Ok(tool_call("update_draft", map))
}

/// `drafts discard <DRAFT_ID>` -> `discard_draft`.
/// `DiscardDraftIn` is only `{draftId}`, so `--expected-revision`
/// is refused instead of silently dropped (see the module docs).
fn drafts_discard(rest: &[String]) -> Result<CliAction, CliError> {
    let mut cursor = ArgCursor::new(rest);
    let mut positionals: Vec<String> = Vec::new();
    while let Some(token) = cursor.next_arg() {
        if token == "--" {
            while let Some(extra) = cursor.next_arg() {
                positionals.push(extra.to_string());
            }
            break;
        } else if take_i64_flag(&mut cursor, token, &["--expected-revision", "--revision"])?
            .is_some()
        {
            return Err(usage(
                "drafts discard does not accept --expected-revision (discard takes no revision)",
            ));
        } else if token.starts_with('-') && token.len() > 1 {
            return Err(unknown_flag(token, "drafts discard"));
        } else {
            positionals.push(token.to_string());
        }
    }
    require_positional_count(&positionals, 1, "draft id")?;
    let mut map = Map::new();
    map.insert("draftId".to_string(), Value::String(positionals[0].clone()));
    Ok(tool_call("discard_draft", map))
}

/// Builds the `schedule` object for `send_draft`
/// (`ScheduleSelection`: `localTime`, `timeZone`, optional
/// `offsetSeconds`). Accepts a raw JSON object via `--schedule-json`
/// (validated by deserializing into the real struct), or the
/// `--schedule <LOCAL_TIME>` + `--schedule-time-zone <TZ>` parts.
fn schedule_value(
    json_raw: Option<String>,
    local_time: Option<String>,
    time_zone: Option<String>,
    offset_seconds: Option<i64>,
) -> Result<Option<Value>, CliError> {
    if let Some(raw) = json_raw {
        if local_time.is_some() || time_zone.is_some() || offset_seconds.is_some() {
            return Err(usage(
                "--schedule-json cannot be combined with --schedule/--schedule-time-zone",
            ));
        }
        let value: Value =
            serde_json::from_str(&raw).map_err(|_| usage("--schedule-json is not valid JSON"))?;
        let typed = serde_json::from_value::<crate::mcp::schema::ScheduleSelection>(value)
            .map_err(|_| {
                usage("--schedule-json must be a schedule object with localTime and timeZone")
            })?;
        let value = serde_json::to_value(&typed).map_err(|_| {
            usage("--schedule-json must be a schedule object with localTime and timeZone")
        })?;
        return Ok(Some(value));
    }
    if let Some(local_time) = local_time {
        let mut local_time = local_time.trim().to_string();
        if local_time.get(10..11) == Some(" ") {
            local_time.replace_range(10..11, "T");
        }
        if !local_time.contains('T') {
            return Err(usage(
                "--schedule expects a local time like 2030-01-01T09:00 (YYYY-MM-DDTHH:MM)",
            ));
        }
        let time_zone = match time_zone {
            Some(value) if !value.trim().is_empty() => value,
            Some(_) => return Err(usage("missing value for --schedule-time-zone")),
            None => default_time_zone(),
        };
        let mut schedule = Map::new();
        schedule.insert("localTime".to_string(), Value::String(local_time));
        schedule.insert("timeZone".to_string(), Value::String(time_zone));
        if let Some(offset) = offset_seconds {
            let offset = i32::try_from(offset)
                .map_err(|_| usage("--schedule-offset-seconds is out of range for an i32"))?;
            schedule.insert("offsetSeconds".to_string(), Value::from(offset));
        }
        return Ok(Some(Value::Object(schedule)));
    }
    if time_zone.is_some() || offset_seconds.is_some() {
        return Err(usage(
            "--schedule-time-zone/--schedule-offset-seconds require --schedule",
        ));
    }
    Ok(None)
}

/// `drafts send <DRAFT_ID> --expected-revision <N> [--stage]
/// [--reason <R>] [--archive] [--schedule ...]` -> `send_draft`
/// (`SendDraftIn`). `--stage` emits `stageForReview: true`.
fn drafts_send(rest: &[String]) -> Result<CliAction, CliError> {
    let mut cursor = ArgCursor::new(rest);
    let mut expected_revision: Option<i64> = None;
    let mut stage: Option<bool> = None;
    let mut reason: Option<String> = None;
    let mut archive: Option<bool> = None;
    let mut schedule_json: Option<String> = None;
    let mut schedule_local: Option<String> = None;
    let mut schedule_tz: Option<String> = None;
    let mut schedule_offset: Option<i64> = None;
    let mut positionals: Vec<String> = Vec::new();
    while let Some(token) = cursor.next_arg() {
        if token == "--" {
            while let Some(extra) = cursor.next_arg() {
                positionals.push(extra.to_string());
            }
            break;
        } else if let Some(value) =
            take_i64_flag(&mut cursor, token, &["--expected-revision", "--revision"])?
        {
            set_once(&mut expected_revision, value, "--expected-revision")?;
        } else if let Some(flag) = take_bool_flag(&mut cursor, token, &["--stage"])? {
            set_once(&mut stage, flag, "--stage")?;
        } else if let Some(flag) =
            take_bool_flag(&mut cursor, token, &["--archive", "--archive-on-send"])?
        {
            set_once(&mut archive, flag, "--archive")?;
        } else if let Some(value) = take_str_flag(&mut cursor, token, &["--reason"])? {
            set_once(&mut reason, value, "--reason")?;
        } else if let Some(value) = take_str_flag(&mut cursor, token, &["--schedule-json"])? {
            set_once(&mut schedule_json, value, "--schedule-json")?;
        } else if let Some(value) = take_str_flag(
            &mut cursor,
            token,
            &[
                "--schedule",
                "--schedule-local-time",
                "--schedule-at",
                "--at",
            ],
        )? {
            // Also accept --schedule=<local>@<timeZone> and a raw
            // JSON object as the value.
            let trimmed = value.trim();
            if trimmed.starts_with('{') {
                set_once(&mut schedule_json, value, "--schedule")?;
            } else if let Some((local, tz)) = trimmed.split_once('@') {
                set_once(&mut schedule_local, local.to_string(), "--schedule")?;
                set_once(&mut schedule_tz, tz.to_string(), "--schedule")?;
            } else {
                set_once(&mut schedule_local, value, "--schedule")?;
            }
        } else if let Some(value) = take_str_flag(
            &mut cursor,
            token,
            &[
                "--schedule-time-zone",
                "--schedule-timezone",
                "--schedule-tz",
                "--time-zone",
                "--timezone",
                "--tz",
            ],
        )? {
            set_once(
                &mut schedule_tz,
                require_non_empty(value, "--schedule-time-zone")?,
                "--schedule-time-zone",
            )?;
        } else if let Some(value) = take_i64_flag(
            &mut cursor,
            token,
            &["--schedule-offset-seconds", "--schedule-offset"],
        )? {
            set_once(&mut schedule_offset, value, "--schedule-offset-seconds")?;
        } else if token.starts_with('-') && token.len() > 1 {
            return Err(unknown_flag(token, "drafts send"));
        } else {
            positionals.push(token.to_string());
        }
    }
    require_positional_count(&positionals, 1, "draft id")?;
    validate_non_negative(expected_revision, "--expected-revision")?;
    let expected_revision =
        expected_revision.ok_or_else(|| usage("drafts send requires --expected-revision <N>"))?;
    let schedule = schedule_value(schedule_json, schedule_local, schedule_tz, schedule_offset)?;
    if stage == Some(false) {
        return Err(usage(
            "CLI drafts send always stages sends for review in Inbox Assistants (--stage=false is not supported)",
        ));
    }
    let mut map = Map::new();
    map.insert("draftId".to_string(), Value::String(positionals[0].clone()));
    insert_opt_i64(&mut map, "expectedRevision", Some(expected_revision));
    insert_opt_bool(&mut map, "archiveOnSend", archive);
    if let Some(schedule) = schedule {
        map.insert("schedule".to_string(), schedule);
    }
    // CLI sessions always authenticate with capability tokens (capped below send),
    // so drafts send always stages for review in Inbox Assistants.
    map.insert("stageForReview".to_string(), Value::Bool(true));
    insert_opt_str(&mut map, "reason", reason);
    Ok(tool_call("send_draft", map))
}

/// Shared `drafts status` / `drafts cancel` flag scan
/// (`GetSendStatusIn` / `CancelSendIn` carry the same two fields).
fn send_status_fields(
    rest: &[String],
    context: &str,
) -> Result<(Option<String>, Option<String>), CliError> {
    let mut cursor = ArgCursor::new(rest);
    let mut approval_id: Option<String> = None;
    let mut outbox_id: Option<String> = None;
    while let Some(token) = cursor.next_arg() {
        if token == "--" {
            return Err(usage(format!("{context} takes no positional arguments")));
        } else if let Some(value) =
            take_str_flag(&mut cursor, token, &["--approval-id", "--approval"])?
        {
            set_once(&mut approval_id, value, "--approval-id")?;
        } else if let Some(value) = take_str_flag(&mut cursor, token, &["--outbox-id", "--outbox"])?
        {
            set_once(&mut outbox_id, value, "--outbox-id")?;
        } else if token.starts_with('-') && token.len() > 1 {
            return Err(unknown_flag(token, context));
        } else {
            return Err(usage(format!("{context} takes no positional arguments")));
        }
    }
    let has_approval = approval_id
        .as_deref()
        .is_some_and(|value| !value.is_empty());
    let has_outbox = outbox_id.as_deref().is_some_and(|value| !value.is_empty());
    if !has_approval && !has_outbox {
        return Err(usage(format!(
            "{context} requires --approval-id <ID> or --outbox-id <ID>"
        )));
    }
    Ok((approval_id, outbox_id))
}

/// `drafts status [--approval-id <ID>] [--outbox-id <ID>]` ->
/// `get_send_status` (`GetSendStatusIn`).
fn drafts_status(rest: &[String]) -> Result<CliAction, CliError> {
    let (approval_id, outbox_id) = send_status_fields(rest, "drafts status")?;
    let mut map = Map::new();
    insert_opt_str(&mut map, "approvalId", approval_id);
    insert_opt_str(&mut map, "outboxId", outbox_id);
    Ok(tool_call("get_send_status", map))
}

/// `drafts cancel [--approval-id <ID>] [--outbox-id <ID>]` ->
/// `cancel_send` (`CancelSendIn`).
fn drafts_cancel(rest: &[String]) -> Result<CliAction, CliError> {
    let (approval_id, outbox_id) = send_status_fields(rest, "drafts cancel")?;
    let mut map = Map::new();
    insert_opt_str(&mut map, "approvalId", approval_id);
    insert_opt_str(&mut map, "outboxId", outbox_id);
    Ok(tool_call("cancel_send", map))
}

/// `drafts snippets` -> `list_snippets` (`EmptyIn`). `--account` is
/// refused: the tool has no account field (see module docs).
fn drafts_snippets(rest: &[String]) -> Result<CliAction, CliError> {
    let mut cursor = ArgCursor::new(rest);
    while let Some(token) = cursor.next_arg() {
        if token == "--" {
            return Err(usage("drafts snippets takes no positional arguments"));
        } else if take_str_flag(&mut cursor, token, &["--account", "--account-id", "-a"])?.is_some()
        {
            return Err(usage(
                "drafts snippets does not accept --account (list_snippets takes no account filter)",
            ));
        } else if token.starts_with('-') && token.len() > 1 {
            return Err(unknown_flag(token, "drafts snippets"));
        } else {
            return Err(usage("drafts snippets takes no positional arguments"));
        }
    }
    Ok(tool_call("list_snippets", Map::new()))
}

/// Parses `drafts <subcommand> ...`. Accepts args with or without
/// the leading `drafts` token (see [`strip_group`]). A bare
/// `drafts` (or a leading flag) defaults to `list`; `ls` aliases it.
#[allow(dead_code)]
pub fn parse_drafts(args: &[String]) -> Result<CliAction, CliError> {
    let args = strip_group(args, "drafts");
    let Some((sub, rest)) = args.split_first() else {
        return drafts_list(&[]);
    };
    match sub.as_str() {
        "-h" | "--help" => Ok(CliAction::Help {
            topic: Some("drafts".to_string()),
        }),
        "list" | "ls" => drafts_list(rest),
        "get" => drafts_get(rest),
        "create" => drafts_create(rest),
        "update" => drafts_update(rest),
        "discard" => drafts_discard(rest),
        "send" => drafts_send(rest),
        "status" => drafts_status(rest),
        "cancel" => drafts_cancel(rest),
        "snippets" => drafts_snippets(rest),
        other if other.starts_with('-') => drafts_list(args),
        other => Err(unknown_subcommand(
            "drafts",
            other,
            &[
                "list", "ls", "get", "create", "update", "discard", "send", "status", "cancel",
                "snippets",
            ],
        )),
    }
}

#[cfg(test)]
#[cfg(desktop)]
mod tests {
    use super::*;
    use crate::mcp::schema::{
        CancelSendIn, CreateDraftIn, DiscardDraftIn, EmptyIn, GetAttachmentTextIn, GetDraftIn,
        GetMessageIn, GetSendStatusIn, GetThreadIn, ListDraftsIn, ListLabelsIn, ListThreadsIn,
        SearchThreadsIn, SendDraftIn, SnoozeThreadsIn, TrashThreadsIn, UnsnoozeThreadsIn,
        UpdateDraftIn, UpdateThreadsIn,
    };
    use crate::mcp::tools::contacts::{GetMessageTrustIn, GetSenderHistoryIn};
    use std::collections::BTreeSet;

    fn s(items: &[&str]) -> Vec<String> {
        items.iter().map(|v| (*v).to_string()).collect()
    }

    fn call(action: CliAction, tool: &str) -> Value {
        match action {
            CliAction::ToolCall { tool: name, args } => {
                assert_eq!(name, tool);
                args
            }
            other => panic!("expected ToolCall {tool}, got {other:?}"),
        }
    }

    fn assert_usage(result: Result<CliAction, CliError>) {
        let err = result.expect_err("expected usage error");
        assert_eq!(err.exit_code, 2, "{err:?}");
    }

    fn assert_keys(args: &Value, expected: &[&str]) {
        let obj = args.as_object().expect("args object");
        let actual: BTreeSet<&str> = obj.keys().map(String::as_str).collect();
        let wanted: BTreeSet<&str> = expected.iter().copied().collect();
        assert_eq!(actual, wanted, "args: {args}");
    }

    #[test]
    fn mail_list_defaults_and_matches_schema() {
        let args = call(parse_mail(&s(&["list"])).unwrap(), "list_threads");
        let parsed: ListThreadsIn = serde_json::from_value(args.clone()).unwrap();
        assert_eq!(parsed.view, "inbox");
        assert_eq!(parsed.account_id, None);
        assert_keys(&args, &["view"]);

        let args = call(
            parse_mail(&s(&[
                "mail",
                "list",
                "--view=all-mail",
                "--account",
                "a@x.io",
                "--split",
                "split-1",
                "--unread",
                "--limit",
                "10",
                "--offset=5",
            ]))
            .unwrap(),
            "list_threads",
        );
        let parsed: ListThreadsIn = serde_json::from_value(args.clone()).unwrap();
        assert_eq!(parsed.view, "all_mail");
        assert_eq!(parsed.split_inbox_id.as_deref(), Some("split-1"));
        assert_eq!(parsed.account_id.as_deref(), Some("a@x.io"));
        assert_eq!(parsed.unread_only, Some(true));
        assert_eq!(parsed.limit, Some(10));
        assert_eq!(parsed.offset, Some(5));
        assert_keys(
            &args,
            &[
                "view",
                "splitInboxId",
                "accountId",
                "unreadOnly",
                "limit",
                "offset",
            ],
        );
    }

    #[test]
    fn mail_list_starred_label_and_errors() {
        let args = call(
            parse_mail(&s(&["list", "--starred"])).unwrap(),
            "list_threads",
        );
        let parsed: ListThreadsIn = serde_json::from_value(args).unwrap();
        assert_eq!(parsed.view, "starred");

        // --label is refused: ListThreadsIn has no label field.
        let err = parse_mail(&s(&["list", "--label", "sent"])).expect_err("label refused");
        assert_eq!(err.exit_code, 2);
        assert!(err.message.contains("--view"), "{err:?}");
        assert_usage(parse_mail(&s(&["list", "--label", "inbox"])));

        assert_usage(parse_mail(&s(&["list", "--view", "bogus"])));
        assert_usage(parse_mail(&s(&["list", "--label", "Work"])));
        assert_usage(parse_mail(&s(&["list", "--limit", "nope"])));
        assert_usage(parse_mail(&s(&["list", "--bogus"])));
        assert_usage(parse_mail(&s(&["list", "extra"])));
        assert_usage(parse_mail(&s(&["list", "--starred", "--view", "inbox"])));
        assert_usage(parse_mail(&s(&["list", "--view"])));
    }

    #[test]
    fn mail_search_matches_schema() {
        let args = call(
            parse_mail(&s(&[
                "search",
                "from:ana",
                "subject:hi",
                "--account",
                "a@x.io",
                "--limit",
                "3",
                "--include-server",
            ]))
            .unwrap(),
            "search_threads",
        );
        let parsed: SearchThreadsIn = serde_json::from_value(args.clone()).unwrap();
        assert_eq!(parsed.query, "from:ana subject:hi");
        assert_eq!(parsed.account_id.as_deref(), Some("a@x.io"));
        assert_eq!(parsed.limit, Some(3));
        assert_eq!(parsed.include_server, Some(true));
        assert_keys(&args, &["query", "accountId", "limit", "includeServer"]);

        assert_usage(parse_mail(&s(&["search"])));
        assert_usage(parse_mail(&s(&["search", "--offset", "x", "q"])));
        assert_usage(parse_mail(&s(&["search", "q", "--nope"])));
    }

    #[test]
    fn mail_get_message_attachment_match_schema() {
        let args = call(
            parse_mail(&s(&["get", "a@x.io:t1", "--limit", "2"])).unwrap(),
            "get_thread",
        );
        let parsed: GetThreadIn = serde_json::from_value(args.clone()).unwrap();
        assert_eq!(parsed.thread_id, "a@x.io:t1");
        assert_eq!(parsed.limit, Some(2));
        assert_keys(&args, &["threadId", "limit"]);
        assert_usage(parse_mail(&s(&["get"])));
        assert_usage(parse_mail(&s(&["get", "t1", "t2"])));

        let args = call(
            parse_mail(&s(&[
                "message",
                "m1",
                "--thread-id",
                "a@x.io:t1",
                "--include-quoted",
            ]))
            .unwrap(),
            "get_message",
        );
        let parsed: GetMessageIn = serde_json::from_value(args.clone()).unwrap();
        assert_eq!(parsed.message_id, "m1");
        assert_eq!(parsed.thread_id, "a@x.io:t1");
        assert_eq!(parsed.include_quoted_history, Some(true));
        assert_keys(&args, &["threadId", "messageId", "includeQuotedHistory"]);

        let args = call(
            parse_mail(&s(&["message", "m1", "a@x.io:t1"])).unwrap(),
            "get_message",
        );
        let parsed: GetMessageIn = serde_json::from_value(args).unwrap();
        assert_eq!(parsed.thread_id, "a@x.io:t1");

        assert_usage(parse_mail(&s(&["message", "m1"])));
        assert_usage(parse_mail(&s(&["message"])));

        let args = call(
            parse_mail(&s(&["attachment", "m1", "att-1"])).unwrap(),
            "get_attachment_text",
        );
        let parsed: GetAttachmentTextIn = serde_json::from_value(args.clone()).unwrap();
        assert_eq!(parsed.message_id, "m1");
        assert_eq!(parsed.attachment_id, "att-1");
        assert_keys(&args, &["messageId", "attachmentId"]);
        assert_usage(parse_mail(&s(&["attachment", "m1"])));
    }

    #[test]
    fn mail_labels_splits_trust_sender_history_match_schema() {
        let args = call(
            parse_mail(&s(&["labels", "--account", "a@x.io"])).unwrap(),
            "list_labels",
        );
        let parsed: ListLabelsIn = serde_json::from_value(args.clone()).unwrap();
        assert_eq!(parsed.account_id.as_deref(), Some("a@x.io"));
        assert_keys(&args, &["accountId"]);

        // list_splits is EmptyIn: --account is refused, not ignored.
        let args = call(parse_mail(&s(&["splits"])).unwrap(), "list_splits");
        let _: EmptyIn = serde_json::from_value(args.clone()).unwrap();
        assert_keys(&args, &[]);
        assert_usage(parse_mail(&s(&["splits", "--account", "a@x.io"])));

        let args = call(
            parse_mail(&s(&["trust", "m1"])).unwrap(),
            "get_message_trust",
        );
        let parsed: GetMessageTrustIn = serde_json::from_value(args.clone()).unwrap();
        assert_eq!(parsed.message_id, "m1");
        assert_keys(&args, &["messageId"]);
        assert_usage(parse_mail(&s(&["trust"])));

        let args = call(
            parse_mail(&s(&[
                "sender-history",
                "ana@x.io",
                "--account",
                "a@x.io",
                "--limit",
                "4",
            ]))
            .unwrap(),
            "get_sender_history",
        );
        let parsed: GetSenderHistoryIn = serde_json::from_value(args.clone()).unwrap();
        assert_eq!(parsed.account_id, "a@x.io");
        assert_eq!(parsed.email, "ana@x.io");
        assert_eq!(parsed.limit, Some(4));
        assert_usage(parse_mail(&s(&["sender-history", "ana@x.io"])));
    }

    #[test]
    fn mail_organize_commands_match_schema() {
        for (sub, key, value) in [
            ("archive", "archive", true),
            ("unarchive", "archive", false),
            ("read", "read", true),
            ("unread", "read", false),
            ("star", "starred", true),
            ("unstar", "starred", false),
        ] {
            let args = call(
                parse_mail(&s(&[sub, "t1", "t2"])).unwrap(),
                "update_threads",
            );
            let parsed: UpdateThreadsIn = serde_json::from_value(args.clone()).unwrap();
            assert_eq!(parsed.thread_ids, vec!["t1".to_string(), "t2".to_string()]);
            assert_eq!(args[key], Value::Bool(value), "{sub}");
            assert_usage(parse_mail(&s(&[sub])));
        }

        let args = call(
            parse_mail(&s(&["label", "t1", "--add", "L1", "--remove", "L2"])).unwrap(),
            "update_threads",
        );
        let parsed: UpdateThreadsIn = serde_json::from_value(args.clone()).unwrap();
        assert_eq!(parsed.add_label_id.as_deref(), Some("L1"));
        assert_eq!(parsed.remove_label_id.as_deref(), Some("L2"));
        assert_keys(&args, &["threadIds", "addLabelId", "removeLabelId"]);
        assert_usage(parse_mail(&s(&["label", "t1"])));
        assert_usage(parse_mail(&s(&[
            "label", "t1", "--add", "L1", "--add", "L2",
        ])));
        assert_usage(parse_mail(&s(&["label", "--add", "L1"])));

        let args = call(parse_mail(&s(&["trash", "t1"])).unwrap(), "trash_threads");
        let parsed: TrashThreadsIn = serde_json::from_value(args.clone()).unwrap();
        assert_eq!(parsed.thread_ids, vec!["t1".to_string()]);
        assert_eq!(parsed.trashed, None);
        let args = call(
            parse_mail(&s(&["trash", "t1", "--restore"])).unwrap(),
            "trash_threads",
        );
        let parsed: TrashThreadsIn = serde_json::from_value(args).unwrap();
        assert_eq!(parsed.trashed, Some(false));
        assert_usage(parse_mail(&s(&["trash"])));

        let args = call(
            parse_mail(&s(&["snooze", "t1", "--until", "2030-01-02T09:00:00Z"])).unwrap(),
            "snooze_threads",
        );
        let parsed: SnoozeThreadsIn = serde_json::from_value(args.clone()).unwrap();
        assert_eq!(parsed.until, "2030-01-02T09:00:00Z");
        assert_keys(&args, &["threadIds", "until"]);

        for preset in ["tomorrow", "next-week", "next-month"] {
            let args = call(
                parse_mail(&s(&["snooze", "t1", "--until", preset])).unwrap(),
                "snooze_threads",
            );
            let parsed: SnoozeThreadsIn = serde_json::from_value(args).unwrap();
            assert!(
                chrono::DateTime::parse_from_rfc3339(&parsed.until).is_ok(),
                "preset {preset} resolved to {:?}",
                parsed.until
            );
        }
        // later-today is refused once now+3h crosses local midnight.
        let now = chrono::Local::now();
        let crosses_midnight = (now + chrono::Duration::hours(3)).date_naive() != now.date_naive();
        let later_today = parse_mail(&s(&["snooze", "t1", "--until", "later-today"]));
        if crosses_midnight {
            assert_usage(later_today);
        } else {
            let args = call(later_today.unwrap(), "snooze_threads");
            let parsed: SnoozeThreadsIn = serde_json::from_value(args).unwrap();
            assert!(chrono::DateTime::parse_from_rfc3339(&parsed.until).is_ok());
        }
        assert_usage(parse_mail(&s(&["snooze", "t1"])));
        assert_usage(parse_mail(&s(&["snooze", "t1", "--until", "banana"])));
        assert_usage(parse_mail(&s(&[
            "snooze",
            "t1",
            "--until",
            "2020-01-01T00:00:00Z",
        ])));
        assert_usage(parse_mail(&s(&["snooze", "--until", "tomorrow"])));

        let args = call(
            parse_mail(&s(&["unsnooze", "t1"])).unwrap(),
            "unsnooze_threads",
        );
        let parsed: UnsnoozeThreadsIn = serde_json::from_value(args).unwrap();
        assert_eq!(parsed.thread_ids, vec!["t1".to_string()]);
    }

    #[test]
    fn mail_unknown_and_missing_subcommand_are_usage_errors() {
        // Bare groups default to the read-only list rather than
        // erroring; unknown words stay usage errors, with a
        // `did you mean` hint when one is close.
        let args = call(parse_mail(&s(&[])).unwrap(), "list_threads");
        assert_eq!(args["view"], "inbox");
        let _ = call(parse_mail(&s(&["mail"])).unwrap(), "list_threads");
        let _ = call(parse_drafts(&s(&[])).unwrap(), "list_drafts");
        let err = parse_mail(&s(&["lst"])).unwrap_err();
        assert_eq!(err.exit_code, 2);
        assert!(
            err.message.contains("did you mean 'list'"),
            "{}",
            err.message
        );
        assert_usage(parse_mail(&s(&["bogus"])));
        assert_usage(parse_drafts(&s(&["bogus"])));
        assert!(matches!(
            parse_mail(&s(&["mail", "--help"])).unwrap(),
            CliAction::Help { .. }
        ));
    }

    #[test]
    fn drafts_list_get_match_schema() {
        let args = call(
            parse_drafts(&s(&[
                "drafts",
                "list",
                "--account",
                "a@x.io",
                "--limit",
                "2",
                "--offset",
                "1",
            ]))
            .unwrap(),
            "list_drafts",
        );
        let parsed: ListDraftsIn = serde_json::from_value(args.clone()).unwrap();
        assert_eq!(parsed.account_id.as_deref(), Some("a@x.io"));
        assert_eq!(parsed.limit, Some(2));
        assert_eq!(parsed.offset, Some(1));
        assert_keys(&args, &["accountId", "limit", "offset"]);

        let args = call(parse_drafts(&s(&["get", "d1"])).unwrap(), "get_draft");
        let parsed: GetDraftIn = serde_json::from_value(args.clone()).unwrap();
        assert_eq!(parsed.draft_id, "d1");
        assert_keys(&args, &["draftId"]);
        assert_usage(parse_drafts(&s(&["get"])));
        assert_usage(parse_drafts(&s(&["list", "--nope"])));
    }

    #[test]
    fn drafts_create_matches_schema() {
        let args = call(
            parse_drafts(&s(&[
                "create",
                "--account",
                "a@x.io",
                "--to",
                "ana@x.io",
                "--to",
                "bo@x.io",
                "--cc",
                "cy@x.io",
                "--subject",
                "Hi",
                "--body",
                "Hello",
                "--body-format",
                "markdown",
            ]))
            .unwrap(),
            "create_draft",
        );
        let parsed: CreateDraftIn = serde_json::from_value(args.clone()).unwrap();
        assert_eq!(parsed.mode, "new");
        assert_eq!(parsed.account_id.as_deref(), Some("a@x.io"));
        assert_eq!(parsed.to.as_deref(), Some("ana@x.io, bo@x.io"));
        assert_eq!(parsed.cc.as_deref(), Some("cy@x.io"));
        assert_eq!(parsed.subject.as_deref(), Some("Hi"));
        assert_eq!(parsed.body.as_deref(), Some("Hello"));
        assert_eq!(parsed.body_format.as_deref(), Some("markdown"));
        assert_keys(
            &args,
            &[
                "mode",
                "accountId",
                "to",
                "cc",
                "subject",
                "body",
                "bodyFormat",
            ],
        );

        // Thread-form reply-to fills threadId; other ids fill messageId.
        let args = call(
            parse_drafts(&s(&[
                "create",
                "--mode",
                "reply-all",
                "--reply-to",
                "a@x.io:t9",
            ]))
            .unwrap(),
            "create_draft",
        );
        let parsed: CreateDraftIn = serde_json::from_value(args).unwrap();
        assert_eq!(parsed.mode, "replyAll");
        assert_eq!(parsed.thread_id.as_deref(), Some("a@x.io:t9"));

        // Message-only reply-to needs --account (see drafts tool rule).
        let args = call(
            parse_drafts(&s(&[
                "create",
                "--mode",
                "reply",
                "--account",
                "a@x.io",
                "--reply-to",
                "m9",
            ]))
            .unwrap(),
            "create_draft",
        );
        let parsed: CreateDraftIn = serde_json::from_value(args).unwrap();
        assert_eq!(parsed.message_id.as_deref(), Some("m9"));
        assert_eq!(parsed.account_id.as_deref(), Some("a@x.io"));

        // reply/replyAll/forward require threadId, or messageId+accountId.
        assert_usage(parse_drafts(&s(&[
            "create",
            "--mode",
            "reply",
            "--reply-to",
            "m9",
        ])));
        assert_usage(parse_drafts(&s(&["create", "--mode", "reply"])));
        assert_usage(parse_drafts(&s(&["create", "--mode", "forward"])));
        assert_usage(parse_drafts(&s(&[
            "create",
            "--mode",
            "replyAll",
            "--message-id",
            "m9",
        ])));
        assert_usage(parse_drafts(&s(&[
            "create",
            "--mode",
            "reply",
            "--thread-id",
            "",
            "--message-id",
            "m9",
        ])));

        assert_usage(parse_drafts(&s(&["create", "--mode", "bogus"])));
        assert_usage(parse_drafts(&s(&["create", "--body-format", "html"])));
        assert_usage(parse_drafts(&s(&[
            "create",
            "--body",
            "x",
            "--body-file",
            "some-path",
        ])));
        assert_usage(parse_drafts(&s(&["create", "--bogus", "x"])));
        assert_usage(parse_drafts(&s(&["create", "positional"])));
    }

    #[test]
    fn drafts_update_discard_match_schema() {
        let args = call(
            parse_drafts(&s(&[
                "update",
                "d1",
                "--expected-revision",
                "7",
                "--to",
                "ana@x.io",
                "--subject",
                "Re: Hi",
                "--body",
                "Updated",
            ]))
            .unwrap(),
            "update_draft",
        );
        let parsed: UpdateDraftIn = serde_json::from_value(args.clone()).unwrap();
        assert_eq!(parsed.draft_id, "d1");
        assert_eq!(parsed.expected_revision, 7);
        assert_eq!(parsed.to.as_deref(), Some("ana@x.io"));
        assert_eq!(parsed.body.as_deref(), Some("Updated"));
        assert_keys(
            &args,
            &["draftId", "expectedRevision", "to", "subject", "body"],
        );
        assert_usage(parse_drafts(&s(&["update", "d1", "--subject", "x"])));
        assert_usage(parse_drafts(&s(&["update", "--expected-revision", "1"])));
        assert_usage(parse_drafts(&s(&[
            "update",
            "d1",
            "--expected-revision",
            "nope",
        ])));

        // DiscardDraftIn has no revision field: the flag is refused.
        assert_usage(parse_drafts(&s(&[
            "discard",
            "--expected-revision",
            "3",
            "d1",
        ])));
        assert_usage(parse_drafts(&s(&["discard", "d1", "--revision", "3"])));
        let args = call(
            parse_drafts(&s(&["discard", "d1"])).unwrap(),
            "discard_draft",
        );
        let parsed: DiscardDraftIn = serde_json::from_value(args.clone()).unwrap();
        assert_eq!(parsed.draft_id, "d1");
        assert_keys(&args, &["draftId"]);
        assert_usage(parse_drafts(&s(&["discard"])));
    }

    #[test]
    fn drafts_send_stage_schedule_match_schema() {
        let args = call(
            parse_drafts(&s(&[
                "send",
                "d1",
                "--expected-revision",
                "2",
                "--stage",
                "--reason",
                "needs review",
                "--archive",
            ]))
            .unwrap(),
            "send_draft",
        );
        let parsed: SendDraftIn = serde_json::from_value(args.clone()).unwrap();
        assert_eq!(parsed.draft_id, "d1");
        assert_eq!(parsed.expected_revision, 2);
        assert_eq!(parsed.stage_for_review, Some(true));
        assert_eq!(parsed.reason.as_deref(), Some("needs review"));
        assert_eq!(parsed.archive_on_send, Some(true));
        assert!(parsed.schedule.is_none());
        assert_keys(
            &args,
            &[
                "draftId",
                "expectedRevision",
                "archiveOnSend",
                "stageForReview",
                "reason",
            ],
        );

        let args = call(
            parse_drafts(&s(&[
                "send",
                "d1",
                "--expected-revision",
                "2",
                "--schedule",
                "2030-01-02T09:00",
                "--schedule-time-zone",
                "Europe/London",
                "--schedule-offset-seconds",
                "0",
            ]))
            .unwrap(),
            "send_draft",
        );
        let parsed: SendDraftIn = serde_json::from_value(args).unwrap();
        let schedule = parsed.schedule.expect("schedule");
        assert_eq!(schedule.local_time, "2030-01-02T09:00");
        assert_eq!(schedule.time_zone, "Europe/London");
        assert_eq!(schedule.offset_seconds, Some(0));

        let args = call(
            parse_drafts(&s(&[
                "send",
                "d1",
                "--expected-revision",
                "2",
                "--schedule",
                "2030-01-02T09:00@Europe/London",
            ]))
            .unwrap(),
            "send_draft",
        );
        let parsed: SendDraftIn = serde_json::from_value(args).unwrap();
        assert_eq!(
            parsed.schedule.expect("schedule").time_zone,
            "Europe/London"
        );

        let args = call(
            parse_drafts(&s(&[
                "send",
                "d1",
                "--expected-revision",
                "2",
                "--schedule-json",
                "{\"localTime\":\"2030-01-02T09:00\",\"timeZone\":\"UTC\"}",
            ]))
            .unwrap(),
            "send_draft",
        );
        let parsed: SendDraftIn = serde_json::from_value(args).unwrap();
        assert_eq!(parsed.schedule.expect("schedule").time_zone, "UTC");

        assert_usage(parse_drafts(&s(&["send", "d1", "--stage"])));
        assert_usage(parse_drafts(&s(&[
            "send",
            "d1",
            "--expected-revision",
            "2",
            "--stage=false",
        ])));
        // Omitting --stage still stages for review automatically.
        let args = call(
            parse_drafts(&s(&[
                "send",
                "d1",
                "--expected-revision",
                "2",
                "--schedule",
                "2030-01-02T09:00",
            ]))
            .unwrap(),
            "send_draft",
        );
        let parsed: SendDraftIn = serde_json::from_value(args).unwrap();
        assert_eq!(parsed.stage_for_review, Some(true));
        assert_eq!(
            parsed.schedule.expect("schedule").time_zone,
            default_time_zone()
        );
        assert_usage(parse_drafts(&s(&[
            "send",
            "d1",
            "--expected-revision",
            "2",
            "--schedule-json",
            "{\"localTime\":\"x\"}",
        ])));
        assert_usage(parse_drafts(&s(&[
            "send",
            "d1",
            "--expected-revision",
            "2",
            "--bogus",
        ])));
    }

    #[test]
    fn drafts_status_cancel_snippets_match_schema() {
        let args = call(
            parse_drafts(&s(&["status", "--approval-id", "ap1"])).unwrap(),
            "get_send_status",
        );
        let parsed: GetSendStatusIn = serde_json::from_value(args.clone()).unwrap();
        assert_eq!(parsed.approval_id.as_deref(), Some("ap1"));
        assert_keys(&args, &["approvalId"]);

        let args = call(
            parse_drafts(&s(&["cancel", "--outbox-id", "ob1"])).unwrap(),
            "cancel_send",
        );
        let parsed: CancelSendIn = serde_json::from_value(args.clone()).unwrap();
        assert_eq!(parsed.outbox_id.as_deref(), Some("ob1"));
        assert_usage(parse_drafts(&s(&["status", "extra"])));
        assert_usage(parse_drafts(&s(&["status"])));
        assert_usage(parse_drafts(&s(&["cancel"])));
        assert_usage(parse_drafts(&s(&["status", "--approval-id", ""])));

        // list_snippets is EmptyIn: --account is refused, not ignored.
        let args = call(parse_drafts(&s(&["snippets"])).unwrap(), "list_snippets");
        let _: EmptyIn = serde_json::from_value(args.clone()).unwrap();
        assert_keys(&args, &[]);
        assert_usage(parse_drafts(&s(&["snippets", "--account", "a@x.io"])));
    }

    #[test]
    fn post_group_slices_keep_group_named_values() {
        // mod.rs passes post-group slices: ["search", "mail"] must keep
        // "mail" as the query, not strip it as a group/program token.
        let args = call(
            parse_mail(&s(&["search", "mail"])).unwrap(),
            "search_threads",
        );
        let parsed: SearchThreadsIn = serde_json::from_value(args).unwrap();
        assert_eq!(parsed.query, "mail");

        let args = call(
            parse_mail(&s(&["mail", "search", "mail"])).unwrap(),
            "search_threads",
        );
        let parsed: SearchThreadsIn = serde_json::from_value(args).unwrap();
        assert_eq!(parsed.query, "mail");

        let args = call(parse_drafts(&s(&["get", "drafts"])).unwrap(), "get_draft");
        let parsed: GetDraftIn = serde_json::from_value(args).unwrap();
        assert_eq!(parsed.draft_id, "drafts");
    }

    #[test]
    fn duplicate_and_negative_scalar_flags_are_refused() {
        assert_usage(parse_mail(&s(&["list", "--limit", "1", "--limit", "2"])));
        assert_usage(parse_mail(&s(&[
            "list", "--view", "inbox", "--view", "sent",
        ])));
        assert_usage(parse_mail(&s(&["list", "--limit", "-1"])));
        assert_usage(parse_mail(&s(&["list", "--offset", "-1"])));
        assert_usage(parse_mail(&s(&["search", "q", "--offset", "-2"])));
        assert_usage(parse_mail(&s(&["get", "t1", "--limit", "-1"])));
        assert_usage(parse_drafts(&s(&["list", "--limit", "-5"])));
        assert_usage(parse_mail(&s(&[
            "snooze",
            "t1",
            "--until",
            "2030-01-01T00:00:00Z",
            "--until",
            "2030-01-02T00:00:00Z",
        ])));
        assert_usage(parse_drafts(&s(&["create", "--body", "a", "--body", "b"])));
        assert_usage(parse_drafts(&s(&[
            "send",
            "d1",
            "--expected-revision",
            "1",
            "--expected-revision",
            "2",
        ])));
        assert_usage(parse_drafts(&s(&[
            "send",
            "d1",
            "--expected-revision",
            "-1",
        ])));
        assert_usage(parse_drafts(&s(&[
            "update",
            "d1",
            "--expected-revision",
            "-1",
            "--subject",
            "x",
        ])));
        assert_usage(parse_drafts(&s(&[
            "status",
            "--approval-id",
            "a1",
            "--approval-id",
            "a2",
        ])));
    }

    #[test]
    fn schedule_json_unknown_keys_are_stripped() {
        let args = call(
            parse_drafts(&s(&[
                "send",
                "d1",
                "--expected-revision",
                "2",
                "--schedule-json",
                "{\"localTime\":\"2030-01-02T09:00\",\"timeZone\":\"UTC\",\"bogus\":1}",
            ]))
            .unwrap(),
            "send_draft",
        );
        let parsed: SendDraftIn = serde_json::from_value(args.clone()).unwrap();
        let schedule = parsed.schedule.expect("schedule");
        assert_eq!(schedule.time_zone, "UTC");
        let schedule_value = args
            .as_object()
            .expect("args object")
            .get("schedule")
            .expect("schedule key");
        assert_keys(schedule_value, &["localTime", "timeZone"]);
    }

    #[test]
    fn bare_mail_and_drafts_default_to_list_and_ls_aliases_it() {
        for argv in [&[] as &[&str], &["mail"][..], &["list"][..], &["ls"][..]] {
            let owned: Vec<String> = argv.iter().map(|value| value.to_string()).collect();
            let args = call(parse_mail(&owned).unwrap(), "list_threads");
            assert_eq!(args["view"], "inbox", "{argv:?}");
        }
        // A leading flag routes to list as well.
        let args = call(parse_mail(&s(&["--limit", "3"])).unwrap(), "list_threads");
        assert_eq!(args["limit"], 3);
        assert_usage(parse_mail(&s(&["--bogus"])));

        for argv in [&[] as &[&str], &["drafts"][..], &["ls"][..]] {
            let owned: Vec<String> = argv.iter().map(|value| value.to_string()).collect();
            let _ = call(parse_drafts(&owned).unwrap(), "list_drafts");
        }
        let args = call(parse_drafts(&s(&["-n", "2"])).unwrap(), "list_drafts");
        assert_eq!(args["limit"], 2);
    }

    #[test]
    fn short_flags_n_and_a_work_where_long_forms_exist() {
        let args = call(
            parse_mail(&s(&["list", "-n", "5", "-a", "a@x.io"])).unwrap(),
            "list_threads",
        );
        assert_eq!(args["limit"], 5);
        assert_eq!(args["accountId"], "a@x.io");

        let args = call(
            parse_mail(&s(&["search", "hello", "-n=2", "--account-id", "b@x.io"])).unwrap(),
            "search_threads",
        );
        assert_eq!(args["limit"], 2);
        assert_eq!(args["accountId"], "b@x.io");

        let args = call(
            parse_mail(&s(&["sender-history", "x@y.io", "-a", "a@x.io", "-n", "1"])).unwrap(),
            "get_sender_history",
        );
        assert_eq!(args["accountId"], "a@x.io");
        assert_eq!(args["limit"], 1);

        let args = call(
            parse_drafts(&s(&["list", "-a", "a@x.io", "-n", "4"])).unwrap(),
            "list_drafts",
        );
        assert_eq!(args["accountId"], "a@x.io");
        assert_eq!(args["limit"], 4);

        // The same flag under two spellings is still a duplicate.
        assert_usage(parse_mail(&s(&["list", "--limit", "1", "-n", "2"])));
        assert_usage(parse_mail(&s(&[
            "list",
            "--account",
            "a@x.io",
            "-a",
            "b@x.io",
        ])));
    }

    #[test]
    fn blank_identifier_flag_values_are_refused() {
        assert_usage(parse_mail(&s(&["list", "--account", " "])));
        assert_usage(parse_mail(&s(&["list", "--split", ""])));
        assert_usage(parse_mail(&s(&["get", "--thread-id", " "])));
        assert_usage(parse_mail(&s(&["message", "m1", "--thread-id", "  "])));
        assert_usage(parse_mail(&s(&[
            "sender-history",
            "x@y.io",
            "--account",
            "",
        ])));
        assert_usage(parse_mail(&s(&["sender-history", "x@y.io", "-a", " "])));
        assert_usage(parse_drafts(&s(&[
            "create",
            "--to",
            "a@b.io",
            "--thread-id",
            "",
        ])));
        assert_usage(parse_drafts(&s(&[
            "create",
            "--to",
            "a@b.io",
            "--message-id",
            " ",
        ])));
        assert_usage(parse_drafts(&s(&[
            "send",
            "d1",
            "--expected-revision",
            "1",
            "--schedule",
            "2030-01-01T09:00",
            "--schedule-time-zone",
            " ",
        ])));
        assert_usage(parse_drafts(&s(&[
            "send",
            "d1",
            "--expected-revision",
            "1",
            "--schedule",
            "2030-01-01T09:00",
            "--tz",
            "",
        ])));
    }

    #[test]
    fn snooze_accepts_durations_and_local_datetimes() {
        for raw in ["30m", "2h", "3d", "365d"] {
            let args = call(
                parse_mail(&s(&["snooze", "t1", "--until", raw])).unwrap(),
                "snooze_threads",
            );
            let parsed: SnoozeThreadsIn = serde_json::from_value(args).unwrap();
            let until = chrono::DateTime::parse_from_rfc3339(&parsed.until)
                .unwrap_or_else(|_| panic!("{raw} resolved to {:?}", parsed.until));
            assert!(
                until.timestamp() > chrono::Local::now().timestamp() - 60,
                "{raw} -> {}",
                parsed.until
            );
        }
        // `30m` lands about thirty minutes ahead.
        let args = call(
            parse_mail(&s(&["snooze", "t1", "--until", "30m"])).unwrap(),
            "snooze_threads",
        );
        let parsed: SnoozeThreadsIn = serde_json::from_value(args).unwrap();
        let until = chrono::DateTime::parse_from_rfc3339(&parsed.until).unwrap();
        let expected = (chrono::Local::now() + chrono::Duration::minutes(30)).timestamp();
        assert!((until.timestamp() - expected).abs() <= 60);

        assert_usage(parse_mail(&s(&["snooze", "t1", "--until", "0m"])));
        assert_usage(parse_mail(&s(&["snooze", "t1", "--until", "400d"])));
        assert_usage(parse_mail(&s(&["snooze", "t1", "--until", "30x"])));
        assert_usage(parse_mail(&s(&["snooze", "t1", "--until", "-5m"])));

        // Local datetimes (either separator) resolve in the local zone.
        for raw in ["2030-01-01T09:00", "2030-01-01 09:00"] {
            let args = call(
                parse_mail(&s(&["snooze", "t1", "--until", raw])).unwrap(),
                "snooze_threads",
            );
            let parsed: SnoozeThreadsIn = serde_json::from_value(args).unwrap();
            assert!(parsed.until.contains("09:00"), "{raw} -> {}", parsed.until);
            assert!(
                chrono::DateTime::parse_from_rfc3339(&parsed.until).is_ok(),
                "{raw} -> {}",
                parsed.until
            );
        }
        assert_usage(parse_mail(&s(&[
            "snooze",
            "t1",
            "--until",
            "2020-01-01T09:00",
        ])));
        assert_usage(parse_mail(&s(&[
            "snooze",
            "t1",
            "--until",
            "2020-01-01 09:00",
        ])));
    }

    #[test]
    fn drafts_send_schedule_space_separator_and_tz_alias() {
        let args = call(
            parse_drafts(&s(&[
                "send",
                "d1",
                "--expected-revision",
                "2",
                "--schedule",
                "2030-01-01 09:00",
                "--tz",
                "Europe/London",
            ]))
            .unwrap(),
            "send_draft",
        );
        let parsed: SendDraftIn = serde_json::from_value(args).unwrap();
        let schedule = parsed.schedule.expect("schedule");
        assert_eq!(schedule.local_time, "2030-01-01T09:00");
        assert_eq!(schedule.time_zone, "Europe/London");

        let args = call(
            parse_drafts(&s(&[
                "send",
                "d1",
                "--expected-revision",
                "2",
                "--schedule",
                "2030-01-01 09:00@UTC",
            ]))
            .unwrap(),
            "send_draft",
        );
        let parsed: SendDraftIn = serde_json::from_value(args).unwrap();
        let schedule = parsed.schedule.expect("schedule");
        assert_eq!(schedule.local_time, "2030-01-01T09:00");
        assert_eq!(schedule.time_zone, "UTC");

        let args = call(
            parse_drafts(&s(&[
                "send",
                "d1",
                "--expected-revision",
                "2",
                "--schedule",
                "2030-01-01T09:00",
                "--time-zone",
                "UTC",
            ]))
            .unwrap(),
            "send_draft",
        );
        let parsed: SendDraftIn = serde_json::from_value(args).unwrap();
        assert_eq!(parsed.schedule.expect("schedule").time_zone, "UTC");
    }

    #[test]
    fn body_dash_is_stdin_shorthand_and_conflicts_with_file_sources() {
        // `-` counts as the stdin source, so pairing it with the
        // file or explicit-stdin spellings is refused up front.
        assert_usage(parse_drafts(&s(&[
            "create",
            "--body",
            "-",
            "--body-file",
            "/tmp/x",
        ])));
        assert_usage(parse_drafts(&s(&["create", "--body", "-", "--body-stdin"])));
        assert_usage(parse_drafts(&s(&[
            "update",
            "d1",
            "--expected-revision",
            "1",
            "--body",
            "-",
            "--body-file",
            "/tmp/x",
        ])));
        assert_usage(parse_drafts(&s(&[
            "update",
            "d1",
            "--expected-revision",
            "1",
            "--body",
            "-",
            "--body-stdin",
        ])));
    }
}
