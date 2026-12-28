// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `ui::icons`.

extern crate std;

use super::*;
use gfx::Bitmap;

#[test]
fn arcs_are_not_joined_to_what_comes_before() {
    // The power symbol at 96 pixels, 4 to a unit of its grid: its stem
    // and its arc are drawn, and nothing between the stem's foot and
    // where the arc starts.
    let mut b = Bitmap::new(96, 96);
    Icon::Power.draw(&mut Canvas::for_bitmap(&mut b), Rect::new(0, 0, 96, 96), 96.0, Color::WHITE);
    let alpha = |x: i32, y: i32| b.get(x, y) >> 24;
    assert_eq!(alpha(48, 24), 255, "the stem");
    assert_eq!(alpha(18, 52), 255, "the arc's left");
    assert_eq!(alpha(56, 35), 0, "between them");
}

#[test]
fn every_icon_draws_on_its_grid() {
    // At 48 pixels in the middle of 64: something is drawn, nothing beyond the grid's square
    // but the half stroke and anti-aliasing at its edge.
    for icon in Icon::ALL {
        let mut b = Bitmap::new(64, 64);
        icon.draw(&mut Canvas::for_bitmap(&mut b), Rect::new(8, 8, 48, 48), 48.0, Color::WHITE);
        let drawn: std::vec::Vec<(i32, i32)> =
            (0..64).flat_map(|y| (0..64).map(move |x| (x, y))).filter(|&(x, y)| b.get(x, y) != 0).collect();
        assert!(drawn.len() > 40, "{icon:?} draws {} pixels", drawn.len());
        assert!(drawn.iter().all(|&(x, y)| (6..58).contains(&x) && (6..58).contains(&y)), "{icon:?} leaves its grid");
    }
    assert_eq!(Icon::by_name("calculator"), Some(Icon::Calculator));
    assert_eq!(Icon::by_name("paint"), Some(Icon::Brush));
}

/// Every icon at 16, 24 and 48 pixels, white on the theme's background, for a person to look
/// at: `cargo test -p ui icon_gallery -- --ignored` writes `target/visual/ui-icons.png`
/// (from the workspace's root).
#[test]
#[ignore]
fn icon_gallery() {
    const COLUMNS: i32 = 8;
    const CELL: (i32, i32) = (128, 64);
    let rows = (Icon::ALL.len() as i32 + COLUMNS - 1) / COLUMNS;
    let mut sheet = Bitmap::filled(COLUMNS * CELL.0, rows * CELL.1, crate::Theme::dark().bg.premul());
    let mut c = Canvas::for_bitmap(&mut sheet);
    for (i, icon) in Icon::ALL.iter().enumerate() {
        let (x, y) = ((i as i32 % COLUMNS) * CELL.0, (i as i32 / COLUMNS) * CELL.1);
        icon.draw(&mut c, Rect::new(x + 8, y + 24, 16, 16), 16.0, Color::WHITE);
        icon.draw(&mut c, Rect::new(x + 32, y + 20, 24, 24), 24.0, Color::WHITE);
        icon.draw(&mut c, Rect::new(x + 68, y + 8, 48, 48), 48.0, Color::WHITE);
    }
    drop(c);
    let image = image::Image::from_pixels(sheet.width as u32, sheet.height as u32, sheet.pixels).unwrap();
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../target/visual");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("ui-icons.png"), image::encode_png(&image).unwrap()).unwrap();
}
