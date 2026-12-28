// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `compositor::window`.

use super::*;

fn window(kind: WindowKind) -> Window<()> {
    let mut w = Window::new(1, 1, kind, Rect::new(100, 100, 400, 300));
    w.resizable = true;
    w
}

#[test]
fn decorated_windows_have_a_title_bar_and_handles() {
    let w = window(WindowKind::Normal);
    assert_eq!(w.frame(), Rect::new(100, 64, 400, 336));
    assert_eq!(w.hit(200, 80), Some(Part::Title));
    assert_eq!(w.hit(495, 80), Some(Part::Close));
    assert_eq!(w.hit(200, 200), Some(Part::Client));
    assert_eq!(w.hit(98, 200), Some(Part::Edge(-1, 0)));
    assert_eq!(w.hit(510, 200), None);
    let b = window(WindowKind::Borderless);
    assert_eq!(b.hit(200, 80), None);
    assert_eq!(b.hit(200, 100), Some(Part::Client));
}

#[test]
fn hidden_windows_are_not_interactive() {
    let mut w = window(WindowKind::Popup);
    assert!(w.visible() && w.interactive());
    w.dismissed = true;
    assert!(!w.visible() && !w.interactive());
    let mut w = window(WindowKind::Normal);
    w.headless = true;
    assert!(!w.visible() && !w.interactive() && w.opaque_rect().is_empty());
    let mut w = window(WindowKind::Normal);
    w.state = WindowState::Minimized;
    w.anim = Some(Anim { kind: AnimKind::Minimize, start: 0, duration: 10 });
    assert!(w.visible() && !w.interactive());
}

#[test]
fn only_settled_opaque_windows_hide_what_is_below() {
    let mut w = window(WindowKind::Normal);
    assert!(w.opaque_rect().is_empty());
    w.surface.attach(crate::buffers::Buffers {
        layout: crate::buffers::Layout::new(400, 300, 400, 2, (1920, 1080), usize::MAX).unwrap(),
        memory: (),
    });
    w.surface.present(0, &[]).unwrap();
    assert_eq!(w.opaque_rect(), Rect::new(100, 100, 400, 300 - CORNER_RADIUS));
    w.anim = Some(Anim { kind: AnimKind::Open, start: 0, duration: 10 });
    assert!(w.opaque_rect().is_empty());
}
