//! A scripted TLS SMTP server that, per test, injects a failure at a chosen
//! phase AND records the exact command lines and body bytes it received.
//! Every delivery test asserts BOTH the outcome class (Accepted /
//! NotDelivered / Unknown) and what reached the wire, so a test can never
//! pass vacuously.

use crate::provider::imap::tls::Sha256Fingerprint;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpListener;

/// How long the `Slow*` scripts hold a reply back. Tests pick timeouts around
/// it: longer than the connect timeout, shorter than the command and
/// final-reply timeouts.
pub(crate) const SLOW_REPLY_DELAY: Duration = Duration::from_millis(1200);

// ---------------------------------------------------------------------------
// Scripted fake SMTP server.
// ---------------------------------------------------------------------------

/// What the fake server should do, chosen per test. Each variant injects at a
/// distinct phase.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Script {
    /// Full happy path, 250 to everything, 250 final.
    Accept,
    /// STARTTLS mode but the EHLO before TLS does NOT advertise STARTTLS.
    NoStartTls,
    /// 535 on AUTH.
    Reject535Auth,
    /// 553 on MAIL FROM.
    Reject553MailFrom,
    /// 550 on every RCPT.
    Reject550Rcpt,
    /// 550 on the SECOND of two RCPTs (first ok).
    Reject550SecondRcpt,
    /// 450 (transient) on the first RCPT.
    Reject450Rcpt,
    /// Drop the connection right after RCPT ok, before answering DATA's 354.
    DropBefore354,
    /// 554 reply to DATA (before 354).
    Reject554ToData,
    /// 354, then drop mid-body (close before the terminator).
    DropMidBody,
    /// 354, full body received, then drop with NO reply.
    DropAfterDot,
    /// 354, full body received, then never reply (stall).
    StallAfterDot,
    /// 354, then stop reading so the client's body write hits backpressure.
    StallDuringBody,
    /// Advertise and accept only SASL PLAIN.
    PlainOnly,
    /// 354, full body received, 451 transient final reply.
    Reject451Final,
    /// 354, full body received, 554 permanent final reply.
    Reject554Final,
    /// A multi-line 250 final reply (continuation lines).
    MultilineFinal,
    /// A garbage / non-numeric reply line after the body (protocol error).
    GarbageFinal,
    /// A final reply whose text carries CR/LF/control characters to sanitise.
    ControlCharsFinal,
    /// A very long final reply line (text capped).
    VeryLongFinal,
    /// 250 success, used by implicit-TLS tests.
    AcceptImplicit,
    /// MAIL FROM is answered 250 only after a delay longer than the CONNECT
    /// timeout but shorter than the COMMAND timeout (review: the command
    /// timeout must govern envelope commands, not the connect timeout).
    SlowMailFrom,
    /// The final 250 arrives after a delay longer than the CONNECT and
    /// COMMAND timeouts but shorter than the FINAL-REPLY timeout (a slow but
    /// legitimate MTA must be Accepted, not reported "may have been sent").
    SlowFinal,
    /// A non-2xx/4xx/5xx final reply (a stray 354) after the body: the server
    /// has not given a verdict, so this must be Unknown, never definite.
    Odd3xxFinal,
}

pub(crate) struct FakeSmtp {
    pub port: u16,
    pub pin: Sha256Fingerprint,
    log: Arc<Mutex<Vec<String>>>,
    body: Arc<Mutex<Vec<u8>>>,
}

impl FakeSmtp {
    pub fn commands(&self) -> Vec<String> {
        self.log.lock().unwrap().clone()
    }
    pub fn body_bytes(&self) -> Vec<u8> {
        self.body.lock().unwrap().clone()
    }
    pub fn saw(&self, needle: &str) -> bool {
        self.commands().iter().any(|l| l.contains(needle))
    }
    pub fn saw_prefix(&self, prefix: &str) -> bool {
        self.commands()
            .iter()
            .any(|l| l.to_ascii_uppercase().starts_with(prefix))
    }
}

/// Start a scripted TLS SMTP server. `implicit` = implicit TLS (wrap socket
/// first); otherwise STARTTLS. Returns once it is listening.
pub(crate) async fn start(script: Script, implicit: bool) -> FakeSmtp {
    start_with_org(script, implicit, None).await
}

