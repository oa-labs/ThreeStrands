//! Shared CLI argument parser, action types, and exit codes
//! (`docs/cli-and-events-design.md`). Domain parsers (`mail_cmds`,
//! `workspace_cmds`, `core_cmds`) return a pure [`CliAction`] without
//! touching sockets or environment tokens, keeping parsing easy to test
//! and module ownership disjoint.

use std::io::Read;

use serde_json::{Map, Value};

/// Process exit codes shared across every CLI subcommand.
pub const EXIT_OK: i32 = 0;
pub const EXIT_ERROR: i32 = 1;
pub const EXIT_USAGE: i32 = 2;
pub const EXIT_TIMEOUT: i32 = 124;

/// Upper bound on text/JSON read from `--body-file`, `--body-stdin`,
/// `--args-file`, or `--stdin` (1 MiB, matching the socket request cap).
pub const MAX_CLI_INPUT_BYTES: u64 = 1024 * 1024;

/// Global flags accepted at any position before `--`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GlobalOptions {
    pub profile: Option<String>,
    pub profile_dir: Option<String>,
    pub json: bool,
    pub compact: bool,
    pub help: bool,
}

/// What a parsed CLI command asks the socket client to run.
#[derive(Debug, Clone, PartialEq)]
pub enum CliAction {
    /// `threestrands status` -> RPC `op: "ping"`.
    Ping,
    /// `threestrands tool list` -> RPC `op: "list_tools"`.
    ListTools,
    /// `threestrands tool schema <name>` -> RPC `op: "list_tools"` filtered locally.
    ToolSchema { name: String },
    /// Any tool-backed command -> RPC `op: "call"`.
    ToolCall { tool: String, args: Value },
    /// `threestrands events ...` -> NDJSON stream (`mode: "events"`).
    Events {
        topics: Vec<String>,
        account: Option<String>,
        limit: Option<u64>,
        timeout_secs: Option<u64>,
    },
    /// Show top-level or command-specific help text.
    Help { topic: Option<String> },
}

/// Structured CLI error with the exit code and machine-readable `code`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CliError {
    pub exit_code: i32,
    pub code: &'static str,
    pub message: String,
}

impl CliError {
    pub fn usage(message: impl Into<String>) -> Self {
        Self {
            exit_code: EXIT_USAGE,
            code: "bad_request",
            message: message.into(),
        }
    }

    pub fn runtime(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            exit_code: EXIT_ERROR,
            code,
            message: message.into(),
        }
    }

    pub fn timeout(message: impl Into<String>) -> Self {
        Self {
            exit_code: EXIT_TIMEOUT,
            code: "timeout",
            message: message.into(),
        }
    }
}

pub(super) fn usage(message: impl Into<String>) -> CliError {
    CliError::usage(message)
}

pub(super) fn tool_call(tool: &str, map: Map<String, Value>) -> CliAction {
    CliAction::ToolCall {
        tool: tool.to_string(),
        args: Value::Object(map),
    }
}

/// Strips the group name from the first token if present. Dispatch can pass
/// the full argv tail or the post-group slice. A group name in any
/// other position is data.
pub(super) fn strip_group<'a>(args: &'a [String], group: &str) -> &'a [String] {
    match args.first() {
        Some(first) if first == group => &args[1..],
        _ => args,
    }
}

pub(super) fn unknown_flag(token: &str, context: &str) -> CliError {
    usage(format!("unknown flag for {context}: {token}"))
}

/// Builds the usage error for an unrecognized subcommand word,
/// appending a `did you mean` suggestion when one is close.
pub(super) fn unknown_subcommand(group: &str, other: &str, candidates: &[&str]) -> CliError {
    let suggestion = suggest_word(other, candidates)
        .map(|candidate| format!(" (did you mean '{candidate}'?)"))
        .unwrap_or_default();
    usage(format!("unknown {group} subcommand '{other}'{suggestion}"))
}

pub(super) fn validate_non_negative(value: Option<i64>, flag: &str) -> Result<(), CliError> {
    if value.is_some_and(|value| value < 0) {
        return Err(usage(format!("{flag} must be non-negative")));
    }
    Ok(())
}

/// Shared parsing for commands that accept both pagination flags.
#[derive(Default)]
pub(super) struct Pagination {
    pub(super) limit: Option<i64>,
    pub(super) offset: Option<i64>,
}

