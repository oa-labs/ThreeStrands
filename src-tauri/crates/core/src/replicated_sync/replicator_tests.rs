use super::*;
use threestrands_sync_transport::fake::FakeTransport;

fn fields(names: &[&str]) -> BTreeSet<String> {
    names.iter().map(|name| name.to_string()).collect()
}

fn snippet_payload(id: &str, name: &str) -> Value {
    serde_json::json!({"id": id, "name": name, "body": "body", "createdAt": "2026-01-01T00:00:00Z"})
}

#[test]
fn conflicted_contact_does_not_block_other_entities_and_is_retried_later() {
    let db = Database::open_memory();
    let owner = db
        .save_contact_profile(&crate::models::SaveContactRequest {
            birthday: None,
            keep_in_touch: None,
            id: Some("local-owner".into()),
            display_name: Some("Local owner".into()),
            role: None,
            company: None,
            phone: None,
            location: None,
            bio: None,
            notes: Some("Keep local profile".into()),
            links: vec![],
            photo_data: None,
            favorite: false,
            addresses: vec!["shared@example.com".into()],
            time_zone: None,
        })
        .unwrap();
    let contact = json!({"id":"remote-contact","displayName":"Remote person","role":null,"company":null,"location":null,"bio":null,"notes":null,"links":[],"photoData":null,"favorite":false,"addresses":["shared@example.com"]});
    db.record_replicated_write(
        EntityType::Contact,
        "remote-contact",
        &fields(&[
            "id",
            "displayName",
            "role",
            "company",
            "location",
            "bio",
            "notes",
            "links",
            "photoData",
            "favorite",
            "addresses",
        ]),
        &contact,
    )
    .unwrap();
    db.record_replicated_write(
        EntityType::Snippet,
        "remote-snippet",
        &fields(&["id", "name", "body", "createdAt"]),
        &snippet_payload("remote-snippet", "Materialized despite contact conflict"),
    )
    .unwrap();

    db.materialize_touched_entities(&[
        (EntityType::Contact, "remote-contact".into()),
        (EntityType::Snippet, "remote-snippet".into()),
    ])
    .unwrap();
    let snippet: Option<String> = db
        .test_connection()
        .unwrap()
        .query_row(
            "SELECT name FROM snippets WHERE id='remote-snippet'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(
        snippet.as_deref(),
        Some("Materialized despite contact conflict")
    );
    let queued:i64=db.test_connection().unwrap().query_row("SELECT COUNT(*) FROM pending_entity_materializations WHERE entity_type='contact' AND entity_id='remote-contact'",[],|row|row.get(0)).unwrap();
    assert_eq!(queued, 1);
    assert!(db.get_contact_profile("remote-contact").unwrap().is_none());

    db.save_contact_profile(&crate::models::SaveContactRequest {
        birthday: None,
        keep_in_touch: None,
        id: Some(owner.id),
        display_name: Some("Local owner".into()),
        role: None,
        company: None,
        phone: None,
        location: None,
        bio: None,
        notes: Some("Keep local profile".into()),
        links: vec![],
        photo_data: None,
        favorite: false,
        addresses: vec!["owner@example.com".into()],
        time_zone: None,
    })
    .unwrap();
    // No newer remote snapshot is needed; pending projection state is
    // retried even when this call has no newly touched entities.
    db.materialize_touched_entities(&[]).unwrap();
    let queued:i64=db.test_connection().unwrap().query_row("SELECT COUNT(*) FROM pending_entity_materializations WHERE entity_type='contact' AND entity_id='remote-contact'",[],|row|row.get(0)).unwrap();
    assert_eq!(queued, 0);
    let remote = db.get_contact_profile("remote-contact").unwrap().unwrap();
    assert_eq!(remote.addresses, vec!["shared@example.com"]);
}

#[tokio::test]
async fn pull_device_state_rejects_oversized_chunk_index_and_chunk() {
    let database = Database::open_memory();
    let keys = test_keys(&database);
    let peer_db = Database::open_memory();
    let peer_keys = test_keys(&peer_db);
    let transport = FakeTransport::new("shared");

    let index_bytes = serde_json::to_vec(&ChunkIndex {
        chunk_cids: (0..=MAX_CHUNKS_PER_SNAPSHOT)
            .map(|i| compute_cid(format!("missing-{i}").as_bytes()))
            .collect(),
    })
    .unwrap();
    let index_cid = compute_cid(&index_bytes);
    transport
        .put_object(&TransportCid(index_cid.clone()), &index_bytes)
        .await
        .unwrap();
    let head = signed_head_for(&peer_keys, 1, Some(index_cid));
    let err = pull_device_state(
        &database,
        &transport,
        &peer_keys.signing_key.verifying_key(),
        &keys,
        &head,
        &mut Vec::new(),
    )
    .await
    .unwrap_err();
    assert_eq!(err, "A snapshot's chunk index is malformed");

    let huge_chunk = vec![0u8; threestrands_sync_envelope::limits::MAX_CHUNK_WIRE_BYTES + 1];
    let huge_cid = compute_cid(&huge_chunk);
    transport
        .put_object(&TransportCid(huge_cid.clone()), &huge_chunk)
        .await
        .unwrap();
    let index_bytes = serde_json::to_vec(&ChunkIndex {
        chunk_cids: vec![huge_cid],
    })
    .unwrap();
    let index_cid = compute_cid(&index_bytes);
    transport
        .put_object(&TransportCid(index_cid.clone()), &index_bytes)
        .await
        .unwrap();
    let head = signed_head_for(&peer_keys, 2, Some(index_cid));
    let err = pull_device_state(
        &database,
        &transport,
        &peer_keys.signing_key.verifying_key(),
        &keys,
        &head,
        &mut Vec::new(),
    )
    .await
    .unwrap_err();
    assert_eq!(
        err,
        "A fetched snapshot chunk exceeds the maximum chunk size"
    );
}

#[test]
fn a_contact_record_from_an_older_build_keeps_local_birthday_and_keep_in_touch() {
    let db = Database::open_memory();
    db.save_contact_profile(&crate::models::SaveContactRequest {
        birthday: Some("03-14".into()),
        keep_in_touch: None,
        id: Some("kit-contact".into()),
        display_name: Some("Local".into()),
        role: None,
        company: None,
        phone: None,
        location: None,
        bio: None,
        notes: None,
        links: vec![],
        photo_data: None,
        favorite: false,
        addresses: vec!["kit@example.com".into()],
        time_zone: None,
    })
    .unwrap();
    let local = db
        .set_keep_in_touch(&["kit-contact".into()], Some(21))
        .unwrap()
        .remove(0);
    // The exact key set every build before 0.67.0 sends.
    let legacy = json!({"id":"kit-contact","displayName":"Renamed elsewhere","role":null,"company":null,"location":null,"bio":null,"notes":null,"links":[],"photoData":null,"favorite":false,"addresses":["kit@example.com"]});
    db.upsert_synced_contact(&legacy).unwrap();
    let merged = db.get_contact_profile("kit-contact").unwrap().unwrap();
    assert_eq!(merged.display_name.as_deref(), Some("Renamed elsewhere"));
    assert_eq!(merged.birthday.as_deref(), Some("03-14"));
    assert_eq!(merged.keep_in_touch, local.keep_in_touch);

    // A current build's record carries both keys, so it can clear them.
    let mut current = serde_json::to_value(crate::models::ContactRecord::from(&merged)).unwrap();
    current["birthday"] = Value::Null;
    current["keepInTouch"] = json!({});
    db.upsert_synced_contact(&current).unwrap();
    let cleared = db.get_contact_profile("kit-contact").unwrap().unwrap();
    assert_eq!(cleared.birthday, None);
    assert_eq!(cleared.keep_in_touch, crate::models::KeepInTouch::default());
}

#[test]
fn a_contact_record_from_an_older_build_keeps_the_local_phone() {
    let db = Database::open_memory();
    let saved = db
        .save_contact_profile(&crate::models::SaveContactRequest {
            id: Some("phone-contact".into()),
            display_name: Some("Sam".into()),
            role: None,
            company: None,
            phone: Some("+1 (555) 234-5678".into()),
            location: None,
            bio: None,
            notes: None,
            links: vec![],
            photo_data: None,
            favorite: false,
            addresses: vec!["sam@example.com".into()],
            birthday: None,
            keep_in_touch: None,
            time_zone: None,
        })
        .unwrap();
    let legacy = json!({"id":saved.id,"displayName":"Sam Renamed","role":null,"company":null,"location":null,"bio":null,"notes":null,"links":[],"photoData":null,"favorite":false,"addresses":["sam@example.com"],"birthday":null,"keepInTouch":{},"timeZone":null});
    db.upsert_synced_contact(&legacy).unwrap();
    let merged = db.get_contact_profile("phone-contact").unwrap().unwrap();
    assert_eq!(merged.display_name.as_deref(), Some("Sam Renamed"));
    assert_eq!(merged.phone.as_deref(), Some("+1 (555) 234-5678"));
    let mut current = legacy.clone();
    current["phone"] = Value::Null;
    db.upsert_synced_contact(&current).unwrap();
    assert_eq!(
        db.get_contact_profile("phone-contact")
            .unwrap()
            .unwrap()
            .phone,
        None
    );
}

#[test]
fn a_contact_record_from_an_older_build_keeps_the_local_time_zone() {
    let db = Database::open_memory();
    db.set_contact_time_zone("zone@example.com", Some("Zed"), Some("Asia/Tokyo"))
        .unwrap();
    let id = db.list_saved_contact_profiles().unwrap().remove(0).id;
    let legacy = json!({"id":id,"displayName":"Zed","role":null,"company":null,"location":null,"bio":null,"notes":null,"links":[],"photoData":null,"favorite":false,"addresses":["zone@example.com"],"birthday":null,"keepInTouch":{}});
    db.upsert_synced_contact(&legacy).unwrap();
    assert_eq!(
        db.contact_time_zone("zone@example.com").unwrap().as_deref(),
        Some("Asia/Tokyo")
    );
    let mut current = legacy.clone();
    current["timeZone"] = Value::Null;
    db.upsert_synced_contact(&current).unwrap();
    assert_eq!(db.contact_time_zone("zone@example.com").unwrap(), None);
}

#[test]
fn a_recorded_contact_survives_snapshot_and_merge_into_another_replica() {
    let database = Database::open_memory();
    let keys = test_keys(&database);
    let contact = json!({"id":"synced-contact","displayName":"Synced person","role":null,"company":null,"location":null,"bio":null,"notes":null,"links":[],"photoData":null,"favorite":false,"addresses":["synced@example.com"]});
    database
        .record_replicated_write(
            EntityType::Contact,
            "synced-contact",
            &fields(&[
                "id",
                "displayName",
                "role",
                "company",
                "location",
                "bio",
                "notes",
                "links",
                "photoData",
                "favorite",
                "addresses",
            ]),
            &contact,
        )
        .unwrap();

    database.take_local_snapshot(keys.device_id, 1, 1).unwrap();
    let state = database.load_replica_state().unwrap();

    let other = Database::open_memory();
    let touched = other.merge_replica_state(&state).unwrap();
    other.materialize_touched_entities(&touched).unwrap();
    let synced = other
        .get_contact_profile("synced-contact")
        .unwrap()
        .unwrap();
    assert_eq!(synced.display_name.as_deref(), Some("Synced person"));
    assert_eq!(synced.addresses, vec!["synced@example.com"]);
}

