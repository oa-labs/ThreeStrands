//! Command-line surface for ThreeStrands: help, profiles, MCP tokens,
//! headless daemon mode, and JSON/event-stream commands over the local
//! MCP socket.
#![cfg_attr(mobile, allow(dead_code, unused_imports))]

#[cfg(desktop)]
#[cfg(test)]
pub(crate) use threestrands_core::test_util;
#[cfg(desktop)]
pub use threestrands_core::{
    auth, correspondence, db, keychain, profiles, runtime_events, scheduled_send, sync,
};
#[cfg(desktop)]
pub use threestrands_mcp as mcp;
#[cfg(desktop)]
pub use threestrands_mcp::core_runtime;

#[cfg(desktop)]
pub mod cli;
#[cfg(desktop)]
pub mod cli_help;
#[cfg(desktop)]
pub mod daemon_cli;
#[cfg(desktop)]
pub mod install_cli;
#[cfg(desktop)]
pub mod profiles_cli;
#[cfg(desktop)]
pub mod skill_cli;
#[cfg(desktop)]
#[cfg(test)]
mod skill_doc_tests;
#[cfg(desktop)]
pub mod token_cli;
