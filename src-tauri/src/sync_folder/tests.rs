use super::*;
use crate::test_util::TempDir;
use threestrands_sync_envelope::os_rng;
use threestrands_sync_envelope::{sign_device_head, DeviceHead, SigningKey};
use threestrands_sync_transport::conformance;
use uuid::Uuid;

async fn open_transport(folder: &TempDir, instance_id: &str) -> SyncFolderTransport {
    SyncFolderTransport::open(instance_id, folder.path())
        .await
        .unwrap()
}

#[tokio::test]
async fn passes_the_shared_conformance_suite() {
    let folder_a = TempDir::new();
    let folder_b = TempDir::new();
    let a = open_transport(&folder_a, "a").await;
    let b = open_transport(&folder_b, "b").await;
    conformance::run_all(&a, &b).await;
}

#[tokio::test]
async fn a_corpus_copied_byte_for_byte_bootstraps_identically() {
    let source_folder = TempDir::new();
    let source = open_transport(&source_folder, "source").await;
    let bytes = b"hello corpus".to_vec();
    let cid = Cid::for_bytes(&bytes);
    source.put_object(&cid, &bytes).await.unwrap();

    let signing_key = SigningKey::generate(&mut os_rng());
    let head = DeviceHead {
        sync_space_id: b"space".to_vec(),
        device_id: DeviceId::from_bytes([3u8; 16]),
        epoch: 0,
        state_sequence: 1,
        state_cid: Some(cid.0.clone()),
        published_at_ms: 0,
    };
    let signed = sign_device_head(&signing_key, head).unwrap();
    source.publish_head(&signed).await.unwrap();

    // Copy the corpus directory byte-for-byte to a second folder.
    let target_folder = TempDir::new();
    copy_dir_recursive(source_folder.path(), target_folder.path()).await;
    let target = open_transport(&target_folder, "target").await;

    assert_eq!(target.get_object(&cid).await.unwrap(), bytes);
    let resolved = target
        .resolve_heads(&[HeadLocator {
            device_id: DeviceId::from_bytes([3u8; 16]),
            remote_id: None,
        }])
        .await
        .unwrap();
    assert_eq!(resolved.len(), 1);
    assert_eq!(resolved[0], signed);
}

async fn copy_dir_recursive(from: &Path, to: &Path) {
    let mut entries = tokio::fs::read_dir(from).await.unwrap();
    while let Some(entry) = entries.next_entry().await.unwrap() {
        let file_type = entry.file_type().await.unwrap();
        let dest = to.join(entry.file_name());
        if file_type.is_dir() {
            tokio::fs::create_dir_all(&dest).await.unwrap();
            Box::pin(copy_dir_recursive(&entry.path(), &dest)).await;
        } else {
            tokio::fs::copy(entry.path(), &dest).await.unwrap();
        }
    }
}

#[tokio::test]
async fn a_corrupted_object_is_reported_and_never_silently_accepted() {
    let folder = TempDir::new();
    let transport = open_transport(&folder, "a").await;
    let bytes = b"authentic bytes".to_vec();
    let cid = Cid::for_bytes(&bytes);
    transport.put_object(&cid, &bytes).await.unwrap();

    // Corrupt the stored file directly, as a faulty disk or a
    // mid-write crash outside our own atomic-write path might.
    let path = transport.object_path(&cid).unwrap();
    tokio::fs::write(&path, b"tampered bytes!!").await.unwrap();

    let result = transport.get_object(&cid).await;
    assert_eq!(
        result,
        Err(TransportError::Corruption(
            "stored object bytes do not match its filename CID".to_string()
        ))
    );
    let result = transport.put_object(&cid, &bytes).await;
    assert_eq!(
        result,
        Err(TransportError::Corruption(
            "existing object bytes do not match the requested CID".to_string()
        ))
    );
}

#[tokio::test]
async fn put_object_rejects_bytes_that_do_not_match_the_requested_cid() {
    let folder = TempDir::new();
    let transport = open_transport(&folder, "a").await;
    let cid = Cid::for_bytes(b"authentic bytes");

    let result = transport.put_object(&cid, b"different bytes").await;
    assert_eq!(
        result,
        Err(TransportError::Permanent(
            "object bytes do not match the requested CID".to_string()
        ))
    );
}

