use std::fmt;

use chrono::{DateTime, Utc};
use hmac::{KeyInit, Mac, SimpleHmac};
use percent_encoding::{utf8_percent_encode, AsciiSet, NON_ALPHANUMERIC};
use reqwest::header::{HeaderMap, HeaderValue, AUTHORIZATION, HOST};
use reqwest::Method;
use sha2::Sha256;
use threestrands_sync_transport::TransportError;
use url::{Position, Url};

use crate::signatures::sha256_hex;

const QUERY_ESCAPE: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'_')
    .remove(b'.')
    .remove(b'~');

#[derive(Clone)]
pub(super) struct Credentials {
    key: String,
    secret: String,
    token: Option<String>,
}

impl fmt::Debug for Credentials {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Credentials")
            .field("key", &self.key)
            .field("secret", &"<redacted>")
            .field("token", &self.token.as_ref().map(|_| "<redacted>"))
            .finish()
    }
}

impl Credentials {
    pub(super) fn new(key: impl Into<String>, secret: impl Into<String>) -> Self {
        Self {
            key: key.into(),
            secret: secret.into(),
            token: None,
        }
    }

    pub(super) fn new_with_token(
        key: impl Into<String>,
        secret: impl Into<String>,
        token: impl Into<String>,
    ) -> Self {
        Self {
            key: key.into(),
            secret: secret.into(),
            token: Some(token.into()),
        }
    }

    pub(super) fn key(&self) -> &str {
        &self.key
    }

    pub(super) fn secret(&self) -> &str {
        &self.secret
    }

    pub(super) fn token(&self) -> Option<&str> {
        self.token.as_deref()
    }
}

fn canonical_query<'a>(pairs: impl Iterator<Item = (&'a str, &'a str)>) -> String {
    let mut encoded: Vec<_> = pairs
        .map(|(name, value)| {
            (
                utf8_percent_encode(name, QUERY_ESCAPE).to_string(),
                utf8_percent_encode(value, QUERY_ESCAPE).to_string(),
            )
        })
        .collect();
    encoded.sort_unstable();
    encoded
        .into_iter()
        .map(|(name, value)| format!("{name}={value}"))
        .collect::<Vec<_>>()
        .join("&")
}

pub(super) fn set_query<'a>(url: &mut Url, pairs: impl Iterator<Item = (&'a str, &'a str)>) {
    let query = canonical_query(pairs);
    url.set_query(Some(&query));
}

pub(super) fn sign_headers(
    method: &Method,
    url: &Url,
    credentials: &Credentials,
    region: &str,
    time: DateTime<Utc>,
    mut headers: HeaderMap,
    body: &[u8],
) -> Result<HeaderMap, TransportError> {
    let timestamp = time.format("%Y%m%dT%H%M%SZ").to_string();
    let date = time.format("%Y%m%d").to_string();
    let payload_hash = sha256_hex(body);
    headers.insert(
        HOST,
        header_value(&url[Position::BeforeHost..Position::AfterPort], false)?,
    );
    headers.insert("x-amz-date", header_value(&timestamp, false)?);
    headers.insert("x-amz-content-sha256", header_value(&payload_hash, false)?);
    if let Some(token) = credentials.token() {
        headers.insert("x-amz-security-token", header_value(token, true)?);
    }

    let mut names: Vec<_> = headers.keys().map(|name| name.as_str()).collect();
    names.sort_unstable();
    let signed_headers = names.join(";");
    let mut canonical_headers = String::new();
    for name in names {
        let values = headers
            .get_all(name)
            .iter()
            .map(|value| {
                let value = value.to_str().map_err(|_| invalid_header())?;
                Ok(value.split_ascii_whitespace().collect::<Vec<_>>().join(" "))
            })
            .collect::<Result<Vec<_>, TransportError>>()?;
        canonical_headers.push_str(name);
        canonical_headers.push(':');
        canonical_headers.push_str(&values.join(","));
        canonical_headers.push('\n');
    }

    // S3 signs the encoded path as sent, without normalizing it or encoding
    // it a second time. Callers likewise send the already canonical query.
    let path = url.path();
    let query = url.query().unwrap_or_default();
    let request =
        format!("{method}\n{path}\n{query}\n{canonical_headers}\n{signed_headers}\n{payload_hash}");
    let scope = format!("{date}/{region}/s3/aws4_request");
    let signature = sigv4_signature(
        credentials.secret(),
        &date,
        region,
        &timestamp,
        &scope,
        &request,
    )?;
    let access_key = credentials.key();
    let authorization = format!(
        "AWS4-HMAC-SHA256 Credential={access_key}/{scope},SignedHeaders={signed_headers},Signature={signature}"
    );
    headers.insert(AUTHORIZATION, header_value(&authorization, true)?);
    Ok(headers)
}

