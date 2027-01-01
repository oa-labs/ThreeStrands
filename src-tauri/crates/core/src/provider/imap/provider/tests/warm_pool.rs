//! The warm command connection: parking, reuse, eviction and its limits.
//!
//! These drive the real `ManagerSessionSource` and `LeasedSession` over real
//! `AsyncImapSession`s whose wire is a scripted in-memory server, so the
//! commands each connection receives (LOGIN, NOOP, LOGOUT, ...) are visible.

use super::super::super::connection::{
    CommandActivity, ConnectionConfig, ConnectionRole, Dialer, ImapConnectionManager, TlsMode,
};
use super::super::super::policy::{COMMAND_SESSION_IDLE_TIMEOUT, IDLE_COMMAND_TIMEOUT};
use super::super::super::session::{AsyncImapSession, PooledSession};
use super::super::*;
use async_trait::async_trait;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, DuplexStream};

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Normal,
    /// The server closes the connection when it receives NOOP.
    DieOnNoop,
    /// `SELECT` is answered `NO`.
    SelectFails,
    /// `UID SEARCH` is never answered.
    SearchHangs,
}

struct Wire {
    stream: DuplexStream,
    commands: Arc<Mutex<Vec<String>>>,
}

fn wire(mode: Mode) -> Wire {
    let (client, server) = tokio::io::duplex(8192);
    let commands = Arc::new(Mutex::new(Vec::new()));
    let recorded = commands.clone();
    tokio::spawn(async move {
        let mut server = BufReader::new(server);
        server.get_mut().write_all(b"* OK ready\r\n").await.unwrap();
        let mut line = String::new();
        loop {
            line.clear();
            if server.read_line(&mut line).await.unwrap_or(0) == 0 {
                break;
            }
            let command = line.trim().to_string();
            let (tag, rest) = command.split_once(' ').unwrap();
            let name = rest.split_whitespace().next().unwrap().to_ascii_uppercase();
            recorded.lock().unwrap().push(name.clone());
            let reply = match name.as_str() {
                "CAPABILITY" => format!("* CAPABILITY IMAP4rev1\r\n{tag} OK done\r\n"),
                "NOOP" if mode == Mode::DieOnNoop => break,
                "UID" if rest.to_ascii_uppercase().starts_with("UID SEARCH") => match mode {
                    Mode::SearchHangs => continue,
                    _ => format!("* SEARCH 1\r\n{tag} OK done\r\n"),
                },
                "SELECT" if mode == Mode::SelectFails => {
                    format!("{tag} NO [NONEXISTENT] no such mailbox\r\n")
                }
                "LOGOUT" => {
                    let _ = server
                        .get_mut()
                        .write_all(format!("* BYE\r\n{tag} OK logout\r\n").as_bytes())
                        .await;
                    break;
                }
                _ => format!("{tag} OK done\r\n"),
            };
            server.get_mut().write_all(reply.as_bytes()).await.unwrap();
        }
    });
    Wire {
        stream: client,
        commands,
    }
}

struct ScriptedDialer {
    streams: Mutex<VecDeque<DuplexStream>>,
    dials: AtomicUsize,
}

#[async_trait]
impl Dialer for ScriptedDialer {
    async fn dial(
        &self,
        _config: &ConnectionConfig,
        username: &str,
        password: &str,
    ) -> ProviderResult<Box<dyn PooledSession>> {
        self.dials.fetch_add(1, Ordering::SeqCst);
        let stream = self
            .streams
            .lock()
            .unwrap()
            .pop_front()
            .expect("scripted connection");
        let session = async_imap::Client::new(stream)
            .login(username, password)
            .await
            .map_err(|(error, _)| super::super::super::error::map_imap_error(&error))?;
        Ok(Box::new(AsyncImapSession::new(session)))
    }
}

fn config() -> ConnectionConfig {
    ConnectionConfig {
        host: "mail.example.com".into(),
        port: 993,
        tls_mode: TlsMode::Implicit,
        pinned_fingerprint: None,
    }
}

struct Pool {
    manager: ImapConnectionManager,
    dialer: Arc<ScriptedDialer>,
    wires: Vec<Arc<Mutex<Vec<String>>>>,
}

