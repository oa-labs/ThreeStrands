//! Linux single-instance lock + Unix socket forwarding (also unit-tested on
//! macOS, where the Unix socket semantics are the same).

use std::{
    fs::{self, DirBuilder, File, OpenOptions, TryLockError},
    io::{self, Read, Write},
    os::unix::{
        fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt},
        net::{UnixListener, UnixStream},
    },
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
    thread,
    time::{Duration, Instant},
};

#[cfg(target_os = "linux")]
use tauri::{AppHandle, Manager, RunEvent, Runtime};

const MAX_PAYLOAD_BYTES: usize = 1024 * 1024;
const ACK_BYTE: u8 = 1;
const FRAME_TIMEOUT: Duration = Duration::from_secs(5);
const CONNECT_ATTEMPTS: u32 = 40;
const CONNECT_INTERVAL: Duration = Duration::from_millis(25);
const MAX_IN_FLIGHT: usize = 16;
const SOCKET_PATH_LIMIT: usize = 100;

#[cfg(target_os = "linux")]
struct UnixSocketCleanup(PathBuf);

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
enum UnixClaim {
    First(UnixDoor),
    Delivered,
    /// The lock or directory could not be used to tell whether an instance is
    /// running (e.g. unsupported filesystem or permissions). Fail open like
    /// the old plugin did when no session bus was reachable.
    Unavailable(io::Error),
}

#[cfg(target_os = "linux")]
pub(super) fn init_linux<R, F>(callback: F) -> tauri::plugin::TauriPlugin<R>
where
    R: Runtime,
    F: Fn(&AppHandle<R>, Vec<String>, String) + Send + Sync + 'static,
{
    tauri::plugin::Builder::new("single-instance")
        .setup(move |app, _api| {
            let stem = socket_stem(&app.config().identifier);
            let cwd = std::env::current_dir()
                .map(|path| path.to_string_lossy().into_owned())
                .unwrap_or_default();
            let args: Vec<String> = std::env::args_os()
                .map(|arg| arg.to_string_lossy().into_owned())
                .collect();
            let payload = encode_launch(&cwd, &args);
            let dir = socket_dir();
            let dir = match dir {
                Ok(dir) => dir,
                Err(error) => {
                    log::warn!("single-instance: socket directory unavailable ({error}), launching normally");
                    return Ok(());
                }
            };
            match claim_in(&dir, &stem, &payload) {
                Ok(UnixClaim::Delivered) => {
                    app.cleanup_before_exit();
                    std::process::exit(0);
                }
                Ok(UnixClaim::First(door)) => {
                    if let Some(socket_path) = door.socket_path.as_ref() {
                        app.manage(UnixSocketCleanup(socket_path.clone()));
                    }
                    let handle = app.clone();
                    door.listen(move |cwd, args| callback(&handle, args, cwd));
                    Ok(())
                }
                Ok(UnixClaim::Unavailable(error)) => {
                    log::warn!("single-instance: instance check unavailable ({error}), launching normally");
                    Ok(())
                }
                Err(error) => {
                    // Another instance holds the lock, so opening a second copy
                    // over the same SQLite database is not safe.
                    Err(format!("another ThreeStrands instance is running but launch forwarding failed: {error}")
                        .into())
                }
            }
        })
        .on_event(|app, event| {
            if let RunEvent::Exit = event {
                if let Some(cleanup) = app.try_state::<UnixSocketCleanup>() {
                    let _ = fs::remove_file(&cleanup.0);
                }
            }
        })
        .build()
}

/// Deterministic, path-safe socket/lock basename derived from the bundle id.
fn socket_stem(identifier: &str) -> String {
    let stem: String = identifier
        .chars()
        .take(64)
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || matches!(ch, '.' | '-' | '_') {
                ch
            } else {
                '_'
            }
        })
        .collect();
    if valid_stem(&stem) {
        stem
    } else {
        "threestrands".into()
    }
}

