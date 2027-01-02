//! Microsoft Entra OAuth clients (device-local catalog) and the
//! interactive Outlook.com / Microsoft 365 IMAP connect flow.
//!
//! The catalog mirrors the Google OAuth client commands: non-secret
//! metadata lives in the `microsoft_oauth_clients` table (public PKCE
//! clients have no secret), and the in-memory `AuthConfig` catalog is kept
//! in sync so token refresh can resolve a client's tenant.

use std::sync::Arc;

use tauri::State;

use crate::auth::{self, AuthConfig, OAuthCredential};
use crate::commands::accounts::{
    microsoft_oauth_imap_plain_language, microsoft_oauth_smtp_plain_language,
    record_mail_account_with, run_account_change,
};
use crate::db::microsoft_oauth_clients::MicrosoftOAuthClientRecord;
use crate::db::Database;
use crate::models::{Account, MailProviderKind};
use crate::provider::imap;
use crate::{
    authorize_interactively, log_failure, run_database_task, AppError, AppResult, AppState,
};

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct MicrosoftOAuthClientSummary {
    pub client_id: String,
    pub tenant_id: String,
    pub display_name: String,
    pub created_at: String,
    pub org_id: Option<String>,
    pub mail_accounts: Vec<String>,
    pub calendar_accounts: Vec<String>,
}

fn summarize_record_with(
    database: &Database,
    record: MicrosoftOAuthClientRecord,
) -> AppResult<MicrosoftOAuthClientSummary> {
    let (mail_accounts, calendar_accounts) =
        database.microsoft_oauth_client_usage(&record.client_id)?;
    Ok(MicrosoftOAuthClientSummary {
        client_id: record.client_id,
        tenant_id: record.tenant_id,
        display_name: record.display_name,
        created_at: record.created_at,
        org_id: record.org_id,
        mail_accounts,
        calendar_accounts,
    })
}

fn list_microsoft_oauth_clients_with(
    database: &Database,
) -> AppResult<Vec<MicrosoftOAuthClientSummary>> {
    let mut summaries = Vec::new();
    for record in database.list_microsoft_oauth_clients()? {
        summaries.push(summarize_record_with(database, record)?);
    }
    Ok(summaries)
}

fn save_microsoft_oauth_client_with(
    database: &Database,
    auth_config: &AuthConfig,
    client_id: &str,
    tenant_id: &str,
    display_name: &str,
) -> AppResult<MicrosoftOAuthClientSummary> {
    let record =
        database.upsert_microsoft_oauth_client_for_org(client_id, tenant_id, display_name, None)?;
    // The database validated both IDs; registration validates the tenant
    // again before any endpoint is built from it.
    auth_config
        .register_microsoft_client(record.client_id.clone(), &record.tenant_id)
        .map_err(AppError::message)?;
    summarize_record_with(database, record)
}

fn rename_microsoft_oauth_client_with(
    database: &Database,
    client_id: &str,
    display_name: &str,
) -> AppResult<MicrosoftOAuthClientSummary> {
    let record = database.rename_microsoft_oauth_client(client_id, display_name)?;
    summarize_record_with(database, record)
}

fn delete_microsoft_oauth_client_with(
    database: &Database,
    auth_config: &AuthConfig,
    client_id: &str,
) -> AppResult<()> {
    // The database refuses while an account is bound to the client; only a
    // successful delete leaves the runtime catalog.
    database.delete_microsoft_oauth_client(client_id)?;
    auth_config
        .remove_microsoft_client(client_id)
        .map_err(AppError::message)?;
    Ok(())
}

#[tauri::command]
pub(crate) async fn list_microsoft_oauth_clients(
    state: State<'_, AppState>,
) -> AppResult<Vec<MicrosoftOAuthClientSummary>> {
    let database = state.database.clone();
    run_database_task(move || list_microsoft_oauth_clients_with(&database)).await
}

#[tauri::command]
pub(crate) async fn save_microsoft_oauth_client(
    client_id: String,
    tenant_id: String,
    display_name: String,
    state: State<'_, AppState>,
) -> AppResult<MicrosoftOAuthClientSummary> {
    let database = state.database.clone();
    let auth_config = state.auth_config.clone();
    run_database_task(move || {
        save_microsoft_oauth_client_with(
            &database,
            &auth_config,
            &client_id,
            &tenant_id,
            &display_name,
        )
    })
    .await
}

#[tauri::command]
pub(crate) async fn rename_microsoft_oauth_client(
    client_id: String,
    display_name: String,
    state: State<'_, AppState>,
) -> AppResult<MicrosoftOAuthClientSummary> {
    let database = state.database.clone();
    run_database_task(move || {
        rename_microsoft_oauth_client_with(&database, &client_id, &display_name)
    })
    .await
}

#[tauri::command]
pub(crate) async fn delete_microsoft_oauth_client(
    client_id: String,
    state: State<'_, AppState>,
) -> AppResult<()> {
    let database = state.database.clone();
    let auth_config = state.auth_config.clone();
    run_database_task(move || {
        delete_microsoft_oauth_client_with(&database, &auth_config, &client_id)
    })
    .await
}

/// The connect payload: which Entra client to sign in with (the bundled
/// default when omitted), the address the user expects to sign in as, and
/// optional IMAP/SMTP server overrides. Omitted servers default to
/// Outlook.com / Microsoft 365 (`outlook.office365.com:993` implicit TLS,
/// `smtp.office365.com:587` STARTTLS).
#[derive(Debug, Clone, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct MicrosoftImapConnectRequest {
    pub oauth_client_id: Option<String>,
    pub expected_email: Option<String>,
    pub imap_host: Option<String>,
    pub imap_port: Option<u16>,
    pub imap_security: Option<imap::SecurityMode>,
    pub smtp_host: Option<String>,
    pub smtp_port: Option<u16>,
    pub smtp_security: Option<imap::SecurityMode>,
    pub imap_pinned_fingerprint: Option<String>,
    pub smtp_pinned_fingerprint: Option<String>,
}

/// The concrete servers a Microsoft connect verifies against, after
/// defaults and certificate pins are resolved.
#[derive(Debug, Clone)]
pub(super) struct ResolvedMicrosoftServers {
    pub imap_host: String,
    pub imap_port: u16,
    pub imap_security: imap::SecurityMode,
    pub smtp_host: String,
    pub smtp_port: u16,
    pub smtp_security: imap::SecurityMode,
    pub imap_pinned: Option<imap::Sha256Fingerprint>,
    pub smtp_pinned: Option<imap::Sha256Fingerprint>,
}

fn nonempty(value: Option<String>) -> Option<String> {
    value.filter(|value| !value.trim().is_empty())
}

