// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `web::ws`.

use super::*;
use crate::testconn::TestConn;
use alloc::string::ToString;

/// A server frame (unmasked).
fn frame(fin: bool, opcode: u8, payload: &[u8]) -> Vec<u8> {
    let mut f = vec![(if fin { 0x80 } else { 0 }) | opcode];
    if payload.len() < 126 {
        f.push(payload.len() as u8);
    } else if payload.len() <= 0xFFFF {
        f.push(126);
        f.extend_from_slice(&(payload.len() as u16).to_be_bytes());
    } else {
        f.push(127);
        f.extend_from_slice(&(payload.len() as u64).to_be_bytes());
    }
    f.extend_from_slice(payload);
    f
}

/// Decodes the client's (masked) frames.
fn client_frames(mut b: &[u8]) -> Vec<(u8, Vec<u8>)> {
    let mut out = Vec::new();
    while b.len() >= 2 {
        assert!(b[1] & 0x80 != 0, "client frames must be masked");
        let (len, mut at) = match b[1] & 0x7F {
            126 => (u16::from_be_bytes([b[2], b[3]]) as usize, 4),
            127 => (u64::from_be_bytes(b[2..10].try_into().unwrap()) as usize, 10),
            n => (n as usize, 2),
        };
        let mask = [b[at], b[at + 1], b[at + 2], b[at + 3]];
        at += 4;
        let payload = b[at..at + len].iter().enumerate().map(|(i, x)| x ^ mask[i & 3]).collect();
        out.push((b[0] & 0x0F, payload));
        b = &b[at + len..];
    }
    out
}

/// A socket that completed the handshake, with `server` bytes to read.
fn open(server: &[u8], chunk: usize) -> WebSocket<TestConn> {
    WebSocket {
        conn: TestConn::new(server, chunk),
        rx: Vec::new(),
        rx_pos: 0,
        partial: None,
        out: Vec::new(),
        pong: None,
        close_sent: false,
        close_received: false,
        max_message: 1000,
    }
}

#[test]
fn computes_the_accept_key() {
    // The example from RFC 6455 section 1.3.
    assert_eq!(accept_key("dGhlIHNhbXBsZSBub25jZQ=="), "s3pPLMBiTxaQ9kYGzzhZRbK+xOo=");
}

#[test]
fn handshake_checks_the_answer() {
    let url = Url::parse("wss://agent.example.com/v1/agent/converse").unwrap();
    // The test RNG makes the key predictable: compute it the same way.
    let mut probe = TestConn::new(b"", 1);
    // A first attempt to learn the key from the request.
    let res = WebSocket::handshake(&mut probe as &mut TestConn, &url, &[("Authorization", "Token k")]);
    assert!(res.is_err());
    let request = String::from_utf8(probe.output.clone()).unwrap();
    assert!(request.starts_with("GET /v1/agent/converse HTTP/1.1\r\nHost: agent.example.com\r\n"));
    assert!(request.contains("Authorization: Token k\r\n"));
    let key = request.lines().find_map(|l| l.strip_prefix("Sec-WebSocket-Key: ")).unwrap().to_string();
    assert_eq!(Base64::decode_vec(&key).unwrap().len(), 16);

    let wrong = b"HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: nope\r\n\r\n";
    assert!(matches!(WebSocket::handshake(TestConn::new(wrong, 5), &url, &[]), Err(WebError::Protocol(_))));
    let denied = b"HTTP/1.1 401 Unauthorized\r\nContent-Length: 11\r\n\r\nbad api key";
    match WebSocket::handshake(TestConn::new(denied, 5), &url, &[]) {
        Err(WebError::Status { code, body }) => assert_eq!((code, body.as_str()), (401, "bad api key")),
        _ => panic!("expected a status error"),
    }
}

impl Connection for &mut TestConn {
    fn read(&mut self, buf: &mut [u8]) -> Result<usize, WebError> {
        (**self).read(buf)
    }
    fn try_read(&mut self, buf: &mut [u8]) -> Result<Option<usize>, WebError> {
        (**self).try_read(buf)
    }
    fn write_all(&mut self, data: &[u8]) -> Result<(), WebError> {
        (**self).write_all(data)
    }
    fn try_write(&mut self, data: &[u8]) -> Result<usize, WebError> {
        (**self).try_write(data)
    }
    fn set_read_timeout(&mut self, _t: Option<Duration>) {}
    fn set_write_timeout(&mut self, _t: Option<Duration>) {}
    fn handle(&self) -> RawHandle {
        0
    }
}