pub(super) fn presign_get(
    mut url: Url,
    credentials: &Credentials,
    region: &str,
    time: DateTime<Utc>,
    expires_seconds: u64,
    extra_query: &[(&str, &str)],
) -> Result<Url, TransportError> {
    let timestamp = time.format("%Y%m%dT%H%M%SZ").to_string();
    let date = time.format("%Y%m%d").to_string();
    let scope = format!("{date}/{region}/s3/aws4_request");
    let credential = format!("{}/{scope}", credentials.key());
    let expires = expires_seconds.to_string();
    let host = &url[Position::BeforeHost..Position::AfterPort];

    let mut pairs: Vec<(&str, &str)> = vec![
        ("X-Amz-Algorithm", "AWS4-HMAC-SHA256"),
        ("X-Amz-Credential", &credential),
        ("X-Amz-Date", &timestamp),
        ("X-Amz-Expires", &expires),
        ("X-Amz-SignedHeaders", "host"),
    ];
    if let Some(token) = credentials.token() {
        pairs.push(("X-Amz-Security-Token", token));
    }
    pairs.extend_from_slice(extra_query);

    let query = canonical_query(pairs.into_iter());
    let path = url.path();
    let request = format!("GET\n{path}\n{query}\nhost:{host}\n\nhost\nUNSIGNED-PAYLOAD");
    let signature = sigv4_signature(
        credentials.secret(),
        &date,
        region,
        &timestamp,
        &scope,
        &request,
    )?;
    url.set_query(Some(&format!("{query}&X-Amz-Signature={signature}")));
    Ok(url)
}

fn sigv4_signature(
    secret: &str,
    date: &str,
    region: &str,
    timestamp: &str,
    scope: &str,
    canonical_request: &str,
) -> Result<String, TransportError> {
    let request_hash = sha256_hex(canonical_request.as_bytes());
    let string_to_sign = format!("AWS4-HMAC-SHA256\n{timestamp}\n{scope}\n{request_hash}");
    let date_key = hmac(format!("AWS4{secret}").as_bytes(), date)?;
    let region_key = hmac(&date_key, region)?;
    let service_key = hmac(&region_key, "s3")?;
    let signing_key = hmac(&service_key, "aws4_request")?;
    Ok(hmac(&signing_key, &string_to_sign)?
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect())
}

fn hmac(
    key: &[u8],
    message: &str,
) -> Result<hmac::digest::Output<SimpleHmac<Sha256>>, TransportError> {
    let mut mac = SimpleHmac::<Sha256>::new_from_slice(key)
        .map_err(|_| TransportError::Authentication("Invalid S3 signing key".to_owned()))?;
    mac.update(message.as_bytes());
    Ok(mac.finalize().into_bytes())
}

fn header_value(value: &str, sensitive: bool) -> Result<HeaderValue, TransportError> {
    let mut header = HeaderValue::from_str(value).map_err(|_| invalid_header())?;
    header.set_sensitive(sensitive);
    Ok(header)
}

