//! `tasks`, `notes`, `calendar`, `contacts`, and `meetings` CLI
//! command parsers.
//!
//! Every parser emits a [`CliAction::ToolCall`] whose JSON argument
//! keys and types match the target MCP tool's real input struct
//! verbatim (verified against `crate::mcp::schema` for tasks,
//! notes search/get, contacts search, and calendar, and against
//! `crate::mcp::tools::{notes, contacts, meetings}` for the rest):
//! `list_tasks`, `create_task`, `update_task`, `list_open_promises`,
//! `get_today`, `list_notes`, `search_notes`, `get_note`,
//! `get_daily_note`, `create_note`, `update_note`,
//! `append_daily_note`, `add_to_note`, `list_events`,
//! `find_availability`, `create_event`, `update_event`,
//! `respond_to_event`, `search_contacts`, `get_contact_timeline`,
//! `list_keep_in_touch`, `list_recordings`,
//! `get_recording_transcript`, `get_meeting_context`, and
//! `save_meeting_follow_through`.
//!
//! Body-text flag naming follows each tool's field: `body` tools
//! take `--body` / `--body-file` / `--body-stdin`, while
//! `append_daily_note`'s field is `text`, so it takes `--text`
//! (with `--body` / `--content` accepted as aliases feeding the
//! same `text` field).

use chrono::NaiveDate;
use serde_json::{Map, Value};

