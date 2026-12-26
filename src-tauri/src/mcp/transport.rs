//! Platform transport for the MCP helper and the in-app host
//! (`docs/mcp-server-design.md`).
//!
//! Unix: a `mcp.sock` file in the app data directory (or a short
//! fallback directory), created `0600` by the host. Windows: a named
//! pipe named for the current user's SID, created with a DACL that
//! admits only that user and `FILE_FLAG_FIRST_PIPE_INSTANCE` so
//! another process cannot squat the name. Both come from
//! `tokio::net`, so no new crate is needed.

use std::ffi::OsStr;
use std::io;
use std::path::Path;

use sha2::{Digest, Sha256};
#[cfg(windows)]
use std::time::Duration;

/// A connected MCP stream, whatever the platform's transport is.
/// Concrete types (not a boxed trait object) because rmcp's
/// serve loop needs a concrete transport type to stay `Send`.
#[cfg(unix)]
pub type Stream = tokio::net::UnixStream;
#[cfg(windows)]
pub type Stream = tokio::net::windows::named_pipe::NamedPipeClient;

/// The streams the host serves sessions on: the same Unix socket
/// stream, or a Windows named-pipe server end.
#[cfg(unix)]
pub type SessionStream = tokio::net::UnixStream;
#[cfg(windows)]
pub type SessionStream = tokio::net::windows::named_pipe::NamedPipeServer;

/// Unix-domain listener for `mcp.sock`.
#[cfg(unix)]
pub struct Listener {
    inner: tokio::net::UnixListener,
}

#[cfg(unix)]
impl Listener {
    pub fn bind(socket_path: &std::path::Path) -> io::Result<Self> {
        Ok(Self {
            inner: tokio::net::UnixListener::bind(socket_path)?,
        })
    }

    /// Accepts one connection; the caller applies the session bound.
    pub async fn accept(&mut self) -> io::Result<Stream> {
        let (stream, _) = self.inner.accept().await?;
        Ok(stream)
    }
}

/// Named-pipe listener for Windows. Creating the next instance
/// before handing off the accepted one keeps a server instance
/// available for a racing client, as tokio's idiomatic loop does.
#[cfg(windows)]
pub struct Listener {
    pipe_name: String,
    sddl: String,
    next: Option<tokio::net::windows::named_pipe::NamedPipeServer>,
}

#[cfg(windows)]
impl Listener {
    // Retained for parity with Unix `bind`; runtime callers use `bind_for_data_dir`.
    #[allow(dead_code)]
    pub fn bind() -> io::Result<Self> {
        Self::bind_for_data_dir(&crate::mcp::host::default_data_dir())
    }

    /// Binds the pipe scoped to `data_dir`, so each profile gets its
    /// own pipe name (see [`scoped_pipe_name`]).
    pub fn bind_for_data_dir(data_dir: &Path) -> io::Result<Self> {
        let pipe_name = pipe_name_for_data_dir(data_dir)?;
        let sid = current_user_sid_string()?;
        let sddl = format!("D:P(A;;GA;;;{sid})");
        let mut listener = Self {
            pipe_name,
            sddl,
            next: None,
        };
        listener.next = Some(listener.create_instance(true)?);
        Ok(listener)
    }

