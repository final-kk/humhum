use crate::error::StateError;
use flate2::{Compression, read::ZlibDecoder, write::ZlibEncoder};
use humhum_schema::is_valid_blob_hash;
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};
use uuid::Uuid;

pub const BLOBS_DIR: &str = "blobs";
const BLOB_MAGIC: &[u8; 4] = b"HHZ1";

#[must_use]
pub fn hash_blob(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

pub fn blob_filename(hash: &str) -> Result<String, StateError> {
    if !is_valid_blob_hash(hash) {
        return Err(StateError::Validation(format!(
            "invalid binary blob hash '{hash}'"
        )));
    }
    Ok(format!("{hash}.bin"))
}

#[derive(Debug, Default)]
struct BlobStoreInner {
    roots: Vec<PathBuf>,
    memory: HashMap<String, Arc<[u8]>>,
}

/// Content-addressed store for immutable `.bin` state blobs (`blobs/<sha256>.bin`).
///
/// Newly created blobs live in `memory` immediately so edits and worker loading never wait on disk
/// persistence, while persisted blobs on attached package roots are read lazily on demand.
#[derive(Debug, Clone, Default)]
pub struct BlobStore {
    // A save-as may attach additional blob roots. Media references stay bound to the source instance.
    pub(crate) source: Option<PathBuf>,
    inner: Arc<RwLock<BlobStoreInner>>,
}

impl BlobStore {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    #[must_use]
    pub fn with_root(package_dir: PathBuf) -> Self {
        let store = Self { source: Some(package_dir.clone()), ..Self::new() };
        store.attach_root(package_dir);
        store
    }

    pub fn attach_root(&self, package_dir: PathBuf) {
        let canonical = package_dir.canonicalize().unwrap_or(package_dir);
        if let Ok(mut inner) = self.inner.write()
            && !inner.roots.iter().any(|root| root == &canonical)
        {
            inner.roots.push(canonical);
        }
    }

    /// Stores raw bytes in memory and returns their lowercase SHA-256 hex digest.
    pub fn put(&self, bytes: impl Into<Arc<[u8]>>) -> Result<String, StateError> {
        let data: Arc<[u8]> = bytes.into();
        let hash = hash_blob(&data);
        let mut inner = self
            .inner
            .write()
            .map_err(|_| StateError::Validation("blob store lock poisoned".into()))?;
        inner.memory.entry(hash.clone()).or_insert(data);
        Ok(hash)
    }

    /// Reads raw binary bytes from `path` into memory and returns their SHA-256 digest.
    pub fn put_file(&self, path: &Path) -> Result<String, StateError> {
        let bytes = fs::read(path)?;
        self.put(bytes)
    }

    /// Returns true if the blob is present in memory or on any attached package root.
    #[must_use]
    pub fn has_blob(&self, hash: &str) -> bool {
        if !is_valid_blob_hash(hash) {
            return false;
        }
        let Ok(inner) = self.inner.read() else {
            return false;
        };
        if inner.memory.contains_key(hash) {
            return true;
        }
        let filename = format!("{hash}.bin");
        inner
            .roots
            .iter()
            .any(|root| root.join(BLOBS_DIR).join(&filename).is_file())
    }

    /// Verifies that every referenced blob hash is valid and reachable in memory or on disk.
    pub fn verify_all_exist(&self, hashes: &HashSet<String>) -> Result<(), StateError> {
        for hash in hashes {
            if !is_valid_blob_hash(hash) {
                return Err(StateError::Validation(format!(
                    "invalid binary blob hash '{hash}'"
                )));
            }
            if !self.has_blob(hash) {
                return Err(StateError::Validation(format!(
                    "missing binary blob '{BLOBS_DIR}/{hash}.bin'"
                )));
            }
        }
        Ok(())
    }

    /// Reads raw bytes for `hash` from memory cache or attached package `blobs/` directories.
    pub fn get(&self, hash: &str) -> Result<Arc<[u8]>, StateError> {
        let filename = blob_filename(hash)?;
        let roots = {
            let inner = self
                .inner
                .read()
                .map_err(|_| StateError::Validation("blob store lock poisoned".into()))?;
            if let Some(cached) = inner.memory.get(hash) {
                return Ok(Arc::clone(cached));
            }
            inner.roots.clone()
        };

        for root in roots {
            let path = root.join(BLOBS_DIR).join(&filename);
            if path.is_file() {
                let disk_bytes = fs::read(&path)?;
                let raw = decode_blob_disk(&disk_bytes, hash, &path)?;
                let arc: Arc<[u8]> = Arc::from(raw);
                let mut inner = self
                    .inner
                    .write()
                    .map_err(|_| StateError::Validation("blob store lock poisoned".into()))?;
                let stored = inner
                    .memory
                    .entry(hash.to_owned())
                    .or_insert_with(|| Arc::clone(&arc));
                return Ok(Arc::clone(stored));
            }
        }

        Err(StateError::Validation(format!(
            "missing binary blob '{BLOBS_DIR}/{filename}'"
        )))
    }

    /// Returns a readable uncompressed `.bin` path inside `staging_dir` for external worker processes.
    pub fn resolve_file_path(&self, hash: &str, staging_dir: &Path) -> Result<PathBuf, StateError> {
        let filename = blob_filename(hash)?;
        let staged = staging_dir.join(&filename);
        if staged.is_file() {
            return Ok(staged);
        }
        let raw = self.get(hash)?;
        fs::create_dir_all(staging_dir)?;
        atomic_write_blob(&staged, &raw)?;
        Ok(staged)
    }

    /// Ensures all `hashes` are persisted (compressed at rest) under `dest_package_dir/blobs/<sha256>.bin`.
    pub fn persist_blobs(
        &self,
        dest_package_dir: &Path,
        hashes: &HashSet<String>,
    ) -> Result<(), StateError> {
        let blobs_dir = dest_package_dir.join(BLOBS_DIR);
        fs::create_dir_all(&blobs_dir)?;
        let roots = self.inner.read()
            .map_err(|_| StateError::Validation("blob store lock poisoned".into()))?.roots.clone();
        for hash in hashes {
            let filename = blob_filename(hash)?;
            let dest = blobs_dir.join(&filename);
            if dest.is_file() {
                continue;
            }
            if let Some(source) = roots.iter().map(|r| r.join(BLOBS_DIR).join(&filename)).find(|p| p.is_file()) {
                let temp = blobs_dir.join(format!(".{}.tmp", Uuid::new_v4()));
                let result = (|| -> Result<(), StateError> {
                    humhum_paths::copy_independent(&source, &temp)?;
                    decode_blob_disk(&fs::read(&temp)?, hash, &temp)?;
                    File::options().write(true).open(&temp)?.sync_all()?;
                    fs::rename(&temp, &dest)?;
                    Ok(())
                })();
                if result.is_err() { let _ = fs::remove_file(&temp); }
                result?;
                continue;
            }
            let raw = self.get(hash)?;
            let encoded = encode_blob_disk(&raw)?;
            atomic_write_blob(&dest, &encoded)?;
        }
        Ok(())
    }
}

fn encode_blob_disk(raw: &[u8]) -> Result<Vec<u8>, StateError> {
    let mut out = Vec::with_capacity(BLOB_MAGIC.len() + raw.len() / 2);
    out.extend_from_slice(BLOB_MAGIC);
    let mut encoder = ZlibEncoder::new(out, Compression::default());
    encoder.write_all(raw)?;
    Ok(encoder.finish()?)
}

fn decode_blob_disk(disk_bytes: &[u8], expected_hash: &str, path: &Path) -> Result<Vec<u8>, StateError> {
    let payload = disk_bytes.strip_prefix(BLOB_MAGIC).ok_or_else(|| {
        StateError::Validation(format!(
            "binary blob '{}' has invalid header",
            path.display()
        ))
    })?;
    let mut decoder = ZlibDecoder::new(payload);
    let mut raw = Vec::new();
    decoder.read_to_end(&mut raw).map_err(|err| {
        StateError::Validation(format!(
            "failed to decompress binary blob '{}': {err}",
            path.display()
        ))
    })?;
    if hash_blob(&raw) != expected_hash {
        return Err(StateError::Validation(format!(
            "binary blob '{}' does not match SHA-256 {}",
            path.display(),
            expected_hash
        )));
    }
    Ok(raw)
}

fn atomic_write_blob(dest: &Path, bytes: &[u8]) -> Result<(), StateError> {
    let parent = dest.parent().ok_or_else(|| {
        StateError::Validation("blob destination path has no parent directory".into())
    })?;
    let temp = parent.join(format!(".{}.tmp", Uuid::new_v4()));
    let write_res = (|| -> std::io::Result<()> {
        let mut file = File::create_new(&temp)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        if dest.is_file() {
            let _ = fs::remove_file(&temp);
            return Ok(());
        }
        fs::rename(&temp, dest)
    })();
    if write_res.is_err() {
        let _ = fs::remove_file(&temp);
    }
    write_res.map_err(Into::into)
}