#[test]
fn concurrent_contact_group_membership_edits_merge_without_a_conflict() {
    let save = |database: &Database, email: &str| {
        database
            .save_contact_profile(&crate::models::SaveContactRequest {
                id: None,
                display_name: Some(email.into()),
                role: None,
                company: None,
                phone: None,
                location: None,
                bio: None,
                notes: None,
                links: Vec::new(),
                photo_data: None,
                favorite: false,
                addresses: vec![email.into()],
                birthday: None,
                keep_in_touch: None,
                time_zone: None,
            })
            .unwrap()
            .id
    };
    let record = |database: &Database, write: crate::db::contact_groups::ContactGroupWrite| {
        let payload = database
            .contact_group_record(&write.group.id)
            .unwrap()
            .unwrap();
        database
            .record_replicated_write(
                EntityType::ContactGroup,
                &write.group.id,
                &write.fields,
                &payload,
            )
            .unwrap();
        write.group
    };
    let exchange = |from: &Database, to: &Database| {
        let touched = to
            .merge_replica_state(&from.load_replica_state().unwrap())
            .unwrap();
        to.materialize_touched_entities(&touched).unwrap();
    };
    let (a, b) = (Database::open_memory(), Database::open_memory());
    let [ada, bob, cyd] = ["ada@example.com", "bob@example.com", "cyd@example.com"].map(|email| {
        let id = save(&a, email);
        assert_eq!(save(&b, email), id);
        id
    });
    let group = record(
        &a,
        a.create_contact_group("Board", &[ada.clone(), bob.clone()], &[], None, None)
            .unwrap(),
    );
    exchange(&a, &b);
    assert_eq!(
        b.get_contact_group(&group.id).unwrap().unwrap().member_ids,
        vec![ada.clone(), bob.clone()]
    );

    record(
        &a,
        a.remove_contact_group_members(&group.id, std::slice::from_ref(&bob))
            .unwrap(),
    );
    record(
        &b,
        b.add_contact_group_members(&group.id, std::slice::from_ref(&cyd), &[])
            .unwrap(),
    );
    exchange(&a, &b);
    exchange(&b, &a);
    for database in [&a, &b] {
        assert_eq!(
            database
                .get_contact_group(&group.id)
                .unwrap()
                .unwrap()
                .member_ids,
            vec![ada.clone(), cyd.clone()]
        );
        assert!(database.list_frontier_conflicts().unwrap().is_empty());
    }

    a.delete_contact_group(&group.id).unwrap();
    a.record_replicated_deletion(EntityType::ContactGroup, &group.id)
        .unwrap();
    exchange(&a, &b);
    assert!(b.get_contact_group(&group.id).unwrap().is_none());
    assert!(b.get_contact_profile(&ada).unwrap().is_some());
}

/// Synthetic key material matching whatever device id
/// `record_replicated_write` already provisioned for `database`. Never
/// touches the OS keychain — that's what makes this different from
/// `Database::local_replicated_keys`.
fn test_keys(database: &Database) -> LocalKeys {
    let device_id = {
        let mut connection = database.test_connection().unwrap();
        let tx = connection.transaction().unwrap();
        let device_id = ensure_space_and_device(&tx).unwrap();
        tx.commit().unwrap();
        device_id
    };
    let signing_key = threestrands_sync_envelope::HybridSigningKey::generate();
    database
        .trust_device_public_key(&device_id, &signing_key.verifying_key())
        .unwrap();
    LocalKeys {
        signing_key,
        k_epoch: [7u8; 32],
        key_epoch: 0,
        earlier_epoch_keys: BTreeMap::new(),
        device_id: EnvelopeDeviceId::from_bytes(device_id),
        sync_space_id: b"test-space".to_vec(),
    }
}

/// The same device's keys, as they would be after its group rotated to
/// `key_epoch`, holding `earlier` for older epochs.
fn at_epoch(
    keys: &LocalKeys,
    key_epoch: u32,
    k_epoch: [u8; 32],
    earlier: &[(u32, [u8; 32])],
) -> LocalKeys {
    LocalKeys {
        signing_key: keys.signing_key.clone(),
        k_epoch,
        key_epoch,
        earlier_epoch_keys: earlier.iter().copied().collect(),
        device_id: keys.device_id,
        sync_space_id: keys.sync_space_id.clone(),
    }
}

fn trust(database: &Database, keys: &LocalKeys) {
    database
        .trust_device_public_key(keys.device_id.as_bytes(), &keys.signing_key.verifying_key())
        .unwrap();
}

fn fake(name: &str) -> Vec<Arc<dyn SyncTransport>> {
    vec![Arc::new(FakeTransport::new(name))]
}

/// A local snippet write as the app makes one: the app table first, then
/// the replica.
fn write_snippet(database: &Database, id: &str, name: &str) {
    database
            .test_connection()
            .unwrap()
            .execute(
                "INSERT INTO snippets(id, name, body, created_at) VALUES (?1, ?2, 'body', '2026-01-01T00:00:00Z')
                 ON CONFLICT(id) DO UPDATE SET name=excluded.name",
                params![id, name],
            )
            .unwrap();
    database
        .record_replicated_write(
            EntityType::Snippet,
            id,
            &fields(&["id", "name", "body", "createdAt"]),
            &snippet_payload(id, name),
        )
        .unwrap();
}

fn rename_snippet(database: &Database, id: &str, name: &str) {
    database
        .test_connection()
        .unwrap()
        .execute("UPDATE snippets SET name=?2 WHERE id=?1", params![id, name])
        .unwrap();
    database
        .record_replicated_write(
            EntityType::Snippet,
            id,
            &fields(&["name"]),
            &snippet_payload(id, name),
        )
        .unwrap();
}

fn delete_snippet(database: &Database, id: &str) {
    database
        .test_connection()
        .unwrap()
        .execute("DELETE FROM snippets WHERE id=?1", params![id])
        .unwrap();
    database
        .record_replicated_deletion(EntityType::Snippet, id)
        .unwrap();
}

fn stored_snippet_name(database: &Database, id: &str) -> Option<String> {
    database
        .test_connection()
        .unwrap()
        .query_row(
            "SELECT name FROM snippets WHERE id=?1",
            params![id],
            |row| row.get(0),
        )
        .optional()
        .unwrap()
}

fn state_objects(database: &Database) -> Vec<(String, String, i64)> {
    let connection = database.test_connection().unwrap();
    let mut statement = connection
            .prepare("SELECT cid, object_kind, state_sequence FROM sync_objects WHERE state_sequence IS NOT NULL ORDER BY object_kind, cid")
            .unwrap();
    let rows = statement
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    rows
}

async fn published_head(
    transports: &[Arc<dyn SyncTransport>],
    keys: &LocalKeys,
) -> Option<SignedDeviceHead> {
    transports[0]
        .resolve_heads(&[HeadLocator {
            device_id: keys.device_id,
            remote_id: None,
        }])
        .await
        .unwrap()
        .into_iter()
        .next()
}

#[test]
fn snapshot_capture_keeps_dirty_until_storage_and_preserves_a_racing_write() {
    let database = Database::open_memory();
    let keys = test_keys(&database);
    write_snippet(&database, "one", "before");

    let (_, generation) = database.take_local_snapshot(keys.device_id, 1, 1).unwrap();
    assert!(
        database.local_state_status().unwrap().0,
        "a crash before storage must leave the replica dirty"
    );

    rename_snippet(&database, "one", "after");
    database
        .test_with_transaction(|tx| {
            crate::db::sync_state::clear_dirty_if_generation(tx, generation)
        })
        .unwrap();
    assert!(
        database.local_state_status().unwrap().0,
        "storing an older snapshot must not clear a later write"
    );
}

#[tokio::test]
async fn sealing_stores_one_snapshot_and_only_reseals_after_a_change() {
    let database = Database::open_memory();
    let keys = test_keys(&database);
    let transport = TransportInstanceId("folder-a".to_string());
    write_snippet(&database, "one", "n");

    assert!(database
        .seal_local_state(&keys, std::slice::from_ref(&transport))
        .unwrap());
    let first = state_objects(&database);
    assert!(first
        .iter()
        .any(|(_, kind, sequence)| kind == "state_index" && *sequence == 1));
    assert!(first.iter().any(|(_, kind, _)| kind == "state_chunk"));
    let (pending, _, _) = database.delivery_counts("folder-a").unwrap();
    assert_eq!(pending as usize, first.len());

    assert!(
        !database
            .seal_local_state(&keys, std::slice::from_ref(&transport))
            .unwrap(),
        "nothing changed"
    );

    rename_snippet(&database, "one", "n2");
    assert!(database
        .seal_local_state(&keys, std::slice::from_ref(&transport))
        .unwrap());
    let second = state_objects(&database);
    assert!(
        second.iter().all(|(_, _, sequence)| *sequence == 2),
        "only the current snapshot is kept locally"
    );
}

#[tokio::test]
async fn a_rotation_reseals_the_replica_under_the_new_key() {
    let database = Database::open_memory();
    let keys = test_keys(&database);
    write_snippet(&database, "one", "n");
    assert!(database.seal_local_state(&keys, &[]).unwrap());
    assert!(!database.seal_local_state(&keys, &[]).unwrap());
    let rotated = at_epoch(&keys, 1, [9u8; 32], &[(0, keys.k_epoch)]);
    assert!(database.seal_local_state(&rotated, &[]).unwrap());
    assert_eq!(database.local_state_status().unwrap(), (false, 2, Some(1)));
}

#[tokio::test]
async fn push_delivers_the_snapshot_and_points_the_head_at_it() {
    let database = Database::open_memory();
    let keys = test_keys(&database);
    let transports = fake("folder-a");
    write_snippet(&database, "one", "n");

    let outcome = push_local_state(&database, &keys, &transports)
        .await
        .unwrap();
    assert!(outcome.sealed_snapshot);
    assert_eq!(outcome.failed, 0);
    assert!(outcome.delivered > 0);
    let (pending, delivered, failed) = database.delivery_counts("folder-a").unwrap();
    assert_eq!((pending, failed), (0, 0));
    assert!(delivered > 0);

    let head = published_head(&transports, &keys).await.unwrap().head;
    assert_eq!(head.state_sequence, 1);
    let index_cid = state_objects(&database)
        .into_iter()
        .find(|(_, kind, _)| kind == "state_index")
        .unwrap()
        .0;
    assert_eq!(head.state_cid.as_deref(), Some(index_cid.as_str()));
}

#[tokio::test]
async fn push_keeps_a_transient_failure_pending_for_retry() {
    let database = Database::open_memory();
    write_snippet(&database, "one", "n");
    let keys = test_keys(&database);
    let fake = FakeTransport::new("folder-a");
    fake.inject_transient_outage(1000);
    let transports: Vec<Arc<dyn SyncTransport>> = vec![Arc::new(fake)];

    let outcome = push_local_state(&database, &keys, &transports)
        .await
        .unwrap();
    assert_eq!(outcome.delivered, 0);
    assert!(outcome.failed > 0);
    let (pending, delivered, failed) = database.delivery_counts("folder-a").unwrap();
    assert!(pending > 0);
    assert_eq!(delivered, 0);
    // Transient failures stay retryable rather than settling as
    // permanently failed.
    assert_eq!(failed, 0);
}

