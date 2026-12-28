// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `ui::text_input`.

use super::*;
use crate::fonts::SharedText;
use crate::ui::tests::{context, frame};
use crate::ui::{Input, UiState};

const INTER: &[u8] = include_bytes!("../../../../../implementation/ports/fonts/Inter-Regular.otf");

#[test]
fn carets_move_over_whole_characters_and_words() {
    // e + combining acute: one character to the caret and to Backspace.
    let s = "ce\u{301}\u{a0}d";
    assert_eq!(next_boundary(s, 1), 4);
    assert_eq!(prev_boundary(s, 4), 1);
    assert_eq!(next_boundary(s, s.len()), s.len());
    assert_eq!(prev_boundary(s, 0), 0);
    // A no-break space separates words like any white space.
    assert_eq!(word_right(s, 0), 4);
    assert_eq!(word_left(s, s.len()), s.len() - 1);
}

#[test]
fn text_made_shorter_from_outside_shows_from_its_start() {
    let (mut ctx, mut state, mut input) = (context(), UiState::default(), Input::default());
    ctx.text = SharedText::new(gfx::Text::new());
    ctx.text.add_font(INTER);
    let field = Rect::new(10, 10, 200, 30);
    // Typed past the box's end, the caret there: its text scrolls.
    let mut value = String::from("https://example.com/a/path/longer/than/the/box/is/wide");
    let id = frame(&mut ctx, &mut state, &mut input, |ui| {
        ui.set_text_input_selection("address", value.len(), value.len());
        ui.text_input(field, "address", &mut value, "");
        ui.id("address") ^ 0x7e47
    });
    assert!(state.edits[&id].scroll > 0.0);
    // Text that fits, put there by the program, caret and all: none of
    // it is scrolled out of sight.
    let mut value = String::from("example.com/b");
    frame(&mut ctx, &mut state, &mut input, |ui| ui.text_input(field, "address", &mut value, ""));
    assert_eq!(state.edits[&id].scroll, 0.0);
}

#[test]
fn a_text_input_lets_go_of_the_keyboard_it_has() {
    let (mut ctx, mut state, mut input) = (context(), UiState::default(), Input::default());
    let (first, second) = (Rect::new(10, 10, 200, 30), Rect::new(10, 50, 200, 30));
    let (mut a, mut b) = (String::new(), String::new());
    // Another's keyboard stays where it is.
    let focused = frame(&mut ctx, &mut state, &mut input, |ui| {
        ui.focus_text_input("b");
        ui.blur_text_input("a");
        ui.text_input(first, "a", &mut a, "");
        ui.text_input(second, "b", &mut b, "").focused
    });
    assert!(focused);
    let focused = frame(&mut ctx, &mut state, &mut input, |ui| {
        ui.blur_text_input("b");
        ui.text_input(second, "b", &mut b, "").focused
    });
    assert!(!focused);
}
