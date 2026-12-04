//! In-app Model Context Protocol server (`docs/mcp-server-design.md`).
//!
//! Local AI assistants reach the app through a helper over a user-only
//! socket; tool code calls the same `Database` methods as the Tauri
//! commands. Only the policy and the native storage land here; the helper,
//! host, approval sheet, and tools come later.

pub mod policy;
