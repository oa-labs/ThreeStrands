//! Mail accounts: Google sign-in, IMAP setup and settings, and removal.

#[path = "accounts/switch_to_imap.rs"]
pub(crate) mod switch_to_imap;

use crate::auth::{AccountAuth, GoogleConnection, ImapCredential, OAuthProvider};
use crate::credentials::ImapPassword;
use crate::db::Database;
use crate::models::{Account, AuthStatus, MailProviderKind, SyncStatus};
use tauri::{Manager, State};

// Phase 2 Slice 2 account-setup surface (autodiscovery, cert probe,
// non-secret settings, test-and-save). The provider connection/sync types
// stay in `provider::imap`.
use crate::provider::imap;
use crate::provider::imap::ImapSession as _;

use crate::auth;
use crate::{
    authorize_interactively, catalogued_mail_provider, log_failure, record_local_entity_write_with,
    resolve_account, run_database_task, spawn_synced_account, AccountRegistry, AppError, AppResult,
    AppState, ConnectedAccount,
};

/// Once an account change starts it must finish its durable write and
/// either replace or resume the poller, even if the caller is cancelled.
pub(super) async fn run_account_change<T: Send + 'static>(
    operation: impl std::future::Future<Output = AppResult<T>> + Send + 'static,
) -> AppResult<T> {
    tokio::spawn(operation)
        .await
        .map_err(|error| AppError::message(format!("Account change interrupted: {error}")))?
}

pub(super) fn record_mail_account_with(
    database: &Database,
    replicated: &crate::replicated_sync::ReplicatedSync,
    account: &Account,
) -> AppResult<()> {
    let fields = database.is_gmail_imap_conversion(&account.email)?.then(|| {
        ["email", "displayName", "nickname", "color", "sortOrder"]
            .into_iter()
            .map(String::from)
            .collect()
    });
    record_local_entity_write_with(
        database,
        replicated,
        threestrands_sync_protocol::EntityType::MailAccount,
        &account.email.to_ascii_lowercase(),
        &serde_json::json!({
            "email": account.email,
            "displayName": account.display_name,
            "nickname": account.nickname,
            "color": account.color,
            "provider": database.replicated_mail_provider(account)?,
            "sortOrder": account.sort_order,
        }),
        fields,
    )
}

#[tauri::command]
pub(crate) async fn google_auth_status(state: State<'_, AppState>) -> AppResult<AuthStatus> {
    let primary = {
        let database = state.database.clone();
        run_database_task(move || Ok::<_, crate::db::DatabaseError>(database.primary_account_id()))
            .await?
    };
    let auth = resolve_account(&state, Some(&primary), |account| account.auth.clone()).await;
    if let Ok(auth) = &auth {
        auth.prime().await;
    }
    let gmail_configured = state.auth_config.has_gmail_oauth();
    let calendar_configured = state.auth_config.has_google_calendar_oauth();
    Ok(AuthStatus {
        configured: gmail_configured || calendar_configured,
        connected: auth.is_ok_and(|auth| auth.available()),
        calendar_connected: {
            let database = state.database.clone();
            run_database_task(move || database.has_connected_calendar_account())
                .await
                .unwrap_or(false)
        },
        gmail_configured,
        calendar_configured,
        bundled_calendar: state.auth_config.has_bundled_calendar(),
        env_override: state.auth_config.has_env_override(),
        microsoft_oauth_configured: state.auth_config.has_microsoft_oauth(),
        bundled_microsoft: state.auth_config.has_bundled_microsoft(),
    })
}

#[tauri::command]
pub(crate) async fn connect_google(
    state: State<'_, AppState>,
    app: tauri::AppHandle,
) -> AppResult<SyncStatus> {
    let needs_placeholder = {
        let database = state.database.clone();
        let is_default_storage = state.active_profile.is_default_storage;
        run_database_task(move || -> AppResult<bool> {
            Ok(!is_default_storage && database.list_accounts()?.is_empty())
        })
        .await?
    };
    if needs_placeholder {
        ensure_placeholder_account(&state, app).await;
    }
    let primary = {
        let database = state.database.clone();
        run_database_task(move || Ok::<_, crate::db::DatabaseError>(database.primary_account_id()))
            .await?
    };
    let (auth, service) = resolve_account(&state, Some(&primary), |account| {
        (account.auth.clone(), account.sync.clone())
    })
    .await
    .map_err(|_| OAuthProvider::Google.not_configured())?;
    authorize_interactively(&state, auth.require_oauth_credential()?).await?;
    // Rekeys the placeholder registry entry onto the real address as a side
    // effect, so the account is addressable by email from here on.
    log_failure(
        "refreshing account identity",
        state.correspondence.refresh_identity().await,
    );
    service.sync().await.map_err(AppError::from)
}

#[tauri::command]
pub(crate) async fn disconnect_google(
    state: State<'_, AppState>,
    app: tauri::AppHandle,
) -> AppResult<()> {
    let primary = {
        let database = state.database.clone();
        run_database_task(move || Ok::<_, crate::db::DatabaseError>(database.primary_account_id()))
            .await?
    };
    remove_account(primary, app).await
}

#[tauri::command]
pub(crate) async fn list_accounts(state: State<'_, AppState>) -> AppResult<Vec<Account>> {
    let database = state.database.clone();
    let auth_config = state.auth_config.clone();
    run_database_task(move || {
        let mut accounts = database.list_accounts()?;
        for account in &mut accounts {
            if MailProviderKind::parse(&account.provider) == Some(MailProviderKind::Gmail) {
                let missing = auth_config
                    .gmail_app_for(account.oauth_client_id.as_deref())
                    .is_err();
                account.oauth_client_missing = missing;
                if account.oauth_client_id.is_none() && auth_config.has_env_override() {
                    account.oauth_client_name = Some("Environment OAuth client".to_string());
                }
                if missing && account.on_this_device {
                    account.status = "needs_reauth".to_string();
                }
            } else {
                enrich_microsoft_imap_account(&auth_config, account);
            }
        }
        Ok::<_, crate::db::DatabaseError>(accounts)
    })
    .await
}

/// Marks a Microsoft OAuth IMAP account whose Entra client is unavailable
/// on this device (the IMAP counterpart of the Gmail branch in
/// `list_accounts`): missing client, `needs_reauth` status when set up
/// here, and the built-in client's display name when the account is bound
/// to it implicitly. Password IMAP and Gmail accounts are untouched.
fn enrich_microsoft_imap_account(auth_config: &auth::AuthConfig, account: &mut Account) {
    if MailProviderKind::parse(&account.provider) != Some(MailProviderKind::Imap) {
        return;
    }
    if account.imap_auth_method != Some(imap::ImapAuthMethod::MicrosoftOAuth) {
        return;
    }
    let missing = auth_config
        .microsoft_app_for(account.oauth_client_id.as_deref())
        .is_err();
    account.oauth_client_missing = missing;
    if missing && account.on_this_device {
        account.status = "needs_reauth".to_string();
    }
    if account.oauth_client_id.is_none()
        && account.oauth_client_name.is_none()
        && auth_config.has_bundled_microsoft()
    {
        account.oauth_client_name = Some("Built-in Microsoft OAuth client".to_string());
    }
}

fn is_microsoft_imap_disabled_error(error: &crate::provider::ProviderError) -> bool {
    matches!(
        error,
        crate::provider::ProviderError::InvalidOperation(message)
            | crate::provider::ProviderError::OperationRefused(message)
            if message
                .to_ascii_lowercase()
                .contains("user is authenticated but not connected")
    )
}

/// Plain-language IMAP setup/connect errors for a Microsoft OAuth account.
/// Detects Exchange Online's post-auth IMAP-disabled refusal and never
/// describes an OAuth rejection as a username/password problem.
pub(super) fn microsoft_oauth_imap_plain_language(
    error: &crate::provider::ProviderError,
) -> String {
    if is_microsoft_imap_disabled_error(error) {
        return "Microsoft sign-in succeeded, but IMAP access is disabled for this mailbox \
                or blocked by an organization policy. Enable IMAP in Microsoft 365 admin \
                center (Users → Active users → Mail → Manage email apps → IMAP, or \
                Set-CASMailbox -ImapEnabled $true) and check any Conditional Access \
                policies, then try again."
            .to_string();
    }
    match error {
        crate::provider::ProviderError::ReauthenticationRequired(_)
        | crate::provider::ProviderError::Authentication(_) => {
            "The IMAP server rejected the Microsoft sign-in. Check that IMAP access is \
             enabled for this mailbox (Microsoft 365 admin center → Mail → Manage email \
             apps → IMAP) and that your organization granted consent for \
             IMAP.AccessAsUser.All, then try again."
                .to_string()
        }
        other => imap::plain_language(other),
    }
}

/// Plain-language SMTP setup errors for a Microsoft OAuth account after IMAP
/// has already succeeded. Never blames IMAP for an SMTP rejection.
pub(super) fn microsoft_oauth_smtp_plain_language(
    error: &crate::provider::ProviderError,
) -> String {
    if matches!(
        error,
        crate::provider::ProviderError::OperationRefused(message)
            if message == imap::SMTP_AUTH_DISABLED_ERROR
    ) {
        return "Microsoft sign-in and IMAP connected, but Authenticated SMTP is disabled \
                for this mailbox or organization (535 5.7.139). Enable Authenticated SMTP \
                in Microsoft 365 admin center (Users → Active users → Mail → Manage email \
                apps → Authenticated SMTP, or Set-CASMailbox \
                -SmtpClientAuthenticationDisabled $false). Note: Microsoft 365 Security \
                Defaults disables Authenticated SMTP tenant-wide."
            .to_string();
    }
    match error {
        crate::provider::ProviderError::ReauthenticationRequired(_)
        | crate::provider::ProviderError::Authentication(_) => {
            "Microsoft sign-in and IMAP connected, but the outgoing SMTP server rejected \
             the sign-in. Check that Authenticated SMTP is enabled for this mailbox or \
             organization (Microsoft 365 admin center → Mail → Manage email apps → \
             Authenticated SMTP, or Set-CASMailbox -SmtpClientAuthenticationDisabled \
             $false) and that consent was granted for SMTP.Send."
                .to_string()
        }
        other => imap::plain_language(other),
    }
}

/// Plain-language setup/session errors for a Microsoft OAuth IMAP account.
pub(super) fn microsoft_oauth_plain_language(error: &crate::provider::ProviderError) -> String {
    microsoft_oauth_imap_plain_language(error)
}

/// The wire credential for one saved IMAP account: its keychain password,
/// or a freshly fetched Microsoft access token from its OAuth credential.
pub(super) async fn imap_wire_auth_for_credential(
    credential: &ImapCredential,
    username: &str,
) -> AppResult<imap::ImapWireAuth> {
    match credential.oauth_credential() {
        Some(oauth) => {
            let token = oauth.access_token().await.map_err(|error| match error {
                auth::AccessTokenError::ReauthenticationRequired(message) => {
                    AppError::message(format!(
                        "Microsoft sign-in needs attention: {message} Reconnect the account to continue."
                    ))
                }
                auth::AccessTokenError::Transient(message) => AppError::message(format!(
                    "Could not refresh Microsoft sign-in. Try again in a moment. ({message})"
                )),
            })?;
            Ok(imap::ImapWireAuth::oauth(username.to_string(), token))
        }
        None => Ok(imap::ImapWireAuth::password(
            username.to_string(),
            credential.load()?.imap,
        )),
    }
}

/// Open an authenticated IMAP session for a saved account, password or
/// Microsoft OAuth alike, from its stored pinned settings. Shared by
/// mailbox discovery and the mapping commit's Archive creation.
pub(super) async fn open_saved_imap_session(
    database: &std::sync::Arc<Database>,
    auth_config: &auth::AuthConfig,
    email: &str,
    settings: &imap::ImapAccountSettings,
) -> AppResult<imap::ConnectedSession> {
    let database_for_client = database.clone();
    let email_for_client = email.to_string();
    let client_id =
        run_database_task(move || database_for_client.account_oauth_client_id(&email_for_client))
            .await?;
    let auth = auth_config.imap_account_for(email, settings.auth_method, client_id.as_deref())?;
    let AccountAuth::Imap(credential) = &auth else {
        return Err("expected an IMAP credential for an IMAP account".into());
    };
    match settings.auth_method {
        imap::ImapAuthMethod::Password => {
            let credential = credential.clone();
            let password = run_database_task(move || Ok::<_, String>(credential.load()?.imap))
                .await
                .map_err(AppError::from)?;
            imap::connect_with_settings(settings, &password)
                .await
                .map_err(|error| AppError::message(imap::plain_language(&error)))
        }
        imap::ImapAuthMethod::MicrosoftOAuth => {
            let wire = imap_wire_auth_for_credential(credential, &settings.imap_username).await?;
            imap::connect_with_settings_and_auth(settings, &wire)
                .await
                .map_err(|error| AppError::message(microsoft_oauth_plain_language(&error)))
        }
    }
}

