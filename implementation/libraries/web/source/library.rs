// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! `web` — a web client for Veda applications.
//!
//! * [`Url`]: `http` and `https` URLs, the references redirects give
//!   ([`Url::join`]), and percent-encoding for query strings
//!   ([`url::encode_component`]).
//! * [`http`]: HTTP/1.1 requests and responses over any [`Connection`]
//!   (`Content-Length`, chunked and read-to-close bodies), [`http::fetch`]
//!   which connects, sends and reads in one call, and [`http::get`] which
//!   follows redirects, each within one time limit as a whole; and
//!   [`http::open`], which reads a large download as it arrives, from any
//!   byte on.
//! * [`Connection`]: the byte stream underneath — a plain
//!   [`net::TcpStream`] or a TLS stream (`tls`, certificates checked
//!   against the Mozilla roots); [`connect`] picks by scheme.
//!
//! Nothing here panics on what a server sends: malformed responses become
//! [`WebError`]s.

#![no_std]

extern crate alloc;

pub mod http;
pub mod url;

use alloc::boxed::Box;
use alloc::string::{String, ToString};
use core::fmt;

use net::{NetError, TcpStream};
use runtime::sync::Mutex;
use runtime::time::Duration;
use tls::{ClientConfig, TlsError, TlsStream};

pub use url::Url;

/// What went wrong talking to a web server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WebError {
    /// The network failed (connection refused, reset, no route, ...).
    Net(NetError),
    /// The secure connection failed (certificate, handshake, ...).
    Tls(String),
    /// The URL is malformed or uses an unsupported scheme.
    BadUrl,
    /// The server broke the protocol.
    Protocol(String),
    /// The server answered with an unexpected HTTP status.
    Status {
        code: u16,
        body: String,
    },
    /// A response exceeded the size limit.
    TooLarge,
    /// The server redirected more times than a client follows.
    TooManyRedirects,
    /// The connection was closed.
    Closed,
    /// A secure connection ended without the server closing it: what came
    /// before is genuine, but may have been cut short.
    Truncated,
    TimedOut,
}

impl From<NetError> for WebError {
    fn from(e: NetError) -> Self {
        match e {
            NetError::TimedOut => WebError::TimedOut,
            e => WebError::Net(e),
        }
    }
}

impl fmt::Display for WebError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            WebError::Net(e) => write!(f, "{e}"),
            WebError::Tls(e) => f.write_str(e),
            WebError::BadUrl => f.write_str("invalid web address"),
            WebError::Protocol(what) => write!(f, "the server sent an invalid response ({what})"),
            WebError::Status { code, body } => {
                write!(f, "the server answered {code}")?;
                // The server's own words, which whoever answers chooses:
                // on one line, a control character (a line break, the
                // start of a terminal's escape sequence) shown as a space,
                // so that they cannot pass for a line of the program's
                // that shows them, in a terminal or in the log.
                let shown: String = body.chars().take(200).map(|c| if c.is_control() { ' ' } else { c }).collect();
                if !shown.trim().is_empty() {
                    write!(f, ": {}", shown.trim())?;
                }
                Ok(())
            }
            WebError::TooLarge => f.write_str("the response is too large"),
            WebError::TooManyRedirects => f.write_str("the server redirected too many times"),
            WebError::Closed => f.write_str("the connection was closed"),
            WebError::Truncated => f.write_str("the secure connection ended early: the response may be incomplete"),
            WebError::TimedOut => f.write_str("the server did not answer in time"),
        }
    }
}

/// A byte stream to a server.
pub trait Connection {
    /// Blocking read (up to the read timeout); `Ok(0)` at the end of the
    /// stream (over TLS: once the server closed it, else
    /// [`WebError::Truncated`]).
    fn read(&mut self, buf: &mut [u8]) -> Result<usize, WebError>;
    /// Blocking write (up to the write timeout).
    fn write_all(&mut self, data: &[u8]) -> Result<(), WebError>;
    /// How long a blocking read may wait (`None`: forever).
    fn set_read_timeout(&mut self, timeout: Option<Duration>);
    /// How long a blocking write may wait (`None`: forever).
    fn set_write_timeout(&mut self, timeout: Option<Duration>);
}