impl Pagination {
    pub(super) fn take_flag<'a>(
        &mut self,
        cursor: &mut ArgCursor<'a>,
        token: &'a str,
    ) -> Result<bool, CliError> {
        if let Some(value) = take_i64_flag(cursor, token, &["--limit", "-n"])? {
            set_once(&mut self.limit, value, "--limit")?;
        } else if let Some(value) = take_i64_flag(cursor, token, &["--offset"])? {
            set_once(&mut self.offset, value, "--offset")?;
        } else {
            return Ok(false);
        }
        Ok(true)
    }

    pub(super) fn validate(&self) -> Result<(), CliError> {
        validate_non_negative(self.limit, "--limit")?;
        validate_non_negative(self.offset, "--offset")
    }

    pub(super) fn insert_into(&self, map: &mut Map<String, Value>) {
        insert_opt_i64(map, "limit", self.limit);
        insert_opt_i64(map, "offset", self.offset);
    }
}

/// Serialize a typed input once, for the JSON tool call on the socket.
pub(super) fn typed_tool_call(
    tool: &str,
    input: impl serde::Serialize,
) -> Result<CliAction, CliError> {
    let args = serde_json::to_value(input).map_err(|error| {
        CliError::runtime(
            "serialization_error",
            format!("could not serialize arguments for {tool}: {error}"),
        )
    })?;
    Ok(CliAction::ToolCall {
        tool: tool.to_string(),
        args,
    })
}

/// Known top-level CLI command names owned by `cli/`.
pub const CLI_COMMANDS: &[&str] = &[
    "status",
    "accounts",
    "mail",
    "drafts",
    "tasks",
    "notes",
    "calendar",
    "contacts",
    "meetings",
    "sync",
    "proposals",
    "events",
    "tool",
];

/// Returns the canonical spelling of a top-level CLI command word,
/// resolving the singular/short aliases accepted by
/// [`crate::cli::help::command_help`] (`account` for `accounts`,
/// `cal` for `calendar`, `tools` for `tool`, ...), plus `help`
/// itself. The router dispatches on the canonical name.
pub fn canonical_cli_command(token: &str) -> Option<&'static str> {
    Some(match token {
        "status" => "status",
        "accounts" | "account" => "accounts",
        "mail" => "mail",
        "drafts" | "draft" => "drafts",
        "tasks" | "task" => "tasks",
        "notes" | "note" => "notes",
        "calendar" | "cal" => "calendar",
        "contacts" | "contact" => "contacts",
        "meetings" | "meeting" => "meetings",
        "sync" => "sync",
        "proposals" | "proposal" => "proposals",
        "events" | "event" => "events",
        "tool" | "tools" => "tool",
        "help" => "help",
        _ => return None,
    })
}

/// Returns `true` when `token` is one of the CLI command groups
/// (including its aliases and `help`).
#[allow(dead_code)]
pub fn is_cli_command(token: &str) -> bool {
    canonical_cli_command(token).is_some()
}

/// Levenshtein distance over Unicode scalar values, for
/// [`suggest_word`]. Two-row dynamic programming; never panics.
fn levenshtein(left: &str, right: &str) -> usize {
    let left: Vec<char> = left.chars().collect();
    let right: Vec<char> = right.chars().collect();
    if left.is_empty() {
        return right.len();
    }
    if right.is_empty() {
        return left.len();
    }
    let mut previous: Vec<usize> = (0..=right.len()).collect();
    let mut current: Vec<usize> = vec![0; right.len() + 1];
    for (i, left_char) in left.iter().enumerate() {
        current[0] = i + 1;
        for (j, right_char) in right.iter().enumerate() {
            let substitution = previous[j] + usize::from(left_char != right_char);
            current[j + 1] = (previous[j + 1] + 1).min(current[j] + 1).min(substitution);
        }
        std::mem::swap(&mut previous, &mut current);
    }
    previous[right.len()]
}

/// Suggests the closest candidate for a mistyped `input`: the
/// candidate with the smallest Levenshtein distance, provided the
/// distance is at most 2 and at most half the candidate's length
/// (so short candidates need near-exact matches). Ties keep the
/// earliest candidate.
pub fn suggest_word<'a>(input: &str, candidates: &[&'a str]) -> Option<&'a str> {
    let mut best: Option<(&'a str, usize)> = None;
    for &candidate in candidates {
        let distance = levenshtein(input, candidate);
        let limit = candidate.chars().count() / 2;
        if distance <= 2 && distance <= limit && best.is_none_or(|(_, d)| distance < d) {
            best = Some((candidate, distance));
        }
    }
    best.map(|(candidate, _)| candidate)
}

