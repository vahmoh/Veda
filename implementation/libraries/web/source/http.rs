// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! HTTP/1.1 requests over a [`Connection`].
//!
//! One request per connection (`Connection: close`), which is all the
//! system's clients need (API calls and downloads). Response heads and the
//! sizes of chunks are parsed by `httparse`; bodies may be
//! `Content-Length`, chunked or read-to-close (over TLS only if the server
//! closes the secure session: anything else may be cut short), and are
//! limited to a caller-chosen size. [`fetch`] makes one request; [`get`]
//! follows redirects; each finishes within its time limit as a whole, a
//! server that trickles its answer included. What is too large to hold (a
//! download of hundreds of megabytes) is read as it arrives instead
//! ([`open`], a [`Stream`]), from any byte on, so that a download cut short
//! goes on from where it stopped.

use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;

use runtime::time::Duration;

use crate::{Connection, Url, WebError};

/// Largest response head.
const MAX_HEAD: usize = 64 * 1024;
const MAX_HEADERS: usize = 64;
/// Longest line that gives a chunk's size (with its extensions).
const MAX_CHUNK_LINE: usize = 1024;
/// Redirects [`get`] follows.
const MAX_REDIRECTS: usize = 5;

/// A response.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Response {
    pub status: u16,
    /// The status's reason phrase (`OK`, `Not Found`, ...), which may be
    /// empty.
    pub reason: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Response {
    /// The first header called `name` (case-insensitive).
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }

    /// The body as text (invalid UTF-8 replaced).
    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }

    /// `Ok(self)` for a 2xx status, otherwise [`WebError::Status`].
    pub fn ok(self) -> Result<Response, WebError> {
        if (200..300).contains(&self.status) {
            Ok(self)
        } else {
            Err(WebError::Status { code: self.status, body: self.text() })
        }
    }
}

/// When a request must be done, on a clock (the system's, or a test's).
#[derive(Debug, Clone, Copy)]
pub(crate) struct Deadline {
    at: u64,
    clock: fn() -> u64,
}

impl Deadline {
    /// `timeout` from now on the system's clock.
    fn after(timeout: Duration) -> Deadline {
        Deadline { at: runtime::time::deadline_after(timeout), clock: runtime::time::now_ns }
    }

    /// The time left, or `TimedOut`.
    fn left(&self) -> Result<Duration, WebError> {
        let now = (self.clock)();
        if now >= self.at { Err(WebError::TimedOut) } else { Ok(Duration::from_nanos(self.at - now)) }
    }
}

/// Writes a request. `headers` must not contain line breaks (they are
/// rejected); `Host`, `Connection` and `Content-Length` are added, and
/// `User-Agent` and `Accept-Encoding: identity` unless `headers` has them
/// (nothing here decompresses a body).
pub fn write_request<C: Connection>(
    conn: &mut C,
    method: &str,
    url: &Url,
    headers: &[(&str, &str)],
    body: &[u8],
) -> Result<(), WebError> {
    let mut head = format!("{method} {} HTTP/1.1\r\nHost: {}\r\n", url.path, url.host_header());
    let (mut has_agent, mut has_encoding) = (false, false);
    for (k, v) in headers {
        if k.is_empty() || [k, v].iter().any(|s| s.contains(['\r', '\n'])) {
            return Err(WebError::Protocol("invalid request header".into()));
        }
        has_agent |= k.eq_ignore_ascii_case("user-agent");
        has_encoding |= k.eq_ignore_ascii_case("accept-encoding");
        head.push_str(&format!("{k}: {v}\r\n"));
    }
    if !has_agent {
        head.push_str(concat!("User-Agent: Veda/", env!("CARGO_PKG_VERSION"), "\r\n"));
    }
    if !has_encoding {
        head.push_str("Accept-Encoding: identity\r\n");
    }
    if !body.is_empty() || matches!(method, "POST" | "PUT" | "PATCH") {
        head.push_str(&format!("Content-Length: {}\r\n", body.len()));
    }
    head.push_str("Connection: close\r\n\r\n");
    conn.write_all(head.as_bytes())?;
    if !body.is_empty() {
        conn.write_all(body)?;
    }
    Ok(())
}

/// Reads through a connection with a buffer of bytes that arrived early.
pub(crate) struct Reader<'a, C: Connection> {
    pub conn: &'a mut C,
    pub buf: Vec<u8>,
    /// When all reading must be done, if it must.
    pub deadline: Option<Deadline>,
}

