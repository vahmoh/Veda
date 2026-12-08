// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Menu bars, dropdown menus and context menus.

use alloc::string::String;
use alloc::vec::Vec;

use gfx::{Align, Color, Rect};
use proto::input::keys;

use crate::theme::Font;
use crate::ui::{KeyPress, Overlay, Ui};

/// One entry of a menu.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MenuItem {
    pub label: String,
    /// Shortcut hint shown on the right (e.g. "Ctrl+S").
    pub shortcut: String,
    pub enabled: bool,
    /// A separator line instead of an item.
    pub separator: bool,
    pub checked: bool,
}

impl MenuItem {
    pub fn new(label: &str) -> MenuItem {
        MenuItem { label: label.into(), shortcut: String::new(), enabled: true, separator: false, checked: false }
    }

    pub fn shortcut(mut self, s: &str) -> MenuItem {
        self.shortcut = s.into();
        self
    }

    pub fn enabled(mut self, e: bool) -> MenuItem {
        self.enabled = e;
        self
    }

    pub fn checked(mut self, c: bool) -> MenuItem {
        self.checked = c;
        self
    }

    pub fn separator() -> MenuItem {
        MenuItem { label: String::new(), shortcut: String::new(), enabled: false, separator: true, checked: false }
    }
}

/// A titled menu in a menu bar.
pub struct Menu {
    pub title: String,
    pub items: Vec<MenuItem>,
}

impl Menu {
    pub fn new(title: &str, items: Vec<MenuItem>) -> Menu {
        Menu { title: title.into(), items }
    }
}

const ITEM_H: i32 = 32;
const SEP_H: i32 = 9;

/// A dropdown's height with all its items.
fn dropdown_height(items: &[MenuItem]) -> i32 {
    8 + items.iter().map(|it| if it.separator { SEP_H } else { ITEM_H }).sum::<i32>()
}

fn dropdown_size(ui: &Ui, items: &[MenuItem]) -> (i32, i32) {
    let size = ui.ctx.theme.font_size;
    let mut w = 180;
    for it in items.iter().filter(|it| !it.separator) {
        let lw =
            ui.measure(&it.label, Font::Regular, size) as i32 + ui.measure(&it.shortcut, Font::Regular, size) as i32;
        w = w.max(lw + 90);
    }
    (w, dropdown_height(items))
}

/// How far a turn of the wheel scrolls a menu taller than its window.
const WHEEL_STEP: i32 = 3 * ITEM_H;

/// Item index at a point inside a dropdown scrolled by `scroll` pixels, if
/// it is an enabled item.
fn item_at(items: &[MenuItem], rect: Rect, scroll: i32, x: i32, y: i32) -> Option<usize> {
    if !rect.contains(x, y) {
        return None;
    }
    let mut cy = rect.y + 4 - scroll;
    for (i, it) in items.iter().enumerate() {
        let h = if it.separator { SEP_H } else { ITEM_H };
        if y >= cy && y < cy + h {
            return (!it.separator && it.enabled).then_some(i);
        }
        cy += h;
    }
    None
}

/// Where item `index` is in a dropdown's content: its top and its height.
fn item_span(items: &[MenuItem], index: usize) -> (i32, i32) {
    let top = 4 + items.iter().take(index).map(|it| if it.separator { SEP_H } else { ITEM_H }).sum::<i32>();
    (top, if items.get(index).is_some_and(|it| it.separator) { SEP_H } else { ITEM_H })
}

/// The scroll of a dropdown `shown` pixels tall, of `content` pixels, that
/// shows item `index` whole, as near to `scroll` as that allows.
fn scroll_to_show(items: &[MenuItem], index: usize, scroll: i32, shown: i32, content: i32) -> i32 {
    let (top, h) = item_span(items, index);
    let scroll = if top - 4 < scroll {
        top - 4
    } else if top + h + 4 > scroll + shown {
        top + h + 4 - shown
    } else {
        scroll
    };
    scroll.clamp(0, (content - shown).max(0))
}

/// The selectable item after `cur` (from the first, with none) whose label
/// begins with `c`, whatever its case and the blanks before it, wrapping
/// around: typing a letter in a menu goes to the next item that begins
/// with it.
fn next_beginning_with(items: &[MenuItem], cur: Option<usize>, c: char) -> Option<usize> {
    let n = items.len();
    let begins = |it: &MenuItem| {
        it.enabled
            && !it.separator
            && it.label.trim_start().chars().next().is_some_and(|first| first.to_lowercase().eq(c.to_lowercase()))
    };
    let first = cur.map_or(0, |c| c + 1);
    (0..n).map(|k| (first + k) % n).find(|&i| begins(&items[i]))
}

