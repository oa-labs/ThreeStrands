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

pub(super) fn set_query<'a>(url: &mut Url, pairs: impl Iterator<Item = (&'a str, &'a str)>) {
    let mut pairs: Vec<_> = pairs
        .map(|(name, value)| {
            (
                utf8_percent_encode(name, QUERY_ESCAPE).to_string(),
                utf8_percent_encode(value, QUERY_ESCAPE).to_string(),
            )
        })
        .collect();
    pairs.sort_unstable();
    let query = pairs
        .into_iter()
        .map(|(name, value)| format!("{name}={value}"))
        .collect::<Vec<_>>()
        .join("&");
    url.set_query(Some(&query));
}

pub(super) fn sign_headers(
    method: &Method,
    url: &Url,
    credentials: &rusty_s3::Credentials,
    region: &str,
    time: jiff::Timestamp,
    mut headers: HeaderMap,
    body: &[u8],
) -> Result<HeaderMap, TransportError> {
    let timestamp = time.strftime("%Y%m%dT%H%M%SZ").to_string();
    let date = time.strftime("%Y%m%d").to_string();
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
    let request_hash = sha256_hex(request.as_bytes());
    let string_to_sign = format!("AWS4-HMAC-SHA256\n{timestamp}\n{scope}\n{request_hash}");
    let date_key = hmac(format!("AWS4{}", credentials.secret()).as_bytes(), &date)?;
    let region_key = hmac(&date_key, region)?;
    let service_key = hmac(&region_key, "s3")?;
    let signing_key = hmac(&service_key, "aws4_request")?;
    let signature: String = hmac(&signing_key, &string_to_sign)?
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    let access_key = credentials.key();
    let authorization = format!(
        "AWS4-HMAC-SHA256 Credential={access_key}/{scope},SignedHeaders={signed_headers},Signature={signature}"
    );
    headers.insert(AUTHORIZATION, header_value(&authorization, true)?);
    Ok(headers)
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
        let credentials = rusty_s3::Credentials::new(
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
}
