use std::time::Duration;

use tauri::{Manager, State};

use super::{register_finished_imap_account, run_account_change, AccountAuth, MailProviderKind};
use crate::db::{GmailImapSwitchPreview, SplitLabelChoice};
use crate::models::{Account, Label};
use crate::provider::imap::{
    self,
    plan::{build_native_plan, CatalogMailbox},
    ImapSession as _, SecurityMode,
};
use crate::{
    kick_replicated_sync, log_failure, run_database_task, spawn_synced_account, AppError,
    AppResult, AppState,
};

#[tauri::command]
pub(crate) async fn preview_gmail_imap_switch(
    email: String,
    password: String,
    state: State<'_, AppState>,
) -> AppResult<GmailImapSwitchPreview> {
    {
        let database = state.database.clone();
        let email_for_check = email.clone();
        run_database_task(move || database.require_gmail_imap_switch(&email_for_check)).await?;
    }
    let (_, labels) = test_connection(&email, &password).await?;
    // Refresh saved label names when OAuth still works. The app-password
    // switch also works with expired OAuth, using cached names or the user's
    // explicit selection from the authenticated IMAP catalog.
    let previous = state
        .accounts
        .lock()
        .await
        .get(&email)
        .map(|account| account.auth.clone());
    let current_provider = match previous.filter(AccountAuth::available) {
        Some(auth) => {
            let database = state.database.clone();
            run_database_task(move || auth.provider(&database))
                .await
                .ok()
        }
        None => None,
    };
    let current = if let Some(provider) = current_provider {
        tokio::time::timeout(Duration::from_secs(5), provider.list_labels())
            .await
            .ok()
            .and_then(Result::ok)
    } else {
        None
    };
    let _guard = state.correspondence.gate.write().await;
    let database = state.database.clone();
    run_database_task(move || -> AppResult<GmailImapSwitchPreview> {
        database.require_gmail_imap_switch(&email)?;
        if let Some(current) = &current {
            crate::db::cache_label_listing(&database, &email, current);
        }
        Ok(database.preview_gmail_imap_switch(&email, labels)?)
    })
    .await
}

#[tauri::command]
pub(crate) async fn switch_gmail_to_imap(
    email: String,
    password: String,
    choices: Vec<SplitLabelChoice>,
    app: tauri::AppHandle,
) -> AppResult<Account> {
    run_account_change(async move {
        let state = app.state::<AppState>();
        switch_gmail_to_imap_internal(email, password, choices, state, app.clone()).await
    })
    .await
}

async fn switch_gmail_to_imap_internal(
    email: String,
    password: String,
    choices: Vec<SplitLabelChoice>,
    state: State<'_, AppState>,
    app: tauri::AppHandle,
) -> AppResult<Account> {
    let old_client_id = {
        let database = state.database.clone();
        let email_for_reads = email.clone();
        run_database_task(move || -> AppResult<Option<String>> {
            database.require_gmail_imap_switch(&email_for_reads)?;
            Ok(database.account_oauth_client_id(&email_for_reads)?)
        })
        .await?
    };
    let (settings, labels) = test_connection(&email, &password).await?;
    let _guard = state.correspondence.gate.write().await;
    {
        let database = state.database.clone();
        let email_for_check = email.clone();
        run_database_task(move || database.require_gmail_imap_switch(&email_for_check)).await?;
    }
    let auth = state
        .auth_config
        .mail_account(MailProviderKind::Imap, &email)?;
    let AccountAuth::Imap(credential) = &auth else {
        return Err("Expected an IMAP credential.".into());
    };
    // The correspondence worker shares this gate. Retire the old sync engine
    // too, so neither work stream can finish a Gmail operation after commit.
    let old_service = state
        .accounts
        .lock()
        .await
        .get(&email)
        .map(|account| account.sync.clone());
    if let Some(service) = &old_service {
        service.retire().await;
    }
    let schedule_owner = crate::scheduled_send::keychain_identity(false).ok();
    let switched = {
        let database = state.database.clone();
        let credential = credential.clone();
        let email_for_switch = email.clone();
        run_database_task(move || -> AppResult<Account> {
            let previous_password = credential.load().ok();
            credential.save(&crate::credentials::ImapPassword {
                imap: password,
                smtp: None,
            })?;
            match database.switch_gmail_to_imap(
                &email_for_switch,
                settings,
                &labels,
                &choices,
                schedule_owner.as_deref(),
            ) {
                Ok(account) => Ok(account),
                Err(error) => {
                    let restored = match previous_password {
                        Some(previous) => credential.save(&previous),
                        None => credential.disconnect(),
                    };
                    log_failure("restoring the previous IMAP credential", restored);
                    Err(error.into())
                }
            }
        })
        .await
    };
    let account = match switched {
        Ok(account) => account,
        Err(error) => {
            if let Some(service) = &old_service {
                service.resume();
            }
            return Err(error);
        }
    };
    register_finished_imap_account(&state.accounts, email.clone(), || {
        spawn_synced_account(state.database.clone(), auth, true, app)
    })
    .await;

    let cleared = {
        let email_for_clear = email.clone();
        let old_client_id_for_clear = old_client_id.clone();
        run_database_task(move || {
            clear_previous_gmail_credential(
                &email_for_clear,
                old_client_id_for_clear.as_deref(),
                crate::auth::delete_mail_oauth_keychain_entry,
            )
        })
        .await
    };
    log_failure("clearing the old Gmail credential", cleared);
    let cleaned = {
        let correspondence = state.correspondence.clone();
        tokio::task::spawn_blocking(move || correspondence.cleanup())
            .await
            .map_err(|error| AppError::message(error.to_string()))
            .and_then(|result| result)
    };
    log_failure("clearing unused outgoing attachments", cleaned);
    kick_replicated_sync(&state);
    Ok(account)
}