impl ResolvedMicrosoftServers {
    fn from_request(request: &MicrosoftImapConnectRequest) -> AppResult<Self> {
        let parse_pin = |hex: &Option<String>| -> AppResult<Option<imap::Sha256Fingerprint>> {
            match hex.as_deref().map(str::trim).filter(|hex| !hex.is_empty()) {
                Some(hex) => Ok(Some(imap::parse_sha256_fingerprint(hex)?)),
                None => Ok(None),
            }
        };
        Ok(Self {
            imap_host: nonempty(request.imap_host.clone())
                .unwrap_or_else(|| "outlook.office365.com".to_string()),
            imap_port: request.imap_port.unwrap_or(993),
            imap_security: request
                .imap_security
                .unwrap_or(imap::SecurityMode::ImplicitTls),
            smtp_host: nonempty(request.smtp_host.clone())
                .unwrap_or_else(|| "smtp.office365.com".to_string()),
            smtp_port: request.smtp_port.unwrap_or(587),
            smtp_security: request
                .smtp_security
                .unwrap_or(imap::SecurityMode::StartTls),
            imap_pinned: parse_pin(&request.imap_pinned_fingerprint)?,
            smtp_pinned: parse_pin(&request.smtp_pinned_fingerprint)?,
        })
    }
}

/// Resolve `email` to its catalogued IMAP casing when present, and refuse
/// when `email` is already catalogued under a non-IMAP provider so a
/// Microsoft IMAP setup can never replace an existing Gmail account
/// (matching `test_and_save_imap_account`).
async fn resolve_imap_target_email(database: &Arc<Database>, email: &str) -> AppResult<String> {
    let database = database.clone();
    let email = email.to_string();
    run_database_task(move || -> AppResult<String> {
        let resolved = database.catalogued_account_email(&email)?;
        let effective = resolved.unwrap_or_else(|| email.clone());
        if database
            .get_account(&effective)?
            .is_some_and(|account| account.provider != MailProviderKind::Imap.as_str())
        {
            return Err("This address is already set up with a different mail connection.".into());
        }
        Ok(effective)
    })
    .await
}

/// The post-authorization half of `connect_microsoft_imap_account`, split
/// out so tests can drive it with an already-authorized credential (the
/// interactive browser PKCE leg cannot run headless): fetch a fresh token,
/// verify BOTH servers over TLS, and only then persist. Any failure after
/// authorization deletes the just-saved keychain entry and writes no
/// account row.
pub(super) async fn connect_microsoft_imap_account_with_credential(
    database: &Arc<Database>,
    credential: &OAuthCredential,
    verified_email: &str,
    expected_email: Option<&str>,
    oauth_client_id: Option<&str>,
    servers: &ResolvedMicrosoftServers,
) -> AppResult<Account> {
    let discard_and_fail = |credential: &OAuthCredential, error: AppError| {
        log_failure(
            "discarding Microsoft sign-in after a failed connection test",
            credential.disconnect(),
        );
        error
    };
    if let Some(expected) = expected_email {
        if !expected.eq_ignore_ascii_case(verified_email) {
            log_failure(
                "discarding Microsoft sign-in for the wrong account",
                credential.disconnect(),
            );
            return Err(AppError::message(format!(
                "Signed in as {verified_email}, but this setup was for {expected}. \
                 Choose {expected} in the browser and try again."
            )));
        }
    }
    let effective_email = match resolve_imap_target_email(database, verified_email).await {
        Ok(email) => email,
        Err(error) => return Err(discard_and_fail(credential, error)),
    };
    let token = credential.access_token().await.map_err(|error| {
        let message = match error {
            auth::AccessTokenError::ReauthenticationRequired(message) => format!(
                "Microsoft sign-in needs attention: {message} Reconnect the account to continue."
            ),
            auth::AccessTokenError::Transient(message) => {
                format!("Could not refresh Microsoft sign-in. Try again in a moment. ({message})")
            }
        };
        discard_and_fail(credential, AppError::message(message))
    })?;
    let imap_error = |error: crate::provider::ProviderError| {
        discard_and_fail(
            credential,
            AppError::message(microsoft_oauth_imap_plain_language(&error)),
        )
    };
    let smtp_error = |error: crate::provider::ProviderError| {
        discard_and_fail(
            credential,
            AppError::message(microsoft_oauth_smtp_plain_language(&error)),
        )
    };
    let (_, _, supports_keywords) = imap::test_imap_with_auth(
        &servers.imap_host,
        servers.imap_port,
        servers.imap_security,
        servers.imap_pinned,
        &imap::ImapWireAuth::oauth(verified_email.to_string(), token.clone()),
    )
    .await
    .map_err(imap_error)?;
    imap::test_smtp_with_auth(
        &servers.smtp_host,
        servers.smtp_port,
        servers.smtp_security,
        servers.smtp_pinned,
        &imap::SmtpAuth::OAuth {
            username: verified_email.to_string(),
            access_token: token,
        },
    )
    .await
    .map_err(smtp_error)?;

    let mut pinned_fingerprints = std::collections::BTreeMap::new();
    if let Some(pin) = servers.imap_pinned {
        pinned_fingerprints.insert(
            imap::host_port_key(&servers.imap_host, servers.imap_port),
            pin.to_hex(),
        );
    }
    if let Some(pin) = servers.smtp_pinned {
        pinned_fingerprints.insert(
            imap::host_port_key(&servers.smtp_host, servers.smtp_port),
            pin.to_hex(),
        );
    }
    let settings = imap::ImapAccountSettings {
        imap_host: servers.imap_host.clone(),
        imap_port: servers.imap_port,
        imap_security: servers.imap_security,
        imap_username: verified_email.to_string(),
        smtp_host: servers.smtp_host.clone(),
        smtp_port: servers.smtp_port,
        smtp_security: servers.smtp_security,
        smtp_username: verified_email.to_string(),
        mailbox_overrides: std::collections::BTreeMap::new(),
        archive_mailbox: None,
        label_storage: if supports_keywords {
            imap::LabelStorage::Keywords
        } else {
            imap::LabelStorage::None
        },
        label_container: None,
        identities: vec![imap::Identity {
            address: effective_email.clone(),
            display_name: None,
            ..Default::default()
        }],
        pinned_fingerprints,
        server_saves_sent: false,
        attachment_download_mode: imap::AttachmentDownloadMode::default(),
        auth_method: imap::ImapAuthMethod::MicrosoftOAuth,
    };
    if effective_email != verified_email {
        if let Err(error) = credential.rekey_case_variant(&effective_email) {
            return Err(discard_and_fail(credential, AppError::message(error)));
        }
    }
    let database_for_persist = database.clone();
    let email_for_persist = effective_email;
    let client_for_persist = oauth_client_id.map(str::to_string);
    run_database_task(move || -> AppResult<Account> {
        let account = database_for_persist.adopt_tested_imap_account_with_client(
            &email_for_persist,
            &settings,
            client_for_persist.as_deref(),
        )?;
        Ok(account)
    })
    .await
    .map_err(|_| {
        discard_and_fail(
            credential,
            AppError::message(
                "Could not save the Microsoft account settings. Try signing in again.",
            ),
        )
    })
}

