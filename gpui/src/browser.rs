// SPDX-License-Identifier: GPL-3.0-only

//! What the window shows: where it is, how it got there, and the rows in order.
//! Nothing here draws, so it can be tested without a display.

use std::{cmp::Ordering, path::PathBuf, time::SystemTime};

use cosmic_files::location::Location;
use cosmic_gpui::Sort;

pub const NAME: usize = 1;
pub const MODIFIED: usize = 2;
pub const SIZE: usize = 3;

/// One file or folder, reduced to what a row needs.
#[derive(Clone, Debug, Default)]
pub struct Row {
    pub name: String,
    /// `None` for entries that are not on a file system, such as trashed files.
    pub path: Option<PathBuf>,
    pub is_dir: bool,
    pub hidden: bool,
    pub size: Option<u64>,
    pub size_text: String,
    pub modified: Option<SystemTime>,
    pub modified_text: String,
    pub icon: Option<PathBuf>,
}

/// The order of two rows. Folders always come first; `descending` only reverses the
/// order within the folders and within the files.
fn compare(a: &Row, b: &Row, sort: Sort) -> Ordering {
    let by_name = || a.name.to_lowercase().cmp(&b.name.to_lowercase());
    let order = match sort.column {
        MODIFIED => a.modified.cmp(&b.modified).then_with(by_name),
        SIZE => a.size.cmp(&b.size).then_with(by_name),
        _ => by_name(),
    };
    let order = if sort.descending {
        order.reverse()
    } else {
        order
    };
    b.is_dir.cmp(&a.is_dir).then(order)
}

pub struct Browser {
    history: Vec<Location>,
    position: usize,
    all: Vec<Row>,
    /// Indices into `all`, in the order shown.
    visible: Vec<usize>,
    pub sort: Sort,
    pub show_hidden: bool,
    selected: Option<usize>,
    pub loading: bool,
    /// Counts scans, so the result of one the user has moved on from is dropped.
    generation: u64,
}

impl Browser {
    pub fn new(location: Location) -> Self {
        Self {
            history: vec![location],
            position: 0,
            all: Vec::new(),
            visible: Vec::new(),
            sort: Sort {
                column: NAME,
                descending: false,
            },
            show_hidden: false,
            selected: None,
            loading: false,
            generation: 0,
        }
    }

    pub fn location(&self) -> &Location {
        &self.history[self.position]
    }

    /// Goes somewhere new, forgetting the places that were ahead.
    pub fn go_to(&mut self, location: Location) -> bool {
        if *self.location() == location {
            return false;
        }
        self.history.truncate(self.position + 1);
        self.history.push(location);
        self.position += 1;
        self.clear();
        true
    }

    pub fn can_go_back(&self) -> bool {
        self.position > 0
    }

    pub fn can_go_forward(&self) -> bool {
        self.position + 1 < self.history.len()
    }

    pub fn back(&mut self) -> bool {
        let moved = self.can_go_back();
        if moved {
            self.position -= 1;
            self.clear();
        }
        moved
    }

    pub fn forward(&mut self) -> bool {
        let moved = self.can_go_forward();
        if moved {
            self.position += 1;
            self.clear();
        }
        moved
    }

    /// The folder holding this one.
    pub fn parent(&self) -> Option<Location> {
        match self.location() {
            Location::Path(path) => path.parent().map(|p| Location::Path(p.to_path_buf())),
            _ => None,
        }
    }

    fn clear(&mut self) {
        self.all.clear();
        self.visible.clear();
        self.selected = None;
    }

    /// Starts a scan of the current location; pass the number to [`Self::loaded`].
    pub fn start_loading(&mut self) -> u64 {
        self.loading = true;
        self.generation += 1;
        self.generation
    }

    pub fn loaded(&mut self, generation: u64, rows: Vec<Row>) -> bool {
        if generation != self.generation {
            return false;
        }
        let selected = self.selected_row().and_then(|row| row.path.clone());
        self.all = rows;
        self.loading = false;
        self.arrange(selected);
        true
    }

    /// Filters and sorts, keeping the same file selected.
    fn arrange(&mut self, selected: Option<PathBuf>) {
        let mut visible: Vec<usize> = (0..self.all.len())
            .filter(|&i| self.show_hidden || !self.all[i].hidden)
            .collect();
        visible.sort_by(|&a, &b| compare(&self.all[a], &self.all[b], self.sort));
        self.visible = visible;
        self.selected = selected.and_then(|path| {
            (0..self.visible.len())
                .find(|&i| self.all[self.visible[i]].path.as_ref() == Some(&path))
        });
    }