/// Strips global options from `args[1..]` (before `--`) and returns the
/// parsed [`GlobalOptions`] plus the remaining positional/command args.
/// Preserves `--profile` / `--profile-dir` mutual-exclusion validation.
pub fn extract_global_options(args: &[String]) -> Result<(GlobalOptions, Vec<String>), CliError> {
    let mut globals = GlobalOptions::default();
    let mut rest = Vec::new();
    let mut iter = args.iter().skip(1);
    let mut after_double_dash = false;

    while let Some(arg) = iter.next() {
        if after_double_dash {
            rest.push(arg.clone());
            continue;
        }
        if arg == "--" {
            after_double_dash = true;
            rest.push(arg.clone());
            continue;
        }
        match arg.as_str() {
            "-h" | "--help" => globals.help = true,
            "-j" | "--json" => globals.json = true,
            "--compact" => globals.compact = true,
            "--profile" => {
                let value = iter
                    .next()
                    .ok_or_else(|| CliError::usage("missing value after --profile"))?;
                if value.trim().is_empty() {
                    return Err(CliError::usage("missing value for --profile"));
                }
                if globals.profile_dir.is_some() {
                    return Err(CliError::usage(
                        "specify either --profile or --profile-dir, not both",
                    ));
                }
                globals.profile = Some(value.clone());
            }
            "--profile-dir" => {
                let value = iter
                    .next()
                    .ok_or_else(|| CliError::usage("missing value after --profile-dir"))?;
                if value.trim().is_empty() {
                    return Err(CliError::usage("missing value for --profile-dir"));
                }
                if globals.profile.is_some() {
                    return Err(CliError::usage(
                        "specify either --profile or --profile-dir, not both",
                    ));
                }
                globals.profile_dir = Some(value.clone());
            }
            other if other.starts_with("--profile=") => {
                let value = &other["--profile=".len()..];
                if value.trim().is_empty() {
                    return Err(CliError::usage("missing value for --profile"));
                }
                if globals.profile_dir.is_some() {
                    return Err(CliError::usage(
                        "specify either --profile or --profile-dir, not both",
                    ));
                }
                globals.profile = Some(value.to_string());
            }
            other if other.starts_with("--profile-dir=") => {
                let value = &other["--profile-dir=".len()..];
                if value.trim().is_empty() {
                    return Err(CliError::usage("missing value for --profile-dir"));
                }
                if globals.profile.is_some() {
                    return Err(CliError::usage(
                        "specify either --profile or --profile-dir, not both",
                    ));
                }
                globals.profile_dir = Some(value.to_string());
            }
            _ => rest.push(arg.clone()),
        }
    }
    Ok((globals, rest))
}

/// Cursor over one command's arguments supporting `--flag value`,
/// `--flag=value`, repeatable flags, boolean flags, and positionals.
pub struct ArgCursor<'a> {
    args: &'a [String],
    pos: usize,
}

impl<'a> ArgCursor<'a> {
    pub fn new(args: &'a [String]) -> Self {
        Self { args, pos: 0 }
    }

    pub fn next_arg(&mut self) -> Option<&'a str> {
        let value = self.args.get(self.pos).map(String::as_str);
        if value.is_some() {
            self.pos += 1;
        }
        value
    }

    /// Reads the value for a flag that was already matched as `flag` or
    /// `flag=value`. Returns `Ok(Some(value))` when matched, `Ok(None)`
    /// otherwise.
    pub fn take_value(&mut self, current: &'a str, flag: &str) -> Result<Option<String>, CliError> {
        if current == flag {
            let next = self
                .args
                .get(self.pos)
                .map(String::as_str)
                .ok_or_else(|| CliError::usage(format!("missing value after {flag}")))?;
            // A following `--flag` is almost certainly a mistyped
            // invocation, not this flag's value; refuse instead of
            // swallowing it. A single `-` (stdin) and negative
            // numbers like `-1` stay valid values.
            if next.starts_with("--") {
                return Err(CliError::usage(format!(
                    "missing value after {flag} (got flag '{next}'; use {flag}={next} if that value is intentional)"
                )));
            }
            self.pos += 1;
            return Ok(Some(next.to_string()));
        }
        if let Some(rest) = current.strip_prefix(flag) {
            if let Some(value) = rest.strip_prefix('=') {
                return Ok(Some(value.to_string()));
            }
        }
        Ok(None)
    }

    /// Parses a positive/signed `i64` option when `current` matches `flag`.
    pub fn take_i64(&mut self, current: &'a str, flag: &str) -> Result<Option<i64>, CliError> {
        let Some(raw) = self.take_value(current, flag)? else {
            return Ok(None);
        };
        raw.parse::<i64>()
            .map(Some)
            .map_err(|_| CliError::usage(format!("invalid integer for {flag}: '{raw}'")))
    }

    /// Parses a `u64` option when `current` matches `flag`.
    pub fn take_u64(&mut self, current: &'a str, flag: &str) -> Result<Option<u64>, CliError> {
        let Some(raw) = self.take_value(current, flag)? else {
            return Ok(None);
        };
        raw.parse::<u64>().map(Some).map_err(|_| {
            CliError::usage(format!("invalid non-negative integer for {flag}: '{raw}'"))
        })
    }
}