use crate::cli::args::{
    default_time_zone, insert_opt_bool, insert_opt_i64, insert_opt_str, insert_opt_str_vec,
    parse_duration_minutes, parse_local_or_rfc3339, require_non_empty, resolve_date_or_keyword,
    resolve_text_input, set_once, suggest_word, take_bool_flag, take_i64_flag, take_str_flag,
    today_in_zone, ArgCursor, CliAction, CliError,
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

/// Strips the group name when it is the first token, so dispatch may
/// pass either the full argv tail including the group or the
/// post-group slice (`mod.rs` passes the latter). Only the first
/// token is examined: a value equal to the group name in second
/// position (`notes search notes`) is data, not the group.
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

/// Validates a strict zero-padded `YYYY-MM-DD` calendar date.
fn validate_date(value: &str, flag: &str) -> Result<(), CliError> {
    let valid = NaiveDate::parse_from_str(value, "%Y-%m-%d")
        .is_ok_and(|date| date.format("%Y-%m-%d").to_string() == value);
    if valid {
        Ok(())
    } else {
        Err(usage(format!(
            "invalid date for {flag}: '{value}' (expected YYYY-MM-DD)"
        )))
    }
}

/// Fills the next still-empty slot (in field order) from each
/// positional, so leading flags do not shift the positional mapping.
/// A positional with no empty slot left is a usage error.
fn fill_positional_slots(
    slots: &mut [&mut Option<String>],
    positionals: &[String],
    context: &str,
) -> Result<(), CliError> {
    for positional in positionals {
        match slots.iter_mut().find(|slot| slot.is_none()) {
            Some(slot) => **slot = Some(positional.clone()),
            None => {
                return Err(usage(format!(
                    "{context}: unexpected positional argument '{positional}'"
                )))
            }
        }
    }
    Ok(())
}

/// Resolves an id supplied either as the single positional or as a
/// flag; supplying both (with different values) is a usage error.
fn one_positional_or_flag(
    flag_value: Option<String>,
    positionals: Vec<String>,
    what: &str,
    context: &str,
) -> Result<String, CliError> {
    if positionals.len() > 1 || positionals.iter().any(|value| value.is_empty()) {
        return Err(usage(format!(
            "{context} expected exactly one {what} argument, got {}",
            positionals.len()
        )));
    }
    let positional = positionals.into_iter().next();
    match (flag_value, positional) {
        (Some(flag), Some(pos)) if flag != pos => Err(usage(format!(
            "{context}: specify {what} either positionally or by flag, not both"
        ))),
        (Some(flag), _) if !flag.is_empty() => Ok(flag),
        (Some(_), _) => Err(usage(format!("{context} requires a {what} argument"))),
        (None, Some(pos)) => Ok(pos),
        (None, None) => Err(usage(format!("{context} requires a {what} argument"))),
    }
}

fn normalize_task_kind(raw: &str) -> Result<String, CliError> {
    match raw {
        "action" | "follow_up" | "waiting_for" => Ok(raw.to_string()),
        "follow-up" | "followup" => Ok("follow_up".to_string()),
        "waiting-for" | "waitingfor" => Ok("waiting_for".to_string()),
        other => Err(usage(format!(
            "invalid task kind '{other}': expected action, follow_up, or waiting_for"
        ))),
    }
}

fn normalize_task_status(raw: &str) -> Result<String, CliError> {
    match raw {
        "open" | "in_progress" | "completed" | "cancelled" => Ok(raw.to_string()),
        "in-progress" => Ok("in_progress".to_string()),
        "canceled" => Ok("cancelled".to_string()),
        other => Err(usage(format!(
            "invalid task status '{other}': expected open, in_progress, completed, or cancelled"
        ))),
    }
}

fn normalize_due_kind(raw: &str) -> Result<String, CliError> {
    match raw {
        "none" | "date" | "datetime" => Ok(raw.to_string()),
        other => Err(usage(format!(
            "invalid due kind '{other}': expected none, date, or datetime"
        ))),
    }
}

fn infer_due_kind(due_value: &str) -> String {
    if due_value.contains('T') {
        "datetime".to_string()
    } else {
        "date".to_string()
    }
}

/// Normalizes a task due value and reports its inferred kind:
/// `today`/`tomorrow`/`yesterday` become a `YYYY-MM-DD` date, and a
/// local datetime (`YYYY-MM-DD[T ]HH:MM[:SS]`) or RFC 3339 timestamp
/// becomes an RFC 3339 string in `tz_name` so backend
/// `DateTime::parse_from_rfc3339` readers parse it cleanly.
fn normalize_due_value(raw: &str, tz_name: &str, flag: &str) -> Result<(String, String), CliError> {
    let trimmed = raw.trim();
    match trimmed.to_ascii_lowercase().as_str() {
        "today" | "tomorrow" | "yesterday" => {
            let date = resolve_date_or_keyword(trimmed, tz_name, flag)?;
            return Ok((date.format("%Y-%m-%d").to_string(), "date".to_string()));
        }
        _ => {}
    }
    let len = trimmed.len();
    if (len == 16 || len == 19)
        && (trimmed.get(10..11) == Some(" ")
            || trimmed.get(10..11) == Some("T")
            || trimmed.get(10..11) == Some("t"))
    {
        let mut normalized = trimmed.to_string();
        if normalized.get(10..11) == Some(" ") || normalized.get(10..11) == Some("t") {
            normalized.replace_range(10..11, "T");
        }
        let (rfc, _) = parse_local_or_rfc3339(&normalized, tz_name, flag)?;
        return Ok((rfc, "datetime".to_string()));
    }
    if chrono::DateTime::parse_from_rfc3339(trimmed).is_ok() {
        return Ok((trimmed.to_string(), "datetime".to_string()));
    }
    Ok((trimmed.to_string(), infer_due_kind(trimmed)))
}

/// Shared task create/update fields after the title/register scan.
#[derive(Default)]
struct TaskFields {
    account: Option<String>,
    title_flag: Option<String>,
    notes: Option<String>,
    kind: Option<String>,
    due_kind: Option<String>,
    due_value: Option<String>,
    due_inferred: Option<String>,
    time_zone: Option<String>,
    repeat_interval_days: Option<i64>,
    thread_id: Option<String>,
    goal_id: Option<String>,
    status: Option<String>,
    task_id_flag: Option<String>,
    positionals: Vec<String>,
}

fn collect_task_fields(
    rest: &[String],
    context: &str,
    create: bool,
) -> Result<TaskFields, CliError> {
    let mut cursor = ArgCursor::new(rest);
    let mut fields = TaskFields::default();
    while let Some(token) = cursor.next_arg() {
        if token == "--" {
            while let Some(extra) = cursor.next_arg() {
                fields.positionals.push(extra.to_string());
            }
            break;
        }
        if let Some(value) = take_str_flag(&mut cursor, token, &["--title"])? {
            set_once(&mut fields.title_flag, value, "--title")?;
            continue;
        }
        if let Some(value) = take_str_flag(&mut cursor, token, &["--notes", "--note"])? {
            set_once(&mut fields.notes, value, "--notes")?;
            continue;
        }
        if let Some(value) = take_str_flag(&mut cursor, token, &["--kind"])? {
            set_once(&mut fields.kind, normalize_task_kind(&value)?, "--kind")?;
            continue;
        }
        if let Some(value) = take_str_flag(&mut cursor, token, &["--due-kind"])? {
            set_once(
                &mut fields.due_kind,
                normalize_due_kind(&value)?,
                "--due-kind",
            )?;
            continue;
        }
        if let Some(value) = take_str_flag(&mut cursor, token, &["--due-value"])? {
            set_once(&mut fields.due_value, value, "--due-value")?;
            continue;
        }
        if let Some(value) =
            take_str_flag(&mut cursor, token, &["--due", "--due-date", "--due-at"])?
        {
            set_once(&mut fields.due_inferred, value, "--due")?;
            continue;
        }
        if let Some(value) =
            take_str_flag(&mut cursor, token, &["--time-zone", "--timezone", "--tz"])?
        {
            set_once(
                &mut fields.time_zone,
                require_non_empty(value, "--time-zone")?,
                "--time-zone",
            )?;
            continue;
        }
        if let Some(value) = take_i64_flag(
            &mut cursor,
            token,
            &["--repeat-interval-days", "--repeat-days", "--repeat"],
        )? {
            set_once(
                &mut fields.repeat_interval_days,
                value,
                "--repeat-interval-days",
            )?;
            continue;
        }
        if let Some(value) = take_str_flag(&mut cursor, token, &["--goal-id", "--goal"])? {
            set_once(&mut fields.goal_id, value, "--goal-id")?;
            continue;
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
            if let Some(value) = take_str_flag(&mut cursor, token, &["--thread-id", "--thread"])? {
                set_once(
                    &mut fields.thread_id,
                    require_non_empty(value, "--thread-id")?,
                    "--thread-id",
                )?;
                continue;
            }
        } else {
            if let Some(value) = take_str_flag(&mut cursor, token, &["--status"])? {
                set_once(
                    &mut fields.status,
                    normalize_task_status(&value)?,
                    "--status",
                )?;
                continue;
            }
            if let Some(value) = take_str_flag(&mut cursor, token, &["--task-id"])? {
                set_once(
                    &mut fields.task_id_flag,
                    require_non_empty(value, "--task-id")?,
                    "--task-id",
                )?;
                continue;
            }
        }
        if token.starts_with('-') && token.len() > 1 {
            return Err(unknown_flag(token, context));
        }
        fields.positionals.push(token.to_string());
    }
    if let Some(days) = fields.repeat_interval_days {
        if !(1..=365).contains(&days) {
            return Err(usage("--repeat-interval-days must be between 1 and 365"));
        }
    }
    Ok(fields)
}

fn insert_task_due_fields(
    map: &mut Map<String, Value>,
    fields: &TaskFields,
) -> Result<Option<String>, CliError> {
    if fields.due_value.is_some() && fields.due_inferred.is_some() {
        return Err(usage(
            "--due and --due-value cannot both be given; use one of them",
        ));
    }
    let raw = fields
        .due_value
        .clone()
        .or_else(|| fields.due_inferred.clone());
    let flag = if fields.due_value.is_some() {
        "--due-value"
    } else {
        "--due"
    };
    let tz_name = fields.time_zone.clone().unwrap_or_else(default_time_zone);
    let due_value = match &raw {
        Some(value) => Some(normalize_due_value(value, &tz_name, flag)?),
        None => None,
    };
    if fields.due_kind.as_deref() == Some("none") && due_value.is_some() {
        return Err(usage(
            "--due-kind none contradicts --due/--due-value; omit the due value to clear it",
        ));
    }
    let due_kind = match (&fields.due_kind, &due_value) {
        (Some(kind), _) => Some(kind.clone()),
        (None, Some((_, inferred))) => Some(inferred.clone()),
        (None, None) => None,
    };
    insert_opt_str(map, "dueKind", due_kind.clone());
    insert_opt_str(map, "dueValue", due_value.map(|(value, _inferred)| value));
    Ok(due_kind)
}

/// `tasks list` -> `list_tasks` (`ListTasksIn`).
fn tasks_list(rest: &[String]) -> Result<CliAction, CliError> {
    let mut cursor = ArgCursor::new(rest);
    let mut account: Option<String> = None;
    let mut status: Option<String> = None;
    let mut limit: Option<i64> = None;
    let mut offset: Option<i64> = None;
    while let Some(token) = cursor.next_arg() {
        if token == "--" {
            return Err(usage("tasks list takes no positional arguments"));
        }
        if let Some(value) = take_i64_flag(&mut cursor, token, &["--limit", "-n"])? {
            set_once(&mut limit, value, "--limit")?;
            continue;
        }
        if let Some(value) = take_i64_flag(&mut cursor, token, &["--offset"])? {
            set_once(&mut offset, value, "--offset")?;
            continue;
        }
        if let Some(value) =
            take_str_flag(&mut cursor, token, &["--account", "--account-id", "-a"])?
        {
            set_once(
                &mut account,
                require_non_empty(value, "--account")?,
                "--account",
            )?;
            continue;
        }
        if let Some(value) = take_str_flag(&mut cursor, token, &["--status"])? {
            set_once(&mut status, normalize_task_status(&value)?, "--status")?;
            continue;
        }
        if token.starts_with('-') && token.len() > 1 {
            return Err(unknown_flag(token, "tasks list"));
        }
        return Err(usage("tasks list takes no positional arguments"));
    }
    validate_limit_offset(limit, offset)?;
    let mut map = Map::new();
    insert_opt_str(&mut map, "accountId", account);
    insert_opt_str(&mut map, "status", status);
    insert_opt_i64(&mut map, "limit", limit);
    insert_opt_i64(&mut map, "offset", offset);
    Ok(tool_call("list_tasks", map))
}

/// `tasks create [--title <T> | <TITLE>...] [...]` -> `create_task`
/// (`CreateTaskIn`; title is required).
fn tasks_create(rest: &[String]) -> Result<CliAction, CliError> {
    let fields = collect_task_fields(rest, "tasks create", true)?;
    let title = match (fields.title_flag.clone(), fields.positionals.is_empty()) {
        (Some(flag), true) => flag,
        (Some(_), false) => {
            return Err(usage(
                "tasks create: specify the title either with --title or positionally, not both",
            ))
        }
        (None, false) => fields.positionals.join(" "),
        (None, true) => return Err(usage("tasks create requires a title")),
    };
    if title.trim().is_empty() {
        return Err(usage("tasks create requires a title"));
    }
    let mut map = Map::new();
    insert_opt_str(&mut map, "accountId", fields.account.clone());
    map.insert("title".to_string(), Value::String(title));
    insert_opt_str(&mut map, "notes", fields.notes.clone());
    insert_opt_str(&mut map, "kind", fields.kind.clone());
    let due_kind = insert_task_due_fields(&mut map, &fields)?;
    let time_zone = fields.time_zone.clone().or_else(|| {
        if due_kind.as_deref() == Some("datetime") {
            Some(default_time_zone())
        } else {
            None
        }
    });
    insert_opt_str(&mut map, "timeZone", time_zone);
    insert_opt_i64(&mut map, "repeatIntervalDays", fields.repeat_interval_days);
    insert_opt_str(&mut map, "threadId", fields.thread_id.clone());
    insert_opt_str(&mut map, "goalId", fields.goal_id.clone());
    Ok(tool_call("create_task", map))
}

/// `tasks update <TASK_ID> [...]` -> `update_task` (`UpdateTaskIn`).
fn tasks_update(rest: &[String]) -> Result<CliAction, CliError> {
    let fields = collect_task_fields(rest, "tasks update", false)?;
    let task_id = one_positional_or_flag(
        fields.task_id_flag.clone(),
        fields.positionals.clone(),
        "task id",
        "tasks update",
    )?;
    let mut map = Map::new();
    map.insert("taskId".to_string(), Value::String(task_id));
    insert_opt_str(&mut map, "title", fields.title_flag.clone());
    insert_opt_str(&mut map, "notes", fields.notes.clone());
    insert_opt_str(&mut map, "kind", fields.kind.clone());
    let due_kind = insert_task_due_fields(&mut map, &fields)?;
    let time_zone = fields.time_zone.clone().or_else(|| {
        if due_kind.as_deref() == Some("datetime") {
            Some(default_time_zone())
        } else {
            None
        }
    });
    insert_opt_str(&mut map, "timeZone", time_zone);
    insert_opt_i64(&mut map, "repeatIntervalDays", fields.repeat_interval_days);
    insert_opt_str(&mut map, "goalId", fields.goal_id.clone());
    insert_opt_str(&mut map, "status", fields.status.clone());
    Ok(tool_call("update_task", map))
}

/// Shared `tasks promises` / `tasks today` scan
/// (`ListOpenPromisesIn` and `GetTodayIn` carry the same fields).
fn tasks_account_page(rest: &[String], context: &str) -> Result<Map<String, Value>, CliError> {
    let mut cursor = ArgCursor::new(rest);
    let mut account: Option<String> = None;
    let mut limit: Option<i64> = None;
    let mut offset: Option<i64> = None;
    while let Some(token) = cursor.next_arg() {
        if token == "--" {
            return Err(usage(format!("{context} takes no positional arguments")));
        }
        if let Some(value) = take_i64_flag(&mut cursor, token, &["--limit", "-n"])? {
            set_once(&mut limit, value, "--limit")?;
            continue;
        }
        if let Some(value) = take_i64_flag(&mut cursor, token, &["--offset"])? {
            set_once(&mut offset, value, "--offset")?;
            continue;
        }
        if let Some(value) =
            take_str_flag(&mut cursor, token, &["--account", "--account-id", "-a"])?
        {
            set_once(
                &mut account,
                require_non_empty(value, "--account")?,
                "--account",
            )?;
            continue;
        }
        if token.starts_with('-') && token.len() > 1 {
            return Err(unknown_flag(token, context));
        }
        return Err(usage(format!("{context} takes no positional arguments")));
    }
    validate_limit_offset(limit, offset)?;
    let mut map = Map::new();
    insert_opt_str(&mut map, "accountId", account);
    insert_opt_i64(&mut map, "limit", limit);
    insert_opt_i64(&mut map, "offset", offset);
    Ok(map)
}

/// `tasks promises` -> `list_open_promises` (`ListOpenPromisesIn`).
fn tasks_promises(rest: &[String]) -> Result<CliAction, CliError> {
    Ok(tool_call(
        "list_open_promises",
        tasks_account_page(rest, "tasks promises")?,
    ))
}

/// `tasks today` -> `get_today` (`GetTodayIn`).
fn tasks_today(rest: &[String]) -> Result<CliAction, CliError> {
    Ok(tool_call(
        "get_today",
        tasks_account_page(rest, "tasks today")?,
    ))
}

fn normalize_notes_filter(raw: &str) -> Result<String, CliError> {
    match raw {
        "recent" | "starred" | "daily_dates" => Ok(raw.to_string()),
        "daily-dates" => Ok("daily_dates".to_string()),
        other => Err(usage(format!(
            "invalid notes filter '{other}': expected recent, starred, or daily_dates"
        ))),
    }
}

/// `notes list` -> `list_notes` (`ListNotesIn` in notes.rs).
fn notes_list(rest: &[String]) -> Result<CliAction, CliError> {
    let mut cursor = ArgCursor::new(rest);
    let mut filter: Option<String> = None;
    let mut from: Option<String> = None;
    let mut to: Option<String> = None;
    let mut limit: Option<i64> = None;
    let mut offset: Option<i64> = None;
    while let Some(token) = cursor.next_arg() {
        if token == "--" {
            return Err(usage("notes list takes no positional arguments"));
        }
        if let Some(value) = take_i64_flag(&mut cursor, token, &["--limit", "-n"])? {
            set_once(&mut limit, value, "--limit")?;
            continue;
        }
        if let Some(value) = take_i64_flag(&mut cursor, token, &["--offset"])? {
            set_once(&mut offset, value, "--offset")?;
            continue;
        }
        if let Some(value) = take_str_flag(&mut cursor, token, &["--filter"])? {
            set_once(&mut filter, normalize_notes_filter(&value)?, "--filter")?;
            continue;
        }
        if let Some(value) = take_str_flag(&mut cursor, token, &["--from"])? {
            set_once(&mut from, value, "--from")?;
            continue;
        }
        if let Some(value) = take_str_flag(&mut cursor, token, &["--to"])? {
            set_once(&mut to, value, "--to")?;
            continue;
        }
        if token.starts_with('-') && token.len() > 1 {
            return Err(unknown_flag(token, "notes list"));
        }
        return Err(usage("notes list takes no positional arguments"));
    }
    validate_limit_offset(limit, offset)?;
    let tz_name = default_time_zone();
    let from_date = match &from {
        Some(value) => Some(resolve_date_or_keyword(value, &tz_name, "--from")?),
        None => None,
    };
    let to_date = match &to {
        Some(value) => Some(resolve_date_or_keyword(value, &tz_name, "--to")?),
        None => None,
    };
    if filter.as_deref() == Some("daily_dates") {
        let today = today_in_zone(&tz_name);
        let (range_from, range_to) = match (from_date, to_date) {
            (None, None) => (today - chrono::Duration::days(29), today),
            (Some(f), None) => (
                f,
                if f <= today {
                    today
                } else {
                    f + chrono::Duration::days(29)
                },
            ),
            (None, Some(t)) => (t - chrono::Duration::days(29), t),
            (Some(f), Some(t)) => (f, t),
        };
        if range_from > range_to {
            return Err(usage(format!(
                "invalid range: --from ({}) must be on or before --to ({})",
                range_from.format("%Y-%m-%d"),
                range_to.format("%Y-%m-%d")
            )));
        }
        from = Some(range_from.format("%Y-%m-%d").to_string());
        to = Some(range_to.format("%Y-%m-%d").to_string());
    } else if from.is_some() || to.is_some() {
        return Err(usage("notes list --from/--to require --filter daily_dates"));
    }
    let mut map = Map::new();
    insert_opt_str(&mut map, "filter", filter);
    insert_opt_str(&mut map, "from", from);
    insert_opt_str(&mut map, "to", to);
    insert_opt_i64(&mut map, "limit", limit);
    insert_opt_i64(&mut map, "offset", offset);
    Ok(tool_call("list_notes", map))
}

/// `notes search <QUERY>` -> `search_notes` (`SearchNotesIn`).
fn notes_search(rest: &[String]) -> Result<CliAction, CliError> {
    let mut cursor = ArgCursor::new(rest);
    let mut query_flag: Option<String> = None;
    let mut limit: Option<i64> = None;
    let mut offset: Option<i64> = None;
    let mut words: Vec<String> = Vec::new();
    while let Some(token) = cursor.next_arg() {
        if token == "--" {
            while let Some(extra) = cursor.next_arg() {
                words.push(extra.to_string());
            }
            break;
        }
        if let Some(value) = take_i64_flag(&mut cursor, token, &["--limit", "-n"])? {
            set_once(&mut limit, value, "--limit")?;
            continue;
        }
        if let Some(value) = take_i64_flag(&mut cursor, token, &["--offset"])? {
            set_once(&mut offset, value, "--offset")?;
            continue;
        }
        if let Some(value) = take_str_flag(&mut cursor, token, &["--query"])? {
            set_once(&mut query_flag, value, "--query")?;
            continue;
        }
        if token.starts_with('-') && token.len() > 1 {
            return Err(unknown_flag(token, "notes search"));
        }
        words.push(token.to_string());
    }
    validate_limit_offset(limit, offset)?;
    let query = match (query_flag, words.is_empty()) {
        (Some(flag), true) => flag,
        (Some(_), false) => {
            return Err(usage(
                "notes search: specify the query either with --query or positionally, not both",
            ))
        }
        (None, false) => words.join(" "),
        (None, true) => return Err(usage("notes search requires a <QUERY> argument")),
    };
    if query.trim().is_empty() {
        return Err(usage("notes search requires a <QUERY> argument"));
    }
    let mut map = Map::new();
    map.insert("query".to_string(), Value::String(query));
    insert_opt_i64(&mut map, "limit", limit);
    insert_opt_i64(&mut map, "offset", offset);
    Ok(tool_call("search_notes", map))
}

/// `notes get <NOTE_ID>` -> `get_note` (`GetNoteIn`).
fn notes_get(rest: &[String]) -> Result<CliAction, CliError> {
    let mut cursor = ArgCursor::new(rest);
    let mut note_id_flag: Option<String> = None;
    let mut positionals: Vec<String> = Vec::new();
    while let Some(token) = cursor.next_arg() {
        if token == "--" {
            while let Some(extra) = cursor.next_arg() {
                positionals.push(extra.to_string());
            }
            break;
        }
        if let Some(value) = take_str_flag(&mut cursor, token, &["--note-id"])? {
            set_once(
                &mut note_id_flag,
                require_non_empty(value, "--note-id")?,
                "--note-id",
            )?;
            continue;
        }
        if token.starts_with('-') && token.len() > 1 {
            return Err(unknown_flag(token, "notes get"));
        }
        positionals.push(token.to_string());
    }
    let note_id = one_positional_or_flag(note_id_flag, positionals, "note id", "notes get")?;
    let mut map = Map::new();
    map.insert("noteId".to_string(), Value::String(note_id));
    Ok(tool_call("get_note", map))
}

/// `notes daily <DATE>` -> `get_daily_note` (`GetDailyNoteIn`).
fn notes_daily(rest: &[String]) -> Result<CliAction, CliError> {
    let mut cursor = ArgCursor::new(rest);
    let mut date_flag: Option<String> = None;
    let mut positionals: Vec<String> = Vec::new();
    while let Some(token) = cursor.next_arg() {
        if token == "--" {
            while let Some(extra) = cursor.next_arg() {
                positionals.push(extra.to_string());
            }
            break;
        }
        if let Some(value) = take_str_flag(&mut cursor, token, &["--date"])? {
            set_once(&mut date_flag, value, "--date")?;
            continue;
        }
        if token.starts_with('-') && token.len() > 1 {
            return Err(unknown_flag(token, "notes daily"));
        }
        positionals.push(token.to_string());
    }
    let raw = if date_flag.is_none() && positionals.is_empty() {
        None
    } else {
        Some(one_positional_or_flag(
            date_flag,
            positionals,
            "date",
            "notes daily",
        )?)
    };
    let tz_name = default_time_zone();
    let date = match raw {
        Some(raw) => resolve_date_or_keyword(&raw, &tz_name, "<DATE>")?
            .format("%Y-%m-%d")
            .to_string(),
        None => today_in_zone(&tz_name).format("%Y-%m-%d").to_string(),
    };
    let mut map = Map::new();
    map.insert("date".to_string(), Value::String(date));
    Ok(tool_call("get_daily_note", map))
}

/// `notes create [--title <T> | <TITLE>] --body <B>` -> `create_note`
/// (`CreateNoteIn`); body words after a positional title are also
/// accepted as the body when no body flag is given.
fn notes_create(rest: &[String]) -> Result<CliAction, CliError> {
    let mut cursor = ArgCursor::new(rest);
    let mut title_flag: Option<String> = None;
    let mut body_inline: Option<String> = None;
    let mut body_file: Option<String> = None;
    let mut body_stdin: Option<bool> = None;
    let mut positionals: Vec<String> = Vec::new();
    while let Some(token) = cursor.next_arg() {
        if token == "--" {
            while let Some(extra) = cursor.next_arg() {
                positionals.push(extra.to_string());
            }
            break;
        }
        if let Some(value) = take_str_flag(&mut cursor, token, &["--title"])? {
            set_once(&mut title_flag, value, "--title")?;
            continue;
        }
        if let Some(value) = take_str_flag(&mut cursor, token, &["--body", "--content"])? {
            set_once(&mut body_inline, value, "--body")?;
            continue;
        }
        if let Some(value) = take_str_flag(&mut cursor, token, &["--body-file", "--content-file"])?
        {
            set_once(&mut body_file, value, "--body-file")?;
            continue;
        }
        if let Some(flag) =
            take_bool_flag(&mut cursor, token, &["--body-stdin", "--content-stdin"])?
        {
            set_once(&mut body_stdin, flag, "--body-stdin")?;
            continue;
        }
        if token.starts_with('-') && token.len() > 1 {
            return Err(unknown_flag(token, "notes create"));
        }
        positionals.push(token.to_string());
    }
    let (title, body_words): (String, Vec<String>) = match title_flag {
        Some(flag) => (flag, positionals),
        None => {
            let Some((first, rest_words)) = positionals.split_first() else {
                return Err(usage("notes create requires a title"));
            };
            (first.clone(), rest_words.to_vec())
        }
    };
    if title.trim().is_empty() {
        return Err(usage("notes create requires a title"));
    }
    let mut body = resolve_text_input(body_inline, body_file, body_stdin.unwrap_or(false), "body")?;
    if body.is_none() && !body_words.is_empty() {
        body = Some(body_words.join(" "));
    }
    let body = body.ok_or_else(|| {
        usage("notes create requires a body (--body, --body-file, or --body-stdin)")
    })?;
    let mut map = Map::new();
    map.insert("title".to_string(), Value::String(title));
    map.insert("body".to_string(), Value::String(body));
    Ok(tool_call("create_note", map))
}

/// `notes update <NOTE_ID> --expected-updated-at <TS> [...]` ->
/// `update_note` (`UpdateNoteIn`).
fn notes_update(rest: &[String]) -> Result<CliAction, CliError> {
    let mut cursor = ArgCursor::new(rest);
    let mut note_id_flag: Option<String> = None;
    let mut expected: Option<String> = None;
    let mut title: Option<String> = None;
    let mut body_inline: Option<String> = None;
    let mut body_file: Option<String> = None;
    let mut body_stdin: Option<bool> = None;
    let mut positionals: Vec<String> = Vec::new();
    while let Some(token) = cursor.next_arg() {
        if token == "--" {
            while let Some(extra) = cursor.next_arg() {
                positionals.push(extra.to_string());
            }
            break;
        }
        if let Some(value) = take_str_flag(&mut cursor, token, &["--note-id"])? {
            set_once(
                &mut note_id_flag,
                require_non_empty(value, "--note-id")?,
                "--note-id",
            )?;
            continue;
        }
        if let Some(value) = take_str_flag(
            &mut cursor,
            token,
            &[
                "--expected-updated-at",
                "--expected-revision",
                "--revision",
                "--expected",
            ],
        )? {
            set_once(&mut expected, value, "--expected-updated-at")?;
            continue;
        }
        if let Some(value) = take_str_flag(&mut cursor, token, &["--title"])? {
            set_once(&mut title, value, "--title")?;
            continue;
        }
        if let Some(value) = take_str_flag(&mut cursor, token, &["--body", "--content"])? {
            set_once(&mut body_inline, value, "--body")?;
            continue;
        }
        if let Some(value) = take_str_flag(&mut cursor, token, &["--body-file", "--content-file"])?
        {
            set_once(&mut body_file, value, "--body-file")?;
            continue;
        }
        if let Some(flag) =
            take_bool_flag(&mut cursor, token, &["--body-stdin", "--content-stdin"])?
        {
            set_once(&mut body_stdin, flag, "--body-stdin")?;
            continue;
        }
        if token.starts_with('-') && token.len() > 1 {
            return Err(unknown_flag(token, "notes update"));
        }
        positionals.push(token.to_string());
    }
    let note_id = one_positional_or_flag(note_id_flag, positionals, "note id", "notes update")?;
    let expected = expected
        .filter(|value| !value.is_empty())
        .ok_or_else(|| usage("notes update requires --expected-updated-at <TS>"))?;
    let body = resolve_text_input(body_inline, body_file, body_stdin.unwrap_or(false), "body")?;
    if title.is_none() && body.is_none() {
        return Err(usage(
            "notes update requires --title or a body (--body/--body-file/--body-stdin)",
        ));
    }
    let mut map = Map::new();
    map.insert("noteId".to_string(), Value::String(note_id));
    map.insert("expectedUpdatedAt".to_string(), Value::String(expected));
    insert_opt_str(&mut map, "title", title);
    insert_opt_str(&mut map, "body", body);
    Ok(tool_call("update_note", map))
}

/// `notes append-daily <DATE> --text <T> [...]` ->
/// `append_daily_note` (`AppendDailyNoteIn`; the field is `text`).
fn notes_append_daily(rest: &[String]) -> Result<CliAction, CliError> {
    let mut cursor = ArgCursor::new(rest);
    let mut date_flag: Option<String> = None;
    let mut expected: Option<String> = None;
    let mut inline_values: Vec<String> = Vec::new();
    let mut file_values: Vec<String> = Vec::new();
    let mut from_stdin: Option<bool> = None;
    let mut positionals: Vec<String> = Vec::new();
    while let Some(token) = cursor.next_arg() {
        if token == "--" {
            while let Some(extra) = cursor.next_arg() {
                positionals.push(extra.to_string());
            }
            break;
        }
        if let Some(value) = take_str_flag(&mut cursor, token, &["--date"])? {
            set_once(&mut date_flag, value, "--date")?;
            continue;
        }
        if let Some(value) = take_str_flag(
            &mut cursor,
            token,
            &[
                "--expected-updated-at",
                "--expected-revision",
                "--revision",
                "--expected",
            ],
        )? {
            set_once(&mut expected, value, "--expected-updated-at")?;
            continue;
        }
        if let Some(value) = take_str_flag(&mut cursor, token, &["--text", "--body", "--content"])?
        {
            inline_values.push(value);
            continue;
        }
        if let Some(value) = take_str_flag(
            &mut cursor,
            token,
            &["--text-file", "--body-file", "--content-file"],
        )? {
            file_values.push(value);
            continue;
        }
        if let Some(flag) = take_bool_flag(
            &mut cursor,
            token,
            &["--text-stdin", "--body-stdin", "--content-stdin"],
        )? {
            set_once(&mut from_stdin, flag, "--text-stdin")?;
            continue;
        }
        if token.starts_with('-') && token.len() > 1 {
            return Err(unknown_flag(token, "notes append-daily"));
        }
        positionals.push(token.to_string());
    }
    if inline_values.len() > 1 {
        return Err(usage(
            "notes append-daily: specify the text only once (--text/--body/--content)",
        ));
    }
    if file_values.len() > 1 {
        return Err(usage(
            "notes append-daily: specify the text file only once (--text-file/--body-file)",
        ));
    }
    let tz_name = default_time_zone();
    let resolve = |raw: &str| -> Result<String, CliError> {
        Ok(resolve_date_or_keyword(raw, &tz_name, "<DATE>")?
            .format("%Y-%m-%d")
            .to_string())
    };
    let (date, text_words) = match (date_flag, positionals.split_first()) {
        (Some(flag), Some((first, rest_words))) => {
            let flag_date = resolve(&flag)?;
            let first_date = resolve(first)?;
            if flag_date != first_date {
                return Err(usage(
                    "notes append-daily: specify the date either positionally or with --date, not both",
                ));
            }
            (flag_date, rest_words.to_vec())
        }
        (Some(flag), None) => (resolve(&flag)?, Vec::new()),
        (None, Some((first, rest_words))) => (resolve(first)?, rest_words.to_vec()),
        (None, None) => (
            today_in_zone(&tz_name).format("%Y-%m-%d").to_string(),
            Vec::new(),
        ),
    };
    let mut text = resolve_text_input(
        inline_values.into_iter().next(),
        file_values.into_iter().next(),
        from_stdin.unwrap_or(false),
        "text",
    )?;
    if text.is_none() && !text_words.is_empty() {
        text = Some(text_words.join(" "));
    }
    let text = text.ok_or_else(|| {
        usage("notes append-daily requires text (--text, --text-file, or --text-stdin)")
    })?;
    let mut map = Map::new();
    map.insert("date".to_string(), Value::String(date));
    map.insert("text".to_string(), Value::String(text));
    insert_opt_str(&mut map, "expectedUpdatedAt", expected);
    Ok(tool_call("append_daily_note", map))
}

/// `notes add --thread-id <T> --message-id <M> --date-label <L>`
/// `(--target-note-id <N> | --new-note-title <T>) [...]` ->
/// `add_to_note` (`AddToNoteIn`). Positionals fill thread, message,
/// then date label when the matching flags are absent.
fn notes_add(rest: &[String]) -> Result<CliAction, CliError> {
    let mut cursor = ArgCursor::new(rest);
    let mut thread_id: Option<String> = None;
    let mut message_id: Option<String> = None;
    let mut date_label: Option<String> = None;
    let mut target_note_id: Option<String> = None;
    let mut new_note_title: Option<String> = None;
    let mut expected: Option<String> = None;
    let mut quote: Option<String> = None;
    let mut draft_inline: Option<String> = None;
    let mut draft_file: Option<String> = None;
    let mut draft_stdin: Option<bool> = None;
    let mut include_source: Option<bool> = None;
    let mut positionals: Vec<String> = Vec::new();
    while let Some(token) = cursor.next_arg() {
        if token == "--" {
            while let Some(extra) = cursor.next_arg() {
                positionals.push(extra.to_string());
            }
            break;
        }
        if let Some(value) = take_str_flag(&mut cursor, token, &["--thread-id"])? {
            set_once(
                &mut thread_id,
                require_non_empty(value, "--thread-id")?,
                "--thread-id",
            )?;
            continue;
        }
        if let Some(value) = take_str_flag(&mut cursor, token, &["--message-id"])? {
            set_once(
                &mut message_id,
                require_non_empty(value, "--message-id")?,
                "--message-id",
            )?;
            continue;
        }
        if let Some(value) = take_str_flag(&mut cursor, token, &["--date-label", "--date"])? {
            set_once(&mut date_label, value, "--date-label")?;
            continue;
        }
        if let Some(value) = take_str_flag(&mut cursor, token, &["--target-note-id", "--note-id"])?
        {
            set_once(
                &mut target_note_id,
                require_non_empty(value, "--target-note-id")?,
                "--target-note-id",
            )?;
            continue;
        }
        if let Some(value) =
            take_str_flag(&mut cursor, token, &["--new-note-title", "--new-title"])?
        {
            set_once(&mut new_note_title, value, "--new-note-title")?;
            continue;
        }
        if let Some(value) = take_str_flag(
            &mut cursor,
            token,
            &[
                "--expected-updated-at",
                "--expected-revision",
                "--revision",
                "--expected",
            ],
        )? {
            set_once(&mut expected, value, "--expected-updated-at")?;
            continue;
        }
        if let Some(value) = take_str_flag(&mut cursor, token, &["--quote"])? {
            set_once(&mut quote, value, "--quote")?;
            continue;
        }
        if let Some(value) = take_str_flag(&mut cursor, token, &["--draft-body"])? {
            set_once(&mut draft_inline, value, "--draft-body")?;
            continue;
        }
        if let Some(value) = take_str_flag(&mut cursor, token, &["--draft-body-file"])? {
            set_once(&mut draft_file, value, "--draft-body-file")?;
            continue;
        }
        if let Some(flag) = take_bool_flag(&mut cursor, token, &["--draft-body-stdin"])? {
            set_once(&mut draft_stdin, flag, "--draft-body-stdin")?;
            continue;
        }
        if let Some(flag) = take_bool_flag(&mut cursor, token, &["--include-source"])? {
            set_once(&mut include_source, flag, "--include-source")?;
            continue;
        }
        if token.starts_with('-') && token.len() > 1 {
            return Err(unknown_flag(token, "notes add"));
        }
        positionals.push(token.to_string());
    }
    let mut slots = [&mut thread_id, &mut message_id, &mut date_label];
    fill_positional_slots(&mut slots, &positionals, "notes add")?;
    let thread_id = thread_id
        .filter(|value| !value.is_empty())
        .ok_or_else(|| usage("notes add requires --thread-id <THREAD_ID>"))?;
    let message_id = message_id
        .filter(|value| !value.is_empty())
        .ok_or_else(|| usage("notes add requires --message-id <MESSAGE_ID>"))?;
    let date_label = date_label
        .filter(|value| !value.is_empty())
        .ok_or_else(|| usage("notes add requires --date-label <LABEL>"))?;
    match (&target_note_id, &new_note_title) {
        (Some(_), Some(_)) | (None, None) => {
            return Err(usage(
                "notes add requires exactly one of --target-note-id or --new-note-title",
            ))
        }
        (None, Some(_)) if expected.is_some() => {
            return Err(usage(
                "notes add: --expected-updated-at must be omitted when creating a new note",
            ))
        }
        _ => {}
    }
    let draft_body = resolve_text_input(
        draft_inline,
        draft_file,
        draft_stdin.unwrap_or(false),
        "draft-body",
    )?;
    let mut map = Map::new();
    insert_opt_str(&mut map, "targetNoteId", target_note_id);
    insert_opt_str(&mut map, "newNoteTitle", new_note_title);
    insert_opt_str(&mut map, "expectedUpdatedAt", expected);
    map.insert("threadId".to_string(), Value::String(thread_id));
    map.insert("messageId".to_string(), Value::String(message_id));
    insert_opt_str(&mut map, "quote", quote);
    insert_opt_str(&mut map, "draftBody", draft_body);
    insert_opt_bool(&mut map, "includeSource", include_source);
    map.insert("dateLabel".to_string(), Value::String(date_label));
    Ok(tool_call("add_to_note", map))
}

fn split_attendees(values: Vec<String>) -> Vec<String> {
    let mut out = Vec::new();
    for value in values {
        for part in value.split(',') {
            let part = part.trim();
            if !part.is_empty() {
                out.push(part.to_string());
            }
        }
    }
    out
}

/// Fills range slots from positionals in `from, to, timeZone` order,
/// skipping slots already set by flags; leftover positionals error.
fn fill_range_slots(
    from: &mut Option<String>,
    to: &mut Option<String>,
    time_zone: &mut Option<String>,
    positionals: &[String],
    context: &str,
) -> Result<(), CliError> {
    let mut slots = [&mut *from, &mut *to, &mut *time_zone];
    fill_positional_slots(&mut slots, positionals, context)
}

/// Converts a `YYYY-MM-DD` date at local `00:00:00` in `tz` to an
/// RFC 3339 UTC timestamp string. Unknown zone names fall back to UTC.
fn date_start_rfc3339(date: NaiveDate, tz_name: &str, flag: &str) -> Result<String, CliError> {
    use chrono::TimeZone as _;
    let tz: chrono_tz::Tz = tz_name.parse().unwrap_or(chrono_tz::Tz::UTC);
    let naive = date
        .and_hms_opt(0, 0, 0)
        .ok_or_else(|| usage(format!("invalid date for {flag}")))?;
    let dt = match tz.from_local_datetime(&naive) {
        chrono::LocalResult::Single(dt) => dt,
        // Match compatible disambiguation: choose the earlier instant on fall-back.
        chrono::LocalResult::Ambiguous(earliest, _) => earliest,
        // Spring-forward gap at midnight (e.g. America/Havana): step forward to
        // the first valid local instant on that date.
        chrono::LocalResult::None => (1..=180)
            .find_map(|mins| {
                let candidate = naive + chrono::Duration::minutes(mins);
                match tz.from_local_datetime(&candidate) {
                    chrono::LocalResult::Single(dt) => Some(dt),
                    chrono::LocalResult::Ambiguous(earliest, _) => Some(earliest),
                    chrono::LocalResult::None => None,
                }
            })
            .ok_or_else(|| usage(format!("invalid date for {flag} in time zone '{tz_name}'")))?,
    };
    Ok(dt
        .with_timezone(&chrono::Utc)
        .to_rfc3339_opts(chrono::SecondsFormat::Secs, true))
}

/// Presets shared by `calendar list` and `calendar availability`.
#[derive(Default)]
struct CalendarRangeOptions {
    from: Option<String>,
    to: Option<String>,
    time_zone: Option<String>,
    today: Option<bool>,
    yesterday: Option<bool>,
    week: Option<bool>,
    days: Option<i64>,
}

/// The calendar date for a date-like range bound (the keywords
/// `today`/`tomorrow`/`yesterday` or a strict `YYYY-MM-DD`), or
/// `None` for datetime bounds.
fn range_bound_date(raw: &str, tz_name: &str, flag: &str) -> Result<Option<NaiveDate>, CliError> {
    let trimmed = raw.trim();
    match trimmed.to_ascii_lowercase().as_str() {
        "today" | "tomorrow" | "yesterday" => {
            Ok(Some(resolve_date_or_keyword(trimmed, tz_name, flag)?))
        }
        _ if validate_date(trimmed, flag).is_ok() => {
            let date = NaiveDate::parse_from_str(trimmed, "%Y-%m-%d")
                .map_err(|_| usage(format!("invalid date for {flag}: '{raw}'")))?;
            Ok(Some(date))
        }
        _ => Ok(None),
    }
}

/// Parses `--from`/`--to` as RFC 3339, a keyword or `YYYY-MM-DD`
/// date, or a local `YYYY-MM-DDTHH:MM` / `YYYY-MM-DD HH:MM`
/// datetime in `tz_name`. For date-like bounds, `is_end` selects
/// the start of the NEXT day so a range like `--from 2026-12-28
/// --to 2026-12-28` covers the entire day.
fn parse_range_bound(
    raw: &str,
    tz_name: &str,
    is_end: bool,
    flag: &str,
) -> Result<(String, chrono::DateTime<chrono::Utc>), CliError> {
    if let Some(mut date) = range_bound_date(raw, tz_name, flag)? {
        if is_end {
            date += chrono::Duration::days(1);
        }
        let rfc = date_start_rfc3339(date, tz_name, flag)?;
        let parsed = chrono::DateTime::parse_from_rfc3339(&rfc)
            .map_err(|_| usage(format!("invalid date for {flag}: '{raw}'")))?
            .with_timezone(&chrono::Utc);
        return Ok((rfc, parsed));
    }
    if let Ok(parsed) = chrono::DateTime::parse_from_rfc3339(raw.trim()) {
        return Ok((raw.trim().to_string(), parsed.with_timezone(&chrono::Utc)));
    }
    if let Ok((text, utc)) = parse_local_or_rfc3339(raw.trim(), tz_name, flag) {
        return Ok((text, utc));
    }
    Err(usage(format!(
        "invalid timestamp for {flag}: '{raw}' (expected RFC 3339, YYYY-MM-DD, \
         today/tomorrow/yesterday, or YYYY-MM-DDTHH:MM)"
    )))
}

/// Resolves optional `calendar list` / `calendar availability` range
/// flags with sensible defaults: next 7 days in the system timezone
/// when omitted, supporting `--today`, `--week`, `--days <N>`, and
/// `YYYY-MM-DD` bounds.
fn resolve_calendar_range(
    opts: CalendarRangeOptions,
    context: &str,
) -> Result<(String, String, String), CliError> {
    let today_set = opts.today == Some(true);
    let yesterday_set = opts.yesterday == Some(true);
    let week_set = opts.week == Some(true);
    let days_set = opts.days.is_some();
    let presets = usize::from(today_set)
        + usize::from(yesterday_set)
        + usize::from(week_set)
        + usize::from(days_set);
    if presets > 1 {
        return Err(usage(format!(
            "{context}: specify at most one of --today, --yesterday, --week, or --days"
        )));
    }
    if let Some(days) = opts.days {
        if !(1..=365).contains(&days) {
            return Err(usage(format!(
                "{context}: --days must be between 1 and 365, got {days}"
            )));
        }
    }
    if (today_set || yesterday_set || week_set) && (opts.from.is_some() || opts.to.is_some()) {
        return Err(usage(format!(
            "{context}: --today, --yesterday, and --week cannot be combined with --from or --to"
        )));
    }
    if days_set && opts.to.is_some() {
        return Err(usage(format!(
            "{context}: --days cannot be combined with --to"
        )));
    }
    let time_zone = match opts.time_zone {
        Some(tz) if !tz.trim().is_empty() => tz,
        Some(_) => return Err(usage(format!("{context} requires a non-empty --time-zone"))),
        None => default_time_zone(),
    };
    let span_days = if today_set || yesterday_set {
        1
    } else if let Some(days) = opts.days {
        days
    } else {
        7
    };
    let today = today_in_zone(&time_zone);
    let start_date = if yesterday_set {
        today - chrono::Duration::days(1)
    } else {
        today
    };
    let today_start = date_start_rfc3339(start_date, &time_zone, "--from")?;
    let today_utc = chrono::DateTime::parse_from_rfc3339(&today_start)
        .map_err(|_| usage("could not compute start of today"))?
        .with_timezone(&chrono::Utc);

    let (from_str, from_utc, to_str, to_utc) = match (opts.from, opts.to) {
        (None, None) => {
            let end_str = date_start_rfc3339(
                start_date + chrono::Duration::days(span_days),
                &time_zone,
                "--to",
            )?;
            let end_utc = chrono::DateTime::parse_from_rfc3339(&end_str)
                .map_err(|_| usage("could not compute range end"))?
                .with_timezone(&chrono::Utc);
            (today_start, today_utc, end_str, end_utc)
        }
        (Some(raw_from), Some(raw_to)) => {
            let (f, f_utc) = parse_range_bound(&raw_from, &time_zone, false, "--from")?;
            let (t, t_utc) = parse_range_bound(&raw_to, &time_zone, true, "--to")?;
            (f, f_utc, t, t_utc)
        }
        (Some(raw_from), None) => {
            let (f, f_utc) = parse_range_bound(&raw_from, &time_zone, false, "--from")?;
            let (t, t_utc) =
                if let Some(from_date) = range_bound_date(&raw_from, &time_zone, "--from")? {
                    let t = date_start_rfc3339(
                        from_date + chrono::Duration::days(span_days),
                        &time_zone,
                        "--to",
                    )?;
                    let t_utc = chrono::DateTime::parse_from_rfc3339(&t)
                        .map_err(|_| usage("could not compute range end"))?
                        .with_timezone(&chrono::Utc);
                    (t, t_utc)
                } else {
                    let t_utc = f_utc + chrono::Duration::days(span_days);
                    (
                        t_utc.to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
                        t_utc,
                    )
                };
            (f, f_utc, t, t_utc)
        }
        (None, Some(raw_to)) => {
            let (t, t_utc) = parse_range_bound(&raw_to, &time_zone, true, "--to")?;
            let (f, f_utc) = if today_utc < t_utc {
                (today_start, today_utc)
            } else {
                let f_utc = t_utc - chrono::Duration::days(7);
                (
                    f_utc.to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
                    f_utc,
                )
            };
            (f, f_utc, t, t_utc)
        }
    };
    if from_utc >= to_utc {
        return Err(usage(format!(
            "{context}: range start ({from_str}) must be before range end ({to_str})"
        )));
    }
    Ok((from_str, to_str, time_zone))
}

/// `calendar list` -> `list_events` (`ListEventsIn`). Defaults to
/// the next 7 days in the system timezone when omitted.
fn calendar_list(rest: &[String]) -> Result<CliAction, CliError> {
    let mut cursor = ArgCursor::new(rest);
    let mut opts = CalendarRangeOptions::default();
    let mut positionals: Vec<String> = Vec::new();
    let mut after_dashes = false;
    while let Some(token) = cursor.next_arg() {
        if after_dashes {
            positionals.push(token.to_string());
            continue;
        }
        if token == "--" {
            after_dashes = true;
            continue;
        }
        if let Some(flag) = take_bool_flag(&mut cursor, token, &["--today"])? {
            set_once(&mut opts.today, flag, "--today")?;
            continue;
        }
        if let Some(flag) = take_bool_flag(&mut cursor, token, &["--yesterday"])? {
            set_once(&mut opts.yesterday, flag, "--yesterday")?;
            continue;
        }
        if let Some(flag) = take_bool_flag(&mut cursor, token, &["--week"])? {
            set_once(&mut opts.week, flag, "--week")?;
            continue;
        }
        if let Some(value) = take_i64_flag(&mut cursor, token, &["--days"])? {
            set_once(&mut opts.days, value, "--days")?;
            continue;
        }
        if let Some(value) = take_str_flag(
            &mut cursor,
            token,
            &["--from", "--time-min", "--start", "--range-start"],
        )? {
            set_once(&mut opts.from, value, "--from")?;
            continue;
        }
        if let Some(value) = take_str_flag(
            &mut cursor,
            token,
            &["--to", "--time-max", "--end", "--range-end"],
        )? {
            set_once(&mut opts.to, value, "--to")?;
            continue;
        }
        if let Some(value) =
            take_str_flag(&mut cursor, token, &["--time-zone", "--timezone", "--tz"])?
        {
            set_once(
                &mut opts.time_zone,
                require_non_empty(value, "--time-zone")?,
                "--time-zone",
            )?;
            continue;
        }
        if token.starts_with('-') && token.len() > 1 {
            return Err(unknown_flag(token, "calendar list"));
        }
        positionals.push(token.to_string());
    }
    fill_range_slots(
        &mut opts.from,
        &mut opts.to,
        &mut opts.time_zone,
        &positionals,
        "calendar list",
    )?;
    let (from, to, time_zone) = resolve_calendar_range(opts, "calendar list")?;
    let mut map = Map::new();
    map.insert("timeMin".to_string(), Value::String(from));
    map.insert("timeMax".to_string(), Value::String(to));
    map.insert("timeZone".to_string(), Value::String(time_zone));
    Ok(tool_call("list_events", map))
}

/// `WorkingWindowIn` only derives `Deserialize` upstream; this impl
/// lets `--working-window-json` re-emit the typed value so unknown
/// keys in the caller's JSON are dropped.
impl serde::Serialize for crate::mcp::schema::WorkingWindowIn {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeMap;
        let mut map = serializer.serialize_map(None)?;
        map.serialize_entry("weekday", &self.weekday)?;
        map.serialize_entry("start", &self.start)?;
        map.serialize_entry("end", &self.end)?;
        map.end()
    }
}

