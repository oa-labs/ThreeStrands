//! Tauri commands for Settings → Connected Assistants.
//! Device-local security grants; never exported or replicated.

use std::collections::BTreeSet;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use tauri::State;

use crate::db::mcp::{
    CreatedMcpToken, McpAccessLevel, McpActivityRow, McpClient, McpSettings, McpTokenSummary,
};
use crate::mcp::approval::{ApprovalDecision, ApprovalKind, ApprovalRequest};
use crate::mcp::bundle;
use crate::mcp::host::{BaseContext, McpHostSlot};
use crate::{run_database_task, AppResult, AppState};

/// Settings with the host slot's shared copy kept in sync.
#[tauri::command]
pub(crate) async fn mcp_get_settings(state: State<'_, AppState>) -> AppResult<McpSettings> {
    let database = state.database.clone();
    run_database_task(move || database.mcp_settings()).await
}

/// Persists a settings change and notifies live sessions. Only
/// `mcp_set_enabled` turns the server on or off, because it also starts
/// or stops the listener; the stored `enabled` value is kept here
/// whatever the caller sent. Also reconciles the optional loopback
/// Streamable HTTP listener, reverting `http_enabled` if binding fails
/// so the UI never shows the HTTP endpoint on when the port failed.
#[tauri::command]
pub(crate) async fn mcp_save_settings(
    settings: McpSettings,
    state: State<'_, AppState>,
    slot: State<'_, Arc<McpHostSlot>>,
) -> AppResult<McpSettings> {
    let database = state.database.clone();
    let stored = run_database_task(move || save_keeping_enabled(&database, settings)).await?;
    slot.update_settings(stored.clone());

    let desired_http = if stored.enabled && stored.http_enabled {
        Some(std::net::SocketAddr::from((
            [127, 0, 0, 1],
            stored.http_port,
        )))
    } else {
        None
    };
    let base = BaseContext {
        database: state.database.clone(),
        correspondence: state.correspondence.clone(),
        auth_config: state.auth_config.clone(),
        recording: Some(state.recording.clone()),
        events: Some(state.events.clone()),
        replicated_sync: Some(state.replicated_sync.clone()),
        settings: Arc::new(std::sync::RwLock::new(stored.clone())),
        approvals: Arc::new(crate::mcp::approval::ApprovalRegistry::new()),
    };
    if let Err(error) = slot.sync_http_listener(desired_http, base).await {
        if stored.http_enabled {
            let mut reverted = stored.clone();
            reverted.http_enabled = false;
            let db_revert = state.database.clone();
            let to_save = reverted.clone();
            let _ = run_database_task(move || db_revert.set_mcp_settings(&to_save)).await;
            slot.update_settings(reverted);
        }
        return Err(crate::AppError::from(format!(
            "could not start local HTTP MCP listener: {error}"
        )));
    }
    Ok(stored)
}

fn save_keeping_enabled(
    database: &crate::db::Database,
    mut settings: McpSettings,
) -> Result<McpSettings, crate::db::DatabaseError> {
    settings.enabled = database.mcp_settings()?.enabled;
    database.set_mcp_settings(&settings)?;
    Ok(settings)
}

/// Toggles Connected Assistants. Persists first, then starts or stops
/// the listener through the host slot, dropping live sessions on stop.
#[tauri::command]
pub(crate) async fn mcp_set_enabled(
    enabled: bool,
    state: State<'_, AppState>,
    slot: State<'_, Arc<McpHostSlot>>,
) -> AppResult<McpSettings> {
    let database = state.database.clone();
    let updated: McpSettings =
        run_database_task(move || -> Result<McpSettings, crate::db::DatabaseError> {
            let mut settings = database.mcp_settings()?;
            settings.enabled = enabled;
            database.set_mcp_settings(&settings)?;
            Ok(settings)
        })
        .await?;

    slot.update_settings(updated.clone());

    let base = BaseContext {
        database: state.database.clone(),
        correspondence: state.correspondence.clone(),
        auth_config: state.auth_config.clone(),
        recording: Some(state.recording.clone()),
        // The shared sink from state: MCP host events reach the
        // webview and the broadcast channel exactly once.
        events: Some(state.events.clone()),
        replicated_sync: Some(state.replicated_sync.clone()),
        settings: Arc::new(std::sync::RwLock::new(updated.clone())),
        // The slot adopts its shared registry over this placeholder.
        approvals: Arc::new(crate::mcp::approval::ApprovalRegistry::new()),
    };
    if let Err(error) = slot.set_enabled(enabled, base).await {
        log::warn!(target: "mcp", "failed to toggle MCP listener: {error}");
        // Persisted value stands; UI re-reads on next open.
    }
    Ok(updated)
}

