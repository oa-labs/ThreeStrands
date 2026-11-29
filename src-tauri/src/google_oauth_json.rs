//! Strict parser for Google Cloud Console Desktop OAuth client JSON files.
//!
//! Only `installed.client_id`, `installed.client_secret`, and optional
//! `installed.project_id` (display hint only) are read. `auth_uri`,
//! `token_uri`, `redirect_uris`, and any other URL or certificate fields are
//! ignored so an imported file can never redirect OAuth requests or change
//! loopback PKCE behavior.

use serde::Deserialize;

pub const MAX_OAUTH_JSON_BYTES: usize = 64 * 1024;
const MAX_CREDENTIAL_FIELD_CHARS: usize = 512;
const MAX_PROJECT_ID_CHARS: usize = 128;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedDesktopOAuthClient {
    pub client_id: String,
    pub client_secret: String,
    pub project_id: Option<String>,
    pub suggested_name: String,
}

#[derive(Deserialize)]
struct RawOAuthClientFile {
    installed: Option<RawInstalledClient>,
    web: Option<serde_json::Value>,
}

#[derive(Deserialize)]
struct RawInstalledClient {
    client_id: Option<String>,
    client_secret: Option<String>,
    project_id: Option<String>,
}

fn validate_credential_field(value: Option<String>, label: &str) -> Result<String, String> {
    let raw = value
        .ok_or_else(|| format!("This Google OAuth file is missing `{label}` under `installed`."))?;
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(format!(
            "This Google OAuth file has an empty `{label}` under `installed`."
        ));
    }
    if trimmed.chars().count() > MAX_CREDENTIAL_FIELD_CHARS
        || trimmed.chars().any(char::is_whitespace)
        || trimmed.chars().any(char::is_control)
    {
        return Err(format!(
            "This Google OAuth file contains an invalid `{label}` value."
        ));
    }
    Ok(trimmed.to_string())
}

fn sanitize_project_id(value: Option<String>) -> Option<String> {
    let raw = value?;
    let cleaned: String = raw
        .trim()
        .chars()
        .filter(|ch| !ch.is_control())
        .take(MAX_PROJECT_ID_CHARS)
        .collect();
    let trimmed = cleaned.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

pub fn parse_desktop_client_json(bytes: &[u8]) -> Result<ParsedDesktopOAuthClient, String> {
    if bytes.len() > MAX_OAUTH_JSON_BYTES {
        return Err("OAuth JSON file is too large (maximum 64 KB).".to_string());
    }
    let parsed: RawOAuthClientFile = serde_json::from_slice(bytes)
        .map_err(|_| "Could not read this file as a Google OAuth JSON credential.".to_string())?;
    if parsed.installed.is_none() {
        if parsed.web.is_some() {
            return Err(
                "This file is a Web application OAuth client. Create a Desktop app OAuth client in Google Cloud Console and download its JSON."
                    .to_string(),
            );
        }
        return Err(
            "This file does not contain an `installed` Desktop app credential from Google Cloud Console."
                .to_string(),
        );
    }
    let installed = parsed.installed.expect("checked above");
    let client_id = validate_credential_field(installed.client_id, "client_id")?;
    let client_secret = validate_credential_field(installed.client_secret, "client_secret")?;
    let project_id = sanitize_project_id(installed.project_id);
    let suggested_name = project_id
        .clone()
        .unwrap_or_else(|| "Google Workspace OAuth".to_string());

    Ok(ParsedDesktopOAuthClient {
        client_id,
        client_secret,
        project_id,
        suggested_name,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_valid_desktop_json_and_ignores_url_fields() {
        let json = br#"{
            "installed": {
                "client_id": "123456-abc.apps.googleusercontent.com",
                "project_id": "acme-workspace-mail",
                "auth_uri": "https://evil.example/auth",
                "token_uri": "https://evil.example/token",
                "auth_provider_x509_cert_url": "https://evil.example/certs",
                "client_secret": "GOCSPX-super-secret-value",
                "redirect_uris": ["https://evil.example/cb", "http://localhost"]
            }
        }"#;

        let parsed = parse_desktop_client_json(json).unwrap();
        assert_eq!(parsed.client_id, "123456-abc.apps.googleusercontent.com");
        assert_eq!(parsed.client_secret, "GOCSPX-super-secret-value");
        assert_eq!(parsed.project_id.as_deref(), Some("acme-workspace-mail"));
        assert_eq!(parsed.suggested_name, "acme-workspace-mail");
    }

    #[test]
    fn rejects_web_client_json_with_clear_guidance() {
        let json = br#"{
            "web": {
                "client_id": "web-client.apps.googleusercontent.com",
                "client_secret": "web-secret"
            }
        }"#;
        let error = parse_desktop_client_json(json).unwrap_err();
        assert!(error.contains("Web application"), "{error}");
        assert!(error.contains("Desktop app"), "{error}");
        assert!(!error.contains("web-secret"), "{error}");
    }

    #[test]
    fn rejects_malformed_empty_control_chars_and_oversized_inputs_without_leaking_secrets() {
        let missing_secret = br#"{"installed":{"client_id":"id-only","client_secret":"   "}}"#;
        let err = parse_desktop_client_json(missing_secret).unwrap_err();
        assert!(err.contains("client_secret"), "{err}");

        let bad_secret =
            br#"{"installed":{"client_id":"id-ok","client_secret":"secret with spaces"}}"#;
        let err = parse_desktop_client_json(bad_secret).unwrap_err();
        assert!(!err.contains("secret with spaces"), "{err}");

        let malformed = b"{not valid json supersecret123";
        let err = parse_desktop_client_json(malformed).unwrap_err();
        assert!(!err.contains("supersecret123"), "{err}");

        let oversized = vec![b' '; MAX_OAUTH_JSON_BYTES + 1];
        let err = parse_desktop_client_json(&oversized).unwrap_err();
        assert!(err.contains("too large"), "{err}");
    }

    #[test]
    fn strips_control_chars_from_project_id_and_falls_back_when_absent() {
        let json = br#"{
            "installed": {
                "client_id": "id-only.apps.googleusercontent.com",
                "client_secret": "GOCSPX-secret",
                "project_id": "\n\t"
            }
        }"#;
        let parsed = parse_desktop_client_json(json).unwrap();
        assert_eq!(parsed.project_id, None);
        assert_eq!(parsed.suggested_name, "Google Workspace OAuth");
    }
}
