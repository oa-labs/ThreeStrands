//! `threestrands profiles [--json]`: lists the registered profiles with
//! whether each is open, when it was last used, and its mail and calendar
//! account addresses. `main` checks for it before Tauri starts, like the
//! help text and the MCP helper, so listing profiles never opens a window,
//! takes a profile lock, registers a profile, or creates any file. Only
//! profiles in the default base data directory's registry are listed;
//! ad-hoc `--profile-dir` folders are not.

use std::io::Write;
use std::path::Path;

use chrono::{DateTime, Utc};
use serde::Serialize;

use crate::profiles::{
    default_base_data_dir, inspect_profile, load_registry, profile_data_dir, ProfileRecord,
};

/// One profile row, shown as text or serialized for `--json`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Row {
    pub id: String,
    pub name: String,
    pub path: String,
    pub is_default: bool,
    pub is_open: bool,
    pub last_used_at: Option<String>,
    pub mail_accounts: Vec<String>,
    pub calendar_accounts: Vec<String>,
    pub created_at: String,
}

#[derive(Serialize)]
struct ProfilesJson {
    profiles: Vec<Row>,
}

#[derive(Debug, PartialEq, Eq)]
enum Request {
    Text,
    Json,
    Error(String),
}

/// Whether the arguments ask to list profiles. The `profiles` word
/// counts after any leading `--profile`/`--profile-dir` (either form)
/// and `--json`/`-j` globals, so `--json profiles` works like
/// `profiles --json`; after the word only `--json`/`-j` is accepted
/// (`-h`/`--help` are handled earlier by `cli_help`). The listing
/// always covers the default registry, so a leading profile selection
/// is accepted and validated but does not change what is listed. The
/// first argument is the program itself.
fn request(args: &[String]) -> Option<Request> {
    let mut json = false;
    let mut named = false;
    let mut dir = false;
    let mut leading_error: Option<String> = None;
    let mut index = 1;
    while index < args.len() {
        let arg = args[index].as_str();
        let (inline, is_dir) = match arg {
            "--profile" => (None, false),
            "--profile-dir" => (None, true),
            other if other.starts_with("--profile-dir=") => {
                (Some(&other["--profile-dir=".len()..]), true)
            }
            other if other.starts_with("--profile=") => (Some(&other["--profile=".len()..]), false),
            "--json" | "-j" => {
                json = true;
                index += 1;
                continue;
            }
            _ => break,
        };
        let flag = if is_dir { "--profile-dir" } else { "--profile" };
        let value = match inline {
            Some(value) => value.to_string(),
            None => {
                let Some(next) = args.get(index + 1) else {
                    if leading_error.is_none() {
                        leading_error = Some(format!("missing value after {flag}"));
                    }
                    index += 1;
                    break;
                };
                index += 1;
                next.clone()
            }
        };
        if value.trim().is_empty() && leading_error.is_none() {
            leading_error = Some(format!("missing value for {flag}"));
        }
        if is_dir {
            if named && leading_error.is_none() {
                leading_error =
                    Some("specify either --profile or --profile-dir, not both".to_string());
            }
            dir = true;
        } else {
            if dir && leading_error.is_none() {
                leading_error =
                    Some("specify either --profile or --profile-dir, not both".to_string());
            }
            named = true;
        }
        index += 1;
    }
    if args.get(index).map(String::as_str) != Some("profiles") {
        return None;
    }
    if let Some(error) = leading_error {
        return Some(Request::Error(error));
    }
    index += 1;
    while index < args.len() {
        match args[index].as_str() {
            "--json" | "-j" => json = true,
            other => {
                return Some(Request::Error(format!(
                    "unknown argument '{other}' for 'threestrands profiles'"
                )));
            }
        }
        index += 1;
    }
    Some(if json { Request::Json } else { Request::Text })
}

/// Builds the row for every profile in the registry under `base_data_dir`.
/// This process holds no profile open, so `is_active` is always false and
/// `is_open` comes from each profile's lock file.
pub(crate) fn build_rows(base_data_dir: &Path) -> Result<Vec<Row>, String> {
    let registry = load_registry(base_data_dir)?;
    Ok(registry
        .profiles
        .iter()
        .map(|record| row_for(base_data_dir, record, &registry.default_profile_id))
        .collect())
}

fn row_for(base_data_dir: &Path, record: &ProfileRecord, default_profile_id: &str) -> Row {
    let path = profile_data_dir(base_data_dir, record);
    let details = inspect_profile(&path, false);
    Row {
        id: record.id.clone(),
        name: record.name.clone(),
        path: path.to_string_lossy().into_owned(),
        is_default: record.id == default_profile_id,
        is_open: details.is_open,
        last_used_at: details.last_used_at,
        mail_accounts: details.mail_accounts,
        calendar_accounts: details.calendar_accounts,
        created_at: record.created_at.clone(),
    }
}

