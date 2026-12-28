// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The window manager as its clients and the user meet it: a shell, an
//! agent and applications, driving it through its requests and input.

use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

use gfx::Rect;
use proto::display::{
    self as dp, Cursor, DisplayError, SubsurfaceEvent, WindowEvent, WindowInfo, WindowKind, WindowSpec, WindowState,
};
use proto::input::{InputEvent, keys};

use crate::buffers::Buffers;
use crate::clients::Identity;
use crate::limits;
use crate::outbox::Write;
use crate::saver::{FADE_IN_NS, FADE_OUT_NS, PREVIEW_GRACE_NS, WAKE_DISTANCE};
use crate::subsurfaces::BUFFERS_MAX;
use crate::window::{Part, TITLE_HEIGHT};
use crate::wm::{LIST_MAX, UNRESPONSIVE_NS, Wm};

const SCREEN: Rect = Rect::new(0, 0, 1280, 800);
const SHELL: u64 = 1;
const AGENT: u64 = 2;
const APP: u64 = 3;
const OTHER: u64 = 4;
/// A second connection of `APP`'s process.
const APP_TOO: u64 = 5;
/// An application named like the shell.
const IMPOSTOR: u64 = 6;
/// The lock service, and an application named like it.
const LOCK: u64 = 7;
const LOCK_IMPOSTOR: u64 = 8;
/// The screensaver service, and an application named like it.
const SAVER: u64 = 10;
const SAVER_IMPOSTOR: u64 = 11;
/// The input driver's connection.
const MOUSE: u64 = 100;

fn identity(name: &str, service: bool, koid: u64) -> Identity {
    Identity { koid, name: name.into(), service }
}

/// A window manager with the shell, the agent, the lock and screensaver
/// services and three applications connected (two connections of the same
/// process).
fn wm() -> Wm<()> {
    let mut wm = Wm::new(SCREEN);
    for (key, id) in [
        (SHELL, identity("shell", true, 10)),
        (AGENT, identity("agent", true, 11)),
        (APP, identity("files", false, 12)),
        (OTHER, identity("music", false, 13)),
        (APP_TOO, identity("files", false, 12)),
        (IMPOSTOR, identity("shell", false, 14)),
        (LOCK, identity("lock", true, 15)),
        (LOCK_IMPOSTOR, identity("lock", false, 16)),
        (SAVER, identity("screensaver", true, 18)),
        (SAVER_IMPOSTOR, identity("screensaver", false, 19)),
    ] {
        wm.connect(key, id, 0).unwrap();
    }
    wm
}

fn spec(kind: WindowKind, width: u32, height: u32) -> WindowSpec {
    let mut s = WindowSpec::new("window", width, height);
    s.kind = kind;
    s
}

fn spec_at(kind: WindowKind, r: Rect) -> WindowSpec {
    let mut s = spec(kind, r.w as u32, r.h as u32);
    (s.x, s.y) = (r.x, r.y);
    s
}

/// The events delivered since the last call, by window.
fn sent(wm: &mut Wm<()>) -> Vec<(u32, WindowEvent)> {
    let mut out = Vec::new();
    wm.deliver(|id, ev| {
        out.push((id, ev.clone()));
        Write::Sent
    });
    out
}

/// The events window `id` was sent since the last call.
fn sent_to(wm: &mut Wm<()>, id: u32) -> Vec<WindowEvent> {
    sent(wm).into_iter().filter(|(to, _)| *to == id).map(|(_, ev)| ev).collect()
}

/// Gives window `id` a frame of `w` x `h` (two buffers).
fn draw(wm: &mut Wm<()>, client: u64, id: u32, w: u32, h: u32) {
    let layout = wm.buffer_layout(client, id, (w, h), w, 2, usize::MAX).unwrap();
    wm.attach(client, id, Buffers { layout, memory: () }).unwrap();
    wm.present(client, id, 0, Vec::new(), Vec::new(), Vec::new()).unwrap();
}

/// A desktop with the shell's desktop and taskbar, and an application
/// window: its id.
fn desktop(wm: &mut Wm<()>) -> u32 {
    wm.create_window(SHELL, spec(WindowKind::Desktop, 1280, 800), 0).unwrap();
    wm.create_window(SHELL, spec_at(WindowKind::Panel, Rect::new(0, 752, 1280, 48)), 0).unwrap();
    let id = wm.create_window(APP, spec(WindowKind::Normal, 600, 400), 0).unwrap();
    sent(wm);
    id
}

fn configure(width: i32, height: i32, state: WindowState) -> WindowEvent {
    WindowEvent::Configure { width: width as u32, height: height as u32, state }
}

// ---- who may do what (shell privileges, the clipboard, the window list) ----

#[test]
fn shell_surfaces_are_the_shells_alone() {
    let mut wm = wm();
    for kind in [WindowKind::Desktop, WindowKind::Panel, WindowKind::Notification] {
        assert_eq!(wm.create_window(APP, spec(kind, 100, 100), 0), Err(DisplayError::Denied));
        assert_eq!(wm.create_window(IMPOSTOR, spec(kind, 100, 100), 0), Err(DisplayError::Denied));
        assert!(wm.create_window(SHELL, spec(kind, 100, 100), 0).is_ok());
    }
}

#[test]
fn only_the_shell_manages_other_windows() {
    let mut wm = wm();
    let id = desktop(&mut wm);
    for client in [OTHER, IMPOSTOR, AGENT] {
        assert_eq!(wm.minimize(client, id, 0), Err(DisplayError::Denied));
        assert_eq!(wm.close(client, id, 0), Err(DisplayError::Denied));
        assert_eq!(wm.arrange(client, id, dp::arrangement::MAXIMIZE, 0), Err(DisplayError::Denied));
        assert_eq!(wm.activate(client, id, 0), Err(DisplayError::NoSuchWindow));
        assert_eq!(wm.may_ready_desktop(client), Err(DisplayError::Denied));
    }
    // The shell may, and a client its own window.
    assert_eq!(wm.activate(APP, id, 0), Ok(()));
    assert_eq!(wm.minimize(SHELL, id, 0), Ok(()));
    assert_eq!(wm.may_ready_desktop(SHELL), Ok(()));
}

#[test]
fn the_window_list_is_the_shells_and_the_agents() {
    let mut wm = wm();
    let id = desktop(&mut wm);
    let listed = |wm: &Wm<()>, client| wm.list_windows(client).iter().map(|w| w.id).collect::<Vec<_>>();
    assert_eq!(listed(&wm, SHELL), [id]);
    assert_eq!(listed(&wm, AGENT), [id]);
    assert!(listed(&wm, OTHER).is_empty() && listed(&wm, IMPOSTOR).is_empty());
}

#[test]
fn the_clipboard_is_the_focused_processs() {
    let mut wm = wm();
    let id = desktop(&mut wm);
    assert_eq!(wm.focused(), Some(id));
    assert_eq!(wm.set_clipboard(APP, "copied".into()), Ok(()));
    // Another connection of the same process (Files puts paths there so).
    assert_eq!(wm.clipboard(APP_TOO), Ok(String::from("copied")));
    // Other applications neither read nor overwrite it.
    assert_eq!(wm.clipboard(OTHER), Err(DisplayError::Denied));
    assert_eq!(wm.set_clipboard(OTHER, "mine".into()), Err(DisplayError::Denied));
    // The shell may set it (a path copied in the start menu, say).
    assert_eq!(wm.set_clipboard(SHELL, "shell".into()), Ok(()));
    assert_eq!(wm.clipboard(SHELL), Err(DisplayError::Denied));
    // What a message cannot carry back is refused.
    assert_eq!(wm.set_clipboard(APP, "x".repeat(limits::CLIPBOARD_MAX + 1)), Err(DisplayError::Invalid));
}

#[test]
fn the_clipboard_goes_with_the_session() {
    let mut wm = wm();
    desktop(&mut wm);
    assert_eq!(wm.set_clipboard(APP, "a password".into()), Ok(()));
    // Only the lock service says a session ended.
    for client in [SHELL, AGENT, APP, OTHER, LOCK_IMPOSTOR, SAVER] {
        assert_eq!(wm.end_session(client), Err(DisplayError::Denied));
    }
    assert_eq!(wm.clipboard(APP), Ok(String::from("a password")));
    assert_eq!(wm.end_session(LOCK), Ok(()));
    assert_eq!(wm.clipboard(APP), Ok(String::new()));
}

#[test]
fn titles_are_cut_and_the_window_list_fits_in_a_message() {
    let mut wm = wm();
    let long = "ü".repeat(10_000);
    let mut s = spec(WindowKind::Normal, 100, 100);
    s.app_id = long.clone();
    let first = wm.create_window(APP, s, 0).unwrap();
    wm.set_title(APP, first, long.clone()).unwrap();
    let w = wm.window(first).unwrap();
    assert_eq!((w.title.len(), w.app_id.len()), (limits::TEXT_MAX, limits::TEXT_MAX));
    // As many windows as may be, each with the longest title and id.
    for (i, client) in (0..300).map(|i| (i, if i % 2 == 0 { APP } else { OTHER })) {
        if let Ok(id) = wm.create_window(client, spec(WindowKind::Normal, 100, 100), i) {
            wm.set_title(client, id, long.clone()).unwrap();
        }
    }
    let list = wm.list_windows(SHELL);
    assert_eq!(list.len(), LIST_MAX);
    let mut e = ipc::Encoder::with_header(20, 1, ipc::FLAG_RESPONSE);
    let widest: Vec<WindowInfo> =
        list.into_iter().map(|w| WindowInfo { app_id: String::from(&long[..limits::TEXT_MAX]), ..w }).collect();
    ipc::Encode::encode(widest, &mut e);
    assert!(e.bytes.len() <= abi::CHANNEL_MAX_BYTES);
}

// ---- limits ----------------------------------------------------------------------

#[test]
fn a_process_has_only_so_many_windows() {
    let mut wm = wm();
    for i in 0..limits::WINDOWS_PER_PROCESS {
        // Both connections of the process count.
        let client = if i % 2 == 0 { APP } else { APP_TOO };
        wm.create_window(client, spec(WindowKind::Normal, 100, 100), 0).unwrap();
    }
    assert_eq!(wm.create_window(APP, spec(WindowKind::Normal, 100, 100), 0), Err(DisplayError::NoMemory));
    assert!(wm.create_window(OTHER, spec(WindowKind::Normal, 100, 100), 0).is_ok());
}

#[test]
fn windows_are_no_larger_than_the_screen() {
    let mut wm = wm();
    let id = wm.create_window(APP, spec(WindowKind::Normal, 8192, 8192), 0).unwrap();
    assert_eq!(sent_to(&mut wm, id).first(), Some(&configure(1280, 800, WindowState::Normal)));
    assert_eq!(wm.buffer_layout(APP, id, (8192, 8192), 8192, 2, usize::MAX), Err(DisplayError::BadBuffer));
    assert!(wm.buffer_layout(APP, id, (1280, 800), 1280, 2, usize::MAX).is_ok());
}

#[test]
fn a_process_attaches_only_so_much_memory() {
    let mut wm = wm();
    let screens = limits::BUFFER_SCREENS_PER_PROCESS;
    let mut ids = Vec::new();
    for _ in 0..screens / 2 {
        let id = wm.create_window(APP, spec(WindowKind::Normal, 1280, 800), 0).unwrap();
        draw(&mut wm, APP, id, 1280, 800);
        ids.push(id);
    }
    let one_more = wm.create_window(APP, spec(WindowKind::Normal, 1280, 800), 0).unwrap();
    assert_eq!(wm.buffer_layout(APP, one_more, (1280, 800), 1280, 2, usize::MAX), Err(DisplayError::NoMemory));
    // Buffers that replace others not presented yet take their place.
    wm.destroy(APP, ids[0], 0).unwrap();
    wm.advance(1_000_000_000);
    let layout = wm.buffer_layout(APP, one_more, (1280, 800), 1280, 2, usize::MAX).unwrap();
    wm.attach(APP, one_more, Buffers { layout, memory: () }).unwrap();
    assert!(wm.buffer_layout(APP, one_more, (1280, 800), 1280, 2, usize::MAX).is_ok());
    let last = wm.create_window(APP, spec(WindowKind::Normal, 1280, 800), 0).unwrap();
    assert_eq!(wm.buffer_layout(APP, last, (640, 400), 640, 1, usize::MAX), Err(DisplayError::NoMemory));
}

#[test]
fn positions_are_checked_where_they_come_in() {
    let mut wm = wm();
    let big = limits::COORD_MAX + 1;
    let mut s = spec(WindowKind::Normal, 100, 100);
    (s.x, s.y) = (0, i32::MAX);
    assert_eq!(wm.create_window(APP, s, 0), Err(DisplayError::Invalid));
    let id = wm.create_window(APP, spec(WindowKind::Normal, 100, 100), 0).unwrap();
    assert_eq!(wm.set_position(APP, id, big, 0), Err(DisplayError::Invalid));
    assert_eq!(wm.set_position(APP, id, -limits::COORD_MAX, limits::COORD_MAX), Ok(()));
    draw(&mut wm, APP, id, 100, 100);
    let damage = vec![dp::Rect::new(0, 0, u32::MAX, 5)];
    assert_eq!(wm.present(APP, id, 1, damage, Vec::new(), Vec::new()), Err(DisplayError::Invalid));
    assert_eq!(wm.present(APP, id, 1, vec![dp::Rect::new(-50, -50, 70, 70)], Vec::new(), Vec::new()), Ok(()));
}

#[test]
fn window_ids_in_use_are_never_given_again() {
    let mut wm = wm();
    let first = wm.create_window(APP, spec(WindowKind::Borderless, 10, 10), 0).unwrap();
    let mut last = first;
    for _ in 0..10 {
        let id = wm.create_window(APP, spec(WindowKind::Borderless, 10, 10), 0).unwrap();
        wm.destroy(APP, id, 0).unwrap();
        assert!(id != first && id != last);
        last = id;
    }
    assert!(wm.take_destroyed().len() == 10 && wm.window(first).is_some());
}

// ---- popups ------------------------------------------------------------------------

#[test]
fn an_application_opens_popups_only_for_its_focused_window() {
    let mut wm = wm();
    let id = desktop(&mut wm);
    // Not focused: no popup.
    assert_eq!(wm.create_window(OTHER, spec(WindowKind::Popup, 100, 100), 0), Err(DisplayError::Denied));
    let popup = wm.create_window(APP, spec_at(WindowKind::Popup, Rect::new(1200, 700, 2000, 2000)), 0).unwrap();
    let p = wm.window(popup).unwrap();
    // Half the screen at most, and on the screen.
    assert_eq!(p.client_rect, Rect::new(640, 400, 640, 400));
    assert_eq!((p.parent, wm.focused()), (Some(id), Some(popup)));
    // The shell's popups have no parent and no such limit.
    wm.activate(SHELL, id, 0).unwrap();
    let start = wm.create_window(SHELL, spec(WindowKind::Popup, 1000, 700), 0).unwrap();
    assert_eq!(wm.window(start).map(|w| (w.parent, w.client_rect.w)), Some((None, 1000)));
}

#[test]
fn popups_are_hidden_as_soon_as_the_focus_leaves_them() {
    let mut wm = wm();
    let id = desktop(&mut wm);
    let menu = wm.create_window(APP, spec(WindowKind::Popup, 200, 300), 0).unwrap();
    let sub = wm.create_window(APP, spec(WindowKind::Popup, 200, 300), 0).unwrap();
    // A submenu keeps its menu.
    assert!(!wm.window(menu).unwrap().dismissed);
    sent(&mut wm);
    // A click on the application's window: both go, whatever the client does.
    let (cx, cy) = (wm.window(id).unwrap().client_rect.x + 5, wm.window(id).unwrap().client_rect.y + 5);
    wm.pointer_moved(cx, cy);
    wm.pointer_button(0, true, 1);
    wm.pointer_button(0, false, 2);
    for p in [menu, sub] {
        let w = wm.window(p).unwrap();
        assert!(w.dismissed && !w.visible());
    }
    let events = sent(&mut wm);
    assert!(events.contains(&(menu, WindowEvent::CloseRequested {})));
    assert!(events.contains(&(sub, WindowEvent::CloseRequested {})));
    assert_eq!(wm.focused(), Some(id));
    // A hidden popup is gone for the pointer, and cannot be activated.
    assert_eq!(wm.window_at(cx, cy).map(|(w, _)| w), Some(id));
    assert!(wm.activate(APP, menu, 3).is_err());
}

#[test]
fn pressing_a_panel_closes_the_shells_popup() {
    let mut wm = wm();
    let id = desktop(&mut wm);
    let start = wm.create_window(SHELL, spec_at(WindowKind::Popup, Rect::new(0, 300, 400, 400)), 0).unwrap();
    assert_eq!(wm.focused(), Some(start));
    wm.pointer_moved(800, 770);
    wm.pointer_button(0, true, 1);
    assert!(wm.window(start).unwrap().dismissed);
    assert_eq!(wm.focused(), Some(id));
}

// ---- clients that do not answer -------------------------------------------------------

#[test]
fn a_client_that_does_not_answer_is_closed_by_a_second_request() {
    let mut wm = wm();
    let id = desktop(&mut wm);
    wm.close(SHELL, id, 1_000).unwrap();
    assert_eq!(sent_to(&mut wm, id), [WindowEvent::CloseRequested {}]);
    assert_eq!(wm.liveness_deadline(), Some(1_000 + UNRESPONSIVE_NS));
    wm.check_liveness(1_000 + UNRESPONSIVE_NS - 1);
    assert!(!wm.unresponsive(id));
    wm.check_liveness(1_000 + UNRESPONSIVE_NS);
    assert!(wm.unresponsive(id));
    // Asked again: its connection goes, and its windows with it.
    wm.close(SHELL, id, 2 * UNRESPONSIVE_NS).unwrap();
    assert_eq!(wm.take_dropped(), [APP]);
    assert!(wm.window(id).is_none() && wm.client(APP).is_none());
}

#[test]
fn a_client_that_answers_is_never_forced() {
    let mut wm = wm();
    let id = desktop(&mut wm);
    wm.close(SHELL, id, 1_000).unwrap();
    // It asks something (draws "save your changes?").
    wm.request(APP, 2_000);
    wm.check_liveness(1_000 + UNRESPONSIVE_NS);
    assert!(!wm.unresponsive(id) && wm.liveness_deadline().is_none());
    wm.close(SHELL, id, 2 * UNRESPONSIVE_NS).unwrap();
    assert!(wm.take_dropped().is_empty() && wm.window(id).is_some());
}

#[test]
fn a_minimised_window_asked_to_close_may_draw_its_answer() {
    let mut wm = wm();
    let id = desktop(&mut wm);
    draw(&mut wm, APP, id, 600, 400);
    wm.minimize(SHELL, id, 0).unwrap();
    wm.advance(10_000_000_000);
    wm.present(APP, id, 1, Vec::new(), Vec::new(), Vec::new()).unwrap();
    wm.frames_done(1, 2);
    assert!(!sent_to(&mut wm, id).iter().any(|e| matches!(e, WindowEvent::FrameDone { .. })));
    wm.close(SHELL, id, 3).unwrap();
    let events = sent_to(&mut wm, id);
    assert!(events.contains(&WindowEvent::CloseRequested {}));
    assert!(events.contains(&WindowEvent::FrameDone { shown: 1, seen_ns: 1, period_ns: 2 }));
}

// ---- states --------------------------------------------------------------------------------

