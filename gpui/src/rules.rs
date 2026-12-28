// SPDX-License-Identifier: GPL-3.0-only

//! What has to be true before the disk is touched. The operations themselves do not
//! check: creating a file empties one of the same name, renaming replaces it, and
//! copying a folder into itself never ends.

use std::path::{Path, PathBuf};

/// Why a name cannot be used, as the id of a translated message.
#[derive(Debug, Eq, PartialEq)]
pub enum BadName {
    Empty,
    Dots,
    Slash,
    FileExists,
    FolderExists,
}

impl BadName {
    pub fn message_id(&self) -> Option<&'static str> {
        match self {
            // Nothing is typed yet; the button is off and that is enough.
            Self::Empty => None,
            Self::Dots => Some("name-invalid"),
            Self::Slash => Some("name-no-slashes"),
            Self::FileExists => Some("file-already-exists"),
            Self::FolderExists => Some("folder-already-exists"),
        }
    }
}

/// The path `name` would have in `folder`, if nothing is there to be lost.
pub fn new_path(folder: &Path, name: &str) -> Result<PathBuf, BadName> {
    if name.is_empty() {
        return Err(BadName::Empty);
    }
    if name == "." || name == ".." {
        return Err(BadName::Dots);
    }
    if name.contains(['/', '\0']) {
        return Err(BadName::Slash);
    }
    let path = folder.join(name);
    // Not `exists`, which says no for a broken symlink.
    match path.symlink_metadata() {
        Ok(metadata) if metadata.is_dir() => Err(BadName::FolderExists),
        Ok(_) => Err(BadName::FileExists),
        Err(_) => Ok(path),
    }
}

/// Whether one of `sources` is a folder that `destination` is inside of.
pub fn goes_into_itself(sources: &[PathBuf], destination: &Path) -> bool {
    let real = |path: &Path| path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    let destination = real(destination);
    sources.iter().any(|source| {
        // A link to a folder is copied as a link, so only real folders count.
        source.symlink_metadata().is_ok_and(|m| m.is_dir()) && destination.starts_with(real(source))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_that_would_replace_something_is_refused() {
        let folder = tempfile::tempdir().unwrap();
        std::fs::write(folder.path().join("a"), "x").unwrap();
        std::fs::create_dir(folder.path().join("d")).unwrap();
        std::os::unix::fs::symlink("/nowhere", folder.path().join("broken")).unwrap();

        assert_eq!(new_path(folder.path(), "a"), Err(BadName::FileExists));
        assert_eq!(new_path(folder.path(), "broken"), Err(BadName::FileExists));
        assert_eq!(new_path(folder.path(), "d"), Err(BadName::FolderExists));
        assert_eq!(new_path(folder.path(), ".."), Err(BadName::Dots));
        assert_eq!(new_path(folder.path(), "../a"), Err(BadName::Slash));
        assert_eq!(new_path(folder.path(), "b"), Ok(folder.path().join("b")));
    }

    #[test]
    fn a_folder_cannot_be_pasted_inside_itself_even_through_a_link() {
        let root = tempfile::tempdir().unwrap();
        let folder = root.path().join("d");
        std::fs::create_dir_all(folder.join("inner")).unwrap();
        let link = root.path().join("link");
        std::os::unix::fs::symlink(folder.join("inner"), &link).unwrap();

        let sources = [folder.clone()];
        assert!(goes_into_itself(&sources, &folder));
        assert!(goes_into_itself(&sources, &link));
        assert!(!goes_into_itself(&sources, root.path()));
        assert!(!goes_into_itself(std::slice::from_ref(&link), &folder));
    }
}
