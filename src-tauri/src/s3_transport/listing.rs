use std::borrow::Cow;

use quick_xml::{events::Event, Reader};
use rusty_s3::actions::{ListObjectsV2, ListObjectsV2Response};
use threestrands_sync_transport::TransportError;

pub(super) fn parse_response(body: &str) -> Result<ListObjectsV2Response, TransportError> {
    let body = with_list_namespace(body);
    ListObjectsV2::parse_response(&body).map_err(|_| {
        TransportError::Corruption(
            "the storage server returned an unreadable object listing".to_owned(),
        )
    })
}

fn with_list_namespace(body: &str) -> Cow<'_, str> {
    let mut reader = Reader::from_str(body);
    reader.config_mut().trim_text(true);
    loop {
        match reader.read_event() {
            Ok(Event::Start(root))
                if root.name().as_ref() == "ListBucketResult"
                    && matches!(root.try_get_attribute("xmlns"), Ok(None)) =>
            {
                // Some S3-compatible endpoints omit the default namespace.
                // Add it only to this unqualified root so the same parser
                // handles encoded keys and pagination in both responses.
                if let Ok(end) = usize::try_from(reader.buffer_position()) {
                    if let Some((before, after)) = body.split_at_checked(end.saturating_sub(1)) {
                        return Cow::Owned(format!(
                            r#"{before} xmlns="http://s3.amazonaws.com/doc/2006-03-01/"{after}"#
                        ));
                    }
                }
                break;
            }
            Ok(Event::Decl(_) | Event::Comment(_) | Event::PI(_)) => {}
            Ok(Event::Text(text)) if text.is_empty() => {}
            _ => break,
        }
    }
    Cow::Borrowed(body)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_namespaced_and_unqualified_list_results() {
        for xmlns in ["", r#" xmlns="http://s3.amazonaws.com/doc/2006-03-01/""#] {
            let body = format!(
                r#"<?xml version="1.0"?>
<ListBucketResult{xmlns}>
  <Name>test-bucket</Name>
  <EncodingType>url</EncodingType>
  <IsTruncated>true</IsTruncated>
  <NextContinuationToken>next-page</NextContinuationToken>
  <Contents>
    <Key>example%2Fitem%20one.txt</Key>
    <LastModified>2026-01-01T00:00:00Z</LastModified>
    <ETag>"checksum"</ETag>
    <Size>12</Size>
  </Contents>
</ListBucketResult>"#
            );
            let parsed = parse_response(&body).unwrap();
            assert_eq!(parsed.contents.len(), 1);
            assert_eq!(parsed.contents[0].key, "example/item one.txt");
            assert_eq!(parsed.contents[0].size, 12);
            assert_eq!(parsed.next_continuation_token.as_deref(), Some("next-page"));
        }
    }

    #[test]
    fn rejects_an_unrelated_response_or_namespace() {
        for body in [
            "<Error><Code>AccessDenied</Code></Error>",
            r#"<ListBucketResult xmlns="urn:other"></ListBucketResult>"#,
            "<ListBucketResult><Contents></ListBucketResult>",
        ] {
            assert!(matches!(
                parse_response(body),
                Err(TransportError::Corruption(_))
            ));
        }
    }
}
