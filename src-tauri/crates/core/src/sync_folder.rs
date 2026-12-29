//! The user-selected sync-folder transport adapter (Phase 4 of the
//! replicated-sync plan). Implements [`SyncTransport`] against an ordinary
//! directory — no provider API, no account, no OAuth.
//!
//! Corpus layout beneath the configured folder:
//!
//! ```text
//! threestrands-sync/
//!   format-v1
//!   objects/<cid[..2]>/<cid>.block
//!   heads/<hex device id>.head
//! ```
//!
//! A device id is already a random 16-byte value carrying no user content
//! (see `replicated_sync.rs`), so it doubles as the plan's "opaque device
//! tag" directly — no separate derivation needed. `put_object` doesn't
//! carry the caller's `object_kind`, so every object (an encrypted chunk or
//! an unencrypted chunk index) is stored the same way, sharded by CID; nothing
//! about the corpus layout depends on the distinction.
//!
//! Every write goes to a same-directory unpredictable temporary name,
//! fsyncs, then atomically renames to its final name, so a reader never
//! observes a valid filename with partial bytes. Writes verify that the
//! requested CID matches the bytes, including an existing object before
//! returning idempotent success. Every read also verifies the file's bytes
//! hash to the filename that named it before returning them.
//!
//! The selected folder is an untrusted boundary: a sync service, another
//! app, or a copied corpus can plant symbolic links (Windows reparse
//! points) or hard links inside it. All corpus operations therefore go
//! through the handle-anchored layer in [`anchored`]: on Unix every
//! component is opened relative to its parent directory handle with
//! `O_NOFOLLOW`, and files are created, renamed, listed, and removed
//! relative to directory handles, so no path resolution after the root
//! handle is opened can escape the selected directory. Windows uses
//! handle-relative native operations and rejects reparse points before
//! opening any descendant. Reads are bounded, cleanup only touches
//! recognized object/head/marker entries, and anything that is a link or
//! a non-regular file is refused rather than followed.

use crate::transport_validation::sanitize_cid;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use async_trait::async_trait;
use rand::Rng;
use threestrands_sync_envelope::os_rng;

use threestrands_sync_envelope::{
    compute_cid, decode_signed_head, encode_signed_head, DeviceId, SignedDeviceHead,
};
use threestrands_sync_transport::{
    Cid, HeadLocator, ObjectLocator, ScanPage, SyncTransport, TransportCapabilities,
    TransportError, TransportHealth, TransportInstanceId,
};

use crate::transport_limits::MAX_OBJECT_BYTES;

const CORPUS_DIR_NAME: &str = "threestrands-sync";
const FORMAT_MARKER: &str = "format-v1";
const OBJECTS_DIR_NAME: &str = "objects";
const HEADS_DIR_NAME: &str = "heads";
const SCAN_PAGE_SIZE: usize = 500;
/// Upper bound on directory entries any corpus walk (scan, size estimate,
/// delete-all) will visit, so a hostile or corrupted corpus cannot make a
/// walk run or allocate without limit.
const MAX_DIRECTORY_ENTRIES: usize = 2_000_000;
const MAX_TEMP_ATTEMPTS: usize = 16;

pub struct SyncFolderTransport {
    instance_id: TransportInstanceId,
    /// Canonical path of the `threestrands-sync` directory, used only to
    /// report `remote_id`s. No filesystem operation resolves through this
    /// path after [`open`](Self::open); all of them go through `dir`.
    root: PathBuf,
    /// Handle to the corpus root directory, opened no-follow at
    /// construction. Every corpus operation is anchored to this handle.
    dir: Arc<anchored::Dir>,
}