/// Renders one block per profile:
///
/// ```text
/// Work (work)  [default]  open now
/// Last used:  3 days ago (2026-12-14 09:12 UTC)
/// Mail:       2 accounts: a@example.com, b@example.com
/// Calendar:   1 account: a@example.com
/// Folder:     /path
/// ```
pub(crate) fn render_profiles_text(rows: &[Row], now: DateTime<Utc>) -> String {
    let mut text = String::new();
    for (index, row) in rows.iter().enumerate() {
        if index > 0 {
            text.push('\n');
        }
        text.push_str(&format!("{} ({})", row.name, row.id));
        if row.is_default {
            text.push_str("  [default]");
        }
        if row.is_open {
            text.push_str("  open now");
        }
        text.push('\n');
        text.push_str(&format!(
            "{:<12}{}\n",
            "Last used:",
            last_used_text(row.last_used_at.as_deref(), now)
        ));
        text.push_str(&format!(
            "{:<12}{}\n",
            "Mail:",
            accounts_text(&row.mail_accounts)
        ));
        text.push_str(&format!(
            "{:<12}{}\n",
            "Calendar:",
            accounts_text(&row.calendar_accounts)
        ));
        text.push_str(&format!("{:<12}{}\n", "Folder:", row.path));
    }
    text
}

/// Pretty-printed `{"profiles":[...]}` for `--json`.
pub(crate) fn render_profiles_json(rows: &[Row]) -> String {
    let document = ProfilesJson {
        profiles: rows.to_vec(),
    };
    // Serializing plain strings and booleans cannot fail; fall back to an
    // empty listing rather than panicking if it somehow does.
    serde_json::to_string_pretty(&document).unwrap_or_else(|_| "{\"profiles\": []}".to_string())
}

fn last_used_text(value: Option<&str>, now: DateTime<Utc>) -> String {
    let Some(value) = value else {
        return "never".to_string();
    };
    let Ok(parsed) = DateTime::parse_from_rfc3339(value) else {
        return "never".to_string();
    };
    let when = parsed.with_timezone(&Utc);
    format!(
        "{} ({})",
        relative_text(when, now),
        when.format("%Y-%m-%d %H:%M UTC")
    )
}

fn relative_text(when: DateTime<Utc>, now: DateTime<Utc>) -> String {
    let seconds = (now - when).num_seconds();
    if seconds < 60 {
        return "just now".to_string();
    }
    let minutes = seconds / 60;
    if minutes < 60 {
        return ago_text(minutes, "minute");
    }
    let hours = minutes / 60;
    if hours < 24 {
        return ago_text(hours, "hour");
    }
    let days = hours / 24;
    if days < 30 {
        return ago_text(days, "day");
    }
    if days < 365 {
        return ago_text(days / 30, "month");
    }
    ago_text(days / 365, "year")
}

fn ago_text(count: i64, unit: &str) -> String {
    if count == 1 {
        format!("1 {unit} ago")
    } else {
        format!("{count} {unit}s ago")
    }
}

fn accounts_text(accounts: &[String]) -> String {
    match accounts {
        [] => "none".to_string(),
        [only] => format!("1 account: {only}"),
        many => format!("{} accounts: {}", many.len(), many.join(", ")),
    }
}