    fn create_instance(
        &self,
        first: bool,
    ) -> io::Result<tokio::net::windows::named_pipe::NamedPipeServer> {
        use windows::core::PCWSTR;
        use windows::Win32::Foundation::{LocalFree, HLOCAL};
        use windows::Win32::Security::Authorization::ConvertStringSecurityDescriptorToSecurityDescriptorW;
        use windows::Win32::Security::{PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES};

        let wide: Vec<u16> = self.sddl.encode_utf16().chain(std::iter::once(0)).collect();
        let mut descriptor: PSECURITY_DESCRIPTOR = PSECURITY_DESCRIPTOR(std::ptr::null_mut());
        // SAFETY: the SDDL string is null-terminated and outlives the
        // call; the descriptor pointer is initialized by the call.
        let converted = unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                PCWSTR(wide.as_ptr()),
                1,
                &mut descriptor,
                None,
            )
        };
        converted.map_err(|_| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                "invalid pipe security descriptor",
            )
        })?;
        let mut attributes = SECURITY_ATTRIBUTES::default();
        attributes.nLength = std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32;
        attributes.lpSecurityDescriptor = descriptor.0;
        let mut options = tokio::net::windows::named_pipe::ServerOptions::new();
        if first {
            options.first_pipe_instance(true);
        }
        // SAFETY: the descriptor and attributes are valid for the
        // synchronous create call and freed right after.
        let created = unsafe {
            options.create_with_security_attributes_raw(
                &self.pipe_name,
                &mut attributes as *mut SECURITY_ATTRIBUTES as *mut std::ffi::c_void,
            )
        };
        // SAFETY: the descriptor was allocated by the conversion call.
        unsafe {
            LocalFree(Some(HLOCAL(descriptor.0)));
        }
        created
    }

    /// Waits for one client, then creates the next instance before
    /// returning the connected one. The server end is itself a
    /// readable and writable stream, as the host needs.
    pub async fn accept(&mut self) -> io::Result<SessionStream> {
        let server = self.next.take().ok_or_else(|| {
            io::Error::new(io::ErrorKind::Other, "named pipe listener has no instance")
        })?;
        server.connect().await?;
        self.next = Some(self.create_instance(false)?);
        Ok(server)
    }
}

/// The Windows pipe name for a profile data directory, scoped by
/// [`scoped_pipe_name`] against the default data directory.
#[cfg(windows)]
pub fn pipe_name_for_data_dir(data_dir: &Path) -> io::Result<String> {
    let sid = current_user_sid_string()?;
    Ok(scoped_pipe_name(
        &sid,
        data_dir,
        &crate::mcp::host::default_data_dir(),
    ))
}

/// The Windows pipe name, `\\.\pipe\threestrands-mcp-<SID>`.
#[cfg(windows)]
pub fn pipe_name() -> io::Result<String> {
    pipe_name_for_data_dir(&crate::mcp::host::default_data_dir())
}

/// The scoped pipe name for one profile: the legacy
/// `\\.\pipe\threestrands-mcp-{sid}` when `data_dir` is the default
/// data directory, otherwise the same name with a 16-character
/// lowercase hex SHA-256 prefix of `data_dir`'s UTF-8 bytes appended,
/// so named and `--profile-dir` profiles never collide on one pipe.
/// Pure and platform-independent so it is unit-tested everywhere.
#[allow(dead_code)] // On Unix only tests call it; Windows paths use it.
pub fn scoped_pipe_name(sid: &str, data_dir: &Path, default_data_dir: &Path) -> String {
    if data_dir == default_data_dir {
        return format!(r"\\.\pipe\threestrands-mcp-{sid}");
    }
    let digest = Sha256::digest(data_dir.to_string_lossy().as_bytes());
    let mut hex = String::with_capacity(16);
    for byte in &digest[..8] {
        use std::fmt::Write as _;
        let _ = write!(hex, "{byte:02x}");
    }
    format!(r"\\.\pipe\threestrands-mcp-{sid}-{hex}")
}