/// Sign in to Outlook.com / Microsoft 365 over IMAP with Microsoft OAuth:
/// interactive Entra authorization, then a test-before-save probe of BOTH
/// the IMAP and SMTP servers with the fresh token. On success the account
/// is persisted ready for `discover_imap_mailboxes` ->
/// `commit_imap_mailbox_mapping` -> `finish_imap_account_setup`; polling
/// does not start yet.
#[tauri::command]
pub(crate) async fn connect_microsoft_imap_account(
    request: MicrosoftImapConnectRequest,
    state: State<'_, AppState>,
) -> AppResult<Account> {
    let servers = ResolvedMicrosoftServers::from_request(&request)?;
    let client_id = nonempty(request.oauth_client_id.clone());
    let expected_email = nonempty(request.expected_email.clone());
    // Refuse replacing an existing non-IMAP account before any tokens are
    // saved, when the expected address is known up front.
    if let Some(expected) = &expected_email {
        resolve_imap_target_email(&state.database, expected).await?;
    }
    // Always authorize through the pending placeholder so a mixed-case
    // `expected_email` passes `accept_identity` and is validated
    // case-insensitively after authorization.
    let pending = state
        .auth_config
        .pending_microsoft_imap_account_with_client(client_id.as_deref())?;
    let credential = pending.require_oauth_credential()?.clone();
    let email = authorize_interactively(&state, &credential).await?;

    let database = state.database.clone();
    let replicated = state.replicated_sync.clone();
    run_account_change(async move {
        let account = connect_microsoft_imap_account_with_credential(
            &database,
            &credential,
            &email,
            expected_email.as_deref(),
            client_id.as_deref(),
            &servers,
        )
        .await?;
        let account_for_record = account.clone();
        run_database_task(move || {
            record_mail_account_with(&database, &replicated, &account_for_record)
        })
        .await?;
        Ok(account)
    })
    .await
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use base64::{engine::general_purpose::STANDARD, Engine as _};
    use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt};

    use super::*;
    use crate::auth::{ImapCredential, Tokens};
    use crate::provider::imap::ImapSession as _;

    const USER: &str = "test@example.com";
    const STUB_TOKEN: &str = "stub-access-token";
    const ORG_CLIENT: &str = "11111111-2222-3333-4444-555555555555";

    // A throwaway self-signed cert for 127.0.0.1 (generated for these tests;
    // the client side always pins/verifies by fingerprint, never trusts it
    // as a root). Embedded DER because `rcgen` is a core dev-dependency and
    // cannot be added here.
    const CERT_B64: &str = "MIICvjCCAaagAwIBAgIJAP6KrI6dXnqcMA0GCSqGSIb3DQEBCwUAMBQxEjAQBgNVBAMMCTEyNy4wLjAuMTAeFw0yNzAxMDEyMTEzMDBaFw0zNjEyMjkyMTEzMDBaMBQxEjAQBgNVBAMMCTEyNy4wLjAuMTCCASIwDQYJKoZIhvcNAQEBBQADggEPADCCAQoCggEBAM3fw8DNXCBtdvTcdBxHc5MB6mbcEE/wOeFINPY1/45BqkLaDypOWVbG9646WMfzOTTym/H1PQBZTdKK4qJA51+AWFwHqgLEOQrDmoCtUYqYm7rjzI2c92Sr5pdmy+4QfbwCu1Rfm83ge23Z26xecS/uY/USLsACqXR9jMGMaXaSw8nsSnP3/P6+e0qo8AXQDjkm9oL9Xuf5nxpW5p1Jr55RPBjYvOJBUTdOeyDqKP9PrQUwYHKFSMy/01dILju1Sudt2253BBhITHKN9TzNUgDzfBtc3+ouYGiXPgoUrsuShjtWPMYgissM3SQA1eEP+ehjU+WCipTxrfC8bVKe4vkCAwEAAaMTMBEwDwYDVR0RBAgwBocEfwAAATANBgkqhkiG9w0BAQsFAAOCAQEAEfO2GQYym6cXgdY0PD63pYpcBLOCi3PIvBeAZgAr6nxLzU5xEd3rVMaiQjEcDc/lmXxiFkT3cX0ZTpjlvb1ZeeQlBPtdA+IFqfq+1sbAAUxIlnQaAKOhwk+IKXZJSN7J/eoi/Pb4fF9mq5eDrasZm8gJ9ms9kfWPJhVccLUyVs2AmS3aT5VFQpcNSvSVw8gwSNtJ0a9CtaXWWo7zvo1ODdKlVdx1WR7muG4Ho/r0/FS98wff8pm5LWBQ5sd6U00tHT9LxYxfTdxpFHZV0AIejsKkE6BP+jnbA1wY/rMdGGn64qKF1gatmcxdrYSzPgz7M+xg7uFujUaQoQLlnSPxpA==";
    const KEY_B64: &str = "MIIEvgIBADANBgkqhkiG9w0BAQEFAASCBKgwggSkAgEAAoIBAQDN38PAzVwgbXb03HQcR3OTAepm3BBP8DnhSDT2Nf+OQapC2g8qTllWxveuOljH8zk08pvx9T0AWU3SiuKiQOdfgFhcB6oCxDkKw5qArVGKmJu648yNnPdkq+aXZsvuEH28ArtUX5vN4Htt2dusXnEv7mP1Ei7AAql0fYzBjGl2ksPJ7Epz9/z+vntKqPAF0A45JvaC/V7n+Z8aVuadSa+eUTwY2LziQVE3Tnsg6ij/T60FMGByhUjMv9NXSC47tUrnbdtudwQYSExyjfU8zVIA83wbXN/qLmBolz4KFK7LkoY7VjzGIIrLDN0kANXhD/noY1PlgoqU8a3wvG1SnuL5AgMBAAECggEBALk1CtfSZ4TMtW2HPfWK2hBwcr1iUFJ53Lgsy2iMH4GM1W0a2vXGUlzc1kkpOGF5EAfwEhbT9rLvpDE6vLQXC49A2TzBsFKY0HA8lCwav/adX8v7zzO++FjaxLGDywY6U8Ll+jznXjUSNDgY+6TPuafTIJ2CZAhc3LFtmUkt1lrSBC+zK0sO9l9EHFPc2ChJ0KhAmbOEf+h7m9emdjm1cSTaeOcBb3Ej/7utqQAFDT6IvFGnJLpEDfxUJUfii6qcWpmuB9c/AwP1Z9YgTuRElqpzRxdb7/rx/Yttcl1lCVqoGY8hBkkki+IulAaghoz3AeIblHKihLu53zE3/j3u8eECgYEA8cb2qy2jpS9XaAIU7U/RmTwqJkt/nvvlRsjAhQQg26VbYOR0tpiEF/cdBa7uKWzFoBxDpvQzfJL1Ujy7emFI9whX78Y7PQyjaZX+EATs4sZlUFd9NSBdUzRZPeEYTLb79d46fl2qvkPCnkkZ4LVGCVMFERw/rIHssAMUWC/Y2GUCgYEA2fwegLkQNav6V8aHKHBJU93Zc6JxvfSOqyJKz/SoOIQrP1o+UyGufdS0FTEJD/71/9aqDgKX01zJnsb90v+MPJJbwrJ6IyL8OTo6iwxaoAU8JHnzI86KeS9vgEy7gCeraeM5TGkXKc94fNrLqsAHdpngqxcuC66wXGPIKgWC9QUCgYAIFT3D5Ue2SwniCUfH00ZPmCpUk2uV1hgJMMb263dpwHJ4n8qjHCA2aOWIfhuqON+2hZthZoKeJI+dCzi9U6lL0PSXqInsdZK1AfW3dWKyBi327KXb89QK5xIgtnjIf8mWo7JS7TC7IarM/eamk4je4O6nbslWLBXMoJ26gQb/3QKBgDmdg8puH7Sv8glFNfAgTaFXH+SKaRnWC+d7tt5kQho+BNhH1/VND7u+fqKjRUvvDcJDUMtHMC3zdm77FZexZ7WS0aISXmnvE09k7phV+ZYWDCFwAi3Sp5MEUKpOnbhvw8THBBwIItEwPx5xDifhfZeBcHqIM+lukLq6vOsubcCpAoGBANOHSDHf92yEpO/ZR1/wJU2gCZw8bNWc12BrQ3IySBczEaGrNejvrXI5TaNcR5NLaHBYOCnwXYTnOODWtbBS7+xMpKQTDrNARZBgPYaz9IyD6IWSvqvuK3dPn8JZH1/XAXLG55y6rJwIWElJll9/h2IVUDrzGqHyRfUhiJK/BYW2";

    type Lines = Arc<Mutex<Vec<String>>>;

    fn test_acceptor() -> (crate::test_util::TlsAcceptor, imap::Sha256Fingerprint) {
        crate::test_util::tls_acceptor_from_der(&decode(CERT_B64), &decode(KEY_B64))
    }

    fn decode(b64: &str) -> Vec<u8> {
        STANDARD
            .decode(b64)
            .expect("embedded test cert is valid base64")
    }

    fn record(lines: &Lines, line: String) {
        lines.lock().unwrap().push(line);
    }

    async fn spawn_imap_server(
        accept_auth: bool,
    ) -> (
        u16,
        imap::Sha256Fingerprint,
        Lines,
        tokio::task::JoinHandle<()>,
    ) {
        let (acceptor, pin) = test_acceptor();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let lines: Lines = Arc::new(Mutex::new(Vec::new()));
        let recorded = lines.clone();
        let task = tokio::spawn(async move {
            loop {
                let Ok((tcp, _)) = listener.accept().await else {
                    return;
                };
                let acceptor = acceptor.clone();
                let recorded = recorded.clone();
                tokio::spawn(async move {
                    let Ok(tls) = acceptor.accept(tcp).await else {
                        return;
                    };
                    let mut s = tokio::io::BufReader::new(tls);
                    if s.write_all(b"* OK [CAPABILITY IMAP4rev1 AUTH=XOAUTH2] fake ready\r\n")
                        .await
                        .is_err()
                    {
                        return;
                    }
                    let mut line = String::new();
                    loop {
                        line.clear();
                        match s.read_line(&mut line).await {
                            Ok(0) | Err(_) => return,
                            Ok(_) => {}
                        }
                        let trimmed = line.trim_end_matches(['\r', '\n']).to_string();
                        record(&recorded, trimmed.clone());
                        let tag = trimmed
                            .split_whitespace()
                            .next()
                            .unwrap_or("A0001")
                            .to_string();
                        let upper = trimmed.to_ascii_uppercase();
                        if upper.contains("AUTHENTICATE") {
                            if s.write_all(b"+ \r\n").await.is_err() {
                                return;
                            }
                            line.clear();
                            if s.read_line(&mut line).await.unwrap_or(0) == 0 {
                                return;
                            }
                            record(&recorded, line.trim_end_matches(['\r', '\n']).to_string());
                            let verdict = if accept_auth {
                                format!("{tag} OK authenticated\r\n")
                            } else {
                                format!("{tag} NO [AUTHENTICATIONFAILED] bad token\r\n")
                            };
                            if s.write_all(verdict.as_bytes()).await.is_err() {
                                return;
                            }
                        } else if upper.contains("CAPABILITY") {
                            if s.write_all(
                                format!("* CAPABILITY IMAP4rev1 AUTH=XOAUTH2\r\n{tag} OK done\r\n")
                                    .as_bytes(),
                            )
                            .await
                            .is_err()
                            {
                                return;
                            }
                        } else if upper.contains("SELECT") || upper.contains("EXAMINE") {
                            let done = if upper.contains("EXAMINE") {
                                format!("{tag} OK [READ-ONLY] EXAMINE done\r\n")
                            } else {
                                format!("{tag} OK [READ-WRITE] SELECT done\r\n")
                            };
                            let reply = format!(
                                "* FLAGS (\\Answered \\Flagged \\Deleted \\Seen \\Draft)\r\n\
                                 * 1 EXISTS\r\n\
                                 * OK [PERMANENTFLAGS (\\* \\Answered \\Flagged \\Deleted \\Seen \\Draft)] limited\r\n\
                                 * OK [UIDVALIDITY 1] uids valid\r\n\
                                 * OK [UIDNEXT 2] next\r\n{done}"
                            );
                            if s.write_all(reply.as_bytes()).await.is_err() {
                                return;
                            }
                        } else if upper.contains("LIST") {
                            let reply = format!(
                                "* LIST (\\HasNoChildren \\SpecialUse) \"/\" INBOX\r\n\
                                 * LIST (\\HasNoChildren) \"/\" Archive\r\n{tag} OK LIST done\r\n"
                            );
                            if s.write_all(reply.as_bytes()).await.is_err() {
                                return;
                            }
                        } else if upper.contains("LOGOUT") {
                            let _ = s
                                .write_all(format!("* BYE\r\n{tag} OK logout\r\n").as_bytes())
                                .await;
                            return;
                        } else if s
                            .write_all(format!("{tag} OK done\r\n").as_bytes())
                            .await
                            .is_err()
                        {
                            return;
                        }
                    }
                });
            }
        });
        (port, pin, lines, task)
    }

    async fn spawn_smtp_server(
        accept_auth: bool,
    ) -> (
        u16,
        imap::Sha256Fingerprint,
        Lines,
        tokio::task::JoinHandle<()>,
    ) {
        let (acceptor, pin) = test_acceptor();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let lines: Lines = Arc::new(Mutex::new(Vec::new()));
        let recorded = lines.clone();
        let task = tokio::spawn(async move {
            loop {
                let Ok((tcp, _)) = listener.accept().await else {
                    return;
                };
                let acceptor = acceptor.clone();
                let recorded = recorded.clone();
                tokio::spawn(async move {
                    let Ok(tls) = acceptor.accept(tcp).await else {
                        return;
                    };
                    let mut s = tokio::io::BufReader::new(tls);
                    if s.write_all(b"220 fake ready\r\n").await.is_err() {
                        return;
                    }
                    let mut line = String::new();
                    loop {
                        line.clear();
                        match s.read_line(&mut line).await {
                            Ok(0) | Err(_) => return,
                            Ok(_) => {}
                        }
                        let trimmed = line.trim_end_matches(['\r', '\n']).to_string();
                        record(&recorded, trimmed.clone());
                        let upper = trimmed.to_ascii_uppercase();
                        let reply: &[u8] = if upper.starts_with("EHLO") || upper.starts_with("HELO")
                        {
                            b"250-fake\r\n250-AUTH XOAUTH2\r\n250 8BITMIME\r\n"
                        } else if upper.starts_with("AUTH") {
                            if accept_auth {
                                b"235 2.7.0 authenticated\r\n".as_slice()
                            } else {
                                b"535 5.7.8 bad credentials\r\n".as_slice()
                            }
                        } else if upper.starts_with("QUIT") {
                            let _ = s.write_all(b"221 2.0.0 bye\r\n").await;
                            return;
                        } else {
                            b"250 OK\r\n".as_slice()
                        };
                        if s.write_all(reply).await.is_err() {
                            return;
                        }
                    }
                });
            }
        });
        (port, pin, lines, task)
    }

    /// A stub Entra token endpoint: any POST gets a fresh stub access token.
    async fn spawn_token_server() -> (String, Arc<Mutex<usize>>, tokio::task::JoinHandle<()>) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let hits = Arc::new(Mutex::new(0usize));
        let counter = hits.clone();
        let task = tokio::spawn(async move {
            loop {
                let Ok((mut tcp, _)) = listener.accept().await else {
                    return;
                };
                *counter.lock().unwrap() += 1;
                tokio::spawn(async move {
                    let mut buf = vec![0u8; 8192];
                    let _ =
                        tokio::time::timeout(std::time::Duration::from_secs(2), tcp.read(&mut buf))
                            .await;
                    let body = "{\"access_token\":\"stub-access-token\",\"token_type\":\"Bearer\",\"expires_in\":3600}";
                    let response = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    let _ = tcp.write_all(response.as_bytes()).await;
                });
            }
        });
        (format!("http://127.0.0.1:{port}/token"), hits, task)
    }

    fn in_memory_credential(token_url: &str, expired: bool) -> OAuthCredential {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs();
        OAuthCredential::in_memory_microsoft_for_test(
            token_url,
            Tokens {
                access_token: if expired {
                    "expired-token".into()
                } else {
                    STUB_TOKEN.into()
                },
                refresh_token: Some("refresh-1".into()),
                expires_at: if expired { 0 } else { now + 3600 },
            },
        )
    }

    fn resolved_servers(
        imap_port: u16,
        smtp_port: u16,
        pin: imap::Sha256Fingerprint,
    ) -> ResolvedMicrosoftServers {
        ResolvedMicrosoftServers {
            imap_host: "127.0.0.1".into(),
            imap_port,
            imap_security: imap::SecurityMode::ImplicitTls,
            smtp_host: "127.0.0.1".into(),
            smtp_port,
            smtp_security: imap::SecurityMode::ImplicitTls,
            imap_pinned: Some(pin),
            smtp_pinned: Some(pin),
        }
    }

    #[test]
    fn microsoft_client_crud_syncs_auth_config_and_refuses_in_use_delete() {
        let database = Database::open_memory();
        let auth_config = AuthConfig::default();

        let saved = save_microsoft_oauth_client_with(
            &database,
            &auth_config,
            ORG_CLIENT,
            "contoso.onmicrosoft.com",
            "Contoso",
        )
        .unwrap();
        assert_eq!(saved.client_id, ORG_CLIENT);
        assert_eq!(saved.tenant_id, "contoso.onmicrosoft.com");
        assert_eq!(saved.display_name, "Contoso");
        assert!(saved.mail_accounts.is_empty());
        assert!(saved.calendar_accounts.is_empty());
        assert!(auth_config.microsoft_app_for(Some(ORG_CLIENT)).is_ok());

        let renamed =
            rename_microsoft_oauth_client_with(&database, ORG_CLIENT, "Contoso Primary").unwrap();
        assert_eq!(renamed.display_name, "Contoso Primary");

        database
            .adopt_mail_account_with_client(USER, MailProviderKind::Imap, Some(ORG_CLIENT))
            .unwrap();
        let listed = list_microsoft_oauth_clients_with(&database).unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].mail_accounts, [USER]);
        assert!(listed[0].calendar_accounts.is_empty());

        let refused = delete_microsoft_oauth_client_with(&database, &auth_config, ORG_CLIENT)
            .unwrap_err()
            .to_string();
        assert!(refused.contains(USER), "{refused}");
        assert!(
            auth_config.microsoft_app_for(Some(ORG_CLIENT)).is_ok(),
            "a refused delete must keep the runtime client"
        );

        // A Microsoft calendar account bound to the client is listed too
        // and blocks deletion alongside the IMAP account.
        const CALENDAR_USER: &str = "calendar@example.com";
        database
            .adopt_calendar_account_with_provider(
                CALENDAR_USER,
                crate::models::CalendarProviderKind::Microsoft,
                Some(ORG_CLIENT),
            )
            .unwrap();
        let listed = list_microsoft_oauth_clients_with(&database).unwrap();
        assert_eq!(listed[0].calendar_accounts, [CALENDAR_USER]);
        let refused = delete_microsoft_oauth_client_with(&database, &auth_config, ORG_CLIENT)
            .unwrap_err()
            .to_string();
        assert!(refused.contains(USER), "{refused}");
        assert!(refused.contains(CALENDAR_USER), "{refused}");

        database.remove_calendar_account(CALENDAR_USER).unwrap();
        database.set_account_oauth_client(USER, None).unwrap();
        delete_microsoft_oauth_client_with(&database, &auth_config, ORG_CLIENT).unwrap();
        assert!(list_microsoft_oauth_clients_with(&database)
            .unwrap()
            .is_empty());
        assert!(auth_config.microsoft_app_for(Some(ORG_CLIENT)).is_err());
    }

    #[test]
    fn microsoft_client_save_rejects_an_injected_tenant_without_registering() {
        let database = Database::open_memory();
        let auth_config = AuthConfig::default();
        let error = save_microsoft_oauth_client_with(
            &database,
            &auth_config,
            ORG_CLIENT,
            "../evil",
            "Contoso",
        )
        .unwrap_err()
        .to_string();
        assert!(error.contains("tenant"), "{error}");
        assert!(auth_config.microsoft_app_for(Some(ORG_CLIENT)).is_err());
        assert!(database.list_microsoft_oauth_clients().unwrap().is_empty());
    }

    #[test]
    fn connect_request_defaults_to_outlook_servers() {
        let request: MicrosoftImapConnectRequest = serde_json::from_value(
            serde_json::json!({ "oauthClientId": null, "expectedEmail": null }),
        )
        .unwrap();
        let servers = ResolvedMicrosoftServers::from_request(&request).unwrap();
        assert_eq!(servers.imap_host, "outlook.office365.com");
        assert_eq!(servers.imap_port, 993);
        assert_eq!(servers.imap_security, imap::SecurityMode::ImplicitTls);
        assert_eq!(servers.smtp_host, "smtp.office365.com");
        assert_eq!(servers.smtp_port, 587);
        assert_eq!(servers.smtp_security, imap::SecurityMode::StartTls);
        assert_eq!(servers.imap_pinned, None);

        let bad_pin: MicrosoftImapConnectRequest =
            serde_json::from_value(serde_json::json!({ "imapPinnedFingerprint": "not-hex" }))
                .unwrap();
        assert!(ResolvedMicrosoftServers::from_request(&bad_pin).is_err());

        let bad_smtp_pin: MicrosoftImapConnectRequest =
            serde_json::from_value(serde_json::json!({ "smtpPinnedFingerprint": "not-hex" }))
                .unwrap();
        assert!(ResolvedMicrosoftServers::from_request(&bad_smtp_pin).is_err());

        let valid_imap_hex = "01".repeat(32);
        let valid_smtp_hex = "ab".repeat(32);
        let custom: MicrosoftImapConnectRequest = serde_json::from_value(serde_json::json!({
            "oauthClientId": null,
            "expectedEmail": null,
            "imapHost": "outlook.office365.us",
            "imapPort": 1993,
            "imapSecurity": "start_tls",
            "smtpHost": "smtp.office365.us",
            "smtpPort": 465,
            "smtpSecurity": "implicit_tls",
            "imapPinnedFingerprint": valid_imap_hex,
            "smtpPinnedFingerprint": valid_smtp_hex,
        }))
        .unwrap();
        let custom_servers = ResolvedMicrosoftServers::from_request(&custom).unwrap();
        assert_eq!(custom_servers.imap_host, "outlook.office365.us");
        assert_eq!(custom_servers.imap_port, 1993);
        assert_eq!(custom_servers.imap_security, imap::SecurityMode::StartTls);
        assert_eq!(custom_servers.smtp_host, "smtp.office365.us");
        assert_eq!(custom_servers.smtp_port, 465);
        assert_eq!(
            custom_servers.smtp_security,
            imap::SecurityMode::ImplicitTls
        );
        assert_eq!(
            custom_servers.imap_pinned.unwrap().to_hex(),
            vec!["01"; 32].join(":")
        );
        assert_eq!(
            custom_servers.smtp_pinned.unwrap().to_hex(),
            vec!["AB"; 32].join(":")
        );
    }

    #[tokio::test]
    async fn connect_verifies_saves_discovers_and_starts_the_account() {
        let (imap_port, pin, imap_lines, imap_task) = spawn_imap_server(true).await;
        let (smtp_port, _, smtp_lines, smtp_task) = spawn_smtp_server(true).await;
        let database = Arc::new(Database::open_memory());
        // A live in-memory token, standing in for the just-authorized
        // obtain step (the browser PKCE leg cannot run headless; the
        // refresh leg has its own stub-server test below).
        let credential = in_memory_credential("http://127.0.0.1/token", false);
        let servers = resolved_servers(imap_port, smtp_port, pin);

        let account = connect_microsoft_imap_account_with_credential(
            &database,
            &credential,
            USER,
            Some(USER),
            None,
            &servers,
        )
        .await
        .expect("OAuth connect verifies IMAP+SMTP then saves");
        assert_eq!(account.provider, "imap");
        assert_eq!(
            account.imap_auth_method,
            Some(imap::ImapAuthMethod::MicrosoftOAuth)
        );

        let settings = database.imap_account_settings(USER).unwrap().unwrap();
        assert_eq!(settings.auth_method, imap::ImapAuthMethod::MicrosoftOAuth);
        assert_eq!(settings.imap_username, USER);
        assert_eq!(settings.smtp_username, USER);
        assert_eq!(settings.imap_host, "127.0.0.1");
        assert_eq!(settings.imap_port, imap_port);
        assert_eq!(settings.imap_security, imap::SecurityMode::ImplicitTls);
        assert_eq!(settings.smtp_security, imap::SecurityMode::ImplicitTls);
        assert_eq!(settings.label_storage, imap::LabelStorage::Keywords);
        assert_eq!(settings.pinned_fingerprints.len(), 2);
        assert_eq!(
            settings.pinned_fingerprints[&imap::host_port_key("127.0.0.1", imap_port)],
            pin.to_hex()
        );

        let seen_imap = imap_lines.lock().unwrap().clone();
        assert!(
            seen_imap.iter().any(|l| l.contains("AUTHENTICATE XOAUTH2")),
            "{seen_imap:?}"
        );
        let at = seen_imap
            .iter()
            .position(|l| l.contains("AUTHENTICATE"))
            .unwrap();
        let payload = String::from_utf8(STANDARD.decode(&seen_imap[at + 1]).unwrap()).unwrap();
        assert!(
            payload.contains(USER) && payload.contains(STUB_TOKEN),
            "{payload:?}"
        );
        let seen_smtp = smtp_lines.lock().unwrap().clone();
        assert!(
            seen_smtp.iter().any(|l| l.contains("AUTH XOAUTH2")),
            "{seen_smtp:?}"
        );
        let auth_line = seen_smtp
            .iter()
            .find(|l| l.contains("AUTH XOAUTH2"))
            .unwrap();
        let encoded = auth_line.split_whitespace().last().unwrap();
        let smtp_payload = String::from_utf8(STANDARD.decode(encoded).unwrap()).unwrap();
        assert!(smtp_payload.contains(STUB_TOKEN), "{smtp_payload:?}");

        // Discover on a fresh saved-account session (still the refreshed
        // token, now cached), like `discover_imap_mailboxes` does.
        let wire = crate::commands::accounts::imap_wire_auth_for_credential(
            &ImapCredential::for_oauth(credential.clone()),
            USER,
        )
        .await
        .unwrap();
        let session = imap::connect_with_settings_and_auth(&settings, &wire)
            .await
            .unwrap();
        let store = imap::ImapStateStore::new(database.clone(), USER);
        let mapping = imap::with_session(session, |mut session| async move {
            let session = &mut *session;
            session.capabilities().await?;
            imap::discover_and_persist(session, &store).await
        })
        .await
        .unwrap();
        let names: Vec<&str> = mapping.selectable.iter().map(|m| m.name.as_str()).collect();
        assert!(
            names.contains(&"INBOX") && names.contains(&"Archive"),
            "{names:?}"
        );

        // Finish-equivalent: the startup registry hydrates the account on
        // its Microsoft credential.
        let started =
            crate::startup_account_credentials(&database, &AuthConfig::microsoft_for_test(), false);
        assert_eq!(started.len(), 1);
        assert_eq!(started[0].0, USER);
        assert!(
            started[0].1.credential().is_some(),
            "OAuth-backed at startup"
        );

        imap_task.abort();
        smtp_task.abort();
    }

    #[tokio::test]
    async fn expired_tokens_refresh_against_the_stub_token_endpoint() {
        let (token_url, hits, token_task) = spawn_token_server().await;
        let credential = in_memory_credential(&token_url, true);
        match credential.access_token().await {
            Ok(token) => assert_eq!(token, STUB_TOKEN),
            // The sandbox may refuse the keychain write that follows a
            // successful refresh; the exchange itself still happened.
            Err(auth::AccessTokenError::Transient(_)) => {}
            Err(error) => panic!("unexpected refresh error: {error}"),
        }
        assert_eq!(
            *hits.lock().unwrap(),
            1,
            "one refresh POST against the stub"
        );
        token_task.abort();
    }

    #[tokio::test]
    async fn failed_server_test_discards_tokens_and_writes_no_account() {
        for (imap_ok, smtp_ok) in [(false, true), (true, false)] {
            let (imap_port, pin, _, imap_task) = spawn_imap_server(imap_ok).await;
            let (smtp_port, _, _, smtp_task) = spawn_smtp_server(smtp_ok).await;
            let (token_url, _, token_task) = spawn_token_server().await;
            let database = Arc::new(Database::open_memory());
            let credential = in_memory_credential(&token_url, false);
            let servers = resolved_servers(imap_port, smtp_port, pin);

            let error = connect_microsoft_imap_account_with_credential(
                &database,
                &credential,
                USER,
                None,
                None,
                &servers,
            )
            .await
            .unwrap_err()
            .to_string();
            assert!(!error.contains("username or password"), "{error}");
            assert!(
                database.get_account(USER).unwrap().is_none(),
                "no account row after a failed probe (imap_ok={imap_ok})"
            );
            assert!(
                !credential.available(),
                "just-saved tokens are discarded after a failed probe (imap_ok={imap_ok})"
            );
            imap_task.abort();
            smtp_task.abort();
            token_task.abort();
        }
    }

    #[tokio::test]
    async fn wrong_account_sign_in_is_refused_before_any_server_contact() {
        let (imap_port, pin, imap_lines, imap_task) = spawn_imap_server(true).await;
        let (smtp_port, _, smtp_lines, smtp_task) = spawn_smtp_server(true).await;
        let (token_url, _, token_task) = spawn_token_server().await;
        let database = Arc::new(Database::open_memory());
        let credential = in_memory_credential(&token_url, false);
        let servers = resolved_servers(imap_port, smtp_port, pin);

        let error = connect_microsoft_imap_account_with_credential(
            &database,
            &credential,
            USER,
            Some("other@example.com"),
            None,
            &servers,
        )
        .await
        .unwrap_err()
        .to_string();
        assert!(
            error.contains(USER) && error.contains("other@example.com"),
            "{error}"
        );
        assert!(database.get_account(USER).unwrap().is_none());
        assert!(
            imap_lines.lock().unwrap().is_empty(),
            "IMAP never contacted"
        );
        assert!(
            smtp_lines.lock().unwrap().is_empty(),
            "SMTP never contacted"
        );
        imap_task.abort();
        smtp_task.abort();
        token_task.abort();
    }

    #[tokio::test]
    async fn replacing_a_gmail_account_is_refused() {
        let (imap_port, pin, _, imap_task) = spawn_imap_server(true).await;
        let (smtp_port, _, _, smtp_task) = spawn_smtp_server(true).await;
        let (token_url, _, token_task) = spawn_token_server().await;
        let database = Arc::new(Database::open_memory());
        database
            .adopt_mail_account(USER, MailProviderKind::Gmail)
            .unwrap();
        let credential = in_memory_credential(&token_url, false);
        let servers = resolved_servers(imap_port, smtp_port, pin);

        let error = connect_microsoft_imap_account_with_credential(
            &database,
            &credential,
            USER,
            None,
            None,
            &servers,
        )
        .await
        .unwrap_err()
        .to_string();
        assert!(error.contains("different mail connection"), "{error}");
        assert_eq!(
            database.get_account(USER).unwrap().unwrap().provider,
            "gmail",
            "the Gmail account is untouched"
        );
        assert!(database.imap_account_settings(USER).unwrap().is_none());
        assert!(
            !credential.available(),
            "just-saved tokens are discarded when refusing to replace a non-IMAP account"
        );
        imap_task.abort();
        smtp_task.abort();
        token_task.abort();
    }

    #[tokio::test]
    async fn persist_failure_discards_tokens_and_returns_plain_error() {
        let (imap_port, pin, _, imap_task) = spawn_imap_server(true).await;
        let (smtp_port, _, _, smtp_task) = spawn_smtp_server(true).await;
        let (token_url, _, token_task) = spawn_token_server().await;
        let database = Arc::new(Database::open_memory());
        database
            .test_with_connection(|conn| {
                conn.execute_batch(
                    "CREATE TRIGGER fail_settings BEFORE INSERT ON imap_account_settings
                     BEGIN SELECT RAISE(ABORT, 'disk full'); END;",
                )?;
                Ok(())
            })
            .unwrap();
        let credential = in_memory_credential(&token_url, false);
        let servers = resolved_servers(imap_port, smtp_port, pin);

        let error = connect_microsoft_imap_account_with_credential(
            &database,
            &credential,
            USER,
            None,
            None,
            &servers,
        )
        .await
        .unwrap_err()
        .to_string();
        assert_eq!(
            error,
            "Could not save the Microsoft account settings. Try signing in again."
        );
        assert!(database.get_account(USER).unwrap().is_none());
        assert!(
            !credential.available(),
            "just-saved tokens are discarded when persisting the account fails"
        );
        imap_task.abort();
        smtp_task.abort();
        token_task.abort();
    }

    #[tokio::test]
    async fn connect_persists_explicit_oauth_client_binding_atomically() {
        let (imap_port, pin, _, imap_task) = spawn_imap_server(true).await;
        let (smtp_port, _, _, smtp_task) = spawn_smtp_server(true).await;
        let database = Arc::new(Database::open_memory());
        let credential = in_memory_credential("http://127.0.0.1/token", false);
        let servers = resolved_servers(imap_port, smtp_port, pin);

        let account = connect_microsoft_imap_account_with_credential(
            &database,
            &credential,
            USER,
            Some(USER),
            Some(ORG_CLIENT),
            &servers,
        )
        .await
        .expect("connect with explicit org client succeeds");
        assert_eq!(account.oauth_client_id.as_deref(), Some(ORG_CLIENT));
        assert_eq!(
            database.account_oauth_client_id(USER).unwrap().as_deref(),
            Some(ORG_CLIENT)
        );
        imap_task.abort();
        smtp_task.abort();
    }

    #[tokio::test]
    async fn reconnecting_mixed_case_existing_imap_account_reuses_catalogued_row() {
        let (imap_port, pin, _, imap_task) = spawn_imap_server(true).await;
        let (smtp_port, _, _, smtp_task) = spawn_smtp_server(true).await;
        let database = Arc::new(Database::open_memory());
        database
            .adopt_mail_account("User@Outlook.com", MailProviderKind::Imap)
            .unwrap();
        let credential = in_memory_credential("http://127.0.0.1/token", false);
        let servers = resolved_servers(imap_port, smtp_port, pin);

        let account = connect_microsoft_imap_account_with_credential(
            &database,
            &credential,
            "user@outlook.com",
            Some("User@Outlook.com"),
            None,
            &servers,
        )
        .await
        .expect("mixed-case reconnect succeeds");
        assert_eq!(account.email, "User@Outlook.com");
        assert_eq!(database.list_accounts().unwrap().len(), 1);
        let settings = database
            .imap_account_settings("User@Outlook.com")
            .unwrap()
            .unwrap();
        assert_eq!(settings.identities[0].address, "User@Outlook.com");
        imap_task.abort();
        smtp_task.abort();
    }

    async fn spawn_imap_server_with_post_auth_bad(
        bad_text: &'static str,
    ) -> (u16, imap::Sha256Fingerprint, tokio::task::JoinHandle<()>) {
        let (acceptor, pin) = test_acceptor();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let task = tokio::spawn(async move {
            loop {
                let Ok((tcp, _)) = listener.accept().await else {
                    return;
                };
                let acceptor = acceptor.clone();
                tokio::spawn(async move {
                    let Ok(tls) = acceptor.accept(tcp).await else {
                        return;
                    };
                    let mut s = tokio::io::BufReader::new(tls);
                    if s.write_all(b"* OK ready\r\n").await.is_err() {
                        return;
                    }
                    let mut line = String::new();
                    loop {
                        line.clear();
                        if s.read_line(&mut line).await.unwrap_or(0) == 0 {
                            return;
                        }
                        let trimmed = line.trim_end_matches(['\r', '\n']);
                        let tag = trimmed
                            .split_whitespace()
                            .next()
                            .unwrap_or("A0001")
                            .to_string();
                        let upper = trimmed.to_ascii_uppercase();
                        if upper.contains("CAPABILITY") && tag == "T0000" {
                            if s.write_all(
                                b"* CAPABILITY IMAP4rev1 AUTH=XOAUTH2\r\nT0000 OK done\r\n",
                            )
                            .await
                            .is_err()
                            {
                                return;
                            }
                        } else if upper.contains("AUTHENTICATE") {
                            if s.write_all(b"+ \r\n").await.is_err() {
                                return;
                            }
                            line.clear();
                            if s.read_line(&mut line).await.unwrap_or(0) == 0 {
                                return;
                            }
                            if s.write_all(format!("{tag} OK authenticated\r\n").as_bytes())
                                .await
                                .is_err()
                            {
                                return;
                            }
                        } else if upper.contains("LOGOUT") {
                            let _ = s
                                .write_all(format!("* BYE\r\n{tag} OK logout\r\n").as_bytes())
                                .await;
                            return;
                        } else if s
                            .write_all(format!("{tag} BAD {bad_text}\r\n").as_bytes())
                            .await
                            .is_err()
                        {
                            return;
                        }
                    }
                });
            }
        });
        (port, pin, task)
    }

    async fn spawn_smtp_server_with_auth_reply(
        auth_reply: &'static [u8],
    ) -> (u16, imap::Sha256Fingerprint, tokio::task::JoinHandle<()>) {
        let (acceptor, pin) = test_acceptor();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let task = tokio::spawn(async move {
            loop {
                let Ok((tcp, _)) = listener.accept().await else {
                    return;
                };
                let acceptor = acceptor.clone();
                tokio::spawn(async move {
                    let Ok(tls) = acceptor.accept(tcp).await else {
                        return;
                    };
                    let mut s = tokio::io::BufReader::new(tls);
                    if s.write_all(b"220 fake ready\r\n").await.is_err() {
                        return;
                    }
                    let mut line = String::new();
                    loop {
                        line.clear();
                        if s.read_line(&mut line).await.unwrap_or(0) == 0 {
                            return;
                        }
                        let upper = line.trim_end_matches(['\r', '\n']).to_ascii_uppercase();
                        let reply: &[u8] = if upper.starts_with("EHLO") || upper.starts_with("HELO")
                        {
                            b"250-fake\r\n250-AUTH XOAUTH2\r\n250 8BITMIME\r\n"
                        } else if upper.starts_with("AUTH") {
                            auth_reply
                        } else if upper.starts_with("QUIT") {
                            let _ = s.write_all(b"221 2.0.0 bye\r\n").await;
                            return;
                        } else {
                            b"250 OK\r\n"
                        };
                        if s.write_all(reply).await.is_err() {
                            return;
                        }
                    }
                });
            }
        });
        (port, pin, task)
    }

    #[tokio::test]
    async fn imap_disabled_post_auth_reports_guidance_and_discards_tokens() {
        let (imap_port, pin, imap_task) =
            spawn_imap_server_with_post_auth_bad("User is authenticated but not connected.").await;
        let (smtp_port, _, _, smtp_task) = spawn_smtp_server(true).await;
        let database = Arc::new(Database::open_memory());
        let credential = in_memory_credential("http://127.0.0.1/token", false);
        let servers = resolved_servers(imap_port, smtp_port, pin);

        let error = connect_microsoft_imap_account_with_credential(
            &database,
            &credential,
            USER,
            None,
            None,
            &servers,
        )
        .await
        .unwrap_err()
        .to_string();
        assert!(error.contains("IMAP access is disabled"), "{error}");
        assert!(
            error.contains("Set-CASMailbox -ImapEnabled $true"),
            "{error}"
        );
        assert!(database.get_account(USER).unwrap().is_none());
        assert!(!credential.available());
        imap_task.abort();
        smtp_task.abort();
    }

    #[tokio::test]
    async fn smtp_auth_disabled_535_reports_guidance_without_blaming_imap() {
        let (imap_port, pin, _, imap_task) = spawn_imap_server(true).await;
        let (smtp_port, _, smtp_task) = spawn_smtp_server_with_auth_reply(
            b"535 5.7.139 Authentication unsuccessful, SmtpClientAuthentication is disabled for the Tenant.\r\n",
        )
        .await;
        let database = Arc::new(Database::open_memory());
        let credential = in_memory_credential("http://127.0.0.1/token", false);
        let servers = resolved_servers(imap_port, smtp_port, pin);

        let error = connect_microsoft_imap_account_with_credential(
            &database,
            &credential,
            USER,
            None,
            None,
            &servers,
        )
        .await
        .unwrap_err()
        .to_string();
        assert!(error.contains("535 5.7.139"), "{error}");
        assert!(error.contains("Authenticated SMTP"), "{error}");
        assert!(
            error.contains("Set-CASMailbox -SmtpClientAuthenticationDisabled $false"),
            "{error}"
        );
        assert!(error.contains("Security Defaults"), "{error}");
        assert!(error.contains("IMAP connected"), "{error}");
        assert!(database.get_account(USER).unwrap().is_none());
        assert!(!credential.available());
        imap_task.abort();
        smtp_task.abort();
    }

    #[tokio::test]
    async fn smtp_generic_535_after_imap_success_blames_smtp_not_imap() {
        let (imap_port, pin, _, imap_task) = spawn_imap_server(true).await;
        let (smtp_port, _, smtp_task) =
            spawn_smtp_server_with_auth_reply(b"535 5.7.8 bad credentials\r\n").await;
        let database = Arc::new(Database::open_memory());
        let credential = in_memory_credential("http://127.0.0.1/token", false);
        let servers = resolved_servers(imap_port, smtp_port, pin);

        let error = connect_microsoft_imap_account_with_credential(
            &database,
            &credential,
            USER,
            None,
            None,
            &servers,
        )
        .await
        .unwrap_err()
        .to_string();
        assert!(error.contains("outgoing SMTP"), "{error}");
        assert!(error.contains("SMTP.Send"), "{error}");
        assert!(error.contains("IMAP connected"), "{error}");
        assert!(database.get_account(USER).unwrap().is_none());
        assert!(!credential.available());
        imap_task.abort();
        smtp_task.abort();
    }
}
