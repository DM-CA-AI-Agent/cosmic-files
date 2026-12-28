// SPDX-License-Identifier: GPL-3.0-only

//! Thumbnails, made by the file manager's own thumbnailer and kept in the shared cache.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    time::SystemTime,
};

use cosmic_files::item::{ItemMetadata, ItemThumbnail};

use crate::browser::Row;

/// The longest side, in pixels.
const SIZE: u32 = 256;
/// The most memory one decode may take, in megabytes.
const MAX_MEMORY_MB: u64 = 512;
/// Larger pictures are left with their icon.
const MAX_FILE_MB: u64 = 64;

/// The thumbnails made so far, kept beside the rows so that one arriving does
/// not mean copying the whole listing.
#[derive(Clone, Default)]
pub struct Thumbnails(HashMap<PathBuf, (Option<SystemTime>, Option<PathBuf>)>);

impl Thumbnails {
    pub fn get(&self, row: &Row) -> Option<PathBuf> {
        self.0.get(row.path.as_ref()?)?.1.clone()
    }

    /// Whether `row` has not been tried since it last changed.
    pub fn is_stale(&self, row: &Row) -> bool {
        row.path.as_ref().is_some_and(|path| {
            self.0
                .get(path)
                .is_none_or(|(modified, _)| *modified != row.modified)
        })
    }

    /// Records what came of trying, so a file that can't be drawn is not retried.
    pub fn insert(&mut self, path: PathBuf, modified: Option<SystemTime>, made: Option<PathBuf>) {
        self.0.insert(path, (modified, made));
    }
}

/// Whether it is worth trying.
pub fn wants_thumbnail(mime: &str) -> bool {
    mime.starts_with("image/") || mime.starts_with("video/") || mime == "application/pdf"
}

/// The picture to show for `path`, if one can be made. Blocks while it decodes.
pub fn thumbnail(path: &Path, mime: &str) -> Option<PathBuf> {
    // A vector image is its own thumbnail.
    if mime == "image/svg+xml" {
        return Some(path.to_path_buf());
    }
    let metadata = ItemMetadata::Path {
        metadata: std::fs::metadata(path).ok()?,
        children_opt: None,
    };
    let mime = mime.parse().ok()?;
    match ItemThumbnail::new(path, metadata, mime, SIZE, MAX_MEMORY_MB, 1, MAX_FILE_MB) {
        ItemThumbnail::Image(cosmic::widget::image::Handle::Path(_, path), _) => Some(path),
        _ => None,
    }
}
