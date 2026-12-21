use super::*;
use crate::test_util::TempDir;
use serde_json::json;
use uuid::Uuid;

#[test]
fn decodes_hex_and_rejects_malformed_bytes() {
    assert_eq!(hex_decode("aB01"), Ok(vec![0xab, 1]));
    for invalid in ["aé0", "+a01", "ab0", " a"] {
        assert_eq!(
            hex_decode(invalid).unwrap_err(),
            "Invalid replicated-sync hex value"
        );
    }
}

#[test]
fn add_folder_transport_persists_and_lists_it() {
    let database = Database::open_memory();
    let folder = TempDir::new();
    database
        .add_folder_transport("folder-1", folder.path())
        .unwrap();

    let rows = database.configured_transports().unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].instance_id, "folder-1");
    assert_eq!(rows[0].kind, "folder");
    assert!(rows[0].enabled);
    assert_eq!(
        rows[0].config(),
        Some(TransportConfig::Folder(FolderConfig {
            path: folder.path().to_string_lossy().into_owned(),
            label: None
        }))
    );
}

#[test]
fn remove_transport_clears_config_and_deliveries() {
    let database = Database::open_memory();
    let folder = TempDir::new();
    database
        .add_folder_transport("folder-1", folder.path())
        .unwrap();
    database
            .test_connection()
            .unwrap()
            .execute(
                "INSERT INTO sync_deliveries(cid,transport_instance_id,state,attempts) VALUES ('c1','folder-1','pending',0)",
                [],
            )
            .unwrap();

    database.remove_transport("folder-1").unwrap();

    assert!(database.configured_transports().unwrap().is_empty());
    let remaining: i64 = database
        .test_connection()
        .unwrap()
        .query_row(
            "SELECT COUNT(*) FROM sync_deliveries WHERE transport_instance_id='folder-1'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(remaining, 0);
}

#[tokio::test]
async fn build_configured_transports_skips_a_disabled_or_unopenable_row() {
    let database = Database::open_memory();
    let folder = TempDir::new();
    database
        .add_folder_transport("folder-1", folder.path())
        .unwrap();
    database
            .test_connection()
            .unwrap()
            .execute(
                "INSERT INTO sync_transports(instance_id,kind,config_json,required,enabled) VALUES ('folder-2','folder','{\"path\":\"/nonexistent/definitely-not-real\"}',1,1)",
                [],
            )
            .unwrap();
    database
            .test_connection()
            .unwrap()
            .execute(
                "INSERT INTO sync_transports(instance_id,kind,config_json,required,enabled) VALUES ('folder-3','folder',?1,1,0)",
                params![serde_json::json!({"path": folder.path().to_string_lossy()}).to_string()],
            )
            .unwrap();

    let transports = build_configured_transports(&database).await;
    assert_eq!(transports.len(), 1);
    assert_eq!(transports[0].instance_id().0, "folder-1");
}

fn s3_test_config(endpoint: &str) -> crate::s3_transport::S3Config {
    crate::s3_transport::S3Config {
        endpoint: endpoint.to_string(),
        region: "us-east-1".to_string(),
        bucket: "sync-bucket".to_string(),
        prefix: "team".to_string(),
        path_style: false,
        label: Some("Team bucket".to_string()),
    }
}

fn s3_test_credentials() -> crate::s3_transport::S3Credentials {
    crate::s3_transport::S3Credentials {
        access_key_id: "AKIAEXAMPLE".to_string(),
        secret_access_key: "s3-secret-value".to_string(),
        session_token: Some("s3-session-token".to_string()),
    }
}

#[test]
fn s3_transport_config_persists_without_any_secret() {
    let database = Database::open_memory();
    let id = format!("s3-{}", Uuid::new_v4());
    database
        .add_s3_transport(
            &id,
            &s3_test_config("https://s3.us-east-1.amazonaws.com"),
            &s3_test_credentials(),
        )
        .unwrap();

    let rows = database.configured_transports().unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].kind, "s3");
    assert_eq!(
        rows[0].config(),
        Some(TransportConfig::S3(s3_test_config(
            "https://s3.us-east-1.amazonaws.com"
        )))
    );
    let lowered = rows[0].config_json.to_ascii_lowercase();
    for secret_field in [
        "secret",
        "accesskey",
        "access_key",
        "token",
        "credential",
        "akiaexample",
    ] {
        assert!(
            !lowered.contains(secret_field),
            "{secret_field} in {lowered}"
        );
    }
    assert_eq!(
        TransportSecrets::load("s3", &id).unwrap(),
        Some(TransportSecrets::S3(s3_test_credentials()))
    );
}

