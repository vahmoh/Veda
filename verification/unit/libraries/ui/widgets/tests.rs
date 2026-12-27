// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `ui::widgets`.

use alloc::string::String;
use proto::input::keys;

use super::*;
use crate::ui::tests::{context, frame, press};
use crate::ui::{ANIMATION_FRAMES, Input, UiState};
use crate::{Menu, MenuItem};

const FIELD: Rect = Rect::new(10, 10, 200, 30);

/// A focused text field, and a message box over it if `show_box`: what
/// each answered.
fn field_and_box(ui: &mut Ui, text: &mut String, show_box: bool) -> (crate::TextInputResponse, Option<usize>) {
    let field = ui.text_input(FIELD, "note", text, "");
    let answer = show_box.then(|| ui.message_box("Save changes?", "Unsaved.", &["Save", "Don't Save", "Cancel"]));
    (field, answer.flatten())
}

#[test]
fn a_modal_dialog_has_the_keyboard() {
    let (mut ctx, mut state, mut input) = (context(), UiState::default(), Input::default());
    let mut text = String::from("draft");
    frame(&mut ctx, &mut state, &mut input, |ui| {
        ui.focus_text_input("note");
        ui.set_text_input_selection("note", 5, 5);
        field_and_box(ui, &mut text, false)
    });
    let mut step = |input: &mut Input, show_box: bool| {
        frame(&mut ctx, &mut state, input, |ui| field_and_box(ui, &mut text, show_box))
    };
    // Keys that came as the box appeared were the field's.
    press(&mut input, &[keys::ENTER], "a");
    let (field, answer) = step(&mut input, true);
    assert_eq!(answer, None);
    assert!(field.focused && field.changed && field.submitted);
    // Now the box has the keyboard: Enter is its, and the field, which
    // keeps its focus behind the box, sees neither it nor typed text.
    press(&mut input, &[keys::ENTER], "x");
    let (field, answer) = step(&mut input, true);
    assert_eq!(answer, Some(0));
    assert!(!field.focused && !field.changed && !field.submitted);
    // Esc picks the last button.
    press(&mut input, &[keys::ESC], "");
    assert_eq!(step(&mut input, true).1, Some(2));
    // Keys that come as the box goes are nobody's: the field gets them
    // in the frame after.
    press(&mut input, &[], "b");
    let (field, _) = step(&mut input, false);
    assert!(!field.focused && !field.changed);
    let (field, _) = step(&mut input, false);
    assert!(field.focused && field.changed);
    assert!(input.text.is_empty());
    drop(step);
    assert_eq!(text, "draftab");
}

#[test]
fn lists_given_the_keyboard_and_scroll_areas_go_by_their_keys() {
    let (mut ctx, mut state, mut input) = (context(), UiState::default(), Input::default());
    let mut selected = None;
    let rows = |ui: &mut Ui, selected: &mut Option<usize>| {
        ui.list(Rect::new(0, 0, 200, 100), "rows", 50, 20, selected, |_, _, _, _| {})
    };
    // Without the keyboard, the arrows are not the list's.
    press(&mut input, &[keys::DOWN], "");
    frame(&mut ctx, &mut state, &mut input, |ui| rows(ui, &mut selected));
    assert_eq!(selected, None);
    frame(&mut ctx, &mut state, &mut input, |ui| ui.focus_list("rows"));
    for row in 0..2 {
        press(&mut input, &[keys::DOWN], "");
        let chosen = frame(&mut ctx, &mut state, &mut input, |ui| rows(ui, &mut selected));
        assert_eq!((selected, chosen.clicked), (Some(row), Some(row)));
    }
    // A scroll area goes by its keys as far as its content does.
    let area = |ui: &mut Ui| ui.scroll_area(Rect::new(0, 0, 200, 100), "text", 500, |_, offset| offset);
    for (by, offset) in [(150, 150), (10_000, 400), (-100, 300), (-10_000, 0)] {
        frame(&mut ctx, &mut state, &mut input, |ui| ui.scroll_by("text", by));
        assert_eq!(frame(&mut ctx, &mut state, &mut input, area), offset, "by {by}");
    }
}

