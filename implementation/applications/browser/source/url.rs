// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Addresses as people read them, and what they say of a page. The engine
//! parses addresses as the web does; this only looks at their parts.

use alloc::string::String;
use alloc::vec::Vec;

/// The browser's own pages: the new tab's.
pub const NEW_TAB: &str = "about:newtab";

/// `url`'s scheme, as written (`https` of `https://example.com`), if it
/// starts with one.
pub fn scheme(url: &str) -> Option<&str> {
    let (scheme, _) = url.split_once(':')?;
    let mut chars = scheme.chars();
    let first = chars.next()?;
    let valid = first.is_ascii_alphabetic() && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'));
    valid.then_some(scheme)
}

/// The host of a hierarchical address (`scheme://user@host:port/path`):
/// `host`, without its port, or an IPv6 literal with its brackets.
pub fn host(url: &str) -> Option<&str> {
    let rest = url.split_once("://")?.1;
    let authority = &rest[..authority_end(rest)];
    let authority = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
    let host = if authority.starts_with('[') {
        &authority[..authority.find(']').map_or(authority.len(), |i| i + 1)]
    } else {
        authority.split_once(':').map_or(authority, |(h, _)| h)
    };
    (!host.is_empty()).then_some(host)
}

/// Whether `url` is a page of the network's (HTTP, with or without TLS).
pub fn is_web(url: &str) -> bool {
    scheme(url).is_some_and(|s| s.eq_ignore_ascii_case("http") || s.eq_ignore_ascii_case("https"))
}

/// What names a page that has no title: its host without `www.`, or else
/// the address.
pub fn short(url: &str) -> String {
    if url == NEW_TAB || url.is_empty() {
        return String::from("New tab");
    }
    match host(url) {
        Some(h) => String::from(h.strip_prefix("www.").unwrap_or(h)),
        None => String::from(url),
    }
}

/// Where the authority (`user@host:port`) that `rest` starts with ends: at
/// the path, the query or the fragment. A backslash ends it too, which the
/// web reads as a slash there (`https://a.example\@b.example` is a page of
/// `a.example`).
fn authority_end(rest: &str) -> usize {
    rest.find(['/', '\\', '?', '#']).unwrap_or(rest.len())
}

/// `url` as the address bar shows it while it is not being edited: without
/// `https://`, which the padlock says, nor a lone `/` after the host. A
/// web address is shown without the name and password before its host,
/// which pass for the site's own name
/// (`https://bank.example@elsewhere.example/`), and with what its path
/// spells in any language as people read it, not as bytes (`%E6%97%A5`).
pub fn display(url: &str) -> String {
    if url == NEW_TAB {
        return String::new();
    }
    let web = match url.split_once("://") {
        Some((scheme, rest)) if is_web(url) => {
            let (authority, after) = rest.split_at(authority_end(rest));
            let host = authority.rsplit_once('@').map_or(authority, |(_, host)| host);
            let mut shown = String::with_capacity(url.len());
            shown.push_str(scheme);
            shown.push_str("://");
            shown.push_str(host);
            shown.push_str(&readable(after));
            Some(shown)
        }
        _ => None,
    };
    let url = web.as_deref().unwrap_or(url);
    let rest = url.strip_prefix("https://").unwrap_or(url);
    let trimmed = match rest.find('/') {
        Some(i) if i + 1 == rest.len() && !rest[..i].contains(['?', '#']) => &rest[..i],
        _ => rest,
    };
    String::from(trimmed)
}

/// The byte a `%XX` escape at the start of `text` stands for.
fn escaped(text: &[u8]) -> Option<u8> {
    let hex = |b: u8| (b as char).to_digit(16);
    match text {
        [b'%', high, low, ..] => Some((hex(*high)? * 16 + hex(*low)?) as u8),
        _ => None,
    }
}

/// Whether `c`, escaped in an address, is shown as itself: a letter or a
/// sign of a language's writing. Not ASCII, whose escapes mean something
/// else than the characters do (`%2F` is no `/`), and nothing that shows
/// as nothing, or as a blank, or turns the text around: an address is
/// shown as what it is.
fn reads(c: char) -> bool {
    let n = c as u32;
    !(c.is_ascii()
        || c.is_control()
        || c.is_whitespace()
        || matches!(
            n,
            0xAD | 0x34F
                | 0x61C
                | 0x115F..=0x1160
                | 0x17B4..=0x17B5
                | 0x180B..=0x180F
                | 0x200B..=0x200F
                | 0x202A..=0x202E
                | 0x2060..=0x206F
                | 0x2800
                | 0x3164
                | 0xE000..=0xF8FF
                | 0xFE00..=0xFE0F
                | 0xFEFF
                | 0xFFA0
                | 0xFFF0..=0xFFFF
                | 0xE0000..=0x10FFFF
        ))
}

/// `part` of an address (its path, query and fragment) with the escapes
/// that spell letters shown as those letters ([`reads`]); the others stay
/// as they are.
fn readable(part: &str) -> String {
    let bytes = part.as_bytes();
    let mut out = String::with_capacity(part.len());
    let mut i = 0;
    while i < bytes.len() {
        // A run of escapes, and the bytes they stand for.
        let mut run: Vec<u8> = Vec::new();
        while let Some(b) = escaped(&bytes[i + 3 * run.len()..]) {
            run.push(b);
        }
        if run.is_empty() {
            // Not an escape: the character there, whole.
            let c = part[i..].chars().next().unwrap_or('%');
            out.push(c);
            i += c.len_utf8();
            continue;
        }
        let mut k = 0;
        while k < run.len() {
            let len = match run[k] {
                0xC2..=0xDF => 2,
                0xE0..=0xEF => 3,
                0xF0..=0xF4 => 4,
                _ => 1,
            };
            let c = run.get(k..k + len).and_then(|b| core::str::from_utf8(b).ok()).and_then(|s| s.chars().next());
            match c {
                Some(c) if reads(c) => out.push(c),
                Some(_) => out.push_str(&part[i + 3 * k..i + 3 * (k + len)]),
                None => {
                    out.push_str(&part[i + 3 * k..i + 3 * k + 3]);
                    k += 1;
                    continue;
                }
            }
            k += len;
        }
        i += 3 * run.len();
    }
    out
}

/// What `text`, a part of an address, says with its `%XX` escapes read:
/// itself, if what they spell is no text (not UTF-8).
pub fn unescape(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match escaped(&bytes[i..]) {
            Some(b) => {
                out.push(b);
                i += 3;
            }
            None => {
                out.push(bytes[i]);
                i += 1;
            }
        }
    }
    String::from_utf8(out).unwrap_or_else(|_| String::from(text))
}

/// `text` for a URL's query, as a form sends it: spaces as `+`, and every
/// byte but letters, digits and `-._~` as `%XX`.
pub fn encode_query(text: &str) -> String {
    let mut out = String::with_capacity(text.len() * 3);
    for b in text.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => out.push(b as char),
            b' ' => out.push('+'),
            b => {
                const HEX: &[u8; 16] = b"0123456789ABCDEF";
                out.push('%');
                out.push(HEX[(b >> 4) as usize] as char);
                out.push(HEX[(b & 15) as usize] as char);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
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
        assert_eq!(
            display("https://fa.wikipedia.org/wiki/%D8%A7%DB%8C%D8%B1%D8%A7%D9%86"),
            "fa.wikipedia.org/wiki/ایران"
        );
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
}