/// Parses `--working-window <weekday>:<start>-<end>` into a
/// `WorkingWindowIn` object (`{weekday, start, end}`).
fn parse_working_window(raw: &str) -> Result<Value, CliError> {
    let invalid = || {
        usage(format!(
            "invalid --working-window '{raw}': expected <weekday>:<HH:MM>-<HH:MM>, e.g. 1:09:00-17:00"
        ))
    };
    let (weekday_raw, span) = raw.split_once(':').ok_or_else(invalid)?;
    let weekday: i64 = weekday_raw.parse().map_err(|_| invalid())?;
    if !(0..=6).contains(&weekday) {
        return Err(invalid());
    }
    let (start, end) = span.split_once('-').ok_or_else(invalid)?;
    if !start.contains(':') || !end.contains(':') {
        return Err(invalid());
    }
    let mut window = Map::new();
    window.insert("weekday".to_string(), Value::from(weekday));
    window.insert("start".to_string(), Value::String(start.to_string()));
    window.insert("end".to_string(), Value::String(end.to_string()));
    Ok(Value::Object(window))
}

/// `calendar availability` -> `find_availability`
/// (`FindAvailabilityIn`). Defaults to the next 7 days in the system
/// timezone when omitted.
fn calendar_availability(rest: &[String]) -> Result<CliAction, CliError> {
    let mut cursor = ArgCursor::new(rest);
    let mut opts = CalendarRangeOptions::default();
    let mut attendees_raw: Vec<String> = Vec::new();
    let mut duration: Option<i64> = None;
    let mut slot_increment: Option<i64> = None;
    let mut drive_buffer: Option<i64> = None;
    let mut in_person: Option<bool> = None;
    let mut windows: Vec<Value> = Vec::new();
    let mut positionals: Vec<String> = Vec::new();
    let mut after_dashes = false;
    while let Some(token) = cursor.next_arg() {
        if after_dashes {
            positionals.push(token.to_string());
            continue;
        }
        if token == "--" {
            after_dashes = true;
            continue;
        }
        if let Some(flag) = take_bool_flag(&mut cursor, token, &["--today"])? {
            set_once(&mut opts.today, flag, "--today")?;
            continue;
        }
        if let Some(flag) = take_bool_flag(&mut cursor, token, &["--yesterday"])? {
            set_once(&mut opts.yesterday, flag, "--yesterday")?;
            continue;
        }
        if let Some(flag) = take_bool_flag(&mut cursor, token, &["--week"])? {
            set_once(&mut opts.week, flag, "--week")?;
            continue;
        }
        if let Some(value) = take_i64_flag(&mut cursor, token, &["--days"])? {
            set_once(&mut opts.days, value, "--days")?;
            continue;
        }
        if let Some(value) = take_i64_flag(&mut cursor, token, &["--duration-minutes"])? {
            set_once(&mut duration, value, "--duration-minutes")?;
            continue;
        }
        if let Some(value) = take_i64_flag(&mut cursor, token, &["--slot-increment-minutes"])? {
            set_once(&mut slot_increment, value, "--slot-increment-minutes")?;
            continue;
        }
        if let Some(value) = take_i64_flag(&mut cursor, token, &["--drive-time-buffer-minutes"])? {
            set_once(&mut drive_buffer, value, "--drive-time-buffer-minutes")?;
            continue;
        }
        if let Some(flag) = take_bool_flag(&mut cursor, token, &["--in-person"])? {
            set_once(&mut in_person, flag, "--in-person")?;
            continue;
        }
        if let Some(value) = take_str_flag(
            &mut cursor,
            token,
            &["--from", "--range-start", "--start", "--time-min"],
        )? {
            set_once(&mut opts.from, value, "--from")?;
            continue;
        }
        if let Some(value) = take_str_flag(
            &mut cursor,
            token,
            &["--to", "--range-end", "--end", "--time-max"],
        )? {
            set_once(&mut opts.to, value, "--to")?;
            continue;
        }
        if let Some(value) =
            take_str_flag(&mut cursor, token, &["--time-zone", "--timezone", "--tz"])?
        {
            set_once(
                &mut opts.time_zone,
                require_non_empty(value, "--time-zone")?,
                "--time-zone",
            )?;
            continue;
        }
        if let Some(value) = take_str_flag(&mut cursor, token, &["--attendee", "--attendees"])? {
            attendees_raw.push(value);
            continue;
        }
        if let Some(value) = take_str_flag(&mut cursor, token, &["--working-window"])? {
            windows.push(parse_working_window(&value)?);
            continue;
        }
        if let Some(value) = take_str_flag(&mut cursor, token, &["--working-window-json"])? {
            let parsed: Value = serde_json::from_str(&value)
                .map_err(|_| usage("--working-window-json is not valid JSON"))?;
            let typed = serde_json::from_value::<crate::mcp::schema::WorkingWindowIn>(parsed)
                .map_err(|_| {
                    usage("--working-window-json must have weekday (0-6), start, and end")
                })?;
            if !(0..=6).contains(&typed.weekday) {
                return Err(usage(
                    "--working-window-json weekday must be between 0 and 6",
                ));
            }
            let typed_value = serde_json::to_value(&typed).map_err(|_| {
                usage("--working-window-json must have weekday (0-6), start, and end")
            })?;
            windows.push(typed_value);
            continue;
        }
        if token.starts_with('-') && token.len() > 1 {
            return Err(unknown_flag(token, "calendar availability"));
        }
        positionals.push(token.to_string());
    }
    fill_range_slots(
        &mut opts.from,
        &mut opts.to,
        &mut opts.time_zone,
        &positionals,
        "calendar availability",
    )?;
    let (from, to, time_zone) = resolve_calendar_range(opts, "calendar availability")?;
    validate_non_negative(duration, "--duration-minutes")?;
    validate_non_negative(slot_increment, "--slot-increment-minutes")?;
    validate_non_negative(drive_buffer, "--drive-time-buffer-minutes")?;
    let mut map = Map::new();
    map.insert("rangeStart".to_string(), Value::String(from));
    map.insert("rangeEnd".to_string(), Value::String(to));
    map.insert("timeZone".to_string(), Value::String(time_zone));
    insert_opt_str_vec(&mut map, "attendees", split_attendees(attendees_raw));
    insert_opt_i64(&mut map, "durationMinutes", duration);
    insert_opt_i64(&mut map, "slotIncrementMinutes", slot_increment);
    insert_opt_i64(&mut map, "driveTimeBufferMinutes", drive_buffer);
    if !windows.is_empty() {
        map.insert("workingWindows".to_string(), Value::Array(windows));
    }
    insert_opt_bool(&mut map, "inPerson", in_person);
    Ok(tool_call("find_availability", map))
}

/// Shared `calendar create` / `calendar update` editable fields.
/// `update_event` replaces fields in full, so title/start/end are
/// required for both (`CreateEventIn` / `UpdateEventIn`).
#[derive(Default)]
struct EventFields {
    account: Option<String>,
    calendar: Option<String>,
    title_flag: Option<String>,
    start: Option<String>,
    end: Option<String>,
    time_zone: Option<String>,
    duration_minutes: Option<i64>,
    all_day: Option<bool>,
    location: Option<String>,
    description: Option<String>,
    attendees_raw: Vec<String>,
    stage: Option<bool>,
    reason: Option<String>,
    event_id_flag: Option<String>,
    positionals: Vec<String>,
}

fn collect_event_fields(
    rest: &[String],
    context: &str,
    update: bool,
) -> Result<EventFields, CliError> {
    let mut cursor = ArgCursor::new(rest);
    let mut fields = EventFields::default();
    while let Some(token) = cursor.next_arg() {
        if token == "--" {
            while let Some(extra) = cursor.next_arg() {
                fields.positionals.push(extra.to_string());
            }
            break;
        }
        if let Some(value) = take_str_flag(&mut cursor, token, &["--title"])? {
            set_once(&mut fields.title_flag, value, "--title")?;
            continue;
        }
        if let Some(value) = take_str_flag(&mut cursor, token, &["--start"])? {
            set_once(&mut fields.start, value, "--start")?;
            continue;
        }
        if let Some(value) = take_str_flag(&mut cursor, token, &["--end"])? {
            set_once(&mut fields.end, value, "--end")?;
            continue;
        }
        if let Some(value) =
            take_str_flag(&mut cursor, token, &["--time-zone", "--timezone", "--tz"])?
        {
            set_once(
                &mut fields.time_zone,
                require_non_empty(value, "--time-zone")?,
                "--time-zone",
            )?;
            continue;
        }
        if let Some(value) = take_str_flag(&mut cursor, token, &["--duration"])? {
            set_once(
                &mut fields.duration_minutes,
                parse_duration_minutes(&value, "--duration")?,
                "--duration",
            )?;
            continue;
        }
        if let Some(value) = take_str_flag(&mut cursor, token, &["--duration-minutes"])? {
            set_once(
                &mut fields.duration_minutes,
                parse_duration_minutes(&value, "--duration-minutes")?,
                "--duration-minutes",
            )?;
            continue;
        }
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
        if let Some(value) = take_str_flag(&mut cursor, token, &["--calendar", "--calendar-id"])? {
            set_once(
                &mut fields.calendar,
                require_non_empty(value, "--calendar")?,
                "--calendar",
            )?;
            continue;
        }
        if let Some(value) = take_str_flag(&mut cursor, token, &["--location"])? {
            set_once(&mut fields.location, value, "--location")?;
            continue;
        }
        if let Some(value) = take_str_flag(&mut cursor, token, &["--description"])? {
            set_once(&mut fields.description, value, "--description")?;
            continue;
        }
        if let Some(value) = take_str_flag(&mut cursor, token, &["--attendee", "--attendees"])? {
            fields.attendees_raw.push(value);
            continue;
        }
        if let Some(flag) = take_bool_flag(&mut cursor, token, &["--all-day"])? {
            set_once(&mut fields.all_day, flag, "--all-day")?;
            continue;
        }
        if let Some(flag) = take_bool_flag(&mut cursor, token, &["--stage"])? {
            set_once(&mut fields.stage, flag, "--stage")?;
            continue;
        }
        if let Some(value) = take_str_flag(&mut cursor, token, &["--reason"])? {
            set_once(&mut fields.reason, value, "--reason")?;
            continue;
        }
        if update {
            if let Some(value) = take_str_flag(&mut cursor, token, &["--event-id"])? {
                set_once(
                    &mut fields.event_id_flag,
                    require_non_empty(value, "--event-id")?,
                    "--event-id",
                )?;
                continue;
            }
        }
        if token.starts_with('-') && token.len() > 1 {
            return Err(unknown_flag(token, context));
        }
        fields.positionals.push(token.to_string());
    }
    Ok(fields)
}

/// One resolved event bound: the string emitted to the tool plus
/// its UTC instant for ordering checks and duration arithmetic.
struct ResolvedBound {
    text: String,
    utc: chrono::DateTime<chrono::Utc>,
}

/// Resolves a `--start`/`--end` value. All-day bounds accept a
/// keyword or strict `YYYY-MM-DD` date (emitted as-is) or an RFC
/// 3339 timestamp; timed bounds accept RFC 3339 (verbatim) or a
/// local `YYYY-MM-DD[T ]HH:MM[:SS]` datetime in `tz_name` (emitted
/// as RFC 3339 in that zone).
fn resolve_event_bound(
    raw: &str,
    all_day: bool,
    tz_name: &str,
    flag: &str,
) -> Result<ResolvedBound, CliError> {
    let trimmed = raw.trim();
    if all_day {
        if let Some(date) = range_bound_date(trimmed, tz_name, flag)? {
            let rfc = date_start_rfc3339(date, tz_name, flag)?;
            let utc = chrono::DateTime::parse_from_rfc3339(&rfc)
                .map_err(|_| usage(format!("invalid date for {flag}: '{raw}'")))?
                .with_timezone(&chrono::Utc);
            return Ok(ResolvedBound {
                text: date.format("%Y-%m-%d").to_string(),
                utc,
            });
        }
        return Err(usage(format!(
            "invalid date for {flag}: '{raw}' (expected YYYY-MM-DD, today, tomorrow, or yesterday)"
        )));
    }
    let (text, utc) = parse_local_or_rfc3339(trimmed, tz_name, flag)?;
    Ok(ResolvedBound { text, utc })
}

fn insert_event_fields(
    map: &mut Map<String, Value>,
    fields: EventFields,
    title: String,
    create: bool,
) -> Result<(), CliError> {
    let tz_name = fields.time_zone.clone().unwrap_or_else(default_time_zone);
    let all_day = fields.all_day == Some(true);
    if fields.duration_minutes.is_some() && fields.end.is_some() {
        return Err(usage("--duration cannot be combined with --end"));
    }
    if fields.duration_minutes.is_some() && all_day {
        return Err(usage("--duration cannot be combined with --all-day"));
    }
    let start_raw = fields
        .start
        .clone()
        .filter(|value| !value.trim().is_empty())
        .ok_or_else(|| usage("calendar event requires --start <RFC3339|YYYY-MM-DD>"))?;
    let start = resolve_event_bound(&start_raw, all_day, &tz_name, "--start")?;
    let end = match (&fields.end, fields.duration_minutes) {
        (Some(end_raw), _) => resolve_event_bound(end_raw, all_day, &tz_name, "--end")?,
        (None, Some(minutes)) => {
            let end_utc = start.utc + chrono::Duration::minutes(minutes);
            ResolvedBound {
                text: end_utc.to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
                utc: end_utc,
            }
        }
        (None, None) if create && all_day => {
            let date = range_bound_date(&start_raw, &tz_name, "--start")?.ok_or_else(|| {
                usage("invalid date for --start (expected YYYY-MM-DD or keyword)")
            })?;
            let end_date = date + chrono::Duration::days(1);
            let rfc = date_start_rfc3339(end_date, &tz_name, "--end")?;
            let end_utc = chrono::DateTime::parse_from_rfc3339(&rfc)
                .map_err(|_| usage("could not compute default event end"))?
                .with_timezone(&chrono::Utc);
            ResolvedBound {
                text: end_date.format("%Y-%m-%d").to_string(),
                utc: end_utc,
            }
        }
        (None, None) if create => {
            let end_utc = start.utc + chrono::Duration::minutes(30);
            ResolvedBound {
                text: end_utc.to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
                utc: end_utc,
            }
        }
        (None, None) => {
            return Err(usage(
                "calendar event requires --end <RFC3339|YYYY-MM-DD> (or --duration)",
            ))
        }
    };
    if start.utc >= end.utc {
        return Err(usage(format!(
            "--start ({}) must be before --end ({})",
            start.text, end.text
        )));
    }
    insert_opt_str(map, "accountId", fields.account);
    insert_opt_str(map, "calendarId", fields.calendar);
    map.insert("title".to_string(), Value::String(title));
    map.insert("start".to_string(), Value::String(start.text));
    map.insert("end".to_string(), Value::String(end.text));
    insert_opt_bool(map, "allDay", fields.all_day);
    insert_opt_str(map, "location", fields.location);
    insert_opt_str(map, "description", fields.description);
    insert_opt_str_vec(map, "attendees", split_attendees(fields.attendees_raw));
    // --stage emits stageForReview: true (organize-level staging).
    insert_opt_bool(map, "stageForReview", fields.stage);
    insert_opt_str(map, "reason", fields.reason);
    Ok(())
}

/// `calendar create` -> `create_event` (`CreateEventIn`).
fn calendar_create(rest: &[String]) -> Result<CliAction, CliError> {
    let fields = collect_event_fields(rest, "calendar create", false)?;
    let title =
        match (fields.title_flag.clone(), fields.positionals.is_empty()) {
            (Some(flag), true) => flag,
            (Some(_), false) => return Err(usage(
                "calendar create: specify the title either with --title or positionally, not both",
            )),
            (None, false) => fields.positionals.join(" "),
            (None, true) => return Err(usage("calendar create requires a title")),
        };
    if title.trim().is_empty() {
        return Err(usage("calendar create requires a title"));
    }
    let mut map = Map::new();
    insert_event_fields(&mut map, fields, title, true)?;
    Ok(tool_call("create_event", map))
}