#[test]
fn receives_messages_and_answers_pings() {
    let mut server = Vec::new();
    server.extend(frame(true, OP_TEXT, br#"{"type":"Welcome"}"#));
    server.extend(frame(true, OP_PING, b"hi"));
    server.extend(frame(false, OP_BINARY, &[1, 2]));
    server.extend(frame(true, OP_PONG, b""));
    server.extend(frame(true, OP_CONTINUATION, &[3]));
    server.extend(frame(true, OP_BINARY, &vec![7u8; 300]));
    server.extend(frame(true, OP_CLOSE, &[0x03, 0xE8, b'b', b'y', b'e']));
    for chunk in [1, 2, 7, 4096] {
        let mut ws = open(&server, chunk);
        let mut got = Vec::new();
        loop {
            match ws.poll() {
                Ok(Some(m)) => got.push(m),
                Ok(None) => {}
                Err(WebError::Closed) => break,
                Err(e) => panic!("{e}"),
            }
            if matches!(got.last(), Some(Message::Close { .. })) {
                break;
            }
        }
        assert_eq!(got[0], Message::Text("{\"type\":\"Welcome\"}".into()));
        assert_eq!(got[1], Message::Binary(vec![1, 2, 3]));
        assert_eq!(got[2], Message::Binary(vec![7; 300]));
        assert_eq!(got[3], Message::Close { code: 1000, reason: "bye".into() });
        let sent = client_frames(&ws.conn.output);
        assert_eq!(sent[0], (OP_PONG, b"hi".to_vec()));
        assert_eq!(sent[1].0, OP_CLOSE);
        assert!(ws.is_closed());
    }
}

#[test]
fn polling_never_waits_for_a_server_that_stopped_reading() {
    // The server floods pings and reads nothing: polls return at once,
    // what is owed takes bounded room, and goes out once there is room.
    let mut server = Vec::new();
    for i in 0..200u8 {
        server.extend(frame(true, OP_PING, &[i]));
    }
    server.extend(frame(true, OP_TEXT, b"still here"));
    let mut ws = open(&server, 50);
    ws.conn.eof = false;
    ws.conn.write_room = Some(0);
    let mut got = Vec::new();
    for _ in 0..100 {
        if let Some(m) = ws.poll().unwrap() {
            got.push(m);
        }
        assert!(ws.out.len() <= 6 + 125, "{} bytes owed", ws.out.len());
    }
    assert_eq!(got, vec![Message::Text("still here".into())]);
    assert!(ws.conn.output.is_empty());
    // Room again: the answer to the latest ping goes out, then the
    // caller's message.
    ws.conn.write_room = None;
    ws.send_text("hello").unwrap();
    let sent = client_frames(&ws.conn.output);
    assert_eq!(sent, vec![(OP_PONG, vec![199]), (OP_TEXT, b"hello".to_vec())]);
}

#[test]
fn many_small_frames_and_huge_lengths() {
    // Thousands of frames in one buffer, parsed in place.
    let mut server = Vec::new();
    for i in 0..5000u32 {
        server.extend(frame(true, OP_BINARY, &i.to_le_bytes()));
    }
    let mut ws = open(&server, 1 << 20);
    ws.max_message = usize::MAX;
    for i in 0..5000u32 {
        assert_eq!(ws.poll().unwrap(), Some(Message::Binary(i.to_le_bytes().to_vec())));
    }
    // A length near the top of the range, with no limit on messages:
    // refused, never an overflow.
    let mut ws = open(&[0x82, 127, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF], 64);
    ws.max_message = usize::MAX;
    assert!(matches!(ws.poll(), Err(WebError::Protocol(_))));
}

#[test]
fn sends_masked_frames_of_every_length() {
    let mut ws = open(b"", 1);
    ws.send_text("KeepAlive").unwrap();
    ws.send_binary(&[5u8; 200]).unwrap();
    ws.send_binary(&vec![6u8; 70_000]).unwrap();
    let sent = client_frames(&ws.conn.output);
    assert_eq!(sent[0], (OP_TEXT, b"KeepAlive".to_vec()));
    assert_eq!(sent[1], (OP_BINARY, vec![5u8; 200]));
    assert_eq!(sent[2], (OP_BINARY, vec![6u8; 70_000]));
    ws.close(close_code::NORMAL, "done").unwrap();
    assert_eq!(ws.send_text("late"), Err(WebError::Closed));
}

#[test]
fn rejects_protocol_violations() {
    let cases: Vec<Vec<u8>> = vec![
        vec![0x81, 0x80, 0, 0, 0, 0],             // masked by the server
        vec![0xC1, 0x00],                         // reserved bit
        frame(false, OP_PING, b"x"),              // fragmented control frame
        frame(true, 3, b""),                      // unknown opcode
        frame(true, OP_CONTINUATION, b"x"),       // continuation without a start
        frame(true, OP_TEXT, &[0xFF, 0xFE]),      // invalid UTF-8
        frame(true, OP_BINARY, &vec![0u8; 2000]), // over the 1000-byte limit
    ];
    for (i, c) in cases.iter().enumerate() {
        let mut ws = open(c, 3);
        let mut result = Ok(None);
        for _ in 0..10 {
            result = ws.poll();
            if result.is_err() {
                break;
            }
        }
        assert!(matches!(result, Err(WebError::Protocol(_))), "case {i}: {result:?}");
        assert!(ws.close_sent, "case {i}: the client should close");
    }
}
