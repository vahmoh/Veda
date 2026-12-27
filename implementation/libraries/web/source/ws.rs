// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! A WebSocket client (RFC 6455).
//!
//! [`WebSocket::handshake`] upgrades an HTTP connection; then text and
//! binary messages flow both ways. Frames from the client are masked with
//! a fresh random key; frames from the server must not be. Pings are
//! answered (the latest one, as RFC 6455 allows) and pongs swallowed, so
//! callers only see data and the close. Fragmented messages are reassembled
//! up to a size limit, and text must be UTF-8.
//!
//! For event loops, wait on [`WebSocket::handle`] and call
//! [`WebSocket::poll`] until it returns `None`. It never blocks: the answers
//! it owes the server (pongs, the closing frame) go out as far as the
//! connection takes them, and the rest waits, in order, for the next poll
//! or send, so a server that stops reading cannot stall the caller.

use alloc::format;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

use abi::RawHandle;
use base64ct::{Base64, Encoding};
use runtime::time::Duration;
use sha1::{Digest, Sha1};

use crate::http::{Head, Reader, parse_head};
use crate::{Conn, Connection, Url, WebError, random_bytes};

const GUID: &str = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11";
/// Default limit for one message.
pub const DEFAULT_MAX_MESSAGE: usize = 16 << 20;

const OP_CONTINUATION: u8 = 0;
const OP_TEXT: u8 = 1;
const OP_BINARY: u8 = 2;
const OP_CLOSE: u8 = 8;
const OP_PING: u8 = 9;
const OP_PONG: u8 = 10;

/// Close codes.
pub mod close_code {
    pub const NORMAL: u16 = 1000;
    pub const GOING_AWAY: u16 = 1001;
    pub const PROTOCOL_ERROR: u16 = 1002;
    pub const INVALID_DATA: u16 = 1007;
    pub const TOO_BIG: u16 = 1009;
}

/// A message from the server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Message {
    Text(String),
    Binary(Vec<u8>),
    /// The server closed the connection (code 1005 if it gave none).
    Close {
        code: u16,
        reason: String,
    },
}

/// One parsed frame: its payload is `rx[payload]`.
struct Frame {
    fin: bool,
    opcode: u8,
    payload: core::ops::Range<usize>,
}

/// Parsed bytes kept at the front of the receive buffer before it is
/// compacted (moving what is left to its start).
const COMPACT_AFTER: usize = 64 * 1024;

/// An open WebSocket connection.
pub struct WebSocket<C: Connection> {
    conn: C,
    /// Bytes received; `rx[rx_pos..]` are not parsed yet.
    rx: Vec<u8>,
    rx_pos: usize,
    /// A fragmented message being received: opcode and data so far.
    partial: Option<(u8, Vec<u8>)>,
    /// Control frames (pongs, the closing frame) or the rest of one, masked,
    /// waiting to go out: nothing else goes before them.
    out: Vec<u8>,
    /// The payload of the latest ping not answered yet.
    pong: Option<Vec<u8>>,
    close_sent: bool,
    close_received: bool,
    max_message: usize,
}

/// `base64(SHA-1(key + GUID))`, the value the server must answer with.
pub fn accept_key(key: &str) -> String {
    let mut h = Sha1::new();
    h.update(key.as_bytes());
    h.update(GUID.as_bytes());
    Base64::encode_string(&h.finalize())
}

impl WebSocket<Conn> {
    /// Connects to a `ws://` or `wss://` URL and performs the handshake.
    pub fn connect(url: &str, headers: &[(&str, &str)], timeout: Duration) -> Result<WebSocket<Conn>, WebError> {
        let url = Url::parse(url)?;
        if !matches!(url.scheme.as_str(), "ws" | "wss") {
            return Err(WebError::BadUrl);
        }
        let mut conn = crate::connect(&url, timeout)?;
        conn.set_read_timeout(Some(timeout));
        WebSocket::handshake(conn, &url, headers)
    }
}

