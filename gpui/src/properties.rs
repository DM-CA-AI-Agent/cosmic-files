// SPDX-License-Identifier: GPL-3.0-only

//! What the properties panel says about a file or folder.

use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::SystemTime,
};

use cosmic_files::format_size;
use gpui::SharedString;

use crate::text::{text, text_with};

/// Who a permission is for, and where their three bits are in a mode.
pub const PERMISSIONS: [(&str, u32); 3] = [("owner", 6), ("group", 3), ("other", 0)];

pub struct Properties {
    pub name: SharedString,
    pub path: PathBuf,
    /// The permissions, unless it is a link: changing a link's would change
    /// those of whatever it leads to.
    pub mode: Option<u32>,
    pub lines: Vec<SharedString>,
    /// Folders are measured after the panel opens.
    pub size: SharedString,
    cancel: Arc<AtomicBool>,
}

/// Closing the panel stops the measuring.
impl Drop for Properties {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

impl Properties {
    pub fn read(path: &Path, mime: &str) -> std::io::Result<Self> {
        // A link is described, not what it leads to.
        let metadata = fs::symlink_metadata(path)?;
        let mut lines = vec![text_with("type", "mime", mime)];
        if let Some(parent) = path.parent() {
            let location = parent.display();
            lines.push(format!("{}: {location}", text("location")).into());
        }
        for (id, name, time) in [
            ("item-created", "created", metadata.created()),
            ("item-modified", "modified", metadata.modified()),
            ("item-accessed", "accessed", metadata.accessed()),
        ] {
            if let Ok(time) = time {
                lines.push(text_with(id, name, &format_time(time)));
            }
        }
        let mode = (!metadata.is_symlink()).then(|| metadata.permissions().mode() & 0o7777);
        let size = if metadata.is_dir() {
            text("calculating")
        } else {
            size_line(metadata.len())
        };
        Ok(Self {
            name: path
                .file_name()
                .unwrap_or(path.as_os_str())
                .to_string_lossy()
                .into_owned()
                .into(),
            path: path.to_path_buf(),
            mode,
            lines,
            size,
            cancel: Arc::default(),
        })
    }

    pub fn cancel_flag(&self) -> Arc<AtomicBool> {
        self.cancel.clone()
    }
}

pub fn size_line(bytes: u64) -> SharedString {
    text_with("item-size", "size", &format_size(bytes))
}

fn format_time(time: SystemTime) -> String {
    jiff::Timestamp::try_from(time)
        .map(|stamp| {
            stamp
                .to_zoned(jiff::tz::TimeZone::system())
                .strftime("%Y-%m-%d %H:%M")
                .to_string()
        })
        .unwrap_or_default()
}

/// `mode` with the three bits at `shift` replaced by `bits`.
pub fn with_permission(mode: u32, shift: u32, bits: u32) -> u32 {
    (mode & !(0o7 << shift)) | ((bits & 0o7) << shift)
}

/// The string for the lowest three bits of a mode.
pub fn permission_id(bits: u32) -> &'static str {
    match bits & 0o7 {
        0 => "none",
        1 => "execute-only",
        2 => "write-only",
        3 => "write-execute",
        4 => "read-only",
        5 => "read-execute",
        6 => "read-write",
        _ => "read-write-execute",
    }
}

/// The bytes in every file under `folder`, links not followed. `None` if told to stop.
pub fn folder_size(folder: PathBuf, cancel: &AtomicBool) -> Option<u64> {
    let mut total = 0;
    let mut pending = vec![folder];
    while let Some(folder) = pending.pop() {
        let Ok(entries) = fs::read_dir(folder) else {
            continue;
        };
        for entry in entries.flatten() {
            if cancel.load(Ordering::Relaxed) {
                return None;
            }
            // `DirEntry::metadata` does not follow links.
            let Ok(metadata) = entry.metadata() else {
                continue;
            };
            if metadata.is_dir() {
                pending.push(entry.path());
            } else {
                total += metadata.len();
            }
        }
    }
    Some(total)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_set_of_permissions_changes_and_a_link_offers_none() {
        assert_eq!(with_permission(0o4755, 3, 0), 0o4705);
        assert_eq!(with_permission(0o600, 0, 4), 0o604);
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("file");
        fs::write(&file, "").unwrap();
        fs::set_permissions(&file, fs::Permissions::from_mode(0o640)).unwrap();
        std::os::unix::fs::symlink(&file, dir.path().join("link")).unwrap();
        let read = |path: &Path| Properties::read(path, "text/plain").unwrap().mode;
        assert_eq!(read(&file), Some(0o640));
        assert_eq!(read(&dir.path().join("link")), None);
    }

    #[test]
    fn a_folder_is_the_sum_of_what_is_under_it_but_not_what_it_links_to() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir(dir.path().join("inner")).unwrap();
        fs::write(dir.path().join("a"), [0; 10]).unwrap();
        fs::write(dir.path().join("inner/b"), [0; 5]).unwrap();
        let outside = tempfile::tempdir().unwrap();
        fs::write(outside.path().join("big"), [0; 1000]).unwrap();
        std::os::unix::fs::symlink(outside.path(), dir.path().join("link")).unwrap();
        let link = fs::symlink_metadata(dir.path().join("link")).unwrap();

        let size = folder_size(dir.path().into(), &AtomicBool::new(false));
        assert_eq!(size, Some(15 + link.len()));
        assert_eq!(folder_size(dir.path().into(), &AtomicBool::new(true)), None);
    }
}