/// Signs in a new mail account through `provider`'s OAuth flow. Callers
/// that predate provider choice omit it and get Gmail, the only provider
/// they could have meant.
#[tauri::command]
pub(crate) async fn add_account(
    provider: Option<MailProviderKind>,
    oauth_client_id: Option<String>,
    state: State<'_, AppState>,
    app: tauri::AppHandle,
) -> AppResult<Account> {
    let provider = provider.unwrap_or(MailProviderKind::Gmail);
    let client_id = oauth_client_id
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned);
    let auth = state
        .auth_config
        .pending_mail_account_with_client(provider, client_id.as_deref())?;
    let email = authorize_interactively(&state, auth.require_oauth_credential()?).await?;
    run_account_change(async move {
        let state = app.state::<AppState>();
        let account = {
            let database = state.database.clone();
            let email_for_adopt = email.clone();
            run_database_task(move || {
                database.adopt_mail_account_with_client(
                    &email_for_adopt,
                    provider,
                    client_id.as_deref(),
                )
            })
            .await?
        };
        let connected = spawn_synced_account(state.database.clone(), auth, true, app.clone());
        if let Some(previous) = state.accounts.lock().await.insert(email, connected) {
            previous.poll_task.abort();
        }
        let database = state.database.clone();
        let replicated = state.replicated_sync.clone();
        let account_for_record = account.clone();
        run_database_task(move || {
            record_mail_account_with(&database, &replicated, &account_for_record)
        })
        .await?;
        Ok(account)
    })
    .await
}

/// Autodiscover IMAP/SMTP settings for an email address. Returns `None` when
/// no HTTPS source answers, which the UI treats as "fall through to manual
/// setup" — a first-class path, since Proton Bridge and self-hosted servers
/// cannot be discovered from the email domain. The discovery fetches are
/// SSRF-filtered and HTTPS-only (see `provider::imap::discovery`); the final
/// user-chosen host is NOT filtered — that happens in `test_and_save_imap`.
#[tauri::command]
pub(crate) async fn discover_imap_settings(
    email: String,
) -> AppResult<Option<imap::DiscoveryResult>> {
    imap::discover(&email).await.map_err(AppError::from)
}

/// Probe a user-entered IMAP server's certificate WITHOUT logging in, for the
/// cert-trust step. Surfaces the leaf's subject / issuer / SHA-256 fingerprint
/// and whether it already chains to a public root (so no pin is needed). The
/// SSRF filter deliberately does NOT apply here: the host was entered by the
/// user, so a LAN / Bridge / `127.0.0.1` server must be reachable.
#[tauri::command]
pub(crate) async fn probe_imap_certificate(
    host: String,
    port: u16,
    security: imap::SecurityMode,
) -> AppResult<imap::CertificateProbe> {
    imap::probe_imap_certificate(&host, port, security)
        .await
        .map_err(|error| AppError::message(imap::plain_language(&error)))
}

#[tauri::command]
pub(crate) async fn probe_smtp_certificate(
    host: String,
    port: u16,
    security: imap::SecurityMode,
) -> AppResult<imap::CertificateProbe> {
    imap::probe_smtp_certificate(&host, port, security)
        .await
        .map_err(|error| AppError::message(imap::plain_language(&error)))
}

/// The payload the IMAP setup form sends for "test and save".
#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ImapSetupRequest {
    email: String,
    imap_host: String,
    imap_port: u16,
    imap_security: imap::SecurityMode,
    imap_username: String,
    imap_password: String,
    smtp_host: String,
    smtp_port: u16,
    smtp_security: imap::SecurityMode,
    smtp_username: String,
    /// `None` when SMTP shares the IMAP password (the common case).
    smtp_password: Option<String>,
    /// The SHA-256 fingerprint the user chose to trust at the cert step, if
    /// the server was not already CA-trusted. Hex (any separators).
    imap_pinned_fingerprint: Option<String>,
    smtp_pinned_fingerprint: Option<String>,
    /// Whether this account stores user labels as keywords or label folders;
    /// decided from the server's PERMANENTFLAGS at the cert/test step.
    label_storage: imap::LabelStorage,
    /// Container mailbox for label-folder mode.
    label_container: Option<String>,
}

struct MailServerProbe<'a> {
    host: &'a str,
    port: u16,
    security: imap::SecurityMode,
    pin: Option<imap::Sha256Fingerprint>,
    username: &'a str,
}

async fn test_imap_and_smtp(
    incoming: MailServerProbe<'_>,
    outgoing: MailServerProbe<'_>,
    password: &ImapPassword,
) -> AppResult<()> {
    let connection_error = |error| AppError::message(imap::plain_language(&error));
    imap::test_imap(
        incoming.host,
        incoming.port,
        incoming.security,
        incoming.pin,
        incoming.username,
        &password.imap,
    )
    .await
    .map_err(connection_error)?;
    // SMTP authenticates without sending mail.
    imap::test_smtp(
        outgoing.host,
        outgoing.port,
        outgoing.security,
        outgoing.pin,
        outgoing.username,
        password.smtp.as_deref().unwrap_or(&password.imap),
    )
    .await
    .map_err(connection_error)
}

/// Restore the previous keychain entry if the database write fails after a
/// successful credential replacement.
fn persist_with_imap_password<T>(
    credential: &ImapCredential,
    replacement: Option<&ImapPassword>,
    previous: Option<&ImapPassword>,
    persist: impl FnOnce() -> AppResult<T>,
) -> AppResult<T> {
    let Some(replacement) = replacement else {
        return persist();
    };
    credential.save(replacement)?;
    persist().inspect_err(|_| {
        let _ = match previous {
            Some(password) => credential.save(password),
            None => credential.disconnect(),
        };
    })
}

/// Test the entered IMAP + SMTP settings over the wire, and on success adopt
/// the account, persist its non-secret settings, and store the password in the
/// keychain. Nothing is written until BOTH the IMAP login and the SMTP AUTH
/// dry-run succeed, so a failed test leaves no half-made account.
///
/// SSRF note: the user-entered mail host is used directly here, deliberately
/// NOT through `net_safety`'s SSRF filter — a LAN server, a self-hosted box,
/// or Proton Bridge on `127.0.0.1` MUST connect (`docs/imap-design.md`,
/// "Account setup", final paragraph). The SSRF filter only guards the
/// autodiscovery HTTPS fetches, which are driven by the email domain.
#[tauri::command]
pub(crate) async fn test_and_save_imap_account(
    mut request: ImapSetupRequest,
    state: State<'_, AppState>,
) -> AppResult<Account> {
    {
        let database = state.database.clone();
        let email_for_checks = request.email.clone();
        let catalogued = run_database_task(move || -> AppResult<Option<String>> {
            let resolved = database.catalogued_account_email(&email_for_checks)?;
            let effective = resolved.as_deref().unwrap_or(&email_for_checks);
            if database
                .get_account(effective)?
                .is_some_and(|account| account.provider != MailProviderKind::Imap.as_str())
            {
                return Err(
                    "This address is already set up with a different mail connection.".into(),
                );
            }
            Ok(resolved)
        })
        .await?;
        if let Some(email) = catalogued {
            request.email = email;
        }
    }
    let imap_pinned = match &request.imap_pinned_fingerprint {
        Some(hex) => Some(imap::parse_sha256_fingerprint(hex)?),
        None => None,
    };
    let smtp_pinned = match &request.smtp_pinned_fingerprint {
        Some(hex) => Some(imap::parse_sha256_fingerprint(hex)?),
        None => None,
    };
    let password = ImapPassword {
        imap: request.imap_password.clone(),
        smtp: request.smtp_password.clone(),
    };
    test_imap_and_smtp(
        MailServerProbe {
            host: &request.imap_host,
            port: request.imap_port,
            security: request.imap_security,
            pin: imap_pinned,
            username: &request.imap_username,
        },
        MailServerProbe {
            host: &request.smtp_host,
            port: request.smtp_port,
            security: request.smtp_security,
            pin: smtp_pinned,
            username: &request.smtp_username,
        },
        &password,
    )
    .await?;

    let guard = state.correspondence.gate.clone().write_owned().await;
    let auth_config = state.auth_config.clone();
    let database = state.database.clone();
    let replicated = state.replicated_sync.clone();
    run_database_task(move || -> AppResult<Account> {
        let _guard = guard;
        let auth = auth_config.mail_account(MailProviderKind::Imap, &request.email)?;
        let AccountAuth::Imap(credential) = &auth else {
            return Err("expected an IMAP credential for an IMAP account".into());
        };
        let previous_password = credential.load().ok();
        let account = persist_with_imap_password(
            credential,
            Some(&password),
            previous_password.as_ref(),
            || save_tested_imap_settings(&database, &request, imap_pinned, smtp_pinned),
        )?;
        // Polling starts when the mapping review finishes.
        record_mail_account_with(&database, &replicated, &account)?;
        Ok(account)
    })
    .await
}

// Persist first; finish_imap_account_setup activates the saved account after
// mapping review (including its skip path).
fn save_tested_imap_settings(
    database: &Database,
    request: &ImapSetupRequest,
    imap_pinned: Option<imap::Sha256Fingerprint>,
    smtp_pinned: Option<imap::Sha256Fingerprint>,
) -> AppResult<Account> {
    let mut pinned_fingerprints = std::collections::BTreeMap::new();
    if let Some(fp) = imap_pinned {
        pinned_fingerprints.insert(
            imap::host_port_key(&request.imap_host, request.imap_port),
            fp.to_hex(),
        );
    }
    if let Some(fp) = smtp_pinned {
        pinned_fingerprints.insert(
            imap::host_port_key(&request.smtp_host, request.smtp_port),
            fp.to_hex(),
        );
    }
    let settings = imap::ImapAccountSettings {
        imap_host: request.imap_host.clone(),
        imap_port: request.imap_port,
        imap_security: request.imap_security,
        imap_username: request.imap_username.clone(),
        smtp_host: request.smtp_host.clone(),
        smtp_port: request.smtp_port,
        smtp_security: request.smtp_security,
        smtp_username: request.smtp_username.clone(),
        mailbox_overrides: std::collections::BTreeMap::new(),
        archive_mailbox: None,
        label_storage: request.label_storage,
        label_container: request.label_container.clone(),
        identities: vec![imap::Identity {
            address: request.email.clone(),
            display_name: None,
            ..Default::default()
        }],
        pinned_fingerprints,
        server_saves_sent: false,
        attachment_download_mode: imap::AttachmentDownloadMode::default(),
        auth_method: imap::ImapAuthMethod::Password,
    };

    Ok(database.adopt_tested_imap_account_with_client(&request.email, &settings, None)?)
}

/// Discover a set-up IMAP account's mailboxes and propose a special-use
/// mapping (Phase 2 Slice 3). Reconnects with the account's stored, pinned
/// settings and keychain password, runs a plain `LIST`, EXAMINEs each
/// selectable mailbox read-only to persist the `imap_mailboxes` catalog, and
/// returns the proposed role → mailbox mapping for the user to confirm on the
/// mapping screen. Nothing in the settings row is written here — that is the
/// confirm step (`commit_imap_mailbox_mapping`). Read-only on the server.
#[tauri::command]
pub(crate) async fn discover_imap_mailboxes(
    email: String,
    state: State<'_, AppState>,
) -> AppResult<imap::MailboxMapping> {
    let settings = {
        let database = state.database.clone();
        let email_for_reads = email.clone();
        run_database_task(move || -> AppResult<_> {
            Ok(database
                .imap_account_settings(&email_for_reads)?
                .ok_or_else(|| "This account has no saved IMAP settings.".to_string())?)
        })
        .await?
    };
    let session =
        open_saved_imap_session(&state.database, &state.auth_config, &email, &settings).await?;
    let store = imap::ImapStateStore::new(state.database.clone(), email.clone());
    let mapping: AppResult<imap::MailboxMapping> =
        imap::with_session(session, |mut session| async move {
            let session = &mut *session;
            session
                .capabilities()
                .await
                .map_err(|error| AppError::message(imap::plain_language(&error)))?;
            let store_for_labels = store.clone();
            let native_labels = session.supports_label_extensions();
            crate::run_database_task(move || store_for_labels.set_native_labels(native_labels))
                .await?;
            imap::discover_and_persist(session, &store)
                .await
                .map(|mut mapping| {
                    mapping.label_archive = session.supports_label_extensions()
                        && mapping
                            .selectable
                            .iter()
                            .any(|entry| entry.special_use.as_deref() == Some("\\All"));
                    mapping
                })
                .map_err(|error| AppError::message(imap::plain_language(&error)))
        })
        .await;
    mapping
}

/// The confirmed/edited mapping the user committed on the mapping screen.
/// `archive` names the Archive mailbox (or `createArchive` requests a new one);
/// `mailboxOverrides` carries the other confirmed role → mailbox choices by
/// role key (`sent`, `trash`, …); `labelContainer` updates the label-folder
/// container if the user changed it.
#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ImapMailboxMappingCommit {
    email: String,
    /// The chosen Archive mailbox name, if an existing one was selected.
    archive: Option<String>,
    /// Create a new Archive mailbox with this name instead of choosing one.
    create_archive: Option<String>,
    /// Confirmed role → mailbox-name choices, keyed by `MailboxRole::key`.
    #[serde(default)]
    mailbox_overrides: std::collections::BTreeMap<String, String>,
    /// Updated label-folder container mailbox, if changed.
    label_container: Option<String>,
}