/// `calendar update <EVENT_ID> --title .. --start .. --end ..`
/// -> `update_event` (`UpdateEventIn` replaces fields in full).
fn calendar_update(rest: &[String]) -> Result<CliAction, CliError> {
    let fields = collect_event_fields(rest, "calendar update", true)?;
    // First positional is the event id; the rest is not a title
    // fallback because title is a required flag-shaped field here.
    let (event_id, extra) = match fields.positionals.split_first() {
        Some((first, rest_words)) => (Some(first.clone()), rest_words.to_vec()),
        None => (None, Vec::new()),
    };
    if !extra.is_empty() {
        return Err(usage(
            "calendar update takes a single <EVENT_ID> positional (title via --title)",
        ));
    }
    let event_id = one_positional_or_flag(
        fields.event_id_flag.clone(),
        event_id.into_iter().collect(),
        "event id",
        "calendar update",
    )?;
    let title = fields
        .title_flag
        .clone()
        .filter(|value| !value.trim().is_empty())
        .ok_or_else(|| usage("calendar update requires --title <TITLE>"))?;
    let mut map = Map::new();
    map.insert("eventId".to_string(), Value::String(event_id));
    insert_event_fields(&mut map, fields, title, false)?;
    Ok(tool_call("update_event", map))
}

fn normalize_response(raw: &str) -> Result<String, CliError> {
    match raw {
        "accepted" | "declined" | "tentative" => Ok(raw.to_string()),
        other => Err(usage(format!(
            "invalid response '{other}': expected accepted, declined, or tentative"
        ))),
    }
}

/// `calendar respond <EVENT_ID> <RESPONSE>` -> `respond_to_event`
/// (`RespondToEventIn`).
fn calendar_respond(rest: &[String]) -> Result<CliAction, CliError> {
    let mut cursor = ArgCursor::new(rest);
    let mut account: Option<String> = None;
    let mut calendar: Option<String> = None;
    let mut event_id_flag: Option<String> = None;
    let mut response_flag: Option<String> = None;
    let mut positionals: Vec<String> = Vec::new();
    let mut after_dashes = false;
    while let Some(token) = cursor.next_arg() {
        if after_dashes {
            positionals.push(token.to_string());
            continue;
        }
        if token == "--" {
            after_dashes = true;
            continue;
        }
        if let Some(value) =
            take_str_flag(&mut cursor, token, &["--account", "--account-id", "-a"])?
        {
            set_once(
                &mut account,
                require_non_empty(value, "--account")?,
                "--account",
            )?;
            continue;
        }
        if let Some(value) = take_str_flag(&mut cursor, token, &["--calendar", "--calendar-id"])? {
            set_once(
                &mut calendar,
                require_non_empty(value, "--calendar")?,
                "--calendar",
            )?;
            continue;
        }
        if let Some(value) = take_str_flag(&mut cursor, token, &["--event-id"])? {
            set_once(
                &mut event_id_flag,
                require_non_empty(value, "--event-id")?,
                "--event-id",
            )?;
            continue;
        }
        if let Some(value) = take_str_flag(&mut cursor, token, &["--response"])? {
            set_once(&mut response_flag, value, "--response")?;
            continue;
        }
        if token.starts_with('-') && token.len() > 1 {
            return Err(unknown_flag(token, "calendar respond"));
        }
        positionals.push(token.to_string());
    }
    let (event_id, response_raw): (String, String) = match event_id_flag.clone() {
        Some(event_id) => {
            if positionals.len() > 1 {
                return Err(usage(
                    "calendar respond takes at most one <RESPONSE> positional with --event-id",
                ));
            }
            let response = match (response_flag.clone(), positionals.into_iter().next()) {
                (Some(flag), Some(pos)) if flag != pos => {
                    return Err(usage(
                        "calendar respond: specify the response either positionally or with --response, not both",
                    ))
                }
                (Some(flag), _) => flag,
                (None, Some(pos)) => pos,
                (None, None) => {
                    return Err(usage(
                        "calendar respond requires <RESPONSE> (accepted, declined, or tentative)",
                    ))
                }
            };
            (event_id, response)
        }
        None => {
            if positionals.is_empty() {
                return Err(usage("calendar respond requires a <EVENT_ID> argument"));
            }
            if positionals.len() > 2 {
                return Err(usage(
                    "calendar respond takes at most <EVENT_ID> and <RESPONSE> positionals",
                ));
            }
            let response = match (response_flag.clone(), positionals.get(1)) {
                (Some(_), Some(_)) => {
                    return Err(usage(
                        "calendar respond: specify the response either positionally or with --response, not both",
                    ))
                }
                (Some(flag), None) => flag,
                (None, Some(pos)) => pos.clone(),
                (None, None) => {
                    return Err(usage(
                        "calendar respond requires <RESPONSE> (accepted, declined, or tentative)",
                    ))
                }
            };
            (positionals[0].clone(), response)
        }
    };
    if event_id.is_empty() {
        return Err(usage("calendar respond requires a <EVENT_ID> argument"));
    }
    let response = normalize_response(&response_raw)?;
    let mut map = Map::new();
    insert_opt_str(&mut map, "accountId", account);
    insert_opt_str(&mut map, "calendarId", calendar);
    map.insert("eventId".to_string(), Value::String(event_id));
    map.insert("response".to_string(), Value::String(response));
    Ok(tool_call("respond_to_event", map))
}

/// `contacts search [QUERY]` -> `search_contacts` (`SearchContactsIn`).
fn contacts_search(rest: &[String]) -> Result<CliAction, CliError> {
    let mut cursor = ArgCursor::new(rest);
    let mut query_flag: Option<String> = None;
    let mut limit: Option<i64> = None;
    let mut offset: Option<i64> = None;
    let mut words: Vec<String> = Vec::new();
    let mut after_dashes = false;
    while let Some(token) = cursor.next_arg() {
        if after_dashes {
            words.push(token.to_string());
            continue;
        }
        if token == "--" {
            after_dashes = true;
            continue;
        }
        if let Some(value) = take_i64_flag(&mut cursor, token, &["--limit", "-n"])? {
            set_once(&mut limit, value, "--limit")?;
            continue;
        }
        if let Some(value) = take_i64_flag(&mut cursor, token, &["--offset"])? {
            set_once(&mut offset, value, "--offset")?;
            continue;
        }
        if let Some(value) = take_str_flag(&mut cursor, token, &["--query"])? {
            set_once(&mut query_flag, value, "--query")?;
            continue;
        }
        if token.starts_with('-') && token.len() > 1 {
            return Err(unknown_flag(token, "contacts search"));
        }
        words.push(token.to_string());
    }
    let query =
        match (query_flag, words.is_empty()) {
            (Some(flag), true) => Some(flag),
            (Some(_), false) => return Err(usage(
                "contacts search: specify the query either with --query or positionally, not both",
            )),
            (None, false) => Some(words.join(" ")),
            (None, true) => None,
        };
    validate_limit_offset(limit, offset)?;
    let mut map = Map::new();
    insert_opt_str(&mut map, "query", query);
    insert_opt_i64(&mut map, "limit", limit);
    insert_opt_i64(&mut map, "offset", offset);
    Ok(tool_call("search_contacts", map))
}

/// `contacts timeline <CONTACT_ID>` -> `get_contact_timeline`
/// (`GetContactTimelineIn`).
fn contacts_timeline(rest: &[String]) -> Result<CliAction, CliError> {
    let mut cursor = ArgCursor::new(rest);
    let mut contact_id_flag: Option<String> = None;
    let mut account: Option<String> = None;
    let mut limit: Option<i64> = None;
    let mut offset: Option<i64> = None;
    let mut positionals: Vec<String> = Vec::new();
    let mut after_dashes = false;
    while let Some(token) = cursor.next_arg() {
        if after_dashes {
            positionals.push(token.to_string());
            continue;
        }
        if token == "--" {
            after_dashes = true;
            continue;
        }
        if let Some(value) = take_i64_flag(&mut cursor, token, &["--limit", "-n"])? {
            set_once(&mut limit, value, "--limit")?;
            continue;
        }
        if let Some(value) = take_i64_flag(&mut cursor, token, &["--offset"])? {
            set_once(&mut offset, value, "--offset")?;
            continue;
        }
        if let Some(value) =
            take_str_flag(&mut cursor, token, &["--account", "--account-id", "-a"])?
        {
            set_once(
                &mut account,
                require_non_empty(value, "--account")?,
                "--account",
            )?;
            continue;
        }
        if let Some(value) = take_str_flag(&mut cursor, token, &["--contact-id"])? {
            set_once(
                &mut contact_id_flag,
                require_non_empty(value, "--contact-id")?,
                "--contact-id",
            )?;
            continue;
        }
        if token.starts_with('-') && token.len() > 1 {
            return Err(unknown_flag(token, "contacts timeline"));
        }
        positionals.push(token.to_string());
    }
    let contact_id = one_positional_or_flag(
        contact_id_flag,
        positionals,
        "contact id",
        "contacts timeline",
    )?;
    validate_limit_offset(limit, offset)?;
    let mut map = Map::new();
    map.insert("contactId".to_string(), Value::String(contact_id));
    insert_opt_str(&mut map, "accountId", account);
    insert_opt_i64(&mut map, "limit", limit);
    insert_opt_i64(&mut map, "offset", offset);
    Ok(tool_call("get_contact_timeline", map))
}

/// `contacts keep-in-touch` -> `list_keep_in_touch`
/// (`ListKeepInTouchIn`).
fn contacts_keep_in_touch(rest: &[String]) -> Result<CliAction, CliError> {
    let mut cursor = ArgCursor::new(rest);
    let mut limit: Option<i64> = None;
    let mut offset: Option<i64> = None;
    while let Some(token) = cursor.next_arg() {
        if token == "--" {
            return Err(usage(
                "contacts keep-in-touch takes no positional arguments",
            ));
        }
        if let Some(value) = take_i64_flag(&mut cursor, token, &["--limit", "-n"])? {
            set_once(&mut limit, value, "--limit")?;
            continue;
        }
        if let Some(value) = take_i64_flag(&mut cursor, token, &["--offset"])? {
            set_once(&mut offset, value, "--offset")?;
            continue;
        }
        if token.starts_with('-') && token.len() > 1 {
            return Err(unknown_flag(token, "contacts keep-in-touch"));
        }
        return Err(usage(
            "contacts keep-in-touch takes no positional arguments",
        ));
    }
    validate_limit_offset(limit, offset)?;
    let mut map = Map::new();
    insert_opt_i64(&mut map, "limit", limit);
    insert_opt_i64(&mut map, "offset", offset);
    Ok(tool_call("list_keep_in_touch", map))
}

/// The meetings input structs only derive `Deserialize` upstream;
/// these impls let JSON-passthrough flags re-emit typed values via
/// `serde_json::to_value`, dropping unknown caller keys.
impl serde::Serialize for crate::mcp::tools::meetings::EventRefIn {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeMap;
        let mut map = serializer.serialize_map(None)?;
        map.serialize_entry("account", &self.account)?;
        map.serialize_entry("calendar", &self.calendar)?;
        map.serialize_entry("eventId", &self.event_id)?;
        if let Some(series) = &self.series {
            map.serialize_entry("series", series)?;
        }
        map.end()
    }
}

impl serde::Serialize for crate::mcp::tools::meetings::TaskRefIn {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeMap;
        let mut map = serializer.serialize_map(None)?;
        map.serialize_entry("id", &self.id)?;
        if let Some(note) = &self.note {
            map.serialize_entry("note", note)?;
        }
        map.end()
    }
}

impl serde::Serialize for crate::mcp::tools::meetings::FollowThroughItemIn {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use crate::mcp::tools::meetings::FollowThroughItemIn;
        use serde::ser::SerializeMap;
        let mut map = serializer.serialize_map(None)?;
        match self {
            FollowThroughItemIn::Decision { text } => {
                map.serialize_entry("kind", "decision")?;
                map.serialize_entry("text", text)?;
            }
            FollowThroughItemIn::Task { text, origin } => {
                map.serialize_entry("kind", "task")?;
                map.serialize_entry("text", text)?;
                if let Some(origin) = origin {
                    map.serialize_entry("origin", origin)?;
                }
            }
            FollowThroughItemIn::Checklist { text } => {
                map.serialize_entry("kind", "checklist")?;
                map.serialize_entry("text", text)?;
            }
            FollowThroughItemIn::Action { text } => {
                map.serialize_entry("kind", "action")?;
                map.serialize_entry("text", text)?;
            }
            FollowThroughItemIn::Question { text } => {
                map.serialize_entry("kind", "question")?;
                map.serialize_entry("text", text)?;
            }
            FollowThroughItemIn::Link { task, title } => {
                map.serialize_entry("kind", "link")?;
                map.serialize_entry("task", task)?;
                map.serialize_entry("title", title)?;
            }
            FollowThroughItemIn::Waiting {
                text,
                follow_up,
                account_id,
            } => {
                map.serialize_entry("kind", "waiting")?;
                map.serialize_entry("text", text)?;
                map.serialize_entry("followUp", follow_up)?;
                map.serialize_entry("accountId", account_id)?;
            }
        }
        map.end()
    }
}

/// Builds an `EventRefIn` object (`{account, calendar, eventId,
/// series?}` — note `account`/`calendar`, not the `*Id` spellings
/// other calendar tools use). All three ids are required when any
/// part of the reference is supplied.
fn build_event_ref(
    account: Option<String>,
    calendar: Option<String>,
    event_id: Option<String>,
    series: Option<String>,
    context: &str,
) -> Result<Option<Value>, CliError> {
    if account.is_none() && calendar.is_none() && event_id.is_none() && series.is_none() {
        return Ok(None);
    }
    let account = account.filter(|value| !value.is_empty()).ok_or_else(|| {
        usage(format!(
            "{context} requires --account for the event reference"
        ))
    })?;
    let calendar = calendar.filter(|value| !value.is_empty()).ok_or_else(|| {
        usage(format!(
            "{context} requires --calendar for the event reference"
        ))
    })?;
    let event_id = event_id.filter(|value| !value.is_empty()).ok_or_else(|| {
        usage(format!(
            "{context} requires --event-id for the event reference"
        ))
    })?;
    let mut event_ref = Map::new();
    event_ref.insert("account".to_string(), Value::String(account));
    event_ref.insert("calendar".to_string(), Value::String(calendar));
    event_ref.insert("eventId".to_string(), Value::String(event_id));
    insert_opt_str(&mut event_ref, "series", series);
    Ok(Some(Value::Object(event_ref)))
}

/// `meetings list` -> `list_recordings` (`ListRecordingsIn`).
fn meetings_list(rest: &[String]) -> Result<CliAction, CliError> {
    let mut cursor = ArgCursor::new(rest);
    let mut account: Option<String> = None;
    let mut calendar: Option<String> = None;
    let mut event_id: Option<String> = None;
    let mut series: Option<String> = None;
    let mut event_ref_json: Option<String> = None;
    let mut limit: Option<i64> = None;
    let mut offset: Option<i64> = None;
    let mut after_dashes = false;
    while let Some(token) = cursor.next_arg() {
        if after_dashes {
            return Err(usage("meetings list takes no positional arguments"));
        }
        if token == "--" {
            after_dashes = true;
            continue;
        }
        if let Some(value) = take_i64_flag(&mut cursor, token, &["--limit", "-n"])? {
            set_once(&mut limit, value, "--limit")?;
            continue;
        }
        if let Some(value) = take_i64_flag(&mut cursor, token, &["--offset"])? {
            set_once(&mut offset, value, "--offset")?;
            continue;
        }
        if let Some(value) =
            take_str_flag(&mut cursor, token, &["--account", "--account-id", "-a"])?
        {
            set_once(
                &mut account,
                require_non_empty(value, "--account")?,
                "--account",
            )?;
            continue;
        }
        if let Some(value) = take_str_flag(&mut cursor, token, &["--calendar"])? {
            set_once(
                &mut calendar,
                require_non_empty(value, "--calendar")?,
                "--calendar",
            )?;
            continue;
        }
        if let Some(value) = take_str_flag(&mut cursor, token, &["--event-id"])? {
            set_once(
                &mut event_id,
                require_non_empty(value, "--event-id")?,
                "--event-id",
            )?;
            continue;
        }
        if let Some(value) = take_str_flag(&mut cursor, token, &["--series"])? {
            set_once(&mut series, value, "--series")?;
            continue;
        }
        if let Some(value) = take_str_flag(&mut cursor, token, &["--event-ref-json"])? {
            set_once(&mut event_ref_json, value, "--event-ref-json")?;
            continue;
        }
        if token.starts_with('-') && token.len() > 1 {
            return Err(unknown_flag(token, "meetings list"));
        }
        return Err(usage("meetings list takes no positional arguments"));
    }
    let event_ref = match event_ref_json {
        Some(raw) => {
            if account.is_some() || calendar.is_some() || event_id.is_some() || series.is_some() {
                return Err(usage(
                    "meetings list: --event-ref-json cannot be combined with --account/--calendar/--event-id/--series",
                ));
            }
            let parsed: Value = serde_json::from_str(&raw)
                .map_err(|_| usage("--event-ref-json is not valid JSON"))?;
            let typed = serde_json::from_value::<crate::mcp::tools::meetings::EventRefIn>(parsed)
                .map_err(|_| {
                usage("--event-ref-json must have account, calendar, and eventId")
            })?;
            let typed_value = serde_json::to_value(&typed)
                .map_err(|_| usage("--event-ref-json must have account, calendar, and eventId"))?;
            Some(typed_value)
        }
        None => build_event_ref(account, calendar, event_id, series, "meetings list")?,
    };
    validate_limit_offset(limit, offset)?;
    let mut map = Map::new();
    if let Some(event_ref) = event_ref {
        map.insert("eventRef".to_string(), event_ref);
    }
    insert_opt_i64(&mut map, "limit", limit);
    insert_opt_i64(&mut map, "offset", offset);
    Ok(tool_call("list_recordings", map))
}

/// `meetings transcript <RECORDING_ID>` ->
/// `get_recording_transcript` (`GetRecordingTranscriptIn`).
fn meetings_transcript(rest: &[String]) -> Result<CliAction, CliError> {
    let mut cursor = ArgCursor::new(rest);
    let mut recording_id_flag: Option<String> = None;
    let mut limit: Option<i64> = None;
    let mut offset: Option<i64> = None;
    let mut positionals: Vec<String> = Vec::new();
    let mut after_dashes = false;
    while let Some(token) = cursor.next_arg() {
        if after_dashes {
            positionals.push(token.to_string());
            continue;
        }
        if token == "--" {
            after_dashes = true;
            continue;
        }
        if let Some(value) = take_i64_flag(&mut cursor, token, &["--limit", "-n"])? {
            set_once(&mut limit, value, "--limit")?;
            continue;
        }
        if let Some(value) = take_i64_flag(&mut cursor, token, &["--offset"])? {
            set_once(&mut offset, value, "--offset")?;
            continue;
        }
        if let Some(value) = take_str_flag(&mut cursor, token, &["--recording-id"])? {
            set_once(
                &mut recording_id_flag,
                require_non_empty(value, "--recording-id")?,
                "--recording-id",
            )?;
            continue;
        }
        if token.starts_with('-') && token.len() > 1 {
            return Err(unknown_flag(token, "meetings transcript"));
        }
        positionals.push(token.to_string());
    }
    let recording_id = one_positional_or_flag(
        recording_id_flag,
        positionals,
        "recording id",
        "meetings transcript",
    )?;
    validate_limit_offset(limit, offset)?;
    let mut map = Map::new();
    map.insert("recordingId".to_string(), Value::String(recording_id));
    insert_opt_i64(&mut map, "offset", offset);
    insert_opt_i64(&mut map, "limit", limit);
    Ok(tool_call("get_recording_transcript", map))
}

/// `meetings context --account <A> --calendar <C> --event-id <E>`
/// -> `get_meeting_context` (`GetMeetingContextIn`; flat fields,
/// unlike the nested `eventRef` the other meeting tools take).
fn meetings_context(rest: &[String]) -> Result<CliAction, CliError> {
    let mut cursor = ArgCursor::new(rest);
    let mut account: Option<String> = None;
    let mut calendar: Option<String> = None;
    let mut event_id: Option<String> = None;
    let mut series: Option<String> = None;
    let mut positionals: Vec<String> = Vec::new();
    let mut after_dashes = false;
    while let Some(token) = cursor.next_arg() {
        if after_dashes {
            positionals.push(token.to_string());
            continue;
        }
        if token == "--" {
            after_dashes = true;
            continue;
        }
        if let Some(value) =
            take_str_flag(&mut cursor, token, &["--account", "--account-id", "-a"])?
        {
            set_once(
                &mut account,
                require_non_empty(value, "--account")?,
                "--account",
            )?;
            continue;
        }
        if let Some(value) = take_str_flag(&mut cursor, token, &["--calendar"])? {
            set_once(
                &mut calendar,
                require_non_empty(value, "--calendar")?,
                "--calendar",
            )?;
            continue;
        }
        if let Some(value) = take_str_flag(&mut cursor, token, &["--event-id", "--event"])? {
            set_once(
                &mut event_id,
                require_non_empty(value, "--event-id")?,
                "--event-id",
            )?;
            continue;
        }
        if let Some(value) = take_str_flag(&mut cursor, token, &["--series"])? {
            set_once(&mut series, value, "--series")?;
            continue;
        }
        if token.starts_with('-') && token.len() > 1 {
            return Err(unknown_flag(token, "meetings context"));
        }
        positionals.push(token.to_string());
    }
    let mut slots = [&mut account, &mut calendar, &mut event_id, &mut series];
    fill_positional_slots(&mut slots, &positionals, "meetings context")?;
    let account = account
        .filter(|value| !value.is_empty())
        .ok_or_else(|| usage("meetings context requires --account <ACCOUNT>"))?;
    let calendar = calendar
        .filter(|value| !value.is_empty())
        .ok_or_else(|| usage("meetings context requires --calendar <CALENDAR>"))?;
    let event_id = event_id
        .filter(|value| !value.is_empty())
        .ok_or_else(|| usage("meetings context requires --event-id <EVENT_ID>"))?;
    let mut map = Map::new();
    map.insert("account".to_string(), Value::String(account));
    map.insert("calendar".to_string(), Value::String(calendar));
    map.insert("eventId".to_string(), Value::String(event_id));
    insert_opt_str(&mut map, "series", series);
    Ok(tool_call("get_meeting_context", map))
}

fn text_item(kind: &str, text: String) -> Value {
    let mut item = Map::new();
    item.insert("kind".to_string(), Value::String(kind.to_string()));
    item.insert("text".to_string(), Value::String(text));
    Value::Object(item)
}