/// Inserts `Some(value)` into `map` under `key`.
pub fn insert_opt_str(map: &mut Map<String, Value>, key: &str, value: Option<String>) {
    if let Some(v) = value {
        map.insert(key.to_string(), Value::String(v));
    }
}

pub fn insert_opt_i64(map: &mut Map<String, Value>, key: &str, value: Option<i64>) {
    if let Some(v) = value {
        map.insert(key.to_string(), Value::from(v));
    }
}

pub fn insert_opt_bool(map: &mut Map<String, Value>, key: &str, value: Option<bool>) {
    if let Some(v) = value {
        map.insert(key.to_string(), Value::Bool(v));
    }
}

pub fn insert_opt_str_vec(map: &mut Map<String, Value>, key: &str, values: Vec<String>) {
    if !values.is_empty() {
        map.insert(
            key.to_string(),
            Value::Array(values.into_iter().map(Value::String).collect()),
        );
    }
}

/// Reads a UTF-8 file up to [`MAX_CLI_INPUT_BYTES`] without panicking.
pub fn read_bounded_file(path: &str, flag: &str) -> Result<String, CliError> {
    let file = std::fs::File::open(path).map_err(|err| {
        CliError::runtime("io_error", format!("could not open {flag} '{path}': {err}"))
    })?;
    let mut reader = file.take(MAX_CLI_INPUT_BYTES + 1);
    let mut buf = Vec::new();
    reader.read_to_end(&mut buf).map_err(|err| {
        CliError::runtime("io_error", format!("could not read {flag} '{path}': {err}"))
    })?;
    if buf.len() as u64 > MAX_CLI_INPUT_BYTES {
        return Err(CliError::usage(format!(
            "{flag} exceeds maximum size of {MAX_CLI_INPUT_BYTES} bytes"
        )));
    }
    String::from_utf8(buf)
        .map_err(|_| CliError::usage(format!("{flag} '{path}' is not valid UTF-8")))
}

/// Reads UTF-8 from standard input up to [`MAX_CLI_INPUT_BYTES`].
pub fn read_bounded_stdin(flag: &str) -> Result<String, CliError> {
    let stdin = std::io::stdin();
    let mut reader = stdin.lock().take(MAX_CLI_INPUT_BYTES + 1);
    let mut buf = Vec::new();
    reader
        .read_to_end(&mut buf)
        .map_err(|err| CliError::runtime("io_error", format!("could not read {flag}: {err}")))?;
    if buf.len() as u64 > MAX_CLI_INPUT_BYTES {
        return Err(CliError::usage(format!(
            "{flag} exceeds maximum size of {MAX_CLI_INPUT_BYTES} bytes"
        )));
    }
    String::from_utf8(buf).map_err(|_| CliError::usage(format!("{flag} input is not valid UTF-8")))
}

/// Resolves mutually exclusive `--body` / `--body-file` / `--body-stdin`
/// inputs into `Ok(Some(text))` or `Ok(None)`. An inline value of
/// exactly `-` is the stdin shorthand: it counts as the stdin source,
/// so it conflicts with both `file` and an explicit stdin flag.
pub fn resolve_text_input(
    inline: Option<String>,
    file: Option<String>,
    from_stdin: bool,
    label: &str,
) -> Result<Option<String>, CliError> {
    let inline_is_stdin = inline.as_deref() == Some("-");
    let count = usize::from(inline.is_some() && !inline_is_stdin)
        + usize::from(file.is_some())
        + usize::from(inline_is_stdin)
        + usize::from(from_stdin);
    if count > 1 {
        return Err(CliError::usage(format!(
            "specify only one of --{label}, --{label}-file, or --{label}-stdin"
        )));
    }
    if inline_is_stdin {
        return read_bounded_stdin(&format!("--{label}-stdin")).map(Some);
    }
    if let Some(text) = inline {
        if text.len() as u64 > MAX_CLI_INPUT_BYTES {
            return Err(CliError::usage(format!(
                "--{label} exceeds maximum size of {MAX_CLI_INPUT_BYTES} bytes"
            )));
        }
        return Ok(Some(text));
    }
    if let Some(path) = file {
        return read_bounded_file(&path, &format!("--{label}-file")).map(Some);
    }
    if from_stdin {
        return read_bounded_stdin(&format!("--{label}-stdin")).map(Some);
    }
    Ok(None)
}

/// Stores a scalar flag value, refusing a second occurrence instead
/// of silently keeping the last one.
pub fn set_once<T>(slot: &mut Option<T>, value: T, flag: &str) -> Result<(), CliError> {
    if slot.is_some() {
        return Err(CliError::usage(format!("{flag} may be given only once")));
    }
    *slot = Some(value);
    Ok(())
}

