use crate::clock::unix_seconds;
use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;

use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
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

use crate::{
    credentials::StoredCredential,
    error_text::display,
    keychain::{self, KeychainDomain},
    models::MailProviderKind,
    provider::imap::ImapAuthMethod,
};

const GOOGLE_AUTH_URL: &str = "https://accounts.google.com/o/oauth2/v2/auth";
const GOOGLE_TOKEN_URL: &str = "https://oauth2.googleapis.com/token";
const GOOGLE_REVOKE_URL: &str = "https://oauth2.googleapis.com/revoke";
const GMAIL_PROFILE_URL: &str = "https://gmail.googleapis.com/gmail/v1/users/me/profile";
const GOOGLE_USERINFO_URL: &str = "https://openidconnect.googleapis.com/v1/userinfo";
// gmail.modify also authorizes label management; no separate labels scope is needed.
const GMAIL_SCOPES: &str = "openid email https://www.googleapis.com/auth/gmail.modify";
const GOOGLE_CALENDAR_SCOPES: &str = "openid email https://www.googleapis.com/auth/calendar.readonly https://www.googleapis.com/auth/calendar.events";
/// Outlook.com / Microsoft 365 resource scopes (never mixed with Microsoft
/// Graph scopes, which are a different resource).
const MICROSOFT_SCOPES: &str = "openid email profile offline_access https://outlook.office.com/IMAP.AccessAsUser.All https://outlook.office.com/SMTP.Send";
/// Microsoft Graph calendar scopes, authorized separately from the
/// Outlook IMAP/SMTP mail scopes above so a calendar grant never widens
/// a mail grant (or vice versa).
const MICROSOFT_CALENDAR_SCOPES: &str =
    "openid email profile offline_access https://graph.microsoft.com/Calendars.ReadWrite";
const DEFAULT_MICROSOFT_TENANT: &str = "common";
/// Token-endpoint error codes that mean the grant itself is dead and only
/// interactive re-authentication (or an OAuth client fix) recovers it.
/// Anything else (network, 5xx, throttling) is transient.
const PERMANENT_TOKEN_ERRORS: &[&str] = &[
    "invalid_grant",
    "invalid_client",
    "unauthorized_client",
    "interaction_required",
    "consent_required",
    "login_required",
];
/// Bounds on untrusted token-endpoint data, so a hostile or broken endpoint
/// cannot make the app buffer unbounded input.
const MAX_TOKEN_RESPONSE_BYTES: usize = 64 * 1024;
const MAX_ID_TOKEN_BYTES: usize = 16 * 1024;
/// How far past `exp` an id_token is still accepted, absorbing client clock
/// skew against Entra's.
const ID_TOKEN_CLOCK_SKEW_SECS: u64 = 300;
const OAUTH_CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const OAUTH_REQUEST_TIMEOUT: Duration = Duration::from_secs(45);

/// Keychain keys used before an account's real address is known.
/// `LEGACY_KEY` names a pre-upgrade install's one connected account, still
/// stored under the fixed key used before multi-account support existed.
/// `PENDING_KEY` names an in-progress "add account" flow. Both are replaced
/// by the real address the moment it's learned, via `OAuthCredential::rekey_to`.
pub const LEGACY_KEY: &str = "default";
const PENDING_KEY: &str = "pending";

/// Whether `key` is a placeholder for an account whose address isn't known yet.
pub fn is_placeholder_key(key: &str) -> bool {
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
    /// `None` where the service offers no revocation endpoint (Microsoft
    /// Entra): revoking is then a no-op and only the local copy is deleted.
    pub revoke_url: Option<String>,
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
    Microsoft,
}

impl OAuthProvider {
    /// How this service is named in user-facing errors.
    fn label(self) -> &'static str {
        match self {
            Self::Google => "Google",
            Self::Microsoft => "Microsoft",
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
            Self::Microsoft => {
                "Microsoft OAuth is not configured. Set THREESTRANDS_MICROSOFT_CLIENT_ID or import an Entra OAuth client."
                    .into()
            }
        }
    }

    fn mail_endpoints(self) -> OAuthEndpoints {
        match self {
            Self::Google => OAuthEndpoints {
                auth_url: GOOGLE_AUTH_URL.to_string(),
                token_url: GOOGLE_TOKEN_URL.to_string(),
                revoke_url: Some(GOOGLE_REVOKE_URL.to_string()),
                scopes: GMAIL_SCOPES.to_string(),
                profile_url: GMAIL_PROFILE_URL.to_string(),
            },
            // Only reachable through tenant-aware construction; `"common"`
            // is the standing default tenant.
            Self::Microsoft => {
                microsoft_mail_endpoints(DEFAULT_MICROSOFT_TENANT).expect("static tenant")
            }
        }
    }

    /// Mail endpoints for this service, building the tenant-scoped Entra
    /// URLs for Microsoft from a validated tenant (`None` means the
    /// standing default). A tenant that fails validation is refused so a
    /// crafted tenant can never redirect endpoints off
    /// `login.microsoftonline.com`.
    fn mail_endpoints_for_tenant(self, tenant_id: Option<&str>) -> Result<OAuthEndpoints, String> {
        match self {
            Self::Google => Ok(self.mail_endpoints()),
            Self::Microsoft => {
                let tenant =
                    validate_microsoft_tenant_id(tenant_id.unwrap_or(DEFAULT_MICROSOFT_TENANT))?;
                microsoft_mail_endpoints(&tenant)
            }
        }
    }

    fn calendar_endpoints(self) -> OAuthEndpoints {
        match self {
            Self::Google => OAuthEndpoints {
                auth_url: GOOGLE_AUTH_URL.to_string(),
                token_url: GOOGLE_TOKEN_URL.to_string(),
                revoke_url: Some(GOOGLE_REVOKE_URL.to_string()),
                scopes: GOOGLE_CALENDAR_SCOPES.to_string(),
                profile_url: GOOGLE_USERINFO_URL.to_string(),
            },
            // Only reachable through tenant-aware construction; `"common"`
            // is the standing default tenant.
            Self::Microsoft => {
                microsoft_calendar_endpoints(DEFAULT_MICROSOFT_TENANT).expect("static tenant")
            }
        }
    }

    /// Calendar endpoints for this service, building the tenant-scoped
    /// Entra URLs for Microsoft from a validated tenant (`None` means the
    /// standing default). A tenant that fails validation is refused so a
    /// crafted tenant can never redirect endpoints off
    /// `login.microsoftonline.com`.
    fn calendar_endpoints_for_tenant(
        self,
        tenant_id: Option<&str>,
    ) -> Result<OAuthEndpoints, String> {
        match self {
            Self::Google => Ok(self.calendar_endpoints()),
            Self::Microsoft => {
                let tenant =
                    validate_microsoft_tenant_id(tenant_id.unwrap_or(DEFAULT_MICROSOFT_TENANT))?;
                microsoft_calendar_endpoints(&tenant)
            }
        }
    }

    /// Authorization-URL parameters beyond the standard PKCE request.
    /// Google only issues a refresh token for `access_type=offline`, and
    /// only re-issues one on reconnect when `prompt=consent` forces it.
    /// Entra issues the refresh token for the `offline_access` scope and
    /// uses `prompt=select_account` so a reconnect can pick a different
    /// account than the browser's remembered one.
    fn extra_auth_params(self) -> &'static [(&'static str, &'static str)] {
        match self {
            Self::Google => &[("access_type", "offline"), ("prompt", "consent")],
            Self::Microsoft => &[("prompt", "select_account")],
        }
    }

    fn wrap(self, tokens: Tokens) -> StoredCredential {
        match self {
            Self::Google => StoredCredential::GoogleOAuth(tokens),
            Self::Microsoft => StoredCredential::MicrosoftOAuth(tokens),
        }
    }

    /// Unwraps a stored credential, which must have been written for this
    /// service: a token minted by one identity service is never presented
    /// to another, and a non-OAuth credential (e.g. an IMAP password) is
    /// never presented to an OAuth provider.
    fn unwrap(self, credential: StoredCredential) -> Result<Tokens, String> {
        match (self, credential) {
            (Self::Google, StoredCredential::GoogleOAuth(tokens)) => Ok(tokens),
            (Self::Microsoft, StoredCredential::MicrosoftOAuth(tokens)) => Ok(tokens),
            (Self::Google, StoredCredential::MicrosoftOAuth(_)) => Err(format!(
                "{} expected an OAuth token but found a Microsoft OAuth token credential",
                self.label()
            )),
            (Self::Microsoft, StoredCredential::GoogleOAuth(_)) => Err(format!(
                "{} expected an OAuth token but found a Google OAuth token credential",
                self.label()
            )),
            (_, StoredCredential::ImapPassword(_)) => Err(format!(
                "{} expected an OAuth token but found an IMAP password credential",
                self.label()
            )),
            (_, StoredCredential::GoogleOAuthClientSecret { .. }) => Err(format!(
                "{} expected an OAuth token but found an OAuth client secret",
                self.label()
            )),
        }
    }
}

