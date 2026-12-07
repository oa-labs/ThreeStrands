//! A bounded UnixFS directory containing index.html. Calculate the root
//! before uploading so interrupted Filebase requests can always be cleaned up.

use cid::Cid;
use sha2::{Digest, Sha256};

use crate::{AppError, AppResult};

const RAW_CODEC: u64 = 0x55;
const DAG_PB_CODEC: u64 = 0x70;
const SHA2_256: u64 = 0x12;
const CHUNK_BYTES: usize = 256 * 1024;

// See the UnixFS and DAG-PB specifications. The HTML fits in one level
// of raw leaf blocks. These helpers encode only the required protobuf types.
fn varint(bytes: &mut Vec<u8>, mut value: u64) {
    while value >= 0x80 {
        bytes.push((value as u8 & 0x7f) | 0x80);
        value >>= 7;
    }
    bytes.push(value as u8);
}

fn number(bytes: &mut Vec<u8>, field: u8, value: usize) {
    bytes.push(field << 3);
    varint(bytes, value as u64);
}

fn data(bytes: &mut Vec<u8>, field: u8, value: &[u8]) {
    bytes.push((field << 3) | 2);
    varint(bytes, value.len() as u64);
    bytes.extend_from_slice(value);
}

fn block_cid(codec: u64, bytes: &[u8]) -> AppResult<Cid> {
    let hash = cid::multihash::Multihash::wrap(SHA2_256, &Sha256::digest(bytes))
        .map_err(AppError::message)?;
    Ok(Cid::new_v1(codec, hash))
}

fn link(node: &mut Vec<u8>, cid: &Cid, name: Option<&[u8]>, cumulative_size: usize) {
    let mut link = Vec::new();
    data(&mut link, 1, &cid.to_bytes());
    if let Some(name) = name {
        data(&mut link, 2, name);
    }
    number(&mut link, 3, cumulative_size);
    data(node, 2, &link);
}

pub(crate) async fn note_page_car(html: &[u8]) -> AppResult<(String, Vec<u8>)> {
    if html.len() as u64 > crate::transport_limits::MAX_OBJECT_BYTES {
        return Err("The published note is too large.".into());
    }
    let mut file_data = Vec::new();
    number(&mut file_data, 1, 2); // UnixFS File
    number(&mut file_data, 3, html.len());
    let mut file = Vec::new();
    let mut leaves = Vec::new();
    for chunk in html.chunks(CHUNK_BYTES) {
        let cid = block_cid(RAW_CODEC, chunk)?;
        number(&mut file_data, 4, chunk.len()); // blocksizes
        link(&mut file, &cid, None, chunk.len());
        leaves.push((cid, chunk));
    }
    data(&mut file, 1, &file_data);
    let file_cid = block_cid(DAG_PB_CODEC, &file)?;
    let mut directory = Vec::new();
    link(
        &mut directory,
        &file_cid,
        Some(b"index.html"),
        file.len() + html.len(),
    );
    data(&mut directory, 1, &[0x08, 0x01]); // UnixFS Directory
    let root = block_cid(DAG_PB_CODEC, &directory)?;

    let mut car_bytes = Vec::new();
    let mut writer =
        iroh_car::CarWriter::new(iroh_car::CarHeader::new_v1(vec![root]), &mut car_bytes);
    writer
        .write(root, &directory)
        .await
        .map_err(AppError::message)?;
    writer
        .write(file_cid, &file)
        .await
        .map_err(AppError::message)?;
    let mut written = std::collections::HashSet::new();
    for (cid, bytes) in leaves {
        if written.insert(cid) {
            writer.write(cid, bytes).await.map_err(AppError::message)?;
        }
    }
    writer.finish().await.map_err(AppError::message)?;
    Ok((root.to_string(), car_bytes))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn snapshot_car_links_index_html_and_preserves_large_files() {
        let mut html = vec![b'a'; CHUNK_BYTES];
        html.extend_from_slice(b"<p>Public note</p>");
        let (root, car) = note_page_car(&html).await.unwrap();
        let mut reader = iroh_car::CarReader::new(car.as_slice()).await.unwrap();
        assert_eq!(reader.header().roots()[0].to_string(), root);
        let (root_cid, directory) = reader.next_block().await.unwrap().unwrap();
        let (file_cid, file) = reader.next_block().await.unwrap().unwrap();
        assert_eq!(block_cid(DAG_PB_CODEC, &directory).unwrap(), root_cid);
        assert!(directory.windows(10).any(|part| part == b"index.html"));
        assert!(directory
            .windows(file_cid.to_bytes().len())
            .any(|part| part == file_cid.to_bytes()));
        assert_eq!(block_cid(DAG_PB_CODEC, &file).unwrap(), file_cid);
        let mut bytes = Vec::new();
        while let Some((cid, block)) = reader.next_block().await.unwrap() {
            assert_eq!(block_cid(RAW_CODEC, &block).unwrap(), cid);
            assert!(file
                .windows(cid.to_bytes().len())
                .any(|part| part == cid.to_bytes()));
            bytes.extend(block);
        }
        assert_eq!(bytes, html);
        assert_eq!(note_page_car(&html).await.unwrap(), (root, car));
    }
}
