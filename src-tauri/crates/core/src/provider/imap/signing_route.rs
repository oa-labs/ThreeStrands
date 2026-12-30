//! SMTP compatibility only. The certificate organization never authorizes TLS.
use super::{
    send::smtp_endpoint_from_settings,
    smtp::{probe_smtp_certificate, SmtpEndpoint},
    tls::Sha256Fingerprint,
};
use rustls::pki_types::CertificateDer;
use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex},
};

pub const BLOCKED: &str = "Proton Mail Bridge can invalidate S/MIME signatures. Turn off signing for this message or choose another outgoing server.";

#[derive(serde::Serialize, PartialEq, Debug, Clone, Copy)]
#[serde(rename_all = "camelCase")]
pub enum Route {
    Other,
    PossibleBridge,
    ProtonBridge,
}

// An observation applies only to the exact leaf pinned for outgoing mail.
// A shared IMAP/SMTP certificate can populate this during normal sync.
static LEAVES: LazyLock<Mutex<HashMap<String, bool>>> = LazyLock::new(Default::default);

pub(super) fn observe(leaf: &CertificateDer<'_>) -> bool {
    use x509_cert::{der::Decode, Certificate};
    let key = Sha256Fingerprint::of_certificate(leaf).to_hex();
    if let Some(hit) = LEAVES
        .lock()
        .ok()
        .and_then(|cache| cache.get(&key).copied())
    {
        return hit;
    }
    let proton = Certificate::from_der(leaf.as_ref()).is_ok_and(|cert| {
        cert.tbs_certificate()
            .subject()
            .iter()
            .any(|attr| attr.oid.to_string() == "2.5.4.10" && attr.value.value() == b"Proton AG")
    });
    if let Ok(mut cache) = LEAVES.lock() {
        if cache.len() >= 256 {
            cache.clear();
        }
        cache.insert(key, proton);
    }
    proton
}

pub(super) fn local(host: &str) -> bool {
    host.trim_end_matches('.').eq_ignore_ascii_case("localhost")
        || host
            .parse::<std::net::IpAddr>()
            .is_ok_and(|ip| ip.is_loopback())
}

fn known(endpoint: &SmtpEndpoint) -> Option<bool> {
    let key = endpoint.pinned?.to_hex();
    LEAVES.lock().ok()?.get(&key).copied()
}

fn classify(endpoint: &SmtpEndpoint) -> Route {
    if !local(&endpoint.host) {
        return Route::Other;
    }
    if known(endpoint) == Some(true) {
        Route::ProtonBridge
    } else if endpoint.port == 1025 {
        Route::PossibleBridge
    } else {
        Route::Other
    }
}

fn endpoint(db: &crate::db::Database, account: &str) -> Result<Option<SmtpEndpoint>, String> {
    Ok(db
        .imap_account_settings(account)
        .map_err(|e| e.to_string())?
        .and_then(|settings| smtp_endpoint_from_settings(&settings).ok()))
}

pub fn current(db: &crate::db::Database, account: &str) -> Result<Route, String> {
    Ok(endpoint(db, account)?
        .as_ref()
        .map(classify)
        .unwrap_or(Route::Other))
}

pub async fn inspect(
    db: &std::sync::Arc<crate::db::Database>,
    account: &str,
) -> Result<Route, String> {
    let db = db.clone();
    let account = account.to_string();
    let server = crate::run_database_task(move || endpoint(&db, &account))
        .await
        .map_err(|error| error.to_string())?;
    let Some(server) = server else {
        return Ok(Route::Other);
    };
    // Existing profiles may predate this check. Probe only a configured,
    // pinned local SMTP endpoint, without credentials or message content.
    if local(&server.host) && server.pinned.is_some() && known(&server).is_none() {
        let _ = tokio::time::timeout(
            std::time::Duration::from_secs(2),
            probe_smtp_certificate(&server.host, server.port, server.security),
        )
        .await;
    }
    Ok(classify(&server))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_a_local_matching_smtp_leaf_blocks_signing() {
        use rcgen::{CertificateParams, DnType, KeyPair};
        let mut params = CertificateParams::new(vec!["localhost".into()]).unwrap();
        params
            .distinguished_name
            .push(DnType::OrganizationName, "Proton AG");
        let cert = params.self_signed(&KeyPair::generate().unwrap()).unwrap();
        assert!(observe(cert.der()));
        assert!(!observe(&CertificateDer::from(&b"Proton AG"[..])));
        let mut server = SmtpEndpoint {
            host: "127.0.0.1".into(),
            port: 1025,
            security: super::super::settings::SecurityMode::StartTls,
            pinned: None,
        };
        assert_eq!(classify(&server), Route::PossibleBridge);
        server.port = 2025;
        server.pinned = Some(Sha256Fingerprint::of_certificate(cert.der()));
        assert_eq!(classify(&server), Route::ProtonBridge);
        server.host = "smtp.example.org".into();
        assert_eq!(classify(&server), Route::Other);
    }
}