#[test]
fn a_maximised_window_comes_back_maximised() {
    let mut wm = wm();
    let id = desktop(&mut wm);
    wm.set_window_state(APP, id, WindowState::Maximized, 0).unwrap();
    wm.flush_configures();
    let area = wm.work_area();
    let maximized = (area.w, area.h - TITLE_HEIGHT);
    assert_eq!(sent_to(&mut wm, id).last(), Some(&configure(maximized.0, maximized.1, WindowState::Maximized)));
    // To the taskbar: its client hears it is minimised.
    wm.minimize(SHELL, id, 0).unwrap();
    wm.flush_configures();
    assert_eq!(sent_to(&mut wm, id).last(), Some(&configure(maximized.0, maximized.1, WindowState::Minimized)));
    // And back from it (the taskbar activates it): maximised again.
    wm.activate(SHELL, id, 1).unwrap();
    wm.flush_configures();
    assert_eq!(wm.window(id).unwrap().state, WindowState::Maximized);
    assert_eq!(sent_to(&mut wm, id).last(), Some(&configure(maximized.0, maximized.1, WindowState::Maximized)));
    // Super+D and back, full screen.
    wm.set_window_state(APP, id, WindowState::Fullscreen, 2).unwrap();
    wm.key(keys::LEFTMETA, true, 3);
    wm.key(keys::D, true, 3);
    wm.key(keys::D, false, 3);
    wm.key(keys::D, true, 4);
    assert_eq!(wm.window(id).map(|w| (w.state, w.client_rect)), Some((WindowState::Fullscreen, SCREEN)));
}

#[test]
fn a_minimised_window_is_not_composed_and_waits_for_its_frames() {
    let mut wm = wm();
    let id = desktop(&mut wm);
    draw(&mut wm, APP, id, 600, 400);
    wm.frames_done(10, 16);
    assert!(sent_to(&mut wm, id).contains(&WindowEvent::FrameDone { shown: 0, seen_ns: 10, period_ns: 16 }));
    wm.minimize(SHELL, id, 0).unwrap();
    wm.advance(1_000_000_000);
    wm.take_damage();
    wm.present(APP, id, 1, Vec::new(), Vec::new(), Vec::new()).unwrap();
    assert!(wm.undamaged());
    wm.frames_done(20, 16);
    assert!(!sent_to(&mut wm, id).iter().any(|e| matches!(e, WindowEvent::FrameDone { .. })));
    // Back on the screen: its frame is acknowledged with the next.
    wm.activate(SHELL, id, 2_000_000_000).unwrap();
    wm.frames_done(30, 16);
    assert!(sent_to(&mut wm, id).contains(&WindowEvent::FrameDone { shown: 1, seen_ns: 30, period_ns: 16 }));
}

#[test]
fn a_resize_tells_the_client_once_a_frame() {
    let mut wm = wm();
    let id = desktop(&mut wm);
    wm.window_mut(id).unwrap().resizable = true;
    let f = wm.window(id).unwrap().frame();
    wm.pointer_moved(f.right() - 1, f.bottom() - 1);
    wm.pointer_button(0, true, 0);
    for d in 1..=20 {
        wm.pointer_moved(f.right() - 1 + d, f.bottom() - 1 + d);
    }
    let events = sent_to(&mut wm, id);
    assert!(!events.iter().any(|e| matches!(e, WindowEvent::Configure { .. })));
    wm.flush_configures();
    let r = wm.window(id).unwrap().client_rect;
    assert_eq!(sent_to(&mut wm, id), [configure(r.w, r.h, WindowState::Normal)]);
    assert_eq!((r.w, r.h), (f.w + 20, f.h - TITLE_HEIGHT + 20));
}

// ---- the pointer's grab ---------------------------------------------------------------------

#[test]
fn a_second_button_goes_to_the_window_that_has_the_pointer() {
    let mut wm = wm();
    let id = desktop(&mut wm);
    let other = wm.create_window(OTHER, spec_at(WindowKind::Normal, Rect::new(900, 100, 300, 300)), 0).unwrap();
    let c = wm.window(id).unwrap().client_rect;
    wm.pointer_moved(c.x + 10, c.y + 10);
    wm.pointer_button(0, true, 0);
    // Dragged over the other window, the right button pressed there.
    let o = wm.window(other).unwrap().client_rect;
    wm.pointer_moved(o.x + 10, o.y + 10);
    wm.pointer_button(1, true, 1);
    wm.pointer_button(1, false, 2);
    wm.pointer_button(0, false, 3);
    let events = sent(&mut wm);
    let buttons =
        |to: u32| events.iter().filter(|(w, e)| *w == to && matches!(e, WindowEvent::PointerButton { .. })).count();
    assert_eq!((buttons(id), buttons(other)), (4, 0));
    assert_eq!(wm.focused(), Some(id));
}

#[test]
fn a_move_cut_short_leaves_no_snap_behind() {
    let mut wm = wm();
    let id = desktop(&mut wm);
    wm.window_mut(id).unwrap().resizable = true;
    let t = wm.window(id).unwrap().title_rect();
    wm.pointer_moved(t.x + 100, t.y + 10);
    wm.pointer_button(0, true, 0);
    // Dragged to the left edge: it would snap there...
    wm.pointer_moved(0, 300);
    assert!(wm.snap_preview().is_some());
    // ...but its client closes it.
    wm.destroy(APP, id, 1).unwrap();
    wm.advance(1_000_000_000);
    assert!(wm.snap_preview().is_none());
    wm.pointer_button(0, false, 2);
    // A plain click on another window's title bar moves nothing.
    let other = wm.create_window(OTHER, spec(WindowKind::Normal, 400, 300), 3).unwrap();
    wm.window_mut(other).unwrap().resizable = true;
    let before = wm.window(other).unwrap().client_rect;
    let t = wm.window(other).unwrap().title_rect();
    wm.pointer_moved(t.x + 100, t.y + 10);
    wm.pointer_button(0, true, 4);
    wm.pointer_button(0, false, 5);
    assert_eq!(wm.window(other).map(|w| (w.client_rect, w.snapped)), Some((before, None)));
}

#[test]
fn other_buttons_do_not_end_a_move() {
    let mut wm = wm();
    let id = desktop(&mut wm);
    let t = wm.window(id).unwrap().title_rect();
    wm.pointer_moved(t.x + 100, t.y + 10);
    wm.pointer_button(0, true, 0);
    wm.pointer_button(1, true, 1);
    wm.pointer_button(1, false, 2);
    wm.pointer_moved(t.x + 150, t.y + 30);
    assert_eq!(wm.window(id).unwrap().title_rect().x, t.x + 50);
    wm.pointer_button(0, false, 3);
    wm.pointer_moved(t.x + 300, t.y + 30);
    assert_eq!(wm.window(id).unwrap().title_rect().x, t.x + 50);
    assert_eq!(wm.window_at(t.x + 60, t.y + 30), Some((id, Part::Title)));
}

// ---- the resting pointer ---------------------------------------------------------------------

/// Composes a frame as the compositor does (`Compositor::composite`): what
/// window `id` was sent since the last one, but for keys.
fn frame(wm: &mut Wm<()>, id: u32) -> Vec<WindowEvent> {
    wm.flush_configures();
    wm.refresh_hover();
    sent_to(wm, id).into_iter().filter(|e| !matches!(e, WindowEvent::Key { .. })).collect()
}

fn pointer_at(x: i32, y: i32) -> WindowEvent {
    WindowEvent::PointerMove { x, y }
}

/// What the application window of a [`desktop`] hears of its size as it is
/// maximised.
fn maximised() -> WindowEvent {
    configure(1280, 752 - TITLE_HEIGHT, WindowState::Maximized)
}

/// A [`desktop`] whose application window has the pointer resting at
/// (100, 100) in its client area, (440, 294) on the screen, and knows it:
/// its id.
fn resting(wm: &mut Wm<()>) -> u32 {
    let id = desktop(wm);
    assert_eq!(wm.window(id).unwrap().client_rect, Rect::new(340, 194, 600, 400));
    wm.pointer_moved(440, 294);
    assert_eq!(frame(wm, id), [pointer_at(100, 100)]);
    id
}

#[test]
fn a_window_maximised_hears_where_the_resting_pointer_is_now() {
    let mut wm = wm();
    let id = resting(&mut wm);
    chord(&mut wm, keys::LEFTMETA, keys::UP, 1);
    // After its size, by which it knows what is there.
    assert_eq!(frame(&mut wm, id), [maximised(), pointer_at(440, 258)]);
}

#[test]
fn a_window_restored_hears_where_the_resting_pointer_is_now() {
    let mut wm = wm();
    let id = resting(&mut wm);
    chord(&mut wm, keys::LEFTMETA, keys::UP, 1);
    frame(&mut wm, id);
    // The pointer moves in it before it rests: it knows where.
    wm.pointer_moved(500, 300);
    assert_eq!(frame(&mut wm, id), [pointer_at(500, 264)]);
    chord(&mut wm, keys::LEFTMETA, keys::DOWN, 2);
    let restored = [configure(600, 400, WindowState::Normal), pointer_at(160, 106)];
    assert_eq!(frame(&mut wm, id), restored);
    // From half of the screen, as from all of it.
    chord(&mut wm, keys::LEFTMETA, keys::LEFT, 3);
    frame(&mut wm, id);
    chord(&mut wm, keys::LEFTMETA, keys::DOWN, 4);
    assert_eq!(frame(&mut wm, id), restored);
}

#[test]
fn a_window_snapped_hears_where_the_resting_pointer_is_now() {
    let mut wm = wm();
    let id = resting(&mut wm);
    let half = configure(640, 752 - TITLE_HEIGHT, WindowState::Normal);
    chord(&mut wm, keys::LEFTMETA, keys::LEFT, 1);
    assert_eq!(frame(&mut wm, id), [half.clone(), pointer_at(440, 258)]);
    // Maximised from there it keeps its corner but not its size: what it
    // has at the same place may be something else now.
    chord(&mut wm, keys::LEFTMETA, keys::UP, 2);
    assert_eq!(frame(&mut wm, id), [maximised(), pointer_at(440, 258)]);
    // Snapped to the other half, it leaves the pointer behind.
    chord(&mut wm, keys::LEFTMETA, keys::RIGHT, 3);
    assert_eq!(frame(&mut wm, id), [half, WindowEvent::PointerLeave {}]);
}

#[test]
fn a_window_at_rest_hears_nothing_of_the_resting_pointer() {
    let mut wm = wm();
    let id = resting(&mut wm);
    assert!(frame(&mut wm, id).is_empty());
    // Nor as it draws, or shows another cursor.
    draw(&mut wm, APP, id, 600, 400);
    wm.set_cursor(APP, id, Cursor::Hand).unwrap();
    assert_eq!(wm.cursor(), Cursor::Hand);
    assert!(frame(&mut wm, id).is_empty());
    // Told once where the pointer is as it changes, it is at rest again.
    chord(&mut wm, keys::LEFTMETA, keys::UP, 1);
    assert_eq!(frame(&mut wm, id), [maximised(), pointer_at(440, 258)]);
    assert!(frame(&mut wm, id).is_empty());
    // Changed and changed back between two frames, it never moved.
    chord(&mut wm, keys::LEFTMETA, keys::DOWN, 2);
    chord(&mut wm, keys::LEFTMETA, keys::UP, 3);
    assert!(frame(&mut wm, id).is_empty());
}

#[test]
fn a_window_that_keeps_moving_hears_where_the_resting_pointer_is_once_a_frame() {
    let mut wm = wm();
    let id = resting(&mut wm);
    for (x, cursor) in [(310, Cursor::Hand), (320, Cursor::Text), (330, Cursor::Hand)] {
        wm.set_position(APP, id, x, 194 - TITLE_HEIGHT).unwrap();
        // Another cursor works the hover out again, between frames.
        wm.set_cursor(APP, id, cursor).unwrap();
        assert!(sent_to(&mut wm, id).is_empty());
    }
    assert_eq!(frame(&mut wm, id), [pointer_at(110, 100)]);
    assert!(frame(&mut wm, id).is_empty());
}

#[test]
fn a_window_changed_under_a_held_button_hears_where_the_pointer_is_at_its_release() {
    let mut wm = wm();
    let id = resting(&mut wm);
    wm.pointer_button(0, true, 1);
    sent(&mut wm);
    chord(&mut wm, keys::LEFTMETA, keys::UP, 2);
    wm.set_cursor(APP, id, Cursor::Move).unwrap();
    assert_eq!(frame(&mut wm, id), [maximised()]);
    assert!(frame(&mut wm, id).is_empty());
    wm.pointer_button(0, false, 3);
    let released = WindowEvent::PointerButton { x: 440, y: 258, button: 0, pressed: false, clicks: 1 };
    assert_eq!(frame(&mut wm, id), [released, pointer_at(440, 258)]);
    assert!(frame(&mut wm, id).is_empty());
}

#[test]
fn a_window_changed_behind_the_lock_hears_where_the_pointer_is_once_it_is_back() {
    let mut wm = wm();
    let id = resting(&mut wm);
    wm.lock(SHELL, 1).unwrap();
    let lock = lock_screen(&mut wm);
    assert_eq!(frame(&mut wm, id), [WindowEvent::Focus { focused: false }, WindowEvent::PointerLeave {}]);
    wm.set_window_state(APP, id, WindowState::Maximized, 2).unwrap();
    assert_eq!(frame(&mut wm, id), [maximised()]);
    assert!(frame(&mut wm, lock).is_empty());
    // The lock screen has the pointer until its service closes it.
    wm.unlock(LOCK, 3).unwrap();
    assert_eq!(frame(&mut wm, id), [WindowEvent::Focus { focused: true }]);
    wm.destroy(LOCK, lock, 4).unwrap();
    assert_eq!(frame(&mut wm, id), [pointer_at(440, 258)]);
    assert!(frame(&mut wm, id).is_empty());
}

#[test]
fn a_window_changed_under_the_screensaver_hears_where_the_pointer_is_once_it_ends() {
    let mut wm = wm();
    let id = resting(&mut wm);
    // The last input moves the pointer a pixel to the right.
    let (_, t) = saver_faded_in(&mut wm, 100 * S);
    assert_eq!(frame(&mut wm, id), [pointer_at(101, 100)]);
    // The pointer is nudged: nobody hears of it, nor with the next frame.
    wm.input(MOUSE, InputEvent::Motion { dx: 2, dy: 1 }, t);
    assert!(wm.saver_on() && frame(&mut wm, id).is_empty());
    // Nor does the window as its client maximises it.
    wm.set_window_state(APP, id, WindowState::Maximized, t).unwrap();
    wm.set_cursor(APP, id, Cursor::Hand).unwrap();
    assert_eq!(frame(&mut wm, id), [maximised()]);
    assert!(frame(&mut wm, id).is_empty());
    // A key ends it, the pointer still where the nudge left it.
    wm.input(MOUSE, InputEvent::Key { code: keys::A, pressed: true }, t + S);
    assert!(!wm.saver_on());
    assert_eq!(frame(&mut wm, id), [pointer_at(443, 259)]);
    assert!(frame(&mut wm, id).is_empty());
}

#[test]
fn a_window_opened_under_the_resting_pointer_hears_of_it_under_the_screensaver_too() {
    let mut wm = wm();
    let id = resting(&mut wm);
    let (_, t) = saver_faded_in(&mut wm, 100 * S);
    frame(&mut wm, id);
    let over = wm.create_window(OTHER, spec_at(WindowKind::Normal, Rect::new(400, 200, 300, 300)), t).unwrap();
    wm.refresh_hover();
    let events = sent(&mut wm);
    assert!(events.contains(&(id, WindowEvent::PointerLeave {})), "{events:?}");
    assert!(events.contains(&(over, pointer_at(41, 94 - TITLE_HEIGHT))), "{events:?}");
}

// ---- the pointer leaving a window's client area ----------------------------------------------

#[test]
fn a_window_hears_the_pointer_leave_for_its_own_title_bar_and_edges() {
    let mut wm = wm();
    let id = resting(&mut wm);
    let w = wm.window(id).unwrap();
    let (c, close) = (w.client_rect, w.button_rect(Part::Close).center());
    wm.pointer_moved(440, c.y - 1);
    assert_eq!(wm.window_at(440, c.y - 1), Some((id, Part::Title)));
    assert_eq!(frame(&mut wm, id), [WindowEvent::PointerLeave {}]);
    // Along it to a caption button: it left already.
    wm.pointer_moved(close.0, close.1);
    assert_eq!(wm.window_at(close.0, close.1), Some((id, Part::Close)));
    assert!(frame(&mut wm, id).is_empty());
    // Back, and out by an edge.
    wm.pointer_moved(440, c.y);
    assert_eq!(frame(&mut wm, id), [pointer_at(100, 0)]);
    wm.pointer_moved(440, c.bottom());
    assert_eq!(wm.window_at(440, c.bottom()), Some((id, Part::Edge(0, 1))));
    assert_eq!(frame(&mut wm, id), [WindowEvent::PointerLeave {}]);
    // Off the window from there: it left already.
    wm.pointer_moved(440, c.bottom() + 50);
    assert!(frame(&mut wm, id).is_empty());
    // Straight off it, as ever.
    wm.pointer_moved(440, c.y);
    frame(&mut wm, id);
    wm.pointer_moved(10, 10);
    assert_eq!(frame(&mut wm, id), [WindowEvent::PointerLeave {}]);
}

#[test]
fn a_window_restored_with_its_title_bar_under_the_resting_pointer_hears_it_leave() {
    let mut wm = wm();
    let id = resting(&mut wm);
    chord(&mut wm, keys::LEFTMETA, keys::UP, 1);
    let y = 194 - TITLE_HEIGHT / 2;
    wm.pointer_moved(440, y);
    frame(&mut wm, id);
    chord(&mut wm, keys::LEFTMETA, keys::DOWN, 2);
    assert_eq!(wm.window_at(440, y), Some((id, Part::Title)));
    assert_eq!(frame(&mut wm, id), [configure(600, 400, WindowState::Normal), WindowEvent::PointerLeave {}]);
    assert!(frame(&mut wm, id).is_empty());
    chord(&mut wm, keys::LEFTMETA, keys::UP, 3);
    assert_eq!(frame(&mut wm, id), [maximised(), pointer_at(440, y - TITLE_HEIGHT)]);
}

#[test]
fn a_window_that_holds_the_pointer_hears_it_leave_at_the_release() {
    let mut wm = wm();
    let id = resting(&mut wm);
    wm.pointer_button(0, true, 1);
    sent(&mut wm);
    // Held over its title bar, it hears where the pointer is, as anywhere;
    // another cursor works the hover out again.
    wm.pointer_moved(440, 184);
    wm.set_cursor(APP, id, Cursor::Text).unwrap();
    assert_eq!(frame(&mut wm, id), [pointer_at(100, -10)]);
    wm.pointer_button(0, false, 2);
    let released = WindowEvent::PointerButton { x: 100, y: -10, button: 0, pressed: false, clicks: 1 };
    assert_eq!(frame(&mut wm, id), [released, WindowEvent::PointerLeave {}]);
    assert!(frame(&mut wm, id).is_empty());
}

#[test]
fn a_held_caption_button_keeps_nothing_of_the_pointer_from_the_window() {
    let mut wm = wm();
    let id = resting(&mut wm);
    let (x, y) = wm.window(id).unwrap().button_rect(Part::Close).center();
    wm.pointer_moved(x, y);
    wm.pointer_button(0, true, 1);
    assert_eq!(frame(&mut wm, id), [WindowEvent::PointerLeave {}]);
    // It passes over the client area, and back to the button.
    wm.pointer_moved(440, 294);
    assert_eq!(frame(&mut wm, id), [pointer_at(100, 100)]);
    wm.pointer_moved(x, y);
    assert_eq!(frame(&mut wm, id), [WindowEvent::PointerLeave {}]);
    wm.pointer_button(0, false, 2);
    assert_eq!(frame(&mut wm, id), [WindowEvent::CloseRequested {}]);
}

