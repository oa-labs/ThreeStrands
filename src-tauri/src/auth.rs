use crate::clock::unix_seconds;
use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;

use keyring::Entry;
use oauth2::{
    basic::{BasicClient, BasicErrorResponse},
    AuthType, AuthUrl, AuthorizationCode, ClientId, ClientSecret, CsrfToken, EndpointNotSet,
    EndpointSet, PkceCodeChallenge, PkceCodeVerifier, RedirectUrl, RefreshToken, Scope,
    TokenResponse, TokenUrl,
};
use reqwest::Client;
use serde::{Deserialize, Serialize};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
    time::{timeout, Instant},
};
use tokio_util::sync::CancellationToken;
use url::Url;

use crate::{credentials::StoredCredential, error_text::display, models::MailProviderKind};

const MAIL_SERVICE: &str = "app.threestrands.mail";
const CALENDAR_SERVICE: &str = "app.threestrands.calendar";
const OAUTH_CLIENT_SERVICE: &str = "app.threestrands.oauth-client";
const GOOGLE_AUTH_URL: &str = "https://accounts.google.com/o/oauth2/v2/auth";
const GOOGLE_TOKEN_URL: &str = "https://oauth2.googleapis.com/token";
const GOOGLE_REVOKE_URL: &str = "https://oauth2.googleapis.com/revoke";
const GMAIL_PROFILE_URL: &str = "https://gmail.googleapis.com/gmail/v1/users/me/profile";
const GOOGLE_USERINFO_URL: &str = "https://openidconnect.googleapis.com/v1/userinfo";
// gmail.modify also authorizes label management; no separate labels scope is needed.
const GMAIL_SCOPES: &str = "openid email https://www.googleapis.com/auth/gmail.modify";
const GOOGLE_CALENDAR_SCOPES: &str = "openid email https://www.googleapis.com/auth/calendar.readonly https://www.googleapis.com/auth/calendar.events";
const OAUTH_CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const OAUTH_REQUEST_TIMEOUT: Duration = Duration::from_secs(45);

/// Keychain keys used before an account's real address is known.
/// `LEGACY_KEY` names a pre-upgrade install's one connected account, still
/// stored under the fixed key used before multi-account support existed.
/// `PENDING_KEY` names an in-progress "add account" flow. Both are replaced
/// by the real address the moment it's learned, via `OAuthCredential::rekey_to`.
pub(crate) const LEGACY_KEY: &str = "default";
const PENDING_KEY: &str = "pending";

/// Whether `key` is a placeholder for an account whose address isn't known yet.
pub(crate) fn is_placeholder_key(key: &str) -> bool {
    key == LEGACY_KEY || key == PENDING_KEY
}
/// Returned when a newer sign-in attempt superseded this one.
const CANCELED: &str = "Sign-in was canceled by a newer attempt.";

type OAuthClient =
    BasicClient<EndpointSet, EndpointNotSet, EndpointNotSet, EndpointNotSet, EndpointSet>;

#[derive(Debug, thiserror::Error)]
pub enum AccessTokenError {
    #[error("{0}")]
    ReauthenticationRequired(String),
    #[error("{0}")]
    Transient(String),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Tokens {
    pub access_token: String,
    pub refresh_token: Option<String>,
    pub expires_at: u64,
}

#[derive(Deserialize)]
struct Profile {
    #[serde(rename = "emailAddress", alias = "email")]
    email_address: String,
}

/// The OAuth endpoints and scope one authorization flow runs against.
///
/// Separated from [`OAuthCredential`] itself because a single OAuth app
/// already authorizes two different flows under it — full mail access and
/// calendar access — that share `auth_url`/`token_url` but differ in
/// `scopes`/`profile_url`. Another identity service differs in every field.
#[derive(Clone)]
pub struct OAuthEndpoints {
    pub auth_url: String,
    pub token_url: String,
    /// RFC 7009 token revocation endpoint, called when a connection is
    /// removed so its refresh token stops working at the service too.
    pub revoke_url: String,
    pub scopes: String,
    pub profile_url: String,
}

/// The identity service an [`OAuthCredential`] signs in through.
///
/// Everything about the interactive flow — PKCE, the loopback redirect,
/// refresh, and keychain storage — is shared by every service; this type
/// describes only what differs between them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OAuthProvider {
    Google,
}

impl OAuthProvider {
    /// How this service is named in user-facing errors.
    fn label(self) -> &'static str {
        match self {
            Self::Google => "Google",
        }
    }

    /// Why no app is configured for this service, phrased for whoever
    /// builds or launches the app.
    pub fn not_configured(self) -> String {
        match self {
            Self::Google => {
                "Google OAuth is not configured. Import a Google Workspace Desktop OAuth JSON file, or use Gmail with an app password."
                    .into()
            }
        }
    }

    fn mail_endpoints(self) -> OAuthEndpoints {
        match self {
            Self::Google => OAuthEndpoints {
                auth_url: GOOGLE_AUTH_URL.to_string(),
                token_url: GOOGLE_TOKEN_URL.to_string(),
                revoke_url: GOOGLE_REVOKE_URL.to_string(),
                scopes: GMAIL_SCOPES.to_string(),
                profile_url: GMAIL_PROFILE_URL.to_string(),
            },
        }
    }

    fn calendar_endpoints(self) -> OAuthEndpoints {
        match self {
            Self::Google => OAuthEndpoints {
                auth_url: GOOGLE_AUTH_URL.to_string(),
                token_url: GOOGLE_TOKEN_URL.to_string(),
                revoke_url: GOOGLE_REVOKE_URL.to_string(),
                scopes: GOOGLE_CALENDAR_SCOPES.to_string(),
                profile_url: GOOGLE_USERINFO_URL.to_string(),
            },
        }
    }

    /// Authorization-URL parameters beyond the standard PKCE request.
    /// Google only issues a refresh token for `access_type=offline`, and
    /// only re-issues one on reconnect when `prompt=consent` forces it.
    fn extra_auth_params(self) -> &'static [(&'static str, &'static str)] {
        match self {
            Self::Google => &[("access_type", "offline"), ("prompt", "consent")],
        }
    }

    fn wrap(self, tokens: Tokens) -> StoredCredential {
        match self {
            Self::Google => StoredCredential::GoogleOAuth(tokens),
        }
    }

    /// Unwraps a stored credential, which must have been written for this
    /// service: a token minted by one identity service is never presented
    /// to another, and a non-OAuth credential (e.g. an IMAP password) is
    /// never presented to an OAuth provider.
    fn unwrap(self, credential: StoredCredential) -> Result<Tokens, String> {
        match (self, credential) {
            (Self::Google, StoredCredential::GoogleOAuth(tokens)) => Ok(tokens),
            (Self::Google, StoredCredential::ImapPassword(_)) => Err(format!(
                "{} expected an OAuth token but found an IMAP password credential",
                self.label()
            )),
            (Self::Google, StoredCredential::GoogleOAuthClientSecret { .. }) => Err(format!(
                "{} expected an OAuth token but found an OAuth client secret",
                self.label()
            )),
        }
    }
}

fn env_pair(
    id_var: &str,
    secret_var: &str,
    compile_time: Option<(&str, &str)>,
) -> Option<(String, String)> {
    let client_id = std::env::var(id_var)
        .ok()
        .or_else(|| compile_time.map(|(id, _)| id.to_owned()))
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())?;
    let client_secret = std::env::var(secret_var)
        .ok()
        .or_else(|| compile_time.map(|(_, secret)| secret.to_owned()))
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())?;
    Some((client_id, client_secret))
}

fn save_oauth_client_secret(client_id: &str, client_secret: &str) -> Result<(), String> {
    let value = StoredCredential::GoogleOAuthClientSecret {
        client_secret: client_secret.to_string(),
    }
    .encode()?;
    Entry::new(OAUTH_CLIENT_SERVICE, client_id)
        .map_err(display)?
        .set_password(&value)
        .map_err(display)
}

fn load_oauth_client_secret(client_id: &str) -> Result<Option<String>, String> {
    let entry = Entry::new(OAUTH_CLIENT_SERVICE, client_id).map_err(display)?;
    match entry.get_password() {
        Ok(raw) => match StoredCredential::decode(&raw)? {
            StoredCredential::GoogleOAuthClientSecret { client_secret } => Ok(Some(client_secret)),
            _ => Err(format!(
                "Keychain entry for OAuth client `{client_id}` has an unexpected credential type"
            )),
        },
        Err(keyring::Error::NoEntry) => Ok(None),
        Err(error) => Err(display(error)),
    }
}

fn delete_oauth_client_secret(client_id: &str) -> Result<(), String> {
    let entry = Entry::new(OAUTH_CLIENT_SERVICE, client_id).map_err(display)?;
    match entry.delete_credential() {
        Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
        Err(error) => Err(display(error)),
    }
}

pub fn scoped_keychain_account(email: &str, client_id: Option<&str>) -> String {
    match client_id {
        Some(id) => format!("{email}|{id}"),
        None => email.to_string(),
    }
}

pub fn delete_mail_oauth_keychain_entry(
    email: &str,
    client_id: Option<&str>,
) -> Result<(), String> {
    delete_oauth_keychain_entry(MAIL_SERVICE, email, client_id)
}

pub fn delete_calendar_oauth_keychain_entry(
    email: &str,
    client_id: Option<&str>,
) -> Result<(), String> {
    delete_oauth_keychain_entry(CALENDAR_SERVICE, email, client_id)
}

fn delete_oauth_keychain_entry(
    service: &str,
    email: &str,
    client_id: Option<&str>,
) -> Result<(), String> {
    let account = scoped_keychain_account(email, client_id);
    let entry = Entry::new(service, &account).map_err(display)?;
    match entry.delete_credential() {
        Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
        Err(error) => Err(display(error)),
    }
}

/// One identity service's shared OAuth app registration. A single app is
/// used for every account connected through that registration; only the token
/// and consent are per-account, so this is what constructs an
/// [`OAuthCredential`] for each one.
#[derive(Clone)]
pub struct OAuthApp {
    provider: OAuthProvider,
    client: Client,
    client_id: String,
    /// `None` for a public client that authenticates with PKCE alone.
    client_secret: Option<String>,
}

impl OAuthApp {
    pub fn google_with_credentials(
        client_id: String,
        client_secret: String,
    ) -> Result<Self, String> {
        Ok(Self {
            provider: OAuthProvider::Google,
            client: build_http_client(OAUTH_CONNECT_TIMEOUT, OAUTH_REQUEST_TIMEOUT)?,
            client_id,
            client_secret: Some(client_secret),
        })
    }

    /// Optional Calendar-only public OAuth client (Option B: Sensitive scopes
    /// only, zero CASA, never used for Gmail).
    fn bundled_calendar_from_environment() -> Option<Self> {
        let compile_time = option_env!("THREESTRANDS_GOOGLE_CALENDAR_CLIENT_ID")
            .zip(option_env!("THREESTRANDS_GOOGLE_CALENDAR_CLIENT_SECRET"));
        let (client_id, client_secret) = env_pair(
            "THREESTRANDS_GOOGLE_CALENDAR_CLIENT_ID",
            "THREESTRANDS_GOOGLE_CALENDAR_CLIENT_SECRET",
            compile_time,
        )?;
        Self::google_with_credentials(client_id, client_secret).ok()
    }

    /// Runtime-only environment override for local development or single-client
    /// pilots. Never baked into release binaries via `option_env!`.
    fn runtime_env_override() -> Option<Self> {
        let (client_id, client_secret) = env_pair(
            "THREESTRANDS_GOOGLE_CLIENT_ID",
            "THREESTRANDS_GOOGLE_CLIENT_SECRET",
            None,
        )?;
        Self::google_with_credentials(client_id, client_secret).ok()
    }

    #[cfg(test)]
    pub fn client_id(&self) -> &str {
        &self.client_id
    }

    /// A mail credential stored under `key`: an account's real address, or
    /// a placeholder (`LEGACY_KEY`/`PENDING_KEY`) that `authorize()` rekeys
    /// to the real address once sign-in completes.
    #[cfg(test)]
    fn mail_credential(&self, key: &str) -> OAuthCredential {
        self.mail_credential_scoped(key, None)
    }

    fn mail_credential_scoped(&self, key: &str, scoped_client_id: Option<&str>) -> OAuthCredential {
        self.keyed_for(
            key,
            MAIL_SERVICE,
            self.provider.mail_endpoints(),
            scoped_client_id.map(str::to_owned),
        )
    }

