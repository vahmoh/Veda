// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `editor::highlight`.

use super::*;
use alloc::string::String;

fn spans(lang: Language, lines: &[&str]) -> Vec<Vec<(String, Token)>> {
    let mut st = State::default();
    let mut all = Vec::new();
    for line in lines {
        let mut out = Vec::new();
        st = highlight_line(lang, line, st, &mut out);
        // Spans cover the line exactly, in order.
        let mut pos = 0;
        for s in &out {
            assert_eq!(s.start, pos, "{line:?}: {out:?}");
            assert!(s.end > s.start);
            pos = s.end;
        }
        assert_eq!(pos, line.len(), "{line:?}");
        all.push(
            out.iter()
                .filter(|s| s.token != Token::Text)
                .map(|s| (String::from(&line[s.start..s.end]), s.token))
                .collect(),
        );
    }
    all
}

fn tok(s: &str, t: Token) -> (String, Token) {
    (String::from(s), t)
}

#[test]
fn rust_tokens() {
    let r = spans(
        Language::Rust,
        &["#[derive(Debug)]", "pub fn main() -> u32 { let s = \"a\\\"b\"; println!(\"{}\", 'x', 0x1F); } // done"],
    );
    assert_eq!(r[0], [tok("#[derive(Debug)]", Token::Attribute)]);
    assert_eq!(
        r[1],
        [
            tok("pub", Token::Keyword),
            tok("fn", Token::Keyword),
            tok("main", Token::Function),
            tok("u32", Token::Type),
            tok("let", Token::Keyword),
            tok("\"a\\\"b\"", Token::String),
            tok("println!", Token::Macro),
            tok("\"{}\"", Token::String),
            tok("'x'", Token::String),
            tok("0x1F", Token::Number),
            tok("// done", Token::Comment),
        ]
    );
}

#[test]
fn multi_line_state() {
    let r = spans(Language::Rust, &["a /* one", "two /* nested */ still", "end */ fn", "let s = r#\"raw", "\"# + 1;"]);
    assert_eq!(r[0], [tok("/* one", Token::Comment)]);
    assert_eq!(r[1], [tok("two /* nested */ still", Token::Comment)]);
    assert_eq!(r[2], [tok("end */", Token::Comment), tok("fn", Token::Keyword)]);
    assert_eq!(r[3], [tok("let", Token::Keyword), tok("r#\"raw", Token::String)]);
    assert_eq!(r[4], [tok("\"#", Token::String), tok("1", Token::Number)]);
    let lifetimes = spans(Language::Rust, &["fn f<'a>(x: &'a str) {}"]);
    assert!(lifetimes[0].contains(&tok("'a", Token::Type)));
}

#[test]
fn c_tokens() {
    let r = spans(Language::C, &["#include <stdio.h>", "int main(void) { return MAX_LEN; } /* x"]);
    assert_eq!(r[0], [tok("#include", Token::Macro), tok("<stdio.h>", Token::String)]);
    assert_eq!(
        r[1],
        [
            tok("int", Token::Type),
            tok("main", Token::Function),
            tok("void", Token::Type),
            tok("return", Token::Keyword),
            tok("MAX_LEN", Token::Constant),
            tok("/* x", Token::Comment),
        ]
    );
}

#[test]
fn toml_and_markdown() {
    let t = spans(Language::Toml, &["[package]", "name = \"veda\" # comment", "debug = true", "level = 3"]);
    assert_eq!(t[0], [tok("[package]", Token::Heading)]);
    assert_eq!(t[1], [tok("name", Token::Type), tok("\"veda\"", Token::String), tok("# comment", Token::Comment)]);
    assert_eq!(t[2], [tok("debug", Token::Type), tok("true", Token::Keyword)]);
    assert_eq!(t[3], [tok("level", Token::Type), tok("3", Token::Number)]);
    let m = spans(
        Language::Markdown,
        &["# Title", "- item with `code` and **bold**", "```", "let x;", "```", "see [docs](http://x)"],
    );
    assert_eq!(m[0], [tok("# Title", Token::Heading)]);
    assert_eq!(m[1], [tok("-", Token::Keyword), tok("`code`", Token::String), tok("**bold**", Token::Keyword)]);
    assert_eq!(m[3], [tok("let x;", Token::String)]);
    assert_eq!(m[5], [tok("[docs]", Token::Function), tok("(http://x)", Token::Link)]);
}

#[test]
fn markdown_links_are_found_in_one_pass() {
    let m = spans(Language::Markdown, &["[a [b](c) and [d](e) [f] (g) [h](i"]);
    assert_eq!(
        m[0],
        [tok("[a [b]", Token::Function), tok("(c)", Token::Link), tok("[d]", Token::Function), tok("(e)", Token::Link),]
    );
    // Brackets that open no link, as many as a line can hold: looking
    // for each one's `](` to the end of the line took a minute; once, a
    // few milliseconds.
    let started = std::time::Instant::now();
    let line = "[".repeat(500_000) + "](";
    let mut out = Vec::new();
    highlight_line(Language::Markdown, &line, State::default(), &mut out);
    assert_eq!(out, [Span { start: 0, end: line.len(), token: Token::Text }]);
    let line = "[x".repeat(300_000) + "](y";
    out.clear();
    highlight_line(Language::Markdown, &line, State::default(), &mut out);
    assert_eq!(out.len(), 1);
    assert!(started.elapsed().as_secs() < 5, "{:?}", started.elapsed());
}

#[test]
fn languages_and_utf8() {
    assert_eq!(Language::for_path("/home/user/main.RS"), Language::Rust);
    assert_eq!(Language::for_path("notes"), Language::Plain);
    assert_eq!(Language::for_path("a.toml"), Language::Toml);
    // Non-ASCII text inside strings and identifiers keeps spans on boundaries.
    spans(Language::Rust, &["let é = \"\\é ü\"; // ö", "'é' 'ab"]);
    spans(Language::Markdown, &["**é", "`ü"]);
    spans(Language::Toml, &["k = 'é", "ü = 1"]);
}
