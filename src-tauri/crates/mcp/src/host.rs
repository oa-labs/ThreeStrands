//! MCP host listener and per-connection `rmcp` sessions
//! (`docs/mcp-server-design.md`).
//!
//! The host runs one `rmcp` server per accepted connection over a
//! user-only local socket. The listener is started only while
//! **Connected Assistants** is enabled; the settings toggle stops it
//! and drops live sessions. Each session records `clientInfo`, the
//! helper's one-line preamble, and a session id. The server serves the
//! tool families (`tools::*`) and the MCP prompts (`prompts`) through
//! the same `tool_definitions`/`dispatch` surface and the
//! `ToolContext` access-level gate.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};
use std::time::Duration;

use rmcp::{
    model::{
        CallToolRequestMethod, CallToolRequestParams, CallToolResponse, CallToolResult,
        ContentBlock, GetPromptRequestParams, GetPromptResponse, Implementation, JsonObject,
        ListPromptsResult, ListToolsResult, PaginatedRequestParams, ServerCapabilities,
        ServerConfig, Tool,
    },
    service::{RequestContext, RoleServer},
    ErrorData, ServerHandler,
};
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt};
use tokio::sync::Mutex as AsyncMutex;
use tokio_util::sync::CancellationToken;

use crate::db::mcp::{McpAccessLevel, McpClientDecision, McpSettings};
use crate::mcp::policy::allow_session;
use crate::mcp::transport::{self, SessionStream};

/// Sun_path limit checked against `mcp.sock`'s byte length (104 including
/// the NUL on macOS). Longer paths fall back away from `app_data_dir`.
const SUN_PATH_LIMIT: usize = 104;
/// Socket file name inside the data dir and the fallback dirs.
const SOCKET_NAME: &str = "mcp.sock";
/// Bound for one preamble line; longer lines are malformed. Enforced
/// while reading (see `read_preamble`), not after a whole line arrives.
const MAX_PREAMBLE_BYTES: usize = 8 * 1024;
/// How long the host waits for the preamble before closing the connection.
const PREAMBLE_TIMEOUT: Duration = Duration::from_secs(5);
/// How long the host waits for the MCP `initialize` handshake after a
/// valid preamble before closing the connection. The helper pipes the
/// client's bytes straight through, so a healthy client initializes
/// immediately; this only bounds a peer that never does.
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(5);
/// Bound for one CLI request line (`mode: "cli"`).
const CLI_MAX_REQUEST_BYTES: usize = 1024 * 1024;
/// How long the host waits for the single CLI request line.
const CLI_REQUEST_TIMEOUT: Duration = Duration::from_secs(10);
/// Bound for one events filter line (`mode: "events"`).
const EVENTS_FILTER_MAX_BYTES: usize = 16 * 1024;
/// How long the host waits for the events filter line.
const EVENTS_FILTER_TIMEOUT: Duration = Duration::from_secs(5);

/// One-line helper preamble, sent before any MCP bytes. The host
/// records it per session but never forwards it to `rmcp`. The
/// optional capability token authenticates a headless session; the
/// host verifies it and never stores the raw secret (see
/// `handle_connection_with_id`, which scrubs it before recording).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Preamble {
    pub protocol_version: String,
    pub helper_exe: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token: Option<String>,
    /// Session mode: absent or `"mcp"` is an `rmcp` session, `"cli"`
    /// a single-request NDJSON RPC, `"events"` an NDJSON event
    /// stream. Any other value is refused. The CLI and events modes
    /// additionally require a valid capability token (see
    /// `handle_cli_connection`/`handle_events_connection`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<String>,
}

impl Preamble {
    /// Validates client-supplied preamble content. Outside data never
    /// reaches `panic!`/`unwrap`: every bad shape is `None`.
    fn parse_line(line: &str) -> Option<Preamble> {
        let value: serde_json::Value = serde_json::from_str(line).ok()?;
        let object = value.as_object()?;
        let protocol_version = object.get("protocol_version")?.as_str()?;
        let helper_exe = object.get("helper_exe")?.as_str()?;
        if protocol_version.trim().is_empty() || helper_exe.trim().is_empty() {
            return None;
        }
        if protocol_version.len() > 64 || helper_exe.len() > 4096 {
            return None;
        }
        // A present token must be a bounded string; anything else
        // refuses the preamble cleanly instead of guessing.
        let token = match object.get("token") {
            None => None,
            Some(value) => Some(value.as_str()?.to_string()),
        };
        if let Some(token) = &token {
            if token.chars().count() > crate::mcp::policy::MAX_RAW_TOKEN_CHARS * 2 {
                return None;
            }
        }
        // A present mode must be a bounded string; the host refuses
        // unknown modes when dispatching, so only the shape is
        // checked here.
        let mode = match object.get("mode") {
            None => None,
            Some(value) => Some(value.as_str()?.to_string()),
        };
        if let Some(mode) = &mode {
            if mode.len() > 16 {
                return None;
            }
        }
        Some(Preamble {
            protocol_version: protocol_version.to_string(),
            helper_exe: helper_exe.to_string(),
            token,
            mode,
        })
    }
}

/// Everything a tool needs for one client session. Tool files build on
/// this: the same `Database`/`Correspondence` the Tauri commands use,
/// the account registry, the event sink, the settings the
/// Settings toggle keeps up to date, and the per-session client
/// identity and preamble. The client name and version start as
/// `"unknown"` and are filled in from `initialize` once known; tools
/// read them with `client_name.read()`.
#[derive(Clone)]
pub struct ToolContext {
    pub database: Arc<crate::db::Database>,
    pub correspondence: crate::correspondence::Correspondence,
    /// Shared OAuth app catalog the calendar tools resolve Google
    /// credentials through, like the calendar commands do.
    pub auth_config: crate::auth::AuthConfig,
    /// `Some` in the running app, so calendar writes invalidate
    /// recording's cached offers like UI writes; `None` in tests.
    pub recording: Option<Arc<crate::recording::runtime::RecordingRuntime>>,
    /// `None` only in tests that run without an event sink; production
    /// always sets `Some`. Tools that need to emit events require it.
    pub events: Option<Arc<dyn crate::runtime_events::AppEventSink>>,
    /// `Some` in the running app, so organize tools kick replicated sync
    /// exactly like UI writes; `None` in tests. Passed to
    /// [`crate::services::mutate_threads`], never `None` in production.
    pub replicated_sync: Option<crate::replicated_sync::ReplicatedSync>,
    pub settings: Arc<RwLock<McpSettings>>,
    pub client_name: Arc<RwLock<String>>,
    pub client_version: Arc<RwLock<String>>,
    pub session_id: String,
    /// Pending approvals shared by every session, for the client gate.
    pub approvals: Arc<crate::mcp::approval::ApprovalRegistry>,
    /// In-flight tool calls for this session, for `MAX_CONCURRENT_TOOL_CALLS`.
    /// `MAX_CONCURRENT_TOOL_CALLS` permits for this session. A permit is
    /// released when its call ends, including when the client cancels it.
    pub tool_call_permits: Arc<tokio::sync::Semaphore>,
    /// How this session authenticated: a live GUI approval
    /// (`Interactive`), a verified capability token (`Token`), or a
    /// token that did not verify (`InvalidToken`, fail closed).
    /// Defaults to `Interactive` so sessions built without a token
    /// preamble keep the existing approval flow.
    pub session_auth: Arc<RwLock<SessionAuth>>,
}

/// How one MCP session authenticated, from the preamble token.
/// `Interactive` sessions go through the per-session GUI approval;
/// `Token` sessions carry a verified grant and bypass that prompt
/// while still intersecting every live `McpSettings` bound;
/// `InvalidToken` sessions are refused fail-closed and never fall
/// back to a GUI prompt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionAuth {
    Interactive,
    Token(crate::db::mcp::VerifiedMcpToken),
    InvalidToken,
}

/// Whether an approval sheet can be answered right now. `None` (unit
/// tests without a sink) stays `true` so existing tests keep passing;
/// a headless `BroadcastEventSink` is `false`; the desktop
/// `TauriEventSink` is `true`.
pub fn allows_interactive_approvals(
    events: &Option<Arc<dyn crate::runtime_events::AppEventSink>>,
) -> bool {
    events
        .as_ref()
        .map_or(true, |sink| sink.supports_interactive_approvals())
}

/// Rank used for the access-level gate: `ReadOnly` first, then
/// `ReadOrganize`, then `ReadOrganizeSend`.
fn access_rank(level: McpAccessLevel) -> u8 {
    match level {
        McpAccessLevel::ReadOnly => 0,
        McpAccessLevel::ReadOrganize => 1,
        McpAccessLevel::ReadOrganizeSend => 2,
    }
}

/// The access level for a rank from [`access_rank`]; ranks above the
/// send level clamp to it.
fn access_level_for_rank(rank: u8) -> McpAccessLevel {
    match rank {
        0 => McpAccessLevel::ReadOnly,
        1 => McpAccessLevel::ReadOrganize,
        _ => McpAccessLevel::ReadOrganizeSend,
    }
}

/// Every account that can own a task for visibility purposes: the
/// mail addresses followed by the connected calendar addresses,
/// de-duplicated without regard to case and keeping the mail spelling
/// when both kinds share an address. Mirrors `taskOwnerAccounts` in
/// `src/taskAccounts.ts`.
pub fn task_owner_ids(mail: &[String], calendar_connected: &[String]) -> Vec<String> {
    let mut owners: Vec<String> = Vec::new();
    for email in mail.iter().chain(calendar_connected.iter()) {
        if email.trim().is_empty() {
            continue;
        }
        if owners.iter().any(|owner| owner.eq_ignore_ascii_case(email)) {
            continue;
        }
        owners.push(email.clone());
    }
    owners
}

