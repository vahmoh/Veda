// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `paint::document`.

use super::*;
use crate::shapes::{Kind, Paint};

const WHITE: u32 = 0xFFFF_FFFF;
const RED: u32 = 0xFFFF_0000;

fn doc() -> Document {
    Document::new(100, 80, Color::WHITE, 64 << 20)
}

#[test]
fn every_picture_is_another() {
    let (a, b) = (doc(), doc());
    let opened = Document::from_picture(Bitmap::new(4, 4), Some("/home/user/a.png".into()), Format::Png, 1 << 20);
    assert!(a.id() != b.id() && opened.id() != a.id() && opened.id() != b.id());
}

fn brush() -> brush::Style {
    brush::Style { tip: Tip::Brush, size: 6.0, hardness: 1.0, opacity: 255, color: Color::hex(0xFF0000) }
}

fn rect_shape(a: (f32, f32), b: (f32, f32)) -> Shape {
    Shape {
        kind: Kind::Rectangle,
        a,
        b,
        paint: Paint::Fill,
        width: 2.0,
        outline: Color::hex(0xFF0000),
        fill: Color::BLACK,
    }
}

#[test]
fn strokes_are_steps() {
    let mut d = doc();
    assert!(!d.is_modified());
    d.stroke_begin(brush(), 10.0, 40.0);
    d.stroke_to(90.0, 40.0);
    assert!(d.is_modified());
    d.stroke_end();
    assert_eq!(d.picture().get(50, 40), RED);
    assert_eq!(d.history().undo_name(), Some("Brush stroke"));
    assert_eq!(d.undo().as_deref(), Some("Brush stroke"));
    assert_eq!(d.picture().get(50, 40), WHITE);
    assert!(!d.is_modified());
    assert_eq!(d.redo().as_deref(), Some("Brush stroke"));
    assert_eq!(d.picture().get(50, 40), RED);
    // Shift and a click: a line from where the stroke ended.
    assert!(d.line_from_last(brush(), 90.0, 70.0));
    assert_eq!(d.picture().get(90, 60), RED);
    // A path given point by point is straight between them: through its corner.
    d.stroke_path(brush(), &[(10.0, 70.0), (30.0, 10.0), (50.0, 70.0)]);
    assert_eq!(d.picture().get(30, 11), RED);
}

#[test]
fn strokes_painted_together_are_one_step() {
    let mut d = doc();
    let blue = brush::Style { color: Color::hex(0x0000FF), ..brush() };
    let half = brush::Style { opacity: 128, ..blue };
    d.paint_strokes(&[
        (brush(), alloc::vec![(10.0, 40.0), (90.0, 40.0)]),
        (blue, alloc::vec![(30.0, 10.0), (30.0, 70.0)]),
        (half, alloc::vec![(70.0, 10.0), (70.0, 70.0)]),
    ]);
    // Each lies over those before it, not over the picture they were painted on.
    assert_eq!(d.picture().get(50, 40), RED);
    assert_eq!(d.picture().get(30, 40), 0xFF00_00FF);
    let glaze = d.picture().get(70, 40);
    assert!(((glaze >> 16) & 0xFF).abs_diff(127) <= 1 && (glaze & 0xFF).abs_diff(128) <= 1, "{glaze:08x}");
    assert_eq!(d.undo().as_deref(), Some("Painting"));
    assert!(d.picture().pixels.iter().all(|&px| px == WHITE));
    assert_eq!(d.redo().as_deref(), Some("Painting"));
    assert_eq!(d.picture().get(70, 40), glaze);
    // Strokes off the picture change nothing, and are no step.
    d.paint_strokes(&[(brush(), alloc::vec![(-90.0, -90.0)])]);
    assert_eq!(d.history().names().count(), 1);
}

#[test]
fn a_shape_moves_until_it_is_placed() {
    let mut d = doc();
    d.set_shape(rect_shape((10.0, 10.0), (30.0, 30.0)));
    assert_eq!(d.picture().get(20, 20), RED);
    d.set_shape(rect_shape((50.0, 10.0), (70.0, 30.0)));
    assert_eq!(d.picture().get(20, 20), WHITE, "drawn again where it moved");
    assert_eq!(d.picture().get(60, 20), RED);
    assert!(d.shape().is_some());
    d.commit();
    assert!(d.shape().is_none());
    assert_eq!(d.history().names().count(), 1);
    // Esc takes a shape not yet placed away.
    d.set_shape(rect_shape((10.0, 50.0), (20.0, 60.0)));
    assert!(d.cancel());
    assert_eq!(d.picture().get(15, 55), WHITE);
    assert_eq!(d.history().names().count(), 1);
}

