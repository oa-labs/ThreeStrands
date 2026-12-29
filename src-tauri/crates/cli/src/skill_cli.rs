//! `threestrands skill [print | install [--target <T>] [--dir <DIR>]]`:
//! prints or installs the embedded `skills/threestrands/SKILL.md` guide so
//! desktop release users (without a git checkout) can give Claude Code,
//! Codex, Cursor, or any Agent Skills-compatible assistant instructions on
//! how to use ThreeStrands.
//!
//! Works offline without a token, socket, or profile lock. Refuses to
//! write through an existing symlink at the destination directory or file.

use std::io::Write;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// Canonical embedded copy of `skills/threestrands/SKILL.md`.
pub const SKILL_MD: &str = include_str!("../../../../skills/threestrands/SKILL.md");

const SKILL_DIR_NAME: &str = "threestrands";
const SKILL_FILE_NAME: &str = "SKILL.md";

/// Dedicated help text for `threestrands skill --help` (<= 80 columns).
pub const HELP_TEXT: &str = "\
Usage:
  threestrands skill [print]
  threestrands skill install [--target agents|claude|codex|cursor]
                             [--dir <DIR>] [--json] [--compact]

Prints or installs the ThreeStrands Agent Skill (SKILL.md) so coding
and desktop assistants know how to use the CLI, MCP tools, and safety
rules.

Targets:
  agents   ~/.agents/skills/threestrands/SKILL.md (default)
  claude   ~/.claude/skills/threestrands/SKILL.md
  codex    ~/.codex/skills/threestrands/SKILL.md
  cursor   ~/.cursor/skills/threestrands/SKILL.md

Options:
  --target <T>  Install into a standard agent skills directory.
  --dir <DIR>   Install into DIR/threestrands/SKILL.md instead.
  --json        Print the install result as JSON.
  --compact     Print the install result as single-line JSON.
  -h, --help    Show this help and exit.
";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SkillTarget {
    Agents,
    Claude,
    Codex,
    Cursor,
}

impl SkillTarget {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Agents => "agents",
            Self::Claude => "claude",
            Self::Codex => "codex",
            Self::Cursor => "cursor",
        }
    }

    fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "agents" => Some(Self::Agents),
            "claude" => Some(Self::Claude),
            "codex" => Some(Self::Codex),
            "cursor" => Some(Self::Cursor),
            _ => None,
        }
    }

    pub fn base_dir(self, home: Option<&Path>) -> Result<PathBuf, String> {
        let Some(home) = home.filter(|path| !path.as_os_str().is_empty()) else {
            return Err("could not determine HOME directory; pass --dir <DIR>".to_string());
        };
        let folder = match self {
            Self::Agents => ".agents",
            Self::Claude => ".claude",
            Self::Codex => ".codex",
            Self::Cursor => ".cursor",
        };
        Ok(home.join(folder).join("skills"))
    }
}

/// Result returned by [`install_skill_to`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SkillInstallResult {
    pub skill_dir: String,
    pub file_path: String,
    pub target: String,
    pub already_installed: bool,
}

#[derive(Debug, PartialEq, Eq)]
enum SkillAction {
    Print,
    Install {
        target: Option<SkillTarget>,
        dir: Option<PathBuf>,
        json: bool,
        compact: bool,
    },
    Help,
}

/// Writes `SKILL.md` into `<base_dir>/threestrands/SKILL.md`, refusing
/// non-directory targets or symlinks at the skill directory or file path.
pub fn install_skill_to(base_dir: &Path, target_label: &str) -> Result<SkillInstallResult, String> {
    if base_dir.as_os_str().is_empty() {
        return Err("install directory is empty".to_string());
    }
    match std::fs::metadata(base_dir) {
        Ok(meta) if !meta.is_dir() => {
            return Err(format!(
                "install target is not a directory: {}",
                base_dir.display()
            ));
        }
        Ok(_) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => {
            return Err(format!("could not inspect {}: {error}", base_dir.display()));
        }
    }

    let skill_dir = base_dir.join(SKILL_DIR_NAME);
    match std::fs::symlink_metadata(&skill_dir) {
        Ok(meta) if meta.file_type().is_symlink() => {
            return Err(format!(
                "refusing to write through symlink at {}",
                skill_dir.display()
            ));
        }
        Ok(meta) if !meta.is_dir() => {
            return Err(format!(
                "skill target is not a directory: {}",
                skill_dir.display()
            ));
        }
        Ok(_) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            std::fs::create_dir_all(&skill_dir).map_err(|create_err| {
                format!("could not create {}: {create_err}", skill_dir.display())
            })?;
        }
        Err(error) => {
            return Err(format!(
                "could not inspect {}: {error}",
                skill_dir.display()
            ));
        }
    }

    let file_path = skill_dir.join(SKILL_FILE_NAME);
    let mut already_installed = false;
    match std::fs::symlink_metadata(&file_path) {
        Ok(meta) if meta.file_type().is_symlink() => {
            return Err(format!(
                "refusing to overwrite symlink at {}",
                file_path.display()
            ));
        }
        Ok(meta) if !meta.is_file() => {
            return Err(format!(
                "skill file target is not a regular file: {}",
                file_path.display()
            ));
        }
        Ok(_) => {
            if let Ok(existing) = std::fs::read(&file_path) {
                if existing == SKILL_MD.as_bytes() {
                    already_installed = true;
                }
            }
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => {
            return Err(format!(
                "could not inspect {}: {error}",
                file_path.display()
            ));
        }
    }

    if !already_installed {
        std::fs::write(&file_path, SKILL_MD.as_bytes())
            .map_err(|write_err| format!("could not write {}: {write_err}", file_path.display()))?;
    }

    Ok(SkillInstallResult {
        skill_dir: skill_dir.to_string_lossy().into_owned(),
        file_path: file_path.to_string_lossy().into_owned(),
        target: target_label.to_string(),
        already_installed,
    })
}