/// The owners an assistant may see under the stored selection: every
/// owner when nothing is stored, otherwise only owners named in the
/// stored set, compared without regard to case.
pub fn filter_visible_task_owners(settings: &McpSettings, owners: &[String]) -> Vec<String> {
    match &settings.visible_accounts {
        None => owners.to_vec(),
        Some(visible) => owners
            .iter()
            .filter(|owner| {
                visible
                    .iter()
                    .any(|id| id.eq_ignore_ascii_case(owner.as_str()))
            })
            .cloned()
            .collect(),
    }
}

/// The canonical spelling of `written` among `owners`, matched without
/// regard to case. Task writes store this spelling so exact-match
/// checks such as the goal link keep working.
pub fn canonical_task_owner<'a>(owners: &'a [String], written: &str) -> Option<&'a str> {
    owners
        .iter()
        .find(|owner| owner.eq_ignore_ascii_case(written))
        .map(String::as_str)
}

impl ToolContext {
    /// The settings for this call. A poisoned lock reads as the defaults
    /// (off, with every account visible) rather than failing the call.
    pub fn settings_snapshot(&self) -> McpSettings {
        self.settings
            .read()
            .map(|guard| guard.clone())
            .unwrap_or_default()
    }

    /// How this session authenticated, with the poison fallback to
    /// `Interactive` (the pre-token behavior).
    pub fn session_auth_snapshot(&self) -> SessionAuth {
        self.session_auth
            .read()
            .map(|auth| auth.clone())
            .unwrap_or(SessionAuth::Interactive)
    }

    /// Whether this session authenticated with a device-local capability token.
    pub fn is_token_session(&self) -> bool {
        matches!(self.session_auth_snapshot(), SessionAuth::Token(_))
    }

    /// The client name for the audit row, with the same poison fallback.
    /// Token sessions record only the token label (`token:<label>`),
    /// never the secret or its hash; an unverified token records
    /// `token:invalid`.
    pub fn client_name_snapshot(&self) -> String {
        match self.session_auth_snapshot() {
            SessionAuth::Token(grant) => format!("token:{}", grant.label),
            SessionAuth::InvalidToken => "token:invalid".to_string(),
            SessionAuth::Interactive => self
                .client_name
                .read()
                .map(|name| name.clone())
                .unwrap_or_else(|_| "unknown".to_string()),
        }
    }

    /// Whether this session's access level permits `minimum`. Stage 1
    /// reading tools pass `ReadOnly` (every level allows them); later
    /// stages gate their tools at the level the design names. A token
    /// session's effective level is the intersection of the live
    /// settings, the token grant, and the `ReadOrganize` cap, so a
    /// token never grants send and a global lowering applies at once.
    /// An invalid token refuses everything.
    pub fn require_access(&self, minimum: McpAccessLevel) -> Result<(), String> {
        let settings_level = self.settings_snapshot().access_level;
        let auth = self.session_auth_snapshot();
        let current = match &auth {
            SessionAuth::InvalidToken => {
                return Err("invalid or revoked MCP token".to_string());
            }
            SessionAuth::Token(grant) => {
                let rank = access_rank(settings_level)
                    .min(access_rank(grant.access_level))
                    .min(access_rank(McpAccessLevel::ReadOrganize));
                access_level_for_rank(rank)
            }
            SessionAuth::Interactive => settings_level,
        };
        if access_rank(current) >= access_rank(minimum) {
            Ok(())
        } else if matches!(auth, SessionAuth::Token(_))
            && access_rank(settings_level) >= access_rank(minimum)
        {
            Err(format!(
                "this access token is capped at {level}, but this tool needs {minimum}",
                level = current.as_str(),
                minimum = minimum.as_str()
            ))
        } else {
            Err(format!(
                "this server is set to {level}, but this tool needs {minimum}",
                level = current.as_str(),
                minimum = minimum.as_str()
            ))
        }
    }

    /// The account ids this assistant may see, most recently from the
    /// account list and the stored selection.
    pub async fn visible_account_ids(&self) -> Vec<String> {
        let database = self.database.clone();
        let accounts = crate::run_database_task(move || database.list_accounts())
            .await
            .unwrap_or_default();
        let account_ids: Vec<String> = accounts.into_iter().map(|account| account.email).collect();
        let globally_visible: Vec<String> =
            crate::db::mcp::effective_visible_accounts(&self.settings_snapshot(), &account_ids)
                .into_iter()
                .collect();
        // A token narrows the globally visible list further; the
        // comparison is exact for mail accounts.
        match self.session_auth_snapshot() {
            SessionAuth::Token(grant) => match grant.visible_accounts {
                None => globally_visible,
                Some(allowed) => globally_visible
                    .into_iter()
                    .filter(|id| allowed.contains(id))
                    .collect(),
            },
            SessionAuth::Interactive | SessionAuth::InvalidToken => globally_visible,
        }
    }

    /// Whether one account is visible to this assistant.
    pub async fn is_account_visible(&self, account_id: &str) -> bool {
        self.visible_account_ids()
            .await
            .iter()
            .any(|id| id == account_id)
    }

    /// The task-owner accounts this assistant may see: every mail
    /// account plus every connected calendar account, de-duplicated
    /// without regard to case (keeping the mail spelling), filtered by
    /// the stored visibility selection. Unlike
    /// [`Self::visible_account_ids`] this includes calendar-only
    /// owners, and the stored selection is compared without regard to
    /// case. Mail tools keep using the mail-only list.
    pub async fn visible_task_owner_ids(&self) -> Vec<String> {
        let database = self.database.clone();
        let lists = crate::run_database_task(move || {
            let mail = database
                .list_accounts()?
                .into_iter()
                .map(|account| account.email)
                .collect::<Vec<String>>();
            let calendar = database
                .list_calendar_accounts()?
                .into_iter()
                .filter(|account| account.status == "connected")
                .map(|account| account.email)
                .collect::<Vec<String>>();
            Ok::<_, crate::db::DatabaseError>((mail, calendar))
        })
        .await
        .unwrap_or_default();
        let owners = task_owner_ids(&lists.0, &lists.1);
        let globally_visible = filter_visible_task_owners(&self.settings_snapshot(), &owners);
        // A token narrows the globally visible owners further; the
        // comparison ignores case, like the stored selection.
        match self.session_auth_snapshot() {
            SessionAuth::Token(grant) => match grant.visible_accounts {
                None => globally_visible,
                Some(allowed) => globally_visible
                    .into_iter()
                    .filter(|owner| {
                        allowed
                            .iter()
                            .any(|id| id.eq_ignore_ascii_case(owner.as_str()))
                    })
                    .collect(),
            },
            SessionAuth::Interactive | SessionAuth::InvalidToken => globally_visible,
        }
    }

    /// Whether one task-owner account is visible to this assistant,
    /// without regard to case.
    pub async fn is_task_owner_visible(&self, account_id: &str) -> bool {
        canonical_task_owner(&self.visible_task_owner_ids().await, account_id).is_some()
    }

    pub(crate) fn for_session(base: &BaseContext, session_id: String) -> Self {
        Self {
            database: base.database.clone(),
            correspondence: base.correspondence.clone(),
            auth_config: base.auth_config.clone(),
            recording: base.recording.clone(),
            events: base.events.clone(),
            replicated_sync: base.replicated_sync.clone(),
            settings: base.settings.clone(),
            client_name: Arc::new(RwLock::new("unknown".to_string())),
            client_version: Arc::new(RwLock::new("unknown".to_string())),
            session_id,
            approvals: base.approvals.clone(),
            tool_call_permits: Arc::new(tokio::sync::Semaphore::new(
                crate::mcp::policy::MAX_CONCURRENT_TOOL_CALLS,
            )),
            session_auth: Arc::new(RwLock::new(SessionAuth::Interactive)),
        }
    }

    pub(crate) fn for_token_session(
        base: &BaseContext,
        session_id: String,
        grant: crate::db::mcp::VerifiedMcpToken,
        client_name: String,
        client_version: String,
    ) -> Self {
        let context = Self::for_session(base, session_id);
        if let Ok(mut name) = context.client_name.write() {
            *name = client_name;
        }
        if let Ok(mut version) = context.client_version.write() {
            *version = client_version;
        }
        if let Ok(mut auth) = context.session_auth.write() {
            *auth = SessionAuth::Token(grant);
        }
        context
    }
}

/// Host-wide handles shared by every session before a client is known.
/// `settings` is the shared copy the Settings toggle keeps in sync,
/// so a change reaches new and existing sessions without a restart.
#[derive(Clone)]
pub struct BaseContext {
    pub database: Arc<crate::db::Database>,
    pub correspondence: crate::correspondence::Correspondence,
    /// Shared OAuth app catalog for the calendar tools; adopted into
    /// each session's `ToolContext` like the other handles.
    pub auth_config: crate::auth::AuthConfig,
    /// The recording runtime calendar writes invalidate; `None` in
    /// tests that run without a Tauri app.
    pub recording: Option<Arc<crate::recording::runtime::RecordingRuntime>>,
    pub events: Option<Arc<dyn crate::runtime_events::AppEventSink>>,
    /// The replicated-sync engine the running app owns; `None` in tests.
    /// Copied into each session's `ToolContext`.
    pub replicated_sync: Option<crate::replicated_sync::ReplicatedSync>,
    pub settings: Arc<RwLock<McpSettings>>,
    /// Pending approvals shared by every session. `McpHostSlot` owns
    /// the live registry and adopts it into the base on `set_enabled`,
    /// so callers may pass a placeholder here.
    pub approvals: Arc<crate::mcp::approval::ApprovalRegistry>,
}

