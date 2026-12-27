//! `threestrands token create|list|revoke`: manages the device-local
//! MCP capability tokens of one profile from the command line, without
//! opening the app (`docs/core-runtime-headless-auth-design.md`). `main`
//! checks for it before Tauri starts, after the help text and the
//! `profiles` listing.
//!
//! The commands are offline: each briefly takes the profile lock
//! (stamped `"token"`) before opening the database, so they never race
//! a running desktop or daemon instance. When the profile is locked
//! they refuse with a message naming the holder and pointing at
//! **Settings → Connected Assistants** instead of touching the database.
//! The raw token is printed once, on creation only; `list` shows
//! metadata only, never the stored digest or any secret. Tokens are
//! capped at `read_only`/`read_organize`: `read_organize_send` is
//! refused here and again in the database layer.

use std::io::Write;
use std::path::Path;

use crate::db::mcp::{CreatedMcpToken, McpAccessLevel, McpTokenSummary};
use crate::db::Database;
use crate::profiles::{
    default_base_data_dir, resolve_existing_profile, ActiveProfile, ProfileLock,
};

const USAGE: &str = "\
Usage:
  threestrands token create --name <LABEL> [--access read_only|read_organize]
                            [--profile <NAME> | --profile-dir <DIR>] [--json]
  threestrands token list [--profile <NAME> | --profile-dir <DIR>] [--json]
  threestrands token revoke <ID> [--profile <NAME> | --profile-dir <DIR>] [--json]";

/// One parsed `token` subcommand. The profile selection flags are
/// consumed while parsing (for validation) and resolved again from
/// the full argument list by [`crate::profiles::resolve_existing_profile`].
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum TokenCommand {
    Create {
        label: String,
        access: McpAccessLevel,
        json: bool,
    },
    List {
        json: bool,
    },
    Revoke {
        id: String,
        json: bool,
    },
}

/// Which profile flags have been seen, so `--profile` and
/// `--profile-dir` together are a parse error.
#[derive(Default)]
struct ProfileFlags {
    named: bool,
    dir: bool,
}

impl ProfileFlags {
    fn mark_named(&mut self) -> Result<(), String> {
        if self.dir {
            return Err("specify either --profile or --profile-dir, not both".to_string());
        }
        self.named = true;
        Ok(())
    }

    fn mark_dir(&mut self) -> Result<(), String> {
        if self.named {
            return Err("specify either --profile or --profile-dir, not both".to_string());
        }
        self.dir = true;
        Ok(())
    }
}

/// Consumes one `--profile`/`--profile-dir` flag (separate or `=` form)
/// at `index`. Returns the index of the last consumed argument, or
/// `None` when `args[index]` is not a profile flag.
fn consume_profile_flag(
    args: &[String],
    index: usize,
    flags: &mut ProfileFlags,
) -> Result<Option<usize>, String> {
    let arg = &args[index];
    let (inline, is_dir) = if let Some(value) = arg.strip_prefix("--profile-dir=") {
        (Some(value), true)
    } else if let Some(value) = arg.strip_prefix("--profile=") {
        (Some(value), false)
    } else if arg == "--profile-dir" {
        (None, true)
    } else if arg == "--profile" {
        (None, false)
    } else {
        return Ok(None);
    };
    let flag = if is_dir { "--profile-dir" } else { "--profile" };
    let (value, consumed) = match inline {
        Some(value) => (value.to_string(), index),
        None => {
            let next = args
                .get(index + 1)
                .ok_or_else(|| format!("missing value after {flag}"))?;
            (next.clone(), index + 1)
        }
    };
    if value.trim().is_empty() {
        return Err(format!("missing value for {flag}"));
    }
    if is_dir {
        flags.mark_dir()?;
    } else {
        flags.mark_named()?;
    }
    Ok(Some(consumed))
}