/// Refuses an empty (or whitespace-only) flag value.
pub fn require_non_empty(value: String, flag: &str) -> Result<String, CliError> {
    if value.trim().is_empty() {
        Err(CliError::usage(format!("missing value for {flag}")))
    } else {
        Ok(value)
    }
}

/// Reads a string flag under any of its spellings (`--flag value` or
/// `--flag=value`), trying each name in `names`.
pub fn take_str_flag<'a>(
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

/// Reads an `i64` flag under any of its spellings.
pub fn take_i64_flag<'a>(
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

/// Reads a `u64` flag under any of its spellings.
pub fn take_u64_flag<'a>(
    cursor: &mut ArgCursor<'a>,
    current: &'a str,
    names: &[&str],
) -> Result<Option<u64>, CliError> {
    for name in names {
        if let Some(value) = cursor.take_u64(current, name)? {
            return Ok(Some(value));
        }
    }
    Ok(None)
}

/// Reads a boolean flag: bare `--flag` means `true`, and
/// `--flag=true|false` (also `1`/`0`, `yes`/`no`) sets it explicitly.
pub fn take_bool_flag(
    _cursor: &mut ArgCursor<'_>,
    current: &str,
    names: &[&str],
) -> Result<Option<bool>, CliError> {
    for name in names {
        if current == *name {
            return Ok(Some(true));
        }
        if let Some(raw) = current
            .strip_prefix(name)
            .and_then(|rest| rest.strip_prefix('='))
        {
            return match raw {
                "true" | "1" | "yes" => Ok(Some(true)),
                "false" | "0" | "no" => Ok(Some(false)),
                _ => Err(CliError::usage(format!(
                    "invalid boolean for {name}: '{raw}'"
                ))),
            };
        }
    }
    Ok(None)
}

/// The system's IANA time zone name, falling back to `"UTC"` when
/// the system zone has no IANA name.
#[allow(dead_code)]
pub fn default_time_zone() -> String {
    iana_time_zone::get_timezone()
        .ok()
        .filter(|name| name.parse::<chrono_tz::Tz>().is_ok())
        .unwrap_or_else(|| "UTC".to_string())
}

/// Today's local date in `tz_name` (UTC when the zone is unknown).
#[allow(dead_code)]
pub fn today_in_zone(tz_name: &str) -> chrono::NaiveDate {
    let tz: chrono_tz::Tz = tz_name.parse().unwrap_or(chrono_tz::Tz::UTC);
    chrono::Utc::now().with_timezone(&tz).date_naive()
}

/// Resolves a date flag value: the case-insensitive keywords
/// `today` / `tomorrow` / `yesterday` (relative to `tz_name`), or a
/// strict zero-padded `YYYY-MM-DD` date.
#[allow(dead_code)]
pub fn resolve_date_or_keyword(
    raw: &str,
    tz_name: &str,
    flag: &str,
) -> Result<chrono::NaiveDate, CliError> {
    let trimmed = raw.trim();
    let today = today_in_zone(tz_name);
    match trimmed.to_ascii_lowercase().as_str() {
        "today" => return Ok(today),
        "tomorrow" => return Ok(today + chrono::Duration::days(1)),
        "yesterday" => return Ok(today - chrono::Duration::days(1)),
        _ => {}
    }
    chrono::NaiveDate::parse_from_str(trimmed, "%Y-%m-%d")
        .ok()
        .filter(|date| date.format("%Y-%m-%d").to_string() == trimmed)
        .ok_or_else(|| {
            CliError::usage(format!(
                "invalid date for {flag}: '{raw}' (expected YYYY-MM-DD, today, tomorrow, or yesterday)"
            ))
        })
}

