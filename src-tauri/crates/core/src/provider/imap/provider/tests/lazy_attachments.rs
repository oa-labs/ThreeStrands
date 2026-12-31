use super::*;
use crate::provider::imap::settings::AttachmentDownloadMode;
use base64::{engine::general_purpose::STANDARD as B64, Engine};

fn mixed_email_with_pdf(message_id: &str, subject: &str, pdf_bytes: &[u8]) -> String {
    let pdf_b64 = B64.encode(pdf_bytes);
    let png_b64 = B64.encode(b"\x89PNG\r\n\x1a\nfake");
    format!(
        "Message-ID: {message_id}\r\n\
Date: Mon, 06 Oct 2025 09:00:00 +0000\r\n\
From: alice@example.com\r\n\
To: bob@example.com\r\n\
Subject: {subject}\r\n\
MIME-Version: 1.0\r\n\
Content-Type: multipart/mixed; boundary=\"mix\"\r\n\
\r\n\
--mix\r\n\
Content-Type: multipart/related; boundary=\"rel\"\r\n\
\r\n\
--rel\r\n\
Content-Type: text/html; charset=\"utf-8\"\r\n\
Content-Transfer-Encoding: 7bit\r\n\
\r\n\
<p>Hello {subject} <img src=\"cid:logo@x\"></p>\r\n\
--rel\r\n\
Content-Type: image/png\r\n\
Content-Transfer-Encoding: base64\r\n\
Content-ID: <logo@x>\r\n\
Content-Disposition: inline\r\n\
\r\n\
{png_b64}\r\n\
--rel--\r\n\
--mix\r\n\
Content-Type: application/pdf\r\n\
Content-Transfer-Encoding: base64\r\n\
Content-Disposition: attachment; filename=\"report.pdf\"\r\n\
\r\n\
{pdf_b64}\r\n\
--mix--\r\n"
    )
}

fn smime_signed_email(message_id: &str) -> String {
    format!(
        "Message-ID: {message_id}\r\n\
Date: Mon, 06 Oct 2025 09:00:00 +0000\r\n\
From: alice@example.com\r\n\
Subject: Signed\r\n\
MIME-Version: 1.0\r\n\
Content-Type: multipart/signed; protocol=\"application/pkcs7-signature\"; micalg=sha-256; boundary=\"sig\"\r\n\
\r\n\
--sig\r\n\
Content-Type: text/plain\r\n\
\r\n\
Signed text\r\n\
--sig\r\n\
Content-Type: application/pkcs7-signature; name=\"smime.p7s\"\r\n\
Content-Transfer-Encoding: base64\r\n\
\r\n\
AAEC\r\n\
--sig--\r\n"
    )
}

fn smime_opaque_email(message_id: &str) -> String {
    format!(
        "Message-ID: {message_id}\r\n\
Date: Mon, 06 Oct 2025 09:00:00 +0000\r\n\
From: alice@example.com\r\n\
Subject: Opaque\r\n\
MIME-Version: 1.0\r\n\
Content-Type: application/pkcs7-mime; smime-type=signed-data; name=\"smime.p7m\"\r\n\
Content-Transfer-Encoding: base64\r\n\
\r\n\
AAEC\r\n"
    )
}

fn provider_with_mode(
    mailbox: Arc<Mutex<FakeMailbox>>,
    mode: AttachmentDownloadMode,
) -> (ImapProvider, ImapStateStore) {
    let (mut provider, store) = provider_with(mailbox);
    provider.settings.attachment_download_mode = mode;
    (provider, store)
}

fn assert_all_fetches_are_peek_only(mailbox: &FakeMailbox) {
    for (folder, cmd) in mailbox.fetch_log.lock().unwrap().iter() {
        assert!(
            !cmd.replace("BODY.PEEK[", "").contains("BODY["),
            "non-peek BODY[ issued in {folder}: {cmd}"
        );
    }
}

#[tokio::test]
async fn automatic_mode_fetches_small_whole_and_large_lazily_caching_parts() {
    let pdf = b"%PDF-1.4 lazy-report-bytes";
    let mut mb = FakeMailbox::new(100);
    mb.add(&[], &mixed_email_with_pdf("<small@x>", "Small", pdf));
    mb.folders.get_mut("INBOX").unwrap().add_sized(
        &[],
        &mixed_email_with_pdf("<large@x>", "Large", pdf),
        Some(policy::LAZY_ATTACHMENT_THRESHOLD_BYTES + 1),
    );
    let mailbox = Arc::new(Mutex::new(mb));
    let (provider, store) = provider_with_mode(mailbox.clone(), AttachmentDownloadMode::Automatic);

    provider.inbox_baseline().await.unwrap();

    let small_id = store.location_message_id("INBOX", 100, 1).unwrap().unwrap();
    let large_id = store.location_message_id("INBOX", 100, 2).unwrap().unwrap();

    assert!(provider.cache.get(&small_id).unwrap().is_some());
    assert!(provider.cache.get(&large_id).unwrap().is_none());
    assert!(provider.cache.get_partial(&large_id).unwrap().is_some());
    // Eager inline image was fetched; large PDF was not.
    assert!(provider.cache.has_part(&large_id, "1.1").unwrap());
    assert!(provider.cache.has_part(&large_id, "1.2").unwrap());
    assert!(!provider.cache.has_part(&large_id, "2").unwrap());

    // Fetch the PDF on demand once.
    let commands_before = mailbox.lock().unwrap().fetch_log.lock().unwrap().len();
    let fetched = provider.attachment_bytes(&large_id, "2").await.unwrap();
    assert_eq!(fetched, pdf);
    let commands_after_first = mailbox.lock().unwrap().fetch_log.lock().unwrap().len();
    assert!(commands_after_first > commands_before);
    assert!(provider.cache.has_part(&large_id, "2").unwrap());

    // Second read serves straight from the sidecar part cache (0 IMAP commands).
    let fetched_again = provider.attachment_bytes(&large_id, "2").await.unwrap();
    assert_eq!(fetched_again, pdf);
    assert_eq!(
        mailbox.lock().unwrap().fetch_log.lock().unwrap().len(),
        commands_after_first
    );

    assert_all_fetches_are_peek_only(&mailbox.lock().unwrap());
}