impl Connection for TcpStream {
    fn read(&mut self, buf: &mut [u8]) -> Result<usize, WebError> {
        TcpStream::read(self, buf).map_err(WebError::from)
    }

    fn write_all(&mut self, data: &[u8]) -> Result<(), WebError> {
        TcpStream::write_all(self, data).map_err(WebError::from)
    }

    fn set_read_timeout(&mut self, timeout: Option<Duration>) {
        TcpStream::set_read_timeout(self, timeout);
    }

    fn set_write_timeout(&mut self, timeout: Option<Duration>) {
        TcpStream::set_write_timeout(self, timeout);
    }
}

fn tls_error(e: TlsError) -> WebError {
    match e {
        TlsError::TimedOut => WebError::TimedOut,
        TlsError::Closed => WebError::Closed,
        TlsError::Truncated => WebError::Truncated,
        e => WebError::Tls(e.to_string()),
    }
}

impl Connection for TlsStream<TcpStream> {
    fn read(&mut self, buf: &mut [u8]) -> Result<usize, WebError> {
        TlsStream::read(self, buf).map_err(tls_error)
    }

    fn write_all(&mut self, data: &[u8]) -> Result<(), WebError> {
        TlsStream::write_all(self, data).map_err(tls_error)
    }

    fn set_read_timeout(&mut self, timeout: Option<Duration>) {
        self.transport_mut().set_read_timeout(timeout);
    }

    fn set_write_timeout(&mut self, timeout: Option<Duration>) {
        self.transport_mut().set_write_timeout(timeout);
    }
}

/// A connection to a web server, plain or encrypted.
pub enum Conn {
    Plain(TcpStream),
    Tls(Box<TlsStream<TcpStream>>),
}

impl Conn {
    fn stream(&mut self) -> &mut dyn Connection {
        match self {
            Conn::Plain(s) => s,
            Conn::Tls(s) => &mut **s,
        }
    }
}

impl Connection for Conn {
    fn read(&mut self, buf: &mut [u8]) -> Result<usize, WebError> {
        self.stream().read(buf)
    }

    fn write_all(&mut self, data: &[u8]) -> Result<(), WebError> {
        self.stream().write_all(data)
    }

    fn set_read_timeout(&mut self, timeout: Option<Duration>) {
        self.stream().set_read_timeout(timeout);
    }

    fn set_write_timeout(&mut self, timeout: Option<Duration>) {
        self.stream().set_write_timeout(timeout);
    }
}

/// What HTTPS connections trust and offer, built once.
static TLS_CONFIG: Mutex<Option<ClientConfig>> = Mutex::new(None);

fn tls_config() -> ClientConfig {
    TLS_CONFIG.lock().get_or_insert_with(|| ClientConfig::with_alpn(&[b"http/1.1"])).clone()
}

/// Connects to the server of `url` (TCP, then TLS for `https`), all within
/// about `timeout`.
pub fn connect(url: &Url, timeout: Duration) -> Result<Conn, WebError> {
    let start = runtime::time::Instant::now();
    let mut tcp = TcpStream::connect_host(&url.host, url.port, timeout)?;
    // Requests are small and latency matters.
    let _ = tcp.set_nodelay(true);
    if !url.secure() {
        return Ok(Conn::Plain(tcp));
    }
    // The handshake gets what is left of the time (at least a second).
    let left = timeout.saturating_sub(start.elapsed()).max(Duration::from_secs(1));
    let tls = tls::connect_over(tcp, &url.host, left, &tls_config()).map_err(tls_error)?;
    Ok(Conn::Tls(Box::new(tls)))
}

#[cfg(test)]
extern crate std;

#[cfg(test)]
#[path = "../../../../validation/unit/libraries/web/tests.rs"]
mod tests;

#[cfg(test)]
#[path = "../../../../validation/unit/libraries/web/testconn.rs"]
pub(crate) mod testconn;
