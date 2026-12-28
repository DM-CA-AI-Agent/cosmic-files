// SPDX-License-Identifier: GPL-3.0-only

//! What the window shows: where it is, how it got there, and the rows in order.
//! Nothing here draws, so it can be tested without a display.

use std::{
    cmp::Ordering,
    collections::{BTreeSet, HashSet},
    path::PathBuf,
    sync::atomic::{self, AtomicU64},
    time::SystemTime,
};

use cosmic_files::{TrashItem, location::Location};
use cosmic_gpui::Sort;

pub const NAME: usize = 1;
pub const MODIFIED: usize = 2;
pub const SIZE: usize = 3;

/// One file or folder, reduced to what a row needs.
#[derive(Clone, Debug, Default)]
pub struct Row {
    pub name: String,
    /// The name a trusted launcher gives itself, shown in place of the file's.
    pub title: Option<String>,
    /// `None` for entries that are not on a file system, such as trashed files.
    pub path: Option<PathBuf>,
    pub is_dir: bool,
    pub hidden: bool,
    pub size: Option<u64>,
    pub size_text: String,
    pub modified: Option<SystemTime>,
    pub modified_text: String,
    /// Where it is, shown when the rows come from more than one folder.
    pub folder: String,
    pub icon: Option<PathBuf>,
    pub mime: String,
    /// Set for the entries of the trash.
    pub trash: Option<TrashItem>,
    /// Set for entries of a network location, which are browsed by URI.
    pub network: Option<Location>,
}

impl Row {
    /// What the views call it. Everything that acts on the file uses `name`.
    pub fn shown(&self) -> &str {
        self.title.as_deref().unwrap_or(&self.name)
    }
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

/// Which rows to show.
pub type Keep = Box<dyn Fn(&Row) -> bool>;

pub struct Browser {
    history: Vec<Location>,
    position: usize,
    all: Vec<Row>,
    /// Indices into `all`, in the order shown.
    visible: Vec<usize>,
    pub sort: Sort,
    pub show_hidden: bool,
    /// Which rows a file chooser leaves out, on top of the hidden ones.
    filter: Option<Keep>,
    selected: BTreeSet<usize>,
    /// Where a range selection started.
    anchor: Option<usize>,
    /// The row the keyboard is on.
    cursor: Option<usize>,
    /// Files to select once the next scan has found them.
    wanted: Vec<PathBuf>,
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
            filter: None,
            selected: BTreeSet::new(),
            anchor: None,
            cursor: None,
            wanted: Vec::new(),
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
        self.wanted.clear();
        self.deselect();
    }

    /// Starts a scan of the current location; pass the number to [`Self::loaded`].
    pub fn start_loading(&mut self) -> u64 {
        self.loading = true;
        // Unique across browsers: a window shows one tab's browser and then
        // another's, and a late scan must not land in the wrong one.
        static SCANS: AtomicU64 = AtomicU64::new(1);
        self.generation = SCANS.fetch_add(1, atomic::Ordering::Relaxed);
        self.generation
    }

    pub fn loaded(&mut self, generation: u64, rows: Vec<Row>) -> bool {
        if generation != self.generation {
            return false;
        }
        let mut selected = self.selected_paths();
        let mut cursor = self.cursor_path();
        let wanted = std::mem::take(&mut self.wanted);
        if let Some(first) = wanted.first() {
            cursor = Some(first.clone());
            selected = wanted.into_iter().collect();
        }
        self.all = rows;
        self.loading = false;
        self.arrange(&selected, cursor);
        true
    }

    /// Empties the list to take results a few at a time, dropping any scan still
    /// under way. Returns the number to pass to [`Self::add_results`].
    pub fn start_results(&mut self) -> u64 {
        self.clear();
        self.start_loading()
    }

    pub fn add_results(&mut self, generation: u64, rows: Vec<Row>) -> bool {
        if generation != self.generation {
            return false;
        }
        let selected = self.selected_paths();
        let cursor = self.cursor_path();
        self.all.extend(rows);
        self.arrange(&selected, cursor);
        true
    }

