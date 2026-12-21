//! Windows TXT lookups via `DnsQuery_W` (dnsapi.dll) through the pinned
//! `windows` crate.
//!
//! The `windows` crate types the result list as `DNS_RECORDA`; for a `_W`
//! query the allocation is the wide variant, whose layout differs only in
//! pointer width interpretation (name and TXT strings are `PWSTR` there).
//! The walk below reads those pointers as wide strings, copies everything
//! out, and frees the list with `DnsFree` on every path.

use std::ptr::null_mut;
use std::time::Duration;

use windows::core::{PCWSTR, PSTR};
use windows::Win32::Foundation::{DNS_ERROR_RCODE_NAME_ERROR, DNS_INFO_NO_RECORDS};
use windows::Win32::NetworkManagement::Dns::{
    DnsFree, DnsFreeRecordList, DnsQuery_W, DNS_QUERY_STANDARD, DNS_RECORDA, DNS_TYPE_TEXT,
};

use super::{run_blocking_with_timeout, DnsError, DnsName, TxtAnswer, TxtRecord, TxtResolver};

const MAX_TXT_RECORDS: usize = 32;
const MAX_LIST_NODES: usize = 1024;
const MAX_TXT_STRINGS: usize = 1024;
const MAX_TXT_RECORD_LEN: usize = 8 * 1024;
/// `ERROR_TIMEOUT` from Win32.
const ERROR_TIMEOUT: u32 = 1460;

/// Copy one result list into owned records.
///
/// # Safety
/// `head` must be null or a `DnsFree`-owned list as returned by
/// `DnsQuery_W` for a TXT query. The list is only read here; the caller
/// frees it.
unsafe fn collect_records(head: *mut DNS_RECORDA) -> Result<TxtAnswer, DnsError> {
    let mut records: Vec<TxtRecord> = Vec::new();
    let mut min_ttl: Option<Duration> = None;
    let mut node = head;
    let mut visited = 0usize;
    while !node.is_null() {
        visited += 1;
        if visited > MAX_LIST_NODES {
            return Err(DnsError::Malformed);
        }
        // SAFETY: `node` is a live list cell per the caller contract; the
        // visited bound keeps a corrupt or cyclic list from looping.
        let record = unsafe { &*node };
        if record.wType == DNS_TYPE_TEXT.0 {
            if records.len() >= MAX_TXT_RECORDS {
                return Err(DnsError::Malformed);
            }
            let strings = unsafe { copy_txt_strings(record) }?;
            let ttl = Duration::from_secs(record.dwTtl as u64);
            min_ttl = Some(match min_ttl {
                Some(current) => current.min(ttl),
                None => ttl,
            });
            records.push(TxtRecord { strings });
        }
        node = record.pNext;
    }
    match min_ttl {
        Some(ttl) => Ok(TxtAnswer::Found { records, ttl }),
        None => Ok(TxtAnswer::NoRecords {
            ttl: Duration::ZERO,
        }),
    }
}

/// # Safety
/// `record` must be a live TXT record from a `DnsQuery_W` result list. The
/// string array is the variable-length tail of the allocation, so element
/// `i` is addressed from the field's real location, not from a copy.
unsafe fn copy_txt_strings(record: &DNS_RECORDA) -> Result<Vec<Vec<u8>>, DnsError> {
    let txt = std::ptr::addr_of!(record.Data.TXT);
    // SAFETY: txt points into the live allocation (see safety contract).
    let count = unsafe { (*txt).dwStringCount } as usize;
    if count == 0 || count > MAX_TXT_STRINGS {
        return Err(DnsError::Malformed);
    }
    let base = std::ptr::addr_of!((*txt).pStringArray).cast::<PSTR>();
    let mut strings = Vec::with_capacity(count);
    let mut total = 0usize;
    for i in 0..count {
        // SAFETY: offset i is within the allocation's string array when
        // count came from that allocation.
        let narrow = unsafe { *base.add(i) };
        if narrow.is_null() {
            return Err(DnsError::Malformed);
        }
        // The `_W` allocation stores PWSTR pointers where the crate's
        // DNS_RECORDA layout has PSTR; both are single pointers.
        let wide = PCWSTR(narrow.0 as *const u16);
        // SAFETY: wide is a null-terminated UTF-16 string owned by the
        // result list, which outlives this copy.
        let text = match unsafe { wide.to_string() } {
            Ok(text) => text,
            Err(_) => return Err(DnsError::Malformed),
        };
        total += text.len();
        if total > MAX_TXT_RECORD_LEN {
            return Err(DnsError::Malformed);
        }
        strings.push(text.into_bytes());
    }
    Ok(strings)
}

fn query_txt_blocking(name: &str) -> Result<TxtAnswer, DnsError> {
    let wide: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
    let mut results: *mut DNS_RECORDA = null_mut();
    // SAFETY: name is NUL-terminated and outlives the call; results receives
    // either null or a DnsFree-owned list that we free below on every path.
    let status = unsafe {
        DnsQuery_W(
            PCWSTR(wide.as_ptr()),
            DNS_TYPE_TEXT,
            DNS_QUERY_STANDARD,
            None,
            &mut results,
            None,
        )
    };
    let code = status.0;
    if code != 0 {
        if !results.is_null() {
            // SAFETY: a non-null result on failure is still a DnsFree-owned
            // list (documented behavior is null, but free defensively).
            unsafe { DnsFree(Some(results.cast()), DnsFreeRecordList) };
        }
        return match code {
            x if x == DNS_ERROR_RCODE_NAME_ERROR.0 || x == DNS_INFO_NO_RECORDS as u32 => {
                Ok(TxtAnswer::NoRecords {
                    ttl: Duration::ZERO,
                })
            }
            ERROR_TIMEOUT => Err(DnsError::Timeout),
            _ => Err(DnsError::Unavailable),
        };
    }
    if results.is_null() {
        return Ok(TxtAnswer::NoRecords {
            ttl: Duration::ZERO,
        });
    }
    // SAFETY: results is the DnsFree-owned list from the successful query.
    let collected = unsafe { collect_records(results) };
    // SAFETY: every non-null list from DnsQuery_W is freed exactly once,
    // here, after all bytes have been copied out.
    unsafe { DnsFree(Some(results.cast()), DnsFreeRecordList) };
    collected
}

/// Windows TXT resolver backed by `DnsQuery_W`.
pub struct WindowsResolver;

#[async_trait::async_trait]
impl TxtResolver for WindowsResolver {
    async fn lookup_txt(&self, name: &DnsName) -> Result<TxtAnswer, DnsError> {
        let owned = name.as_str().to_owned();
        run_blocking_with_timeout(move || query_txt_blocking(&owned)).await
    }
}