/// The next selectable item after (or before) `cur`, wrapping around; with
/// no `cur`, the first (or last) one.
fn step_enabled(items: &[MenuItem], cur: Option<usize>, forward: bool) -> Option<usize> {
    let n = items.len();
    if n == 0 {
        return None;
    }
    let mut i = match (cur, forward) {
        (Some(c), true) => c + 1,
        (Some(c), false) => c + n - 1,
        (None, true) => 0,
        (None, false) => n - 1,
    } % n;
    for _ in 0..n {
        if items[i].enabled && !items[i].separator {
            return Some(i);
        }
        i = if forward { (i + 1) % n } else { (i + n - 1) % n };
    }
    None
}

/// Draws an open dropdown (called from `Ui::finish`), scrolled by `scroll`
/// pixels if it is taller than `rect` (a menu with more items than its
/// window has room for).
pub(crate) fn draw_dropdown(ui: &mut Ui, rect: Rect, items: &[MenuItem], hovered: Option<usize>, scroll: i32) {
    let t = ui.ctx.theme.clone();
    ui.canvas.draw_shadow(rect.translate(0, 6), 8, 16, Color::rgba(0, 0, 0, 130));
    ui.canvas.fill_rounded_rect(rect, 8.0, Color::hex(0x2A2A31));
    ui.canvas.stroke_rounded_rect(rect, 8.0, 1.0, t.border_strong);
    let content = dropdown_height(items);
    let scrolls = content > rect.h;
    if scrolls {
        ui.canvas.save();
        ui.canvas.clip_to(rect.inset(1, 4, 1, 4));
    }
    let mut y = rect.y + 4 - scroll;
    for (i, it) in items.iter().enumerate() {
        let h = if it.separator { SEP_H } else { ITEM_H };
        // Only what shows is drawn: a menu may have thousands of items.
        if y + h <= rect.y || y >= rect.bottom() {
            y += h;
            continue;
        }
        if it.separator {
            ui.canvas.fill_rect(Rect::new(rect.x + 10, y + SEP_H / 2, rect.w - 20, 1), t.border);
            y += SEP_H;
            continue;
        }
        let r = Rect::new(rect.x + 4, y, rect.w - 8 - if scrolls { 6 } else { 0 }, ITEM_H);
        if hovered == Some(i) {
            ui.canvas.fill_rounded_rect(r, 5.0, t.accent);
        }
        let color = if !it.enabled {
            t.text_faint
        } else if hovered == Some(i) {
            t.on_accent
        } else {
            t.text
        };
        if it.checked {
            crate::icons::Icon::Check.draw(&mut ui.canvas, Rect::new(r.x + 6, r.y, 18, r.h), 14.0, color);
        }
        ui.label(Rect::new(r.x + 30, r.y, r.w - 40, r.h), &it.label, Font::Regular, t.font_size, color, Align::Left);
        if !it.shortcut.is_empty() {
            let sc = if hovered == Some(i) { t.on_accent.with_alpha(200) } else { t.text_faint };
            ui.label(Rect::new(r.x, r.y, r.w - 12, r.h), &it.shortcut, Font::Regular, t.small_size, sc, Align::Right);
        }
        y += ITEM_H;
    }
    if scrolls {
        ui.canvas.restore();
        // Where it is in its items.
        let track = Rect::new(rect.right() - 7, rect.y + 6, 4, rect.h - 12);
        let thumb_h = (track.h * rect.h / content).max(24).min(track.h);
        let thumb_y = track.y + (track.h - thumb_h) * scroll / (content - rect.h).max(1);
        ui.canvas.fill_rounded_rect(
            Rect::new(track.x, thumb_y, track.w, thumb_h),
            2.0,
            Color::rgba(255, 255, 255, 110),
        );
    }
}

impl<'a> Ui<'a> {
    /// Schedules drawing a dropdown at `rect`, which also takes the pointer
    /// in the next frame.
    fn show_dropdown(&mut self, rect: Rect, items: &[MenuItem], hovered: Option<usize>, scroll: i32) {
        self.new_overlay_rects.push(rect);
        self.overlays.push(Overlay::Menu { rect, items: items.to_vec(), hovered, scroll });
    }

