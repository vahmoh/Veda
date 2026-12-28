// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `models::aloud`.

use super::*;

#[test]
fn no_answers_but_before_a_number() {
    assert_eq!(aloud("No. The answer is no."), "No\u{200b}. The answer is no\u{200b}.");
    for other in ["Take No. 5.", "Casino.", "No, not now.", "No!", "Is it so? Yes."] {
        assert_eq!(aloud(other), other);
    }
}

#[test]
fn a_time_is_said_as_people_say_it() {
    for (written, said) in [
        ("It's 7:00.", "It's 7 o'clock."),
        ("It's 7:00 AM.", "It's 7 a.m.."),
        ("At 7:00pm, or 9am.", "At 7 p.m., or 9 a.m.."),
        ("Wake me at 3:05 PM tomorrow.", "Wake me at 3 oh 5 p.m. tomorrow."),
        ("(10:30)", "(10 30)"),
        ("At 07:45 or 14:00?", "At 7 45 or 14 hundred?"),
        ("0:00", "midnight"),
        ("At 9 a.m. and 5 PM", "At 9 a.m. and 5 p.m."),
        ("I am up at 7 am.", "I am up at 7 a.m.."),
    ] {
        assert_eq!(aloud(written), said, "{written}");
    }
    // No times.
    for other in ["16:9", "25:00", "7:60", "1:02:03", "a:00", ":30", "7:", "I am", "Note: 100"] {
        assert_eq!(aloud(other), other);
    }
}

#[test]
fn units_and_signs_are_words() {
    for (written, said) in [
        ("It's 21°C, or -3 °C.", "It's 21 degrees Celsius, or -3 degrees Celsius."),
        ("1 km is 0.62 miles; 5 km is more.", "1 kilometre is 0.62 miles; 5 kilometres is more."),
        ("Turn it by 90°.", "Turn it by 90 degrees."),
        ("100 km/h for 20min", "100 kilometres an hour for 20 minutes"),
        ("2 + 2 = 4", "2 + 2 equals 4"),
        ("6 × 7 − 2 ÷ 1", "6 times 7 minus 2 divided by 1"),
        ("~5 minutes, or ≈ 6", "about 5 minutes, or about 6"),
    ] {
        assert_eq!(aloud(written), said, "{written}");
    }
    // Units of nothing, and numbers that end in a letter.
    for other in ["The min of both.", "Press h.", "The 90s", "5G", "~/Projects", "1.5GB", "a 4K screen", "3rd"] {
        assert_eq!(aloud(other), other);
    }
}

#[test]
fn the_dot_of_a_name_is_said() {
    for (written, said) in [
        ("I changed main.rs.", "I changed main dot rs."),
        ("See www.example.com, please.", "See www dot example dot com, please."),
        ("libssl.so.3", "libssl dot so dot 3"),
        ("app-0.1.2.tar.gz", "app-0.1.2 dot tar dot gz"),
    ] {
        assert_eq!(aloud(written), said, "{written}");
    }
    for other in ["e.g. this", "9 a.m.", "in the U.S. too", "It is 3.5.", "v0.1.0", "Done.Next", "Well...maybe", ".rs"]
    {
        assert_eq!(aloud(other), other);
    }
}

#[test]
fn words_stay_and_anything_can_be_read() {
    let plain = "Sure, let me look… \"The dunes\" are lovely (really).";
    assert_eq!(aloud(plain), plain);
    assert_eq!(aloud("  one\t two\n"), "one two");
    assert_eq!(aloud(""), "");
    for odd in
        [".", "...", "°", "5°.", ":", "é:00", "٣:٠٠", "1:é0", "no.", "~", "a.b.c.d", "=.=", "\u{200b}.", "9.9.9.é"]
    {
        let _ = aloud(odd);
    }
}