#[test]
fn a_window_the_pointer_left_under_the_screensaver_hears_of_it_once_it_ends() {
    // Nudged onto its title bar, or its client restores it under the pointer.
    for nudged in [true, false] {
        let mut wm = wm();
        let id = resting(&mut wm);
        if nudged {
            wm.pointer_moved(440, 195);
        } else {
            chord(&mut wm, keys::LEFTMETA, keys::UP, 1);
            wm.pointer_moved(440, 180);
        }
        let (_, t) = saver_faded_in(&mut wm, 100 * S);
        frame(&mut wm, id);
        if nudged {
            wm.input(MOUSE, InputEvent::Motion { dx: 0, dy: -4 }, t);
            assert!(frame(&mut wm, id).is_empty());
        } else {
            wm.set_window_state(APP, id, WindowState::Normal, t).unwrap();
            assert_eq!(frame(&mut wm, id), [configure(600, 400, WindowState::Normal)]);
        }
        let (x, y) = wm.pointer();
        assert!(wm.saver_on() && wm.window_at(x, y) == Some((id, Part::Title)));
        assert!(frame(&mut wm, id).is_empty());
        wm.input(MOUSE, InputEvent::Key { code: keys::A, pressed: true }, t + S);
        assert_eq!(frame(&mut wm, id), [WindowEvent::PointerLeave {}]);
        assert!(frame(&mut wm, id).is_empty());
    }
}

#[test]
fn a_window_pressed_before_a_frame_told_it_of_the_pointer_hears_it_leave_too() {
    let mut wm = wm();
    let id = desktop(&mut wm);
    let other = wm.create_window(OTHER, spec_at(WindowKind::Normal, Rect::new(950, 200, 300, 300)), 0).unwrap();
    wm.pointer_moved(1000, 300);
    assert_eq!(frame(&mut wm, other).last(), Some(&pointer_at(50, 100 - TITLE_HEIGHT)));
    // Maximised over the other window, it is pressed before the next frame.
    wm.set_window_state(APP, id, WindowState::Maximized, 1).unwrap();
    sent(&mut wm);
    wm.pointer_button(0, true, 2);
    let events = sent(&mut wm);
    let pressed = WindowEvent::PointerButton { x: 1000, y: 300 - TITLE_HEIGHT, button: 0, pressed: true, clicks: 1 };
    assert_eq!(events, [(id, pressed), (other, WindowEvent::PointerLeave {})]);
    frame(&mut wm, id);
    // Let go of on the taskbar.
    wm.pointer_moved(1000, 790);
    sent(&mut wm);
    wm.pointer_button(0, false, 3);
    assert_eq!(frame(&mut wm, id).last(), Some(&WindowEvent::PointerLeave {}));
}

/// Whether window `id` thinks that the pointer is in it, by the last of
/// `events` that it heard of it.
fn thinks(events: &[(u32, WindowEvent)], id: u32) -> bool {
    let heard = events.iter().rev().filter(|(to, _)| *to == id).find_map(|(_, ev)| match ev {
        WindowEvent::PointerMove { .. } | WindowEvent::PointerButton { .. } => Some(true),
        WindowEvent::PointerLeave {} => Some(false),
        _ => None,
    });
    heard.unwrap_or(false)
}

#[test]
fn one_window_at_most_thinks_that_the_pointer_is_in_it() {
    let mut wm = wm();
    let id = resting(&mut wm);
    let other = wm.create_window(OTHER, spec_at(WindowKind::Normal, Rect::new(950, 200, 300, 300)), 0).unwrap();
    wm.pointer_button(0, true, 1);
    // Held over the other window, it sets its cursor, which works the hover
    // out again: it has the pointer all the same as that moves on.
    wm.pointer_moved(1000, 300);
    wm.set_cursor(APP, id, Cursor::Hand).unwrap();
    wm.pointer_moved(1010, 300);
    let mut events = sent(&mut wm);
    assert!(thinks(&events, id) && !thinks(&events, other), "{events:?}");
    // And until it lets go, if the pointer does not move on.
    wm.set_cursor(APP, id, Cursor::Text).unwrap();
    wm.pointer_button(0, false, 2);
    events.extend(sent(&mut wm));
    assert!(!thinks(&events, id) && thinks(&events, other), "{events:?}");
}

// ---- input drivers going away ----------------------------------------------------------------

#[test]
fn what_a_driver_held_is_released_when_it_goes() {
    let mut wm = wm();
    let id = desktop(&mut wm);
    wm.input(MOUSE, InputEvent::Key { code: keys::LEFTALT, pressed: true }, 0);
    wm.input(MOUSE, InputEvent::Key { code: keys::A, pressed: true }, 0);
    assert!(wm.repeat_deadline().is_some());
    let c = wm.window(id).unwrap().client_rect;
    wm.input(MOUSE, InputEvent::Absolute { x: c.x as u32 + 5, y: c.y as u32 + 5, max_x: 1280, max_y: 800 }, 0);
    wm.input(MOUSE, InputEvent::Button { button: 0, pressed: true }, 0);
    sent(&mut wm);
    wm.source_gone(MOUSE, 1);
    assert_eq!(wm.repeat_deadline(), None);
    let events = sent_to(&mut wm, id);
    assert!(events.iter().any(|e| matches!(e, WindowEvent::Key { code: keys::A, pressed: false, .. })));
    assert!(events.iter().any(|e| matches!(e, WindowEvent::PointerButton { pressed: false, .. })));
    // Alt is up again: keys type.
    wm.input(MOUSE + 1, InputEvent::Key { code: keys::B, pressed: true }, 2);
    let typed = sent_to(&mut wm, id);
    assert!(matches!(&typed[..], [WindowEvent::Key { text, .. }] if text == "b"));
}

// ---- delivery ---------------------------------------------------------------------------------

#[test]
fn events_wait_while_a_channel_is_full() {
    let mut wm = wm();
    let id = desktop(&mut wm);
    wm.key(keys::A, true, 0);
    wm.deliver(|_, _| Write::Full);
    assert_eq!(wm.blocked().collect::<Vec<_>>(), [id]);
    wm.key(keys::A, false, 1);
    // Nothing goes out until the channel has room.
    assert!(sent_to(&mut wm, id).is_empty());
    let mut out = Vec::new();
    wm.writable(id, |_, ev| {
        out.push(ev.clone());
        Write::Sent
    });
    assert!(matches!(&out[..], [WindowEvent::Key { pressed: true, .. }, WindowEvent::Key { pressed: false, .. }]));
    assert_eq!(wm.blocked().count(), 0);
}

// ---- the keyboard's shortcuts ------------------------------------------------------------

/// Presses and releases `code` while `modifier` is held.
fn chord(wm: &mut Wm<()>, modifier: u16, code: u16, now: u64) {
    wm.key(modifier, true, now);
    wm.key(code, true, now);
    wm.key(code, false, now);
    wm.key(modifier, false, now);
}

#[test]
fn alt_tab_brings_back_the_window_used_before() {
    let mut wm = wm();
    let first = desktop(&mut wm);
    let second = wm.create_window(OTHER, spec(WindowKind::Normal, 300, 200), 0).unwrap();
    wm.minimize(SHELL, first, 0).unwrap();
    assert_eq!(wm.focused(), Some(second));
    chord(&mut wm, keys::LEFTALT, keys::TAB, 1);
    assert!(wm.switcher().is_none());
    assert_eq!(wm.focused(), Some(first));
    assert_eq!(wm.window(first).unwrap().state, WindowState::Normal);
    // Escape leaves things as they were.
    wm.key(keys::LEFTALT, true, 2);
    wm.key(keys::TAB, true, 2);
    assert_eq!(wm.switcher().and_then(|s| s.choice()), Some(second));
    wm.key(keys::ESC, true, 2);
    wm.key(keys::LEFTALT, false, 2);
    assert_eq!(wm.focused(), Some(first));
}

#[test]
fn super_arrows_snap_maximise_and_restore() {
    let mut wm = wm();
    let id = desktop(&mut wm);
    let before = wm.window(id).unwrap().client_rect;
    chord(&mut wm, keys::LEFTMETA, keys::LEFT, 0);
    let area = wm.work_area();
    let w = wm.window(id).unwrap();
    assert_eq!(w.client_rect, Rect::new(0, TITLE_HEIGHT, area.w / 2, area.h - TITLE_HEIGHT));
    chord(&mut wm, keys::LEFTMETA, keys::UP, 1);
    assert_eq!(wm.window(id).unwrap().state, WindowState::Maximized);
    chord(&mut wm, keys::LEFTMETA, keys::DOWN, 2);
    // Back to where it was before it was snapped.
    assert_eq!(wm.window(id).map(|w| (w.state, w.client_rect)), Some((WindowState::Normal, before)));
    chord(&mut wm, keys::LEFTMETA, keys::DOWN, 3);
    assert_eq!(wm.window(id).unwrap().state, WindowState::Minimized);
    // Super alone, released after the chords, opened no start menu.
    assert!(!sent(&mut wm).iter().any(|(_, e)| *e == WindowEvent::StartMenuKey {}));
}

/// The shell's taskbar, of a [`desktop`]: the window the shell hears its
/// keys on.
fn taskbar(wm: &Wm<()>) -> u32 {
    let panel = |id: &u32| wm.window(*id).is_some_and(|w| w.kind == WindowKind::Panel);
    wm.paint_order().iter().copied().find(panel).unwrap()
}

/// The volume key `code` as the shell hears it.
fn volume_key(code: u16, repeat: bool, modifiers: u32) -> WindowEvent {
    WindowEvent::VolumeKey { code, repeat, modifiers }
}

#[test]
fn the_volume_keys_are_the_shells_whatever_has_the_focus() {
    let mut wm = wm();
    let app = desktop(&mut wm);
    let shell = taskbar(&wm);
    assert_eq!(wm.focused(), Some(app));
    for code in [keys::MUTE, keys::VOLUMEDOWN, keys::VOLUMEUP] {
        wm.key(code, true, 1);
        wm.key(code, false, 1);
    }
    // Shift+Volume Down, and Super with Volume Up, Super's release opening
    // no start menu.
    chord(&mut wm, keys::LEFTSHIFT, keys::VOLUMEDOWN, 2);
    chord(&mut wm, keys::LEFTMETA, keys::VOLUMEUP, 3);
    let events = sent(&mut wm);
    let heard: Vec<&WindowEvent> = events.iter().filter(|(to, _)| *to == shell).map(|(_, e)| e).collect();
    let shift = dp::modifiers::SHIFT;
    let super_ = dp::modifiers::SUPER;
    assert_eq!(
        heard,
        [
            &volume_key(keys::MUTE, false, 0),
            &volume_key(keys::VOLUMEDOWN, false, 0),
            &volume_key(keys::VOLUMEUP, false, 0),
            &volume_key(keys::VOLUMEDOWN, false, shift),
            &volume_key(keys::VOLUMEUP, false, super_),
        ]
    );
    // The focused window hears the modifiers alone, neither the volume
    // keys' presses nor their releases.
    let codes: Vec<u16> = events
        .iter()
        .filter_map(|(to, e)| match e {
            WindowEvent::Key { code, .. } if *to == app => Some(*code),
            _ => None,
        })
        .collect();
    assert_eq!(codes, [keys::LEFTSHIFT, keys::LEFTSHIFT, keys::LEFTMETA, keys::LEFTMETA]);
    assert!(!events.iter().any(|(_, e)| *e == WindowEvent::StartMenuKey {}));
}

#[test]
fn volume_down_and_up_repeat_while_held_and_mute_does_not() {
    let mut wm = wm();
    let app = desktop(&mut wm);
    let shell = taskbar(&wm);
    // What the shell reads as the keys go (a repeat waits for nobody).
    let mut events = Vec::new();
    wm.key(keys::VOLUMEUP, true, 0);
    events.extend(sent(&mut wm));
    let due = wm.repeat_deadline().unwrap();
    assert_eq!(due, crate::keymap::REPEAT_DELAY_NS);
    wm.repeat(due);
    events.extend(sent(&mut wm));
    wm.repeat(due + crate::keymap::REPEAT_INTERVAL_NS);
    events.extend(sent(&mut wm));
    wm.key(keys::VOLUMEUP, false, due + crate::keymap::REPEAT_INTERVAL_NS + 1);
    assert_eq!(wm.repeat_deadline(), None);
    // Mute is pressed once, however long it is held.
    wm.key(keys::MUTE, true, due * 2);
    assert_eq!(wm.repeat_deadline(), None);
    wm.repeat(due * 3);
    wm.key(keys::MUTE, false, due * 3);
    events.extend(sent(&mut wm));
    let up = volume_key(keys::VOLUMEUP, true, 0);
    let heard: Vec<WindowEvent> = events.iter().filter(|(to, _)| *to == shell).map(|(_, e)| e.clone()).collect();
    assert_eq!(heard, [volume_key(keys::VOLUMEUP, false, 0), up.clone(), up, volume_key(keys::MUTE, false, 0)]);
    assert!(!events.iter().any(|(to, _)| *to == app), "{events:?}");
}

// ---- the media keys ----------------------------------------------------------------------

/// Presses and releases media key `code` at `now`.
fn media_key(wm: &mut Wm<()>, code: u16, now: u64) {
    wm.key(code, true, now);
    wm.key(code, false, now);
}

/// The keys in `events` (code, pressed).
fn keys_of(events: &[WindowEvent]) -> Vec<(u16, bool)> {
    events
        .iter()
        .filter_map(|e| match e {
            WindowEvent::Key { code, pressed, .. } => Some((*code, *pressed)),
            _ => None,
        })
        .collect()
}

#[test]
fn the_media_keys_are_the_players_whatever_has_the_focus() {
    let mut wm = wm();
    let app = desktop(&mut wm);
    let player = wm.create_window(OTHER, spec(WindowKind::Normal, 300, 200), 0).unwrap();
    wm.set_media(OTHER, player, Some(dp::MediaState::Playing), 1).unwrap();
    // Minimised, it hears them all the same.
    wm.minimize(SHELL, player, 2).unwrap();
    assert_eq!(wm.focused(), Some(app));
    sent(&mut wm);
    let codes = [keys::PLAYPAUSE, keys::PLAYCD, keys::PAUSECD, keys::STOPCD, keys::NEXTSONG, keys::PREVIOUSSONG];
    for code in codes {
        media_key(&mut wm, code, 3);
    }
    let events = sent(&mut wm);
    let heard: Vec<WindowEvent> = events.iter().filter(|(to, _)| *to == player).map(|(_, e)| e.clone()).collect();
    assert_eq!(heard, codes.map(|code| WindowEvent::MediaKey { code }));
    assert!(!events.iter().any(|(to, _)| *to == app), "{events:?}");
}

#[test]
fn what_began_playing_last_has_them_else_the_player_in_front_else_the_last_to_play() {
    let mut wm = wm();
    let app = desktop(&mut wm);
    let music = wm.create_window(OTHER, spec(WindowKind::Normal, 300, 200), 0).unwrap();
    let videos = wm.create_window(APP_TOO, spec(WindowKind::Normal, 300, 200), 0).unwrap();
    let (paused, playing) = (Some(dp::MediaState::Paused), Some(dp::MediaState::Playing));
    // Music played and stopped; Videos has a video it has not played.
    wm.set_media(OTHER, music, playing, 1).unwrap();
    wm.set_media(OTHER, music, paused, 2).unwrap();
    wm.set_media(APP_TOO, videos, paused, 3).unwrap();
    wm.activate(APP, app, 4).unwrap();
    assert_eq!(wm.media_window(), Some(music));
    wm.activate(APP_TOO, videos, 5).unwrap();
    assert_eq!(wm.media_window(), Some(videos));
    // What plays has them, whatever is in front: the latest to begin.
    wm.set_media(OTHER, music, playing, 6).unwrap();
    assert_eq!(wm.media_window(), Some(music));
    wm.set_media(APP_TOO, videos, playing, 7).unwrap();
    assert_eq!(wm.media_window(), Some(videos));
    // Saying it again begins nothing.
    wm.set_media(OTHER, music, playing, 8).unwrap();
    assert_eq!(wm.media_window(), Some(videos));
    wm.set_media(APP_TOO, videos, paused, 9).unwrap();
    assert_eq!(wm.media_window(), Some(music));
    // Nothing plays: the player in front, else the last to stop.
    wm.set_media(OTHER, music, paused, 10).unwrap();
    assert_eq!(wm.media_window(), Some(videos));
    wm.activate(APP, app, 11).unwrap();
    assert_eq!(wm.media_window(), Some(music));
}

#[test]
fn with_no_player_the_media_keys_are_keys_of_the_window_in_front() {
    let mut wm = wm();
    let app = desktop(&mut wm);
    media_key(&mut wm, keys::PLAYPAUSE, 1);
    assert_eq!(keys_of(&sent_to(&mut wm, app)), [(keys::PLAYPAUSE, true), (keys::PLAYPAUSE, false)]);
    // A player has them, until it plays nothing.
    let player = wm.create_window(OTHER, spec(WindowKind::Normal, 300, 200), 2).unwrap();
    wm.activate(APP, app, 2).unwrap();
    wm.set_media(OTHER, player, Some(dp::MediaState::Paused), 3).unwrap();
    sent(&mut wm);
    media_key(&mut wm, keys::NEXTSONG, 4);
    assert_eq!(sent(&mut wm), [(player, WindowEvent::MediaKey { code: keys::NEXTSONG })]);
    wm.set_media(OTHER, player, None, 5).unwrap();
    media_key(&mut wm, keys::NEXTSONG, 6);
    assert_eq!(keys_of(&sent_to(&mut wm, app)), [(keys::NEXTSONG, true), (keys::NEXTSONG, false)]);
    // Or goes.
    wm.set_media(OTHER, player, Some(dp::MediaState::Playing), 7).unwrap();
    wm.destroy(OTHER, player, 8).unwrap();
    sent(&mut wm);
    media_key(&mut wm, keys::STOPCD, 9);
    assert_eq!(keys_of(&sent_to(&mut wm, app)), [(keys::STOPCD, true), (keys::STOPCD, false)]);
}

#[test]
fn a_press_that_went_to_the_player_is_released_nowhere() {
    let mut wm = wm();
    let app = desktop(&mut wm);
    wm.set_media(APP, app, Some(dp::MediaState::Playing), 1).unwrap();
    wm.key(keys::PLAYPAUSE, true, 2);
    // It stops being a player while the key is down.
    wm.set_media(APP, app, None, 3).unwrap();
    wm.key(keys::PLAYPAUSE, false, 4);
    assert_eq!(sent_to(&mut wm, app), [WindowEvent::MediaKey { code: keys::PLAYPAUSE }]);
}

#[test]
fn only_a_clients_own_normal_windows_play_media() {
    let mut wm = wm();
    let app = desktop(&mut wm);
    let playing = Some(dp::MediaState::Playing);
    assert_eq!(wm.set_media(OTHER, app, playing, 1), Err(DisplayError::NoSuchWindow));
    assert_eq!(wm.set_media(SHELL, taskbar(&wm), playing, 1), Err(DisplayError::Invalid));
    assert_eq!(wm.media_window(), None);
}

#[test]
fn alt_f4_twice_closes_a_client_that_does_not_answer() {
    let mut wm = wm();
    let id = desktop(&mut wm);
    chord(&mut wm, keys::LEFTALT, keys::F4, 1);
    assert!(sent_to(&mut wm, id).contains(&WindowEvent::CloseRequested {}));
    wm.check_liveness(1 + UNRESPONSIVE_NS);
    assert!(wm.unresponsive(id));
    wm.take_damage();
    chord(&mut wm, keys::LEFTALT, keys::F4, 2 + UNRESPONSIVE_NS);
    assert_eq!(wm.take_dropped(), [APP]);
    assert!(wm.window(id).is_none());
    // The focus goes to what is left: the shell's surfaces take none.
    assert_eq!(wm.focused(), None);
}

// ---- focus -------------------------------------------------------------------------------

