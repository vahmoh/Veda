// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `guest_sys::retry`.

use super::*;

#[test]
fn waits_grow_to_the_most_and_start_again_after_a_success() {
    let mut b = Backoff::new(Duration::from_secs(1), Duration::from_secs(5));
    let waits: Vec<u64> = (0..5).map(|_| b.delay().as_secs()).collect();
    assert_eq!(waits, [1, 2, 4, 5, 5]);
    b.reset();
    assert_eq!(b.delay(), Duration::from_secs(1));
}

#[test]
fn a_device_is_served_again_after_its_thread_ends_later_each_time() {
    fn quick(_: ()) {}
    fn slow(_: ()) {
        std::thread::sleep(Duration::from_millis(200));
    }
    let period = Duration::from_secs(1);
    let mut served: Served<u32> = Served::new(period);
    let start = Instant::now();
    served.update(vec![(1, ())], start, quick);
    // Ended at once: served again a period later, then two.
    std::thread::sleep(Duration::from_millis(50));
    served.update(vec![(1, ())], start, quick);
    assert!(!served.serving(&1));
    let mut again = start + period;
    served.update(vec![(1, ())], again, quick);
    std::thread::sleep(Duration::from_millis(50));
    served.update(vec![(1, ())], again, quick);
    served.update(vec![(1, ())], again + period, quick);
    assert!(!served.serving(&1), "not before two periods");
    again += 2 * period;
    served.update(vec![(1, ())], again, slow);
    assert!(served.serving(&1));
    // Gone: forgotten, and served at once when it comes again.
    served.update(vec![], again, slow);
    served.update(vec![(1, ())], again, slow);
    assert!(served.serving(&1));
}

#[test]
fn sessions_go_on_until_what_is_served_is_gone() {
    let mut attached = 0;
    let mut served = 0;
    let why = sessions(
        "test",
        || {
            attached += 1;
            if attached == 1 { Err(String::from("not yet")) } else { Ok(attached) }
        },
        |session| {
            served += 1;
            Ok(if session < 4 { Ended::Left } else { Ended::Gone(String::from("unplugged")) })
        },
    );
    assert_eq!((why.as_str(), attached, served), ("unplugged", 4, 3));
}
