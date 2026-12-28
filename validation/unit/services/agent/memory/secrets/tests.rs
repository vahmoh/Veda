// SPDX-FileCopyrightText: © 2026 Saeed Mohammadi Gahrooei
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `agent::memory::secrets`.

use super::*;

#[test]
fn finds_secrets() {
    for (text, kind) in [
        ("Card 4111 1111 1111 1111", CARD),
        ("Card 4111-1111-1111-1111 12/27", CARD),
        ("My password is hunter2", PASSWORD),
        ("wifi passcode: sunflower", PASSWORD),
        ("password=hunter2", PASSWORD),
        ("The password for the home wifi is Tr0ub4dor", PASSWORD),
        ("the PIN is 4821", PASSWORD),
        ("code is 662301", PASSWORD),
        ("The alarm code is 4 8 2 1", PASSWORD),
        ("Their seed phrase is apple banana cherry", PASSWORD),
        ("key sk-live-AbC123dEf456GhI789", KEY),
        ("token ghp_16C7e42F292c6912E7710c838347Ae178B4a", KEY),
        ("AKIAIOSFODNN7EXAMPLE", KEY),
        ("The API key is 9f86d081884c7d659a2feaa0c55ad015a3bf4f1b", KEY),
        ("Their wifi key is sunflower", KEY),
        ("SSN 078-05-1120", IDENTITY),
        ("Passport number: 123456789", IDENTITY),
    ] {
        assert_eq!(secret(text), Some(kind), "{text}");
    }
}

#[test]
fn leaves_ordinary_facts() {
    for text in [
        "",
        "Likes password managers",
        "Their password manager is 1Password",
        "Their password is in their notebook",
        "Lives at 221B Baker Street",
        "Their phone number is 07700 900123",
        "Born in 1990",
        "Order number 4111",
        "Postcode is SW1A 1AA",
        "Their zip code is 90210",
        "Their flight code is BA0287",
        "Prefers the 1234 Main Street office",
        "The house key is under the mat",
        "Their blog is alexsmith2.blogspot.com/2019/05/first-post",
        "Keeps tax papers in /home/alex/Documents/Tax2024",
        "Meeting at 10:30 on 2026-12-14",
        "On holiday 2026-12-14 to 2026-12-28",
        "Their card ends in 1111",
        "Works as a software engineer at Acme",
    ] {
        assert_eq!(secret(text), None, "{text}");
    }
}