#[test]
fn add_s3_transport_rejects_an_invalid_config_before_writing_anything() {
    let database = Database::open_memory();
    let id = format!("s3-{}", Uuid::new_v4());
    // Plaintext HTTP to a remote host fails validation, which runs
    // before both the SQLite and the keychain writes.
    let error = database
        .add_s3_transport(
            &id,
            &s3_test_config("http://s3.example.com"),
            &s3_test_credentials(),
        )
        .unwrap_err();
    assert!(error.contains("HTTPS"), "{error}");
    assert!(database.configured_transports().unwrap().is_empty());
    assert_eq!(TransportSecrets::load("s3", &id).unwrap(), None);
}

#[tokio::test]
async fn an_s3_row_without_stored_credentials_is_skipped_and_reported_unavailable() {
    let database = Database::open_memory();
    let config_json = TransportConfig::S3(s3_test_config("https://s3.us-east-1.amazonaws.com"))
        .to_config_json()
        .unwrap();
    database
            .test_connection()
            .unwrap()
            .execute(
                "INSERT INTO sync_transports(instance_id,kind,config_json,required,enabled) VALUES (?1,'s3',?2,1,1)",
                params![format!("s3-{}", Uuid::new_v4()), config_json],
            )
            .unwrap();
    assert!(build_configured_transports(&database).await.is_empty());

    let engine = ReplicatedSync::new(Arc::new(database));
    let statuses = engine.status().await.unwrap();
    assert_eq!(statuses.len(), 1);
    assert_eq!(statuses[0].kind, "s3");
    assert_eq!(statuses[0].label.as_deref(), Some("Team bucket"));
    assert_eq!(
        statuses[0].location,
        "https://s3.us-east-1.amazonaws.com · sync-bucket/team"
    );
    assert!(statuses[0].supports_delete_data);
    assert_eq!(
        statuses[0].s3_config,
        Some(s3_test_config("https://s3.us-east-1.amazonaws.com"))
    );
    let json = serde_json::to_string(&statuses[0]).unwrap();
    assert!(json.contains("\"s3Config\":{\"endpoint\""), "{json}");
    assert!(!json.to_ascii_lowercase().contains("secret"), "{json}");
    assert!(statuses[0].health.starts_with("unavailable"));
}

#[test]
fn removing_a_connector_clears_its_row_and_its_secret() {
    let database = Database::open_memory();
    let s3_id = format!("s3-{}", Uuid::new_v4());
    database
        .add_s3_transport(
            &s3_id,
            &s3_test_config("https://s3.us-east-1.amazonaws.com"),
            &s3_test_credentials(),
        )
        .unwrap();
    let other_id = format!("s3-{}", Uuid::new_v4());
    database
        .add_s3_transport(
            &other_id,
            &s3_test_config("https://s3.us-east-1.amazonaws.com"),
            &s3_test_credentials(),
        )
        .unwrap();

    database.remove_transport(&s3_id).unwrap();
    assert_eq!(TransportSecrets::load("s3", &s3_id).unwrap(), None);
    assert!(crate::sync_connectors::secret_store::values_for(&s3_id).is_empty());
    // The other connector and its secret are untouched.
    assert!(TransportSecrets::load("s3", &other_id).unwrap().is_some());

    database.remove_transport(&other_id).unwrap();
    assert!(database.configured_transports().unwrap().is_empty());
    assert!(crate::sync_connectors::secret_store::values_for(&other_id).is_empty());
}