    /// Calendar access is deliberately authorized and stored separately from
    /// mail. Connecting it can never broaden an existing mail refresh token.
    pub fn pending_calendar_account_scoped(
        &self,
        scoped_client_id: Option<&str>,
    ) -> OAuthCredential {
        self.keyed_for(
            PENDING_KEY,
            CALENDAR_SERVICE,
            self.provider.calendar_endpoints(),
            scoped_client_id.map(str::to_owned),
        )
    }

    #[cfg(test)]
    pub fn calendar_account(&self, email: &str) -> OAuthCredential {
        self.calendar_account_scoped(email, None)
    }

    pub fn calendar_account_scoped(
        &self,
        email: &str,
        scoped_client_id: Option<&str>,
    ) -> OAuthCredential {
        self.keyed_for(
            email,
            CALENDAR_SERVICE,
            self.provider.calendar_endpoints(),
            scoped_client_id.map(str::to_owned),
        )
    }

    fn keyed_for(
        &self,
        key: &str,
        service: &str,
        endpoints: OAuthEndpoints,
        scoped_client_id: Option<String>,
    ) -> OAuthCredential {
        let oauth_client =
            build_oauth_client(&self.client_id, self.client_secret.as_deref(), &endpoints)
                .expect("static OAuth endpoints must be valid URLs");
        OAuthCredential {
            provider: self.provider,
            client: self.client.clone(),
            oauth_client,
            service: service.to_string(),
            endpoints,
            scoped_client_id,
            key: Arc::new(Mutex::new(key.to_string())),
            token_cache: Arc::new(Mutex::new(None)),
            available_cache: Arc::new(Mutex::new(None)),
        }
    }
}

/// Which of an address's two separately stored Google connections a
/// removal is for. See [`AuthConfig::revoke_google_grant`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GoogleConnection {
    Mail,
    Calendar,
}

fn should_revoke_google_grant(
    removing_client_id: Option<&str>,
    sibling_client_id: Option<&str>,
    sibling_available: bool,
) -> bool {
    if !sibling_available {
        return true;
    }
    matches!(
        (removing_client_id, sibling_client_id),
        (Some(removing_id), Some(sibling_id)) if removing_id != sibling_id
    )
}

#[cfg(test)]
async fn revoke_unless_sibling_in_use(
    removing: &OAuthCredential,
    sibling: &OAuthCredential,
) -> Result<(), String> {
    if !should_revoke_google_grant(
        removing.scoped_client_id.as_deref(),
        sibling.scoped_client_id.as_deref(),
        sibling.available(),
    ) {
        return Ok(());
    }
    removing.revoke().await
}

/// Dynamic catalog of Google OAuth apps available on this device:
/// - `bundled_calendar`: optional Calendar-only public OAuth client (Option B)
/// - `env_override`: optional runtime-only `THREESTRANDS_GOOGLE_CLIENT_ID`/`SECRET`
/// - `imported`: device-local Google Workspace Desktop OAuth clients
#[derive(Clone, Default)]
pub struct AuthConfig {
    bundled_calendar: Option<OAuthApp>,
    env_override: Option<OAuthApp>,
    imported: Arc<RwLock<HashMap<String, OAuthApp>>>,
}

impl AuthConfig {
    pub fn from_environment() -> Self {
        Self {
            bundled_calendar: OAuthApp::bundled_calendar_from_environment(),
            env_override: OAuthApp::runtime_env_override(),
            imported: Arc::new(RwLock::new(HashMap::new())),
        }
    }

    pub fn load(database: &crate::db::Database) -> Self {
        let config = Self::from_environment();
        match database.list_google_oauth_clients() {
            Ok(records) => {
                let mut map = config.imported.write().unwrap();
                for record in records {
                    match load_oauth_client_secret(&record.client_id) {
                        Ok(Some(secret)) => {
                            match OAuthApp::google_with_credentials(
                                record.client_id.clone(),
                                secret,
                            ) {
                                Ok(app) => {
                                    map.insert(record.client_id, app);
                                }
                                Err(error) => {
                                    log::warn!(
                                        target: "threestrands",
                                        "could not initialize Google OAuth client {}: {error}",
                                        record.client_id
                                    );
                                }
                            }
                        }
                        Ok(None) => {
                            log::warn!(
                                target: "threestrands",
                                "Google OAuth client {} has no secret in the OS keychain",
                                record.client_id
                            );
                        }
                        Err(error) => {
                            log::warn!(
                                target: "threestrands",
                                "could not read keychain secret for Google OAuth client {}: {error}",
                                record.client_id
                            );
                        }
                    }
                }
            }
            Err(error) => {
                log::warn!(
                    target: "threestrands",
                    "could not load Google OAuth client catalog: {error}"
                );
            }
        }
        config
    }

    /// A config with a Google app whose credentials only ever reach test
    /// stand-ins.
    #[cfg(test)]
    pub(crate) fn google_for_test() -> Self {
        let app = OAuthApp {
            provider: OAuthProvider::Google,
            client: build_http_client(OAUTH_CONNECT_TIMEOUT, OAUTH_REQUEST_TIMEOUT).unwrap(),
            client_id: "test-client-id".into(),
            client_secret: Some("test-client-secret".into()),
        };
        Self {
            bundled_calendar: Some(app.clone()),
            env_override: Some(app),
            imported: Arc::new(RwLock::new(HashMap::new())),
        }
    }

    #[cfg(test)]
    pub(crate) fn with_clients_for_test(
        bundled_calendar: Option<OAuthApp>,
        env_override: Option<OAuthApp>,
        imported_apps: Vec<OAuthApp>,
    ) -> Self {
        let map = imported_apps
            .into_iter()
            .map(|app| (app.client_id.clone(), app))
            .collect();
        Self {
            bundled_calendar,
            env_override,
            imported: Arc::new(RwLock::new(map)),
        }
    }

    pub fn register_imported_client(
        &self,
        client_id: String,
        client_secret: String,
    ) -> Result<(), String> {
        let app = OAuthApp::google_with_credentials(client_id.clone(), client_secret.clone())?;
        save_oauth_client_secret(&client_id, &client_secret)?;
        self.imported.write().unwrap().insert(client_id, app);
        Ok(())
    }

    #[cfg(test)]
    pub(crate) fn register_imported_client_in_memory_for_test(
        &self,
        client_id: String,
        client_secret: String,
    ) -> Result<(), String> {
        let app = OAuthApp::google_with_credentials(client_id.clone(), client_secret)?;
        self.imported.write().unwrap().insert(client_id, app);
        Ok(())
    }

    pub fn remove_imported_client(&self, client_id: &str) -> Result<(), String> {
        delete_oauth_client_secret(client_id)?;
        self.imported.write().unwrap().remove(client_id);
        Ok(())
    }

    pub fn has_imported_secret(&self, client_id: &str) -> bool {
        self.imported.read().unwrap().contains_key(client_id)
    }

    pub fn imported_client_secret(&self, client_id: &str) -> Option<String> {
        self.imported
            .read()
            .unwrap()
            .get(client_id)
            .and_then(|app| app.client_secret.clone())
    }

    pub fn has_bundled_calendar(&self) -> bool {
        self.bundled_calendar.is_some()
    }

    pub fn has_env_override(&self) -> bool {
        self.env_override.is_some()
    }

    pub fn has_gmail_oauth(&self) -> bool {
        self.env_override.is_some() || !self.imported.read().unwrap().is_empty()
    }

    pub fn has_calendar_oauth(&self) -> bool {
        self.bundled_calendar.is_some() || self.has_gmail_oauth()
    }

    /// Resolves the Google OAuth app for Gmail. Never falls back to the
    /// Calendar-only bundled client.
    pub fn gmail_app_for(&self, client_id: Option<&str>) -> Result<OAuthApp, String> {
        match client_id {
            Some(id) => {
                if let Some(app) = self.imported.read().unwrap().get(id).cloned() {
                    return Ok(app);
                }
                if let Some(app) = self.env_override.as_ref().filter(|app| app.client_id == id) {
                    return Ok(app.clone());
                }
                Err(format!(
                    "Google OAuth client `{id}` is not configured on this device. Re-import its Desktop OAuth JSON or switch OAuth clients in Settings → Mail Accounts."
                ))
            }
            None => self.env_override.clone().ok_or_else(|| {
                "Google OAuth is not configured for Gmail. Import a Google Workspace Desktop OAuth JSON file, or use Gmail with an app password."
                    .to_string()
            }),
        }
    }

    /// Resolves the Google OAuth app for Calendar. When `client_id` is `None`,
    /// uses the Calendar-only bundled client first, then the runtime env
    /// override.
    pub fn calendar_app_for(&self, client_id: Option<&str>) -> Result<OAuthApp, String> {
        match client_id {
            Some(id) => {
                if let Some(app) = self.imported.read().unwrap().get(id).cloned() {
                    return Ok(app);
                }
                if let Some(app) = self
                    .bundled_calendar
                    .as_ref()
                    .filter(|app| app.client_id == id)
                {
                    return Ok(app.clone());
                }
                if let Some(app) = self.env_override.as_ref().filter(|app| app.client_id == id) {
                    return Ok(app.clone());
                }
                Err(format!(
                    "Google OAuth client `{id}` is not configured on this device. Re-import its Desktop OAuth JSON or switch OAuth clients in Settings → Google Calendar."
                ))
            }
            None => self
                .bundled_calendar
                .clone()
                .or_else(|| self.env_override.clone())
                .ok_or_else(|| {
                    "Google Calendar OAuth is not configured. Import a Google OAuth JSON file or set THREESTRANDS_GOOGLE_CALENDAR_CLIENT_ID and THREESTRANDS_GOOGLE_CALENDAR_CLIENT_SECRET."
                        .to_string()
                }),
        }
    }

    pub fn calendar_account_with_client(
        &self,
        email: &str,
        client_id: Option<&str>,
    ) -> Result<OAuthCredential, String> {
        let app = self.calendar_app_for(client_id)?;
        Ok(app.calendar_account_scoped(email, client_id))
    }

    pub fn pending_calendar_account_with_client(
        &self,
        client_id: Option<&str>,
    ) -> Result<OAuthCredential, String> {
        let app = self.calendar_app_for(client_id)?;
        Ok(app.pending_calendar_account_scoped(client_id))
    }

    /// Revokes `email`'s Google grant as `removing` is fully removed, unless
    /// this device still holds a sibling Google connection under the same
    /// project (or with uncertain project ownership).
    ///
    /// Google revokes per project, not per token: one revocation drops every
    /// scope ThreeStrands holds for the account under that project.
    pub async fn revoke_google_grant(
        &self,
        email: &str,
        mail_client_id: Option<&str>,
        calendar_client_id: Option<&str>,
        removing: GoogleConnection,
    ) -> Result<(), String> {
        let (removing_client_id, sibling_client_id) = match removing {
            GoogleConnection::Mail => (mail_client_id, calendar_client_id),
            GoogleConnection::Calendar => (calendar_client_id, mail_client_id),
        };
        let Ok(removing_cred) = (match removing {
            GoogleConnection::Mail => self
                .gmail_app_for(removing_client_id)
                .map(|app| app.mail_credential_scoped(email, removing_client_id)),
            GoogleConnection::Calendar => self
                .calendar_app_for(removing_client_id)
                .map(|app| app.calendar_account_scoped(email, removing_client_id)),
        }) else {
            return Ok(());
        };
        let sibling_available = match removing {
            GoogleConnection::Mail => self
                .calendar_app_for(sibling_client_id)
                .map(|app| {
                    app.calendar_account_scoped(email, sibling_client_id)
                        .available()
                })
                .unwrap_or(false),
            GoogleConnection::Calendar => self
                .gmail_app_for(sibling_client_id)
                .map(|app| {
                    app.mail_credential_scoped(email, sibling_client_id)
                        .available()
                })
                .unwrap_or(false),
        };
        if !should_revoke_google_grant(removing_client_id, sibling_client_id, sibling_available) {
            return Ok(());
        }
        removing_cred.revoke().await
    }

    /// The credential for a mail account stored under `key` — its real
    /// address, or the `LEGACY_KEY` placeholder.
    pub fn mail_account(
        &self,
        provider: MailProviderKind,
        key: &str,
    ) -> Result<AccountAuth, String> {
        self.mail_account_with_client(provider, key, None)
    }

    pub fn mail_account_with_client(
        &self,
        provider: MailProviderKind,
        key: &str,
        client_id: Option<&str>,
    ) -> Result<AccountAuth, String> {
        Ok(match provider {
            MailProviderKind::Gmail => AccountAuth::Gmail(
                self.gmail_app_for(client_id)?
                    .mail_credential_scoped(key, client_id),
            ),
            MailProviderKind::Imap => AccountAuth::Imap(ImapCredential::for_account(key)),
        })
    }