#[test]
fn closing_the_focused_window_focuses_the_one_below() {
    let mut wm = wm();
    let below = desktop(&mut wm);
    let top = wm.create_window(OTHER, spec(WindowKind::Normal, 300, 200), 0).unwrap();
    assert_eq!(wm.focused(), Some(top));
    wm.destroy(OTHER, top, 1).unwrap();
    // At once, while it fades out.
    assert_eq!(wm.focused(), Some(below));
    assert!(wm.window(top).is_some_and(|w| w.closing));
    wm.advance(1_000_000_000);
    assert!(wm.window(top).is_none());
    assert!(wm.take_destroyed().contains(&top));
}

#[test]
fn a_minimised_windows_popups_go_with_it() {
    let mut wm = wm();
    let id = desktop(&mut wm);
    let menu = wm.create_window(APP, spec(WindowKind::Popup, 200, 300), 0).unwrap();
    wm.minimize(SHELL, id, 1).unwrap();
    assert!(wm.window(menu).unwrap().dismissed);
    assert_ne!(wm.focused(), Some(menu));
}

#[test]
fn dragging_a_window_to_the_left_edge_snaps_it() {
    let mut wm = wm();
    let id = desktop(&mut wm);
    let t = wm.window(id).unwrap().title_rect();
    wm.pointer_moved(t.x + 100, t.y + 10);
    wm.pointer_button(0, true, 0);
    wm.pointer_moved(0, 300);
    let area = wm.work_area();
    let left = Rect::new(area.x, area.y, area.w / 2, area.h);
    assert_eq!(wm.snap_preview(), Some((id, left)));
    wm.pointer_button(0, false, 1);
    let w = wm.window(id).unwrap();
    assert_eq!(
        (w.client_rect, w.snapped),
        (Rect::new(0, TITLE_HEIGHT, left.w, left.h - TITLE_HEIGHT), Some(crate::window::Snap::Left))
    );
    // Dragged away again, it has its size back.
    let t = w.title_rect();
    let before = wm.window(id).unwrap().restore_rect;
    wm.pointer_moved(t.x + 50, t.y + 10);
    wm.pointer_button(0, true, 2);
    wm.pointer_moved(t.x + 300, t.y + 200);
    let w = wm.window(id).unwrap();
    assert_eq!((w.client_rect.w, w.client_rect.h, w.snapped), (before.w, before.h, None));
}

#[test]
fn applications_cannot_leave_the_shell_without_windows() {
    let mut wm = Wm::<()>::new(SCREEN);
    wm.connect(SHELL, identity("shell", true, 10), 0).unwrap();
    // As many applications as it takes to fill the window system.
    let processes = limits::WINDOWS_MAX / limits::WINDOWS_PER_PROCESS;
    for p in 0..processes as u64 {
        let key = 1000 + p;
        wm.connect(key, identity("app", false, 1000 + p), 0).unwrap();
        for _ in 0..limits::WINDOWS_PER_PROCESS {
            wm.create_window(key, spec(WindowKind::Borderless, 10, 10), 0).unwrap();
        }
    }
    wm.connect(9999, identity("late", false, 9999), 0).unwrap();
    assert_eq!(wm.create_window(9999, spec(WindowKind::Normal, 10, 10), 0), Err(DisplayError::NoMemory));
    assert!(wm.create_window(SHELL, spec(WindowKind::Notification, 10, 10), 0).is_ok());
}

// ---- the lock ------------------------------------------------------------------------------

/// A lock screen of the lock service's, drawn: its id.
fn lock_screen(wm: &mut Wm<()>) -> u32 {
    let id = wm.create_window(LOCK, spec(WindowKind::Lock, 1280, 800), 0).unwrap();
    draw(wm, LOCK, id, 1280, 800);
    id
}

/// The windows on the screen, bottom to top.
fn shown(wm: &Wm<()>) -> Vec<u32> {
    wm.paint_order().iter().copied().filter(|id| wm.window(*id).is_some_and(|w| wm.shown(w))).collect()
}

#[test]
fn only_the_lock_service_draws_lock_screens_and_unlocks() {
    let mut wm = wm();
    for client in [APP, SHELL, AGENT, LOCK_IMPOSTOR] {
        assert_eq!(wm.create_window(client, spec(WindowKind::Lock, 1280, 800), 0), Err(DisplayError::Denied));
    }
    wm.lock(SHELL, 0).unwrap();
    for client in [APP, SHELL, AGENT, LOCK_IMPOSTOR] {
        assert_eq!(wm.unlock(client, 1), Err(DisplayError::Denied));
    }
    assert!(wm.locked());
    // A lock screen covers the screen, whatever size it asks for.
    let id = wm.create_window(LOCK, spec(WindowKind::Lock, 100, 100), 1).unwrap();
    assert_eq!(wm.window(id).unwrap().client_rect, SCREEN);
    assert_eq!(wm.unlock(LOCK, 2), Ok(()));
    assert!(!wm.locked());
}

#[test]
fn the_system_locks_the_screen_and_applications_do_not() {
    for client in [SHELL, AGENT, LOCK] {
        let mut wm = wm();
        assert_eq!(wm.lock(client, 0), Ok(()));
        assert!(wm.locked());
    }
    let mut wm = wm();
    for client in [APP, OTHER, IMPOSTOR, LOCK_IMPOSTOR] {
        assert_eq!(wm.lock(client, 0), Err(DisplayError::Denied));
    }
    assert!(!wm.locked());
    // The system's services watch the lock; applications do not.
    assert_eq!(wm.may_watch_lock(AGENT), Ok(()));
    assert_eq!(wm.may_watch_lock(LOCK), Ok(()));
    assert_eq!(wm.may_watch_lock(APP), Err(DisplayError::Denied));
    assert_eq!(wm.may_watch_lock(LOCK_IMPOSTOR), Err(DisplayError::Denied));
}

#[test]
fn a_locked_screen_shows_the_lock_screen_alone() {
    let mut wm = wm();
    let app = desktop(&mut wm);
    draw(&mut wm, APP, app, 600, 400);
    wm.advance(1_000_000_000);
    assert!(shown(&wm).contains(&app));
    let c = wm.window(app).unwrap().client_rect;
    // The window hides the desktop below it (but for its rounded corners).
    let inside = Rect::new(c.x, c.y, c.w, c.h / 2);
    assert!(wm.covering(inside).is_some());
    wm.take_damage();
    wm.lock(SHELL, 1).unwrap();
    // At once: the whole screen is drawn again, from the backdrop.
    assert!(wm.take_damage().iter().any(|r| r.contains_rect(&SCREEN)));
    assert!(shown(&wm).is_empty());
    assert_eq!(wm.covering(inside), None);
    assert!(!wm.screen_drawn());
    let lock = lock_screen(&mut wm);
    assert_eq!(shown(&wm), [lock]);
    assert!(wm.screen_drawn());
    // The pointer reaches it alone, and so does the wheel.
    assert_eq!(wm.window_at(c.x + 5, c.y + 5).map(|(id, _)| id), Some(lock));
    sent(&mut wm);
    wm.pointer_moved(c.x + 5, c.y + 5);
    wm.scroll(0, 1);
    assert!(sent(&mut wm).iter().all(|(to, _)| *to == lock));
    wm.unlock(LOCK, 2).unwrap();
    assert!(shown(&wm).contains(&app));
}

#[test]
fn a_locked_screen_hears_the_keyboard_alone() {
    let mut wm = wm();
    let app = desktop(&mut wm);
    wm.lock(SHELL, 1).unwrap();
    assert!(sent_to(&mut wm, app).contains(&WindowEvent::Focus { focused: false }));
    let lock = lock_screen(&mut wm);
    assert_eq!(wm.focused(), Some(lock));
    sent(&mut wm);
    wm.key(keys::A, true, 2);
    wm.key(keys::A, false, 2);
    let events = sent(&mut wm);
    assert!(events.iter().all(|(to, _)| *to == lock));
    assert!(events.iter().any(|(_, e)| matches!(e, WindowEvent::Key { code: keys::A, pressed: true, .. })));
    // The window system's shortcuts do nothing: no switcher, no closing,
    // no desktop, and the shell hears neither Super nor Super+Space.
    chord(&mut wm, keys::LEFTALT, keys::TAB, 3);
    assert!(wm.switcher().is_none());
    chord(&mut wm, keys::LEFTALT, keys::F4, 4);
    chord(&mut wm, keys::LEFTMETA, keys::SPACE, 5);
    chord(&mut wm, keys::LEFTMETA, keys::D, 6);
    chord(&mut wm, keys::LEFTMETA, keys::L, 7);
    wm.key(keys::LEFTMETA, true, 8);
    wm.key(keys::LEFTMETA, false, 8);
    let events = sent(&mut wm);
    assert!(events.iter().all(|(to, _)| *to == lock), "{events:?}");
    assert!(!events.iter().any(|(_, e)| matches!(
        e,
        WindowEvent::CloseRequested {} | WindowEvent::StartMenuKey {} | WindowEvent::AgentKey {}
    )));
    assert_eq!(wm.window(app).unwrap().state, WindowState::Normal);
}

#[test]
fn a_locked_screen_hears_the_volume_keys_as_keys() {
    let mut wm = wm();
    desktop(&mut wm);
    let shell = taskbar(&wm);
    wm.lock(SHELL, 1).unwrap();
    let lock = lock_screen(&mut wm);
    sent(&mut wm);
    wm.key(keys::VOLUMEDOWN, true, 2);
    let mut events = sent(&mut wm);
    let due = wm.repeat_deadline().unwrap();
    wm.repeat(due);
    wm.key(keys::VOLUMEDOWN, false, due);
    wm.key(keys::MUTE, true, due);
    wm.key(keys::MUTE, false, due);
    events.extend(sent(&mut wm));
    assert!(events.iter().all(|(to, _)| *to == lock), "{events:?}");
    let heard: Vec<(u16, bool, bool)> = events
        .iter()
        .filter_map(|(_, e)| match e {
            WindowEvent::Key { code, pressed, repeat, .. } => Some((*code, *pressed, *repeat)),
            _ => None,
        })
        .collect();
    assert_eq!(
        heard,
        [
            (keys::VOLUMEDOWN, true, false),
            (keys::VOLUMEDOWN, true, true),
            (keys::VOLUMEDOWN, false, false),
            (keys::MUTE, true, false),
            (keys::MUTE, false, false),
        ]
    );
    // Unlocked, the shell hears them again.
    wm.unlock(LOCK, due + 1).unwrap();
    sent(&mut wm);
    wm.key(keys::MUTE, true, due + 2);
    assert_eq!(sent_to(&mut wm, shell), [volume_key(keys::MUTE, false, 0)]);
}

#[test]
fn a_locked_screen_leaves_the_media_keys_to_the_player() {
    let mut wm = wm();
    let app = desktop(&mut wm);
    wm.set_media(APP, app, Some(dp::MediaState::Playing), 1).unwrap();
    wm.lock(SHELL, 2).unwrap();
    let lock = lock_screen(&mut wm);
    sent(&mut wm);
    media_key(&mut wm, keys::PLAYPAUSE, 3);
    assert_eq!(sent(&mut wm), [(app, WindowEvent::MediaKey { code: keys::PLAYPAUSE })]);
    // With no player they are nobody's, and the lock screen hears its other
    // keys.
    wm.set_media(APP, app, None, 4).unwrap();
    media_key(&mut wm, keys::PLAYPAUSE, 5);
    wm.key(keys::A, true, 6);
    assert_eq!(keys_of(&sent_to(&mut wm, lock)), [(keys::A, true)]);
}

#[test]
fn super_l_locks_the_screen() {
    let mut wm = wm();
    let app = desktop(&mut wm);
    chord(&mut wm, keys::LEFTMETA, keys::L, 1);
    assert!(wm.locked());
    assert_eq!(wm.focused(), None);
    // The press was the window system's, not the application's.
    let events = sent_to(&mut wm, app);
    assert!(!events.iter().any(|e| matches!(e, WindowEvent::Key { code: keys::L, .. })), "{events:?}");
}

#[test]
fn nothing_takes_the_focus_from_the_lock_screen() {
    let mut wm = wm();
    let app = desktop(&mut wm);
    wm.lock(SHELL, 1).unwrap();
    let lock = lock_screen(&mut wm);
    // Not the shell activating a window, a window opening, nor a popup.
    wm.activate(SHELL, app, 2).unwrap();
    let other = wm.create_window(OTHER, spec(WindowKind::Normal, 300, 200), 3).unwrap();
    assert_eq!(wm.create_window(OTHER, spec(WindowKind::Popup, 100, 100), 4), Err(DisplayError::Denied));
    assert_eq!(wm.focused(), Some(lock));
    // Nor a click where a window is.
    let c = wm.window(other).unwrap().client_rect;
    wm.pointer_moved(c.x + 10, c.y + 10);
    wm.pointer_button(0, true, 5);
    wm.pointer_button(0, false, 6);
    assert_eq!(wm.focused(), Some(lock));
    // Applications cannot reach the clipboard meanwhile.
    assert_eq!(wm.clipboard(APP), Err(DisplayError::Denied));
    assert_eq!(wm.set_clipboard(OTHER, "typed".into()), Err(DisplayError::Denied));
}

#[test]
fn unlocking_gives_the_keyboard_back() {
    let mut wm = wm();
    let app = desktop(&mut wm);
    let popup = wm.create_window(APP, spec(WindowKind::Popup, 200, 300), 0).unwrap();
    wm.lock(AGENT, 1).unwrap();
    // The popup went with the focus.
    assert!(wm.window(popup).unwrap().dismissed);
    let lock = lock_screen(&mut wm);
    wm.unlock(LOCK, 2).unwrap();
    assert_eq!(wm.focused(), Some(app));
    // The lock screen is drawn (fading out) until its service closes it.
    assert!(wm.window(lock).is_some_and(|w| wm.shown(w)));
    wm.destroy(LOCK, lock, 3).unwrap();
    assert_eq!(wm.focused(), Some(app));
}

#[test]
fn the_lock_outlasts_its_screen() {
    let mut wm = wm();
    let app = desktop(&mut wm);
    wm.lock(SHELL, 1).unwrap();
    lock_screen(&mut wm);
    // The lock service crashes: the screen stays locked, showing nothing
    // but the backdrop, and the keyboard is nobody's.
    wm.disconnect(LOCK);
    assert!(wm.locked() && wm.focused().is_none());
    assert!(shown(&wm).is_empty() && !wm.screen_drawn());
    let c = wm.window(app).unwrap().client_rect;
    assert_eq!(wm.window_at(c.x + 5, c.y + 5), None);
    // Started again, its new screen has the keyboard.
    wm.connect(LOCK, identity("lock", true, 17), 2).unwrap();
    let lock = lock_screen(&mut wm);
    assert_eq!(wm.focused(), Some(lock));
    wm.unlock(LOCK, 3).unwrap();
    assert_eq!(wm.focused(), Some(app));
}

#[test]
fn a_window_system_started_locked_shows_nothing_until_it_is_unlocked() {
    let mut wm = wm();
    wm.lock_at_start();
    let back = wm.create_window(SHELL, spec(WindowKind::Desktop, 1280, 800), 0).unwrap();
    let bar = wm.create_window(SHELL, spec_at(WindowKind::Panel, Rect::new(0, 752, 1280, 48)), 0).unwrap();
    draw(&mut wm, SHELL, back, 1280, 800);
    draw(&mut wm, SHELL, bar, 1280, 48);
    // The desktop has drawn itself, but what the screen shows has not.
    assert!(wm.desktop_drawn() && !wm.screen_drawn());
    assert!(shown(&wm).is_empty());
    lock_screen(&mut wm);
    assert!(wm.screen_drawn());
    wm.unlock(LOCK, 1).unwrap();
    assert!(wm.screen_drawn() && shown(&wm).contains(&back));
}

#[test]
fn locking_ends_a_move_and_the_switcher() {
    let mut wm = wm();
    let id = desktop(&mut wm);
    let t = wm.window(id).unwrap().title_rect();
    let before = wm.window(id).unwrap().client_rect;
    wm.pointer_moved(t.x + 100, t.y + 10);
    wm.pointer_button(0, true, 0);
    wm.lock(SHELL, 1).unwrap();
    wm.pointer_moved(t.x + 400, t.y + 300);
    wm.pointer_button(0, false, 2);
    assert_eq!(wm.window(id).unwrap().client_rect, before);
    wm.unlock(LOCK, 3).unwrap();
    wm.create_window(OTHER, spec(WindowKind::Normal, 300, 200), 4).unwrap();
    wm.key(keys::LEFTALT, true, 5);
    wm.key(keys::TAB, true, 5);
    assert!(wm.switcher().is_some());
    wm.lock(AGENT, 6).unwrap();
    assert!(wm.switcher().is_none());
    // Alt's release, after unlocking, chooses nothing either.
    wm.unlock(LOCK, 7).unwrap();
    let focused = wm.focused();
    wm.key(keys::LEFTALT, false, 8);
    assert_eq!(wm.focused(), focused);
}

#[test]
fn windows_behind_the_lock_wait_for_their_frames() {
    let mut wm = wm();
    let app = desktop(&mut wm);
    draw(&mut wm, APP, app, 600, 400);
    wm.frames_done(10, 16);
    assert!(sent_to(&mut wm, app).contains(&WindowEvent::FrameDone { shown: 0, seen_ns: 10, period_ns: 16 }));
    wm.lock(SHELL, 1).unwrap();
    let lock = lock_screen(&mut wm);
    wm.take_damage();
    // Its frames go unseen: not composed, not acknowledged.
    wm.present(APP, app, 1, Vec::new(), Vec::new(), Vec::new()).unwrap();
    wm.frames_done(20, 16);
    assert!(!sent_to(&mut wm, app).iter().any(|e| matches!(e, WindowEvent::FrameDone { .. })));
    // The lock screen's are.
    wm.present(LOCK, lock, 1, Vec::new(), Vec::new(), Vec::new()).unwrap();
    wm.frames_done(30, 16);
    assert!(sent_to(&mut wm, lock).iter().any(|e| matches!(e, WindowEvent::FrameDone { .. })));
    // Unlocked, the window's frame is acknowledged with the next.
    wm.unlock(LOCK, 2).unwrap();
    wm.frames_done(40, 16);
    assert!(sent_to(&mut wm, app).contains(&WindowEvent::FrameDone { shown: 1, seen_ns: 40, period_ns: 16 }));
}

// ---- the idle lock -------------------------------------------------------------------------

/// A second, in the window manager's time (ns).
const S: u64 = 1_000_000_000;

#[test]
fn only_the_lock_service_sets_the_idle_timeout() {
    let mut wm = wm();
    for client in [SHELL, AGENT, APP, LOCK_IMPOSTOR] {
        assert_eq!(wm.set_idle_timeout(client, 60), Err(DisplayError::Denied));
    }
    // Until it does, the screen never locks for want of input.
    assert_eq!(wm.idle_deadline(), None);
    assert!(!wm.check_idle(1000 * S) && !wm.locked());
    wm.input(MOUSE, InputEvent::Motion { dx: 1, dy: 0 }, 1000 * S);
    assert_eq!(wm.set_idle_timeout(LOCK, 60), Ok(()));
    assert_eq!(wm.idle_deadline(), Some(1060 * S));
    // Set again (the lock service reconnected), it counts from the same
    // input: a service that restarts does not hold the lock off.
    wm.set_idle_timeout(LOCK, 300).unwrap();
    assert_eq!(wm.idle_deadline(), Some(1300 * S));
    // 0: never.
    wm.set_idle_timeout(LOCK, 0).unwrap();
    assert_eq!(wm.idle_deadline(), None);
    assert!(!wm.check_idle(5000 * S) && !wm.locked());
}

