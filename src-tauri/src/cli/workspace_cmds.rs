//! `tasks`, `notes`, `calendar`, `contacts`, and `meetings` CLI
//! command parsers (implemented by subtask `.3`).

use crate::cli::args::{CliAction, CliError};

#[allow(dead_code)]
pub(crate) fn parse_tasks(_args: &[String]) -> Result<CliAction, CliError> {
    Err(CliError::usage("tasks CLI commands are not wired yet"))
}

#[allow(dead_code)]
pub(crate) fn parse_notes(_args: &[String]) -> Result<CliAction, CliError> {
    Err(CliError::usage("notes CLI commands are not wired yet"))
}

#[allow(dead_code)]
pub(crate) fn parse_calendar(_args: &[String]) -> Result<CliAction, CliError> {
    Err(CliError::usage("calendar CLI commands are not wired yet"))
}

#[allow(dead_code)]
pub(crate) fn parse_contacts(_args: &[String]) -> Result<CliAction, CliError> {
    Err(CliError::usage("contacts CLI commands are not wired yet"))
}

#[allow(dead_code)]
pub(crate) fn parse_meetings(_args: &[String]) -> Result<CliAction, CliError> {
    Err(CliError::usage("meetings CLI commands are not wired yet"))
}