/// Parses a `threestrands token …` invocation. `None` when no
/// `token` word follows any leading profile flags; `Err(message)`
/// for a malformed one (the caller prints the message with
/// [`USAGE`] and exits 2). Help and version flags never reach here:
/// `cli_help` handles them first.
fn parse_token_command(args: &[String]) -> Option<Result<TokenCommand, String>> {
    let mut flags = ProfileFlags::default();
    let mut leading_error: Option<String> = None;
    let mut index = 1;
    // Leading `--profile`/`--profile-dir` flags may precede `token`
    // (e.g. `--profile Work token list`); defer any error until
    // `token` is confirmed so other commands (and the CLI router's
    // JSON error envelope) are never hijacked.
    while index < args.len() {
        let arg = &args[index];
        let is_profile_flag = arg == "--profile"
            || arg == "--profile-dir"
            || arg.starts_with("--profile=")
            || arg.starts_with("--profile-dir=");
        if !is_profile_flag {
            break;
        }
        match consume_profile_flag(args, index, &mut flags) {
            Ok(Some(last)) => index = last + 1,
            Ok(None) => break,
            Err(message) => {
                if leading_error.is_none() {
                    leading_error = Some(message);
                }
                if arg == "--profile" || arg == "--profile-dir" {
                    index += 1;
                    if index < args.len() {
                        index += 1;
                    }
                } else {
                    index += 1;
                }
            }
        }
    }
    if args.get(index).map(String::as_str) != Some("token") {
        return None;
    }
    if let Some(message) = leading_error {
        return Some(Err(message));
    }
    let subcommand = match args.get(index + 1).map(String::as_str) {
        Some("create") => "create",
        Some("list") => "list",
        Some("revoke") => "revoke",
        Some(other) => {
            return Some(Err(format!(
                "unknown token subcommand '{other}' (expected create, list or revoke)"
            )));
        }
        None => {
            return Some(Err(
                "token needs a subcommand: create, list or revoke".to_string()
            ));
        }
    };

    Some(parse_token_subcommand(args, index + 2, subcommand, flags))
}

/// Parses the arguments after `threestrands token <subcommand>`,
/// carrying any profile flags already consumed before `token`.
fn parse_token_subcommand(
    args: &[String],
    start: usize,
    subcommand: &str,
    mut flags: ProfileFlags,
) -> Result<TokenCommand, String> {
    let mut json = false;
    let mut label: Option<String> = None;
    let mut access = McpAccessLevel::ReadOnly;
    let mut id: Option<String> = None;

    let mut index = start;
    while index < args.len() {
        let arg = &args[index];
        if let Some(last) = consume_profile_flag(args, index, &mut flags)? {
            index = last + 1;
            continue;
        }
        match arg.as_str() {
            "--json" => json = true,
            "--name" if subcommand == "create" => {
                let next = args
                    .get(index + 1)
                    .ok_or_else(|| "missing value after --name".to_string())?;
                label = Some(next.clone());
                index += 1;
            }
            "--access" if subcommand == "create" => {
                let next = args
                    .get(index + 1)
                    .ok_or_else(|| "missing value after --access".to_string())?;
                access = parse_access(next)?;
                index += 1;
            }
            other if subcommand == "create" && other.starts_with("--name=") => {
                label = Some(other["--name=".len()..].to_string());
            }
            other if subcommand == "create" && other.starts_with("--access=") => {
                access = parse_access(&other["--access=".len()..])?;
            }
            other if subcommand == "revoke" && !other.starts_with('-') => match id {
                None => id = Some(other.to_string()),
                Some(_) => {
                    return Err(format!("unexpected argument '{other}'"));
                }
            },
            other => {
                return Err(format!(
                    "unknown argument '{other}' for 'threestrands token {subcommand}'"
                ));
            }
        }
        index += 1;
    }

    Ok(match subcommand {
        "create" => {
            let label = label
                .filter(|label| !label.trim().is_empty())
                .ok_or_else(|| "token create requires --name <LABEL>".to_string())?;
            TokenCommand::Create {
                label,
                access,
                json,
            }
        }
        "list" => TokenCommand::List { json },
        _ => {
            let id = id
                .filter(|id| !id.trim().is_empty())
                .ok_or_else(|| "token revoke requires a token <ID>".to_string())?;
            TokenCommand::Revoke { id, json }
        }
    })
}

