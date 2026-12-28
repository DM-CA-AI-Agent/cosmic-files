// SPDX-License-Identifier: GPL-3.0-only

//! The file chooser: the file manager's window with a bar to accept or cancel.
//!
//! ```ignore
//! let answer = chooser::open(ChooserSettings::new(DialogKind::OpenFile), cx);
//! // `Err` means it was cancelled or closed.
//! let selection = answer.await;
//! ```

use std::path::{Path, PathBuf};

use cosmic_files::location::Location;
// What a caller needs to fill in the settings and read the answer.
pub use cosmic_files::dialog::{
    DialogChoice, DialogChoiceOption, DialogFilter, DialogFilterPattern, DialogKind,
};
use futures::channel::oneshot;
use gpui::{App, AppContext as _, Bounds, WindowBounds, WindowOptions, px, size};

use crate::{browser::Row, window::Files};

/// What to ask for.
pub struct ChooserSettings {
    pub kind: DialogKind,
    pub app_id: String,
    /// Where to start; the home folder if `None`.
    pub folder: Option<PathBuf>,
    /// Replaces the kind's own title and button label. A `_` marks a mnemonic.
    pub title: Option<String>,
    pub accept_label: Option<String>,
    pub filters: Vec<DialogFilter>,
    pub filter: Option<usize>,
    pub choices: Vec<DialogChoice>,
    /// The window asking, as a portal names it (`wayland:<handle>`), to stay above.
    pub parent: Option<String>,
}

impl ChooserSettings {
    pub fn new(kind: DialogKind) -> Self {
        Self {
            kind,
            app_id: "com.system76.CosmicFilesDialog".into(),
            folder: None,
            title: None,
            accept_label: None,
            filters: Vec::new(),
            filter: None,
            choices: Vec::new(),
            parent: None,
        }
    }
}

/// What the person accepted.
#[derive(Debug)]
pub struct Selection {
    pub paths: Vec<PathBuf>,
    /// The filter that was showing, as an index into the ones given.
    pub filter: Option<usize>,
    /// The choices as the person left them.
    pub choices: Vec<DialogChoice>,
}

/// Opens a chooser window. The receiver fails if it is cancelled, closed or cannot
/// be opened. An app with no other window needs `QuitMode::Explicit`, or closing
/// the chooser ends it before the answer is read.
pub fn open(settings: ChooserSettings, cx: &mut App) -> oneshot::Receiver<Selection> {
    let (answer, receiver) = oneshot::channel();
    let folder = settings
        .folder
        .clone()
        .or_else(dirs::home_dir)
        .unwrap_or_else(|| "/".into());
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
            None,
            size(px(900.0), px(600.0)),
            cx,
        ))),
        window_min_size: Some(size(px(480.0), px(320.0))),
        app_id: Some(settings.app_id.clone()),
        ..Default::default()
    };
    // The window is opened now, so the failure can only be waited for.
    let opened = cx.open_window(options, |window, cx| {
        // Other kinds of handle, such as X11 ones, cannot be attached to.
        if let Some(handle) = settings
            .parent
            .as_deref()
            .and_then(|parent| parent.strip_prefix("wayland:"))
        {
            window.set_foreign_parent(handle);
        }
        cx.new(|cx| Files::chooser(Location::Path(folder), settings, answer, window, cx))
    });
    cx.spawn(async move |_| {
        if let Err(error) = opened.await {
            log::error!("failed to open the file chooser: {error:#}");
        }
    })
    .detach();
    receiver
}

/// A label without the underscores that mark mnemonics. `__` is a real one.
pub(crate) fn plain_label(label: &str) -> String {
    let mut plain = String::new();
    let mut chars = label.chars();
    while let Some(c) = chars.next() {
        if c != '_' {
            plain.push(c);
        } else if let Some(next) = chars.next() {
            plain.push(next);
        }
    }
    plain
}

/// The rows a filter lets through. Folders always stay, to be navigated into.
pub(crate) fn matcher(filter: &DialogFilter) -> Box<dyn Fn(&Row) -> bool> {
    let mut globs = Vec::new();
    let mut mimes = Vec::new();
    for pattern in &filter.patterns {
        match pattern {
            DialogFilterPattern::Glob(value) => match glob::Pattern::new(value) {
                Ok(glob) => globs.push(glob),
                Err(error) => log::warn!("ignoring the glob {value:?}: {error}"),
            },
            DialogFilterPattern::Mime(value) => mimes.push(value.to_ascii_lowercase()),
        }
    }
    Box::new(move |row| {
        row.is_dir
            || mimes.iter().any(|wanted| match wanted.strip_suffix("/*") {
                Some("*") => true,
                Some(kind) => row.mime.split('/').next() == Some(kind),
                None => row.mime == *wanted,
            })
            || globs.iter().any(|glob| glob.matches(&row.name))
    })
}

