// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `web::url`.

use super::*;
use alloc::string::ToString;

#[test]
fn parses_urls() {
    let u = Url::parse("https://api.example.com/v1/messages").unwrap();
    assert_eq!(
        (u.scheme.as_str(), u.host.as_str(), u.port, u.path.as_str()),
        ("https", "api.example.com", 443, "/v1/messages")
    );
    assert!(u.secure());
    assert_eq!(u.host_header(), "api.example.com");
    let u = Url::parse("http://10.0.2.2:8080").unwrap();
    assert_eq!((u.port, u.path.as_str(), u.host_header().as_str()), (8080, "/", "10.0.2.2:8080"));
    let u = Url::parse("HTTP://[::1]:81?x=1").unwrap();
    assert_eq!((u.host.as_str(), u.port, u.path.as_str()), ("::1", 81, "/?x=1"));
    assert_eq!(u.host_header(), "[::1]:81");
    assert_eq!(u.to_string(), "http://[::1]:81/?x=1");
    let u = Url::parse("http://[2001:db8::1]:8080/x").unwrap();
    assert_eq!((u.host.as_str(), u.port, u.host_header().as_str()), ("2001:db8::1", 8080, "[2001:db8::1]:8080"));
    // The fragment is not part of what is fetched.
    assert_eq!(Url::parse("http://example.com:8080/a/b?q=1#frag").unwrap().path, "/a/b?q=1");
    assert_eq!(Url::parse("http://h#f").unwrap().path, "/");
    for bad in [
        "ftp://x",
        "ws://x",
        "wss://x",
        "http://",
        "http://a b/",
        "http://u@h/",
        "http://h:99999/",
        "http://h/a b",
        "nourl",
        "http://h:0/",
    ] {
        assert_eq!(Url::parse(bad), Err(WebError::BadUrl), "{bad}");
    }
}

#[test]
fn resolves_references() {
    // RFC 3986, section 5.4: its examples whose results are HTTP URLs.
    let base = Url::parse("http://a/b/c/d;p?q").unwrap();
    for (reference, target) in [
        ("g", "http://a/b/c/g"),
        ("./g", "http://a/b/c/g"),
        ("g/", "http://a/b/c/g/"),
        ("/g", "http://a/g"),
        ("//g", "http://g/"),
        ("?y", "http://a/b/c/d;p?y"),
        ("g?y", "http://a/b/c/g?y"),
        ("#s", "http://a/b/c/d;p?q"),
        ("g#s", "http://a/b/c/g"),
        (";x", "http://a/b/c/;x"),
        ("", "http://a/b/c/d;p?q"),
        (".", "http://a/b/c/"),
        ("./", "http://a/b/c/"),
        ("..", "http://a/b/"),
        ("../", "http://a/b/"),
        ("../g", "http://a/b/g"),
        ("../..", "http://a/"),
        ("../../g", "http://a/g"),
        ("../../../g", "http://a/g"),
        ("/./g", "http://a/g"),
        ("/../g", "http://a/g"),
        ("g.", "http://a/b/c/g."),
        ("..g", "http://a/b/c/..g"),
        ("./../g", "http://a/b/g"),
        ("./g/.", "http://a/b/c/g/"),
        ("g/./h", "http://a/b/c/g/h"),
        ("g/../h", "http://a/b/c/h"),
        ("g;x=1/../y", "http://a/b/c/y"),
        ("https://other.example:8443/x", "https://other.example:8443/x"),
    ] {
        assert_eq!(base.join(reference).unwrap().to_string(), target, "{reference}");
    }
    assert_eq!(base.join("ftp://a/"), Err(WebError::BadUrl));
    assert_eq!(base.join("g h"), Err(WebError::BadUrl));
    let secure = Url::parse("https://h:8443/a/b").unwrap();
    assert_eq!(secure.join("//other/x").unwrap().to_string(), "https://other/x");
    assert_eq!(secure.join("c").unwrap().to_string(), "https://h:8443/a/c");
}

#[test]
fn encodes_query_components() {
    let u = Url::parse("https://api.example.com/v1/speak")
        .unwrap()
        .with_query("model", "aura-2-thalia-en")
        .with_query("q", "a b&c/é~-._");
    assert_eq!(u.path, "/v1/speak?model=aura-2-thalia-en&q=a%20b%26c%2F%C3%A9~-._");
}
