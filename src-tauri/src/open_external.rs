//! Opening URLs and file paths in external applications without the opener
//! plugin (whose Linux-only zbus dependency pulled in RUSTSEC-2026-0724).

use std::{io, path::Path};

use crate::{AppError, AppResult};

/// Upper bound on an external URL accepted from the webview.
const MAX_URL_BYTES: usize = 16 * 1024;

/// Matches the URL scope `opener:default` (`allow-default-urls`) granted before:
/// `mailto:*`, `tel:*`, `http://*`, and `https://*` (case-sensitive), with no
/// control characters and a non-empty address. Other schemes such as `file:`,
/// `javascript:`, `data:`, and `smb:` are refused at the command boundary.
pub(crate) fn is_allowed_external_url(url: &str) -> bool {
    if url.len() > MAX_URL_BYTES || url.bytes().any(|byte| byte.is_ascii_control()) {
        return false;
    }
    if let Some(rest) = url
        .strip_prefix("http://")
        .or_else(|| url.strip_prefix("https://"))
    {
        return !rest.is_empty()
            && !rest.starts_with('/')
            && url::Url::parse(url)
                .ok()
                .and_then(|parsed| parsed.host_str().map(str::to_owned))
                .is_some_and(|host| !host.is_empty());
    }
    for prefix in ["mailto:", "tel:"] {
        if let Some(rest) = url.strip_prefix(prefix) {
            return !rest.is_empty();
        }
    }
    false
}

/// Opens an allowed external URL in its default handler, detached from the app.
pub(crate) fn open_url_detached(url: &str) -> Result<(), String> {
    if !is_allowed_external_url(url) {
        return Err("That link type cannot be opened.".into());
    }
    open::that_detached(url).map_err(|error| format!("Unable to open the link: {error}"))
}

/// Opens a local file or folder in its default application (or `with` program),
/// detached. Like the opener plugin's `open_path`, verifies that `path` exists
/// when opening with the default handler so callers get a clear error.
pub(crate) fn open_path_detached(path: &Path, with: Option<&str>) -> io::Result<()> {
    if with.is_none() {
        path.metadata()?;
    }
    match with {
        Some(program) => open::with_detached(path, program.to_owned()),
        None => open::that_detached(path),
    }
}

/// Desktop IPC command used by the frontend's `openUrl` helper. Keeps external
/// links on the same scheme allowlist the opener plugin's default permission
/// enforced instead of exposing arbitrary scheme or path launching.
#[tauri::command]
pub(crate) fn open_external_url(url: String) -> AppResult<()> {
    open_url_detached(&url).map_err(AppError::message)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn allows_default_opener_url_schemes() {
        for url in [
            "https://example.com/path?x=1#frag",
            "http://localhost:1420/page",
            "http://[::1]:8080/",
            "mailto:person@example.com?subject=Hello%20there",
            "tel:+15551234567",
        ] {
            assert!(is_allowed_external_url(url), "expected allowed: {url}");
        }
    }

    #[test]
    fn refuses_unsafe_schemes_bad_urls_and_case_mismatches() {
        for url in [
            "",
            "javascript:alert(1)",
            "file:///etc/passwd",
            "data:text/html,<script>alert(1)</script>",
            "smb://example.com/share",
            "ms-settings:defaultapps",
            "HTTP://example.com",
            "http://",
            "https://",
            "https:///missing-host",
            "http:///missing-host",
            "mailto:",
            "tel:",
            "https://example.com/\nX-Injected: 1",
            "https://example.com/\0tail",
        ] {
            assert!(!is_allowed_external_url(url), "expected refused: {url:?}");
        }
        assert!(!is_allowed_external_url(&format!(
            "https://example.com/{}",
            "a".repeat(MAX_URL_BYTES)
        )));
    }

    #[test]
    fn disallowed_url_is_refused_before_any_handler_runs() {
        let error = open_url_detached("file:///etc/passwd").unwrap_err();
        assert!(error.contains("cannot be opened"), "{error}");
        assert!(open_external_url("javascript:alert(1)".into()).is_err());
    }

    #[test]
    fn missing_path_is_refused_before_launching_default_handler() {
        let dir = tempfile::tempdir().expect("temp dir");
        let missing = dir.path().join("does-not-exist.pdf");
        let error = open_path_detached(&missing, None).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::NotFound);
    }
}