#[test]
fn the_screen_locks_once_no_input_has_come_for_the_idle_timeout() {
    let mut wm = wm();
    let app = desktop(&mut wm);
    wm.set_idle_timeout(LOCK, 60).unwrap();
    // Every kind of input starts the time again.
    let events = [
        InputEvent::Key { code: keys::A, pressed: true },
        InputEvent::Key { code: keys::A, pressed: false },
        InputEvent::Motion { dx: 3, dy: 0 },
        InputEvent::Absolute { x: 10, y: 10, max_x: 1280, max_y: 800 },
        InputEvent::Button { button: 0, pressed: true },
        InputEvent::Button { button: 0, pressed: false },
        InputEvent::Scroll { dx: 0, dy: 1 },
    ];
    let mut t = 0;
    for ev in events {
        t += 50 * S;
        assert!(!wm.check_idle(t), "{ev:?}");
        wm.input(MOUSE, ev, t);
        assert_eq!(wm.idle_deadline(), Some(t + 60 * S));
    }
    sent(&mut wm);
    assert!(!wm.check_idle(t + 60 * S - 1) && !wm.locked());
    assert!(wm.check_idle(t + 60 * S));
    assert!(wm.locked());
    // As any lock does, it takes the keyboard from the application.
    assert!(sent_to(&mut wm, app).contains(&WindowEvent::Focus { focused: false }));
    // While it is locked, there is nothing to wait for.
    assert_eq!(wm.idle_deadline(), None);
    assert!(!wm.check_idle(t + 1000 * S));
}

#[test]
fn unlocking_starts_the_idle_time_again() {
    let mut wm = wm();
    desktop(&mut wm);
    wm.set_idle_timeout(LOCK, 60).unwrap();
    chord(&mut wm, keys::LEFTMETA, keys::L, 10 * S);
    lock_screen(&mut wm);
    // Long after the last key, the user unlocks: the time counts from then.
    wm.unlock(LOCK, 500 * S).unwrap();
    assert_eq!(wm.idle_deadline(), Some(560 * S));
    assert!(!wm.check_idle(559 * S));
    assert!(wm.check_idle(560 * S) && wm.locked());
}

#[test]
fn a_window_keeps_the_screen_awake_while_its_client_asks() {
    let mut wm = wm();
    let app = desktop(&mut wm);
    draw(&mut wm, APP, app, 600, 400);
    wm.set_idle_timeout(LOCK, 60).unwrap();
    // A client's own normal and borderless windows only.
    assert_eq!(wm.keep_awake(OTHER, app, true), Err(DisplayError::NoSuchWindow));
    let popup = wm.create_window(APP, spec(WindowKind::Popup, 100, 100), 0).unwrap();
    assert_eq!(wm.keep_awake(APP, popup, true), Err(DisplayError::Invalid));
    wm.destroy(APP, popup, 0).unwrap();
    let borderless = wm.create_window(OTHER, spec(WindowKind::Borderless, 100, 100), 0).unwrap();
    assert_eq!(wm.keep_awake(OTHER, borderless, true), Ok(()));
    wm.keep_awake(OTHER, borderless, false).unwrap();
    // A video plays for ten minutes, nothing pressed: the screen stays
    // awake.
    assert_eq!(wm.keep_awake(APP, app, true), Ok(()));
    assert!(wm.kept_awake());
    assert_eq!(wm.idle_deadline(), None);
    assert!(!wm.check_idle(600 * S) && !wm.locked());
    // It ends: the time is due at once, to note when, and counts whole
    // from then.
    wm.keep_awake(APP, app, false).unwrap();
    assert!(!wm.kept_awake());
    assert_eq!(wm.idle_deadline(), Some(0));
    assert!(!wm.check_idle(601 * S));
    assert_eq!(wm.idle_deadline(), Some(661 * S));
    assert!(!wm.check_idle(660 * S) && !wm.locked());
    assert!(wm.check_idle(661 * S) && wm.locked());
}

#[test]
fn a_window_that_cannot_be_seen_does_not_keep_the_screen_awake() {
    let mut wm = wm();
    let app = desktop(&mut wm);
    draw(&mut wm, APP, app, 600, 400);
    wm.set_idle_timeout(LOCK, 60).unwrap();
    wm.keep_awake(APP, app, true).unwrap();
    // Minimised, it is not seen; restored, it is again.
    wm.minimize(SHELL, app, S).unwrap();
    assert!(!wm.kept_awake());
    assert!(!wm.check_idle(2 * S));
    wm.activate(APP, app, 3 * S).unwrap();
    assert!(wm.kept_awake());
    // A window over part of it leaves it seen ...
    let small = wm.create_window(OTHER, spec(WindowKind::Normal, 200, 100), 4 * S).unwrap();
    draw(&mut wm, OTHER, small, 200, 100);
    wm.advance(10 * S);
    assert!(wm.kept_awake());
    // ... one that hides all of it does not.
    let big = wm.create_window(OTHER, spec(WindowKind::Normal, 600, 400), 11 * S).unwrap();
    wm.arrange(SHELL, big, dp::arrangement::MAXIMIZE, 11 * S).unwrap();
    let c = wm.window(big).unwrap().client_rect;
    draw(&mut wm, OTHER, big, c.w as u32, c.h as u32);
    wm.advance(20 * S);
    assert!(!wm.kept_awake());
    // It goes: the window is seen again, until it closes.
    wm.destroy(OTHER, big, 21 * S).unwrap();
    wm.advance(30 * S);
    assert!(wm.kept_awake());
    assert!(!wm.check_idle(90 * S));
    wm.destroy(APP, app, 100 * S).unwrap();
    assert!(!wm.kept_awake());
    // The compositor's next look notes it, and the time counts from then.
    assert!(!wm.check_idle(100 * S));
    assert!(!wm.check_idle(159 * S));
    assert!(wm.check_idle(160 * S) && wm.locked());
}

#[test]
fn only_the_agent_says_the_user_is_there() {
    let mut wm = wm();
    desktop(&mut wm);
    wm.set_idle_timeout(LOCK, 60).unwrap();
    wm.input(MOUSE, InputEvent::Motion { dx: 1, dy: 0 }, 10 * S);
    // Not the shell, the lock service, applications, nor one named like
    // the agent: the time counts on from the input.
    let named_like_the_agent = 9;
    wm.connect(named_like_the_agent, identity("agent", false, 17), 0).unwrap();
    for client in [SHELL, LOCK, APP, IMPOSTOR, LOCK_IMPOSTOR, named_like_the_agent] {
        assert_eq!(wm.user_active(client, 50 * S), Err(DisplayError::Denied));
    }
    assert_eq!(wm.idle_deadline(), Some(70 * S));
    // The agent's word starts it again, as input does ...
    assert_eq!(wm.user_active(AGENT, 50 * S), Ok(()));
    assert_eq!(wm.idle_deadline(), Some(110 * S));
    assert!(!wm.check_idle(109 * S) && !wm.locked());
    // ... and never moves it back.
    wm.input(MOUSE, InputEvent::Motion { dx: 1, dy: 0 }, 80 * S);
    wm.user_active(AGENT, 60 * S).unwrap();
    assert_eq!(wm.idle_deadline(), Some(140 * S));
    assert!(wm.check_idle(140 * S) && wm.locked());
    // Locked, it does nothing: the screen stays locked, and the time
    // starts again only as the user unlocks it.
    lock_screen(&mut wm);
    assert_eq!(wm.user_active(AGENT, 150 * S), Ok(()));
    assert!(wm.locked());
    assert_eq!(wm.idle_deadline(), None);
    wm.unlock(LOCK, 300 * S).unwrap();
    assert_eq!(wm.idle_deadline(), Some(360 * S));
}

#[test]
fn full_screen_alone_does_not_keep_the_screen_awake() {
    let mut wm = wm();
    let app = desktop(&mut wm);
    draw(&mut wm, APP, app, 600, 400);
    wm.set_window_state(APP, app, WindowState::Fullscreen, 0).unwrap();
    wm.set_idle_timeout(LOCK, 60).unwrap();
    // A film paused full screen, or a picture: the screen locks all the
    // same.
    assert!(!wm.kept_awake());
    assert!(wm.check_idle(60 * S) && wm.locked());
}

// ---- the screensaver -----------------------------------------------------------------------

/// A screensaver window of its service's, drawn: its id.
fn saver_screen(wm: &mut Wm<()>, now: u64) -> u32 {
    let id = wm.create_window(SAVER, spec(WindowKind::Saver, 1280, 800), now).unwrap();
    draw(wm, SAVER, id, 1280, 800);
    id
}

/// The screensaver, set to come on after a minute, on at `now` (the
/// minute since the last input up) with its window drawn and faded in:
/// the window, and when it had faded in.
fn saver_faded_in(wm: &mut Wm<()>, now: u64) -> (u32, u64) {
    wm.set_saver_timeout(SAVER, 60).unwrap();
    wm.input(MOUSE, InputEvent::Motion { dx: 1, dy: 0 }, now - 60 * S);
    assert!(wm.check_saver(now));
    let saver = saver_screen(wm, now);
    wm.advance(now);
    wm.advance(now + FADE_IN_NS);
    assert!(wm.saver_covers());
    (saver, now + FADE_IN_NS)
}

#[test]
fn only_the_screensaver_service_shows_the_screensaver() {
    let mut wm = wm();
    for client in [APP, SHELL, AGENT, LOCK, SAVER_IMPOSTOR] {
        assert_eq!(wm.create_window(client, spec(WindowKind::Saver, 1280, 800), 0), Err(DisplayError::Denied));
        assert_eq!(wm.set_saver_timeout(client, 60), Err(DisplayError::Denied));
        assert_eq!(wm.start_saver(client, 0), Err(DisplayError::Denied));
        assert_eq!(wm.stop_saver(client, 0), Err(DisplayError::Denied));
        assert_eq!(wm.may_watch_saver(client), Err(DisplayError::Denied));
    }
    assert!(wm.saver().is_none());
    // Its windows cover the screen, whatever size they ask for, and take
    // neither the focus nor the pointer.
    let app = desktop(&mut wm);
    let id = wm.create_window(SAVER, spec(WindowKind::Saver, 100, 100), 0).unwrap();
    assert_eq!(wm.window(id).unwrap().client_rect, SCREEN);
    assert_eq!(wm.focused(), Some(app));
    assert_eq!(wm.may_watch_saver(SAVER), Ok(()));
    // Not shown until it comes on.
    draw(&mut wm, SAVER, id, 1280, 800);
    assert!(!shown(&wm).contains(&id));
    assert_eq!(wm.start_saver(SAVER, 1), Ok(()));
    assert!(wm.saver_on() && shown(&wm).contains(&id));
    assert_eq!(wm.window_at(640, 400).map(|(w, _)| w), Some(app));
    assert_eq!(wm.focused(), Some(app));
    assert_eq!(wm.stop_saver(SAVER, 2), Ok(()));
    assert!(!wm.saver_on());
}

#[test]
fn the_screensaver_comes_on_once_no_input_has_come_for_its_timeout() {
    let mut wm = wm();
    desktop(&mut wm);
    // Until its service sets the time, it never comes on.
    assert_eq!(wm.saver_deadline(), None);
    assert!(!wm.check_saver(1000 * S));
    wm.input(MOUSE, InputEvent::Motion { dx: 1, dy: 0 }, 1000 * S);
    wm.set_saver_timeout(SAVER, 60).unwrap();
    assert_eq!(wm.saver_deadline(), Some(1060 * S));
    // Input starts the time again, and setting it again does not.
    wm.input(MOUSE, InputEvent::Key { code: keys::A, pressed: true }, 1030 * S);
    wm.input(MOUSE, InputEvent::Key { code: keys::A, pressed: false }, 1030 * S);
    wm.set_saver_timeout(SAVER, 60).unwrap();
    assert_eq!(wm.saver_deadline(), Some(1090 * S));
    assert!(!wm.check_saver(1090 * S - 1) && !wm.saver_on());
    assert!(wm.check_saver(1090 * S));
    assert!(wm.saver_on());
    // On, there is nothing to wait for.
    assert_eq!(wm.saver_deadline(), None);
    assert!(!wm.check_saver(2000 * S));
    // 0: never.
    let mut wm = self::wm();
    wm.set_saver_timeout(SAVER, 0).unwrap();
    assert_eq!(wm.saver_deadline(), None);
    assert!(!wm.check_saver(5000 * S) && !wm.saver_on());
}

#[test]
fn a_window_kept_awake_keeps_the_screensaver_off() {
    let mut wm = wm();
    let app = desktop(&mut wm);
    draw(&mut wm, APP, app, 600, 400);
    wm.set_saver_timeout(SAVER, 60).unwrap();
    wm.keep_awake(APP, app, true).unwrap();
    assert_eq!(wm.saver_deadline(), None);
    assert!(!wm.check_saver(600 * S) && !wm.saver_on());
    // The video ends: the time counts whole from then.
    wm.keep_awake(APP, app, false).unwrap();
    assert_eq!(wm.saver_deadline(), Some(0));
    assert!(!wm.check_saver(601 * S));
    assert_eq!(wm.saver_deadline(), Some(661 * S));
    assert!(!wm.check_saver(660 * S));
    assert!(wm.check_saver(661 * S) && wm.saver_on());
}

#[test]
fn the_screensaver_fades_in_from_its_first_frame_and_then_hides_everything() {
    let mut wm = wm();
    let app = desktop(&mut wm);
    draw(&mut wm, APP, app, 600, 400);
    wm.set_saver_timeout(SAVER, 60).unwrap();
    assert!(wm.check_saver(60 * S));
    // Nothing of it until it has drawn itself, however long that takes.
    wm.advance(61 * S);
    assert_eq!(wm.saver_opacity(70 * S), 0.0);
    assert!(!wm.animating());
    let saver = saver_screen(&mut wm, 70 * S);
    wm.advance(71 * S);
    assert_eq!(wm.saver_opacity(71 * S), 0.0);
    assert!(wm.animating());
    let half = wm.saver_opacity(71 * S + FADE_IN_NS / 2);
    assert!(half > 0.3 && half < 0.7, "{half}");
    // Fading, it hides nothing; the window behind is drawn under it (but
    // for its rounded corners).
    let c = wm.window(app).unwrap().client_rect;
    let inside = Rect::new(c.x, c.y, c.w, c.h / 2);
    assert_eq!(wm.covering(inside), wm.paint_order().iter().position(|&id| id == app));
    wm.take_damage();
    wm.advance(71 * S + FADE_IN_NS / 2);
    assert!(wm.take_damage().iter().any(|r| r.contains_rect(&SCREEN)));
    // Faded in, it alone is shown: the windows behind are neither drawn
    // nor told that their frames were shown.
    wm.advance(71 * S + FADE_IN_NS);
    assert!(wm.saver_covers() && !wm.animating());
    assert_eq!(wm.saver_opacity(80 * S), 1.0);
    assert_eq!(shown(&wm), [saver]);
    assert_eq!(wm.covering(SCREEN), wm.paint_order().iter().position(|&id| id == saver));
    sent(&mut wm);
    wm.present(APP, app, 1, Vec::new(), Vec::new(), Vec::new()).unwrap();
    wm.present(SAVER, saver, 1, Vec::new(), Vec::new(), Vec::new()).unwrap();
    wm.frames_done(80 * S, 16);
    let acknowledged: Vec<u32> = sent(&mut wm)
        .into_iter()
        .filter(|(_, e)| matches!(e, WindowEvent::FrameDone { .. }))
        .map(|(id, _)| id)
        .collect();
    assert_eq!(acknowledged, [saver]);
    // It ends: the window is shown again, and hears of its frame.
    wm.input(MOUSE, InputEvent::Key { code: keys::A, pressed: true }, 81 * S);
    wm.frames_done(81 * S, 16);
    assert!(sent_to(&mut wm, app).iter().any(|e| matches!(e, WindowEvent::FrameDone { .. })));
}

#[test]
fn the_screensaver_leaves_everything_as_it_was() {
    let mut wm = wm();
    let app = desktop(&mut wm);
    let popup = wm.create_window(APP, spec(WindowKind::Popup, 200, 300), 0).unwrap();
    assert_eq!(wm.focused(), Some(popup));
    sent(&mut wm);
    saver_faded_in(&mut wm, 100 * S);
    // The keyboard stays where it was, and the popup open.
    assert_eq!(wm.focused(), Some(popup));
    assert!(!wm.window(popup).unwrap().dismissed);
    assert!(!sent(&mut wm).iter().any(|(_, e)| matches!(e, WindowEvent::Focus { .. })));
    wm.input(MOUSE, InputEvent::Key { code: keys::ESC, pressed: true }, 200 * S);
    wm.input(MOUSE, InputEvent::Key { code: keys::ESC, pressed: false }, 200 * S);
    assert_eq!(wm.focused(), Some(popup));
    assert!(!wm.window(popup).unwrap().dismissed);
    // The key that ended it was nobody's.
    assert!(keys_of(&sent_to(&mut wm, popup)).is_empty());
    assert!(keys_of(&sent_to(&mut wm, app)).is_empty());
}

#[test]
fn the_screensaver_closes_the_switcher_without_a_choice() {
    let mut wm = wm();
    desktop(&mut wm);
    let other = wm.create_window(OTHER, spec(WindowKind::Normal, 300, 200), 0).unwrap();
    wm.key(keys::LEFTALT, true, S);
    wm.key(keys::TAB, true, S);
    wm.key(keys::TAB, false, S);
    assert!(wm.switcher().is_some());
    wm.start_saver(SAVER, 2 * S).unwrap();
    assert!(wm.switcher().is_none());
    // Alt's release chooses nothing, and leaves the screensaver on.
    wm.key(keys::LEFTALT, false, 3 * S);
    assert_eq!(wm.focused(), Some(other));
    assert!(wm.saver_on());
}

#[test]
fn a_key_ends_the_screensaver_and_goes_no_further() {
    let mut wm = wm();
    let app = desktop(&mut wm);
    let (_, t) = saver_faded_in(&mut wm, 100 * S);
    sent(&mut wm);
    wm.input(MOUSE, InputEvent::Key { code: keys::A, pressed: true }, t + S);
    assert!(!wm.saver_on());
    // Held, it repeats for nobody; released, nobody hears it.
    assert_eq!(wm.repeat_deadline(), None);
    wm.repeat(t + 3 * S);
    wm.input(MOUSE, InputEvent::Key { code: keys::A, pressed: false }, t + 3 * S);
    assert!(keys_of(&sent_to(&mut wm, app)).is_empty());
    // The next key is the application's.
    wm.input(MOUSE, InputEvent::Key { code: keys::B, pressed: true }, t + 4 * S);
    wm.input(MOUSE, InputEvent::Key { code: keys::B, pressed: false }, t + 4 * S);
    assert_eq!(keys_of(&sent_to(&mut wm, app)), [(keys::B, true), (keys::B, false)]);
}

#[test]
fn super_ends_the_screensaver_without_the_start_menu() {
    let mut wm = wm();
    let app = desktop(&mut wm);
    let (_, t) = saver_faded_in(&mut wm, 100 * S);
    sent(&mut wm);
    wm.input(MOUSE, InputEvent::Key { code: keys::LEFTMETA, pressed: true }, t);
    wm.input(MOUSE, InputEvent::Key { code: keys::LEFTMETA, pressed: false }, t);
    assert!(!wm.saver_on());
    let events = sent(&mut wm);
    assert!(!events.iter().any(|(_, e)| matches!(e, WindowEvent::StartMenuKey {})), "{events:?}");
    assert!(!events.iter().any(|(to, e)| *to == app && matches!(e, WindowEvent::Key { .. })));
    // Super tapped afterwards is the start menu's again.
    let shell = taskbar(&wm);
    wm.input(MOUSE, InputEvent::Key { code: keys::LEFTMETA, pressed: true }, t + S);
    wm.input(MOUSE, InputEvent::Key { code: keys::LEFTMETA, pressed: false }, t + S);
    assert_eq!(sent_to(&mut wm, shell), [WindowEvent::StartMenuKey {}]);
}

