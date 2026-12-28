// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `browser::url`.

use super::*;

#[test]
fn parts_of_addresses() {
    assert_eq!(scheme("https://example.com"), Some("https"));
    assert_eq!(scheme("about:blank"), Some("about"));
    assert_eq!(scheme("example.com:8080"), Some("example.com"));
    assert_eq!(scheme("1http://x"), None);
    assert_eq!(scheme("no scheme"), None);
    assert_eq!(host("https://user:pw@www.Example.com:8443/a?b#c"), Some("www.Example.com"));
    assert_eq!(host("http://[::1]:8080/"), Some("[::1]"));
    assert_eq!(host("http://localhost?x"), Some("localhost"));
    assert_eq!(host("about:blank"), None);
    assert!(is_web("HTTPS://a.b") && is_web("http://a") && !is_web("file:///a") && !is_web("about:blank"));
}

#[test]
fn what_people_read() {
    assert_eq!(short("https://www.example.com/page"), "example.com");
    assert_eq!(short("about:blank"), "about:blank");
    assert_eq!(short(NEW_TAB), "New tab");
    assert_eq!(display("https://example.com/"), "example.com");
    assert_eq!(display("https://example.com/a/"), "example.com/a/");
    assert_eq!(display("http://example.com/"), "http://example.com/");
    assert_eq!(display(NEW_TAB), "");
    assert_eq!(encode_query("a b&c=d/é"), "a+b%26c%3Dd%2F%C3%A9");
}

#[test]
fn an_address_shows_whose_page_it_is() {
    // The name and password before a web address's host pass for the
    // site's name: they are not shown.
    assert_eq!(display("https://www.bank.example@elsewhere.example/login"), "elsewhere.example/login");
    // A backslash ends the host as a slash does.
    assert_eq!(host("https://a.example\\@b.example/"), Some("a.example"));
    assert_eq!(display("https://a.example\\@b.example/x"), "a.example\\@b.example/x");
    assert_eq!(display("https://user:secret@example.com/"), "example.com");
    assert_eq!(display("http://a@b@example.com:8080/x?y@z"), "http://example.com:8080/x?y@z");
    assert_eq!(display("https://example.com/@user"), "example.com/@user");
    assert_eq!(display("https://example.com?next=a@b"), "example.com?next=a@b");
    // Other addresses are shown as they are.
    assert_eq!(display("file:///home/user/a@b.txt"), "file:///home/user/a@b.txt");
    assert_eq!(display("about:blank"), "about:blank");
    assert_eq!(display("data:text/plain,a%20b@c"), "data:text/plain,a%20b@c");
}

#[test]
fn an_address_reads_as_its_language_writes() {
    assert_eq!(display("https://ja.wikipedia.org/wiki/%E6%97%A5%E6%9C%AC"), "ja.wikipedia.org/wiki/日本");
    assert_eq!(display("https://fa.wikipedia.org/wiki/%D8%A7%DB%8C%D8%B1%D8%A7%D9%86"), "fa.wikipedia.org/wiki/ایران");
    assert_eq!(display("https://example.com/caf%C3%A9?q=%C3%BCber#%C3%A9"), "example.com/café?q=über#é");
    assert_eq!(display("https://example.com/%F0%9F%98%80"), "example.com/😀");
    // ASCII's escapes are not the characters: they stay.
    assert_eq!(display("https://example.com/a%20b%2Fc%3Fd%25e"), "example.com/a%20b%2Fc%3Fd%25e");
    // Nor is what is no text, or shows as nothing, or turns text around.
    assert_eq!(display("https://example.com/%FF%C3%28%E6%97"), "example.com/%FF%C3%28%E6%97");
    assert_eq!(display("https://example.com/a%E2%80%AEgpj.exe"), "example.com/a%E2%80%AEgpj.exe");
    assert_eq!(display("https://example.com/a%E2%80%8Bb%C2%A0c%C2%AD"), "example.com/a%E2%80%8Bb%C2%A0c%C2%AD");
    assert_eq!(display("https://example.com/%E6%97%A5%2F%E6%9C%AC%zz%4"), "example.com/日%2F本%zz%4");
    assert_eq!(display("https://example.com/100%"), "example.com/100%");
    // Letters written as themselves stay as they are, and the host is
    // the engine's to spell.
    assert_eq!(display("https://example.com/日本/%E8%AA%9E"), "example.com/日本/語");
    assert_eq!(display("https://xn--bcher-kva.example/%C3%BC"), "xn--bcher-kva.example/ü");
    assert_eq!(unescape("my%20report%20%E2%82%AC.pdf"), "my report €.pdf");
    assert_eq!(unescape("100%.txt"), "100%.txt");
    assert_eq!(unescape("bad%FFname"), "bad%FFname");
}
