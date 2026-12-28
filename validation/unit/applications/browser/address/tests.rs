// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `browser::address`.

use super::*;
use crate::search::engine;

fn go(s: &str) -> Option<Meaning> {
    Some(Meaning::Go(s.to_string()))
}

fn search(s: &str) -> Option<Meaning> {
    Some(Meaning::Search(s.to_string()))
}

#[test]
fn addresses_with_schemes_go_as_typed() {
    assert_eq!(interpret("https://example.com/a?b=c"), go("https://example.com/a?b=c"));
    assert_eq!(interpret("about:blank"), go("about:blank"));
    assert_eq!(interpret("file:///home/user/a.html"), go("file:///home/user/a.html"));
    assert_eq!(interpret("data:text/html,<p>hi"), go("data:text/html,<p>hi"));
    // Spaces in a path, a query or a data URL's content, which the
    // engine escapes.
    assert_eq!(interpret("  https://example.com/a b?q=c d "), go("https://example.com/a b?q=c d"));
    assert_eq!(interpret("file:///home/user/My Pages/a.html"), go("file:///home/user/My Pages/a.html"));
    assert_eq!(interpret("data:text/html,<p>hello world"), go("data:text/html,<p>hello world"));
    assert_eq!(interpret("view-source:https://example.com/a b"), go("view-source:https://example.com/a b"));
    // Never a script, typed.
    assert_eq!(interpret("javascript:alert(1)"), search("javascript:alert(1)"));
}

#[test]
fn hosts_are_web_addresses() {
    assert_eq!(interpret("example.com"), go("https://example.com"));
    assert_eq!(interpret("en.wikipedia.org/wiki/Veda"), go("https://en.wikipedia.org/wiki/Veda"));
    assert_eq!(interpret("example.com:8443/x?y#z"), go("https://example.com:8443/x?y#z"));
    assert_eq!(interpret("bücher.de"), go("https://bücher.de"));
    assert_eq!(interpret("localhost:8080"), go("http://localhost:8080"));
    assert_eq!(interpret("localhost"), go("http://localhost"));
    assert_eq!(interpret("192.168.1.1/admin"), go("http://192.168.1.1/admin"));
    assert_eq!(interpret("10.0.2.2:8080/second"), go("http://10.0.2.2:8080/second"));
    assert_eq!(interpret("[::1]:3000"), go("http://[::1]:3000"));
    assert_eq!(interpret("router:80"), go("http://router:80"));
}

#[test]
fn the_rest_is_searched_for() {
    assert_eq!(interpret("   "), None);
    assert_eq!(interpret("veda os"), search("veda os"));
    assert_eq!(interpret("hello"), search("hello"));
    assert_eq!(interpret("1.5"), search("1.5"));
    assert_eq!(interpret("3.14159"), search("3.14159"));
    assert_eq!(interpret("example.com:99999"), search("example.com:99999"));
    assert_eq!(interpret("-bad-.com"), search("-bad-.com"));
    assert_eq!(interpret("what is 2+2?"), search("what is 2+2?"));
    // Words after a scheme, or a host with a space in it.
    assert_eq!(interpret("http: the protocol"), search("http: the protocol"));
    assert_eq!(interpret("about: this"), search("about: this"));
    assert_eq!(interpret("https://exa mple.com/"), search("https://exa mple.com/"));
    assert_eq!(interpret("view-source:view-source:a b"), search("view-source:view-source:a b"));
    assert_eq!(resolve("veda os", engine("duckduckgo")).unwrap(), "https://duckduckgo.com/?q=veda+os");
    assert_eq!(resolve("example.org", engine("google")).unwrap(), "https://example.org");
}