    fn rearrange(&mut self, change: impl FnOnce(&mut Self)) {
        let selected = self.selected_row().and_then(|row| row.path.clone());
        change(self);
        self.arrange(selected);
    }

    pub fn set_sort(&mut self, sort: Sort) {
        self.rearrange(|browser| browser.sort = sort);
    }

    pub fn toggle_hidden(&mut self) {
        self.rearrange(|browser| browser.show_hidden = !browser.show_hidden);
    }

    pub fn len(&self) -> usize {
        self.visible.len()
    }

    pub fn row(&self, index: usize) -> Option<&Row> {
        self.visible.get(index).map(|&i| &self.all[i])
    }

    pub fn selected(&self) -> Option<usize> {
        self.selected
    }

    pub fn selected_row(&self) -> Option<&Row> {
        self.selected.and_then(|index| self.row(index))
    }

    pub fn select(&mut self, index: usize) {
        self.selected = (index < self.len()).then_some(index);
    }

    pub fn select_first(&mut self) -> Option<usize> {
        self.select(0);
        self.selected
    }

    pub fn select_last(&mut self) -> Option<usize> {
        self.select(self.len().saturating_sub(1));
        self.selected
    }

    /// Moves the selection by `by` rows, stopping at the ends.
    pub fn step(&mut self, by: isize) -> Option<usize> {
        let last = self.len().checked_sub(1)?;
        let next = match self.selected {
            Some(current) => current.saturating_add_signed(by).min(last),
            None if by > 0 => 0,
            None => last,
        };
        self.selected = Some(next);
        self.selected
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(name: &str, is_dir: bool, size: u64) -> Row {
        Row {
            name: name.into(),
            path: Some(PathBuf::from("/x").join(name)),
            is_dir,
            hidden: name.starts_with('.'),
            size: (!is_dir).then_some(size),
            ..Row::default()
        }
    }

    fn browser() -> Browser {
        let mut browser = Browser::new(Location::Path("/x".into()));
        let generation = browser.start_loading();
        browser.loaded(
            generation,
            vec![
                row("b.txt", false, 5),
                row("A.txt", false, 9),
                row(".secret", false, 1),
                row("zoo", true, 0),
            ],
        );
        browser
    }

    fn names(browser: &Browser) -> Vec<&str> {
        (0..browser.len())
            .map(|i| browser.row(i).unwrap().name.as_str())
            .collect()
    }

    #[test]
    fn folders_come_first_in_either_direction() {
        let mut browser = browser();
        assert_eq!(names(&browser), ["zoo", "A.txt", "b.txt"]);
        browser.set_sort(Sort {
            column: SIZE,
            descending: true,
        });
        assert_eq!(names(&browser), ["zoo", "A.txt", "b.txt"]);
        browser.set_sort(Sort {
            column: NAME,
            descending: true,
        });
        assert_eq!(names(&browser), ["zoo", "b.txt", "A.txt"]);
    }

    #[test]
    fn the_selected_file_stays_selected_when_the_order_changes() {
        let mut browser = browser();
        browser.select(2);
        browser.toggle_hidden();
        assert_eq!(browser.selected_row().unwrap().name, "b.txt");
        assert_eq!(browser.len(), 4);
    }

    #[test]
    fn stepping_stops_at_the_ends() {
        let mut browser = browser();
        assert_eq!(browser.step(1), Some(0));
        assert_eq!(browser.step(-1), Some(0));
        assert_eq!(browser.step(100), Some(2));
    }

    #[test]
    fn home_and_end_work_with_nothing_selected() {
        let mut browser = browser();
        assert_eq!(browser.select_last(), Some(2));
        assert_eq!(browser.select_first(), Some(0));
    }

    #[test]
    fn a_scan_that_was_left_behind_is_dropped() {
        let mut browser = browser();
        let old = browser.start_loading();
        browser.go_to(Location::Trash);
        browser.start_loading();
        assert!(!browser.loaded(old, vec![row("stale", false, 1)]));
        assert_eq!(browser.len(), 0);
    }

    #[test]
    fn going_somewhere_new_forgets_the_way_forward() {
        let mut browser = browser();
        browser.go_to(Location::Recents);
        assert!(browser.back());
        assert!(browser.can_go_forward());
        browser.go_to(Location::Trash);
        assert!(!browser.can_go_forward());
    }
}
