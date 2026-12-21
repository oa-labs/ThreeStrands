//! Fallback resolver for platforms without a TXT backend (Android included).
//! These targets still compile; lookups simply report
//! [`DnsError::Unsupported`] so callers degrade to "unavailable" checks.

use super::{DnsError, DnsName, TxtAnswer, TxtResolver};

pub struct UnsupportedResolver;

#[async_trait::async_trait]
impl TxtResolver for UnsupportedResolver {
    async fn lookup_txt(&self, _name: &DnsName) -> Result<TxtAnswer, DnsError> {
        Err(DnsError::Unsupported)
    }
}
