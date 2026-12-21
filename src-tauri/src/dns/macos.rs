//! macOS TXT lookups via `DNSServiceQueryRecord` (libSystem's `dns_sd`).
//!
//! The query is blocking, so it runs on Tokio's blocking pool behind the
//! timeout in [`super::run_blocking_with_timeout`]. The reply callback only
//! copies RDATA bytes out and hands them to the shared wire parser; the
//! service reference is deallocated on every path.
//!
//! The query asks for intermediate results so that an authoritative "no such
//! name" or "no such record" is reported instead of the query staying open
//! until the timeout. That also delivers CNAME steps as callbacks, so the
//! callback keeps only TXT/IN additions.

use std::cell::RefCell;
use std::ffi::{c_char, c_int, c_void, CString};
use std::ptr::null_mut;
use std::time::{Duration, Instant};

use super::wire::parse_txt_rdata;
use super::{run_blocking_with_timeout, DnsError, DnsName, TxtAnswer, TxtRecord, TxtResolver};

type DnsServiceRef = *mut c_void;
type DnsServiceErrorType = c_int;

const CLASS_IN: u16 = 1;
const TYPE_TXT: u16 = 16;

// dns_sd.h flags.
const FLAG_ADD: u32 = 0x2;
const FLAG_RETURN_INTERMEDIATES: u32 = 0x1000;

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
struct CallbackState {
    records: Vec<TxtRecord>,
    min_ttl: Option<Duration>,
    service_error: Option<DnsServiceErrorType>,
    malformed: bool,
}

/// Shared between the query loop and the C callback. The callback runs
/// inside `DNSServiceProcessResult` and so mutates this behind the loop's
/// back: it is only ever reached through shared references, with the
/// mutation inside a `RefCell`, so the compiler cannot assume it is
/// unchanged across that FFI call.
#[derive(Default)]
struct CallbackContext {
    state: RefCell<CallbackState>,
}

impl CallbackContext {
    fn with_state<T>(&self, f: impl FnOnce(&mut CallbackState) -> T) -> Result<T, DnsError> {
        // The callback and the loop never overlap (the callback only runs
        // during ProcessResult, when the loop holds no borrow), so a failed
        // borrow means a reentrant call we refuse rather than panic on.
        let mut state = self
            .state
            .try_borrow_mut()
            .map_err(|_| DnsError::Unavailable)?;
        Ok(f(&mut state))
    }
}

fn record_reply(
    state: &mut CallbackState,
    flags: u32,
    error_code: DnsServiceErrorType,
    rrtype: u16,
    rrclass: u16,
    rdata: Option<&[u8]>,
    ttl: u32,
) {
    if error_code != 0 {
        if state.service_error.is_none() {
            state.service_error = Some(error_code);
        }
        return;
    }
    // Removals (no Add flag) and intermediate steps such as CNAMEs are not
    // part of the TXT answer.
    if flags & FLAG_ADD == 0 || rrtype != TYPE_TXT || rrclass != CLASS_IN {
        return;
    }
    let Some(bytes) = rdata else {
        state.malformed = true;
        return;
    };
    if bytes.is_empty() || state.records.len() >= MAX_TXT_RECORDS {
        state.malformed = true;
        return;
    }
    match parse_txt_rdata(bytes) {
        Ok(record) => {
            state.records.push(record);
            let ttl = Duration::from_secs(u64::from(ttl));
            state.min_ttl = Some(match state.min_ttl {
                Some(current) => current.min(ttl),
                None => ttl,
            });
        }
        Err(_) => state.malformed = true,
    }
}