/// Every known client, most recently seen first.
#[tauri::command]
pub(crate) async fn mcp_list_clients(state: State<'_, AppState>) -> AppResult<Vec<McpClient>> {
    let database = state.database.clone();
    run_database_task(move || database.mcp_clients()).await
}

/// Closes every live session for `name`. The decision row stays.
#[tauri::command]
pub(crate) async fn mcp_disconnect_client(
    name: String,
    slot: State<'_, Arc<McpHostSlot>>,
) -> AppResult<usize> {
    // Client input is validated by the DB layer on write; here we
    // check the name for the host lookup without panicking.
    if name.trim().is_empty() {
        return Err(crate::AppError::from("client name is empty"));
    }
    Ok(slot.disconnect_client(&name).await)
}

/// Every capability token, newest first, with metadata only. The
/// summary never carries the stored digest or a raw secret.
#[tauri::command]
pub(crate) async fn mcp_list_tokens(state: State<'_, AppState>) -> AppResult<Vec<McpTokenSummary>> {
    let database = state.database.clone();
    run_database_task(move || database.list_mcp_tokens()).await
}

/// Creates a capability token and returns its raw secret once. Tokens
/// are capped below `read_organize_send`: the database layer refuses
/// that level, so an unattended token can never gain send approval.
#[tauri::command]
pub(crate) async fn mcp_create_token(
    label: String,
    access_level: McpAccessLevel,
    visible_accounts: Option<Vec<String>>,
    state: State<'_, AppState>,
) -> AppResult<CreatedMcpToken> {
    let database = state.database.clone();
    run_database_task(move || {
        create_mcp_token_in_database(&database, &label, access_level, visible_accounts)
    })
    .await
}

fn create_mcp_token_in_database(
    database: &crate::db::Database,
    label: &str,
    access_level: McpAccessLevel,
    visible_accounts: Option<Vec<String>>,
) -> Result<CreatedMcpToken, crate::db::DatabaseError> {
    let visible = visible_accounts.map(|accounts| accounts.into_iter().collect::<BTreeSet<_>>());
    database.create_mcp_token(label, access_level, visible.as_ref())
}

/// Revokes one token by id and, when a live token was revoked, drops
/// its live sessions immediately so the secret stops working at once.
#[tauri::command]
pub(crate) async fn mcp_revoke_token(
    id: String,
    state: State<'_, AppState>,
    slot: State<'_, Arc<McpHostSlot>>,
) -> AppResult<bool> {
    let database = state.database.clone();
    let token_id = id.clone();
    let revoked = run_database_task(move || database.revoke_mcp_token(&token_id)).await?;
    if revoked {
        slot.disconnect_token(&id).await;
    }
    Ok(revoked)
}

/// Forgets `name`: the row goes, so the next connection asks again.
#[tauri::command]
pub(crate) async fn mcp_forget_client(name: String, state: State<'_, AppState>) -> AppResult<()> {
    let database = state.database.clone();
    run_database_task(move || database.forget_mcp_client(&name)).await
}

/// Recent audit rows, newest first, capped at 50 for the pane.
#[tauri::command]
pub(crate) async fn mcp_list_activity(
    limit: Option<usize>,
    state: State<'_, AppState>,
) -> AppResult<Vec<McpActivityRow>> {
    let take = limit.unwrap_or(50).clamp(1, 200);
    let database = state.database.clone();
    run_database_task(move || database.mcp_activity(take)).await
}