impl ImapMailboxMappingCommit {
    fn archive_choice(&self) -> AppResult<&str> {
        self.create_archive
            .as_deref()
            .filter(|name| !name.is_empty())
            .or(self.archive.as_deref().filter(|name| !name.is_empty()))
            .ok_or_else(|| AppError::message("Choose an Archive mailbox or create one."))
    }
}

fn save_imap_mailbox_mapping(
    database: &Database,
    mut settings: imap::ImapAccountSettings,
    commit: ImapMailboxMappingCommit,
    label_archive: bool,
) -> AppResult<()> {
    // Mailbox names are opaque server identifiers. Only the empty string is
    // a cleared choice; whitespace can be part of an existing mailbox name.
    settings.archive_mailbox = match commit.archive_choice() {
        Ok(choice) => Some(choice.to_string()),
        Err(_) if label_archive => None,
        Err(error) => return Err(error),
    };
    for (role_key, mailbox) in commit.mailbox_overrides {
        if mailbox.is_empty() {
            settings.mailbox_overrides.remove(&role_key);
        } else {
            settings.mailbox_overrides.insert(role_key, mailbox);
        }
    }
    settings.label_container = commit.label_container.filter(|name| !name.is_empty());
    database.save_imap_account_settings(&commit.email, &settings)?;
    Ok(())
}

/// Persist the user's confirmed mailbox mapping into the account's settings
/// row (Phase 2 Slice 3): the Archive choice, the per-role overrides, and the
/// label-folder container. When the user asked to create a new Archive
/// mailbox, this is the ONE place Slice 3 creates a mailbox — a `CREATE` with
/// the design's `TRYCREATE` create-then-retry tolerance — before recording it
/// as the Archive override.
#[tauri::command]
pub(crate) async fn commit_imap_mailbox_mapping(
    commit: ImapMailboxMappingCommit,
    state: State<'_, AppState>,
) -> AppResult<()> {
    let settings = {
        let database = state.database.clone();
        let email_for_read = commit.email.clone();
        run_database_task(move || -> AppResult<_> {
            Ok(database
                .imap_account_settings(&email_for_read)?
                .ok_or_else(|| "This account has no saved IMAP settings.".to_string())?)
        })
        .await?
    };

    // Resolve the Archive mailbox: an explicit create wins (and actually
    // creates it on the server), otherwise the chosen existing mailbox.
    if commit.archive_choice().is_err() {
        // Never trust a frontend discovery hint to relax the mapping contract.
        // Re-check the live capability and the catalog's standard \All role.
        let session = open_saved_imap_session(
            &state.database,
            &state.auth_config,
            &commit.email,
            &settings,
        )
        .await?;
        let store = imap::ImapStateStore::new(state.database.clone(), &commit.email);
        let (checked, label_archive) = imap::with_session(session, |mut session| async move {
            let session = &mut *session;
            let checked = session.capabilities().await;
            let label_archive = if checked.is_ok() && session.supports_label_extensions() {
                let store_for_mailboxes = store.clone();
                let mailboxes =
                    crate::run_database_task(move || store_for_mailboxes.mailboxes()).await?;
                mailboxes
                    .iter()
                    .any(|mailbox| mailbox.special_use.as_deref() == Some("\\All"))
            } else {
                false
            };
            Ok::<_, AppError>((checked, label_archive))
        })
        .await?;
        checked.map_err(|error| AppError::message(imap::plain_language(&error)))?;
        let database = state.database.clone();
        return run_database_task(move || {
            save_imap_mailbox_mapping(&database, settings, commit, label_archive)
        })
        .await;
    }
    let archive = commit.archive_choice()?;
    if commit
        .create_archive
        .as_deref()
        .is_some_and(|name| !name.is_empty())
    {
        let session = open_saved_imap_session(
            &state.database,
            &state.auth_config,
            &commit.email,
            &settings,
        )
        .await?;
        imap::with_session(session, |mut session| async move {
            let session = &mut *session;
            imap::create_mailbox_tolerant(session, archive)
                .await
                .map_err(|error| AppError::message(imap::plain_language(&error)))
        })
        .await?;
    }

    let database = state.database.clone();
    run_database_task(move || save_imap_mailbox_mapping(&database, settings, commit, false)).await
}

/// Make a newly saved IMAP account usable without restarting the app. Both
/// mapping confirmation and skipping review finish through this command.
#[tauri::command]
pub(crate) async fn finish_imap_account_setup(
    email: String,
    state: State<'_, AppState>,
    app: tauri::AppHandle,
) -> AppResult<()> {
    let (auth_method, client_id) = {
        let database = state.database.clone();
        let email_for_check = email.clone();
        run_database_task(move || -> AppResult<_> {
            let provider = catalogued_mail_provider(&database, &email_for_check)?;
            if provider != MailProviderKind::Imap {
                return Err("This account is not an IMAP account.".into());
            }
            let settings = database
                .imap_account_settings(&email_for_check)?
                .ok_or_else(|| "This account has no saved IMAP settings.".to_string())?;
            let client_id = database.account_oauth_client_id(&email_for_check)?;
            Ok((settings.auth_method, client_id))
        })
        .await?
    };
    let auth = state
        .auth_config
        .imap_account_for(&email, auth_method, client_id.as_deref())?;
    register_finished_imap_account(&state.accounts, email, || {
        spawn_synced_account(state.database.clone(), auth, true, app)
    })
    .await;
    Ok(())
}

async fn register_finished_imap_account(
    accounts: &AccountRegistry,
    email: String,
    start: impl FnOnce() -> ConnectedAccount,
) {
    // A retry must not leave two pollers running. Restart an existing service
    // as well: an account added before this run may hold older role settings.
    let mut accounts = accounts.lock().await;
    if let Some(previous) = accounts.remove(&email) {
        previous.poll_task.abort();
    }
    accounts.insert(email, start());
}

/// The account's sending-related options for the Settings "Sending" panel
/// (IMAP accounts only). `identities` is the ordered send-as list WITH display
/// names (login first); `serverSavesSentOverride` is the exported user override
/// (`imap_account_settings.server_saves_sent`, true = never save a copy);
/// `sentCopyDetected` is this device's LOCAL detection result (`true` the
/// server saves its own copy, `false` it does not, `null` not yet decided).
/// No secret ever appears here.
#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ImapSendingOptions {
    identities: Vec<crate::provider::SendingIdentity>,
    server_saves_sent_override: bool,
    sent_copy_detected: Option<bool>,
}

/// One submitted sending-identity row from the Settings edit form.
#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SendingIdentityInput {
    address: String,
    #[serde(default)]
    display_name: Option<String>,
    reply_to: Option<String>,
    #[serde(default)]
    is_default: bool,
}

/// Load the IMAP settings for `account`, erroring clearly when the account is
/// not an IMAP account (no settings row) — shared by all four sending-option
/// commands so the "IMAP only" refusal is spelled once. The password is never
/// touched; only the non-secret settings row is read.
fn imap_settings_or_reject(
    database: &Database,
    account: &str,
) -> AppResult<imap::ImapAccountSettings> {
    database.imap_account_settings(account)?.ok_or_else(|| {
        AppError::message(format!(
            "{account} is not an IMAP account, so it has no sending settings."
        ))
    })
}

/// Read an IMAP account's sending options for the Settings panel. Refuses a
/// non-IMAP or unknown account (no settings row). Offline-safe.
#[tauri::command]
pub(crate) async fn get_imap_sending_options(
    account: String,
    state: State<'_, AppState>,
) -> AppResult<ImapSendingOptions> {
    let database = state.database.clone();
    run_database_task(move || -> AppResult<ImapSendingOptions> {
        let settings = imap_settings_or_reject(&database, &account)?;
        let identities = database.account_sending_identities(&account)?;
        let store = imap::ImapStateStore::new(database.clone(), account.clone());
        let sent_copy_detected = store.sent_copy_detection()?;
        Ok(ImapSendingOptions {
            identities,
            server_saves_sent_override: settings.server_saves_sent,
            sent_copy_detected,
        })
    })
    .await
}

/// Replace an IMAP account's sending identities. Validates STRICTLY (unlike
/// the lenient read builder): each address must pass envelope validation,
/// display names reject CR/LF/NUL and are length-capped, duplicates are
/// rejected, the login address stays first and cannot be removed, and the list
/// is capped at `IMAP_MAX_IDENTITIES`. Persists ONLY the identities (every
/// other settings column is round-tripped unchanged). Hostile input is
/// rejected with ZERO writes. Returns the saved identities (login first, with
/// display names). Refuses a non-IMAP/unknown account.
#[tauri::command]
pub(crate) async fn set_imap_identities(
    account: String,
    identities: Vec<SendingIdentityInput>,
    state: State<'_, AppState>,
) -> AppResult<Vec<crate::provider::SendingIdentity>> {
    let database = state.database.clone();
    run_database_task(
        move || -> AppResult<Vec<crate::provider::SendingIdentity>> {
            let mut settings = imap_settings_or_reject(&database, &account)?;
            let submitted: Vec<imap::Identity> = identities
                .into_iter()
                .map(|input| imap::Identity {
                    address: input.address,
                    display_name: input.display_name,
                    reply_to: input.reply_to,
                    is_default: input.is_default,
                })
                .collect();
            // Validate first; nothing is written unless this returns Ok. The login/
            // account address anchors the list and cannot be removed or renamed away.
            let validated = imap::validate_identity_edit(&account, &submitted)?;
            settings.identities = validated;
            database.save_imap_account_settings(&account, &settings)?;
            Ok(database.account_sending_identities(&account)?)
        },
    )
    .await
}

/// Set the "server saves its own sent mail" user override only (true = never
/// save a copy). Writes just that column; everything else is round-tripped.
/// Refuses a non-IMAP/unknown account.
#[tauri::command]
pub(crate) async fn set_imap_server_saves_sent(
    account: String,
    enabled: bool,
    state: State<'_, AppState>,
) -> AppResult<()> {
    let database = state.database.clone();
    run_database_task(move || -> AppResult<()> {
        let mut settings = imap_settings_or_reject(&database, &account)?;
        settings.server_saves_sent = enabled;
        database.save_imap_account_settings(&account, &settings)?;
        Ok(())
    })
    .await
}

/// Clear this device's local Sent-copy detection result, so the next send
/// re-detects from scratch ("Check again"). Refuses a non-IMAP/unknown
/// account. Confirm-free: undoable by nature (the next send re-detects).
#[tauri::command]
pub(crate) async fn reset_imap_sent_copy_detection(
    account: String,
    state: State<'_, AppState>,
) -> AppResult<()> {
    let database = state.database.clone();
    run_database_task(move || -> AppResult<()> {
        // Reject a non-IMAP/unknown account before touching local state.
        imap_settings_or_reject(&database, &account)?;
        let store = imap::ImapStateStore::new(database.clone(), account);
        store.clear_sent_copy_detection()?;
        Ok(())
    })
    .await
}

/// Read an IMAP account's attachment download policy (`Automatic`, `All`, or
/// `OnDemand`). Refuses a non-IMAP or unknown account. Offline-safe.
#[tauri::command]
pub(crate) async fn get_imap_attachment_download_mode(
    account: String,
    state: State<'_, AppState>,
) -> AppResult<imap::AttachmentDownloadMode> {
    let database = state.database.clone();
    run_database_task(move || -> AppResult<imap::AttachmentDownloadMode> {
        let settings = imap_settings_or_reject(&database, &account)?;
        Ok(settings.attachment_download_mode)
    })
    .await
}

/// Update only an IMAP account's attachment download policy. Refuses a
/// non-IMAP or unknown account.
#[tauri::command]
pub(crate) async fn set_imap_attachment_download_mode(
    account: String,
    mode: imap::AttachmentDownloadMode,
    state: State<'_, AppState>,
) -> AppResult<()> {
    let database = state.database.clone();
    run_database_task(move || -> AppResult<()> {
        let mut settings = imap_settings_or_reject(&database, &account)?;
        settings.attachment_download_mode = mode;
        database.save_imap_account_settings(&account, &settings)?;
        Ok(())
    })
    .await
}

/// An IMAP account's non-secret connection settings for the Settings
/// "Server settings" panel. No password or fingerprint value is returned;
/// only whether each endpoint has a pinned certificate.
#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ImapConnectionSettings {
    imap_host: String,
    imap_port: u16,
    imap_security: imap::SecurityMode,
    imap_username: String,
    smtp_host: String,
    smtp_port: u16,
    smtp_security: imap::SecurityMode,
    smtp_username: String,
    imap_certificate_pinned: bool,
    smtp_certificate_pinned: bool,
    auth_method: imap::ImapAuthMethod,
}

