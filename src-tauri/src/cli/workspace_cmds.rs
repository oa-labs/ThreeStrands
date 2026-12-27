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

use serde_json::{Map, Value};

use crate::cli::args::{
    insert_opt_bool, insert_opt_i64, insert_opt_str, insert_opt_str_vec, resolve_text_input,
    ArgCursor, CliAction, CliError,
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

/// Strips the group name when the caller passes the full argv tail
/// including it, so dispatch may pass either shape.
fn strip_group<'a>(args: &'a [String], group: &str) -> &'a [String] {
    match args.first() {
        Some(first) if first == group => &args[1..],
        // Tolerate a leading program name: [prog, group, ...].
        Some(_) if args.get(1).map(String::as_str) == Some(group) => &args[2..],
        _ => args,
    }
}

fn take_str_flag<'a>(
    cursor: &mut ArgCursor<'a>,
    current: &'a str,
    names: &[&str],
) -> Result<Option<String>, CliError> {
    for name in names {
        if let Some(value) = cursor.take_value(current, name)? {
            return Ok(Some(value));
        }
    }
    Ok(None)
}

fn take_i64_flag<'a>(
    cursor: &mut ArgCursor<'a>,
    current: &'a str,
    names: &[&str],
) -> Result<Option<i64>, CliError> {
    for name in names {
        if let Some(value) = cursor.take_i64(current, name)? {
            return Ok(Some(value));
        }
    }
    Ok(None)
}

fn take_bool_flag(
    _cursor: &mut ArgCursor<'_>,
    current: &str,
    names: &[&str],
) -> Result<Option<bool>, CliError> {
    for name in names {
        if current == *name {
            return Ok(Some(true));
        }
        if let Some(rest) = current.strip_prefix(name) {
            if let Some(raw) = rest.strip_prefix('=') {
                return match raw {
                    "true" | "1" | "yes" => Ok(Some(true)),
                    "false" | "0" | "no" => Ok(Some(false)),
                    _ => Err(usage(format!("invalid boolean for {name}: '{raw}'"))),
                };
            }
        }
    }
    Ok(None)
}

