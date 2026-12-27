use percent_encoding::percent_decode_str;
use quick_xml::escape::resolve_xml_entity;
use quick_xml::events::{BytesStart, Event};
use quick_xml::{Reader, XmlVersion};
use threestrands_sync_transport::TransportError;

const S3_XML_NS: &str = "http://s3.amazonaws.com/doc/2006-03-01/";

pub(super) struct ListObjectsV2Response {
    pub contents: Vec<ListObjectsContent>,
    pub next_continuation_token: Option<String>,
}

pub(super) struct ListObjectsContent {
    pub key: String,
    pub size: u64,
}

#[derive(Default)]
struct ContentBuilder {
    key: Option<String>,
    size: Option<u64>,
}

#[derive(Clone, Copy)]
enum Field {
    EncodingType,
    NextContinuationToken,
    Key,
    Size,
}

fn corruption() -> TransportError {
    TransportError::Corruption(
        "the storage server returned an unreadable object listing".to_owned(),
    )
}

fn valid_root_namespace(root: &BytesStart<'_>) -> bool {
    match root.try_get_attribute("xmlns") {
        Ok(None) => true,
        Ok(Some(attr)) => attr
            .normalized_value(XmlVersion::Implicit1_0)
            .is_ok_and(|value| value.as_ref() == S3_XML_NS),
        Err(_) => false,
    }
}