pub(crate) async fn start_with_org(script: Script, implicit: bool, org: Option<&str>) -> FakeSmtp {
    let server = crate::test_util::self_signed_with_org("127.0.0.1", org);
    let (acceptor, pin) = (server.acceptor, server.fingerprint);
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let log = Arc::new(Mutex::new(Vec::new()));
    let body = Arc::new(Mutex::new(Vec::new()));
    let log2 = log.clone();
    let body2 = body.clone();
    tokio::spawn(async move {
        let (tcp, _) = match listener.accept().await {
            Ok(v) => v,
            Err(_) => return,
        };
        if implicit {
            let Ok(tls) = acceptor.accept(tcp).await else {
                return;
            };
            run_session(tls, script, log2, body2, true).await;
        } else {
            // STARTTLS: greet, read EHLO, advertise (or not) STARTTLS, read
            // STARTTLS, upgrade, then run the TLS session.
            let mut tcp = tcp;
            if tcp.write_all(b"220 fake ready\r\n").await.is_err() {
                return;
            }
            // Read EHLO (plaintext).
            let mut reader = BufReader::new(&mut tcp);
            let mut line = String::new();
            if reader.read_line(&mut line).await.unwrap_or(0) == 0 {
                return;
            }
            log2.lock().unwrap().push(line.trim_end().to_string());
            drop(reader);
            if script == Script::NoStartTls {
                // Advertise AUTH but NOT STARTTLS; mail-send must refuse.
                let _ = tcp.write_all(b"250-fake\r\n250 AUTH PLAIN LOGIN\r\n").await;
                // The client should give up here (MissingStartTls); drain.
                let mut buf = [0u8; 64];
                let _ = tcp.read(&mut buf).await;
                return;
            }
            let _ = tcp.write_all(b"250-fake\r\n250 STARTTLS\r\n").await;
            // Read STARTTLS.
            let mut reader = BufReader::new(&mut tcp);
            line.clear();
            if reader.read_line(&mut line).await.unwrap_or(0) == 0 {
                return;
            }
            log2.lock().unwrap().push(line.trim_end().to_string());
            drop(reader);
            let _ = tcp.write_all(b"220 go ahead\r\n").await;
            let Ok(tls) = acceptor.accept(tcp).await else {
                return;
            };
            run_session(tls, script, log2, body2, false).await;
        }
    });
    FakeSmtp {
        port,
        pin,
        log,
        body,
    }
}

