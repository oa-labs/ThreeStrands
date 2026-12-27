//! `mail` and `drafts` CLI command parsers (implemented by subtask `.3`).

use crate::cli::args::{CliAction, CliError};

#[allow(dead_code)]
pub(crate) fn parse_mail(_args: &[String]) -> Result<CliAction, CliError> {
    Err(CliError::usage("mail CLI commands are not wired yet"))
}

#[allow(dead_code)]
pub(crate) fn parse_drafts(_args: &[String]) -> Result<CliAction, CliError> {
    Err(CliError::usage("drafts CLI commands are not wired yet"))
}