    pub fn finish_results(&mut self, generation: u64) {
        if generation == self.generation {
            self.loading = false;
        }
    }

    /// Every row, shown or not.
    pub fn all(&self) -> &[Row] {
        &self.all
    }

    /// Selects `paths` when the scan that is coming has found them.
    pub fn select_after_load(&mut self, paths: Vec<PathBuf>) {
        self.wanted = paths;
    }

    /// Filters and sorts, keeping the same files selected.
    fn arrange(&mut self, selected: &HashSet<PathBuf>, cursor: Option<PathBuf>) {
        let mut visible: Vec<usize> = (0..self.all.len())
            .filter(|&i| self.show_hidden || !self.all[i].hidden)
            .filter(|&i| self.filter.as_ref().is_none_or(|keep| keep(&self.all[i])))
            .collect();
        visible.sort_by(|&a, &b| compare(&self.all[a], &self.all[b], self.sort));
        self.visible = visible;
        self.deselect();
        for index in 0..self.visible.len() {
            let Some(path) = &self.all[self.visible[index]].path else {
                continue;
            };
            if selected.contains(path) {
                self.selected.insert(index);
            }
            if cursor.as_ref() == Some(path) {
                self.cursor = Some(index);
                self.anchor = Some(index);
            }
        }
    }

    fn selected_paths(&self) -> HashSet<PathBuf> {
        self.selection()
            .filter_map(|row| row.path.clone())
            .collect()
    }

    fn cursor_path(&self) -> Option<PathBuf> {
        self.cursor.and_then(|i| self.row(i)?.path.clone())
    }

    fn rearrange(&mut self, change: impl FnOnce(&mut Self)) {
        let selected = self.selected_paths();
        let cursor = self.cursor_path();
        change(self);
        self.arrange(&selected, cursor);
    }

    pub fn set_sort(&mut self, sort: Sort) {
        self.rearrange(|browser| browser.sort = sort);
    }

    pub fn toggle_hidden(&mut self) {
        self.rearrange(|browser| browser.show_hidden = !browser.show_hidden);
    }

    /// Shows only the rows `keep` accepts.
    pub fn set_filter(&mut self, keep: Option<Keep>) {
        self.rearrange(|browser| browser.filter = keep);
    }

    pub fn len(&self) -> usize {
        self.visible.len()
    }

    pub fn row(&self, index: usize) -> Option<&Row> {
        self.visible.get(index).map(|&i| &self.all[i])
    }

    pub fn is_selected(&self, index: usize) -> bool {
        self.selected.contains(&index)
    }

    pub fn selected_count(&self) -> usize {
        self.selected.len()
    }

    /// The selected rows, top to bottom.
    pub fn selection(&self) -> impl Iterator<Item = &Row> {
        self.selected.iter().filter_map(|&i| self.row(i))
    }

    pub fn cursor(&self) -> Option<usize> {
        self.cursor
    }

    pub fn deselect(&mut self) {
        self.selected.clear();
        self.anchor = None;
        self.cursor = None;
    }

    pub fn select_all(&mut self) {
        self.selected = (0..self.len()).collect();
    }

    /// Selects from the anchor to `index`, and nothing else.
    fn select_range_to(&mut self, index: usize) {
        let anchor = *self.anchor.get_or_insert(index);
        self.selected = (anchor.min(index)..=anchor.max(index)).collect();
        self.cursor = Some(index);
    }

    /// A click on a row, with Ctrl (`toggle`) or Shift (`range`) held or not.
    pub fn click(&mut self, index: usize, toggle: bool, range: bool) {
        if index >= self.len() {
            return;
        }
        if range {
            self.select_range_to(index);
            return;
        }
        if !toggle {
            self.selected.clear();
            self.selected.insert(index);
        } else if !self.selected.remove(&index) {
            self.selected.insert(index);
        }
        self.anchor = Some(index);
        self.cursor = Some(index);
    }