/// Prints the profile listing and exits when the process was started as
/// `threestrands profiles [--json]`. An unknown argument exits with code
/// 2 and a usage hint; a registry that cannot be loaded exits with code 1.
pub fn print_and_exit_if_requested() {
    let args: Vec<String> = std::env::args_os()
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect();
    let Some(request) = request(&args) else {
        return;
    };
    if let Request::Error(arg) = &request {
        let mut stderr = std::io::stderr().lock();
        let _ = writeln!(stderr, "error: {arg}");
        let _ = writeln!(stderr, "Usage: threestrands profiles [--json]");
        let _ = stderr.flush();
        std::process::exit(2);
    }
    let rows = match build_rows(&default_base_data_dir()) {
        Ok(rows) => rows,
        Err(error) => {
            eprintln!("error: {error}");
            std::process::exit(1);
        }
    };
    let text = if request == Request::Json {
        format!("{}\n", render_profiles_json(&rows))
    } else {
        render_profiles_text(&rows, Utc::now())
    };
    let mut stdout = std::io::stdout().lock();
    // A closed pipe (`threestrands profiles | head`) is not an error worth
    // reporting; exit either way, like the help text.
    let _ = stdout.write_all(text.as_bytes());
    let _ = stdout.flush();
    std::process::exit(0);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::profiles::{create_profile, ActiveProfile};
    use std::path::PathBuf;

    fn args(rest: &[&str]) -> Vec<String> {
        std::iter::once("threestrands")
            .chain(rest.iter().copied())
            .map(String::from)
            .collect()
    }

    fn fixed_now() -> DateTime<Utc> {
        DateTime::parse_from_rfc3339("2026-12-17T12:00:00Z")
            .unwrap()
            .with_timezone(&Utc)
    }

    fn row(name: &str, id: &str) -> Row {
        Row {
            id: id.to_string(),
            name: name.to_string(),
            path: format!("/profiles/{id}"),
            is_default: false,
            is_open: false,
            last_used_at: None,
            mail_accounts: Vec::new(),
            calendar_accounts: Vec::new(),
            created_at: "2026-01-01T00:00:00Z".to_string(),
        }
    }

    #[test]
    fn only_a_leading_profiles_argument_is_a_request() {
        assert_eq!(request(&args(&[])), None);
        assert_eq!(request(&args(&["--profile", "Work"])), None);
        assert_eq!(request(&args(&["mcp", "--launch"])), None);
        assert_eq!(request(&args(&["profiles"])), Some(Request::Text));
        assert_eq!(request(&args(&["profiles", "--json"])), Some(Request::Json));
        assert_eq!(
            request(&args(&["profiles", "--bogus"])),
            Some(Request::Error(
                "unknown argument '--bogus' for 'threestrands profiles'".to_string()
            ))
        );
        assert_eq!(
            request(&args(&["profiles", "extra"])),
            Some(Request::Error(
                "unknown argument 'extra' for 'threestrands profiles'".to_string()
            ))
        );
        assert_eq!(
            request(&args(&["profiles", "--json", "extra"])),
            Some(Request::Error(
                "unknown argument 'extra' for 'threestrands profiles'".to_string()
            ))
        );
    }

    #[test]
    fn leading_profile_and_json_globals_precede_profiles() {
        assert_eq!(request(&args(&["--json", "profiles"])), Some(Request::Json));
        assert_eq!(
            request(&args(&["-j", "profiles", "--json"])),
            Some(Request::Json)
        );
        for invocation in [
            args(&["--profile", "Work", "profiles"]),
            args(&["--profile=Work", "profiles", "--json"]),
            args(&["--profile-dir", "/tmp/p", "profiles"]),
            args(&["--profile-dir=/tmp/p", "profiles"]),
            args(&["--profile", "Work", "--json", "profiles"]),
        ] {
            let expected = if invocation.iter().any(|arg| arg == "--json") {
                Some(Request::Json)
            } else {
                Some(Request::Text)
            };
            assert_eq!(request(&invocation), expected, "{invocation:?}");
        }
        // Leading profile flags (even malformed ones) never hijack
        // another command before `profiles` is confirmed.
        assert_eq!(request(&args(&["--profile", "Work", "mcp"])), None);
        assert_eq!(request(&args(&["--json", "daemon"])), None);
        assert_eq!(request(&args(&["--profile"])), None);
        assert_eq!(
            request(&args(&[
                "--json",
                "--profile",
                "A",
                "--profile-dir",
                "B",
                "status"
            ])),
            None
        );
        // Conflicting or valueless selections on `profiles` are errors.
        for invocation in [
            args(&["--profile", "A", "--profile-dir", "B", "profiles"]),
            args(&["--profile-dir=B", "--profile", "A", "profiles"]),
            args(&["--profile=", "profiles"]),
        ] {
            assert!(
                matches!(request(&invocation), Some(Request::Error(_))),
                "{invocation:?}"
            );
        }
    }

    #[test]
    fn text_shows_an_open_default_profile_with_relative_time() {
        let mut work = row("Work", "work");
        work.is_default = true;
        work.is_open = true;
        work.last_used_at = Some("2026-12-14T12:00:00Z".to_string());
        work.mail_accounts = vec!["a@example.com".to_string(), "b@example.com".to_string()];
        work.calendar_accounts = vec!["a@example.com".to_string()];

        assert_eq!(
            render_profiles_text(&[work], fixed_now()),
            "Work (work)  [default]  open now\n\
             Last used:  3 days ago (2026-12-14 12:00 UTC)\n\
             Mail:       2 accounts: a@example.com, b@example.com\n\
             Calendar:   1 account: a@example.com\n\
             Folder:     /profiles/work\n"
        );
    }

    #[test]
    fn text_shows_never_none_singular_day_and_just_now() {
        let mut home = row("Home", "home");
        home.last_used_at = Some("2026-12-16T12:00:00Z".to_string());
        home.mail_accounts = vec!["only@example.com".to_string()];

        let mut fresh = row("Fresh", "fresh");
        fresh.last_used_at = Some("2026-12-17T12:00:00Z".to_string());

        let text = render_profiles_text(&[row("Never", "never"), home, fresh], fixed_now());
        assert!(text.starts_with("Never (never)\nLast used:  never\n"));
        assert!(text.contains("Mail:       none\n"));
        assert!(text.contains("Calendar:   none\n"));
        assert!(text.contains("1 day ago (2026-12-16 12:00 UTC)"));
        assert!(text.contains("1 account: only@example.com"));
        assert!(text.contains("just now (2026-12-17 12:00 UTC)"));
        assert!(!text.contains("open now"));
        assert!(!text.contains("[default]"));
    }

    #[test]
    fn text_separates_profile_blocks_with_a_blank_line() {
        let text = render_profiles_text(&[row("One", "one"), row("Two", "two")], fixed_now());
        assert!(text.contains("Folder:     /profiles/one\n\nTwo (two)\n"));
    }

    #[test]
    fn json_includes_every_field_pretty_printed() {
        let mut work = row("Work", "work");
        work.is_default = true;
        work.is_open = true;
        work.last_used_at = Some("2026-12-14T12:00:00Z".to_string());
        work.mail_accounts = vec!["a@example.com".to_string()];

        let rendered = render_profiles_json(&[work, row("Home", "home")]);
        assert!(rendered.contains("\n  \"profiles\""), "pretty-printed");
        let value: serde_json::Value = serde_json::from_str(&rendered).unwrap();
        let profiles = value["profiles"].as_array().unwrap();
        assert_eq!(profiles.len(), 2);
        let first = &profiles[0];
        assert_eq!(first["id"], "work");
        assert_eq!(first["name"], "Work");
        assert_eq!(first["path"], "/profiles/work");
        assert_eq!(first["isDefault"], true);
        assert_eq!(first["isOpen"], true);
        assert_eq!(first["lastUsedAt"], "2026-12-14T12:00:00Z");
        assert_eq!(first["mailAccounts"], serde_json::json!(["a@example.com"]));
        assert_eq!(first["calendarAccounts"], serde_json::json!([]));
        assert_eq!(first["createdAt"], "2026-01-01T00:00:00Z");
        assert_eq!(profiles[1]["lastUsedAt"], serde_json::Value::Null);
        assert_eq!(profiles[1]["isOpen"], false);
    }

    #[test]
    fn build_rows_without_a_registry_lists_only_default_and_creates_nothing() {
        let temp = crate::test_util::TempDir::named("profiles-cli-empty");
        let base = temp.path().join("no-base-yet");

        let rows = build_rows(&base).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].id, "default");
        assert!(rows[0].is_default);
        assert!(!rows[0].is_open);
        assert_eq!(rows[0].last_used_at, None);
        assert!(rows[0].mail_accounts.is_empty());
        assert!(!base.exists(), "listing must not create the folder");
    }

    #[test]
    fn build_rows_lists_registered_profiles_with_their_accounts() {
        let temp = crate::test_util::TempDir::named("profiles-cli-rows");
        let base: PathBuf = temp.path().join("base");
        let active = ActiveProfile {
            id: "default".to_string(),
            name: "Default".to_string(),
            base_data_dir: base.clone(),
            data_dir: base.clone(),
            keychain_scope: crate::keychain::KeychainScope::Default,
            is_default_storage: true,
            is_custom_dir: false,
        };
        let (created, _) = create_profile(&active, "Work", None).unwrap();

        let work_dir = base.join("profiles").join("work");
        std::fs::create_dir_all(&work_dir).unwrap();
        let connection = rusqlite::Connection::open(work_dir.join("threestrands.sqlite")).unwrap();
        connection
            .execute_batch(
                "CREATE TABLE accounts (email TEXT PRIMARY KEY, sort_order INTEGER NOT NULL); \
                 CREATE TABLE calendar_accounts (email TEXT PRIMARY KEY); \
                 INSERT INTO accounts (email, sort_order) VALUES ('a@example.com', 0); \
                 INSERT INTO calendar_accounts (email) VALUES ('a@example.com');",
            )
            .unwrap();
        drop(connection);

        let rows = build_rows(&base).unwrap();
        assert_eq!(rows.len(), 2);
        let work = rows
            .iter()
            .find(|candidate| candidate.id == created.id)
            .unwrap();
        assert_eq!(work.mail_accounts, ["a@example.com".to_string()]);
        assert_eq!(work.calendar_accounts, ["a@example.com".to_string()]);
        assert!(!work.is_default);
        assert!(!work.is_open);
        assert!(work.last_used_at.is_some());
    }
}
