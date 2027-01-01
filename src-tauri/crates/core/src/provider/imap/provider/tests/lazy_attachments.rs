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

#[tokio::test]
async fn on_demand_batches_bodystructure_and_eager_parts_into_single_fetches() {
    let pdf = b"%PDF-1.4 batch-proof";
    let mut mb = FakeMailbox::new(100);
    for i in 1..=6 {
        mb.add(
            &[],
            &mixed_email_with_pdf(&format!("<batch{i}@x>"), &format!("Batch{i}"), pdf),
        );
    }
    let mailbox = Arc::new(Mutex::new(mb));
    let (provider, store) = provider_with_mode(mailbox.clone(), AttachmentDownloadMode::OnDemand);

    provider.inbox_baseline().await.unwrap();

    // RTT proof, before any on-demand attachment fetch adds its own commands:
    // BODYSTRUCTURE+headers and the eager parts each ran in ONE batched fetch.
    let commands: Vec<String> = mailbox
        .lock()
        .unwrap()
        .fetch_log
        .lock()
        .unwrap()
        .iter()
        .map(|(_, cmd)| cmd.clone())
        .collect();
    let bs_commands: Vec<&String> = commands
        .iter()
        .filter(|cmd| cmd.contains("BODYSTRUCTURE"))
        .collect();
    assert_eq!(
        bs_commands.len(),
        1,
        "BODYSTRUCTURE fetches: {bs_commands:?}"
    );
    assert!(
        bs_commands[0].contains("UID FETCH 1:6"),
        "batched BODYSTRUCTURE fetch: {}",
        bs_commands[0]
    );
    let eager_commands: Vec<&String> = commands
        .iter()
        .filter(|cmd| cmd.contains("BODY.PEEK[1.1]"))
        .collect();
    assert_eq!(eager_commands.len(), 1, "eager fetches: {eager_commands:?}");
    assert!(
        eager_commands[0].contains("UID FETCH 1:6"),
        "batched eager fetch: {}",
        eager_commands[0]
    );
    assert!(eager_commands[0].contains("BODY.PEEK[1.2]"));

    for uid in 1..=6u32 {
        let id = store
            .location_message_id("INBOX", 100, uid as i64)
            .unwrap()
            .unwrap();
        assert!(
            provider.cache.get_partial(&id).unwrap().is_some(),
            "uid {uid}"
        );
        assert!(provider.cache.get(&id).unwrap().is_none(), "uid {uid}");
        assert!(provider.cache.has_part(&id, "1.1").unwrap(), "uid {uid}");
        assert!(provider.cache.has_part(&id, "1.2").unwrap(), "uid {uid}");
        assert!(!provider.cache.has_part(&id, "2").unwrap(), "uid {uid}");
        let partial = provider.cache.get_partial(&id).unwrap().unwrap();
        assert!(
            String::from_utf8_lossy(&partial.parts["1.1"]).contains(&format!("Batch{uid}")),
            "uid {uid} inline html part"
        );
    }

    let first_id = store.location_message_id("INBOX", 100, 1).unwrap().unwrap();
    assert_eq!(
        provider.attachment_bytes(&first_id, "2").await.unwrap(),
        pdf
    );
    assert_all_fetches_are_peek_only(&mailbox.lock().unwrap());
}

fn multipart_single_text_email(
    message_id: &str,
    subject: &str,
    extra_headers: &str,
    encoding_name: &str,
    wire_body: &str,
) -> String {
    format!(
        "Message-ID: {message_id}\r\n\
Date: Mon, 06 Oct 2025 09:00:00 +0000\r\n\
From: alice@example.com\r\n\
Subject: {subject}\r\n\
{extra_headers}MIME-Version: 1.0\r\n\
Content-Type: multipart/mixed; boundary=\"mix\"\r\n\
\r\n\
--mix\r\n\
Content-Type: multipart/alternative; boundary=\"alt\"\r\n\
\r\n\
--alt\r\n\
Content-Type: text/plain; charset=\"utf-8\"\r\n\
Content-Transfer-Encoding: {encoding_name}\r\n\
\r\n\
{wire_body}\r\n\
--alt--\r\n\
--mix--\r\n"
    )
}

fn plain_single_part_email(message_id: &str, subject: &str, body: &str) -> String {
    format!(
        "Message-ID: {message_id}\r\n\
Date: Mon, 06 Oct 2025 09:00:00 +0000\r\n\
From: alice@example.com\r\n\
Subject: {subject}\r\n\
MIME-Version: 1.0\r\n\
Content-Type: text/plain; charset=\"utf-8\"\r\n\
\r\n\
{body}"
    )
}