pub(super) fn parse_response(body: &str) -> Result<ListObjectsV2Response, TransportError> {
    let mut reader = Reader::from_str(body);
    let mut saw_root = false;
    let mut depth: usize = 0;
    let mut encoding_type: Option<String> = None;
    let mut next_continuation_token: Option<String> = None;
    let mut contents: Vec<ListObjectsContent> = Vec::new();
    let mut current_content: Option<ContentBuilder> = None;
    let mut active_field: Option<(Field, String)> = None;

    loop {
        match reader.read_event().map_err(|_| corruption())? {
            Event::Start(tag) => {
                match depth {
                    0 => {
                        if saw_root
                            || tag.name().as_ref() != "ListBucketResult"
                            || !valid_root_namespace(&tag)
                        {
                            return Err(corruption());
                        }
                        saw_root = true;
                    }
                    1 => match tag.name().as_ref() {
                        "Contents" => current_content = Some(ContentBuilder::default()),
                        "EncodingType" => {
                            active_field = Some((Field::EncodingType, String::new()));
                        }
                        "NextContinuationToken" => {
                            active_field = Some((Field::NextContinuationToken, String::new()));
                        }
                        _ => {}
                    },
                    2 if current_content.is_some() => match tag.name().as_ref() {
                        "Key" => active_field = Some((Field::Key, String::new())),
                        "Size" => active_field = Some((Field::Size, String::new())),
                        _ => {}
                    },
                    _ => {}
                }
                depth = depth.saturating_add(1);
            }
            Event::Empty(tag) => match depth {
                0 => {
                    if saw_root
                        || tag.name().as_ref() != "ListBucketResult"
                        || !valid_root_namespace(&tag)
                    {
                        return Err(corruption());
                    }
                    saw_root = true;
                }
                1 if tag.name().as_ref() == "Contents" => return Err(corruption()),
                _ => {}
            },
            Event::End(tag) => {
                if depth == 0 {
                    return Err(corruption());
                }
                depth -= 1;
                match depth {
                    0 if tag.name().as_ref() != "ListBucketResult" => return Err(corruption()),
                    1 if tag.name().as_ref() == "Contents" => {
                        let builder = current_content.take().ok_or_else(corruption)?;
                        let (Some(key), Some(size)) = (builder.key, builder.size) else {
                            return Err(corruption());
                        };
                        contents.push(ListObjectsContent { key, size });
                    }
                    1 => {
                        if let Some((field, text)) = active_field.take() {
                            match field {
                                Field::EncodingType => {
                                    encoding_type = Some(text.trim().to_owned());
                                }
                                Field::NextContinuationToken => {
                                    let trimmed = text.trim();
                                    if !trimmed.is_empty() {
                                        next_continuation_token = Some(trimmed.to_owned());
                                    }
                                }
                                Field::Key | Field::Size => return Err(corruption()),
                            }
                        }
                    }
                    2 if current_content.is_some() => {
                        if let Some((field, text)) = active_field.take() {
                            let builder = current_content.as_mut().ok_or_else(corruption)?;
                            match field {
                                Field::Key => builder.key = Some(text),
                                Field::Size => {
                                    let size =
                                        text.trim().parse::<u64>().map_err(|_| corruption())?;
                                    builder.size = Some(size);
                                }
                                Field::EncodingType | Field::NextContinuationToken => {
                                    return Err(corruption());
                                }
                            }
                        }
                    }
                    _ => {}
                }
            }
            Event::Text(text) => {
                if let Some((_, buf)) = active_field.as_mut() {
                    buf.push_str(&text);
                }
            }
            Event::CData(text) => {
                if let Some((_, buf)) = active_field.as_mut() {
                    buf.push_str(&text);
                }
            }
            Event::GeneralRef(reference) => {
                if let Some((_, buf)) = active_field.as_mut() {
                    if let Some(ch) = reference.resolve_char_ref().map_err(|_| corruption())? {
                        buf.push(ch);
                    } else if let Some(resolved) = resolve_xml_entity(&reference) {
                        buf.push_str(resolved);
                    } else {
                        return Err(corruption());
                    }
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }

    if !saw_root || depth != 0 {
        return Err(corruption());
    }

    if encoding_type.as_deref() == Some("url") {
        for content in &mut contents {
            let decoded = percent_decode_str(&content.key)
                .decode_utf8()
                .map_err(|_| corruption())?;
            if let std::borrow::Cow::Owned(owned) = decoded {
                content.key = owned;
            }
        }
    }

    Ok(ListObjectsV2Response {
        contents,
        next_continuation_token,
    })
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
    fn handles_entities_late_encoding_type_spaces_and_empty_results() {
        let body = r#"<ListBucketResult>
  <Contents>
    <Key>a&amp;b%20c&#33; </Key>
    <Size> 42 </Size>
  </Contents>
  <EncodingType>url</EncodingType>
</ListBucketResult>"#;
        let parsed = parse_response(body).unwrap();
        assert_eq!(parsed.contents.len(), 1);
        assert_eq!(parsed.contents[0].key, "a&b c! ");
        assert_eq!(parsed.contents[0].size, 42);
        assert_eq!(parsed.next_continuation_token, None);

        let raw_spaces = r#"<ListBucketResult>
  <Contents>
    <Key> leading and trailing </Key>
    <Size>0</Size>
  </Contents>
</ListBucketResult>"#;
        let parsed = parse_response(raw_spaces).unwrap();
        assert_eq!(parsed.contents[0].key, " leading and trailing ");

        for empty in [
            "<ListBucketResult/>",
            "<ListBucketResult></ListBucketResult>",
            r#"<ListBucketResult xmlns="http://s3.amazonaws.com/doc/2006-03-01/"/>"#,
        ] {
            let parsed = parse_response(empty).unwrap();
            assert!(parsed.contents.is_empty());
            assert_eq!(parsed.next_continuation_token, None);
        }
    }

    #[test]
    fn rejects_an_unrelated_response_namespace_or_malformed_contents() {
        for body in [
            "<Error><Code>AccessDenied</Code></Error>",
            r#"<ListBucketResult xmlns="urn:other"></ListBucketResult>"#,
            "<ListBucketResult><Contents></ListBucketResult>",
            "<ListBucketResult><Contents/></ListBucketResult>",
            "<ListBucketResult><Contents><Key>only-key</Key></Contents></ListBucketResult>",
            "<ListBucketResult><Contents><Size>12</Size></Contents></ListBucketResult>",
            "<ListBucketResult><Contents><Key>bad</Key><Size>nope</Size></Contents></ListBucketResult>",
            "<ListBucketResult><Contents><Key>%FF</Key><Size>1</Size></Contents><EncodingType>url</EncodingType></ListBucketResult>",
            "<ListBucketResult><Contents><Key>a&unknown;</Key><Size>1</Size></Contents></ListBucketResult>",
        ] {
            assert!(
                matches!(parse_response(body), Err(TransportError::Corruption(_))),
                "expected corruption for {body}"
            );
        }
    }
}
