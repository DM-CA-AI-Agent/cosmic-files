// SPDX-License-Identifier: GPL-3.0-only

//! Looks through a folder and everything below it, off the window's thread, and
//! hands back what it finds as it goes.

use std::path::Path;

use cosmic_files::{location::SearchLocation, scan::scan_search};
use futures::channel::mpsc::{self, UnboundedReceiver};

use crate::{browser::Row, scan::Rows};

/// More than this is not something anyone reads through, and each one costs memory.
pub const LIMIT: usize = 5000;

/// Starts a search. It gives up when the receiver is dropped, at its next match.
pub fn search(place: SearchLocation, term: String, show_hidden: bool) -> UnboundedReceiver<Row> {
    let (found, results) = mpsc::unbounded();
    let root = match &place {
        SearchLocation::Path(path) => Some(path.clone()),
        _ => None,
    };
    std::thread::spawn(move || {
        // The walk runs on several threads and hands each match to this one, which
        // owns the date formatters: they cannot be shared.
        let (matches, incoming) = std::sync::mpsc::sync_channel(256);
        std::thread::scope(|scope| {
            scope.spawn(move || {
                scan_search(&place, &term, show_hidden, move |item| {
                    matches.send(item).is_ok()
                });
            });
            let rows = Rows::new();
            // Leaving the loop drops `incoming`, which stops the walk.
            for item in incoming.into_iter().take(LIMIT) {
                let mut row = rows.search_result(item);
                row.folder = folder_text(row.path.as_deref(), root.as_deref());
                if found.unbounded_send(row).is_err() {
                    break;
                }
            }
        });
    });
    results
}

/// Where a result is, as told from the folder searched.
fn folder_text(path: Option<&Path>, root: Option<&Path>) -> String {
    let Some(parent) = path.and_then(Path::parent) else {
        return String::new();
    };
    root.and_then(|root| parent.strip_prefix(root).ok())
        .unwrap_or(parent)
        .to_string_lossy()
        .into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures::StreamExt;

    #[test]
    fn finds_names_below_the_folder_whatever_their_case() {
        let root = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(root.path().join("a/b")).unwrap();
        std::fs::write(root.path().join("a/b/Report.txt"), "x").unwrap();
        std::fs::write(root.path().join("a/.report-hidden"), "x").unwrap();
        std::fs::write(root.path().join("other"), "x").unwrap();

        let results = search(
            SearchLocation::Path(root.path().to_path_buf()),
            "report".into(),
            false,
        );
        let found: Vec<Row> = futures::executor::block_on(results.collect());

        assert_eq!(found.len(), 1);
        assert_eq!(found[0].name, "Report.txt");
        assert_eq!(found[0].folder, "a/b");
    }
}