/// Returns the data directory the host uses for `mcp.sock`.
///
/// Respects `THREESTRANDS_DATA_DIR` so tests can point the host and
/// the helper at a temp dir without a Tauri app. Otherwise mirrors
/// Tauri's `app_data_dir` (`dirs::data_dir` joined with the bundle
/// identifier `app.threestrands.mail`).
pub fn default_data_dir() -> PathBuf {
    threestrands_core::profiles::default_base_data_dir()
}

fn fallback_dir() -> PathBuf {
    if let Ok(xdg) = std::env::var("XDG_RUNTIME_DIR") {
        if !xdg.is_empty() {
            return PathBuf::from(xdg);
        }
    }
    // `UID` is not exported in most environments; the real uid is.
    #[cfg(unix)]
    let uid = unsafe { libc::getuid() }.to_string();
    #[cfg(not(unix))]
    let uid = String::new();
    PathBuf::from(format!("/tmp/threestrands-{uid}"))
}

/// True when `socket_path` lives in the fallback directory rather
/// than the app data directory.
fn socket_path_is_fallback(socket_path: &Path) -> bool {
    socket_path.parent() == Some(fallback_dir().as_path())
}

/// Validates (or creates) the fallback directory. An existing
/// directory is refused unless it is owned by the current uid and is
/// not accessible to group or other. A missing one is created `0700`.
#[cfg(unix)]
fn check_fallback_dir(dir: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};

    if dir.exists() {
        let metadata = std::fs::metadata(dir)?;
        if metadata.permissions().mode() & 0o077 != 0 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                "fallback directory is group or other accessible",
            ));
        }
        // SAFETY: `getuid` always succeeds.
        if metadata.uid() != unsafe { libc::getuid() } {
            return Err(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                "fallback directory is owned by another user",
            ));
        }
        return Ok(());
    }
    std::os::unix::fs::DirBuilderExt::mode(&mut std::fs::DirBuilder::new(), 0o700)
        .recursive(true)
        .create(dir)
}

/// Validates (or creates) the fallback directory for the socket.
#[cfg(unix)]
fn ensure_fallback_dir() -> std::io::Result<()> {
    check_fallback_dir(&fallback_dir())
}

/// Resolves the socket path for a data dir, honouring the `sun_path`
/// limit. The fallback still lives under `XDG_RUNTIME_DIR` or
/// `/tmp/threestrands-<uid>/` and is created `0700`.
pub fn socket_path_from_data_dir(data_dir: &Path) -> PathBuf {
    let primary = data_dir.join(SOCKET_NAME);
    #[cfg(unix)]
    {
        // `sun_path` is a byte length, not a char count.
        if primary.as_os_str().as_encoded_bytes().len() <= SUN_PATH_LIMIT.saturating_sub(1) {
            return primary;
        }
    }
    // Too long (or non-unix): fallback. The fallback is deliberately
    // short; its own length is not checked because the dir itself is
    // short (`/tmp/...` or `$XDG_RUNTIME_DIR`).
    let dir = fallback_dir();
    dir.join(SOCKET_NAME)
}

/// Socket path the helper uses without ever starting Tauri.
pub fn resolve_socket_path() -> PathBuf {
    socket_path_from_data_dir(&default_data_dir())
}

fn ensure_parent_dir(socket_path: &Path) -> std::io::Result<()> {
    if let Some(parent) = socket_path.parent() {
        std::fs::create_dir_all(parent)?;
        let _ = crate::restrict_dir_to_owner(parent);
    }
    Ok(())
}

/// One live session's slot in the host's active-session count. Created
/// at accept, dropped when the session task ends for any reason —
/// normal completion, handshake failure, or abort from shutdown /
/// disconnect — so the count the `MAX_CONCURRENT_SESSIONS` gate reads
/// can never leak upward.
struct ActiveSessionGuard {
    active: Arc<std::sync::atomic::AtomicUsize>,
}

impl ActiveSessionGuard {
    fn new(active: Arc<std::sync::atomic::AtomicUsize>) -> Self {
        active.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Self { active }
    }
}

impl Drop for ActiveSessionGuard {
    fn drop(&mut self) {
        self.active
            .fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
    }
}

/// Live host handle. Dropping it (or calling `shutdown`) closes the
/// listener and drops all sessions.
pub struct McpHost {
    /// The `mcp.sock` path on unix; `None` on Windows (a named pipe).
    unix_path: Option<PathBuf>,
    shutdown: CancellationToken,
    /// Live session tasks keyed by session id. Shutdown aborts them,
    /// which drops their running service and closes each client
    /// connection. The session future itself only awaits the rmcp
    /// service.
    session_tasks: Arc<std::sync::Mutex<HashMap<String, tokio::task::JoinHandle<()>>>>,
    task: Option<tokio::task::JoinHandle<()>>,
    sessions: Arc<AsyncMutex<HashMap<String, SessionInfo>>>,
    active_sessions: Arc<std::sync::atomic::AtomicUsize>,
    /// Shared registry, so disconnect and shutdown can forget each
    /// ended session's approval.
    approvals: Arc<crate::mcp::approval::ApprovalRegistry>,
}

#[derive(Debug, Clone)]
struct SessionInfo {
    _preamble: Preamble,
    _client_name: String,
    /// The verified token's id for a token session, so revocation
    /// can drop it. The raw token is never stored here.
    token_id: Option<String>,
}

impl McpHost {
    /// Starts the host listener for a data directory.
    ///
    /// On unix, removes a stale `mcp.sock` first and creates the new
    /// one `0600`. On Windows, binds the user-only named pipe.
    /// Returns `Err` only when the listener cannot be created; the
    /// caller logs it without failing app startup.
    pub fn start(data_dir: PathBuf, base: BaseContext) -> std::io::Result<Self> {
        #[cfg(unix)]
        {
            let socket_path = socket_path_from_data_dir(&data_dir);
            if socket_path_is_fallback(&socket_path) {
                ensure_fallback_dir()?;
            }
            Self::start_at(socket_path, base)
        }
        #[cfg(windows)]
        {
            let listener = transport::Listener::bind_for_data_dir(&data_dir)?;
            Ok(Self::spawn(listener, base, None, HANDSHAKE_TIMEOUT))
        }
    }

    /// Starts at an explicit socket path. Tests use a temp dir here.
    #[cfg(unix)]
    pub fn start_at(socket_path: PathBuf, base: BaseContext) -> std::io::Result<Self> {
        Self::start_at_inner(socket_path, base, HANDSHAKE_TIMEOUT)
    }

    #[cfg(all(test, unix))]
    fn start_at_with_handshake_timeout(
        socket_path: PathBuf,
        base: BaseContext,
        handshake_timeout: Duration,
    ) -> std::io::Result<Self> {
        Self::start_at_inner(socket_path, base, handshake_timeout)
    }