fn valid_stem(stem: &str) -> bool {
    let mut bytes = stem.bytes();
    let Some(first) = bytes.next() else {
        return false;
    };
    first.is_ascii_alphanumeric()
        && stem.len() <= 64
        && bytes.all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
}

/// NUL-separated `cwd` then `args` — NUL cannot occur in OS arguments or paths,
/// so empty arguments and separator characters round-trip exactly.
fn encode_launch(cwd: &str, args: &[String]) -> Vec<u8> {
    let mut out = Vec::with_capacity(cwd.len() + args.iter().map(|a| a.len() + 1).sum::<usize>());
    out.extend_from_slice(cwd.as_bytes());
    for arg in args {
        out.push(0);
        out.extend_from_slice(arg.as_bytes());
    }
    out
}

fn decode_launch(bytes: &[u8]) -> Option<(String, Vec<String>)> {
    if bytes.is_empty() {
        return None;
    }
    let mut parts = bytes.split(|b| *b == 0).map(String::from_utf8_lossy);
    let cwd = parts.next()?.into_owned();
    let args = parts.map(|part| part.into_owned()).collect();
    Some((cwd, args))
}

#[cfg(target_os = "linux")]
fn socket_dir() -> io::Result<PathBuf> {
    if let Some(runtime) = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
    {
        if is_private_dir(&runtime) {
            return Ok(runtime);
        }
    }
    // SAFETY: geteuid has no preconditions and never fails.
    let euid = unsafe { libc::geteuid() };
    let dir = std::env::temp_dir().join(format!("threestrands-si-{euid}"));
    DirBuilder::new().recursive(true).mode(0o700).create(&dir)?;
    if !is_private_dir(&dir) {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!("{} is not a private per-user directory", dir.display()),
        ));
    }
    Ok(dir)
}

fn is_private_dir(dir: &Path) -> bool {
    // SAFETY: geteuid has no preconditions and never fails.
    let euid = unsafe { libc::geteuid() };
    fs::metadata(dir).is_ok_and(|meta| {
        meta.is_dir() && meta.uid() == euid && meta.permissions().mode() & 0o077 == 0
    })
}

fn socket_path(dir: &Path, stem: &str) -> PathBuf {
    dir.join(format!("{stem}.sock"))
}

fn open_lock_file(dir: &Path, stem: &str) -> io::Result<File> {
    OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC)
        .open(dir.join(format!("{stem}.lock")))
}

/// Acquires the singleton lock, or forwards to the running holder of the lock.
/// `Err` means a lock holder exists but did not accept the launch — callers must
/// not open a second instance over the same database in that case.
fn claim_in(dir: &Path, stem: &str, payload: &[u8]) -> Result<UnixClaim, io::Error> {
    if !valid_stem(stem) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid instance name",
        ));
    }
    if payload.is_empty() || payload.len() > MAX_PAYLOAD_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid launch payload size",
        ));
    }
    let lock = match open_lock_file(dir, stem) {
        Ok(lock) => lock,
        Err(error) => return Ok(UnixClaim::Unavailable(error)),
    };
    let socket = socket_path(dir, stem);
    if socket.as_os_str().as_encoded_bytes().len() >= SOCKET_PATH_LIMIT {
        return Ok(UnixClaim::Unavailable(io::Error::new(
            io::ErrorKind::InvalidInput,
            "instance socket path too long",
        )));
    }
    match lock.try_lock() {
        Ok(()) => {
            let _ = fs::remove_file(&socket);
            let listener = match UnixListener::bind(&socket) {
                Ok(listener) => listener,
                Err(error) => return Ok(UnixClaim::Unavailable(error)),
            };
            if let Err(error) = fs::set_permissions(&socket, fs::Permissions::from_mode(0o600)) {
                return Ok(UnixClaim::Unavailable(error));
            }
            Ok(UnixClaim::First(UnixDoor {
                lock: Some(lock),
                listener: Some(listener),
                socket_path: Some(socket),
            }))
        }
        Err(TryLockError::WouldBlock) => {
            forward_to(&socket, payload)?;
            Ok(UnixClaim::Delivered)
        }
        Err(TryLockError::Error(error)) => Ok(UnixClaim::Unavailable(error)),
    }
}

