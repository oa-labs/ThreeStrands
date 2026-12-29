//! `threestrands --help` and `--version`. `main` checks for them before
//! Tauri starts, like the workers and the MCP helper, so asking for help
//! never opens a window, takes a profile lock, or registers a profile.
//!
//! Keep the text in step with what the binary parses: `profiles.rs`
//! (`--profile`, `--profile-dir` and their environment variables),
//! `profiles_cli.rs` (`profiles [--json]`), `mcp/bridge.rs`
//! (`mcp [--launch]`, `THREESTRANDS_MCP_TOKEN`), `daemon_cli.rs`
//! (`daemon`), `token_cli.rs` (`token create|list|revoke`), and
//! `launch_args.rs` (links and `.ics` files on Windows and Linux).
//! The tests below fail when one of those options goes missing.

use std::io::Write;

#[derive(Debug, PartialEq, Eq)]
enum Request {
    Help(Option<String>),
    Version,
}

/// Whether the arguments ask for help or the version. Only arguments before
/// a `--` count, as with the profile options, and help wins when both are
/// given. The first argument is the program itself. All arguments are
/// scanned, so either `threestrands mail --help` or
/// `threestrands --help mail` carries the (canonicalized) CLI command
/// as the help topic and we print that command's own help without
/// touching the socket or token. `--profile` values are skipped, so a
/// profile named after a command is not mistaken for one.
fn request(args: &[String]) -> Option<Request> {
    let mut version = false;
    let mut help = false;
    let mut cli_cmd: Option<String> = None;
    let mut i = 1;
    while i < args.len() {
        let arg = args[i].as_str();
        match arg {
            "--" => break,
            "-h" | "--help" => help = true,
            "-V" | "--version" => version = true,
            "--profile" | "--profile-dir" => {
                i += 1; // skip value
            }
            other if other.starts_with('-') => {}
            other => {
                if cli_cmd.is_none() {
                    if other == "install-cli" || other == "skill" {
                        cli_cmd = Some(other.to_string());
                    } else if let Some(canonical) = crate::cli::args::canonical_cli_command(other) {
                        cli_cmd = Some(canonical.to_string());
                    }
                }
            }
        }
        i += 1;
    }
    if help {
        return Some(Request::Help(cli_cmd));
    }
    version.then_some(Request::Version)
}

fn version_text() -> String {
    format!("ThreeStrands {}\n", env!("CARGO_PKG_VERSION"))
}