impl SyncFolderTransport {
    /// Opens (creating if necessary) a sync-folder corpus rooted at
    /// `selected_folder/threestrands-sync`. `selected_folder` must already
    /// exist — this never creates arbitrary ancestor directories, and never
    /// follows a symlink at that boundary or at any level beneath it.
    pub async fn open(
        instance_id: impl Into<String>,
        selected_folder: &Path,
    ) -> Result<Self, TransportError> {
        let instance_id = TransportInstanceId(instance_id.into());
        let selected_folder: PathBuf = selected_folder.components().collect();
        let (dir, root) = run_blocking(move || open_corpus(&selected_folder)).await?;
        Ok(Self {
            instance_id,
            root,
            dir: Arc::new(dir),
        })
    }

    fn object_path(&self, cid: &Cid) -> Result<PathBuf, TransportError> {
        let name = sanitize_cid(&cid.0)?;
        Ok(self.root.join(object_rel_path(name)))
    }

    fn head_path(&self, device_id: &DeviceId) -> PathBuf {
        self.root.join(head_rel_path(device_id))
    }

    /// Removes every recognized corpus file beneath this instance's root —
    /// the format marker, `heads/<device>.head` files, and
    /// `objects/<shard>/<cid>.block` files — and nothing else. Links,
    /// unrecognized names, and nested lookalike directories are left
    /// untouched rather than followed or deleted, and a partial failure
    /// is reported rather than swallowed.
    pub async fn delete_all_corpus_data(&self) -> Result<(), TransportError> {
        let dir = self.dir.clone();
        run_blocking(move || delete_all_corpus_data_sync(&dir)).await
    }

    /// Total bytes currently stored in this instance's corpus, for the
    /// Settings UI's storage estimate. Only recognized regular corpus
    /// files are counted; links and unrecognized entries are skipped.
    pub async fn corpus_size_bytes(&self) -> Result<u64, TransportError> {
        let dir = self.dir.clone();
        run_blocking(move || corpus_size_sync(&dir)).await
    }
}

fn object_rel_path(cid_name: &str) -> PathBuf {
    Path::new(OBJECTS_DIR_NAME)
        .join(&cid_name[..2])
        .join(format!("{cid_name}.block"))
}

fn head_file_name(device_id: &DeviceId) -> String {
    let tag: String = device_id
        .as_bytes()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    format!("{tag}.head")
}

fn head_rel_path(device_id: &DeviceId) -> PathBuf {
    Path::new(HEADS_DIR_NAME).join(head_file_name(device_id))
}

async fn run_blocking<T>(
    work: impl FnOnce() -> Result<T, TransportError> + Send + 'static,
) -> Result<T, TransportError>
where
    T: Send + 'static,
{
    tokio::task::spawn_blocking(work).await.map_err(|error| {
        TransportError::Transient(format!("corpus operation task failed: {error}"))
    })?
}

/// Opens (creating if necessary) the corpus beneath `selected_folder`,
/// anchored component by component to directory handles. Returns the root
/// handle plus the canonical display path of the corpus root.
fn open_corpus(selected_folder: &Path) -> Result<(anchored::Dir, PathBuf), TransportError> {
    let selected_dir = anchored::Dir::open_dir_path(selected_folder).map_err(|error| {
        match error.kind() {
            // Preserve the historical refusal for a missing selection.
            std::io::ErrorKind::NotFound => {
                TransportError::Permanent("the selected sync folder does not exist".to_string())
            }
            std::io::ErrorKind::PermissionDenied => TransportError::Permanent(error.to_string()),
            _ => io_error(error),
        }
    })?;
    let root_dir = selected_dir
        .ensure_child_dir(CORPUS_DIR_NAME)
        .map_err(io_error)?;
    root_dir
        .ensure_child_dir(OBJECTS_DIR_NAME)
        .map_err(io_error)?;
    root_dir
        .ensure_child_dir(HEADS_DIR_NAME)
        .map_err(io_error)?;
    match root_dir.child_kind(FORMAT_MARKER).map_err(io_error)? {
        Some(ChildKind::File { .. }) => {}
        Some(_) => {
            return Err(TransportError::Permanent(
                "the sync folder format marker is not a regular file".to_string(),
            ));
        }
        None => atomic_write_child(&root_dir, FORMAT_MARKER, b"1")?,
    }
    // Display path only; no operation after this resolves through it.
    let root = std::fs::canonicalize(selected_folder.join(CORPUS_DIR_NAME))
        .unwrap_or_else(|_| selected_folder.join(CORPUS_DIR_NAME));
    Ok((root_dir, root))
}