#[tokio::test]
async fn mixed_batch_decodes_per_uid_and_falls_back_for_smime_missing_and_oversize() {
    let pdf = b"%PDF-1.4 mixed-batch";
    let b64_plain = "Hello base64 world";
    let b64_wire = B64.encode(b64_plain.as_bytes());
    let qp_wire = "Hello=20quoted-printable=20world";
    let qp_plain = "Hello quoted-printable world";
    let sig_raw = smime_signed_email("<sig2@x>");
    let nobs_raw = mixed_email_with_pdf("<nobs2@x>", "NoBs2", pdf);

    let mut mb = FakeMailbox::new(100);
    mb.add(
        &[],
        &multipart_single_text_email("<b64@x>", "Encoded64", "", "base64", &b64_wire),
    );
    mb.add(
        &[],
        &multipart_single_text_email(
            "<qp@x>",
            "EncodedQP",
            "In-Reply-To: <b64@x>\r\nReferences: <b64@x>\r\n",
            "quoted-printable",
            qp_wire,
        ),
    );
    mb.folders.get_mut("INBOX").unwrap().messages[1].sparse_wire_headers = true;
    mb.add(
        &[],
        &plain_single_part_email("<plain@x>", "Plain", "single part body"),
    );
    mb.add(&[], &sig_raw);
    mb.add(&[], &nobs_raw);
    mb.folders.get_mut("INBOX").unwrap().messages[4].omit_bodystructure = true;
    mb.add_sized(
        &[],
        &smime_signed_email("<huge-sig@x>"),
        Some(policy::MAX_RAW_MESSAGE_BYTES + 1),
    );
    let mailbox = Arc::new(Mutex::new(mb));
    let (provider, store) = provider_with_mode(mailbox.clone(), AttachmentDownloadMode::OnDemand);

    provider.inbox_baseline().await.unwrap();

    let ids: Vec<String> = (1..=6u32)
        .map(|uid| {
            store
                .location_message_id("INBOX", 100, uid as i64)
                .unwrap()
                .unwrap()
        })
        .collect();
    let (b64_id, qp_id, plain_id, sig_id, nobs_id, huge_sig_id) =
        (&ids[0], &ids[1], &ids[2], &ids[3], &ids[4], &ids[5]);

    // Same section 1.1, different encodings: each UID decodes with its own.
    let b64_part = provider.cache.get_partial(b64_id).unwrap().unwrap();
    assert!(provider.cache.get(b64_id).unwrap().is_none());
    assert_eq!(
        String::from_utf8_lossy(&b64_part.parts["1.1"]).trim_end(),
        b64_plain
    );
    let qp_part = provider.cache.get_partial(qp_id).unwrap().unwrap();
    assert!(provider.cache.get(qp_id).unwrap().is_none());
    assert_eq!(
        String::from_utf8_lossy(&qp_part.parts["1.1"]).trim_end(),
        qp_plain
    );
    // Single-part message: eager section "1".
    let plain_part = provider.cache.get_partial(plain_id).unwrap().unwrap();
    assert!(provider.cache.get(plain_id).unwrap().is_none());
    assert_eq!(
        String::from_utf8_lossy(&plain_part.parts["1"]).trim_end(),
        "single part body"
    );

    // S/MIME and missing-BODYSTRUCTURE fall back to whole BODY.PEEK[].
    let sig_body = provider.cache.get(sig_id).unwrap().expect("signed full");
    assert_eq!(sig_body.raw, sig_raw.as_bytes());
    assert!(provider.cache.get_partial(sig_id).unwrap().is_none());
    let nobs_body = provider
        .cache
        .get(nobs_id)
        .unwrap()
        .expect("missing-BS full");
    assert_eq!(nobs_body.raw, nobs_raw.as_bytes());
    assert!(provider.cache.get_partial(nobs_id).unwrap().is_none());

    // Oversize S/MIME fallback is skipped cleanly: recorded, never cached.
    assert!(provider.cache.get(huge_sig_id).unwrap().is_none());
    assert!(provider.cache.get_partial(huge_sig_id).unwrap().is_none());

    // Threading headers were populated from the body's headers even though
    // the wire identity pass was sparse for the QP message.
    assert_eq!(
        store.thread_of_message(qp_id).unwrap(),
        store.thread_of_message(b64_id).unwrap()
    );

    assert_all_fetches_are_peek_only(&mailbox.lock().unwrap());
}