#[test]
fn a_click_or_the_wheel_ends_the_screensaver_and_goes_no_further() {
    let mut wm = wm();
    let app = desktop(&mut wm);
    let c = wm.window(app).unwrap().client_rect;
    wm.pointer_moved(c.x + 10, c.y + 10);
    let (_, t) = saver_faded_in(&mut wm, 100 * S);
    sent(&mut wm);
    wm.input(MOUSE, InputEvent::Button { button: 0, pressed: true }, t);
    assert!(!wm.saver_on());
    wm.input(MOUSE, InputEvent::Button { button: 0, pressed: false }, t);
    let events = sent_to(&mut wm, app);
    assert!(!events.iter().any(|e| matches!(e, WindowEvent::PointerButton { .. })), "{events:?}");
    // The next click is the application's, press and release.
    wm.input(MOUSE, InputEvent::Button { button: 0, pressed: true }, t + S);
    wm.input(MOUSE, InputEvent::Button { button: 0, pressed: false }, t + S);
    let clicks = sent_to(&mut wm, app).iter().filter(|e| matches!(e, WindowEvent::PointerButton { .. })).count();
    assert_eq!(clicks, 2);
    // The wheel.
    let (_, t) = saver_faded_in(&mut wm, 1000 * S);
    sent(&mut wm);
    wm.input(MOUSE, InputEvent::Scroll { dx: 0, dy: 1 }, t);
    assert!(!wm.saver_on());
    assert!(!sent_to(&mut wm, app).iter().any(|e| matches!(e, WindowEvent::Scroll { .. })));
}

#[test]
fn the_pointer_ends_the_screensaver_once_it_has_moved_away() {
    let mut wm = wm();
    let app = desktop(&mut wm);
    let c = wm.window(app).unwrap().client_rect;
    let (x, y) = (c.x + 100, c.y + 100);
    wm.pointer_moved(x, y);
    let (_, t) = saver_faded_in(&mut wm, 100 * S);
    sent(&mut wm);
    // A nudge does not, and nobody hears of it.
    let (nx, ny) = (x + WAKE_DISTANCE / 2, y + WAKE_DISTANCE / 2);
    wm.input(MOUSE, InputEvent::Absolute { x: nx as u32, y: ny as u32, max_x: 1280, max_y: 800 }, t);
    assert!(wm.saver_on());
    assert!(!sent_to(&mut wm, app).iter().any(|e| matches!(e, WindowEvent::PointerMove { .. })));
    // Further, it does, and the movement goes on as usual.
    let far = x + 3 * WAKE_DISTANCE;
    wm.input(MOUSE, InputEvent::Absolute { x: far as u32, y: y as u32, max_x: 1280, max_y: 800 }, t + S);
    assert!(!wm.saver_on());
    let moved = WindowEvent::PointerMove { x: far - c.x, y: y - c.y };
    assert!(sent_to(&mut wm, app).contains(&moved));
}

#[test]
fn a_preview_lets_the_pointer_move_at_first() {
    let mut wm = wm();
    desktop(&mut wm);
    wm.pointer_moved(300, 300);
    wm.start_saver(SAVER, 10 * S).unwrap();
    assert!(wm.saver().is_some_and(|s| s.preview));
    // The hand leaves the mouse that asked for it.
    wm.input(MOUSE, InputEvent::Motion { dx: 60, dy: 20 }, 10 * S + PREVIEW_GRACE_NS / 2);
    assert!(wm.saver_on());
    // From where it was left, it moves as for any screensaver.
    wm.input(MOUSE, InputEvent::Motion { dx: 2, dy: 2 }, 10 * S + 2 * PREVIEW_GRACE_NS);
    assert!(wm.saver_on());
    wm.input(MOUSE, InputEvent::Motion { dx: 2 * WAKE_DISTANCE, dy: 0 }, 10 * S + 2 * PREVIEW_GRACE_NS);
    assert!(!wm.saver_on());
    // A key ends it at once, grace or not.
    wm.start_saver(SAVER, 20 * S).unwrap();
    wm.input(MOUSE, InputEvent::Key { code: keys::A, pressed: true }, 20 * S);
    assert!(!wm.saver_on());
}

#[test]
fn the_media_keys_reach_the_player_and_leave_the_screensaver_on() {
    let mut wm = wm();
    let app = desktop(&mut wm);
    wm.set_media(APP, app, Some(dp::MediaState::Playing), 1).unwrap();
    let (_, t) = saver_faded_in(&mut wm, 100 * S);
    sent(&mut wm);
    media_key(&mut wm, keys::PLAYPAUSE, t);
    assert!(wm.saver_on());
    assert_eq!(sent(&mut wm), [(app, WindowEvent::MediaKey { code: keys::PLAYPAUSE })]);
    // With no player, a media key is a key like any other.
    wm.set_media(APP, app, None, t).unwrap();
    media_key(&mut wm, keys::PLAYPAUSE, t + S);
    assert!(!wm.saver_on());
    assert!(keys_of(&sent_to(&mut wm, app)).is_empty());
}

#[test]
fn the_pointer_is_hidden_while_the_screensaver_is_on() {
    let mut wm = wm();
    desktop(&mut wm);
    assert_eq!(wm.cursor(), Cursor::Arrow);
    wm.start_saver(SAVER, S).unwrap();
    assert_eq!(wm.cursor(), Cursor::Hidden);
    wm.input(MOUSE, InputEvent::Key { code: keys::A, pressed: true }, 2 * S);
    assert_eq!(wm.cursor(), Cursor::Arrow);
}

#[test]
fn the_agent_ends_the_screensaver_but_not_a_preview() {
    let mut wm = wm();
    desktop(&mut wm);
    let (_, t) = saver_faded_in(&mut wm, 100 * S);
    assert_eq!(wm.user_active(SHELL, t), Err(DisplayError::Denied));
    assert!(wm.saver_on());
    wm.user_active(AGENT, t).unwrap();
    assert!(!wm.saver_on());
    // A preview, which the agent may have shown at the user's word and
    // then talk over, lasts until input.
    wm.start_saver(SAVER, t + S).unwrap();
    wm.user_active(AGENT, t + 2 * S).unwrap();
    assert!(wm.saver_on());
}

#[test]
fn the_screensaver_fades_out_from_where_it_was() {
    let mut wm = wm();
    desktop(&mut wm);
    wm.set_saver_timeout(SAVER, 60).unwrap();
    assert!(wm.check_saver(60 * S));
    let saver = saver_screen(&mut wm, 60 * S);
    wm.advance(60 * S);
    let t = 60 * S + FADE_IN_NS / 2;
    let was = wm.saver_opacity(t);
    wm.input(MOUSE, InputEvent::Key { code: keys::A, pressed: true }, t);
    assert!(!wm.saver_on() && wm.saver_shown());
    assert!((wm.saver_opacity(t) - was).abs() < 1e-3);
    assert!(wm.saver_opacity(t + FADE_OUT_NS / 2) < was / 2.0);
    assert!(wm.animating());
    // Faded out, its window is shown no more, until it comes on again.
    wm.advance(t + FADE_OUT_NS / 2);
    assert!(shown(&wm).contains(&saver));
    wm.advance(t + FADE_OUT_NS);
    assert!(wm.saver().is_none() && !wm.animating());
    assert_eq!(wm.saver_opacity(t + FADE_OUT_NS), 0.0);
    assert!(!shown(&wm).contains(&saver));
    // Coming back as it fades out, it fades in from there.
    wm.start_saver(SAVER, 200 * S).unwrap();
    wm.stop_saver(SAVER, 201 * S).unwrap();
    let left = wm.saver_opacity(201 * S + FADE_OUT_NS / 2);
    wm.start_saver(SAVER, 201 * S + FADE_OUT_NS / 2).unwrap();
    assert!((wm.saver_opacity(201 * S + FADE_OUT_NS / 2) - left).abs() < 1e-3);
}

#[test]
fn the_screensaver_goes_with_its_service() {
    let mut wm = wm();
    let app = desktop(&mut wm);
    let (saver, t) = saver_faded_in(&mut wm, 100 * S);
    // Its last request (its window's) was at 100 s.
    wm.disconnect(SAVER);
    // At once, its windows gone, and never again until it is back.
    assert!(wm.saver().is_none() && wm.window(saver).is_none());
    assert_eq!(wm.saver_timeout(), 0);
    assert_eq!(wm.cursor(), Cursor::Arrow);
    assert!(shown(&wm).contains(&app));
    assert_eq!(wm.saver_deadline(), None);
    // Back, it says when; the time counts from when it went.
    wm.connect(SAVER, identity("screensaver", true, 20), t).unwrap();
    wm.set_saver_timeout(SAVER, 60).unwrap();
    assert_eq!(wm.saver_deadline(), Some(160 * S));
}

#[test]
fn the_screensaver_comes_on_again_only_a_whole_timeout_after_it_ended() {
    let mut wm = wm();
    desktop(&mut wm);
    wm.set_saver_timeout(SAVER, 60).unwrap();
    assert!(wm.check_saver(60 * S));
    // Its service ends it, without input: it waits the whole time again.
    wm.stop_saver(SAVER, 70 * S).unwrap();
    assert_eq!(wm.saver_deadline(), Some(130 * S));
    assert!(!wm.check_saver(129 * S));
    assert!(wm.check_saver(130 * S));
}

#[test]
fn the_idle_lock_locks_beneath_the_screensaver() {
    let mut wm = wm();
    let app = desktop(&mut wm);
    wm.set_idle_timeout(LOCK, 120).unwrap();
    let (saver, t) = saver_faded_in(&mut wm, 60 * S);
    assert!(wm.check_idle(120 * S) && wm.locked());
    assert!(wm.saver_on());
    // The lock screen appears beneath it, has the keyboard, and draws:
    // its frames are taken, so that it is ready as the screensaver goes.
    let lock = lock_screen(&mut wm);
    assert_eq!(wm.focused(), Some(lock));
    assert_eq!(shown(&wm), [lock, saver]);
    sent(&mut wm);
    wm.present(LOCK, lock, 1, Vec::new(), Vec::new(), Vec::new()).unwrap();
    wm.frames_done(t + 200 * S, 16);
    assert!(sent_to(&mut wm, lock).iter().any(|e| matches!(e, WindowEvent::FrameDone { .. })));
    // A key ends the screensaver, and the lock screen does not hear it ...
    wm.input(MOUSE, InputEvent::Key { code: keys::A, pressed: true }, t + 300 * S);
    wm.input(MOUSE, InputEvent::Key { code: keys::A, pressed: false }, t + 300 * S);
    assert!(!wm.saver_on() && wm.locked());
    assert!(keys_of(&sent_to(&mut wm, lock)).is_empty());
    // ... but the next, as the application hears nothing.
    wm.input(MOUSE, InputEvent::Key { code: keys::B, pressed: true }, t + 301 * S);
    assert_eq!(keys_of(&sent_to(&mut wm, lock)), [(keys::B, true)]);
    assert!(keys_of(&sent_to(&mut wm, app)).is_empty());
    wm.advance(t + 301 * S + FADE_OUT_NS);
    assert_eq!(shown(&wm), [lock]);
}

// ---- subsurfaces ------------------------------------------------------------------------------

/// The window's page: a subsurface placed under a 100-pixel toolbar.
const PAGE: Rect = Rect::new(0, 100, 600, 300);

/// The acknowledgements of subsurfaces' frames written since the last call.
fn acknowledged(wm: &mut Wm<()>) -> Vec<u32> {
    let mut out = Vec::new();
    wm.deliver_subsurfaces(|id, ev| {
        let SubsurfaceEvent::FrameDone { subsurface, .. } = ev else { panic!("{ev:?}") };
        assert_eq!(*subsurface, id);
        out.push(id);
        Write::Sent
    });
    out
}

/// What subsurfaces' clients were told since the last call.
fn told(wm: &mut Wm<()>) -> Vec<SubsurfaceEvent> {
    let mut out = Vec::new();
    wm.deliver_subsurfaces(|_, ev| {
        out.push(ev.clone());
        Write::Sent
    });
    out
}

/// Attaches a buffer of `w` x `h` named `name` to `client`'s subsurface `s`.
fn attach(wm: &mut Wm<()>, client: u64, s: u32, name: u32, w: u32, h: u32) {
    let layout = wm.subsurface_layout(client, s, (w, h), w, usize::MAX).unwrap();
    wm.attach_subsurface(client, s, name, Buffers { layout, memory: () }).unwrap();
}

/// A frame of window `id` placing `subsurfaces` at `PAGE`, with `overlays`.
fn place(wm: &mut Wm<()>, id: u32, subsurfaces: &[u32], overlays: &[Rect]) -> Result<(), DisplayError> {
    let placements = subsurfaces
        .iter()
        .map(|&s| dp::Placement {
            subsurface: s,
            rect: dp::Rect::new(PAGE.x, PAGE.y, PAGE.w as u32, PAGE.h as u32),
            background: 0xFFFFFF,
        })
        .collect();
    let overlays = overlays.iter().map(|r| dp::Rect::new(r.x, r.y, r.w as u32, r.h as u32)).collect();
    wm.present(APP, id, 1, vec![dp::Rect::new(0, 0, 1, 1)], placements, overlays)
}

/// A desktop with the application's window drawn, and a subsurface of it
/// presented by the process's other connection, with two buffers, the
/// first presented.
fn page(wm: &mut Wm<()>) -> (u32, u32) {
    let id = desktop(wm);
    draw(wm, APP, id, 600, 400);
    let s = wm.create_subsurface(APP_TOO, id).unwrap();
    attach(wm, APP_TOO, s, 1, 600, 300);
    attach(wm, APP_TOO, s, 2, 600, 300);
    wm.present_subsurface(APP_TOO, s, 1, Vec::new()).unwrap();
    wm.advance(1_000_000_000);
    (id, s)
}

#[test]
fn a_process_makes_subsurfaces_for_its_own_windows() {
    let mut wm = wm();
    let id = desktop(&mut wm);
    // Another process's window is none of its business.
    assert_eq!(wm.create_subsurface(OTHER, id), Err(DisplayError::NoSuchWindow));
    assert_eq!(wm.create_subsurface(APP, 999), Err(DisplayError::NoSuchWindow));
    // Another connection of the window's process may; then it alone
    // attaches and presents.
    let s = wm.create_subsurface(APP_TOO, id).unwrap();
    assert_eq!(wm.subsurface_layout(APP, s, (10, 10), 10, usize::MAX), Err(DisplayError::NoSuchSubsurface));
    assert_eq!(wm.present_subsurface(OTHER, s, 1, Vec::new()), Err(DisplayError::NoSuchSubsurface));
    assert_eq!(wm.destroy_subsurface(APP, s), Err(DisplayError::NoSuchSubsurface));
    attach(&mut wm, APP_TOO, s, 1, 10, 10);
    assert_eq!(wm.present_subsurface(APP_TOO, s, 1, Vec::new()), Ok(None));
    // The window's frames place it, and only the window's own subsurfaces.
    let theirs = wm.create_window(OTHER, spec(WindowKind::Normal, 100, 100), 0).unwrap();
    let foreign = wm.create_subsurface(OTHER, theirs).unwrap();
    draw(&mut wm, APP, id, 600, 400);
    assert_eq!(place(&mut wm, id, &[foreign], &[]), Err(DisplayError::Invalid));
    assert_eq!(place(&mut wm, id, &[s, s], &[]), Err(DisplayError::Invalid));
    assert_eq!(place(&mut wm, id, &[s], &[]), Ok(()));
}

#[test]
fn a_frame_places_few_subsurfaces_and_overlays_that_do_not_overlap() {
    let mut wm = wm();
    let id = desktop(&mut wm);
    draw(&mut wm, APP, id, 600, 400);
    let many: Vec<u32> = (0..=dp::PLACEMENTS_MAX).map(|_| wm.create_subsurface(APP, id).unwrap()).collect();
    // Side by side, ten pixels wide each; and overlays a pixel each.
    let strips = |n: usize, overlap: i32| -> Vec<dp::Placement> {
        let at = |i: usize| dp::Rect::new(i as i32 * (10 - overlap), 0, 10, 10);
        (0..n).map(|i| dp::Placement { subsurface: many[i], rect: at(i), background: 0 }).collect()
    };
    let dots = |n: usize, overlap: i32| -> Vec<dp::Rect> {
        (0..n).map(|i| dp::Rect::new(i as i32 * (2 - overlap), 50, 1 + overlap as u32, 1)).collect()
    };
    let frame = |wm: &mut Wm<()>, placements, overlays| wm.present(APP, id, 1, Vec::new(), placements, overlays);
    assert_eq!(frame(&mut wm, strips(dp::PLACEMENTS_MAX + 1, 0), Vec::new()), Err(DisplayError::Invalid));
    assert_eq!(frame(&mut wm, strips(dp::PLACEMENTS_MAX, 0), Vec::new()), Ok(()));
    assert_eq!(frame(&mut wm, strips(2, 1), Vec::new()), Err(DisplayError::Invalid));
    assert_eq!(frame(&mut wm, strips(1, 0), dots(dp::OVERLAYS_MAX + 1, 0)), Err(DisplayError::Invalid));
    assert_eq!(frame(&mut wm, strips(1, 0), dots(dp::OVERLAYS_MAX, 0)), Ok(()));
    assert_eq!(frame(&mut wm, strips(1, 0), dots(2, 1)), Err(DisplayError::Invalid));
    let damage = vec![dp::Rect::new(0, 0, 1, 1); dp::DAMAGE_MAX + 1];
    assert_eq!(wm.present(APP, id, 1, damage.clone(), Vec::new(), Vec::new()), Err(DisplayError::Invalid));
    assert_eq!(wm.present_subsurface(APP, many[0], 1, damage), Err(DisplayError::Invalid));
}

#[test]
fn presenting_gives_back_the_buffer_shown_before() {
    let mut wm = wm();
    let (_, s) = page(&mut wm);
    assert_eq!(wm.present_subsurface(APP_TOO, s, 2, Vec::new()), Ok(Some(1)));
    assert_eq!(wm.present_subsurface(APP_TOO, s, 1, Vec::new()), Ok(Some(2)));
    assert_eq!(wm.present_subsurface(APP_TOO, s, 3, Vec::new()), Err(DisplayError::BadBuffer));
    // A buffer detached while shown is nobody's to give back.
    wm.detach_subsurface(APP_TOO, s, 1).unwrap();
    assert_eq!(wm.present_subsurface(APP_TOO, s, 2, Vec::new()), Ok(None));
}

#[test]
fn a_subsurface_draws_again_where_it_changed_and_is_seen() {
    let mut wm = wm();
    let (id, s) = page(&mut wm);
    let c = wm.window(id).unwrap().client_rect;
    // Not placed yet: nothing on the screen changes.
    wm.take_damage();
    wm.present_subsurface(APP_TOO, s, 2, vec![dp::Rect::new(10, 20, 30, 40)]).unwrap();
    assert!(wm.undamaged());
    // Placed: what changed, where it is placed, and no more of it.
    place(&mut wm, id, &[s], &[]).unwrap();
    wm.take_damage();
    wm.present_subsurface(APP_TOO, s, 1, vec![dp::Rect::new(10, 20, 30, 40), dp::Rect::new(590, 290, 50, 50)]).unwrap();
    let at = |r: Rect| r.translate(c.x + PAGE.x, c.y + PAGE.y);
    let mut damage = wm.take_damage();
    damage.sort_by_key(|r| r.y);
    assert_eq!(damage, [at(Rect::new(10, 20, 30, 40)), at(Rect::new(590, 290, 10, 10))]);
    // All of its place when the client says everything changed.
    wm.present_subsurface(APP_TOO, s, 2, Vec::new()).unwrap();
    assert_eq!(wm.take_damage(), [at(Rect::new(0, 0, PAGE.w, PAGE.h))]);
    // Minimised, its window is not composed again.
    wm.minimize(SHELL, id, 0).unwrap();
    wm.advance(2_000_000_000);
    wm.take_damage();
    wm.present_subsurface(APP_TOO, s, 1, Vec::new()).unwrap();
    assert!(wm.undamaged());
}