/// `meetings save-follow-through ...` ->
/// `save_meeting_follow_through` (`SaveMeetingFollowThroughIn`).
/// Items come from `--items-json <array>` or repeatable `--item
/// <object-json>` / `--decision|--task|--checklist|--action|
/// --question <text>` flags (in encounter order), plus at most one
/// `--link-task`/`--link-title` and one
/// `--waiting`/`--waiting-follow-up`/`--waiting-account` triple,
/// appended last; `--items-json` cannot mix with the other forms.
fn meetings_save_follow_through(rest: &[String]) -> Result<CliAction, CliError> {
    let mut cursor = ArgCursor::new(rest);
    let mut account: Option<String> = None;
    let mut calendar: Option<String> = None;
    let mut event_id: Option<String> = None;
    let mut series: Option<String> = None;
    let mut destination: Option<String> = None;
    let mut expected_revision: Option<String> = None;
    let mut operation_id: Option<String> = None;
    let mut date: Option<String> = None;
    let mut meeting: Option<String> = None;
    let mut summary: Option<String> = None;
    let mut recording_id: Option<String> = None;
    let mut attach_transcript: Option<bool> = None;
    let mut items_json: Option<String> = None;
    let mut items: Vec<Value> = Vec::new();
    let mut item_sources = 0usize;
    let mut link_task: Option<String> = None;
    let mut link_title: Option<String> = None;
    let mut link_note: Option<String> = None;
    let mut waiting_texts: Vec<String> = Vec::new();
    let mut waiting_follow_up: Option<String> = None;
    let mut waiting_account: Option<String> = None;
    let mut after_dashes = false;
    while let Some(token) = cursor.next_arg() {
        if after_dashes {
            return Err(usage(
                "meetings save-follow-through takes no positional arguments",
            ));
        }
        if token == "--" {
            after_dashes = true;
            continue;
        }
        if let Some(flag) = take_bool_flag(&mut cursor, token, &["--attach-transcript"])? {
            set_once(&mut attach_transcript, flag, "--attach-transcript")?;
            continue;
        }
        if let Some(value) =
            take_str_flag(&mut cursor, token, &["--account", "--account-id", "-a"])?
        {
            set_once(
                &mut account,
                require_non_empty(value, "--account")?,
                "--account",
            )?;
            continue;
        }
        if let Some(value) = take_str_flag(&mut cursor, token, &["--calendar"])? {
            set_once(
                &mut calendar,
                require_non_empty(value, "--calendar")?,
                "--calendar",
            )?;
            continue;
        }
        if let Some(value) = take_str_flag(&mut cursor, token, &["--event-id"])? {
            set_once(
                &mut event_id,
                require_non_empty(value, "--event-id")?,
                "--event-id",
            )?;
            continue;
        }
        if let Some(value) = take_str_flag(&mut cursor, token, &["--series"])? {
            set_once(&mut series, value, "--series")?;
            continue;
        }
        if let Some(value) = take_str_flag(
            &mut cursor,
            token,
            &["--destination-note-id", "--note-id", "--destination"],
        )? {
            set_once(
                &mut destination,
                require_non_empty(value, "--destination-note-id")?,
                "--destination-note-id",
            )?;
            continue;
        }
        if let Some(value) =
            take_str_flag(&mut cursor, token, &["--expected-revision", "--revision"])?
        {
            set_once(&mut expected_revision, value, "--expected-revision")?;
            continue;
        }
        if let Some(value) = take_str_flag(&mut cursor, token, &["--operation-id"])? {
            set_once(&mut operation_id, value, "--operation-id")?;
            continue;
        }
        if let Some(value) = take_str_flag(&mut cursor, token, &["--date"])? {
            set_once(&mut date, value, "--date")?;
            continue;
        }
        if let Some(value) = take_str_flag(&mut cursor, token, &["--meeting"])? {
            set_once(&mut meeting, value, "--meeting")?;
            continue;
        }
        if let Some(value) = take_str_flag(&mut cursor, token, &["--summary"])? {
            set_once(&mut summary, value, "--summary")?;
            continue;
        }
        if let Some(value) = take_str_flag(&mut cursor, token, &["--recording-id"])? {
            set_once(
                &mut recording_id,
                require_non_empty(value, "--recording-id")?,
                "--recording-id",
            )?;
            continue;
        }
        if let Some(value) = take_str_flag(&mut cursor, token, &["--items-json"])? {
            set_once(&mut items_json, value, "--items-json")?;
            continue;
        }
        if let Some(value) = take_str_flag(&mut cursor, token, &["--item"])? {
            let parsed: Value =
                serde_json::from_str(&value).map_err(|_| usage("--item is not valid JSON"))?;
            let typed =
                serde_json::from_value::<crate::mcp::tools::meetings::FollowThroughItemIn>(parsed)
                    .map_err(|_| {
                        usage("--item must be a follow-through item object with a kind")
                    })?;
            let typed_value = serde_json::to_value(&typed)
                .map_err(|_| usage("--item must be a follow-through item object with a kind"))?;
            items.push(typed_value);
            item_sources += 1;
            continue;
        }
        if let Some(value) = take_str_flag(&mut cursor, token, &["--decision"])? {
            items.push(text_item("decision", value));
            item_sources += 1;
            continue;
        }
        if let Some(value) = take_str_flag(&mut cursor, token, &["--task"])? {
            items.push(text_item("task", value));
            item_sources += 1;
            continue;
        }
        if let Some(value) = take_str_flag(&mut cursor, token, &["--task-origin"])? {
            let Some(task) = items
                .iter_mut()
                .rev()
                .find(|item| item.get("kind").and_then(Value::as_str) == Some("task"))
            else {
                return Err(usage("--task-origin requires a preceding --task"));
            };
            if let Some(obj) = task.as_object_mut() {
                if obj.contains_key("origin") {
                    return Err(usage("--task-origin may be given only once per --task"));
                }
                obj.insert("origin".to_string(), Value::String(value));
            }
            continue;
        }
        if let Some(value) = take_str_flag(&mut cursor, token, &["--checklist"])? {
            items.push(text_item("checklist", value));
            item_sources += 1;
            continue;
        }
        if let Some(value) = take_str_flag(&mut cursor, token, &["--action"])? {
            items.push(text_item("action", value));
            item_sources += 1;
            continue;
        }
        if let Some(value) = take_str_flag(&mut cursor, token, &["--question"])? {
            items.push(text_item("question", value));
            item_sources += 1;
            continue;
        }
        if let Some(value) = take_str_flag(&mut cursor, token, &["--link-task"])? {
            if link_task.is_some() {
                return Err(usage(
                    "--link-task may be given once; use --item for more links",
                ));
            }
            link_task = Some(value);
            item_sources += 1;
            continue;
        }
        if let Some(value) = take_str_flag(&mut cursor, token, &["--link-title"])? {
            if link_title.is_some() {
                return Err(usage("--link-title may be given only once"));
            }
            link_title = Some(value);
            continue;
        }
        if let Some(value) = take_str_flag(&mut cursor, token, &["--link-note"])? {
            set_once(&mut link_note, value, "--link-note")?;
            continue;
        }
        if let Some(value) = take_str_flag(&mut cursor, token, &["--waiting"])? {
            waiting_texts.push(value);
            item_sources += 1;
            continue;
        }
        if let Some(value) = take_str_flag(&mut cursor, token, &["--waiting-follow-up"])? {
            set_once(&mut waiting_follow_up, value, "--waiting-follow-up")?;
            continue;
        }
        if let Some(value) = take_str_flag(
            &mut cursor,
            token,
            &["--waiting-account", "--waiting-account-id"],
        )? {
            set_once(
                &mut waiting_account,
                require_non_empty(value, "--waiting-account")?,
                "--waiting-account",
            )?;
            continue;
        }
        if token.starts_with('-') && token.len() > 1 {
            return Err(unknown_flag(token, "meetings save-follow-through"));
        }
        return Err(usage(
            "meetings save-follow-through takes no positional arguments",
        ));
    }
    // Link and waiting triples append after the encounter-ordered items.
    match (&link_task, &link_title) {
        (Some(task_id), Some(title)) => {
            let mut task = Map::new();
            task.insert("id".to_string(), Value::String(task_id.clone()));
            insert_opt_str(&mut task, "note", link_note.clone());
            let mut item = Map::new();
            item.insert("kind".to_string(), Value::String("link".to_string()));
            item.insert("task".to_string(), Value::Object(task));
            item.insert("title".to_string(), Value::String(title.clone()));
            items.push(Value::Object(item));
        }
        (None, None) if link_note.is_none() => {}
        _ => {
            return Err(usage(
                "meetings save-follow-through: --link-task and --link-title must be given together",
            ))
        }
    }
    match (waiting_texts.len(), &waiting_follow_up, &waiting_account) {
        (0, None, None) => {}
        (1, Some(follow_up), Some(waiting_account)) => {
            validate_date(follow_up, "--waiting-follow-up")?;
            let mut item = Map::new();
            item.insert(
                "kind".to_string(),
                Value::String("waiting".to_string()),
            );
            item.insert(
                "text".to_string(),
                Value::String(waiting_texts[0].clone()),
            );
            item.insert(
                "followUp".to_string(),
                Value::String(follow_up.clone()),
            );
            item.insert(
                "accountId".to_string(),
                Value::String(waiting_account.clone()),
            );
            items.push(Value::Object(item));
        }
        _ => {
            return Err(usage(
                "meetings save-follow-through: give one --waiting with --waiting-follow-up and --waiting-account (use --item for more)",
            ))
        }
    }
    let items_value = match items_json {
        Some(raw) => {
            if item_sources > 0 {
                return Err(usage(
                    "--items-json cannot be combined with --item/--decision/--task/--checklist/--action/--question/--link-task/--waiting",
                ));
            }
            let parsed: Value =
                serde_json::from_str(&raw).map_err(|_| usage("--items-json is not valid JSON"))?;
            let typed = serde_json::from_value::<
                Vec<crate::mcp::tools::meetings::FollowThroughItemIn>,
            >(parsed)
            .map_err(|_| usage("--items-json contains an invalid follow-through item"))?;
            if typed.is_empty() {
                return Err(usage("--items-json must contain at least one item"));
            }
            serde_json::to_value(&typed)
                .map_err(|_| usage("--items-json contains an invalid follow-through item"))?
        }
        None => {
            if items.is_empty() {
                return Err(usage(
                    "meetings save-follow-through requires at least one item (--items-json, --item, or --decision/--task/--checklist/--action/--question)",
                ));
            }
            Value::Array(items)
        }
    };
    let event_ref = build_event_ref(
        account,
        calendar,
        event_id,
        series,
        "meetings save-follow-through",
    )?
    .ok_or_else(|| {
        usage("meetings save-follow-through requires --account, --calendar, and --event-id")
    })?;
    let require_field = |value: Option<String>, flag: &str| -> Result<String, CliError> {
        value
            .filter(|item| !item.is_empty())
            .ok_or_else(|| usage(format!("meetings save-follow-through requires {flag}")))
    };
    let destination = require_field(destination, "--destination-note-id <ID>")?;
    let expected_revision = require_field(expected_revision, "--expected-revision <REV>")?;
    let operation_id = match operation_id {
        Some(value) if !value.trim().is_empty() => value,
        Some(_) => return Err(usage("missing value for --operation-id")),
        None => uuid::Uuid::new_v4().to_string(),
    };
    let tz_name = default_time_zone();
    let date = match date {
        Some(value) => resolve_date_or_keyword(&value, &tz_name, "--date")?
            .format("%Y-%m-%d")
            .to_string(),
        None => today_in_zone(&tz_name).format("%Y-%m-%d").to_string(),
    };
    let meeting = require_field(meeting, "--meeting <NAME>")?;
    let mut map = Map::new();
    map.insert("eventRef".to_string(), event_ref);
    map.insert("destinationNoteId".to_string(), Value::String(destination));
    map.insert(
        "expectedRevision".to_string(),
        Value::String(expected_revision),
    );
    map.insert("operationId".to_string(), Value::String(operation_id));
    map.insert("date".to_string(), Value::String(date));
    map.insert("meeting".to_string(), Value::String(meeting));
    insert_opt_str(&mut map, "summary", summary);
    map.insert("items".to_string(), items_value);
    insert_opt_str(&mut map, "recordingId", recording_id);
    insert_opt_bool(&mut map, "attachTranscript", attach_transcript);
    Ok(tool_call("save_meeting_follow_through", map))
}

/// Parses `tasks <subcommand> ...`. A bare `tasks` (or a leading
/// flag) defaults to `list`; `ls` aliases it.
#[allow(dead_code)]
pub(crate) fn parse_tasks(args: &[String]) -> Result<CliAction, CliError> {
    let args = strip_group(args, "tasks");
    let Some((sub, rest)) = args.split_first() else {
        return tasks_list(&[]);
    };
    match sub.as_str() {
        "-h" | "--help" => Ok(CliAction::Help {
            topic: Some("tasks".to_string()),
        }),
        "list" | "ls" => tasks_list(rest),
        "create" => tasks_create(rest),
        "update" => tasks_update(rest),
        "promises" => tasks_promises(rest),
        "today" => tasks_today(rest),
        other if other.starts_with('-') => tasks_list(args),
        other => Err(unknown_subcommand(
            "tasks",
            other,
            &["list", "ls", "create", "update", "promises", "today"],
        )),
    }
}

/// Parses `notes <subcommand> ...`. A bare `notes` (or a leading
/// flag) defaults to `list`; `ls` aliases it.
#[allow(dead_code)]
pub(crate) fn parse_notes(args: &[String]) -> Result<CliAction, CliError> {
    let args = strip_group(args, "notes");
    let Some((sub, rest)) = args.split_first() else {
        return notes_list(&[]);
    };
    match sub.as_str() {
        "-h" | "--help" => Ok(CliAction::Help {
            topic: Some("notes".to_string()),
        }),
        "list" | "ls" => notes_list(rest),
        "search" => notes_search(rest),
        "get" => notes_get(rest),
        "daily" => notes_daily(rest),
        "create" => notes_create(rest),
        "update" => notes_update(rest),
        "append-daily" => notes_append_daily(rest),
        "add" => notes_add(rest),
        other if other.starts_with('-') => notes_list(args),
        other => Err(unknown_subcommand(
            "notes",
            other,
            &[
                "list",
                "ls",
                "search",
                "get",
                "daily",
                "create",
                "update",
                "append-daily",
                "add",
            ],
        )),
    }
}

/// Parses `calendar <subcommand> ...`. A bare `calendar` (or a
/// leading flag) defaults to `list`; `ls` aliases it.
#[allow(dead_code)]
pub(crate) fn parse_calendar(args: &[String]) -> Result<CliAction, CliError> {
    let args = strip_group(args, "calendar");
    let Some((sub, rest)) = args.split_first() else {
        return calendar_list(&[]);
    };
    match sub.as_str() {
        "-h" | "--help" => Ok(CliAction::Help {
            topic: Some("calendar".to_string()),
        }),
        "list" | "ls" => calendar_list(rest),
        "availability" => calendar_availability(rest),
        "create" => calendar_create(rest),
        "update" => calendar_update(rest),
        "respond" => calendar_respond(rest),
        other if other.starts_with('-') => calendar_list(args),
        other => Err(unknown_subcommand(
            "calendar",
            other,
            &["list", "ls", "availability", "create", "update", "respond"],
        )),
    }
}

/// Parses `contacts <subcommand> ...`.
#[allow(dead_code)]
/// `contacts list [--limit <N>] [--offset <N>]` -> `search_contacts`
/// with no query (`SearchContactsIn`).
fn contacts_list(rest: &[String]) -> Result<CliAction, CliError> {
    let mut cursor = ArgCursor::new(rest);
    let mut limit: Option<i64> = None;
    let mut offset: Option<i64> = None;
    while let Some(token) = cursor.next_arg() {
        if token == "--" {
            return Err(usage("contacts list takes no positional arguments"));
        }
        if let Some(value) = take_i64_flag(&mut cursor, token, &["--limit", "-n"])? {
            set_once(&mut limit, value, "--limit")?;
            continue;
        }
        if let Some(value) = take_i64_flag(&mut cursor, token, &["--offset"])? {
            set_once(&mut offset, value, "--offset")?;
            continue;
        }
        if token.starts_with('-') && token.len() > 1 {
            return Err(unknown_flag(token, "contacts list"));
        }
        return Err(usage("contacts list takes no positional arguments"));
    }
    validate_limit_offset(limit, offset)?;
    let mut map = Map::new();
    insert_opt_i64(&mut map, "limit", limit);
    insert_opt_i64(&mut map, "offset", offset);
    Ok(tool_call("search_contacts", map))
}

pub(crate) fn parse_contacts(args: &[String]) -> Result<CliAction, CliError> {
    let args = strip_group(args, "contacts");
    let Some((sub, rest)) = args.split_first() else {
        return contacts_list(&[]);
    };
    match sub.as_str() {
        "-h" | "--help" => Ok(CliAction::Help {
            topic: Some("contacts".to_string()),
        }),
        "list" | "ls" => contacts_list(rest),
        "search" => contacts_search(rest),
        "timeline" => contacts_timeline(rest),
        "keep-in-touch" => contacts_keep_in_touch(rest),
        other if other.starts_with('-') => contacts_list(args),
        other => Err(unknown_subcommand(
            "contacts",
            other,
            &["list", "ls", "search", "timeline", "keep-in-touch"],
        )),
    }
}

/// Parses `meetings <subcommand> ...`. A bare `meetings` (or a
/// leading flag) defaults to `list`; `ls` aliases it.
#[allow(dead_code)]
pub(crate) fn parse_meetings(args: &[String]) -> Result<CliAction, CliError> {
    let args = strip_group(args, "meetings");
    let Some((sub, rest)) = args.split_first() else {
        return meetings_list(&[]);
    };
    match sub.as_str() {
        "-h" | "--help" => Ok(CliAction::Help {
            topic: Some("meetings".to_string()),
        }),
        "list" | "ls" => meetings_list(rest),
        "transcript" => meetings_transcript(rest),
        "context" => meetings_context(rest),
        "save-follow-through" => meetings_save_follow_through(rest),
        other if other.starts_with('-') => meetings_list(args),
        other => Err(unknown_subcommand(
            "meetings",
            other,
            &["list", "ls", "transcript", "context", "save-follow-through"],
        )),
    }
}

#[cfg(test)]
#[cfg(desktop)]
mod tests {
    use super::*;
    use crate::mcp::schema::{
        CreateEventIn, CreateTaskIn, FindAvailabilityIn, GetNoteIn, GetTodayIn, ListEventsIn,
        ListOpenPromisesIn, ListTasksIn, RespondToEventIn, SearchContactsIn, SearchNotesIn,
        UpdateEventIn, UpdateTaskIn,
    };
    use crate::mcp::tools::contacts::{GetContactTimelineIn, ListKeepInTouchIn};
    use crate::mcp::tools::meetings::{
        FollowThroughItemIn, GetMeetingContextIn, GetRecordingTranscriptIn, ListRecordingsIn,
        SaveMeetingFollowThroughIn,
    };
    use crate::mcp::tools::notes::{
        AddToNoteIn, AppendDailyNoteIn, CreateNoteIn, GetDailyNoteIn, ListNotesIn, UpdateNoteIn,
    };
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
    fn tasks_list_matches_schema() {
        let args = call(
            parse_tasks(&s(&[
                "tasks",
                "list",
                "--account",
                "a@x.io",
                "--status",
                "in-progress",
                "--limit",
                "5",
                "--offset",
                "2",
            ]))
            .unwrap(),
            "list_tasks",
        );
        let parsed: ListTasksIn = serde_json::from_value(args.clone()).unwrap();
        assert_eq!(parsed.account_id.as_deref(), Some("a@x.io"));
        assert_eq!(parsed.status.as_deref(), Some("in_progress"));
        assert_eq!(parsed.limit, Some(5));
        assert_eq!(parsed.offset, Some(2));
        assert_keys(&args, &["accountId", "status", "limit", "offset"]);
        assert_usage(parse_tasks(&s(&["list", "--status", "bogus"])));
        assert_usage(parse_tasks(&s(&["list", "--limit", "x"])));
        assert_usage(parse_tasks(&s(&["list", "extra"])));
    }

    #[test]
    fn tasks_create_update_match_schema() {
        let args = call(
            parse_tasks(&s(&[
                "create",
                "Buy",
                "milk",
                "--account",
                "a@x.io",
                "--notes",
                "2%",
                "--kind",
                "follow-up",
                "--due",
                "2030-01-02",
                "--time-zone",
                "UTC",
                "--repeat-days",
                "7",
                "--thread-id",
                "a@x.io:t1",
                "--goal-id",
                "g1",
            ]))
            .unwrap(),
            "create_task",
        );
        let parsed: CreateTaskIn = serde_json::from_value(args.clone()).unwrap();
        assert_eq!(parsed.title, "Buy milk");
        assert_eq!(parsed.account_id.as_deref(), Some("a@x.io"));
        assert_eq!(parsed.notes.as_deref(), Some("2%"));
        assert_eq!(parsed.kind.as_deref(), Some("follow_up"));
        assert_eq!(parsed.due_kind.as_deref(), Some("date"));
        assert_eq!(parsed.due_value.as_deref(), Some("2030-01-02"));
        assert_eq!(parsed.time_zone.as_deref(), Some("UTC"));
        assert_eq!(parsed.repeat_interval_days, Some(7));
        assert_eq!(parsed.thread_id.as_deref(), Some("a@x.io:t1"));
        assert_eq!(parsed.goal_id.as_deref(), Some("g1"));
        assert_keys(
            &args,
            &[
                "accountId",
                "title",
                "notes",
                "kind",
                "dueKind",
                "dueValue",
                "timeZone",
                "repeatIntervalDays",
                "threadId",
                "goalId",
            ],
        );

        let args = call(
            parse_tasks(&s(&[
                "create",
                "--title",
                "Call Ana",
                "--due",
                "2030-01-02T09:00:00Z",
            ]))
            .unwrap(),
            "create_task",
        );
        let parsed: CreateTaskIn = serde_json::from_value(args).unwrap();
        assert_eq!(parsed.due_kind.as_deref(), Some("datetime"));

        assert_usage(parse_tasks(&s(&["create"])));
        assert_usage(parse_tasks(&s(&["create", "--title", "x", "y"])));
        assert_usage(parse_tasks(&s(&["create", "x", "--kind", "bogus"])));
        assert_usage(parse_tasks(&s(&["create", "x", "--due-kind", "bogus"])));
        assert_usage(parse_tasks(&s(&["create", "x", "--repeat-days", "no"])));

        let args = call(
            parse_tasks(&s(&[
                "update",
                "task-1",
                "--status",
                "completed",
                "--title",
                "Done",
                "--due-kind",
                "none",
            ]))
            .unwrap(),
            "update_task",
        );
        let parsed: UpdateTaskIn = serde_json::from_value(args.clone()).unwrap();
        assert_eq!(parsed.task_id, "task-1");
        assert_eq!(parsed.status.as_deref(), Some("completed"));
        assert_eq!(parsed.title.as_deref(), Some("Done"));
        assert_eq!(parsed.due_kind.as_deref(), Some("none"));
        assert_keys(&args, &["taskId", "title", "dueKind", "status"]);
        assert_usage(parse_tasks(&s(&["update"])));
        assert_usage(parse_tasks(&s(&["update", "t1", "--status", "bogus"])));
        assert_usage(parse_tasks(&s(&["update", "t1", "t2"])));
    }

    #[test]
    fn tasks_promises_today_match_schema() {
        let args = call(
            parse_tasks(&s(&["promises", "--account", "a@x.io", "--limit", "3"])).unwrap(),
            "list_open_promises",
        );
        let parsed: ListOpenPromisesIn = serde_json::from_value(args).unwrap();
        assert_eq!(parsed.account_id.as_deref(), Some("a@x.io"));
        assert_eq!(parsed.limit, Some(3));

        let args = call(parse_tasks(&s(&["today"])).unwrap(), "get_today");
        let parsed: GetTodayIn = serde_json::from_value(args.clone()).unwrap();
        assert_eq!(parsed.account_id, None);
        assert_keys(&args, &[]);
        assert_usage(parse_tasks(&s(&["today", "--bogus"])));
        // Bare `tasks` defaults to list.
        let _ = call(parse_tasks(&s(&[])).unwrap(), "list_tasks");
        assert_usage(parse_tasks(&s(&["bogus"])));
    }