impl From<&imap::ImapAccountSettings> for ImapConnectionSettings {
    fn from(settings: &imap::ImapAccountSettings) -> Self {
        Self {
            imap_host: settings.imap_host.clone(),
            imap_port: settings.imap_port,
            imap_security: settings.imap_security,
            imap_username: settings.imap_username.clone(),
            smtp_host: settings.smtp_host.clone(),
            smtp_port: settings.smtp_port,
            smtp_security: settings.smtp_security,
            smtp_username: settings.smtp_username.clone(),
            imap_certificate_pinned: settings
                .pinned_for(&settings.imap_host, settings.imap_port)
                .is_some(),
            smtp_certificate_pinned: settings
                .pinned_for(&settings.smtp_host, settings.smtp_port)
                .is_some(),
            auth_method: settings.auth_method,
        }
    }
}

/// Read an IMAP account's server settings. Refuses a non-IMAP or unknown
/// account. Offline-safe; never touches the keychain.
#[tauri::command]
pub(crate) async fn get_imap_connection_settings(
    account: String,
    state: State<'_, AppState>,
) -> AppResult<ImapConnectionSettings> {
    let database = state.database.clone();
    let settings = run_database_task(move || imap_settings_or_reject(&database, &account)).await?;
    Ok(ImapConnectionSettings::from(&settings))
}

/// For each endpoint whose pinned certificate the server no longer presents,
/// the certificate it presents now, so **Server Settings** can show it for
/// review. `None` when the endpoint is unpinned, unchanged, or unreachable.
#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ImapCertificateChanges {
    imap: Option<imap::CertificateProbe>,
    smtp: Option<imap::CertificateProbe>,
}

/// The probed certificate when it differs from the pin for `host:port`.
fn changed_certificate(
    settings: &imap::ImapAccountSettings,
    host: &str,
    port: u16,
    probe: Result<imap::CertificateProbe, crate::provider::ProviderError>,
) -> Option<imap::CertificateProbe> {
    let probe = probe.ok()?;
    let presented = imap::parse_sha256_fingerprint(&probe.certificate.sha256_fingerprint).ok()?;
    settings
        .certificate_changed(host, port, &presented)
        .then_some(probe)
}

/// Probe an IMAP account's pinned servers without logging in and report any
/// whose certificate changed since the user trusted it. Unpinned endpoints are
/// not contacted.
#[tauri::command]
pub(crate) async fn check_imap_certificate_changes(
    account: String,
    state: State<'_, AppState>,
) -> AppResult<ImapCertificateChanges> {
    let settings = {
        let database = state.database.clone();
        run_database_task(move || imap_settings_or_reject(&database, &account)).await?
    };
    let imap = match settings.pinned_for(&settings.imap_host, settings.imap_port) {
        Some(_) => {
            let probe = imap::probe_imap_certificate(
                &settings.imap_host,
                settings.imap_port,
                settings.imap_security,
            )
            .await;
            changed_certificate(&settings, &settings.imap_host, settings.imap_port, probe)
        }
        None => None,
    };
    let smtp = match settings.pinned_for(&settings.smtp_host, settings.smtp_port) {
        Some(_) => {
            let probe = imap::probe_smtp_certificate(
                &settings.smtp_host,
                settings.smtp_port,
                settings.smtp_security,
            )
            .await;
            changed_certificate(&settings, &settings.smtp_host, settings.smtp_port, probe)
        }
        None => None,
    };
    Ok(ImapCertificateChanges { imap, smtp })
}

/// The edited server settings for an existing IMAP account.
#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ImapConnectionUpdate {
    email: String,
    imap_host: String,
    imap_port: u16,
    imap_security: imap::SecurityMode,
    imap_username: String,
    smtp_host: String,
    smtp_port: u16,
    smtp_security: imap::SecurityMode,
    smtp_username: String,
    /// A new password for IMAP and SMTP; `None` or empty keeps the stored one.
    #[serde(default)]
    password: Option<String>,
    /// A newly trusted certificate fingerprint; `None` keeps any existing pin
    /// for the same `host:port`.
    #[serde(default)]
    imap_pinned_fingerprint: Option<String>,
    #[serde(default)]
    smtp_pinned_fingerprint: Option<String>,
}

/// The pin to test and save for one endpoint: a newly trusted certificate
/// wins, otherwise the pin already recorded for the same `host:port`.
fn resolve_connection_pin(
    settings: &imap::ImapAccountSettings,
    host: &str,
    port: u16,
    trusted: Option<&str>,
) -> AppResult<Option<imap::Sha256Fingerprint>> {
    match trusted.filter(|hex| !hex.is_empty()) {
        Some(hex) => Ok(Some(imap::parse_sha256_fingerprint(hex)?)),
        None => Ok(settings.pinned_for(host, port)),
    }
}

/// Apply a tested connection update to the stored settings. Only the server
/// fields and certificate pins change: identities, the mailbox mapping, label
/// storage and the sent-copy override are kept. Pins for endpoints no longer
/// in use are dropped.
fn merge_imap_connection_update(
    mut settings: imap::ImapAccountSettings,
    update: &ImapConnectionUpdate,
    imap_pin: Option<imap::Sha256Fingerprint>,
    smtp_pin: Option<imap::Sha256Fingerprint>,
) -> imap::ImapAccountSettings {
    settings.imap_host = update.imap_host.clone();
    settings.imap_port = update.imap_port;
    settings.imap_security = update.imap_security;
    settings.imap_username = update.imap_username.clone();
    settings.smtp_host = update.smtp_host.clone();
    settings.smtp_port = update.smtp_port;
    settings.smtp_security = update.smtp_security;
    settings.smtp_username = update.smtp_username.clone();
    settings.pinned_fingerprints.clear();
    if let Some(pin) = imap_pin {
        settings.pinned_fingerprints.insert(
            imap::host_port_key(&update.imap_host, update.imap_port),
            pin.to_hex(),
        );
    }
    if let Some(pin) = smtp_pin {
        settings.pinned_fingerprints.insert(
            imap::host_port_key(&update.smtp_host, update.smtp_port),
            pin.to_hex(),
        );
    }
    settings
}

/// Change an existing IMAP account's server settings or password, or
/// reconnect one that needs it. Like setup, nothing is written until both the
/// IMAP login and the SMTP AUTH dry-run succeed. On success the account is
/// marked connected and its sync service restarts with the new settings.
#[tauri::command]
pub(crate) async fn update_imap_connection(
    update: ImapConnectionUpdate,
    app: tauri::AppHandle,
) -> AppResult<Account> {
    run_account_change(async move {
        let state = app.state::<AppState>();
        update_imap_connection_internal(update, state, app.clone()).await
    })
    .await
}

async fn update_imap_connection_internal(
    update: ImapConnectionUpdate,
    state: State<'_, AppState>,
    app: tauri::AppHandle,
) -> AppResult<Account> {
    let email = update.email.clone();
    let previous = {
        let database = state.database.clone();
        let email_for_read = email.clone();
        run_database_task(move || imap_settings_or_reject(&database, &email_for_read)).await?
    };
    let imap_pin = resolve_connection_pin(
        &previous,
        &update.imap_host,
        update.imap_port,
        update.imap_pinned_fingerprint.as_deref(),
    )?;
    let smtp_pin = resolve_connection_pin(
        &previous,
        &update.smtp_host,
        update.smtp_port,
        update.smtp_pinned_fingerprint.as_deref(),
    )?;
    let new_password = update
        .password
        .clone()
        .filter(|password| !password.is_empty());
    let is_microsoft_oauth = previous.auth_method == imap::ImapAuthMethod::MicrosoftOAuth;
    // Save through the credential the restarted account will use, so its
    // cache holds the new password rather than a stale one. A Microsoft
    // OAuth account restarts on its OAuth credential instead: server/pin
    // updates test with the stored token and never write a password.
    let auth = if is_microsoft_oauth {
        let database = state.database.clone();
        let email_for_client = email.clone();
        let client_id =
            run_database_task(move || database.account_oauth_client_id(&email_for_client)).await?;
        state.auth_config.imap_account_for(
            &email,
            imap::ImapAuthMethod::MicrosoftOAuth,
            client_id.as_deref(),
        )?
    } else {
        state
            .auth_config
            .mail_account(MailProviderKind::Imap, &email)?
    };
    let AccountAuth::Imap(credential) = &auth else {
        return Err("expected an IMAP credential for an IMAP account".into());
    };
    let credential = credential.clone();
    credential.prime().await;
    let mut saved_password: Option<ImapPassword> = None;
    let mut effective_password: Option<ImapPassword> = None;
    if is_microsoft_oauth {
        let oauth = credential
            .oauth_credential()
            .ok_or_else(|| "expected a Microsoft OAuth credential for this account".to_string())?;
        let token = oauth.access_token().await.map_err(|error| match error {
            auth::AccessTokenError::ReauthenticationRequired(message) => AppError::message(
                format!("Microsoft sign-in needs attention: {message} Reconnect the account to continue."),
            ),
            auth::AccessTokenError::Transient(message) => AppError::message(format!(
                "Could not refresh Microsoft sign-in. Try again in a moment. ({message})"
            )),
        })?;
        let oauth_error = |error: crate::provider::ProviderError| {
            AppError::message(microsoft_oauth_plain_language(&error))
        };
        imap::test_imap_with_auth(
            &update.imap_host,
            update.imap_port,
            update.imap_security,
            imap_pin,
            &imap::ImapWireAuth::oauth(update.imap_username.clone(), token.clone()),
        )
        .await
        .map_err(oauth_error)?;
        imap::test_smtp_with_auth(
            &update.smtp_host,
            update.smtp_port,
            update.smtp_security,
            smtp_pin,
            &imap::SmtpAuth::OAuth {
                username: update.smtp_username.clone(),
                access_token: token,
            },
        )
        .await
        .map_err(oauth_error)?;
    } else {
        saved_password = {
            let credential_for_load = credential.clone();
            run_database_task(move || Ok::<_, String>(credential_for_load.load().ok())).await?
        };
        let password = match &new_password {
            Some(password) => ImapPassword {
                imap: password.clone(),
                smtp: None,
            },
            None => saved_password
                .clone()
                .ok_or_else(|| "Enter your password to reconnect this account.".to_string())?,
        };
        test_imap_and_smtp(
            MailServerProbe {
                host: &update.imap_host,
                port: update.imap_port,
                security: update.imap_security,
                pin: imap_pin,
                username: &update.imap_username,
            },
            MailServerProbe {
                host: &update.smtp_host,
                port: update.smtp_port,
                security: update.smtp_security,
                pin: smtp_pin,
                username: &update.smtp_username,
            },
            &password,
        )
        .await?;
        effective_password = Some(password);
    }

    let settings = merge_imap_connection_update(previous.clone(), &update, imap_pin, smtp_pin);
    let _guard = state.correspondence.gate.write().await;
    let service = state
        .accounts
        .lock()
        .await
        .get(&email)
        .map(|connected| connected.sync.clone());
    if let Some(service) = &service {
        service.retire().await;
    }
    let persisted = {
        let database = state.database.clone();
        let email_for_persist = email.clone();
        run_database_task(move || -> AppResult<Account> {
            persist_with_imap_password(
                &credential,
                new_password
                    .as_ref()
                    .map(|_| effective_password.as_ref())
                    .flatten(),
                saved_password.as_ref(),
                || {
                    database
                        .save_imap_connection_settings(&email_for_persist, &settings)
                        .map_err(AppError::from)
                },
            )?;
            Ok(database.adopt_mail_account(&email_for_persist, MailProviderKind::Imap)?)
        })
        .await
    };
    let account = match persisted {
        Ok(account) => account,
        Err(error) => {
            if let Some(service) = &service {
                service.resume();
            }
            return Err(error);
        }
    };
    register_finished_imap_account(&state.accounts, email, || {
        spawn_synced_account(state.database.clone(), auth, true, app)
    })
    .await;
    let database = state.database.clone();
    let replicated = state.replicated_sync.clone();
    let account_for_record = account.clone();
    run_database_task(move || {
        record_mail_account_with(&database, &replicated, &account_for_record)
    })
    .await?;
    Ok(account)
}

#[tauri::command]
pub(crate) async fn remove_account(email: String, app: tauri::AppHandle) -> AppResult<()> {
    run_account_change(async move {
        let state = app.state::<AppState>();
        remove_account_internal(email, state, app.clone(), false).await
    })
    .await
}

/// The credential to disconnect when a removed account has no live
/// registry entry: the Microsoft OAuth credential for a Microsoft IMAP
/// account (so its scoped keychain token is deleted), else the account's
/// usual mail credential.
fn removal_auth_fallback(
    auth_config: &auth::AuthConfig,
    provider: MailProviderKind,
    email: &str,
    imap_auth_method: Option<imap::ImapAuthMethod>,
    client_id: Option<&str>,
) -> Option<AccountAuth> {
    if provider == MailProviderKind::Imap
        && imap_auth_method == Some(imap::ImapAuthMethod::MicrosoftOAuth)
    {
        return auth_config
            .imap_account_for(email, imap::ImapAuthMethod::MicrosoftOAuth, client_id)
            .ok();
    }
    auth_config
        .mail_account_with_client(provider, email, client_id)
        .ok()
}

