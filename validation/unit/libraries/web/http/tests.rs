// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `web::http`.

use super::*;
use crate::testconn::TestConn;

#[test]
fn writes_requests() {
    let url = Url::parse("https://api.example.com/v1/models?x=1").unwrap();
    let mut c = TestConn::new(b"", 1);
    write_request(&mut c, "POST", &url, &[("Authorization", "Token abc"), ("Content-Type", "application/json")], b"{}")
        .unwrap();
    let text = String::from_utf8(c.output).unwrap();
    assert!(text.starts_with("POST /v1/models?x=1 HTTP/1.1\r\nHost: api.example.com\r\n"));
    assert!(text.contains("Authorization: Token abc\r\n"));
    assert!(text.contains("Content-Length: 2\r\n"));
    assert!(text.contains(concat!("User-Agent: Veda/", env!("CARGO_PKG_VERSION"), "\r\n")));
    assert!(text.contains("Accept-Encoding: identity\r\n"));
    assert!(text.ends_with("Connection: close\r\n\r\n{}"));
    // The caller's own choices stand.
    let mut c = TestConn::new(b"", 1);
    write_request(&mut c, "GET", &url, &[("user-agent", "Test"), ("Accept-Encoding", "gzip")], b"").unwrap();
    let text = String::from_utf8(c.output).unwrap();
    assert!(!text.contains("Veda/") && !text.contains("identity"));
    let mut c = TestConn::new(b"", 1);
    assert!(write_request(&mut c, "GET", &url, &[("X", "a\r\nInjected: 1")], b"").is_err());
}