    /// Handles an open dropdown at `rect` and schedules drawing it unless it
    /// closes; returns the chosen item. Clicking outside or pressing Esc
    /// closes it. A dropdown with more items than `rect` has room for
    /// (`scroll`: how far it is scrolled, for the caller to keep) scrolls
    /// with the wheel, and to the item its keys go to. A release chooses
    /// the item under it only if `armed`: not the release of the press
    /// that opened the menu under the pointer.
    fn run_dropdown(
        &mut self,
        rect: Rect,
        items: &[MenuItem],
        scroll: &mut i32,
        armed: bool,
        close: &mut bool,
    ) -> Option<usize> {
        let input = self.menu_input;
        let p = input.pointer;
        let content = dropdown_height(items);
        let most = (content - rect.h).max(0);
        *scroll = (*scroll).clamp(0, most);
        if most > 0 && input.scroll.1 != 0 && p.is_some_and(|(x, y)| rect.contains(x, y)) {
            *scroll = (*scroll - input.scroll.1 * WHEEL_STEP).clamp(0, most);
        }
        // The keyboard highlight holds until the pointer moves.
        let was = self.state.menu_key.filter(|&(i, at)| at == p && i < items.len()).map(|(i, _)| i);
        let mut key = was;
        let pointed = |scroll: i32| p.and_then(|(x, y)| item_at(items, rect, scroll, x, y));
        let mut chosen = None;
        for k in &input.keys {
            let cur = key.or(pointed(*scroll));
            // About a dropdown's height, for Page Up and Down.
            let page = (rect.h / ITEM_H - 1).max(1);
            match k.code {
                keys::DOWN => key = step_enabled(items, cur, true),
                keys::UP => key = step_enabled(items, cur, false),
                keys::HOME => key = step_enabled(items, None, true),
                keys::END => key = step_enabled(items, None, false),
                keys::PAGEDOWN | keys::PAGEUP if most > 0 => {
                    // As far as a page of items, without wrapping around.
                    let forward = k.code == keys::PAGEDOWN;
                    let mut at = cur;
                    for _ in 0..page {
                        match step_enabled(items, at, forward) {
                            Some(next) if at.is_none_or(|a| (next > a) == forward) => at = Some(next),
                            _ => break,
                        }
                    }
                    key = at;
                }
                keys::ENTER | keys::KPENTER | keys::SPACE => {
                    if let Some(i) = cur.filter(|&i| items[i].enabled && !items[i].separator) {
                        chosen = Some(i);
                        *close = true;
                    }
                }
                keys::ESC => *close = true,
                _ => {}
            }
        }
        // A letter typed goes to the next item that begins with it.
        for c in input.text.chars().filter(|c| !c.is_whitespace() && !c.is_control()) {
            if let Some(i) = next_beginning_with(items, key.or(pointed(*scroll)), c) {
                key = Some(i);
            }
        }
        // The item the keys went to shows, and so does the one a menu
        // opens at (`Ui::highlight_menu_item`).
        if let Some(i) = key
            && (key != was || self.state.menu_reveal)
        {
            *scroll = scroll_to_show(items, i, *scroll, rect.h, content);
        }
        self.state.menu_reveal = false;
        let pointed = pointed(*scroll);
        if input.released[0]
            && armed
            && let Some(i) = pointed
        {
            chosen = Some(i);
            *close = true;
        }
        if input.pressed[0] && !p.is_some_and(|(x, y)| rect.contains(x, y)) {
            *close = true;
        }
        self.state.menu_key = if *close { None } else { key.map(|i| (i, p)) };
        // A menu that closes is not drawn in this frame: the frame may stay
        // on screen (see `Ui::skip_present`).
        if !*close {
            self.show_dropdown(rect, items, key.or(pointed), *scroll);
        }
        chosen
    }