async fn remove_account_internal(
    email: String,
    state: State<'_, AppState>,
    app: tauri::AppHandle,
    remove_catalog: bool,
) -> AppResult<()> {
    let _guard = state.correspondence.gate.write().await;
    let (provider, mail_client_id, calendar_client_id, removes_everywhere, imap_auth_method) = {
        let database = state.database.clone();
        let email_for_reads = email.clone();
        run_database_task(move || -> AppResult<_> {
            let provider = catalogued_mail_provider(&database, &email_for_reads)?;
            let mail_client_id = database.account_oauth_client_id(&email_for_reads)?;
            // Only a Google calendar account's client counts as the
            // sibling Google connection when the mail grant is revoked;
            // a Microsoft calendar binding must never enter that check.
            let calendar_is_google = database
                .get_calendar_account(&email_for_reads)?
                .is_some_and(|account| account.provider == "google");
            let calendar_client_id = if calendar_is_google {
                database.calendar_account_oauth_client_id(&email_for_reads)?
            } else {
                None
            };
            let removes_everywhere = remove_catalog || !database.cross_device_sync_enrolled()?;
            let imap_auth_method = database
                .imap_account_settings(&email_for_reads)?
                .map(|settings| settings.auth_method);
            Ok((
                provider,
                mail_client_id,
                calendar_client_id,
                removes_everywhere,
                imap_auth_method,
            ))
        })
        .await?
    };
    let is_microsoft_imap = provider == MailProviderKind::Imap
        && imap_auth_method == Some(imap::ImapAuthMethod::MicrosoftOAuth);
    let fallback = removal_auth_fallback(
        &state.auth_config,
        provider,
        &email,
        imap_auth_method,
        mail_client_id.as_deref(),
    );
    // Sign out at Google before anything else changes, so a failed
    // revocation leaves the account intact and retryable instead of
    // discarding a refresh token that still works. Removing it from this
    // device only keeps the grant other devices rely on.
    if removes_everywhere && provider == MailProviderKind::Gmail {
        state
            .auth_config
            .revoke_google_grant(
                &email,
                mail_client_id.as_deref(),
                calendar_client_id.as_deref(),
                GoogleConnection::Mail,
            )
            .await?;
    }
    {
        let correspondence = state.correspondence.clone();
        let email_for_pause = email.clone();
        run_database_task(move || correspondence.pause_account_schedules(&email_for_pause)).await?;
    }
    // Stop every sync run for the account before purging, including ones
    // started outside the polling loop (foreground, backfill, manual
    // refresh): a run still waiting on the provider would otherwise write
    // the account's threads and cursor back after the purge.
    let service = state
        .accounts
        .lock()
        .await
        .get(&email)
        .map(|connected| connected.sync.clone());
    if let Some(service) = &service {
        service.retire().await;
    }
    // Purge local data first: if this fails, the account is untouched and
    // its credentials are still live, so the caller can safely retry rather
    // than being left with a still-listed account whose credentials are
    // already gone.
    let purged = {
        let database = state.database.clone();
        let email_for_purge = email.clone();
        run_database_task(move || -> AppResult<()> {
            if !remove_catalog && database.cross_device_sync_enrolled()? {
                database.disconnect_account_locally(&email_for_purge)?;
            } else {
                database.remove_account(&email_for_purge)?;
            }
            Ok(())
        })
        .await
    };
    if let Err(error) = purged {
        if let Some(service) = &service {
            service.resume();
        }
        return Err(error);
    }
    let result = match state.accounts.lock().await.remove(&email) {
        Some(connected) => {
            connected.poll_task.abort();
            connected.auth.disconnect()
        }
        None => match fallback {
            Some(auth) => auth.disconnect(),
            None if provider == MailProviderKind::Gmail => {
                auth::delete_mail_oauth_keychain_entry(&email, mail_client_id.as_deref())
            }
            // The Entra client may be gone from this device, so no
            // credential could be resolved — delete the scoped entry
            // directly so no Microsoft token is orphaned.
            None if is_microsoft_imap => {
                auth::delete_mail_oauth_keychain_entry(&email, mail_client_id.as_deref())
            }
            None => Ok(()),
        },
    };
    scrub_removed_account_files(&state).await;
    // Restore the legacy startup placeholder in the built-in default profile.
    let needs_placeholder = {
        let database = state.database.clone();
        let is_default_storage = state.active_profile.is_default_storage;
        run_database_task(move || -> AppResult<bool> {
            Ok(is_default_storage && database.list_accounts()?.is_empty())
        })
        .await?
    };
    if needs_placeholder {
        ensure_placeholder_account(&state, app).await;
    }
    result.map_err(AppError::from)
}

/// Removes the copies of a removed account's mail that live outside its
/// database rows: outgoing attachment files no draft or outbox item still
/// uses, attachment copies opened for other apps, and earlier versions of
/// the database file (WAL frames, free pages, backups).
///
/// Runs after the rows are gone, so a failure here cannot leave a listed
/// account without credentials. Each step is best effort and logged.
async fn scrub_removed_account_files(state: &AppState) {
    let correspondence = state.correspondence.clone();
    let attachment_reader = state.attachment_reader.clone();
    let (cleanup_error, clear_error) = tokio::task::spawn_blocking(move || {
        (
            correspondence.cleanup().err().map(|e| e.to_string()),
            attachment_reader.clear().err().map(|e| e.to_string()),
        )
    })
    .await
    .unwrap_or_else(|error| (Some(error.to_string()), None));
    if let Some(error) = cleanup_error {
        log::warn!(target: "accounts", "could not remove unused attachment files: {error}");
    }
    if let Some(error) = clear_error {
        log::warn!(target: "accounts", "could not clear opened attachment copies: {error}");
    }
    let database = state.database.clone();
    if let Err(error) = run_database_task(move || database.scrub_deleted_data()).await {
        log::warn!(target: "accounts", "could not scrub removed mail from database files: {error}");
    }
}

/// Why "remove everywhere" is refused on a device that does not replicate.
pub(super) const NOT_SYNC_ENROLLED: &str = "Turn on cross-device sync and finish enrolling this device before removing an account everywhere";

#[tauri::command]
pub(crate) async fn remove_synced_mail_account(
    email: String,
    app: tauri::AppHandle,
) -> AppResult<()> {
    run_account_change(async move {
        let state = app.state::<AppState>();
        remove_synced_mail_account_internal(email, state, app.clone()).await
    })
    .await
}

async fn remove_synced_mail_account_internal(
    email: String,
    state: State<'_, AppState>,
    app: tauri::AppHandle,
) -> AppResult<()> {
    let database = state.database.clone();
    let correspondence = state.correspondence.clone();
    let email_for_removal = email.clone();
    run_database_task(move || -> AppResult<()> {
        let email = email_for_removal.as_str();
        if !database.cross_device_sync_enrolled()? {
            return Err(NOT_SYNC_ENROLLED.into());
        }
        database.record_local_entity_deletion(
            threestrands_sync_protocol::EntityType::MailAccount,
            &email.to_ascii_lowercase(),
        )?;
        // Tasks and goals a calendar account at this address still owns are
        // kept, so no deletion is recorded for them.
        database.record_mail_account_task_goal_deletions(&email)?;
        for split in database
            .list_split_inboxes()?
            .into_iter()
            .filter(|split| split.account_id == email)
        {
            database.record_local_entity_deletion(
                threestrands_sync_protocol::EntityType::SplitInbox,
                &split.id,
            )?;
        }
        for rule in database
            .list_sender_rules()?
            .into_iter()
            .filter(|rule| rule.account_id.eq_ignore_ascii_case(&email))
        {
            database.record_local_entity_deletion(
                threestrands_sync_protocol::EntityType::SenderRule,
                &rule.id,
            )?;
        }
        for record in database
            .list_sender_confirmations()?
            .into_iter()
            .filter(|record| record.account_id.eq_ignore_ascii_case(&email))
        {
            // Remove the readable row too, so the backfill in sync_once cannot
            // publish it again while removing the account everywhere.
            database.forget_sender_delivery(&record.id)?;
        }
        // The account's conversation return schedules, signature choices, and
        // scheduled-send summaries replicate too. Each readable row goes with
        // its recorded deletion, for the same reason as above.
        for snooze in database.list_snooze_records(Some(&email))? {
            database.record_local_entity_deletion(
                threestrands_sync_protocol::EntityType::ConversationSnooze,
                &snooze.id,
            )?;
            database.delete_synced_snooze(&snooze.id)?;
        }
        for id in database.offered_hold_ids_for_account(&email)? {
            database.record_local_entity_deletion(
                threestrands_sync_protocol::EntityType::OfferedTimeHold,
                &id,
            )?;
            database.delete_synced_offered_hold(&id)?;
        }
        for defaults in database
            .signature_library()?
            .defaults
            .into_iter()
            .filter(|defaults| defaults.account.eq_ignore_ascii_case(&email))
        {
            // Records the replicated deletion itself while sync is active.
            database.delete_signature_defaults(&defaults.id)?;
        }
        // Pausing publishes each changed schedule's report, so it runs before
        // the deletions are recorded rather than (in remove_account_internal)
        // after them, where it would publish the summaries again.
        correspondence.pause_account_schedules(&email)?;
        let own_schedules = database
            .outbox()?
            .into_iter()
            .filter(|item| item.draft.account.eq_ignore_ascii_case(&email))
            .filter_map(|item| item.schedule.map(|schedule| schedule.report.entity_id()));
        let summaries = database.scheduled_summary_ids_for_account(&email)?;
        for id in own_schedules.chain(summaries) {
            database.record_local_entity_deletion(
                threestrands_sync_protocol::EntityType::ScheduledSendSummary,
                &id,
            )?;
            database.delete_scheduled_summary(&id)?;
        }
        Ok(())
    })
    .await?;
    state.replicated_sync.sync_once().await?;
    remove_account_internal(email, state, app, true).await
}

/// Seeds the Gmail placeholder for the legacy connect command when the
/// runtime registry is empty and environment OAuth is configured.
async fn ensure_placeholder_account(state: &AppState, app: tauri::AppHandle) {
    // First-run connect (`connect_google`) authorizes against this entry,
    // so it is a Gmail placeholder.
    let Ok(auth) = state
        .auth_config
        .mail_account(MailProviderKind::Gmail, auth::LEGACY_KEY)
    else {
        return;
    };
    let mut accounts = state.accounts.lock().await;
    if accounts.is_empty() {
        accounts.insert(
            auth::LEGACY_KEY.to_string(),
            spawn_synced_account(state.database.clone(), auth, false, app),
        );
    }
}

#[tauri::command]
pub(crate) async fn reconnect_account(
    email: String,
    oauth_client_id: Option<String>,
    app: tauri::AppHandle,
) -> AppResult<Account> {
    run_account_change(async move {
        let state = app.state::<AppState>();
        reconnect_account_internal(email, oauth_client_id, state, app.clone()).await
    })
    .await
}

/// The credential a reconnect authorizes against: for a Microsoft OAuth
/// IMAP account its Entra credential (same-client or replacement client
/// alike), otherwise the provider's usual mail credential.
fn reconnect_auth(
    auth_config: &auth::AuthConfig,
    provider: MailProviderKind,
    email: &str,
    imap_auth_method: Option<imap::ImapAuthMethod>,
    client_id: Option<&str>,
) -> Result<AccountAuth, String> {
    if provider == MailProviderKind::Imap
        && imap_auth_method == Some(imap::ImapAuthMethod::MicrosoftOAuth)
    {
        return auth_config.imap_account_for(
            email,
            imap::ImapAuthMethod::MicrosoftOAuth,
            client_id,
        );
    }
    auth_config.mail_account_with_client(provider, email, client_id)
}

/// Resolves a reconnect request's OAuth client choice:
/// - `None` keeps the account's current client binding.
/// - `Some("")` (or whitespace) explicitly switches to the built-in client (`None`).
/// - `Some(id)` switches to `id` when it differs from the current binding.
fn resolve_reconnect_client(
    current_client_id: Option<&str>,
    requested: Option<&str>,
) -> (bool, Option<String>) {
    match requested.map(str::trim) {
        None => (false, current_client_id.map(str::to_owned)),
        Some("") => (current_client_id.is_some(), None),
        Some(next) => (current_client_id != Some(next), Some(next.to_owned())),
    }
}

