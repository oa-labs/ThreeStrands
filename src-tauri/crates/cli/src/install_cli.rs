//! `threestrands install-cli [--dir <DIR>] [--json] [--compact]`:
//! links the running `threestrands` binary into `~/.local/bin/threestrands`
//! (or `--dir <DIR>`) so agents, scripts, and users can invoke
//! `threestrands` directly on macOS and Linux without hardcoding the
//! `.app` bundle path.
//!
//! Works offline without a token, socket, or profile lock. Existing
//! non-symlink files at the destination are never overwritten.

use std::ffi::OsStr;
use std::io::Write;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

const COMMAND_NAME: &str = "threestrands";
pub(crate) const HELP_TEXT: &str = "\
Usage:
  threestrands install-cli [--dir <DIR>] [--json] [--compact]

Creates a symlink named 'threestrands' in ~/.local/bin (or DIR)
pointing to this ThreeStrands executable, without requiring admin
privileges. Existing non-symlink files are never overwritten.

Options:
  --dir <DIR>   Install the symlink into DIR instead of ~/.local/bin.
  --json        Print the result as JSON.
  --compact     Print the result as single-line JSON.
  -h, --help    Show this help and exit.
";

/// Result returned by [`install_cli_to`] and the `mcp_install_cli` command.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CliInstallResult {
    pub link_path: String,
    pub target_path: String,
    pub already_installed: bool,
    pub in_path: bool,
    pub path_export_hint: Option<String>,
}

/// Whether the current executable is already linked on disk / on `PATH`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CliInstallStatus {
    pub installed_path: Option<String>,
    pub in_path: bool,
}

#[derive(Debug, PartialEq, Eq)]
enum InstallAction {
    Run {
        dir: Option<PathBuf>,
        json: bool,
        compact: bool,
    },
    Help,
}

/// Default user-writable CLI directory (`$HOME/.local/bin`).
pub fn default_install_dir(home: Option<&Path>) -> Result<PathBuf, String> {
    let Some(home) = home.filter(|path| !path.as_os_str().is_empty()) else {
        return Err("could not determine HOME directory; pass --dir <DIR>".to_string());
    };
    Ok(home.join(".local").join("bin"))
}

fn same_path(a: &Path, b: &Path) -> bool {
    if a == b {
        return true;
    }
    match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        (Ok(left), Ok(right)) => left == right,
        _ => false,
    }
}

/// Whether `dir` appears in `path_env` (comparing literal and canonical forms).
pub fn is_dir_in_path(dir: &Path, path_env: Option<&OsStr>) -> bool {
    let Some(path_env) = path_env else {
        return false;
    };
    std::env::split_paths(path_env)
        .any(|entry| !entry.as_os_str().is_empty() && same_path(&entry, dir))
}

fn shell_single_quote(text: &str) -> String {
    format!("'{}'", text.replace('\'', "'\\''"))
}

fn path_export_hint(dir: &Path, home: Option<&Path>) -> String {
    if let Some(home) = home {
        if dir == home.join(".local").join("bin") {
            return "export PATH=\"$HOME/.local/bin:$PATH\"".to_string();
        }
    }
    let dir_str = dir.to_string_lossy();
    format!("export PATH={}:$PATH", shell_single_quote(&dir_str))
}

#[cfg(unix)]
fn link_points_to(link_path: &Path, exe: &Path) -> bool {
    let Ok(meta) = std::fs::symlink_metadata(link_path) else {
        return false;
    };
    if !meta.file_type().is_symlink() {
        return false;
    }
    let Ok(target) = std::fs::read_link(link_path) else {
        return false;
    };
    let resolved = if target.is_absolute() {
        target
    } else {
        link_path
            .parent()
            .map(|parent| parent.join(&target))
            .unwrap_or(target)
    };
    same_path(&resolved, exe)
}

#[cfg(not(unix))]
fn link_points_to(_link_path: &Path, _exe: &Path) -> bool {
    false
}

/// Installs (or refreshes) the `threestrands` symlink in `target_dir`.
/// Refuses to overwrite a non-symlink file or directory.
#[cfg(unix)]
pub fn install_cli_to(
    exe: &Path,
    target_dir: &Path,
    path_env: Option<&OsStr>,
) -> Result<CliInstallResult, String> {
    install_cli_to_with_home(
        exe,
        target_dir,
        std::env::var_os("HOME").map(PathBuf::from).as_deref(),
        path_env,
    )
}