#[test]
fn removing_a_row_of_an_unknown_kind_clears_every_possible_secret() {
    let database = Database::open_memory();
    let id = format!("future-{}", Uuid::new_v4());
    database
            .test_connection()
            .unwrap()
            .execute(
                "INSERT INTO sync_transports(instance_id,kind,config_json,required,enabled) VALUES (?1,'carrier-pigeon','{}',1,1)",
                params![id],
            )
            .unwrap();
    TransportSecrets::S3(s3_test_credentials())
        .store(&id)
        .unwrap();
    database.remove_transport(&id).unwrap();
    assert!(crate::sync_connectors::secret_store::values_for(&id).is_empty());
}

#[tokio::test]
async fn an_unknown_kind_is_skipped_and_reported_without_a_location() {
    let database = Database::open_memory();
    database
            .test_connection()
            .unwrap()
            .execute(
                "INSERT INTO sync_transports(instance_id,kind,config_json,required,enabled) VALUES ('future-1','carrier-pigeon','{}',1,1)",
                [],
            )
            .unwrap();
    assert!(build_configured_transports(&database).await.is_empty());
    let statuses = ReplicatedSync::new(Arc::new(database))
        .status()
        .await
        .unwrap();
    assert_eq!(statuses[0].location, "");
    assert_eq!(statuses[0].label, None);
    assert!(!statuses[0].supports_delete_data);
    assert_eq!(statuses[0].health, "unavailable: not configured");
}

#[test]
fn update_renames_a_connector_without_losing_its_ledger_or_secret() {
    let database = Database::open_memory();
    let id = format!("s3-{}", Uuid::new_v4());
    database
        .add_s3_transport(
            &id,
            &s3_test_config("https://s3.us-east-1.amazonaws.com"),
            &s3_test_credentials(),
        )
        .unwrap();
    database
            .test_connection()
            .unwrap()
            .execute(
                "INSERT INTO sync_deliveries(cid,transport_instance_id,state,attempts) VALUES ('c1',?1,'delivered',1)",
                params![id],
            )
            .unwrap();
    database.set_transport_success(&id).unwrap();

    let mut renamed = database.configured_transports().unwrap()[0]
        .config()
        .unwrap();
    renamed.set_label(Some("Renamed"));
    database
        .update_transport_config(&id, &renamed, None)
        .unwrap();

    let row = &database.configured_transports().unwrap()[0];
    assert_eq!(row.config().unwrap().label(), Some("Renamed"));
    assert!(row.last_success_at.is_some());
    assert_eq!(database.delivery_counts(&id).unwrap(), (0, 1, 0));
    assert_eq!(
        TransportSecrets::load("s3", &id).unwrap(),
        Some(TransportSecrets::S3(s3_test_credentials()))
    );
}

#[test]
fn update_can_rotate_credentials_and_refuses_a_kind_change_or_invalid_config() {
    let database = Database::open_memory();
    let id = format!("s3-{}", Uuid::new_v4());
    let config = TransportConfig::S3(s3_test_config("https://s3.us-east-1.amazonaws.com"));
    database
        .add_transport(
            &id,
            &config,
            Some(&TransportSecrets::S3(s3_test_credentials())),
        )
        .unwrap();

    let mut rotated = s3_test_credentials();
    rotated.secret_access_key = "rotated-secret".to_string();
    database
        .update_transport_config(&id, &config, Some(&TransportSecrets::S3(rotated.clone())))
        .unwrap();
    assert_eq!(
        TransportSecrets::load("s3", &id).unwrap(),
        Some(TransportSecrets::S3(rotated.clone()))
    );

    let folder = TransportConfig::Folder(FolderConfig {
        path: "/tmp".to_string(),
        label: None,
    });
    assert!(database
        .update_transport_config(&id, &folder, None)
        .is_err());

    let TransportConfig::S3(mut insecure) = config.clone() else {
        unreachable!()
    };
    insecure.endpoint = "http://s3.example.com".to_string();
    assert!(database
        .update_transport_config(&id, &TransportConfig::S3(insecure), None)
        .is_err());
    // Nothing changed after the refusals.
    assert_eq!(
        database.configured_transports().unwrap()[0].config(),
        Some(config)
    );
    assert_eq!(
        TransportSecrets::load("s3", &id).unwrap(),
        Some(TransportSecrets::S3(rotated))
    );

    assert!(database
        .update_transport_config("missing", &folder, None)
        .is_err());
}