#[test]
fn a_selection_lifts_moves_and_lands() {
    let mut d = doc();
    d.draw_shape(rect_shape((10.0, 10.0), (20.0, 20.0)));
    d.select(Rect::new(5, 5, 20, 20));
    assert!(d.lift());
    d.move_float(Rect::new(55, 45, 20, 20));
    assert_eq!(d.picture().get(15, 15), 0, "where it was is transparent");
    assert_eq!(d.picture().get(65, 55), RED);
    d.move_float(Rect::new(10, 8, 20, 20));
    assert_eq!(d.picture().get(15, 13), RED, "moved over where it came from");
    assert_eq!(d.picture().get(65, 55), WHITE, "and gone from where it was");
    d.deselect();
    assert_eq!(d.selection(), None);
    d.undo();
    assert_eq!(d.picture().get(15, 15), RED, "the whole move is one step");
    assert_eq!(d.picture().get(15, 9), WHITE);
    // Esc puts a lifted piece back.
    d.select(Rect::new(5, 5, 20, 20));
    d.lift();
    d.move_float(Rect::new(60, 40, 20, 20));
    d.cancel();
    assert_eq!(d.picture().get(15, 15), RED);
    assert_eq!(d.selection(), Some(Rect::new(5, 5, 20, 20)));
}

#[test]
fn copy_paste_delete_and_crop() {
    let mut d = doc();
    d.draw_shape(rect_shape((0.0, 0.0), (10.0, 10.0)));
    d.select(Rect::new(0, 0, 10, 10));
    let piece = d.copy().unwrap();
    assert_eq!((piece.width, piece.height, piece.get(5, 5)), (10, 10, RED));
    d.paste(piece, (50, 50));
    assert_eq!(d.picture().get(55, 55), RED);
    d.deselect();
    d.select(Rect::new(0, 0, 10, 10));
    assert!(d.delete_selection());
    assert_eq!(d.picture().get(5, 5), 0);
    d.select(Rect::new(40, 40, 30, 20));
    assert!(d.crop_to_selection());
    assert_eq!((d.width(), d.height()), (30, 20));
    assert_eq!(d.picture().get(15, 15), RED);
    d.undo();
    assert_eq!((d.width(), d.height()), (100, 80));
}

#[test]
fn turns_flips_and_effects_on_the_picture_or_the_selection() {
    let mut d = doc();
    d.draw_shape(rect_shape((0.0, 0.0), (10.0, 10.0)));
    d.rotate(1);
    assert_eq!((d.width(), d.height()), (80, 100));
    assert_eq!(d.picture().get(75, 5), RED);
    d.rotate(-1);
    d.flip(true);
    assert_eq!(d.picture().get(95, 5), RED);
    d.undo();
    assert_eq!(d.picture().get(5, 5), RED);
    // A selection turns in place.
    d.select(Rect::new(0, 0, 20, 10));
    d.rotate(1);
    assert_eq!(d.floating().map(|f| f.rect), Some(Rect::new(5, -5, 10, 20)));
    d.deselect();
    d.effect(Effect::Invert);
    assert_eq!(d.picture().get(50, 50), 0xFF00_0000, "white inverted is black");
    d.select(Rect::new(0, 0, 10, 10));
    d.clear(Color::hex(0x00FF00));
    assert_eq!(d.picture().get(5, 5), 0xFF00_FF00);
    assert_eq!(d.picture().get(50, 50), 0xFF00_0000);
}

#[test]
fn resize_canvas_and_fill() {
    let mut d = doc();
    d.resize(50, 40, Resample::Smooth);
    assert_eq!((d.width(), d.height()), (50, 40));
    d.canvas_size(60, 40, Anchor::Left, Color::hex(0x0000FF));
    assert_eq!(d.picture().get(55, 20), 0xFF00_00FF);
    assert!(d.fill(10, 10, Color::hex(0xFF0000), 255, 0, Reach::Contiguous, false));
    assert_eq!(d.picture().get(49, 39), RED);
    assert_eq!(d.picture().get(55, 20), 0xFF00_00FF);
    assert_eq!(d.color_at(55, 20), Some(Color::hex(0x0000FF)));
    assert_eq!(d.color_at(60, 20), None);
    assert!(d.take_changed().is_some());
    assert!(d.take_changed().is_none());
}

#[test]
fn text_is_typed_into_the_picture() {
    const INTER: &[u8] = include_bytes!("../../../../../implementation/ports/fonts/Inter-Regular.otf");
    let mut ctx = Text::new();
    ctx.add_font(INTER);
    let mut d = doc();
    let mut t = TextBox::new((10, 10), 80, 20.0, 0, Color::BLACK);
    t.insert("Hi");
    d.set_text(t.clone(), &mut ctx);
    let inked = |d: &Document| d.picture().pixels.iter().filter(|&&p| p != WHITE).count();
    let some = inked(&d);
    assert!(some > 20);
    t.insert(" there");
    d.set_text(t, &mut ctx);
    assert!(inked(&d) > some);
    d.commit();
    assert_eq!(d.history().undo_name(), Some("Text"));
    // An empty box leaves nothing.
    let empty = TextBox::new((10, 40), 80, 20.0, 0, Color::BLACK);
    d.set_text(empty, &mut ctx);
    d.commit();
    assert_eq!(d.history().names().count(), 1);
}
