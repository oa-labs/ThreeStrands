//! Tauri commands for Settings → Connected Assistants.
//! Device-local security grants; never exported or replicated.

use std::collections::BTreeSet;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, State};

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
/// whatever the caller sent.
#[tauri::command]
pub(crate) async fn mcp_save_settings(
    settings: McpSettings,
    state: State<'_, AppState>,
    slot: State<'_, Arc<McpHostSlot>>,
) -> AppResult<McpSettings> {
    let database = state.database.clone();
    let stored = run_database_task(move || save_keeping_enabled(&database, settings)).await?;
    slot.update_settings(stored.clone());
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
    app: AppHandle,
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
        events: Some(Arc::new(crate::runtime_events::TauriEventSink::new(
            app.clone(),
        ))),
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
}

#[tauri::command(async)]
pub(crate) fn mcp_setup_info() -> AppResult<McpSetupInfo> {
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

    Ok(McpSetupInfo {
        executable_path,
        socket_path,
        pipe_name,
        is_windows: cfg!(windows),
        claude_desktop_installed: bundle::detect_claude_desktop().is_some(),
    })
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
#[tauri::command(async)]
pub(crate) fn mcp_add_to_claude_desktop(app: AppHandle) -> AppResult<McpClaudeDesktopInstall> {
    use tauri_plugin_opener::OpenerExt;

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
        let result = app.opener().open_path(
            bundle_path.to_string_lossy().into_owned(),
            Some(claude_app.to_string_lossy().into_owned()),
        );
        #[cfg(not(target_os = "macos"))]
        let result = app
            .opener()
            .open_path(bundle_path.to_string_lossy().into_owned(), None::<&str>);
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
    app: AppHandle,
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
                events: Some(Arc::new(crate::runtime_events::TauriEventSink::new(app))),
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
        };
        let json = serde_json::to_value(&info).unwrap();
        assert_eq!(json["executablePath"], "/bin/threestrands");
        assert_eq!(json["isWindows"], false);
        assert_eq!(json["claudeDesktopInstalled"], true);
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
