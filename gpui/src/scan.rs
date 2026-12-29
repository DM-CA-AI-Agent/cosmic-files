// SPDX-License-Identifier: GPL-3.0-only

//! Reads a location with the file manager's own scanner and turns the result into rows.
//! This blocks, so it runs on the background executor.

use crate::launch::{LAUNCHER, trusted};
use std::path::Path;

use cosmic_files::{
    config::IconSizes,
    format_size,
    format_time::{date_time_formatter, format_time, time_formatter},
    item::{Item, ItemMetadata, SearchItem, item_from_search_item},
    location::Location,
};
use cosmic_gpui::lookup_icon;
use icu::datetime::{DateTimeFormatter, fieldsets};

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
    // A launcher or a drive brings an icon of its own, though a launcher that is
    // not trusted may not choose how it looks.
    let launcher = item.mime.essence_str() == LAUNCHER;
    let is_trusted = launcher && path.as_deref().is_some_and(trusted);
    let own = item
        .icon
        .as_deref()
        .filter(|_| !launcher || is_trusted)
        .and_then(|icon| {
            let path = Path::new(icon);
            if path.is_absolute() {
                path.exists().then(|| path.to_path_buf())
            } else {
                lookup_icon(icon)
            }
        });
    let icon = if let Some(own) = own {
        Some(own)
    } else if is_dir {
        lookup_icon(folder_icon(path.as_deref())).or_else(|| lookup_icon("folder"))
    } else {
        lookup_icon(&item.mime.essence_str().replace('/', "-"))
            .or_else(|| lookup_icon("text-x-generic"))
    };
    let size = item.metadata.file_size();
    let title = is_trusted.then(|| item.display_name.replace('\u{200B}', ""));
    Row {
        title,
        name: item.name.clone(),
        // A trashed file's path is where it was, not somewhere it can be opened.
        path: (*location != Location::Trash).then_some(path).flatten(),
        is_dir,
        hidden: item.hidden,
        size,
        size_text: size.map(format_size).unwrap_or_default(),
        modified: item.metadata.modified(),
        modified_text: String::new(),
        folder: String::new(),
        icon,
        mime: item.mime.essence_str().to_owned(),
        trash: match &item.metadata {
            ItemMetadata::Trash { entry, .. } => Some(entry.clone()),
            _ => None,
        },
        network: item
            .location_opt
            .as_ref()
            .filter(|location| matches!(location, Location::Network(..)))
            .cloned(),
    }
}

/// Turns items into rows. Making the formatters is costly, so keep one of these.
pub struct Rows {
    date_time: DateTimeFormatter<fieldsets::YMDT>,
    time: DateTimeFormatter<fieldsets::T>,
}

impl Rows {
    pub fn new() -> Self {
        Self {
            date_time: date_time_formatter(true),
            time: time_formatter(true),
        }
    }

    fn finish(&self, mut row: Row) -> Row {
        row.modified_text = row
            .modified
            .map(|modified| format_time(modified, &self.date_time, &self.time).to_string())
            .unwrap_or_default();
        row
    }

    fn item(&self, item: &Item, location: &Location) -> Row {
        self.finish(row(item, location))
    }

    pub fn search_result(&self, result: SearchItem) -> Row {
        let location = match result {
            SearchItem::Trash(..) => Location::Trash,
            SearchItem::Path(..) => Location::Recents,
        };
        let item = item_from_search_item(result, IconSizes::default());
        self.item(&item, &location)
    }
}

pub fn scan(location: &Location) -> Vec<Row> {
    let (_, items) = location.scan(IconSizes::default());
    let rows = Rows::new();
    items.iter().map(|item| rows.item(item, location)).collect()
}