fn parse_skill_args(args: &[String]) -> Option<Result<SkillAction, String>> {
    if args.get(1).map(String::as_str) != Some("skill") {
        return None;
    }
    let Some(sub) = args.get(2).map(String::as_str) else {
        return Some(Ok(SkillAction::Print));
    };
    match sub {
        "-h" | "--help" => return Some(Ok(SkillAction::Help)),
        "print" => {
            if let Some(extra) = args.get(3) {
                if extra == "-h" || extra == "--help" {
                    return Some(Ok(SkillAction::Help));
                }
                return Some(Err(format!(
                    "unexpected argument '{extra}' for 'threestrands skill print'"
                )));
            }
            return Some(Ok(SkillAction::Print));
        }
        "install" => {}
        other => {
            return Some(Err(format!(
                "unknown subcommand '{other}' for 'threestrands skill' (expected print or install)"
            )));
        }
    }

    let mut target: Option<SkillTarget> = None;
    let mut dir: Option<PathBuf> = None;
    let mut json = false;
    let mut compact = false;
    let mut i = 3;
    while i < args.len() {
        let arg = args[i].as_str();
        if arg == "-h" || arg == "--help" {
            return Some(Ok(SkillAction::Help));
        } else if arg == "--json" {
            json = true;
            i += 1;
        } else if arg == "--compact" {
            json = true;
            compact = true;
            i += 1;
        } else if let Some(value) = arg.strip_prefix("--target=") {
            let Some(parsed) = SkillTarget::parse(value) else {
                return Some(Err(format!(
                    "unknown --target '{value}' (expected agents, claude, codex, or cursor)"
                )));
            };
            if target.is_some() {
                return Some(Err("--target may only be specified once".to_string()));
            }
            target = Some(parsed);
            i += 1;
        } else if arg == "--target" {
            let Some(value) = args.get(i + 1) else {
                return Some(Err("missing value after --target".to_string()));
            };
            let Some(parsed) = SkillTarget::parse(value) else {
                return Some(Err(format!(
                    "unknown --target '{value}' (expected agents, claude, codex, or cursor)"
                )));
            };
            if target.is_some() {
                return Some(Err("--target may only be specified once".to_string()));
            }
            target = Some(parsed);
            i += 2;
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
                "unknown flag '{arg}' for 'threestrands skill install'"
            )));
        } else {
            return Some(Err(format!(
                "unexpected argument '{arg}' for 'threestrands skill install'"
            )));
        }
    }

    if target.is_some() && dir.is_some() {
        return Some(Err("specify either --target or --dir, not both".to_string()));
    }

    Some(Ok(SkillAction::Install {
        target,
        dir,
        json,
        compact,
    }))
}

fn format_install_result(result: &SkillInstallResult, json: bool, compact: bool) -> String {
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
            "Already up to date"
        } else {
            "Installed"
        };
        format!("{verb} {}\n", result.file_path)
    }
}