impl<C: Connection> Reader<'_, C> {
    /// Reads more into the buffer; `Ok(false)` at the end of the stream.
    pub fn fill(&mut self) -> Result<bool, WebError> {
        if let Some(d) = self.deadline {
            self.conn.set_read_timeout(Some(d.left()?));
        }
        let mut chunk = [0u8; 4096];
        let n = self.conn.read(&mut chunk)?;
        self.buf.extend_from_slice(&chunk[..n]);
        Ok(n > 0)
    }

    /// Reads until the buffer holds a complete head; returns its length.
    pub fn read_head(&mut self) -> Result<usize, WebError> {
        loop {
            if let Some(i) = self.buf.windows(4).position(|w| w == b"\r\n\r\n") {
                return Ok(i + 4);
            }
            if self.buf.len() > MAX_HEAD {
                return Err(WebError::TooLarge);
            }
            if !self.fill()? {
                return Err(if self.buf.is_empty() {
                    WebError::Closed
                } else {
                    WebError::Protocol("connection closed in the response head".into())
                });
            }
        }
    }
}

/// A parsed response head.
pub(crate) struct Head {
    pub status: u16,
    pub reason: String,
    pub headers: Vec<(String, String)>,
}

/// Parses a response head.
pub(crate) fn parse_head(bytes: &[u8]) -> Result<Head, WebError> {
    let mut raw = [httparse::EMPTY_HEADER; MAX_HEADERS];
    let mut resp = httparse::Response::new(&mut raw);
    match resp.parse(bytes) {
        Ok(httparse::Status::Complete(_)) => {
            let status = resp.code.ok_or_else(|| WebError::Protocol("no status".into()))?;
            let reason = resp.reason.unwrap_or_default().to_string();
            let headers = resp
                .headers
                .iter()
                .map(|h| (h.name.to_string(), String::from_utf8_lossy(h.value).trim().to_string()))
                .collect();
            Ok(Head { status, reason, headers })
        }
        Ok(httparse::Status::Partial) => Err(WebError::Protocol("incomplete head".into())),
        Err(e) => Err(WebError::Protocol(format!("{e}"))),
    }
}

/// Reads a response to a `method` request (bodies at most `max_body`
/// bytes), each read within the connection's read timeout.
pub fn read_response<C: Connection>(conn: &mut C, method: &str, max_body: usize) -> Result<Response, WebError> {
    read_response_until(conn, method, max_body, None)
}

/// Reads a response, all of it by `deadline` if there is one.
pub(crate) fn read_response_until<C: Connection>(
    conn: &mut C,
    method: &str,
    max_body: usize,
    deadline: Option<Deadline>,
) -> Result<Response, WebError> {
    let mut r = Reader { conn, buf: Vec::new(), deadline };
    loop {
        let head_len = r.read_head()?;
        let Head { status, reason, headers } = parse_head(&r.buf[..head_len])?;
        r.buf.drain(..head_len);
        // Interim responses (100 Continue) precede the real one.
        if (100..200).contains(&status) {
            continue;
        }
        let find = |name: &str| headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.clone());
        let no_body = method == "HEAD" || status == 204 || status == 304;
        let body = if no_body {
            Vec::new()
        } else if find("transfer-encoding").is_some_and(|t| t.to_ascii_lowercase().contains("chunked")) {
            read_chunked(&mut r, max_body)?
        } else if let Some(len) = find("content-length") {
            let len: usize = len.parse().map_err(|_| WebError::Protocol("bad Content-Length".into()))?;
            if len > max_body {
                return Err(WebError::TooLarge);
            }
            while r.buf.len() < len {
                if !r.fill()? {
                    return Err(WebError::Protocol("connection closed in the body".into()));
                }
            }
            r.buf.truncate(len);
            core::mem::take(&mut r.buf)
        } else {
            while r.fill()? {
                if r.buf.len() > max_body {
                    return Err(WebError::TooLarge);
                }
            }
            core::mem::take(&mut r.buf)
        };
        return Ok(Response { status, reason, headers, body });
    }
}

