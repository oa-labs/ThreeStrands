use super::{ChildKind, ReadFailure, MAX_DIRECTORY_ENTRIES};
use std::ffi::CString;
use std::fs::File;
use std::io::{self, Read};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::os::unix::io::{AsRawFd, FromRawFd};
use std::path::Path;

pub struct Dir {
    file: File,
}

fn refused(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::PermissionDenied, message.to_string())
}

/// Corpus entry names are single path components by construction;
/// enforce that again at the syscall boundary.
fn component(name: &str) -> io::Result<CString> {
    if name.is_empty() || name == "." || name == ".." || name.contains('/') {
        return Err(refused("invalid corpus entry name"));
    }
    CString::new(name).map_err(|_| refused("invalid corpus entry name"))
}

fn is_link_error(error: &io::Error) -> bool {
    error.raw_os_error() == Some(libc::ELOOP)
}

impl Dir {
    /// Opens `path` itself no-follow and verifies from the handle
    /// that it is a directory. This is the one path-based open: the
    /// selected folder (or corpus root) has no parent handle yet.
    pub fn open_dir_path(path: &Path) -> io::Result<Dir> {
        let cpath = CString::new(path.as_os_str().as_bytes())
            .map_err(|_| refused("invalid sync folder path"))?;
        let fd = unsafe {
            libc::open(
                cpath.as_ptr(),
                libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
            )
        };
        if fd < 0 {
            let error = io::Error::last_os_error();
            return Err(if is_link_error(&error) {
                refused("refusing to follow a symbolic link")
            } else {
                error
            });
        }
        let file = unsafe { File::from_raw_fd(fd) };
        if !file.metadata()?.is_dir() {
            return Err(refused("path is not a directory"));
        }
        Ok(Dir { file })
    }

    pub fn is_directory(&self) -> bool {
        self.file.metadata().map(|m| m.is_dir()).unwrap_or(false)
    }

    /// Opens a child directory relative to this handle, no-follow.
    /// `Ok(None)` means the name does not exist.
    pub fn child_dir(&self, name: &str) -> io::Result<Option<Dir>> {
        let cname = component(name)?;
        let fd = unsafe {
            libc::openat(
                self.file.as_raw_fd(),
                cname.as_ptr(),
                libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
            )
        };
        if fd < 0 {
            let error = io::Error::last_os_error();
            return match error.kind() {
                io::ErrorKind::NotFound => Ok(None),
                _ if is_link_error(&error) => Err(refused("refusing to follow a symbolic link")),
                _ => Err(error),
            };
        }
        let file = unsafe { File::from_raw_fd(fd) };
        match file.metadata() {
            Ok(metadata) if metadata.is_dir() => Ok(Some(Dir { file })),
            Ok(_) => Err(refused("corpus entry is not a directory")),
            Err(error) => Err(error),
        }
    }