struct UnixDoor {
    lock: Option<File>,
    listener: Option<UnixListener>,
    socket_path: Option<PathBuf>,
}

impl UnixDoor {
    fn listen<F>(mut self, handler: F)
    where
        F: Fn(String, Vec<String>) + Send + Sync + 'static,
    {
        let Some(listener) = self.listener.take() else {
            return;
        };
        let Some(lock) = self.lock.take() else {
            return;
        };
        // Move ownership out so dropping this door husk does not unlink a
        // socket the listener thread is still serving. Bind the guard inside
        // the thread closure so both are moved onto and kept by this thread.
        let socket_path = self.socket_path.take();
        let handler = Arc::new(handler);
        let active = Arc::new(AtomicUsize::new(0));
        thread::spawn(move || {
            let _guard = (lock, socket_path);
            for stream in listener.incoming() {
                match stream {
                    Ok(stream) => {
                        if active
                            .fetch_update(Ordering::SeqCst, Ordering::SeqCst, |count| {
                                (count < MAX_IN_FLIGHT).then(|| count + 1)
                            })
                            .is_err()
                        {
                            // Overload cap: drop immediately rather than queue.
                            continue;
                        }
                        let handler = Arc::clone(&handler);
                        let active = Arc::clone(&active);
                        thread::spawn(move || {
                            let _slot = InFlightSlot(active);
                            serve_stream(stream, handler.as_ref());
                        });
                    }
                    Err(_) => thread::sleep(Duration::from_millis(50)),
                }
            }
        });
    }
}

impl Drop for UnixDoor {
    fn drop(&mut self) {
        if let Some(path) = &self.socket_path {
            let _ = fs::remove_file(path);
        }
    }
}

struct InFlightSlot(Arc<AtomicUsize>);

impl Drop for InFlightSlot {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

fn serve_stream(mut stream: UnixStream, handler: &dyn Fn(String, Vec<String>)) {
    let deadline = Instant::now() + FRAME_TIMEOUT;
    let mut header = [0u8; 4];
    if !read_exact_until(&mut stream, &mut header, deadline) {
        return;
    }
    let len = u32::from_le_bytes(header) as usize;
    if len == 0 || len > MAX_PAYLOAD_BYTES {
        return;
    }
    let mut payload = vec![0u8; len];
    if !read_exact_until(&mut stream, &mut payload, deadline) {
        return;
    }
    let Some((cwd, args)) = decode_launch(&payload) else {
        return;
    };
    handler(cwd, args);
    let _ = stream.set_write_timeout(Some(Duration::from_secs(1)));
    let _ = stream.write_all(&[ACK_BYTE]);
    let _ = stream.flush();
}

fn read_exact_until(stream: &mut UnixStream, mut buf: &mut [u8], deadline: Instant) -> bool {
    while !buf.is_empty() {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return false;
        }
        if stream
            .set_read_timeout(Some(remaining.min(Duration::from_millis(500))))
            .is_err()
        {
            return false;
        }
        match stream.read(buf) {
            Ok(0) => return false,
            Ok(read) => buf = &mut buf[read..],
            Err(error)
                if error.kind() == io::ErrorKind::Interrupted
                    || error.kind() == io::ErrorKind::WouldBlock
                    || error.kind() == io::ErrorKind::TimedOut => {}
            Err(_) => return false,
        }
    }
    true
}