#[test]
fn animations_of_widgets_that_moved_away_are_dropped() {
    let (mut ctx, mut state, mut input) = (context(), UiState::default(), Input::default());
    input.pointer = Some((5, 5));
    // A button that moves a pixel every frame (a window being resized)
    // has a new id every frame.
    for x in 0..1000 {
        frame(&mut ctx, &mut state, &mut input, |ui| ui.button(Rect::new(x, 0, 80, 30), "OK"));
    }
    // Values unused for that many frames go every that many frames.
    assert!(state.animations.len() < 2 * ANIMATION_FRAMES as usize, "{}", state.animations.len());
    // One that stays keeps its value however long it rests.
    let mut hover = 0.0;
    for _ in 0..1000 {
        hover = frame(&mut ctx, &mut state, &mut input, |ui| ui.animate(7, 1.0, 8.0));
    }
    assert_eq!(hover, 1.0);
}

#[test]
fn a_tooltip_waits_each_time_the_pointer_comes_back() {
    let (mut ctx, mut state, mut input) = (context(), UiState::default(), Input::default());
    let anchor = Rect::new(10, 10, 40, 30);
    let mut at = |input: &mut Input, now: u64, over: bool| {
        input.now = now;
        frame(&mut ctx, &mut state, input, |ui| {
            if over {
                ui.tooltip(1, anchor, "Tip");
            }
            ui.overlays.len()
        })
    };
    assert_eq!(at(&mut input, 0, true), 0);
    assert_eq!(at(&mut input, 700_000_000, true), 1);
    // The pointer leaves and comes back: the tooltip waits again.
    assert_eq!(at(&mut input, 800_000_000, false), 0);
    assert_eq!(at(&mut input, 2_000_000_000, true), 0);
    assert_eq!(at(&mut input, 2_700_000_000, true), 1);
}

#[test]
fn esc_closes_a_menu_with_the_pointer_on_its_title() {
    let (mut ctx, mut state, mut input) = (context(), UiState::default(), Input::default());
    let menus = [Menu::new("File", alloc::vec![MenuItem::new("Open")])];
    let draw = |ui: &mut Ui| ui.menu_bar(Rect::new(0, 0, 480, 32), &menus);
    // A click on the title opens the menu and leaves the pointer there.
    input.pointer = Some((20, 16));
    (input.pressed[0], input.down[0]) = (true, true);
    frame(&mut ctx, &mut state, &mut input, draw);
    (input.released[0], input.down[0]) = (true, false);
    frame(&mut ctx, &mut state, &mut input, draw);
    assert!(state.open_menu.is_some());
    press(&mut input, &[keys::ESC], "");
    frame(&mut ctx, &mut state, &mut input, draw);
    assert_eq!(state.open_menu, None);
    // A click on the title opens it again.
    (input.pressed[0], input.down[0]) = (true, true);
    frame(&mut ctx, &mut state, &mut input, draw);
    assert!(state.open_menu.is_some());
}

#[test]
fn under_a_modal_dialog_the_menu_bar_is_inert() {
    let (mut ctx, mut state, mut input) = (context(), UiState::default(), Input::default());
    let menus = [Menu::new("File", alloc::vec![MenuItem::new("Open")])];
    let draw = |ui: &mut Ui| {
        ui.menu_bar(Rect::new(0, 0, 480, 32), &menus);
        ui.modal(200, 100, |_, _| ())
    };
    frame(&mut ctx, &mut state, &mut input, draw);
    // F10 opens no menu behind the dialog, nor does a click on a title.
    press(&mut input, &[keys::F10], "");
    frame(&mut ctx, &mut state, &mut input, draw);
    assert_eq!(state.open_menu, None);
    input.pointer = Some((20, 16));
    (input.pressed[0], input.down[0]) = (true, true);
    frame(&mut ctx, &mut state, &mut input, draw);
    assert_eq!(state.open_menu, None);
    // Focus is the dialog's content's alone.
    state.focus = Some(42);
    let (inside, outside) = frame(&mut ctx, &mut state, &mut input, |ui| {
        let outside = ui.focused(42);
        (ui.modal(200, 100, |ui, _| ui.focused(42)), outside)
    });
    assert!(inside && !outside);
}