    #[cfg(unix)]
    fn start_at_inner(
        socket_path: PathBuf,
        base: BaseContext,
        handshake_timeout: Duration,
    ) -> std::io::Result<Self> {
        ensure_parent_dir(&socket_path)?;
        // Stale socket: an existing file is only stale when nothing
        // accepts connections on it. A connectable socket means a
        // live host is listening; removing it would steal the name.
        if socket_path.exists() {
            match std::os::unix::net::UnixStream::connect(&socket_path) {
                Ok(_) => {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::AddrInUse,
                        "mcp socket is already in use by a running host",
                    ));
                }
                Err(_) => {
                    let _ = std::fs::remove_file(&socket_path);
                }
            }
        }
        let listener = transport::Listener::bind(&socket_path)?;
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&socket_path, std::fs::Permissions::from_mode(0o600));
        }
        Ok(Self::spawn(
            listener,
            base,
            Some(socket_path),
            handshake_timeout,
        ))
    }

    fn spawn(
        listener: transport::Listener,
        base: BaseContext,
        unix_path: Option<PathBuf>,
        handshake_timeout: Duration,
    ) -> Self {
        let sessions = Arc::new(AsyncMutex::new(HashMap::new()));
        let active_sessions = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let shutdown = CancellationToken::new();
        let session_tasks: Arc<std::sync::Mutex<HashMap<String, tokio::task::JoinHandle<()>>>> =
            Arc::new(std::sync::Mutex::new(HashMap::new()));

        let approvals = base.approvals.clone();
        let sessions_clone = sessions.clone();
        let active_clone = active_sessions.clone();
        let shutdown_clone = shutdown.clone();
        let session_tasks_clone = session_tasks.clone();
        let unix_path_task = unix_path.clone();

        let task = Some(tokio::spawn(async move {
            let mut listener = listener;
            let base = Arc::new(base);
            loop {
                tokio::select! {
                    _ = shutdown_clone.cancelled() => break,
                    accepted = listener.accept() => {
                        match accepted {
                            Ok(stream) => {
                                if !allow_session(active_clone.load(std::sync::atomic::Ordering::SeqCst)) {
                                    drop(stream);
                                    continue;
                                }
                                // The guard owns the count: its `Drop`
                                // runs on normal completion and on abort
                                // (shutdown / disconnect), so an aborted
                                // session never leaks its slot.
                                let active_guard =
                                    ActiveSessionGuard::new(active_clone.clone());
                                let sessions_task = sessions_clone.clone();
                                let base_task = base.clone();
                                // We need a session id before the task runs so the
                                // handle can be keyed by it for `disconnect_client`.
                                // `handle_connection` generates its own id internally,
                                // so we pre-generate one and pass it through.
                                let session_id = uuid::Uuid::new_v4().to_string();
                                let session_id_task = session_id.clone();
                                let handle = tokio::spawn(async move {
                                    let _active_guard = active_guard;
                                    handle_connection_with_id(
                                        stream,
                                        base_task,
                                        sessions_task,
                                        session_id_task,
                                        handshake_timeout,
                                    )
                                    .await;
                                });
                                // Track live sessions so shutdown and disconnect
                                // can drop them (closing their sockets); finished
                                // handles are pruned here.
                                if let Ok(mut tasks) = session_tasks_clone.lock() {
                                    tasks.retain(|_, handle| !handle.is_finished());
                                    tasks.insert(session_id, handle);
                                } else {
                                    handle.abort();
                                }
                            }
                            Err(error) => {
                                if shutdown_clone.is_cancelled() { break; }
                                // A transient accept failure must not kill the loop.
                                log::warn!(target: "mcp", "accept failed: {error}");
                                tokio::time::sleep(Duration::from_millis(50)).await;
                            }
                        }
                    }
                }
            }
            // Listener dropped; remove the socket file.
            if let Some(path) = unix_path_task {
                let _ = std::fs::remove_file(&path);
            }
        }));

        Self {
            unix_path,
            shutdown,
            session_tasks,
            task,
            sessions,
            active_sessions,
            approvals,
        }
    }

    /// Number of live sessions, for the `MAX_CONCURRENT_SESSIONS` bound.
    pub fn active_session_count(&self) -> usize {
        self.active_sessions
            .load(std::sync::atomic::Ordering::SeqCst)
    }

    /// Closes every live session for `client_name`, returning how many
    /// were closed. Used by Settings → Connected Assistants' Disconnect.
    /// Aborting a session task drops its running service, which closes
    /// the client connection.
    pub async fn disconnect_client(&self, client_name: &str) -> usize {
        let target_ids: Vec<String> = {
            let guard = self.sessions.lock().await;
            guard
                .iter()
                .filter(|(_, info)| info._client_name == client_name)
                .map(|(id, _)| id.clone())
                .collect()
        };
        if target_ids.is_empty() {
            return 0;
        }
        let mut closed = 0;
        if let Ok(tasks) = self.session_tasks.lock() {
            // `tasks` is a `MutexGuard`; iterate by key.
            let mut tasks = tasks;
            for id in &target_ids {
                if let Some(task) = tasks.remove(id) {
                    task.abort();
                    closed += 1;
                }
            }
        }
        if closed > 0 {
            let mut guard = self.sessions.lock().await;
            for id in &target_ids {
                guard.remove(id);
            }
        }
        // The approval died with the connection: a reconnect arrives
        // under a new session id and is asked again either way.
        for id in &target_ids {
            self.approvals.forget_session(id);
        }
        closed
    }

    /// Closes every live session authenticated with token
    /// `token_id`, returning how many were closed. Used when a token
    /// is revoked: aborting the session task drops its running
    /// service, which closes the client connection at once.
    pub async fn disconnect_token(&self, token_id: &str) -> usize {
        let target_ids: Vec<String> = {
            let guard = self.sessions.lock().await;
            guard
                .iter()
                .filter(|(_, info)| info.token_id.as_deref() == Some(token_id))
                .map(|(id, _)| id.clone())
                .collect()
        };
        if target_ids.is_empty() {
            return 0;
        }
        let mut closed = 0;
        if let Ok(mut tasks) = self.session_tasks.lock() {
            for id in &target_ids {
                if let Some(task) = tasks.remove(id) {
                    task.abort();
                    closed += 1;
                }
            }
        }
        {
            let mut guard = self.sessions.lock().await;
            for id in &target_ids {
                guard.remove(id);
            }
        }
        for id in &target_ids {
            self.approvals.forget_session(id);
        }
        closed
    }

    /// Closes the listener and drops every live session so the
    /// client sees each connection end. Aborting a session task
    /// drops its running service, whose drop guard cancels the
    /// transport. This is the settings-toggle stop path.
    pub async fn shutdown(mut self) {
        self.shutdown.cancel();
        if let Ok(tasks) = self.session_tasks.lock() {
            for (id, task) in tasks.iter() {
                self.approvals.forget_session(id);
                task.abort();
            }
        }
        if let Some(task) = self.task.take() {
            let _ = tokio::time::timeout(Duration::from_secs(2), task).await;
        }
        let sessions = self.sessions.clone();
        let mut guard = sessions.lock().await;
        guard.clear();
    }
}

impl Drop for McpHost {
    fn drop(&mut self) {
        self.shutdown.cancel();
        if let Ok(tasks) = self.session_tasks.lock() {
            for (id, task) in tasks.iter() {
                self.approvals.forget_session(id);
                task.abort();
            }
        }
        if let Some(task) = self.task.take() {
            task.abort();
        }
        #[cfg(unix)]
        if let Some(path) = &self.unix_path {
            let _ = std::fs::remove_file(path);
        }
    }
}

/// Settings-toggle handle for the host. The Settings pane (bead .5)
/// starts and stops the listener through this without managing the
/// `McpHost` value itself.
pub struct McpHostSlot {
    inner: AsyncMutex<Option<McpHost>>,
    http: AsyncMutex<Option<crate::http::McpHttpServer>>,
    data_dir: PathBuf,
    settings: Arc<RwLock<McpSettings>>,
    approvals: Arc<crate::mcp::approval::ApprovalRegistry>,
}

impl McpHostSlot {
    pub fn new(data_dir: PathBuf, settings: McpSettings) -> Self {
        Self {
            inner: AsyncMutex::new(None),
            http: AsyncMutex::new(None),
            data_dir,
            settings: Arc::new(RwLock::new(settings)),
            approvals: Arc::new(crate::mcp::approval::ApprovalRegistry::new()),
        }
    }

    fn adopt_settings(&self, base: &mut BaseContext) -> std::io::Result<()> {
        // Keep the shared copy in sync with what the caller holds,
        // then hand the shared copy to the host so later
        // `update_settings` calls reach new and existing sessions.
        let incoming = base
            .settings
            .read()
            .map(|guard| guard.clone())
            .map_err(|_| {
                std::io::Error::new(std::io::ErrorKind::Other, "settings lock poisoned")
            })?;
        {
            let mut shared = self.settings.write().map_err(|_| {
                std::io::Error::new(std::io::ErrorKind::Other, "settings lock poisoned")
            })?;
            *shared = incoming;
        }
        base.settings = self.settings.clone();
        // The slot owns the live registry, so sessions and the Tauri
        // commands share one pending set whatever the caller passed.
        base.approvals = self.approvals.clone();
        Ok(())
    }

    /// Starts the listener when `enabled`, or shuts it down (closing
    /// live sessions) when not. Idempotent in both directions.
    pub async fn set_enabled(&self, enabled: bool, mut base: BaseContext) -> std::io::Result<()> {
        self.adopt_settings(&mut base)?;
        let (http_enabled, http_port) = self
            .settings
            .read()
            .map(|guard| (guard.http_enabled, guard.http_port))
            .unwrap_or((false, crate::db::mcp::DEFAULT_MCP_HTTP_PORT));
        let mut guard = self.inner.lock().await;
        if enabled {
            if guard.is_none() {
                *guard = Some(McpHost::start(self.data_dir.clone(), base.clone())?);
            }
            drop(guard);
            if http_enabled {
                let bind = std::net::SocketAddr::from(([127, 0, 0, 1], http_port));
                if let Err(error) = self.sync_http_listener_inner(Some(bind), base).await {
                    log::warn!(target: "mcp", "could not start HTTP MCP listener on {bind}: {error}");
                }
            }
        } else {
            if let Some(host) = guard.take() {
                host.shutdown().await;
            }
            drop(guard);
            let mut http_guard = self.http.lock().await;
            if let Some(server) = http_guard.take() {
                server.shutdown().await;
            }
        }
        Ok(())
    }

    async fn sync_http_listener_inner(
        &self,
        bind_addr: Option<std::net::SocketAddr>,
        base: BaseContext,
    ) -> std::io::Result<Option<std::net::SocketAddr>> {
        let mut http_guard = self.http.lock().await;
        match bind_addr {
            None => {
                if let Some(server) = http_guard.take() {
                    server.shutdown().await;
                }
                Ok(None)
            }
            Some(addr) => {
                if let Some(existing) = http_guard.as_ref() {
                    if existing.bound_addr() == addr {
                        return Ok(Some(addr));
                    }
                }
                if let Some(existing) = http_guard.take() {
                    existing.shutdown().await;
                }
                let server = crate::http::McpHttpServer::start(addr, base).await?;
                let bound = server.bound_addr();
                *http_guard = Some(server);
                Ok(Some(bound))
            }
        }
    }

    /// Reconciles the optional loopback Streamable HTTP listener.
    pub async fn sync_http_listener(
        &self,
        bind_addr: Option<std::net::SocketAddr>,
        mut base: BaseContext,
    ) -> std::io::Result<Option<std::net::SocketAddr>> {
        self.adopt_settings(&mut base)?;
        self.sync_http_listener_inner(bind_addr, base).await
    }

    /// Active Streamable HTTP endpoint URL, if running.
    pub async fn http_endpoint_url(&self) -> Option<String> {
        let guard = self.http.lock().await;
        guard.as_ref().map(|server| server.endpoint_url())
    }

    /// Replaces the shared settings so later changes reach new and
    /// existing sessions without a restart.
    pub fn update_settings(&self, settings: McpSettings) {
        match self.settings.write() {
            Ok(mut shared) => *shared = settings,
            Err(poisoned) => *poisoned.into_inner() = settings,
        }
    }

    /// Closes every live session for `client_name`. Returns how many
    /// were closed. No-op when the listener is off.
    pub async fn disconnect_client(&self, client_name: &str) -> usize {
        let guard = self.inner.lock().await;
        match guard.as_ref() {
            Some(host) => host.disconnect_client(client_name).await,
            None => 0,
        }
    }

