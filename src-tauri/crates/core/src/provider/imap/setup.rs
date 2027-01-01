//! Account-setup orchestration: the "test and save" probe.
//!
//! `docs/imap-design.md` ("Account setup", steps 4-6): before an IMAP account
//! is saved, its entered settings are tested end to end over the wire —
//! IMAP `CAPABILITY` / `LOGIN` / `LIST`, and an SMTP `EHLO` / `AUTH` dry-run
//! that authenticates WITHOUT sending any mail. Only on success is the account
//! adopted and the password written to the keychain. Problems are reported in
//! plain language (wrong password, certificate not trusted, port blocked),
//! reusing the Slice 1 RFC 5530 -> [`ProviderError`] map for IMAP failures.
//!
//! This module owns the IMAP WIRE work; the tauri commands in `crate::lib`
//! own the keychain write, the `imap_account_settings` row and the account
//! adoption.
//!
//! ## SMTP lives in `smtp.rs`
//!
//! The SMTP dry-run (`EHLO` + `AUTH LOGIN`, authenticating WITHOUT sending any
//! mail over the same pinning-TLS path as IMAP) and the SMTP certificate probe
//! used to live here. As of Phase 4 run 1 they moved to the sibling
//! [`smtp`](crate::provider::imap::smtp) module, next to the real submission
//! client, so both the dry-run and the client share one pinned-TLS connect
//! helper. `test_smtp` and `probe_smtp_certificate` are
//! re-exported from this module's public surface (see `mod.rs`) so no caller
//! changed, and their observable behaviour is identical.

use crate::provider::imap::connection::{self, ConnectionConfig};
use crate::provider::imap::session::{with_session, ImapSession};
use crate::provider::imap::settings::SecurityMode;
use crate::provider::imap::tls::Sha256Fingerprint;
use crate::provider::ProviderError;

/// Translate a wire error into a short, plain-language sentence for the setup
/// UI. The RFC 5530 classification already happened in Slice 1's error map;
/// this turns the resulting [`ProviderError`] into user-facing guidance.
pub fn plain_language(error: &ProviderError) -> String {
    match error {
        ProviderError::ReauthenticationRequired(_) | ProviderError::Authentication(_) => {
            "The username or password was rejected. If this account uses two-factor \
             authentication, you may need an app-specific password."
                .to_string()
        }
        ProviderError::CertificateChanged(_) => {
            "The server's security certificate has changed since you trusted it. Check the \
             certificate below, and trust it only if you expected the change."
                .to_string()
        }
        ProviderError::TransientTransport(message) => {
            format!(
                "Could not reach the server. Check the host, port, and that the port is not \
                 blocked. ({message})"
            )
        }
        ProviderError::PermanentClientRejection(message) => message.clone(),
        ProviderError::InvalidOperation(message) | ProviderError::OperationRefused(message) => {
            format!("The server rejected the request: {message}")
        }
        other => format!("The connection test failed: {other}"),
    }
}

/// Open an authenticated IMAP session for an account that is ALREADY set up,
/// using its stored, pinned settings and a password read from the keychain by
/// the caller. Slice 3's mailbox-discovery and confirmed-mapping commands use
/// this to reconnect without re-running the whole setup flow; it reuses Slice
/// 1's connection layer, so there is no plaintext path and the pin is enforced.
pub async fn connect_with_settings(
    settings: &crate::provider::imap::ImapAccountSettings,
    password: &str,
) -> Result<connection::ConnectedSession, ProviderError> {
    let pinned = settings.pinned_for(&settings.imap_host, settings.imap_port);
    let config = ConnectionConfig {
        host: settings.imap_host.clone(),
        port: settings.imap_port,
        tls_mode: settings.imap_security.tls_mode(),
        pinned_fingerprint: pinned,
    };
    connection::connect(&config, &settings.imap_username, password).await
}