    /// A fresh credential for an in-progress "add account" flow.
    pub fn pending_mail_account_with_client(
        &self,
        provider: MailProviderKind,
        client_id: Option<&str>,
    ) -> Result<AccountAuth, String> {
        self.mail_account_with_client(provider, PENDING_KEY, client_id)
    }

    #[cfg(test)]
    pub fn pending_mail_account(&self, provider: MailProviderKind) -> Result<AccountAuth, String> {
        self.pending_mail_account_with_client(provider, None)
    }
}

/// One account's OAuth credential for one service (mail or calendar),
/// persisted in the OS keychain under the account's address.
#[derive(Clone)]
pub struct OAuthCredential {
    provider: OAuthProvider,
    client: Client,
    oauth_client: OAuthClient,
    service: String,
    endpoints: OAuthEndpoints,
    scoped_client_id: Option<String>,
    key: Arc<Mutex<String>>,
    token_cache: Arc<Mutex<Option<Tokens>>>,
    available_cache: Arc<Mutex<Option<bool>>>,
}

impl OAuthCredential {
    /// The address this instance represents, once known; otherwise the
    /// placeholder key (`"default"`/`"pending"`) it was constructed with.
    pub fn key(&self) -> String {
        self.key.lock().unwrap().clone()
    }

    pub fn available(&self) -> bool {
        let cached = *self.available_cache.lock().unwrap();
        if let Some(value) = cached {
            return value;
        }
        let value = self
            .entry()
            .and_then(|entry| entry.get_password().map_err(|error| error.to_string()))
            .is_ok();
        *self.available_cache.lock().unwrap() = Some(value);
        value
    }

    /// Runs the interactive PKCE flow and learns which address just
    /// authorized, so the user never has to type an email. If this instance
    /// already represents a real address, the authorized account must match
    /// it — reconnecting one account can never silently adopt another
    /// account's tokens. Returns the authorized email.
    ///
    /// `cancel` lets a caller abandon this attempt from the outside — e.g.
    /// because the user started a newer "add account"/"reconnect" flow
    /// before finishing (or closing) the browser tab this one opened. Without
    /// it, an abandoned flow would sit waiting on the loopback listener for
    /// the full timeout, silently blocking any retry that shares its slot.
    pub async fn authorize(&self, cancel: &CancellationToken) -> Result<String, String> {
        let tokens = self.run_pkce_flow(cancel).await?;
        let email = fetch_email(
            &self.client,
            self.provider,
            &self.endpoints.profile_url,
            &tokens.access_token,
        )
        .await?;
        self.accept_identity(&email)?;
        self.save(&tokens)?;
        Ok(email)
    }

    /// Confirms this instance represents `email`, rekeying its keychain entry
    /// from a placeholder if this is the first time it's been identified.
    /// Errors if it already represents a different real address.
    pub fn accept_identity(&self, email: &str) -> Result<(), String> {
        let current = self.key();
        if current != LEGACY_KEY && current != PENDING_KEY && current != email {
            return Err(format!(
                "Signed in as {email}, but this reconnects {current}. Choose {current} in the browser and try again."
            ));
        }
        self.rekey_to(email)
    }

    async fn run_pkce_flow(&self, cancel: &CancellationToken) -> Result<Tokens, String> {
        let listener = TcpListener::bind(("127.0.0.1", 0)).await.map_err(display)?;
        let redirect_uri = format!(
            "http://127.0.0.1:{}/oauth/callback",
            listener.local_addr().map_err(display)?.port()
        );
        let redirect_uri = RedirectUrl::new(redirect_uri).map_err(display)?;
        let (authorization_url, state, pkce_verifier) = authorization_request(
            &self.oauth_client,
            self.provider,
            &self.endpoints.scopes,
            redirect_uri.clone(),
        );
        open::that(authorization_url.as_str()).map_err(display)?;

        let (mut stream, target) = self.accept_callback(&listener, cancel).await?;
        let result = match callback_code(&target, &state, self.provider) {
            Ok(code) => self.exchange_code(&code, pkce_verifier, redirect_uri).await,
            Err(error) => Err(error),
        };
        let (status, body) = if result.is_ok() {
            (
                "200 OK",
                "ThreeStrands is connected. You can close this tab.",
            )
        } else {
            (
                "400 Bad Request",
                "ThreeStrands could not complete sign-in. Return to the app.",
            )
        };
        let response = format!(
            "HTTP/1.1 {status}\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        let _ = stream.write_all(response.as_bytes()).await;
        result
    }

    /// Accepts loopback connections until one is actually the browser's
    /// redirect to `/oauth/callback`, instead of trusting whichever
    /// connection happens to land first. Browsers routinely open extra
    /// connections against a page they just navigated to — a favicon
    /// request, a speculative preconnect — and treating one of those as
    /// *the* callback made sign-in either fail outright or, worse, sit
    /// waiting on a follow-up read that never comes until it times out. Any
    /// non-matching connection gets a quick 404 and is dropped so the real
    /// one still gets a chance within the overall deadline.
    async fn accept_callback(
        &self,
        listener: &TcpListener,
        cancel: &CancellationToken,
    ) -> Result<(tokio::net::TcpStream, String), String> {
        let deadline = Instant::now() + Duration::from_secs(180);
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Err("OAuth callback timed out".to_string());
            }
            let (mut stream, _) = tokio::select! {
                _ = cancel.cancelled() => return Err(CANCELED.to_string()),
                result = timeout(remaining, listener.accept()) => {
                    result.map_err(|_| "OAuth callback timed out".to_string())?.map_err(display)?
                }
            };
            let mut request = vec![0_u8; 16 * 1024];
            let read = tokio::select! {
                _ = cancel.cancelled() => return Err(CANCELED.to_string()),
                result = timeout(Duration::from_secs(5), stream.read(&mut request)) => result,
            };
            let Ok(Ok(count)) = read else {
                // Incomplete or silent connection (e.g. a preconnect that
                // never sends a request) — not the callback; keep waiting.
                continue;
            };
            let target = String::from_utf8_lossy(&request[..count])
                .lines()
                .next()
                .and_then(|line| line.split_whitespace().nth(1).map(str::to_string));
            if let Some(target) = target.filter(|path| path.starts_with("/oauth/callback")) {
                return Ok((stream, target));
            }
            let _ = stream
                .write_all(b"HTTP/1.1 404 Not Found\r\nConnection: close\r\n\r\n")
                .await;
        }
    }

    async fn exchange_code(
        &self,
        code: &str,
        verifier: PkceCodeVerifier,
        redirect_uri: RedirectUrl,
    ) -> Result<Tokens, String> {
        let token = self
            .oauth_client
            .exchange_code(AuthorizationCode::new(code.to_string()))
            .set_pkce_verifier(verifier)
            .set_redirect_uri(Cow::Owned(redirect_uri))
            .request_async(&OAuthHttp(self.client.clone()))
            .await
            .map_err(|error| {
                format!(
                    "{} OAuth code exchange failed: {error}",
                    self.provider.label()
                )
            })?;
        tokens_from_response(&token, self.provider)
    }

    pub async fn access_token(&self) -> Result<String, AccessTokenError> {
        let mut tokens = self
            .load()
            .map_err(AccessTokenError::ReauthenticationRequired)?;
        if tokens.expires_at > unix_seconds() {
            return Ok(tokens.access_token);
        }
        let refresh_token = tokens.refresh_token.as_deref().ok_or_else(|| {
            AccessTokenError::ReauthenticationRequired(format!(
                "{} session expired; reconnect the account",
                self.provider.label()
            ))
        })?;
        let refreshed = self
            .oauth_client
            .exchange_refresh_token(&RefreshToken::new(refresh_token.to_string()))
            .request_async(&OAuthHttp(self.client.clone()))
            .await
            .map_err(|error| map_refresh_error(error, self.provider))?;
        let refreshed =
            tokens_from_response(&refreshed, self.provider).map_err(AccessTokenError::Transient)?;
        tokens.access_token = refreshed.access_token;
        if refreshed.refresh_token.is_some() {
            tokens.refresh_token = refreshed.refresh_token;
        }
        tokens.expires_at = refreshed.expires_at;
        self.save(&tokens).map_err(AccessTokenError::Transient)?;
        Ok(tokens.access_token)
    }

    /// Marks `rejected` expired so the next [`Self::access_token`] refreshes
    /// it. A no-op once another request has already replaced it, so several
    /// concurrent rejections of one stale token cost a single refresh.
    pub fn expire_access_token(&self, rejected: &str) {
        if let Some(tokens) = self.token_cache.lock().unwrap().as_mut() {
            if tokens.access_token == rejected {
                tokens.expires_at = 0;
            }
        }
    }

    /// An account whose tokens live only in memory, refreshing against
    /// `token_url`, so tests never reach the OS keychain.
    #[cfg(test)]
    pub(crate) fn in_memory_for_test(token_url: &str, tokens: Tokens) -> Self {
        let mut endpoints = OAuthProvider::Google.mail_endpoints();
        endpoints.token_url = token_url.to_string();
        let auth = OAuthApp {
            provider: OAuthProvider::Google,
            client: build_http_client(OAUTH_CONNECT_TIMEOUT, OAUTH_REQUEST_TIMEOUT).unwrap(),
            client_id: "test-client-id".into(),
            client_secret: Some("test-client-secret".into()),
        }
        .keyed_for("test@example.com", MAIL_SERVICE, endpoints, None);
        *auth.token_cache.lock().unwrap() = Some(tokens);
        *auth.available_cache.lock().unwrap() = Some(true);
        auth
    }

    /// Invalidates this credential's grant at the identity service (RFC
    /// 7009) without touching the local copy; [`Self::disconnect`] deletes
    /// that. The refresh token is revoked when there is one, since that also
    /// revokes every access token minted from it. A token the service
    /// already considers invalid counts as revoked, and with nothing stored
    /// there is nothing to revoke. Any other failure is returned so removal
    /// can stop with the grant still live and the account still retryable,
    /// rather than discarding a refresh token that keeps working.
    pub async fn revoke(&self) -> Result<(), String> {
        let Some(tokens) = self.load_if_present()? else {
            return Ok(());
        };
        let token = tokens.refresh_token.unwrap_or(tokens.access_token);
        let body = url::form_urlencoded::Serializer::new(String::new())
            .append_pair("token", &token)
            .finish();
        let response = self
            .client
            .post(&self.endpoints.revoke_url)
            .header(
                reqwest::header::CONTENT_TYPE,
                "application/x-www-form-urlencoded",
            )
            .body(body)
            .send()
            .await
            .map_err(|error| {
                format!(
                    "Couldn't reach {} to sign out: {}",
                    self.provider.label(),
                    display(error)
                )
            })?;
        let status = response.status();
        if status.is_success() {
            return Ok(());
        }
        #[derive(Deserialize)]
        struct RevokeError {
            error: String,
        }
        let code = response
            .json::<RevokeError>()
            .await
            .map(|body| body.error)
            .unwrap_or_default();
        if status == reqwest::StatusCode::BAD_REQUEST
            && matches!(code.as_str(), "invalid_token" | "invalid_grant")
        {
            return Ok(());
        }
        Err(format!(
            "{} sign-out failed ({status}{}{code}); try again",
            self.provider.label(),
            if code.is_empty() { "" } else { ": " },
        ))
    }

    /// Like [`Self::load`], but a missing keychain entry is `None` rather
    /// than an error. Other keychain failures still error, so a locked
    /// keychain can't pass for "nothing to revoke".
    fn load_if_present(&self) -> Result<Option<Tokens>, String> {
        if let Some(tokens) = self.token_cache.lock().unwrap().clone() {
            return Ok(Some(tokens));
        }
        match self.entry()?.get_password() {
            Ok(_) => self.load().map(Some),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(error) => Err(display(error)),
        }
    }

    pub fn disconnect(&self) -> Result<(), String> {
        match self.entry()?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => {
                *self.token_cache.lock().unwrap() = None;
                *self.available_cache.lock().unwrap() = Some(false);
                Ok(())
            }
            Err(error) => Err(error.to_string()),
        }
    }

    fn load(&self) -> Result<Tokens, String> {
        let cached = self.token_cache.lock().unwrap().clone();
        if let Some(tokens) = cached {
            return Ok(tokens);
        }
        let value = self.entry()?.get_password().map_err(display)?;
        let tokens = self.provider.unwrap(StoredCredential::decode(&value)?)?;
        *self.token_cache.lock().unwrap() = Some(tokens.clone());
        Ok(tokens)
    }

    fn save(&self, tokens: &Tokens) -> Result<(), String> {
        let value = self.provider.wrap(tokens.clone()).encode()?;
        self.entry()?.set_password(&value).map_err(display)?;
        *self.token_cache.lock().unwrap() = Some(tokens.clone());
        *self.available_cache.lock().unwrap() = Some(true);
        Ok(())
    }

    /// Moves this account's keychain entry to `email`'s key if it isn't
    /// there already. A cheap no-op once already rekeyed.
    fn rekey_to(&self, email: &str) -> Result<(), String> {
        let mut key = self.key.lock().unwrap();
        if *key == email {
            return Ok(());
        }
        if let Ok(old_entry) = self.entry_for(key.as_str()) {
            if let Ok(secret) = old_entry.get_password() {
                if let Ok(new_entry) = self.entry_for(email) {
                    new_entry.set_password(&secret).map_err(display)?;
                }
                let _ = old_entry.delete_credential();
            }
        }
        *key = email.to_string();
        // The cached tokens/availability were read under the old key; drop
        // them so the next check/load reads through the new one.
        *self.token_cache.lock().unwrap() = None;
        *self.available_cache.lock().unwrap() = None;
        Ok(())
    }

    fn entry_key_for(&self, key: &str) -> String {
        scoped_keychain_account(key, self.scoped_client_id.as_deref())
    }

    fn entry_for(&self, key: &str) -> Result<Entry, String> {
        Entry::new(&self.service, &self.entry_key_for(key)).map_err(display)
    }

    fn entry(&self) -> Result<Entry, String> {
        self.entry_for(&self.key())
    }
}

