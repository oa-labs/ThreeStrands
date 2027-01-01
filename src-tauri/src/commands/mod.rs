//! Tauri command handlers, one module per domain. `invoke_handler` in
//! `lib.rs` registers each one by its path here.

pub(crate) mod accounts;
pub(crate) mod agents;
pub(crate) mod ai;
pub(crate) mod attachments;
pub(crate) mod calendar;
pub(crate) mod client_storage;
pub(crate) mod contacts;
pub(crate) mod correspondence;
pub(crate) mod desktop;
pub(crate) mod mail;
pub(crate) mod mcp;
pub(crate) mod meetings;
pub(crate) mod microsoft_oauth;
pub(crate) mod notes;
pub(crate) mod oauth_clients;
pub(crate) mod org_channels;
pub(crate) mod organizations;
pub(crate) mod plans;
pub(crate) mod profiles;
pub(crate) mod recordings;
pub(crate) mod replicated_sync;
pub(crate) mod settings;
pub(crate) mod signing;
pub(crate) mod sync;
pub(crate) mod tasks;