/// Entra v2.0 endpoints for one tenant. The tenant is validated before it
/// reaches a URL, so the result always stays on
/// `https://login.microsoftonline.com/{tenant}/oauth2/v2.0/...`. There is
/// no revocation endpoint and no profile endpoint: the account's address
/// comes from the id_token in the token response instead.
fn microsoft_mail_endpoints(tenant_id: &str) -> Result<OAuthEndpoints, String> {
    let tenant = validate_microsoft_tenant_id(tenant_id)?;
    Ok(OAuthEndpoints {
        auth_url: format!("https://login.microsoftonline.com/{tenant}/oauth2/v2.0/authorize"),
        token_url: format!("https://login.microsoftonline.com/{tenant}/oauth2/v2.0/token"),
        revoke_url: None,
        scopes: MICROSOFT_SCOPES.to_string(),
        profile_url: String::new(),
    })
}

/// Entra v2.0 endpoints for the Microsoft Graph calendar flow of one
/// tenant: same authorize/token URLs as mail, but the Graph calendar
/// scopes and no revocation or profile endpoint (the account address
/// still comes from the id_token).
fn microsoft_calendar_endpoints(tenant_id: &str) -> Result<OAuthEndpoints, String> {
    let tenant = validate_microsoft_tenant_id(tenant_id)?;
    Ok(OAuthEndpoints {
        auth_url: format!("https://login.microsoftonline.com/{tenant}/oauth2/v2.0/authorize"),
        token_url: format!("https://login.microsoftonline.com/{tenant}/oauth2/v2.0/token"),
        revoke_url: None,
        scopes: MICROSOFT_CALENDAR_SCOPES.to_string(),
        profile_url: String::new(),
    })
}

/// Validates (and trims) an Entra tenant ID: a well-known name (`common`,
/// `consumers`, `organizations`), a tenant GUID, or a tenant domain.
/// The allowlist — ASCII alphanumerics, `.`, `-`, bounded length, no
/// leading/trailing `.`/`-`, no `..` — rejects path separators, query and
/// fragment delimiters, percent-encodings, whitespace, and controls, so a
/// tenant can never inject path, query, fragment, or host segments into
/// the endpoint URLs built from it.
pub fn validate_microsoft_tenant_id(tenant_id: &str) -> Result<String, String> {
    let tenant = tenant_id.trim();
    if tenant.is_empty() || tenant.chars().count() > 253 {
        return Err("Invalid Microsoft tenant ID: must be 1-253 characters".to_string());
    }
    if !tenant
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-')
    {
        return Err(
            "Invalid Microsoft tenant ID: only letters, digits, dots, and hyphens are allowed"
                .to_string(),
        );
    }
    if tenant.starts_with(['.', '-']) || tenant.ends_with(['.', '-']) || tenant.contains("..") {
        return Err(
            "Invalid Microsoft tenant ID: must not start or end with a dot or hyphen, or contain consecutive dots"
                .to_string(),
        );
    }
    Ok(tenant.to_string())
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
    keychain::set(KeychainDomain::OAuthClient, client_id, &value)
}

fn load_oauth_client_secret(client_id: &str) -> Result<Option<String>, String> {
    let Some(raw) = keychain::get(KeychainDomain::OAuthClient, client_id)? else {
        return Ok(None);
    };
    match StoredCredential::decode(&raw)? {
        StoredCredential::GoogleOAuthClientSecret { client_secret } => Ok(Some(client_secret)),
        _ => Err(format!(
            "Keychain entry for OAuth client `{client_id}` has an unexpected credential type"
        )),
    }
}

fn delete_oauth_client_secret(client_id: &str) -> Result<(), String> {
    keychain::delete(KeychainDomain::OAuthClient, client_id)
}

/// Returns `true` for consumer Gmail addresses (`@gmail.com` / `@googlemail.com`),
/// which cannot sign in through an organization's Internal Google Workspace OAuth client.
pub fn is_public_gmail_address(email: &str) -> bool {
    let trimmed = email.trim();
    let Some((local, domain)) = trimmed.split_once('@') else {
        return false;
    };
    !local.is_empty()
        && !domain.contains('@')
        && (domain.eq_ignore_ascii_case("gmail.com")
            || domain.eq_ignore_ascii_case("googlemail.com"))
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
    delete_oauth_keychain_entry(KeychainDomain::Mail, email, client_id)
}

pub fn delete_calendar_oauth_keychain_entry(
    email: &str,
    client_id: Option<&str>,
) -> Result<(), String> {
    delete_oauth_keychain_entry(KeychainDomain::Calendar, email, client_id)
}