async fn fetch_email(
    client: &Client,
    provider: OAuthProvider,
    profile_url: &str,
    access_token: &str,
) -> Result<String, String> {
    let response = client
        .get(profile_url)
        .bearer_auth(access_token)
        .send()
        .await
        .map_err(display)?;
    let response = checked(response, provider).await?;
    let profile: Profile = response.json().await.map_err(display)?;
    Ok(profile.email_address)
}

async fn checked(
    response: reqwest::Response,
    provider: OAuthProvider,
) -> Result<reqwest::Response, String> {
    if response.status().is_success() {
        Ok(response)
    } else {
        let status = response.status();
        let body = response.text().await.unwrap_or_default();
        Err(format!(
            "{} OAuth returned {status}: {body}",
            provider.label()
        ))
    }
}

fn map_refresh_error<E>(
    error: oauth2::RequestTokenError<E, BasicErrorResponse>,
    provider: OAuthProvider,
) -> AccessTokenError
where
    E: std::error::Error + 'static,
{
    if let oauth2::RequestTokenError::ServerResponse(response) = &error {
        if matches!(
            response.error().as_ref(),
            "invalid_grant" | "invalid_client" | "unauthorized_client"
        ) {
            return AccessTokenError::ReauthenticationRequired(format!(
                "{} OAuth returned error: {response}",
                provider.label()
            ));
        }
    }
    // Endpoint outages, throttling, and malformed upstream responses must not
    // revoke an otherwise valid local account. Only permanent grant/client
    // rejections (invalid_grant, invalid_client, unauthorized_client) require
    // re-authenticating or replacing the OAuth client.
    AccessTokenError::Transient(format!(
        "{} OAuth refresh failed: {error}",
        provider.label()
    ))
}

fn tokens_from_response(
    response: &impl TokenResponse,
    provider: OAuthProvider,
) -> Result<Tokens, String> {
    let expires_in = response
        .expires_in()
        .ok_or_else(|| {
            format!(
                "{} OAuth token response omitted expires_in",
                provider.label()
            )
        })?
        .as_secs();
    Ok(Tokens {
        access_token: response.access_token().secret().to_string(),
        refresh_token: response
            .refresh_token()
            .map(|token| token.secret().to_string()),
        expires_at: unix_seconds() + expires_in.saturating_sub(60),
    })
}

fn authorization_request(
    client: &OAuthClient,
    provider: OAuthProvider,
    scopes: &str,
    redirect_uri: RedirectUrl,
) -> (Url, CsrfToken, PkceCodeVerifier) {
    let (challenge, verifier) = PkceCodeChallenge::new_random_sha256();
    let mut request = client
        .authorize_url(CsrfToken::new_random)
        .set_pkce_challenge(challenge)
        .set_redirect_uri(Cow::Owned(redirect_uri));
    for scope in scopes.split_ascii_whitespace() {
        request = request.add_scope(Scope::new(scope.to_string()));
    }
    for (name, value) in provider.extra_auth_params() {
        request = request.add_extra_param(*name, *value);
    }
    let (url, state) = request.url();
    (url, state, verifier)
}

fn callback_code(
    target: &str,
    expected_state: &CsrfToken,
    provider: OAuthProvider,
) -> Result<String, String> {
    let callback = Url::parse(&format!("http://localhost{target}")).map_err(display)?;
    let values = callback
        .query_pairs()
        .collect::<std::collections::HashMap<_, _>>();
    if values.get("state").map(|value| value.as_ref()) != Some(expected_state.secret()) {
        return Err("OAuth state did not match; sign-in was rejected".to_string());
    }
    if let Some(error) = values.get("error") {
        return Err(format!(
            "{} authorization failed: {error}",
            provider.label()
        ));
    }
    values
        .get("code")
        .map(|code| code.to_string())
        .ok_or_else(|| "OAuth callback did not contain a code".to_string())
}

fn build_oauth_client(
    client_id: &str,
    client_secret: Option<&str>,
    endpoints: &OAuthEndpoints,
) -> Result<OAuthClient, String> {
    let auth_url = AuthUrl::new(endpoints.auth_url.clone()).map_err(display)?;
    let token_url = TokenUrl::new(endpoints.token_url.clone()).map_err(display)?;
    let client = BasicClient::new(ClientId::new(client_id.to_string()));
    let client = match client_secret {
        Some(secret) => client.set_client_secret(ClientSecret::new(secret.to_string())),
        None => client,
    };
    Ok(client
        .set_auth_type(AuthType::RequestBody)
        .set_auth_uri(auth_url)
        .set_token_uri(token_url))
}

/// oauth2's HTTP client seam over the app's own `reqwest` client. A named
/// type returning a boxed `Send` future (rather than a closure) keeps token
/// requests usable from Tauri's `Send` command futures.
struct OAuthHttp(Client);

impl<'c> oauth2::AsyncHttpClient<'c> for OAuthHttp {
    type Error = oauth2::HttpClientError<reqwest::Error>;
    type Future = std::pin::Pin<
        Box<
            dyn std::future::Future<Output = Result<oauth2::HttpResponse, Self::Error>> + Send + 'c,
        >,
    >;

    fn call(&'c self, request: oauth2::HttpRequest) -> Self::Future {
        // `reqwest::Client` is a cheap handle; owning it keeps the future
        // free of borrows.
        let client = self.0.clone();
        Box::pin(async move { send_oauth_request(&client, request).await })
    }
}

/// Sends one oauth2 token request, mirroring the adapter oauth2 ships for
/// the reqwest version it pins.
async fn send_oauth_request(
    client: &Client,
    request: oauth2::HttpRequest,
) -> Result<oauth2::HttpResponse, oauth2::HttpClientError<reqwest::Error>> {
    let response = client
        .execute(request.try_into().map_err(Box::new)?)
        .await
        .map_err(Box::new)?;
    let mut builder = oauth2::http::Response::builder()
        .status(response.status())
        .version(response.version());
    for (name, value) in response.headers() {
        builder = builder.header(name, value);
    }
    builder
        .body(response.bytes().await.map_err(Box::new)?.to_vec())
        .map_err(oauth2::HttpClientError::Http)
}