#[test]
fn a_frame_that_moves_a_subsurface_or_its_overlays_draws_them_again() {
    let mut wm = wm();
    let (id, s) = page(&mut wm);
    let c = wm.window(id).unwrap().client_rect;
    let screen = |r: Rect| r.translate(c.x, c.y);
    place(&mut wm, id, &[s], &[]).unwrap();
    wm.take_damage();
    // A bar drawn over the page: there.
    let bar = Rect::new(200, 110, 380, 42);
    place(&mut wm, id, &[s], &[bar]).unwrap();
    let damage = wm.take_damage();
    assert!(
        damage.iter().any(|r| r.contains_rect(&screen(bar))) && !damage.iter().any(|r| r.contains_rect(&screen(PAGE)))
    );
    // The bar gone, and the page gone: all of the page's place.
    place(&mut wm, id, &[], &[]).unwrap();
    assert!(wm.take_damage().iter().any(|r| r.contains_rect(&screen(PAGE))));
    assert_eq!(wm.window(id).unwrap().placements.placed, []);
}

#[test]
fn subsurface_frames_are_acknowledged_once_seen() {
    let mut wm = wm();
    let (id, s) = page(&mut wm);
    // Not placed: it cannot be seen, and waits.
    wm.frames_done(10, 16);
    assert!(acknowledged(&mut wm).is_empty());
    place(&mut wm, id, &[s], &[]).unwrap();
    wm.frames_done(20, 16);
    assert_eq!(acknowledged(&mut wm), [s]);
    // Once a frame: nothing presented, nothing to acknowledge.
    wm.frames_done(30, 16);
    assert!(acknowledged(&mut wm).is_empty());
    // Minimised: once it is back.
    wm.present_subsurface(APP_TOO, s, 2, Vec::new()).unwrap();
    wm.minimize(SHELL, id, 0).unwrap();
    wm.advance(2_000_000_000);
    wm.frames_done(40, 16);
    assert!(acknowledged(&mut wm).is_empty());
    wm.activate(SHELL, id, 3_000_000_000).unwrap();
    wm.frames_done(50, 16);
    let mut out = Vec::new();
    wm.deliver_subsurfaces(|_, ev| {
        out.push(ev.clone());
        Write::Sent
    });
    assert_eq!(out, [SubsurfaceEvent::FrameDone { subsurface: s, seen_ns: 50, period_ns: 16 }]);
}

#[test]
fn a_subsurfaces_acknowledgement_waits_while_its_channel_is_full() {
    let mut wm = wm();
    let (id, s) = page(&mut wm);
    place(&mut wm, id, &[s], &[]).unwrap();
    wm.frames_done(10, 16);
    wm.deliver_subsurfaces(|_, _| Write::Full);
    assert_eq!(wm.blocked_subsurfaces().collect::<Vec<_>>(), [s]);
    // Frames composed meanwhile add nothing: one acknowledgement waits.
    wm.present_subsurface(APP_TOO, s, 2, Vec::new()).unwrap();
    wm.frames_done(26, 16);
    assert!(acknowledged(&mut wm).is_empty());
    let mut out = Vec::new();
    wm.subsurface_writable(s, |id, _| {
        out.push(id);
        Write::Sent
    });
    assert_eq!(out, [s]);
    assert_eq!(wm.blocked_subsurfaces().count(), 0);
}

#[test]
fn buffers_the_gpu_may_still_read_go_back_once_its_frame_is_done() {
    let mut wm = wm();
    let (id, s) = page(&mut wm);
    place(&mut wm, id, &[s], &[]).unwrap();
    // The GPU composes a frame reading buffer 1 in place (its fence 5),
    // which it has yet to finish as 2 is presented: 1 is not given back.
    wm.subsurfaces_sampled(&[s], 5);
    wm.gpu_passed(4);
    assert_eq!(wm.present_subsurface(APP_TOO, s, 2, Vec::new()), Ok(None));
    wm.frames_done(10, 16);
    assert_eq!(told(&mut wm), [SubsurfaceEvent::FrameDone { subsurface: s, seen_ns: 10, period_ns: 16 }]);
    // Once it has, the client hears it has 1 back.
    wm.gpu_passed(5);
    assert_eq!(told(&mut wm), [SubsurfaceEvent::Released { subsurface: s, buffer: 1 }]);
    // Given back before the frame's acknowledgement, when both are due; and
    // kept for when there is room on a full channel.
    wm.subsurfaces_sampled(&[s], 6);
    assert_eq!(wm.present_subsurface(APP_TOO, s, 1, Vec::new()), Ok(None));
    wm.frames_done(26, 16);
    wm.gpu_passed(6);
    wm.deliver_subsurfaces(|_, _| Write::Full);
    assert_eq!(wm.blocked_subsurfaces().collect::<Vec<_>>(), [s]);
    let mut out = Vec::new();
    wm.subsurface_writable(s, |_, ev| {
        out.push(ev.clone());
        Write::Sent
    });
    assert_eq!(
        out,
        [
            SubsurfaceEvent::Released { subsurface: s, buffer: 2 },
            SubsurfaceEvent::FrameDone { subsurface: s, seen_ns: 26, period_ns: 16 },
        ]
    );
    // A frame whose fence has passed holds nothing back.
    wm.subsurfaces_sampled(&[s], 7);
    wm.gpu_passed(7);
    assert_eq!(wm.present_subsurface(APP_TOO, s, 2, Vec::new()), Ok(Some(1)));
    // The GPU gone, what it may have read goes back, and the next one's
    // fences count afresh.
    wm.subsurfaces_sampled(&[s], 9);
    assert_eq!(wm.present_subsurface(APP_TOO, s, 1, Vec::new()), Ok(None));
    wm.gpu_changed();
    assert_eq!(told(&mut wm), [SubsurfaceEvent::Released { subsurface: s, buffer: 2 }]);
    wm.subsurfaces_sampled(&[s], 1);
    assert_eq!(wm.present_subsurface(APP_TOO, s, 2, Vec::new()), Ok(None));
    // A buffer detached before it went back is the client's: nothing told.
    wm.detach_subsurface(APP_TOO, s, 1).unwrap();
    wm.gpu_passed(1);
    assert!(told(&mut wm).is_empty());
}

#[test]
fn what_is_made_of_subsurfaces_buffers_goes_with_them() {
    let mut wm = wm();
    let (_, s) = page(&mut wm);
    assert!(wm.take_gone_buffers().is_empty());
    let serial = |wm: &Wm<()>| wm.subsurface(s).and_then(|s| s.shown_serial()).map(|(_, n)| n).unwrap();
    // Buffer 1, shown, then detached: gone once another is shown.
    let first = serial(&wm);
    wm.detach_subsurface(APP_TOO, s, 1).unwrap();
    assert!(wm.take_gone_buffers().is_empty());
    wm.present_subsurface(APP_TOO, s, 2, Vec::new()).unwrap();
    assert_eq!(wm.take_gone_buffers(), [first]);
    // A name given again is another buffer.
    let second = serial(&wm);
    attach(&mut wm, APP_TOO, s, 1, 600, 300);
    wm.present_subsurface(APP_TOO, s, 1, Vec::new()).unwrap();
    assert!(serial(&wm) != first && serial(&wm) != second);
    // A buffer not shown goes as it is detached; the rest with their
    // subsurface.
    wm.detach_subsurface(APP_TOO, s, 2).unwrap();
    assert_eq!(wm.take_gone_buffers(), [second]);
    let third = serial(&wm);
    wm.destroy_subsurface(APP_TOO, s).unwrap();
    assert_eq!(wm.take_gone_buffers(), [third]);
}

#[test]
fn subsurfaces_go_with_their_window_and_their_connection() {
    let mut wm = wm();
    let (id, s) = page(&mut wm);
    let other = wm.create_subsurface(APP, id).unwrap();
    place(&mut wm, id, &[s], &[]).unwrap();
    // Destroyed: its place shows its background, until the window's next
    // frame places it no more.
    let c = wm.window(id).unwrap().client_rect;
    wm.take_damage();
    wm.destroy_subsurface(APP_TOO, s).unwrap();
    assert_eq!(wm.take_damage(), [PAGE.translate(c.x, c.y)]);
    assert!(wm.subsurface(s).is_none() && wm.window(id).unwrap().placements.of(s).is_some());
    assert_eq!(wm.take_destroyed_subsurfaces(), [s]);
    // A frame on its way as it went may place it still.
    assert_eq!(place(&mut wm, id, &[s], &[]), Ok(()));
    assert!(wm.placed_subsurface(id, s).is_none());
    // Its connection gone, a subsurface goes; its window gone, the rest.
    let third = wm.create_subsurface(APP_TOO, id).unwrap();
    wm.disconnect(APP_TOO);
    assert_eq!(wm.take_destroyed_subsurfaces(), [third]);
    wm.destroy(APP, id, 0).unwrap();
    wm.advance(1_000_000_000);
    assert_eq!(wm.take_destroyed_subsurfaces(), [other]);
    // Their ids are not given again at once.
    let theirs = wm.create_window(OTHER, spec(WindowKind::Normal, 10, 10), 0).unwrap();
    let again = wm.create_subsurface(OTHER, theirs);
    assert!(again.is_ok_and(|n| ![s, other, third].contains(&n)));
}

#[test]
fn a_process_attaches_only_so_much_to_its_subsurfaces() {
    let mut wm = wm();
    let id = desktop(&mut wm);
    let s = wm.create_subsurface(APP, id).unwrap();
    // As large as the screen at most, and within the memory.
    assert_eq!(wm.subsurface_layout(APP, s, (1281, 10), 1281, usize::MAX), Err(DisplayError::BadBuffer));
    assert_eq!(wm.subsurface_layout(APP, s, (100, 100), 100, 100 * 100 * 4 - 1), Err(DisplayError::BadBuffer));
    // The process's subsurfaces together, from both its connections, a few
    // buffers each.
    let mut subsurfaces = Vec::new();
    for i in 0..limits::SUBSURFACE_SCREENS_PER_PROCESS {
        let client = if (i / BUFFERS_MAX).is_multiple_of(2) { APP } else { APP_TOO };
        if i.is_multiple_of(BUFFERS_MAX) {
            subsurfaces.push(wm.create_subsurface(client, id).unwrap());
        }
        let sub = *subsurfaces.last().unwrap();
        let layout = wm.subsurface_layout(client, sub, (1280, 800), 1280, usize::MAX).unwrap();
        wm.attach_subsurface(client, sub, i as u32 + 1, Buffers { layout, memory: () }).unwrap();
    }
    assert_eq!(wm.subsurface_layout(APP, s, (1, 1), 1, usize::MAX), Err(DisplayError::NoMemory));
    // Another process has its own.
    let theirs = wm.create_window(OTHER, spec(WindowKind::Normal, 100, 100), 0).unwrap();
    let t = wm.create_subsurface(OTHER, theirs).unwrap();
    assert!(wm.subsurface_layout(OTHER, t, (1280, 800), 1280, usize::MAX).is_ok());
}

#[test]
fn a_process_has_only_so_many_subsurfaces() {
    let mut wm = wm();
    let id = desktop(&mut wm);
    for i in 0..limits::SUBSURFACES_PER_PROCESS {
        let client = if i % 2 == 0 { APP } else { APP_TOO };
        wm.create_subsurface(client, id).unwrap();
    }
    assert_eq!(wm.create_subsurface(APP, id), Err(DisplayError::NoMemory));
}

// ---- headless processes ----------------------------------------------------------------------

/// The token the agent is given for `OTHER` (Music's process), and
/// another.
const TOKEN: u64 = 900;
const TOKEN_TOO: u64 = 901;

/// A desktop with the application's window in front, and Music's process
/// headless with a window of its own: its id.
fn background(wm: &mut Wm<()>) -> (u32, u32) {
    let front = desktop(wm);
    draw(wm, APP, front, 600, 400);
    wm.issue_headless_token(AGENT, TOKEN, 0).unwrap();
    wm.run_headless(OTHER, TOKEN, 1).unwrap();
    let id = wm.create_window(OTHER, spec(WindowKind::Normal, 500, 300), 2).unwrap();
    (front, id)
}

#[test]
fn only_the_agent_has_headless_tokens() {
    let mut wm = wm();
    for client in [SHELL, APP, IMPOSTOR, LOCK] {
        assert_eq!(wm.issue_headless_token(client, TOKEN, 0), Err(DisplayError::Denied));
    }
    for i in 0..crate::headless::TOKENS_MAX as u64 {
        wm.issue_headless_token(AGENT, TOKEN + i, 0).unwrap();
    }
    assert_eq!(wm.issue_headless_token(AGENT, 999, 0), Err(DisplayError::NoMemory));
    // Those that lapse make room.
    assert_eq!(wm.issue_headless_token(AGENT, 999, crate::headless::TOKEN_LAPSE_NS), Ok(()));
}

#[test]
fn a_token_runs_one_process_headless_once() {
    let mut wm = wm();
    // One that was never given, or that a service presents.
    assert_eq!(wm.run_headless(APP, TOKEN, 0), Err(DisplayError::Denied));
    wm.issue_headless_token(AGENT, TOKEN, 0).unwrap();
    assert_eq!(wm.run_headless(SHELL, TOKEN, 0), Err(DisplayError::Denied));
    // Used up by the service's attempt: given again, it is good once.
    wm.issue_headless_token(AGENT, TOKEN, 0).unwrap();
    assert_eq!(wm.run_headless(APP, TOKEN, 1), Ok(()));
    assert!(wm.runs_headless(12));
    assert_eq!(wm.run_headless(OTHER, TOKEN, 1), Err(DisplayError::Denied));
    assert!(!wm.runs_headless(13));
    // One that lapsed.
    wm.issue_headless_token(AGENT, TOKEN_TOO, 0).unwrap();
    assert_eq!(wm.run_headless(OTHER, TOKEN_TOO, crate::headless::TOKEN_LAPSE_NS), Err(DisplayError::Denied));
    // A process that has a window already runs on the screen.
    wm.create_window(OTHER, spec(WindowKind::Normal, 100, 100), 2).unwrap();
    wm.issue_headless_token(AGENT, TOKEN_TOO, 2).unwrap();
    assert_eq!(wm.run_headless(OTHER, TOKEN_TOO, 3), Err(DisplayError::Invalid));
    assert!(!wm.runs_headless(13));
}

#[test]
fn a_headless_window_is_not_on_the_screen() {
    let mut wm = wm();
    let (front, id) = background(&mut wm);
    // It is told its size, takes no focus and is not drawn.
    assert!(sent_to(&mut wm, id).contains(&configure(500, 300, WindowState::Normal)));
    assert_eq!(wm.focused(), Some(front));
    wm.advance(1_000_000_000);
    wm.take_damage();
    draw(&mut wm, OTHER, id, 500, 300);
    assert!(wm.undamaged());
    assert!(!shown(&wm).contains(&id));
    // The shell and the agent see it, for what it is.
    for client in [SHELL, AGENT] {
        let w = wm.list_windows(client).into_iter().find(|w| w.id == id).unwrap();
        assert!(w.headless && !w.focused);
        assert_eq!((w.process, w.width, w.height), (13, 500, 300));
    }
    let w = wm.list_windows(SHELL).into_iter().find(|w| w.id == front).unwrap();
    assert!(!w.headless && w.process == 12);
    // Nothing reaches it: the pointer where it would be, Alt+Tab, the focus.
    let r = wm.window(id).unwrap().client_rect;
    wm.minimize(SHELL, front, 3).unwrap();
    wm.advance(2_000_000_000);
    assert_ne!(wm.window_at(r.x + 10, r.y + 10).map(|(w, _)| w), Some(id));
    wm.activate(SHELL, front, 3).unwrap();
    chord(&mut wm, keys::LEFTALT, keys::TAB, 4);
    assert_eq!(wm.focused(), Some(front));
    // Nor does it open popups, take the clipboard or keep the screen awake.
    assert_eq!(wm.create_window(OTHER, spec(WindowKind::Popup, 100, 100), 5), Err(DisplayError::Denied));
    assert_eq!(wm.clipboard(OTHER), Err(DisplayError::Denied));
    wm.keep_awake(OTHER, id, true).unwrap();
    assert!(!wm.kept_awake());
}

#[test]
fn a_headless_window_draws_only_what_is_asked_of_it() {
    use crate::headless::HEARTBEAT_NS;
    let mut wm = wm();
    let (_, id) = background(&mut wm);
    draw(&mut wm, OTHER, id, 500, 300);
    wm.frames_done(10, 16);
    assert!(!sent_to(&mut wm, id).iter().any(|e| matches!(e, WindowEvent::FrameDone { .. })));
    // Nobody watches: its frames are taken once a second, no more.
    assert_eq!(wm.heartbeat_deadline(), Some(HEARTBEAT_NS));
    wm.heartbeat(HEARTBEAT_NS - 1);
    assert!(sent_to(&mut wm, id).is_empty());
    wm.heartbeat(HEARTBEAT_NS);
    let beat = WindowEvent::FrameDone { shown: 0, seen_ns: HEARTBEAT_NS, period_ns: HEARTBEAT_NS };
    assert_eq!(sent_to(&mut wm, id), [beat]);
    assert_eq!(wm.heartbeat_deadline(), None);
    wm.present(OTHER, id, 1, Vec::new(), Vec::new(), Vec::new()).unwrap();
    assert_eq!(wm.heartbeat_deadline(), Some(2 * HEARTBEAT_NS));
    // Asked to close (the agent is done with it), it may draw its answer.
    wm.close(SHELL, id, 20).unwrap();
    let told = sent_to(&mut wm, id);
    assert!(told.contains(&WindowEvent::CloseRequested {}));
    assert!(told.iter().any(|e| matches!(e, WindowEvent::FrameDone { shown: 1, .. })));
    // A headless window goes at once: nothing to see fade.
    wm.destroy(OTHER, id, 30).unwrap();
    assert!(wm.window(id).is_none());
}

#[test]
fn activating_a_headless_window_brings_its_process_out_of_the_background() {
    let mut wm = wm();
    let (front, id) = background(&mut wm);
    let other = wm.create_window(OTHER, spec(WindowKind::Normal, 200, 200), 3).unwrap();
    draw(&mut wm, OTHER, id, 500, 300);
    sent(&mut wm);
    // The application itself (a file handed to it), as the user would.
    wm.activate(OTHER, id, 4).unwrap();
    assert_eq!(wm.focused(), Some(id));
    for w in [id, other] {
        let w = wm.window(w).unwrap();
        assert!(!w.headless && w.anim.is_some());
    }
    assert!(!wm.runs_headless(13));
    assert!(sent_to(&mut wm, front).contains(&WindowEvent::Focus { focused: false }));
    // Its frame is acknowledged as the window's are, and the windows it
    // makes now are the user's.
    wm.frames_done(40, 16);
    assert!(sent_to(&mut wm, id).contains(&WindowEvent::FrameDone { shown: 0, seen_ns: 40, period_ns: 16 }));
    let later = wm.create_window(OTHER, spec(WindowKind::Normal, 200, 200), 5).unwrap();
    assert!(!wm.window(later).unwrap().headless);
    assert_eq!(wm.focused(), Some(later));
}

#[test]
fn the_shell_hands_a_headless_window_to_the_taskbar() {
    let mut wm = wm();
    let (front, id) = background(&mut wm);
    sent(&mut wm);
    wm.minimize(SHELL, id, 3).unwrap();
    let w = wm.window(id).unwrap();
    assert!(!w.headless && w.state == WindowState::Minimized);
    assert!(!wm.runs_headless(13));
    // On the taskbar, without the focus; restored, it is as it was.
    assert_eq!(wm.focused(), Some(front));
    wm.flush_configures();
    assert!(sent_to(&mut wm, id).contains(&configure(500, 300, WindowState::Minimized)));
    wm.activate(SHELL, id, 4).unwrap();
    assert_eq!(wm.window(id).map(|w| w.state), Some(WindowState::Normal));
    assert_eq!(wm.focused(), Some(id));
}