#[tokio::test]
async fn a_symlinked_object_file_is_never_read() {
    let folder = TempDir::new();
    let transport = open_transport(&folder, "a").await;
    let bytes = b"real target".to_vec();
    let cid = Cid::for_bytes(&bytes);
    let real_path = folder.path().join("real-target.bin");
    tokio::fs::write(&real_path, &bytes).await.unwrap();

    let path = transport.object_path(&cid).unwrap();
    tokio::fs::create_dir_all(path.parent().unwrap())
        .await
        .unwrap();
    #[cfg(unix)]
    tokio::fs::symlink(&real_path, &path).await.unwrap();
    #[cfg(windows)]
    tokio::fs::symlink_file(&real_path, &path).await.unwrap();

    assert_eq!(
        transport.get_object(&cid).await,
        Err(TransportError::NotFound)
    );
}

#[tokio::test]
async fn path_traversal_and_malformed_cids_fail_closed() {
    let folder = TempDir::new();
    let transport = open_transport(&folder, "a").await;
    for malformed in ["../../etc/passwd", "..", "", "has spaces", "has/slash", "a"] {
        let cid = Cid(malformed.to_string());
        assert!(transport.put_object(&cid, b"x").await.is_err());
        assert!(
            transport.get_object(&cid).await.is_err()
                || matches!(
                    transport.get_object(&cid).await,
                    Err(TransportError::NotFound)
                )
        );
    }
}

#[tokio::test]
async fn oversized_objects_are_rejected() {
    let folder = TempDir::new();
    let transport = open_transport(&folder, "a").await;
    let bytes = vec![0u8; (MAX_OBJECT_BYTES + 1) as usize];
    let cid = Cid::for_bytes(&bytes);
    assert!(matches!(
        transport.put_object(&cid, &bytes).await,
        Err(TransportError::Permanent(_))
    ));
}

/// Writes `len` bytes straight into the object path, as another process
/// (or a hostile one) could, and returns the CID they hash to.
async fn plant_file(transport: &SyncFolderTransport, len: u64) -> Cid {
    let bytes = vec![7u8; len as usize];
    let cid = Cid::for_bytes(&bytes);
    let path = transport.object_path(&cid).unwrap();
    tokio::fs::create_dir_all(path.parent().unwrap())
        .await
        .unwrap();
    tokio::fs::write(&path, &bytes).await.unwrap();
    cid
}

#[tokio::test]
async fn reading_a_stored_object_is_capped_below_at_and_above_the_limit() {
    let folder = TempDir::new();
    let transport = open_transport(&folder, "a").await;
    for len in [MAX_OBJECT_BYTES - 1, MAX_OBJECT_BYTES] {
        let cid = plant_file(&transport, len).await;
        assert_eq!(transport.get_object(&cid).await.unwrap().len() as u64, len);
    }
    let cid = plant_file(&transport, MAX_OBJECT_BYTES + 1).await;
    assert!(matches!(
        transport.get_object(&cid).await,
        Err(TransportError::Corruption(_))
    ));
}

#[tokio::test]
async fn an_oversized_head_file_is_skipped_rather_than_failing_resolution() {
    let folder = TempDir::new();
    let transport = open_transport(&folder, "a").await;
    let device_id = threestrands_sync_envelope::DeviceId::from_bytes([9u8; 16]);
    let path = transport.head_path(&device_id);
    tokio::fs::create_dir_all(path.parent().unwrap())
        .await
        .unwrap();
    tokio::fs::write(&path, vec![0u8; (MAX_OBJECT_BYTES + 1) as usize])
        .await
        .unwrap();
    let locator = HeadLocator {
        device_id,
        remote_id: None,
    };
    assert_eq!(transport.resolve_heads(&[locator]).await.unwrap(), vec![]);
}

#[cfg(unix)]
#[tokio::test]
async fn opening_refuses_a_symlinked_selection() {
    let real_folder = TempDir::new();
    let link_path = std::env::temp_dir().join(format!(
        "threestrands-sync-folder-symlink-{}",
        Uuid::new_v4()
    ));
    tokio::fs::symlink(real_folder.path(), &link_path)
        .await
        .unwrap();
    let result = SyncFolderTransport::open("a", &link_path).await;
    assert!(result.is_err());
    let _ = tokio::fs::remove_file(&link_path).await;
}

#[tokio::test]
async fn delete_all_corpus_data_removes_only_the_corpus() {
    let folder = TempDir::new();
    let transport = open_transport(&folder, "a").await;
    let bytes = b"to be deleted".to_vec();
    let cid = Cid::for_bytes(&bytes);
    transport.put_object(&cid, &bytes).await.unwrap();

    // An unrelated file the user has elsewhere in the same selected
    // folder must survive.
    let sibling = folder.path().join("unrelated-user-file.txt");
    tokio::fs::write(&sibling, b"do not touch").await.unwrap();

    transport.delete_all_corpus_data().await.unwrap();

    assert_eq!(
        transport.get_object(&cid).await,
        Err(TransportError::NotFound)
    );
    assert!(tokio::fs::metadata(&sibling).await.is_ok());
}