/// Where the helper lives and where it connects, for the copyable
/// setup snippets. The executable path is this app's own binary with
/// `mcp --launch`; Windows has no socket path (named pipe only).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct McpSetupInfo {
    pub executable_path: String,
    pub socket_path: Option<String>,
    pub pipe_name: Option<String>,
    pub is_windows: bool,
    pub claude_desktop_installed: bool,
    pub can_install_cli: bool,
    pub cli_installed_path: Option<String>,
    pub cli_in_path: bool,
    pub http_endpoint: Option<String>,
}

#[tauri::command]
pub(crate) async fn mcp_setup_info(slot: State<'_, Arc<McpHostSlot>>) -> AppResult<McpSetupInfo> {
    let executable_path = std::env::current_exe()
        .map(|path| path.to_string_lossy().into_owned())
        .map_err(|error| crate::AppError::from(format!("could not find app path: {error}")))?;

    #[cfg(windows)]
    let (socket_path, pipe_name) = {
        let pipe = crate::mcp::transport::pipe_name().ok();
        (None, pipe)
    };
    #[cfg(not(windows))]
    let (socket_path, pipe_name) = {
        let path = crate::mcp::host::resolve_socket_path();
        (Some(path.display().to_string()), None)
    };

    let (cli_status, claude_desktop_installed) = tokio::task::spawn_blocking(|| {
        (
            threestrands_cli::install_cli::current_cli_status(),
            bundle::detect_claude_desktop().is_some(),
        )
    })
    .await
    .map_err(|error| crate::AppError::from(format!("could not inspect CLI setup: {error}")))?;
    let http_endpoint = slot.http_endpoint_url().await;

    Ok(McpSetupInfo {
        executable_path,
        socket_path,
        pipe_name,
        is_windows: cfg!(windows),
        claude_desktop_installed,
        can_install_cli: cfg!(target_os = "macos"),
        cli_installed_path: cli_status.installed_path,
        cli_in_path: cli_status.in_path,
        http_endpoint,
    })
}

/// Symlinks the running `threestrands` binary into `~/.local/bin/threestrands`
/// (macOS/Linux only, never overwriting a non-symlink file).
#[tauri::command]
pub(crate) async fn mcp_install_cli() -> AppResult<threestrands_cli::install_cli::CliInstallResult>
{
    tokio::task::spawn_blocking(threestrands_cli::install_cli::install_default_cli)
        .await
        .map_err(|error| crate::AppError::from(format!("installing the CLI failed: {error}")))?
        .map_err(crate::AppError::from)
}

/// Returns the embedded `skills/threestrands/SKILL.md` guide so Settings can
/// copy it directly without needing a repository checkout.
#[tauri::command(async)]
pub(crate) fn mcp_get_skill() -> AppResult<String> {
    Ok(threestrands_cli::skill_cli::SKILL_MD.to_string())
}

/// What "Add to Claude Desktop" did. When Claude Desktop is not
/// installed the frontend falls back to the copyable configuration.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct McpClaudeDesktopInstall {
    pub installed: bool,
    pub opened: bool,
}

/// Builds the `.mcpb` bundle for this installation and opens it with
/// Claude Desktop so it shows its install dialog. The previous bundle,
/// if any, is removed first. Returns `installed: false` when Claude Desktop is
/// not found; the bundle is not built in that case.
#[tauri::command]
pub(crate) async fn mcp_add_to_claude_desktop() -> AppResult<McpClaudeDesktopInstall> {
    tokio::task::spawn_blocking(add_to_claude_desktop_blocking)
        .await
        .map_err(|error| crate::AppError::from(format!("could not build bundle: {error}")))?
}

