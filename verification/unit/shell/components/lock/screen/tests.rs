// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `lock::screen`.

use super::*;

const S: u64 = 1_000_000_000;
/// One account, with a password, whose session is unlocked.
const ONE: Ask = Ask { password: true, chooses: false, signs_in: false };

#[test]
fn a_key_asks_and_the_right_password_unlocks() {
    let mut s = Screen::new(0, ONE);
    assert_eq!(s.phase(), Phase::Resting);
    assert!(!s.takes_keys() && s.card(0) == 0.0);
    s.input(S);
    assert!(s.takes_keys());
    assert!(s.card(S + ASK_NS / 4) > 0.3 && s.card(S + ASK_NS) == 1.0);
    // Nothing typed: Enter does nothing.
    assert_eq!(s.submit(2 * S, false, 0), Submit::Nothing);
    assert_eq!(s.submit(2 * S, true, 0), Submit::Check);
    assert_eq!(s.phase(), Phase::Checking);
    // Nothing more is taken while it is checked.
    assert!(!s.takes_keys());
    assert_eq!(s.submit(2 * S + 1, true, 0), Submit::Nothing);
    assert!(s.checking(2 * S + S / 2).is_some());
    s.checked(3 * S, true);
    assert_eq!(s.phase(), Phase::Unlocking);
    // Still locked through the dissolve; then unlocked, faded, closed.
    assert_eq!(s.tick(3 * S + UNLOCK_NS - 1, true), None);
    assert!(s.unlocking(3 * S + UNLOCK_NS / 2) > 0.0 && s.opacity(3 * S + UNLOCK_NS / 2) == 1.0);
    assert_eq!(s.tick(3 * S + UNLOCK_NS, true), Some(Due::Unlock));
    let faded = 3 * S + UNLOCK_NS;
    assert!(s.opacity(faded + FADE_NS / 2) < 1.0);
    assert_eq!(s.tick(faded + FADE_NS, true), Some(Due::Close));
    assert_eq!((s.phase(), s.opacity(faded + FADE_NS)), (Phase::Gone, 0.0));
    assert_eq!(s.tick(faded + 2 * FADE_NS, true), None);
}

#[test]
fn a_wrong_password_shakes_and_says_so_until_the_user_types() {
    let mut s = Screen::new(0, ONE);
    s.input(0);
    assert_eq!(s.submit(S, true, 0), Submit::Check);
    s.checked(2 * S, false);
    assert!(s.takes_keys());
    assert!(s.shake(2 * S + SHAKE_NS / 8).abs() > 0.2);
    assert_eq!(s.shake(2 * S + SHAKE_NS), 0.0);
    let said = s.message(2 * S + S, 0, false).unwrap();
    assert_eq!(said.0, Tone::Error);
    assert!(said.1.contains("isn't right"), "{}", said.1);
    // Gone as the user types again, or after a while.
    assert!(s.message(2 * S + WRONG_SHOWN_NS, 0, false).is_none());
    s.checked(2 * S, false);
    assert!(s.wrong(3 * S));
    s.typed(3 * S);
    assert!(!s.wrong(3 * S));
}

#[test]
fn too_many_wrong_passwords_wait_and_say_how_long() {
    let mut s = Screen::new(0, ONE);
    s.input(0);
    assert_eq!(s.submit(S, true, 30), Submit::Nothing);
    assert_eq!(s.phase(), Phase::Asking);
    let (tone, text) = s.message(S, 28, true).unwrap();
    // The wait comes before Caps Lock.
    assert_eq!((tone, text.as_str()), (Tone::Error, "Too many tries. Try again in 28 seconds."));
    assert_eq!(s.message(S, 0, true), Some((Tone::Warning, String::from("Caps Lock is on"))));
    assert_eq!(s.message(S, 0, false), None);
}

#[test]
fn without_a_password_enter_unlocks() {
    let mut s = Screen::new(0, Ask { password: false, ..ONE });
    // Resting, Enter only wakes it.
    assert_eq!(s.submit(0, false, 0), Submit::Nothing);
    s.input(0);
    let (tone, text) = s.message(0, 0, true).unwrap();
    assert_eq!((tone, text.as_str()), (Tone::Info, "No password is set. Press Enter to unlock."));
    // The accounts service still says: nothing typed is checked.
    assert_eq!(s.submit(S, false, 0), Submit::Check);
    assert_eq!(s.phase(), Phase::Checking);
    s.checked(2 * S, true);
    assert_eq!(s.phase(), Phase::Unlocking);
    // Signing in, it says so.
    let mut s = Screen::new(0, Ask { password: false, chooses: false, signs_in: true });
    s.input(0);
    assert_eq!(s.message(0, 0, false).unwrap().1, "No password is set. Press Enter to sign in.");
}