/// Parses a `--access` value. Capability tokens are capped below send:
/// `read_organize_send` (and anything unknown) is refused at the CLI.
fn parse_access(value: &str) -> Result<McpAccessLevel, String> {
    match McpAccessLevel::parse(value) {
        Some(McpAccessLevel::ReadOrganizeSend) => Err(
            "--access read_organize_send is refused: a capability token must not grant send approval"
                .to_string(),
        ),
        Some(level) => Ok(level),
        None => Err(format!(
            "unknown access level '{value}' (expected read_only or read_organize)"
        )),
    }
}

/// The refusal printed when the profile lock is held elsewhere: the
/// lock error names the holder (desktop or daemon), and the guidance
/// offers the two ways out.
fn lock_error_message(holder: &str) -> String {
    format!(
        "{holder} Stop the running instance first, or manage tokens in \
         Settings \u{2192} Connected Assistants while it runs."
    )
}

/// Opens `profile`'s database under a brief `"token"`-stamped profile
/// lock, runs `work` against it, and releases the lock. A held lock is
/// the [`lock_error_message`]; open failures return `Err` instead of
/// panicking or replacing the database file.
pub(crate) fn with_profile_database<R>(
    profile: &ActiveProfile,
    work: impl FnOnce(&Database) -> Result<R, String>,
) -> Result<R, String> {
    let _lock = ProfileLock::acquire_for_mode(&profile.data_dir, "token")
        .map_err(|error| lock_error_message(&error))?;
    let database = Database::open(&profile.data_dir.join("threestrands.sqlite"))
        .map_err(|error| format!("Could not open profile database: {error}"))?;
    let result = work(&database);
    drop(database);
    result
}

/// Mints one token offline for `profile`. Used by the headless daemon
/// integration test; `token create` itself goes through
/// [`execute_command`] with the database already open.
#[allow(dead_code)]
pub(crate) fn mint_token(
    profile: &ActiveProfile,
    label: &str,
    access: McpAccessLevel,
) -> Result<CreatedMcpToken, String> {
    with_profile_database(profile, |database| {
        database
            .create_mcp_token(label, access, None)
            .map_err(|error| error.to_string())
    })
}

/// Renders the token list as one line per token: metadata only, never
/// a secret or a digest.
pub(crate) fn render_token_list_text(tokens: &[McpTokenSummary]) -> String {
    if tokens.is_empty() {
        return "No MCP tokens for this profile yet. Create one with \
                'threestrands token create --name <LABEL>'.\n"
            .to_string();
    }
    let mut text = String::new();
    for token in tokens {
        text.push_str(&format!(
            "{}  {}  {}  created {}",
            token.id,
            token.label,
            token.access_level.as_str(),
            token.created_at
        ));
        if let Some(last_used) = &token.last_used_at {
            text.push_str(&format!("  last used {last_used}"));
        }
        if let Some(revoked) = &token.revoked_at {
            text.push_str(&format!("  revoked {revoked}"));
        }
        text.push('\n');
    }
    text
}