#[cfg(unix)]
fn install_cli_to_with_home(
    exe: &Path,
    target_dir: &Path,
    home: Option<&Path>,
    path_env: Option<&OsStr>,
) -> Result<CliInstallResult, String> {
    if !exe.is_absolute() {
        return Err(format!(
            "executable path is not absolute: {}",
            exe.display()
        ));
    }
    if target_dir.as_os_str().is_empty() {
        return Err("install directory is empty".to_string());
    }
    match std::fs::metadata(target_dir) {
        Ok(meta) if !meta.is_dir() => {
            return Err(format!(
                "install target is not a directory: {}",
                target_dir.display()
            ));
        }
        Ok(_) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            std::fs::create_dir_all(target_dir).map_err(|create_err| {
                format!("could not create {}: {create_err}", target_dir.display())
            })?;
        }
        Err(error) => {
            return Err(format!(
                "could not inspect {}: {error}",
                target_dir.display()
            ));
        }
    }

    let link_path = target_dir.join(COMMAND_NAME);
    let mut already_installed = false;

    match std::fs::symlink_metadata(&link_path) {
        Ok(meta) if meta.file_type().is_symlink() => {
            if link_points_to(&link_path, exe) {
                already_installed = true;
            } else {
                std::fs::remove_file(&link_path).map_err(|error| {
                    format!("could not replace symlink {}: {error}", link_path.display())
                })?;
                std::os::unix::fs::symlink(exe, &link_path).map_err(|error| {
                    format!("could not create symlink {}: {error}", link_path.display())
                })?;
            }
        }
        Ok(_) => {
            return Err(format!(
                "refusing to overwrite existing non-symlink file at {}",
                link_path.display()
            ));
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            std::os::unix::fs::symlink(exe, &link_path).map_err(|create_err| {
                format!(
                    "could not create symlink {}: {create_err}",
                    link_path.display()
                )
            })?;
        }
        Err(error) => {
            return Err(format!(
                "could not inspect {}: {error}",
                link_path.display()
            ));
        }
    }

    let in_path = is_dir_in_path(target_dir, path_env);
    let hint = (!in_path).then(|| path_export_hint(target_dir, home));

    Ok(CliInstallResult {
        link_path: link_path.to_string_lossy().into_owned(),
        target_path: exe.to_string_lossy().into_owned(),
        already_installed,
        in_path,
        path_export_hint: hint,
    })
}

#[cfg(not(unix))]
pub fn install_cli_to(
    _exe: &Path,
    _target_dir: &Path,
    _path_env: Option<&OsStr>,
) -> Result<CliInstallResult, String> {
    Err("install-cli is only supported on macOS and Linux".to_string())
}

/// Checks whether `exe` is already symlinked as `threestrands` in
/// `$HOME/.local/bin` or in any directory on `PATH`.
pub fn detect_cli_status(
    exe: &Path,
    home: Option<&Path>,
    path_env: Option<&OsStr>,
) -> CliInstallStatus {
    if let Ok(default_dir) = default_install_dir(home) {
        let candidate = default_dir.join(COMMAND_NAME);
        if link_points_to(&candidate, exe) {
            return CliInstallStatus {
                installed_path: Some(candidate.to_string_lossy().into_owned()),
                in_path: is_dir_in_path(&default_dir, path_env),
            };
        }
    }
    if let Some(path_env) = path_env {
        for dir in std::env::split_paths(path_env) {
            if dir.as_os_str().is_empty() {
                continue;
            }
            let candidate = dir.join(COMMAND_NAME);
            if link_points_to(&candidate, exe) || same_path(&candidate, exe) {
                return CliInstallStatus {
                    installed_path: Some(candidate.to_string_lossy().into_owned()),
                    in_path: true,
                };
            }
        }
    }
    CliInstallStatus {
        installed_path: None,
        in_path: false,
    }
}

/// Installs the current executable into `$HOME/.local/bin/threestrands`.
pub fn install_default_cli() -> Result<CliInstallResult, String> {
    let exe = std::env::current_exe()
        .map_err(|error| format!("could not determine executable path: {error}"))?;
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let target_dir = default_install_dir(home.as_deref())?;
    let path_env = std::env::var_os("PATH");
    install_cli_to(&exe, &target_dir, path_env.as_deref())
}

/// Reports whether the current executable is installed on `PATH`.
pub fn current_cli_status() -> CliInstallStatus {
    let Ok(exe) = std::env::current_exe() else {
        return CliInstallStatus {
            installed_path: None,
            in_path: false,
        };
    };
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let path_env = std::env::var_os("PATH");
    detect_cli_status(&exe, home.as_deref(), path_env.as_deref())
}

