// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `paint::settings`.

use super::*;

#[test]
fn settings_round_trip() {
    let mut s =
        Settings { tool: Tool::Eraser, primary: Color::hex(0x123456), shape: Kind::Star, ..Settings::default() };
    s.brush.size = 42.0;
    s.oil = true;
    s.reach = Reach::Global;
    s.font = FontChoice::Mono;
    s.add_custom(Color::hex(0xFF0000));
    s.add_custom(Color::rgba(0, 255, 0, 128));
    s.add_custom(Color::hex(0xFF0000));
    let back = Settings::from_text(&s.to_text());
    assert_eq!(back.to_text(), s.to_text());
    assert_eq!((back.tool, back.oil), (Tool::Eraser, true));
    assert_eq!(back.custom[0], Some(Color::hex(0xFF0000)), "the latest first, once");
    assert_eq!(back.custom[1], Some(Color::rgba(0, 255, 0, 128)));
    assert_eq!(back.custom[2], None);
    // A damaged file loses only what it damaged.
    let d = Settings::from_text("tool hammer\nbrush 12 x\nprimary #00FF00\npencil 900\n");
    assert_eq!(
        (d.tool, d.brush, d.primary, d.pencil),
        (Tool::Brush, Settings::default().brush, Color::hex(0x00FF00), 32.0)
    );
}

#[test]
fn sizes_step_with_the_tool() {
    let mut s = Settings { tool: Tool::Brush, ..Settings::default() };
    s.set_size(100.0);
    s.step_size(true);
    assert_eq!(s.brush.size, 115.0);
    s.step_size(false);
    s.step_size(false);
    assert!(s.brush.size < 100.0);
    s.tool = Tool::Pencil;
    s.set_size(100.0);
    assert_eq!(s.pencil, 32.0);
    s.tool = Tool::Fill;
    assert_eq!(s.size(), None);
    assert_eq!(Tool::named("Paint bucket"), Some(Tool::Fill));
    assert_eq!(Tool::named("eye-dropper"), Some(Tool::Picker));
    let style = s.stroke(Tool::Brush, Color::WHITE).unwrap();
    assert_eq!((style.tip, style.size), (Tip::Brush, 83.0));
    // The oil brush is the brush, with bristles.
    assert!(s.take("Oil brush"));
    assert_eq!((s.tool, s.tool_name()), (Tool::Brush, "Oil brush"));
    assert_eq!(s.stroke(Tool::Brush, Color::WHITE).unwrap().tip, Tip::Oil);
    assert!(!s.take("hammer"));
    assert!(s.take("brush"));
    assert_eq!((s.oil, s.tool_name()), (false, "Brush"));
}
