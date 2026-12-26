//! Handle-relative sync-folder operations on Windows.

use super::{ChildKind, ReadFailure};
use std::ffi::c_void;
use std::fs::{File, OpenOptions};
use std::io::{self, Read};
use std::os::windows::{
    fs::OpenOptionsExt,
    io::{AsRawHandle, FromRawHandle, RawHandle},
};
use std::path::Path;
use std::ptr::null_mut;

const OPEN_REPARSE_POINT: u32 = 0x0020_0000;
const BACKUP_SEMANTICS: u32 = 0x0200_0000;
const ATTR_DIRECTORY: u32 = 0x10;
const ATTR_DEVICE: u32 = 0x40;
const ATTR_REPARSE: u32 = 0x400;
const READ_ATTRIBUTES: u32 = 0x80;
const GENERIC_READ: u32 = 0x8000_0000;
const GENERIC_WRITE: u32 = 0x4000_0000;
const DELETE: u32 = 0x0001_0000;
const SYNCHRONIZE: u32 = 0x0010_0000;
const SHARE_ALL: u32 = 0x7;
const FILE_DIRECTORY_FILE: u32 = 0x1;
const FILE_NON_DIRECTORY_FILE: u32 = 0x40;
const FILE_SYNCHRONOUS_IO_NONALERT: u32 = 0x20;
const FILE_OPEN: u32 = 1;
const FILE_CREATE: u32 = 2;
const FILE_OPEN_IF: u32 = 3;
const OBJ_CASE_INSENSITIVE: u32 = 0x40;
const FILE_RENAME_INFORMATION: u32 = 10;
const FILE_DISPOSITION_INFO: u32 = 4;
const FILE_NAMES_INFORMATION: u32 = 12;
const STATUS_NO_MORE_FILES: i32 = 0x8000_0006u32 as i32;
const MAX_COMPONENT_UNITS: usize = 255;

#[repr(C)]
struct UnicodeString {
    length: u16,
    maximum_length: u16,
    buffer: *mut u16,
}

#[repr(C)]
struct ObjectAttributes {
    length: u32,
    root_directory: RawHandle,
    object_name: *mut UnicodeString,
    attributes: u32,
    security_descriptor: *mut c_void,
    security_quality_of_service: *mut c_void,
}

#[repr(C)]
#[derive(Default)]
struct IoStatus {
    status: usize,
    information: usize,
}

#[repr(C)]
#[derive(Default)]
struct FileInformation {
    attributes: u32,
    times: [u32; 6],
    volume_serial: u32,
    file_size_high: u32,
    file_size_low: u32,
    number_of_links: u32,
    file_index: [u32; 2],
}

#[repr(C)]
struct RenameInformation {
    replace_if_exists: u32,
    root_directory: RawHandle,
    name_length: u32,
    name: [u16; MAX_COMPONENT_UNITS],
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetFileInformationByHandle(file: RawHandle, info: *mut FileInformation) -> i32;
    fn SetFileInformationByHandle(
        file: RawHandle,
        class: u32,
        info: *const c_void,
        len: u32,
    ) -> i32;
}

#[link(name = "ntdll")]
unsafe extern "system" {
    fn NtCreateFile(
        file: *mut RawHandle,
        access: u32,
        attributes: *mut ObjectAttributes,
        status: *mut IoStatus,
        allocation_size: *mut i64,
        file_attributes: u32,
        share_access: u32,
        disposition: u32,
        options: u32,
        extended_attributes: *mut c_void,
        extended_attributes_len: u32,
    ) -> i32;
    fn NtQueryDirectoryFile(
        directory: RawHandle,
        event: RawHandle,
        apc: *mut c_void,
        apc_context: *mut c_void,
        status: *mut IoStatus,
        information: *mut c_void,
        length: u32,
        class: u32,
        single_entry: u8,
        name: *mut UnicodeString,
        restart: u8,
    ) -> i32;
    fn NtSetInformationFile(
        file: RawHandle,
        status: *mut IoStatus,
        information: *const c_void,
        length: u32,
        class: u32,
    ) -> i32;
    fn RtlNtStatusToDosError(status: i32) -> u32;
}

pub(super) struct Dir(File);

fn refused() -> io::Error {
    io::Error::new(
        io::ErrorKind::PermissionDenied,
        "refusing an unsafe sync folder entry",
    )
}

fn invalid_listing() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        "invalid sync folder directory listing",
    )
}

fn status_error(status: i32) -> io::Error {
    // SAFETY: accepts an NTSTATUS by value and returns its Win32 error code.
    io::Error::from_raw_os_error(unsafe { RtlNtStatusToDosError(status) } as i32)
}

fn component(name: &str) -> io::Result<Vec<u16>> {
    if name.is_empty() || name.ends_with(['.', ' ']) || name.contains(['/', '\\', ':', '\0']) {
        return Err(refused());
    }
    let wide: Vec<u16> = name.encode_utf16().take(MAX_COMPONENT_UNITS + 1).collect();
    if wide.len() > MAX_COMPONENT_UNITS {
        return Err(refused());
    }
    Ok(wide)
}

