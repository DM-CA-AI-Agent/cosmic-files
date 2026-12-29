// SPDX-License-Identifier: GPL-3.0-only

//! Tells the window when the folder it shows changes on disk.

use std::{path::Path, time::Duration};

use futures::channel::mpsc::{self, UnboundedReceiver};
use notify_debouncer_full::{
    DebounceEventResult, Debouncer, RecommendedCache, new_debouncer,
    notify::{EventKind, RecommendedWatcher, RecursiveMode},
};

/// Dropping this stops watching, which ends the stream.
pub struct Watch {
    _debouncer: Debouncer<RecommendedWatcher, RecommendedCache>,
}

/// Watches the entries of `folder`. Changes close together arrive as one message.
pub fn watch(folder: &Path) -> Option<(Watch, UnboundedReceiver<()>)> {
    let (changed, changes) = mpsc::unbounded();
    let handler = move |result: DebounceEventResult| {
        let changes_files = match result {
            // Reading the folder to show it is an access, and reloading on that
            // would never stop.
            Ok(events) => events
                .iter()
                .any(|event| !matches!(event.kind, EventKind::Access(_))),
            // Something was missed, so look again.
            Err(_) => true,
        };
        if changes_files {
            let _ = changed.unbounded_send(());
        }
    };
    let mut debouncer = new_debouncer(Duration::from_millis(250), None, handler)
        .inspect_err(|error| log::warn!("cannot watch for changes: {error}"))
        .ok()?;
    debouncer
        .watch(folder, RecursiveMode::NonRecursive)
        .inspect_err(|error| log::warn!("cannot watch {}: {error}", folder.display()))
        .ok()?;
    Some((
        Watch {
            _debouncer: debouncer,
        },
        changes,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures::StreamExt;

    #[test]
    fn a_new_file_is_reported_and_reading_the_folder_is_not() {
        let folder = tempfile::tempdir().unwrap();
        let (watching, mut changes) = watch(folder.path()).unwrap();

        std::fs::read_dir(folder.path()).unwrap().for_each(drop);
        std::thread::sleep(Duration::from_millis(700));
        assert!(changes.try_recv().is_err());

        std::fs::write(folder.path().join("new"), "x").unwrap();
        futures::executor::block_on(changes.next()).unwrap();
        drop(watching);
    }
}