async fn reconnect_account_internal(
    email: String,
    oauth_client_id: Option<String>,
    state: State<'_, AppState>,
    app: tauri::AppHandle,
) -> AppResult<Account> {
    let (provider, current_client_id, imap_auth_method) = {
        let database = state.database.clone();
        let email_for_reads = email.clone();
        run_database_task(move || -> AppResult<_> {
            let auth_method = database
                .imap_account_settings(&email_for_reads)?
                .map(|settings| settings.auth_method);
            Ok((
                catalogued_mail_provider(&database, &email_for_reads)?,
                database.account_oauth_client_id(&email_for_reads)?,
                auth_method,
            ))
        })
        .await?
    };
    let (replacing_client, target_client_id) =
        resolve_reconnect_client(current_client_id.as_deref(), oauth_client_id.as_deref());

    if replacing_client {
        let new_auth = reconnect_auth(
            &state.auth_config,
            provider,
            &email,
            imap_auth_method,
            target_client_id.as_deref(),
        )?;
        authorize_interactively(&state, new_auth.require_oauth_credential()?).await?;

        let _guard = state.correspondence.gate.write().await;
        let old_service = state
            .accounts
            .lock()
            .await
            .get(&email)
            .map(|connected| connected.sync.clone());
        if let Some(service) = &old_service {
            service.retire().await;
        }
        let cleanup_failed_replacement = || {
            if auth::scoped_keychain_account(&email, target_client_id.as_deref())
                != auth::scoped_keychain_account(&email, current_client_id.as_deref())
            {
                log_failure(
                    "discarding unused replacement mail token",
                    auth::delete_mail_oauth_keychain_entry(&email, target_client_id.as_deref()),
                );
            }
            if let Some(service) = &old_service {
                service.resume();
            }
        };
        let account = {
            let database = state.database.clone();
            let email_for_adopt = email.clone();
            let target_for_adopt = target_client_id.clone();
            match run_database_task(move || {
                database.replace_mail_account_client(
                    &email_for_adopt,
                    provider,
                    target_for_adopt.as_deref(),
                )
            })
            .await
            {
                Ok(account) => account,
                Err(error) => {
                    cleanup_failed_replacement();
                    return Err(error);
                }
            }
        };
        {
            let database = state.database.clone();
            let email_for_identity = email.clone();
            if let Err(error) =
                run_database_task(move || database.ensure_compose_identity(&email_for_identity))
                    .await
            {
                let database = state.database.clone();
                let email_for_restore = email.clone();
                let previous_client = current_client_id.clone();
                log_failure(
                    "restoring previous OAuth client after failed reconnect",
                    run_database_task(move || {
                        Ok::<_, AppError>(database.set_account_oauth_client(
                            &email_for_restore,
                            previous_client.as_deref(),
                        )?)
                    })
                    .await,
                );
                cleanup_failed_replacement();
                return Err(error);
            }
        }
        let service = {
            let mut accounts = state.accounts.lock().await;
            if let Some(previous) = accounts.remove(&email) {
                previous.poll_task.abort();
            }
            let connected = spawn_synced_account(state.database.clone(), new_auth, false, app);
            let service = connected.sync.clone();
            accounts.insert(email.clone(), connected);
            service
        };
        if auth::scoped_keychain_account(&email, current_client_id.as_deref())
            != auth::scoped_keychain_account(&email, target_client_id.as_deref())
        {
            log_failure(
                "clearing replaced mail token",
                auth::delete_mail_oauth_keychain_entry(&email, current_client_id.as_deref()),
            );
        }
        let database = state.database.clone();
        let replicated = state.replicated_sync.clone();
        let account_for_record = account.clone();
        run_database_task(move || {
            record_mail_account_with(&database, &replicated, &account_for_record)
        })
        .await?;
        start_first_sync(service);
        return Ok(account);
    }

    let fallback = reconnect_auth(
        &state.auth_config,
        provider,
        &email,
        imap_auth_method,
        target_client_id.as_deref(),
    )?;
    let auth = match state.accounts.lock().await.get(&email) {
        Some(connected) => connected.auth.clone(),
        None => fallback,
    };
    authorize_interactively(&state, auth.require_oauth_credential()?).await?;
    // Make the persisted status authoritative before any newly spawned
    // service checks it. Previously the service could observe needs_reauth,
    // skip its initial sync, and sleep until the first polling interval.
    let account = {
        let database = state.database.clone();
        let email_for_adopt = email.clone();
        let provider_kind = auth.mail_provider();
        run_database_task(move || -> AppResult<Account> {
            let account = database.adopt_mail_account(&email_for_adopt, provider_kind)?;
            database.ensure_compose_identity(&email_for_adopt)?;
            Ok(account)
        })
        .await?
    };
    let service = {
        // Self-heal: an account already in the `accounts` table should
        // always have a live poller from startup, but reconnecting is a
        // reasonable place to notice and repair a missing one.
        let mut accounts = state.accounts.lock().await;
        match accounts.get(&email) {
            Some(connected) => connected.sync.clone(),
            None => {
                // Reconnect starts the first sync below, so the poller itself
                // must not launch a duplicate initial sync.
                let connected = spawn_synced_account(state.database.clone(), auth, false, app);
                let service = connected.sync.clone();
                accounts.insert(email.clone(), connected);
                service
            }
        }
    };
    let database = state.database.clone();
    let replicated = state.replicated_sync.clone();
    let account_for_record = account.clone();
    run_database_task(move || {
        record_mail_account_with(&database, &replicated, &account_for_record)
    })
    .await?;
    start_first_sync(service);
    Ok(account)
}

/// Starts a reconnected account's first sync without making the reconnect
/// wait for it. A completed reconnect means Google accepted the credentials;
/// catching up can take minutes after a long disconnection, and Settings
/// would otherwise keep saying it is waiting for Google until it finished.
/// The sync reports progress and failures through the account's sync status
/// like any other run.
fn start_first_sync(service: crate::sync::SyncService) {
    tauri::async_runtime::spawn(async move {
        log_failure("first sync after reconnecting", service.sync().await);
    });
}

/// Records one changed mail-account field for replicated sync, reading the
/// provider from the same blocking section as the write.
fn record_account_field_with(
    database: &Database,
    replicated: &crate::replicated_sync::ReplicatedSync,
    account: &Account,
    field: &str,
) -> AppResult<()> {
    record_local_entity_write_with(
        database,
        replicated,
        threestrands_sync_protocol::EntityType::MailAccount,
        &account.email.to_ascii_lowercase(),
        &serde_json::json!({"email":account.email,"displayName":account.display_name,"nickname":account.nickname,"color":account.color,"provider":database.replicated_mail_provider(account)?,"sortOrder":account.sort_order}),
        Some(std::collections::BTreeSet::from([field.to_string()])),
    )
}

#[tauri::command]
pub(crate) async fn set_account_color(
    email: String,
    color: String,
    state: State<'_, AppState>,
) -> AppResult<()> {
    let database = state.database.clone();
    let replicated = state.replicated_sync.clone();
    run_database_task(move || -> AppResult<()> {
        database.set_account_color(&email, &color)?;
        let account = database
            .get_account(&email)?
            .ok_or_else(|| "Account not found".to_string())?;
        record_account_field_with(&database, &replicated, &account, "color")
    })
    .await
}

#[tauri::command]
pub(crate) async fn set_account_display_name(
    email: String,
    display_name: Option<String>,
    state: State<'_, AppState>,
) -> AppResult<()> {
    let database = state.database.clone();
    let replicated = state.replicated_sync.clone();
    run_database_task(move || -> AppResult<()> {
        database.set_account_display_name(&email, display_name.as_deref())?;
        let account = database
            .get_account(&email)?
            .ok_or_else(|| "Account not found".to_string())?;
        record_account_field_with(&database, &replicated, &account, "displayName")
    })
    .await
}

#[tauri::command]
pub(crate) async fn set_account_nickname(
    email: String,
    nickname: Option<String>,
    state: State<'_, AppState>,
) -> AppResult<()> {
    let database = state.database.clone();
    let replicated = state.replicated_sync.clone();
    run_database_task(move || -> AppResult<()> {
        database.set_account_nickname(&email, nickname.as_deref())?;
        let account = database
            .get_account(&email)?
            .ok_or_else(|| "Account not found".to_string())?;
        record_account_field_with(&database, &replicated, &account, "nickname")
    })
    .await
}

#[tauri::command]
pub(crate) async fn reorder_accounts(
    emails: Vec<String>,
    state: State<'_, AppState>,
) -> AppResult<()> {
    let database = state.database.clone();
    let replicated = state.replicated_sync.clone();
    run_database_task(move || -> AppResult<()> {
        database.reorder_accounts(&emails)?;
        for account in database.list_accounts()? {
            record_account_field_with(&database, &replicated, &account, "sortOrder")?;
        }
        Ok(())
    })
    .await
}

/// Gmail owns alias verification. This only refreshes the local allowlist;
/// it cannot create addresses or modify the provider's settings.
#[tauri::command]
pub(crate) async fn refresh_gmail_aliases(
    account: String,
    state: State<'_, AppState>,
) -> Result<Vec<crate::provider::SendingIdentity>, String> {
    {
        let database = state.database.clone();
        let account_for_check = account.clone();
        run_database_task(move || database.require_local_gmail_account(&account_for_check))
            .await
            .map_err(|error| error.to_string())?;
    }
    let auth = resolve_account(&state, Some(&account), |connected| connected.auth.clone())
        .await
        .map_err(|error| error.to_string())?;
    let provider = {
        let database = state.database.clone();
        run_database_task(move || auth.provider(&database))
            .await
            .map_err(|error| error.to_string())?
    };
    let identities = provider
        .refresh_sending_identities(&account)
        .await
        .map_err(|error| error.to_string())?
        .ok_or("Gmail sending addresses are unavailable")?;
    {
        let database = state.database.clone();
        let account_for_store = account.clone();
        let identities_for_store = identities.clone();
        let now = crate::clock::unix_millis();
        run_database_task(move || {
            database.store_gmail_sending_identities(&account_for_store, &identities_for_store, now)
        })
        .await
        .map_err(|error| error.to_string())?;
    }
    Ok(identities)
}

#[cfg(test)]
mod imap_setup_tests {
    use crate::{
        auth::AuthConfig, db::Database, models::MailProviderKind, startup_account_credentials,
    };

    #[tokio::test]
    async fn started_account_change_completes_after_its_caller_cancels() {
        let (started, entered) = tokio::sync::oneshot::channel();
        let (release, released) = tokio::sync::oneshot::channel();
        let (finished, completed) = tokio::sync::oneshot::channel();

        let caller = tokio::spawn(super::run_account_change(async move {
            started.send(()).unwrap();
            released.await.unwrap();
            finished.send(()).unwrap();
            Ok(())
        }));
        entered.await.unwrap();
        caller.abort();
        assert!(caller.await.unwrap_err().is_cancelled());
        release.send(()).unwrap();
        completed.await.unwrap();
    }

    #[test]
    fn failed_imap_settings_write_restores_the_previous_keychain_entry() {
        use crate::{
            auth::{tests_support::FakeImapKeychain, ImapCredential},
            credentials::ImapPassword,
        };

        let keychain = std::sync::Arc::new(FakeImapKeychain::default());
        let credential = ImapCredential::with_fake_keychain("mail@example.com", keychain.clone());
        let previous = ImapPassword {
            imap: "old-imap".into(),
            smtp: Some("old-smtp".into()),
        };
        let replacement = ImapPassword {
            imap: "new-imap".into(),
            smtp: None,
        };

        for previous in [None, Some(&previous)] {
            if let Some(password) = previous {
                credential.save(password).unwrap();
            }
            let error = super::persist_with_imap_password(
                &credential,
                Some(&replacement),
                previous,
                || {
                    assert_eq!(credential.load().unwrap(), replacement);
                    Err::<(), _>("settings write failed".into())
                },
            )
            .unwrap_err();
            assert_eq!(error.to_string(), "settings write failed");
            let fresh = ImapCredential::with_fake_keychain("mail@example.com", keychain.clone());
            assert_eq!(fresh.load().ok().as_ref(), previous);
            assert_eq!(credential.load().ok().as_ref(), previous);
        }
    }

    fn imap_setup_request() -> super::ImapSetupRequest {
        serde_json::from_value(serde_json::json!({
            "email": "imap@example.com", "imapHost": "incoming.example.com", "imapPort": 993,
            "imapSecurity": "implicit_tls", "imapUsername": "incoming", "imapPassword": "secret",
            "smtpHost": "outgoing.example.com", "smtpPort": 587, "smtpSecurity": "start_tls",
            "smtpUsername": "outgoing", "smtpPassword": null,
            "imapPinnedFingerprint": null, "smtpPinnedFingerprint": null,
            "labelStorage": "folders", "labelContainer": "Labels"
        }))
        .unwrap()
    }

    #[tokio::test]
    async fn finishing_imap_setup_registers_live_sync_and_replaces_the_previous_poller() {
        use std::sync::Arc;
        let database = Arc::new(Database::open_memory());
        let request = imap_setup_request();
        super::save_tested_imap_settings(&database, &request, None, None).unwrap();
        let accounts: super::AccountRegistry = Arc::default();
        let (cancelled_tx, cancelled_rx) = tokio::sync::oneshot::channel::<()>();
        let (started_tx, started_rx) = tokio::sync::oneshot::channel();
        let make_account = |task| {
            let auth = AuthConfig::default()
                .mail_account(MailProviderKind::Imap, &request.email)
                .unwrap();
            super::ConnectedAccount {
                sync: crate::sync::SyncService::new(database.clone(), auth.clone()),
                auth,
                poll_task: task,
            }
        };
        let task = tokio::spawn(async move {
            let _guard = cancelled_tx;
            started_tx.send(()).unwrap();
            std::future::pending::<()>().await;
        });
        super::register_finished_imap_account(&accounts, request.email.clone(), || {
            make_account(task)
        })
        .await;
        started_rx.await.unwrap();
        {
            let accounts = accounts.lock().await;
            let account = accounts
                .get(&request.email)
                .expect("available immediately without restart");
            assert_eq!(account.auth.mail_provider(), MailProviderKind::Imap);
            assert_eq!(account.auth.key(), request.email);
        }
        super::register_finished_imap_account(&accounts, request.email.clone(), || {
            make_account(tokio::spawn(async {}))
        })
        .await;
        tokio::time::timeout(std::time::Duration::from_secs(2), cancelled_rx)
            .await
            .expect("previous poller must stop")
            .unwrap_err();
        assert_eq!(accounts.lock().await.len(), 1);
    }