#[tokio::test]
async fn omitted_uid_batch_falls_back_to_single_fetches_without_misattribution() {
    use tokio::io::{AsyncBufReadExt as _, AsyncWriteExt as _};

    // (uid, message_id, headers, body). The scripted server omits UID from
    // every FETCH response, batch and single alike.
    let messages: Vec<(u32, String, String, String)> = vec![
        (
            1,
            "<omit1@x>".to_string(),
            "Message-ID: <omit1@x>\r\nSubject: One\r\n\r\n".to_string(),
            "body-one".to_string(),
        ),
        (
            2,
            "<omit2@x>".to_string(),
            "Message-ID: <omit2@x>\r\nSubject: Two\r\n\r\n".to_string(),
            "body-two-longer".to_string(),
        ),
    ];
    let commands = Arc::new(Mutex::new(Vec::<String>::new()));
    let (client, server_stream) = tokio::io::duplex(1 << 16);
    let server_commands = commands.clone();
    let server_messages = messages.clone();
    let server_task = tokio::spawn(async move {
        let mut server = BufReader::new(server_stream);
        server.get_mut().write_all(b"* OK ready\r\n").await.unwrap();
        loop {
            let mut line = String::new();
            if server.read_line(&mut line).await.unwrap() == 0 {
                break;
            }
            let line = line.trim_end().to_string();
            server_commands.lock().unwrap().push(line.clone());
            let Some((tag, rest)) = line.split_once(' ') else {
                continue;
            };
            let upper = rest.to_ascii_uppercase();
            let mut out = String::new();
            if upper.starts_with("UID FETCH") {
                let set_token = rest["UID FETCH ".len()..]
                    .split_whitespace()
                    .next()
                    .unwrap_or("");
                let mut uids: Vec<u32> = Vec::new();
                for part in set_token.split(',') {
                    if let Some((lo, hi)) = part.split_once(':') {
                        if let (Ok(lo), Ok(hi)) = (lo.parse::<u32>(), hi.parse::<u32>()) {
                            uids.extend(lo..=hi);
                        }
                    } else if let Ok(uid) = part.parse::<u32>() {
                        uids.push(uid);
                    }
                }
                for (seq, uid) in uids.iter().enumerate() {
                    let Some((_, _, headers, body)) = server_messages.iter().find(|m| m.0 == *uid)
                    else {
                        continue;
                    };
                    if upper.contains("BODYSTRUCTURE") {
                        out.push_str(&format!(
                            "* {} FETCH (BODYSTRUCTURE (\"TEXT\" \"PLAIN\" (\"CHARSET\" \"UTF-8\") NIL NIL \"7BIT\" {} 1 NIL NIL) BODY[HEADER]<0> {{{}}}\r\n{})\r\n",
                            seq + 1,
                            body.len(),
                            headers.len(),
                            headers
                        ));
                    } else {
                        out.push_str(&format!(
                            "* {} FETCH (BODY[1]<0> {{{}}}\r\n{})\r\n",
                            seq + 1,
                            body.len(),
                            body
                        ));
                    }
                }
            }
            out.push_str(&format!("{tag} OK done\r\n"));
            server.get_mut().write_all(out.as_bytes()).await.unwrap();
        }
    });

    let login = async_imap::Client::new(client)
        .login("user", "password")
        .await
        .unwrap();
    let mut session = crate::provider::imap::session::AsyncImapSession::new(login);
    let store = ImapStateStore::new(Arc::new(Database::open_memory()), "me@example.com");
    let cache = BodyCache::new(store.clone());
    let items: Vec<(u32, String, usize, bool)> = vec![
        (1, "<omit1@x>".to_string(), 16, true),
        (2, "<omit2@x>".to_string(), 24, true),
    ];
    let (cached_ids, threading) = crate::provider::imap::fetch::fetch_partial_batch_or_fallback(
        &mut session,
        &cache,
        &items,
        42,
    )
    .await
    .unwrap();

    assert_eq!(
        cached_ids,
        vec!["<omit1@x>".to_string(), "<omit2@x>".to_string()]
    );
    assert_eq!(
        threading["<omit1@x>"].message_id.as_deref(),
        Some("<omit1@x>")
    );
    assert_eq!(
        threading["<omit2@x>"].message_id.as_deref(),
        Some("<omit2@x>")
    );

    let first = cache.get_partial("<omit1@x>").unwrap().unwrap();
    assert_eq!(first.parts["1"], b"body-one".to_vec());
    assert!(String::from_utf8_lossy(&first.headers).contains("<omit1@x>"));
    let second = cache.get_partial("<omit2@x>").unwrap().unwrap();
    assert_eq!(second.parts["1"], b"body-two-longer".to_vec());
    assert!(String::from_utf8_lossy(&second.headers).contains("<omit2@x>"));

    // Each batch ran once, then fell back to one single-UID fetch per message.
    let recorded = commands.lock().unwrap().clone();
    let bs_count = recorded
        .iter()
        .filter(|cmd| cmd.contains("BODYSTRUCTURE"))
        .count();
    assert_eq!(bs_count, 3, "commands: {recorded:?}");
    let eager_count = recorded
        .iter()
        .filter(|cmd| cmd.contains("BODY.PEEK[1]"))
        .count();
    assert_eq!(eager_count, 3, "commands: {recorded:?}");
    assert!(
        recorded
            .iter()
            .any(|cmd| cmd.contains("UID FETCH 1:2") && cmd.contains("BODYSTRUCTURE")),
        "commands: {recorded:?}"
    );

    drop(session);
    let _ = server_task.await;
}