    #[test]
    fn notes_list_search_get_daily_match_schema() {
        let args = call(
            parse_notes(&s(&[
                "notes",
                "list",
                "--filter",
                "daily-dates",
                "--from",
                "2030-01-01",
                "--to",
                "2030-01-31",
                "--limit",
                "9",
            ]))
            .unwrap(),
            "list_notes",
        );
        let parsed: ListNotesIn = serde_json::from_value(args.clone()).unwrap();
        assert_eq!(parsed.filter.as_deref(), Some("daily_dates"));
        assert_eq!(parsed.from.as_deref(), Some("2030-01-01"));
        assert_eq!(parsed.to.as_deref(), Some("2030-01-31"));
        assert_eq!(parsed.limit, Some(9));
        assert_usage(parse_notes(&s(&["list", "--filter", "bogus"])));

        let args = call(
            parse_notes(&s(&["search", "hello", "world", "--offset", "1"])).unwrap(),
            "search_notes",
        );
        let parsed: SearchNotesIn = serde_json::from_value(args).unwrap();
        assert_eq!(parsed.query, "hello world");
        assert_eq!(parsed.offset, Some(1));
        assert_usage(parse_notes(&s(&["search"])));

        let args = call(parse_notes(&s(&["get", "n1"])).unwrap(), "get_note");
        let parsed: GetNoteIn = serde_json::from_value(args.clone()).unwrap();
        assert_eq!(parsed.note_id, "n1");
        assert_keys(&args, &["noteId"]);
        assert_usage(parse_notes(&s(&["get"])));

        let args = call(
            parse_notes(&s(&["daily", "2030-01-02"])).unwrap(),
            "get_daily_note",
        );
        let parsed: GetDailyNoteIn = serde_json::from_value(args).unwrap();
        assert_eq!(parsed.date, "2030-01-02");

        // Bare `notes daily` defaults to today's local date.
        let default_args = call(parse_notes(&s(&["daily"])).unwrap(), "get_daily_note");
        let default_parsed: GetDailyNoteIn = serde_json::from_value(default_args).unwrap();
        assert_eq!(
            default_parsed.date,
            chrono::Local::now()
                .date_naive()
                .format("%Y-%m-%d")
                .to_string()
        );
    }

    #[test]
    fn notes_create_update_match_schema() {
        let args = call(
            parse_notes(&s(&["create", "--title", "Trip", "--body", "Pack"])).unwrap(),
            "create_note",
        );
        let parsed: CreateNoteIn = serde_json::from_value(args.clone()).unwrap();
        assert_eq!(parsed.title, "Trip");
        assert_eq!(parsed.body, "Pack");
        assert_keys(&args, &["title", "body"]);

        let args = call(
            parse_notes(&s(&["create", "Trip", "Pack", "bags"])).unwrap(),
            "create_note",
        );
        let parsed: CreateNoteIn = serde_json::from_value(args).unwrap();
        assert_eq!(parsed.title, "Trip");
        assert_eq!(parsed.body, "Pack bags");

        assert_usage(parse_notes(&s(&["create", "--title", "Trip"])));
        assert_usage(parse_notes(&s(&["create", "--body", "x"])));
        assert_usage(parse_notes(&s(&[
            "create",
            "--title",
            "T",
            "--body",
            "x",
            "--body-file",
            "some-path",
        ])));

        let args = call(
            parse_notes(&s(&[
                "update",
                "n1",
                "--expected-updated-at",
                "2030-01-01T00:00:00Z",
                "--title",
                "New",
                "--body",
                "Body",
            ]))
            .unwrap(),
            "update_note",
        );
        let parsed: UpdateNoteIn = serde_json::from_value(args.clone()).unwrap();
        assert_eq!(parsed.note_id, "n1");
        assert_eq!(parsed.expected_updated_at, "2030-01-01T00:00:00Z");
        assert_eq!(parsed.title.as_deref(), Some("New"));
        assert_eq!(parsed.body.as_deref(), Some("Body"));
        assert_keys(&args, &["noteId", "expectedUpdatedAt", "title", "body"]);
        assert_usage(parse_notes(&s(&["update", "n1", "--title", "x"])));
    }

    #[test]
    fn notes_append_daily_and_add_match_schema() {
        // append_daily_note's field is `text`: --text, --body, and
        // --content all feed it; the JSON key stays `text`.
        for flag in ["--text", "--body", "--content"] {
            let args = call(
                parse_notes(&s(&[
                    "append-daily",
                    "2030-01-02",
                    flag,
                    "hello",
                    "--expected-updated-at",
                    "2030-01-01T00:00:00Z",
                ]))
                .unwrap(),
                "append_daily_note",
            );
            let parsed: AppendDailyNoteIn = serde_json::from_value(args.clone()).unwrap();
            assert_eq!(parsed.date, "2030-01-02");
            assert_eq!(parsed.text, "hello");
            assert_eq!(
                parsed.expected_updated_at.as_deref(),
                Some("2030-01-01T00:00:00Z")
            );
            assert_keys(&args, &["date", "text", "expectedUpdatedAt"]);
        }
        assert_usage(parse_notes(&s(&["append-daily", "2030-01-02"])));
        assert_usage(parse_notes(&s(&[
            "append-daily",
            "2030-01-02",
            "--text",
            "a",
            "--body",
            "b",
        ])));
        // With no date anywhere, append-daily defaults to today.
        let args = call(
            parse_notes(&s(&["append-daily", "--text", "a"])).unwrap(),
            "append_daily_note",
        );
        let parsed: AppendDailyNoteIn = serde_json::from_value(args).unwrap();
        assert_eq!(parsed.text, "a");
        assert_eq!(
            parsed.date,
            chrono::Local::now()
                .date_naive()
                .format("%Y-%m-%d")
                .to_string()
        );

        let args = call(
            parse_notes(&s(&[
                "add",
                "--thread-id",
                "a@x.io:t1",
                "--message-id",
                "m1",
                "--date-label",
                "Jan 2",
                "--target-note-id",
                "n1",
                "--expected-updated-at",
                "2030-01-01T00:00:00Z",
                "--quote",
                "quoted",
                "--include-source",
            ]))
            .unwrap(),
            "add_to_note",
        );
        let parsed: AddToNoteIn = serde_json::from_value(args.clone()).unwrap();
        assert_eq!(parsed.thread_id, "a@x.io:t1");
        assert_eq!(parsed.message_id, "m1");
        assert_eq!(parsed.date_label, "Jan 2");
        assert_eq!(parsed.target_note_id.as_deref(), Some("n1"));
        assert_eq!(parsed.new_note_title, None);
        assert_eq!(parsed.quote.as_deref(), Some("quoted"));
        assert_eq!(parsed.include_source, Some(true));
        assert_keys(
            &args,
            &[
                "targetNoteId",
                "expectedUpdatedAt",
                "threadId",
                "messageId",
                "quote",
                "includeSource",
                "dateLabel",
            ],
        );

        let args = call(
            parse_notes(&s(&[
                "add",
                "a@x.io:t1",
                "m1",
                "Jan 2",
                "--new-note-title",
                "Fresh",
            ]))
            .unwrap(),
            "add_to_note",
        );
        let parsed: AddToNoteIn = serde_json::from_value(args).unwrap();
        assert_eq!(parsed.new_note_title.as_deref(), Some("Fresh"));

        assert_usage(parse_notes(&s(&[
            "add",
            "--thread-id",
            "t",
            "--message-id",
            "m",
            "--date-label",
            "Jan 2",
        ])));
        assert_usage(parse_notes(&s(&[
            "add",
            "--thread-id",
            "t",
            "--message-id",
            "m",
            "--date-label",
            "Jan 2",
            "--target-note-id",
            "n1",
            "--new-note-title",
            "Fresh",
        ])));
        assert_usage(parse_notes(&s(&[
            "add",
            "--thread-id",
            "t",
            "--message-id",
            "m",
            "--date-label",
            "Jan 2",
            "--new-note-title",
            "Fresh",
            "--expected-updated-at",
            "2030-01-01T00:00:00Z",
        ])));
    }

    #[test]
    fn calendar_list_availability_match_schema() {
        let args = call(
            parse_calendar(&s(&[
                "calendar",
                "list",
                "--from",
                "2030-01-01T00:00:00Z",
                "--to",
                "2030-01-08T00:00:00Z",
                "--time-zone",
                "Europe/London",
            ]))
            .unwrap(),
            "list_events",
        );
        let parsed: ListEventsIn = serde_json::from_value(args.clone()).unwrap();
        assert_eq!(parsed.time_min, "2030-01-01T00:00:00Z");
        assert_eq!(parsed.time_max, "2030-01-08T00:00:00Z");
        assert_eq!(parsed.time_zone, "Europe/London");
        assert_keys(&args, &["timeMin", "timeMax", "timeZone"]);

        // Positional form fills the same required fields.
        let args = call(
            parse_calendar(&s(&[
                "list",
                "2030-01-01T00:00:00Z",
                "2030-01-08T00:00:00Z",
                "UTC",
            ]))
            .unwrap(),
            "list_events",
        );
        let parsed: ListEventsIn = serde_json::from_value(args).unwrap();
        assert_eq!(parsed.time_zone, "UTC");
        assert_usage(parse_calendar(&s(&["list", "--from", "x"])));
        assert_usage(parse_calendar(&s(&["list", "--bogus", "x"])));

        let args = call(
            parse_calendar(&s(&[
                "availability",
                "--from",
                "2030-01-01T00:00:00Z",
                "--to",
                "2030-01-08T00:00:00Z",
                "--time-zone",
                "UTC",
                "--attendee",
                "ana@x.io, bo@x.io",
                "--attendee",
                "cy@x.io",
                "--duration-minutes",
                "30",
                "--slot-increment-minutes",
                "15",
                "--drive-time-buffer-minutes",
                "10",
                "--in-person",
                "--working-window",
                "1:09:00-17:00",
            ]))
            .unwrap(),
            "find_availability",
        );
        let parsed: FindAvailabilityIn = serde_json::from_value(args.clone()).unwrap();
        assert_eq!(parsed.range_start, "2030-01-01T00:00:00Z");
        assert_eq!(parsed.range_end, "2030-01-08T00:00:00Z");
        assert_eq!(parsed.time_zone, "UTC");
        assert_eq!(
            parsed.attendees,
            Some(vec![
                "ana@x.io".to_string(),
                "bo@x.io".to_string(),
                "cy@x.io".to_string()
            ])
        );
        assert_eq!(parsed.duration_minutes, Some(30));
        assert_eq!(parsed.slot_increment_minutes, Some(15));
        assert_eq!(parsed.drive_time_buffer_minutes, Some(10));
        assert_eq!(parsed.in_person, Some(true));
        let windows = parsed.working_windows.expect("working windows");
        assert_eq!(windows.len(), 1);
        assert_eq!(windows[0].weekday, 1);
        assert_eq!(windows[0].start, "09:00");
        assert_eq!(windows[0].end, "17:00");
        assert_usage(parse_calendar(&s(&[
            "availability",
            "--working-window",
            "9:09:00-17:00",
        ])));
        assert_usage(parse_calendar(&s(&[
            "availability",
            "--working-window-json",
            "{\"weekday\":1}",
        ])));
        assert_usage(parse_calendar(&s(&[
            "availability",
            "--duration-minutes",
            "x",
        ])));
    }

    #[test]
    fn calendar_create_update_respond_match_schema() {
        let args = call(
            parse_calendar(&s(&[
                "create",
                "--title",
                "Sync",
                "--start",
                "2030-01-02T09:00:00Z",
                "--end",
                "2030-01-02T10:00:00Z",
                "--account",
                "a@x.io",
                "--calendar",
                "primary",
                "--location",
                "Room 1",
                "--description",
                "Weekly",
                "--attendee",
                "ana@x.io",
                "--stage",
                "--reason",
                "please review",
            ]))
            .unwrap(),
            "create_event",
        );
        let parsed: CreateEventIn = serde_json::from_value(args.clone()).unwrap();
        assert_eq!(parsed.title, "Sync");
        assert_eq!(parsed.start, "2030-01-02T09:00:00Z");
        assert_eq!(parsed.end, "2030-01-02T10:00:00Z");
        assert_eq!(parsed.account_id.as_deref(), Some("a@x.io"));
        assert_eq!(parsed.calendar_id.as_deref(), Some("primary"));
        assert_eq!(parsed.location.as_deref(), Some("Room 1"));
        assert_eq!(parsed.attendees, Some(vec!["ana@x.io".to_string()]));
        assert_eq!(parsed.stage_for_review, Some(true));
        assert_eq!(parsed.reason.as_deref(), Some("please review"));
        assert_keys(
            &args,
            &[
                "accountId",
                "calendarId",
                "title",
                "start",
                "end",
                "location",
                "description",
                "attendees",
                "stageForReview",
                "reason",
            ],
        );
        assert_usage(parse_calendar(&s(&[
            "create",
            "--start",
            "2030-01-02T09:00:00Z",
            "--end",
            "2030-01-02T10:00:00Z",
        ])));
        assert_usage(parse_calendar(&s(&["create", "--title", "x"])));

        let args = call(
            parse_calendar(&s(&[
                "update",
                "primary:ev1",
                "--title",
                "Sync 2",
                "--start",
                "2030-01-03",
                "--end",
                "2030-01-04",
                "--all-day",
            ]))
            .unwrap(),
            "update_event",
        );
        let parsed: UpdateEventIn = serde_json::from_value(args.clone()).unwrap();
        assert_eq!(parsed.event_id, "primary:ev1");
        assert_eq!(parsed.title, "Sync 2");
        assert_eq!(parsed.all_day, Some(true));
        // RFC 3339 bounds are rejected for --all-day (server requires YYYY-MM-DD).
        assert_usage(parse_calendar(&s(&[
            "create",
            "Offsite",
            "--start",
            "2030-01-03T09:00:00Z",
            "--all-day",
        ])));
        assert_usage(parse_calendar(&s(&[
            "update",
            "primary:ev1",
            "--start",
            "2030-01-03T09:00:00Z",
            "--end",
            "2030-01-03T10:00:00Z",
        ])));

        let args = call(
            parse_calendar(&s(&[
                "respond",
                "primary:ev1",
                "accepted",
                "--account",
                "a@x.io",
            ]))
            .unwrap(),
            "respond_to_event",
        );
        let parsed: RespondToEventIn = serde_json::from_value(args.clone()).unwrap();
        assert_eq!(parsed.event_id, "primary:ev1");
        assert_eq!(parsed.response, "accepted");
        assert_eq!(parsed.account_id.as_deref(), Some("a@x.io"));
        assert_keys(&args, &["accountId", "eventId", "response"]);
        assert_usage(parse_calendar(&s(&["respond", "primary:ev1", "maybe"])));
        assert_usage(parse_calendar(&s(&["respond", "primary:ev1"])));
        assert_usage(parse_calendar(&s(&["respond"])));
    }

    #[test]
    fn contacts_match_schema() {
        let args = call(
            parse_contacts(&s(&["contacts", "search", "Ana", "--limit", "5"])).unwrap(),
            "search_contacts",
        );
        let parsed: SearchContactsIn = serde_json::from_value(args.clone()).unwrap();
        assert_eq!(parsed.query.as_deref(), Some("Ana"));
        assert_eq!(parsed.limit, Some(5));
        assert_keys(&args, &["query", "limit"]);

        let args = call(parse_contacts(&s(&["search"])).unwrap(), "search_contacts");
        let parsed: SearchContactsIn = serde_json::from_value(args.clone()).unwrap();
        assert_eq!(parsed.query, None);
        assert_keys(&args, &[]);
        assert_usage(parse_contacts(&s(&["search", "--limit", "x"])));

        let args = call(
            parse_contacts(&s(&[
                "timeline",
                "c1",
                "--account",
                "a@x.io",
                "--offset",
                "2",
            ]))
            .unwrap(),
            "get_contact_timeline",
        );
        let parsed: GetContactTimelineIn = serde_json::from_value(args.clone()).unwrap();
        assert_eq!(parsed.contact_id, "c1");
        assert_eq!(parsed.account_id.as_deref(), Some("a@x.io"));
        assert_eq!(parsed.offset, Some(2));
        assert_usage(parse_contacts(&s(&["timeline"])));

        let args = call(
            parse_contacts(&s(&["keep-in-touch", "--limit", "4"])).unwrap(),
            "list_keep_in_touch",
        );
        let parsed: ListKeepInTouchIn = serde_json::from_value(args.clone()).unwrap();
        assert_eq!(parsed.limit, Some(4));
        assert_keys(&args, &["limit"]);
        assert_usage(parse_contacts(&s(&["keep-in-touch", "extra"])));
    }

    #[test]
    fn meetings_list_transcript_context_match_schema() {
        let args = call(
            parse_meetings(&s(&["meetings", "list", "--limit", "3"])).unwrap(),
            "list_recordings",
        );
        let parsed: ListRecordingsIn = serde_json::from_value(args.clone()).unwrap();
        assert!(parsed.event_ref.is_none());
        assert_eq!(parsed.limit, Some(3));
        assert_keys(&args, &["limit"]);

        let args = call(
            parse_meetings(&s(&[
                "list",
                "--account",
                "a@x.io",
                "--calendar",
                "primary",
                "--event-id",
                "ev1",
                "--series",
                "s1",
            ]))
            .unwrap(),
            "list_recordings",
        );
        let parsed: ListRecordingsIn = serde_json::from_value(args.clone()).unwrap();
        let event_ref = parsed.event_ref.expect("event ref");
        assert_eq!(event_ref.account, "a@x.io");
        assert_eq!(event_ref.calendar, "primary");
        assert_eq!(event_ref.event_id, "ev1");
        assert_eq!(event_ref.series.as_deref(), Some("s1"));
        assert_usage(parse_meetings(&s(&["list", "--account", "a@x.io"])));
        assert_usage(parse_meetings(&s(&[
            "list",
            "--event-ref-json",
            "{\"account\":\"a\"}",
        ])));

        let args = call(
            parse_meetings(&s(&[
                "transcript",
                "rec1",
                "--offset",
                "10",
                "--limit",
                "20",
            ]))
            .unwrap(),
            "get_recording_transcript",
        );
        let parsed: GetRecordingTranscriptIn = serde_json::from_value(args.clone()).unwrap();
        assert_eq!(parsed.recording_id, "rec1");
        assert_eq!(parsed.offset, Some(10));
        assert_eq!(parsed.limit, Some(20));
        assert_usage(parse_meetings(&s(&["transcript"])));

        let args = call(
            parse_meetings(&s(&[
                "context",
                "--account",
                "a@x.io",
                "--calendar",
                "primary",
                "--event-id",
                "ev1",
            ]))
            .unwrap(),
            "get_meeting_context",
        );
        let parsed: GetMeetingContextIn = serde_json::from_value(args.clone()).unwrap();
        assert_eq!(parsed.account, "a@x.io");
        assert_eq!(parsed.calendar, "primary");
        assert_eq!(parsed.event_id, "ev1");
        assert_eq!(parsed.series, None);
        assert_keys(&args, &["account", "calendar", "eventId"]);
        assert_usage(parse_meetings(&s(&["context", "--account", "a@x.io"])));
    }

    fn follow_through_base() -> Vec<String> {
        s(&[
            "save-follow-through",
            "--account",
            "a@x.io",
            "--calendar",
            "primary",
            "--event-id",
            "ev1",
            "--destination-note-id",
            "n1",
            "--expected-revision",
            "2030-01-01T00:00:00Z",
            "--operation-id",
            "op-1",
            "--date",
            "2030-01-02",
            "--meeting",
            "Sync",
        ])
    }

    #[test]
    fn meetings_save_follow_through_matches_schema() {
        let mut argv = follow_through_base();
        argv.extend(s(&[
            "--summary",
            "Went well",
            "--decision",
            "Ship Friday",
            "--task",
            "Send deck",
            "--task-origin",
            "Ana",
            "--checklist",
            "Book room",
            "--link-task",
            "task-9",
            "--link-title",
            "Send deck",
            "--waiting",
            "Dana to reply",
            "--waiting-follow-up",
            "2030-01-09",
            "--waiting-account",
            "a@x.io",
            "--recording-id",
            "rec1",
            "--attach-transcript",
        ]));
        let args = call(
            parse_meetings(&argv).unwrap(),
            "save_meeting_follow_through",
        );
        let parsed: SaveMeetingFollowThroughIn = serde_json::from_value(args.clone()).unwrap();
        assert_eq!(parsed.destination_note_id, "n1");
        assert_eq!(parsed.expected_revision, "2030-01-01T00:00:00Z");
        assert_eq!(parsed.operation_id, "op-1");
        assert_eq!(parsed.date, "2030-01-02");
        assert_eq!(parsed.meeting, "Sync");
        assert_eq!(parsed.summary.as_deref(), Some("Went well"));
        assert_eq!(parsed.recording_id.as_deref(), Some("rec1"));
        assert_eq!(parsed.attach_transcript, Some(true));
        assert_eq!(parsed.event_ref.account, "a@x.io");
        assert_eq!(parsed.event_ref.event_id, "ev1");
        assert_eq!(parsed.items.len(), 5);
        assert!(matches!(
            parsed.items[0],
            FollowThroughItemIn::Decision { .. }
        ));
        assert!(matches!(parsed.items[1], FollowThroughItemIn::Task { .. }));
        assert!(matches!(
            parsed.items[2],
            FollowThroughItemIn::Checklist { .. }
        ));
        assert!(matches!(parsed.items[3], FollowThroughItemIn::Link { .. }));
        assert!(matches!(
            parsed.items[4],
            FollowThroughItemIn::Waiting { .. }
        ));
        assert_keys(
            &args,
            &[
                "eventRef",
                "destinationNoteId",
                "expectedRevision",
                "operationId",
                "date",
                "meeting",
                "summary",
                "items",
                "recordingId",
                "attachTranscript",
            ],
        );

        // Item-object and whole-array JSON forms validate identically.
        let mut argv = follow_through_base();
        argv.extend(s(&[
            "--item",
            "{\"kind\":\"action\",\"text\":\"Email Ana\"}",
            "--item",
            "{\"kind\":\"question\",\"text\":\"Budget?\"}",
        ]));
        let args = call(
            parse_meetings(&argv).unwrap(),
            "save_meeting_follow_through",
        );
        let parsed: SaveMeetingFollowThroughIn = serde_json::from_value(args).unwrap();
        assert_eq!(parsed.items.len(), 2);

        let mut argv = follow_through_base();
        argv.extend(s(&[
            "--items-json",
            "[{\"kind\":\"decision\",\"text\":\"Ship\"}]",
        ]));
        let args = call(
            parse_meetings(&argv).unwrap(),
            "save_meeting_follow_through",
        );
        let parsed: SaveMeetingFollowThroughIn = serde_json::from_value(args).unwrap();
        assert_eq!(parsed.items.len(), 1);
    }

