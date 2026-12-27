//! First-class JSON CLI and reactive NDJSON event stream client
//! (`docs/cli-and-events-design.md`). Stub shell wired in Step 0;
//! subtask `.2` implements transport, formatting, core commands, and
//! event streaming; subtask `.3` implements domain command parsers and
//! per-command help.

pub(crate) mod args;
pub(crate) mod help;
pub(crate) mod mail_cmds;
pub(crate) mod workspace_cmds;

/// Entry point called from `main` (wired in subtask `.4`).
/// Currently a no-op stub until `.2` and `.3` land.
#[allow(dead_code)]
pub fn run_cli_if_requested() {}