fn add_to_claude_desktop_blocking() -> AppResult<McpClaudeDesktopInstall> {
    let Some(claude_app) = bundle::detect_claude_desktop() else {
        return Ok(McpClaudeDesktopInstall {
            installed: false,
            opened: false,
        });
    };
    let executable_path = std::env::current_exe()
        .map_err(|error| crate::AppError::from(format!("could not find app path: {error}")))?;
    let dir = bundle::bundle_dir();
    std::fs::create_dir_all(&dir)
        .map_err(|error| crate::AppError::from(format!("could not build bundle: {error}")))?;
    bundle::clear_previous_bundles(&dir);
    let bundle_path = bundle::build_bundle(&dir, &executable_path, env!("CARGO_PKG_VERSION"))
        .map_err(|error| crate::AppError::from(format!("could not build bundle: {error}")))?;
    // On macOS, name Claude Desktop explicitly so the install dialog
    // appears even if another app claims the extension; elsewhere the
    // OS default handler opens the file.
    let opened = {
        #[cfg(target_os = "macos")]
        let result = crate::open_external::open_path_detached(
            &bundle_path,
            Some(claude_app.to_string_lossy().as_ref()),
        );
        #[cfg(not(target_os = "macos"))]
        let result = crate::open_external::open_path_detached(&bundle_path, None);
        result
    };
    // Claude Desktop reads the bundle after this returns, so it stays in
    // the bundle folder until the next one replaces it.
    opened.map_err(|error| crate::AppError::from(format!("could not open bundle: {error}")))?;
    Ok(McpClaudeDesktopInstall {
        installed: true,
        opened: true,
    })
}

/// What Test Connection reports: whether the listener is on, how many
/// sessions are live, and the most recent client the app has seen.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct McpTestConnection {
    pub enabled: bool,
    pub active_sessions: usize,
    pub last_seen_client: Option<McpClient>,
}

#[tauri::command]
pub(crate) async fn mcp_test_connection(
    state: State<'_, AppState>,
    slot: State<'_, Arc<McpHostSlot>>,
) -> AppResult<McpTestConnection> {
    let database = state.database.clone();
    let (settings, clients) = run_database_task(move || {
        let settings = database.mcp_settings()?;
        let clients = database.mcp_clients()?;
        Ok::<_, crate::db::DatabaseError>((settings, clients))
    })
    .await?;

    let active_sessions = slot.active_session_count().await;

    Ok(McpTestConnection {
        enabled: settings.enabled,
        active_sessions,
        last_seen_client: clients.into_iter().next(),
    })
}

/// Pending approvals for the frontend drain, oldest first.
#[tauri::command]
pub(crate) async fn mcp_list_pending_approvals(
    slot: State<'_, Arc<McpHostSlot>>,
) -> AppResult<Vec<ApprovalRequest>> {
    Ok(slot.pending_approvals())
}

/// Records the sheet's decision and answers every waiter. For a
/// `new_client` approval, **Allow** marks only that live session (so a
/// decision that arrives after its tool call timed out still lets the
/// session retry without asking again) and **Don't Allow** persists a
/// saved denial for the claimed name. For a `send` approval, **Send**
/// queues the message here (re-checking the draft revision, so an
/// edited draft voids the approval instead of sending), which keeps a
/// late decision working after the tool call already timed out. For a
/// `calendar_invitation` approval, **Send Invitation** writes the event
/// here through the same re-checks, so a late decision still works.
/// Returns `false` when nothing matches.
#[tauri::command]
pub(crate) async fn mcp_resolve_approval(
    id: String,
    decision: ApprovalDecision,
    state: State<'_, AppState>,
    slot: State<'_, Arc<McpHostSlot>>,
) -> AppResult<bool> {
    // Client input is validated at the boundary, not where it is used.
    if id.trim().is_empty() || id.chars().count() > crate::mcp::policy::MAX_APPROVAL_ID_CHARS {
        return Err(crate::AppError::from("invalid approval id"));
    }
    let Some(taken) = slot.take_approval(&id) else {
        return Ok(false);
    };
    match taken.request.kind {
        ApprovalKind::Send => {
            crate::mcp::tools::send::resolve_send_decision(
                &state.correspondence,
                slot.approvals(),
                taken,
                decision,
            )
            .await
            .map_err(crate::AppError::message)?;
        }
        ApprovalKind::NewClient => {
            let name = taken.request.client_name.clone();
            let session_id = taken.request.session_id.clone();
            if decision == ApprovalDecision::Approved {
                // Per-session only: nothing is stored by name, so this
                // approval grants no later connection access.
                slot.approvals().mark_session_approved(&session_id);
            }
            taken.answer(decision);
            if let Some(client_decision) = crate::mcp::approval::client_decision_for(decision) {
                let database = state.database.clone();
                run_database_task(move || database.set_mcp_client_decision(&name, client_decision))
                    .await?;
            }
        }
        ApprovalKind::CalendarInvitation => {
            let deps = crate::mcp::tools::calendar::CalendarDeps {
                auth_config: state.auth_config.clone(),
                database: state.database.clone(),
                recording: Some(state.recording.clone()),
                events: Some(state.events.clone()),
            };
            crate::mcp::tools::calendar::resolve_calendar_decision(
                &deps,
                slot.approvals(),
                taken,
                decision,
            )
            .await
            .map_err(crate::AppError::message)?;
        }
    }
    Ok(true)
}