impl<C: Connection> WebSocket<C> {
    /// Sends the opening handshake on `conn` and checks the answer.
    pub fn handshake(mut conn: C, url: &Url, headers: &[(&str, &str)]) -> Result<WebSocket<C>, WebError> {
        let mut nonce = [0u8; 16];
        random_bytes(&mut nonce);
        let key = Base64::encode_string(&nonce);
        let mut all: Vec<(&str, &str)> =
            vec![("Upgrade", "websocket"), ("Connection", "Upgrade"), ("Sec-WebSocket-Version", "13")];
        all.push(("Sec-WebSocket-Key", &key));
        all.extend_from_slice(headers);
        let mut head = format!("GET {} HTTP/1.1\r\nHost: {}\r\n", url.path, url.host_header());
        for (k, v) in &all {
            if k.is_empty() || [k, v].iter().any(|s| s.contains(['\r', '\n'])) {
                return Err(WebError::Protocol("invalid request header".into()));
            }
            head.push_str(&format!("{k}: {v}\r\n"));
        }
        head.push_str("\r\n");
        conn.write_all(head.as_bytes())?;
        let mut r = Reader { conn: &mut conn, buf: Vec::new(), deadline: None };
        let head_len = r.read_head()?;
        let Head { status, headers: resp_headers, .. } = parse_head(&r.buf[..head_len])?;
        let find = |name: &str| resp_headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.clone());
        if status != 101 {
            // Read whatever error the server explains itself with.
            let mut body = r.buf.split_off(head_len);
            let wanted = find("content-length").and_then(|l| l.parse::<usize>().ok()).unwrap_or(0).min(4096);
            while body.len() < wanted {
                let mut chunk = [0u8; 1024];
                match r.conn.read(&mut chunk) {
                    Ok(n) if n > 0 => body.extend_from_slice(&chunk[..n]),
                    _ => break,
                }
            }
            return Err(WebError::Status { code: status, body: String::from_utf8_lossy(&body).into_owned() });
        }
        let upgrade_ok = find("upgrade").is_some_and(|v| v.eq_ignore_ascii_case("websocket"));
        let connection_ok = find("connection").is_some_and(|v| v.to_ascii_lowercase().contains("upgrade"));
        if !upgrade_ok || !connection_ok || find("sec-websocket-accept").as_deref() != Some(accept_key(&key).as_str()) {
            return Err(WebError::Protocol("the server did not accept the WebSocket upgrade".into()));
        }
        // Frames the server sent right after the head.
        let rx = r.buf.split_off(head_len);
        Ok(WebSocket {
            conn,
            rx,
            rx_pos: 0,
            partial: None,
            out: Vec::new(),
            pong: None,
            close_sent: false,
            close_received: false,
            max_message: DEFAULT_MAX_MESSAGE,
        })
    }

    /// Limits the size of one received message.
    pub fn set_max_message(&mut self, bytes: usize) {
        self.max_message = bytes;
    }

    pub fn connection(&self) -> &C {
        &self.conn
    }

    pub fn connection_mut(&mut self) -> &mut C {
        &mut self.conn
    }

    /// Readable when data arrived (for event loops).
    pub fn handle(&self) -> RawHandle {
        self.conn.handle()
    }

    /// True once the server's close frame arrived or ours was sent.
    pub fn is_closed(&self) -> bool {
        self.close_received || self.close_sent
    }

    /// Appends a masked frame to `out`.
    fn frame(out: &mut Vec<u8>, opcode: u8, payload: &[u8]) {
        out.reserve(payload.len() + 14);
        out.push(0x80 | opcode);
        let len = payload.len();
        if len < 126 {
            out.push(0x80 | len as u8);
        } else if len <= 0xFFFF {
            out.push(0x80 | 126);
            out.extend_from_slice(&(len as u16).to_be_bytes());
        } else {
            out.push(0x80 | 127);
            out.extend_from_slice(&(len as u64).to_be_bytes());
        }
        let mut mask = [0u8; 4];
        random_bytes(&mut mask);
        out.extend_from_slice(&mask);
        out.extend(payload.iter().enumerate().map(|(i, b)| b ^ mask[i & 3]));
    }

    /// Sends the control frames owed: waiting for the connection to take
    /// them (`block`), or as far as it takes them now. Returns whether none
    /// is left.
    fn flush_control(&mut self, block: bool) -> Result<bool, WebError> {
        // The latest ping is answered once the frames before are out (so
        // that pings sent faster than we can answer take no more room).
        if self.out.is_empty()
            && let Some(p) = self.pong.take()
            && !self.close_sent
        {
            Self::frame(&mut self.out, OP_PONG, &p);
        }
        if self.out.is_empty() {
            return Ok(true);
        }
        if block {
            self.conn.write_all(&self.out)?;
            self.out.clear();
            return Ok(true);
        }
        let n = self.conn.try_write(&self.out)?.min(self.out.len());
        self.out.drain(..n);
        Ok(self.out.is_empty())
    }

    /// Sends a frame of the caller's (after what is owed), waiting for the
    /// connection to take it.
    fn send_frame(&mut self, opcode: u8, payload: &[u8]) -> Result<(), WebError> {
        if self.close_sent {
            return Err(WebError::Closed);
        }
        self.flush_control(true)?;
        let mut frame = Vec::new();
        Self::frame(&mut frame, opcode, payload);
        self.conn.write_all(&frame)
    }

    pub fn send_text(&mut self, text: &str) -> Result<(), WebError> {
        self.send_frame(OP_TEXT, text.as_bytes())
    }

    pub fn send_binary(&mut self, data: &[u8]) -> Result<(), WebError> {
        self.send_frame(OP_BINARY, data)
    }

    pub fn ping(&mut self, data: &[u8]) -> Result<(), WebError> {
        self.send_frame(OP_PING, &data[..data.len().min(125)])
    }

    /// Queues the closing frame (once).
    fn queue_close(&mut self, code: u16, reason: &str) {
        if self.close_sent {
            return;
        }
        let mut payload = Vec::from(code.to_be_bytes());
        payload.extend(reason.as_bytes().iter().take(120));
        Self::frame(&mut self.out, OP_CLOSE, &payload);
        self.close_sent = true;
    }

    /// Starts the closing handshake (or answers the server's), waiting for
    /// the connection to take the frame.
    pub fn close(&mut self, code: u16, reason: &str) -> Result<(), WebError> {
        self.queue_close(code, reason);
        self.flush_control(true).map(|_| ())
    }

    /// Fails the connection: closes it with `code` (without waiting) and
    /// reports `why`.
    fn fail(&mut self, code: u16, why: &str) -> WebError {
        self.queue_close(code, "");
        let _ = self.flush_control(false);
        WebError::Protocol(why.into())
    }

    /// Parses one frame at the front of the unparsed bytes, if complete.
    fn take_frame(&mut self) -> Result<Option<Frame>, WebError> {
        let b = &self.rx[self.rx_pos..];
        if b.len() < 2 {
            return Ok(None);
        }
        let fin = b[0] & 0x80 != 0;
        let opcode = b[0] & 0x0F;
        if b[0] & 0x70 != 0 {
            return Err(self.fail(close_code::PROTOCOL_ERROR, "reserved frame bits set"));
        }
        if b[1] & 0x80 != 0 {
            return Err(self.fail(close_code::PROTOCOL_ERROR, "masked frame from the server"));
        }
        let (len, mut at): (u64, usize) = match b[1] & 0x7F {
            126 => {
                if b.len() < 4 {
                    return Ok(None);
                }
                (u16::from_be_bytes([b[2], b[3]]) as u64, 4)
            }
            127 => {
                if b.len() < 10 {
                    return Ok(None);
                }
                let mut n = [0u8; 8];
                n.copy_from_slice(&b[2..10]);
                (u64::from_be_bytes(n), 10)
            }
            n => (n as u64, 2),
        };
        let control = opcode >= 8;
        if control && (!fin || len > 125) {
            return Err(self.fail(close_code::PROTOCOL_ERROR, "bad control frame"));
        }
        if !matches!(opcode, OP_CONTINUATION | OP_TEXT | OP_BINARY | OP_CLOSE | OP_PING | OP_PONG) {
            return Err(self.fail(close_code::PROTOCOL_ERROR, "unknown frame type"));
        }
        let end = usize::try_from(len).ok().filter(|&n| n <= self.max_message).and_then(|n| at.checked_add(n));
        let Some(end) = end else { return Err(self.fail(close_code::TOO_BIG, "message too large")) };
        if b.len() < end {
            return Ok(None);
        }
        at += self.rx_pos;
        let payload = at..self.rx_pos + end;
        self.rx_pos += end;
        Ok(Some(Frame { fin, opcode, payload }))
    }

    /// Drops parsed bytes from the receive buffer, now and then (each byte
    /// is moved a bounded number of times).
    fn compact(&mut self) {
        if self.rx_pos == self.rx.len() {
            self.rx.clear();
            self.rx_pos = 0;
        } else if self.rx_pos >= COMPACT_AFTER && self.rx_pos >= self.rx.len() / 2 {
            self.rx.drain(..self.rx_pos);
            self.rx_pos = 0;
        }
    }

    /// Turns frames into messages; handles control frames.
    fn next_message(&mut self) -> Result<Option<Message>, WebError> {
        let message = self.parse_message();
        self.compact();
        message
    }

    fn parse_message(&mut self) -> Result<Option<Message>, WebError> {
        while let Some(f) = self.take_frame()? {
            let payload = &self.rx[f.payload.clone()];
            match f.opcode {
                // Answered with the next flush (only the latest ping).
                OP_PING => self.pong = Some(payload.to_vec()),
                OP_PONG => {}
                OP_CLOSE => {
                    self.close_received = true;
                    let (code, reason) = if payload.len() >= 2 {
                        let code = u16::from_be_bytes([payload[0], payload[1]]);
                        (code, String::from_utf8_lossy(&payload[2..]).into_owned())
                    } else {
                        (1005, String::new())
                    };
                    self.queue_close(close_code::NORMAL, "");
                    return Ok(Some(Message::Close { code, reason }));
                }
                OP_TEXT | OP_BINARY => {
                    if self.partial.is_some() {
                        return Err(self.fail(close_code::PROTOCOL_ERROR, "new message inside a fragmented one"));
                    }
                    let data = payload.to_vec();
                    if f.fin {
                        return self.finish(f.opcode, data).map(Some);
                    }
                    self.partial = Some((f.opcode, data));
                }
                _ => {
                    // Continuation.
                    let Some((op, data)) = self.partial.as_mut() else {
                        return Err(self.fail(close_code::PROTOCOL_ERROR, "continuation without a message"));
                    };
                    if data.len().saturating_add(payload.len()) > self.max_message {
                        return Err(self.fail(close_code::TOO_BIG, "message too large"));
                    }
                    data.extend_from_slice(payload);
                    let op = *op;
                    if f.fin {
                        let (_, data) = self.partial.take().expect("a fragmented message");
                        return self.finish(op, data).map(Some);
                    }
                }
            }
        }
        Ok(None)
    }

    fn finish(&mut self, opcode: u8, data: Vec<u8>) -> Result<Message, WebError> {
        if opcode == OP_TEXT {
            match String::from_utf8(data) {
                Ok(s) => Ok(Message::Text(s)),
                Err(_) => Err(self.fail(close_code::INVALID_DATA, "text message is not UTF-8")),
            }
        } else {
            Ok(Message::Binary(data))
        }
    }

    /// Non-blocking: the next complete message, if one has arrived.
    /// `Err(Closed)` once the connection is gone. What is owed the server
    /// (pongs, the closing frame) goes out as far as the connection takes
    /// it now.
    pub fn poll(&mut self) -> Result<Option<Message>, WebError> {
        let message = self.poll_message();
        self.flush_control(false)?;
        message
    }

    fn poll_message(&mut self) -> Result<Option<Message>, WebError> {
        if let Some(m) = self.next_message()? {
            return Ok(Some(m));
        }
        if self.close_received {
            return Err(WebError::Closed);
        }
        let mut chunk = [0u8; 8192];
        // Read what is there (bounded, so one busy connection cannot
        // starve the caller's other work).
        for _ in 0..64 {
            match self.conn.try_read(&mut chunk)? {
                Some(0) => {
                    return match self.next_message()? {
                        Some(m) => Ok(Some(m)),
                        None => Err(WebError::Closed),
                    };
                }
                Some(n) => {
                    self.rx.extend_from_slice(&chunk[..n]);
                    if let Some(m) = self.next_message()? {
                        return Ok(Some(m));
                    }
                }
                None => break,
            }
        }
        Ok(None)
    }

    /// Blocking: waits (up to the connection's read timeout) for the next
    /// message. What is owed the server goes out as far as the connection
    /// takes it, without waiting for it.
    pub fn read(&mut self) -> Result<Message, WebError> {
        loop {
            let message = self.next_message();
            self.flush_control(false)?;
            if let Some(m) = message? {
                return Ok(m);
            }
            if self.close_received {
                return Err(WebError::Closed);
            }
            let mut chunk = [0u8; 8192];
            let n = self.conn.read(&mut chunk)?;
            if n == 0 {
                return Err(WebError::Closed);
            }
            self.rx.extend_from_slice(&chunk[..n]);
        }
    }
}

#[cfg(test)]
#[path = "../../../../verification/unit/libraries/web/ws/tests.rs"]
mod tests;
