//! In-app Model Context Protocol server (`docs/mcp-server-design.md`).
//!
//! Local AI assistants reach the app through a helper over a user-only
//! socket; tool code calls the same `Database` methods as the Tauri
//! commands. The helper pipes stdio to the socket, the host serves one
//! `rmcp` session per connection, and `ToolContext` carries the shared
//! handles every tool family needs.

pub mod approval;
pub mod audit;
pub mod bridge;
pub mod bundle;
pub mod events;
pub mod host;
pub mod launch;
pub mod policy;
pub mod prompts;
pub mod schema;
pub mod tools;
pub mod transport;
