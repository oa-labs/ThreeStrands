//! macOS TXT lookups via `DNSServiceQueryRecord` (libSystem's `dns_sd`).
//!
//! The query is blocking, so it runs on Tokio's blocking pool behind the
//! timeout in [`super::run_blocking_with_timeout`]. The reply callback only
//! copies RDATA bytes out and hands them to the shared wire parser; the
//! service reference is deallocated on every path.

use std::ffi::{c_char, c_int, c_void, CString};
use std::ptr::null_mut;
use std::time::{Duration, Instant};

use super::wire::parse_txt_rdata;
use super::{run_blocking_with_timeout, DnsError, DnsName, TxtAnswer, TxtRecord, TxtResolver};

type DnsServiceRef = *mut c_void;
type DnsServiceErrorType = c_int;

const CLASS_IN: u16 = 1;
const TYPE_TXT: u16 = 16;

// dns_sd.h service errors (negated errno-style values below -65536).
const ERR_NO_SUCH_NAME: DnsServiceErrorType = -65538;
const ERR_TIMEOUT: DnsServiceErrorType = -65568;
const ERR_NO_SUCH_RECORD: DnsServiceErrorType = -65554;

const MAX_TXT_RECORDS: usize = 32;
/// After the first record arrives, drain any further replies that are
/// already on their way for this long before concluding the answer is
/// complete. `DNSServiceProcessResult` gives no end-of-answer signal.
const DRAIN_GRACE: Duration = Duration::from_millis(200);
const QUERY_BUDGET: Duration = Duration::from_secs(5);

type QueryRecordReply = extern "C" fn(
    DnsServiceRef,
    u32,
    u32,
    DnsServiceErrorType,
    *const c_char,
    u16,
    u16,
    u16,
    *const c_void,
    u32,
    *mut c_void,
);

// No #[link(name = "dns_sd")]: these symbols live in libSystem on macOS, and
// there is no separate dns_sd library for the linker to find.
extern "C" {
    fn DNSServiceQueryRecord(
        sd_ref: *mut DnsServiceRef,
        flags: u32,
        interface_index: u32,
        full_name: *const c_char,
        rrtype: u16,
        rrclass: u16,
        callback: Option<QueryRecordReply>,
        context: *mut c_void,
    ) -> DnsServiceErrorType;
    fn DNSServiceProcessResult(sd_ref: DnsServiceRef) -> DnsServiceErrorType;
    fn DNSServiceRefSockFD(sd_ref: DnsServiceRef) -> c_int;
    fn DNSServiceRefDeallocate(sd_ref: DnsServiceRef);
}

#[derive(Default)]
struct CallbackContext {
    records: Vec<TxtRecord>,
    min_ttl: Option<Duration>,
    service_error: Option<DnsServiceErrorType>,
    malformed: bool,
}

extern "C" fn on_txt_reply(
    _sd_ref: DnsServiceRef,
    _flags: u32,
    _interface_index: u32,
    error_code: DnsServiceErrorType,
    _full_name: *const c_char,
    _rrtype: u16,
    _rrclass: u16,
    rdlen: u16,
    rdata: *const c_void,
    ttl: u32,
    context: *mut c_void,
) {
    if context.is_null() {
        return;
    }
    // SAFETY: the context pointer is the boxed CallbackContext created in
    // query_txt_blocking, which outlives every ProcessResult call that can
    // invoke this callback.
    let ctx = unsafe { &mut *context.cast::<CallbackContext>() };
    if error_code != 0 {
        if ctx.service_error.is_none() {
            ctx.service_error = Some(error_code);
        }
        return;
    }
    if rdlen == 0 || rdata.is_null() || ctx.records.len() >= MAX_TXT_RECORDS {
        ctx.malformed = true;
        return;
    }
    // SAFETY: dns_sd guarantees `rdlen` readable bytes at `rdata` for the
    // duration of the callback.
    let bytes = unsafe { std::slice::from_raw_parts(rdata.cast::<u8>(), rdlen as usize) };
    match parse_txt_rdata(bytes) {
        Ok(record) => {
            ctx.records.push(record);
            let ttl = Duration::from_secs(ttl as u64);
            ctx.min_ttl = Some(match ctx.min_ttl {
                Some(current) => current.min(ttl),
                None => ttl,
            });
        }
        Err(_) => ctx.malformed = true,
    }
}

fn map_service_error(error: DnsServiceErrorType) -> Result<TxtAnswer, DnsError> {
    match error {
        ERR_NO_SUCH_NAME | ERR_NO_SUCH_RECORD => Ok(TxtAnswer::NoRecords {
            ttl: Duration::ZERO,
        }),
        ERR_TIMEOUT => Err(DnsError::Timeout),
        _ => Err(DnsError::Unavailable),
    }
}