/// [`connect_with_settings`] with either credential kind, for a saved
/// Microsoft OAuth account: the caller supplies the wire auth (password, or
/// OAuth with a freshly fetched access token) built from the account's
/// credential. TLS and pinning are identical — no plaintext path.
pub async fn connect_with_settings_and_auth(
    settings: &crate::provider::imap::ImapAccountSettings,
    auth: &crate::provider::imap::connection::ImapWireAuth,
) -> Result<connection::ConnectedSession, ProviderError> {
    let pinned = settings.pinned_for(&settings.imap_host, settings.imap_port);
    let config = ConnectionConfig {
        host: settings.imap_host.clone(),
        port: settings.imap_port,
        tls_mode: settings.imap_security.tls_mode(),
        pinned_fingerprint: pinned,
    };
    connection::connect_with_auth(&config, auth).await
}

/// Probe the IMAP server's certificate without logging in, for the cert-trust
/// step. Thin pass-through to the connection layer so the command module has
/// one import surface.
pub async fn probe_imap_certificate(
    host: &str,
    port: u16,
    security: SecurityMode,
) -> Result<connection::CertificateProbe, ProviderError> {
    let config = ConnectionConfig {
        host: host.to_string(),
        port,
        tls_mode: security.tls_mode(),
        pinned_fingerprint: None,
    };
    connection::probe_certificate(&config).await
}

/// Run the IMAP half of "test and save": connect with the (optionally pinned)
/// settings, LOGIN, read CAPABILITY, SELECT INBOX for its PERMANENTFLAGS, and
/// LIST mailboxes. Returns the capabilities, mailbox count, and whether
/// INBOX supports custom keywords.
pub async fn test_imap(
    host: &str,
    port: u16,
    security: SecurityMode,
    pinned: Option<Sha256Fingerprint>,
    username: &str,
    password: &str,
) -> Result<(Vec<String>, usize, bool), ProviderError> {
    let config = ConnectionConfig {
        host: host.to_string(),
        port,
        tls_mode: security.tls_mode(),
        pinned_fingerprint: pinned,
    };
    let session = connection::connect(&config, username, password).await?;
    with_session(session, |mut session| async move {
        let session = &mut *session;
        let capabilities = session.capabilities().await?;
        let inbox = session.select("INBOX").await?;
        let mailboxes = session.list_mailboxes().await?;
        Ok((capabilities, mailboxes.len(), inbox.permanent_keywords))
    })
    .await
}