impl Pool {
    fn new(modes: &[Mode]) -> Self {
        let wires: Vec<Wire> = modes.iter().map(|mode| wire(*mode)).collect();
        let commands = wires.iter().map(|wire| wire.commands.clone()).collect();
        let dialer = Arc::new(ScriptedDialer {
            streams: Mutex::new(wires.into_iter().map(|wire| wire.stream).collect()),
            dials: AtomicUsize::new(0),
        });
        Self {
            manager: ImapConnectionManager::new(config()).with_dialer(dialer.clone()),
            dialer,
            wires: commands,
        }
    }

    fn source_for(&self, manager: &ImapConnectionManager, password: &str) -> ManagerSessionSource {
        ManagerSessionSource {
            manager: manager.clone(),
            auth: ImapAuthSource::Password {
                imap_username: "user".into(),
                imap_password: password.into(),
                smtp_username: "user".into(),
                smtp_password: password.into(),
            },
        }
    }

    fn source(&self) -> ManagerSessionSource {
        self.source_for(&self.manager, "secret")
    }

    fn dials(&self) -> usize {
        self.dialer.dials.load(Ordering::SeqCst)
    }

    fn commands(&self, index: usize) -> Vec<String> {
        self.wires[index].lock().unwrap().clone()
    }
}

async fn settle() {
    for _ in 0..20 {
        tokio::task::yield_now().await;
    }
}

#[tokio::test]
async fn a_second_checkout_reuses_the_parked_session_after_a_noop() {
    let pool = Pool::new(&[Mode::Normal]);
    let source = pool.source();
    let mut first = source.open().await.unwrap();
    first.uid_search("ALL").await.unwrap();
    first.logout().await.unwrap();
    drop(first);
    let mut second = source.open().await.unwrap();
    second.uid_search("ALL").await.unwrap();
    drop(second);
    assert_eq!(pool.dials(), 1);
    // One login, one capability probe (the reused session skips it), a NOOP
    // health check, and no LOGOUT: logout() released the session.
    assert_eq!(
        pool.commands(0),
        ["LOGIN", "CAPABILITY", "UID", "NOOP", "UID"]
    );
}

#[tokio::test]
async fn dropping_a_clean_session_parks_it_too() {
    let pool = Pool::new(&[Mode::Normal]);
    let source = pool.source();
    drop(source.open().await.unwrap());
    drop(source.open().await.unwrap());
    assert_eq!(pool.dials(), 1);
    assert_eq!(
        pool.manager.available_slots(),
        1,
        "the parked session keeps its permit"
    );
}

#[tokio::test(start_paused = true)]
async fn an_expired_session_is_logged_out_by_the_reaper_and_a_fresh_one_dialed() {
    let pool = Pool::new(&[Mode::Normal, Mode::Normal]);
    let source = pool.source();
    drop(source.open().await.unwrap());
    tokio::time::sleep(COMMAND_SESSION_IDLE_TIMEOUT + Duration::from_secs(1)).await;
    settle().await;
    assert_eq!(pool.commands(0), ["LOGIN", "CAPABILITY", "LOGOUT"]);
    assert_eq!(
        pool.manager.available_slots(),
        2,
        "the reaper freed the permit"
    );
    drop(source.open().await.unwrap());
    assert_eq!(pool.dials(), 2);
}

#[tokio::test(start_paused = true)]
async fn the_reaper_leaves_a_session_that_was_reused_in_the_meantime() {
    let pool = Pool::new(&[Mode::Normal]);
    let source = pool.source();
    drop(source.open().await.unwrap());
    tokio::time::sleep(COMMAND_SESSION_IDLE_TIMEOUT - Duration::from_secs(10)).await;
    drop(source.open().await.unwrap()); // re-parked with a fresh timer
    tokio::time::sleep(Duration::from_secs(20)).await;
    settle().await;
    assert!(!pool.commands(0).contains(&"LOGOUT".to_string()));
    assert_eq!(pool.dials(), 1);
}

#[tokio::test]
async fn a_changed_password_or_server_never_reuses_the_session() {
    let pool = Pool::new(&[Mode::Normal, Mode::Normal, Mode::Normal]);
    drop(pool.source().open().await.unwrap());
    drop(
        pool.source_for(&pool.manager, "changed")
            .open()
            .await
            .unwrap(),
    );
    assert_eq!(pool.dials(), 2);
    assert!(!pool.commands(0).contains(&"NOOP".to_string()));
    let moved = pool.manager.with_config(ConnectionConfig {
        host: "other.example.com".into(),
        ..config()
    });
    drop(pool.source_for(&moved, "changed").open().await.unwrap());
    assert_eq!(pool.dials(), 3);
    assert_eq!(
        pool.manager.available_slots(),
        1,
        "replaced sessions released their permits"
    );
}