/// Reads a chunked body (RFC 9112, section 7.1). `httparse` parses each
/// chunk's size (16 hexadecimal digits at most, and at least one: it would
/// take a line without digits for 0, the end); the sizes add up without
/// overflowing, past `max_body` being refused, and each chunk must end its
/// line.
fn read_chunked<C: Connection>(r: &mut Reader<'_, C>, max_body: usize) -> Result<Vec<u8>, WebError> {
    let bad = |what: &str| WebError::Protocol(what.into());
    let mut body = Vec::new();
    loop {
        let (line_len, size) = loop {
            match httparse::parse_chunk_size(&r.buf) {
                Ok(httparse::Status::Complete(found)) if r.buf[0].is_ascii_hexdigit() => break found,
                Ok(httparse::Status::Partial) if r.buf.len() <= MAX_CHUNK_LINE => {
                    if !r.fill()? {
                        return Err(bad("connection closed in a chunk size"));
                    }
                }
                _ => return Err(bad("bad chunk size")),
            }
        };
        r.buf.drain(..line_len);
        if size == 0 {
            // Trailers and an empty line may follow; the connection closes
            // after them.
            return Ok(body);
        }
        // The chunk, then the line break that ends it.
        let end = usize::try_from(size)
            .ok()
            .filter(|&size| body.len().saturating_add(size) <= max_body)
            .and_then(|size| size.checked_add(2))
            .ok_or(WebError::TooLarge)?;
        while r.buf.len() < end {
            if !r.fill()? {
                return Err(bad("connection closed in a chunk"));
            }
        }
        if &r.buf[end - 2..end] != b"\r\n" {
            return Err(bad("chunk not terminated"));
        }
        body.extend_from_slice(&r.buf[..end - 2]);
        r.buf.drain(..end);
    }
}

/// Connects to the server of `url`, sends one request and reads the
/// response, all within `timeout`.
pub fn fetch(
    method: &str,
    url: &str,
    headers: &[(&str, &str)],
    body: &[u8],
    timeout: Duration,
    max_body: usize,
) -> Result<Response, WebError> {
    request(method, &Url::parse(url)?, headers, body, Deadline::after(timeout), max_body)
}

/// Fetches `url` with `GET`, following up to five redirects, to `http` and
/// `https` URLs (relative ones resolved against the URL that redirected).
/// `timeout` bounds the whole of it, redirects included, and `max_body`
/// each body.
pub fn get(url: &str, timeout: Duration, max_body: usize) -> Result<Response, WebError> {
    let mut url = Url::parse(url)?;
    let deadline = Deadline::after(timeout);
    for _ in 0..=MAX_REDIRECTS {
        if !matches!(url.scheme.as_str(), "http" | "https") {
            return Err(WebError::BadUrl);
        }
        let response = request("GET", &url, &[("Accept", "*/*")], &[], deadline, max_body)?;
        match response.header("location") {
            Some(to) if matches!(response.status, 301 | 302 | 303 | 307 | 308) => url = url.join(to)?,
            _ => return Ok(response),
        }
    }
    Err(WebError::TooManyRedirects)
}

/// What is left of a body being read as it arrives.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Left {
    /// This many bytes (`Content-Length`).
    Length(u64),
    /// A chunked body: this many bytes of the chunk under way (none: the
    /// line of the next chunk's size comes first), and whether the line
    /// break that ends a chunk is still to come before that line.
    Chunked {
        left: u64,
        ends: bool,
    },
    /// All the server sends until it closes the connection.
    ToClose,
    Nothing,
}

/// A response whose body is read as it arrives ([`Stream::read`]), never
/// more of it held than one read: for what is too large to keep in memory.
/// Nothing bounds the body's size or the time all of it takes (a large file
/// over a slow link takes long, rightly); each read waits for the server
/// only so long, and the reader counts what it takes.
pub struct Stream<C: Connection> {
    conn: C,
    /// Bytes that arrived before they were asked for, from `at` on.
    buf: Vec<u8>,
    at: usize,
    left: Left,
    stall: Duration,
    pub status: u16,
    pub headers: Vec<(String, String)>,
}