fn help_text() -> String {
    let mut text = version_text();
    text.push_str(
        "
Usage:
  threestrands [--profile <NAME> | --profile-dir <DIR>]
  threestrands profiles [--json]
  threestrands mcp [--launch] [--profile <NAME> | --profile-dir <DIR>]
  threestrands daemon [--profile <NAME> | --profile-dir <DIR>]
                      [--http <ADDR|PORT>]
  threestrands token create --name <LABEL> [--access LEVEL]
                            [--profile <NAME> | --profile-dir <DIR>] [--json]
  threestrands token list [--profile <NAME> | --profile-dir <DIR>] [--json]
  threestrands token revoke <ID> [--profile <NAME> | --profile-dir <DIR>]
  threestrands install-cli [--dir <DIR>] [--json]
  threestrands skill [print | install [--target <T> | --dir <DIR>]]
  threestrands <command> [subcommand] [options] [--json] [--compact]
  threestrands <command> --help
  threestrands --help | --version
",
    );
    #[cfg(target_os = "macos")]
    text.push_str(
        "
On macOS the program is inside the app bundle:
  /Applications/ThreeStrands.app/Contents/MacOS/threestrands
",
    );
    text.push_str(
        "
Options:
  --profile <NAME>     Open the profile with this name or id (names match
                       in any case). A name with no profile yet creates
                       one; \"default\" opens the default profile.
  --profile-dir <DIR>  Keep this copy's data in the folder DIR instead of
                       a named profile. The folder is created if needed.
  -h, --help           Show this help and exit.
  -V, --version        Show the version and exit.

  Give --profile or --profile-dir, not both. With neither, ThreeStrands
  opens the profile chosen as the default in Settings > App Profiles.

Profiles:
  Each profile has its own accounts, mail, calendars, settings, AI setup,
  keychain entries and logs. Downloaded transcription models are shared.
  Different profiles can be open at the same time, but one profile can't
  be opened twice. Manage profiles in Settings > App Profiles.

Environment:
  THREESTRANDS_PROFILE      Used like --profile when no option is given.
  THREESTRANDS_PROFILE_DIR  Used like --profile-dir when no option is
                            given. It wins over THREESTRANDS_PROFILE.
  THREESTRANDS_MCP_TOKEN    MCP capability token for headless `mcp`, CLI,
                            and `events` sessions; read from the
                            environment, never from a command-line flag.

Commands:
  status, accounts, mail, drafts, tasks, notes, calendar, contacts,
  meetings, sync, proposals, events, tool
            Drive a running ThreeStrands app or headless daemon over its
            local socket using THREESTRANDS_MCP_TOKEN. Add --json for
            structured output or --compact for single-line JSON. Run
            `threestrands <command> --help` for subcommands and options.
  mcp       Connect an MCP client, such as an AI assistant, to ThreeStrands
            over standard input and output. Turn on Settings > Connected
            Assistants in the app first, or set THREESTRANDS_MCP_TOKEN
            and connect to a headless daemon. The profile options pick
            which profile's app to connect to; mcp doesn't create profiles.
  daemon    Run ThreeStrands headlessly, with no window, serving MCP
            sessions authenticated by a capability token (see token
            below) until interrupted. It warns when the profile has
            no active tokens yet. Add --http <ADDR|PORT> to also serve
            Streamable HTTP on a loopback address (Bearer token auth).
  token     Manage a profile's MCP access tokens without opening the
            app. create --name <LABEL> takes [--access LEVEL], where
            LEVEL is read_only (the default) or read_organize, and
            prints the token once; it is never shown again. list
            shows metadata only; revoke <ID> disables one token.
            Add --json where it applies. While the profile is open,
            use Settings > Connected Assistants instead.
  profiles  List each profile with its mail and calendar accounts and
            when it was last used. Add --json for machine-readable
            output. This checks which profiles are open without
            opening any of them.
  install-cli
            Link this executable into ~/.local/bin/threestrands (or
            --dir <DIR>) so it is easy to run from the terminal.
  skill     Print or install the ThreeStrands Agent Skill (SKILL.md).
            Run `threestrands skill --help` for target options.
  --launch  With mcp: start ThreeStrands first if it isn't running.
",
    );
    #[cfg(any(target_os = "windows", target_os = "linux"))]
    text.push_str(
        "
Links and files:
  threestrands mailto:sam@example.com   Start a message to sam@example.com.
  threestrands invite.ics               Open a calendar invitation.
  If ThreeStrands is already open with the default profile, it opens the
  link or file there.
",
    );
    #[cfg(target_os = "macos")]
    text.push_str(
        "
Examples:
  threestrands --profile Work
  threestrands --profile-dir ~/ThreeStrands-Test
  open -n -a ThreeStrands --args --profile Work
",
    );
    #[cfg(not(target_os = "macos"))]
    text.push_str(
        "
Examples:
  threestrands --profile Work
  threestrands --profile-dir ~/ThreeStrands-Test
",
    );
    text
}

fn rendered_help(topic: Option<&str>) -> String {
    if let Some(cmd) = topic {
        if cmd == "install-cli" {
            return crate::install_cli::HELP_TEXT.to_string();
        }
        if cmd == "skill" {
            return crate::skill_cli::HELP_TEXT.to_string();
        }
        if let Some(text) = crate::cli::help::command_help(Some(cmd)) {
            return text.to_string();
        }
    }
    help_text()
}