/// Builds the proposal list filter, defaulting to pending proposals.
/// The state filter is validated at the boundary; account scoping is a
/// single-id list when one account is named, otherwise every account.
fn proposal_list_filter(
    account_id: Option<String>,
    state_filter: Option<String>,
) -> AppResult<crate::db::mcp_proposals::ListMcpProposalsFilter> {
    let state = state_filter.unwrap_or_else(|| "pending".to_string());
    if !matches!(state.as_str(), "pending" | "resolved" | "all") {
        return Err(crate::AppError::from(
            "proposal state must be pending, resolved, or all",
        ));
    }
    Ok(crate::db::mcp_proposals::ListMcpProposalsFilter {
        state,
        account_ids: account_id.map(|account| vec![account]),
        limit: 200,
        offset: 0,
    })
}

fn validate_proposal_id(id: &str) -> AppResult<()> {
    if id.trim().is_empty() || id.chars().count() > crate::mcp::policy::MAX_APPROVAL_ID_CHARS {
        return Err(crate::AppError::from("invalid proposal id"));
    }
    Ok(())
}

/// Pending async MCP proposals for the Inbox Assistants queue, newest
/// first. Device-local only; never exported or replicated.
#[tauri::command]
pub(crate) async fn mcp_list_proposals(
    account_id: Option<String>,
    state_filter: Option<String>,
    state: State<'_, AppState>,
) -> AppResult<Vec<crate::db::mcp_proposals::McpProposal>> {
    let filter = proposal_list_filter(account_id, state_filter)?;
    let database = state.database.clone();
    run_database_task(move || database.list_mcp_proposals(&filter)).await
}