#[test]
fn with_several_accounts_one_is_chosen_first() {
    let several = Ask { password: false, chooses: true, signs_in: true };
    let mut s = Screen::new(0, several);
    s.input(S);
    assert!(s.choosing() && !s.takes_keys());
    assert_eq!(s.message(S, 0, false).unwrap().1, "Choose your account");
    // Nothing is checked before an account is chosen.
    assert_eq!(s.submit(S, true, 0), Submit::Nothing);
    s.choose(2 * S, true);
    assert!(s.takes_keys() && s.password());
    assert_eq!(s.submit(2 * S, false, 0), Submit::Nothing);
    // Esc goes back to the accounts, then the screen rests.
    s.back(3 * S);
    assert!(s.choosing());
    s.back(3 * S);
    assert_eq!(s.phase(), Phase::Resting);
    // Left alone choosing, it rests too.
    s.input(4 * S);
    assert_eq!(s.tick(4 * S + REST_AFTER_NS, true), None);
    assert_eq!(s.phase(), Phase::Resting);
    // With one account, Esc rests at once.
    let mut one = Screen::new(0, ONE);
    one.input(S);
    one.back(S);
    assert_eq!(one.phase(), Phase::Resting);
}

#[test]
fn left_alone_with_nothing_typed_it_rests() {
    let mut s = Screen::new(0, ONE);
    s.input(S);
    // Something typed keeps it asking.
    assert_eq!(s.tick(S + REST_AFTER_NS, false), None);
    assert_eq!(s.phase(), Phase::Asking);
    assert_eq!(s.next_frame(S + REST_AFTER_NS / 2, true), Some(S + REST_AFTER_NS));
    s.tick(S + REST_AFTER_NS, true);
    assert_eq!(s.phase(), Phase::Resting);
    // The card goes back down from where it was.
    let t = S + REST_AFTER_NS;
    assert!(s.card(t + ASK_NS / 2) < 1.0 && s.card(t + ASK_NS) == 0.0);
    // Esc on an empty field rests it at once.
    s.input(t + S);
    s.rest(t + S);
    assert_eq!(s.phase(), Phase::Resting);
}

#[test]
fn a_resting_screen_wants_no_frames() {
    let mut s = Screen::new(0, ONE);
    assert_eq!(s.next_frame(APPEAR_NS, true), None);
    s.input(S);
    // The card rising, then nothing but the rest that is due.
    assert_eq!(s.next_frame(S, true), Some(S + FRAME_NS));
    assert_eq!(s.next_frame(S + ASK_NS, false), None);
}

#[test]
fn it_fades_in_as_it_appears_but_not_when_shown_again() {
    let s = Screen::new(S, ONE);
    assert_eq!(s.opacity(S), 0.0);
    assert!(s.opacity(S + APPEAR_NS / 2) > 0.5);
    assert_eq!(s.opacity(S + APPEAR_NS), 1.0);
    assert_eq!(s.next_frame(S, true), Some(S + FRAME_NS));
    let again = Screen::relocked(S, ONE);
    assert_eq!(again.opacity(S), 1.0);
    assert_eq!(again.next_frame(S, true), None);
}

#[test]
fn a_wrong_password_flashes_the_ring() {
    let mut s = Screen::new(0, ONE);
    assert_eq!(s.flash(0), 0.0);
    s.input(0);
    s.submit(S, true, 0);
    s.checked(2 * S, false);
    assert_eq!(s.flash(2 * S), 1.0);
    assert!(s.flash(2 * S + SHAKE_NS / 2) < 0.5);
    assert_eq!(s.flash(2 * S + SHAKE_NS), 0.0);
}

#[test]
fn waits_read_as_people_say_them() {
    assert_eq!(duration(1), "1 second");
    assert_eq!(duration(28), "28 seconds");
    assert_eq!(duration(60), "1 minute");
    assert_eq!(duration(61), "2 minutes");
    assert_eq!(duration(900), "15 minutes");
}