#[tokio::test]
async fn a_failed_noop_redials_once_without_surfacing_an_error() {
    let pool = Pool::new(&[Mode::DieOnNoop, Mode::Normal]);
    let source = pool.source();
    drop(source.open().await.unwrap());
    let mut second = source.open().await.unwrap();
    second.uid_search("ALL").await.unwrap();
    drop(second);
    assert_eq!(pool.dials(), 2);
    assert_eq!(pool.commands(0), ["LOGIN", "CAPABILITY", "NOOP"]);
    assert_eq!(pool.commands(1), ["LOGIN", "CAPABILITY", "UID"]);
}

#[tokio::test]
async fn a_session_whose_call_failed_is_not_parked() {
    let pool = Pool::new(&[Mode::SelectFails, Mode::Normal]);
    let source = pool.source();
    let mut session = source.open().await.unwrap();
    assert!(session.select("Missing").await.is_err());
    session.logout().await.unwrap();
    drop(session);
    assert_eq!(pool.manager.available_slots(), 2, "nothing is parked");
    drop(source.open().await.unwrap());
    assert_eq!(pool.dials(), 2);
}

#[tokio::test(start_paused = true)]
async fn a_session_cut_off_mid_command_is_discarded_not_parked() {
    let pool = Pool::new(&[Mode::SearchHangs, Mode::Normal]);
    let source = pool.source();
    let mut session = source.open().await.unwrap();
    let timed_out = tokio::time::timeout(Duration::from_secs(5), session.uid_search("ALL")).await;
    assert!(
        timed_out.is_err(),
        "the caller's deadline cancelled the call"
    );
    // Even an explicit release must not park a session with a half-read command.
    session.logout().await.unwrap();
    drop(session);
    assert_eq!(pool.manager.available_slots(), 2);
    let mut next = source.open().await.unwrap();
    next.uid_search("ALL").await.unwrap();
    drop(next);
    assert_eq!(pool.dials(), 2);
    assert!(!pool.commands(0).contains(&"NOOP".to_string()));
}

#[tokio::test]
async fn idle_plus_a_parked_command_session_fill_the_cap_and_commands_still_run() {
    let pool = Pool::new(&[Mode::Normal]);
    let source = pool.source();
    let idle = pool.manager.reserve(ConnectionRole::Idle).await;
    drop(source.open().await.unwrap());
    assert_eq!(pool.manager.available_slots(), 0);
    // A new command checkout reuses the parked session instead of waiting for
    // a third permit.
    let mut reused = tokio::time::timeout(Duration::from_secs(1), source.open())
        .await
        .expect("reuse needs no new permit")
        .unwrap();
    reused.uid_search("ALL").await.unwrap();
    assert_eq!(pool.dials(), 1);
    // Command role exclusivity: a second concurrent command waits.
    let queued = tokio::time::timeout(Duration::from_millis(50), source.open()).await;
    assert!(queued.is_err());
    drop(reused);
    drop(idle);
}

#[tokio::test]
async fn a_credential_rejection_closes_the_parked_session() {
    let pool = Pool::new(&[Mode::Normal]);
    drop(pool.source().open().await.unwrap());
    assert_eq!(pool.manager.available_slots(), 1);
    pool.manager
        .note_error(&ProviderError::ReauthenticationRequired("rejected".into()));
    assert_eq!(pool.manager.available_slots(), 2);
}

#[tokio::test(start_paused = true)]
async fn writes_and_inbox_examines_on_the_command_session_are_stamped() {
    let pool = Pool::new(&[Mode::Normal]);
    let activity: Arc<CommandActivity> = pool.manager.activity();
    let source = pool.source();
    let mut session = source.open().await.unwrap();
    assert!(activity.last_write_at().is_none());
    session.examine("Archive").await.unwrap();
    assert!(
        activity.last_inbox_examine_at().is_none(),
        "only INBOX counts"
    );
    tokio::time::sleep(Duration::from_secs(1)).await;
    let before = tokio::time::Instant::now();
    session.examine("inbox").await.unwrap();
    assert_eq!(activity.last_inbox_examine_at(), Some(before));
    tokio::time::sleep(Duration::from_secs(1)).await;
    session.create_mailbox("Later").await.unwrap();
    assert_eq!(activity.last_write_at(), Some(tokio::time::Instant::now()));
    let _ = IDLE_COMMAND_TIMEOUT;
}