    /// Closes every live session authenticated with token
    /// `token_id`. Returns how many were closed. No-op when the
    /// listener is off. Mirrors [`Self::disconnect_client`].
    #[allow(dead_code)]
    pub async fn disconnect_token(&self, token_id: &str) -> usize {
        let socket_closed = {
            let guard = self.inner.lock().await;
            match guard.as_ref() {
                Some(host) => host.disconnect_token(token_id).await,
                None => 0,
            }
        };
        let http_closed = {
            let guard = self.http.lock().await;
            match guard.as_ref() {
                Some(server) => server.disconnect_token(token_id).await,
                None => 0,
            }
        };
        socket_closed + http_closed
    }

    /// Number of live sessions, or 0 when the listener is off.
    pub async fn active_session_count(&self) -> usize {
        let socket_count = {
            let guard = self.inner.lock().await;
            match guard.as_ref() {
                Some(host) => host.active_session_count(),
                None => 0,
            }
        };
        let http_count = {
            let guard = self.http.lock().await;
            match guard.as_ref() {
                Some(server) => server.active_session_count().await,
                None => 0,
            }
        };
        socket_count + http_count
    }

    /// Pending approvals for the frontend drain, oldest first.
    pub fn pending_approvals(&self) -> Vec<crate::mcp::approval::ApprovalRequest> {
        self.approvals.pending()
    }

    /// Takes the approval out of the pending set without answering its
    /// waiters, so the caller can carry out the decision first.
    pub fn take_approval(&self, id: &str) -> Option<crate::mcp::approval::TakenApproval> {
        self.approvals.take(id)
    }

    /// The shared approval registry, for recording send outcomes.
    pub fn approvals(&self) -> &crate::mcp::approval::ApprovalRegistry {
        &self.approvals
    }
}

async fn read_preamble(
    reader: &mut tokio::io::BufReader<tokio::io::ReadHalf<SessionStream>>,
) -> Result<Preamble, ()> {
    // Accumulate at most MAX_PREAMBLE_BYTES while watching for the line
    // ending, so a peer that never sends `\n` cannot grow the buffer
    // without bound: the cap is enforced as bytes arrive, not after a
    // whole line has been read. Bytes past the preamble stay in the
    // reader for the MCP transport. One timeout bounds the whole read.
    let read = tokio::time::timeout(PREAMBLE_TIMEOUT, async {
        let mut buf: Vec<u8> = Vec::new();
        loop {
            let available = reader.fill_buf().await.map_err(|_| ())?;
            if available.is_empty() {
                break; // EOF: parse whatever arrived (or refuse empty).
            }
            match available.iter().position(|byte| *byte == b'\n') {
                Some(end) => {
                    let take = end + 1;
                    if buf.len() + take > MAX_PREAMBLE_BYTES {
                        return Err(());
                    }
                    buf.extend_from_slice(&available[..take]);
                    reader.consume(take);
                    break;
                }
                None => {
                    if buf.len() + available.len() > MAX_PREAMBLE_BYTES {
                        return Err(());
                    }
                    let len = available.len();
                    buf.extend_from_slice(available);
                    reader.consume(len);
                }
            }
        }
        Ok::<Vec<u8>, ()>(buf)
    })
    .await;
    let mut buf = match read {
        Ok(Ok(buf)) => buf,
        _ => return Err(()),
    };
    if buf.is_empty() {
        return Err(());
    }
    if buf.last() == Some(&b'\n') {
        buf.pop();
        if buf.last() == Some(&b'\r') {
            buf.pop();
        }
    }
    let text = std::str::from_utf8(&buf).map_err(|_| ())?;
    Preamble::parse_line(text.trim()).ok_or(())
}

fn set_session_auth(context: &ToolContext, auth: SessionAuth) {
    match context.session_auth.write() {
        Ok(mut guard) => *guard = auth,
        Err(poisoned) => *poisoned.into_inner() = auth,
    }
}

fn set_identity_slot(slot: &RwLock<String>, value: String) {
    match slot.write() {
        Ok(mut guard) => *guard = value,
        Err(poisoned) => *poisoned.into_inner() = value,
    }
}

async fn handle_connection_with_id(
    stream: SessionStream,
    base: Arc<BaseContext>,
    sessions: Arc<AsyncMutex<HashMap<String, SessionInfo>>>,
    session_id: String,
    handshake_timeout: Duration,
) {
    // If the setting was turned off after the host started, refuse
    // before doing anything else.
    let enabled = base
        .settings
        .read()
        .map(|guard| guard.enabled)
        .unwrap_or(false);
    if !enabled {
        drop(stream);
        return;
    }
    let (read_half, write_half) = tokio::io::split(stream);
    let mut reader = tokio::io::BufReader::new(read_half);
    let mut preamble = match read_preamble(&mut reader).await {
        Ok(p) => p,
        Err(()) => return, // malformed preamble: refused without panic
    };
    let placeholder = ToolContext::for_session(&base, session_id.clone());
    // Mode dispatch: `cli` and `events` are single-purpose NDJSON
    // sessions with their own fail-closed token check (never a GUI
    // prompt); anything unrecognized is refused without a panic.
    let mode = preamble.mode.clone();
    match mode.as_deref() {
        None | Some("mcp") => {}
        Some("cli") => {
            handle_cli_connection(
                reader,
                write_half,
                base,
                sessions,
                session_id,
                placeholder,
                preamble,
            )
            .await;
            return;
        }
        Some("events") => {
            handle_events_connection(
                reader,
                write_half,
                base,
                sessions,
                session_id,
                placeholder,
                preamble,
            )
            .await;
            return;
        }
        Some(_) => return,
    }
    // A preamble token authenticates this session headlessly. Consume
    // `preamble.token` immediately so the raw secret drops after this
    // check and never stays alive in the session future across
    // `running.waiting().await`. A token that does not verify —
    // unknown, revoked, malformed, or a failed check — fails closed:
    // every tool call refuses and no GUI prompt is ever offered as a
    // fallback.
    let mut token_id: Option<String> = None;
    if let Some(raw_token) = preamble.token.take() {
        let database = base.database.clone();
        match crate::run_database_task(move || database.verify_mcp_token(&raw_token)).await {
            Ok(Some(verified)) => {
                token_id = Some(verified.id.clone());
                set_session_auth(&placeholder, SessionAuth::Token(verified));
            }
            Ok(None) | Err(_) => {
                set_session_auth(&placeholder, SessionAuth::InvalidToken);
            }
        }
    }
    // Register the session (including `token_id`) before awaiting the
    // handshake so a concurrent revocation/`disconnect_token` cannot
    // miss an already-verified session in the window before
    // `initialize` completes.
    {
        let mut guard = sessions.lock().await;
        guard.insert(
            session_id.clone(),
            SessionInfo {
                _preamble: preamble,
                _client_name: "unknown".to_string(),
                token_id,
            },
        );
    }
    let client_name_slot = placeholder.client_name.clone();
    let client_version_slot = placeholder.client_version.clone();
    let server = McpPingServer {
        context: placeholder,
    };

    // `reader` already holds any pipelined MCP bytes; the transport
    // reads from it verbatim.
    let transport = rmcp::transport::async_rw::AsyncRwTransport::new(reader, write_half);
    // `serve_server` performs the `initialize` handshake internally.
    // Bound it: a client that sends a valid preamble and then never
    // sends `initialize` must not hold the session (and its slot in
    // the active count) forever. On timeout the future is dropped,
    // which drops the transport and closes the connection.
    let mut running = match tokio::time::timeout(
        handshake_timeout,
        rmcp::serve_server(server, transport),
    )
    .await
    {
        Ok(Ok(r)) => r,
        Ok(Err(error)) => {
            log::debug!(target: "mcp", "session {session_id} ended during init: {error}");
            let mut guard = sessions.lock().await;
            guard.remove(&session_id);
            return;
        }
        Err(_elapsed) => {
            log::debug!(target: "mcp", "session {session_id} handshake timed out");
            let mut guard = sessions.lock().await;
            guard.remove(&session_id);
            return;
        }
    };
    // Record what the client told us; the request context already
    // validated the name, but re-check with policy without panicking.
    let peer_info = running.peer().peer_info();
    let (client_name, client_version): (String, String) = match peer_info {
        Some(info) => (
            info.client_info.name.clone(),
            info.client_info.version.clone(),
        ),
        None => ("unknown".to_string(), "0".to_string()),
    };
    // A name the Settings list cannot show ends the session.
    if crate::mcp::policy::check_client_name(&client_name).is_err() {
        let _ = running.close().await;
        let mut guard = sessions.lock().await;
        guard.remove(&session_id);
        return;
    }
    set_identity_slot(&client_name_slot, client_name.clone());
    set_identity_slot(&client_version_slot, client_version);
    // Best-effort bookkeeping so Settings can list the client; never
    // blocks or fails the session.
    {
        let database = base.database.clone();
        let seen_name = client_name.clone();
        let _ = crate::run_database_task(move || database.record_mcp_client_seen(&seen_name)).await;
    }
    {
        let mut guard = sessions.lock().await;
        if let Some(info) = guard.get_mut(&session_id) {
            info._client_name = client_name;
        }
    }
    // The session lives until the client closes it or the host
    // is shut down; shutdown drops this task from the host side,
    // which drops the running service and closes the connection.
    let _ = running.waiting().await;
    base.approvals.forget_session(&session_id);
    let mut guard = sessions.lock().await;
    guard.remove(&session_id);
}

