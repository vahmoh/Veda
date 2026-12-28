// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `ui::fonts`.

use super::*;

const INTER: &[u8] = include_bytes!("../../../../../implementation/ports/fonts/Inter-Regular.otf");

#[test]
fn clones_share_fonts_and_glyphs() {
    let a = SharedText::new(Text::new());
    let b = a.clone();
    assert!(a.same(&b) && !a.same(&SharedText::new(Text::new())));
    assert_eq!(a.add_font(INTER), Some(0));
    assert_eq!(b.font_count(), 1);
    assert!(b.measure(0, 14.0, "Shared") > 0.0);
    assert_eq!(roles(&[Some(2), None, Some(1)]), [2, 0, 1, 0]);
}