extern "C" fn on_txt_reply(
    _sd_ref: DnsServiceRef,
    flags: u32,
    _interface_index: u32,
    error_code: DnsServiceErrorType,
    _full_name: *const c_char,
    rrtype: u16,
    rrclass: u16,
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
    // invoke this callback; it is only read through a shared reference.
    let ctx = unsafe { &*context.cast_const().cast::<CallbackContext>() };
    let rdata = if rdata.is_null() || rdlen == 0 {
        None
    } else {
        // SAFETY: dns_sd guarantees `rdlen` readable bytes at `rdata` for
        // the duration of the callback.
        Some(unsafe { std::slice::from_raw_parts(rdata.cast::<u8>(), usize::from(rdlen)) })
    };
    // A refused borrow drops this reply; the loop then times out or reports
    // what it already has.
    let _ =
        ctx.with_state(|state| record_reply(state, flags, error_code, rrtype, rrclass, rdata, ttl));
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

fn outcome(state: &CallbackState) -> Option<Result<TxtAnswer, DnsError>> {
    if state.malformed {
        return Some(Err(DnsError::Malformed));
    }
    if let Some(error) = state.service_error {
        if state.records.is_empty() {
            return Some(map_service_error(error));
        }
    }
    None
}

fn found_answer(state: &mut CallbackState) -> TxtAnswer {
    TxtAnswer::Found {
        records: std::mem::take(&mut state.records),
        ttl: state.min_ttl.unwrap_or(Duration::ZERO),
    }
}

/// The answer so far once the loop decides to stop: the records seen, or
/// `empty` when there are none.
fn conclude(ctx: &CallbackContext, empty: DnsError) -> Result<TxtAnswer, DnsError> {
    ctx.with_state(|state| {
        if state.records.is_empty() {
            Err(empty)
        } else {
            Ok(found_answer(state))
        }
    })?
}

fn run_query_loop(sd_ref: DnsServiceRef, ctx: &CallbackContext) -> Result<TxtAnswer, DnsError> {
    // SAFETY: sd_ref came from a successful DNSServiceQueryRecord call and
    // is deallocated by the caller right after this loop returns.
    let fd = unsafe { DNSServiceRefSockFD(sd_ref) };
    if fd < 0 {
        return Err(DnsError::Unavailable);
    }
    let deadline = Instant::now() + QUERY_BUDGET;
    loop {
        if let Some(result) = ctx.with_state(|state| outcome(state))? {
            return result;
        }
        let have_records = ctx.with_state(|state| !state.records.is_empty())?;
        let now = Instant::now();
        if now >= deadline {
            return conclude(ctx, DnsError::Timeout);
        }
        let remaining = deadline - now;
        let wait = if have_records {
            remaining.min(DRAIN_GRACE)
        } else {
            remaining
        };
        let wait_ms = c_int::try_from(wait.as_millis().min(5_000)).unwrap_or(5_000);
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
            if have_records {
                return conclude(ctx, DnsError::Timeout);
            }
            continue;
        }
        if pfd.revents & libc::POLLIN != 0 {
            // SAFETY: sd_ref is valid until the caller deallocates it. The
            // loop holds no borrow of `ctx` across this call, which may run
            // the callback.
            let err = unsafe { DNSServiceProcessResult(sd_ref) };
            if err != 0 {
                let has = ctx.with_state(|state| !state.records.is_empty())?;
                if !has {
                    return map_service_error(err);
                }
                return conclude(ctx, DnsError::Unavailable);
            }
            continue;
        }
        if pfd.revents != 0 {
            return conclude(ctx, DnsError::Unavailable);
        }
    }
}