fn parse_install_args(args: &[String]) -> Option<Result<InstallAction, String>> {
    if args.get(1).map(String::as_str) != Some("install-cli") {
        return None;
    }
    let mut dir: Option<PathBuf> = None;
    let mut json = false;
    let mut compact = false;
    let mut i = 2;
    while i < args.len() {
        let arg = args[i].as_str();
        if arg == "-h" || arg == "--help" {
            return Some(Ok(InstallAction::Help));
        } else if arg == "--json" {
            json = true;
            i += 1;
        } else if arg == "--compact" {
            json = true;
            compact = true;
            i += 1;
        } else if let Some(value) = arg.strip_prefix("--dir=") {
            if value.trim().is_empty() {
                return Some(Err("missing value for --dir".to_string()));
            }
            if dir.is_some() {
                return Some(Err("--dir may only be specified once".to_string()));
            }
            dir = Some(PathBuf::from(value));
            i += 1;
        } else if arg == "--dir" {
            let Some(value) = args.get(i + 1) else {
                return Some(Err("missing value after --dir".to_string()));
            };
            if value.trim().is_empty() {
                return Some(Err("missing value for --dir".to_string()));
            }
            if dir.is_some() {
                return Some(Err("--dir may only be specified once".to_string()));
            }
            dir = Some(PathBuf::from(value));
            i += 2;
        } else if arg.starts_with('-') {
            return Some(Err(format!(
                "unknown flag '{arg}' for 'threestrands install-cli'"
            )));
        } else {
            return Some(Err(format!(
                "unexpected argument '{arg}' for 'threestrands install-cli'"
            )));
        }
    }
    Some(Ok(InstallAction::Run { dir, json, compact }))
}

fn format_result(result: &CliInstallResult, json: bool, compact: bool) -> String {
    if json {
        if compact {
            format!("{}\n", serde_json::to_string(result).unwrap_or_default())
        } else {
            format!(
                "{}\n",
                serde_json::to_string_pretty(result).unwrap_or_default()
            )
        }
    } else {
        let verb = if result.already_installed {
            "Already installed"
        } else {
            "Installed"
        };
        let mut out = format!("{verb} {} -> {}\n", result.link_path, result.target_path);
        if let Some(hint) = &result.path_export_hint {
            out.push_str(&format!("Add it to your PATH with:\n  {hint}\n"));
        }
        out
    }
}