/// Parses a timestamp flag value: RFC 3339 (returned verbatim with
/// its UTC instant), or a local `YYYY-MM-DDTHH:MM[:SS]` /
/// `YYYY-MM-DD HH:MM[:SS]` datetime interpreted in `tz_name`
/// (returned as an RFC 3339 string in that zone with its UTC
/// instant). Ambiguous or nonexistent local times (DST gaps) are
/// refused rather than guessed.
#[allow(dead_code)]
pub fn parse_local_or_rfc3339(
    raw: &str,
    tz_name: &str,
    flag: &str,
) -> Result<(String, chrono::DateTime<chrono::Utc>), CliError> {
    if let Ok(parsed) = chrono::DateTime::parse_from_rfc3339(raw) {
        return Ok((raw.to_string(), parsed.with_timezone(&chrono::Utc)));
    }
    let invalid = || {
        CliError::usage(format!(
            "invalid timestamp for {flag}: '{raw}' (expected RFC 3339 or YYYY-MM-DDTHH:MM[:SS])"
        ))
    };
    // Only accept exact YYYY-MM-DD[T ]HH:MM[:SS] (length 16 or 19,
    // ASCII digits and fixed separators) so trailing offsets like
    // `+05:00` without seconds, short offsets, zone brackets like
    // `[Asia/Kolkata]`, or leap second `:60` are rejected.
    let mut normalized = raw.to_string();
    let len = normalized.len();
    if len != 16 && len != 19 {
        return Err(invalid());
    }
    if normalized.get(10..11) == Some(" ") || normalized.get(10..11) == Some("t") {
        normalized.replace_range(10..11, "T");
    }
    let fmt = if len == 19 {
        "%Y-%m-%dT%H:%M:%S"
    } else {
        "%Y-%m-%dT%H:%M"
    };
    use chrono::Timelike;
    let naive = chrono::NaiveDateTime::parse_from_str(&normalized, fmt).map_err(|_| invalid())?;
    // Verify canonical zero-padded layout with no extra junk or leap second (:60).
    if naive.format(fmt).to_string() != normalized || naive.nanosecond() != 0 {
        return Err(invalid());
    }
    if len == 19 {
        let secs = normalized
            .get(17..19)
            .and_then(|s| s.parse::<u32>().ok())
            .unwrap_or(60);
        if secs > 59 {
            return Err(invalid());
        }
    }
    use chrono::TimeZone as _;
    let tz: chrono_tz::Tz = tz_name.parse().unwrap_or(chrono_tz::Tz::UTC);
    let zoned = match tz.from_local_datetime(&naive) {
        chrono::LocalResult::Single(dt) => dt,
        chrono::LocalResult::Ambiguous(_, _) | chrono::LocalResult::None => {
            return Err(CliError::usage(format!(
                "ambiguous or nonexistent local time for {flag}: '{raw}'"
            )));
        }
    };
    let text = zoned.to_rfc3339_opts(chrono::SecondsFormat::Secs, false);
    let utc = zoned.with_timezone(&chrono::Utc);
    Ok((text, utc))
}