fn required_child_dir(parent: &anchored::Dir, name: &str) -> Result<anchored::Dir, TransportError> {
    parent
        .child_dir(name)
        .map_err(io_error)?
        .ok_or(TransportError::NotFound)
}

/// Reads one recognized corpus file, bounded at `MAX_OBJECT_BYTES`.
/// A link, non-regular file, or hard-linked file at the final component
/// is reported as absent (`Ok(None)`), matching the historical refusal
/// to read through one; an oversized file is corruption.
fn read_recognized_file(
    dir: &anchored::Dir,
    name: &str,
) -> Result<Option<Vec<u8>>, TransportError> {
    match dir.read_child_file(name, MAX_OBJECT_BYTES) {
        Ok(bytes) => Ok(bytes),
        Err(ReadFailure::Refused) => Ok(None),
        Err(ReadFailure::TooLarge) => Err(TransportError::Corruption(
            "stored object exceeds the size limit".to_string(),
        )),
        Err(ReadFailure::Io(error)) => Err(io_error(error)),
    }
}

/// Writes `bytes` to a same-directory unpredictable temporary name,
/// fsyncs, then atomically renames into place — all relative to the
/// parent directory handle, so a reader can never observe `final_name`
/// with partial bytes and the rename can never land outside `dir`. A
/// pre-existing non-regular entry at `final_name` (link, directory,
/// special file) is refused rather than replaced.
fn atomic_write_child(
    dir: &anchored::Dir,
    final_name: &str,
    bytes: &[u8],
) -> Result<(), TransportError> {
    for _ in 0..MAX_TEMP_ATTEMPTS {
        let temp_name = format!(".tmp-{:016x}-{}", os_rng().next_u64(), std::process::id());
        let Some(mut temp_file) = dir.create_child_file(&temp_name).map_err(io_error)? else {
            continue;
        };
        let written = (|| -> std::io::Result<()> {
            temp_file.write_all(bytes)?;
            temp_file.sync_all()?;
            Ok(())
        })();
        if let Err(error) = written {
            let _ = dir.remove_child_file(&temp_name);
            return Err(io_error(error));
        }
        if dir
            .child_kind(final_name)
            .map_err(io_error)?
            .is_some_and(|kind| !matches!(kind, ChildKind::File { links: 1, .. }))
        {
            let _ = dir.remove_child_file(&temp_name);
            return Err(TransportError::Permanent(format!(
                "refusing to replace the non-regular corpus entry {final_name}"
            )));
        }
        return match dir.rename_child(&temp_name, final_name, &temp_file) {
            Ok(()) => {
                let _ = dir.sync();
                Ok(())
            }
            Err(error) => {
                let _ = dir.remove_child_file(&temp_name);
                Err(io_error(error))
            }
        };
    }
    Err(TransportError::Transient(
        "could not allocate a temporary corpus file name".to_string(),
    ))
}