    /// A menu bar. Returns `(menu index, item index)` when an item is chosen.
    /// Under a modal dialog it is inert, as everything outside the dialog is.
    pub fn menu_bar(&mut self, r: Rect, menus: &[Menu]) -> Option<(usize, usize)> {
        let id = self.id("menubar") ^ r.y as u64;
        let t = self.ctx.theme.clone();
        let inert = self.behind_modal();
        let open = match self.state.open_menu {
            Some((mid, i)) if mid == id && !inert => Some(i),
            _ => None,
        };
        let mut x = r.x + 4;
        let mut result = None;
        let mut new_open = open;
        let mut title_rects = Vec::new();
        for (i, m) in menus.iter().enumerate() {
            let w = self.measure(&m.title, Font::Regular, t.font_size) as i32 + 22;
            let tr = Rect::new(x, r.y + 3, w, r.h - 6);
            title_rects.push(tr);
            // Titles react even when an overlay is open (so menus can be swept).
            let over = !inert && self.input.pointer.is_some_and(|(px, py)| tr.contains(px, py));
            if over && self.input.pressed[0] {
                new_open = if open == Some(i) { None } else { Some(i) };
            } else if over && open.is_some() && open != Some(i) {
                new_open = Some(i);
            }
            let active = new_open == Some(i);
            if active || (over && !self.blocked) {
                self.canvas.fill_rounded_rect(tr, t.radius, Color::rgba(255, 255, 255, if active { 26 } else { 14 }));
            }
            self.label(tr, &m.title, Font::Regular, t.font_size, t.text, Align::Center);
            x += w;
        }
        // Keyboard: F10 opens the first menu, Left/Right move between menus;
        // a menu opened this way highlights its first item.
        let n = menus.len();
        let before = new_open;
        let keys: &[KeyPress] = if inert { &[] } else { &self.menu_input.keys };
        for k in keys {
            new_open = match (k.code, new_open) {
                (keys::F10, None) if n > 0 => Some(0),
                (keys::LEFT, Some(i)) => Some((i + n - 1) % n),
                (keys::RIGHT, Some(i)) => Some((i + 1) % n),
                (_, cur) => cur,
            };
        }
        if new_open != before
            && let Some(i) = new_open
        {
            self.state.menu_key = step_enabled(&menus[i].items, None, true).map(|it| (it, self.menu_input.pointer));
        }
        if let Some(i) = new_open {
            let (w, h) = dropdown_size(self, &menus[i].items);
            let tr = title_rects[i];
            let rect = Rect::new(tr.x, tr.bottom() + 4, w, h);
            let mut close = false;
            // Ignore the press that opened the menu.
            let just_opened = open != Some(i);
            if !just_opened {
                // A menu bar's menus are as tall as their items.
                let mut scroll = 0;
                if let Some(item) = self.run_dropdown(rect, &menus[i].items, &mut scroll, true, &mut close) {
                    result = Some((i, item));
                }
                // A press on the title bar row toggles handled above. Esc closes the menu even
                // with the pointer resting on its title, where the click that opened it left it.
                if close
                    && self.input.pressed[0]
                    && self.input.pointer.is_some_and(|(px, py)| title_rects.iter().any(|t| t.contains(px, py)))
                    && result.is_none()
                {
                    close = false;
                    self.show_dropdown(rect, &menus[i].items, None, 0);
                }
            } else {
                let hovered = self.state.menu_key.map(|(item, _)| item);
                self.show_dropdown(rect, &menus[i].items, hovered, 0);
            }
            new_open = if close { None } else { Some(i) };
        }
        self.state.open_menu = new_open.map(|i| (id, i));
        result
    }

    /// Opens a context menu at (x, y) (window coordinates).
    pub fn open_context_menu(&mut self, id_label: &str, x: i32, y: i32) {
        let id = self.id(id_label) ^ 0xc0e7;
        self.state.context_menu = Some((id, x, y));
        self.state.menu_key = None;
        self.state.menu_scroll = 0;
        self.state.menu_reveal = false;
        // The button that opened it, if one is down, was not pressed on an
        // item: its release chooses none, wherever the menu opens.
        self.state.menu_armed = !self.menu_input.down[0];
    }

    /// Highlights item `index` of the context menu just opened
    /// ([`Ui::open_context_menu`]), as its keys would, and has the menu
    /// show it if it has more items than fit: the choice a list of choices
    /// opens at.
    pub fn highlight_menu_item(&mut self, index: usize) {
        self.state.menu_key = Some((index, self.menu_input.pointer));
        self.state.menu_reveal = true;
    }

