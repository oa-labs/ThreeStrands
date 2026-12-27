//! Shared CLI argument parser, action types, and exit codes
//! (`docs/cli-and-events-design.md`). Domain parsers (`mail_cmds`,
//! `workspace_cmds`, `core_cmds`) return a pure [`CliAction`] without
//! touching sockets or environment tokens, keeping parsing easy to test
//! and module ownership disjoint.

use std::io::Read;

use serde_json::{Map, Value};

/// Process exit codes shared across every CLI subcommand.
pub(crate) const EXIT_OK: i32 = 0;
pub(crate) const EXIT_ERROR: i32 = 1;
pub(crate) const EXIT_USAGE: i32 = 2;
pub(crate) const EXIT_TIMEOUT: i32 = 124;

/// Upper bound on text/JSON read from `--body-file`, `--body-stdin`,
/// `--args-file`, or `--stdin` (1 MiB, matching the socket request cap).
pub(crate) const MAX_CLI_INPUT_BYTES: u64 = 1024 * 1024;

/// Global flags accepted at any position before `--`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct GlobalOptions {
    pub profile: Option<String>,
    pub profile_dir: Option<String>,
    pub json: bool,
    pub compact: bool,
    pub help: bool,
}

/// What a parsed CLI command asks the socket client to run.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum CliAction {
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
pub(crate) struct CliError {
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

/// Known top-level CLI command names owned by `cli/`.
pub(crate) const CLI_COMMANDS: &[&str] = &[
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

/// Returns `true` when `token` is one of the CLI command groups.
pub(crate) fn is_cli_command(token: &str) -> bool {
    CLI_COMMANDS.contains(&token)
}

/// Strips global options from `args[1..]` (before `--`) and returns the
/// parsed [`GlobalOptions`] plus the remaining positional/command args.
/// Preserves `--profile` / `--profile-dir` mutual-exclusion validation.
pub(crate) fn extract_global_options(
    args: &[String],
) -> Result<(GlobalOptions, Vec<String>), CliError> {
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
            "--json" => globals.json = true,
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
pub(crate) struct ArgCursor<'a> {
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
            let value = self
                .next_arg()
                .ok_or_else(|| CliError::usage(format!("missing value after {flag}")))?;
            return Ok(Some(value.to_string()));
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
pub(crate) fn insert_opt_str(map: &mut Map<String, Value>, key: &str, value: Option<String>) {
    if let Some(v) = value {
        map.insert(key.to_string(), Value::String(v));
    }
}

pub(crate) fn insert_opt_i64(map: &mut Map<String, Value>, key: &str, value: Option<i64>) {
    if let Some(v) = value {
        map.insert(key.to_string(), Value::from(v));
    }
}

pub(crate) fn insert_opt_bool(map: &mut Map<String, Value>, key: &str, value: Option<bool>) {
    if let Some(v) = value {
        map.insert(key.to_string(), Value::Bool(v));
    }
}

pub(crate) fn insert_opt_str_vec(map: &mut Map<String, Value>, key: &str, values: Vec<String>) {
    if !values.is_empty() {
        map.insert(
            key.to_string(),
            Value::Array(values.into_iter().map(Value::String).collect()),
        );
    }
}

/// Reads a UTF-8 file up to [`MAX_CLI_INPUT_BYTES`] without panicking.
pub(crate) fn read_bounded_file(path: &str, flag: &str) -> Result<String, CliError> {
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
pub(crate) fn read_bounded_stdin(flag: &str) -> Result<String, CliError> {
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
/// inputs into `Ok(Some(text))` or `Ok(None)`.
pub(crate) fn resolve_text_input(
    inline: Option<String>,
    file: Option<String>,
    from_stdin: bool,
    label: &str,
) -> Result<Option<String>, CliError> {
    let count =
        usize::from(inline.is_some()) + usize::from(file.is_some()) + usize::from(from_stdin);
    if count > 1 {
        return Err(CliError::usage(format!(
            "specify only one of --{label}, --{label}-file, or --{label}-stdin"
        )));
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
    fn resolve_text_input_enforces_mutual_exclusion() {
        assert!(resolve_text_input(Some("a".into()), Some("b".into()), false, "body").is_err());
        assert_eq!(
            resolve_text_input(Some("hello".into()), None, false, "body").unwrap(),
            Some("hello".into())
        );
        assert_eq!(resolve_text_input(None, None, false, "body").unwrap(), None);
    }
}