/// Drive the SMTP conversation over the (already TLS) stream per the script.
async fn run_session<S>(
    stream: S,
    script: Script,
    log: Arc<Mutex<Vec<String>>>,
    body: Arc<Mutex<Vec<u8>>>,
    greet: bool,
) where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
{
    let mut s = BufReader::new(stream);
    if greet && s.write_all(b"220 fake ready\r\n").await.is_err() {
        return;
    }
    let mut rcpt_seen = 0usize;
    let mut line = String::new();
    loop {
        line.clear();
        let n = match s.read_line(&mut line).await {
            Ok(n) => n,
            Err(_) => return,
        };
        if n == 0 {
            return;
        }
        let trimmed = line.trim_end().to_string();
        log.lock().unwrap().push(trimmed.clone());
        let up = trimmed.to_ascii_uppercase();
        if up.starts_with("EHLO") {
            if script == Script::PlainOnly {
                let _ = s.write_all(b"250-fake\r\n250 AUTH PLAIN\r\n").await;
            } else {
                let _ = s
                    .write_all(b"250-fake\r\n250-AUTH PLAIN LOGIN\r\n250 8BITMIME\r\n")
                    .await;
            }
        } else if up.starts_with("AUTH") {
            // mail-send sends AUTH PLAIN with the SASL payload inline, or
            // LOGIN. Accept either; reply per script.
            if script == Script::Reject535Auth {
                let _ = s.write_all(b"535 5.7.8 bad credentials\r\n").await;
                // The client aborts; drain and close.
                return;
            }
            // AUTH LOGIN needs two 334 challenges; AUTH PLAIN finishes at once.
            if up.starts_with("AUTH LOGIN") {
                if script == Script::PlainOnly {
                    let _ = s
                        .write_all(b"504 unsupported authentication mechanism\r\n")
                        .await;
                    return;
                }
                let _ = s.write_all(b"334 VXNlcm5hbWU6\r\n").await;
                // username
                line.clear();
                if s.read_line(&mut line).await.unwrap_or(0) == 0 {
                    return;
                }
                let _ = s.write_all(b"334 UGFzc3dvcmQ6\r\n").await;
                // password
                line.clear();
                if s.read_line(&mut line).await.unwrap_or(0) == 0 {
                    return;
                }
                let _ = s.write_all(b"235 2.7.0 authenticated\r\n").await;
            } else {
                // AUTH PLAIN (inline).
                let _ = s.write_all(b"235 2.7.0 authenticated\r\n").await;
            }
        } else if up.starts_with("MAIL FROM") {
            if script == Script::Reject553MailFrom {
                let _ = s.write_all(b"553 5.7.1 sender address rejected\r\n").await;
            } else if script == Script::SlowMailFrom {
                tokio::time::sleep(SLOW_REPLY_DELAY).await;
                let _ = s.write_all(b"250 2.1.0 ok\r\n").await;
            } else {
                let _ = s.write_all(b"250 2.1.0 ok\r\n").await;
            }
        } else if up.starts_with("RCPT TO") {
            rcpt_seen += 1;
            match script {
                Script::Reject450Rcpt => {
                    let _ = s.write_all(b"450 4.2.1 mailbox busy, try later\r\n").await;
                }
                Script::Reject550Rcpt => {
                    let _ = s.write_all(b"550 5.1.1 no such user\r\n").await;
                }
                Script::Reject550SecondRcpt if rcpt_seen == 2 => {
                    let _ = s.write_all(b"550 5.1.1 no such user\r\n").await;
                }
                _ => {
                    let _ = s.write_all(b"250 2.1.5 ok\r\n").await;
                }
            }
        } else if up == "DATA" {
            match script {
                Script::DropBefore354 => return,
                Script::Reject554ToData => {
                    let _ = s.write_all(b"554 5.7.1 rejected before data\r\n").await;
                    continue;
                }
                _ => {
                    let _ = s.write_all(b"354 end with <CRLF>.<CRLF>\r\n").await;
                }
            }
            if script == Script::StallDuringBody {
                tokio::time::sleep(Duration::from_secs(60)).await;
                return;
            }
            // Read the body until the terminating "\r\n.\r\n", recording bytes.
            let mut collected: Vec<u8> = Vec::new();
            let mut buf = [0u8; 256];
            loop {
                let m = match s.read(&mut buf).await {
                    Ok(m) => m,
                    Err(_) => return,
                };
                if m == 0 {
                    // EOF mid-body.
                    *body.lock().unwrap() = collected;
                    return;
                }
                collected.extend_from_slice(&buf[..m]);
                if script == Script::DropMidBody && collected.len() >= 8 {
                    *body.lock().unwrap() = collected;
                    return; // vanish before the terminator
                }
                if collected.ends_with(b"\r\n.\r\n") || collected == b".\r\n" {
                    break;
                }
            }
            *body.lock().unwrap() = collected;
            match script {
                Script::DropAfterDot => return,
                Script::StallAfterDot => {
                    tokio::time::sleep(Duration::from_secs(3600)).await;
                    return;
                }
                Script::SlowFinal => {
                    tokio::time::sleep(SLOW_REPLY_DELAY).await;
                    let _ = s.write_all(b"250 2.0.0 accepted late\r\n").await;
                }
                Script::Odd3xxFinal => {
                    let _ = s.write_all(b"354 unexpected continuation\r\n").await;
                }
                Script::Reject451Final => {
                    let _ = s.write_all(b"451 4.3.0 try again later\r\n").await;
                }
                Script::Reject554Final => {
                    let _ = s.write_all(b"554 5.7.1 message rejected as spam\r\n").await;
                }
                Script::MultilineFinal => {
                    let _ = s
                        .write_all(b"250-queued\r\n250-still going\r\n250 2.0.0 accepted\r\n")
                        .await;
                }
                Script::GarbageFinal => {
                    let _ = s.write_all(b"not an smtp reply at all\r\n").await;
                }
                Script::ControlCharsFinal => {
                    // Embedded control chars in the (final) reply text.
                    let _ = s
                        .write_all(b"250 2.0.0 ok\x01\x02 done\twith\x07bells\r\n")
                        .await;
                }
                Script::VeryLongFinal => {
                    let mut long = b"250 2.0.0 ".to_vec();
                    long.extend(std::iter::repeat_n(b'x', 4000));
                    long.extend_from_slice(b"\r\n");
                    let _ = s.write_all(&long).await;
                }
                _ => {
                    let _ = s
                        .write_all(b"250 2.0.0 message accepted for delivery\r\n")
                        .await;
                }
            }
        } else if up == "RSET" {
            let _ = s.write_all(b"250 2.0.0 reset\r\n").await;
        } else if up == "QUIT" {
            let _ = s.write_all(b"221 2.0.0 bye\r\n").await;
            return;
        } else {
            let _ = s.write_all(b"250 ok\r\n").await;
        }
    }
}