#[test]
fn a_process_runs_headless_until_its_connections_go() {
    let mut wm = wm();
    wm.issue_headless_token(AGENT, TOKEN, 0).unwrap();
    wm.run_headless(APP, TOKEN, 0).unwrap();
    wm.disconnect(APP);
    // Its other connection keeps it so.
    assert!(wm.runs_headless(12));
    wm.disconnect(APP_TOO);
    assert!(!wm.runs_headless(12));
}

// ---- mirrors ------------------------------------------------------------------------------------

/// Where the shell's agent window places its mirror.
const PREVIEW: Rect = Rect::new(10, 20, 300, 180);

/// The shell's agent window (a panel), drawn: its id.
fn agent_window(wm: &mut Wm<()>) -> u32 {
    let id = wm.create_window(SHELL, spec_at(WindowKind::Panel, Rect::new(900, 300, 340, 420)), 0).unwrap();
    draw(wm, SHELL, id, 340, 420);
    id
}

/// A frame of the shell's window `host` placing `mirrors` at `PREVIEW`.
fn place_mirror(wm: &mut Wm<()>, host: u32, mirrors: &[u32]) {
    let placements = mirrors
        .iter()
        .map(|&m| dp::Placement {
            subsurface: m,
            rect: dp::Rect::new(PREVIEW.x, PREVIEW.y, PREVIEW.w as u32, PREVIEW.h as u32),
            background: 0x202020,
        })
        .collect();
    wm.present(SHELL, host, 1, vec![dp::Rect::new(0, 0, 1, 1)], placements, Vec::new()).unwrap();
}

#[test]
fn only_the_shell_mirrors_windows() {
    let mut wm = wm();
    let (front, id) = background(&mut wm);
    let host = agent_window(&mut wm);
    for client in [APP, AGENT, IMPOSTOR] {
        assert_eq!(wm.create_mirror(client, front, id), Err(DisplayError::Denied));
    }
    // For a window of its own, of an application's window.
    assert_eq!(wm.create_mirror(SHELL, front, id), Err(DisplayError::NoSuchWindow));
    assert_eq!(wm.create_mirror(SHELL, host, host), Err(DisplayError::Invalid));
    assert_eq!(wm.create_mirror(SHELL, host, 999), Err(DisplayError::NoSuchWindow));
    let m = wm.create_mirror(SHELL, host, id).unwrap();
    assert_eq!(wm.subsurface(m).and_then(|s| s.mirror.as_ref()).map(|m| m.source), Some(id));
    // Its pictures are the window system's: it takes no buffers.
    assert_eq!(wm.subsurface_layout(SHELL, m, (10, 10), 10, usize::MAX), Err(DisplayError::Invalid));
    assert_eq!(wm.present_subsurface(SHELL, m, 1, Vec::new()), Err(DisplayError::Invalid));
}

#[test]
fn a_mirror_is_drawn_again_as_its_source_changes() {
    use crate::mirrors::{Due, PERIOD_NS};
    let mut wm = wm();
    let (_, id) = background(&mut wm);
    draw(&mut wm, OTHER, id, 500, 300);
    let host = agent_window(&mut wm);
    let m = wm.create_mirror(SHELL, host, id).unwrap();
    // Not placed: no one sees it.
    assert!(wm.mirrors_due(10).is_empty() && wm.mirror_deadline().is_none());
    place_mirror(&mut wm, host, &[m]);
    let all = Due { id: m, source: Some(id), size: (300, 180), changed: None, background: 0xFF20_2020 };
    assert_eq!(wm.mirrors_due(10), [all]);
    wm.take_damage();
    wm.mirror_made(m, 10, (300, 180));
    // Its place is composed again, on the screen.
    let place = PREVIEW.translate(900, 300);
    assert!(wm.take_damage().iter().any(|r| r.contains_rect(&place)));
    assert!(wm.mirrors_due(10 + PERIOD_NS).is_empty());
    // A line the source draws: that, once the period is over.
    wm.present(OTHER, id, 1, vec![dp::Rect::new(0, 280, 500, 20)], Vec::new(), Vec::new()).unwrap();
    assert_eq!(wm.mirror_deadline(), Some(10 + PERIOD_NS));
    assert!(wm.mirrors_due(10 + PERIOD_NS - 1).is_empty());
    let line = Due { changed: Some(Rect::new(0, 280, 500, 20)), ..all };
    assert_eq!(wm.mirrors_due(10 + PERIOD_NS), [line]);
    // Gone, it shows its background.
    wm.mirror_made(m, 10 + PERIOD_NS, (300, 180));
    wm.destroy(OTHER, id, 0).unwrap();
    assert_eq!(wm.mirrors_due(10 + 2 * PERIOD_NS), [Due { source: None, ..all }]);
}

#[test]
fn a_headless_window_draws_as_its_mirror_is_seen() {
    use crate::mirrors::PERIOD_NS;
    let mut wm = wm();
    let (_, id) = background(&mut wm);
    draw(&mut wm, OTHER, id, 500, 300);
    let host = agent_window(&mut wm);
    let m = wm.create_mirror(SHELL, host, id).unwrap();
    place_mirror(&mut wm, host, &[m]);
    sent(&mut wm);
    // The screen's frames do not acknowledge it; its picture does.
    wm.frames_done(5, 16);
    assert!(!sent_to(&mut wm, id).iter().any(|e| matches!(e, WindowEvent::FrameDone { .. })));
    wm.mirror_made(m, 10, (300, 180));
    assert!(sent_to(&mut wm, id).contains(&WindowEvent::FrameDone { shown: 0, seen_ns: 10, period_ns: PERIOD_NS }));
    // Once its mirror is not seen (the agent's window goes), it waits.
    wm.present(OTHER, id, 1, Vec::new(), Vec::new(), Vec::new()).unwrap();
    wm.destroy(SHELL, host, 20).unwrap();
    assert!(wm.mirrors_due(20 + PERIOD_NS).is_empty());
    wm.frames_done(30, 16);
    assert!(!sent_to(&mut wm, id).iter().any(|e| matches!(e, WindowEvent::FrameDone { .. })));
}

// ---- the workspace (the shell's Agentic Mode) -----------------------------------------

/// The part of the screen the tests' workspace gives windows.
const STAGE: Rect = Rect::new(440, 16, 824, 712);

/// The shell's desktop and its workspace over it, with [`STAGE`] for its
/// stage: the workspace's id.
fn workspace(wm: &mut Wm<()>) -> u32 {
    wm.create_window(SHELL, spec(WindowKind::Desktop, 1280, 800), 0).unwrap();
    let id = wm.create_window(SHELL, spec(WindowKind::Workspace, 1280, 800), 0).unwrap();
    let stage = dp::Rect::new(STAGE.x, STAGE.y, STAGE.w as u32, STAGE.h as u32);
    wm.set_stage(SHELL, id, stage).unwrap();
    sent(wm);
    id
}

#[test]
fn the_workspace_is_the_shells_alone_and_fills_the_screen() {
    let mut wm = wm();
    for client in [APP, IMPOSTOR, AGENT] {
        assert_eq!(wm.create_window(client, spec(WindowKind::Workspace, 100, 100), 0), Err(DisplayError::Denied));
    }
    // Wherever and however large the shell asks for it.
    let id = wm.create_window(SHELL, spec_at(WindowKind::Workspace, Rect::new(40, 40, 300, 200)), 0).unwrap();
    assert_eq!(wm.window(id).map(|w| (w.client_rect, w.opaque())), Some((SCREEN, true)));
}

#[test]
fn the_workspace_lies_over_the_desktop_and_under_every_window() {
    let mut wm = wm();
    let desktop = wm.create_window(SHELL, spec(WindowKind::Desktop, 1280, 800), 0).unwrap();
    let app = wm.create_window(APP, spec(WindowKind::Normal, 600, 400), 0).unwrap();
    let panel = wm.create_window(SHELL, spec_at(WindowKind::Panel, Rect::new(0, 752, 1280, 48)), 0).unwrap();
    // Made last, it still goes under what applications show.
    let ws = wm.create_window(SHELL, spec(WindowKind::Workspace, 1280, 800), 0).unwrap();
    assert_eq!(wm.paint_order(), [desktop, ws, app, panel]);
    // A window raised stays over it, and it hides the desktop.
    wm.activate(SHELL, app, 1).unwrap();
    assert_eq!(wm.paint_order(), [desktop, ws, app, panel]);
    draw(&mut wm, SHELL, ws, 1280, 800);
    assert_eq!(wm.covering(SCREEN), wm.paint_order().iter().position(|&id| id == ws));
}

#[test]
fn the_workspace_takes_the_keyboard_when_no_window_has_it() {
    let mut wm = wm();
    let ws = workspace(&mut wm);
    // Nothing else could: it has it as it comes.
    assert_eq!(wm.focused(), Some(ws));
    wm.key(keys::H, true, 1);
    assert!(sent_to(&mut wm, ws).iter().any(|e| matches!(e, WindowEvent::Key { code: keys::H, pressed: true, .. })));
    // A window that opens takes it, and gives it back as it goes.
    let app = wm.create_window(APP, spec(WindowKind::Normal, 600, 400), 2).unwrap();
    assert_eq!(wm.focused(), Some(app));
    wm.minimize(SHELL, app, 3).unwrap();
    assert_eq!(wm.focused(), Some(ws));
    wm.activate(SHELL, app, 4).unwrap();
    assert_eq!(wm.focused(), Some(app));
    // Pressed beside the window, the workspace has it again; the window
    // stays where it is, over it.
    wm.pointer_moved(100, 400);
    wm.pointer_button(0, true, 5);
    wm.pointer_button(0, false, 6);
    assert_eq!(wm.focused(), Some(ws));
    assert_eq!(wm.paint_order().last(), Some(&app));
    wm.destroy_window(app);
    assert_eq!(wm.focused(), Some(ws));
}

#[test]
fn a_workspace_made_while_a_window_has_the_keyboard_leaves_it_there() {
    let mut wm = wm();
    let app = desktop(&mut wm);
    let ws = wm.create_window(SHELL, spec(WindowKind::Workspace, 1280, 800), 0).unwrap();
    assert_eq!(wm.focused(), Some(app));
    // Not behind the lock either, whatever is pressed.
    wm.create_window(LOCK, spec(WindowKind::Lock, 1280, 800), 0).unwrap();
    wm.lock_now();
    wm.destroy_window(app);
    assert_ne!(wm.focused(), Some(ws));
}

#[test]
fn pressing_the_workspace_closes_the_shells_popup() {
    let mut wm = wm();
    let ws = workspace(&mut wm);
    let menu = wm.create_window(SHELL, spec_at(WindowKind::Popup, Rect::new(900, 40, 300, 300)), 0).unwrap();
    assert_eq!(wm.focused(), Some(menu));
    wm.pointer_moved(200, 600);
    wm.pointer_button(0, true, 1);
    assert!(wm.window(menu).unwrap().dismissed);
    assert_eq!(wm.focused(), Some(ws));
}

#[test]
fn windows_go_on_the_workspaces_stage() {
    let mut wm = wm();
    let ws = workspace(&mut wm);
    assert_eq!(wm.work_area(), STAGE);
    // A window opens in the middle of the stage, and fills it maximised.
    let app = wm.create_window(APP, spec(WindowKind::Normal, 600, 400), 0).unwrap();
    let frame = wm.window(app).unwrap().frame();
    assert_eq!(frame.center(), STAGE.center());
    wm.arrange(SHELL, app, dp::arrangement::MAXIMIZE, 1).unwrap();
    assert_eq!(wm.window(app).unwrap().frame(), STAGE);
    wm.arrange(SHELL, app, dp::arrangement::SNAP_LEFT, 2).unwrap();
    assert!(STAGE.contains_rect(&wm.window(app).unwrap().frame()));
    assert_eq!(wm.window(app).unwrap().frame().x, STAGE.x);
    // Without the workspace, windows have the screen again.
    wm.arrange(SHELL, app, dp::arrangement::MAXIMIZE, 3).unwrap();
    wm.destroy(SHELL, ws, 4).unwrap();
    assert_eq!(wm.work_area(), SCREEN);
    assert_eq!(wm.window(app).unwrap().frame(), SCREEN);
}

#[test]
fn a_stage_is_set_by_the_shell_for_its_workspace_alone() {
    let mut wm = wm();
    let app = desktop(&mut wm);
    let ws = wm.create_window(SHELL, spec(WindowKind::Workspace, 1280, 800), 0).unwrap();
    let desktop_area = wm.work_area();
    let stage = dp::Rect::new(STAGE.x, STAGE.y, STAGE.w as u32, STAGE.h as u32);
    assert_eq!(wm.set_stage(APP, ws, stage), Err(DisplayError::Denied));
    assert_eq!(wm.set_stage(AGENT, ws, stage), Err(DisplayError::Denied));
    assert_eq!(wm.set_stage(SHELL, app, stage), Err(DisplayError::NoSuchWindow));
    let panel = wm.windows().find(|w| w.kind == WindowKind::Panel).map(|w| w.id).unwrap();
    assert_eq!(wm.set_stage(SHELL, panel, stage), Err(DisplayError::Invalid));
    // Too small for a window, or not on the screen.
    for bad in [
        dp::Rect::new(0, 0, 100, 600),
        dp::Rect::new(0, 0, 600, 100),
        dp::Rect::new(900, 16, 824, 712),
        dp::Rect::new(-10, 16, 824, 712),
        dp::Rect::new(0, 0, u32::MAX, 712),
    ] {
        assert_eq!(wm.set_stage(SHELL, ws, bad), Err(DisplayError::Invalid), "{bad:?}");
    }
    assert_eq!(wm.work_area(), desktop_area);
    // Set, it is the work area, over the taskbar's; a window placed by the
    // window system moves into it.
    assert_eq!(wm.set_stage(SHELL, ws, stage), Ok(()));
    assert_eq!(wm.work_area(), STAGE);
    assert_eq!(wm.window(app).unwrap().frame().center(), STAGE.center());
    // The lock leaves it as it is.
    wm.create_window(LOCK, spec(WindowKind::Lock, 1280, 800), 0).unwrap();
    wm.lock_now();
    assert_eq!(wm.work_area(), STAGE);
}

#[test]
fn the_shell_hears_its_keys_on_its_workspace() {
    let mut wm = wm();
    let app = desktop(&mut wm);
    let taskbar = wm.windows().find(|w| w.kind == WindowKind::Panel).map(|w| w.id).unwrap();
    // Super+A on the desktop: the taskbar hears it, and no window does.
    wm.key(keys::LEFTMETA, true, 1);
    wm.key(keys::A, true, 1);
    wm.key(keys::A, false, 1);
    wm.key(keys::LEFTMETA, false, 2);
    let events = sent(&mut wm);
    assert!(events.contains(&(taskbar, WindowEvent::ModeKey {})));
    let typed = |e: &WindowEvent| matches!(e, WindowEvent::Key { code: keys::A, pressed: true, .. });
    assert!(!events.iter().any(|(to, e)| *to == app && typed(e)));
    // With a workspace, it does: the taskbar is gone then.
    let ws = wm.create_window(SHELL, spec(WindowKind::Workspace, 1280, 800), 3).unwrap();
    sent(&mut wm);
    wm.key(keys::LEFTMETA, true, 4);
    wm.key(keys::A, true, 4);
    wm.key(keys::A, false, 4);
    wm.key(keys::SPACE, true, 5);
    wm.key(keys::SPACE, false, 5);
    wm.key(keys::LEFTMETA, false, 6);
    let heard = sent_to(&mut wm, ws);
    assert!(heard.contains(&WindowEvent::ModeKey {}) && heard.contains(&WindowEvent::AgentKey {}));
    // And of the windows, as the taskbar does.
    wm.create_window(OTHER, spec(WindowKind::Normal, 300, 200), 7).unwrap();
    assert!(sent_to(&mut wm, ws).contains(&WindowEvent::WindowsChanged {}));
}

// ---- asking for consent ----------------------------------------------------------------------

#[test]
fn the_shell_hears_what_lies_over_where_it_asks_for_consent() {
    let mut wm = wm();
    let app = desktop(&mut wm);
    // The agent's window, at the right, with the question at its foot.
    let panel = wm.create_window(SHELL, spec_at(WindowKind::Panel, Rect::new(900, 200, 360, 500)), 0).unwrap();
    let ask = dp::Rect::new(14, 300, 332, 150);
    draw(&mut wm, APP, app, 600, 400);
    sent(&mut wm);
    assert_eq!(wm.guard(APP, app, ask), Err(DisplayError::Denied));
    assert_eq!(wm.guard(IMPOSTOR, panel, ask), Err(DisplayError::Denied));
    assert_eq!(wm.guard(SHELL, app, ask), Err(DisplayError::NoSuchWindow));
    assert_eq!(wm.guard(SHELL, panel, ask), Ok(()));
    let covered = |covered| WindowEvent::Covered { covered };
    // The application's window lies under the panel, not over it.
    wm.refresh_guards();
    assert_eq!(sent_to(&mut wm, panel), []);
    // Its menu opens over the question, all but the button at its right.
    wm.focus(Some(app));
    let menu = wm.create_window(APP, spec_at(WindowKind::Popup, Rect::new(880, 480, 250, 200)), 1).unwrap();
    draw(&mut wm, APP, menu, 250, 200);
    wm.refresh_guards();
    wm.refresh_guards();
    assert_eq!(sent_to(&mut wm, panel).iter().filter(|e| **e == covered(true)).count(), 1);
    // It goes, and a click where it was comes before any frame: the shell
    // hears of the one before the other.
    wm.destroy_window(menu);
    wm.pointer_moved(1000, 600);
    wm.pointer_button(0, true, 3);
    let heard = sent_to(&mut wm, panel);
    let at = |what: &dyn Fn(&WindowEvent) -> bool| heard.iter().position(what);
    let told = at(&|e| *e == covered(false)).expect("told that the menu went");
    let press = at(&|e| matches!(e, WindowEvent::PointerButton { pressed: true, .. })).expect("pressed");
    assert!(told < press, "{heard:?}");
}

#[test]
fn only_what_is_asked_is_guarded_and_only_from_others() {
    let mut wm = wm();
    let app = desktop(&mut wm);
    draw(&mut wm, APP, app, 600, 400);
    // The workspace asks beside its stage, over which a window lies.
    let ws = wm.create_window(SHELL, spec(WindowKind::Workspace, 1280, 800), 0).unwrap();
    wm.guard(SHELL, ws, dp::Rect::new(20, 500, 300, 150)).unwrap();
    // The shell's own notification is no other program's.
    let note = wm.create_window(SHELL, spec_at(WindowKind::Notification, Rect::new(100, 550, 360, 88)), 0).unwrap();
    draw(&mut wm, SHELL, note, 360, 88);
    let heard = |wm: &mut Wm<()>| {
        wm.refresh_guards();
        let told = sent_to(wm, ws);
        told.iter().rev().find_map(|e| match e {
            WindowEvent::Covered { covered } => Some(*covered),
            _ => None,
        })
    };
    assert_eq!(heard(&mut wm), None);
    // The window, whose title bar counts too, is dragged over the question.
    let t = wm.window(app).unwrap().title_rect();
    wm.pointer_moved(t.x + 60, t.y + 10);
    wm.pointer_button(0, true, 1);
    wm.pointer_moved(t.x + 60 - 200, t.y + 10 + 380);
    assert_eq!(heard(&mut wm), Some(true));
    wm.pointer_moved(t.x + 60, t.y + 10);
    assert_eq!(heard(&mut wm), Some(false));
    // Once it asks nothing, nothing covers it.
    wm.pointer_moved(t.x + 60 - 200, t.y + 10 + 380);
    assert_eq!(heard(&mut wm), Some(true));
    wm.guard(SHELL, ws, dp::Rect::new(0, 0, 0, 0)).unwrap();
    assert_eq!(heard(&mut wm), Some(false));
    assert_eq!(heard(&mut wm), None);
}
