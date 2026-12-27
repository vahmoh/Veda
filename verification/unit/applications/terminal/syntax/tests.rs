// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `terminal::syntax`.

use super::*;
use alloc::vec;

fn vars(name: &str) -> Option<String> {
    match name {
        "HOME" => Some("/home/user".into()),
        "N" => Some("2".into()),
        "?" => Some("0".into()),
        _ => None,
    }
}

fn lexer() -> Lexer<'static> {
    Lexer { vars: Some(&vars), home: "/home/user", lenient: false }
}

fn list(line: &str) -> Result<Vec<(Connector, Pipeline)>, SyntaxError> {
    parse(tokenize(line, &lexer())?.toks)
}

/// The one command of `line`.
fn command(line: &str) -> Command {
    let l = list(line).unwrap();
    assert_eq!(l.len(), 1, "{line:?}");
    assert_eq!(l[0].1.len(), 1, "{line:?}");
    l[0].1[0].clone()
}

fn words(c: &Command) -> Vec<&str> {
    c.words.iter().map(|w| w.text.as_str()).collect()
}

fn path(r: &Redirect) -> &str {
    match r {
        Redirect::Input(p) | Redirect::Output { path: p, .. } => &p.text,
        Redirect::Dup { .. } => "",
    }
}

#[test]
fn words_quotes_and_expansions() {
    let c = command(r#"echo 'a  b' "c $HOME" d\ e ~/x $N${N} $? *.txt "*.md" $"#);
    assert_eq!(words(&c), ["echo", "a  b", "c /home/user", "d e", "/home/user/x", "22", "0", "*.txt", "*.md", "$"]);
    let flags: Vec<(bool, bool)> = c.words.iter().map(|w| (w.glob, w.expanded)).collect();
    assert_eq!(flags[2], (false, true));
    assert_eq!(flags[7], (true, false));
    assert_eq!(flags[8], (false, false));
    // A word's span is where it is written, quotes included.
    let line = r#"cat "my file" x"#;
    let c = command(line);
    assert_eq!(&line[c.words[1].span.clone()], "\"my file\"");
    assert_eq!(&line[c.words[2].span.clone()], "x");
    // A comment at a word's start; `#` inside a word is a character.
    assert_eq!(words(&command("echo a#b # c")), ["echo", "a#b"]);
}

#[test]
fn stream_redirections() {
    // `2>&1` sends errors where the output goes; it is no argument and
    // no file called `&1`.
    let c = command("ls ~/Docs 2>&1");
    assert_eq!(words(&c), ["ls", "/home/user/Docs"]);
    assert_eq!(c.redirects, vec![Redirect::Dup { stream: Stream::Err, to: Stream::Out }]);
    // `2>FILE` redirects the errors, not the output (and `2` is no
    // argument).
    let c = command("ls x 2>/dev/null");
    assert_eq!(words(&c), ["ls", "x"]);
    assert!(matches!(&c.redirects[..], [Redirect::Output { stream: Stream::Err, append: false, .. }]));
    assert_eq!(path(&c.redirects[0]), "/dev/null");
    let c = command("make 2>> log >&2");
    assert!(matches!(c.redirects[0], Redirect::Output { stream: Stream::Err, append: true, .. }));
    assert_eq!(c.redirects[1], Redirect::Dup { stream: Stream::Out, to: Stream::Err });
    // Both streams.
    let c = command("build &> all.txt");
    assert_eq!(words(&c), ["build"]);
    assert!(matches!(c.redirects[0], Redirect::Output { stream: Stream::Out, append: false, .. }));
    assert_eq!(c.redirects[1], Redirect::Dup { stream: Stream::Err, to: Stream::Out });
    let c = command("build &>> all.txt");
    assert!(matches!(c.redirects[0], Redirect::Output { stream: Stream::Out, append: true, .. }));
    // Digits are a stream only on their own and unquoted.
    let c = command("echo a2>f '2'>g");
    assert_eq!(words(&c), ["echo", "a2", "2"]);
    assert_eq!(c.redirects.len(), 2);
    assert!(matches!(c.redirects[0], Redirect::Output { stream: Stream::Out, .. }));
    // Input, and `0<`.
    let c = command("wc < a.txt 0<b.txt");
    assert_eq!((path(&c.redirects[0]), path(&c.redirects[1])), ("a.txt", "b.txt"));
    // `|&` pipes the errors too.
    let l = list("make |& grep error").unwrap();
    assert_eq!(l[0].1[0].redirects, vec![Redirect::Dup { stream: Stream::Err, to: Stream::Out }]);
}

#[test]
fn what_vsh_does_not_do() {
    assert_eq!(list("sleep 5 &"), Err(SyntaxError::Background));
    assert_eq!(list("a & b"), Err(SyntaxError::Background));
    assert_eq!(list("curl http://x/?a=1&b=2"), Err(SyntaxError::Background));
    assert_eq!(words(&command("echo 'a&b' a\\&b")), ["echo", "a&b", "a&b"]);
    assert_eq!(list("ls 3>f"), Err(SyntaxError::BadStream("3>".into())));
    assert_eq!(list("ls 1<f"), Err(SyntaxError::BadStream("1<".into())));
    assert!(matches!(list("cat << EOF"), Err(SyntaxError::Unsupported(_))));
    assert!(matches!(list("ls >&3"), Err(SyntaxError::Unsupported(_))));
    assert_eq!(list("echo 'abc"), Err(SyntaxError::UnterminatedQuote('\'')));
    assert_eq!(list("echo \"abc"), Err(SyntaxError::UnterminatedQuote('"')));
}

#[test]
fn lists_and_errors() {
    let l = list("a | b && c || d; e").unwrap();
    let shape: Vec<(Connector, usize)> = l.iter().map(|(c, p)| (*c, p.len())).collect();
    assert_eq!(shape, [(Connector::Always, 2), (Connector::And, 1), (Connector::Or, 1), (Connector::Always, 1)]);
    assert!(list("; ls ;").is_ok());
    assert_eq!(list("ls |"), Err(SyntaxError::UnexpectedEnd));
    assert_eq!(list("ls &&"), Err(SyntaxError::UnexpectedEnd));
    assert_eq!(list("| ls"), Err(SyntaxError::Unexpected("|")));
    assert_eq!(list("ls >"), Err(SyntaxError::MissingFileName));
    assert_eq!(list("ls > | x"), Err(SyntaxError::MissingFileName));
    // A redirection without a command is an error, not the next
    // command's redirection.
    assert_eq!(list("> f; ls"), Err(SyntaxError::MissingCommand));
    assert_eq!(list("> f"), Err(SyntaxError::MissingCommand));
}

#[test]
fn list_items() {
    let items = split_list("cd /tmp; ls $HOME && echo 'a;b' || x", "/home/user").unwrap();
    // Each item with how it follows the one before, and its separator.
    assert_eq!(
        items,
        [
            (Connector::Always, "cd /tmp;"),
            (Connector::Always, " ls $HOME &&"),
            (Connector::And, " echo 'a;b' ||"),
            (Connector::Or, " x"),
        ]
    );
    assert!(split_list("ls &", "/").is_err());
    // Each item parses without its separator, its variables expanded.
    let words_of = |item: &str| -> Vec<String> {
        let p = parse_item(item, &lexer()).unwrap().unwrap();
        p[0].words.iter().map(|w| w.text.clone()).collect()
    };
    assert_eq!(words_of(" ls $HOME &&"), ["ls", "/home/user"]);
    assert_eq!(words_of("cd /tmp;"), ["cd", "/tmp"]);
    assert_eq!(words_of(" echo 'a;b' ||"), ["echo", "a;b"]);
    assert_eq!(parse_item(" ;", &lexer()), Ok(None));
}

#[test]
fn routes() {
    let r = route(&command("cmd > log 2>&1"), true);
    assert_eq!((r.out, r.err), (Sink::File(0), Sink::File(0)));
    let r = route(&command("cmd 2>&1 > log"), true);
    assert_eq!((r.out, r.err), (Sink::File(0), Sink::Terminal));
    let r = route(&command("cmd > a > b"), true);
    assert_eq!(r.out, Sink::File(1));
    assert_eq!(r.files.iter().map(|(w, _)| w.text.as_str()).collect::<Vec<_>>(), ["a", "b"]);
    let r = route(&command("cmd 2>&1"), false);
    assert_eq!((r.out, r.err), (Sink::Pipe, Sink::Pipe));
    let r = route(&command("cmd < in.txt"), true);
    assert_eq!((r.input.map(|w| w.text), r.out, r.err), (Some("in.txt".into()), Sink::Terminal, Sink::Terminal));
}

#[test]
fn passwords_hidden_wherever_they_are() {
    assert_eq!(redact("wifi connect Home pw"), "wifi connect Home ********");
    assert_eq!(redact("wifi connect Home pw; ls"), "wifi connect Home ********; ls");
    assert_eq!(redact("cd ~ && wifi connect \"My Net\" 'my pass'"), "cd ~ && wifi connect \"My Net\" ********");
    assert_eq!(redact("wifi connect Net pw | cat"), "wifi connect Net ******** | cat");
    assert_eq!(redact("wifi connect Net pw > out"), "wifi connect Net ******** > out");
    // A line that does not parse is read all the same.
    assert_eq!(redact("wifi connect Net \"pass word"), "wifi connect Net ********");
    assert_eq!(redact("wifi connect Net pw &"), "wifi connect Net ******** &");
    assert_eq!(redact("wifi connect Net #secret"), "wifi connect Net ********");
    // Not a password.
    assert_eq!(redact("wifi connect Open"), "wifi connect Open");
    assert_eq!(redact("echo wifi connect a b"), "echo wifi connect a b");
    assert_eq!(redact("ls -l"), "ls -l");
}