fn clear_previous_gmail_credential(
    email: &str,
    old_client_id: Option<&str>,
    delete: impl FnOnce(&str, Option<&str>) -> Result<(), String>,
) -> Result<(), String> {
    // The IMAP password replaced any unscoped OAuth token at the account's
    // Keychain entry. Only client-scoped OAuth tokens have a separate entry.
    // Delete it locally because revoking the grant could invalidate Calendar.
    if let Some(client_id) = old_client_id {
        delete(email, Some(client_id))?;
    }
    Ok(())
}

/// Fixed TLS endpoints and the existing account as the username ensure that
/// native IDs are carried across only for the same Gmail mailbox.
async fn test_connection(
    email: &str,
    password: &str,
) -> AppResult<(imap::ImapAccountSettings, Vec<Label>)> {
    let settings = imap::ImapAccountSettings {
        imap_host: "imap.gmail.com".into(),
        imap_port: 993,
        imap_security: SecurityMode::ImplicitTls,
        imap_username: email.into(),
        smtp_host: "smtp.gmail.com".into(),
        smtp_port: 587,
        smtp_security: SecurityMode::StartTls,
        smtp_username: email.into(),
        mailbox_overrides: Default::default(),
        archive_mailbox: None,
        label_storage: imap::LabelStorage::Folders,
        label_container: None,
        identities: vec![imap::Identity {
            address: email.into(),
            ..Default::default()
        }],
        pinned_fingerprints: Default::default(),
        server_saves_sent: false,
        attachment_download_mode: imap::AttachmentDownloadMode::default(),
        auth_method: imap::ImapAuthMethod::Password,
    };
    tokio::time::timeout(Duration::from_secs(45), async {
        let session = imap::connect_with_settings(&settings, password).await.map_err(connection_error)?;
        let mailboxes = imap::with_session(session, |mut session| async move {
            let session = &mut *session;
            session.capabilities().await.map_err(connection_error)?;
            if !session.supports_label_extensions() {
                return Err("Gmail’s IMAP server did not offer the identities needed to preserve links to mail.".into());
            }
            session.examine("INBOX").await.map_err(connection_error)?;
            Ok::<_, AppError>(session.list_mailboxes().await.map_err(connection_error)?)
        }).await?;
        let catalog: Vec<_> = mailboxes.iter().filter(|entry| !entry.no_select).map(|entry| {
            CatalogMailbox { name: entry.name.clone(), special_use: entry.special_use.clone() }
        }).collect();
        if !catalog.iter().any(|entry| entry.special_use.as_deref() == Some("\\All")) {
            return Err("Turn on Show in IMAP for All Mail in Gmail settings so ThreeStrands can find your archived conversations.".into());
        }
        let delimiter = mailboxes.iter().find_map(|entry| entry.delimiter.as_deref());
        let plan = build_native_plan(&catalog, delimiter, &settings);
        let labels = plan.label_catalog(
            true,
            catalog.iter().filter(|entry| entry.special_use.is_none()).map(|entry| entry.name.as_str()),
        );
        imap::test_smtp(&settings.smtp_host, settings.smtp_port, settings.smtp_security, None, email, password)
            .await.map_err(connection_error)?;
        Ok((settings, labels))
    }).await.map_err(|_| AppError::message("The Gmail connection test timed out. Try again."))?
}

fn connection_error(error: crate::provider::ProviderError) -> AppError {
    AppError::message(imap::plain_language(&error))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auth::scoped_keychain_account;
    use std::collections::BTreeMap;

    #[test]
    fn switch_cleanup_leaves_the_imap_password_in_the_keychain() {
        const EMAIL: &str = "mailbox@example.com";
        for old_client_id in [None, Some("configured-client")] {
            let mut entries = BTreeMap::from([(EMAIL.to_owned(), "IMAP password")]);
            if let Some(client_id) = old_client_id {
                entries.insert(
                    scoped_keychain_account(EMAIL, Some(client_id)),
                    "OAuth token",
                );
            }
            clear_previous_gmail_credential(EMAIL, old_client_id, |email, client| {
                entries.remove(&scoped_keychain_account(email, client));
                Ok(())
            })
            .unwrap();
            assert_eq!(
                entries,
                BTreeMap::from([(EMAIL.to_owned(), "IMAP password")])
            );
        }
    }
}