    /// Opens `name`, creating it (mode `0700`) relative to this
    /// handle if absent. An existing link or non-directory there is
    /// refused by the no-follow open that follows creation.
    pub fn ensure_child_dir(&self, name: &str) -> io::Result<Dir> {
        if let Some(dir) = self.child_dir(name)? {
            return Ok(dir);
        }
        let cname = component(name)?;
        let created = unsafe { libc::mkdirat(self.file.as_raw_fd(), cname.as_ptr(), 0o700) };
        if created != 0 {
            let error = io::Error::last_os_error();
            if error.kind() != io::ErrorKind::AlreadyExists {
                return Err(error);
            }
        }
        self.child_dir(name)?
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "corpus directory disappeared"))
    }

    /// Kind of `name` inside this directory via `fstatat` with
    /// `AT_SYMLINK_NOFOLLOW` — the link itself is described, never
    /// its target. `Ok(None)` means the name does not exist.
    pub fn child_kind(&self, name: &str) -> io::Result<Option<ChildKind>> {
        let cname = component(name)?;
        let mut stat: libc::stat = unsafe { std::mem::zeroed() };
        let result = unsafe {
            libc::fstatat(
                self.file.as_raw_fd(),
                cname.as_ptr(),
                &mut stat,
                libc::AT_SYMLINK_NOFOLLOW,
            )
        };
        if result != 0 {
            let error = io::Error::last_os_error();
            return if error.kind() == io::ErrorKind::NotFound {
                Ok(None)
            } else {
                Err(error)
            };
        }
        let mode = stat.st_mode;
        Ok(Some(if mode & libc::S_IFMT == libc::S_IFLNK {
            ChildKind::Symlink
        } else if mode & libc::S_IFMT == libc::S_IFDIR {
            ChildKind::Dir
        } else if mode & libc::S_IFMT == libc::S_IFREG {
            ChildKind::File {
                len: stat.st_size.max(0) as u64,
                links: stat.st_nlink as u64,
            }
        } else {
            ChildKind::Other
        }))
    }

    /// Bounded read of a regular, singly-linked file opened
    /// no-follow relative to this handle. The type and link count
    /// are verified on the opened handle, so a swap after any
    /// earlier check cannot redirect the read.
    pub fn read_child_file(&self, name: &str, max: u64) -> Result<Option<Vec<u8>>, ReadFailure> {
        let cname = match component(name) {
            Ok(name) => name,
            Err(_) => return Err(ReadFailure::Refused),
        };
        let fd = unsafe {
            libc::openat(
                self.file.as_raw_fd(),
                cname.as_ptr(),
                libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_CLOEXEC | libc::O_NONBLOCK,
            )
        };
        if fd < 0 {
            let error = io::Error::last_os_error();
            if error.kind() == io::ErrorKind::NotFound {
                return Ok(None);
            }
            if is_link_error(&error) {
                return Err(ReadFailure::Refused);
            }
            return Err(ReadFailure::Io(error));
        }
        let file = unsafe { File::from_raw_fd(fd) };
        let metadata = match file.metadata() {
            Ok(metadata) => metadata,
            Err(error) => return Err(ReadFailure::Io(error)),
        };
        // `O_NONBLOCK` keeps a swapped-in FIFO from blocking the
        // open-to-read window; the fstat then refuses it outright.
        if !metadata.is_file() || metadata.nlink() != 1 {
            return Err(ReadFailure::Refused);
        }
        if metadata.len() > max {
            return Err(ReadFailure::TooLarge);
        }
        let mut bytes = Vec::new();
        let read = file.take(max + 1).read_to_end(&mut bytes);
        match read {
            Ok(_) if bytes.len() as u64 > max => Err(ReadFailure::TooLarge),
            Ok(_) => Ok(Some(bytes)),
            Err(error) => Err(ReadFailure::Io(error)),
        }
    }

    /// Creates a new file (`0600`, exclusive, no-follow) inside
    /// this directory. `Ok(None)` means the name is taken.
    pub fn create_child_file(&self, name: &str) -> io::Result<Option<File>> {
        let cname = component(name)?;
        let fd = unsafe {
            libc::openat(
                self.file.as_raw_fd(),
                cname.as_ptr(),
                libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL | libc::O_NOFOLLOW | libc::O_CLOEXEC,
                0o600,
            )
        };
        if fd < 0 {
            let error = io::Error::last_os_error();
            return if error.kind() == io::ErrorKind::AlreadyExists {
                Ok(None)
            } else {
                Err(error)
            };
        }
        Ok(Some(unsafe { File::from_raw_fd(fd) }))
    }

    /// Atomically renames `from` to `to` inside this directory via
    /// `renameat` on the directory handle itself.
    pub fn rename_child(&self, from: &str, to: &str, _file: &File) -> io::Result<()> {
        let (cfrom, cto) = (component(from)?, component(to)?);
        let result = unsafe {
            libc::renameat(
                self.file.as_raw_fd(),
                cfrom.as_ptr(),
                self.file.as_raw_fd(),
                cto.as_ptr(),
            )
        };
        if result != 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(())
        }
    }

    /// Removes a regular, singly-linked file inside this directory.
    /// The kind is established with `fstatat` on this handle and the
    /// removal is `unlinkat` on the same handle, so the operation
    /// cannot be redirected outside the directory; a name swapped
    /// to a link in between is unlinked as a link, never followed.
    pub fn remove_child_file(&self, name: &str) -> io::Result<()> {
        match self.child_kind(name)? {
            None => Ok(()),
            Some(ChildKind::File { links: 1, .. }) => self.unlink(name),
            Some(ChildKind::File { .. }) => {
                Err(refused("refusing to remove a hard-linked corpus file"))
            }
            Some(_) => Err(refused("refusing to remove a non-regular corpus entry")),
        }
    }

    /// Removes a regular file or a symbolic link (the link itself,
    /// never its target) inside this directory. Reserved for the
    /// format marker, whose name is recognized even when a link was
    /// planted there.
    pub fn remove_link_or_file(&self, name: &str) -> io::Result<()> {
        match self.child_kind(name)? {
            None => Ok(()),
            Some(ChildKind::File { .. } | ChildKind::Symlink) => self.unlink(name),
            Some(_) => Err(refused("refusing to remove a non-regular corpus entry")),
        }
    }

    fn unlink(&self, name: &str) -> io::Result<()> {
        let cname = component(name)?;
        let result = unsafe { libc::unlinkat(self.file.as_raw_fd(), cname.as_ptr(), 0) };
        if result != 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(())
        }
    }

    /// Removes `name` if it is an empty directory inside this
    /// directory (`unlinkat` with `AT_REMOVEDIR` on the handle).
    pub fn remove_empty_child_dir(&self, name: &str) -> io::Result<()> {
        match self.child_kind(name)? {
            Some(ChildKind::Dir) => {
                let cname = component(name)?;
                let result = unsafe {
                    libc::unlinkat(self.file.as_raw_fd(), cname.as_ptr(), libc::AT_REMOVEDIR)
                };
                if result != 0 {
                    Err(io::Error::last_os_error())
                } else {
                    Ok(())
                }
            }
            _ => Ok(()),
        }
    }

    /// Lists this directory's entries with their no-follow kinds,
    /// by opening the same directory with an independent offset. Entries
    /// whose kind cannot be established are omitted.
    pub fn list(&self) -> io::Result<Vec<(String, ChildKind)>> {
        let dup_fd = unsafe {
            libc::openat(
                self.file.as_raw_fd(),
                c".".as_ptr(),
                libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
            )
        };
        if dup_fd < 0 {
            return Err(io::Error::last_os_error());
        }
        let dirp = unsafe { libc::fdopendir(dup_fd) };
        if dirp.is_null() {
            let error = io::Error::last_os_error();
            unsafe { libc::close(dup_fd) };
            return Err(error);
        }
        let mut names = Vec::new();
        let mut visited = 0;
        loop {
            let entry = unsafe { libc::readdir(dirp) };
            if entry.is_null() {
                break;
            }
            let cstr = unsafe { std::ffi::CStr::from_ptr((*entry).d_name.as_ptr()) };
            let bytes = cstr.to_bytes();
            if bytes == b"." || bytes == b".." {
                continue;
            }
            visited += 1;
            if visited > MAX_DIRECTORY_ENTRIES {
                unsafe { libc::closedir(dirp) };
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "sync folder directory exceeds its entry limit",
                ));
            }
            if let Ok(name) = std::str::from_utf8(bytes) {
                names.push(name.to_string());
            }
        }
        unsafe { libc::closedir(dirp) };
        let mut entries = Vec::with_capacity(names.len());
        for name in names {
            if let Ok(Some(kind)) = self.child_kind(&name) {
                entries.push((name, kind));
            }
        }
        Ok(entries)
    }

    pub fn sync(&self) -> io::Result<()> {
        self.file.sync_all()
    }
}