fn build_http_client(
    connect_timeout: Duration,
    request_timeout: Duration,
) -> Result<Client, String> {
    crate::http_client::builder()
        .connect_timeout(connect_timeout)
        .timeout(request_timeout)
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(display)
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{
        extract::{Form, State},
        routing::post,
        Json, Router,
    };
    use serde_json::{json, Value};
    use std::collections::HashMap;

    fn google_app() -> OAuthApp {
        config().gmail_app_for(None).unwrap()
    }

    fn config() -> AuthConfig {
        AuthConfig::google_for_test()
    }

    fn gmail_credential(key: &str) -> OAuthCredential {
        google_app().mail_credential(key)
    }

    type CapturedForms = Arc<Mutex<Vec<HashMap<String, String>>>>;

    async fn capture_token_request(
        State(requests): State<CapturedForms>,
        Form(form): Form<HashMap<String, String>>,
    ) -> Json<Value> {
        requests.lock().unwrap().push(form);
        Json(json!({
            "access_token": "exchanged-access",
            "refresh_token": "exchanged-refresh",
            "token_type": "Bearer",
            "expires_in": 3600
        }))
    }

    async fn error_token_response(
        State((status, code)): State<(axum::http::StatusCode, String)>,
    ) -> (axum::http::StatusCode, Json<Value>) {
        (status, Json(json!({ "error": code })))
    }

    async fn start_token_server(app: Router) -> (String, tokio::task::JoinHandle<()>) {
        let (base, task) = crate::test_util::serve(app).await;
        (format!("{base}/token"), task)
    }

    fn auth_with_token_url(token_url: &str) -> OAuthCredential {
        let mut endpoints = OAuthProvider::Google.mail_endpoints();
        endpoints.token_url = token_url.to_string();
        google_app().keyed_for("test@example.com", MAIL_SERVICE, endpoints, None)
    }

    // Deliberately does not exercise the accepting path: that would rekey
    // and touch the OS keychain, which isn't available in a sandboxed test
    // environment. The rejection path never reaches the keychain.
    #[test]
    fn accept_identity_rejects_a_different_already_known_account() {
        let auth = gmail_credential("work@example.com");
        assert!(auth.accept_identity("personal@example.com").is_err());
        assert_eq!(auth.key(), "work@example.com");
    }

    #[test]
    fn accept_identity_is_a_no_op_when_the_identity_already_matches() {
        let auth = gmail_credential("work@example.com");
        assert!(auth.accept_identity("work@example.com").is_ok());
    }

    #[test]
    fn authorization_request_uses_pkce_scopes_and_google_consent_parameters() {
        let auth = gmail_credential("work@example.com");
        let redirect = RedirectUrl::new("http://127.0.0.1:43210/oauth/callback".into()).unwrap();
        let (url, state, verifier) = authorization_request(
            &auth.oauth_client,
            auth.provider,
            &auth.endpoints.scopes,
            redirect,
        );
        let query = url.query_pairs().collect::<HashMap<_, _>>();

        assert_eq!(query.get("response_type").map(|v| v.as_ref()), Some("code"));
        assert_eq!(
            query.get("client_id").map(|v| v.as_ref()),
            Some("test-client-id")
        );
        assert_eq!(
            query.get("state").map(|v| v.as_ref()),
            Some(state.secret().as_str())
        );
        assert_eq!(
            query.get("code_challenge_method").map(|v| v.as_ref()),
            Some("S256")
        );
        assert!(!query.get("code_challenge").unwrap().is_empty());
        assert_eq!(
            query.get("access_type").map(|v| v.as_ref()),
            Some("offline")
        );
        assert_eq!(query.get("prompt").map(|v| v.as_ref()), Some("consent"));
        assert_eq!(
            query.get("scope").map(|v| v.as_ref()),
            Some("openid email https://www.googleapis.com/auth/gmail.modify")
        );
        assert!(verifier.secret().len() >= 43);
    }

    #[test]
    fn callback_requires_matching_state_and_an_authorization_code() {
        let expected = CsrfToken::new("expected-state".into());
        let google = OAuthProvider::Google;
        assert_eq!(
            callback_code(
                "/oauth/callback?state=expected-state&code=abc",
                &expected,
                google
            )
            .unwrap(),
            "abc"
        );
        assert!(
            callback_code("/oauth/callback?state=wrong&code=abc", &expected, google)
                .unwrap_err()
                .contains("state did not match")
        );
        assert!(callback_code(
            "/oauth/callback?state=expected-state&error=access_denied",
            &expected,
            google
        )
        .unwrap_err()
        .contains("access_denied"));
        assert!(
            callback_code("/oauth/callback?state=expected-state", &expected, google)
                .unwrap_err()
                .contains("did not contain a code")
        );
    }

    #[tokio::test]
    async fn oauth2_exchanges_code_with_pkce_redirect_and_parses_tokens() {
        let requests = Arc::new(Mutex::new(Vec::new()));
        let app = Router::new()
            .route("/token", post(capture_token_request))
            .with_state(requests.clone());
        let (token_url, server) = start_token_server(app).await;
        let auth = auth_with_token_url(&token_url);
        let redirect = RedirectUrl::new("http://127.0.0.1:43210/oauth/callback".into()).unwrap();

        let tokens = auth
            .exchange_code(
                "authorization-code",
                PkceCodeVerifier::new("test-verifier-value".into()),
                redirect,
            )
            .await
            .unwrap();

        let requests = requests.lock().unwrap();
        let request = &requests[0];
        assert_eq!(
            request.get("grant_type").map(String::as_str),
            Some("authorization_code")
        );
        assert_eq!(
            request.get("code").map(String::as_str),
            Some("authorization-code")
        );
        assert_eq!(
            request.get("code_verifier").map(String::as_str),
            Some("test-verifier-value")
        );
        assert_eq!(
            request.get("redirect_uri").map(String::as_str),
            Some("http://127.0.0.1:43210/oauth/callback")
        );
        assert_eq!(
            request.get("client_id").map(String::as_str),
            Some("test-client-id")
        );
        assert_eq!(tokens.access_token, "exchanged-access");
        assert_eq!(tokens.refresh_token.as_deref(), Some("exchanged-refresh"));
        assert!(tokens.expires_at > unix_seconds());
        server.abort();
    }

    #[tokio::test]
    async fn refresh_errors_preserve_reauthentication_vs_transient_classification() {
        for (status, error, expects_reauth) in [
            (axum::http::StatusCode::BAD_REQUEST, "invalid_grant", true),
            (
                axum::http::StatusCode::SERVICE_UNAVAILABLE,
                "temporarily_unavailable",
                false,
            ),
        ] {
            let app = Router::new()
                .route("/token", post(error_token_response))
                .with_state((status, error.to_string()));
            let (token_url, server) = start_token_server(app).await;
            let auth = OAuthCredential::in_memory_for_test(
                &token_url,
                Tokens {
                    access_token: "expired-access".into(),
                    refresh_token: Some("refresh-secret".into()),
                    expires_at: 0,
                },
            );

            let result = auth.access_token().await;
            if expects_reauth {
                assert!(
                    matches!(result, Err(AccessTokenError::ReauthenticationRequired(_))),
                    "unexpected refresh classification: {result:?}"
                );
            } else {
                assert!(
                    matches!(result, Err(AccessTokenError::Transient(_))),
                    "unexpected refresh classification: {result:?}"
                );
            }
            server.abort();
        }
    }

    #[tokio::test]
    async fn oauth_client_times_out_a_stalled_request() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let address = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let (_stream, _) = listener.accept().await.unwrap();
            tokio::time::sleep(Duration::from_secs(1)).await;
        });
        let client = build_http_client(Duration::from_secs(1), Duration::from_millis(25)).unwrap();

        let error = client
            .get(format!("http://{address}"))
            .send()
            .await
            .unwrap_err();

        assert!(error.is_timeout(), "unexpected request error: {error}");
        server.abort();
    }

    #[test]
    fn expiring_a_rejected_access_token_spares_its_replacement() {
        let auth = OAuthCredential::in_memory_for_test(
            GOOGLE_TOKEN_URL,
            Tokens {
                access_token: "current".into(),
                refresh_token: Some("refresh".into()),
                expires_at: u64::MAX,
            },
        );

        auth.expire_access_token("already-replaced");
        assert_eq!(auth.load().unwrap().expires_at, u64::MAX);

        auth.expire_access_token("current");
        assert_eq!(auth.load().unwrap().expires_at, 0);
        assert_eq!(auth.load().unwrap().access_token, "current");
    }

    #[test]
    fn only_permanent_grant_or_client_errors_require_reauthentication() {
        for err_type in [
            oauth2::basic::BasicErrorResponseType::InvalidGrant,
            oauth2::basic::BasicErrorResponseType::InvalidClient,
            oauth2::basic::BasicErrorResponseType::UnauthorizedClient,
        ] {
            let permanent = oauth2::RequestTokenError::<std::io::Error, _>::ServerResponse(
                BasicErrorResponse::new(err_type, Some("rejected".to_string()), None),
            );
            assert!(matches!(
                map_refresh_error(permanent, OAuthProvider::Google),
                AccessTokenError::ReauthenticationRequired(_)
            ));
        }

        let temporary = oauth2::RequestTokenError::<std::io::Error, _>::ServerResponse(
            BasicErrorResponse::new(
                oauth2::basic::BasicErrorResponseType::Extension(
                    "temporarily_unavailable".to_string(),
                ),
                None,
                None,
            ),
        );
        assert!(matches!(
            map_refresh_error(temporary, OAuthProvider::Google),
            AccessTokenError::Transient(_)
        ));
    }

    #[test]
    fn calendar_authorization_can_create_events_and_is_separate_from_mail() {
        let app = google_app();
        let mail = app.mail_credential("work@example.com");
        let calendar = app.calendar_account("work@example.com");

        assert_eq!(mail.service, MAIL_SERVICE);
        assert!(mail.endpoints.scopes.contains("gmail.modify"));
        assert_eq!(calendar.service, CALENDAR_SERVICE);
        assert!(calendar.endpoints.scopes.contains("calendar.readonly"));
        assert!(calendar.endpoints.scopes.contains("calendar.events"));
        assert!(!calendar.endpoints.scopes.contains("gmail."));
    }

    // `.available()`/`.authorize()`/`.disconnect()` touch the OS keychain or
    // network and aren't exercised here for the same reason
    // `accept_identity_rejects_a_different_already_known_account` isn't —
    // see its comment. `.key()` and `.provider()` are pure, so they cover
    // that `AccountAuth` actually dispatches to its wrapped credential
    // rather than, say, always returning a fresh unkeyed one.
    #[test]
    fn account_auth_key_and_provider_delegate_to_the_wrapped_credential() {
        let auth = config()
            .mail_account(MailProviderKind::Gmail, "work@example.com")
            .unwrap();
        assert_eq!(auth.key(), "work@example.com");
        assert_eq!(auth.mail_provider(), MailProviderKind::Gmail);
        // Gmail ignores the handle but the signature now requires one.
        let database = std::sync::Arc::new(crate::db::Database::open_memory());
        assert!(
            auth.provider(&database)
                .unwrap()
                .capabilities()
                .server_search
        );
    }

    #[test]
    fn a_pending_mail_account_signs_in_through_its_providers_mail_flow() {
        let auth = config()
            .pending_mail_account(MailProviderKind::Gmail)
            .unwrap();
        assert_eq!(auth.key(), PENDING_KEY);
        let AccountAuth::Gmail(credential) = &auth else {
            panic!("expected a Gmail account");
        };
        assert_eq!(credential.service, MAIL_SERVICE);
        assert_eq!(credential.endpoints.scopes, GMAIL_SCOPES);
    }

    #[test]
    fn an_imap_account_is_representable_without_an_oauth_credential() {
        let auth = config()
            .mail_account(MailProviderKind::Imap, "person@example.com")
            .unwrap();
        assert_eq!(auth.mail_provider(), MailProviderKind::Imap);
        assert_eq!(auth.key(), "person@example.com");
        // It has no OAuth credential, and asking for one is a clear error
        // rather than a panic — the interactive browser flow is not its path.
        assert!(auth.credential().is_none());
        assert!(auth.require_oauth_credential().is_err());
        assert!(matches!(auth, AccountAuth::Imap(_)));
    }

    #[test]
    fn a_gmail_account_still_exposes_its_oauth_credential_unchanged() {
        let auth = config()
            .mail_account(MailProviderKind::Gmail, "work@example.com")
            .unwrap();
        // Gmail's credential() is byte-for-byte the same handle as before,
        // now simply wrapped in Some.
        let credential = auth.credential().expect("Gmail always has a credential");
        assert_eq!(credential.key(), "work@example.com");
        assert_eq!(credential.service, MAIL_SERVICE);
        assert!(auth.require_oauth_credential().is_ok());
    }

    #[test]
    fn an_imap_provider_has_no_oauth_app() {
        // IMAP never reaches the OAuth app resolution; asking for one is a
        // clear error, not a silent Gmail fallback.
        let config = AuthConfig::default();
        assert!(config
            .mail_account(MailProviderKind::Imap, "person@example.com")
            .is_ok());
    }

    #[test]
    fn an_unconfigured_provider_cannot_connect_accounts() {
        let config = AuthConfig::default();
        let error = config
            .mail_account(MailProviderKind::Gmail, "work@example.com")
            .err()
            .unwrap();
        assert!(error.contains("Google OAuth is not configured"), "{error}");
        assert!(config.gmail_app_for(None).is_err());
        assert!(config.calendar_app_for(None).is_err());
    }

    #[test]
    fn bundled_calendar_client_cannot_be_used_for_gmail() {
        let bundled = OAuthApp::google_with_credentials(
            "calendar-only.apps.googleusercontent.com".into(),
            "calendar-only-secret".into(),
        )
        .unwrap();
        let config = AuthConfig::with_clients_for_test(Some(bundled), None, Vec::new());

        assert!(config.has_bundled_calendar());
        assert!(config.has_calendar_oauth());
        assert!(!config.has_gmail_oauth());
        assert!(config.calendar_app_for(None).is_ok());
        assert_eq!(
            config.calendar_app_for(None).unwrap().client_id(),
            "calendar-only.apps.googleusercontent.com"
        );
        assert!(config.gmail_app_for(None).is_err());
        assert!(config
            .gmail_app_for(Some("calendar-only.apps.googleusercontent.com"))
            .is_err());
    }

    #[test]
    fn scoped_keychain_accounts_isolate_imported_clients_from_legacy_keys() {
        assert_eq!(
            scoped_keychain_account("alice@acme.test", None),
            "alice@acme.test"
        );
        assert_eq!(
            scoped_keychain_account("alice@acme.test", Some("client-a")),
            "alice@acme.test|client-a"
        );
        assert_eq!(
            scoped_keychain_account("alice@acme.test", Some("client-b")),
            "alice@acme.test|client-b"
        );
    }

    #[test]
    fn revocation_decision_protects_shared_and_uncertain_grants_but_revokes_distinct_projects() {
        assert!(should_revoke_google_grant(Some("client-a"), None, false));
        assert!(!should_revoke_google_grant(
            Some("client-a"),
            Some("client-a"),
            true
        ));
        assert!(!should_revoke_google_grant(None, Some("client-a"), true));
        assert!(!should_revoke_google_grant(Some("client-a"), None, true));
        assert!(should_revoke_google_grant(
            Some("client-a"),
            Some("client-b"),
            true
        ));
    }

    #[tokio::test]
    async fn two_imported_clients_refresh_tokens_with_their_own_credentials() {
        let requests_a = Arc::new(Mutex::new(Vec::new()));
        let requests_b = Arc::new(Mutex::new(Vec::new()));
        let (token_url_a, server_a) = start_token_server(
            Router::new()
                .route("/token", post(capture_token_request))
                .with_state(requests_a.clone()),
        )
        .await;
        let (token_url_b, server_b) = start_token_server(
            Router::new()
                .route("/token", post(capture_token_request))
                .with_state(requests_b.clone()),
        )
        .await;

        let app_a =
            OAuthApp::google_with_credentials("client-a".into(), "secret-a".into()).unwrap();
        let app_b =
            OAuthApp::google_with_credentials("client-b".into(), "secret-b".into()).unwrap();
        let config = AuthConfig::with_clients_for_test(None, None, vec![app_a, app_b]);

        let mut ep_a = OAuthProvider::Google.mail_endpoints();
        ep_a.token_url = token_url_a;
        let cred_a = config.gmail_app_for(Some("client-a")).unwrap().keyed_for(
            "alice@a.test",
            MAIL_SERVICE,
            ep_a,
            Some("client-a".into()),
        );
        *cred_a.token_cache.lock().unwrap() = Some(Tokens {
            access_token: "old-a".into(),
            refresh_token: Some("refresh-a".into()),
            expires_at: 0,
        });

        let mut ep_b = OAuthProvider::Google.mail_endpoints();
        ep_b.token_url = token_url_b;
        let cred_b = config.gmail_app_for(Some("client-b")).unwrap().keyed_for(
            "bob@b.test",
            MAIL_SERVICE,
            ep_b,
            Some("client-b".into()),
        );
        *cred_b.token_cache.lock().unwrap() = Some(Tokens {
            access_token: "old-b".into(),
            refresh_token: Some("refresh-b".into()),
            expires_at: 0,
        });

        // Token refresh reaches the right endpoint with the right client_id & secret.
        let _ = cred_a
            .oauth_client
            .exchange_refresh_token(&RefreshToken::new("refresh-a".into()))
            .request_async(&OAuthHttp(cred_a.client.clone()))
            .await
            .unwrap();
        let _ = cred_b
            .oauth_client
            .exchange_refresh_token(&RefreshToken::new("refresh-b".into()))
            .request_async(&OAuthHttp(cred_b.client.clone()))
            .await
            .unwrap();

        let captured_a = requests_a.lock().unwrap();
        let captured_b = requests_b.lock().unwrap();
        assert_eq!(
            captured_a[0].get("client_id").map(String::as_str),
            Some("client-a")
        );
        assert_eq!(
            captured_a[0].get("client_secret").map(String::as_str),
            Some("secret-a")
        );
        assert_eq!(
            captured_b[0].get("client_id").map(String::as_str),
            Some("client-b")
        );
        assert_eq!(
            captured_b[0].get("client_secret").map(String::as_str),
            Some("secret-b")
        );

        server_a.abort();
        server_b.abort();
    }

    #[test]
    fn a_stored_credential_is_only_presented_to_the_service_that_minted_it() {
        let tokens = Tokens {
            access_token: "at".into(),
            refresh_token: None,
            expires_at: 1,
        };
        let stored = OAuthProvider::Google.wrap(tokens);
        let decoded = StoredCredential::decode(&stored.encode().unwrap()).unwrap();
        assert_eq!(
            OAuthProvider::Google.unwrap(decoded).unwrap().access_token,
            "at"
        );
    }

    type RevokeRequests = Arc<Mutex<Vec<HashMap<String, String>>>>;

    async fn revoke_response(
        State((requests, status, code)): State<(RevokeRequests, axum::http::StatusCode, String)>,
        Form(form): Form<HashMap<String, String>>,
    ) -> (axum::http::StatusCode, Json<Value>) {
        requests.lock().unwrap().push(form);
        let body = if code.is_empty() {
            json!({})
        } else {
            json!({ "error": code })
        };
        (status, Json(body))
    }

    /// A revoke endpoint answering `status`/`code`, plus the form bodies it
    /// received.
    async fn start_revoke_server(
        status: axum::http::StatusCode,
        code: &str,
    ) -> (String, RevokeRequests, tokio::task::JoinHandle<()>) {
        let requests = RevokeRequests::default();
        let app = Router::new()
            .route("/revoke", post(revoke_response))
            .with_state((requests.clone(), status, code.to_string()));
        let (token_url, server) = start_token_server(app).await;
        (token_url.replace("/token", "/revoke"), requests, server)
    }

    /// A credential whose tokens live only in memory, revoking at
    /// `revoke_url`, so tests never reach the OS keychain.
    fn revocable(service: &str, revoke_url: &str, refresh_token: Option<&str>) -> OAuthCredential {
        let mut endpoints = OAuthProvider::Google.mail_endpoints();
        endpoints.revoke_url = revoke_url.to_string();
        let auth = google_app().keyed_for("test@example.com", service, endpoints, None);
        *auth.token_cache.lock().unwrap() = Some(Tokens {
            access_token: "access-secret".into(),
            refresh_token: refresh_token.map(str::to_owned),
            expires_at: unix_seconds() + 3600,
        });
        auth
    }

    /// Stands in for the keychain lookup `available()` would otherwise make.
    fn with_availability(credential: OAuthCredential, available: bool) -> OAuthCredential {
        *credential.available_cache.lock().unwrap() = Some(available);
        credential
    }

    #[test]
    fn mail_and_calendar_revoke_at_googles_revocation_endpoint() {
        let app = google_app();
        assert_eq!(
            app.mail_credential("work@example.com").endpoints.revoke_url,
            GOOGLE_REVOKE_URL
        );
        assert_eq!(
            app.calendar_account("work@example.com")
                .endpoints
                .revoke_url,
            GOOGLE_REVOKE_URL
        );
    }

    #[tokio::test]
    async fn revoke_sends_the_refresh_token_so_its_access_tokens_die_with_it() {
        let (url, requests, server) = start_revoke_server(axum::http::StatusCode::OK, "").await;

        revocable(MAIL_SERVICE, &url, Some("refresh-secret"))
            .revoke()
            .await
            .unwrap();

        let requests = requests.lock().unwrap();
        assert_eq!(requests.len(), 1);
        assert_eq!(
            requests[0].get("token").map(String::as_str),
            Some("refresh-secret")
        );
        server.abort();
    }

    #[tokio::test]
    async fn revoke_falls_back_to_the_access_token_without_a_refresh_token() {
        let (url, requests, server) = start_revoke_server(axum::http::StatusCode::OK, "").await;

        revocable(MAIL_SERVICE, &url, None).revoke().await.unwrap();

        assert_eq!(
            requests.lock().unwrap()[0].get("token").map(String::as_str),
            Some("access-secret")
        );
        server.abort();
    }

    #[tokio::test]
    async fn revoke_treats_an_already_invalid_token_as_revoked() {
        for code in ["invalid_token", "invalid_grant"] {
            let (url, _, server) =
                start_revoke_server(axum::http::StatusCode::BAD_REQUEST, code).await;
            assert!(
                revocable(MAIL_SERVICE, &url, Some("refresh-secret"))
                    .revoke()
                    .await
                    .is_ok(),
                "{code}"
            );
            server.abort();
        }
    }

    #[tokio::test]
    async fn revoke_fails_without_leaking_the_token_when_the_service_cannot_confirm() {
        for (status, code) in [
            (axum::http::StatusCode::SERVICE_UNAVAILABLE, ""),
            (axum::http::StatusCode::BAD_REQUEST, "invalid_request"),
            (axum::http::StatusCode::UNAUTHORIZED, "unauthorized_client"),
        ] {
            let (url, _, server) = start_revoke_server(status, code).await;
            let error = revocable(MAIL_SERVICE, &url, Some("refresh-secret"))
                .revoke()
                .await
                .unwrap_err();
            assert!(error.contains("sign-out failed"), "{error}");
            assert!(!error.contains("refresh-secret"), "{error}");
            server.abort();
        }
    }

    #[tokio::test]
    async fn revoke_fails_when_the_service_is_unreachable() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let url = format!("http://{}/revoke", listener.local_addr().unwrap());
        drop(listener);

        let error = revocable(MAIL_SERVICE, &url, Some("refresh-secret"))
            .revoke()
            .await
            .unwrap_err();
        assert!(error.contains("Couldn't reach Google"), "{error}");
        assert!(!error.contains("refresh-secret"), "{error}");
    }

    #[tokio::test]
    async fn the_grant_is_kept_while_the_sibling_connection_is_still_in_use() {
        let (url, requests, server) = start_revoke_server(axum::http::StatusCode::OK, "").await;
        let mail = revocable(MAIL_SERVICE, &url, Some("mail-refresh"));
        let calendar = revocable(CALENDAR_SERVICE, &url, Some("calendar-refresh"));

        revoke_unless_sibling_in_use(&mail, &with_availability(calendar.clone(), true))
            .await
            .unwrap();
        revoke_unless_sibling_in_use(&calendar, &with_availability(mail.clone(), true))
            .await
            .unwrap();

        assert!(requests.lock().unwrap().is_empty());
        server.abort();
    }

    #[tokio::test]
    async fn the_grant_is_revoked_when_the_last_connection_here_is_removed() {
        let (url, requests, server) = start_revoke_server(axum::http::StatusCode::OK, "").await;
        let mail = revocable(MAIL_SERVICE, &url, Some("mail-refresh"));
        let calendar = revocable(CALENDAR_SERVICE, &url, Some("calendar-refresh"));

        revoke_unless_sibling_in_use(&calendar, &with_availability(mail, false))
            .await
            .unwrap();

        assert_eq!(
            requests.lock().unwrap()[0].get("token").map(String::as_str),
            Some("calendar-refresh")
        );
        server.abort();
    }

    #[tokio::test]
    async fn a_public_client_omits_the_client_secret_from_token_requests() {
        let requests = Arc::new(Mutex::new(Vec::new()));
        let app = Router::new()
            .route("/token", post(capture_token_request))
            .with_state(requests.clone());
        let (token_url, server) = start_token_server(app).await;
        let mut endpoints = OAuthProvider::Google.mail_endpoints();
        endpoints.token_url = token_url;
        let public = OAuthApp {
            client_secret: None,
            ..google_app()
        }
        .keyed_for("test@example.com", MAIL_SERVICE, endpoints, None);
        let redirect = RedirectUrl::new("http://127.0.0.1:43210/oauth/callback".into()).unwrap();

        public
            .exchange_code(
                "authorization-code",
                PkceCodeVerifier::new("test-verifier-value".into()),
                redirect,
            )
            .await
            .unwrap();

        let requests = requests.lock().unwrap();
        assert_eq!(
            requests[0].get("client_id").map(String::as_str),
            Some("test-client-id")
        );
        assert!(!requests[0].contains_key("client_secret"));
        server.abort();
    }
}

