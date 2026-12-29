//! In-app Model Context Protocol server (`docs/mcp-server-design.md`) and
//! the Tauri-free [`core_runtime::CoreRuntime`].
//!
//! Local AI assistants reach the app through a helper over a user-only
//! socket; tool code calls the same `Database` methods as the Tauri
//! commands. The helper pipes stdio to the socket, the host serves one
//! `rmcp` session per connection, and `ToolContext` carries the shared
//! handles every tool family needs.
#![cfg_attr(mobile, allow(dead_code, unused_imports))]

#[cfg(all(desktop, test))]
pub use threestrands_core::test_util;
#[cfg(desktop)]
pub use threestrands_core::{
    agents, ai, app_startup, attachment_text, auth, calendar, clock, correspondence, db,
    draft_push, html_escape, keychain, log_failure, mail_verification, meeting_follow_through,
    mime, models, note_entities, notes, org_channels, pdf_worker, profiles, provider,
    quoted_history, reconcile_accounts, recording, replicated_sync, restrict_data_dir_to_owner,
    restrict_dir_to_owner, run_database_task, runtime_events, scheduled_send, sender_trust,
    services, signatures, storage_maintenance, sync, AccountRegistry, AppError, AppResult,
    ConnectedAccount, MailSyncActivityEvent,
};

#[cfg(desktop)]
pub mod approval;
#[cfg(desktop)]
pub mod audit;
#[cfg(desktop)]
pub mod bridge;
#[cfg(desktop)]
pub mod bundle;
#[cfg(desktop)]
pub mod core_runtime;
#[cfg(desktop)]
pub mod events;
#[cfg(desktop)]
pub mod host;
#[cfg(desktop)]
pub mod http;
#[cfg(desktop)]
pub mod launch;
#[cfg(desktop)]
pub use threestrands_core::mcp_policy as policy;
#[cfg(desktop)]
pub mod prompts;
#[cfg(desktop)]
pub mod proposals;
#[cfg(desktop)]
pub mod schema;
#[cfg(desktop)]
pub mod tools;
#[cfg(desktop)]
pub mod transport;

/// Internal alias so moved modules using `crate::mcp::...` continue to resolve
/// without mass-rewriting paths.
#[cfg(desktop)]
pub(crate) mod mcp {
    pub use crate::{
        approval, audit, events, host, launch, policy, prompts, schema, tools, transport,
    };
}