    /// Shows the context menu `id_label` if open; returns the chosen item.
    /// A menu with more items than the window has room for is as tall as
    /// the window, and scrolls.
    pub fn context_menu(&mut self, id_label: &str, items: &[MenuItem]) -> Option<usize> {
        let id = self.id(id_label) ^ 0xc0e7;
        let (cid, x, y) = self.state.context_menu?;
        if cid != id {
            return None;
        }
        let (w, content) = dropdown_size(self, items);
        let w = w.min((self.width - 8).max(1));
        let h = content.min((self.height - 8).max(ITEM_H + 8));
        let rx = x.min(self.width - w - 4).max(4);
        // Under the point; over it where there is no room under; where it
        // fits, if it does neither way.
        let ry = if y + h <= self.height - 4 {
            y
        } else if y - h >= 4 {
            y - h
        } else {
            (self.height - 4 - h).max(4)
        };
        let rect = Rect::new(rx, ry, w, h);
        let mut close = false;
        let mut scroll = self.state.menu_scroll;
        let armed = self.state.menu_armed;
        let chosen = if self.input.pressed[1] && !rect.contains(x, y) {
            None
        } else {
            self.run_dropdown(rect, items, &mut scroll, armed, &mut close)
        };
        self.state.menu_scroll = scroll;
        // Once no button is held, a press and its release are the menu's.
        if !self.menu_input.down[0] {
            self.state.menu_armed = true;
        }
        if close {
            self.state.context_menu = None;
        }
        chosen
    }
}

#[cfg(test)]
mod tests {
    use alloc::vec::Vec;

    use super::*;

    fn items(labels: &[&str]) -> Vec<MenuItem> {
        labels.iter().map(|l| if l.is_empty() { MenuItem::separator() } else { MenuItem::new(l) }).collect()
    }

    #[test]
    fn a_scrolled_dropdown_points_at_the_item_under_the_pointer() {
        let menu = items(&["a", "b", "", "c", "d"]);
        let rect = Rect::new(10, 20, 200, 2 * ITEM_H + 8);
        assert_eq!(item_at(&menu, rect, 0, 15, 20 + 4), Some(0));
        assert_eq!(item_at(&menu, rect, 0, 15, 20 + 4 + ITEM_H), Some(1));
        // Scrolled past the first two items and the separator.
        let scroll = 2 * ITEM_H + SEP_H;
        assert_eq!(item_at(&menu, rect, scroll, 15, 20 + 4), Some(3));
        assert_eq!(item_at(&menu, rect, scroll, 15, 20 + 4 + ITEM_H), Some(4));
        // A separator is no item, nor is anything outside the dropdown.
        assert_eq!(item_at(&menu, rect, 2 * ITEM_H, 15, 20 + 4), None);
        assert_eq!(item_at(&menu, rect, 0, 15, 19), None);
        assert_eq!(item_at(&menu, rect, 0, 15, rect.bottom()), None);
    }

    #[test]
    fn a_dropdown_scrolls_to_show_an_item() {
        let labels: Vec<&str> = core::iter::repeat_n("item", 50).collect();
        let menu = items(&labels);
        let content = dropdown_height(&menu);
        assert_eq!(content, 8 + 50 * ITEM_H);
        let shown = 10 * ITEM_H + 8;
        // One that shows already leaves the scroll as it is.
        assert_eq!(scroll_to_show(&menu, 3, 0, shown, content), 0);
        assert_eq!(scroll_to_show(&menu, 9, 0, shown, content), 0);
        // One below comes to the foot, one above to the top.
        assert_eq!(scroll_to_show(&menu, 10, 0, shown, content), ITEM_H);
        assert_eq!(scroll_to_show(&menu, 49, 0, shown, content), content - shown);
        assert_eq!(scroll_to_show(&menu, 5, 20 * ITEM_H, shown, content), 5 * ITEM_H);
        assert_eq!(scroll_to_show(&menu, 0, 20 * ITEM_H, shown, content), 0);
        // A menu that fits never scrolls.
        assert_eq!(scroll_to_show(&menu[..5], 4, 0, shown, dropdown_height(&menu[..5])), 0);
    }

    #[test]
    fn typing_a_letter_goes_to_the_next_item_that_begins_with_it() {
        let mut menu = items(&["Austria", "Belgium", "", "    brazil", "Bulgaria", "Canada"]);
        menu[4].enabled = false;
        assert_eq!(next_beginning_with(&menu, None, 'b'), Some(1));
        assert_eq!(next_beginning_with(&menu, Some(1), 'B'), Some(3), "blanks before a label do not count");
        assert_eq!(next_beginning_with(&menu, Some(3), 'b'), Some(1), "it wraps, past the one that is disabled");
        assert_eq!(next_beginning_with(&menu, Some(0), 'a'), Some(0), "the only one stays");
        assert_eq!(next_beginning_with(&menu, None, 'z'), None);
        assert_eq!(next_beginning_with(&[], None, 'a'), None);
    }
}
