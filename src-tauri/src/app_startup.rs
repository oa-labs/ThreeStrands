use std::{path::Path, sync::Arc};

use tauri::Manager;

use crate::{
    ai, auth::AuthConfig, correspondence::Correspondence, db::Database, models::AiActivity,
    recording::runtime::RecordingRuntime, replicated_sync::ReplicatedSync,
};

pub(super) fn register_ai_usage_recorder(database: Arc<Database>) {
    ai::set_usage_recorder(Arc::new(move |event| {
        let day = chrono::Local::now().format("%Y-%m-%d").to_string();
        if let Err(error) = database.record_ai_usage(
            &day,
            event.provider.id(),
            &event.model,
            event.input_tokens,
            event.output_tokens,
            event.cache_read_input_tokens,
            event.cache_creation_input_tokens,
            event.cost_usd,
        ) {
            log::warn!(target: "ai_provider", "could not record AI usage: {error}");
        }
        let to_i64 = |value: u64| i64::try_from(value).unwrap_or(i64::MAX);
        let purpose = event
            .purpose
            .clone()
            .unwrap_or_else(|| ai::RequestPurpose::new("other"));
        let entry = AiActivity {
            at: chrono::Utc::now().to_rfc3339(),
            feature: purpose.feature.to_string(),
            provider: event.provider.id().to_string(),
            model: event.model.clone(),
            subject: purpose.subject,
            message_count: purpose
                .message_count
                .map(|count| i64::try_from(count).unwrap_or(i64::MAX)),
            input_tokens: to_i64(event.total_input_tokens()),
            output_tokens: to_i64(event.output_tokens),
        };
        if let Err(error) = database.record_ai_activity(&entry) {
            log::warn!(target: "ai_provider", "could not record AI activity: {error}");
        }
    }));
}

/// Manages the Connected Assistants listener and starts it when enabled.
/// A bind failure is logged without blocking app startup.
pub(super) fn setup_mcp_host(
    app: &mut tauri::App,
    data_dir: &Path,
    database: &Arc<Database>,
    auth_config: &AuthConfig,
    correspondence: &Correspondence,
    recording: &Arc<RecordingRuntime>,
    replicated_sync: &ReplicatedSync,
) {
    let mcp_settings = match database.mcp_settings() {
        Ok(settings) => settings,
        Err(error) => {
            log::warn!(target: "mcp", "could not read mcp settings: {error}");
            crate::db::mcp::McpSettings::default()
        }
    };
    let slot = std::sync::Arc::new(crate::mcp::host::McpHostSlot::new(
        data_dir.to_path_buf(),
        mcp_settings.clone(),
    ));
    if mcp_settings.enabled {
        let base = crate::mcp::host::BaseContext {
            database: database.clone(),
            correspondence: correspondence.clone(),
            auth_config: auth_config.clone(),
            recording: Some(recording.clone()),
            app_handle: Some(app.handle().clone()),
            replicated_sync: Some(replicated_sync.clone()),
            settings: std::sync::Arc::new(std::sync::RwLock::new(mcp_settings.clone())),
            // The slot adopts its shared registry over this placeholder.
            approvals: std::sync::Arc::new(crate::mcp::approval::ApprovalRegistry::new()),
        };
        // `setup_app` is synchronous; the start itself is quick
        // (one bind), so hand it to the runtime and keep setup moving.
        let slot_for_start = slot.clone();
        tauri::async_runtime::spawn(async move {
            if let Err(error) = slot_for_start.set_enabled(true, base).await {
                log::warn!(target: "mcp", "could not start MCP listener: {error}");
            }
        });
    }
    app.manage(slot);
}