#[test]
fn reads_bodies_of_every_kind() {
    for chunk in [1, 3, 64] {
        let mut c = TestConn::new(b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\nX-A: b \r\n\r\nhelloEXTRA", chunk);
        let r = read_response(&mut c, "GET", 100).unwrap();
        assert_eq!((r.status, r.body.as_slice(), r.header("x-a")), (200, b"hello".as_slice(), Some("b")));
        assert_eq!(r.reason, "OK");

        let mut c = TestConn::new(
            b"HTTP/1.1 100 Continue\r\n\r\nHTTP/1.1 201 Created\r\nTransfer-Encoding: chunked\r\n\r\n4;ext\r\nWiki\r\n5\r\npedia\r\n0\r\n\r\n",
            chunk,
        );
        let r = read_response(&mut c, "POST", 100).unwrap();
        assert_eq!((r.status, r.body.as_slice()), (201, b"Wikipedia".as_slice()));

        let mut c = TestConn::new(b"HTTP/1.0 401 Unauthorized\r\n\r\n{\"err\":\"bad key\"}", chunk);
        let r = read_response(&mut c, "GET", 100).unwrap();
        assert_eq!(r.status, 401);
        assert!(matches!(r.ok(), Err(WebError::Status { code: 401, .. })));
    }
}

#[test]
fn rejects_bad_responses() {
    let mut c = TestConn::new(b"HTTP/1.1 200 OK\r\nContent-Length: 500\r\n\r\nshort", 7);
    assert!(matches!(read_response(&mut c, "GET", 1000), Err(WebError::Protocol(_))));
    let mut c = TestConn::new(b"HTTP/1.1 200 OK\r\nContent-Length: 500\r\n\r\n", 7);
    assert_eq!(read_response(&mut c, "GET", 100), Err(WebError::TooLarge));
    let mut c = TestConn::new(b"garbage\r\n\r\n", 7);
    assert!(matches!(read_response(&mut c, "GET", 100), Err(WebError::Protocol(_))));
    let mut c = TestConn::new(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\nzz\r\n", 7);
    assert!(matches!(read_response(&mut c, "GET", 100), Err(WebError::Protocol(_))));
    let mut c = TestConn::new(b"", 7);
    assert_eq!(read_response(&mut c, "GET", 100), Err(WebError::Closed));
}

#[test]
fn a_trickling_server_runs_out_of_time() {
    use core::sync::atomic::{AtomicU64, Ordering};
    // A clock that moves a second each time it is read.
    static NOW: AtomicU64 = AtomicU64::new(0);
    fn clock() -> u64 {
        NOW.fetch_add(1_000_000_000, Ordering::Relaxed)
    }
    let deadline = Deadline { at: 10_000_000_000, clock };
    // A byte per read: each read is quick, the whole is not.
    let mut c = TestConn::new(b"HTTP/1.1 200 OK\r\nContent-Length: 100\r\n\r\nslow body...", 1);
    assert_eq!(read_response_until(&mut c, "GET", 1000, Some(deadline)), Err(WebError::TimedOut));
    // Each read gets the time that is left, less and less.
    assert!(c.read_timeouts.len() >= 2);
    assert!(c.read_timeouts.windows(2).all(|w| w[0] < w[1]));
}

#[test]
fn read_to_close_bodies_need_a_proper_end() {
    // Over TLS, a connection that just ends may have been cut short.
    struct Cut(TestConn);
    impl Connection for Cut {
        fn read(&mut self, buf: &mut [u8]) -> Result<usize, WebError> {
            match self.0.read(buf)? {
                0 => Err(WebError::Truncated),
                n => Ok(n),
            }
        }
        fn try_read(&mut self, buf: &mut [u8]) -> Result<Option<usize>, WebError> {
            self.0.try_read(buf)
        }
        fn write_all(&mut self, data: &[u8]) -> Result<(), WebError> {
            self.0.write_all(data)
        }
        fn try_write(&mut self, data: &[u8]) -> Result<usize, WebError> {
            self.0.try_write(data)
        }
        fn set_read_timeout(&mut self, _: Option<Duration>) {}
        fn set_write_timeout(&mut self, _: Option<Duration>) {}
        fn handle(&self) -> abi::RawHandle {
            0
        }
    }
    let mut c = Cut(TestConn::new(b"HTTP/1.1 200 OK\r\n\r\nall of it?", 4));
    assert_eq!(read_response(&mut c, "GET", 100), Err(WebError::Truncated));
    // A body of a known length is complete before the end.
    let mut c = Cut(TestConn::new(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok", 4));
    assert_eq!(read_response(&mut c, "GET", 100).unwrap().body, b"ok");
}

/// A stream over `input` handed out `chunk` bytes at a read, each read
/// of the body taking at most `read` bytes.
fn streamed(input: &[u8], chunk: usize, read: usize) -> Result<(Stream<TestConn>, Vec<u8>), WebError> {
    fn clock() -> u64 {
        0
    }
    let url = Url::parse("http://example.org/file").unwrap();
    let head = Deadline { at: 1, clock };
    let mut s = Stream::start(TestConn::new(input, chunk), "GET", &url, &[], &[], head, Duration::from_secs(1))?;
    let mut body = Vec::new();
    let mut buf = alloc::vec![0u8; read];
    loop {
        match s.read(&mut buf)? {
            0 => return Ok((s, body)),
            n => body.extend_from_slice(&buf[..n]),
        }
    }
}

#[test]
fn streams_bodies_of_every_kind() {
    for (chunk, read) in [(1, 1), (3, 2), (7, 64), (4096, 5), (4096, 4096)] {
        let (s, body) =
            streamed(b"HTTP/1.1 200 OK\r\nContent-Length: 11\r\n\r\nhello worldEXTRA", chunk, read).unwrap();
        assert_eq!((s.status, body.as_slice(), s.length()), (200, b"hello world".as_slice(), Some(0)));
        assert!(s.conn.output.starts_with(b"GET /file HTTP/1.1\r\nHost: example.org\r\n"));

        let (_, body) = streamed(
            b"HTTP/1.1 100 Continue\r\n\r\nHTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n4;ext\r\nWiki\r\n5\r\npedia\r\n0\r\nX-Trailer: 1\r\n\r\n",
            chunk,
            read,
        )
        .unwrap();
        assert_eq!(body, b"Wikipedia");

        let (_, body) = streamed(b"HTTP/1.0 200 OK\r\n\r\nuntil it closes", chunk, read).unwrap();
        assert_eq!(body, b"until it closes");

        let (s, body) = streamed(b"HTTP/1.1 204 No Content\r\n\r\n", chunk, read).unwrap();
        assert_eq!((s.status, body.len()), (204, 0));
    }
}

#[test]
fn a_stream_answers_a_request_with_a_body() {
    fn clock() -> u64 {
        0
    }
    let url = Url::parse("http://example.org/v1/messages").unwrap();
    let head = Deadline { at: 1, clock };
    let events = b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\n\r\n\
        f\r\ndata: {\"a\":1}\n\n\r\nf\r\ndata: {\"a\":2}\n\n\r\n0\r\n\r\n";
    for chunk in [1, 5, 4096] {
        let conn = TestConn::new(events, chunk);
        let headers = [("Content-Type", "application/json"), ("x-api-key", "test")];
        let mut s =
            Stream::start(conn, "POST", &url, &headers, b"{\"stream\":true}", head, Duration::from_secs(1)).unwrap();
        assert_eq!((s.status, s.header("content-type")), (200, Some("text/event-stream")));
        let (mut body, mut buf) = (Vec::new(), [0u8; 7]);
        loop {
            match s.read(&mut buf).unwrap() {
                0 => break,
                n => body.extend_from_slice(&buf[..n]),
            }
        }
        assert_eq!(body, b"data: {\"a\":1}\n\ndata: {\"a\":2}\n\n");
        let sent = String::from_utf8(s.conn.output.clone()).unwrap();
        assert!(sent.starts_with("POST /v1/messages HTTP/1.1\r\nHost: example.org\r\n"));
        assert!(sent.contains("x-api-key: test\r\n") && sent.contains("Content-Length: 15\r\n"));
        assert!(sent.ends_with("\r\n\r\n{\"stream\":true}"));
    }
    // What a server refuses with is the caller's to read: it says why.
    let refused = b"HTTP/1.1 401 Unauthorized\r\nContent-Length: 9\r\n\r\nno key...";
    let mut s =
        Stream::start(TestConn::new(refused, 3), "POST", &url, &[], b"{}", head, Duration::from_secs(1)).unwrap();
    let mut buf = [0u8; 64];
    assert_eq!(s.status, 401);
    assert_eq!(s.read(&mut buf).unwrap(), 3);
    assert_eq!(&buf[..3], b"no ");
}

#[test]
fn a_stream_cut_short_is_an_error() {
    for (chunk, read) in [(1, 1), (5, 3), (4096, 4096)] {
        let cut = |input: &[u8]| streamed(input, chunk, read).map(|(_, body)| body);
        assert!(matches!(cut(b"HTTP/1.1 200 OK\r\nContent-Length: 500\r\n\r\nshort"), Err(WebError::Protocol(_))));
        assert!(matches!(cut(b"HTTP/1.1 200 OK\r\nContent-Length: many\r\n\r\n"), Err(WebError::Protocol(_))));
        let chunked = |chunks: &[u8]| {
            let mut input = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n".to_vec();
            input.extend_from_slice(chunks);
            cut(&input)
        };
        for bad in [
            &b"5\r\nabc"[..],
            b"3\r\nabc",
            b"3\r\nabc\r\n",
            b"3\r\nabcXY0\r\n\r\n",
            b"zz\r\n",
            b"\r\n",
            b"10000000000000000\r\n",
        ] {
            assert!(matches!(chunked(bad), Err(WebError::Protocol(_))), "{}", String::from_utf8_lossy(bad));
        }
        assert!(matches!(chunked(&[b'1'; 2000]), Err(WebError::Protocol(_))));
        assert_eq!(cut(b""), Err(WebError::Closed));
    }
}

#[test]
fn a_download_resumes_only_where_it_stopped() {
    let answer = |head: &str| {
        let input = alloc::format!("HTTP/1.1 {head}\r\nContent-Length: 0\r\n\r\n");
        streamed(input.as_bytes(), 64, 64).unwrap().0
    };
    // A whole file: any success but a part of it.
    assert_eq!(carries(&answer("200 OK"), 0), Ok(()));
    assert!(matches!(carries(&answer("404 Not Found"), 0), Err(WebError::Status { code: 404, .. })));
    assert!(carries(&answer("206 Partial Content\r\nContent-Range: bytes 0-9/10"), 0).is_err());
    // The rest of one: that very range.
    assert_eq!(carries(&answer("206 Partial Content\r\nContent-Range: bytes 100-999/1000"), 100), Ok(()));
    assert!(matches!(
        carries(&answer("206 Partial Content\r\nContent-Range: bytes 0-999/1000"), 100),
        Err(WebError::Protocol(_))
    ));
    assert!(matches!(carries(&answer("206 Partial Content"), 100), Err(WebError::Protocol(_))));
    assert!(matches!(carries(&answer("200 OK"), 100), Err(WebError::Protocol(_))));
    assert!(matches!(carries(&answer("416 Range Not Satisfiable"), 100), Err(WebError::Status { code: 416, .. })));
    assert!(begins_at("bytes 7-9/10", 7) && !begins_at("bytes 7-9/10", 8) && !begins_at("items 7-9/10", 7));
}

#[test]
fn rejects_hostile_chunks() {
    let chunked = |chunks: &[u8]| {
        let mut input = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n".to_vec();
        input.extend_from_slice(chunks);
        input
    };
    for chunk in [1, 5, 4096] {
        let read =
            |chunks: &[u8], max_body| read_response(&mut TestConn::new(&chunked(chunks), chunk), "GET", max_body);
        // Sizes that would overflow a sum or the buffer's index.
        assert_eq!(read(b"1\r\na\r\nffffffffffffffff\r\nb\r\n0\r\n\r\n", 100), Err(WebError::TooLarge));
        assert_eq!(read(b"fffffffffffffffe\r\n", usize::MAX), Err(WebError::TooLarge));
        assert_eq!(read(b"5\r\nabcde\r\n6\r\nfghijk\r\n0\r\n\r\n", 10), Err(WebError::TooLarge));
        // More than 16 digits, a sign, no digits, a chunk without its
        // line break, a size line that never ends.
        for bad in [
            &b"10000000000000000\r\n"[..],
            b"+5\r\nabcde\r\n0\r\n\r\n",
            b"\r\n",
            b";ext\r\n",
            b" 5\r\nabcde\r\n0\r\n\r\n",
            b"3\r\nabcXY0\r\n\r\n",
        ] {
            assert!(matches!(read(bad, 100), Err(WebError::Protocol(_))), "{}", String::from_utf8_lossy(bad));
        }
        assert!(matches!(read(&[b'1'; 2000], 100), Err(WebError::Protocol(_))));
        // Extensions and a trailer are allowed; the body is exact.
        let r = read(b"3;name=value\r\nabc\r\n2 \r\nde\r\n0\r\nX-Trailer: 1\r\n\r\n", 5).unwrap();
        assert_eq!(r.body, b"abcde");
    }
}
