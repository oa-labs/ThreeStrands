//! Frozen organization join-code vectors. An organization join code is a
//! persistent, cross-version format: a code created by one app version must
//! keep decoding in every later one. If any assertion here changes, the format
//! changed — bump `ORG_CODE_VERSION` and keep decoding version 1 instead.

use serde_bytes::ByteBuf;
use threestrands_sync_envelope::{
    decode_org_code, encode_org_code, OrgChannel, OrgGoogleOAuth, OrgJoinCode, OrgSource,
    ORG_CODE_VERSION, ORG_ID_LEN, ORG_READ_KEY_LEN, ORG_VERIFY_KEY_LEN,
};

const GOLDEN_STATIC_ORG_CODE: &str = include_str!("vectors/org_code_v1_static.txt");
const GOLDEN_HYBRID_ORG_CODE: &str = include_str!("vectors/org_code_v1_hybrid.txt");

fn golden_static_code() -> OrgJoinCode {
    OrgJoinCode {
        version: ORG_CODE_VERSION,
        org_id: ByteBuf::from(vec![0x42; ORG_ID_LEN]),
        org_name: "Acme Workspace".to_string(),
        google_oauth: Some(OrgGoogleOAuth {
            client_id: "123456-abc.apps.googleusercontent.com".to_string(),
            client_secret: "GOCSPX-golden-static-secret".to_string(),
            project_id: Some("acme-workspace-mail".to_string()),
            display_name: None,
            domains: vec!["acme.example".to_string()],
        }),
        channel: None,
    }
}

fn golden_hybrid_code() -> OrgJoinCode {
    OrgJoinCode {
        version: ORG_CODE_VERSION,
        org_id: ByteBuf::from(vec![0x84; ORG_ID_LEN]),
        org_name: "Northwind Corp".to_string(),
        google_oauth: Some(OrgGoogleOAuth {
            client_id: "987654-xyz.apps.googleusercontent.com".to_string(),
            client_secret: "GOCSPX-golden-hybrid-secret".to_string(),
            project_id: Some("northwind-mail".to_string()),
            display_name: Some("Northwind Mail".to_string()),
            domains: vec!["northwind.example".to_string()],
        }),
        channel: Some(OrgChannel {
            verify_key: ByteBuf::from(vec![0x11; ORG_VERIFY_KEY_LEN]),
            read_key: Some(ByteBuf::from(vec![0x22; ORG_READ_KEY_LEN])),
            sources: vec![
                OrgSource {
                    kind: "https".to_string(),
                    config_json: r#"{"url":"https://config.northwind.example/org.cbor"}"#
                        .to_string(),
                    secrets_json: None,
                },
                OrgSource {
                    kind: "s3".to_string(),
                    config_json: r#"{"bucket":"nw-org","prefix":"cfg"}"#.to_string(),
                    secrets_json: None,
                },
            ],
            poll_interval_secs: Some(3_600),
        }),
    }
}

#[test]
fn the_frozen_v1_static_org_code_decodes_and_re_encodes_identically() {
    let trimmed = GOLDEN_STATIC_ORG_CODE.trim();
    assert!(
        trimmed.len() < 400,
        "static org join code exceeded compact QR target: {}",
        trimmed.len()
    );
    let decoded = decode_org_code(GOLDEN_STATIC_ORG_CODE).unwrap();
    assert_eq!(decoded, golden_static_code());
    assert_eq!(encode_org_code(&golden_static_code()).unwrap(), trimmed);
}

#[test]
fn the_frozen_v1_hybrid_org_code_decodes_and_re_encodes_identically() {
    let trimmed = GOLDEN_HYBRID_ORG_CODE.trim();
    assert!(
        trimmed.len() < 800,
        "hybrid org join code exceeded compact QR target: {}",
        trimmed.len()
    );
    let decoded = decode_org_code(GOLDEN_HYBRID_ORG_CODE).unwrap();
    assert_eq!(decoded, golden_hybrid_code());
    assert_eq!(encode_org_code(&golden_hybrid_code()).unwrap(), trimmed);
}

/// Regenerates the frozen files. Run deliberately, only for an intentional
/// format change: `cargo test -p threestrands-sync-envelope --test
/// org_code_vectors -- --ignored regenerate`.
#[test]
#[ignore]
fn regenerate() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/vectors");
    std::fs::write(
        dir.join("org_code_v1_static.txt"),
        format!("{}\n", encode_org_code(&golden_static_code()).unwrap()),
    )
    .unwrap();
    std::fs::write(
        dir.join("org_code_v1_hybrid.txt"),
        format!("{}\n", encode_org_code(&golden_hybrid_code()).unwrap()),
    )
    .unwrap();
}