/// Runs one parsed command against the locked profile database and
/// returns the exit code: 0 on success, 1 on a lock refusal, a
/// database error, or a revoke that matched no active token.
fn execute_command(
    profile: &ActiveProfile,
    command: &TokenCommand,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    let outcome = with_profile_database(profile, |database| {
        Ok::<i32, String>(match command {
            TokenCommand::Create {
                label,
                access,
                json,
            } => match database.create_mcp_token(label, *access, None) {
                Ok(created) => {
                    let _ = writeln!(
                        err,
                        "Created token \"{}\" (id {}, access {}) for profile \"{}\".",
                        created.token.label,
                        created.token.id,
                        created.token.access_level.as_str(),
                        profile.name
                    );
                    let _ = writeln!(
                        err,
                        "Save the token now: it is shown once and will not be shown again. \
                             Set THREESTRANDS_MCP_TOKEN to it when connecting a headless client."
                    );
                    let write_result = if *json {
                        let text = serde_json::to_string_pretty(&created)
                            .unwrap_or_else(|_| "{}".to_string());
                        writeln!(out, "{text}")
                    } else {
                        writeln!(out, "{}", created.raw_token)
                    };
                    if let Err(error) = write_result {
                        let _ = database.revoke_mcp_token(&created.token.id);
                        let _ = writeln!(
                            err,
                            "error: could not write new token to stdout (token was revoked): {error}"
                        );
                        1
                    } else {
                        0
                    }
                }
                Err(error) => {
                    let _ = writeln!(err, "error: {error}");
                    1
                }
            },
            TokenCommand::List { json } => match database.list_mcp_tokens() {
                Ok(tokens) => {
                    let text = if *json {
                        format!("{}\n", render_token_list_json(&tokens))
                    } else {
                        render_token_list_text(&tokens)
                    };
                    if let Err(error) = out.write_all(text.as_bytes()) {
                        let _ = writeln!(err, "error: could not write token list: {error}");
                        1
                    } else {
                        0
                    }
                }
                Err(error) => {
                    let _ = writeln!(err, "error: {error}");
                    1
                }
            },
            TokenCommand::Revoke { id, json } => match database.revoke_mcp_token(id) {
                Ok(true) => {
                    if *json {
                        let _ = writeln!(
                            out,
                            "{}",
                            serde_json::json!({ "revoked": true, "id": id }).to_string()
                        );
                    } else {
                        let _ = writeln!(out, "Revoked token {id}.");
                    }
                    0
                }
                Ok(false) => {
                    let _ = writeln!(
                        err,
                        "error: no active token with id '{id}' (unknown or already revoked)"
                    );
                    1
                }
                Err(error) => {
                    let _ = writeln!(err, "error: {error}");
                    1
                }
            },
        })
    });
    match outcome {
        Ok(code) => code,
        Err(message) => {
            let _ = writeln!(err, "error: {message}");
            1
        }
    }
}