fn put_object_sync(
    root: &anchored::Dir,
    cid_name: &str,
    bytes: &[u8],
) -> Result<(), TransportError> {
    let objects = root.ensure_child_dir(OBJECTS_DIR_NAME).map_err(io_error)?;
    let shard = objects.ensure_child_dir(&cid_name[..2]).map_err(io_error)?;
    let file_name = format!("{cid_name}.block");
    match shard.child_kind(&file_name).map_err(io_error)? {
        Some(ChildKind::File { .. }) => {
            match shard.read_child_file(&file_name, MAX_OBJECT_BYTES) {
                Ok(Some(existing)) => {
                    if compute_cid(&existing) != cid_name || existing != bytes {
                        return Err(TransportError::Corruption(
                            "existing object bytes do not match the requested CID".to_string(),
                        ));
                    }
                    Ok(())
                }
                // Raced with a removal or a swap to a link: fail closed
                // rather than overwriting whatever now sits there.
                Ok(None) => Err(TransportError::Corruption(
                    "existing object path is not a regular file".to_string(),
                )),
                Err(ReadFailure::Refused) => Err(TransportError::Corruption(
                    "existing object path is not a regular file".to_string(),
                )),
                Err(ReadFailure::TooLarge) => Err(TransportError::Corruption(
                    "stored object exceeds the size limit".to_string(),
                )),
                Err(ReadFailure::Io(error)) => Err(io_error(error)),
            }
        }
        Some(_) => Err(TransportError::Corruption(
            "existing object path is not a regular file".to_string(),
        )),
        None => atomic_write_child(&shard, &file_name, bytes),
    }
}

fn get_object_sync(root: &anchored::Dir, cid_name: &str) -> Result<Vec<u8>, TransportError> {
    let objects = required_child_dir(root, OBJECTS_DIR_NAME)?;
    let shard = required_child_dir(&objects, &cid_name[..2])?;
    let file_name = format!("{cid_name}.block");
    let bytes = read_recognized_file(&shard, &file_name)?.ok_or(TransportError::NotFound)?;
    if compute_cid(&bytes) != cid_name {
        return Err(TransportError::Corruption(
            "stored object bytes do not match its filename CID".to_string(),
        ));
    }
    Ok(bytes)
}

fn publish_head_sync(
    root: &anchored::Dir,
    head_name: &str,
    bytes: &[u8],
) -> Result<(), TransportError> {
    let heads = root.ensure_child_dir(HEADS_DIR_NAME).map_err(io_error)?;
    atomic_write_child(&heads, head_name, bytes)
}

fn resolve_heads_sync(
    root: &anchored::Dir,
    device_ids: &[DeviceId],
) -> Result<Vec<SignedDeviceHead>, TransportError> {
    let mut heads = Vec::new();
    let heads_dir = match root.child_dir(HEADS_DIR_NAME) {
        Ok(Some(dir)) => dir,
        Ok(None) => return Ok(heads),
        Err(error) => return Err(io_error(error)),
    };
    for device_id in device_ids {
        let name = head_file_name(device_id);
        match read_recognized_file(&heads_dir, &name) {
            Ok(Some(bytes)) => {
                if let Ok(signed) = decode_signed_head(&bytes) {
                    heads.push(signed);
                }
                // A malformed head file stays pending.
            }
            Ok(None) => {}
            Err(TransportError::Corruption(_)) => {}
            Err(error) => return Err(error),
        }
    }
    Ok(heads)
}

fn is_recognized_shard(name: &str) -> bool {
    name.len() == 2 && name.bytes().all(|byte| byte.is_ascii_alphanumeric())
}

fn recognized_object_cid(shard: &str, file_name: &str) -> Option<String> {
    let cid = file_name.strip_suffix(".block")?;
    if sanitize_cid(cid).is_err() || !cid.starts_with(shard) {
        return None;
    }
    Some(cid.to_string())
}

fn is_recognized_head_name(file_name: &str) -> bool {
    match file_name.strip_suffix(".head") {
        Some(tag) => {
            tag.len() == 32
                && tag
                    .bytes()
                    .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        }
        None => false,
    }
}

fn count_entry(visited: &mut usize) -> Result<(), TransportError> {
    *visited += 1;
    if *visited > MAX_DIRECTORY_ENTRIES {
        return Err(TransportError::Corruption(
            "corpus enumeration exceeds the directory entry limit".to_string(),
        ));
    }
    Ok(())
}