fn delete_oauth_keychain_entry(
    domain: KeychainDomain,
    email: &str,
    client_id: Option<&str>,
) -> Result<(), String> {
    let account = scoped_keychain_account(email, client_id);
    keychain::delete(domain, &account)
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
    /// Entra tenant for a Microsoft app (`None` for Google). Validated at
    /// construction, so endpoints derived from it cannot be injected.
    tenant_id: Option<String>,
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
            tenant_id: None,
        })
    }

    /// A Microsoft Entra public client (PKCE, no secret) for one tenant.
    pub fn microsoft_with_credentials(client_id: String, tenant_id: &str) -> Result<Self, String> {
        let tenant_id = validate_microsoft_tenant_id(tenant_id)?;
        Ok(Self {
            provider: OAuthProvider::Microsoft,
            client: build_http_client(OAUTH_CONNECT_TIMEOUT, OAUTH_REQUEST_TIMEOUT)?,
            client_id,
            client_secret: None,
            tenant_id: Some(tenant_id),
        })
    }

    /// The bundled default Microsoft app: a compile-time
    /// `THREESTRANDS_MICROSOFT_CLIENT_ID`, overridden at runtime by the
    /// environment, with tenant from `THREESTRANDS_MICROSOFT_TENANT_ID`
    /// (default `"common"`). An invalid tenant leaves Microsoft
    /// unconfigured rather than building injectable endpoints.
    fn bundled_microsoft_from_environment() -> Option<Self> {
        let client_id = std::env::var("THREESTRANDS_MICROSOFT_CLIENT_ID")
            .ok()
            .or_else(|| option_env!("THREESTRANDS_MICROSOFT_CLIENT_ID").map(str::to_string))
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty())?;
        let tenant_id = std::env::var("THREESTRANDS_MICROSOFT_TENANT_ID")
            .ok()
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty())
            .unwrap_or_else(|| DEFAULT_MICROSOFT_TENANT.to_string());
        match Self::microsoft_with_credentials(client_id, &tenant_id) {
            Ok(app) => Some(app),
            Err(error) => {
                log::warn!(
                    target: "threestrands",
                    "Microsoft OAuth is not configured: {error}"
                );
                None
            }
        }
    }

    /// A Microsoft app for tests, against the real Entra endpoints for the
    /// `"common"` tenant; tests override endpoint URLs per credential.
    #[cfg(any(test, feature = "test-support"))]
    pub fn microsoft_for_test(client_id: &str) -> Self {
        Self {
            provider: OAuthProvider::Microsoft,
            client: build_http_client(OAUTH_CONNECT_TIMEOUT, OAUTH_REQUEST_TIMEOUT).unwrap(),
            client_id: client_id.to_string(),
            client_secret: None,
            tenant_id: Some(DEFAULT_MICROSOFT_TENANT.to_string()),
        }
    }

    /// This app's mail endpoints. The tenant was validated when the app was
    /// constructed, so this cannot fail for a constructed app.
    fn mail_endpoints(&self) -> Result<OAuthEndpoints, String> {
        self.provider
            .mail_endpoints_for_tenant(self.tenant_id.as_deref())
    }

    /// This app's calendar endpoints. The tenant was validated when the
    /// app was constructed, so this cannot fail for a constructed app.
    fn calendar_endpoints(&self) -> Result<OAuthEndpoints, String> {
        self.provider
            .calendar_endpoints_for_tenant(self.tenant_id.as_deref())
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
            KeychainDomain::Mail,
            // The tenant was validated when this app was constructed.
            self.mail_endpoints().expect("validated tenant"),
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
            KeychainDomain::Calendar,
            // The tenant was validated when this app was constructed.
            self.calendar_endpoints().expect("validated tenant"),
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
            KeychainDomain::Calendar,
            // The tenant was validated when this app was constructed.
            self.calendar_endpoints().expect("validated tenant"),
            scoped_client_id.map(str::to_owned),
        )
    }

    fn keyed_for(
        &self,
        key: &str,
        domain: KeychainDomain,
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
            client_id: self.client_id.clone(),
            domain,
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

/// Dynamic catalog of OAuth apps available on this device:
/// - `bundled_calendar`: optional Calendar-only public OAuth client (Option B)
/// - `env_override`: optional runtime-only `THREESTRANDS_GOOGLE_CLIENT_ID`/`SECRET`
/// - `imported`: device-local Google Workspace Desktop OAuth clients
/// - `bundled_microsoft`: optional built-in Microsoft Entra public client
/// - `microsoft_imported`: device-local org-supplied Entra public clients
#[derive(Clone, Default)]
pub struct AuthConfig {
    bundled_calendar: Option<OAuthApp>,
    env_override: Option<OAuthApp>,
    imported: Arc<RwLock<HashMap<String, OAuthApp>>>,
    bundled_microsoft: Option<OAuthApp>,
    microsoft_imported: Arc<RwLock<HashMap<String, OAuthApp>>>,
}

impl AuthConfig {
    pub fn from_environment() -> Self {
        Self {
            bundled_calendar: OAuthApp::bundled_calendar_from_environment(),
            env_override: OAuthApp::runtime_env_override(),
            imported: Arc::new(RwLock::new(HashMap::new())),
            bundled_microsoft: OAuthApp::bundled_microsoft_from_environment(),
            microsoft_imported: Arc::new(RwLock::new(HashMap::new())),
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
        match database.list_microsoft_oauth_clients() {
            Ok(records) => {
                let mut map = config.microsoft_imported.write().unwrap();
                for record in records {
                    match OAuthApp::microsoft_with_credentials(
                        record.client_id.clone(),
                        &record.tenant_id,
                    ) {
                        Ok(app) => {
                            map.insert(record.client_id, app);
                        }
                        Err(error) => {
                            log::warn!(
                                target: "threestrands",
                                "could not initialize Microsoft OAuth client {}: {error}",
                                record.client_id
                            );
                        }
                    }
                }
            }
            Err(error) => {
                log::warn!(
                    target: "threestrands",
                    "could not load Microsoft OAuth client catalog: {error}"
                );
            }
        }
        config
    }

    /// A config with a Google app whose credentials only ever reach test
    /// stand-ins.
    #[cfg(any(test, feature = "test-support"))]
    pub fn google_for_test() -> Self {
        let app = OAuthApp {
            provider: OAuthProvider::Google,
            client: build_http_client(OAUTH_CONNECT_TIMEOUT, OAUTH_REQUEST_TIMEOUT).unwrap(),
            client_id: "test-client-id".into(),
            client_secret: Some("test-client-secret".into()),
            tenant_id: None,
        };
        Self {
            bundled_calendar: Some(app.clone()),
            env_override: Some(app),
            imported: Arc::new(RwLock::new(HashMap::new())),
            bundled_microsoft: None,
            microsoft_imported: Arc::new(RwLock::new(HashMap::new())),
        }
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn with_clients_for_test(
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
            bundled_microsoft: None,
            microsoft_imported: Arc::new(RwLock::new(HashMap::new())),
        }
    }

    /// A config with a bundled Microsoft app whose credentials only ever
    /// reach test stand-ins.
    #[cfg(any(test, feature = "test-support"))]
    pub fn microsoft_for_test() -> Self {
        Self {
            bundled_calendar: None,
            env_override: None,
            imported: Arc::new(RwLock::new(HashMap::new())),
            bundled_microsoft: Some(OAuthApp::microsoft_for_test("test-microsoft-client-id")),
            microsoft_imported: Arc::new(RwLock::new(HashMap::new())),
        }
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn with_microsoft_clients_for_test(
        bundled_microsoft: Option<OAuthApp>,
        microsoft_imported_apps: Vec<OAuthApp>,
    ) -> Self {
        let map = microsoft_imported_apps
            .into_iter()
            .map(|app| (app.client_id.clone(), app))
            .collect();
        Self {
            bundled_calendar: None,
            env_override: None,
            imported: Arc::new(RwLock::new(HashMap::new())),
            bundled_microsoft,
            microsoft_imported: Arc::new(RwLock::new(map)),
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

    #[cfg(any(test, feature = "test-support"))]
    pub fn register_imported_client_in_memory_for_test(
        &self,
        client_id: String,
        client_secret: String,
    ) -> Result<(), String> {
        let app = OAuthApp::google_with_credentials(client_id.clone(), client_secret)?;
        self.imported.write().unwrap().insert(client_id, app);
        Ok(())
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn remove_imported_client_in_memory_for_test(&self, client_id: &str) {
        self.imported.write().unwrap().remove(client_id);
    }

    pub fn remove_imported_client(&self, client_id: &str) -> Result<(), String> {
        delete_oauth_client_secret(client_id)?;
        self.imported.write().unwrap().remove(client_id);
        Ok(())
    }

    /// Registers an org-supplied Entra public client in the in-memory
    /// catalog. Persisting its `microsoft_oauth_clients` row is the
    /// caller's job (the database validates client and tenant IDs);
    /// registration validates the tenant again before any endpoint is
    /// built from it. Public clients have no secret to store.
    pub fn register_microsoft_client(
        &self,
        client_id: String,
        tenant_id: &str,
    ) -> Result<(), String> {
        let app = OAuthApp::microsoft_with_credentials(client_id.clone(), tenant_id)?;
        self.microsoft_imported
            .write()
            .unwrap()
            .insert(client_id, app);
        Ok(())
    }

    pub fn remove_microsoft_client(&self, client_id: &str) -> Result<(), String> {
        self.microsoft_imported.write().unwrap().remove(client_id);
        Ok(())
    }

    pub fn imported_client_secret_from_keychain(
        &self,
        client_id: &str,
    ) -> Result<Option<String>, String> {
        load_oauth_client_secret(client_id)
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

    /// Whether the built-in default Microsoft Entra client is configured
    /// (compile-time or `THREESTRANDS_MICROSOFT_CLIENT_ID` env), as opposed
    /// to only org-imported clients.
    pub fn has_bundled_microsoft(&self) -> bool {
        self.bundled_microsoft.is_some()
    }

    /// Returns `true` when `client_id` matches the built-in Calendar OAuth client
    /// or the runtime environment override (as opposed to an imported organization client).
    pub fn is_default_calendar_client_id(&self, client_id: &str) -> bool {
        self.bundled_calendar
            .as_ref()
            .is_some_and(|app| app.client_id == client_id)
            || self
                .env_override
                .as_ref()
                .is_some_and(|app| app.client_id == client_id)
    }

    pub fn has_env_override(&self) -> bool {
        self.env_override.is_some()
    }

    pub fn has_gmail_oauth(&self) -> bool {
        self.env_override.is_some() || !self.imported.read().unwrap().is_empty()
    }

    pub fn has_google_calendar_oauth(&self) -> bool {
        self.bundled_calendar.is_some() || self.has_gmail_oauth()
    }

    pub fn has_microsoft_calendar_oauth(&self) -> bool {
        self.has_microsoft_oauth()
    }

    pub fn has_calendar_oauth(&self) -> bool {
        self.has_google_calendar_oauth() || self.has_microsoft_calendar_oauth()
    }

    /// Returns `true` when `client_id` matches the built-in Microsoft
    /// Entra client (as opposed to an imported organization client).
    pub fn is_default_microsoft_client_id(&self, client_id: &str) -> bool {
        self.bundled_microsoft
            .as_ref()
            .is_some_and(|app| app.client_id == client_id)
    }

    pub fn has_microsoft_oauth(&self) -> bool {
        self.bundled_microsoft.is_some() || !self.microsoft_imported.read().unwrap().is_empty()
    }

    /// Resolves the Microsoft OAuth app for an IMAP account: an imported
    /// org client by ID, else the bundled default when it matches (or when
    /// no client is bound). Never falls back to a Google app.
    pub fn microsoft_app_for(&self, client_id: Option<&str>) -> Result<OAuthApp, String> {
        match client_id {
            Some(id) => {
                if let Some(app) = self.microsoft_imported.read().unwrap().get(id).cloned() {
                    return Ok(app);
                }
                if let Some(app) = self
                    .bundled_microsoft
                    .as_ref()
                    .filter(|app| app.client_id == id)
                {
                    return Ok(app.clone());
                }
                Err(format!(
                    "Microsoft OAuth client `{id}` is not configured on this device. Re-import the Entra OAuth client or switch OAuth clients in Settings → Mail Accounts."
                ))
            }
            None => self.bundled_microsoft.clone().ok_or_else(|| {
                "Microsoft OAuth is not configured. Set THREESTRANDS_MICROSOFT_CLIENT_ID or import an Entra OAuth client."
                    .to_string()
            }),
        }
    }

    pub fn microsoft_mail_account_with_client(
        &self,
        email: &str,
        client_id: Option<&str>,
    ) -> Result<OAuthCredential, String> {
        let app = self.microsoft_app_for(client_id)?;
        Ok(app.keyed_for(
            email,
            KeychainDomain::Mail,
            app.mail_endpoints()?,
            client_id.map(str::to_owned),
        ))
    }

    pub fn pending_microsoft_mail_account_with_client(
        &self,
        client_id: Option<&str>,
    ) -> Result<OAuthCredential, String> {
        let app = self.microsoft_app_for(client_id)?;
        Ok(app.keyed_for(
            PENDING_KEY,
            KeychainDomain::Mail,
            app.mail_endpoints()?,
            client_id.map(str::to_owned),
        ))
    }

    /// Microsoft Graph calendar access is authorized and stored
    /// separately from Microsoft mail: its own scopes under the calendar
    /// keychain domain, so connecting one never widens the other. The
    /// credential wraps tokens as
    /// [`StoredCredential::MicrosoftOAuth`] through the app's provider.
    pub fn microsoft_calendar_account_with_client(
        &self,
        email: &str,
        client_id: Option<&str>,
    ) -> Result<OAuthCredential, String> {
        let app = self.microsoft_app_for(client_id)?;
        Ok(app.keyed_for(
            email,
            KeychainDomain::Calendar,
            app.calendar_endpoints()?,
            client_id.map(str::to_owned),
        ))
    }

    pub fn pending_microsoft_calendar_account_with_client(
        &self,
        client_id: Option<&str>,
    ) -> Result<OAuthCredential, String> {
        let app = self.microsoft_app_for(client_id)?;
        Ok(app.keyed_for(
            PENDING_KEY,
            KeychainDomain::Calendar,
            app.calendar_endpoints()?,
            client_id.map(str::to_owned),
        ))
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
                    "Google OAuth client `{id}` is not configured on this device. Re-import its Desktop OAuth JSON or switch OAuth clients in Settings → Calendar Accounts."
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

    /// The credential for an IMAP account stored under `key`, backed by a
    /// keychain password or by the Microsoft OAuth credential for
    /// `client_id`, per `auth_method`.
    pub fn imap_account_for(
        &self,
        key: &str,
        auth_method: ImapAuthMethod,
        client_id: Option<&str>,
    ) -> Result<AccountAuth, String> {
        Ok(match auth_method {
            ImapAuthMethod::Password => AccountAuth::Imap(ImapCredential::for_account(key)),
            ImapAuthMethod::MicrosoftOAuth => AccountAuth::Imap(ImapCredential::for_oauth(
                self.microsoft_mail_account_with_client(key, client_id)?,
            )),
        })
    }

    /// A fresh Microsoft OAuth credential for an in-progress "add IMAP
    /// account" flow, before the account address is known.
    pub fn pending_microsoft_imap_account_with_client(
        &self,
        client_id: Option<&str>,
    ) -> Result<AccountAuth, String> {
        Ok(AccountAuth::Imap(ImapCredential::for_oauth(
            self.pending_microsoft_mail_account_with_client(client_id)?,
        )))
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
    /// The OAuth app this credential was minted with; Microsoft id_tokens
    /// are checked against it (`aud`) and manual token requests send it.
    client_id: String,
    domain: KeychainDomain,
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
        let value = matches!(
            keychain::get(self.domain, &self.entry_key_for(&self.key())),
            Ok(Some(_))
        );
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
        let (tokens, learned_email) = self.run_pkce_flow(cancel).await?;
        // Microsoft Entra has no profile endpoint here: the address comes
        // from the validated id_token in the token response. Google's
        // comes from its profile endpoint.
        let email = match learned_email {
            Some(email) => email,
            None => {
                fetch_email(
                    &self.client,
                    self.provider,
                    &self.endpoints.profile_url,
                    &tokens.access_token,
                )
                .await?
            }
        };
        self.accept_identity(&email)?;
        self.save(&tokens)?;
        Ok(email)
    }

    /// Confirms this instance represents `email`, rekeying its keychain entry
    /// from a placeholder if this is the first time it's been identified.
    /// Errors if it already represents a different real address.
    pub fn accept_identity(&self, email: &str) -> Result<(), String> {
        let current = self.key();
        if current != LEGACY_KEY && current != PENDING_KEY {
            if !current.eq_ignore_ascii_case(email) {
                return Err(format!(
                    "Signed in as {email}, but this reconnects {current}. Choose {current} in the browser and try again."
                ));
            }
            return Ok(());
        }
        self.rekey_to(email)
    }

    /// Rekeys a credential whose current key differs from `email` only in
    /// ASCII case, keeping the catalogued casing in the keychain.
    pub fn rekey_case_variant(&self, email: &str) -> Result<(), String> {
        let current = self.key();
        if current != email && current.eq_ignore_ascii_case(email) {
            self.rekey_to(email)?;
        }
        Ok(())
    }

    /// Runs the browser flow and returns the tokens plus, for Microsoft,
    /// the address learned from the id_token (Google learns it from its
    /// profile endpoint in [`Self::authorize`] instead).
    async fn run_pkce_flow(
        &self,
        cancel: &CancellationToken,
    ) -> Result<(Tokens, Option<String>), String> {
        let ipv4 = TcpListener::bind(("127.0.0.1", 0)).await.map_err(display)?;
        let port = ipv4.local_addr().map_err(display)?.port();
        let mut listeners = vec![ipv4];
        let redirect_uri = match self.provider {
            OAuthProvider::Google => format!("http://127.0.0.1:{port}/oauth/callback"),
            OAuthProvider::Microsoft => {
                // Entra redirects to `localhost`, which may resolve to
                // IPv6 first; listen on both loopbacks at the same port
                // (the IPv6 bind is best-effort) and accept from either.
                if let Ok(ipv6) = TcpListener::bind(("::1", port)).await {
                    listeners.push(ipv6);
                }
                format!("http://localhost:{port}/oauth/callback")
            }
        };
        let redirect_uri = RedirectUrl::new(redirect_uri).map_err(display)?;
        let (authorization_url, state, pkce_verifier) = authorization_request(
            &self.oauth_client,
            self.provider,
            &self.endpoints.scopes,
            redirect_uri.clone(),
        );
        open::that(authorization_url.as_str()).map_err(display)?;

        let (mut stream, target) = self.accept_callback(&listeners, cancel).await?;
        let result = match callback_code(&target, &state, self.provider) {
            Ok(code) => {
                self.exchange_code_for_authorize(&code, pkce_verifier, redirect_uri)
                    .await
            }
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
        listeners: &[TcpListener],
        cancel: &CancellationToken,
    ) -> Result<(tokio::net::TcpStream, String), String> {
        let deadline = Instant::now() + Duration::from_secs(180);
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Err("OAuth callback timed out".to_string());
            }
            let (mut stream, _) = accept_one(listeners, cancel, remaining).await?;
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

    /// Code exchange for the interactive flow: Google through the oauth2
    /// crate, Microsoft through a raw bounded exchange that also validates
    /// the id_token and learns the account address from it.
    async fn exchange_code_for_authorize(
        &self,
        code: &str,
        verifier: PkceCodeVerifier,
        redirect_uri: RedirectUrl,
    ) -> Result<(Tokens, Option<String>), String> {
        match self.provider {
            OAuthProvider::Google => {
                let tokens = self.exchange_code(code, verifier, redirect_uri).await?;
                Ok((tokens, None))
            }
            OAuthProvider::Microsoft => {
                let (tokens, email) = self
                    .exchange_code_microsoft(code, &verifier, &redirect_uri)
                    .await?;
                Ok((tokens, Some(email)))
            }
        }
    }

    /// Microsoft code exchange against the raw token endpoint. Done by
    /// hand (not through the oauth2 client) because the account address is
    /// read from the `id_token`, which the oauth2 client's typed response
    /// discards as an unknown extra field.
    async fn exchange_code_microsoft(
        &self,
        code: &str,
        verifier: &PkceCodeVerifier,
        redirect_uri: &RedirectUrl,
    ) -> Result<(Tokens, String), String> {
        let params = [
            ("grant_type", "authorization_code"),
            ("code", code),
            ("redirect_uri", redirect_uri.as_str()),
            ("client_id", self.client_id.as_str()),
            ("code_verifier", verifier.secret().as_str()),
            ("scope", self.endpoints.scopes.as_str()),
        ];
        let value = self
            .post_microsoft_token_form(&params)
            .await
            .map_err(|error| error.to_string())?;
        let (tokens, id_token) = microsoft_tokens_from_value(&value)?;
        let id_token = id_token
            .ok_or_else(|| "Microsoft OAuth token response omitted id_token".to_string())?;
        let email = microsoft_email_from_id_token(&id_token, &self.client_id, unix_seconds())?;
        Ok((tokens, email))
    }

    /// Microsoft refresh against the raw token endpoint, with Entra error
    /// mapping: permanent grant errors require re-authentication, network
    /// and 5xx/throttling failures stay transient. A refresh id_token, when
    /// the endpoint sends one, must still pass audience/expiry validation.
    async fn refresh_microsoft(&self, refresh_token: &str) -> Result<Tokens, AccessTokenError> {
        let params = [
            ("grant_type", "refresh_token"),
            ("refresh_token", refresh_token),
            ("client_id", self.client_id.as_str()),
            ("scope", self.endpoints.scopes.as_str()),
        ];
        let value = self.post_microsoft_token_form(&params).await?;
        let (tokens, id_token) =
            microsoft_tokens_from_value(&value).map_err(AccessTokenError::Transient)?;
        if let Some(id_token) = id_token {
            validate_microsoft_id_token(&id_token, &self.client_id, unix_seconds()).map_err(
                |_| {
                    AccessTokenError::Transient(
                        "Microsoft OAuth refresh returned an invalid id_token".to_string(),
                    )
                },
            )?;
        }
        Ok(tokens)
    }

    /// POSTs a form to the Microsoft token endpoint and parses the JSON
    /// response, bounding how much of it is buffered. Error bodies surface
    /// only their OAuth `error` code, never token material.
    async fn post_microsoft_token_form(
        &self,
        params: &[(&str, &str)],
    ) -> Result<serde_json::Value, AccessTokenError> {
        // Build the owned body in a block so the (non-Send) serializer is
        // dropped before the request is awaited, never held across it.
        let body = {
            let mut serializer = url::form_urlencoded::Serializer::new(String::new());
            for (name, value) in params {
                serializer.append_pair(name, value);
            }
            serializer.finish()
        };
        let mut response = self
            .client
            .post(&self.endpoints.token_url)
            .header(
                reqwest::header::CONTENT_TYPE,
                "application/x-www-form-urlencoded",
            )
            .body(body)
            .send()
            .await
            .map_err(|error| {
                AccessTokenError::Transient(format!(
                    "Microsoft OAuth token request failed: {}",
                    display(error)
                ))
            })?;
        let status = response.status();
        let mut bytes = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(|error| {
            AccessTokenError::Transient(format!(
                "Microsoft OAuth token response could not be read: {}",
                display(error)
            ))
        })? {
            if bytes.len() + chunk.len() > MAX_TOKEN_RESPONSE_BYTES {
                return Err(AccessTokenError::Transient(
                    "Microsoft OAuth token response was too large".to_string(),
                ));
            }
            bytes.extend_from_slice(&chunk);
        }
        let value: serde_json::Value = serde_json::from_slice(&bytes).map_err(|_| {
            AccessTokenError::Transient(
                "Microsoft OAuth token endpoint returned a malformed response".to_string(),
            )
        })?;
        if !status.is_success() {
            let code = value
                .get("error")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            let message = format!("Microsoft OAuth returned error: {code}");
            return Err(if PERMANENT_TOKEN_ERRORS.contains(&code) {
                AccessTokenError::ReauthenticationRequired(message)
            } else {
                AccessTokenError::Transient(message)
            });
        }
        Ok(value)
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
        let refreshed = match self.provider {
            OAuthProvider::Google => {
                let refreshed = self
                    .oauth_client
                    .exchange_refresh_token(&RefreshToken::new(refresh_token.to_string()))
                    .request_async(&OAuthHttp(self.client.clone()))
                    .await
                    .map_err(|error| map_refresh_error(error, self.provider))?;
                tokens_from_response(&refreshed, self.provider)
                    .map_err(AccessTokenError::Transient)?
            }
            OAuthProvider::Microsoft => self.refresh_microsoft(refresh_token).await?,
        };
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
    pub fn in_memory_for_test(token_url: &str, tokens: Tokens) -> Self {
        let mut endpoints = OAuthProvider::Google.mail_endpoints();
        endpoints.token_url = token_url.to_string();
        let auth = OAuthApp {
            provider: OAuthProvider::Google,
            client: build_http_client(OAUTH_CONNECT_TIMEOUT, OAUTH_REQUEST_TIMEOUT).unwrap(),
            client_id: "test-client-id".into(),
            client_secret: Some("test-client-secret".into()),
            tenant_id: None,
        }
        .keyed_for("test@example.com", KeychainDomain::Mail, endpoints, None);
        *auth.token_cache.lock().unwrap() = Some(tokens);
        *auth.available_cache.lock().unwrap() = Some(true);
        auth
    }

    /// A Microsoft credential whose tokens live only in memory, refreshing
    /// against `token_url`, so tests never reach the OS keychain or Entra.
    #[cfg(any(test, feature = "test-support"))]
    pub fn in_memory_microsoft_for_test(token_url: &str, tokens: Tokens) -> Self {
        let mut endpoints = OAuthProvider::Microsoft
            .mail_endpoints_for_tenant(Some(DEFAULT_MICROSOFT_TENANT))
            .unwrap();
        endpoints.token_url = token_url.to_string();
        let auth = OAuthApp::microsoft_for_test("test-microsoft-client-id").keyed_for(
            "test@example.com",
            KeychainDomain::Mail,
            endpoints,
            None,
        );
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
        // Entra offers no revocation endpoint; the local copy is removed by
        // `disconnect` and nothing remote needs (or can) be called.
        let Some(revoke_url) = self.endpoints.revoke_url.as_deref() else {
            return Ok(());
        };
        let Some(tokens) = self.load_if_present()? else {
            return Ok(());
        };
        let token = tokens.refresh_token.unwrap_or(tokens.access_token);
        let body = url::form_urlencoded::Serializer::new(String::new())
            .append_pair("token", &token)
            .finish();
        let response = self
            .client
            .post(revoke_url)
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
        let account = self.entry_key_for(&self.key());
        let Some(value) = keychain::get(self.domain, &account)? else {
            return Ok(None);
        };
        let tokens = self.provider.unwrap(StoredCredential::decode(&value)?)?;
        *self.token_cache.lock().unwrap() = Some(tokens.clone());
        Ok(Some(tokens))
    }

    pub fn disconnect(&self) -> Result<(), String> {
        keychain::delete(self.domain, &self.entry_key_for(&self.key()))?;
        *self.token_cache.lock().unwrap() = None;
        *self.available_cache.lock().unwrap() = Some(false);
        Ok(())
    }

    fn load(&self) -> Result<Tokens, String> {
        let cached = self.token_cache.lock().unwrap().clone();
        if let Some(tokens) = cached {
            return Ok(tokens);
        }
        let value =
            keychain::get_distinguishing_missing(self.domain, &self.entry_key_for(&self.key()))
                .map_err(|error| error.message)?;
        let tokens = self.provider.unwrap(StoredCredential::decode(&value)?)?;
        *self.token_cache.lock().unwrap() = Some(tokens.clone());
        Ok(tokens)
    }

    fn save(&self, tokens: &Tokens) -> Result<(), String> {
        let value = self.provider.wrap(tokens.clone()).encode()?;
        keychain::set(self.domain, &self.entry_key_for(&self.key()), &value)?;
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
        let old_account = self.entry_key_for(key.as_str());
        let new_account = self.entry_key_for(email);
        if let Ok(Some(secret)) = keychain::get(self.domain, &old_account) {
            keychain::set(self.domain, &new_account, &secret)?;
            // Windows Credential Manager target names are case-insensitive, so
            // deleting an ASCII case-variant would remove the entry just saved.
            if cfg!(not(target_os = "windows")) || !old_account.eq_ignore_ascii_case(&new_account) {
                let _ = keychain::delete(self.domain, &old_account);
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
}

/// Accepts the next connection on any of `listeners` (one for Google, up to
/// two loopbacks for Microsoft), honoring cancellation and the deadline.
async fn accept_one(
    listeners: &[TcpListener],
    cancel: &CancellationToken,
    remaining: Duration,
) -> Result<(tokio::net::TcpStream, std::net::SocketAddr), String> {
    let first = listeners
        .first()
        .ok_or_else(|| "OAuth callback listener is missing".to_string())?;
    let accepted = async {
        match listeners.get(1) {
            None => {
                tokio::select! {
                    _ = cancel.cancelled() => Err(CANCELED.to_string()),
                    result = first.accept() => result.map_err(display),
                }
            }
            Some(second) => {
                tokio::select! {
                    biased;
                    _ = cancel.cancelled() => Err(CANCELED.to_string()),
                    result = first.accept() => result.map_err(display),
                    result = second.accept() => result.map_err(display),
                }
            }
        }
    };
    match timeout(remaining, accepted).await {
        Ok(result) => result,
        Err(_) => Err("OAuth callback timed out".to_string()),
    }
}

/// Parses the token fields of a Microsoft token-endpoint response. The
/// `id_token` rides along separately because only the code exchange needs
/// it (for the account address); refresh validates it when present.
fn microsoft_tokens_from_value(
    value: &serde_json::Value,
) -> Result<(Tokens, Option<String>), String> {
    let access_token = value
        .get("access_token")
        .and_then(serde_json::Value::as_str)
        .filter(|token| !token.is_empty())
        .ok_or_else(|| "Microsoft OAuth token response omitted access_token".to_string())?
        .to_string();
    let expires_in = value
        .get("expires_in")
        .and_then(|v| v.as_u64().or_else(|| v.as_f64().map(|f| f as u64)))
        .ok_or_else(|| "Microsoft OAuth token response omitted expires_in".to_string())?;
    let refresh_token = value
        .get("refresh_token")
        .and_then(serde_json::Value::as_str)
        .map(str::to_owned);
    let id_token = value
        .get("id_token")
        .and_then(serde_json::Value::as_str)
        .map(str::to_owned);
    Ok((
        Tokens {
            access_token,
            refresh_token,
            expires_at: unix_seconds().saturating_add(expires_in.saturating_sub(60)),
        },
        id_token,
    ))
}

/// Validates a Microsoft id_token's shape, audience, and expiry and returns
/// its claims. Size-bounded and panic-free on untrusted input (the token
/// endpoint is remote data). The signature is not verified: trust is
/// anchored in receiving the token over TLS directly from Entra's token
/// endpoint, and the `aud`/`exp` checks bind it to this client and moment.
fn validate_microsoft_id_token(
    id_token: &str,
    client_id: &str,
    now: u64,
) -> Result<serde_json::Map<String, serde_json::Value>, String> {
    if id_token.len() > MAX_ID_TOKEN_BYTES {
        return Err("Microsoft id_token exceeds the size limit".to_string());
    }
    let mut parts = id_token.split('.');
    let header = parts.next().unwrap_or_default();
    let payload = parts.next();
    let signature = parts.next();
    let (payload, signature) = match (payload, signature) {
        (Some(payload), Some(signature)) => (payload, signature),
        _ => return Err("Microsoft id_token is malformed".to_string()),
    };
    if parts.next().is_some() || header.is_empty() || payload.is_empty() || signature.is_empty() {
        return Err("Microsoft id_token is malformed".to_string());
    }
    let decoded = URL_SAFE_NO_PAD
        .decode(payload)
        .map_err(|_| "Microsoft id_token payload is not valid base64url".to_string())?;
    let text = std::str::from_utf8(&decoded)
        .map_err(|_| "Microsoft id_token payload is not valid UTF-8".to_string())?;
    let value: serde_json::Value = serde_json::from_str(text)
        .map_err(|_| "Microsoft id_token payload is not valid JSON".to_string())?;
    let claims = value
        .as_object()
        .ok_or_else(|| "Microsoft id_token payload is not a JSON object".to_string())?
        .clone();
    let audience_matches = match claims.get("aud") {
        Some(serde_json::Value::String(aud)) => aud == client_id,
        Some(serde_json::Value::Array(auds)) => {
            auds.iter().any(|aud| aud.as_str() == Some(client_id))
        }
        _ => false,
    };
    if !audience_matches {
        return Err("Microsoft id_token audience does not match this OAuth client".to_string());
    }
    let exp = claims
        .get("exp")
        .and_then(|v| v.as_u64().or_else(|| v.as_f64().map(|f| f as u64)))
        .ok_or_else(|| "Microsoft id_token omitted a valid exp".to_string())?;
    if now > exp.saturating_add(ID_TOKEN_CLOCK_SKEW_SECS) {
        return Err("Microsoft id_token is expired".to_string());
    }
    Ok(claims)
}

/// Extracts the account address from a validated Microsoft id_token:
/// `preferred_username`, then `email`, then `upn`, normalized the same way
/// IMAP identities are (trimmed, ASCII-lowercased).
fn microsoft_email_from_id_token(
    id_token: &str,
    client_id: &str,
    now: u64,
) -> Result<String, String> {
    let claims = validate_microsoft_id_token(id_token, client_id, now)?;
    for key in ["preferred_username", "email", "upn"] {
        if let Some(raw) = claims.get(key).and_then(serde_json::Value::as_str) {
            let normalized = raw.trim().to_ascii_lowercase();
            if !normalized.is_empty() {
                return Ok(normalized);
            }
        }
    }
    Err("Microsoft id_token did not contain an email address".to_string())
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
        if PERMANENT_TOKEN_ERRORS.contains(&response.error().as_ref()) {
            return AccessTokenError::ReauthenticationRequired(format!(
                "{} OAuth returned error: {response}",
                provider.label()
            ));
        }
    }
    // Endpoint outages, throttling, and malformed upstream responses must not
    // revoke an otherwise valid local account. Only permanent grant/client
    // rejections (`PERMANENT_TOKEN_ERRORS`) require re-authenticating or
    // replacing the OAuth client.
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
    /// the interactive sign-in flow. `None` for a password IMAP account,
    /// which authenticates with a stored password and never runs the
    /// browser flow. Gmail always returns `Some`, exactly the credential it
    /// returned before this became optional; an OAuth-backed IMAP account
    /// returns its Microsoft credential the same way.
    pub fn credential(&self) -> Option<&OAuthCredential> {
        match self {
            Self::Gmail(credential) => Some(credential),
            Self::Imap(credential) => credential.oauth_credential(),
        }
    }

    /// The OAuth credential this account must have to run the interactive
    /// browser sign-in, or a clear error for an account that authenticates
    /// another way. Gmail and OAuth-backed IMAP always succeed; a password
    /// IMAP account uses "test and save" instead.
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
            // A password IMAP account's address is entered by the user at
            // setup, not learned from an OAuth profile, so there is nothing
            // to rekey; an OAuth-backed IMAP account delegates to its
            // Microsoft credential, which rekeys and rejects a different
            // signed-in identity.
            Self::Imap(credential) => credential.accept_identity(email),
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
/// `account_id` from its saved non-secret settings and credential.
///
/// This is the "go live" plumbing (`SLICE5A_BRIEF.md` work item 5): the auth
/// seam has no database handle of its own, so the handle is threaded through
/// [`AccountAuth::provider`] from each caller (all of which already hold one).
/// For a password account the password is read from the keychain here and
/// handed to the provider at construction; it never flows through
/// `AccountAuth` or any logged value. For a Microsoft OAuth account the
/// credential's live OAuth handle is handed over instead, and no password
/// is ever loaded. A mismatch between the saved `auth_method` and the
/// credential's backing is an [`ProviderError::InvalidOperation`], never a
/// silent fallback to the other mechanism.
fn build_imap_provider(
    database: &std::sync::Arc<crate::db::Database>,
    credential: &ImapCredential,
) -> Result<crate::provider::imap::ImapProvider, crate::provider::ProviderError> {
    use crate::provider::imap::{
        self, host_port_key, BodyCache, ImapAuthSource, ImapProvider, ImapProviderConfig,
        ImapStateStore,
    };
    use crate::provider::ProviderError;

    let account_key = credential.key();
    let account_id = account_key.as_str();
    let settings = database
        .imap_account_settings(account_id)
        .map_err(|error| ProviderError::Other(error.to_string()))?
        .ok_or_else(|| ProviderError::Other(format!("{account_id} has no saved IMAP settings")))?;
    let smtp_username = imap::smtp_username(&settings).to_string();
    let auth = match settings.auth_method {
        ImapAuthMethod::Password => {
            if credential.oauth_credential().is_some() {
                return Err(ProviderError::InvalidOperation(format!(
                    "{account_id} is configured for password authentication but is \
                     backed by a Microsoft OAuth credential"
                )));
            }
            // The password lives only in the OS keychain, never in settings
            // or logs. A keychain READ failure here is NOT an authentication
            // failure: the polling loop already skips an account whose
            // credential is unavailable (`auth.available()`), and only an
            // explicit server authentication failure may pause an account
            // with `ReauthenticationRequired`. Mapping a transient keychain
            // miss (locked keyring, a momentary backend hiccup) to
            // `TransientTransport` keeps a healthy account from being
            // wrongly flagged `needs_reauth` — it is retried on the next
            // poll instead.
            let password = credential.load().map_err(|error| {
                ProviderError::TransientTransport(format!(
                    "{account_id} IMAP password is unavailable: {error}"
                ))
            })?;
            let imap_password = password.imap;
            ImapAuthSource::Password {
                imap_username: settings.imap_username.clone(),
                smtp_password: password.smtp.unwrap_or_else(|| imap_password.clone()),
                imap_password,
                smtp_username,
            }
        }
        ImapAuthMethod::MicrosoftOAuth => {
            let oauth = credential.oauth_credential().ok_or_else(|| {
                ProviderError::InvalidOperation(format!(
                    "{account_id} is configured for Microsoft OAuth authentication \
                     but is backed by a password credential"
                ))
            })?;
            ImapAuthSource::OAuth {
                imap_username: settings.imap_username.clone(),
                smtp_username,
                credential: oauth.clone(),
            }
        }
    };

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
        auth,
        manager,
        store,
        cache,
        label_model,
        settings,
    }))
}

/// An IMAP/SMTP account's credential handle, backed EITHER by a password
/// persisted in the OS keychain as a
/// [`StoredCredential::ImapPassword`] under the account's address — the
/// same keychain, the same tagged envelope, and the same
/// encryption-at-rest as every OAuth credential — OR by a Microsoft
/// [`OAuthCredential`], whose tokens live under the same key in their own
/// tagged variant. Both backings share this handle's one
/// [`ImapConnectionManager`](crate::provider::imap::ImapConnectionManager)
/// slot per account, so switching an account's auth method never strands
/// its warm connection accounting. The two backings never unwrap as one
/// another: a password read on an OAuth-backed handle (and vice versa)
/// fails the [`build_imap_provider`] mismatch check instead.
#[derive(Clone)]
pub struct ImapCredential {
    domain: KeychainDomain,
    key: Arc<Mutex<String>>,
    // All provider instances for this account share the command and IDLE slots.
    manager: Arc<Mutex<Option<crate::provider::imap::ImapConnectionManager>>>,
    // Shared across clones, like `OAuthCredential`'s token and availability
    // caches, so the keychain is read once rather than on every poll.
    cache: Arc<Mutex<ImapCredentialCache>>,
    /// The Microsoft OAuth credential backing this account, when it
    /// authenticates with OAuth instead of a stored password. `None` for a
    /// password account (the [`Self::for_account`] default).
    oauth: Option<OAuthCredential>,
    #[cfg(any(test, feature = "test-support"))]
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
            domain: KeychainDomain::Mail,
            key: Arc::new(Mutex::new(key.to_string())),
            manager: Arc::new(Mutex::new(None)),
            cache: Arc::default(),
            oauth: None,
            #[cfg(any(test, feature = "test-support"))]
            fake_keychain: None,
        }
    }

    /// A handle to the IMAP account backed by `oauth` (its Microsoft Entra
    /// credential) instead of a stored password. Shares the same
    /// connection-manager slot mechanism as [`Self::for_account`].
    pub fn for_oauth(oauth: OAuthCredential) -> Self {
        Self {
            domain: KeychainDomain::Mail,
            key: Arc::new(Mutex::new(oauth.key())),
            manager: Arc::new(Mutex::new(None)),
            cache: Arc::default(),
            oauth: Some(oauth),
            #[cfg(any(test, feature = "test-support"))]
            fake_keychain: None,
        }
    }

    /// The Microsoft OAuth credential backing this account, when it is
    /// OAuth-backed. `None` for a password account.
    pub fn oauth_credential(&self) -> Option<&OAuthCredential> {
        self.oauth.as_ref()
    }

    /// A credential backed by an in-memory keychain entry, for tests outside
    /// this module.
    #[cfg(any(test, feature = "test-support"))]
    pub fn with_fake_keychain(key: &str, fake: Arc<tests_support::FakeImapKeychain>) -> Self {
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

    /// The address this account is stored under. Delegates to the OAuth
    /// credential when OAuth-backed, so a rekey to the signed-in address is
    /// reflected here immediately.
    pub fn key(&self) -> String {
        if let Some(oauth) = &self.oauth {
            return oauth.key();
        }
        self.key.lock().unwrap().clone()
    }

    /// Whether a password is stored for this account. Mirrors
    /// [`OAuthCredential::available`]: an entry that reads back is connected.
    /// Served from the cache once known; a cold call reads the keychain
    /// synchronously, so async code calls [`Self::prime`] first. Delegates
    /// to the OAuth credential when OAuth-backed.
    pub fn available(&self) -> bool {
        if let Some(oauth) = &self.oauth {
            return oauth.available();
        }
        if let Some(value) = self.cache.lock().unwrap().available {
            return value;
        }
        let _ = self.fill_from_keychain();
        self.cache.lock().unwrap().available.unwrap_or(false)
    }

    /// Confirms this handle represents `email`. Delegates to the OAuth
    /// credential when OAuth-backed (rekeying from a placeholder and
    /// rejecting a different signed-in identity); a password account's
    /// address is entered by the user at setup, so there is nothing to do.
    pub fn accept_identity(&self, email: &str) -> Result<(), String> {
        match &self.oauth {
            Some(oauth) => oauth.accept_identity(email),
            None => Ok(()),
        }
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

    /// Removes this account's stored credential. Delegates to the OAuth
    /// credential when OAuth-backed (deleting its keychain entry the same
    /// way); the password cache is forgotten either way.
    pub fn disconnect(&self) -> Result<(), String> {
        if let Some(oauth) = &self.oauth {
            let result = oauth.disconnect();
            self.cache.lock().unwrap().clear();
            return result;
        }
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
    pub(crate) fn invalidate(&self) {
        self.cache.lock().unwrap().clear();
    }

    /// Fills the cache from the keychain on a blocking thread, so the read
    /// never runs on an async worker. Returns at once when already warm.
    /// An OAuth-backed handle needs no prime, exactly like a Gmail
    /// credential: its availability is read on demand.
    pub async fn prime(&self) {
        if self.oauth.is_some() {
            return;
        }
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
            StoredCredential::GoogleOAuth(_) => Err(
                "expected an IMAP password but found a Google OAuth token credential".to_string(),
            ),
            StoredCredential::MicrosoftOAuth(_) => Err(
                "expected an IMAP password but found a Microsoft OAuth token credential"
                    .to_string(),
            ),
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
        #[cfg(any(test, feature = "test-support"))]
        if let Some(fake) = &self.fake_keychain {
            return fake.get();
        }
        keychain::get_distinguishing_missing(self.domain, &self.key()).map_err(|error| {
            KeychainGetError {
                missing: error.missing,
                message: error.message,
            }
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
        #[cfg(any(test, feature = "test-support"))]
        if let Some(fake) = &self.fake_keychain {
            return fake.set(value);
        }
        keychain::set(self.domain, &self.key(), value)
    }

    fn keychain_delete(&self) -> Result<(), String> {
        #[cfg(any(test, feature = "test-support"))]
        if let Some(fake) = &self.fake_keychain {
            return fake.delete();
        }
        keychain::delete(self.domain, &self.key())
    }
}

/// An in-memory stand-in for one keychain entry, so the IMAP credential cache
/// tests can count keychain reads without touching the real keychain.
#[cfg(any(test, feature = "test-support"))]
pub mod tests_support {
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

#[cfg(test)]
#[path = "auth_tests.rs"]
mod tests;