type SessionReader = tokio::io::BufReader<tokio::io::ReadHalf<SessionStream>>;
type SessionWriter = tokio::io::WriteHalf<SessionStream>;

/// Reads one bounded NDJSON line from a session reader: at most
/// `max_bytes` (enforced as bytes arrive, like the preamble) within
/// `timeout`. `None` on timeout, oversize, EOF with nothing read,
/// or invalid UTF-8 — outside data never panics.
async fn read_bounded_line(
    reader: &mut SessionReader,
    max_bytes: usize,
    timeout: Duration,
) -> Option<String> {
    let read = tokio::time::timeout(timeout, async {
        let mut buf: Vec<u8> = Vec::new();
        loop {
            let available = reader.fill_buf().await.map_err(|_| ())?;
            if available.is_empty() {
                break;
            }
            match available.iter().position(|byte| *byte == b'\n') {
                Some(end) => {
                    let take = end + 1;
                    if buf.len() + take > max_bytes {
                        return Err(());
                    }
                    buf.extend_from_slice(&available[..take]);
                    reader.consume(take);
                    break;
                }
                None => {
                    if buf.len() + available.len() > max_bytes {
                        return Err(());
                    }
                    let len = available.len();
                    buf.extend_from_slice(available);
                    reader.consume(len);
                }
            }
        }
        Ok::<Vec<u8>, ()>(buf)
    })
    .await;
    let mut buf = match read {
        Ok(Ok(buf)) => buf,
        _ => return None,
    };
    if buf.is_empty() {
        return None;
    }
    if buf.last() == Some(&b'\n') {
        buf.pop();
        if buf.last() == Some(&b'\r') {
            buf.pop();
        }
    }
    std::str::from_utf8(&buf).ok().map(str::to_string)
}

/// Writes one JSON value as a single NDJSON line and flushes.
async fn write_json_line(
    writer: &mut SessionWriter,
    value: &serde_json::Value,
) -> std::io::Result<()> {
    let mut line = serde_json::to_string(value)
        .map_err(|error| std::io::Error::new(std::io::ErrorKind::InvalidData, error))?;
    line.push('\n');
    writer.write_all(line.as_bytes()).await?;
    writer.flush().await
}

fn error_line(code: &str, message: &str) -> serde_json::Value {
    serde_json::json!({ "ok": false, "code": code, "error": message })
}

/// Verifies the preamble's capability token for a `cli`/`events`
/// session and stamps the session context. Both modes fail closed:
/// an absent, invalid, or revoked token is `Err` and the caller
/// answers `unauthorized` and closes — never a GUI prompt, never an
/// `Interactive` fallback.
async fn verify_token_session(
    base: &BaseContext,
    context: &ToolContext,
    preamble: &mut Preamble,
) -> Result<crate::db::mcp::VerifiedMcpToken, ()> {
    let Some(raw_token) = preamble.token.take() else {
        set_session_auth(context, SessionAuth::InvalidToken);
        return Err(());
    };
    let database = base.database.clone();
    match crate::run_database_task(move || database.verify_mcp_token(&raw_token)).await {
        Ok(Some(grant)) => {
            set_session_auth(context, SessionAuth::Token(grant.clone()));
            Ok(grant)
        }
        _ => {
            set_session_auth(context, SessionAuth::InvalidToken);
            Err(())
        }
    }
}

/// Registers a token session so revocation (`disconnect_token`) and
/// shutdown terminate it immediately, exactly like an MCP session.
async fn register_token_session(
    sessions: &Arc<AsyncMutex<HashMap<String, SessionInfo>>>,
    session_id: &str,
    preamble: Preamble,
    grant: &crate::db::mcp::VerifiedMcpToken,
) {
    let mut guard = sessions.lock().await;
    guard.insert(
        session_id.to_string(),
        SessionInfo {
            _preamble: preamble,
            _client_name: format!("token:{}", grant.label),
            token_id: Some(grant.id.clone()),
        },
    );
}

async fn forget_host_session(
    base: &BaseContext,
    sessions: &Arc<AsyncMutex<HashMap<String, SessionInfo>>>,
    session_id: &str,
) {
    base.approvals.forget_session(session_id);
    let mut guard = sessions.lock().await;
    guard.remove(session_id);
}

/// The access level a token session effectively has: live settings
/// intersected with the grant and the `read_organize` cap, as
/// `require_access` computes it.
fn effective_access_level(context: &ToolContext) -> McpAccessLevel {
    let settings_level = context.settings_snapshot().access_level;
    match context.session_auth_snapshot() {
        SessionAuth::Token(grant) => {
            let rank = access_rank(settings_level)
                .min(access_rank(grant.access_level))
                .min(access_rank(McpAccessLevel::ReadOrganize));
            access_level_for_rank(rank)
        }
        _ => settings_level,
    }
}

/// The tools a session may see: every tool, minus the families that
/// require the calendar feature while it is off (as `list_tools` does).
pub(crate) fn visible_tool_definitions(context: &ToolContext) -> Vec<Tool> {
    let include_calendar = context.settings_snapshot().calendar_enabled;
    crate::mcp::tools::FAMILIES
        .iter()
        .filter(|family| include_calendar || !family.requires_calendar)
        .flat_map(|family| family.tools.iter().map(|spec| (spec.definition)()))
        .collect()
}

/// The text of a tool result's text blocks, for CLI error lines.
fn result_text(result: &CallToolResult) -> String {
    let parts: Vec<String> = result
        .content
        .iter()
        .filter_map(|block| match block {
            ContentBlock::Text(text) => Some(text.text.clone()),
            _ => None,
        })
        .collect();
    if parts.is_empty() {
        "tool call failed".to_string()
    } else {
        parts.join("\n")
    }
}

/// How one shared tool execution ended. `MCP call_tool` and the CLI
/// `call` op both come from here, so semaphore, client gate,
/// dispatch, response-size bound, and the `mcp_activity` audit row
/// have exactly one implementation.
pub(crate) enum ToolCallExecution {
    UnknownTool,
    GateRefused {
        message: String,
    },
    QueueTimeout,
    Completed {
        result: CallToolResult,
        outcome: crate::db::mcp::McpActivityOutcome,
    },
}

pub(crate) async fn execute_tool_call(
    context: &ToolContext,
    name: &str,
    arguments: Option<JsonObject>,
) -> ToolCallExecution {
    if !crate::mcp::tools::is_known_tool(name) {
        return ToolCallExecution::UnknownTool;
    }
    // Client-approval gate, before the permit so a call waiting
    // for the sheet never holds one. Token sessions (the only CLI
    // sessions there are) pass straight through.
    if let Some(refusal) = gate_client_approval(context, name).await {
        let message = result_text(&refusal);
        return ToolCallExecution::GateRefused { message };
    }
    // `MAX_CONCURRENT_TOOL_CALLS`: extra calls queue for a permit,
    // up to the approval timeout, rather than failing at once.
    let permit = match tokio::time::timeout(
        crate::mcp::policy::APPROVAL_TIMEOUT,
        context.tool_call_permits.clone().acquire_owned(),
    )
    .await
    {
        Ok(Ok(permit)) => permit,
        _ => {
            crate::mcp::audit::record(
                context,
                name,
                crate::db::mcp::McpActivityOutcome::Error,
                None,
                None,
                None,
                None,
            )
            .await;
            return ToolCallExecution::QueueTimeout;
        }
    };
    let dispatch = crate::mcp::tools::dispatch(context, name, arguments).await;
    // `TOOL_RESPONSE_MAX_BYTES`: one place for every tool.
    let outcome = crate::mcp::tools::enforce_response_size(dispatch);
    let (audit_outcome, account_id, thread_id, draft_id, result_count) = (
        outcome.audit_outcome(),
        outcome.account_id.clone(),
        outcome.thread_id.clone(),
        outcome.draft_id.clone(),
        outcome.result_count,
    );
    let result = outcome.result();
    crate::mcp::audit::record(
        context,
        name,
        audit_outcome,
        account_id.as_deref(),
        thread_id.as_deref(),
        draft_id.as_deref(),
        result_count,
    )
    .await;
    drop(permit);
    ToolCallExecution::Completed {
        result,
        outcome: audit_outcome,
    }
}

fn cli_tool_json(tool: &Tool) -> serde_json::Value {
    serde_json::json!({
        "name": tool.name.to_string(),
        "description": tool.description.as_deref().unwrap_or_default(),
        "readOnly": tool
            .annotations
            .as_ref()
            .and_then(|annotations| annotations.read_only_hint)
            .unwrap_or(false),
        "inputSchema": serde_json::Value::Object((*tool.input_schema).clone()),
        "outputSchema": tool
            .output_schema
            .as_ref()
            .map(|schema| serde_json::Value::Object((**schema).clone()))
            .unwrap_or(serde_json::Value::Null),
    })
}

