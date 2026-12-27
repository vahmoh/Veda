// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `apps_common::icons`.

use super::*;

#[test]
fn icons_by_type() {
    assert_eq!(kind_icon("Pictures", true, false), Icon::Folder);
    assert_eq!(kind_icon("cat.PNG", false, false), Icon::Image);
    assert_eq!(kind_icon("song.mp3", false, false), Icon::Music);
    assert_eq!(kind_icon("notes.txt", false, false), Icon::Document);
    assert_eq!(kind_icon("tool", false, true), Icon::Cube);
    assert_eq!(kind_icon("font.ttf", false, false), Icon::Edit);
    assert_eq!(kind_icon("data.bin", false, false), Icon::File);
    assert_eq!(kind_color("x", true, false), FOLDER);
}