impl<C: Connection> Stream<C> {
    /// Sends a request for `url` on `conn` (`method`, with `body`) and
    /// reads the response's head, by `head`; each read of the body then
    /// waits at most `stall`.
    fn start(
        mut conn: C,
        method: &str,
        url: &Url,
        headers: &[(&str, &str)],
        body: &[u8],
        head: Deadline,
        stall: Duration,
    ) -> Result<Stream<C>, WebError> {
        conn.set_write_timeout(Some(head.left()?));
        write_request(&mut conn, method, url, headers, body)?;
        let mut r = Reader { conn: &mut conn, buf: Vec::new(), deadline: Some(head) };
        let (status, headers) = loop {
            let head_len = r.read_head()?;
            let Head { status, headers, .. } = parse_head(r.buf.get(..head_len).unwrap_or_default())?;
            r.buf.drain(..head_len);
            // Interim responses (100 Continue) precede the real one.
            if !(100..200).contains(&status) {
                break (status, headers);
            }
        };
        let buf = r.buf;
        let find = |name: &str| headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str());
        let left = if status == 204 || status == 304 {
            Left::Nothing
        } else if find("transfer-encoding").is_some_and(|t| t.to_ascii_lowercase().contains("chunked")) {
            Left::Chunked { left: 0, ends: false }
        } else if let Some(len) = find("content-length") {
            Left::Length(len.parse().map_err(|_| WebError::Protocol("bad Content-Length".into()))?)
        } else {
            Left::ToClose
        };
        Ok(Stream { conn, buf, at: 0, left, stall, status, headers })
    }

    /// The first header called `name` (case-insensitive).
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }

    /// How many bytes of the body are still to come, where the server said
    /// (`Content-Length`).
    pub fn length(&self) -> Option<u64> {
        match self.left {
            Left::Length(n) => Some(n),
            Left::Nothing => Some(0),
            Left::Chunked { .. } | Left::ToClose => None,
        }
    }

    /// The bytes that arrived early and are not taken yet.
    fn early(&self) -> &[u8] {
        self.buf.get(self.at..).unwrap_or_default()
    }

    /// Takes `n` of the bytes that arrived early.
    fn skip(&mut self, n: usize) {
        self.at += n;
        if self.at >= self.buf.len() {
            self.buf.clear();
            self.at = 0;
        }
    }

    /// Reads more of what the server sends after the bytes that arrived
    /// early; `Ok(false)` at the end of the stream.
    fn more(&mut self) -> Result<bool, WebError> {
        self.buf.drain(..self.at);
        self.at = 0;
        self.conn.set_read_timeout(Some(self.stall));
        let mut chunk = [0u8; 1024];
        let n = self.conn.read(&mut chunk)?;
        self.buf.extend_from_slice(chunk.get(..n).unwrap_or_default());
        Ok(n > 0)
    }

    /// Up to `most` bytes of the body into `buf`: those that arrived early
    /// first, then what the server sends next. `Ok(0)` at the end of the
    /// stream.
    fn take(&mut self, buf: &mut [u8], most: u64) -> Result<usize, WebError> {
        let room = buf.len().min(usize::try_from(most).unwrap_or(usize::MAX));
        let Some(into) = buf.get_mut(..room) else { return Ok(0) };
        let early = self.buf.get(self.at..).unwrap_or_default();
        if !early.is_empty() {
            let n = early.len().min(room);
            for (to, from) in into.iter_mut().zip(early) {
                *to = *from;
            }
            self.skip(n);
            return Ok(n);
        }
        self.conn.set_read_timeout(Some(self.stall));
        self.conn.read(into)
    }

    /// Reads the line of the next chunk's size (after the line break that
    /// ends the chunk before it): the size, 0 after the last chunk.
    fn chunk(&mut self, ends: bool) -> Result<u64, WebError> {
        let bad = |what: &str| WebError::Protocol(what.into());
        if ends {
            while self.early().len() < 2 {
                if !self.more()? {
                    return Err(bad("connection closed in a chunk"));
                }
            }
            if !self.early().starts_with(b"\r\n") {
                return Err(bad("chunk not terminated"));
            }
            self.skip(2);
        }
        loop {
            let early = self.early();
            match httparse::parse_chunk_size(early) {
                Ok(httparse::Status::Complete((line, size))) if early.first().is_some_and(u8::is_ascii_hexdigit) => {
                    self.skip(line);
                    return Ok(size);
                }
                Ok(httparse::Status::Partial) if early.len() <= MAX_CHUNK_LINE => {
                    if !self.more()? {
                        return Err(bad("connection closed in a chunk size"));
                    }
                }
                _ => return Err(bad("bad chunk size")),
            }
        }
    }

    /// Reads some of the body into `buf`; `Ok(0)` at the body's end (and
    /// for an empty `buf`). A body that ends before the server said it
    /// would is an error, not an end.
    pub fn read(&mut self, buf: &mut [u8]) -> Result<usize, WebError> {
        if buf.is_empty() {
            return Ok(0);
        }
        let closed = || WebError::Protocol("connection closed in the body".into());
        loop {
            match self.left {
                Left::Nothing => return Ok(0),
                Left::Length(0) => self.left = Left::Nothing,
                Left::Length(left) => {
                    let n = self.take(buf, left)?;
                    if n == 0 {
                        return Err(closed());
                    }
                    self.left = Left::Length(left - n as u64);
                    return Ok(n);
                }
                Left::ToClose => {
                    let n = self.take(buf, u64::MAX)?;
                    if n == 0 {
                        self.left = Left::Nothing;
                    }
                    return Ok(n);
                }
                Left::Chunked { left: 0, ends } => {
                    // Trailers and an empty line may follow the last chunk;
                    // the connection closes after them.
                    self.left = match self.chunk(ends)? {
                        0 => Left::Nothing,
                        size => Left::Chunked { left: size, ends: true },
                    };
                }
                Left::Chunked { left, ends } => {
                    let n = self.take(buf, left)?;
                    if n == 0 {
                        return Err(closed());
                    }
                    self.left = Left::Chunked { left: left - n as u64, ends };
                    return Ok(n);
                }
            }
        }
    }
}