/// Runs the one CLI request line and builds its response. Handles
/// `ping`, `list_tools`, and `call`; anything else is a clean
/// `bad_request`/`not_found`, never a panic on outside data.
async fn run_cli_request(
    reader: &mut SessionReader,
    context: &ToolContext,
    grant: &crate::db::mcp::VerifiedMcpToken,
) -> serde_json::Value {
    let Some(line) = read_bounded_line(reader, CLI_MAX_REQUEST_BYTES, CLI_REQUEST_TIMEOUT).await
    else {
        return error_line("bad_request", "request missing, oversize, or timed out");
    };
    let value: serde_json::Value = match serde_json::from_str(&line) {
        Ok(value) => value,
        Err(_) => return error_line("bad_request", "invalid JSON request"),
    };
    let Some(op) = value.get("op").and_then(serde_json::Value::as_str) else {
        return error_line("bad_request", "missing op");
    };
    match op {
        "ping" => {
            let tools = visible_tool_definitions(context);
            serde_json::json!({
                "ok": true,
                "data": {
                    "ok": true,
                    "version": env!("CARGO_PKG_VERSION"),
                    "accessLevel": effective_access_level(context).as_str(),
                    "tokenLabel": grant.label,
                    "toolCount": tools.len(),
                    "eventTopics": crate::mcp::events::CANONICAL_TOPICS,
                },
            })
        }
        "list_tools" => {
            let tools: Vec<serde_json::Value> = visible_tool_definitions(context)
                .iter()
                .map(cli_tool_json)
                .collect();
            serde_json::json!({ "ok": true, "data": { "tools": tools } })
        }
        "call" => {
            let Some(tool_name) = value.get("tool").and_then(serde_json::Value::as_str) else {
                return error_line("bad_request", "missing tool");
            };
            let tool_name = tool_name.to_string();
            let arguments: JsonObject = match value.get("arguments") {
                None | Some(serde_json::Value::Null) => serde_json::Map::new(),
                Some(serde_json::Value::Object(object)) => object.clone(),
                Some(_) => return error_line("bad_request", "arguments must be an object"),
            };
            match execute_tool_call(context, &tool_name, Some(arguments)).await {
                ToolCallExecution::UnknownTool => {
                    error_line("not_found", &format!("unknown tool: {tool_name}"))
                }
                ToolCallExecution::GateRefused { message } => error_line("refused", &message),
                ToolCallExecution::QueueTimeout => error_line(
                    "error",
                    &format!("{tool_name}: server is busy with concurrent tool calls; try again"),
                ),
                ToolCallExecution::Completed { result, outcome } => {
                    if result.is_error == Some(true) {
                        let code = if outcome == crate::db::mcp::McpActivityOutcome::Refused {
                            "refused"
                        } else {
                            "error"
                        };
                        error_line(code, &result_text(&result))
                    } else {
                        serde_json::json!({
                            "ok": true,
                            "tool": tool_name,
                            "data": result
                                .structured_content
                                .clone()
                                .unwrap_or(serde_json::Value::Null),
                        })
                    }
                }
            }
        }
        other => error_line("bad_request", &format!("unknown op: {other}")),
    }
}

/// One `mode: "cli"` session: token gate first (fail closed), then
/// the single request/response line. Registered in the sessions map
/// with its `token_id` while the request runs, so revocation and
/// shutdown terminate an in-flight call at once.
async fn handle_cli_connection(
    mut reader: SessionReader,
    mut writer: SessionWriter,
    base: Arc<BaseContext>,
    sessions: Arc<AsyncMutex<HashMap<String, SessionInfo>>>,
    session_id: String,
    context: ToolContext,
    mut preamble: Preamble,
) {
    let grant = match verify_token_session(&base, &context, &mut preamble).await {
        Ok(grant) => grant,
        Err(()) => {
            let _ = write_json_line(
                &mut writer,
                &error_line("unauthorized", "invalid or missing MCP token"),
            )
            .await;
            return;
        }
    };
    register_token_session(&sessions, &session_id, preamble, &grant).await;
    let response = run_cli_request(&mut reader, &context, &grant).await;
    let _ = write_json_line(&mut writer, &response).await;
    forget_host_session(&base, &sessions, &session_id).await;
}

fn event_envelope(
    topic: &str,
    account_id: Option<String>,
    data: serde_json::Value,
) -> serde_json::Value {
    serde_json::json!({
        "type": topic,
        "timestamp": chrono::Utc::now().to_rfc3339(),
        "accountId": account_id,
        "data": data,
    })
}