fn query_txt_blocking(name: &str) -> Result<TxtAnswer, DnsError> {
    let c_name = CString::new(name).map_err(|_| DnsError::Malformed)?;
    let ctx = Box::new(CallbackContext::default());
    let ctx_ptr: *mut c_void = (&*ctx as *const CallbackContext).cast_mut().cast();
    let mut sd_ref: DnsServiceRef = null_mut();
    // SAFETY: arguments match the dns_sd ABI; `ctx` outlives all callbacks,
    // which can only fire from run_query_loop's ProcessResult calls below.
    let create_err = unsafe {
        DNSServiceQueryRecord(
            &mut sd_ref,
            FLAG_RETURN_INTERMEDIATES,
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
    let result = run_query_loop(sd_ref, &ctx);
    // SAFETY: sd_ref is ours and still valid; no further callbacks can fire
    // because ProcessResult is never called again.
    unsafe { DNSServiceRefDeallocate(sd_ref) };
    drop(ctx);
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

    const TXT_RDATA: &[u8] = b"\x05v=spf\x03one";

    #[test]
    fn keeps_txt_additions_and_reports_min_ttl() {
        let mut state = CallbackState::default();
        record_reply(
            &mut state,
            FLAG_ADD,
            0,
            TYPE_TXT,
            CLASS_IN,
            Some(TXT_RDATA),
            600,
        );
        record_reply(
            &mut state,
            FLAG_ADD,
            0,
            TYPE_TXT,
            CLASS_IN,
            Some(TXT_RDATA),
            300,
        );
        assert!(outcome(&state).is_none());
        assert_eq!(
            found_answer(&mut state),
            TxtAnswer::Found {
                records: vec![
                    TxtRecord {
                        strings: vec![b"v=spf".to_vec(), b"one".to_vec()]
                    };
                    2
                ],
                ttl: Duration::from_secs(300),
            }
        );
    }

    #[test]
    fn ignores_intermediate_cnames_removals_and_other_classes() {
        let mut state = CallbackState::default();
        // An intermediate CNAME step (RDATA is a name, not TXT strings).
        record_reply(
            &mut state,
            FLAG_ADD,
            0,
            5,
            CLASS_IN,
            Some(b"\x03www\x00"),
            60,
        );
        // A removal of a previously added record.
        record_reply(&mut state, 0, 0, TYPE_TXT, CLASS_IN, Some(TXT_RDATA), 60);
        // Not class IN.
        record_reply(&mut state, FLAG_ADD, 0, TYPE_TXT, 3, Some(TXT_RDATA), 60);
        assert!(state.records.is_empty());
        assert!(!state.malformed);
        assert!(outcome(&state).is_none());
    }

    #[test]
    fn negative_answers_become_no_records() {
        for error in [ERR_NO_SUCH_RECORD, ERR_NO_SUCH_NAME] {
            let mut state = CallbackState::default();
            record_reply(&mut state, FLAG_ADD, error, TYPE_TXT, CLASS_IN, None, 0);
            assert_eq!(
                outcome(&state),
                Some(Ok(TxtAnswer::NoRecords {
                    ttl: Duration::ZERO
                }))
            );
        }
    }

    #[test]
    fn malformed_or_missing_txt_rdata_is_refused() {
        for rdata in [None, Some(&b""[..]), Some(&b"\x09short"[..])] {
            let mut state = CallbackState::default();
            record_reply(&mut state, FLAG_ADD, 0, TYPE_TXT, CLASS_IN, rdata, 60);
            assert_eq!(outcome(&state), Some(Err(DnsError::Malformed)));
        }
    }

    #[tokio::test]
    #[ignore = "live DNS lookup against a public domain"]
    async fn live_txt_lookup() {
        let resolver = MacOsResolver;
        let name = DnsName::parse("_dmarc.google.com").expect("valid name");
        let answer = resolver.lookup_txt(&name).await.expect("live lookup");
        assert!(matches!(answer, TxtAnswer::Found { .. }));
    }

    #[tokio::test]
    #[ignore = "live DNS lookup against a public domain"]
    async fn live_missing_name_is_no_records_not_timeout() {
        let resolver = MacOsResolver;
        let name = DnsName::parse("threestrands-nonexistent-selector._domainkey.google.com")
            .expect("valid name");
        let started = std::time::Instant::now();
        let answer = resolver.lookup_txt(&name).await;
        assert!(
            matches!(answer, Ok(TxtAnswer::NoRecords { .. })),
            "{answer:?} after {:?}",
            started.elapsed()
        );
    }
}