/// Handles `threestrands install-cli` before Tauri starts.
pub fn run_install_cli_if_requested() {
    let args: Vec<String> = std::env::args_os()
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect();
    let Some(parsed) = parse_install_args(&args) else {
        return;
    };
    let action = match parsed {
        Ok(action) => action,
        Err(message) => {
            let mut stderr = std::io::stderr().lock();
            let _ = writeln!(stderr, "error: {message}\n\n{HELP_TEXT}");
            std::process::exit(2);
        }
    };
    let (dir, json, compact) = match action {
        InstallAction::Help => {
            let mut stdout = std::io::stdout().lock();
            let _ = stdout.write_all(HELP_TEXT.as_bytes());
            std::process::exit(0);
        }
        InstallAction::Run { dir, json, compact } => (dir, json, compact),
    };
    let result = match dir {
        Some(target_dir) => match std::env::current_exe() {
            Ok(exe) => {
                let path_env = std::env::var_os("PATH");
                install_cli_to(&exe, &target_dir, path_env.as_deref())
            }
            Err(error) => Err(format!("could not determine executable path: {error}")),
        },
        None => install_default_cli(),
    };
    match result {
        Ok(res) => {
            let mut stdout = std::io::stdout().lock();
            let _ = stdout.write_all(format_result(&res, json, compact).as_bytes());
            let _ = stdout.flush();
            std::process::exit(0);
        }
        Err(message) => {
            if json {
                let err_json = serde_json::json!({
                    "ok": false,
                    "code": "error",
                    "error": message,
                });
                let rendered = if compact {
                    serde_json::to_string(&err_json).unwrap_or_default()
                } else {
                    serde_json::to_string_pretty(&err_json).unwrap_or_default()
                };
                let mut stderr = std::io::stderr().lock();
                let _ = writeln!(stderr, "{rendered}");
            } else {
                let mut stderr = std::io::stderr().lock();
                let _ = writeln!(stderr, "error: {message}");
            }
            std::process::exit(1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(items: &[&str]) -> Vec<String> {
        std::iter::once("threestrands")
            .chain(items.iter().copied())
            .map(String::from)
            .collect()
    }

    #[test]
    fn parse_install_args_handles_flags_and_errors() {
        assert_eq!(parse_install_args(&s(&["mail", "list"])), None);
        assert_eq!(
            parse_install_args(&s(&["install-cli"])),
            Some(Ok(InstallAction::Run {
                dir: None,
                json: false,
                compact: false,
            }))
        );
        assert_eq!(
            parse_install_args(&s(&["install-cli", "--dir", "/opt/bin", "--compact"])),
            Some(Ok(InstallAction::Run {
                dir: Some(PathBuf::from("/opt/bin")),
                json: true,
                compact: true,
            }))
        );
        assert_eq!(
            parse_install_args(&s(&["install-cli", "--dir=/opt/bin", "--json"])),
            Some(Ok(InstallAction::Run {
                dir: Some(PathBuf::from("/opt/bin")),
                json: true,
                compact: false,
            }))
        );
        assert_eq!(
            parse_install_args(&s(&["install-cli", "--help"])),
            Some(Ok(InstallAction::Help))
        );
        assert!(parse_install_args(&s(&["install-cli", "--dir"]))
            .unwrap()
            .is_err());
        assert!(parse_install_args(&s(&["install-cli", "--dir="]))
            .unwrap()
            .is_err());
        assert!(parse_install_args(&s(&["install-cli", "--bogus"]))
            .unwrap()
            .is_err());
        assert!(parse_install_args(&s(&["install-cli", "extra"]))
            .unwrap()
            .is_err());
    }

    #[test]
    fn help_fits_in_80_columns() {
        for line in HELP_TEXT.lines() {
            assert!(line.chars().count() <= 80, "too wide: {line}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn install_creates_reuses_updates_symlink_and_refuses_regular_file() {
        let root = tempfile::tempdir().unwrap();
        let exe_a = root.path().join("app-a").join("threestrands");
        let exe_b = root.path().join("app-b").join("threestrands");
        std::fs::create_dir_all(exe_a.parent().unwrap()).unwrap();
        std::fs::create_dir_all(exe_b.parent().unwrap()).unwrap();
        std::fs::write(&exe_a, b"binary-a").unwrap();
        std::fs::write(&exe_b, b"binary-b").unwrap();

        let home = root.path().join("home");
        let bin = home.join(".local").join("bin");

        // Fresh install, not in PATH -> gives $HOME/.local/bin hint.
        let first =
            install_cli_to_with_home(&exe_a, &bin, Some(&home), Some(OsStr::new("/usr/bin")))
                .unwrap();
        assert!(!first.already_installed);
        assert!(!first.in_path);
        assert_eq!(
            first.path_export_hint.as_deref(),
            Some("export PATH=\"$HOME/.local/bin:$PATH\"")
        );
        assert_eq!(std::fs::read_link(bin.join("threestrands")).unwrap(), exe_a);

        // Repeat install with bin on PATH -> already_installed, no hint.
        let path_with_bin = std::env::join_paths([&bin, Path::new("/usr/bin")]).unwrap();
        let second =
            install_cli_to_with_home(&exe_a, &bin, Some(&home), Some(&path_with_bin)).unwrap();
        assert!(second.already_installed);
        assert!(second.in_path);
        assert_eq!(second.path_export_hint, None);

        // detect_cli_status finds it.
        let status = detect_cli_status(&exe_a, Some(&home), Some(&path_with_bin));
        assert_eq!(
            status.installed_path.as_deref(),
            Some(bin.join("threestrands").to_string_lossy().as_ref())
        );
        assert!(status.in_path);

        // Moved executable refreshes the symlink.
        let updated =
            install_cli_to_with_home(&exe_b, &bin, Some(&home), Some(&path_with_bin)).unwrap();
        assert!(!updated.already_installed);
        assert_eq!(std::fs::read_link(bin.join("threestrands")).unwrap(), exe_b);

        // Refuses to overwrite a regular file.
        let other_dir = root.path().join("other");
        std::fs::create_dir_all(&other_dir).unwrap();
        let existing_file = other_dir.join("threestrands");
        std::fs::write(&existing_file, b"keep-me").unwrap();
        let refused = install_cli_to_with_home(&exe_b, &other_dir, Some(&home), None);
        assert!(refused.is_err());
        assert_eq!(std::fs::read(&existing_file).unwrap(), b"keep-me");
    }

    #[test]
    fn custom_dir_path_hint_is_shell_quoted() {
        let dir = Path::new("/tmp/my bin's dir");
        assert_eq!(
            path_export_hint(dir, Some(Path::new("/Users/test"))),
            "export PATH='/tmp/my bin'\\''s dir':$PATH"
        );
    }

    #[test]
    fn format_result_supports_text_and_json() {
        let result = CliInstallResult {
            link_path: "/Users/test/.local/bin/threestrands".to_string(),
            target_path: "/Applications/ThreeStrands.app/Contents/MacOS/threestrands".to_string(),
            already_installed: false,
            in_path: false,
            path_export_hint: Some("export PATH=\"$HOME/.local/bin:$PATH\"".to_string()),
        };
        let text = format_result(&result, false, false);
        assert!(text.contains("Installed /Users/test/.local/bin/threestrands"));
        assert!(text.contains("export PATH=\"$HOME/.local/bin:$PATH\""));

        let compact = format_result(&result, true, true);
        let parsed: serde_json::Value = serde_json::from_str(compact.trim()).unwrap();
        assert_eq!(parsed["inPath"], false);
        assert_eq!(parsed["alreadyInstalled"], false);
    }
}