#[tokio::test]
async fn all_mode_fetches_over_threshold_whole_and_falls_back_above_64mib() {
    let pdf = b"%PDF-1.4 all-mode";
    let mut mb = FakeMailbox::new(100);
    mb.folders.get_mut("INBOX").unwrap().add_sized(
        &[],
        &mixed_email_with_pdf("<med@x>", "Medium", pdf),
        Some(policy::LAZY_ATTACHMENT_THRESHOLD_BYTES + 1024),
    );
    mb.folders.get_mut("INBOX").unwrap().add_sized(
        &[],
        &mixed_email_with_pdf("<huge@x>", "Huge", pdf),
        Some(policy::MAX_RAW_MESSAGE_BYTES + 1),
    );
    let mailbox = Arc::new(Mutex::new(mb));
    let (provider, store) = provider_with_mode(mailbox.clone(), AttachmentDownloadMode::All);

    provider.inbox_baseline().await.unwrap();

    let med_id = store.location_message_id("INBOX", 100, 1).unwrap().unwrap();
    let huge_id = store.location_message_id("INBOX", 100, 2).unwrap().unwrap();

    assert!(provider.cache.get(&med_id).unwrap().is_some());
    assert!(provider.cache.get(&huge_id).unwrap().is_none());
    assert!(provider.cache.get_partial(&huge_id).unwrap().is_some());
    assert_eq!(provider.attachment_bytes(&huge_id, "2").await.unwrap(), pdf);
    assert_all_fetches_are_peek_only(&mailbox.lock().unwrap());
}

#[tokio::test]
async fn on_demand_mode_fetches_small_message_lazily_and_fetches_smime_and_broken_bs_whole() {
    let pdf = b"%PDF-1.4 on-demand";
    let mut mb = FakeMailbox::new(100);
    mb.add(&[], &mixed_email_with_pdf("<od@x>", "OnDemand", pdf));
    mb.add(&[], &smime_signed_email("<sig@x>"));
    mb.add(&[], &smime_opaque_email("<op@x>"));
    mb.add(&[], &mixed_email_with_pdf("<nobs@x>", "NoBs", pdf));
    mb.folders.get_mut("INBOX").unwrap().messages[3].omit_bodystructure = true;
    mb.add(&[], &mixed_email_with_pdf("<badbs@x>", "BadBs", pdf));
    // Syntactically valid IMAP BODYSTRUCTURE exceeding MAX_MIME_DEPTH (32).
    let deep_bs = format!(
        "{}(\"TEXT\" \"PLAIN\" NIL NIL NIL \"7BIT\" 1 1){}",
        "(".repeat(policy::MAX_MIME_DEPTH + 1),
        " \"MIXED\")".repeat(policy::MAX_MIME_DEPTH + 1)
    );
    mb.folders.get_mut("INBOX").unwrap().messages[4].corrupt_bodystructure = Some(deep_bs);

    let mailbox = Arc::new(Mutex::new(mb));
    let (provider, store) = provider_with_mode(mailbox.clone(), AttachmentDownloadMode::OnDemand);

    provider.inbox_baseline().await.unwrap();

    let od_id = store.location_message_id("INBOX", 100, 1).unwrap().unwrap();
    let sig_id = store.location_message_id("INBOX", 100, 2).unwrap().unwrap();
    let op_id = store.location_message_id("INBOX", 100, 3).unwrap().unwrap();
    let nobs_id = store.location_message_id("INBOX", 100, 4).unwrap().unwrap();
    let badbs_id = store.location_message_id("INBOX", 100, 5).unwrap().unwrap();

    // Ordinary message in OnDemand mode stays partial until attachment is requested.
    assert!(provider.cache.get_partial(&od_id).unwrap().is_some());
    assert!(!provider.cache.has_part(&od_id, "2").unwrap());
    let msg = provider.fetch_message(&od_id).await.unwrap();
    let norm = crate::mime::normalize(&msg).unwrap();
    let downloadables: Vec<_> = norm.attachments.iter().filter(|a| !a.inline).collect();
    let inlines: Vec<_> = norm.attachments.iter().filter(|a| a.inline).collect();
    assert_eq!(inlines.len(), 1);
    assert!(
        crate::mime::attachment_bytes_from_payload(&msg, &inlines[0].id)
            .unwrap()
            .is_some()
    );
    assert_eq!(downloadables.len(), 1);
    assert_eq!(downloadables[0].filename, "report.pdf");
    assert_eq!(
        crate::mime::attachment_bytes_from_payload(&msg, &downloadables[0].id),
        Ok(None)
    );
    assert_eq!(provider.attachment_bytes(&od_id, "2").await.unwrap(), pdf);

    // S/MIME and missing/corrupt BODYSTRUCTURE all fall back to whole BODY.PEEK[].
    assert!(provider.cache.get(&sig_id).unwrap().is_some());
    assert!(provider.cache.get(&op_id).unwrap().is_some());
    assert!(provider.cache.get(&nobs_id).unwrap().is_some());
    assert!(provider.cache.get(&badbs_id).unwrap().is_some());

    assert_all_fetches_are_peek_only(&mailbox.lock().unwrap());
}
