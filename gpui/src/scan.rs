// SPDX-License-Identifier: GPL-3.0-only

//! Reads a location with the file manager's own scanner and turns the result into rows.
//! This blocks, so it runs on the background executor.

use std::path::Path;

use cosmic_files::{
    config::IconSizes,
    format_size,
    format_time::{date_time_formatter, format_time, time_formatter},
    item::{Item, ItemMetadata},
    location::Location,
};
use cosmic_gpui::lookup_icon;

use crate::browser::Row;

/// The theme icons to try for a folder, best first.
fn folder_icon(path: Option<&Path>) -> &'static str {
    let Some(path) = path else {
        return "folder";
    };
    let is = |special: Option<std::path::PathBuf>| special.as_deref() == Some(path);
    if is(dirs::home_dir()) {
        "user-home"
    } else if is(dirs::document_dir()) {
        "folder-documents"
    } else if is(dirs::download_dir()) {
        "folder-download"
    } else if is(dirs::audio_dir()) {
        "folder-music"
    } else if is(dirs::picture_dir()) {
        "folder-pictures"
    } else if is(dirs::video_dir()) {
        "folder-videos"
    } else {
        "folder"
    }
}

fn row(item: &Item, location: &Location) -> Row {
    let path = item.path_opt().cloned();
    let is_dir = item.metadata.is_dir();
    let icon = if is_dir {
        lookup_icon(folder_icon(path.as_deref())).or_else(|| lookup_icon("folder"))
    } else {
        lookup_icon(&item.mime.essence_str().replace('/', "-"))
            .or_else(|| lookup_icon("text-x-generic"))
    };
    let size = item.metadata.file_size();
    Row {
        name: item.name.clone(),
        // A trashed file's path is where it was, not somewhere it can be opened.
        path: (*location != Location::Trash).then_some(path).flatten(),
        is_dir,
        hidden: item.hidden,
        size,
        size_text: size.map(format_size).unwrap_or_default(),
        modified: item.metadata.modified(),
        modified_text: String::new(),
        icon,
        mime: item.mime.essence_str().to_owned(),
        trash: match &item.metadata {
            ItemMetadata::Trash { entry, .. } => Some(entry.clone()),
            _ => None,
        },
    }
}

pub fn scan(location: &Location) -> Vec<Row> {
    let (_, items) = location.scan(IconSizes::default());
    let date_time = date_time_formatter(true);
    let time = time_formatter(true);
    items
        .iter()
        .map(|item| {
            let mut row = row(item, location);
            row.modified_text = row
                .modified
                .map(|modified| format_time(modified, &date_time, &time).to_string())
                .unwrap_or_default();
            row
        })
        .collect()
}