    /// A right click: a row outside the selection replaces it.
    pub fn click_for_menu(&mut self, index: usize) {
        if !self.is_selected(index) {
            self.click(index, false, false);
        }
    }

    fn move_to(&mut self, index: usize, extend: bool) -> Option<usize> {
        if index >= self.len() {
            return None;
        }
        if extend {
            self.select_range_to(index);
        } else {
            self.click(index, false, false);
        }
        self.cursor
    }

    pub fn select_first(&mut self, extend: bool) -> Option<usize> {
        self.move_to(0, extend)
    }

    pub fn select_last(&mut self, extend: bool) -> Option<usize> {
        self.move_to(self.len().checked_sub(1)?, extend)
    }

    /// Moves the selection by `by` rows, stopping at the ends.
    pub fn step(&mut self, by: isize, extend: bool) -> Option<usize> {
        let last = self.len().checked_sub(1)?;
        let next = match self.cursor {
            Some(current) => current.saturating_add_signed(by).min(last),
            None if by > 0 => 0,
            None => last,
        };
        self.move_to(next, extend)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(name: &str, is_dir: bool, size: u64) -> Row {
        Row {
            title: None,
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

    fn selected(browser: &Browser) -> Vec<&str> {
        browser.selection().map(|row| row.name.as_str()).collect()
    }

    #[test]
    fn the_selected_file_stays_selected_when_the_order_changes() {
        let mut browser = browser();
        browser.click(2, false, false);
        browser.toggle_hidden();
        assert_eq!(selected(&browser), ["b.txt"]);
        assert_eq!(browser.len(), 4);
    }

    #[test]
    fn stepping_stops_at_the_ends() {
        let mut browser = browser();
        assert_eq!(browser.step(1, false), Some(0));
        assert_eq!(browser.step(-1, false), Some(0));
        assert_eq!(browser.step(100, false), Some(2));
    }

    #[test]
    fn home_and_end_work_with_nothing_selected() {
        let mut browser = browser();
        assert_eq!(browser.select_last(false), Some(2));
        assert_eq!(browser.select_first(false), Some(0));
    }

    #[test]
    fn shift_takes_a_range_from_where_it_started_and_ctrl_toggles() {
        let mut browser = browser();
        browser.click(1, false, false);
        browser.click(2, false, true);
        assert_eq!(selected(&browser), ["A.txt", "b.txt"]);
        browser.click(0, false, true);
        assert_eq!(selected(&browser), ["zoo", "A.txt"]);
        browser.click(1, true, false);
        assert_eq!(selected(&browser), ["zoo"]);
    }

    #[test]
    fn a_right_click_keeps_a_selection_it_is_inside() {
        let mut browser = browser();
        browser.select_all();
        browser.click_for_menu(1);
        assert_eq!(browser.selected_count(), 3);
        browser.click(0, false, false);
        browser.click_for_menu(1);
        assert_eq!(selected(&browser), ["A.txt"]);
    }

    #[test]
    fn new_files_are_selected_once_the_scan_finds_them() {
        let mut browser = browser();
        browser.select_after_load(vec!["/x/new.txt".into()]);
        let generation = browser.start_loading();
        browser.loaded(
            generation,
            vec![row("new.txt", false, 1), row("old", false, 1)],
        );
        assert_eq!(selected(&browser), ["new.txt"]);
        assert_eq!(browser.cursor(), Some(0));
    }

    #[test]
    fn results_arrive_in_order_and_a_newer_search_takes_over() {
        let mut browser = browser();
        let first = browser.start_results();
        assert!(browser.add_results(first, vec![row("b", false, 1)]));
        browser.click(0, false, false);
        assert!(browser.add_results(first, vec![row("a", false, 1)]));
        assert_eq!(names(&browser), ["a", "b"]);
        assert_eq!(selected(&browser), ["b"]);
        let second = browser.start_results();
        assert!(!browser.add_results(first, vec![row("c", false, 1)]));
        assert!(browser.add_results(second, Vec::new()));
        assert_eq!(browser.len(), 0);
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