/// Prints the help or the version and exits when the process was started
/// with `--help`, `-h`, `--version` or `-V`.
pub fn print_and_exit_if_requested() {
    let args: Vec<String> = std::env::args_os()
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect();
    let text = match request(&args) {
        Some(Request::Help(topic)) => rendered_help(topic.as_deref()),
        Some(Request::Version) => version_text(),
        None => return,
    };
    let mut stdout = std::io::stdout().lock();
    // A closed pipe (`threestrands --help | head`) is not an error worth
    // reporting; exit either way.
    let _ = stdout.write_all(text.as_bytes());
    let _ = stdout.flush();
    std::process::exit(0);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(rest: &[&str]) -> Vec<String> {
        std::iter::once("threestrands")
            .chain(rest.iter().copied())
            .map(String::from)
            .collect()
    }

    #[test]
    fn a_plain_launch_asks_for_nothing() {
        assert_eq!(request(&args(&[])), None);
        assert_eq!(request(&args(&["--profile", "Work"])), None);
        assert_eq!(request(&args(&["mcp", "--launch"])), None);
    }

    #[test]
    fn recognizes_help_and_version_in_long_and_short_forms() {
        assert_eq!(request(&args(&["--help"])), Some(Request::Help(None)));
        assert_eq!(request(&args(&["-h"])), Some(Request::Help(None)));
        assert_eq!(request(&args(&["--version"])), Some(Request::Version));
        assert_eq!(request(&args(&["-V"])), Some(Request::Version));
    }

    #[test]
    fn finds_help_after_other_arguments() {
        assert_eq!(
            request(&args(&["--profile", "Work", "--help"])),
            Some(Request::Help(None))
        );
        assert_eq!(
            request(&args(&["mcp", "--help"])),
            Some(Request::Help(None))
        );
        assert_eq!(
            request(&args(&["mail", "--help"])),
            Some(Request::Help(Some("mail".to_string())))
        );
        assert_eq!(
            request(&args(&["--profile", "mail", "--help"])),
            Some(Request::Help(None)),
            "a profile named after a CLI command is not a command help topic"
        );
        let mail_help = rendered_help(Some("mail"));
        assert!(mail_help.contains("mail"), "{mail_help}");
        assert_ne!(mail_help, help_text());
        assert_eq!(rendered_help(None), help_text());
    }

    #[test]
    fn finds_help_topic_after_the_help_flag() {
        assert_eq!(
            request(&args(&["--help", "mail"])),
            Some(Request::Help(Some("mail".to_string())))
        );
        // Aliases canonicalize to the command's own name.
        assert_eq!(
            request(&args(&["--help", "cal"])),
            Some(Request::Help(Some("calendar".to_string())))
        );
        assert_eq!(
            request(&args(&["--help", "task"])),
            Some(Request::Help(Some("tasks".to_string())))
        );
        assert_eq!(
            request(&args(&["-h", "mail", "list"])),
            Some(Request::Help(Some("mail".to_string())))
        );
        assert_eq!(
            request(&args(&["--profile=Work", "--help", "mail"])),
            Some(Request::Help(Some("mail".to_string())))
        );
        assert_eq!(
            request(&args(&["--help", "bogus"])),
            Some(Request::Help(None)),
            "an unknown topic falls back to top-level help"
        );
        assert_eq!(
            request(&args(&["install-cli", "--help"])),
            Some(Request::Help(Some("install-cli".to_string())))
        );
        assert_eq!(
            request(&args(&["--help", "install-cli"])),
            Some(Request::Help(Some("install-cli".to_string())))
        );
        assert_eq!(
            request(&args(&["skill", "--help"])),
            Some(Request::Help(Some("skill".to_string())))
        );
        assert_eq!(
            request(&args(&["--help", "skill"])),
            Some(Request::Help(Some("skill".to_string())))
        );
        assert_eq!(
            rendered_help(Some("install-cli")),
            crate::install_cli::HELP_TEXT
        );
        assert_eq!(rendered_help(Some("skill")), crate::skill_cli::HELP_TEXT);
    }

    #[test]
    fn help_wins_over_version() {
        assert_eq!(request(&args(&["-V", "--help"])), Some(Request::Help(None)));
    }

    #[test]
    fn ignores_arguments_after_a_double_dash() {
        assert_eq!(request(&args(&["--", "--help"])), None);
        assert_eq!(request(&args(&["--", "-V"])), None);
    }

    #[test]
    fn the_program_path_is_never_a_request() {
        assert_eq!(request(&["--help".to_string()]), None);
    }

    #[test]
    fn version_names_the_app_and_its_version() {
        assert_eq!(
            version_text(),
            format!("ThreeStrands {}\n", env!("CARGO_PKG_VERSION"))
        );
    }

    #[test]
    fn help_documents_every_option_the_binary_parses() {
        let help = help_text();
        for option in [
            "--profile <NAME>",
            "--profile-dir <DIR>",
            "THREESTRANDS_PROFILE ",
            "THREESTRANDS_PROFILE_DIR",
            "threestrands profiles [--json]",
            "--json",
            "mcp",
            "--launch",
            "threestrands daemon",
            "threestrands token create",
            "threestrands token list",
            "threestrands token revoke",
            "threestrands install-cli [--dir <DIR>] [--json]",
            "threestrands skill [print | install",
            "THREESTRANDS_MCP_TOKEN",
            "status, accounts, mail, drafts, tasks, notes, calendar, contacts,",
            "meetings, sync, proposals, events, tool",
            "threestrands <command> --help",
            "--compact",
            "--help",
            "--version",
        ] {
            assert!(help.contains(option), "help is missing {option}");
        }
    }

    #[test]
    fn help_fits_in_an_80_column_terminal() {
        for line in help_text().lines() {
            assert!(line.chars().count() <= 80, "too wide: {line}");
        }
    }

    #[cfg(any(target_os = "windows", target_os = "linux"))]
    #[test]
    fn help_documents_links_and_files_where_arguments_open_them() {
        let help = help_text();
        assert!(help.contains("mailto:"));
        assert!(help.contains(".ics"));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn help_on_macos_shows_the_bundle_path_and_not_link_arguments() {
        let help = help_text();
        assert!(help.contains("ThreeStrands.app/Contents/MacOS/threestrands"));
        // macOS delivers links and files through the system, not arguments.
        assert!(!help.contains("mailto:"));
    }
}