#[tokio::test]
async fn probe_s3_checks_permissions_and_an_empty_bucket_without_persisting_anything() {
    use crate::s3_transport::fake_server::FakeS3Server;
    let server = FakeS3Server::spawn().await;
    let database = Arc::new(Database::open_memory());
    let engine = ReplicatedSync::new(database.clone());

    let test = engine
        .probe_s3(&server.config("group"), &FakeS3Server::credentials())
        .await
        .unwrap();
    assert!(
        test.checks.can_list
            && test.checks.can_write
            && test.checks.can_read
            && test.checks.can_delete
    );
    assert_eq!(
        test.space_presence,
        Some(crate::enrollment::SyncSpacePresence::None)
    );
    assert!(database.configured_transports().unwrap().is_empty());
    assert!(server.state().objects.is_empty());
}

#[tokio::test]
async fn probe_s3_skips_the_group_check_when_the_key_cannot_list() {
    use crate::s3_transport::fake_server::FakeS3Server;
    let server = FakeS3Server::spawn().await;
    let mut credentials = FakeS3Server::credentials();
    credentials.secret_access_key = "wrong".to_string();
    let test = ReplicatedSync::new(Arc::new(Database::open_memory()))
        .probe_s3(&server.config(""), &credentials)
        .await
        .unwrap();
    assert!(test.checks.reachable && !test.checks.can_list);
    assert_eq!(test.space_presence, None);
}

#[tokio::test]
async fn probe_s3_rejects_an_invalid_config_before_any_request() {
    use crate::s3_transport::fake_server::FakeS3Server;
    let server = FakeS3Server::spawn().await;
    let mut config = server.config("");
    config.path_style = false; // an IP-address endpoint needs path-style
    let error = ReplicatedSync::new(Arc::new(Database::open_memory()))
        .probe_s3(&config, &FakeS3Server::credentials())
        .await
        .unwrap_err();
    // The transport's own error reaches the command typed, with its
    // sentence unchanged for Settings.
    assert!(matches!(error, AppError::Transport(_)), "{error:?}");
    assert!(error.to_string().contains("path-style"), "{error}");
    assert_eq!(server.state().faults.requests, 0);
}

#[test]
fn a_connection_test_serializes_flat_in_camel_case() {
    let test = S3ConnectionTest {
        checks: S3ProbeReport {
            reachable: true,
            can_list: true,
            versioning_enabled: Some(true),
            ..Default::default()
        },
        space_presence: Some(crate::enrollment::SyncSpacePresence::Existing),
    };
    assert_eq!(
        serde_json::to_value(&test).unwrap(),
        json!({
            "reachable": true, "canList": true, "canWrite": false, "canRead": false, "canDelete": false,
            "versioningEnabled": true, "error": null, "spacePresence": "existing"
        })
    );
}

#[tokio::test]
async fn an_added_s3_connector_reports_healthy_with_a_storage_estimate() {
    use crate::s3_transport::fake_server::FakeS3Server;
    let server = FakeS3Server::spawn().await;
    let database = Arc::new(Database::open_memory());
    let id = format!("s3-{}", Uuid::new_v4());
    database
        .add_s3_transport(&id, &server.config("group"), &FakeS3Server::credentials())
        .unwrap();
    server.state().objects.insert(
        "group/threestrands-sync/objects/ab/x.block".to_string(),
        vec![0; 10],
    );

    let statuses = ReplicatedSync::new(database).status().await.unwrap();
    assert_eq!(statuses[0].health, "healthy");
    assert_eq!(statuses[0].storage_bytes, Some(10));
    assert!(statuses[0].head_discovery);
}