/// The current user's SID as a string (`S-1-5-...`), via the process
/// token. Fails rather than guessing, so callers never lock the pipe
/// to the wrong principal.
#[cfg(windows)]
fn current_user_sid_string() -> io::Result<String> {
    use std::ffi::c_void;

    use windows::core::PWSTR;
    use windows::Win32::Foundation::{CloseHandle, LocalFree, HANDLE, HLOCAL};
    use windows::Win32::Security::Authorization::ConvertSidToStringSidW;
    use windows::Win32::Security::{GetTokenInformation, TokenUser, TOKEN_QUERY, TOKEN_USER};
    use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

    let map_windows = |_: windows::core::Error| io::Error::last_os_error();
    unsafe {
        let process = GetCurrentProcess();
        let mut token = HANDLE::default();
        OpenProcessToken(process, TOKEN_QUERY, &mut token).map_err(map_windows)?;
        // Two-step sizing: first ask for the needed byte count.
        let mut needed: u32 = 0;
        let _ = GetTokenInformation(token, TokenUser, None, 0, &mut needed);
        // u64 elements keep the buffer aligned for TOKEN_USER, which a
        // byte buffer does not guarantee.
        let words = (needed as usize).div_ceil(std::mem::size_of::<u64>());
        let mut buffer = vec![0u64; words];
        let fetched = GetTokenInformation(
            token,
            TokenUser,
            Some(buffer.as_mut_ptr() as *mut c_void),
            needed,
            &mut needed,
        );
        let _ = CloseHandle(token);
        fetched.map_err(map_windows)?;
        let user: &TOKEN_USER = &*(buffer.as_ptr() as *const TOKEN_USER);
        let mut sid_string = PWSTR::null();
        ConvertSidToStringSidW(user.User.Sid, &mut sid_string).map_err(map_windows)?;
        let mut units = Vec::new();
        let raw = sid_string.0;
        let mut offset: usize = 0;
        loop {
            let unit = *raw.add(offset);
            if unit == 0 {
                break;
            }
            units.push(unit);
            offset += 1;
        }
        LocalFree(Some(HLOCAL(raw as *mut c_void)));
        Ok(String::from_utf16_lossy(&units))
    }
}

/// Connects to the host endpoint: a Unix socket path on unix, or a
/// named pipe on Windows. Windows retries briefly on
/// `ERROR_PIPE_BUSY` (231) while the server is creating its next
/// instance.
pub async fn connect(endpoint: impl AsRef<OsStr>) -> io::Result<Stream> {
    #[cfg(unix)]
    {
        let stream = tokio::net::UnixStream::connect(endpoint.as_ref()).await?;
        Ok(stream)
    }
    #[cfg(windows)]
    {
        use tokio::net::windows::named_pipe::ClientOptions;

        let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
        loop {
            match ClientOptions::new().open(endpoint.as_ref()) {
                Ok(client) => return Ok(client),
                Err(error)
                    if error.raw_os_error() == Some(231)
                        && tokio::time::Instant::now() < deadline =>
                {
                    tokio::time::sleep(Duration::from_millis(50)).await;
                }
                Err(error) => return Err(error),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_data_dir_keeps_the_legacy_pipe_name() {
        let default = Path::new("/data/app.threestrands.mail");
        assert_eq!(
            scoped_pipe_name("S-1-5-21-1", default, default),
            r"\\.\pipe\threestrands-mcp-S-1-5-21-1"
        );
    }

    #[test]
    fn custom_data_dir_appends_a_16_char_lowercase_hex_suffix() {
        let default = Path::new("/data/app.threestrands.mail");
        let custom = Path::new("/elsewhere/work-profile");
        let name = scoped_pipe_name("S-1-5-21-1", custom, default);
        let prefix = r"\\.\pipe\threestrands-mcp-S-1-5-21-1-";
        assert!(name.starts_with(prefix), "{name}");
        let suffix = &name[prefix.len()..];
        assert_eq!(suffix.len(), 16, "{name}");
        assert!(
            suffix
                .chars()
                .all(|ch| ch.is_ascii_digit() || ('a'..='f').contains(&ch)),
            "{suffix}"
        );
        // The suffix is the SHA-256 prefix of the data dir's bytes.
        let digest = Sha256::digest(custom.to_string_lossy().as_bytes());
        let expected: String = digest[..8]
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        assert_eq!(suffix, expected);
    }

    #[test]
    fn scoped_pipe_name_is_deterministic_and_unique_per_data_dir() {
        let default = Path::new("/data/app.threestrands.mail");
        let one = Path::new("/profiles/one");
        let two = Path::new("/profiles/two");
        assert_eq!(
            scoped_pipe_name("S-1", one, default),
            scoped_pipe_name("S-1", one, default)
        );
        assert_ne!(
            scoped_pipe_name("S-1", one, default),
            scoped_pipe_name("S-1", two, default)
        );
        assert_ne!(
            scoped_pipe_name("S-1", one, default),
            scoped_pipe_name("S-2", one, default)
        );
        assert_ne!(
            scoped_pipe_name("S-1", one, default),
            scoped_pipe_name("S-1", default, default)
        );
    }
}