#[tokio::test]
async fn a_head_keeps_naming_the_old_snapshot_until_the_new_one_has_arrived_then_the_old_one_goes()
{
    let database = Database::open_memory();
    let keys = test_keys(&database);
    let flaky = Arc::new(FakeTransport::new("flaky"));
    let transports: Vec<Arc<dyn SyncTransport>> = vec![flaky.clone()];
    write_snippet(&database, "one", "n");
    push_local_state(&database, &keys, &transports)
        .await
        .unwrap();
    let first_objects: Vec<String> = state_objects(&database)
        .into_iter()
        .map(|(cid, _, _)| cid)
        .collect();

    rename_snippet(&database, "one", "n2");
    flaky.inject_transient_outage(1);
    push_local_state(&database, &keys, &transports)
        .await
        .unwrap();
    assert_eq!(
        published_head(&transports, &keys)
            .await
            .unwrap()
            .head
            .state_sequence,
        1
    );
    for cid in &first_objects {
        assert!(
            transports[0]
                .get_object(&TransportCid(cid.clone()))
                .await
                .is_ok(),
            "the snapshot the head names stays"
        );
    }

    database
        .test_connection()
        .unwrap()
        .execute("UPDATE sync_deliveries SET retry_at=NULL", [])
        .unwrap();
    push_local_state(&database, &keys, &transports)
        .await
        .unwrap();
    assert_eq!(
        published_head(&transports, &keys)
            .await
            .unwrap()
            .head
            .state_sequence,
        2
    );
    for cid in &first_objects {
        assert_eq!(
            transports[0].get_object(&TransportCid(cid.clone())).await,
            Err(TransportError::NotFound)
        );
    }
    let retired: i64 = database
        .test_connection()
        .unwrap()
        .query_row("SELECT COUNT(*) FROM sync_retired_objects", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(retired, 0);
}

#[tokio::test]
async fn two_devices_converge_through_a_shared_transport() {
    let (database_a, database_b) = (Database::open_memory(), Database::open_memory());
    let transports = fake("shared");
    write_snippet(&database_b, "b-1", "From B");
    let keys_b = test_keys(&database_b);
    push_local_state(&database_b, &keys_b, &transports)
        .await
        .unwrap();

    let keys_a = test_keys(&database_a);
    trust(&database_a, &keys_b);
    let outcome = pull_from_transports(&database_a, &keys_a, &transports)
        .await
        .unwrap();
    assert_eq!((outcome.merged_states, outcome.failed_transports), (1, 0));
    assert_eq!(
        stored_snippet_name(&database_a, "b-1").as_deref(),
        Some("From B")
    );

    // Nothing new: the same snapshot isn't merged again.
    assert_eq!(
        pull_from_transports(&database_a, &keys_a, &transports)
            .await
            .unwrap()
            .merged_states,
        0
    );
}

#[tokio::test]
async fn pull_reports_projected_notes_and_tasks_then_idle_pull_reports_none() {
    let (database_a, database_b) = (Database::open_memory(), Database::open_memory());
    database_b.set_beta_features_enabled(true).unwrap();
    let transports = fake("shared");
    let note = database_b.create_note("From B", "- ( ) Call\n").unwrap();
    let task = database_b
        .create_task(
            &serde_json::from_value(serde_json::json!({
                "accountId": "", "title": "Water the plants", "kind": "action"
            }))
            .unwrap(),
        )
        .unwrap();
    let keys_b = test_keys(&database_b);
    push_local_state(&database_b, &keys_b, &transports)
        .await
        .unwrap();

    let local_id = "zz-local";
    database_a
        .upsert_synced_note(
            local_id,
            &json!({ "id": local_id, "title": "From B", "body": "" }),
        )
        .unwrap();
    let keys_a = test_keys(&database_a);
    trust(&database_a, &keys_b);
    let outcome = pull_from_transports(&database_a, &keys_a, &transports)
        .await
        .unwrap();
    assert_eq!((outcome.merged_states, outcome.failed_transports), (1, 0));
    assert!(outcome
        .projected
        .iter()
        .any(|entity| { entity.entity_type == EntityType::Note && entity.entity_id == note.id }));
    assert!(outcome
        .projected
        .iter()
        .any(|entity| { entity.entity_type == EntityType::Task && entity.entity_id == task.id }));

    assert_eq!(
        database_a.get_note(local_id).unwrap().unwrap().title,
        "From B 2"
    );
    let (note_ids, _) = workspace_change_sets(&outcome.projected, &[], false);
    assert_eq!(note_ids, BTreeSet::from([note.id, local_id.to_string()]));

    // Idle: the same snapshot is not merged or projected again.
    let outcome = pull_from_transports(&database_a, &keys_a, &transports)
        .await
        .unwrap();
    assert_eq!(outcome.merged_states, 0);
    assert!(outcome.projected.is_empty());
}

#[tokio::test]
async fn cancelled_cycle_reports_peer_notes_already_committed() {
    let (local, peer) = (Database::open_memory(), Database::open_memory());
    peer.set_beta_features_enabled(true).unwrap();
    let note = peer.create_note("Peer note", "body").unwrap();
    let transports = fake("shared");
    let peer_keys = test_keys(&peer);
    push_local_state(&peer, &peer_keys, &transports)
        .await
        .unwrap();
    let local_keys = test_keys(&local);
    trust(&local, &peer_keys);

    let sink = Arc::new(crate::runtime_events::BroadcastEventSink::new());
    let mut received = sink.subscribe();
    let (ready, projected) = tokio::sync::oneshot::channel();
    tokio::select! {
        () = async {
            let mut change = WorkspaceInvalidation::new(Some(sink.clone()));
            pull_with_projection(&local, &local_keys, &transports, &mut change.pull).await.unwrap();
            ready.send(()).unwrap();
            std::future::pending().await
        } => panic!("the cycle should be cancelled"),
        result = projected => result.unwrap(),
    }
    let event = received.try_recv().unwrap();
    assert_eq!(event.event, "workspace-data-changed");
    assert_eq!(
        event.payload,
        json!({"kind": "notes", "noteIds": [note.id]})
    );
    assert!(received.try_recv().is_err());
}

#[tokio::test]
async fn pull_reports_a_projected_note_file_against_its_note() {
    let (database_a, database_b) = (Database::open_memory(), Database::open_memory());
    database_b.set_beta_features_enabled(true).unwrap();
    let transports = fake("shared");
    let keys_b = test_keys(&database_b);
    let note = database_b.create_note("Plan", "").unwrap();
    let file = database_b
        .add_note_attachment(&note.id, "a.txt", "text/plain", b"hello")
        .unwrap();
    push_local_state(&database_b, &keys_b, &transports)
        .await
        .unwrap();

    let keys_a = test_keys(&database_a);
    trust(&database_a, &keys_b);
    let outcome = pull_from_transports(&database_a, &keys_a, &transports)
        .await
        .unwrap();
    assert!(outcome.projected.iter().any(|entity| {
        entity.entity_type == EntityType::NoteAttachment
            && entity.entity_id == file.id
            && entity.note_id.as_deref() == Some(note.id.as_str())
    }));
}

#[tokio::test]
async fn pull_with_one_failed_transport_still_reports_the_notes_it_projected() {
    let (database_a, database_b) = (Database::open_memory(), Database::open_memory());
    database_b.set_beta_features_enabled(true).unwrap();
    let note = database_b.create_note("From B", "body").unwrap();
    let keys_b = test_keys(&database_b);
    let healthy: Arc<dyn SyncTransport> = Arc::new(FakeTransport::new("healthy"));
    let failing_fake = FakeTransport::new("failing");
    failing_fake.set_authentication_failure(true);
    let failing: Arc<dyn SyncTransport> = Arc::new(failing_fake);
    push_local_state(&database_b, &keys_b, std::slice::from_ref(&healthy))
        .await
        .unwrap();

    let keys_a = test_keys(&database_a);
    trust(&database_a, &keys_b);
    let outcome = pull_from_transports(&database_a, &keys_a, &[failing, healthy])
        .await
        .unwrap();
    assert_eq!((outcome.merged_states, outcome.failed_transports), (1, 1));
    assert!(outcome
        .projected
        .iter()
        .any(|entity| { entity.entity_type == EntityType::Note && entity.entity_id == note.id }));
}

#[test]
fn pending_note_projection_retry_reports_the_note_when_it_lands() {
    let source = Database::open_memory();
    source.set_beta_features_enabled(true).unwrap();
    let note = source.create_note("Retry", "body").unwrap();

    let peer = Database::open_memory();
    peer.set_beta_features_enabled(true).unwrap();
    peer.merge_replica_state(&source.load_replica_state().unwrap())
        .unwrap();
    peer.remember_pending_entity_materialization(EntityType::Note, &note.id, "test retry")
        .unwrap();
    assert!(peer.get_note(&note.id).unwrap().is_none());

    // No newly touched entities: the pending retry sweep projects the
    // note and reports it, exactly once.
    let projected = peer.materialize_touched_entities(&[]).unwrap();
    assert!(peer.get_note(&note.id).unwrap().is_some());
    assert!(projected
        .iter()
        .any(|entity| { entity.entity_type == EntityType::Note && entity.entity_id == note.id }));
    assert!(peer.materialize_touched_entities(&[]).unwrap().is_empty());
}

#[test]
fn workspace_invalidation_carries_note_ids_and_task_kind_only_for_changes() {
    let sink = crate::runtime_events::BroadcastEventSink::new();
    let mut receiver = sink.subscribe();
    let events: Option<Arc<dyn crate::runtime_events::AppEventSink>> = Some(Arc::new(sink));
    let projected = vec![
        ProjectedEntity {
            entity_type: EntityType::Note,
            entity_id: "n1".into(),
            note_id: None,
        },
        ProjectedEntity {
            entity_type: EntityType::NoteAttachment,
            entity_id: "f1".into(),
            note_id: Some("n2".into()),
        },
        ProjectedEntity {
            entity_type: EntityType::Task,
            entity_id: "t1".into(),
            note_id: None,
        },
        ProjectedEntity {
            entity_type: EntityType::Goal,
            entity_id: "g1".into(),
            note_id: None,
        },
        ProjectedEntity {
            entity_type: EntityType::Snippet,
            entity_id: "s1".into(),
            note_id: None,
        },
    ];
    let (note_ids, tasks_changed) = workspace_change_sets(&projected, &["n3".to_string()], false);
    emit_workspace_data_changed(&events, &note_ids, tasks_changed);
    let notes = receiver.try_recv().unwrap();
    assert_eq!(notes.event, "workspace-data-changed");
    assert_eq!(
        notes.payload,
        serde_json::json!({"kind": "notes", "noteIds": ["n1", "n2", "n3"]})
    );
    let tasks = receiver.try_recv().unwrap();
    assert_eq!(tasks.event, "workspace-data-changed");
    assert_eq!(tasks.payload, serde_json::json!({"kind": "tasks"}));
    assert!(receiver.try_recv().is_err());

    // An idle pull earns no invalidation at all.
    let (note_ids, tasks_changed) = workspace_change_sets(&[], &[], false);
    emit_workspace_data_changed(&events, &note_ids, tasks_changed);
    assert!(receiver.try_recv().is_err());
}

#[tokio::test]
async fn periodic_loop_keeps_the_status_heartbeat_and_stays_silent_when_idle() {
    let database = Arc::new(Database::open_memory());
    database.set_beta_features_enabled(true).unwrap();
    let sink = crate::runtime_events::BroadcastEventSink::new();
    let mut receiver = sink.subscribe();
    let events: Arc<dyn crate::runtime_events::AppEventSink> = Arc::new(sink);
    let engine =
        ReplicatedSync::new(database).with_test_sync_once(Arc::new(|| Box::pin(async { Ok(()) })));
    let probe = engine.clone();
    let handle = engine.spawn(events, || {});

    // The sink the loop registered is the one every clone shares, which
    // is what manual cycles emit through.
    assert!(probe.event_sink().is_some());

    let mut saw_status = false;
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(5);
    while !saw_status && tokio::time::Instant::now() < deadline {
        match tokio::time::timeout(std::time::Duration::from_millis(250), receiver.recv()).await {
            Ok(Ok(event)) => {
                assert_ne!(event.event, "workspace-data-changed");
                saw_status = event.event == "replicated-sync-status";
            }
            _ => {}
        }
    }
    handle.abort();
    assert!(
        saw_status,
        "periodic cycles still emit replicated-sync-status"
    );
}

#[tokio::test]
async fn mobile_offline_notes_and_tasks_round_trip_with_a_mixed_desktop_replica() {
    let (desktop, phone) = (Database::open_memory(), Database::open_memory());
    let transports = fake("shared");
    let desktop_keys = test_keys(&desktop);
    let phone_keys = test_keys(&phone);
    trust(&desktop, &phone_keys);
    trust(&phone, &desktop_keys);
    desktop.set_beta_features_enabled(true).unwrap();
    write_snippet(&desktop, "desktop-only", "A saved reply");
    let reference = desktop
        .create_note("Reference", "A reference note")
        .unwrap();
    let attached = desktop
        .add_note_attachment(&reference.id, "reference.txt", "text/plain", b"fixture")
        .unwrap();
    push_local_state(&desktop, &desktop_keys, &transports)
        .await
        .unwrap();

    let date = "2026-11-20";
    phone
        .save_daily_note_edit(date, "- [ ] Pack lunch\n- ( ) Call the library", None)
        .unwrap();
    let task = phone
        .create_task(
            &serde_json::from_value(serde_json::json!({
                "accountId": "", "title": "Water the plants", "kind": "action"
            }))
            .unwrap(),
        )
        .unwrap();
    pull_from_transports(&phone, &phone_keys, &transports)
        .await
        .unwrap();
    assert_eq!(
        stored_snippet_name(&phone, "desktop-only").as_deref(),
        Some("A saved reply")
    );
    assert!(phone.note_attachment(&attached.id).unwrap().is_some());
    phone.set_beta_features_enabled(true).unwrap();

    // Editing a previously offline task immediately after joining records a
    // full first value. A later update records only the fields it changed.
    let request = serde_json::from_value(serde_json::json!({
        "id": task.id, "dueKind": "date", "dueValue": "2026-11-21"
    }))
    .unwrap();
    phone.update_task(&request).unwrap();
    phone.reconcile_replicated_sync_backlog().unwrap();
    push_local_state(&phone, &phone_keys, &transports)
        .await
        .unwrap();
    pull_from_transports(&desktop, &desktop_keys, &transports)
        .await
        .unwrap();

    let tasks = desktop.list_note_tasks().unwrap();
    assert_eq!(tasks.len(), 1);
    assert_eq!(tasks[0].title, "Call the library");
    let note_task = &tasks[0];
    desktop
        .patch_note_item(
            &note_task.note_id,
            &note_task.marker_id,
            &note_task.updated_at,
            Some(true),
            None,
        )
        .unwrap();
    assert_eq!(
        desktop.list_tasks(None, None).unwrap()[0]
            .due_value
            .as_deref(),
        Some("2026-11-21")
    );
    desktop
        .set_task_status(&task.id, "completed", "user")
        .unwrap();
    push_local_state(&desktop, &desktop_keys, &transports)
        .await
        .unwrap();
    pull_from_transports(&phone, &phone_keys, &transports)
        .await
        .unwrap();

    let note = phone.get_daily_note(date).unwrap().unwrap();
    assert!(note.body.contains("- [ ] Pack lunch"));
    assert!(note.body.contains("- (x) Call the library"));
    let tasks = phone.list_note_tasks().unwrap();
    assert_eq!(tasks[0].marker_id, note_task.marker_id);
    assert!(tasks[0].checked);
    assert_eq!(phone.list_tasks(None, None).unwrap()[0].status, "completed");
    assert_eq!(
        stored_snippet_name(&desktop, "desktop-only").as_deref(),
        Some("A saved reply")
    );
    assert!(desktop.note_attachment(&attached.id).unwrap().is_some());
}

#[tokio::test]
async fn a_note_attachment_travels_in_its_own_objects_and_leaves_with_its_note() {
    use threestrands_sync_envelope::limits::MAX_ATTACHMENT_PART_BYTES;
    let (database_a, database_b) = (Database::open_memory(), Database::open_memory());
    database_b.set_beta_features_enabled(true).unwrap();
    let fake_transport = Arc::new(FakeTransport::new("shared"));
    let transports: Vec<Arc<dyn SyncTransport>> = vec![fake_transport.clone()];
    let keys_b = test_keys(&database_b);
    let note = database_b.create_note("Plan", "").unwrap();
    // Larger than one part, so it travels as several.
    let bytes: Vec<u8> = (0..MAX_ATTACHMENT_PART_BYTES + 10)
        .map(|index| (index * 7 % 251) as u8)
        .collect();
    let file = database_b
        .add_note_attachment(&note.id, "big.bin", "", &bytes)
        .unwrap();
    let objects_before = fake_transport.object_count();
    push_local_state(&database_b, &keys_b, &transports)
        .await
        .unwrap();
    let snapshot_bytes: i64 = database_b
        .test_connection()
        .unwrap()
        .query_row(
            "SELECT SUM(length(bytes)) FROM sync_objects WHERE state_sequence IS NOT NULL",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert!(
        snapshot_bytes < 64 * 1024,
        "the snapshot carries the file's description, not its bytes"
    );

    let keys_a = test_keys(&database_a);
    trust(&database_a, &keys_b);
    pull_from_transports(&database_a, &keys_a, &transports)
        .await
        .unwrap();
    assert!(
        !database_a
            .note_attachment(&file.id)
            .unwrap()
            .unwrap()
            .available
    );
    let mut stored_notes = Vec::new();
    fetch_note_attachments(&database_a, &keys_a, &transports, &mut stored_notes).await;
    assert_eq!(stored_notes, vec![note.id.clone()]);
    assert_eq!(
        database_a
            .note_attachment_bytes(&file.id)
            .unwrap()
            .unwrap()
            .1,
        bytes
    );

    // Deleting the note removes the file's objects from the connector
    // once a snapshot without it is published.
    let with_file = fake_transport.object_count();
    database_b.trash_note(&note.id).unwrap();
    database_b.delete_note(&note.id).unwrap();
    push_local_state(&database_b, &keys_b, &transports)
        .await
        .unwrap();
    assert!(
        fake_transport.object_count() < with_file - 2,
        "{} objects before the file, {with_file} with it, {} after",
        objects_before,
        fake_transport.object_count()
    );
    pull_from_transports(&database_a, &keys_a, &transports)
        .await
        .unwrap();
    assert!(database_a.note_attachment(&file.id).unwrap().is_none());
}

#[tokio::test]
async fn a_note_attachment_with_altered_or_forged_parts_is_refused() {
    let (database_a, database_b) = (Database::open_memory(), Database::open_memory());
    database_b.set_beta_features_enabled(true).unwrap();
    let fake_transport = Arc::new(FakeTransport::new("shared"));
    let transports: Vec<Arc<dyn SyncTransport>> = vec![fake_transport.clone()];
    let keys_b = test_keys(&database_b);
    let note = database_b.create_note("Plan", "").unwrap();
    let file = database_b
        .add_note_attachment(&note.id, "a.txt", "text/plain", b"hello")
        .unwrap();
    push_local_state(&database_b, &keys_b, &transports)
        .await
        .unwrap();
    let keys_a = test_keys(&database_a);
    trust(&database_a, &keys_b);
    pull_from_transports(&database_a, &keys_a, &transports)
        .await
        .unwrap();

    // Every object read comes back corrupted: the CID check refuses it.
    fake_transport.inject_corruption_on_get(100);
    let mut stored_notes = Vec::new();
    fetch_note_attachments(&database_a, &keys_a, &transports, &mut stored_notes).await;
    assert!(stored_notes.is_empty());
    assert!(
        !database_a
            .note_attachment(&file.id)
            .unwrap()
            .unwrap()
            .available
    );

    // A part signed by another key than the sealer's doesn't open.
    let impostor = at_epoch(&keys_b, keys_b.key_epoch, keys_b.k_epoch, &[]);
    let impostor = LocalKeys {
        signing_key: threestrands_sync_envelope::HybridSigningKey::generate(),
        ..impostor
    };
    let forged = seal_note_attachment(&impostor, &file.id, b"hello").unwrap();
    let fetch = crate::db::note_attachments::AttachmentFetch {
        id: file.id.clone(),
        sealed_by: encode_id(keys_b.device_id.as_bytes()),
        index_cid: forged.index_cid.clone(),
        size: 5,
        sha256: String::new(),
    };
    let forged_transport = Arc::new(FakeTransport::new("forged"));
    for (cid, _, bytes) in &forged.objects {
        forged_transport
            .put_object(&TransportCid(cid.clone()), bytes)
            .await
            .unwrap();
    }
    let forged_transports: Vec<Arc<dyn SyncTransport>> = vec![forged_transport];
    assert!(
        fetch_note_attachment(&database_a, &keys_a, &forged_transports, &fetch)
            .await
            .is_err()
    );
}

#[tokio::test]
async fn a_task_attachment_travels_in_its_own_objects_and_leaves_with_its_task() {
    use crate::db::task_attachments::AddedTaskFile;
    use threestrands_sync_envelope::limits::MAX_ATTACHMENT_PART_BYTES;
    let (database_a, database_b) = (Database::open_memory(), Database::open_memory());
    database_b.set_beta_features_enabled(true).unwrap();
    let fake_transport = Arc::new(FakeTransport::new("shared"));
    let transports: Vec<Arc<dyn SyncTransport>> = vec![fake_transport.clone()];
    let keys_b = test_keys(&database_b);
    // Larger than one part, so it travels as several.
    let bytes: Vec<u8> = (0..MAX_ATTACHMENT_PART_BYTES + 10)
        .map(|index| (index * 11 % 251) as u8)
        .collect();
    let request: crate::models::CreateTaskRequest = serde_json::from_value(serde_json::json!({
        "accountId": "account@example.com", "title": "Ship it", "kind": "action"
    }))
    .unwrap();
    let task = database_b
        .create_task_with_attachments(
            &request,
            false,
            &[AddedTaskFile {
                name: "big.bin".into(),
                declared_type: String::new(),
                bytes: bytes.clone(),
                source_message_id: Some("msg-1".into()),
                source_attachment_id: Some("att-1".into()),
            }],
        )
        .unwrap();
    let file = database_b.list_task_attachments(Some(&task.id)).unwrap()[0].clone();
    let objects_before = fake_transport.object_count();
    push_local_state(&database_b, &keys_b, &transports)
        .await
        .unwrap();
    let snapshot_bytes: i64 = database_b
        .test_connection()
        .unwrap()
        .query_row(
            "SELECT SUM(length(bytes)) FROM sync_objects WHERE state_sequence IS NOT NULL",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert!(
        snapshot_bytes < 64 * 1024,
        "the snapshot carries the file's description, not its bytes"
    );

    let keys_a = test_keys(&database_a);
    trust(&database_a, &keys_b);
    pull_from_transports(&database_a, &keys_a, &transports)
        .await
        .unwrap();
    let seen = database_a.task_attachment(&file.id).unwrap().unwrap();
    assert!(!seen.available);
    assert_eq!(seen.source_message_id.as_deref(), Some("msg-1"));
    assert_eq!(seen.source_attachment_id.as_deref(), Some("att-1"));
    let mut stored_tasks = 0;
    fetch_task_attachments(&database_a, &keys_a, &transports, &mut stored_tasks).await;
    assert_eq!(stored_tasks, 1);
    assert_eq!(
        database_a
            .task_attachment_bytes(&file.id)
            .unwrap()
            .unwrap()
            .1,
        bytes
    );

    // Deleting the attachment removes it on the other device, and its
    // objects leave the connector once a snapshot without it is published.
    let with_file = fake_transport.object_count();
    assert!(database_b.delete_task_attachment(&file.id).unwrap());
    push_local_state(&database_b, &keys_b, &transports)
        .await
        .unwrap();
    assert!(
        fake_transport.object_count() < with_file - 2,
        "{} objects before the file, {with_file} with it, {} after",
        objects_before,
        fake_transport.object_count()
    );
    pull_from_transports(&database_a, &keys_a, &transports)
        .await
        .unwrap();
    assert!(database_a.task_attachment(&file.id).unwrap().is_none());
    assert!(database_a.get_task(&task.id).unwrap().is_some());
}

#[tokio::test]
async fn a_task_attachment_with_altered_or_forged_parts_is_refused() {
    let (database_a, database_b) = (Database::open_memory(), Database::open_memory());
    database_b.set_beta_features_enabled(true).unwrap();
    let fake_transport = Arc::new(FakeTransport::new("shared"));
    let transports: Vec<Arc<dyn SyncTransport>> = vec![fake_transport.clone()];
    let keys_b = test_keys(&database_b);
    let task = database_b
        .create_task(
            &serde_json::from_value(serde_json::json!({
                "accountId": "account@example.com", "title": "Ship it", "kind": "action"
            }))
            .unwrap(),
        )
        .unwrap();
    let file = database_b
        .add_task_attachment(
            &task.id,
            "a.txt",
            "text/plain",
            b"hello",
            Some("msg-1"),
            None,
        )
        .unwrap();
    push_local_state(&database_b, &keys_b, &transports)
        .await
        .unwrap();
    let keys_a = test_keys(&database_a);
    trust(&database_a, &keys_b);
    pull_from_transports(&database_a, &keys_a, &transports)
        .await
        .unwrap();

    // Every object read comes back corrupted: the CID check refuses it.
    fake_transport.inject_corruption_on_get(100);
    let mut stored_tasks = 0;
    fetch_task_attachments(&database_a, &keys_a, &transports, &mut stored_tasks).await;
    assert_eq!(stored_tasks, 0);
    assert!(
        !database_a
            .task_attachment(&file.id)
            .unwrap()
            .unwrap()
            .available
    );

    // A part signed by another key than the sealer's doesn't open.
    let impostor = at_epoch(&keys_b, keys_b.key_epoch, keys_b.k_epoch, &[]);
    let impostor = LocalKeys {
        signing_key: threestrands_sync_envelope::HybridSigningKey::generate(),
        ..impostor
    };
    let forged = seal_attachment(&impostor, &file.id, b"hello").unwrap();
    let fetch = crate::db::note_attachments::AttachmentFetch {
        id: file.id.clone(),
        sealed_by: encode_id(keys_b.device_id.as_bytes()),
        index_cid: forged.index_cid.clone(),
        size: 5,
        sha256: String::new(),
    };
    let forged_transport = Arc::new(FakeTransport::new("forged"));
    for (cid, _, bytes) in &forged.objects {
        forged_transport
            .put_object(&TransportCid(cid.clone()), bytes)
            .await
            .unwrap();
    }
    let forged_transports: Vec<Arc<dyn SyncTransport>> = vec![forged_transport];
    assert!(
        fetch_attachment(&database_a, &keys_a, &forged_transports, &fetch)
            .await
            .is_err()
    );
}

#[tokio::test]
async fn pull_skips_a_head_from_an_untrusted_device() {
    let (database_a, database_b) = (Database::open_memory(), Database::open_memory());
    let transports = fake("shared");
    write_snippet(&database_b, "b-1", "From B");
    let keys_b = test_keys(&database_b);
    push_local_state(&database_b, &keys_b, &transports)
        .await
        .unwrap();

    // A never trusts B.
    let keys_a = test_keys(&database_a);
    assert_eq!(
        pull_from_transports(&database_a, &keys_a, &transports)
            .await
            .unwrap()
            .merged_states,
        0
    );
    assert_eq!(stored_snippet_name(&database_a, "b-1"), None);
}

#[tokio::test]
async fn pull_skips_a_trusted_head_from_another_sync_space_before_observing_or_fetching_it() {
    let (database_a, database_b) = (Database::open_memory(), Database::open_memory());
    let transports = fake("shared");
    let (keys_a, keys_b) = (test_keys(&database_a), test_keys(&database_b));
    trust(&database_a, &keys_b);

    let foreign_head = DeviceHead {
        sync_space_id: b"another-sync-space".to_vec(),
        device_id: keys_b.device_id,
        epoch: 7,
        state_sequence: 1,
        state_cid: Some(TransportCid::for_bytes(b"foreign snapshot index").0),
        published_at_ms: 1_800_000_000_000,
    };
    let signed_foreign_head = sign_device_head(&keys_b.signing_key, foreign_head).unwrap();
    transports[0]
        .publish_head(&signed_foreign_head)
        .await
        .unwrap();

    let outcome = pull_from_transports(&database_a, &keys_a, &transports)
        .await
        .unwrap();
    assert_eq!((outcome.merged_states, outcome.failed_transports), (0, 0));
    let observed_foreign_heads: i64 = database_a
            .test_connection()
            .unwrap()
            .query_row(
                "SELECT COUNT(*) FROM sync_remote_states WHERE device_id=?1 AND last_head_epoch IS NOT NULL",
                params![encode_id(keys_b.device_id.as_bytes())],
                |row| row.get(0),
            )
            .unwrap();
    assert_eq!(observed_foreign_heads, 0);
}

fn draft_device() -> Database {
    let database = crate::test_util::fixtures::database_with_account("you@example.com");
    database.set_beta_features_enabled(true).unwrap();
    database
}

#[tokio::test]
async fn drafts_reach_other_devices_through_server_drafts_not_replicated_sync() {
    let (a, b) = (draft_device(), draft_device());
    let (ka, kb) = (test_keys(&a), test_keys(&b));
    trust(&a, &kb);
    trust(&b, &ka);
    let transports = fake("draft-shared");
    let mut draft = a.create_draft("new", None, "you@example.com", &[]).unwrap();
    draft.subject = "Plans".into();
    let draft = a.save_draft(draft).unwrap();
    push_local_state(&a, &ka, &transports).await.unwrap();
    pull_from_transports(&b, &kb, &transports).await.unwrap();
    assert!(!a.entity_recorded(EntityType::Draft, &draft.id).unwrap());
    assert!(b.drafts().unwrap().is_empty());
    a.reconcile_replicated_sync_backlog().unwrap();
    assert!(
        !a.entity_recorded(EntityType::Draft, &draft.id).unwrap(),
        "reconciling never records drafts"
    );
    a.discard_draft(&draft.id).unwrap();
    assert!(!a.entity_recorded(EntityType::Draft, &draft.id).unwrap());
}

/// Records `draft` the way 0.147 devices did.
fn record_draft_like_0_147(database: &Database, draft: &crate::correspondence::Draft) {
    let content = serde_json::to_string(draft).unwrap();
    let hash = crate::signatures::sha256_hex(content.as_bytes());
    let payload = serde_json::json!({ "id": draft.id, "contentHash": hash, format!("content:{hash}:0"): content });
    EntityType::Draft.validate_payload(&payload).unwrap();
    let fields: BTreeSet<String> = payload.as_object().unwrap().keys().cloned().collect();
    database
        .test_with_transaction(|tx| {
            crate::db::sync_state::record_replicated_write_in_transaction(
                tx,
                EntityType::Draft,
                &draft.id,
                &fields,
                &payload,
            )
        })
        .unwrap();
}

#[tokio::test]
async fn draft_records_from_earlier_versions_are_ignored() {
    let (old, new) = (draft_device(), draft_device());
    let (ko, kn) = (test_keys(&old), test_keys(&new));
    trust(&old, &kn);
    trust(&new, &ko);
    let transports = fake("draft-legacy");
    let mut draft = old
        .create_draft("new", None, "you@example.com", &[])
        .unwrap();
    draft.subject = "From 0.147".into();
    record_draft_like_0_147(&old, &draft);
    // This device has its own draft with the same id, which a legacy
    // deletion must not remove.
    let mine = new
        .create_draft("new", None, "you@example.com", &[])
        .unwrap();
    record_draft_like_0_147(&old, &mine);
    push_local_state(&old, &ko, &transports).await.unwrap();
    pull_from_transports(&new, &kn, &transports).await.unwrap();
    assert_eq!(
        new.drafts()
            .unwrap()
            .iter()
            .map(|d| d.id.as_str())
            .collect::<Vec<_>>(),
        [mine.id.as_str()]
    );

    old.test_with_transaction(|tx| {
        crate::db::sync_state::record_replicated_deletion_in_transaction(
            tx,
            EntityType::Draft,
            &mine.id,
        )
    })
    .unwrap();
    push_local_state(&old, &ko, &transports).await.unwrap();
    pull_from_transports(&new, &kn, &transports).await.unwrap();
    assert_eq!(
        new.drafts().unwrap().len(),
        1,
        "a legacy deletion leaves local drafts alone"
    );
    assert!(new.list_frontier_conflicts().unwrap().is_empty());
}

#[tokio::test]
async fn signatures_and_alias_defaults_replicate_as_encrypted_snapshots_without_echoing() {
    use crate::signatures::tests::{defaults, template};
    let (a, b) = (Database::open_memory(), Database::open_memory());
    a.set_beta_features_enabled(true).unwrap();
    b.set_beta_features_enabled(true).unwrap();
    let (ka, kb) = (test_keys(&a), test_keys(&b));
    trust(&a, &kb);
    trust(&b, &ka);
    let transports = fake("signature-shared");
    let mut original = template("work");
    original.html = format!("<p>{}</p>", "é".repeat(40_000));
    a.store_signature(&original).unwrap();
    a.store_signature_defaults(&defaults(
        "me@example.com",
        "alias@example.com",
        Some("work"),
        None,
    ))
    .unwrap();
    push_local_state(&a, &ka, &transports).await.unwrap();
    pull_from_transports(&b, &kb, &transports).await.unwrap();
    assert_eq!(
        b.signature_library().unwrap().signatures[0].html,
        original.html
    );
    assert_eq!(
        b.default_draft_signature("me@example.com", "alias@example.com", "new")
            .unwrap()
            .unwrap()
            .text,
        "work"
    );
    let mut edited = template("work");
    edited.html = "<p>Updated</p>".into();
    edited.text = "Updated".into();
    b.store_signature(&edited).unwrap();
    push_local_state(&b, &kb, &transports).await.unwrap();
    pull_from_transports(&a, &ka, &transports).await.unwrap();
    assert_eq!(a.signature_library().unwrap().signatures[0].text, "Updated");
    assert!(a.list_frontier_conflicts().unwrap().is_empty());
    assert!(b.list_frontier_conflicts().unwrap().is_empty());
    a.delete_signature("work").unwrap();
    a.delete_signature_defaults(&crate::signatures::SignatureDefaults::key(
        "me@example.com",
        "alias@example.com",
    ))
    .unwrap();
    push_local_state(&a, &ka, &transports).await.unwrap();
    pull_from_transports(&b, &kb, &transports).await.unwrap();
    assert!(b.signature_library().unwrap().signatures.is_empty());
    assert!(b.signature_library().unwrap().defaults.is_empty());
}

#[tokio::test]
async fn a_note_at_its_size_limit_seals_and_reaches_a_peer() {
    let (a, b) = (Database::open_memory(), Database::open_memory());
    let transports = fake("shared");
    let (ka, kb) = (test_keys(&a), test_keys(&b));
    trust(&a, &kb);
    trust(&b, &ka);
    for database in [&a, &b] {
        database.set_beta_features_enabled(true).unwrap();
    }
    // The largest body a note may save is exactly the largest value a
    // snapshot accepts, so the limits can't drift apart.
    assert_eq!(
        threestrands_sync_protocol::MAX_NOTE_BODY_BYTES,
        threestrands_sync_envelope::limits::MAX_VALUE_BYTES
    );
    // Newlines, quotes, and accents each take two bytes once encoded.
    let limit = threestrands_sync_protocol::MAX_NOTE_BODY_BYTES;
    let prefix = "See [[Plan]] ";
    let repeats = (limit - 2 - prefix.len()) / 6;
    let padding = limit - 2 - prefix.len() - repeats * 6;
    let body = format!("{prefix}{}{}", "\n\"é".repeat(repeats), "a".repeat(padding));
    assert_eq!(threestrands_sync_protocol::note_body_bytes(&body), limit);
    let note = a.create_note("Big", &body).unwrap();
    a.save_daily_note("2026-11-09", "About [[Big]]").unwrap();
    push_local_state(&a, &ka, &transports).await.unwrap();
    pull_from_transports(&b, &kb, &transports).await.unwrap();
    assert_eq!(b.get_note(&note.id).unwrap().unwrap().body, body);
    assert_eq!(b.note_links(&note.id).unwrap().backlinks.len(), 1);

    b.trash_note(&note.id).unwrap();
    b.delete_note(&note.id).unwrap();
    push_local_state(&b, &kb, &transports).await.unwrap();
    pull_from_transports(&a, &ka, &transports).await.unwrap();
    assert!(a.get_note(&note.id).unwrap().is_none());
}

#[tokio::test]
async fn a_snippet_at_its_size_limit_seals_and_reaches_a_peer() {
    let (a, b) = (Database::open_memory(), Database::open_memory());
    let transports = fake("shared");
    let (ka, kb) = (test_keys(&a), test_keys(&b));
    trust(&a, &kb);
    trust(&b, &ka);
    for database in [&a, &b] {
        database.set_beta_features_enabled(true).unwrap();
    }
    assert_eq!(
        threestrands_sync_protocol::MAX_SNIPPET_BODY_BYTES,
        threestrands_sync_envelope::limits::MAX_VALUE_BYTES
    );

    // Oversized 30,000-char 4-byte UTF-8 snippet (120 KB) is refused locally
    // and never poisons snapshot sealing for the device.
    let emoji_over = "😀".repeat(30_000);
    assert!(a.create_snippet("Too big", &emoji_over).is_err());

    let limit = threestrands_sync_protocol::MAX_SNIPPET_BODY_BYTES;
    let prefix = "Hi \n\"é ";
    let suffix = "!";
    let base = threestrands_sync_protocol::snippet_body_bytes(&format!("{prefix}{suffix}"));
    let remaining = limit - base;
    let repeats = remaining / 4;
    let padding = remaining - repeats * 4;
    let body = format!(
        "{prefix}{}{}{suffix}",
        "😀".repeat(repeats),
        "a".repeat(padding)
    );
    assert_eq!(threestrands_sync_protocol::snippet_body_bytes(&body), limit);
    assert!(body.chars().count() <= threestrands_sync_protocol::MAX_SNIPPET_BODY_CHARS);

    let snippet = a.create_snippet("Big snippet", &body).unwrap();
    a.record_local_entity_write(
        EntityType::Snippet,
        &snippet.id,
        serde_json::to_value(&snippet).unwrap(),
        None,
    )
    .unwrap();
    push_local_state(&a, &ka, &transports).await.unwrap();
    pull_from_transports(&b, &kb, &transports).await.unwrap();
    let synced = b.list_snippets().unwrap();
    assert_eq!(synced.len(), 1);
    assert_eq!(synced[0].body, body);
}

#[tokio::test]
async fn concurrent_edits_stay_a_visible_conflict_until_one_device_resolves_it() {
    let (database_a, database_b) = (Database::open_memory(), Database::open_memory());
    let transports = fake("shared");
    let (keys_a, keys_b) = (test_keys(&database_a), test_keys(&database_b));
    trust(&database_a, &keys_b);
    trust(&database_b, &keys_a);
    write_snippet(&database_a, "note", "original");
    push_local_state(&database_a, &keys_a, &transports)
        .await
        .unwrap();
    pull_from_transports(&database_b, &keys_b, &transports)
        .await
        .unwrap();

    // Both rename it before hearing from the other.
    rename_snippet(&database_a, "note", "from A");
    rename_snippet(&database_b, "note", "from B");
    for (database, keys) in [(&database_a, &keys_a), (&database_b, &keys_b)] {
        push_local_state(database, keys, &transports).await.unwrap();
    }
    for (database, keys) in [(&database_a, &keys_a), (&database_b, &keys_b)] {
        pull_from_transports(database, keys, &transports)
            .await
            .unwrap();
    }
    let conflicts_a = database_a.list_frontier_conflicts().unwrap();
    let conflicts_b = database_b.list_frontier_conflicts().unwrap();
    assert_eq!(conflicts_a.len(), 1);
    assert_eq!(conflicts_a[0].field, "name");
    assert_eq!(conflicts_a[0].candidates.len(), 2);
    assert_eq!(conflicts_b.len(), 1);
    // Both show the same working value.
    assert_eq!(
        stored_snippet_name(&database_a, "note"),
        stored_snippet_name(&database_b, "note")
    );

    // A keeps B's name; the choice settles the field on B too.
    let from_b = conflicts_a[0]
        .candidates
        .iter()
        .find(|candidate| candidate.value == Some(serde_json::json!("from B")))
        .unwrap();
    database_a
        .resolve_frontier_conflict(EntityType::Snippet, "note", "name", &from_b.operation_id)
        .unwrap();
    push_local_state(&database_a, &keys_a, &transports)
        .await
        .unwrap();
    pull_from_transports(&database_b, &keys_b, &transports)
        .await
        .unwrap();
    assert!(database_a.list_frontier_conflicts().unwrap().is_empty());
    assert!(database_b.list_frontier_conflicts().unwrap().is_empty());
    assert_eq!(
        stored_snippet_name(&database_b, "note").as_deref(),
        Some("from B")
    );
}

#[tokio::test]
async fn reconciling_shared_contacts_and_accounts_across_two_devices_produces_no_null_conflicts() {
    let (database_a, database_b) = (Database::open_memory(), Database::open_memory());
    let transports = fake("shared-nulls");
    let (keys_a, keys_b) = (test_keys(&database_a), test_keys(&database_b));
    trust(&database_a, &keys_b);
    trust(&database_b, &keys_a);

    for database in [&database_a, &database_b] {
        database
            .save_contact_profile(&crate::models::SaveContactRequest {
                id: None,
                display_name: Some("Ada".into()),
                role: None,
                company: None,
                phone: None,
                location: None,
                bio: None,
                notes: None,
                links: Vec::new(),
                photo_data: None,
                favorite: false,
                addresses: vec!["ada@example.com".into()],
                birthday: None,
                keep_in_touch: None,
                time_zone: None,
            })
            .unwrap();
        database.adopt_account("you@example.com").unwrap();
        database.reconcile_replicated_sync_backlog().unwrap();
    }

    for (database, keys) in [(&database_a, &keys_a), (&database_b, &keys_b)] {
        push_local_state(database, keys, &transports).await.unwrap();
    }
    for (database, keys) in [(&database_a, &keys_a), (&database_b, &keys_b)] {
        pull_from_transports(database, keys, &transports)
            .await
            .unwrap();
    }

    assert!(database_a.list_frontier_conflicts().unwrap().is_empty());
    assert!(database_b.list_frontier_conflicts().unwrap().is_empty());
    assert_eq!(
        database_a.load_replica_state().unwrap(),
        database_b.load_replica_state().unwrap()
    );
}

#[tokio::test]
async fn clearing_nullable_contact_phone_and_retention_days_syncs_across_snapshots() {
    let (database_a, database_b) = (Database::open_memory(), Database::open_memory());
    let transports = fake("clear-nullable");
    let (keys_a, keys_b) = (test_keys(&database_a), test_keys(&database_b));
    trust(&database_a, &keys_b);
    trust(&database_b, &keys_a);

    let record_contact = |database: &Database, profile: &crate::models::ContactProfile| {
        let payload = serde_json::to_value(crate::models::ContactRecord::from(profile)).unwrap();
        let contact_fields = payload.as_object().unwrap().keys().cloned().collect();
        database
            .record_replicated_write(EntityType::Contact, &profile.id, &contact_fields, &payload)
            .unwrap();
    };

    let saved = database_a
        .save_contact_profile(&crate::models::SaveContactRequest {
            id: Some("contact-phone".into()),
            display_name: Some("Sam".into()),
            role: None,
            company: None,
            phone: Some("+1 555-0100".into()),
            location: None,
            bio: None,
            notes: None,
            links: Vec::new(),
            photo_data: None,
            favorite: false,
            addresses: vec!["sam@example.com".into()],
            birthday: None,
            keep_in_touch: None,
            time_zone: None,
        })
        .unwrap();
    record_contact(&database_a, &saved);
    database_a.set_retention_days(Some(30)).unwrap();
    database_a
        .record_replicated_write(
            EntityType::Retention,
            "mail",
            &fields(&["days"]),
            &json!({ "days": 30 }),
        )
        .unwrap();

    push_local_state(&database_a, &keys_a, &transports)
        .await
        .unwrap();
    pull_from_transports(&database_b, &keys_b, &transports)
        .await
        .unwrap();
    assert_eq!(
        database_b
            .get_contact_profile("contact-phone")
            .unwrap()
            .unwrap()
            .phone
            .as_deref(),
        Some("+1 555-0100")
    );
    assert_eq!(database_b.retention_days().unwrap(), Some(30));

    let cleared = database_a
        .save_contact_profile(&crate::models::SaveContactRequest {
            id: Some("contact-phone".into()),
            display_name: Some("Sam".into()),
            role: None,
            company: None,
            phone: None,
            location: None,
            bio: None,
            notes: None,
            links: Vec::new(),
            photo_data: None,
            favorite: false,
            addresses: vec!["sam@example.com".into()],
            birthday: None,
            keep_in_touch: None,
            time_zone: None,
        })
        .unwrap();
    record_contact(&database_a, &cleared);
    database_a.set_retention_days(None).unwrap();
    database_a
        .record_replicated_write(
            EntityType::Retention,
            "mail",
            &fields(&["days"]),
            &json!({ "days": null }),
        )
        .unwrap();

    push_local_state(&database_a, &keys_a, &transports)
        .await
        .unwrap();
    pull_from_transports(&database_b, &keys_b, &transports)
        .await
        .unwrap();

    assert_eq!(
        database_b
            .get_contact_profile("contact-phone")
            .unwrap()
            .unwrap()
            .phone,
        None
    );
    assert_eq!(database_b.retention_days().unwrap(), None);
    let pending: i64 = database_b
        .test_connection()
        .unwrap()
        .query_row(
            "SELECT COUNT(*) FROM pending_entity_materializations",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(pending, 0);
}

#[tokio::test]
async fn a_deletion_reaches_peers_and_an_older_copy_never_brings_it_back() {
    let (database_a, database_b, database_c) = (
        Database::open_memory(),
        Database::open_memory(),
        Database::open_memory(),
    );
    let transports = fake("shared");
    let (keys_a, keys_b, keys_c) = (
        test_keys(&database_a),
        test_keys(&database_b),
        test_keys(&database_c),
    );
    for (database, peers) in [
        (&database_a, [&keys_b, &keys_c]),
        (&database_b, [&keys_a, &keys_c]),
        (&database_c, [&keys_a, &keys_b]),
    ] {
        for peer in peers {
            trust(database, peer);
        }
    }
    write_snippet(&database_a, "doomed", "doomed");
    push_local_state(&database_a, &keys_a, &transports)
        .await
        .unwrap();
    // C merges it, then goes quiet with its copy.
    pull_from_transports(&database_c, &keys_c, &transports)
        .await
        .unwrap();
    assert_eq!(
        stored_snippet_name(&database_c, "doomed").as_deref(),
        Some("doomed")
    );
    push_local_state(&database_c, &keys_c, &transports)
        .await
        .unwrap();

    delete_snippet(&database_a, "doomed");
    push_local_state(&database_a, &keys_a, &transports)
        .await
        .unwrap();
    pull_from_transports(&database_b, &keys_b, &transports)
        .await
        .unwrap();
    assert_eq!(stored_snippet_name(&database_b, "doomed"), None);
    let values: i64 = database_b
        .test_connection()
        .unwrap()
        .query_row("SELECT COUNT(*) FROM sync_values", [], |row| row.get(0))
        .unwrap();
    assert_eq!(values, 0, "a deletion leaves no tombstone behind");

    // C's older snapshot still holds the snippet; merging it brings
    // nothing back, and C itself drops it once it hears of the deletion.
    pull_from_transports(&database_a, &keys_a, &transports)
        .await
        .unwrap();
    assert_eq!(stored_snippet_name(&database_a, "doomed"), None);
    pull_from_transports(&database_c, &keys_c, &transports)
        .await
        .unwrap();
    assert_eq!(stored_snippet_name(&database_c, "doomed"), None);
}

#[tokio::test]
async fn a_device_away_for_months_merges_current_states_and_keeps_its_own_edits() {
    let (database_a, database_b) = (Database::open_memory(), Database::open_memory());
    let transports = fake("shared");
    let (keys_a, keys_b) = (test_keys(&database_a), test_keys(&database_b));
    trust(&database_a, &keys_b);
    trust(&database_b, &keys_a);
    write_snippet(&database_a, "kept", "v1");
    push_local_state(&database_a, &keys_a, &transports)
        .await
        .unwrap();
    pull_from_transports(&database_b, &keys_b, &transports)
        .await
        .unwrap();

    // B goes away. A changes and deletes things for a long time.
    write_snippet(&database_b, "written-offline", "offline");
    for round in 0..50 {
        rename_snippet(&database_a, "kept", &format!("v{}", round + 2));
        write_snippet(&database_a, &format!("temp-{round}"), "temp");
        delete_snippet(&database_a, &format!("temp-{round}"));
        push_local_state(&database_a, &keys_a, &transports)
            .await
            .unwrap();
    }

    // B returns: one merge of A's current state catches it up, and its
    // own offline write reaches A.
    let outcome = pull_from_transports(&database_b, &keys_b, &transports)
        .await
        .unwrap();
    assert_eq!(outcome.merged_states, 1);
    assert_eq!(
        stored_snippet_name(&database_b, "kept").as_deref(),
        Some("v51")
    );
    push_local_state(&database_b, &keys_b, &transports)
        .await
        .unwrap();
    pull_from_transports(&database_a, &keys_a, &transports)
        .await
        .unwrap();
    assert_eq!(
        stored_snippet_name(&database_a, "written-offline").as_deref(),
        Some("offline")
    );
    // The connector holds one snapshot per device, however long the history.
    let snapshots = transports[0]
        .scan(None)
        .await
        .unwrap()
        .unwrap()
        .objects
        .len();
    assert!(
        snapshots <= 6,
        "expected a couple of objects per device, found {snapshots}"
    );
}

#[tokio::test]
async fn a_device_relays_what_it_merged_to_its_other_connectors() {
    let (database_a, database_b, database_c) = (
        Database::open_memory(),
        Database::open_memory(),
        Database::open_memory(),
    );
    let (only_a, only_c) = (fake("a-and-b"), fake("b-and-c"));
    let both: Vec<Arc<dyn SyncTransport>> = only_a.iter().chain(only_c.iter()).cloned().collect();
    let (keys_a, keys_b, keys_c) = (
        test_keys(&database_a),
        test_keys(&database_b),
        test_keys(&database_c),
    );
    trust(&database_b, &keys_a);
    trust(&database_c, &keys_b);

    write_snippet(&database_a, "from-a", "From A");
    push_local_state(&database_a, &keys_a, &only_a)
        .await
        .unwrap();
    pull_from_transports(&database_b, &keys_b, &both)
        .await
        .unwrap();
    // B's own snapshot now includes A's write, and goes to both of B's
    // connectors, so C gets it without ever reaching A's.
    push_local_state(&database_b, &keys_b, &both).await.unwrap();
    pull_from_transports(&database_c, &keys_c, &only_c)
        .await
        .unwrap();
    assert_eq!(
        stored_snippet_name(&database_c, "from-a").as_deref(),
        Some("From A")
    );
}

#[tokio::test]
async fn each_peer_snapshot_opens_with_the_key_for_its_epoch() {
    let (database_a, database_b) = (Database::open_memory(), Database::open_memory());
    let transports = fake("shared");
    let keys_a = test_keys(&database_a);
    write_snippet(&database_a, "sealed-at-epoch-0", "old key");
    push_local_state(&database_a, &keys_a, &transports)
        .await
        .unwrap();

    let keys_b = test_keys(&database_b);
    trust(&database_b, &keys_a);
    let missing = at_epoch(&keys_b, 1, [9u8; 32], &[]);
    let outcome = pull_from_transports(&database_b, &missing, &transports)
        .await
        .unwrap();
    assert_eq!((outcome.merged_states, outcome.failed_transports), (0, 1));

    let complete = at_epoch(&keys_b, 1, [9u8; 32], &[(0, [7u8; 32])]);
    let outcome = pull_from_transports(&database_b, &complete, &transports)
        .await
        .unwrap();
    assert_eq!((outcome.merged_states, outcome.failed_transports), (1, 0));
    assert_eq!(
        stored_snippet_name(&database_b, "sealed-at-epoch-0").as_deref(),
        Some("old key")
    );
}

fn signed_head_for(
    keys: &LocalKeys,
    state_sequence: u64,
    state_cid: Option<String>,
) -> SignedDeviceHead {
    sign_device_head(
        &keys.signing_key,
        DeviceHead {
            sync_space_id: keys.sync_space_id.clone(),
            device_id: keys.device_id,
            epoch: keys.key_epoch,
            state_sequence,
            state_cid,
            published_at_ms: crate::sync_policy::now_ms(),
        },
    )
    .unwrap()
}

#[tokio::test]
async fn a_head_that_disagrees_with_its_snapshot_merges_nothing() {
    let (database_a, database_b) = (Database::open_memory(), Database::open_memory());
    let transports = fake("shared");
    let keys_a = test_keys(&database_a);
    write_snippet(&database_a, "one", "n");
    push_local_state(&database_a, &keys_a, &transports)
        .await
        .unwrap();
    let index_cid = published_head(&transports, &keys_a)
        .await
        .unwrap()
        .head
        .state_cid;

    // A head claiming a later snapshot than the one it names.
    transports[0]
        .publish_head(&signed_head_for(&keys_a, 7, index_cid))
        .await
        .unwrap();
    let keys_b = test_keys(&database_b);
    trust(&database_b, &keys_a);
    let outcome = pull_from_transports(&database_b, &keys_b, &transports)
        .await
        .unwrap();
    assert_eq!((outcome.merged_states, outcome.failed_transports), (0, 1));
    assert_eq!(stored_snippet_name(&database_b, "one"), None);
}

#[tokio::test]
async fn a_stale_head_is_never_merged_again() {
    let (database_a, database_b) = (Database::open_memory(), Database::open_memory());
    let transports = fake("shared");
    let lagging = fake("lagging");
    let keys_a = test_keys(&database_a);
    write_snippet(&database_a, "one", "first");
    push_local_state(
        &database_a,
        &keys_a,
        &[transports[0].clone(), lagging[0].clone()],
    )
    .await
    .unwrap();
    rename_snippet(&database_a, "one", "second");
    push_local_state(&database_a, &keys_a, &transports)
        .await
        .unwrap();

    let keys_b = test_keys(&database_b);
    trust(&database_b, &keys_a);
    pull_from_transports(&database_b, &keys_b, &transports)
        .await
        .unwrap();
    // The lagging connector still names A's first snapshot: it's older
    // than what B merged, so it isn't fetched at all.
    let outcome = pull_from_transports(&database_b, &keys_b, &lagging)
        .await
        .unwrap();
    assert_eq!((outcome.merged_states, outcome.failed_transports), (0, 0));
    assert_eq!(
        stored_snippet_name(&database_b, "one").as_deref(),
        Some("second")
    );
}

#[tokio::test]
async fn the_same_snapshot_from_two_connectors_merges_once() {
    let (database_a, database_b) = (Database::open_memory(), Database::open_memory());
    let both: Vec<Arc<dyn SyncTransport>> = vec![
        Arc::new(FakeTransport::new("one")),
        Arc::new(FakeTransport::new("two")),
    ];
    let keys_a = test_keys(&database_a);
    write_snippet(&database_a, "one", "n");
    push_local_state(&database_a, &keys_a, &both).await.unwrap();
    let keys_b = test_keys(&database_b);
    trust(&database_b, &keys_a);
    let outcome = pull_from_transports(&database_b, &keys_b, &both)
        .await
        .unwrap();
    assert_eq!((outcome.merged_states, outcome.failed_transports), (1, 0));
}

#[tokio::test]
async fn a_device_restored_from_an_old_backup_never_reuses_a_write_counter() {
    let (database_a, database_b) = (Database::open_memory(), Database::open_memory());
    let transports = fake("shared");
    let keys_a = test_keys(&database_a);
    let keys_b = test_keys(&database_b);
    trust(&database_a, &keys_b);
    trust(&database_b, &keys_a);
    for round in 0..3 {
        write_snippet(&database_a, &format!("s{round}"), "n");
    }
    push_local_state(&database_a, &keys_a, &transports)
        .await
        .unwrap();
    pull_from_transports(&database_b, &keys_b, &transports)
        .await
        .unwrap();
    push_local_state(&database_b, &keys_b, &transports)
        .await
        .unwrap();

    // A's database is replaced by an empty one with the same identity,
    // as a restore from before any of those writes would leave it.
    let restored = Database::open_memory();
    restored
        .test_connection()
        .unwrap()
        .execute(
            "INSERT INTO sync_devices(device_id, status, is_self) VALUES (?1, 'active', 1)",
            params![encode_id(keys_a.device_id.as_bytes())],
        )
        .unwrap();
    let restored_keys = LocalKeys {
        signing_key: keys_a.signing_key.clone(),
        ..at_epoch(&keys_a, 0, [7u8; 32], &[])
    };
    trust(&restored, &keys_b);
    pull_from_transports(&restored, &restored_keys, &transports)
        .await
        .unwrap();
    write_snippet(&restored, "after-restore", "new");
    let counter: i64 = restored
        .test_connection()
        .unwrap()
        .query_row(
            "SELECT counter FROM sync_values WHERE entity_id='after-restore' AND field='name'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(
        counter, 4,
        "the next write continues after what peers already saw"
    );
}

#[tokio::test]
async fn an_unchanged_head_is_republished_only_when_the_heartbeat_is_due() {
    let database = Database::open_memory();
    let transports = fake("shared");
    let keys = test_keys(&database);
    let start = 1_800_000_000_000;
    crate::sync_policy::set_test_clock(Some(start));

    // An empty replica still has a snapshot and a head.
    push_local_state(&database, &keys, &transports)
        .await
        .unwrap();
    let head = published_head(&transports, &keys).await.unwrap();
    assert_eq!(
        (head.head.published_at_ms, head.head.state_sequence),
        (start, 1)
    );

    crate::sync_policy::set_test_clock(Some(start + crate::sync_policy::HEAD_HEARTBEAT_MS - 1));
    push_local_state(&database, &keys, &transports)
        .await
        .unwrap();
    assert_eq!(
        published_head(&transports, &keys)
            .await
            .unwrap()
            .head
            .published_at_ms,
        start
    );

    let due = start + crate::sync_policy::HEAD_HEARTBEAT_MS;
    crate::sync_policy::set_test_clock(Some(due));
    push_local_state(&database, &keys, &transports)
        .await
        .unwrap();
    assert_eq!(
        published_head(&transports, &keys)
            .await
            .unwrap()
            .head
            .published_at_ms,
        due
    );

    // A change is published at once.
    crate::sync_policy::set_test_clock(Some(due + 1));
    write_snippet(&database, "note", "n");
    push_local_state(&database, &keys, &transports)
        .await
        .unwrap();
    let head = published_head(&transports, &keys).await.unwrap().head;
    assert_eq!((head.published_at_ms, head.state_sequence), (due + 1, 2));
    crate::sync_policy::set_test_clock(None);
}

#[tokio::test]
async fn a_pull_records_each_peers_publication_time() {
    let (database_a, database_b) = (Database::open_memory(), Database::open_memory());
    let transports = fake("shared");
    crate::sync_policy::set_test_clock(Some(1_800_000_000_000));
    let keys_a = test_keys(&database_a);
    write_snippet(&database_a, "note", "n");
    push_local_state(&database_a, &keys_a, &transports)
        .await
        .unwrap();

    crate::sync_policy::set_test_clock(Some(1_800_000_060_000));
    let keys_b = test_keys(&database_b);
    trust(&database_b, &keys_a);
    pull_from_transports(&database_b, &keys_b, &transports)
        .await
        .unwrap();
    let (published, seen, sequence): (i64, i64, i64) = database_b
            .test_connection()
            .unwrap()
            .query_row(
                "SELECT last_head_published_at_ms, last_head_seen_at_ms, state_sequence FROM sync_remote_states WHERE device_id=?1",
                params![encode_id(keys_a.device_id.as_bytes())],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .unwrap();
    assert_eq!(
        (published, seen, sequence),
        (1_800_000_000_000, 1_800_000_060_000, 1)
    );
    crate::sync_policy::set_test_clock(None);
}

#[tokio::test]
async fn one_failed_transport_never_blocks_pull_from_a_healthy_one() {
    let (database_a, database_b) = (Database::open_memory(), Database::open_memory());
    write_snippet(&database_b, "b-1", "From B");
    let keys_b = test_keys(&database_b);
    let healthy: Arc<dyn SyncTransport> = Arc::new(FakeTransport::new("healthy"));
    let failing_fake = FakeTransport::new("failing");
    failing_fake.set_authentication_failure(true);
    let failing: Arc<dyn SyncTransport> = Arc::new(failing_fake);
    push_local_state(&database_b, &keys_b, std::slice::from_ref(&healthy))
        .await
        .unwrap();

    let keys_a = test_keys(&database_a);
    trust(&database_a, &keys_b);
    let outcome = pull_from_transports(&database_a, &keys_a, &[failing, healthy])
        .await
        .unwrap();
    assert_eq!((outcome.merged_states, outcome.failed_transports), (1, 1));
}

#[test]
fn roster_drops_a_device_once_it_is_revoked() {
    let database = Database::open_memory();
    let keys = test_keys(&database);
    let peer = random_id();
    let peer_hybrid = threestrands_sync_envelope::HybridSigningKey::generate().verifying_key();
    let peer_key = *peer_hybrid.ed25519();
    let peer_mlkem = mlkem_public_bytes(&[9u8; 64]);
    database
        .trust_device_keys(
            &peer,
            &peer_key,
            &[9u8; 32],
            &peer_mlkem,
            peer_hybrid.mldsa_bytes(),
        )
        .unwrap();

    let roster = database.known_device_roster().unwrap();
    assert_eq!(roster.len(), 2);
    assert!(roster
        .iter()
        .any(|(device_id, key)| *device_id.as_bytes() == peer && *key == peer_hybrid));

    database.revoke_device(&peer).unwrap();
    let roster = database.known_device_roster().unwrap();
    assert_eq!(roster.len(), 1);
    assert!(roster[0].0 == keys.device_id);
}

#[test]
fn shared_retry_at_is_in_the_future_and_grows_with_attempts() {
    let now = Utc::now().to_rfc3339();
    let first = retry_at(1);
    let later = retry_at(6);
    assert!(first.as_str() > now.as_str());
    assert!(later.as_str() > first.as_str());
}

#[cfg(desktop)]
#[tokio::test]
async fn mcp_tokens_never_enter_replicated_sync() {
    use sha2::{Digest, Sha256};

    let (source, peer) = (Database::open_memory(), Database::open_memory());
    let created = source
        .create_mcp_token(
            "Replicated sync sentinel z7k3",
            crate::db::mcp::McpAccessLevel::ReadOnly,
            None,
        )
        .unwrap();
    let revoked = source
        .create_mcp_token(
            "Revoked sentinel z7k3",
            crate::db::mcp::McpAccessLevel::ReadOrganize,
            None,
        )
        .unwrap();
    assert!(source.revoke_mcp_token(&revoked.token.id).unwrap());
    let created_hash = hex::encode(Sha256::digest(created.raw_token.as_bytes()));
    let revoked_hash = hex::encode(Sha256::digest(revoked.raw_token.as_bytes()));

    source.reconcile_replicated_sync_backlog().unwrap();
    // Creating/revoking tokens and reconciling the backlog must record zero
    // pending replicated values or entity materializations.
    let conn = source.test_connection().unwrap();
    for table in ["sync_values", "pending_entity_materializations"] {
        let count: i64 = conn
            .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(count, 0, "{table} must not record mcp_tokens");
    }
    drop(conn);

    let source_keys = test_keys(&source);
    let transport: Arc<dyn SyncTransport> = Arc::new(FakeTransport::new("tokens-check"));
    push_local_state(&source, &source_keys, std::slice::from_ref(&transport))
        .await
        .unwrap();

    // Even after push, no sync_objects row (metadata/kind/ciphertext) may carry
    // a token sentinel; `push_local_state` only publishes normal device state.
    let conn = source.test_connection().unwrap();
    let mut stmt = conn
        .prepare("SELECT cid, object_kind FROM sync_objects")
        .unwrap();
    let object_rows: Vec<(String, String)> = stmt
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    drop(stmt);
    let objects_json = serde_json::to_string(&object_rows).unwrap();
    for sentinel in [
        "mcp_token",
        "mcpToken",
        "Replicated sync sentinel z7k3",
        "Revoked sentinel z7k3",
        created.token.id.as_str(),
        revoked.token.id.as_str(),
        created.raw_token.as_str(),
        revoked.raw_token.as_str(),
        created_hash.as_str(),
        revoked_hash.as_str(),
    ] {
        assert!(!objects_json.contains(sentinel));
    }
    drop(conn);

    // Pull onto a trusted peer: peer keeps zero tokens and no leaked references.
    let peer_keys = test_keys(&peer);
    trust(&peer, &source_keys);
    pull_from_transports(&peer, &peer_keys, std::slice::from_ref(&transport))
        .await
        .unwrap();
    assert!(peer.list_mcp_tokens().unwrap().is_empty());
    let peer_json = serde_json::to_string(&peer.list_frontier_conflicts().unwrap()).unwrap();
    for sentinel in [
        "Replicated sync sentinel z7k3",
        "Revoked sentinel z7k3",
        created.token.id.as_str(),
        revoked.token.id.as_str(),
        created.raw_token.as_str(),
        revoked.raw_token.as_str(),
        created_hash.as_str(),
        revoked_hash.as_str(),
    ] {
        assert!(!peer_json.contains(sentinel));
    }
}

#[test]
fn unset_contact_location_and_sender_name_yield_to_text_and_explicit_clears() {
    let contact = json!({"id":"contact-1","location":"North Office","links":[],"favorite":false,"addresses":["person@example.com"]});
    let account = json!({"email":"sender@example.com","displayName":"Alex Example","provider":"gmail","color":"#123456","sortOrder":0});
    for (kind, id, field, payload) in [
        (EntityType::Contact, "contact-1", "location", contact),
        (
            EntityType::MailAccount,
            "sender@example.com",
            "displayName",
            account,
        ),
    ] {
        let base = Database::open_memory();
        let editor = Database::open_memory();
        let clearer = Database::open_memory();
        let all_fields = payload.as_object().unwrap().keys().cloned().collect();
        base.record_replicated_write(kind, id, &all_fields, &payload)
            .unwrap();

        for peer in [&editor, &clearer] {
            peer.merge_replica_state(&base.load_replica_state().unwrap())
                .unwrap();
        }

        // Model an old client's newer, concurrent null, in both forms
        // accepted by the replica.
        let legacy = Database::open_memory();
        legacy
            .merge_replica_state(&base.load_replica_state().unwrap())
            .unwrap();
        for _ in 0..3 {
            legacy
                .record_replicated_write(kind, id, &fields(&[field]), &payload)
                .unwrap();
        }
        let legacy = legacy.load_replica_state().unwrap();
        let mut legacy_fields = legacy.fields().clone();
        for (key, values) in &mut legacy_fields {
            if key.field == field {
                for value in values {
                    value.value = if kind == EntityType::Contact {
                        None
                    } else {
                        Some(Value::Null)
                    };
                }
            }
        }
        let legacy = threestrands_sync_core::ReplicaState::from_parts(
            legacy.context().clone(),
            legacy_fields,
        )
        .unwrap();

        let mut edit = payload.clone();
        edit[field] = json!("Updated value");
        editor
            .record_replicated_write(kind, id, &fields(&[field]), &edit)
            .unwrap();
        let touched = editor.merge_replica_state(&legacy).unwrap();
        editor.materialize_touched_entities(&touched).unwrap();
        assert_eq!(
            editor.resolve_field_winner(kind, id, field).unwrap(),
            Some(json!("Updated value"))
        );
        assert!(editor.list_frontier_conflicts().unwrap().is_empty());

        let mut clear = payload.clone();
        clear[field] = json!("");
        clearer
            .record_replicated_write(kind, id, &fields(&[field]), &clear)
            .unwrap();
        let touched = clearer.merge_replica_state(&legacy).unwrap();
        clearer.materialize_touched_entities(&touched).unwrap();
        assert_eq!(
            clearer.resolve_field_winner(kind, id, field).unwrap(),
            Some(json!(""))
        );
        assert!(clearer.list_frontier_conflicts().unwrap().is_empty());

        editor
            .merge_replica_state(&clearer.load_replica_state().unwrap())
            .unwrap();
        let conflicts = editor.list_frontier_conflicts().unwrap();
        let [conflict] = conflicts.as_slice() else {
            panic!("expected one clear-versus-edit conflict")
        };
        assert_eq!(conflict.candidates.len(), 2);
        let chosen = conflict
            .candidates
            .iter()
            .find(|candidate| candidate.value == Some(json!("")))
            .unwrap();
        editor
            .resolve_frontier_conflict(kind, id, field, &chosen.operation_id)
            .unwrap();
        assert!(editor.list_frontier_conflicts().unwrap().is_empty());

        let resolved = match kind {
            EntityType::Contact => editor.get_contact_profile(id).unwrap().unwrap().location,
            EntityType::MailAccount => editor.get_account(id).unwrap().unwrap().display_name,
            _ => unreachable!(),
        };
        assert_eq!(resolved.as_deref(), Some(""));
    }
}