fn forward_to(socket: &Path, payload: &[u8]) -> io::Result<()> {
    if payload.is_empty() || payload.len() > MAX_PAYLOAD_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid launch payload size",
        ));
    }
    let mut attempts = 0;
    let mut stream = loop {
        match UnixStream::connect(socket) {
            Ok(stream) => break stream,
            Err(error) => {
                if attempts >= CONNECT_ATTEMPTS {
                    return Err(error);
                }
                attempts += 1;
                thread::sleep(CONNECT_INTERVAL);
            }
        }
    };
    stream.set_write_timeout(Some(FRAME_TIMEOUT))?;
    let len = u32::try_from(payload.len())
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "launch payload too large"))?;
    stream.write_all(&len.to_le_bytes())?;
    stream.write_all(payload)?;
    stream.flush()?;
    // Only report delivery after the primary accepted and handled the launch.
    let mut ack = [0u8; 1];
    if !read_exact_until(&mut stream, &mut ack, Instant::now() + FRAME_TIMEOUT) || ack != [ACK_BYTE]
    {
        return Err(io::Error::new(
            io::ErrorKind::UnexpectedEof,
            "first instance did not acknowledge the launch",
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{
        atomic::{AtomicBool, Ordering},
        mpsc,
    };

    #[test]
    fn codec_round_trips_cwd_and_arguments_exactly() {
        for (cwd, args) in [
            ("/home/user", vec!["threestrands".to_string()]),
            (
                "/work/dir with spaces",
                vec![
                    "threestrands".to_string(),
                    "".to_string(),
                    "a|b".to_string(),
                    "invite.ics".to_string(),
                    "héllo 🌍".to_string(),
                ],
            ),
            ("", vec!["".to_string()]),
        ] {
            let (decoded_cwd, decoded_args) = decode_launch(&encode_launch(cwd, &args)).unwrap();
            assert_eq!(decoded_cwd, cwd);
            assert_eq!(decoded_args, args);
        }
        assert!(decode_launch(&[]).is_none());
        // Invalid UTF-8 from a local client is replaced lossily, never panics.
        let (_, args) = decode_launch(b"/cwd\0\xff\xfe").unwrap();
        assert_eq!(args.len(), 1);
    }

    #[test]
    fn first_instance_receives_second_launch_after_accepting_it() {
        let dir = tempfile::tempdir().unwrap();
        let Ok(UnixClaim::First(door)) = claim_in(dir.path(), "app", b"ignored") else {
            panic!("expected first instance");
        };
        let (tx, rx) = mpsc::channel();
        door.listen(move |cwd, args| {
            let _ = tx.send((cwd, args));
        });

        let cwd = "/some/cwd with spaces";
        let args = vec![
            "threestrands".to_string(),
            "invite.ics".to_string(),
            "mailto:person@example.com?subject=a|b".to_string(),
            "".to_string(),
        ];
        let claim = claim_in(dir.path(), "app", &encode_launch(cwd, &args));
        assert!(matches!(claim, Ok(UnixClaim::Delivered)));
        let (got_cwd, got_args) = rx.recv_timeout(Duration::from_secs(2)).unwrap();
        assert_eq!(got_cwd, cwd);
        assert_eq!(got_args, args);
    }

    #[test]
    fn sender_waits_for_handler_before_reporting_delivered() {
        let dir = tempfile::tempdir().unwrap();
        let Ok(UnixClaim::First(door)) = claim_in(dir.path(), "app", b"ignored") else {
            panic!("expected first instance");
        };
        let handled = Arc::new(AtomicBool::new(false));
        let handled_in_handler = Arc::clone(&handled);
        door.listen(move |_, _| {
            thread::sleep(Duration::from_millis(150));
            handled_in_handler.store(true, Ordering::SeqCst);
        });
        assert!(matches!(
            claim_in(dir.path(), "app", b"/cwd\0args"),
            Ok(UnixClaim::Delivered)
        ));
        assert!(handled.load(Ordering::SeqCst));
    }

    #[test]
    fn stale_socket_from_crashed_instance_is_replaced_under_lock() {
        let dir = tempfile::tempdir().unwrap();
        let stale = socket_path(dir.path(), "app");
        drop(UnixListener::bind(&stale).unwrap());
        assert!(stale.exists());

        let first = claim_in(dir.path(), "app", b"/cwd\0a");
        assert!(matches!(first, Ok(UnixClaim::First(_))));
        drop(first);
        assert!(!stale.exists(), "dropping door removes its socket file");
        assert!(matches!(
            claim_in(dir.path(), "app", b"/cwd\0a"),
            Ok(UnixClaim::First(_))
        ));
    }

    #[test]
    fn held_lock_with_unreachable_socket_fails_closed() {
        let dir = tempfile::tempdir().unwrap();
        let lock = open_lock_file(dir.path(), "app").unwrap();
        lock.try_lock().unwrap();
        let result = claim_in(dir.path(), "app", b"/cwd\0a");
        assert!(
            result.is_err(),
            "must not launch a second instance over the DB"
        );
    }

    #[test]
    fn unavailable_lock_directory_fails_open() {
        let dir = tempfile::tempdir().unwrap();
        let file_path = dir.path().join("not-a-dir");
        fs::write(&file_path, b"x").unwrap();
        assert!(matches!(
            claim_in(&file_path, "app", b"/cwd\0a"),
            Ok(UnixClaim::Unavailable(_))
        ));
    }

    #[test]
    fn oversized_or_unfinished_frames_never_block_or_kill_listener() {
        let dir = tempfile::tempdir().unwrap();
        let Ok(UnixClaim::First(door)) = claim_in(dir.path(), "app", b"ignored") else {
            panic!("expected first instance");
        };
        let delivered = Arc::new(AtomicUsize::new(0));
        let count = Arc::clone(&delivered);
        door.listen(move |_, _| {
            count.fetch_add(1, Ordering::SeqCst);
        });

        let sock = socket_path(dir.path(), "app");
        // Oversized declared length is rejected immediately without allocation.
        let mut bad = UnixStream::connect(&sock).unwrap();
        bad.write_all(&((MAX_PAYLOAD_BYTES as u32) + 1).to_le_bytes())
            .unwrap();
        drop(bad);
        // Truncated frame closes early and is ignored.
        let mut short = UnixStream::connect(&sock).unwrap();
        short.write_all(&100u32.to_le_bytes()).unwrap();
        short.write_all(b"tiny").unwrap();
        drop(short);

        assert!(matches!(
            claim_in(dir.path(), "app", b"/cwd\0valid"),
            Ok(UnixClaim::Delivered)
        ));
        assert_eq!(delivered.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn rejects_invalid_names_and_oversized_payloads_at_boundary() {
        let dir = tempfile::tempdir().unwrap();
        for stem in ["", "../app", "a/b", "app name", "app\0"] {
            assert!(matches!(
                claim_in(dir.path(), stem, b"/cwd\0a"),
                Err(ref e) if e.kind() == io::ErrorKind::InvalidInput
            ));
        }
        let big = vec![0u8; MAX_PAYLOAD_BYTES + 1];
        assert!(matches!(
            claim_in(dir.path(), "app", &big),
            Err(ref e) if e.kind() == io::ErrorKind::InvalidInput
        ));
        assert!(forward_to(&dir.path().join("none.sock"), &big).is_err());
    }

    #[test]
    fn private_directory_checks_owner_and_mode() {
        let dir = tempfile::tempdir().unwrap();
        let private = dir.path().join("private");
        DirBuilder::new()
            .recursive(false)
            .mode(0o700)
            .create(&private)
            .unwrap();
        assert!(is_private_dir(&private));
        fs::set_permissions(&private, fs::Permissions::from_mode(0o755)).unwrap();
        assert!(!is_private_dir(&private));
        assert!(!is_private_dir(&dir.path().join("missing")));
    }

    #[test]
    fn socket_stem_is_deterministic_and_safe() {
        assert_eq!(
            socket_stem("app.threestrands.mail"),
            "app.threestrands.mail"
        );
        assert_eq!(socket_stem("app/weird name"), "app_weird_name");
        assert_eq!(socket_stem(""), "threestrands");
        for input in ["", "../weird name", "..", "a/b", &"x".repeat(200)] {
            assert!(valid_stem(&socket_stem(input)), "valid stem for {input:?}");
            assert_eq!(socket_stem(input), socket_stem(input));
        }
    }
}