/// Parses a duration flag value into minutes: a plain integer, or
/// `Nm`/`Nh` components such as `30m`, `1h`, `2h`, `1h30m`. The
/// result must be within 1..=10080 minutes (one week).
#[allow(dead_code)]
pub fn parse_duration_minutes(raw: &str, flag: &str) -> Result<i64, CliError> {
    let invalid = || {
        CliError::usage(format!(
            "invalid duration for {flag}: '{raw}' (expected minutes, or e.g. 30m, 1h, 1h30m)"
        ))
    };
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(invalid());
    }
    let total: i64 = if let Ok(minutes) = trimmed.parse::<i64>() {
        minutes
    } else {
        let mut total: i64 = 0;
        let mut number = String::new();
        let mut saw_component = false;
        for ch in trimmed.to_ascii_lowercase().chars() {
            if ch.is_ascii_digit() {
                number.push(ch);
            } else if ch == 'h' || ch == 'm' {
                if number.is_empty() {
                    return Err(invalid());
                }
                let value: i64 = number.parse().map_err(|_| invalid())?;
                let factor: i64 = if ch == 'h' { 60 } else { 1 };
                total = value
                    .checked_mul(factor)
                    .and_then(|part| total.checked_add(part))
                    .ok_or_else(|| invalid())?;
                number.clear();
                saw_component = true;
            } else {
                return Err(invalid());
            }
        }
        if !number.is_empty() || !saw_component {
            return Err(invalid());
        }
        total
    };
    if !(1..=10080).contains(&total) {
        return Err(CliError::usage(format!(
            "invalid duration for {flag}: '{raw}' (must be between 1 and 10080 minutes)"
        )));
    }
    Ok(total)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(items: &[&str]) -> Vec<String> {
        items.iter().map(|v| (*v).to_string()).collect()
    }

    #[test]
    fn extract_global_options_supports_any_position_and_double_dash() {
        let (globals, rest) = extract_global_options(&s(&[
            "threestrands",
            "mail",
            "--json",
            "list",
            "--profile=Work",
            "--compact",
            "--",
            "--json",
        ]))
        .unwrap();
        assert_eq!(globals.profile.as_deref(), Some("Work"));
        assert!(globals.json);
        assert!(globals.compact);
        assert!(!globals.help);
        assert_eq!(rest, s(&["mail", "list", "--", "--json"]));
    }

    #[test]
    fn extract_global_options_rejects_conflicting_or_missing_profile() {
        assert!(extract_global_options(&s(&[
            "threestrands",
            "--profile",
            "A",
            "--profile-dir",
            "/tmp/b",
        ]))
        .is_err());
        assert!(extract_global_options(&s(&["threestrands", "--profile"])).is_err());
        assert!(extract_global_options(&s(&["threestrands", "--profile-dir="])).is_err());
    }

    #[test]
    fn arg_cursor_parses_values_ints_and_errors() {
        let args = s(&["--limit", "25", "--offset=5", "--bad=nope"]);
        let mut cursor = ArgCursor::new(&args);
        let a = cursor.next_arg().unwrap();
        assert_eq!(cursor.take_i64(a, "--limit").unwrap(), Some(25));
        let b = cursor.next_arg().unwrap();
        assert_eq!(cursor.take_u64(b, "--offset").unwrap(), Some(5));
        let c = cursor.next_arg().unwrap();
        assert!(cursor.take_i64(c, "--bad").is_err());
    }

    #[test]
    fn canonical_cli_command_maps_aliases_and_help() {
        for (token, canonical) in [
            ("status", "status"),
            ("accounts", "accounts"),
            ("account", "accounts"),
            ("mail", "mail"),
            ("drafts", "drafts"),
            ("draft", "drafts"),
            ("tasks", "tasks"),
            ("task", "tasks"),
            ("notes", "notes"),
            ("note", "notes"),
            ("calendar", "calendar"),
            ("cal", "calendar"),
            ("contacts", "contacts"),
            ("contact", "contacts"),
            ("meetings", "meetings"),
            ("meeting", "meetings"),
            ("sync", "sync"),
            ("proposals", "proposals"),
            ("proposal", "proposals"),
            ("events", "events"),
            ("event", "events"),
            ("tool", "tool"),
            ("tools", "tool"),
            ("help", "help"),
        ] {
            assert_eq!(canonical_cli_command(token), Some(canonical), "{token}");
            assert!(is_cli_command(token), "{token}");
        }
        for token in ["bogus", "daemon", "token", "mcp", "profiles", "", "--json"] {
            assert_eq!(canonical_cli_command(token), None, "{token}");
            assert!(!is_cli_command(token), "{token}");
        }
    }

    #[test]
    fn suggest_word_prefers_the_closest_candidate_within_limits() {
        let candidates = ["status", "accounts", "mail", "sync", "tool"];
        assert_eq!(suggest_word("stats", &candidates), Some("status"));
        assert_eq!(suggest_word("mial", &candidates), Some("mail"));
        assert_eq!(suggest_word("syn", &candidates), Some("sync"));
        assert_eq!(suggest_word("bogus", &candidates), None);
        assert_eq!(suggest_word("", &candidates), None);
        // Distance 2 is within the cap but exceeds half of a
        // 3-character candidate's length, so it is not suggested.
        assert_eq!(suggest_word("nzz", &["now"]), None);
        // Distance 2 against a longer candidate still suggests.
        assert_eq!(suggest_word("statsu", &candidates), Some("status"));
        // An exact match suggests itself at distance 0.
        assert_eq!(suggest_word("mail", &candidates), Some("mail"));
    }

    #[test]
    fn extract_global_options_accepts_dash_j_as_json() {
        let (globals, rest) =
            extract_global_options(&s(&["threestrands", "-j", "status"])).unwrap();
        assert!(globals.json);
        assert_eq!(rest, s(&["status"]));
    }

    #[test]
    fn take_value_refuses_a_following_flag_but_keeps_negative_numbers() {
        let args = s(&["--limit", "--json"]);
        let mut cursor = ArgCursor::new(&args);
        let first = cursor.next_arg().unwrap();
        let error = cursor.take_i64(first, "--limit").unwrap_err();
        assert_eq!(error.exit_code, EXIT_USAGE);
        assert!(
            error.message.contains("missing value after --limit"),
            "{}",
            error.message
        );
        assert!(error.message.contains("'--json'"), "{}", error.message);

        // `--limit -1` still parses, so callers can report the
        // negative-limit error themselves.
        let args = s(&["--limit", "-1"]);
        let mut cursor = ArgCursor::new(&args);
        let first = cursor.next_arg().unwrap();
        assert_eq!(cursor.take_i64(first, "--limit").unwrap(), Some(-1));

        // A lone `-` is a value (the stdin shorthand), not a flag.
        let args = s(&["--body", "-"]);
        let mut cursor = ArgCursor::new(&args);
        let first = cursor.next_arg().unwrap();
        assert_eq!(
            take_str_flag(&mut cursor, first, &["--body"]).unwrap(),
            Some("-".to_string())
        );
    }

    #[test]
    fn shared_flag_helpers_cover_aliases_booleans_and_duplicates() {
        let args = s(&["-a=you@example.com", "--catch-up=false"]);
        let mut cursor = ArgCursor::new(&args);
        let first = cursor.next_arg().unwrap();
        assert_eq!(
            take_str_flag(&mut cursor, first, &["--account", "--account-id", "-a"]).unwrap(),
            Some("you@example.com".to_string())
        );
        let second = cursor.next_arg().unwrap();
        assert_eq!(
            take_bool_flag(&mut cursor, second, &["--catch-up"]).unwrap(),
            Some(false)
        );

        let mut slot: Option<String> = None;
        set_once(&mut slot, "one".to_string(), "--account").unwrap();
        assert!(set_once(&mut slot, "two".to_string(), "--account").is_err());
        assert!(require_non_empty("  ".to_string(), "--account").is_err());
        assert_eq!(
            require_non_empty("x".to_string(), "--account").unwrap(),
            "x"
        );
    }

    #[test]
    fn date_and_duration_helpers_parse_keywords_and_units() {
        let today = chrono::Utc::now().date_naive();
        assert_eq!(today_in_zone("UTC"), today);
        assert_eq!(
            resolve_date_or_keyword("today", "UTC", "--date").unwrap(),
            today
        );
        assert_eq!(
            resolve_date_or_keyword("TOMORROW", "UTC", "--date").unwrap(),
            today + chrono::Duration::days(1)
        );
        assert_eq!(
            resolve_date_or_keyword("yesterday", "UTC", "--date").unwrap(),
            today - chrono::Duration::days(1)
        );
        assert_eq!(
            resolve_date_or_keyword("2026-01-15", "UTC", "--date").unwrap(),
            chrono::NaiveDate::from_ymd_opt(2026, 1, 15).unwrap()
        );
        for raw in ["2026-1-15", "01/15/2026", "next-week", ""] {
            assert!(
                resolve_date_or_keyword(raw, "UTC", "--date").is_err(),
                "{raw}"
            );
        }

        // Local datetimes interpret in the named zone (January in
        // New York is EST, UTC-5); RFC 3339 passes through.
        let (text, utc) =
            parse_local_or_rfc3339("2026-01-15T12:00", "America/New_York", "--at").unwrap();
        assert!(text.contains("-05:00"), "{text}");
        assert_eq!(utc.format("%H:%M").to_string(), "17:00");
        let (text, utc) =
            parse_local_or_rfc3339("2026-01-15 12:00:30", "America/New_York", "--at").unwrap();
        assert!(text.contains("12:00:30"), "{text}");
        assert_eq!(utc.format("%H:%M:%S").to_string(), "17:00:30");
        let (text, utc) =
            parse_local_or_rfc3339("2026-01-15T12:00:00Z", "America/New_York", "--at").unwrap();
        assert_eq!(text, "2026-01-15T12:00:00Z");
        assert_eq!(utc.format("%H:%M").to_string(), "12:00");
        for raw in [
            "2026-01-15",
            "tomorrow",
            "2026-13-15T12:00",
            "2026-01-15T12:00+05:00",
            "2026-01-15T12:00:00+05",
            "2026-01-15T12:00:00+05:00[Asia/Kolkata]",
            "2026-01-15T12:00:00[Asia/Kolkata]",
            "2026-01-15T12:00:60",
            "",
        ] {
            assert!(parse_local_or_rfc3339(raw, "UTC", "--at").is_err(), "{raw}");
        }
        // DST gap and fall-back fold are refused instead of guessed.
        for raw in ["2024-03-10T02:30", "2024-11-03T01:30"] {
            assert!(
                parse_local_or_rfc3339(raw, "America/New_York", "--at").is_err(),
                "{raw}"
            );
        }

        assert_eq!(parse_duration_minutes("45", "--duration").unwrap(), 45);
        assert_eq!(parse_duration_minutes("30m", "--duration").unwrap(), 30);
        assert_eq!(parse_duration_minutes("1h", "--duration").unwrap(), 60);
        assert_eq!(parse_duration_minutes("2h", "--duration").unwrap(), 120);
        assert_eq!(parse_duration_minutes("1h30m", "--duration").unwrap(), 90);
        assert_eq!(
            parse_duration_minutes("10080", "--duration").unwrap(),
            10080
        );
        for raw in ["0", "-5", "10081", "1h30", "h", "1x", "", "1.5h"] {
            assert!(parse_duration_minutes(raw, "--duration").is_err(), "{raw}");
        }
    }

    #[test]
    fn resolve_text_input_enforces_mutual_exclusion() {
        assert!(resolve_text_input(Some("a".into()), Some("b".into()), false, "body").is_err());
        assert_eq!(
            resolve_text_input(Some("hello".into()), None, false, "body").unwrap(),
            Some("hello".into())
        );
        assert_eq!(resolve_text_input(None, None, false, "body").unwrap(), None);
        // `-` is the stdin shorthand: it conflicts with a file and
        // with the explicit stdin flag (checked before any read).
        assert!(resolve_text_input(Some("-".into()), Some("b".into()), false, "body").is_err());
        assert!(resolve_text_input(Some("-".into()), None, true, "body").is_err());
    }
}