/// An account's credential handle, abstracting over which mail provider it
/// authenticates through. `SyncService`, `ConnectedAccount`, and
/// `Correspondence` hold this rather than a concrete credential type, so
/// none of them has to change shape when a provider is added — it gains a
/// variant here and a new arm in `provider()` instead.
///
/// Every method below is a thin dispatch to the wrapped credential; this
/// type carries no state of its own.
#[derive(Clone)]
// `Gmail(OAuthCredential)` is ~880 bytes against `Imap(ImapCredential)`'s ~32
// in slice 2, which trips `large_enum_variant`. The asymmetry is temporary:
// `ImapCredential` is deliberately thin here and grows as the IMAP provider
// lands (server settings, pinned-cert handle). Boxing the hot Gmail variant
// to chase a transient gap would add an allocation and a deref to every
// Gmail credential access and churn every `AccountAuth::Gmail(_)` site, which
// this slice must keep byte-for-byte. Revisit once the Imap variant fills in.
#[allow(clippy::large_enum_variant)]
pub enum AccountAuth {
    Gmail(OAuthCredential),
    /// A password-authenticated IMAP/SMTP account. Added in Phase 1 slice 2
    /// so the auth model can *represent* a non-OAuth account; the IMAP
    /// `MailProvider` implementation and the "test and save" setup command
    /// that constructs this variant in production land in later phases.
    Imap(ImapCredential),
}

impl AccountAuth {
    /// The mail provider this account was connected through, as recorded
    /// in `accounts.provider`.
    pub fn mail_provider(&self) -> MailProviderKind {
        match self {
            Self::Gmail(_) => MailProviderKind::Gmail,
            Self::Imap(_) => MailProviderKind::Imap,
        }
    }

    /// The OAuth credential behind this account, when it has one — e.g. for
    /// the interactive sign-in flow. `None` for a non-OAuth account such as
    /// IMAP, which authenticates with a stored password and never runs the
    /// browser flow. Gmail always returns `Some`, exactly the credential it
    /// returned before this became optional.
    pub fn credential(&self) -> Option<&OAuthCredential> {
        match self {
            Self::Gmail(credential) => Some(credential),
            Self::Imap(_) => None,
        }
    }

    /// The OAuth credential this account must have to run the interactive
    /// browser sign-in, or a clear error for an account that authenticates
    /// another way. Gmail always succeeds; IMAP uses "test and save" instead.
    pub fn require_oauth_credential(&self) -> Result<&OAuthCredential, String> {
        self.credential().ok_or_else(|| {
            format!(
                "{} accounts do not use interactive OAuth sign-in",
                self.mail_provider().as_str()
            )
        })
    }

    /// This account's id, once known — see [`OAuthCredential::key`] for
    /// what that means before then.
    pub fn key(&self) -> String {
        match self {
            Self::Gmail(credential) => credential.key(),
            Self::Imap(credential) => credential.key(),
        }
    }

    pub fn available(&self) -> bool {
        match self {
            Self::Gmail(credential) => credential.available(),
            Self::Imap(credential) => credential.available(),
        }
    }

    pub fn disconnect(&self) -> Result<(), String> {
        match self {
            Self::Gmail(credential) => credential.disconnect(),
            Self::Imap(credential) => credential.disconnect(),
        }
    }

    /// Fills this account's credential cache on a blocking thread, so the
    /// keychain read never runs on an async worker. Cheap and a no-op once
    /// warm. Gmail needs nothing here.
    pub async fn prime(&self) {
        if let Self::Imap(credential) = self {
            credential.prime().await;
        }
    }