fn unknown_flag(token: &str, context: &str) -> CliError {
    usage(format!("unknown flag for {context}: {token}"))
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
        (Some(flag), _) => Ok(flag),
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
            fields.title_flag = Some(value);
            continue;
        }
        if let Some(value) = take_str_flag(&mut cursor, token, &["--notes", "--note"])? {
            fields.notes = Some(value);
            continue;
        }
        if let Some(value) = take_str_flag(&mut cursor, token, &["--kind"])? {
            fields.kind = Some(normalize_task_kind(&value)?);
            continue;
        }
        if let Some(value) = take_str_flag(&mut cursor, token, &["--due-kind"])? {
            fields.due_kind = Some(normalize_due_kind(&value)?);
            continue;
        }
        if let Some(value) = take_str_flag(&mut cursor, token, &["--due-value"])? {
            fields.due_value = Some(value);
            continue;
        }
        if let Some(value) =
            take_str_flag(&mut cursor, token, &["--due", "--due-date", "--due-at"])?
        {
            fields.due_inferred = Some(value);
            continue;
        }
        if let Some(value) = take_str_flag(&mut cursor, token, &["--time-zone", "--timezone"])? {
            fields.time_zone = Some(value);
            continue;
        }
        if let Some(value) = take_i64_flag(
            &mut cursor,
            token,
            &["--repeat-interval-days", "--repeat-days", "--repeat"],
        )? {
            fields.repeat_interval_days = Some(value);
            continue;
        }
        if let Some(value) = take_str_flag(&mut cursor, token, &["--goal-id", "--goal"])? {
            fields.goal_id = Some(value);
            continue;
        }
        if create {
            if let Some(value) = take_str_flag(&mut cursor, token, &["--account", "--account-id"])?
            {
                fields.account = Some(value);
                continue;
            }
            if let Some(value) = take_str_flag(&mut cursor, token, &["--thread-id", "--thread"])? {
                fields.thread_id = Some(value);
                continue;
            }
        } else {
            if let Some(value) = take_str_flag(&mut cursor, token, &["--status"])? {
                fields.status = Some(normalize_task_status(&value)?);
                continue;
            }
            if let Some(value) = take_str_flag(&mut cursor, token, &["--task-id"])? {
                fields.task_id_flag = Some(value);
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

fn insert_task_due_fields(map: &mut Map<String, Value>, fields: &TaskFields) {
    let due_value = fields
        .due_value
        .clone()
        .or_else(|| fields.due_inferred.clone());
    let due_kind = match (&fields.due_kind, &due_value) {
        (Some(kind), _) => Some(kind.clone()),
        (None, Some(value)) => Some(infer_due_kind(value)),
        (None, None) => None,
    };
    insert_opt_str(map, "dueKind", due_kind);
    insert_opt_str(map, "dueValue", due_value);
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
        if let Some(value) = take_i64_flag(&mut cursor, token, &["--limit"])? {
            limit = Some(value);
            continue;
        }
        if let Some(value) = take_i64_flag(&mut cursor, token, &["--offset"])? {
            offset = Some(value);
            continue;
        }
        if let Some(value) = take_str_flag(&mut cursor, token, &["--account", "--account-id"])? {
            account = Some(value);
            continue;
        }
        if let Some(value) = take_str_flag(&mut cursor, token, &["--status"])? {
            status = Some(normalize_task_status(&value)?);
            continue;
        }
        if token.starts_with('-') && token.len() > 1 {
            return Err(unknown_flag(token, "tasks list"));
        }
        return Err(usage("tasks list takes no positional arguments"));
    }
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
    insert_task_due_fields(&mut map, &fields);
    insert_opt_str(&mut map, "timeZone", fields.time_zone.clone());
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
    insert_task_due_fields(&mut map, &fields);
    insert_opt_str(&mut map, "timeZone", fields.time_zone.clone());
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
        if let Some(value) = take_i64_flag(&mut cursor, token, &["--limit"])? {
            limit = Some(value);
            continue;
        }
        if let Some(value) = take_i64_flag(&mut cursor, token, &["--offset"])? {
            offset = Some(value);
            continue;
        }
        if let Some(value) = take_str_flag(&mut cursor, token, &["--account", "--account-id"])? {
            account = Some(value);
            continue;
        }
        if token.starts_with('-') && token.len() > 1 {
            return Err(unknown_flag(token, context));
        }
        return Err(usage(format!("{context} takes no positional arguments")));
    }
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
        if let Some(value) = take_i64_flag(&mut cursor, token, &["--limit"])? {
            limit = Some(value);
            continue;
        }
        if let Some(value) = take_i64_flag(&mut cursor, token, &["--offset"])? {
            offset = Some(value);
            continue;
        }
        if let Some(value) = take_str_flag(&mut cursor, token, &["--filter"])? {
            filter = Some(normalize_notes_filter(&value)?);
            continue;
        }
        if let Some(value) = take_str_flag(&mut cursor, token, &["--from"])? {
            from = Some(value);
            continue;
        }
        if let Some(value) = take_str_flag(&mut cursor, token, &["--to"])? {
            to = Some(value);
            continue;
        }
        if token.starts_with('-') && token.len() > 1 {
            return Err(unknown_flag(token, "notes list"));
        }
        return Err(usage("notes list takes no positional arguments"));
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
        if let Some(value) = take_i64_flag(&mut cursor, token, &["--limit"])? {
            limit = Some(value);
            continue;
        }
        if let Some(value) = take_i64_flag(&mut cursor, token, &["--offset"])? {
            offset = Some(value);
            continue;
        }
        if let Some(value) = take_str_flag(&mut cursor, token, &["--query"])? {
            query_flag = Some(value);
            continue;
        }
        if token.starts_with('-') && token.len() > 1 {
            return Err(unknown_flag(token, "notes search"));
        }
        words.push(token.to_string());
    }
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
            note_id_flag = Some(value);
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
            date_flag = Some(value);
            continue;
        }
        if token.starts_with('-') && token.len() > 1 {
            return Err(unknown_flag(token, "notes daily"));
        }
        positionals.push(token.to_string());
    }
    let date = one_positional_or_flag(date_flag, positionals, "date", "notes daily")?;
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
    let mut body_stdin = false;
    let mut positionals: Vec<String> = Vec::new();
    while let Some(token) = cursor.next_arg() {
        if token == "--" {
            while let Some(extra) = cursor.next_arg() {
                positionals.push(extra.to_string());
            }
            break;
        }
        if let Some(value) = take_str_flag(&mut cursor, token, &["--title"])? {
            title_flag = Some(value);
            continue;
        }
        if let Some(value) = take_str_flag(&mut cursor, token, &["--body", "--content"])? {
            body_inline = Some(value);
            continue;
        }
        if let Some(value) = take_str_flag(&mut cursor, token, &["--body-file", "--content-file"])?
        {
            body_file = Some(value);
            continue;
        }
        if let Some(flag) =
            take_bool_flag(&mut cursor, token, &["--body-stdin", "--content-stdin"])?
        {
            body_stdin = flag;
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
    let mut body = resolve_text_input(body_inline, body_file, body_stdin, "body")?;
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
    let mut body_stdin = false;
    let mut positionals: Vec<String> = Vec::new();
    while let Some(token) = cursor.next_arg() {
        if token == "--" {
            while let Some(extra) = cursor.next_arg() {
                positionals.push(extra.to_string());
            }
            break;
        }
        if let Some(value) = take_str_flag(&mut cursor, token, &["--note-id"])? {
            note_id_flag = Some(value);
            continue;
        }
        if let Some(value) = take_str_flag(
            &mut cursor,
            token,
            &["--expected-updated-at", "--expected-revision", "--expected"],
        )? {
            expected = Some(value);
            continue;
        }
        if let Some(value) = take_str_flag(&mut cursor, token, &["--title"])? {
            title = Some(value);
            continue;
        }
        if let Some(value) = take_str_flag(&mut cursor, token, &["--body", "--content"])? {
            body_inline = Some(value);
            continue;
        }
        if let Some(value) = take_str_flag(&mut cursor, token, &["--body-file", "--content-file"])?
        {
            body_file = Some(value);
            continue;
        }
        if let Some(flag) =
            take_bool_flag(&mut cursor, token, &["--body-stdin", "--content-stdin"])?
        {
            body_stdin = flag;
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
    let body = resolve_text_input(body_inline, body_file, body_stdin, "body")?;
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
    let mut from_stdin = false;
    let mut positionals: Vec<String> = Vec::new();
    while let Some(token) = cursor.next_arg() {
        if token == "--" {
            while let Some(extra) = cursor.next_arg() {
                positionals.push(extra.to_string());
            }
            break;
        }
        if let Some(value) = take_str_flag(&mut cursor, token, &["--date"])? {
            date_flag = Some(value);
            continue;
        }
        if let Some(value) = take_str_flag(
            &mut cursor,
            token,
            &["--expected-updated-at", "--expected-revision", "--expected"],
        )? {
            expected = Some(value);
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
            from_stdin = flag;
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
    let (date, text_words) =
        match (date_flag, positionals.split_first()) {
            (Some(flag), Some((first, _rest_words))) if flag != *first => return Err(usage(
                "notes append-daily: specify the date either positionally or with --date, not both",
            )),
            (Some(flag), Some((_, rest_words))) => (flag, rest_words.to_vec()),
            (Some(flag), None) => (flag, Vec::new()),
            (None, Some((first, rest_words))) => (first.clone(), rest_words.to_vec()),
            (None, None) => return Err(usage("notes append-daily requires a <DATE> argument")),
        };
    if date.trim().is_empty() {
        return Err(usage("notes append-daily requires a <DATE> argument"));
    }
    let mut text = resolve_text_input(
        inline_values.into_iter().next(),
        file_values.into_iter().next(),
        from_stdin,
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
    let mut draft_stdin = false;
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
            thread_id = Some(value);
            continue;
        }
        if let Some(value) = take_str_flag(&mut cursor, token, &["--message-id"])? {
            message_id = Some(value);
            continue;
        }
        if let Some(value) = take_str_flag(&mut cursor, token, &["--date-label", "--date"])? {
            date_label = Some(value);
            continue;
        }
        if let Some(value) = take_str_flag(&mut cursor, token, &["--target-note-id", "--note-id"])?
        {
            target_note_id = Some(value);
            continue;
        }
        if let Some(value) =
            take_str_flag(&mut cursor, token, &["--new-note-title", "--new-title"])?
        {
            new_note_title = Some(value);
            continue;
        }
        if let Some(value) = take_str_flag(
            &mut cursor,
            token,
            &["--expected-updated-at", "--expected-revision", "--expected"],
        )? {
            expected = Some(value);
            continue;
        }
        if let Some(value) = take_str_flag(&mut cursor, token, &["--quote"])? {
            quote = Some(value);
            continue;
        }
        if let Some(value) = take_str_flag(&mut cursor, token, &["--draft-body"])? {
            draft_inline = Some(value);
            continue;
        }
        if let Some(value) = take_str_flag(&mut cursor, token, &["--draft-body-file"])? {
            draft_file = Some(value);
            continue;
        }
        if let Some(flag) = take_bool_flag(&mut cursor, token, &["--draft-body-stdin"])? {
            draft_stdin = flag;
            continue;
        }
        if let Some(flag) = take_bool_flag(&mut cursor, token, &["--include-source"])? {
            include_source = Some(flag);
            continue;
        }
        if token.starts_with('-') && token.len() > 1 {
            return Err(unknown_flag(token, "notes add"));
        }
        positionals.push(token.to_string());
    }
    if positionals.len() > 3 {
        return Err(usage(
            "notes add takes at most <THREAD_ID> <MESSAGE_ID> <DATE_LABEL> positionals",
        ));
    }
    let fill = |slot: &mut Option<String>, index: usize| {
        if slot.is_none() {
            *slot = positionals.get(index).cloned();
        }
    };
    fill(&mut thread_id, 0);
    fill(&mut message_id, 1);
    fill(&mut date_label, 2);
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
    let draft_body = resolve_text_input(draft_inline, draft_file, draft_stdin, "draft-body")?;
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

/// Fills range slots from positionals in `from, to, timeZone` order.
fn fill_range_slots(
    from: &mut Option<String>,
    to: &mut Option<String>,
    time_zone: &mut Option<String>,
    positionals: &[String],
    context: &str,
) -> Result<(), CliError> {
    if positionals.len() > 3 {
        return Err(usage(format!(
            "{context} takes at most <FROM> <TO> <TIME_ZONE> positionals"
        )));
    }
    let slots = [&mut *from, &mut *to, &mut *time_zone];
    for (slot, positional) in slots.into_iter().zip(positionals.iter()) {
        if slot.is_none() {
            *slot = Some(positional.clone());
        }
    }
    Ok(())
}

fn require_range(
    from: Option<String>,
    to: Option<String>,
    time_zone: Option<String>,
    context: &str,
) -> Result<(String, String, String), CliError> {
    let from = from
        .filter(|value| !value.is_empty())
        .ok_or_else(|| usage(format!("{context} requires a range start (--from)")))?;
    let to = to
        .filter(|value| !value.is_empty())
        .ok_or_else(|| usage(format!("{context} requires a range end (--to)")))?;
    let time_zone = time_zone
        .filter(|value| !value.is_empty())
        .ok_or_else(|| usage(format!("{context} requires --time-zone <TZ>")))?;
    Ok((from, to, time_zone))
}

/// `calendar list` -> `list_events` (`ListEventsIn` all required).
fn calendar_list(rest: &[String]) -> Result<CliAction, CliError> {
    let mut cursor = ArgCursor::new(rest);
    let mut from: Option<String> = None;
    let mut to: Option<String> = None;
    let mut time_zone: Option<String> = None;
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
        if let Some(value) = take_str_flag(
            &mut cursor,
            token,
            &["--from", "--time-min", "--start", "--range-start"],
        )? {
            from = Some(value);
            continue;
        }
        if let Some(value) = take_str_flag(
            &mut cursor,
            token,
            &["--to", "--time-max", "--end", "--range-end"],
        )? {
            to = Some(value);
            continue;
        }
        if let Some(value) =
            take_str_flag(&mut cursor, token, &["--time-zone", "--timezone", "--tz"])?
        {
            time_zone = Some(value);
            continue;
        }
        if token.starts_with('-') && token.len() > 1 {
            return Err(unknown_flag(token, "calendar list"));
        }
        positionals.push(token.to_string());
    }
    fill_range_slots(
        &mut from,
        &mut to,
        &mut time_zone,
        &positionals,
        "calendar list",
    )?;
    let (from, to, time_zone) = require_range(from, to, time_zone, "calendar list")?;
    let mut map = Map::new();
    map.insert("timeMin".to_string(), Value::String(from));
    map.insert("timeMax".to_string(), Value::String(to));
    map.insert("timeZone".to_string(), Value::String(time_zone));
    Ok(tool_call("list_events", map))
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
/// (`FindAvailabilityIn`).
fn calendar_availability(rest: &[String]) -> Result<CliAction, CliError> {
    let mut cursor = ArgCursor::new(rest);
    let mut from: Option<String> = None;
    let mut to: Option<String> = None;
    let mut time_zone: Option<String> = None;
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
        if let Some(value) = take_i64_flag(&mut cursor, token, &["--duration-minutes"])? {
            duration = Some(value);
            continue;
        }
        if let Some(value) = take_i64_flag(&mut cursor, token, &["--slot-increment-minutes"])? {
            slot_increment = Some(value);
            continue;
        }
        if let Some(value) = take_i64_flag(&mut cursor, token, &["--drive-time-buffer-minutes"])? {
            drive_buffer = Some(value);
            continue;
        }
        if let Some(flag) = take_bool_flag(&mut cursor, token, &["--in-person"])? {
            in_person = Some(flag);
            continue;
        }
        if let Some(value) = take_str_flag(
            &mut cursor,
            token,
            &["--from", "--range-start", "--start", "--time-min"],
        )? {
            from = Some(value);
            continue;
        }
        if let Some(value) = take_str_flag(
            &mut cursor,
            token,
            &["--to", "--range-end", "--end", "--time-max"],
        )? {
            to = Some(value);
            continue;
        }
        if let Some(value) =
            take_str_flag(&mut cursor, token, &["--time-zone", "--timezone", "--tz"])?
        {
            time_zone = Some(value);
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
            serde_json::from_value::<crate::mcp::schema::WorkingWindowIn>(parsed.clone()).map_err(
                |_| usage("--working-window-json must have weekday (0-6), start, and end"),
            )?;
            windows.push(parsed);
            continue;
        }
        if token.starts_with('-') && token.len() > 1 {
            return Err(unknown_flag(token, "calendar availability"));
        }
        positionals.push(token.to_string());
    }
    fill_range_slots(
        &mut from,
        &mut to,
        &mut time_zone,
        &positionals,
        "calendar availability",
    )?;
    let (from, to, time_zone) = require_range(from, to, time_zone, "calendar availability")?;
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
            fields.title_flag = Some(value);
            continue;
        }
        if let Some(value) = take_str_flag(&mut cursor, token, &["--start"])? {
            fields.start = Some(value);
            continue;
        }
        if let Some(value) = take_str_flag(&mut cursor, token, &["--end"])? {
            fields.end = Some(value);
            continue;
        }
        if let Some(value) = take_str_flag(&mut cursor, token, &["--account", "--account-id"])? {
            fields.account = Some(value);
            continue;
        }
        if let Some(value) = take_str_flag(&mut cursor, token, &["--calendar", "--calendar-id"])? {
            fields.calendar = Some(value);
            continue;
        }
        if let Some(value) = take_str_flag(&mut cursor, token, &["--location"])? {
            fields.location = Some(value);
            continue;
        }
        if let Some(value) = take_str_flag(&mut cursor, token, &["--description"])? {
            fields.description = Some(value);
            continue;
        }
        if let Some(value) = take_str_flag(&mut cursor, token, &["--attendee", "--attendees"])? {
            fields.attendees_raw.push(value);
            continue;
        }
        if let Some(flag) = take_bool_flag(&mut cursor, token, &["--all-day"])? {
            fields.all_day = Some(flag);
            continue;
        }
        if let Some(flag) = take_bool_flag(&mut cursor, token, &["--stage"])? {
            fields.stage = Some(flag);
            continue;
        }
        if let Some(value) = take_str_flag(&mut cursor, token, &["--reason"])? {
            fields.reason = Some(value);
            continue;
        }
        if update {
            if let Some(value) = take_str_flag(&mut cursor, token, &["--event-id"])? {
                fields.event_id_flag = Some(value);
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

fn insert_event_fields(
    map: &mut Map<String, Value>,
    fields: EventFields,
    title: String,
) -> Result<(), CliError> {
    let start = fields
        .start
        .filter(|value| !value.is_empty())
        .ok_or_else(|| usage("calendar event requires --start <RFC3339>"))?;
    let end = fields
        .end
        .filter(|value| !value.is_empty())
        .ok_or_else(|| usage("calendar event requires --end <RFC3339>"))?;
    insert_opt_str(map, "accountId", fields.account);
    insert_opt_str(map, "calendarId", fields.calendar);
    map.insert("title".to_string(), Value::String(title));
    map.insert("start".to_string(), Value::String(start));
    map.insert("end".to_string(), Value::String(end));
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
    insert_event_fields(&mut map, fields, title)?;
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
    insert_event_fields(&mut map, fields, title)?;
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
        if let Some(value) = take_str_flag(&mut cursor, token, &["--account", "--account-id"])? {
            account = Some(value);
            continue;
        }
        if let Some(value) = take_str_flag(&mut cursor, token, &["--calendar", "--calendar-id"])? {
            calendar = Some(value);
            continue;
        }
        if let Some(value) = take_str_flag(&mut cursor, token, &["--event-id"])? {
            event_id_flag = Some(value);
            continue;
        }
        if let Some(value) = take_str_flag(&mut cursor, token, &["--response"])? {
            response_flag = Some(value);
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
        if let Some(value) = take_i64_flag(&mut cursor, token, &["--limit"])? {
            limit = Some(value);
            continue;
        }
        if let Some(value) = take_i64_flag(&mut cursor, token, &["--offset"])? {
            offset = Some(value);
            continue;
        }
        if let Some(value) = take_str_flag(&mut cursor, token, &["--query"])? {
            query_flag = Some(value);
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
        if let Some(value) = take_i64_flag(&mut cursor, token, &["--limit"])? {
            limit = Some(value);
            continue;
        }
        if let Some(value) = take_i64_flag(&mut cursor, token, &["--offset"])? {
            offset = Some(value);
            continue;
        }
        if let Some(value) = take_str_flag(&mut cursor, token, &["--account", "--account-id"])? {
            account = Some(value);
            continue;
        }
        if let Some(value) = take_str_flag(&mut cursor, token, &["--contact-id"])? {
            contact_id_flag = Some(value);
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
        if let Some(value) = take_i64_flag(&mut cursor, token, &["--limit"])? {
            limit = Some(value);
            continue;
        }
        if let Some(value) = take_i64_flag(&mut cursor, token, &["--offset"])? {
            offset = Some(value);
            continue;
        }
        if token.starts_with('-') && token.len() > 1 {
            return Err(unknown_flag(token, "contacts keep-in-touch"));
        }
        return Err(usage(
            "contacts keep-in-touch takes no positional arguments",
        ));
    }
    let mut map = Map::new();
    insert_opt_i64(&mut map, "limit", limit);
    insert_opt_i64(&mut map, "offset", offset);
    Ok(tool_call("list_keep_in_touch", map))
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
        if let Some(value) = take_i64_flag(&mut cursor, token, &["--limit"])? {
            limit = Some(value);
            continue;
        }
        if let Some(value) = take_i64_flag(&mut cursor, token, &["--offset"])? {
            offset = Some(value);
            continue;
        }
        if let Some(value) = take_str_flag(&mut cursor, token, &["--account"])? {
            account = Some(value);
            continue;
        }
        if let Some(value) = take_str_flag(&mut cursor, token, &["--calendar"])? {
            calendar = Some(value);
            continue;
        }
        if let Some(value) = take_str_flag(&mut cursor, token, &["--event-id"])? {
            event_id = Some(value);
            continue;
        }
        if let Some(value) = take_str_flag(&mut cursor, token, &["--series"])? {
            series = Some(value);
            continue;
        }
        if let Some(value) = take_str_flag(&mut cursor, token, &["--event-ref-json"])? {
            event_ref_json = Some(value);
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
            serde_json::from_value::<crate::mcp::tools::meetings::EventRefIn>(parsed.clone())
                .map_err(|_| usage("--event-ref-json must have account, calendar, and eventId"))?;
            Some(parsed)
        }
        None => build_event_ref(account, calendar, event_id, series, "meetings list")?,
    };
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
        if let Some(value) = take_i64_flag(&mut cursor, token, &["--limit"])? {
            limit = Some(value);
            continue;
        }
        if let Some(value) = take_i64_flag(&mut cursor, token, &["--offset"])? {
            offset = Some(value);
            continue;
        }
        if let Some(value) = take_str_flag(&mut cursor, token, &["--recording-id"])? {
            recording_id_flag = Some(value);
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
        if let Some(value) = take_str_flag(&mut cursor, token, &["--account"])? {
            account = Some(value);
            continue;
        }
        if let Some(value) = take_str_flag(&mut cursor, token, &["--calendar"])? {
            calendar = Some(value);
            continue;
        }
        if let Some(value) = take_str_flag(&mut cursor, token, &["--event-id", "--event"])? {
            event_id = Some(value);
            continue;
        }
        if let Some(value) = take_str_flag(&mut cursor, token, &["--series"])? {
            series = Some(value);
            continue;
        }
        if token.starts_with('-') && token.len() > 1 {
            return Err(unknown_flag(token, "meetings context"));
        }
        positionals.push(token.to_string());
    }
    if positionals.len() > 4 {
        return Err(usage(
            "meetings context takes at most <ACCOUNT> <CALENDAR> <EVENT_ID> <SERIES> positionals",
        ));
    }
    let slots = [&mut account, &mut calendar, &mut event_id, &mut series];
    for (slot, positional) in slots.into_iter().zip(positionals.iter()) {
        if slot.is_none() {
            *slot = Some(positional.clone());
        }
    }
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
            attach_transcript = Some(flag);
            continue;
        }
        if let Some(value) = take_str_flag(&mut cursor, token, &["--account"])? {
            account = Some(value);
            continue;
        }
        if let Some(value) = take_str_flag(&mut cursor, token, &["--calendar"])? {
            calendar = Some(value);
            continue;
        }
        if let Some(value) = take_str_flag(&mut cursor, token, &["--event-id"])? {
            event_id = Some(value);
            continue;
        }
        if let Some(value) = take_str_flag(&mut cursor, token, &["--series"])? {
            series = Some(value);
            continue;
        }
        if let Some(value) = take_str_flag(
            &mut cursor,
            token,
            &["--destination-note-id", "--note-id", "--destination"],
        )? {
            destination = Some(value);
            continue;
        }
        if let Some(value) = take_str_flag(&mut cursor, token, &["--expected-revision"])? {
            expected_revision = Some(value);
            continue;
        }
        if let Some(value) = take_str_flag(&mut cursor, token, &["--operation-id"])? {
            operation_id = Some(value);
            continue;
        }
        if let Some(value) = take_str_flag(&mut cursor, token, &["--date"])? {
            date = Some(value);
            continue;
        }
        if let Some(value) = take_str_flag(&mut cursor, token, &["--meeting"])? {
            meeting = Some(value);
            continue;
        }
        if let Some(value) = take_str_flag(&mut cursor, token, &["--summary"])? {
            summary = Some(value);
            continue;
        }
        if let Some(value) = take_str_flag(&mut cursor, token, &["--recording-id"])? {
            recording_id = Some(value);
            continue;
        }
        if let Some(value) = take_str_flag(&mut cursor, token, &["--items-json"])? {
            if items_json.is_some() {
                return Err(usage("--items-json may be given only once"));
            }
            items_json = Some(value);
            continue;
        }
        if let Some(value) = take_str_flag(&mut cursor, token, &["--item"])? {
            let parsed: Value =
                serde_json::from_str(&value).map_err(|_| usage("--item is not valid JSON"))?;
            serde_json::from_value::<crate::mcp::tools::meetings::FollowThroughItemIn>(
                parsed.clone(),
            )
            .map_err(|_| usage("--item must be a follow-through item object with a kind"))?;
            items.push(parsed);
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
            link_note = Some(value);
            continue;
        }
        if let Some(value) = take_str_flag(&mut cursor, token, &["--waiting"])? {
            waiting_texts.push(value);
            item_sources += 1;
            continue;
        }
        if let Some(value) = take_str_flag(&mut cursor, token, &["--waiting-follow-up"])? {
            waiting_follow_up = Some(value);
            continue;
        }
        if let Some(value) = take_str_flag(
            &mut cursor,
            token,
            &["--waiting-account", "--waiting-account-id"],
        )? {
            waiting_account = Some(value);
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
            let array = parsed.as_array().ok_or_else(|| {
                usage("--items-json must be a JSON array of follow-through items")
            })?;
            serde_json::from_value::<Vec<crate::mcp::tools::meetings::FollowThroughItemIn>>(
                parsed.clone(),
            )
            .map_err(|_| usage("--items-json contains an invalid follow-through item"))?;
            if array.is_empty() {
                return Err(usage("--items-json must contain at least one item"));
            }
            parsed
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
    let operation_id = require_field(operation_id, "--operation-id <ID>")?;
    let date = require_field(date, "--date <YYYY-MM-DD>")?;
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

/// Parses `tasks <subcommand> ...`.
#[allow(dead_code)]
pub(crate) fn parse_tasks(args: &[String]) -> Result<CliAction, CliError> {
    let args = strip_group(args, "tasks");
    let Some((sub, rest)) = args.split_first() else {
        return Err(usage(
            "tasks requires a subcommand: list, create, update, promises, or today",
        ));
    };
    match sub.as_str() {
        "-h" | "--help" => Ok(CliAction::Help {
            topic: Some("tasks".to_string()),
        }),
        "list" => tasks_list(rest),
        "create" => tasks_create(rest),
        "update" => tasks_update(rest),
        "promises" => tasks_promises(rest),
        "today" => tasks_today(rest),
        other => Err(usage(format!("unknown tasks subcommand: {other}"))),
    }
}

/// Parses `notes <subcommand> ...`.
#[allow(dead_code)]
pub(crate) fn parse_notes(args: &[String]) -> Result<CliAction, CliError> {
    let args = strip_group(args, "notes");
    let Some((sub, rest)) = args.split_first() else {
        return Err(usage(
            "notes requires a subcommand: list, search, get, daily, create, update, append-daily, or add",
        ));
    };
    match sub.as_str() {
        "-h" | "--help" => Ok(CliAction::Help {
            topic: Some("notes".to_string()),
        }),
        "list" => notes_list(rest),
        "search" => notes_search(rest),
        "get" => notes_get(rest),
        "daily" => notes_daily(rest),
        "create" => notes_create(rest),
        "update" => notes_update(rest),
        "append-daily" => notes_append_daily(rest),
        "add" => notes_add(rest),
        other => Err(usage(format!("unknown notes subcommand: {other}"))),
    }
}

/// Parses `calendar <subcommand> ...`.
#[allow(dead_code)]
pub(crate) fn parse_calendar(args: &[String]) -> Result<CliAction, CliError> {
    let args = strip_group(args, "calendar");
    let Some((sub, rest)) = args.split_first() else {
        return Err(usage(
            "calendar requires a subcommand: list, availability, create, update, or respond",
        ));
    };
    match sub.as_str() {
        "-h" | "--help" => Ok(CliAction::Help {
            topic: Some("calendar".to_string()),
        }),
        "list" => calendar_list(rest),
        "availability" => calendar_availability(rest),
        "create" => calendar_create(rest),
        "update" => calendar_update(rest),
        "respond" => calendar_respond(rest),
        other => Err(usage(format!("unknown calendar subcommand: {other}"))),
    }
}

/// Parses `contacts <subcommand> ...`.
#[allow(dead_code)]
pub(crate) fn parse_contacts(args: &[String]) -> Result<CliAction, CliError> {
    let args = strip_group(args, "contacts");
    let Some((sub, rest)) = args.split_first() else {
        return Err(usage(
            "contacts requires a subcommand: search, timeline, or keep-in-touch",
        ));
    };
    match sub.as_str() {
        "-h" | "--help" => Ok(CliAction::Help {
            topic: Some("contacts".to_string()),
        }),
        "search" => contacts_search(rest),
        "timeline" => contacts_timeline(rest),
        "keep-in-touch" => contacts_keep_in_touch(rest),
        other => Err(usage(format!("unknown contacts subcommand: {other}"))),
    }
}

/// Parses `meetings <subcommand> ...`.
#[allow(dead_code)]
pub(crate) fn parse_meetings(args: &[String]) -> Result<CliAction, CliError> {
    let args = strip_group(args, "meetings");
    let Some((sub, rest)) = args.split_first() else {
        return Err(usage(
            "meetings requires a subcommand: list, transcript, context, or save-follow-through",
        ));
    };
    match sub.as_str() {
        "-h" | "--help" => Ok(CliAction::Help {
            topic: Some("meetings".to_string()),
        }),
        "list" => meetings_list(rest),
        "transcript" => meetings_transcript(rest),
        "context" => meetings_context(rest),
        "save-follow-through" => meetings_save_follow_through(rest),
        other => Err(usage(format!("unknown meetings subcommand: {other}"))),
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
        assert_usage(parse_tasks(&s(&[])));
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
        assert_usage(parse_notes(&s(&["daily"])));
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
        assert_usage(parse_notes(&s(&["append-daily", "--text", "a"])));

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
                "2030-01-03T09:00:00Z",
                "--end",
                "2030-01-03T10:00:00Z",
                "--all-day",
            ]))
            .unwrap(),
            "update_event",
        );
        let parsed: UpdateEventIn = serde_json::from_value(args.clone()).unwrap();
        assert_eq!(parsed.event_id, "primary:ev1");
        assert_eq!(parsed.title, "Sync 2");
        assert_eq!(parsed.all_day, Some(true));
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
            assert_usage(parse(&s(&[])));
            assert_usage(parse(&s(&["bogus"])));
            assert!(matches!(
                parse(&s(&[group, "--help"])).unwrap(),
                CliAction::Help { .. }
            ));
        }
    }
}