    #[test]
    fn tested_imap_setup_saves_independent_pins_and_now_registers_the_account() {
        let database = Database::open_memory();
        let request = imap_setup_request();
        let incoming = super::imap::Sha256Fingerprint::from_bytes([1; 32]);
        let outgoing = super::imap::Sha256Fingerprint::from_bytes([2; 32]);
        let account =
            super::save_tested_imap_settings(&database, &request, Some(incoming), Some(outgoing))
                .unwrap();
        assert_eq!(account.provider, "imap");
        let saved = database
            .imap_account_settings(&request.email)
            .unwrap()
            .unwrap();
        assert_eq!(
            saved.pinned_fingerprints["incoming.example.com:993"],
            incoming.to_hex()
        );
        assert_eq!(
            saved.pinned_fingerprints["outgoing.example.com:587"],
            outgoing.to_hex()
        );
        // Phase 2 Slice 5a INTENTIONALLY changes the previous contract: a
        // set-up IMAP account now ENTERS the startup registry (it has a real
        // provider and syncs), rather than being skipped. Its password is in
        // the keychain from "test and save", so it starts ready to sync.
        let credentials =
            startup_account_credentials(&database, &AuthConfig::google_for_test(), false);
        let keys: Vec<_> = credentials.iter().map(|(key, _)| key.as_str()).collect();
        assert_eq!(keys, ["imap@example.com"]);
        assert_eq!(credentials[0].1.mail_provider(), MailProviderKind::Imap);

        // A CA-trusted SMTP endpoint has no pin even when IMAP needs one.
        super::save_tested_imap_settings(&database, &request, Some(incoming), None).unwrap();
        let saved = database
            .imap_account_settings(&request.email)
            .unwrap()
            .unwrap();
        assert_eq!(saved.pinned_fingerprints.len(), 1);
        assert!(!saved
            .pinned_fingerprints
            .contains_key("outgoing.example.com:587"));
        assert_eq!(database.list_accounts().unwrap().len(), 1);
    }

    #[test]
    fn setup_cannot_replace_an_existing_gmail_mailbox() {
        let database = Database::open_memory();
        let request = imap_setup_request();
        database
            .adopt_mail_account(&request.email, MailProviderKind::Gmail)
            .unwrap();
        assert!(super::save_tested_imap_settings(&database, &request, None, None).is_err());
        assert_eq!(
            database
                .get_account(&request.email)
                .unwrap()
                .unwrap()
                .provider,
            "gmail"
        );
        assert!(database
            .imap_account_settings(&request.email)
            .unwrap()
            .is_none());
    }

    #[test]
    fn confirmed_mailbox_mapping_preserves_identifiers_in_saved_settings() {
        let database = Database::open_memory();
        let request = imap_setup_request();
        super::save_tested_imap_settings(&database, &request, None, None).unwrap();
        let settings = database
            .imap_account_settings(&request.email)
            .unwrap()
            .unwrap();
        let commit: super::ImapMailboxMappingCommit = serde_json::from_value(serde_json::json!({
            "email": request.email, "archive": " Archive ", "createArchive": null,
            "mailboxOverrides": { "sent": "Sent ", "junk": " Junk", "all": " " },
            "labelContainer": " Labels "
        }))
        .unwrap();
        super::save_imap_mailbox_mapping(&database, settings, commit, false).unwrap();
        let settings = database
            .imap_account_settings(&request.email)
            .unwrap()
            .unwrap();
        assert_eq!(settings.archive_mailbox.as_deref(), Some(" Archive "));
        assert_eq!(settings.mailbox_overrides["sent"], "Sent ");
        assert_eq!(settings.mailbox_overrides["junk"], " Junk");
        assert_eq!(settings.mailbox_overrides["all"], " ");
        assert_eq!(settings.label_container.as_deref(), Some(" Labels "));

        let commit: super::ImapMailboxMappingCommit = serde_json::from_value(serde_json::json!({
            "email": request.email, "archive": null, "createArchive": " New Archive ",
            "mailboxOverrides": { "sent": "" }, "labelContainer": null
        }))
        .unwrap();
        assert_eq!(commit.archive_choice().unwrap(), " New Archive ");
        super::save_imap_mailbox_mapping(&database, settings, commit, false).unwrap();
        let settings = database
            .imap_account_settings(&request.email)
            .unwrap()
            .unwrap();
        assert_eq!(settings.archive_mailbox.as_deref(), Some(" New Archive "));
        assert!(!settings.mailbox_overrides.contains_key("sent"));
        assert_eq!(settings.mailbox_overrides["junk"], " Junk");
        assert_eq!(settings.label_container, None);
    }

    fn connection_update(json: serde_json::Value) -> super::ImapConnectionUpdate {
        let mut base = serde_json::json!({
            "email": "imap@example.com", "imapHost": "incoming.example.com", "imapPort": 993,
            "imapSecurity": "implicit_tls", "imapUsername": "incoming",
            "smtpHost": "outgoing.example.com", "smtpPort": 587, "smtpSecurity": "start_tls",
            "smtpUsername": "outgoing"
        });
        base.as_object_mut()
            .unwrap()
            .extend(json.as_object().unwrap().clone());
        serde_json::from_value(base).unwrap()
    }

    #[test]
    fn connection_update_changes_only_server_fields_and_keeps_account_choices() {
        let database = Database::open_memory();
        let request = imap_setup_request();
        let incoming = super::imap::Sha256Fingerprint::from_bytes([1; 32]);
        super::save_tested_imap_settings(&database, &request, Some(incoming), None).unwrap();
        let mut before = database
            .imap_account_settings(&request.email)
            .unwrap()
            .unwrap();
        before.archive_mailbox = Some("Archive".into());
        before.server_saves_sent = true;
        before.attachment_download_mode = super::imap::AttachmentDownloadMode::OnDemand;
        before.identities.push(super::imap::Identity {
            address: "alias@example.com".into(),
            display_name: Some("Alias".into()),
            ..Default::default()
        });

        let update = connection_update(serde_json::json!({
            "smtpHost": "relay.example.com", "smtpPort": 465, "smtpSecurity": "implicit_tls",
            "smtpUsername": "relay", "password": null
        }));
        let imap_pin =
            super::resolve_connection_pin(&before, &update.imap_host, update.imap_port, None)
                .unwrap();
        let smtp_pin =
            super::resolve_connection_pin(&before, &update.smtp_host, update.smtp_port, None)
                .unwrap();
        // The unchanged incoming endpoint keeps its pin; the new SMTP host has none.
        assert_eq!(imap_pin, Some(incoming));
        assert_eq!(smtp_pin, None);

        let merged =
            super::merge_imap_connection_update(before.clone(), &update, imap_pin, smtp_pin);
        assert_eq!(merged.smtp_host, "relay.example.com");
        assert_eq!(merged.smtp_port, 465);
        assert_eq!(merged.smtp_username, "relay");
        assert_eq!(merged.imap_host, before.imap_host);
        assert_eq!(merged.identities, before.identities);
        assert_eq!(merged.archive_mailbox, before.archive_mailbox);
        assert_eq!(merged.label_storage, before.label_storage);
        assert_eq!(merged.label_container, before.label_container);
        assert!(merged.server_saves_sent);
        assert_eq!(
            merged.attachment_download_mode,
            super::imap::AttachmentDownloadMode::OnDemand
        );
        assert_eq!(merged.pinned_fingerprints.len(), 1);
        assert_eq!(
            merged.pinned_fingerprints["incoming.example.com:993"],
            incoming.to_hex()
        );
    }

    #[test]
    fn imap_attachment_download_mode_round_trips_and_rejects_non_imap_accounts() {
        let database = Database::open_memory();
        assert!(super::imap_settings_or_reject(&database, "missing@example.com").is_err());

        let request = imap_setup_request();
        let incoming = super::imap::Sha256Fingerprint::from_bytes([0x44; 32]);
        super::save_tested_imap_settings(&database, &request, Some(incoming), None).unwrap();
        let mut settings = super::imap_settings_or_reject(&database, &request.email).unwrap();
        assert_eq!(
            settings.attachment_download_mode,
            super::imap::AttachmentDownloadMode::Automatic
        );

        for mode in [
            super::imap::AttachmentDownloadMode::All,
            super::imap::AttachmentDownloadMode::OnDemand,
            super::imap::AttachmentDownloadMode::Automatic,
        ] {
            settings.attachment_download_mode = mode;
            database
                .save_imap_account_settings(&request.email, &settings)
                .unwrap();
            assert_eq!(
                super::imap_settings_or_reject(&database, &request.email)
                    .unwrap()
                    .attachment_download_mode,
                mode
            );
        }
    }

    #[test]
    fn connection_update_replaces_a_pin_only_when_a_new_certificate_is_trusted() {
        let database = Database::open_memory();
        let request = imap_setup_request();
        let old = super::imap::Sha256Fingerprint::from_bytes([1; 32]);
        let new = super::imap::Sha256Fingerprint::from_bytes([3; 32]);
        super::save_tested_imap_settings(&database, &request, Some(old), None).unwrap();
        let settings = database
            .imap_account_settings(&request.email)
            .unwrap()
            .unwrap();

        let trusted = super::resolve_connection_pin(
            &settings,
            "incoming.example.com",
            993,
            Some(&new.to_hex()),
        )
        .unwrap();
        assert_eq!(trusted, Some(new));
        // An empty value is "nothing newly trusted", not a cleared pin.
        let kept = super::resolve_connection_pin(&settings, "incoming.example.com", 993, Some(""))
            .unwrap();
        assert_eq!(kept, Some(old));
        // A pin never follows the user to a different port or host.
        assert_eq!(
            super::resolve_connection_pin(&settings, "incoming.example.com", 143, None).unwrap(),
            None
        );
        assert_eq!(
            super::resolve_connection_pin(&settings, "other.example.com", 993, None).unwrap(),
            None
        );
        assert!(super::resolve_connection_pin(
            &settings,
            "incoming.example.com",
            993,
            Some("not hex")
        )
        .is_err());

        // Moving the incoming port drops the pin for the old endpoint.
        let update = connection_update(serde_json::json!({ "imapPort": 1143 }));
        let merged = super::merge_imap_connection_update(settings, &update, None, None);
        assert!(merged.pinned_fingerprints.is_empty());
    }

    #[test]
    fn only_a_reachable_pinned_server_with_a_different_certificate_is_reported() {
        let database = Database::open_memory();
        let request = imap_setup_request();
        let pinned = super::imap::Sha256Fingerprint::from_bytes([1; 32]);
        let rotated = super::imap::Sha256Fingerprint::from_bytes([3; 32]);
        super::save_tested_imap_settings(&database, &request, Some(pinned), None).unwrap();
        let settings = database
            .imap_account_settings(&request.email)
            .unwrap()
            .unwrap();
        let probe = |fingerprint: super::imap::Sha256Fingerprint| {
            Ok(super::imap::CertificateProbe {
                certificate: super::imap::CertificateInfo {
                    subject: "CN=127.0.0.1".into(),
                    issuer: "CN=127.0.0.1".into(),
                    sha256_fingerprint: fingerprint.to_hex(),
                },
                trusted_by_platform: false,
            })
        };
        let changed = |host: &str, port: u16, result| {
            super::changed_certificate(&settings, host, port, result).is_some()
        };
        assert!(changed("incoming.example.com", 993, probe(rotated)));
        assert!(!changed("incoming.example.com", 993, probe(pinned)));
        // The unpinned SMTP endpoint is never "changed".
        assert!(!changed("outgoing.example.com", 587, probe(rotated)));
        // An unreachable server is not evidence of a change.
        assert!(!changed(
            "incoming.example.com",
            993,
            Err(crate::provider::ProviderError::TransientTransport(
                "refused".into()
            ))
        ));
    }

    #[test]
    fn connection_settings_never_carry_a_password_or_fingerprint_value() {
        let database = Database::open_memory();
        let request = imap_setup_request();
        let incoming = super::imap::Sha256Fingerprint::from_bytes([1; 32]);
        super::save_tested_imap_settings(&database, &request, Some(incoming), None).unwrap();
        let settings = database
            .imap_account_settings(&request.email)
            .unwrap()
            .unwrap();
        let json = serde_json::to_value(super::ImapConnectionSettings::from(&settings)).unwrap();
        assert_eq!(json["imapHost"], "incoming.example.com");
        assert_eq!(json["imapSecurity"], "implicit_tls");
        assert_eq!(json["smtpUsername"], "outgoing");
        assert_eq!(json["imapCertificatePinned"], true);
        assert_eq!(json["smtpCertificatePinned"], false);
        let text = json.to_string();
        assert!(!text.contains("secret"));
        assert!(!text.contains(&incoming.to_hex()));
    }