    #[test]
    fn meetings_save_follow_through_errors() {
        // Missing every required field.
        assert_usage(parse_meetings(&s(&["save-follow-through"])));
        // Required fields but no items.
        assert_usage(parse_meetings(&follow_through_base()));
        // Invalid item JSON and unknown kind.
        let mut argv = follow_through_base();
        argv.extend(s(&["--item", "not-json"]));
        assert_usage(parse_meetings(&argv));
        let mut argv = follow_through_base();
        argv.extend(s(&["--item", "{\"kind\":\"bogus\",\"text\":\"x\"}"]));
        assert_usage(parse_meetings(&argv));
        // --items-json cannot mix with shorthand items.
        let mut argv = follow_through_base();
        argv.extend(s(&[
            "--items-json",
            "[{\"kind\":\"decision\",\"text\":\"x\"}]",
            "--decision",
            "y",
        ]));
        assert_usage(parse_meetings(&argv));
        // Partial waiting triple.
        let mut argv = follow_through_base();
        argv.extend(s(&["--waiting", "Dana", "--task", "x"]));
        assert_usage(parse_meetings(&argv));
        // Unknown flag.
        let mut argv = follow_through_base();
        argv.extend(s(&["--decision", "x", "--bogus"]));
        assert_usage(parse_meetings(&argv));
    }

    #[test]
    fn workspace_unknown_subcommands_are_usage_errors() {
        for (parse, group) in [
            (
                parse_tasks as fn(&[String]) -> Result<CliAction, CliError>,
                "tasks",
            ),
            (parse_notes, "notes"),
            (parse_calendar, "calendar"),
            (parse_contacts, "contacts"),
            (parse_meetings, "meetings"),
        ] {
            // Bare groups default to list; `ls` aliases it.
            assert!(matches!(
                parse(&s(&[])).unwrap(),
                CliAction::ToolCall { .. }
            ));
            assert!(matches!(
                parse(&s(&["ls"])).unwrap(),
                CliAction::ToolCall { .. }
            ));
            assert_usage(parse(&s(&["bogus"])));
            let err = parse(&s(&["lst"])).unwrap_err();
            assert_eq!(err.exit_code, 2);
            assert!(
                err.message.contains("did you mean 'list'"),
                "{group}: {}",
                err.message
            );
            assert!(matches!(
                parse(&s(&[group, "--help"])).unwrap(),
                CliAction::Help { .. }
            ));
        }
    }

    #[test]
    fn post_group_slices_keep_group_named_values() {
        let args = call(
            parse_notes(&s(&["search", "notes"])).unwrap(),
            "search_notes",
        );
        let parsed: SearchNotesIn = serde_json::from_value(args).unwrap();
        assert_eq!(parsed.query, "notes");

        let args = call(
            parse_tasks(&s(&["create", "tasks"])).unwrap(),
            "create_task",
        );
        let parsed: CreateTaskIn = serde_json::from_value(args).unwrap();
        assert_eq!(parsed.title, "tasks");
    }

    #[test]
    fn mixed_flags_and_positionals_fill_next_empty_slot() {
        // Leading --from flag: positionals fill to/time-zone, not from.
        let args = call(
            parse_calendar(&s(&[
                "list",
                "--from",
                "2030-01-01T00:00:00Z",
                "2030-01-08T00:00:00Z",
                "UTC",
            ]))
            .unwrap(),
            "list_events",
        );
        let parsed: ListEventsIn = serde_json::from_value(args).unwrap();
        assert_eq!(parsed.time_min, "2030-01-01T00:00:00Z");
        assert_eq!(parsed.time_max, "2030-01-08T00:00:00Z");
        assert_eq!(parsed.time_zone, "UTC");

        // Leftover positional with every slot set by flags is refused.
        assert_usage(parse_calendar(&s(&[
            "list",
            "--from",
            "2030-01-01T00:00:00Z",
            "--to",
            "2030-01-08T00:00:00Z",
            "--time-zone",
            "UTC",
            "extra",
        ])));

        let args = call(
            parse_calendar(&s(&[
                "availability",
                "--time-zone",
                "UTC",
                "2030-01-01T00:00:00Z",
                "2030-01-08T00:00:00Z",
            ]))
            .unwrap(),
            "find_availability",
        );
        let parsed: FindAvailabilityIn = serde_json::from_value(args).unwrap();
        assert_eq!(parsed.range_start, "2030-01-01T00:00:00Z");
        assert_eq!(parsed.range_end, "2030-01-08T00:00:00Z");
        assert_eq!(parsed.time_zone, "UTC");

        let args = call(
            parse_meetings(&s(&["context", "--account", "a@x.io", "primary", "ev1"])).unwrap(),
            "get_meeting_context",
        );
        let parsed: GetMeetingContextIn = serde_json::from_value(args).unwrap();
        assert_eq!(parsed.account, "a@x.io");
        assert_eq!(parsed.calendar, "primary");
        assert_eq!(parsed.event_id, "ev1");
        assert_usage(parse_meetings(&s(&[
            "context",
            "--account",
            "a@x.io",
            "--calendar",
            "primary",
            "--event-id",
            "ev1",
            "--series",
            "s1",
            "extra",
        ])));

        let args = call(
            parse_notes(&s(&[
                "add",
                "--thread-id",
                "a@x.io:t1",
                "m1",
                "Jan 2",
                "--new-note-title",
                "Fresh",
            ]))
            .unwrap(),
            "add_to_note",
        );
        let parsed: AddToNoteIn = serde_json::from_value(args).unwrap();
        assert_eq!(parsed.thread_id, "a@x.io:t1");
        assert_eq!(parsed.message_id, "m1");
        assert_eq!(parsed.date_label, "Jan 2");
        assert_usage(parse_notes(&s(&[
            "add",
            "--thread-id",
            "t",
            "--message-id",
            "m",
            "--date-label",
            "Jan 2",
            "extra",
            "--new-note-title",
            "Fresh",
        ])));
    }

    #[test]
    fn duplicate_conflicting_and_negative_flags_are_refused() {
        assert_usage(parse_notes(&s(&[
            "create",
            "--title",
            "T",
            "--body",
            "a",
            "--content",
            "b",
        ])));
        assert_usage(parse_notes(&s(&[
            "create", "--title", "T", "--body", "a", "--body", "b",
        ])));
        assert_usage(parse_notes(&s(&[
            "update",
            "n1",
            "--expected-updated-at",
            "2030-01-01T00:00:00Z",
            "--expected-updated-at",
            "2030-01-02T00:00:00Z",
            "--title",
            "x",
        ])));
        assert_usage(parse_tasks(&s(&[
            "create",
            "x",
            "--due",
            "2030-01-02",
            "--due-value",
            "2030-01-03",
        ])));
        assert_usage(parse_tasks(&s(&[
            "create",
            "x",
            "--due-kind",
            "none",
            "--due",
            "2030-01-02",
        ])));
        assert_usage(parse_tasks(&s(&["list", "--limit", "1", "--limit", "2"])));
        assert_usage(parse_tasks(&s(&["list", "--limit", "-1"])));
        assert_usage(parse_notes(&s(&["search", "q", "--offset", "-1"])));
        assert_usage(parse_notes(&s(&["list", "--offset", "-1"])));
        assert_usage(parse_tasks(&s(&[
            "create",
            "x",
            "--repeat-interval-days",
            "0",
        ])));
        assert_usage(parse_tasks(&s(&[
            "create",
            "x",
            "--repeat-interval-days",
            "366",
        ])));
        assert_usage(parse_tasks(&s(&[
            "create",
            "x",
            "--repeat-interval-days",
            "-1",
        ])));
        assert_usage(parse_calendar(&s(&[
            "availability",
            "--from",
            "2030-01-01T00:00:00Z",
            "--to",
            "2030-01-08T00:00:00Z",
            "--time-zone",
            "UTC",
            "--duration-minutes",
            "-5",
        ])));
        assert_usage(parse_calendar(&s(&[
            "availability",
            "--from",
            "2030-01-01T00:00:00Z",
            "--to",
            "2030-01-08T00:00:00Z",
            "--time-zone",
            "UTC",
            "--slot-increment-minutes",
            "-1",
        ])));
        assert_usage(parse_calendar(&s(&[
            "availability",
            "--from",
            "2030-01-01T00:00:00Z",
            "--to",
            "2030-01-08T00:00:00Z",
            "--time-zone",
            "UTC",
            "--drive-time-buffer-minutes",
            "-1",
        ])));
    }

    #[test]
    fn required_and_empty_value_checks_are_refused() {
        assert_usage(parse_notes(&s(&["get", "--note-id", ""])));
        assert_usage(parse_notes(&s(&[
            "update",
            "n1",
            "--expected-updated-at",
            "2030-01-01T00:00:00Z",
        ])));
        // `notes list --filter daily_dates` defaults to the last 30 days.
        let daily_default = call(
            parse_notes(&s(&["list", "--filter", "daily_dates"])).unwrap(),
            "list_notes",
        );
        let today = chrono::Local::now().date_naive();
        assert_eq!(daily_default["to"], today.format("%Y-%m-%d").to_string());
        assert_eq!(
            daily_default["from"],
            (today - chrono::Duration::days(29))
                .format("%Y-%m-%d")
                .to_string()
        );
        let daily_from = call(
            parse_notes(&s(&[
                "list",
                "--filter",
                "daily_dates",
                "--from",
                "2030-01-01",
            ]))
            .unwrap(),
            "list_notes",
        );
        assert_eq!(daily_from["from"], "2030-01-01");
        assert_eq!(daily_from["to"], "2030-01-30");
        let daily_to = call(
            parse_notes(&s(&[
                "list",
                "--filter",
                "daily_dates",
                "--to",
                "2030-01-30",
            ]))
            .unwrap(),
            "list_notes",
        );
        assert_eq!(daily_to["from"], "2030-01-01");
        assert_eq!(daily_to["to"], "2030-01-30");
        assert_usage(parse_notes(&s(&[
            "list",
            "--filter",
            "daily_dates",
            "--from",
            "2030-02-01",
            "--to",
            "2030-01-01",
        ])));
        assert_usage(parse_notes(&s(&[
            "list",
            "--from",
            "2030-01-01",
            "--to",
            "2030-01-31",
        ])));
        assert_usage(parse_notes(&s(&[
            "list",
            "--filter",
            "recent",
            "--from",
            "2030-01-01",
            "--to",
            "2030-01-31",
        ])));
    }

    #[test]
    fn invalid_dates_and_timestamps_are_refused() {
        assert_usage(parse_notes(&s(&["daily", "2030-13-01"])));
        assert_usage(parse_notes(&s(&["daily", "2030-1-02"])));
        assert_usage(parse_notes(&s(&[
            "append-daily",
            "2030-02-30",
            "--text",
            "hello",
        ])));
        assert_usage(parse_notes(&s(&[
            "list",
            "--filter",
            "daily_dates",
            "--from",
            "2030-13-01",
            "--to",
            "2030-01-31",
        ])));
        assert_usage(parse_calendar(&s(&[
            "list",
            "--from",
            "banana",
            "--to",
            "2030-01-08T00:00:00Z",
            "--time-zone",
            "UTC",
        ])));
        assert_usage(parse_calendar(&s(&[
            "create",
            "--title",
            "Sync",
            "--start",
            "banana",
            "--end",
            "2030-01-02T10:00:00Z",
        ])));
        let mut argv = follow_through_base();
        for value in argv.iter_mut() {
            if value == "2030-01-02" {
                *value = "banana".to_string();
            }
        }
        argv.extend(s(&["--decision", "Ship"]));
        assert_usage(parse_meetings(&argv));
    }

    #[test]
    fn json_passthrough_unknown_keys_are_stripped() {
        assert_usage(parse_calendar(&s(&[
            "availability",
            "--from",
            "2030-01-01T00:00:00Z",
            "--to",
            "2030-01-08T00:00:00Z",
            "--time-zone",
            "UTC",
            "--working-window-json",
            "{\"weekday\":7,\"start\":\"09:00\",\"end\":\"17:00\"}",
        ])));
        let args = call(
            parse_calendar(&s(&[
                "availability",
                "--from",
                "2030-01-01T00:00:00Z",
                "--to",
                "2030-01-08T00:00:00Z",
                "--time-zone",
                "UTC",
                "--working-window-json",
                "{\"weekday\":1,\"start\":\"09:00\",\"end\":\"17:00\",\"bogus\":1}",
            ]))
            .unwrap(),
            "find_availability",
        );
        let windows = args
            .as_object()
            .expect("args object")
            .get("workingWindows")
            .expect("working windows");
        assert_eq!(windows.as_array().expect("windows array").len(), 1);
        assert_keys(&windows[0], &["weekday", "start", "end"]);

        let args = call(
            parse_meetings(&s(&[
                "list",
                "--event-ref-json",
                "{\"account\":\"a\",\"calendar\":\"c\",\"eventId\":\"e\",\"bogus\":1}",
            ]))
            .unwrap(),
            "list_recordings",
        );
        let event_ref = args
            .as_object()
            .expect("args object")
            .get("eventRef")
            .expect("event ref");
        assert_keys(event_ref, &["account", "calendar", "eventId"]);

        let mut argv = follow_through_base();
        argv.extend(s(&[
            "--item",
            "{\"kind\":\"action\",\"text\":\"Email Ana\",\"bogus\":1}",
        ]));
        let args = call(
            parse_meetings(&argv).unwrap(),
            "save_meeting_follow_through",
        );
        let items = args
            .as_object()
            .expect("args object")
            .get("items")
            .expect("items");
        assert_keys(&items[0], &["kind", "text"]);

        let mut argv = follow_through_base();
        argv.extend(s(&[
            "--items-json",
            "[{\"kind\":\"decision\",\"text\":\"Ship\",\"bogus\":1}]",
        ]));
        let args = call(
            parse_meetings(&argv).unwrap(),
            "save_meeting_follow_through",
        );
        let items = args
            .as_object()
            .expect("args object")
            .get("items")
            .expect("items");
        assert_keys(&items[0], &["kind", "text"]);
    }

    #[test]
    fn calendar_create_all_day_allows_iso_dates_and_rejects_them_without_flag() {
        let args = call(
            parse_calendar(&s(&[
                "create",
                "Offsite",
                "--start",
                "2026-12-28",
                "--end",
                "2026-12-30",
                "--all-day",
            ]))
            .unwrap(),
            "create_event",
        );
        assert_eq!(args["allDay"], true);
        assert_eq!(args["start"], "2026-12-28");
        assert_eq!(args["end"], "2026-12-30");

        let err = parse_calendar(&s(&[
            "create",
            "Timed",
            "--start",
            "2026-12-28",
            "--end",
            "2026-12-30",
        ]))
        .unwrap_err();
        assert_eq!(err.exit_code, 2);
    }

    #[test]
    fn all_list_subcommands_work_with_no_flags_and_sensible_defaults() {
        // Calendar list defaults to a 7-day window in a non-empty timezone.
        let cal_args = call(parse_calendar(&s(&["list"])).unwrap(), "list_events");
        let cal: ListEventsIn = serde_json::from_value(cal_args).unwrap();
        assert!(!cal.time_zone.is_empty());
        let start = chrono::DateTime::parse_from_rfc3339(&cal.time_min).unwrap();
        let end = chrono::DateTime::parse_from_rfc3339(&cal.time_max).unwrap();
        let hours = (end - start).num_hours();
        assert!(
            (167..=169).contains(&hours),
            "expected ~7d default window (DST tolerant), got {hours}h"
        );

        // --today covers 1 day; --week covers 7; --days 3 covers 3.
        let cal_today = call(
            parse_calendar(&s(&["list", "--today", "--time-zone", "UTC"])).unwrap(),
            "list_events",
        );
        let parsed: ListEventsIn = serde_json::from_value(cal_today).unwrap();
        let s_t = chrono::DateTime::parse_from_rfc3339(&parsed.time_min).unwrap();
        let e_t = chrono::DateTime::parse_from_rfc3339(&parsed.time_max).unwrap();
        assert_eq!((e_t - s_t).num_hours(), 24);

        let cal_days = call(
            parse_calendar(&s(&[
                "list",
                "--from",
                "2026-12-28",
                "--days",
                "3",
                "--time-zone",
                "UTC",
            ]))
            .unwrap(),
            "list_events",
        );
        assert_eq!(cal_days["timeMin"], "2026-12-28T00:00:00Z");
        assert_eq!(cal_days["timeMax"], "2026-12-31T00:00:00Z");

        // Same-day YYYY-MM-DD covers the full day inclusively (exclusive next day).
        let cal_same = call(
            parse_calendar(&s(&[
                "list",
                "--from",
                "2026-12-28",
                "--to",
                "2026-12-28",
                "--time-zone",
                "UTC",
            ]))
            .unwrap(),
            "list_events",
        );
        assert_eq!(cal_same["timeMin"], "2026-12-28T00:00:00Z");
        assert_eq!(cal_same["timeMax"], "2026-12-29T00:00:00Z");

        // --to in the past defaults --from to 7 days earlier.
        let cal_past = call(
            parse_calendar(&s(&["list", "--to", "2020-01-10", "--time-zone", "UTC"])).unwrap(),
            "list_events",
        );
        assert_eq!(cal_past["timeMin"], "2020-01-04T00:00:00Z");
        assert_eq!(cal_past["timeMax"], "2020-01-11T00:00:00Z");

        // Conflicts and invalid bounds exit 2.
        assert_usage(parse_calendar(&s(&["list", "--today", "--week"])));
        assert_usage(parse_calendar(&s(&["list", "--today", "--days", "2"])));
        assert_usage(parse_calendar(&s(&[
            "list",
            "--today",
            "--from",
            "2026-12-28",
        ])));
        assert_usage(parse_calendar(&s(&[
            "list",
            "--days",
            "3",
            "--to",
            "2026-12-31",
        ])));
        assert_usage(parse_calendar(&s(&["list", "--days", "0"])));
        assert_usage(parse_calendar(&s(&["list", "--days", "366"])));
        assert_usage(parse_calendar(&s(&[
            "list",
            "--from",
            "2026-12-29",
            "--to",
            "2026-12-28",
            "--time-zone",
            "UTC",
        ])));

        // Calendar availability also works out of the box and with --today/--days.
        let avail_default = call(
            parse_calendar(&s(&["availability"])).unwrap(),
            "find_availability",
        );
        let parsed_avail: FindAvailabilityIn = serde_json::from_value(avail_default).unwrap();
        assert!(!parsed_avail.time_zone.is_empty());
        let avail_days = call(
            parse_calendar(&s(&["availability", "--days", "5", "--time-zone", "UTC"])).unwrap(),
            "find_availability",
        );
        let parsed_a: FindAvailabilityIn = serde_json::from_value(avail_days).unwrap();
        let a_s = chrono::DateTime::parse_from_rfc3339(&parsed_a.range_start).unwrap();
        let a_e = chrono::DateTime::parse_from_rfc3339(&parsed_a.range_end).unwrap();
        assert_eq!((a_e - a_s).num_hours(), 120);

        // Domain list subcommands work with zero arguments.
        let _ = call(parse_tasks(&s(&["list"])).unwrap(), "list_tasks");
        let _ = call(parse_notes(&s(&["list"])).unwrap(), "list_notes");
        let _ = call(parse_meetings(&s(&["list"])).unwrap(), "list_recordings");
        let c_default = call(parse_contacts(&s(&["list"])).unwrap(), "search_contacts");
        assert_eq!(c_default, serde_json::json!({}));
        let c_paged = call(
            parse_contacts(&s(&["list", "--limit", "10", "--offset", "5"])).unwrap(),
            "search_contacts",
        );
        assert_eq!(c_paged, serde_json::json!({ "limit": 10, "offset": 5 }));
        assert_usage(parse_contacts(&s(&["list", "extra"])));
        assert_usage(parse_contacts(&s(&["list", "--bogus", "x"])));
    }

    #[test]
    fn bare_workspace_groups_default_to_list_with_ls_alias() {
        let _ = call(parse_tasks(&s(&[])).unwrap(), "list_tasks");
        let _ = call(parse_tasks(&s(&["tasks"])).unwrap(), "list_tasks");
        let _ = call(parse_tasks(&s(&["ls"])).unwrap(), "list_tasks");
        let args = call(parse_tasks(&s(&["-n", "3"])).unwrap(), "list_tasks");
        assert_eq!(args["limit"], 3);

        let _ = call(parse_notes(&s(&[])).unwrap(), "list_notes");
        let args = call(
            parse_notes(&s(&["ls", "--limit", "2"])).unwrap(),
            "list_notes",
        );
        assert_eq!(args["limit"], 2);

        let _ = call(parse_calendar(&s(&[])).unwrap(), "list_events");
        let _ = call(parse_calendar(&s(&["ls"])).unwrap(), "list_events");

        let _ = call(parse_contacts(&s(&[])).unwrap(), "search_contacts");
        let _ = call(parse_contacts(&s(&["ls"])).unwrap(), "search_contacts");

        let _ = call(parse_meetings(&s(&[])).unwrap(), "list_recordings");
        let _ = call(parse_meetings(&s(&["ls"])).unwrap(), "list_recordings");

        assert_usage(parse_notes(&s(&["--bogus"])));
        assert_usage(parse_tasks(&s(&["--bogus", "x"])));
    }

    #[test]
    fn short_flags_aliases_and_blank_values_across_workspace() {
        // `-n` / `-a` wherever --limit / --account exist.
        let args = call(
            parse_tasks(&s(&["list", "-n", "2", "-a", "a@x.io"])).unwrap(),
            "list_tasks",
        );
        assert_eq!(args["limit"], 2);
        assert_eq!(args["accountId"], "a@x.io");
        let args = call(
            parse_notes(&s(&["search", "q", "-n", "1"])).unwrap(),
            "search_notes",
        );
        assert_eq!(args["limit"], 1);
        let args = call(
            parse_contacts(&s(&["search", "Ana", "-n", "7"])).unwrap(),
            "search_contacts",
        );
        assert_eq!(args["limit"], 7);
        let args = call(
            parse_calendar(&s(&["respond", "ev1", "accepted", "-a", "a@x.io"])).unwrap(),
            "respond_to_event",
        );
        assert_eq!(args["accountId"], "a@x.io");

        // `--account-id` on meetings list/context.
        let args = call(
            parse_meetings(&s(&[
                "list",
                "--account-id",
                "a@x.io",
                "--calendar",
                "cal",
                "--event-id",
                "ev",
            ]))
            .unwrap(),
            "list_recordings",
        );
        assert_eq!(args["eventRef"]["account"], "a@x.io");
        assert_eq!(args["eventRef"]["calendar"], "cal");
        let args = call(
            parse_meetings(&s(&[
                "context",
                "-a",
                "a@x.io",
                "--calendar",
                "cal",
                "--event-id",
                "ev",
            ]))
            .unwrap(),
            "get_meeting_context",
        );
        assert_eq!(args["account"], "a@x.io");

        // `--tz` on tasks create/update.
        let args = call(
            parse_tasks(&s(&[
                "create",
                "x",
                "--tz",
                "Europe/London",
                "--due",
                "2030-01-01 09:00",
            ]))
            .unwrap(),
            "create_task",
        );
        assert_eq!(args["timeZone"], "Europe/London");
        let args = call(
            parse_tasks(&s(&["update", "t1", "--tz", "UTC"])).unwrap(),
            "update_task",
        );
        assert_eq!(args["timeZone"], "UTC");

        // `--revision` spells the expected-value flags on notes.
        let args = call(
            parse_notes(&s(&[
                "update",
                "n1",
                "--revision",
                "2030-01-01T00:00:00Z",
                "--title",
                "New",
            ]))
            .unwrap(),
            "update_note",
        );
        assert_eq!(args["expectedUpdatedAt"], "2030-01-01T00:00:00Z");
        let args = call(
            parse_notes(&s(&[
                "append-daily",
                "2030-01-01",
                "--text",
                "hi",
                "--revision",
                "rev-1",
            ]))
            .unwrap(),
            "append_daily_note",
        );
        assert_eq!(args["expectedUpdatedAt"], "rev-1");
        let args = call(
            parse_notes(&s(&[
                "add",
                "--thread-id",
                "t1",
                "--message-id",
                "m1",
                "--date-label",
                "L",
                "--target-note-id",
                "n1",
                "--revision",
                "rev-2",
            ]))
            .unwrap(),
            "add_to_note",
        );
        assert_eq!(args["expectedUpdatedAt"], "rev-2");

        // Blank identifier values are refused.
        assert_usage(parse_calendar(&s(&[
            "respond",
            "ev1",
            "accepted",
            "--calendar",
            " ",
        ])));
        assert_usage(parse_calendar(&s(&[
            "respond",
            "ev1",
            "accepted",
            "--event-id",
            "",
        ])));
        assert_usage(parse_notes(&s(&["get", "--note-id", " "])));
        assert_usage(parse_notes(&s(&[
            "update",
            "--note-id",
            "",
            "--revision",
            "r",
            "--title",
            "x",
        ])));
        assert_usage(parse_contacts(&s(&["timeline", "--contact-id", ""])));
        assert_usage(parse_contacts(&s(&["timeline", "c1", "--account", " "])));
        assert_usage(parse_meetings(&s(&["transcript", "--recording-id", " "])));
        assert_usage(parse_meetings(&s(&["list", "--calendar", ""])));
        assert_usage(parse_tasks(&s(&["update", "t1", "--task-id", ""])));
        assert_usage(parse_tasks(&s(&["create", "x", "--time-zone", " "])));
        assert_usage(parse_tasks(&s(&["create", "x", "-a", ""])));
        assert_usage(parse_notes(&s(&[
            "add",
            "--thread-id",
            " ",
            "--message-id",
            "m1",
            "--date-label",
            "L",
            "--target-note-id",
            "n1",
        ])));
        assert_usage(parse_notes(&s(&[
            "add",
            "--thread-id",
            "t1",
            "--message-id",
            "",
            "--date-label",
            "L",
            "--target-note-id",
            "n1",
        ])));
    }