fn outcome(ctx: &mut CallbackContext) -> Option<Result<TxtAnswer, DnsError>> {
    if ctx.malformed {
        return Some(Err(DnsError::Malformed));
    }
    if let Some(error) = ctx.service_error {
        if ctx.records.is_empty() {
            return Some(map_service_error(error));
        }
    }
    None
}

fn found_answer(ctx: &mut CallbackContext) -> TxtAnswer {
    TxtAnswer::Found {
        records: std::mem::take(&mut ctx.records),
        ttl: ctx.min_ttl.unwrap_or(Duration::ZERO),
    }
}

fn run_query_loop(sd_ref: DnsServiceRef, ctx: &mut CallbackContext) -> Result<TxtAnswer, DnsError> {
    // SAFETY: sd_ref came from a successful DNSServiceQueryRecord call and
    // is deallocated by the caller right after this loop returns.
    let fd = unsafe { DNSServiceRefSockFD(sd_ref) };
    if fd < 0 {
        return Err(DnsError::Unavailable);
    }
    let deadline = Instant::now() + QUERY_BUDGET;
    loop {
        if let Some(result) = outcome(ctx) {
            return result;
        }
        let now = Instant::now();
        if now >= deadline {
            return if ctx.records.is_empty() {
                Err(DnsError::Timeout)
            } else {
                Ok(found_answer(ctx))
            };
        }
        let remaining = deadline - now;
        let wait = if ctx.records.is_empty() {
            remaining
        } else {
            remaining.min(DRAIN_GRACE)
        };
        let wait_ms = wait.as_millis().min(5_000) as c_int;
        let mut pfd = libc::pollfd {
            fd,
            events: libc::POLLIN,
            revents: 0,
        };
        // SAFETY: pfd is a live, correctly typed pollfd for this call.
        let ready = unsafe { libc::poll(&mut pfd, 1, wait_ms) };
        if ready < 0 {
            if std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted {
                continue;
            }
            return Err(DnsError::Unavailable);
        }
        if ready == 0 {
            if !ctx.records.is_empty() {
                return Ok(found_answer(ctx));
            }
            continue;
        }
        if pfd.revents & libc::POLLIN != 0 {
            // SAFETY: sd_ref is valid until the caller deallocates it.
            let err = unsafe { DNSServiceProcessResult(sd_ref) };
            if err != 0 {
                if ctx.records.is_empty() {
                    return map_service_error(err);
                }
                return Ok(found_answer(ctx));
            }
            continue;
        }
        if pfd.revents != 0 {
            return if ctx.records.is_empty() {
                Err(DnsError::Unavailable)
            } else {
                Ok(found_answer(ctx))
            };
        }
    }
}

fn query_txt_blocking(name: &str) -> Result<TxtAnswer, DnsError> {
    let c_name = CString::new(name).map_err(|_| DnsError::Malformed)?;
    let mut boxed = Box::new(CallbackContext::default());
    let ctx_ptr: *mut c_void = &mut *boxed as *mut CallbackContext as *mut c_void;
    let mut sd_ref: DnsServiceRef = null_mut();
    // SAFETY: arguments match the dns_sd ABI; `boxed` outlives all callbacks,
    // which can only fire from run_query_loop's ProcessResult calls below.
    let create_err = unsafe {
        DNSServiceQueryRecord(
            &mut sd_ref,
            0,
            0,
            c_name.as_ptr(),
            TYPE_TXT,
            CLASS_IN,
            Some(on_txt_reply),
            ctx_ptr,
        )
    };
    if create_err != 0 {
        if !sd_ref.is_null() {
            // SAFETY: dns_sd may hand back a ref even on failure; releasing
            // a non-null ref is always correct.
            unsafe { DNSServiceRefDeallocate(sd_ref) };
        }
        return map_service_error(create_err);
    }
    if sd_ref.is_null() {
        return Err(DnsError::Unavailable);
    }
    let result = run_query_loop(sd_ref, &mut boxed);
    // SAFETY: sd_ref is ours and still valid; no further callbacks can fire
    // because ProcessResult is never called again.
    unsafe { DNSServiceRefDeallocate(sd_ref) };
    result
}

/// macOS TXT resolver backed by `DNSServiceQueryRecord`.
pub struct MacOsResolver;

#[async_trait::async_trait]
impl TxtResolver for MacOsResolver {
    async fn lookup_txt(&self, name: &DnsName) -> Result<TxtAnswer, DnsError> {
        let owned = name.as_str().to_owned();
        run_blocking_with_timeout(move || query_txt_blocking(&owned)).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    #[ignore = "live DNS lookup against a public domain"]
    async fn live_txt_lookup() {
        let resolver = MacOsResolver;
        let name = DnsName::parse("_dmarc.google.com").expect("valid name");
        let answer = resolver.lookup_txt(&name).await.expect("live lookup");
        assert!(matches!(answer, TxtAnswer::Found { .. }));
    }
}
