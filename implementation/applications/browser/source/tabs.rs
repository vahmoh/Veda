// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The tabs: their order, the one shown, which shows when it closes, and
//! how wide the strip draws each.

use alloc::vec::Vec;

/// Tabs of `T`, one of them shown while there are any.
#[derive(Debug, Clone)]
pub struct Tabs<T> {
    tabs: Vec<T>,
    shown: usize,
    /// How many tabs right after the shown one were opened from its page
    /// while it stayed shown: the next one goes after them, so that they
    /// stand in the order they were opened in.
    opened: usize,
}

impl<T> Default for Tabs<T> {
    fn default() -> Self {
        Tabs { tabs: Vec::new(), shown: 0, opened: 0 }
    }
}

impl<T> Tabs<T> {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn len(&self) -> usize {
        self.tabs.len()
    }

    pub fn is_empty(&self) -> bool {
        self.tabs.is_empty()
    }

    /// Which tab is shown (0 when there is none).
    pub fn shown(&self) -> usize {
        self.shown
    }

    pub fn current(&self) -> Option<&T> {
        self.tabs.get(self.shown)
    }

    pub fn current_mut(&mut self) -> Option<&mut T> {
        self.tabs.get_mut(self.shown)
    }

    pub fn get(&self, i: usize) -> Option<&T> {
        self.tabs.get(i)
    }

    pub fn get_mut(&mut self, i: usize) -> Option<&mut T> {
        self.tabs.get_mut(i)
    }

    pub fn iter(&self) -> impl Iterator<Item = &T> {
        self.tabs.iter()
    }

    pub fn iter_mut(&mut self) -> impl Iterator<Item = &mut T> {
        self.tabs.iter_mut()
    }

    /// The first tab `f` accepts.
    pub fn position(&self, f: impl Fn(&T) -> bool) -> Option<usize> {
        self.tabs.iter().position(f)
    }

    /// Adds `tab`: next to the shown one (a page opened from it; after
    /// those opened from it before, if it stays shown), or at the end; it
    /// is shown if `show`, or if it is the only one. Returns where it is.
    pub fn open(&mut self, tab: T, next_to_shown: bool, show: bool) -> usize {
        let show = show || self.tabs.is_empty();
        let at = match (next_to_shown && !self.tabs.is_empty(), show) {
            (true, true) => self.shown + 1,
            (true, false) => (self.shown + 1 + self.opened).min(self.tabs.len()),
            (false, _) => self.tabs.len(),
        };
        self.tabs.insert(at, tab);
        if show {
            self.shown = at;
            self.opened = 0;
        } else if next_to_shown {
            self.opened += 1;
        }
        at
    }

    /// Closes tab `i`. If it was shown, the one after it is (at the end,
    /// the one before).
    pub fn close(&mut self, i: usize) -> Option<T> {
        if i >= self.tabs.len() {
            return None;
        }
        let tab = self.tabs.remove(i);
        if i == self.shown {
            self.opened = 0;
        } else if i > self.shown && i <= self.shown + self.opened {
            self.opened -= 1;
        }
        if i < self.shown || (i == self.shown && self.shown == self.tabs.len() && self.shown > 0) {
            self.shown -= 1;
        }
        Some(tab)
    }

    /// Shows tab `i`; `false` if there is no such tab.
    pub fn show(&mut self, i: usize) -> bool {
        let ok = i < self.tabs.len();
        if ok {
            if i != self.shown {
                self.opened = 0;
            }
            self.shown = i;
        }
        ok
    }

    /// Shows the next tab (the first after the last), or the one before.
    pub fn cycle(&mut self, forward: bool) {
        let n = self.tabs.len();
        if n > 1 {
            self.shown = if forward { (self.shown + 1) % n } else { (self.shown + n - 1) % n };
            self.opened = 0;
        }
    }

    /// Moves tab `from` to `to`, the shown one staying shown.
    pub fn move_tab(&mut self, from: usize, to: usize) {
        let n = self.tabs.len();
        if from >= n || to >= n || from == to {
            return;
        }
        let tab = self.tabs.remove(from);
        self.tabs.insert(to, tab);
        self.opened = 0;
        self.shown = if self.shown == from {
            to
        } else if from < self.shown && self.shown <= to {
            self.shown - 1
        } else if to <= self.shown && self.shown < from {
            self.shown + 1
        } else {
            self.shown
        };
    }
}

/// How wide each of `n` tabs is drawn in a strip `width` wide: `widest` at
/// most, narrower as more come, but `narrowest` at least (the strip then
/// scrolls).
pub fn tab_width(n: usize, width: i32, narrowest: i32, widest: i32) -> i32 {
    if n == 0 {
        return widest;
    }
    (width / n as i32).clamp(narrowest, widest)
}

#[cfg(test)]
#[path = "../../../../verification/unit/applications/browser/tabs/tests.rs"]
mod tests;