fn scan_sync(root: &anchored::Dir, offset: usize) -> Result<Option<ScanPage>, TransportError> {
    let objects = match root.child_dir(OBJECTS_DIR_NAME) {
        Ok(Some(dir)) => dir,
        Ok(None) => {
            return Ok(Some(ScanPage {
                objects: Vec::new(),
                next_cursor: None,
            }));
        }
        Err(error) => return Err(io_error(error)),
    };
    let mut cids = Vec::new();
    let mut visited = 0usize;
    for (shard_name, kind) in objects.list().map_err(io_error)? {
        count_entry(&mut visited)?;
        if kind != ChildKind::Dir || !is_recognized_shard(&shard_name) {
            continue;
        }
        // A shard swapped for a link after listing is skipped, never
        // followed into.
        let shard = match objects.child_dir(&shard_name) {
            Ok(Some(dir)) => dir,
            _ => continue,
        };
        let entries = match shard.list() {
            Ok(entries) => entries,
            Err(_) => continue,
        };
        for (file_name, kind) in entries {
            count_entry(&mut visited)?;
            if matches!(kind, ChildKind::File { links: 1, .. }) {
                cids.extend(recognized_object_cid(&shard_name, &file_name));
            }
        }
    }
    cids.sort();
    cids.dedup();
    let end = offset.saturating_add(SCAN_PAGE_SIZE).min(cids.len());
    let page = cids.get(offset..end).unwrap_or_default().to_vec();
    let next_cursor = if end < cids.len() {
        Some(end.to_string())
    } else {
        None
    };
    Ok(Some(ScanPage {
        objects: page
            .into_iter()
            .map(|cid| ObjectLocator {
                remote_id: None,
                cid: Cid(cid),
            })
            .collect(),
        next_cursor,
    }))
}

fn delete_object_sync(root: &anchored::Dir, cid_name: &str) -> Result<(), TransportError> {
    // A missing objects/shard directory is already deleted. A linked
    // one is refused (via `io_error`) without unlinking through it.
    let objects = match root.child_dir(OBJECTS_DIR_NAME) {
        Ok(Some(dir)) => dir,
        Ok(None) => return Ok(()),
        Err(error) => return Err(io_error(error)),
    };
    let shard = match objects.child_dir(&cid_name[..2]) {
        Ok(Some(dir)) => dir,
        Ok(None) => return Ok(()),
        Err(error) => return Err(io_error(error)),
    };
    shard
        .remove_child_file(&format!("{cid_name}.block"))
        .map_err(io_error)
}

fn delete_all_corpus_data_sync(root: &anchored::Dir) -> Result<(), TransportError> {
    let mut errors = Vec::new();
    delete_recognized_objects(root, &mut errors);
    delete_recognized_heads(root, &mut errors);
    match root.child_kind(FORMAT_MARKER) {
        Ok(Some(ChildKind::File { .. } | ChildKind::Symlink)) => {
            // Unlinking the marker name itself never follows a link
            // planted there; its target is untouched.
            if let Err(error) = root.remove_link_or_file(FORMAT_MARKER) {
                errors.push(error.to_string());
            }
        }
        Ok(Some(_)) => errors.push("the format marker is not a regular file".to_string()),
        Ok(None) => {}
        Err(error) => errors.push(error.to_string()),
    }
    if errors.is_empty() {
        Ok(())
    } else {
        Err(TransportError::Permanent(format!(
            "could not delete every corpus file: {}",
            errors.join("; ")
        )))
    }
}