    pub fn accept_identity(&self, email: &str) -> Result<(), String> {
        match self {
            Self::Gmail(credential) => credential.accept_identity(email),
            // An IMAP account's address is entered by the user at setup, not
            // learned from an OAuth profile, so there is nothing to rekey.
            Self::Imap(_) => Ok(()),
        }
    }

    /// The mail backend this credential authorizes access to.
    ///
    /// Takes the shared [`Database`](crate::db::Database) handle because the
    /// IMAP provider (unlike Gmail, which is a stateless REST client) needs
    /// account-scoped persistent state: its UID/location map, body cache and
    /// sync-generation store all live in the database (`docs/imap-design.md`,
    /// "Data model"). Gmail ignores the handle. Fallible because building the
    /// IMAP provider reads the account's saved settings and keychain password,
    /// either of which can be missing — Gmail is always `Ok`.
    pub fn provider(
        &self,
        database: &std::sync::Arc<crate::db::Database>,
    ) -> Result<std::sync::Arc<dyn crate::provider::MailProvider>, crate::provider::ProviderError>
    {
        match self {
            Self::Gmail(credential) => Ok(std::sync::Arc::new(
                crate::provider::gmail::GmailClient::new(credential.clone())
                    .with_cached_identities(
                        database
                            .account_sending_identities(&credential.key())
                            .map_err(|error| {
                                crate::provider::ProviderError::InvalidOperation(error.to_string())
                            })?,
                    ),
            )),
            Self::Imap(credential) => Ok(std::sync::Arc::new(build_imap_provider(
                database, credential,
            )?)),
        }
    }
}

/// Assemble a live [`ImapProvider`](crate::provider::imap::ImapProvider) for
/// `account_id` from its saved non-secret settings and keychain password.
///
/// This is the "go live" plumbing (`SLICE5A_BRIEF.md` work item 5): the auth
/// seam has no database handle of its own, so the handle is threaded through
/// [`AccountAuth::provider`] from each caller (all of which already hold one).
/// The password is read from the keychain here and handed to the provider at
/// construction; it never flows through `AccountAuth` or any logged value.
fn build_imap_provider(
    database: &std::sync::Arc<crate::db::Database>,
    credential: &ImapCredential,
) -> Result<crate::provider::imap::ImapProvider, crate::provider::ProviderError> {
    use crate::provider::imap::{
        self, host_port_key, BodyCache, ImapProvider, ImapProviderConfig, ImapStateStore,
    };
    use crate::provider::ProviderError;

    let account_key = credential.key();
    let account_id = account_key.as_str();
    let settings = database
        .imap_account_settings(account_id)
        .map_err(|error| ProviderError::Other(error.to_string()))?
        .ok_or_else(|| ProviderError::Other(format!("{account_id} has no saved IMAP settings")))?;
    // The password lives only in the OS keychain, never in settings or logs.
    // A keychain READ failure here is NOT an authentication failure: the
    // polling loop already skips an account whose credential is unavailable
    // (`auth.available()`), and only an explicit server authentication failure
    // may pause an account with `ReauthenticationRequired`. Mapping a transient
    // keychain miss (locked keyring, a momentary backend hiccup) to
    // `TransientTransport` keeps a healthy account from being wrongly flagged
    // `needs_reauth` — it is retried on the next poll instead.
    let password = credential.load().map_err(|error| {
        ProviderError::TransientTransport(format!(
            "{account_id} IMAP password is unavailable: {error}"
        ))
    })?;

    let pinned = settings
        .pinned_fingerprints
        .get(&host_port_key(&settings.imap_host, settings.imap_port))
        .and_then(|hex| imap::parse_sha256_fingerprint(hex).ok());
    let config = imap::ConnectionConfig {
        host: settings.imap_host.clone(),
        port: settings.imap_port,
        tls_mode: settings.imap_security.tls_mode(),
        pinned_fingerprint: pinned,
    };
    let manager = credential.connection_manager(config);
    let store = ImapStateStore::new(database.clone(), account_id);
    let cache = BodyCache::new(store.clone());
    let label_model = imap::label_model_for(settings.label_storage);
    Ok(ImapProvider::new(ImapProviderConfig {
        account_id: account_id.to_string(),
        username: settings.imap_username.clone(),
        password: password.imap,
        smtp_password: password.smtp,
        manager,
        store,
        cache,
        label_model,
        settings,
    }))
}

/// A password-authenticated IMAP/SMTP account's credential handle, persisted
/// in the OS keychain as a [`StoredCredential::ImapPassword`] under the
/// account's address — the same keychain, the same tagged envelope, and the
/// same encryption-at-rest as every OAuth credential.
///
/// Slice 2 carries only what representability needs: which keychain entry the
/// account's password lives in, so the account can report whether it is
/// connected and be disconnected. Reading the password to actually drive an
/// IMAP session is the IMAP provider's job in a later phase.
#[derive(Clone)]
pub struct ImapCredential {
    service: String,
    key: Arc<Mutex<String>>,
    // All provider instances for this account share the command and IDLE slots.
    manager: Arc<Mutex<Option<crate::provider::imap::ImapConnectionManager>>>,
    // Shared across clones, like `OAuthCredential`'s token and availability
    // caches, so the keychain is read once rather than on every poll.
    cache: Arc<Mutex<ImapCredentialCache>>,
    #[cfg(test)]
    fake_keychain: Option<Arc<tests_support::FakeImapKeychain>>,
}

/// Why the last keychain read of an IMAP password failed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeychainReadFailure {
    /// The keychain has no entry for the account, so the password is gone for
    /// good. Any other failure (a locked keychain, a refused prompt) may clear
    /// on its own.
    pub missing: bool,
    pub message: String,
    generation: u64,
}

/// A keychain read that failed, with whether the entry is definitely absent.
struct KeychainGetError {
    missing: bool,
    message: String,
}

/// What an [`ImapCredential`] remembers of its keychain entry.
#[derive(Default)]
struct ImapCredentialCache {
    /// The most recent failed read, until a save, disconnect, invalidation, or
    /// successful read replaces it.
    last_failure: Option<KeychainReadFailure>,
    password: Option<crate::credentials::ImapPassword>,
    /// `None` until known. Only a successful read (or `disconnect`) sets it:
    /// a failed read is not remembered, so a locked keychain is retried.
    available: Option<bool>,
    /// Bumped by every save, disconnect, and invalidation so a keychain read
    /// that started before one of them cannot store its stale result.
    generation: u64,
}

impl ImapCredentialCache {
    fn clear(&mut self) {
        self.password = None;
        self.available = None;
        self.last_failure = None;
        self.generation += 1;
    }
}

impl ImapCredential {
    /// A handle to the IMAP account stored under `key` (its address).
    pub fn for_account(key: &str) -> Self {
        Self {
            service: MAIL_SERVICE.to_string(),
            key: Arc::new(Mutex::new(key.to_string())),
            manager: Arc::new(Mutex::new(None)),
            cache: Arc::default(),
            #[cfg(test)]
            fake_keychain: None,
        }
    }

    /// A credential backed by an in-memory keychain entry, for tests outside
    /// this module.
    #[cfg(test)]
    pub(crate) fn with_fake_keychain(
        key: &str,
        fake: Arc<tests_support::FakeImapKeychain>,
    ) -> Self {
        let mut credential = Self::for_account(key);
        credential.fake_keychain = Some(fake);
        credential
    }

    fn connection_manager(
        &self,
        config: crate::provider::imap::ConnectionConfig,
    ) -> crate::provider::imap::ImapConnectionManager {
        let mut manager = self.manager.lock().unwrap();
        manager
            .get_or_insert_with(|| {
                // The hook holds only the cache, not `self`, so the manager
                // (which this credential owns) does not form a cycle.
                let cache = self.cache.clone();
                crate::provider::imap::ImapConnectionManager::new(config.clone())
                    .with_auth_rejected_hook(Arc::new(move || cache.lock().unwrap().clear()))
            })
            .with_config(config)
    }

    /// The address this account is stored under.
    pub fn key(&self) -> String {
        self.key.lock().unwrap().clone()
    }

    /// Whether a password is stored for this account. Mirrors
    /// [`OAuthCredential::available`]: an entry that reads back is connected.
    /// Served from the cache once known; a cold call reads the keychain
    /// synchronously, so async code calls [`Self::prime`] first.
    pub fn available(&self) -> bool {
        if let Some(value) = self.cache.lock().unwrap().available {
            return value;
        }
        let _ = self.fill_from_keychain();
        self.cache.lock().unwrap().available.unwrap_or(false)
    }

    /// Stores (or replaces) this account's password credential, encrypted at
    /// rest by the OS keychain exactly like an OAuth token.
    pub fn save(&self, password: &crate::credentials::ImapPassword) -> Result<(), String> {
        let value = StoredCredential::ImapPassword(password.clone()).encode()?;
        // Invalidate around the write so a read racing it cannot cache the old
        // value, then remember what was just stored.
        self.cache.lock().unwrap().clear();
        self.keychain_set(&value)?;
        let mut cache = self.cache.lock().unwrap();
        cache.clear();
        cache.password = Some(password.clone());
        cache.available = Some(true);
        Ok(())
    }

    /// Reads this account's stored password credential, from the cache when
    /// it is already loaded.
    pub fn load(&self) -> Result<crate::credentials::ImapPassword, String> {
        if let Some(password) = self.cache.lock().unwrap().password.clone() {
            return Ok(password);
        }
        self.fill_from_keychain()
    }

    pub fn disconnect(&self) -> Result<(), String> {
        let result = self.keychain_delete();
        let mut cache = self.cache.lock().unwrap();
        cache.clear();
        if result.is_ok() {
            cache.available = Some(false);
        }
        result
    }

    /// Forgets the cached password and availability so the next read goes to
    /// the keychain. The connection manager's auth-rejected hook does the same
    /// when the server rejects the login (the user may have replaced the saved
    /// password since it was cached); this is the explicit form.
    #[cfg_attr(
        not(test),
        expect(
            dead_code,
            reason = "production invalidation goes through the manager hook"
        )
    )]
    pub fn invalidate(&self) {
        self.cache.lock().unwrap().clear();
    }

    /// Fills the cache from the keychain on a blocking thread, so the read
    /// never runs on an async worker. Returns at once when already warm.
    pub async fn prime(&self) {
        if self.cache.lock().unwrap().available.is_some() {
            return;
        }
        let credential = self.clone();
        let _ = tokio::task::spawn_blocking(move || credential.fill_from_keychain()).await;
    }

    /// Reads the keychain once and records what it found, unless a save,
    /// disconnect, or invalidation happened meanwhile.
    fn fill_from_keychain(&self) -> Result<crate::credentials::ImapPassword, String> {
        let generation = self.cache.lock().unwrap().generation;
        let value = match self.keychain_get() {
            Ok(value) => value,
            Err(error) => {
                let mut cache = self.cache.lock().unwrap();
                if cache.generation == generation {
                    cache.last_failure = Some(KeychainReadFailure {
                        missing: error.missing,
                        message: error.message.clone(),
                        generation,
                    });
                }
                return Err(error.message);
            }
        };
        // A value that reads back but does not decode still means the entry
        // exists, so availability is recorded either way.
        let decoded = StoredCredential::decode(&value).and_then(|stored| match stored {
            StoredCredential::ImapPassword(password) => Ok(password),
            StoredCredential::GoogleOAuth(_) => {
                Err("expected an IMAP password but found an OAuth token credential".to_string())
            }
            StoredCredential::GoogleOAuthClientSecret { .. } => {
                Err("expected an IMAP password but found an OAuth client secret".to_string())
            }
        });
        let mut cache = self.cache.lock().unwrap();
        if cache.generation == generation {
            cache.available = Some(true);
            cache.last_failure = None;
            if let Ok(password) = &decoded {
                cache.password = Some(password.clone());
            }
        }
        decoded
    }

    fn keychain_get(&self) -> Result<String, KeychainGetError> {
        #[cfg(test)]
        if let Some(fake) = &self.fake_keychain {
            return fake.get();
        }
        let other = |message: String| KeychainGetError {
            missing: false,
            message,
        };
        self.entry()
            .map_err(other)?
            .get_password()
            .map_err(|error| KeychainGetError {
                missing: matches!(error, keyring::Error::NoEntry),
                message: display(error),
            })
    }

    /// Why the last keychain read failed, if it did and nothing has changed
    /// the credential since.
    pub fn read_failure(&self) -> Option<KeychainReadFailure> {
        self.cache.lock().unwrap().last_failure.clone()
    }

    /// Whether `failure` still describes the credential: no save, disconnect,
    /// or invalidation has happened since that read started.
    pub fn read_failure_is_current(&self, failure: &KeychainReadFailure) -> bool {
        let cache = self.cache.lock().unwrap();
        cache.generation == failure.generation && cache.last_failure.as_ref() == Some(failure)
    }

    fn keychain_set(&self, value: &str) -> Result<(), String> {
        #[cfg(test)]
        if let Some(fake) = &self.fake_keychain {
            return fake.set(value);
        }
        self.entry()?.set_password(value).map_err(display)
    }

    fn keychain_delete(&self) -> Result<(), String> {
        #[cfg(test)]
        if let Some(fake) = &self.fake_keychain {
            return fake.delete();
        }
        match self.entry()?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(error) => Err(error.to_string()),
        }
    }

    fn entry(&self) -> Result<Entry, String> {
        Entry::new(&self.service, &self.key()).map_err(display)
    }
}