    #[test]
    fn notes_daily_and_append_daily_accept_keywords_and_default_today() {
        let today = chrono::Local::now().date_naive();
        let fmt = |date: chrono::NaiveDate| date.format("%Y-%m-%d").to_string();
        for (raw, expected) in [
            ("today", today),
            ("tomorrow", today + chrono::Duration::days(1)),
            ("yesterday", today - chrono::Duration::days(1)),
        ] {
            let args = call(parse_notes(&s(&["daily", raw])).unwrap(), "get_daily_note");
            assert_eq!(args["date"], fmt(expected), "{raw}");
            let args = call(
                parse_notes(&s(&["daily", "--date", raw])).unwrap(),
                "get_daily_note",
            );
            assert_eq!(args["date"], fmt(expected), "{raw}");
            let args = call(
                parse_notes(&s(&["append-daily", raw, "--text", "hi"])).unwrap(),
                "append_daily_note",
            );
            assert_eq!(args["date"], fmt(expected), "{raw}");
            let args = call(
                parse_notes(&s(&["append-daily", "--date", raw, "--text", "hi"])).unwrap(),
                "append_daily_note",
            );
            assert_eq!(args["date"], fmt(expected), "{raw}");
        }
        // Bare daily and dateless append-daily both mean today.
        let args = call(parse_notes(&s(&["daily"])).unwrap(), "get_daily_note");
        assert_eq!(args["date"], fmt(today));
        let args = call(
            parse_notes(&s(&["append-daily", "--text", "hi"])).unwrap(),
            "append_daily_note",
        );
        assert_eq!(args["date"], fmt(today));

        assert_usage(parse_notes(&s(&["daily", "2026-13-45"])));
        assert_usage(parse_notes(&s(&[
            "append-daily",
            "2026-13-45",
            "--text",
            "hi",
        ])));
        assert_usage(parse_notes(&s(&[
            "append-daily",
            "--date",
            "2026-13-45",
            "--text",
            "hi",
        ])));

        // Flag and positional resolving to the same date agree;
        // different dates conflict.
        let args = call(
            parse_notes(&s(&[
                "append-daily",
                "today",
                "--date",
                "today",
                "--text",
                "hi",
            ]))
            .unwrap(),
            "append_daily_note",
        );
        assert_eq!(args["date"], fmt(today));
        assert_usage(parse_notes(&s(&[
            "append-daily",
            "today",
            "--date",
            "tomorrow",
            "--text",
            "hi",
        ])));
    }

    #[test]
    fn notes_list_daily_dates_accept_keywords() {
        let today = chrono::Local::now().date_naive();
        let fmt = |date: chrono::NaiveDate| date.format("%Y-%m-%d").to_string();
        let args = call(
            parse_notes(&s(&[
                "list",
                "--filter",
                "daily_dates",
                "--from",
                "today",
                "--to",
                "tomorrow",
            ]))
            .unwrap(),
            "list_notes",
        );
        assert_eq!(args["from"], fmt(today));
        assert_eq!(args["to"], fmt(today + chrono::Duration::days(1)));

        let args = call(
            parse_notes(&s(&[
                "list",
                "--filter",
                "daily_dates",
                "--from",
                "yesterday",
            ]))
            .unwrap(),
            "list_notes",
        );
        assert_eq!(args["from"], fmt(today - chrono::Duration::days(1)));
        assert_eq!(args["to"], fmt(today));

        let args = call(
            parse_notes(&s(&[
                "list",
                "--filter",
                "daily_dates",
                "--to",
                "yesterday",
            ]))
            .unwrap(),
            "list_notes",
        );
        assert_eq!(args["to"], fmt(today - chrono::Duration::days(1)));
        assert_eq!(args["from"], fmt(today - chrono::Duration::days(30)));

        assert_usage(parse_notes(&s(&[
            "list",
            "--filter",
            "daily_dates",
            "--from",
            "2026-13-45",
        ])));
        assert_usage(parse_notes(&s(&[
            "list",
            "--filter",
            "daily_dates",
            "--from",
            "tomorrow",
            "--to",
            "yesterday",
        ])));
    }

    #[test]
    fn tasks_due_accepts_keywords_and_space_datetimes() {
        let utc_today = chrono::Utc::now().date_naive();
        let fmt = |date: chrono::NaiveDate| date.format("%Y-%m-%d").to_string();
        for (raw, expected) in [
            ("today", utc_today),
            ("tomorrow", utc_today + chrono::Duration::days(1)),
            ("yesterday", utc_today - chrono::Duration::days(1)),
            ("TODAY", utc_today),
        ] {
            let args = call(
                parse_tasks(&s(&["create", "x", "--due", raw, "--time-zone", "UTC"])).unwrap(),
                "create_task",
            );
            assert_eq!(args["dueValue"], fmt(expected), "{raw}");
            assert_eq!(args["dueKind"], "date", "{raw}");
            assert_eq!(args["timeZone"], "UTC", "{raw}");
        }
        // Local datetimes (space or T) convert to RFC 3339 in the
        // resolved zone so backend RFC 3339 readers parse them, and
        // the system zone is filled in when none is given.
        let args = call(
            parse_tasks(&s(&[
                "create",
                "x",
                "--due",
                "2030-01-01 09:00",
                "--time-zone",
                "UTC",
            ]))
            .unwrap(),
            "create_task",
        );
        assert_eq!(args["dueValue"], "2030-01-01T09:00:00+00:00");
        assert_eq!(args["dueKind"], "datetime");
        assert_eq!(args["timeZone"], "UTC");

        let args = call(
            parse_tasks(&s(&["create", "x", "--due", "2030-01-01 09:00"])).unwrap(),
            "create_task",
        );
        assert!(
            chrono::DateTime::parse_from_rfc3339(args["dueValue"].as_str().unwrap()).is_ok(),
            "{args}"
        );
        assert_eq!(args["dueKind"], "datetime");
        assert_eq!(args["timeZone"], default_time_zone());

        // An explicit zone (here via --due-value + --tz) wins, and
        // T-separated naive datetimes convert to RFC 3339 too.
        let args = call(
            parse_tasks(&s(&[
                "update",
                "t1",
                "--due-value",
                "2030-01-01 09:00:00",
                "--tz",
                "Europe/London",
            ]))
            .unwrap(),
            "update_task",
        );
        assert_eq!(args["dueValue"], "2030-01-01T09:00:00+00:00");
        assert_eq!(args["dueKind"], "datetime");
        assert_eq!(args["timeZone"], "Europe/London");

        let args = call(
            parse_tasks(&s(&[
                "update",
                "t1",
                "--due-value",
                "2030-01-01T09:00",
                "--tz",
                "UTC",
            ]))
            .unwrap(),
            "update_task",
        );
        assert_eq!(args["dueValue"], "2030-01-01T09:00:00+00:00");
        assert_eq!(args["dueKind"], "datetime");

        // Date dues carry no default zone.
        let args = call(
            parse_tasks(&s(&["create", "x", "--due", "2030-01-01"])).unwrap(),
            "create_task",
        );
        assert!(args.get("timeZone").is_none(), "{args}");

        assert_usage(parse_tasks(&s(&[
            "create",
            "x",
            "--due",
            "2030-13-01 09:00",
        ])));
        assert_usage(parse_tasks(&s(&[
            "create",
            "x",
            "--due-kind",
            "none",
            "--due",
            "today",
        ])));
    }

    #[test]
    fn calendar_range_accepts_keywords_local_datetimes_and_yesterday() {
        let today = chrono::Utc::now().date_naive();
        let fmt = |date: chrono::NaiveDate| date.format("%Y-%m-%d").to_string();

        // --yesterday: the single day starting yesterday 00:00 UTC.
        let args = call(
            parse_calendar(&s(&["list", "--yesterday", "--time-zone", "UTC"])).unwrap(),
            "list_events",
        );
        assert_eq!(
            args["timeMin"],
            format!("{}T00:00:00Z", fmt(today - chrono::Duration::days(1)))
        );
        assert_eq!(args["timeMax"], format!("{}T00:00:00Z", fmt(today)));

        // Keyword bounds cover whole days.
        let args = call(
            parse_calendar(&s(&[
                "list",
                "--from",
                "today",
                "--to",
                "today",
                "--time-zone",
                "UTC",
            ]))
            .unwrap(),
            "list_events",
        );
        assert_eq!(args["timeMin"], format!("{}T00:00:00Z", fmt(today)));
        assert_eq!(
            args["timeMax"],
            format!("{}T00:00:00Z", fmt(today + chrono::Duration::days(1)))
        );

        // A lone keyword --from spans 7 days from that date.
        let args = call(
            parse_calendar(&s(&["list", "--from", "tomorrow", "--time-zone", "UTC"])).unwrap(),
            "list_events",
        );
        assert_eq!(
            args["timeMin"],
            format!("{}T00:00:00Z", fmt(today + chrono::Duration::days(1)))
        );
        assert_eq!(
            args["timeMax"],
            format!("{}T00:00:00Z", fmt(today + chrono::Duration::days(8)))
        );

        // Local datetimes resolve in the named zone (EST in January).
        let args = call(
            parse_calendar(&s(&[
                "availability",
                "--from",
                "2030-01-01T09:00",
                "--to",
                "2030-01-01 17:00",
                "--time-zone",
                "America/New_York",
            ]))
            .unwrap(),
            "find_availability",
        );
        assert!(
            args["rangeStart"]
                .as_str()
                .expect("rangeStart")
                .contains("-05:00"),
            "{args}"
        );
        assert!(
            args["rangeEnd"]
                .as_str()
                .expect("rangeEnd")
                .contains("17:00"),
            "{args}"
        );

        // --today=false is not the preset, so --yesterday still applies.
        let _ = call(
            parse_calendar(&s(&[
                "list",
                "--today=false",
                "--yesterday",
                "--time-zone",
                "UTC",
            ]))
            .unwrap(),
            "list_events",
        );

        assert_usage(parse_calendar(&s(&["list", "--yesterday", "--today"])));
        assert_usage(parse_calendar(&s(&["list", "--yesterday", "--week"])));
        assert_usage(parse_calendar(&s(&["list", "--yesterday", "--days", "2"])));
        assert_usage(parse_calendar(&s(&[
            "list",
            "--yesterday",
            "--from",
            "2030-01-01",
        ])));
        assert_usage(parse_calendar(&s(&[
            "list",
            "--yesterday",
            "--to",
            "2030-01-01",
        ])));
        assert_usage(parse_calendar(&s(&[
            "availability",
            "--yesterday",
            "--today",
        ])));
    }

    #[test]
    fn calendar_create_update_durations_local_times_and_defaults() {
        // Timed create without end/duration defaults to +30 minutes.
        let args = call(
            parse_calendar(&s(&[
                "create",
                "--title",
                "x",
                "--start",
                "2030-01-02T09:00:00Z",
            ]))
            .unwrap(),
            "create_event",
        );
        assert_eq!(args["end"], "2030-01-02T09:30:00Z");

        // Local starts resolve in --tz; the default end follows.
        let args = call(
            parse_calendar(&s(&[
                "create",
                "--title",
                "x",
                "--start",
                "2030-01-02 09:00",
                "--tz",
                "America/New_York",
            ]))
            .unwrap(),
            "create_event",
        );
        assert!(
            args["start"].as_str().expect("start").contains("-05:00"),
            "{args}"
        );
        assert_eq!(args["end"], "2030-01-02T14:30:00Z");

        // --duration / --duration-minutes spellings.
        for (flag, value, expected_end) in [
            ("--duration", "1h", "2030-01-02T10:00:00Z"),
            ("--duration", "1h30m", "2030-01-02T10:30:00Z"),
            ("--duration", "45", "2030-01-02T09:45:00Z"),
            ("--duration-minutes", "45", "2030-01-02T09:45:00Z"),
        ] {
            let argv: Vec<String> = [
                "create",
                "--title",
                "x",
                "--start",
                "2030-01-02T09:00:00Z",
                flag,
                value,
            ]
            .iter()
            .map(|part| part.to_string())
            .collect();
            let args = call(parse_calendar(&argv).unwrap(), "create_event");
            assert_eq!(args["end"], expected_end, "{flag} {value}");
        }

        assert_usage(parse_calendar(&s(&[
            "create",
            "--title",
            "x",
            "--start",
            "2030-01-02T09:00:00Z",
            "--end",
            "2030-01-02T10:00:00Z",
            "--duration",
            "1h",
        ])));
        assert_usage(parse_calendar(&s(&[
            "create",
            "--title",
            "x",
            "--all-day",
            "--start",
            "2030-01-02",
            "--duration",
            "1h",
        ])));
        assert_usage(parse_calendar(&s(&[
            "create",
            "--title",
            "x",
            "--start",
            "2030-01-02T09:00:00Z",
            "--duration",
            "0m",
        ])));
        assert_usage(parse_calendar(&s(&[
            "create",
            "--title",
            "x",
            "--start",
            "2030-01-02T09:00:00Z",
            "--duration",
            "bogus",
        ])));
        assert_usage(parse_calendar(&s(&[
            "create",
            "--title",
            "x",
            "--start",
            "2030-01-02T09:00:00Z",
            "--duration",
            "1h",
            "--duration-minutes",
            "30",
        ])));

        // All-day create: keyword start, default end is start + 1 day.
        let today = chrono::Utc::now().date_naive();
        let fmt = |date: chrono::NaiveDate| date.format("%Y-%m-%d").to_string();
        let args = call(
            parse_calendar(&s(&[
                "create",
                "--title",
                "x",
                "--all-day",
                "--start",
                "tomorrow",
                "--time-zone",
                "UTC",
            ]))
            .unwrap(),
            "create_event",
        );
        assert_eq!(args["start"], fmt(today + chrono::Duration::days(1)));
        assert_eq!(args["end"], fmt(today + chrono::Duration::days(2)));

        // start must precede end, for both timed and all-day events.
        assert_usage(parse_calendar(&s(&[
            "create",
            "--title",
            "x",
            "--start",
            "2030-01-02T10:00:00Z",
            "--end",
            "2030-01-02T09:00:00Z",
        ])));
        assert_usage(parse_calendar(&s(&[
            "create",
            "--title",
            "x",
            "--start",
            "2030-01-02T09:00:00Z",
            "--end",
            "2030-01-02T09:00:00Z",
        ])));
        assert_usage(parse_calendar(&s(&[
            "create",
            "--title",
            "x",
            "--all-day",
            "--start",
            "2030-01-02",
            "--end",
            "2030-01-02",
        ])));
        assert_usage(parse_calendar(&s(&[
            "create",
            "--title",
            "x",
            "--all-day",
            "--start",
            "2030-01-03",
            "--end",
            "2030-01-02",
        ])));

        // Update computes end from --duration but still requires
        // one of --end / --duration.
        let args = call(
            parse_calendar(&s(&[
                "update",
                "ev1",
                "--title",
                "x",
                "--start",
                "2030-01-02T09:00",
                "--duration",
                "2h",
                "--time-zone",
                "UTC",
            ]))
            .unwrap(),
            "update_event",
        );
        assert_eq!(args["end"], "2030-01-02T11:00:00Z");
        assert_usage(parse_calendar(&s(&[
            "update",
            "ev1",
            "--title",
            "x",
            "--start",
            "2030-01-02T09:00:00Z",
        ])));

        // Timed starts do not take keywords or bare dates.
        assert_usage(parse_calendar(&s(&[
            "create", "--title", "x", "--start", "today",
        ])));
        assert_usage(parse_calendar(&s(&[
            "create",
            "--title",
            "x",
            "--start",
            "2030-01-02T09:00:00Z",
            "--tz",
            " ",
        ])));
    }

    #[test]
    fn meetings_save_follow_through_defaults_date_and_operation_id() {
        let today = chrono::Local::now()
            .date_naive()
            .format("%Y-%m-%d")
            .to_string();
        let args = call(
            parse_meetings(&s(&[
                "save-follow-through",
                "--account-id",
                "a@x.io",
                "--calendar",
                "cal",
                "--event-id",
                "ev",
                "--destination-note-id",
                "n1",
                "--revision",
                "rev1",
                "--meeting",
                "Sync",
                "--decision",
                "Ship it",
            ]))
            .unwrap(),
            "save_meeting_follow_through",
        );
        assert_eq!(args["date"], today);
        let operation_id = args["operationId"].as_str().expect("operationId");
        assert!(
            uuid::Uuid::parse_str(operation_id).is_ok(),
            "{operation_id}"
        );
        assert_eq!(args["expectedRevision"], "rev1");
        assert_eq!(args["eventRef"]["account"], "a@x.io");

        // Explicit keyword date and operation id still win.
        let tomorrow = (chrono::Local::now().date_naive() + chrono::Duration::days(1))
            .format("%Y-%m-%d")
            .to_string();
        let args = call(
            parse_meetings(&s(&[
                "save-follow-through",
                "--account",
                "a@x.io",
                "--calendar",
                "cal",
                "--event-id",
                "ev",
                "--destination-note-id",
                "n1",
                "--expected-revision",
                "rev1",
                "--operation-id",
                "op-1",
                "--date",
                "tomorrow",
                "--meeting",
                "Sync",
                "--decision",
                "Ship it",
            ]))
            .unwrap(),
            "save_meeting_follow_through",
        );
        assert_eq!(args["date"], tomorrow);
        assert_eq!(args["operationId"], "op-1");

        assert_usage(parse_meetings(&s(&[
            "save-follow-through",
            "--account",
            "a@x.io",
            "--calendar",
            "cal",
            "--event-id",
            "ev",
            "--destination-note-id",
            "n1",
            "--expected-revision",
            "rev1",
            "--operation-id",
            " ",
            "--meeting",
            "Sync",
            "--decision",
            "Ship it",
        ])));
        assert_usage(parse_meetings(&s(&[
            "save-follow-through",
            "--account",
            "a@x.io",
            "--calendar",
            " ",
            "--event-id",
            "ev",
            "--destination-note-id",
            "n1",
            "--expected-revision",
            "rev1",
            "--meeting",
            "Sync",
            "--decision",
            "Ship it",
        ])));
    }

    #[test]
    fn dash_body_is_stdin_shorthand_and_conflicts_with_file_sources() {
        // `-` counts as the stdin source, so pairing it with the
        // file or explicit-stdin spellings is refused up front.
        assert_usage(parse_notes(&s(&[
            "create",
            "--title",
            "t",
            "--body",
            "-",
            "--body-stdin",
        ])));
        assert_usage(parse_notes(&s(&[
            "create",
            "--title",
            "t",
            "--body",
            "-",
            "--body-file",
            "/tmp/x",
        ])));
        assert_usage(parse_notes(&s(&[
            "update",
            "n1",
            "--expected-updated-at",
            "2030-01-01T00:00:00Z",
            "--body",
            "-",
            "--body-file",
            "/tmp/x",
        ])));
        assert_usage(parse_notes(&s(&[
            "append-daily",
            "2030-01-01",
            "--text",
            "-",
            "--text-file",
            "/tmp/x",
        ])));
        assert_usage(parse_notes(&s(&[
            "append-daily",
            "2030-01-01",
            "--text",
            "-",
            "--text-stdin",
        ])));
        assert_usage(parse_notes(&s(&[
            "add",
            "--thread-id",
            "t1",
            "--message-id",
            "m1",
            "--date-label",
            "L",
            "--target-note-id",
            "n1",
            "--draft-body",
            "-",
            "--draft-body-file",
            "/tmp/x",
        ])));
        assert_usage(parse_notes(&s(&[
            "add",
            "--thread-id",
            "t1",
            "--message-id",
            "m1",
            "--date-label",
            "L",
            "--target-note-id",
            "n1",
            "--draft-body",
            "-",
            "--draft-body-stdin",
        ])));
    }

    #[test]
    fn date_start_rfc3339_handles_zones_unknown_fallback_and_dst_edges() {
        let d = |y, m, day| NaiveDate::from_ymd_opt(y, m, day).unwrap();
        assert_eq!(
            date_start_rfc3339(d(2026, 1, 15), "UTC", "--from").unwrap(),
            "2026-01-15T00:00:00Z"
        );
        // Unknown zone falls back to UTC.
        assert_eq!(
            date_start_rfc3339(d(2026, 1, 15), "No/Such_Zone", "--from").unwrap(),
            "2026-01-15T00:00:00Z"
        );
        // America/New_York: EST (UTC-5) in winter, EDT (UTC-4) in summer.
        assert_eq!(
            date_start_rfc3339(d(2026, 1, 15), "America/New_York", "--from").unwrap(),
            "2026-01-15T05:00:00Z"
        );
        assert_eq!(
            date_start_rfc3339(d(2026, 7, 15), "America/New_York", "--from").unwrap(),
            "2026-07-15T04:00:00Z"
        );
        // Midnight spring-forward gap in America/Havana (00:00 -> 01:00 CDT, UTC-4).
        assert_eq!(
            date_start_rfc3339(d(2026, 3, 8), "America/Havana", "--from").unwrap(),
            "2026-03-08T05:00:00Z"
        );
        // Midnight fall-back fold in America/Havana (00:00 occurs twice: UTC-4 then UTC-5).
        assert_eq!(
            date_start_rfc3339(d(2026, 11, 1), "America/Havana", "--from").unwrap(),
            "2026-11-01T04:00:00Z"
        );
    }
}