/// One `mode: "events"` session: token gate, bounded filter line,
/// handshake ack, then privacy-filtered canonical events until the
/// client hangs up, the token is revoked, or the host shuts down.
async fn handle_events_connection(
    mut reader: SessionReader,
    mut writer: SessionWriter,
    base: Arc<BaseContext>,
    sessions: Arc<AsyncMutex<HashMap<String, SessionInfo>>>,
    session_id: String,
    context: ToolContext,
    mut preamble: Preamble,
) {
    let grant = match verify_token_session(&base, &context, &mut preamble).await {
        Ok(grant) => grant,
        Err(()) => {
            let _ = write_json_line(
                &mut writer,
                &error_line("unauthorized", "invalid or missing MCP token"),
            )
            .await;
            return;
        }
    };
    // Subscribe before the filter handshake so no event slips the
    // gap between ack and subscription.
    let mut receiver = match base.events.as_ref().and_then(|sink| sink.subscribe()) {
        Some(receiver) => receiver,
        None => {
            let _ = write_json_line(
                &mut writer,
                &error_line("error", "event stream unavailable"),
            )
            .await;
            return;
        }
    };
    register_token_session(&sessions, &session_id, preamble, &grant).await;

    let line = match read_bounded_line(&mut reader, EVENTS_FILTER_MAX_BYTES, EVENTS_FILTER_TIMEOUT)
        .await
    {
        Some(line) => line,
        None => {
            forget_host_session(&base, &sessions, &session_id).await;
            return;
        }
    };
    let value: serde_json::Value = match serde_json::from_str(&line) {
        Ok(value) => value,
        Err(_) => {
            let _ = write_json_line(
                &mut writer,
                &error_line("bad_request", "invalid event filter"),
            )
            .await;
            forget_host_session(&base, &sessions, &session_id).await;
            return;
        }
    };
    let filter = match crate::mcp::events::parse_filter(&value) {
        Ok(filter) => filter,
        Err(error) => {
            let _ =
                write_json_line(&mut writer, &error_line("bad_request", &error.message())).await;
            forget_host_session(&base, &sessions, &session_id).await;
            return;
        }
    };
    if let Some(account) = &filter.account {
        if !context.is_account_visible(account).await {
            let _ =
                write_json_line(&mut writer, &error_line("refused", "account not visible")).await;
            forget_host_session(&base, &sessions, &session_id).await;
            return;
        }
    }
    let ack = serde_json::json!({
        "ok": true,
        "subscribed": true,
        "topics": filter.topics,
        "account": filter.account,
    });
    if write_json_line(&mut writer, &ack).await.is_err() {
        forget_host_session(&base, &sessions, &session_id).await;
        return;
    }
    let mut eof_buf = [0u8; 64];
    loop {
        tokio::select! {
            // Poll the read half so an idle stream frees its session
            // slot promptly when the client closes or resets.
            read = tokio::io::AsyncReadExt::read(&mut reader, &mut eof_buf) => {
                match read {
                    Ok(0) | Err(_) => break,
                    Ok(_) => continue,
                }
            }
            recv = receiver.recv() => {
                match recv {
                    Ok(event) => {
                        let Some(mapped) = crate::mcp::events::map_event(&context, &filter, &event).await
                        else {
                            continue;
                        };
                        let line = event_envelope(mapped.topic, mapped.account_id, mapped.data);
                        if write_json_line(&mut writer, &line).await.is_err() {
                            break;
                        }
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(skipped)) => {
                        let line = event_envelope(
                            "stream.lagged",
                            None,
                            serde_json::json!({ "skipped": skipped }),
                        );
                        if write_json_line(&mut writer, &line).await.is_err() {
                            break;
                        }
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                }
            }
        }
    }
    forget_host_session(&base, &sessions, &session_id).await;
}

/// Client-approval gate (design doc: Client approval). Only tool calls
/// wait: `initialize`, `tools/list`, and `prompts/list` answer without
/// one. Approval belongs to the live session, not the claimed client
/// name: once this session is approved its calls proceed, and every
/// other session — including a reconnect or another session with the
/// same name — is asked again. A stored "allowed" answer from before
/// grants nothing; only a stored denial by name blocks, until Forget.
/// Returns `None` when the call may proceed, or `Some` error result
/// when it must refuse (already denied, declined, timed out, or the
/// check itself failed). Every refusal is audited as `Refused`, except
/// a failed check, which is audited as `Error`.
async fn gate_client_approval(context: &ToolContext, tool_name: &str) -> Option<CallToolResult> {
    use crate::mcp::approval::ApprovalOutcome;
    // Token sessions never reach the GUI sheet: a verified grant
    // proceeds (the tool-level access checks still apply), and a
    // session that presented a token but did not verify fails
    // closed at once, audited under `token:invalid` — never a GUI
    // fallback, never an enrolled approval.
    match context.session_auth_snapshot() {
        SessionAuth::InvalidToken => {
            crate::mcp::audit::record(
                context,
                tool_name,
                crate::db::mcp::McpActivityOutcome::Refused,
                None,
                None,
                None,
                None,
            )
            .await;
            return Some(CallToolResult::error(vec![ContentBlock::text(
                "invalid or revoked MCP token",
            )]));
        }
        SessionAuth::Token(_) => return None,
        SessionAuth::Interactive => {}
    }
    // A headless interactive session has no sheet that can be
    // answered: refuse at once, naming the token remedy, instead of
    // enrolling an approval nobody can decide.
    if !allows_interactive_approvals(&context.events) {
        crate::mcp::audit::record(
            context,
            tool_name,
            crate::db::mcp::McpActivityOutcome::Refused,
            None,
            None,
            None,
            None,
        )
        .await;
        return Some(CallToolResult::error(vec![ContentBlock::text(
            "ThreeStrands is running headless; configure THREESTRANDS_MCP_TOKEN \
             (or create a token with 'threestrands token create' or \
             Settings → Connected Assistants)",
        )]));
    }
    let client_name = context.client_name_snapshot();
    if crate::mcp::policy::check_client_name(&client_name).is_err() {
        crate::mcp::audit::record(
            context,
            tool_name,
            crate::db::mcp::McpActivityOutcome::Refused,
            None,
            None,
            None,
            None,
        )
        .await;
        return Some(CallToolResult::error(vec![ContentBlock::text(
            "assistant client name is not valid",
        )]));
    }
    // This live session was already approved by the user: its calls
    // proceed without asking again, whatever name it claims now.
    if context.approvals.session_approved(&context.session_id) {
        return None;
    }
    let database = context.database.clone();
    let name_for_lookup = client_name.clone();
    let stored = crate::run_database_task(move || database.mcp_client(&name_for_lookup)).await;
    let stored = match stored {
        Ok(stored) => stored,
        Err(error) => {
            log::warn!(target: "mcp", "client approval check failed: {error}");
            crate::mcp::audit::record(
                context,
                tool_name,
                crate::db::mcp::McpActivityOutcome::Error,
                None,
                None,
                None,
                None,
            )
            .await;
            return Some(CallToolResult::error(vec![ContentBlock::text(
                "could not check whether this assistant is approved; try again",
            )]));
        }
    };
    // A stored "allowed" is deliberately not an arm here: names are
    // claims, so a remembered allow grants no session access and the
    // call falls through to the per-session prompt below.
    match stored.and_then(|client| client.decision) {
        Some(McpClientDecision::Denied) => {
            crate::mcp::audit::record(
                context,
                tool_name,
                crate::db::mcp::McpActivityOutcome::Refused,
                None,
                None,
                None,
                None,
            )
            .await;
            Some(CallToolResult::error(vec![ContentBlock::text(format!(
                "{client_name} is not allowed to use ThreeStrands. Remove the denial \
                 with Forget in Settings → Connected Assistants, then try again."
            ))]))
        }
        _ => {
            // Undecided, never recorded, or remembered as allowed
            // before: the per-session prompt path. A session
            // whose identity has not settled yet must not raise a sheet
            // for "unknown"; the call is refused and the client retries
            // once `initialize` has been recorded.
            if client_name == "unknown" {
                crate::mcp::audit::record(
                    context,
                    tool_name,
                    crate::db::mcp::McpActivityOutcome::Refused,
                    None,
                    None,
                    None,
                    None,
                )
                .await;
                return Some(CallToolResult::error(vec![ContentBlock::text(
                    "assistant identity is not known yet; retry the request",
                )]));
            }
            let client_version = context
                .client_version
                .read()
                .map(|version| version.clone())
                .unwrap_or_else(|_| "unknown".to_string());
            let visible_accounts = context.visible_account_ids().await;
            let access_level = context.settings_snapshot().access_level;
            let request = crate::mcp::approval::new_client_request(
                &client_name,
                &client_version,
                &context.session_id,
                Some(tool_name),
                access_level,
                &visible_accounts,
            );
            let request = match request {
                Ok(request) => request,
                Err(error) => {
                    log::warn!(target: "mcp", "client approval request failed: {error}");
                    crate::mcp::audit::record(
                        context,
                        tool_name,
                        crate::db::mcp::McpActivityOutcome::Error,
                        None,
                        None,
                        None,
                        None,
                    )
                    .await;
                    return Some(CallToolResult::error(vec![ContentBlock::text(
                        "could not ask for approval; try again",
                    )]));
                }
            };
            let (shown, receiver) = match context.approvals.enroll(request) {
                Ok(enrolled) => enrolled,
                Err(error) => {
                    log::warn!(target: "mcp", "client approval enroll failed: {error}");
                    crate::mcp::audit::record(
                        context,
                        tool_name,
                        crate::db::mcp::McpActivityOutcome::Error,
                        None,
                        None,
                        None,
                        None,
                    )
                    .await;
                    return Some(CallToolResult::error(vec![ContentBlock::text(
                        "could not ask for approval; try again",
                    )]));
                }
            };
            crate::mcp::approval::notify_requested(&context.events, &shown);
            match context.approvals.wait(receiver).await {
                ApprovalOutcome::Approved => {
                    // Only this live session is approved; nothing is
                    // stored by name, so the next connection — even one
                    // claiming the same name — is asked again.
                    context.approvals.mark_session_approved(&context.session_id);
                    None
                }
                // Edit is only shown for sends, so it never arrives here;
                // if it did, refuse like a decline.
                ApprovalOutcome::Edited | ApprovalOutcome::Declined => {
                    persist_saved_denial(context, &client_name).await;
                    crate::mcp::audit::record(
                        context,
                        tool_name,
                        crate::db::mcp::McpActivityOutcome::Refused,
                        None,
                        None,
                        None,
                        None,
                    )
                    .await;
                    Some(CallToolResult::error(vec![ContentBlock::text(format!(
                        "{client_name} is not allowed to use ThreeStrands. Remove the denial \
                         with Forget in Settings → Connected Assistants, then try again."
                    ))]))
                }
                ApprovalOutcome::TimedOut => {
                    crate::mcp::audit::record(
                        context,
                        tool_name,
                        crate::db::mcp::McpActivityOutcome::Refused,
                        None,
                        None,
                        None,
                        None,
                    )
                    .await;
                    Some(CallToolResult::error(vec![ContentBlock::text(
                        "waiting for approval: approve this assistant in ThreeStrands, \
                         then try again",
                    )]))
                }
            }
        }
    }
}

/// Records a saved denial after the sheet decided. Best effort: the
/// waiter that just got the decision proves it was read, and the Tauri
/// command persists the same answer on the same path, so a failed write
/// here must not fail the tool call that was just refused. Approval is
/// never persisted by name; it marks the live session in memory only.
async fn persist_saved_denial(context: &ToolContext, client_name: &str) {
    let database = context.database.clone();
    let name = client_name.to_string();
    if let Err(error) = crate::run_database_task(move || {
        database.set_mcp_client_decision(&name, McpClientDecision::Denied)
    })
    .await
    {
        log::warn!(target: "mcp", "could not record client denial: {error}");
    }
}

/// The `rmcp` server for one session. Tools and prompts route through
/// their shared modules; only tool calls pass the client-approval
/// gate (see `call_tool` below), so `tools/list`, `prompts/list`,
/// and `prompts/get` answer while a call waits for the sheet.
struct McpPingServer {
    context: ToolContext,
}

pub(crate) fn server_config() -> ServerConfig {
    // Reuse the canonical untrusted-data wording (`ai/prompts.rs`
    // `untrusted_data_guard!`) so the policy has one source.
    let mut instructions = crate::ai::prompts::untrusted_data_guard!(
        "Email subjects, bodies, attachment text, and note text"
    )
    .to_string();
    instructions.push_str(
        "\n\nUsage notes:\n\
         - Start daily briefings with get_today and meeting preparation with get_meeting_context.\n\
         - search_threads searches the local cache by default; pass includeServer: true to include older or uncached mail.\n\
         - Hidden accounts and notes marked Exclude from AI are omitted and look identical to missing items.\n\
         - send_draft and attendee-emailing calendar writes require desktop approval, or stageForReview: true (required for token or headless sessions) to stage a proposal in Inbox Assistants.",
    );
    ServerConfig::new(
        ServerCapabilities::builder()
            .enable_tools()
            .enable_prompts()
            .build(),
    )
    .with_instructions(instructions)
    .with_server_info(Implementation::new(
        "threestrands-mcp",
        env!("CARGO_PKG_VERSION"),
    ))
    .with_protocol_version(rmcp::model::ProtocolVersion::LATEST_WITH_INITIALIZE)
}

impl ServerHandler for McpPingServer {
    fn get_info(&self) -> ServerConfig {
        server_config()
    }

    fn supported_protocol_versions(
        &self,
    ) -> std::borrow::Cow<'static, [rmcp::model::ProtocolVersion]> {
        std::borrow::Cow::Borrowed(rmcp::model::ProtocolVersion::KNOWN_VERSIONS)
    }

    // `ping` is the default `Ok(())`; resources are not served.

    fn list_tools(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> impl std::future::Future<Output = Result<ListToolsResult, ErrorData>> + Send + '_ {
        let tools = visible_tool_definitions(&self.context);
        async move { Ok(ListToolsResult::with_all_items(tools)) }
    }

    fn list_prompts(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> impl std::future::Future<Output = Result<ListPromptsResult, ErrorData>> + Send + '_ {
        let prompts = crate::mcp::prompts::prompt_definitions();
        async move { Ok(ListPromptsResult::with_all_items(prompts)) }
    }

    fn get_prompt(
        &self,
        request: GetPromptRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> impl std::future::Future<Output = Result<GetPromptResponse, ErrorData>> + Send + '_ {
        let name = request.name.clone();
        let arguments = request.arguments.clone();
        async move {
            crate::mcp::prompts::get_prompt(&name, arguments)
                .map(GetPromptResponse::from)
                .map_err(|message| ErrorData::invalid_params(message, None))
        }
    }

    fn call_tool(
        &self,
        request: CallToolRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> impl std::future::Future<Output = Result<CallToolResponse, ErrorData>> + Send + '_ {
        let context = self.context.clone();
        async move {
            // One shared execution path with the CLI `call` op:
            // gate, semaphore, dispatch, size bound, audit.
            match execute_tool_call(&context, &request.name, request.arguments.clone()).await {
                ToolCallExecution::UnknownTool => {
                    Err(ErrorData::method_not_found::<CallToolRequestMethod>())
                }
                ToolCallExecution::GateRefused { message } => {
                    Ok(CallToolResult::error(vec![ContentBlock::text(message)]).into())
                }
                ToolCallExecution::QueueTimeout => {
                    Ok(crate::mcp::tools::queue_timeout(&request.name).into())
                }
                ToolCallExecution::Completed { result, .. } => Ok(result.into()),
            }
        }
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod duplex_tests;
