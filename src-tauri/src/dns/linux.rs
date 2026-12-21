//! Linux TXT lookups via libresolv's `res_query`.
//!
//! `res_query` uses glibc's thread-local resolver state, so it is safe to
//! call from Tokio's blocking pool. The response message is parsed by the
//! shared wire parser. This module is kept minimal and mirrors the other
//! platform shims; it cannot be compiled on the macOS development VM.

use std::ffi::{c_char, c_int, CString};
use std::time::Duration;

use super::wire::parse_message;
use super::{run_blocking_with_timeout, DnsError, DnsName, TxtAnswer, TxtResolver};

const CLASS_IN: c_int = 1;
const TYPE_TXT: c_int = 16;
const BUFFER_LEN: usize = 64 * 1024;

// netdb.h HOST_* codes, read back through h_errno after a failed query.
const HOST_NOT_FOUND: c_int = 1;
const NO_DATA: c_int = 4;

#[link(name = "resolv")]
extern "C" {
    // Older glibc exports the query entry point only as __res_query (the
    // unprefixed name was a header macro); glibc 2.34+ exports both, and the
    // prefixed symbol remains available, so bind to it directly.
    #[link_name = "__res_query"]
    fn res_query(
        dname: *const c_char,
        class: c_int,
        type_: c_int,
        answer: *mut u8,
        anslen: c_int,
    ) -> c_int;
    fn __res_h_errno_location() -> *mut c_int;
}

fn h_errno() -> c_int {
    // SAFETY: glibc defines this accessor returning the thread-local h_errno.
    let location = unsafe { __res_h_errno_location() };
    if location.is_null() {
        0
    } else {
        // SAFETY: the returned pointer addresses this thread's h_errno cell.
        unsafe { *location }
    }
}

fn query_txt_blocking(name: &str) -> Result<TxtAnswer, DnsError> {
    let c_name = CString::new(name).map_err(|_| DnsError::Malformed)?;
    let mut buffer = vec![0u8; BUFFER_LEN];
    // SAFETY: name is NUL-terminated; buffer has room for anslen bytes.
    let len = unsafe {
        res_query(
            c_name.as_ptr(),
            CLASS_IN,
            TYPE_TXT,
            buffer.as_mut_ptr(),
            BUFFER_LEN as c_int,
        )
    };
    if len < 0 {
        return match h_errno() {
            HOST_NOT_FOUND | NO_DATA => Ok(TxtAnswer::NoRecords {
                ttl: Duration::ZERO,
            }),
            // TRY_AGAIN / NO_RECOVERY and anything else: a lookup failure,
            // never an authoritative absence.
            _ => Err(DnsError::Unavailable),
        };
    }
    let len = len as usize;
    if len > BUFFER_LEN {
        return Err(DnsError::Malformed);
    }
    let message = buffer.get(..len).ok_or(DnsError::Malformed)?;
    parse_message(message)
}

/// Linux TXT resolver backed by libresolv `res_query`.
pub struct LinuxResolver;

#[async_trait::async_trait]
impl TxtResolver for LinuxResolver {
    async fn lookup_txt(&self, name: &DnsName) -> Result<TxtAnswer, DnsError> {
        let owned = name.as_str().to_owned();
        run_blocking_with_timeout(move || query_txt_blocking(&owned)).await
    }
}