/// [`test_imap`] with either credential kind. For OAuth the login runs the
/// SASL exchange chosen from the server's pre-login `CAPABILITY`
/// advertisement over verified TLS (see
/// [`connect_with_auth`](crate::provider::imap::connection::connect_with_auth));
/// the post-login probes are identical.
pub async fn test_imap_with_auth(
    host: &str,
    port: u16,
    security: SecurityMode,
    pinned: Option<Sha256Fingerprint>,
    auth: &crate::provider::imap::connection::ImapWireAuth,
) -> Result<(Vec<String>, usize, bool), ProviderError> {
    let config = ConnectionConfig {
        host: host.to_string(),
        port,
        tls_mode: security.tls_mode(),
        pinned_fingerprint: pinned,
    };
    let session = connection::connect_with_auth(&config, auth).await?;
    with_session(session, |mut session| async move {
        let session = &mut *session;
        let capabilities = session.capabilities().await?;
        let inbox = session.select("INBOX").await?;
        let mailboxes = session.list_mailboxes().await?;
        Ok((capabilities, mailboxes.len(), inbox.permanent_keywords))
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::provider::imap::tls::Sha256Fingerprint;

    #[test]
    fn plain_language_maps_each_error_category_to_guidance() {
        assert!(
            plain_language(&ProviderError::ReauthenticationRequired("x".into()))
                .contains("password was rejected")
        );
        assert!(
            plain_language(&ProviderError::TransientTransport("refused".into()))
                .contains("Could not reach the server")
        );
        assert!(plain_language(&ProviderError::PermanentClientRejection(
            "over quota".into()
        ))
        .contains("over quota"));
        assert!(
            plain_language(&ProviderError::InvalidOperation("bad".into()))
                .contains("rejected the request")
        );
        // A changed certificate is not reported as a password problem.
        let changed = plain_language(&ProviderError::CertificateChanged("IMAP".into()));
        assert!(changed.contains("certificate has changed"), "{changed}");
        assert!(!changed.contains("password"), "{changed}");
    }

    // Optional live coverage of the IMAP half of "test and save" against the
    // Dovecot test container. GATED on `DOVECOT_TEST_FP` so the default
    // `cargo test` never needs docker, exactly like Slice 1's live tests:
    //   scripts/dovecot-test-server.sh up
    //   DOVECOT_TEST_FP="$(scripts/dovecot-test-server.sh fingerprint)" \
    //     cargo test --lib provider::imap::setup::tests::live_ -- --nocapture
    // Proves the whole real IMAP setup path end to end: STARTTLS over a stream
    // we upgrade, the pin accepting the live self-signed cert, LOGIN over TLS,
    // CAPABILITY, SELECT INBOX, and LIST.
    #[tokio::test]
    async fn live_test_imap_against_dovecot() {
        let Ok(fp_str) = std::env::var("DOVECOT_TEST_FP") else {
            eprintln!("skipping: DOVECOT_TEST_FP not set (Dovecot container absent)");
            return;
        };
        let fp = crate::provider::imap::tls::parse_sha256_fingerprint(&fp_str)
            .expect("DOVECOT_TEST_FP must be a 64-hex-digit SHA-256 fingerprint");
        let (capabilities, mailbox_count, _supports_keywords) = test_imap(
            "127.0.0.1",
            11143,
            SecurityMode::StartTls,
            Some(fp),
            "test@threestrands.test",
            "testpassword",
        )
        .await
        .expect("the live IMAP test-and-save probe should succeed");
        assert!(
            capabilities.iter().any(|c| c.contains("IMAP4REV1")),
            "expected IMAP4rev1 in capabilities, got {capabilities:?}"
        );
        // At least INBOX is listed.
        assert!(mailbox_count >= 1, "expected at least one mailbox");
    }

    // A wrong pin must be rejected against the live server too — the pin is
    // wired into the real handshake, not just the unit verifier.
    #[tokio::test]
    async fn live_test_imap_rejects_a_wrong_pin() {
        if std::env::var("DOVECOT_TEST_FP").is_err() {
            eprintln!("skipping: DOVECOT_TEST_FP not set (Dovecot container absent)");
            return;
        }
        let wrong = Sha256Fingerprint::from_bytes([0xCD; 32]);
        let result = test_imap(
            "127.0.0.1",
            11143,
            SecurityMode::StartTls,
            Some(wrong),
            "test@threestrands.test",
            "testpassword",
        )
        .await;
        assert!(
            matches!(result, Err(ProviderError::TransientTransport(_))),
            "a wrong pin must fail the handshake as transport, got {result:?}"
        );
    }

    /// Direct `test_imap_with_auth` coverage against an in-process implicit
    /// TLS scripted server: the greeting carries `[CAPABILITY ...]`
    /// (collected by the pre-login exchange), `AUTHENTICATE XOAUTH2` runs
    /// over TLS, and the post-login CAPABILITY / SELECT / LIST probes answer.
    /// The pre-login `T0000 CAPABILITY` gets only a tagged OK back, so the
    /// mechanism can only have come from the greeting.
    #[tokio::test]
    async fn test_imap_with_auth_oauth_over_implicit_tls() {
        use std::sync::{Arc, Mutex};
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt};

        use crate::provider::imap::connection::{build_xoauth2_payload, ImapWireAuth};

        const USER: &str = "user@example.com";
        const TOKEN: &str = "oauth-token-value";

        let (acceptor, pin) = crate::test_util::self_signed_acceptor("127.0.0.1");
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let lines: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
        let rec = lines.clone();
        let server = tokio::spawn(async move {
            let Ok((tcp, _)) = listener.accept().await else {
                return;
            };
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
                rec.lock().unwrap().push(trimmed.clone());
                let tag = trimmed
                    .split_whitespace()
                    .next()
                    .unwrap_or("A0001")
                    .to_string();
                let upper = trimmed.to_ascii_uppercase();
                if trimmed.starts_with("T0000 ") && upper.contains("CAPABILITY") {
                    // Pre-login: no untagged line — AUTH= comes from the greeting.
                    let _ = s.write_all(b"T0000 OK CAPABILITY completed\r\n").await;
                } else if upper.contains("AUTHENTICATE") {
                    if s.write_all(b"+ \r\n").await.is_err() {
                        return;
                    }
                    line.clear();
                    if s.read_line(&mut line).await.unwrap_or(0) == 0 {
                        return;
                    }
                    rec.lock()
                        .unwrap()
                        .push(line.trim_end_matches(['\r', '\n']).to_string());
                    let _ = s
                        .write_all(format!("{tag} OK authenticated\r\n").as_bytes())
                        .await;
                } else if upper.contains("CAPABILITY") {
                    let _ = s
                        .write_all(
                            format!("* CAPABILITY IMAP4rev1 AUTH=XOAUTH2\r\n{tag} OK done\r\n")
                                .as_bytes(),
                        )
                        .await;
                } else if upper.contains("SELECT") {
                    let _ = s
                        .write_all(
                            format!(
                                "* 1 EXISTS\r\n\
                                 * OK [PERMANENTFLAGS (\\* \\Seen)] limited\r\n\
                                 * OK [UIDVALIDITY 1] uids valid\r\n\
                                 * OK [UIDNEXT 2] next\r\n\
                                 {tag} OK [READ-WRITE] SELECT done\r\n"
                            )
                            .as_bytes(),
                        )
                        .await;
                } else if upper.contains("LIST") {
                    let _ = s
                        .write_all(
                            format!(
                                "* LIST (\\HasNoChildren) \"/\" INBOX\r\n{tag} OK LIST done\r\n"
                            )
                            .as_bytes(),
                        )
                        .await;
                } else if upper.contains("LOGOUT") {
                    let _ = s
                        .write_all(format!("* BYE\r\n{tag} OK logout\r\n").as_bytes())
                        .await;
                    return;
                } else {
                    let _ = s.write_all(format!("{tag} OK done\r\n").as_bytes()).await;
                }
            }
        });

        let auth = ImapWireAuth::oauth(USER, TOKEN);
        let result = tokio::time::timeout(
            std::time::Duration::from_secs(10),
            test_imap_with_auth(
                "127.0.0.1",
                port,
                SecurityMode::ImplicitTls,
                Some(pin),
                &auth,
            ),
        )
        .await
        .expect("test_imap_with_auth must not hang");
        let _ = tokio::time::timeout(std::time::Duration::from_secs(3), server).await;

        let (capabilities, mailbox_count, supports_keywords) =
            result.expect("OAuth test-and-save probe succeeds");
        assert!(
            capabilities.iter().any(|c| c.contains("IMAP4")),
            "post-login CAPABILITY read: {capabilities:?}"
        );
        assert_eq!(mailbox_count, 1, "LIST reported INBOX");
        assert!(
            supports_keywords,
            "PERMANENTFLAGS \\* means keywords storable"
        );

        let seen = lines.lock().unwrap().clone();
        assert!(
            seen.iter().any(|l| l.contains("AUTHENTICATE XOAUTH2")),
            "setup probe authenticated via XOAUTH2: {seen:?}"
        );
        assert!(
            !seen.iter().any(|l| l.contains(" LOGIN")),
            "OAuth must not fall back to password LOGIN: {seen:?}"
        );
        let at = seen
            .iter()
            .position(|l| l.contains("AUTHENTICATE"))
            .expect("server saw AUTHENTICATE");
        let payload_line = seen.get(at + 1).expect("SASL payload line");
        use base64::{engine::general_purpose::STANDARD, Engine as _};
        assert_eq!(
            STANDARD.decode(payload_line).expect("valid base64 payload"),
            build_xoauth2_payload(USER, TOKEN).unwrap()
        );
    }
}