fn delete_recognized_objects(root: &anchored::Dir, errors: &mut Vec<String>) {
    let objects = match root.child_dir(OBJECTS_DIR_NAME) {
        Ok(Some(dir)) => dir,
        Ok(None) => return,
        Err(error) => {
            errors.push(error.to_string());
            return;
        }
    };
    let entries = match objects.list() {
        Ok(entries) => entries,
        Err(error) => {
            errors.push(error.to_string());
            return;
        }
    };
    let mut visited = 0usize;
    for (shard_name, kind) in entries {
        if count_entry(&mut visited).is_err() {
            errors.push("corpus enumeration exceeds the directory entry limit".to_string());
            return;
        }
        if kind != ChildKind::Dir || !is_recognized_shard(&shard_name) {
            continue;
        }
        let shard = match objects.child_dir(&shard_name) {
            Ok(Some(dir)) => dir,
            _ => continue,
        };
        if let Ok(files) = shard.list() {
            for (file_name, kind) in files {
                if count_entry(&mut visited).is_err() {
                    errors.push("corpus enumeration exceeds the directory entry limit".to_string());
                    return;
                }
                if !matches!(kind, ChildKind::File { .. })
                    || recognized_object_cid(&shard_name, &file_name).is_none()
                {
                    continue;
                }
                if let Err(error) = shard.remove_child_file(&file_name) {
                    errors.push(error.to_string());
                }
            }
        }
        // Best effort: an empty recognized shard directory may go; a
        // shard still holding unrecognized entries stays with them.
        let _ = objects.remove_empty_child_dir(&shard_name);
    }
}

fn delete_recognized_heads(root: &anchored::Dir, errors: &mut Vec<String>) {
    let heads = match root.child_dir(HEADS_DIR_NAME) {
        Ok(Some(dir)) => dir,
        Ok(None) => return,
        Err(error) => {
            errors.push(error.to_string());
            return;
        }
    };
    let entries = match heads.list() {
        Ok(entries) => entries,
        Err(error) => {
            errors.push(error.to_string());
            return;
        }
    };
    let mut visited = 0usize;
    for (file_name, kind) in entries {
        if count_entry(&mut visited).is_err() {
            errors.push("corpus enumeration exceeds the directory entry limit".to_string());
            return;
        }
        if !matches!(kind, ChildKind::File { .. }) || !is_recognized_head_name(&file_name) {
            continue;
        }
        if let Err(error) = heads.remove_child_file(&file_name) {
            errors.push(error.to_string());
        }
    }
}

fn corpus_size_sync(root: &anchored::Dir) -> Result<u64, TransportError> {
    let mut total = 0u64;
    let mut visited = 0usize;
    if let Ok(Some(ChildKind::File { len, links: 1 })) = root.child_kind(FORMAT_MARKER) {
        total = total.saturating_add(len);
    }
    if let Some(objects) = optional_child_dir(root, OBJECTS_DIR_NAME)? {
        for (shard_name, kind) in objects.list().map_err(io_error)? {
            count_entry(&mut visited)?;
            if kind != ChildKind::Dir || !is_recognized_shard(&shard_name) {
                continue;
            }
            let Some(shard) = optional_child_dir(&objects, &shard_name)? else {
                continue;
            };
            let entries = match shard.list() {
                Ok(entries) => entries,
                Err(_) => continue,
            };
            for (file_name, kind) in entries {
                count_entry(&mut visited)?;
                if recognized_object_cid(&shard_name, &file_name).is_some() {
                    total = total.saturating_add(regular_file_len(kind));
                }
            }
        }
    }
    if let Some(heads) = optional_child_dir(root, HEADS_DIR_NAME)? {
        for (file_name, kind) in heads.list().map_err(io_error)? {
            count_entry(&mut visited)?;
            if is_recognized_head_name(&file_name) {
                total = total.saturating_add(regular_file_len(kind));
            }
        }
    }
    Ok(total)
}

fn regular_file_len(kind: ChildKind) -> u64 {
    match kind {
        ChildKind::File { len, links: 1 } => len,
        _ => 0,
    }
}

fn optional_child_dir(
    parent: &anchored::Dir,
    name: &str,
) -> Result<Option<anchored::Dir>, TransportError> {
    parent.child_dir(name).map_err(io_error)
}

#[async_trait]
impl SyncTransport for SyncFolderTransport {
    fn instance_id(&self) -> TransportInstanceId {
        self.instance_id.clone()
    }

    fn capabilities(&self) -> TransportCapabilities {
        TransportCapabilities {
            enumeration: true,
            incremental_cursor: true,
            head_discovery: true,
        }
    }