/// Runs a `token` invocation against the registry under
/// `base_data_dir`, writing to `out`/`err`. `None` when the arguments
/// are not a `token` invocation; otherwise the exit code (2 for a
/// malformed invocation or an unresolvable profile selection).
pub(crate) fn run_token_request(
    args: &[String],
    base_data_dir: &Path,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> Option<i32> {
    let command = match parse_token_command(args)? {
        Ok(command) => command,
        Err(message) => {
            let _ = writeln!(err, "error: {message}");
            let _ = writeln!(err, "{USAGE}");
            return Some(2);
        }
    };
    let profile = match resolve_existing_profile(base_data_dir, args) {
        Ok(profile) => profile,
        Err(error) => {
            let _ = writeln!(err, "error: {error}");
            let _ = writeln!(err, "{USAGE}");
            return Some(2);
        }
    };
    Some(execute_command(&profile, &command, out, err))
}

/// Renders the token list as `{"tokens":[...]}` for `--json`.
pub(crate) fn render_token_list_json(tokens: &[McpTokenSummary]) -> String {
    let value = serde_json::json!({ "tokens": tokens });
    serde_json::to_string_pretty(&value).unwrap_or_else(|_| "{\"tokens\": []}".to_string())
}

/// Manages tokens and exits when the process was started as
/// `threestrands token …`. `main` calls this after the help check and
/// the `profiles` listing, before the MCP helper and the daemon.
pub fn run_token_cli_if_requested() {
    let args: Vec<String> = std::env::args_os()
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect();
    let mut stdout = std::io::stdout().lock();
    let mut stderr = std::io::stderr().lock();
    let code = run_token_request(&args, &default_base_data_dir(), &mut stdout, &mut stderr);
    if let Some(code) = code {
        let _ = stdout.flush();
        let _ = stderr.flush();
        std::process::exit(code);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::mcp::McpAccessLevel;
    use sha2::{Digest, Sha256};

    fn args(rest: &[&str]) -> Vec<String> {
        std::iter::once("threestrands")
            .chain(rest.iter().copied())
            .map(String::from)
            .collect()
    }

    fn run(invocation: &[String], base: &Path) -> (Option<i32>, String, String) {
        let mut out: Vec<u8> = Vec::new();
        let mut err: Vec<u8> = Vec::new();
        let code = run_token_request(invocation, base, &mut out, &mut err);
        (
            code,
            String::from_utf8(out).unwrap(),
            String::from_utf8(err).unwrap(),
        )
    }

    fn test_profile(data_dir: &Path) -> ActiveProfile {
        ActiveProfile {
            id: "tkcli-test".to_string(),
            name: "Tkcli Test".to_string(),
            base_data_dir: data_dir.to_path_buf(),
            data_dir: data_dir.to_path_buf(),
            keychain_scope: crate::keychain::KeychainScope::Default,
            is_default_storage: false,
            is_custom_dir: true,
        }
    }

    fn token_hash_hex(raw: &str) -> String {
        Sha256::digest(raw.as_bytes())
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect()
    }

    #[test]
    fn only_a_leading_token_argument_is_a_request() {
        assert_eq!(parse_token_command(&args(&[])), None);
        assert_eq!(parse_token_command(&args(&["daemon"])), None);
        assert_eq!(parse_token_command(&args(&["--profile", "Work"])), None);
        assert_eq!(parse_token_command(&args(&["mcp", "--launch"])), None);
        assert!(parse_token_command(&args(&["token"])).unwrap().is_err());
        assert!(parse_token_command(&args(&["token", "bogus"]))
            .unwrap()
            .is_err());
    }

    #[test]
    fn leading_profile_flags_precede_token() {
        assert_eq!(
            parse_token_command(&args(&["--profile", "Work", "token", "list"]))
                .unwrap()
                .unwrap(),
            TokenCommand::List { json: false }
        );
        assert_eq!(
            parse_token_command(&args(&[
                "--profile-dir=/tmp/p",
                "token",
                "create",
                "--name",
                "worker",
                "--json",
            ]))
            .unwrap()
            .unwrap(),
            TokenCommand::Create {
                label: "worker".to_string(),
                access: McpAccessLevel::ReadOnly,
                json: true,
            }
        );
        assert_eq!(
            parse_token_command(&args(&["--profile", "Work", "token", "revoke", "abc-123"]))
                .unwrap()
                .unwrap(),
            TokenCommand::Revoke {
                id: "abc-123".to_string(),
                json: false,
            }
        );
        // A leading selection conflicts with a trailing one, and a
        // leading profile alone is still not a token request.
        assert!(parse_token_command(&args(&[
            "--profile",
            "A",
            "token",
            "list",
            "--profile-dir",
            "B",
        ]))
        .unwrap()
        .is_err());
        assert_eq!(parse_token_command(&args(&["--profile", "Work"])), None);
        assert_eq!(
            parse_token_command(&args(&["--profile", "Work", "daemon"])),
            None
        );
        // Malformed leading profile flags on non-`token` commands
        // pass through so the owning handler reports them.
        assert_eq!(
            parse_token_command(&args(&["--profile", "A", "--profile-dir", "B", "status"])),
            None
        );
        assert_eq!(parse_token_command(&args(&["--profile"])), None);
    }

    #[test]
    fn create_defaults_to_read_only_and_accepts_equals_forms() {
        assert_eq!(
            parse_token_command(&args(&["token", "create", "--name", "laptop"]))
                .unwrap()
                .unwrap(),
            TokenCommand::Create {
                label: "laptop".to_string(),
                access: McpAccessLevel::ReadOnly,
                json: false,
            }
        );
        assert_eq!(
            parse_token_command(&args(&[
                "token",
                "create",
                "--name=worker",
                "--access=read_organize",
                "--json",
                "--profile",
                "Work",
            ]))
            .unwrap()
            .unwrap(),
            TokenCommand::Create {
                label: "worker".to_string(),
                access: McpAccessLevel::ReadOrganize,
                json: true,
            }
        );
        assert_eq!(
            parse_token_command(&args(&[
                "token",
                "create",
                "--name",
                "x",
                "--profile-dir=/tmp/p",
            ]))
            .unwrap()
            .unwrap(),
            TokenCommand::Create {
                label: "x".to_string(),
                access: McpAccessLevel::ReadOnly,
                json: false,
            }
        );
    }

    #[test]
    fn create_refuses_send_and_unknown_access_and_malformed_invocations() {
        for invocation in [
            args(&["token", "create"]),
            args(&["token", "create", "--access", "read_only"]),
            args(&["token", "create", "--name"]),
            args(&["token", "create", "--name", "x", "--access"]),
            args(&[
                "token",
                "create",
                "--name",
                "x",
                "--access",
                "read_organize_send",
            ]),
            args(&["token", "create", "--name", "x", "--access=bogus"]),
            args(&["token", "create", "--name", "x", "--bogus"]),
            args(&["token", "create", "--name", "x", "extra"]),
            args(&[
                "token",
                "create",
                "--name",
                "x",
                "--profile",
                "A",
                "--profile-dir",
                "B",
            ]),
            args(&["token", "create", "--name", "x", "--profile"]),
            args(&["token", "list", "--bogus"]),
            args(&["token", "create", "--name", "x", "--json", "extra"]),
        ] {
            let parsed = parse_token_command(&invocation);
            let result = parsed.unwrap();
            assert!(result.is_err(), "expected error for {invocation:?}");
        }
        let send = parse_token_command(&args(&[
            "token",
            "create",
            "--name",
            "x",
            "--access",
            "read_organize_send",
        ]))
        .unwrap()
        .unwrap_err();
        assert!(send.contains("read_organize_send"), "{send}");
        assert!(send.contains("refused"), "{send}");
    }

    #[test]
    fn list_and_revoke_parse_and_validate() {
        assert_eq!(
            parse_token_command(&args(&["token", "list", "--json"]))
                .unwrap()
                .unwrap(),
            TokenCommand::List { json: true }
        );
        assert_eq!(
            parse_token_command(&args(&["token", "list"]))
                .unwrap()
                .unwrap(),
            TokenCommand::List { json: false }
        );
        assert_eq!(
            parse_token_command(&args(&["token", "revoke", "abc-123", "--json"]))
                .unwrap()
                .unwrap(),
            TokenCommand::Revoke {
                id: "abc-123".to_string(),
                json: true,
            }
        );
        for invocation in [
            args(&["token", "revoke"]),
            args(&["token", "revoke", "a", "b"]),
            args(&["token", "revoke", "--json"]),
            args(&["token", "list", "extra"]),
        ] {
            assert!(
                parse_token_command(&invocation).unwrap().is_err(),
                "expected error for {invocation:?}"
            );
        }
    }

    #[test]
    fn create_list_and_revoke_round_trip_through_a_temp_profile() {
        let temp = crate::test_util::TempDir::named("tkcli");
        let base = temp.path().join("base");
        let dir = temp.path().join("p");
        let dir_arg = dir.to_string_lossy().into_owned();

        let (code, out, err) = run(
            &args(&[
                "token",
                "create",
                "--name",
                "laptop",
                "--profile-dir",
                &dir_arg,
            ]),
            &base,
        );
        assert_eq!(code, Some(0), "stderr: {err}");
        let raw = out.trim().to_string();
        assert!(raw.starts_with("ts_tok_"), "raw token on stdout: {out}");
        assert!(
            err.contains("will not be shown again"),
            "one-time warning on stderr: {err}"
        );
        assert!(!err.contains(&raw), "the raw token stays off stderr");

        let (code, out, err) = run(
            &args(&["token", "list", "--json", "--profile-dir", &dir_arg]),
            &base,
        );
        assert_eq!(code, Some(0), "stderr: {err}");
        let value: serde_json::Value = serde_json::from_str(&out).unwrap();
        let tokens = value["tokens"].as_array().unwrap();
        assert_eq!(tokens.len(), 1);
        assert_eq!(tokens[0]["label"], "laptop");
        assert_eq!(tokens[0]["accessLevel"], "read_only");
        assert_eq!(tokens[0]["revokedAt"], serde_json::Value::Null);
        let hash = token_hash_hex(&raw);
        assert!(!out.contains(&raw), "list JSON leaked the raw token");
        assert!(!out.contains(&hash), "list JSON leaked the token hash");
        assert!(!out.contains("tokenHash"), "list JSON leaked a hash field");
        let id = tokens[0]["id"].as_str().unwrap().to_string();

        let (code, out, err) = run(&args(&["token", "list", "--profile-dir", &dir_arg]), &base);
        assert_eq!(code, Some(0), "stderr: {err}");
        assert!(out.contains("laptop"), "{out}");
        assert!(out.contains(&id), "{out}");
        assert!(!out.contains(&raw) && !out.contains(&hash), "{out}");

        // Revoke succeeds once, then reports not-found without hiding it.
        let (code, out, err) = run(
            &args(&["token", "revoke", &id, "--profile-dir", &dir_arg]),
            &base,
        );
        assert_eq!(code, Some(0), "stderr: {err}");
        assert!(out.contains("Revoked"), "{out}");
        let (code, _out, err) = run(
            &args(&["token", "revoke", &id, "--profile-dir", &dir_arg]),
            &base,
        );
        assert_ne!(code, Some(0));
        assert!(err.contains("no active token"), "{err}");
        let (code, _out, err) = run(
            &args(&[
                "token",
                "revoke",
                "00000000-0000-0000-0000-000000000000",
                "--profile-dir",
                &dir_arg,
            ]),
            &base,
        );
        assert_ne!(code, Some(0));
        assert!(err.contains("no active token"), "{err}");
    }

    #[test]
    fn create_json_outputs_the_created_token_once() {
        let temp = crate::test_util::TempDir::named("tkcli-json");
        let base = temp.path().join("base");
        let dir = temp.path().join("p");
        let dir_arg = dir.to_string_lossy().into_owned();

        let (code, out, err) = run(
            &args(&[
                "token",
                "create",
                "--name",
                "worker",
                "--access",
                "read_organize",
                "--json",
                "--profile-dir",
                &dir_arg,
            ]),
            &base,
        );
        assert_eq!(code, Some(0), "stderr: {err}");
        let value: serde_json::Value = serde_json::from_str(&out).unwrap();
        assert_eq!(value["token"]["label"], "worker");
        assert_eq!(value["token"]["accessLevel"], "read_organize");
        let raw = value["rawToken"].as_str().unwrap();
        assert!(raw.starts_with("ts_tok_"), "{raw}");
        assert!(!err.contains(raw), "stderr must not echo the raw token");

        // The minted token verifies against the same profile database.
        let profile = test_profile(&dir);
        let verified = with_profile_database(&profile, |database| {
            Ok(database
                .verify_mcp_token(raw)
                .map_err(|error| error.to_string())?)
        })
        .unwrap()
        .expect("the created token verifies");
        assert_eq!(verified.label, "worker");
        assert_eq!(verified.access_level, McpAccessLevel::ReadOrganize);
    }

    #[test]
    fn mint_token_helper_creates_a_verifiable_token() {
        let temp = crate::test_util::TempDir::named("tkcli-mint");
        let dir = temp.path().join("p");
        let profile = test_profile(&dir);
        let created = mint_token(&profile, "helper", McpAccessLevel::ReadOnly).unwrap();
        assert_eq!(created.token.label, "helper");
        let tokens = with_profile_database(&profile, |db| {
            db.list_mcp_tokens().map_err(|e| e.to_string())
        })
        .unwrap();
        assert_eq!(tokens.len(), 1);
        assert_eq!(tokens[0].id, created.token.id);
    }

    #[test]
    fn locked_profile_is_refused_with_the_holder_named() {
        let temp = crate::test_util::TempDir::named("tkcli-locked");
        let base = temp.path().join("base");
        let dir = temp.path().join("p");
        let dir_arg = dir.to_string_lossy().into_owned();
        let holder = ProfileLock::acquire_for_mode(&dir, "daemon").unwrap();

        let (code, _out, err) = run(&args(&["token", "list", "--profile-dir", &dir_arg]), &base);
        assert_ne!(code, Some(0), "a locked profile must refuse");
        assert!(err.contains("daemon"), "holder named: {err}");
        assert!(
            err.contains("Settings") && err.contains("Connected Assistants"),
            "guidance given: {err}"
        );
        assert!(err.contains("Stop the running instance"), "{err}");
        drop(holder);
    }

    #[test]
    fn unknown_named_profile_is_refused_without_creating_it() {
        let temp = crate::test_util::TempDir::named("tkcli-unknown");
        let base = temp.path().join("base");
        let (code, _out, err) = run(
            &args(&["token", "list", "--profile", "NoSuchProfile"]),
            &base,
        );
        assert_eq!(code, Some(2));
        assert!(err.contains("does not exist"), "{err}");
        assert!(
            !base.join("profiles").exists(),
            "refusing must not register a profile"
        );
    }

    #[test]
    fn send_access_is_refused_with_exit_code_2() {
        let temp = crate::test_util::TempDir::named("tkcli-send");
        let base = temp.path().join("base");
        let dir = temp.path().join("p");
        let dir_arg = dir.to_string_lossy().into_owned();
        let (code, _out, err) = run(
            &args(&[
                "token",
                "create",
                "--name",
                "x",
                "--access",
                "read_organize_send",
                "--profile-dir",
                &dir_arg,
            ]),
            &base,
        );
        assert_eq!(code, Some(2));
        assert!(err.contains("read_organize_send"), "{err}");
        assert!(err.contains("Usage:"), "{err}");
        assert!(!dir.exists(), "a refused create touches nothing");
    }

    #[test]
    fn empty_profile_lists_no_tokens() {
        let temp = crate::test_util::TempDir::named("tkcli-empty");
        let base = temp.path().join("base");
        let dir = temp.path().join("p");
        let dir_arg = dir.to_string_lossy().into_owned();
        let (code, out, _err) = run(&args(&["token", "list", "--profile-dir", &dir_arg]), &base);
        assert_eq!(code, Some(0));
        assert!(out.contains("No MCP tokens"), "{out}");
        let (code, out, _err) = run(
            &args(&["token", "list", "--json", "--profile-dir", &dir_arg]),
            &base,
        );
        assert_eq!(code, Some(0));
        let value: serde_json::Value = serde_json::from_str(&out).unwrap();
        assert_eq!(value["tokens"].as_array().unwrap().len(), 0);
    }

    #[test]
    fn renderers_never_include_secret_material() {
        let tokens = vec![McpTokenSummary {
            id: "id-1".to_string(),
            label: "laptop".to_string(),
            access_level: McpAccessLevel::ReadOnly,
            visible_accounts: None,
            created_at: "2026-12-26T00:00:00Z".to_string(),
            last_used_at: Some("2026-12-26T01:00:00Z".to_string()),
            revoked_at: None,
        }];
        let text = render_token_list_text(&tokens);
        assert!(
            text.contains("id-1") && text.contains("last used"),
            "{text}"
        );
        let json = render_token_list_json(&tokens);
        let value: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(value["tokens"][0]["lastUsedAt"], "2026-12-26T01:00:00Z");
        for rendered in [&text, &json] {
            assert!(!rendered.contains("token_hash"));
            assert!(!rendered.contains("tokenHash"));
            assert!(!rendered.contains("rawToken"));
        }
    }
}