/// An in-memory stand-in for one keychain entry, so the IMAP credential cache
/// tests can count keychain reads without touching the real keychain.
#[cfg(test)]
pub(crate) mod tests_support {
    use std::sync::{
        atomic::{AtomicUsize, Ordering},
        Mutex,
    };

    #[derive(Default)]
    pub struct FakeImapKeychain {
        value: Mutex<Option<String>>,
        failure: Mutex<Option<String>>,
        pub reads: AtomicUsize,
    }

    impl FakeImapKeychain {
        pub(super) fn get(&self) -> Result<String, super::KeychainGetError> {
            self.reads.fetch_add(1, Ordering::SeqCst);
            if let Some(message) = self.failure.lock().unwrap().clone() {
                return Err(super::KeychainGetError {
                    missing: false,
                    message,
                });
            }
            self.value
                .lock()
                .unwrap()
                .clone()
                .ok_or_else(|| super::KeychainGetError {
                    missing: true,
                    message: "No matching entry found in secure storage".to_string(),
                })
        }

        /// Makes reads fail like a locked keychain (not a missing entry) until
        /// cleared with `None`.
        pub fn fail_reads_with(&self, message: Option<&str>) {
            *self.failure.lock().unwrap() = message.map(str::to_string);
        }

        pub fn set(&self, value: &str) -> Result<(), String> {
            *self.value.lock().unwrap() = Some(value.to_string());
            Ok(())
        }

        pub fn delete(&self) -> Result<(), String> {
            *self.value.lock().unwrap() = None;
            Ok(())
        }

        pub fn reads(&self) -> usize {
            self.reads.load(Ordering::SeqCst)
        }
    }
}

#[cfg(test)]
mod imap_credential_cache_tests {
    use super::tests_support::FakeImapKeychain;
    use super::*;
    use crate::credentials::ImapPassword;
    use crate::provider::imap::{ConnectionConfig, SecurityMode};
    use crate::provider::ProviderError;

    fn password(imap: &str) -> ImapPassword {
        ImapPassword {
            imap: imap.into(),
            smtp: None,
        }
    }

    fn fake_credential(key: &str) -> (ImapCredential, Arc<FakeImapKeychain>) {
        let fake = Arc::new(FakeImapKeychain::default());
        let mut credential = ImapCredential::for_account(key);
        credential.fake_keychain = Some(fake.clone());
        (credential, fake)
    }

    /// A credential whose keychain already holds `imap`, with a cold cache.
    fn stored(key: &str, imap: &str) -> (ImapCredential, Arc<FakeImapKeychain>) {
        let (credential, fake) = fake_credential(key);
        credential.save(&password(imap)).unwrap();
        credential.invalidate();
        (credential, fake)
    }

    fn config() -> ConnectionConfig {
        ConnectionConfig {
            host: "mail.example.com".into(),
            port: 993,
            tls_mode: SecurityMode::ImplicitTls.tls_mode(),
            pinned_fingerprint: None,
        }
    }

    #[test]
    fn a_missing_entry_and_a_keychain_error_are_told_apart() {
        let (credential, fake) = fake_credential("kind@example.com");
        assert!(!credential.available());
        let failure = credential.read_failure().unwrap();
        assert!(failure.missing);
        assert!(credential.read_failure_is_current(&failure));

        fake.fail_reads_with(Some("keychain is locked"));
        credential.invalidate();
        assert!(!credential.read_failure_is_current(&failure));
        assert!(!credential.available());
        let failure = credential.read_failure().unwrap();
        assert!(!failure.missing);
        assert!(failure.message.contains("keychain is locked"));

        // A save (for example Reconnect) makes the earlier failure stale.
        fake.fail_reads_with(None);
        credential.save(&password("fresh")).unwrap();
        assert!(!credential.read_failure_is_current(&failure));
        assert_eq!(credential.read_failure(), None);
    }

    #[test]
    fn load_and_available_read_the_keychain_once() {
        let (credential, fake) = stored("cache@example.com", "first");
        assert_eq!(credential.load().unwrap().imap, "first");
        assert!(credential.available());
        assert_eq!(credential.load().unwrap().imap, "first");
        assert!(credential.available());
        assert_eq!(fake.reads(), 1);
    }

    #[test]
    fn clones_share_the_cache() {
        let (credential, fake) = stored("clone@example.com", "shared");
        let clone = credential.clone();
        assert_eq!(credential.load().unwrap().imap, "shared");
        assert_eq!(clone.load().unwrap().imap, "shared");
        assert!(clone.available());
        assert_eq!(fake.reads(), 1);
        clone.invalidate();
        assert_eq!(credential.load().unwrap().imap, "shared");
        assert_eq!(fake.reads(), 2);
    }

    #[test]
    fn a_cold_availability_check_also_loads_the_password() {
        let (credential, fake) = fake_credential("only-available@example.com");
        credential.save(&password("pw")).unwrap();
        credential.invalidate();
        assert!(credential.available());
        // The read that answered availability also loaded the password.
        assert_eq!(credential.load().unwrap().imap, "pw");
        assert_eq!(fake.reads(), 1);
    }

    #[test]
    fn save_fills_the_cache_without_reading_the_keychain() {
        let (credential, fake) = fake_credential("save@example.com");
        assert!(!credential.available());
        credential.save(&password("saved")).unwrap();
        assert!(credential.available());
        assert_eq!(credential.load().unwrap().imap, "saved");
        // Only the initial cold availability check read the keychain.
        assert_eq!(fake.reads(), 1);
    }

    #[test]
    fn save_replaces_a_cached_password() {
        let (credential, _fake) = stored("replace@example.com", "old");
        assert_eq!(credential.load().unwrap().imap, "old");
        credential.clone().save(&password("new")).unwrap();
        assert_eq!(credential.load().unwrap().imap, "new");
    }

    #[test]
    fn disconnect_clears_the_password_and_reports_unavailable() {
        let (credential, fake) = stored("gone@example.com", "pw");
        assert!(credential.load().is_ok());
        credential.disconnect().unwrap();
        let reads = fake.reads();
        assert!(!credential.available());
        assert!(credential.load().is_err());
        // Unavailable was remembered by disconnect; only the failed load read.
        assert_eq!(fake.reads(), reads + 1);
    }

    #[test]
    fn invalidate_forces_a_reread_that_sees_a_replaced_password() {
        let (credential, fake) = stored("replaced@example.com", "old");
        assert_eq!(credential.load().unwrap().imap, "old");
        // Another handle (e.g. a settings command) replaces the password.
        let value = StoredCredential::ImapPassword(password("new"))
            .encode()
            .unwrap();
        fake.set(&value).unwrap();
        assert_eq!(credential.load().unwrap().imap, "old");
        credential.invalidate();
        assert_eq!(credential.load().unwrap().imap, "new");
    }

    #[test]
    fn a_failed_read_is_not_cached() {
        let (credential, fake) = fake_credential("late@example.com");
        assert!(!credential.available());
        assert!(credential.load().is_err());
        let value = StoredCredential::ImapPassword(password("arrived"))
            .encode()
            .unwrap();
        fake.set(&value).unwrap();
        assert!(credential.available());
        assert_eq!(credential.load().unwrap().imap, "arrived");
    }

    #[tokio::test]
    async fn prime_fills_the_cache_on_a_blocking_thread_once() {
        let (credential, fake) = stored("prime@example.com", "pw");
        let auth = AccountAuth::Imap(credential.clone());
        auth.prime().await;
        auth.prime().await;
        assert_eq!(fake.reads(), 1);
        assert!(credential.available());
        assert_eq!(credential.load().unwrap().imap, "pw");
        assert_eq!(fake.reads(), 1);
        credential.invalidate();
        auth.prime().await;
        assert_eq!(fake.reads(), 2);
    }

    #[tokio::test]
    async fn a_server_auth_rejection_invalidates_but_transient_errors_do_not() {
        let (credential, fake) = stored("reject@example.com", "pw");
        let manager = credential.connection_manager(config());
        assert!(credential.load().is_ok());

        manager.note_error(&ProviderError::TransientTransport("reset".into()));
        manager.note_error(&ProviderError::CertificateChanged("pin".into()));
        manager.note_error(&ProviderError::Other("boom".into()));
        assert!(credential.load().is_ok());
        assert_eq!(fake.reads(), 1);

        manager.note_error(&ProviderError::ReauthenticationRequired("bad".into()));
        assert!(credential.load().is_ok());
        assert_eq!(fake.reads(), 2);

        // The hook belongs to the account's shared manager, so a manager
        // derived later (new settings) reaches it too.
        let again = credential.clone().connection_manager(ConnectionConfig {
            host: "other.example.com".into(),
            ..config()
        });
        again.note_error(&ProviderError::ReauthenticationRequired("bad".into()));
        assert!(credential.load().is_ok());
        assert_eq!(fake.reads(), 3);
    }

    fn database_with_settings(account: &str) -> Arc<crate::db::Database> {
        let database = Arc::new(crate::db::Database::open_memory());
        database
            .adopt_mail_account(account, MailProviderKind::Imap)
            .unwrap();
        database
            .save_imap_account_settings(account, &crate::test_util::fixtures::imap_settings())
            .unwrap();
        database
    }

    #[test]
    fn build_imap_provider_uses_the_passed_credentials_cache() {
        let account = "build@example.com";
        let database = database_with_settings(account);
        let (credential, fake) = stored(account, "pw");
        assert!(build_imap_provider(&database, &credential).is_ok());
        assert!(build_imap_provider(&database, &credential.clone()).is_ok());
        assert_eq!(fake.reads(), 1);
        credential.invalidate();
        assert!(build_imap_provider(&database, &credential).is_ok());
        assert_eq!(fake.reads(), 2);
    }

    #[test]
    fn build_imap_provider_maps_a_missing_password_to_a_transient_error() {
        let account = "missing@example.com";
        let database = database_with_settings(account);
        let (credential, _fake) = fake_credential(account);
        assert!(matches!(
            build_imap_provider(&database, &credential),
            Err(ProviderError::TransientTransport(_))
        ));
    }
}

#[cfg(test)]
mod imap_connection_pool_tests {
    use super::*;
    use crate::provider::imap::{
        ConnectionConfig, ConnectionRole, ImapConnectionManager, SecurityMode,
    };

    #[tokio::test]
    async fn credential_clones_share_connection_slots_across_provider_instances_and_settings_changes(
    ) {
        let auth = ImapCredential::for_account("pool@example.com");
        let cloned = auth.clone();
        let config = ConnectionConfig {
            host: "mail.example.com".into(),
            port: 993,
            tls_mode: SecurityMode::ImplicitTls.tls_mode(),
            pinned_fingerprint: None,
        };
        let idle_manager = auth.connection_manager(config.clone());
        let command_manager = cloned.connection_manager(ConnectionConfig {
            host: "updated.example.com".into(),
            ..config
        });
        let idle = idle_manager.reserve(ConnectionRole::Idle).await;
        let command = command_manager.reserve(ConnectionRole::Command).await;
        assert_eq!(idle_manager.available_slots(), 0);
        assert_eq!(command_manager.available_slots(), 0);
        assert!(tokio::time::timeout(
            std::time::Duration::from_millis(10),
            command_manager.reserve(ConnectionRole::Idle)
        )
        .await
        .is_err());
        drop(idle);
        assert_eq!(command_manager.available_slots(), 1);
        drop(command);
        assert_eq!(
            command_manager.available_slots(),
            ImapConnectionManager::MAX_CONNECTIONS
        );
    }
}