/// Whether a `Content-Range` header (`bytes 100-999/1000`) says the body
/// begins at byte `from`.
fn begins_at(range: &str, from: u64) -> bool {
    range
        .strip_prefix("bytes ")
        .and_then(|r| r.split_once('-'))
        .and_then(|(first, _)| first.trim().parse::<u64>().ok())
        .is_some_and(|first| first == from)
}

/// Checks that a response to a `GET` of the bytes from `from` on carries
/// them: any 2xx status for a whole file, and for the rest of one 206 with
/// the range asked for (a server that sends the whole file again, with 200,
/// does not resume: reading that as the rest would corrupt what is kept).
fn carries<C: Connection>(stream: &Stream<C>, from: u64) -> Result<(), WebError> {
    let status = stream.status;
    if from == 0 {
        return if (200..300).contains(&status) && status != 206 {
            Ok(())
        } else {
            Err(WebError::Status { code: status, body: String::new() })
        };
    }
    match status {
        206 if stream.header("content-range").is_some_and(|r| begins_at(r, from)) => Ok(()),
        206 => Err(WebError::Protocol("not the range asked for".into())),
        200 => Err(WebError::Protocol("the server does not resume a download".into())),
        _ => Err(WebError::Status { code: status, body: String::new() }),
    }
}

/// Opens `url` for reading as it arrives, with `GET`, following redirects
/// as [`get`] does: the whole file, or with `from` what follows its first
/// `from` bytes (`Range`; a server that does not resume is an error, as is
/// any status but success). Connecting and reading the head must be done
/// within `head`, redirects included; each read of the body then waits at
/// most `stall`.
pub fn open(url: &str, from: u64, head: Duration, stall: Duration) -> Result<Stream<crate::Conn>, WebError> {
    let mut url = Url::parse(url)?;
    let deadline = Deadline::after(head);
    let range = format!("bytes={from}-");
    let mut headers = alloc::vec![("Accept", "*/*")];
    if from > 0 {
        headers.push(("Range", range.as_str()));
    }
    for _ in 0..=MAX_REDIRECTS {
        if !matches!(url.scheme.as_str(), "http" | "https") {
            return Err(WebError::BadUrl);
        }
        let conn = crate::connect(&url, deadline.left()?)?;
        let stream = Stream::start(conn, "GET", &url, &headers, &[], deadline, stall)?;
        match stream.header("location") {
            Some(to) if matches!(stream.status, 301 | 302 | 303 | 307 | 308) => url = url.join(to)?,
            _ => return carries(&stream, from).map(|()| stream),
        }
    }
    Err(WebError::TooManyRedirects)
}

/// Sends one request to the server of `url` (`method`, with `body`) and
/// opens what it answers for reading as it arrives: an answer that comes
/// piece by piece for as long as it takes, such as a stream of events.
/// Whatever the status, the body is the caller's to read (an error's says
/// why). No redirect is followed: a request with a body is sent to the
/// server it was meant for, and no other. Connecting and reading the head
/// must be done within `head`; each read of the body then waits at most
/// `stall`.
pub fn send(
    method: &str,
    url: &str,
    headers: &[(&str, &str)],
    body: &[u8],
    head: Duration,
    stall: Duration,
) -> Result<Stream<crate::Conn>, WebError> {
    let url = Url::parse(url)?;
    if !matches!(url.scheme.as_str(), "http" | "https") {
        return Err(WebError::BadUrl);
    }
    let deadline = Deadline::after(head);
    let conn = crate::connect(&url, deadline.left()?)?;
    Stream::start(conn, method, &url, headers, body, deadline, stall)
}

/// Connects to the server of `url`, sends one request and reads the
/// response, all by `deadline`.
fn request(
    method: &str,
    url: &Url,
    headers: &[(&str, &str)],
    body: &[u8],
    deadline: Deadline,
    max_body: usize,
) -> Result<Response, WebError> {
    let mut conn = crate::connect(url, deadline.left()?)?;
    conn.set_write_timeout(Some(deadline.left()?));
    write_request(&mut conn, method, url, headers, body)?;
    read_response_until(&mut conn, method, max_body, Some(deadline))
}

#[cfg(test)]
#[path = "../../../../verification/unit/libraries/web/http/tests.rs"]
mod tests;