    #[test]
    fn confirming_without_an_archive_choice_leaves_settings_unchanged() {
        let database = Database::open_memory();
        let request = imap_setup_request();
        super::save_tested_imap_settings(&database, &request, None, None).unwrap();
        let before = database
            .imap_account_settings(&request.email)
            .unwrap()
            .unwrap();
        for archive in [None, Some("")] {
            let commit = super::ImapMailboxMappingCommit {
                email: request.email.clone(),
                archive: archive.map(str::to_string),
                create_archive: None,
                mailbox_overrides: Default::default(),
                label_container: None,
            };
            assert!(
                super::save_imap_mailbox_mapping(&database, before.clone(), commit, false).is_err()
            );
            assert_eq!(
                database
                    .imap_account_settings(&request.email)
                    .unwrap()
                    .unwrap(),
                before
            );
        }
    }

    #[test]
    fn a_verified_label_archive_keeps_all_mail_separate_from_an_archive_destination() {
        let database = Database::open_memory();
        let request = imap_setup_request();
        super::save_tested_imap_settings(&database, &request, None, None).unwrap();
        let settings = database
            .imap_account_settings(&request.email)
            .unwrap()
            .unwrap();
        let commit = super::ImapMailboxMappingCommit {
            email: request.email.clone(),
            archive: None,
            create_archive: None,
            mailbox_overrides: std::collections::BTreeMap::from([(
                "all".into(),
                "Everything".into(),
            )]),
            label_container: None,
        };
        super::save_imap_mailbox_mapping(&database, settings, commit, true).unwrap();
        let saved = database
            .imap_account_settings(&request.email)
            .unwrap()
            .unwrap();
        assert_eq!(saved.archive_mailbox, None);
        assert_eq!(saved.mailbox_overrides["all"], "Everything");
    }

    fn microsoft_settings(email: &str) -> super::imap::ImapAccountSettings {
        super::imap::ImapAccountSettings {
            imap_host: "outlook.office365.com".into(),
            imap_port: 993,
            imap_security: super::imap::SecurityMode::ImplicitTls,
            imap_username: email.into(),
            smtp_host: "smtp.office365.com".into(),
            smtp_port: 587,
            smtp_security: super::imap::SecurityMode::StartTls,
            smtp_username: email.into(),
            mailbox_overrides: Default::default(),
            archive_mailbox: None,
            label_storage: super::imap::LabelStorage::Keywords,
            label_container: None,
            identities: vec![super::imap::Identity {
                address: email.into(),
                display_name: None,
                ..Default::default()
            }],
            pinned_fingerprints: Default::default(),
            server_saves_sent: false,
            attachment_download_mode: Default::default(),
            auth_method: super::imap::ImapAuthMethod::MicrosoftOAuth,
        }
    }

    #[test]
    fn list_enrichment_flags_a_missing_entra_client_and_names_the_builtin() {
        let database = Database::open_memory();
        database
            .adopt_mail_account_with_client(
                "org@example.com",
                MailProviderKind::Imap,
                Some("org-client"),
            )
            .unwrap();
        database
            .save_imap_account_settings("org@example.com", &microsoft_settings("org@example.com"))
            .unwrap();
        database
            .adopt_mail_account_with_client("builtin@example.com", MailProviderKind::Imap, None)
            .unwrap();
        database
            .save_imap_account_settings(
                "builtin@example.com",
                &microsoft_settings("builtin@example.com"),
            )
            .unwrap();
        let config = AuthConfig::microsoft_for_test();

        let mut org = database.get_account("org@example.com").unwrap().unwrap();
        assert_eq!(
            org.imap_auth_method,
            Some(super::imap::ImapAuthMethod::MicrosoftOAuth)
        );
        super::enrich_microsoft_imap_account(&config, &mut org);
        assert!(org.oauth_client_missing);
        assert_eq!(org.status, "needs_reauth");

        config
            .register_microsoft_client("org-client".into(), "contoso.onmicrosoft.com")
            .unwrap();
        let mut org = database.get_account("org@example.com").unwrap().unwrap();
        super::enrich_microsoft_imap_account(&config, &mut org);
        assert!(!org.oauth_client_missing);
        assert_eq!(org.status, "connected");

        let mut builtin = database
            .get_account("builtin@example.com")
            .unwrap()
            .unwrap();
        super::enrich_microsoft_imap_account(&config, &mut builtin);
        assert!(!builtin.oauth_client_missing);
        assert_eq!(
            builtin.oauth_client_name.as_deref(),
            Some("Built-in Microsoft OAuth client")
        );

        // A password IMAP account is never flagged.
        let request = imap_setup_request();
        super::save_tested_imap_settings(&database, &request, None, None).unwrap();
        let mut password = database.get_account(&request.email).unwrap().unwrap();
        assert_eq!(
            password.imap_auth_method,
            Some(super::imap::ImapAuthMethod::Password)
        );
        super::enrich_microsoft_imap_account(&config, &mut password);
        assert!(!password.oauth_client_missing);
        assert_eq!(password.status, "connected");
    }

    #[test]
    fn reconnect_resolves_microsoft_credentials_for_same_and_replacement_clients() {
        let config = AuthConfig::microsoft_for_test();
        config
            .register_microsoft_client("client-a".into(), "contoso.onmicrosoft.com")
            .unwrap();
        config
            .register_microsoft_client("client-b".into(), "fabrikam.onmicrosoft.com")
            .unwrap();
        let method = Some(super::imap::ImapAuthMethod::MicrosoftOAuth);

        let same = super::reconnect_auth(
            &config,
            MailProviderKind::Imap,
            "org@example.com",
            method,
            Some("client-a"),
        )
        .unwrap();
        assert!(same.credential().is_some());
        assert_eq!(same.key(), "org@example.com");

        let replacement = super::reconnect_auth(
            &config,
            MailProviderKind::Imap,
            "org@example.com",
            method,
            Some("client-b"),
        )
        .unwrap();
        assert!(replacement.credential().is_some());
        assert_eq!(
            crate::auth::scoped_keychain_account("org@example.com", Some("client-b")),
            "org@example.com|client-b"
        );

        assert!(super::reconnect_auth(
            &config,
            MailProviderKind::Imap,
            "org@example.com",
            method,
            Some("missing"),
        )
        .is_err());
        // Bundled (unbound) resolves through the built-in client.
        assert!(super::reconnect_auth(
            &config,
            MailProviderKind::Imap,
            "org@example.com",
            method,
            None
        )
        .unwrap()
        .credential()
        .is_some());
        // Password IMAP keeps its password credential (no OAuth leg).
        let password = super::reconnect_auth(
            &config,
            MailProviderKind::Imap,
            "org@example.com",
            Some(super::imap::ImapAuthMethod::Password),
            None,
        )
        .unwrap();
        assert!(password.credential().is_none());
    }

    #[test]
    fn removal_fallback_resolves_the_scoped_microsoft_credential() {
        let config = AuthConfig::microsoft_for_test();
        config
            .register_microsoft_client("client-a".into(), "contoso.onmicrosoft.com")
            .unwrap();
        let method = Some(super::imap::ImapAuthMethod::MicrosoftOAuth);

        let fallback = super::removal_auth_fallback(
            &config,
            MailProviderKind::Imap,
            "org@example.com",
            method,
            Some("client-a"),
        )
        .expect("a registered Microsoft client resolves");
        assert!(
            fallback.credential().is_some(),
            "disconnect deletes the scoped Microsoft token"
        );

        assert!(
            super::removal_auth_fallback(
                &config,
                MailProviderKind::Imap,
                "org@example.com",
                method,
                Some("missing"),
            )
            .is_none(),
            "an unresolvable client falls back to the scoped keychain delete in remove_account"
        );

        let password = super::removal_auth_fallback(
            &config,
            MailProviderKind::Imap,
            "org@example.com",
            Some(super::imap::ImapAuthMethod::Password),
            None,
        )
        .expect("password IMAP resolves its usual credential");
        assert!(password.credential().is_none());
    }

    #[test]
    fn connection_settings_carry_the_auth_method_and_updates_keep_it() {
        let database = Database::open_memory();
        let request = imap_setup_request();
        super::save_tested_imap_settings(&database, &request, None, None).unwrap();
        let password_settings = database
            .imap_account_settings(&request.email)
            .unwrap()
            .unwrap();
        let json =
            serde_json::to_value(super::ImapConnectionSettings::from(&password_settings)).unwrap();
        assert_eq!(json["authMethod"], "password");

        let mut ms_settings = microsoft_settings("org@example.com");
        ms_settings.imap_host = "incoming.example.com".into();
        ms_settings.smtp_host = "outgoing.example.com".into();
        let json = serde_json::to_value(super::ImapConnectionSettings::from(&ms_settings)).unwrap();
        assert_eq!(json["authMethod"], "microsoft_oauth");

        let update = connection_update(serde_json::json!({ "imapPort": 1143 }));
        let merged = super::merge_imap_connection_update(ms_settings, &update, None, None);
        assert_eq!(
            merged.auth_method,
            super::imap::ImapAuthMethod::MicrosoftOAuth
        );
    }

    #[test]
    fn auth_status_carries_microsoft_oauth_flags() {
        let status = crate::models::AuthStatus {
            configured: false,
            connected: false,
            calendar_connected: false,
            gmail_configured: false,
            calendar_configured: false,
            bundled_calendar: false,
            env_override: false,
            microsoft_oauth_configured: true,
            bundled_microsoft: true,
        };
        let json = serde_json::to_value(&status).unwrap();
        assert_eq!(json["microsoftOauthConfigured"], true);
        assert_eq!(json["bundledMicrosoft"], true);
    }

    #[tokio::test]
    async fn open_saved_imap_session_refuses_missing_entra_client_without_network() {
        let database = std::sync::Arc::new(Database::open_memory());
        let settings = microsoft_settings("org@example.com");
        database
            .adopt_tested_imap_account_with_client(
                "org@example.com",
                &settings,
                Some("missing-client"),
            )
            .unwrap();
        assert_eq!(
            database
                .account_oauth_client_id("org@example.com")
                .unwrap()
                .as_deref(),
            Some("missing-client")
        );
        let error = match super::open_saved_imap_session(
            &database,
            &AuthConfig::default(),
            "org@example.com",
            &settings,
        )
        .await
        {
            Ok(_) => panic!("missing Entra client must fail before opening a session"),
            Err(error) => error.to_string(),
        };
        assert!(
            error.contains("Microsoft") || error.contains("client") || error.contains("Entra"),
            "unexpected error: {error}"
        );
    }

    #[test]
    fn switching_microsoft_oauth_imap_to_password_clears_oauth_client_binding() {
        let database = Database::open_memory();
        let request = imap_setup_request();
        let ms = microsoft_settings(&request.email);
        database
            .adopt_tested_imap_account_with_client(&request.email, &ms, Some("org-client"))
            .unwrap();
        assert_eq!(
            database
                .account_oauth_client_id(&request.email)
                .unwrap()
                .as_deref(),
            Some("org-client")
        );

        super::save_tested_imap_settings(&database, &request, None, None).unwrap();
        assert_eq!(
            database.account_oauth_client_id(&request.email).unwrap(),
            None
        );
        let saved = database
            .imap_account_settings(&request.email)
            .unwrap()
            .unwrap();
        assert_eq!(saved.auth_method, super::imap::ImapAuthMethod::Password);
    }

    #[test]
    fn resolve_reconnect_client_distinguishes_keep_builtin_and_org_client() {
        assert_eq!(super::resolve_reconnect_client(None, None), (false, None));
        assert_eq!(
            super::resolve_reconnect_client(Some("org-a"), None),
            (false, Some("org-a".into()))
        );
        assert_eq!(
            super::resolve_reconnect_client(Some("org-a"), Some("")),
            (true, None)
        );
        assert_eq!(
            super::resolve_reconnect_client(Some("org-a"), Some("   ")),
            (true, None)
        );
        assert_eq!(
            super::resolve_reconnect_client(None, Some("")),
            (false, None)
        );
        assert_eq!(
            super::resolve_reconnect_client(None, Some("org-b")),
            (true, Some("org-b".into()))
        );
        assert_eq!(
            super::resolve_reconnect_client(Some("org-a"), Some(" org-b ")),
            (true, Some("org-b".into()))
        );
        assert_eq!(
            super::resolve_reconnect_client(Some("org-a"), Some("org-a")),
            (false, Some("org-a".into()))
        );

        let database = Database::open_memory();
        database
            .adopt_mail_account_with_client(
                "org@example.com",
                MailProviderKind::Imap,
                Some("org-a"),
            )
            .unwrap();
        database
            .replace_mail_account_client("org@example.com", MailProviderKind::Imap, None)
            .unwrap();
        assert_eq!(
            database.account_oauth_client_id("org@example.com").unwrap(),
            None
        );
    }
}