/// What pressing the accept button should do.
#[derive(Debug, Eq, PartialEq)]
pub(crate) enum Outcome {
    Accept(Vec<PathBuf>),
    Navigate(PathBuf),
    /// Saving here would write over a file.
    ConfirmReplace(PathBuf),
    /// There is nothing that could be accepted yet.
    Nothing,
}

/// Decides what accepting means, given the folder shown (if the location is one),
/// the selected rows and, when saving, the typed name.
pub(crate) fn outcome(
    kind: &DialogKind,
    folder: Option<&Path>,
    selected: &[&Row],
    name: &str,
) -> Outcome {
    if kind.save() {
        let Some(folder) = folder else {
            return Outcome::Nothing;
        };
        if name.is_empty() || name == "." || name == ".." || name.contains(['/', '\0']) {
            return Outcome::Nothing;
        }
        let path = folder.join(name);
        return match path.symlink_metadata() {
            Ok(_) if path.is_dir() => Outcome::Navigate(path),
            Ok(_) => Outcome::ConfirmReplace(path),
            Err(_) => Outcome::Accept(vec![path]),
        };
    }

    let wanted: Vec<PathBuf> = selected
        .iter()
        .filter(|row| row.is_dir == kind.is_dir())
        .filter_map(|row| row.path.clone())
        .take(if kind.multiple() { usize::MAX } else { 1 })
        .collect();
    if !wanted.is_empty() {
        return Outcome::Accept(wanted);
    }
    if kind.is_dir() {
        // With no folder picked, the one being shown is the answer.
        return folder.map_or(Outcome::Nothing, |f| Outcome::Accept(vec![f.to_path_buf()]));
    }
    match selected {
        [
            Row {
                title: None,
                is_dir: true,
                path: Some(path),
                ..
            },
        ] => Outcome::Navigate(path.clone()),
        _ => Outcome::Nothing,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(name: &str, mime: &str, is_dir: bool) -> Row {
        Row {
            title: None,
            name: name.into(),
            mime: mime.into(),
            path: Some(Path::new("/x").join(name)),
            is_dir,
            ..Row::default()
        }
    }

    #[test]
    fn filters_match_by_glob_or_type_and_keep_folders() {
        let keep = matcher(&DialogFilter {
            label: "Pictures".into(),
            patterns: vec![
                DialogFilterPattern::Mime("image/*".into()),
                DialogFilterPattern::Glob("*.raw".into()),
            ],
        });
        assert!(keep(&row("a.png", "image/png", false)));
        assert!(keep(&row("a.raw", "application/octet-stream", false)));
        assert!(keep(&row("d", "inode/directory", true)));
        assert!(!keep(&row("a.txt", "text/plain", false)));
    }

    #[test]
    fn mnemonics_are_removed() {
        assert_eq!(plain_label("_Open"), "Open");
        assert_eq!(plain_label("a__b"), "a_b");
    }

    #[test]
    fn opening_takes_files_and_folder_choosers_take_folders() {
        let file = row("a", "text/plain", false);
        let dir = row("d", "inode/directory", true);
        let here = Some(Path::new("/x"));
        let open = DialogKind::OpenFile;
        assert_eq!(
            outcome(&open, here, &[&dir, &file], ""),
            Outcome::Accept(vec!["/x/a".into()])
        );
        assert_eq!(
            outcome(&open, here, &[&dir], ""),
            Outcome::Navigate("/x/d".into())
        );
        assert_eq!(outcome(&open, here, &[], ""), Outcome::Nothing);
        let folder = DialogKind::OpenFolder;
        assert_eq!(
            outcome(&folder, here, &[], ""),
            Outcome::Accept(vec!["/x".into()])
        );
        assert_eq!(
            outcome(&folder, here, &[&dir], ""),
            Outcome::Accept(vec!["/x/d".into()])
        );
    }

    #[test]
    fn saving_asks_before_writing_over_a_file() {
        let folder = tempfile::tempdir().unwrap();
        std::fs::write(folder.path().join("old"), "x").unwrap();
        std::fs::create_dir(folder.path().join("d")).unwrap();
        let save = DialogKind::SaveFile {
            filename: String::new(),
        };
        let here = Some(folder.path());
        let at = |name| folder.path().join(name);
        assert_eq!(
            outcome(&save, here, &[], "new"),
            Outcome::Accept(vec![at("new")])
        );
        assert_eq!(
            outcome(&save, here, &[], "old"),
            Outcome::ConfirmReplace(at("old"))
        );
        assert_eq!(outcome(&save, here, &[], "d"), Outcome::Navigate(at("d")));
        assert_eq!(outcome(&save, here, &[], "../up"), Outcome::Nothing);
        assert_eq!(outcome(&save, None, &[], "new"), Outcome::Nothing);
    }
}
