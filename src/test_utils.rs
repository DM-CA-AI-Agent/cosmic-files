// Utilities to build a temporary file hierarchy for tests.
//
// Ideally, tests would use the cap-std crate which limits path traversal.
use std::fs;
use std::fs::File;
use std::io::{self, Write};
use std::iter;
use std::path::{Path, PathBuf};

use log::{debug, trace};
use tempfile::{TempDir, tempdir};

// Default number of files, directories, and nested directories for test file system
pub const NUM_FILES: usize = 2;
pub const NUM_HIDDEN: usize = 1;
pub const NUM_DIRS: usize = 2;
pub const NUM_NESTED: usize = 1;
pub const NAME_LEN: usize = 5;

/// Add `n` temporary files in `dir`
///
/// Each file is assigned a numeric name from [0, n) with a prefix.
pub fn file_flat_hier<D: AsRef<Path>>(dir: D, n: usize, prefix: &str) -> io::Result<Vec<File>> {
    let dir = dir.as_ref();
    (0..n)
        .map(|i| -> io::Result<File> {
            let name = format!("{prefix}{i}");
            let path = dir.join(&name);

            let mut file = File::create(path)?;
            file.write_all(name.as_bytes())?;

            Ok(file)
        })
        .collect()
}

// Random alphanumeric String of length `len`
fn rand_string(len: usize) -> String {
    let mut rng = fastrand::Rng::new();
    iter::repeat_with(|| rng.alphanumeric()).take(len).collect()
}

/// Create a small, temporary file hierarchy.
///
/// # Arguments
///
/// * `files` - Number of files to create in temp directories
/// * `hidden` - Number of hidden files to create
/// * `dirs` - Number of directories to create
/// * `nested` - Number of nested directories to create in new dirs
/// * `name_len` - Length of randomized directory names
pub fn simple_fs(
    files: usize,
    hidden: usize,
    dirs: usize,
    nested: usize,
    name_len: usize,
) -> io::Result<TempDir> {
    // Files created inside of a TempDir are deleted with the directory
    // TempDir won't leak resources as long as the destructor runs
    let root = tempdir()?;
    debug!("Root temp directory: {}", root.as_ref().display());
    trace!(
        "Creating {files} files and {hidden} hidden files in {dirs} temp dirs with {nested} nested temp dirs"
    );

    // All paths for directories and nested directories
    let paths = iter::repeat_with(|| {
        let root = root.as_ref();
        let current = rand_string(name_len);

        iter::once(root.join(&current)).chain(
            iter::repeat_with(move || {
                let mut path = root.join(&current);
                path.push(rand_string(name_len));
                path
            })
            .take(nested),
        )
    })
    .take(dirs)
    .flatten();

    // Create directories from `paths` and add a few files
    for path in paths {
        fs::create_dir_all(&path)?;

        // Normal files
        file_flat_hier(&path, files, "")?;
        // Hidden files
        file_flat_hier(&path, hidden, ".")?;

        for entry in path.read_dir()? {
            let entry = entry?;
            if entry.file_type()?.is_file() {
                trace!("Created file: {}", entry.path().display());
            }
        }
    }

    Ok(root)
}

/// Empty file hierarchy
pub fn empty_fs() -> io::Result<TempDir> {
    tempdir()
}

/// Filter `path` for directories
pub fn filter_dirs(path: &Path) -> io::Result<impl Iterator<Item = PathBuf> + use<>> {
    Ok(path.read_dir()?.filter_map(|entry| {
        entry.ok().and_then(|entry| {
            let path = entry.path();
            path.is_dir().then_some(path)
        })
    }))
}

// Filter `path` for files
pub fn filter_files(path: &Path) -> io::Result<impl Iterator<Item = PathBuf> + use<>> {
    Ok(path.read_dir()?.filter_map(|entry| {
        entry.ok().and_then(|entry| {
            let path = entry.path();
            path.is_file().then_some(path)
        })
    }))
}