fn invalid_header() -> TransportError {
    TransportError::Permanent("Invalid S3 request header".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_aws_get_object_example() {
        // https://docs.aws.amazon.com/AmazonS3/latest/developerguide/sig-v4-header-based-auth.html
        let url = Url::parse("https://examplebucket.s3.amazonaws.com/test.txt").unwrap();
        let credentials = Credentials::new(
            "AKIAIOSFODNN7EXAMPLE",
            "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY",
        );
        let time = "2013-05-24T00:00:00Z".parse().unwrap();
        let mut headers = HeaderMap::new();
        headers.insert("range", HeaderValue::from_static("bytes=0-9"));
        let headers = sign_headers(
            &Method::GET,
            &url,
            &credentials,
            "us-east-1",
            time,
            headers,
            b"",
        )
        .unwrap();
        assert_eq!(
            headers[AUTHORIZATION],
            concat!(
                "AWS4-HMAC-SHA256 Credential=AKIAIOSFODNN7EXAMPLE/20130524/us-east-1/s3/aws4_request,",
                "SignedHeaders=host;range;x-amz-content-sha256;x-amz-date,",
                "Signature=f0e8bdb87c964420e857bd35b5d6ed310bd44f0170aba48dd91039c6036bdb41",
            )
        );
        assert!(headers[AUTHORIZATION].is_sensitive());
    }

    #[test]
    fn query_uses_sigv4_sorting_and_escaping() {
        let mut url = Url::parse("https://bucket.example/").unwrap();
        set_query(
            &mut url,
            [("versioning", ""), ("prefix", "日 /%+~"), ("prefix", "z")].into_iter(),
        );
        assert_eq!(
            url.query(),
            Some("prefix=%E6%97%A5%20%2F%25%2B~&prefix=z&versioning=")
        );
    }

    #[test]
    fn presign_get_matches_aws_examples() {
        let time: DateTime<Utc> = "2013-05-24T00:00:00Z".parse().unwrap();
        let url = Url::parse("https://examplebucket.s3.amazonaws.com/test.txt").unwrap();
        let credentials = Credentials::new(
            "AKIAIOSFODNN7EXAMPLE",
            "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY",
        );

        let signed =
            presign_get(url.clone(), &credentials, "us-east-1", time, 86_400, &[]).unwrap();
        assert_eq!(
            signed.as_str(),
            "https://examplebucket.s3.amazonaws.com/test.txt?X-Amz-Algorithm=AWS4-HMAC-SHA256&X-Amz-Credential=AKIAIOSFODNN7EXAMPLE%2F20130524%2Fus-east-1%2Fs3%2Faws4_request&X-Amz-Date=20130524T000000Z&X-Amz-Expires=86400&X-Amz-SignedHeaders=host&X-Amz-Signature=aeeed9bbccd4d02ee5c0109b86d86835f995330da4c265957d157751f604d404"
        );

        let with_token = Credentials::new_with_token(
            "AKIAIOSFODNN7EXAMPLE",
            "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY",
            "oej5cie4uctureturdtuc5dctd",
        );
        let signed = presign_get(url.clone(), &with_token, "us-east-1", time, 86_400, &[]).unwrap();
        assert_eq!(
            signed.as_str(),
            "https://examplebucket.s3.amazonaws.com/test.txt?X-Amz-Algorithm=AWS4-HMAC-SHA256&X-Amz-Credential=AKIAIOSFODNN7EXAMPLE%2F20130524%2Fus-east-1%2Fs3%2Faws4_request&X-Amz-Date=20130524T000000Z&X-Amz-Expires=86400&X-Amz-Security-Token=oej5cie4uctureturdtuc5dctd&X-Amz-SignedHeaders=host&X-Amz-Signature=bf77b83a7135594046c90a7e7e10cf1a4c8f8ecc1d541d0f42bea6b7670870c7"
        );

        let signed = presign_get(
            url.clone(),
            &credentials,
            "us-east-1",
            time,
            86_400,
            &[("response-content-type", "text/plain")],
        )
        .unwrap();
        assert_eq!(
            signed.as_str(),
            "https://examplebucket.s3.amazonaws.com/test.txt?X-Amz-Algorithm=AWS4-HMAC-SHA256&X-Amz-Credential=AKIAIOSFODNN7EXAMPLE%2F20130524%2Fus-east-1%2Fs3%2Faws4_request&X-Amz-Date=20130524T000000Z&X-Amz-Expires=86400&X-Amz-SignedHeaders=host&response-content-type=text%2Fplain&X-Amz-Signature=9cee3ba363b3a52fed152d18bb250d52a459d0905600d9b032825a3794ffd2cb"
        );

        let signed = presign_get(
            url,
            &credentials,
            "us-east-1",
            time,
            86_400,
            &[(
                "response-content-disposition",
                "attachment; filename=\"a b.txt\"",
            )],
        )
        .unwrap();
        assert!(
            signed.as_str().contains(
                "response-content-disposition=attachment%3B%20filename%3D%22a%20b.txt%22"
            ),
            "got: {signed}"
        );
        assert!(!signed.as_str().contains('+'), "unexpected '+' in {signed}");
    }
}