    async fn put_object(&self, cid: &Cid, bytes: &[u8]) -> Result<ObjectLocator, TransportError> {
        if bytes.len() as u64 > MAX_OBJECT_BYTES {
            return Err(TransportError::Permanent(
                "object exceeds the folder adapter's size limit".to_string(),
            ));
        }
        if compute_cid(bytes) != cid.0 {
            return Err(TransportError::Permanent(
                "object bytes do not match the requested CID".to_string(),
            ));
        }
        let cid_name = sanitize_cid(&cid.0)?.to_string();
        let bytes = bytes.to_vec();
        let dir = self.dir.clone();
        run_blocking(move || put_object_sync(&dir, &cid_name, &bytes)).await?;
        Ok(ObjectLocator {
            cid: cid.clone(),
            remote_id: Some(self.object_path(cid)?.display().to_string()),
        })
    }

    async fn get_object(&self, cid: &Cid) -> Result<Vec<u8>, TransportError> {
        let cid_name = sanitize_cid(&cid.0)?.to_string();
        let dir = self.dir.clone();
        run_blocking(move || get_object_sync(&dir, &cid_name)).await
    }

    async fn publish_head(&self, head: &SignedDeviceHead) -> Result<HeadLocator, TransportError> {
        let bytes = encode_signed_head(head)
            .map_err(|error| TransportError::Permanent(error.to_string()))?;
        let head_name = head_file_name(&head.head.device_id);
        let dir = self.dir.clone();
        run_blocking(move || publish_head_sync(&dir, &head_name, &bytes)).await?;
        Ok(HeadLocator {
            device_id: head.head.device_id,
            remote_id: Some(self.head_path(&head.head.device_id).display().to_string()),
        })
    }

    async fn resolve_heads(
        &self,
        known: &[HeadLocator],
    ) -> Result<Vec<SignedDeviceHead>, TransportError> {
        let device_ids: Vec<DeviceId> = known.iter().map(|locator| locator.device_id).collect();
        let dir = self.dir.clone();
        run_blocking(move || resolve_heads_sync(&dir, &device_ids)).await
    }

    async fn scan(&self, cursor: Option<&str>) -> Result<Option<ScanPage>, TransportError> {
        let offset: usize = match cursor {
            None => 0,
            Some(cursor) => match cursor.parse() {
                Ok(offset) => offset,
                // An unrecognized cursor (from a different format version,
                // or a corpus that was reset) is reported as "no more
                // pages this way" — the caller falls back to head-based
                // discovery rather than silently resuming into the wrong
                // epoch of the corpus.
                Err(_) => return Ok(None),
            },
        };
        let dir = self.dir.clone();
        run_blocking(move || scan_sync(&dir, offset)).await
    }

    async fn delete_object(&self, cid: &Cid) -> Result<(), TransportError> {
        let cid_name = sanitize_cid(&cid.0)?.to_string();
        let dir = self.dir.clone();
        run_blocking(move || delete_object_sync(&dir, &cid_name)).await
    }

    async fn health(&self) -> Result<TransportHealth, TransportError> {
        if self.dir.is_directory() {
            Ok(TransportHealth::Healthy)
        } else {
            Ok(TransportHealth::Unavailable(
                "the configured folder is missing or inaccessible".to_string(),
            ))
        }
    }
}

fn io_error(error: std::io::Error) -> TransportError {
    match error.kind() {
        std::io::ErrorKind::NotFound => TransportError::NotFound,
        std::io::ErrorKind::PermissionDenied => TransportError::Permanent(error.to_string()),
        _ => TransportError::Transient(error.to_string()),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ChildKind {
    File { len: u64, links: u64 },
    Dir,
    Symlink,
    Other,
}

enum ReadFailure {
    Refused,
    TooLarge,
    Io(std::io::Error),
}

#[cfg(unix)]
#[path = "sync_folder/unix.rs"]
mod anchored;
#[cfg(windows)]
#[path = "sync_folder/windows.rs"]
mod anchored;

#[cfg(test)]
#[path = "sync_folder/tests.rs"]
mod tests;
