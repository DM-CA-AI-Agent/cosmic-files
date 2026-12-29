// SPDX-License-Identifier: GPL-3.0-only

//! The tabs of a window. The one on screen is kept by its owner, so that the rest
//! of the window has no need to know about tabs; the others wait here.

pub struct Tabs<T> {
    /// The tabs not on screen, in order.
    others: Vec<T>,
    /// Where the one on screen comes among all of them.
    active: usize,
}

impl<T> Default for Tabs<T> {
    fn default() -> Self {
        Self {
            others: Vec::new(),
            active: 0,
        }
    }
}

impl<T> Tabs<T> {
    pub fn count(&self) -> usize {
        self.others.len() + 1
    }

    pub fn active(&self) -> usize {
        self.active
    }

    /// Every tab in order, with `current` in its place.
    pub fn all<'a>(&'a self, current: &'a T) -> impl Iterator<Item = &'a T> {
        let (before, after) = self.others.split_at(self.active);
        before.iter().chain(std::iter::once(current)).chain(after)
    }

    /// Shows `new` in a tab after the current one.
    pub fn open(&mut self, current: &mut T, new: T) {
        let old = std::mem::replace(current, new);
        self.others.insert(self.active, old);
        self.active += 1;
    }

    /// Shows the tab at `to`. False if that is no change.
    pub fn switch(&mut self, current: &mut T, to: usize) -> bool {
        if to == self.active || to >= self.count() {
            return false;
        }
        // With the current tab left out, the others keep their order and `to`
        // counts it as present.
        let index = if to > self.active { to - 1 } else { to };
        let new = self.others.remove(index);
        let old = std::mem::replace(current, new);
        let place = if to > self.active {
            self.active
        } else {
            self.active - 1
        };
        self.others.insert(place, old);
        self.active = to;
        true
    }

    /// Closes the tab at `at`. False if it is the only one, or there is none there.
    pub fn close(&mut self, current: &mut T, at: usize) -> bool {
        if self.others.is_empty() || at >= self.count() {
            return false;
        }
        if at == self.active {
            // The tab after it takes over, or the one before the last.
            let next = self.active.min(self.others.len() - 1);
            *current = self.others.remove(next);
            self.active = next;
        } else if at < self.active {
            self.others.remove(at);
            self.active -= 1;
        } else {
            self.others.remove(at - 1);
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all(tabs: &Tabs<char>, current: char) -> String {
        tabs.all(&current).collect()
    }

    #[test]
    fn tabs_keep_their_order() {
        let (mut tabs, mut current) = (Tabs::default(), 'a');
        for new in ['b', 'c', 'd'] {
            tabs.open(&mut current, new);
        }
        assert_eq!(all(&tabs, current), "abcd");
        for to in [0, 2, 1, 3, 0] {
            assert!(tabs.switch(&mut current, to));
            assert_eq!(all(&tabs, current), "abcd");
            assert_eq!(current, ['a', 'b', 'c', 'd'][to]);
        }
        assert!(!tabs.switch(&mut current, 0));
        assert!(!tabs.switch(&mut current, 4));

        // A new tab goes after the current one.
        tabs.open(&mut current, 'x');
        assert_eq!(all(&tabs, current), "axbcd");
    }

    #[test]
    fn closing_shows_a_neighbour_and_keeps_the_last_tab() {
        let (mut tabs, mut current) = (Tabs::default(), 'a');
        for new in ['b', 'c', 'd'] {
            tabs.open(&mut current, new);
        }
        tabs.switch(&mut current, 1);
        assert!(tabs.close(&mut current, 1));
        assert_eq!((all(&tabs, current).as_str(), current), ("acd", 'c'));
        assert!(tabs.close(&mut current, 0));
        assert_eq!((all(&tabs, current).as_str(), current), ("cd", 'c'));
        assert!(tabs.close(&mut current, 1));
        assert_eq!((all(&tabs, current).as_str(), current), ("c", 'c'));
        assert!(!tabs.close(&mut current, 0));

        tabs.open(&mut current, 'e');
        assert!(tabs.close(&mut current, 1));
        assert_eq!((all(&tabs, current).as_str(), current), ("c", 'c'));
    }
}
