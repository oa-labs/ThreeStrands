use super::*;

fn config(endpoint: &str) -> S3Config {
    S3Config {
        endpoint: endpoint.to_string(),
        region: "us-east-1".to_string(),
        bucket: "sync-bucket".to_string(),
        prefix: String::new(),
        path_style: false,
        label: None,
    }
}

fn credentials() -> S3Credentials {
    S3Credentials {
        access_key_id: "AKIAEXAMPLE".to_string(),
        secret_access_key: "secret/with+chars".to_string(),
        session_token: None,
    }
}

#[test]
fn accepts_a_typical_aws_config() {
    let validated = validate_config(&config("https://s3.us-east-1.amazonaws.com")).unwrap();
    assert_eq!(validated.bucket, "sync-bucket");
    assert_eq!(validated.prefix, "");
}

#[test]
fn rejects_plaintext_http_to_a_remote_host_but_allows_loopback_path_style() {
    assert!(validate_config(&config("http://s3.example.com")).is_err());
    let mut local = config("http://127.0.0.1:9000");
    local.path_style = true;
    assert!(validate_config(&local).is_ok());
}

#[test]
fn requires_path_style_for_an_address_endpoint() {
    let error = validate_config(&config("http://127.0.0.1:9000")).unwrap_err();
    assert!(error.contains("path-style"), "{error}");
    assert!(validate_config(&config("https://10.0.0.5")).is_err());
}

#[test]
fn rejects_user_info_query_and_fragment_in_the_endpoint() {
    assert!(validate_config(&config("https://key:secret@s3.example.com")).is_err());
    assert!(validate_config(&config("https://s3.example.com/?X-Amz-Signature=abc")).is_err());
    assert!(validate_config(&config("https://s3.example.com/#frag")).is_err());
}

#[test]
fn bucket_names_follow_the_s3_rules() {
    for good in ["abc", "my-sync.bucket", "a1b2c3", &"a".repeat(63)] {
        assert!(validate_bucket(good).is_ok(), "{good}");
    }
    for bad in [
        "ab",
        &"a".repeat(64),
        "Upper",
        "-leading",
        "trailing-",
        "dot..dot",
        "192.168.1.1",
        "under_score",
        "sp ace",
        "",
    ] {
        assert!(validate_bucket(bad).is_err(), "{bad}");
    }
}

#[test]
fn prefixes_cannot_climb_or_smuggle_characters() {
    assert_eq!(validate_prefix("").unwrap(), "");
    assert_eq!(validate_prefix("threestrands/").unwrap(), "threestrands");
    assert_eq!(validate_prefix("a/b_c/d-e.f").unwrap(), "a/b_c/d-e.f");
    for bad in [
        "/leading",
        "a//b",
        "../escape",
        "a/../b",
        "a/./b",
        ".",
        "a b",
        "a?b",
        "a%2fb",
        &"a".repeat(257),
    ] {
        assert!(validate_prefix(bad).is_err(), "{bad}");
    }
    assert!(validate_prefix(&"a".repeat(256)).is_ok());
}

#[test]
fn regions_are_plain_tokens() {
    assert!(validate_region("auto").is_ok());
    assert!(validate_region("eu-central-003").is_ok());
    assert!(validate_region("").is_err());
    assert!(validate_region("us east").is_err());
    assert!(validate_region(&"a".repeat(65)).is_err());
}

#[test]
fn credentials_reject_whitespace_and_control_characters() {
    assert!(validate_credentials(&credentials()).is_ok());
    let mut bad = credentials();
    bad.secret_access_key = "has space".to_string();
    assert!(validate_credentials(&bad).is_err());
    let mut bad = credentials();
    bad.access_key_id = String::new();
    assert!(validate_credentials(&bad).is_err());
    let mut bad = credentials();
    bad.access_key_id = "AKIA/INVALID".to_string();
    assert!(validate_credentials(&bad).is_err());
    let mut bad = credentials();
    bad.session_token = Some("tok\nen".to_string());
    assert!(validate_credentials(&bad).is_err());
}

#[test]
fn credentials_debug_output_is_redacted() {
    let mut creds = credentials();
    creds.session_token = Some("session-token-value".to_string());
    let debug = format!("{creds:?}");
    assert!(!debug.contains("AKIAEXAMPLE"));
    assert!(!debug.contains("secret/with+chars"));
    assert!(!debug.contains("session-token-value"));
}

#[test]
fn config_json_round_trips_with_defaults() {
    let parsed: S3Config = serde_json::from_str(
        r#"{"endpoint":"https://s3.example.com","region":"auto","bucket":"b-1"}"#,
    )
    .unwrap();
    assert_eq!(parsed.prefix, "");
    assert!(!parsed.path_style);
    assert_eq!(parsed.label, None);
    let json = serde_json::to_string(&parsed).unwrap();
    assert_eq!(serde_json::from_str::<S3Config>(&json).unwrap(), parsed);
}