#[test]
fn update_connector_renames_clears_and_rotates_credentials() {
    let database = Arc::new(Database::open_memory());
    let engine = ReplicatedSync::new(database.clone());
    let id = format!("s3-{}", Uuid::new_v4());
    database
        .add_s3_transport(
            &id,
            &s3_test_config("https://s3.us-east-1.amazonaws.com"),
            &s3_test_credentials(),
        )
        .unwrap();
    let label = || {
        database.configured_transports().unwrap()[0]
            .config()
            .unwrap()
            .label()
            .map(str::to_string)
    };

    engine
        .update_connector(&id, Some("  Personal R2 "), None)
        .unwrap();
    assert_eq!(label().as_deref(), Some("Personal R2"));

    // No label argument keeps the name.
    let rotated: ConnectorCredentials = serde_json::from_value(json!({
        "kind": "s3", "accessKeyId": "AKIAROTATED", "secretAccessKey": "rotated-secret"
    }))
    .unwrap();
    engine.update_connector(&id, None, Some(rotated)).unwrap();
    assert_eq!(label().as_deref(), Some("Personal R2"));
    match TransportSecrets::load("s3", &id).unwrap() {
        Some(TransportSecrets::S3(credentials)) => {
            assert_eq!(credentials.access_key_id, "AKIAROTATED")
        }
        other => panic!("unexpected {other:?}"),
    }

    engine.update_connector(&id, Some(""), None).unwrap();
    assert_eq!(label(), None);
}

#[test]
fn update_connector_refuses_mismatched_credentials_long_names_and_unknown_ids() {
    let database = Arc::new(Database::open_memory());
    let engine = ReplicatedSync::new(database.clone());
    let folder = TempDir::new();
    database
        .add_folder_transport("folder-1", folder.path())
        .unwrap();

    let s3: ConnectorCredentials =
        serde_json::from_value(json!({ "kind": "s3", "accessKeyId": "a", "secretAccessKey": "b" }))
            .unwrap();
    assert!(engine.update_connector("folder-1", None, Some(s3)).is_err());
    assert!(engine
        .update_connector("folder-1", Some(&"x".repeat(61)), None)
        .is_err());
    assert_eq!(
        database.configured_transports().unwrap()[0]
            .config()
            .unwrap()
            .label(),
        None
    );
    assert!(engine
        .update_connector("missing", Some("name"), None)
        .is_err());
}

#[tokio::test]
async fn status_offers_data_deletion_for_folders_and_s3() {
    let database = Database::open_memory();
    let folder = TempDir::new();
    database
        .add_folder_transport("folder-1", folder.path())
        .unwrap();
    database
        .add_s3_transport(
            &format!("s3-{}", Uuid::new_v4()),
            &s3_test_config("https://s3.us-east-1.amazonaws.com"),
            &s3_test_credentials(),
        )
        .unwrap();
    let statuses = ReplicatedSync::new(Arc::new(database))
        .status()
        .await
        .unwrap();
    let by_kind = |kind: &str| statuses.iter().find(|status| status.kind == kind).unwrap();
    assert!(by_kind("folder").supports_delete_data);
    assert!(by_kind("s3").supports_delete_data);
    assert_eq!(by_kind("folder").s3_config, None);
    assert_eq!(by_kind("folder").label, None);
}

#[tokio::test]
async fn status_reports_health_and_a_storage_estimate_for_a_real_folder() {
    let database = Database::open_memory();
    let folder = TempDir::new();
    database
        .add_folder_transport("folder-1", folder.path())
        .unwrap();

    let engine = ReplicatedSync::new(Arc::new(database));
    let statuses = engine.status().await.unwrap();
    assert_eq!(statuses.len(), 1);
    assert_eq!(statuses[0].instance_id, "folder-1");
    assert_eq!(statuses[0].health, "healthy");
    assert_eq!(statuses[0].pending, 0);
    assert!(statuses[0].storage_bytes.is_some());
}

#[tokio::test]
async fn sync_once_is_a_no_op_when_the_feature_is_disabled() {
    // `enabled()` reads THREESTRANDS_REPLICATED_SYNC, which is unset in
    // the test environment, so this never touches the OS keychain
    // (`local_replicated_keys` is only reached past that gate).
    assert!(!enabled());
    let database = Database::open_memory();
    let engine = ReplicatedSync::new(Arc::new(database));
    engine.sync_once().await.unwrap();
}
