// Copyright 2023 System76 <info@system76.com>
// SPDX-License-Identifier: GPL-3.0-only

//! What the file manager does, without a window: scanning, file operations, the
//! trash, drives, thumbnails and settings. The interface is `cosmic-files-gpui`.

use std::path::PathBuf;

pub mod archive;
pub mod channel;
pub mod config;
mod context_action;
pub mod dialog;
pub mod format_time;
pub mod item;
pub mod localize;
pub mod location;
pub mod mime_app;
pub mod mime_icon;
pub mod mounter;
pub mod operation;
pub mod scan;
pub mod spawn_detached;
#[cfg(test)]
mod test_utils;
mod thumbnail_cacher;
mod thumbnailer;
pub(crate) mod trash;
pub mod view;

/// An entry of the trash, as [`operation::Operation`] takes it.
pub use crate::trash::TrashItem;

/// Whether there is anything to empty out of the trash.
pub fn trash_is_empty() -> bool {
    use crate::trash::TrashExt;
    crate::trash::Trash::is_empty()
}

/// Lets the `image` crate read JPEG XL. Call once, before making thumbnails.
pub fn register_image_decoders() {
    jxl_image_rs_integration::register_image_decoding_hook();
}

pub(crate) fn err_str<T: ToString>(err: T) -> String {
    err.to_string()
}

//TODO: translate, add more levels?
pub fn format_size(size: u64) -> String {
    const KB: u64 = 1000;
    const MB: u64 = 1000 * KB;
    const GB: u64 = 1000 * MB;
    const TB: u64 = 1000 * GB;

    if size >= TB {
        format!("{:.1} TB", size as f64 / TB as f64)
    } else if size >= GB {
        format!("{:.1} GB", size as f64 / GB as f64)
    } else if size >= MB {
        format!("{:.1} MB", size as f64 / MB as f64)
    } else if size >= KB {
        format!("{:.1} KB", size as f64 / KB as f64)
    } else {
        format!("{size} B")
    }
}

pub fn desktop_dir() -> PathBuf {
    if let Some(path) = dirs::desktop_dir() {
        path
    } else {
        let path = home_dir().join("Desktop");
        log::warn!(
            "failed to locate desktop directory, falling back to {}",
            path.display()
        );
        path
    }
}

pub fn home_dir() -> PathBuf {
    if let Some(home) = dirs::home_dir() {
        home
    } else {
        let path = PathBuf::from("/");
        log::warn!(
            "failed to locate home directory, falling back to {}",
            path.display()
        );
        path
    }
}
