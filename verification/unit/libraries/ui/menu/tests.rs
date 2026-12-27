// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `ui::menu`.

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