#[tokio::test]
async fn scan_paginates_and_a_stale_cursor_is_reported_as_unrecognized() {
    let folder = TempDir::new();
    let transport = open_transport(&folder, "a").await;
    let total = SCAN_PAGE_SIZE + 3;
    let mut stored = std::collections::BTreeSet::new();
    for index in 0..total {
        let bytes = format!("object {index}").into_bytes();
        let cid = Cid::for_bytes(&bytes);
        transport.put_object(&cid, &bytes).await.unwrap();
        stored.insert(cid.0.clone());
    }

    let first = transport.scan(None).await.unwrap().unwrap();
    assert_eq!(first.objects.len(), SCAN_PAGE_SIZE);
    let cursor = first
        .next_cursor
        .clone()
        .expect("a full page must hand back a cursor");

    let second = transport.scan(Some(&cursor)).await.unwrap().unwrap();
    assert_eq!(second.objects.len(), 3);
    assert!(
        second.next_cursor.is_none(),
        "the final page must not hand back a cursor"
    );

    let mut seen = std::collections::BTreeSet::new();
    for locator in first.objects.iter().chain(&second.objects) {
        assert!(
            seen.insert(locator.cid.0.clone()),
            "an object was enumerated twice"
        );
    }
    assert_eq!(seen, stored);

    assert_eq!(transport.scan(Some("not-a-number")).await.unwrap(), None);
}

#[tokio::test]
async fn corpus_size_reflects_stored_objects() {
    let folder = TempDir::new();
    let transport = open_transport(&folder, "a").await;
    // A freshly opened corpus already has its one-byte `format-v1`
    // marker; assert growth relative to that rather than assuming zero.
    let before = transport.corpus_size_bytes().await.unwrap();
    let bytes = vec![7u8; 1024];
    let cid = Cid::for_bytes(&bytes);
    transport.put_object(&cid, &bytes).await.unwrap();
    assert!(transport.corpus_size_bytes().await.unwrap() >= before + 1024);
}

#[cfg(unix)]
#[tokio::test]
async fn replaced_corpus_directories_cannot_redirect_cleanup_or_writes() {
    for name in [OBJECTS_DIR_NAME, HEADS_DIR_NAME] {
        let folder = TempDir::new();
        let unrelated = TempDir::new();
        let transport = open_transport(&folder, "a").await;
        let cid = Cid::for_bytes(b"examples only");
        let protected = unrelated.path().join("keep.txt");
        tokio::fs::write(&protected, b"untouched").await.unwrap();

        let child = transport.root.join(name);
        tokio::fs::remove_dir(&child).await.unwrap();
        tokio::fs::symlink(unrelated.path(), &child).await.unwrap();

        assert!(transport.delete_all_corpus_data().await.is_err());
        if name == OBJECTS_DIR_NAME {
            assert!(transport.put_object(&cid, b"examples only").await.is_err());
        }
        assert_eq!(tokio::fs::read(&protected).await.unwrap(), b"untouched");
        assert_eq!(std::fs::read_dir(unrelated.path()).unwrap().count(), 1);
    }
}

#[cfg(unix)]
#[tokio::test]
async fn opening_refuses_a_link_at_the_corpus_root() {
    let folder = TempDir::new();
    let unrelated = TempDir::new();
    tokio::fs::symlink(unrelated.path(), folder.path().join(CORPUS_DIR_NAME))
        .await
        .unwrap();

    assert!(SyncFolderTransport::open("a", folder.path()).await.is_err());
    assert_eq!(std::fs::read_dir(unrelated.path()).unwrap().count(), 0);
}

#[tokio::test]
async fn cleanup_ignores_unrecognized_entries_inside_the_corpus() {
    let folder = TempDir::new();
    let transport = open_transport(&folder, "a").await;
    let bytes = b"examples only";
    let cid = Cid::for_bytes(bytes);
    transport.put_object(&cid, bytes).await.unwrap();
    let object = transport.object_path(&cid).unwrap();
    let unrelated = object.with_file_name("user-copy.txt");
    tokio::fs::write(&unrelated, b"untouched").await.unwrap();

    transport.delete_all_corpus_data().await.unwrap();

    assert_eq!(
        transport.get_object(&cid).await,
        Err(TransportError::NotFound)
    );
    assert_eq!(tokio::fs::read(&unrelated).await.unwrap(), b"untouched");
}
