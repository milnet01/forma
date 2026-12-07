//! Image intake: PNG/JPEG signature check and size limits, without decoding (spec INV-8).

use crate::roots::{canonical_path, Roots};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

const MIB: u64 = 1024 * 1024;
/// Largest single image file (spec §4.7).
pub const MAX_IMAGE_BYTES: u64 = 32 * MIB;
/// Largest total of all image files in one call (spec §4.7).
pub const MAX_TOTAL_BYTES: u64 = 256 * MIB;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mime {
    Png,
    Jpeg,
}

impl Mime {
    pub fn as_str(self) -> &'static str {
        match self {
            Mime::Png => "image/png",
            Mime::Jpeg => "image/jpeg",
        }
    }
}

/// Identify an image by its first bytes, never by its file name.
pub fn sniff(bytes: &[u8]) -> Option<Mime> {
    const PNG_SIG: [u8; 8] = [0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1A, b'\n'];
    if bytes.starts_with(&PNG_SIG) {
        Some(Mime::Png)
    } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some(Mime::Jpeg)
    } else {
        None
    }
}

#[derive(Debug, Clone)]
pub struct StoredImage {
    pub bytes: Vec<u8>,
    pub mime: Mime,
}

/// Every image of one call, each file held once however often it is named.
#[derive(Debug, Default)]
pub struct ImageStore {
    pub images: Vec<StoredImage>,
    by_path: BTreeMap<PathBuf, usize>,
}

impl ImageStore {
    /// Read, check and keep each path in order. Fails on the first bad file, naming it.
    pub fn load(paths: &[PathBuf], roots: &Roots) -> Result<Self, String> {
        let mut store = Self::default();
        let mut total: u64 = 0;
        for path in paths {
            let key = canonical_path(path);
            if store.by_path.contains_key(&key) {
                continue;
            }
            roots.check(path, "image")?;
            let shown = path.display();
            let len = std::fs::metadata(path)
                .map_err(|e| format!("image '{shown}': cannot read: {e}"))?
                .len();
            check_size(path, len, total)?;
            let bytes =
                std::fs::read(path).map_err(|e| format!("image '{shown}': cannot read: {e}"))?;
            // The file may have grown between the size check and the read.
            check_size(path, bytes.len() as u64, total)?;
            total += bytes.len() as u64;
            let mime = sniff(&bytes)
                .ok_or_else(|| format!("image '{shown}': not a PNG or JPEG file (checked by its signature, not its name)"))?;
            store.by_path.insert(key, store.images.len());
            store.images.push(StoredImage { bytes, mime });
        }
        Ok(store)
    }

    /// Index into `images` for a path given to `load`.
    pub fn index_of(&self, path: &Path) -> Option<usize> {
        self.by_path.get(&canonical_path(path)).copied()
    }
}

fn check_size(path: &Path, len: u64, total_before: u64) -> Result<(), String> {
    if len > MAX_IMAGE_BYTES {
        return Err(format!(
            "image '{}': {len} bytes is over the {} MiB limit for one image",
            path.display(),
            MAX_IMAGE_BYTES / MIB
        ));
    }
    if total_before + len > MAX_TOTAL_BYTES {
        return Err(format!(
            "image '{}': all images together pass the {} MiB limit for one call",
            path.display(),
            MAX_TOTAL_BYTES / MIB
        ));
    }
    Ok(())
}