#[test]
fn object_and_head_keys_mirror_the_folder_layout() {
    let mut with_prefix = config("https://s3.example.com");
    with_prefix.prefix = "team/threestrands".to_string();
    let transport = S3Transport::new("s3-a", &with_prefix, &credentials()).unwrap();
    let cid = Cid::for_bytes(b"layout");
    let key = transport.object_key(&cid).unwrap();
    assert_eq!(
        key,
        format!(
            "team/threestrands/threestrands-sync/objects/{}/{}.block",
            &cid.0[..2],
            cid.0
        )
    );
    assert_eq!(transport.cid_from_object_key(&key), Some(cid.clone()));

    let device = DeviceId::from_bytes([0xab; 16]);
    assert_eq!(
        transport.head_key(&device),
        format!(
            "team/threestrands/threestrands-sync/heads/{}.head",
            "ab".repeat(16)
        )
    );

    let bare = S3Transport::new("s3-b", &config("https://s3.example.com"), &credentials()).unwrap();
    assert!(bare
        .object_key(&cid)
        .unwrap()
        .starts_with("threestrands-sync/objects/"));
}

#[test]
fn object_paths_refuse_keys_that_the_url_builder_would_normalize() {
    let transport =
        S3Transport::new("s3", &config("https://s3.example.com"), &credentials()).unwrap();
    for key in ["/unrelated", "corpus/./example", "corpus/../unrelated"] {
        assert!(transport.object_url(key).is_err());
    }
}

#[test]
fn object_key_parsing_rejects_anything_but_the_exact_shape() {
    let transport =
        S3Transport::new("s3", &config("https://s3.example.com"), &credentials()).unwrap();
    let cid = Cid::for_bytes(b"shape");
    let prefix = transport.objects_prefix();
    let wrong_shard = format!("{prefix}zz/{}.block", cid.0);
    let wrong_suffix = format!("{prefix}{}/{}.tmp", &cid.0[..2], cid.0);
    let nested = format!("{prefix}{}/x/{}.block", &cid.0[..2], cid.0);
    let outside = format!("elsewhere/{}/{}.block", &cid.0[..2], cid.0);
    for key in [wrong_shard, wrong_suffix, nested, outside] {
        assert_eq!(transport.cid_from_object_key(&key), None, "{key}");
    }
}

#[test]
fn error_codes_map_to_typed_errors() {
    use reqwest::StatusCode;
    let body = |code: &str| format!("<Error><Code>{code}</Code><Message>msg</Message></Error>");
    assert!(matches!(
        map_status_error(StatusCode::FORBIDDEN, &body("AccessDenied")),
        TransportError::Authentication(_)
    ));
    assert!(matches!(
        map_status_error(StatusCode::FORBIDDEN, &body("SignatureDoesNotMatch")),
        TransportError::Authentication(_)
    ));
    assert!(matches!(
        map_status_error(StatusCode::FORBIDDEN, &body("InvalidAccessKeyId")),
        TransportError::Authentication(_)
    ));
    match map_status_error(StatusCode::FORBIDDEN, &body("RequestTimeTooSkewed")) {
        TransportError::Authentication(message) => {
            assert!(message.contains("clock"), "{message}")
        }
        other => panic!("unexpected {other:?}"),
    }
    assert!(matches!(
        map_status_error(StatusCode::SERVICE_UNAVAILABLE, &body("SlowDown")),
        TransportError::Quota(_)
    ));
    assert!(matches!(
        map_status_error(StatusCode::TOO_MANY_REQUESTS, ""),
        TransportError::Quota(_)
    ));
    assert!(matches!(
        map_status_error(StatusCode::INTERNAL_SERVER_ERROR, &body("InternalError")),
        TransportError::Transient(_)
    ));
    assert!(matches!(
        map_status_error(StatusCode::MOVED_PERMANENTLY, ""),
        TransportError::Permanent(_)
    ));
    assert!(matches!(
        map_status_error(StatusCode::NOT_FOUND, &body("NoSuchBucket")),
        TransportError::Permanent(_)
    ));
    assert!(matches!(
        map_status_error(StatusCode::BAD_REQUEST, &body("InvalidArgument")),
        TransportError::Permanent(_)
    ));
}

#[test]
fn error_messages_surface_only_code_and_message() {
    let verbose = "<Error><Code>SignatureDoesNotMatch</Code><Message>bad sig</Message>\
            <AWSAccessKeyId>AKIAEXAMPLE</AWSAccessKeyId><StringToSign>AWS4-HMAC-SHA256 secret-ish</StringToSign>\
            <CanonicalRequest>GET /?X-Amz-Security-Token=tok</CanonicalRequest></Error>";
    let message = map_status_error(reqwest::StatusCode::FORBIDDEN, verbose).to_string();
    assert!(message.contains("SignatureDoesNotMatch"));
    assert!(!message.contains("AKIAEXAMPLE"));
    assert!(!message.contains("StringToSign"));
    assert!(!message.contains("X-Amz-Security-Token"));
}

#[test]
fn provider_messages_are_bounded() {
    let long = format!(
        "<Error><Code>X</Code><Message>{}</Message></Error>",
        "m".repeat(5000)
    );
    assert!(
        provider_message(reqwest::StatusCode::BAD_REQUEST, &long)
            .chars()
            .count()
            <= MAX_ERROR_MESSAGE_CHARS
    );
}