/// Handles `threestrands skill ...` before Tauri starts.
pub fn run_skill_cli_if_requested() {
    let args: Vec<String> = std::env::args_os()
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect();
    let Some(parsed) = parse_skill_args(&args) else {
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
    match action {
        SkillAction::Help => {
            let mut stdout = std::io::stdout().lock();
            let _ = stdout.write_all(HELP_TEXT.as_bytes());
            let _ = stdout.flush();
            std::process::exit(0);
        }
        SkillAction::Print => {
            let mut stdout = std::io::stdout().lock();
            let _ = stdout.write_all(SKILL_MD.as_bytes());
            let _ = stdout.flush();
            std::process::exit(0);
        }
        SkillAction::Install {
            target,
            dir,
            json,
            compact,
        } => {
            let result = match dir {
                Some(base_dir) => install_skill_to(&base_dir, "custom"),
                None => {
                    let chosen = target.unwrap_or(SkillTarget::Agents);
                    let home = std::env::var_os("HOME").map(PathBuf::from);
                    chosen
                        .base_dir(home.as_deref())
                        .and_then(|base_dir| install_skill_to(&base_dir, chosen.as_str()))
                }
            };
            match result {
                Ok(res) => {
                    let mut stdout = std::io::stdout().lock();
                    let _ = stdout.write_all(format_install_result(&res, json, compact).as_bytes());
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
    fn parse_skill_args_covers_print_install_targets_and_errors() {
        assert_eq!(parse_skill_args(&s(&["mail", "list"])), None);
        assert_eq!(
            parse_skill_args(&s(&["skill"])),
            Some(Ok(SkillAction::Print))
        );
        assert_eq!(
            parse_skill_args(&s(&["skill", "print"])),
            Some(Ok(SkillAction::Print))
        );
        assert_eq!(
            parse_skill_args(&s(&["skill", "--help"])),
            Some(Ok(SkillAction::Help))
        );
        assert_eq!(
            parse_skill_args(&s(&["skill", "install", "--help"])),
            Some(Ok(SkillAction::Help))
        );
        assert_eq!(
            parse_skill_args(&s(&["skill", "install", "--target", "codex", "--compact"])),
            Some(Ok(SkillAction::Install {
                target: Some(SkillTarget::Codex),
                dir: None,
                json: true,
                compact: true,
            }))
        );
        assert_eq!(
            parse_skill_args(&s(&["skill", "install", "--dir=/tmp/skills", "--json"])),
            Some(Ok(SkillAction::Install {
                target: None,
                dir: Some(PathBuf::from("/tmp/skills")),
                json: true,
                compact: false,
            }))
        );
        assert!(parse_skill_args(&s(&["skill", "bogus"])).unwrap().is_err());
        assert!(
            parse_skill_args(&s(&["skill", "install", "--target", "nope"]))
                .unwrap()
                .is_err()
        );
        assert!(parse_skill_args(&s(&[
            "skill", "install", "--target", "claude", "--dir", "/tmp/x"
        ]))
        .unwrap()
        .is_err());
        assert!(parse_skill_args(&s(&["skill", "install", "--dir="]))
            .unwrap()
            .is_err());
    }

    #[test]
    fn help_fits_in_80_columns() {
        for line in HELP_TEXT.lines() {
            assert!(line.chars().count() <= 80, "too wide: {line}");
        }
    }

    #[test]
    fn install_skill_writes_reuses_updates_and_refuses_symlinks() {
        let root = tempfile::tempdir().unwrap();
        let base = root.path().join("skills");

        let first = install_skill_to(&base, "agents").unwrap();
        assert!(!first.already_installed);
        assert_eq!(first.target, "agents");
        let file = PathBuf::from(&first.file_path);
        assert_eq!(std::fs::read_to_string(&file).unwrap(), SKILL_MD);

        let second = install_skill_to(&base, "agents").unwrap();
        assert!(second.already_installed);

        // Stale content gets overwritten with the current embedded copy.
        std::fs::write(&file, b"old skill content").unwrap();
        let updated = install_skill_to(&base, "agents").unwrap();
        assert!(!updated.already_installed);
        assert_eq!(std::fs::read_to_string(&file).unwrap(), SKILL_MD);

        #[cfg(unix)]
        {
            let link_base = root.path().join("link-skills");
            std::fs::create_dir_all(&link_base).unwrap();
            let decoy = root.path().join("decoy");
            std::fs::create_dir_all(&decoy).unwrap();
            std::os::unix::fs::symlink(&decoy, link_base.join("threestrands")).unwrap();
            assert!(install_skill_to(&link_base, "custom").is_err());
            assert!(!decoy.join("SKILL.md").exists());
        }
    }

    #[test]
    fn format_install_result_supports_text_and_json() {
        let res = SkillInstallResult {
            skill_dir: "/Users/test/.agents/skills/threestrands".to_string(),
            file_path: "/Users/test/.agents/skills/threestrands/SKILL.md".to_string(),
            target: "agents".to_string(),
            already_installed: false,
        };
        assert!(format_install_result(&res, false, false).contains("Installed /Users/test"));
        let compact = format_install_result(&res, true, true);
        let parsed: serde_json::Value = serde_json::from_str(compact.trim()).unwrap();
        assert_eq!(parsed["target"], "agents");
        assert_eq!(parsed["alreadyInstalled"], false);
    }
}