fn kind(file: &File) -> io::Result<ChildKind> {
    let mut info = FileInformation::default();
    // SAFETY: file is live and info has the layout and size required by the API.
    let ok = unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(if info.attributes & ATTR_REPARSE != 0 {
        ChildKind::Symlink
    } else if info.attributes & ATTR_DIRECTORY != 0 {
        ChildKind::Dir
    } else if info.attributes & ATTR_DEVICE != 0 {
        ChildKind::Other
    } else {
        ChildKind::File {
            len: (u64::from(info.file_size_high) << 32) | u64::from(info.file_size_low),
            links: u64::from(info.number_of_links),
        }
    })
}

fn set_file_information<T>(file: &File, class: u32, info: &T, len: usize) -> io::Result<()> {
    // SAFETY: callers pass the matching information structure and its bounded size.
    let ok = unsafe {
        SetFileInformationByHandle(
            file.as_raw_handle(),
            class,
            (info as *const T).cast(),
            len as u32,
        )
    };
    if ok == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

fn delete_open_file(file: &File) -> io::Result<()> {
    set_file_information(file, FILE_DISPOSITION_INFO, &1u8, 1)
}

impl Dir {
    pub(super) fn open_dir_path(path: &Path) -> io::Result<Self> {
        let file = OpenOptions::new()
            .read(true)
            .custom_flags(OPEN_REPARSE_POINT | BACKUP_SEMANTICS)
            .open(path)?;
        Self::from_file(file)
    }

    fn from_file(file: File) -> io::Result<Self> {
        if kind(&file)? == ChildKind::Dir {
            Ok(Self(file))
        } else {
            Err(refused())
        }
    }

    pub(super) fn is_directory(&self) -> bool {
        matches!(kind(&self.0), Ok(ChildKind::Dir))
    }

    fn open_child(
        &self,
        name: &str,
        access: u32,
        disposition: u32,
        options: u32,
    ) -> io::Result<File> {
        let mut wide = component(name)?;
        let len = (wide.len() * size_of::<u16>()) as u16;
        let mut name = UnicodeString {
            length: len,
            maximum_length: len,
            buffer: wide.as_mut_ptr(),
        };
        let mut attributes = ObjectAttributes {
            length: size_of::<ObjectAttributes>() as u32,
            root_directory: self.0.as_raw_handle(),
            object_name: &mut name,
            attributes: OBJ_CASE_INSENSITIVE,
            security_descriptor: null_mut(),
            security_quality_of_service: null_mut(),
        };
        let mut status = IoStatus::default();
        let mut handle = null_mut();
        // SAFETY: all pointers and the parent directory handle stay live
        // throughout this synchronous call. A successful call transfers a new handle.
        let result = unsafe {
            NtCreateFile(
                &mut handle,
                access | SYNCHRONIZE,
                &mut attributes,
                &mut status,
                null_mut(),
                0,
                SHARE_ALL,
                disposition,
                options | FILE_SYNCHRONOUS_IO_NONALERT | OPEN_REPARSE_POINT,
                null_mut(),
                0,
            )
        };
        if result < 0 {
            Err(status_error(result))
        } else if handle.is_null() {
            Err(io::Error::other(
                "opening sync folder entry returned no handle",
            ))
        } else {
            // SAFETY: NtCreateFile returned a handle that this File exclusively owns.
            Ok(unsafe { File::from_raw_handle(handle) })
        }
    }

    fn find_child(&self, name: &str, access: u32) -> io::Result<Option<File>> {
        match self.open_child(name, access, FILE_OPEN, 0) {
            Ok(file) => Ok(Some(file)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error),
        }
    }

    pub(super) fn child_dir(&self, name: &str) -> io::Result<Option<Self>> {
        self.find_child(name, GENERIC_READ)?
            .map(Self::from_file)
            .transpose()
    }

    pub(super) fn ensure_child_dir(&self, name: &str) -> io::Result<Self> {
        Self::from_file(self.open_child(name, GENERIC_READ, FILE_OPEN_IF, FILE_DIRECTORY_FILE)?)
    }

    pub(super) fn child_kind(&self, name: &str) -> io::Result<Option<ChildKind>> {
        self.find_child(name, READ_ATTRIBUTES)?
            .as_ref()
            .map(kind)
            .transpose()
    }

    pub(super) fn read_child_file(
        &self,
        name: &str,
        max: u64,
    ) -> Result<Option<Vec<u8>>, ReadFailure> {
        let Some(file) = self
            .find_child(name, GENERIC_READ)
            .map_err(ReadFailure::Io)?
        else {
            return Ok(None);
        };
        let ChildKind::File { len, links: 1 } = kind(&file).map_err(ReadFailure::Io)? else {
            return Err(ReadFailure::Refused);
        };
        if len > max {
            return Err(ReadFailure::TooLarge);
        }
        let mut bytes = Vec::new();
        file.take(max + 1)
            .read_to_end(&mut bytes)
            .map_err(ReadFailure::Io)?;
        if bytes.len() as u64 > max {
            Err(ReadFailure::TooLarge)
        } else {
            Ok(Some(bytes))
        }
    }

    pub(super) fn create_child_file(&self, name: &str) -> io::Result<Option<File>> {
        match self.open_child(
            name,
            GENERIC_WRITE | DELETE,
            FILE_CREATE,
            FILE_NON_DIRECTORY_FILE,
        ) {
            Ok(file) => Ok(Some(file)),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => Ok(None),
            Err(error) => Err(error),
        }
    }

    pub(super) fn rename_child(&self, _from: &str, to: &str, file: &File) -> io::Result<()> {
        let name = component(to)?;
        let name_len = name.len() * size_of::<u16>();
        let mut info = RenameInformation {
            replace_if_exists: 1,
            root_directory: null_mut(),
            name_length: name_len as u32,
            name: [0; MAX_COMPONENT_UNITS],
        };
        info.name[..name.len()].copy_from_slice(&name);
        let mut status = IoStatus::default();
        // SAFETY: `file` is live, `status` is writable, and `info` has the layout
        // and bounded size required by `FileRenameInformation`. Passing a null
        // `root_directory` with a simple filename (validated by `component` to
        // contain no separators) renames `file` in place inside its existing
        // parent directory without path resolution.
        let result = unsafe {
            NtSetInformationFile(
                file.as_raw_handle(),
                &mut status,
                (&info as *const RenameInformation).cast(),
                size_of::<RenameInformation>() as u32,
                FILE_RENAME_INFORMATION,
            )
        };
        if result < 0 {
            Err(status_error(result))
        } else {
            Ok(())
        }
    }

    pub(super) fn remove_child_file(&self, name: &str) -> io::Result<()> {
        self.remove_child(name, |entry| {
            matches!(entry, ChildKind::File { links: 1, .. })
        })
    }

    pub(super) fn remove_link_or_file(&self, name: &str) -> io::Result<()> {
        self.remove_child(name, |entry| {
            matches!(entry, ChildKind::File { .. } | ChildKind::Symlink)
        })
    }

    pub(super) fn remove_empty_child_dir(&self, name: &str) -> io::Result<()> {
        self.remove_child(name, |entry| entry == ChildKind::Dir)
    }

    fn remove_child(&self, name: &str, allowed: impl FnOnce(ChildKind) -> bool) -> io::Result<()> {
        let Some(file) = self.find_child(name, DELETE | READ_ATTRIBUTES)? else {
            return Ok(());
        };
        if !allowed(kind(&file)?) {
            return Err(refused());
        }
        delete_open_file(&file)
    }

    pub(super) fn list(&self) -> io::Result<Vec<(String, ChildKind)>> {
        let mut entries = Vec::new();
        let mut buffer = [0u64; 1024];
        let mut restart = 1;
        let mut visited = 0;
        loop {
            let mut status = IoStatus::default();
            // SAFETY: the directory was opened synchronously. The aligned
            // output buffer and status block are writable through the call.
            let result = unsafe {
                NtQueryDirectoryFile(
                    self.0.as_raw_handle(),
                    null_mut(),
                    null_mut(),
                    null_mut(),
                    &mut status,
                    buffer.as_mut_ptr().cast(),
                    size_of_val(&buffer) as u32,
                    FILE_NAMES_INFORMATION,
                    0,
                    null_mut(),
                    restart,
                )
            };
            if result == STATUS_NO_MORE_FILES {
                return Ok(entries);
            }
            if result < 0 {
                return Err(status_error(result));
            }
            restart = 0;
            if status.information == 0 || status.information > size_of_val(&buffer) {
                return Err(invalid_listing());
            }
            // SAFETY: the kernel wrote at most this many bytes to the live buffer.
            let mut page = unsafe {
                std::slice::from_raw_parts(buffer.as_ptr().cast::<u8>(), status.information)
            };
            loop {
                let (next, name) = directory_record(page)?;
                visited += 1;
                if visited > super::MAX_DIRECTORY_ENTRIES {
                    return Err(invalid_listing());
                }
                if let Some(name) = name.filter(|name| name != "." && name != "..") {
                    if let Ok(Some(kind)) = self.child_kind(&name) {
                        entries.push((name, kind));
                    }
                }
                if next == 0 {
                    break;
                }
                page = page.get(next..).ok_or_else(invalid_listing)?;
            }
        }
    }

    pub(super) fn sync(&self) -> io::Result<()> {
        Ok(())
    }
}

fn directory_record(record: &[u8]) -> io::Result<(usize, Option<String>)> {
    let read_u32 = |offset| {
        record
            .get(offset..offset + 4)
            .and_then(|bytes| <[u8; 4]>::try_from(bytes).ok())
            .map(u32::from_le_bytes)
            .map(|number| number as usize)
            .ok_or_else(invalid_listing)
    };
    let next = read_u32(0)?;
    let name_len = read_u32(8)?;
    let end = 12usize.checked_add(name_len).ok_or_else(invalid_listing)?;
    if name_len % 2 != 0 || (next != 0 && next < end) {
        return Err(invalid_listing());
    }
    let name = record.get(12..end).ok_or_else(invalid_listing)?;
    let name: Vec<u16> = name
        .chunks_exact(2)
        .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
        .collect();
    Ok((next, String::from_utf16(&name).ok()))
}