/// Records one human decision on a staged proposal through the shared
/// resolution service, which re-checks the draft or event before any
/// send or invitation goes out.
#[tauri::command]
pub(crate) async fn mcp_resolve_proposal(
    id: String,
    decision: ApprovalDecision,
    state: State<'_, AppState>,
) -> AppResult<crate::db::mcp_proposals::McpProposal> {
    validate_proposal_id(&id)?;
    let events: Option<Arc<dyn crate::runtime_events::AppEventSink>> = Some(state.events.clone());
    let deps = crate::mcp::tools::calendar::CalendarDeps {
        auth_config: state.auth_config.clone(),
        database: state.database.clone(),
        recording: Some(state.recording.clone()),
        events: events.clone(),
    };
    crate::mcp::proposals::resolve_mcp_proposal(
        state.database.clone(),
        &state.correspondence,
        &deps,
        &state.proposal_guard,
        &events,
        &id,
        decision,
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::mcp::McpSettings;

    fn test_database() -> std::sync::Arc<crate::db::Database> {
        std::sync::Arc::new(crate::db::Database::open_memory())
    }

    #[tokio::test]
    async fn save_settings_persists_and_returns() {
        let database = test_database();
        let mut settings = McpSettings::default();
        settings.access_level = crate::db::mcp::McpAccessLevel::ReadOnly;
        database.set_mcp_settings(&settings).unwrap();
        let loaded = database.mcp_settings().unwrap();
        assert_eq!(
            loaded.access_level,
            crate::db::mcp::McpAccessLevel::ReadOnly
        );
        // visible_accounts None round-trips.
        assert_eq!(loaded.visible_accounts, None);
    }

    #[tokio::test]
    async fn visible_accounts_none_means_all_visible() {
        let _database = test_database();
        let settings = McpSettings {
            visible_accounts: None,
            ..Default::default()
        };
        let effective = crate::db::mcp::effective_visible_accounts(
            &settings,
            &["a@example.com".to_string(), "b@example.com".to_string()],
        );
        assert_eq!(effective.len(), 2);
    }

    #[test]
    fn saving_settings_never_changes_whether_the_server_is_on() {
        let database = test_database();
        for stored_enabled in [false, true] {
            database
                .set_mcp_settings(&McpSettings {
                    enabled: stored_enabled,
                    ..Default::default()
                })
                .unwrap();
            let saved = save_keeping_enabled(
                &database,
                McpSettings {
                    enabled: !stored_enabled,
                    access_level: crate::db::mcp::McpAccessLevel::ReadOnly,
                    ..Default::default()
                },
            )
            .unwrap();
            assert_eq!(saved.enabled, stored_enabled);
            let loaded = database.mcp_settings().unwrap();
            assert_eq!(loaded.enabled, stored_enabled);
            assert_eq!(
                loaded.access_level,
                crate::db::mcp::McpAccessLevel::ReadOnly
            );
        }
    }

    #[test]
    fn setup_info_shape_is_serializable() {
        let info = McpSetupInfo {
            executable_path: "/bin/threestrands".to_string(),
            socket_path: Some("/tmp/mcp.sock".to_string()),
            pipe_name: None,
            is_windows: false,
            claude_desktop_installed: true,
            can_install_cli: true,
            cli_installed_path: Some("/Users/test/.local/bin/threestrands".to_string()),
            cli_in_path: false,
            http_endpoint: Some("http://127.0.0.1:8787/mcp".to_string()),
        };
        let json = serde_json::to_value(&info).unwrap();
        assert_eq!(json["executablePath"], "/bin/threestrands");
        assert_eq!(json["isWindows"], false);
        assert_eq!(json["claudeDesktopInstalled"], true);
        assert_eq!(json["canInstallCli"], true);
        assert_eq!(json["cliInPath"], false);
        assert_eq!(json["httpEndpoint"], "http://127.0.0.1:8787/mcp");
    }

    fn sample_summary() -> McpTokenSummary {
        McpTokenSummary {
            id: "token-id-1".to_string(),
            label: "Headless laptop".to_string(),
            access_level: McpAccessLevel::ReadOnly,
            visible_accounts: Some(BTreeSet::from(["me@example.com".to_string()])),
            created_at: "2026-12-26T10:00:00Z".to_string(),
            last_used_at: None,
            revoked_at: None,
        }
    }

    #[test]
    fn token_summary_serializes_metadata_only() {
        let json = serde_json::to_value(sample_summary()).unwrap();
        let object = json.as_object().unwrap();
        let mut keys: Vec<&str> = object.keys().map(String::as_str).collect();
        keys.sort_unstable();
        assert_eq!(
            keys,
            [
                "accessLevel",
                "createdAt",
                "id",
                "label",
                "lastUsedAt",
                "revokedAt",
                "visibleAccounts",
            ]
        );
        assert_eq!(json["accessLevel"], "read_only");
        assert_eq!(
            json["visibleAccounts"],
            serde_json::json!(["me@example.com"])
        );
        assert_eq!(json["lastUsedAt"], serde_json::Value::Null);
        assert_eq!(json["revokedAt"], serde_json::Value::Null);
        let rendered = json.to_string();
        assert!(!rendered.contains("tokenHash"));
        assert!(!rendered.contains("rawToken"));
        assert!(!rendered.contains("ts_tok_"));
    }

    #[test]
    fn created_token_carries_the_raw_secret_once_and_summary_omits_it() {
        let database = test_database();
        let created = create_mcp_token_in_database(
            &database,
            "Headless laptop",
            McpAccessLevel::ReadOrganize,
            Some(vec!["me@example.com".to_string()]),
        )
        .unwrap();
        assert!(
            created
                .raw_token
                .starts_with(crate::mcp::policy::TOKEN_PREFIX),
            "raw token uses the ts_tok_ prefix"
        );
        let created_json = serde_json::to_value(&created).unwrap();
        assert!(created_json["rawToken"]
            .as_str()
            .unwrap()
            .starts_with(crate::mcp::policy::TOKEN_PREFIX));
        // The summary inside the same payload carries no secret or hash.
        let summary_json = created_json["token"].clone();
        let rendered = summary_json.to_string();
        assert!(!rendered.contains("tokenHash"));
        assert!(!rendered.contains(&created.raw_token));
        assert_eq!(summary_json["accessLevel"], "read_organize");

        // Listing returns the same metadata-only summary.
        let listed = database.list_mcp_tokens().unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].id, created.token.id);
        assert!(!serde_json::to_value(&listed[0])
            .unwrap()
            .to_string()
            .contains(&created.raw_token));
    }

    #[test]
    fn proposal_list_filter_defaults_to_pending_and_scopes_account() {
        let filter = proposal_list_filter(None, None).unwrap();
        assert_eq!(filter.state, "pending");
        assert_eq!(filter.account_ids, None);
        assert_eq!(filter.limit, 200);
        assert_eq!(filter.offset, 0);

        let scoped = proposal_list_filter(Some("you@example.com".to_string()), None).unwrap();
        assert_eq!(scoped.state, "pending");
        assert_eq!(
            scoped.account_ids,
            Some(vec!["you@example.com".to_string()])
        );

        for state in ["pending", "resolved", "all"] {
            let filter = proposal_list_filter(None, Some(state.to_string())).unwrap();
            assert_eq!(filter.state, state);
        }
    }

    #[test]
    fn proposal_list_filter_refuses_unknown_state() {
        let refused = proposal_list_filter(None, Some("everything".to_string()));
        assert!(refused.is_err());
        let refused = proposal_list_filter(None, Some("".to_string()));
        assert!(refused.is_err());
    }

    #[test]
    fn proposal_list_filter_scopes_rows_to_one_account() {
        let database = test_database();
        let stage = |account_id: &str, title: &str| {
            database
                .create_mcp_proposal(&crate::db::mcp_proposals::NewMcpProposal {
                    kind: crate::db::mcp_proposals::McpProposalKind::SendDraft,
                    account_id: account_id.to_string(),
                    client_name: "Test Client".to_string(),
                    client_version: "1.0".to_string(),
                    token_id: None,
                    token_label: None,
                    title: title.to_string(),
                    summary: "A staged proposal".to_string(),
                    reason: None,
                    payload_json: serde_json::json!({ "draftId": "d1", "revision": 1 }),
                })
                .unwrap()
        };
        stage("you@example.com", "Mine");
        stage("work@example.com", "Theirs");

        let filter = proposal_list_filter(Some("you@example.com".to_string()), None).unwrap();
        let listed = database.list_mcp_proposals(&filter).unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].title, "Mine");

        let filter = proposal_list_filter(None, None).unwrap();
        let listed = database.list_mcp_proposals(&filter).unwrap();
        assert_eq!(listed.len(), 2);
    }

    #[test]
    fn proposal_id_validation_refuses_blank_and_overlong() {
        assert!(validate_proposal_id("proposal-1").is_ok());
        assert!(validate_proposal_id("").is_err());
        assert!(validate_proposal_id("   ").is_err());
        let overlong = "x".repeat(crate::mcp::policy::MAX_APPROVAL_ID_CHARS + 1);
        assert!(validate_proposal_id(&overlong).is_err());
        let at_limit = "x".repeat(crate::mcp::policy::MAX_APPROVAL_ID_CHARS);
        assert!(validate_proposal_id(&at_limit).is_ok());
    }

    #[test]
    fn creating_a_token_refuses_read_organize_send() {
        let database = test_database();
        let refused = create_mcp_token_in_database(
            &database,
            "sender",
            McpAccessLevel::ReadOrganizeSend,
            None,
        );
        assert!(refused.is_err());
        // Nothing was stored for the refused grant.
        assert!(database.list_mcp_tokens().unwrap().is_empty());
    }
}
