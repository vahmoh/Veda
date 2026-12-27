// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Session resumption: TLS 1.3 tickets and TLS 1.2 sessions kept in the
//! configuration's bounded cache, shared by its clones, isolated between
//! configurations, and falling back to a full handshake when none fits.

use super::support::*;
use crate::{ClientConfig, TlsStream};

fn connect<'a>(server: &'a mut TestServer, name: &str, config: &ClientConfig) -> TlsStream<&'a mut TestServer> {
    TlsStream::connect(server, name, config).unwrap()
}

/// Reads exactly `buf.len()` bytes.
fn read_exact(tls: &mut TlsStream<&mut TestServer>, buf: &mut [u8]) {
    let mut got = 0;
    while got < buf.len() {
        let n = tls.read(&mut buf[got..]).unwrap();
        assert!(n > 0, "the stream ended after {got} of {} bytes", buf.len());
        got += n;
    }
}

/// A small request and its echoed reply. Reading the reply also processes
/// the TLS 1.3 tickets the server sends after the handshake.
fn exchange(tls: &mut TlsStream<&mut TestServer>) {
    tls.write_all(b"ping").unwrap();
    let mut buf = [0u8; 4];
    read_exact(tls, &mut buf);
    assert_eq!(&buf, b"ping");
}

/// Connects, exchanges data and closes cleanly; returns whether the
/// handshake resumed a session.
fn request(server: &mut TestServer, name: &str, config: &ClientConfig) -> bool {
    let mut tls = connect(server, name, config);
    let resumed = tls.is_resumed();
    exchange(&mut tls);
    tls.close();
    drop(tls);
    assert!(server.error.is_none(), "server error: {:?}", server.error);
    resumed
}

#[test]
fn tls13_resumes() {
    let server_config = ServerSetup::new().versions(TLS13).config();
    let config = client_config().build();

    let mut server = TestServer::new(server_config.clone());
    let mut tls = connect(&mut server, TEST_NAME, &config);
    assert!(!tls.is_resumed());
    assert_eq!(tls.protocol_version(), "TLS 1.3");
    exchange(&mut tls);
    tls.close();
    drop(tls);
    assert!(server.error.is_none(), "server error: {:?}", server.error);

    let mut server = TestServer::new(server_config);
    let mut tls = connect(&mut server, TEST_NAME, &config);
    assert!(tls.is_resumed());
    assert_eq!(tls.protocol_version(), "TLS 1.3");
    exchange(&mut tls);
    tls.close();
    drop(tls);
    assert!(server.error.is_none(), "server error: {:?}", server.error);
}

#[test]
fn tls12_resumes() {
    let server_config = ServerSetup::new().versions(TLS12).config();
    let config = client_config().build();

    let mut server = TestServer::new(server_config.clone());
    let mut tls = connect(&mut server, TEST_NAME, &config);
    assert!(!tls.is_resumed());
    assert_eq!(tls.protocol_version(), "TLS 1.2");
    exchange(&mut tls);
    tls.close();
    drop(tls);
    assert!(server.error.is_none(), "server error: {:?}", server.error);

    let mut server = TestServer::new(server_config);
    let mut tls = connect(&mut server, TEST_NAME, &config);
    assert!(tls.is_resumed());
    assert_eq!(tls.protocol_version(), "TLS 1.2");
    exchange(&mut tls);
    tls.close();
    drop(tls);
    assert!(server.error.is_none(), "server error: {:?}", server.error);
}

#[test]
fn clones_share_the_cache() {
    let server_config = ServerSetup::new().versions(TLS13).config();
    let config = client_config().build();
    let copy = config.clone();

    let mut server = TestServer::new(server_config.clone());
    assert!(!request(&mut server, TEST_NAME, &config));
    let mut server = TestServer::new(server_config);
    assert!(request(&mut server, TEST_NAME, &copy));
}

#[test]
fn configurations_do_not_share_sessions() {
    let server_config = ServerSetup::new().versions(TLS13).config();
    let first = client_config().build();
    let second = client_config().build();

    let mut server = TestServer::new(server_config.clone());
    assert!(!request(&mut server, TEST_NAME, &first));
    let mut server = TestServer::new(server_config.clone());
    assert!(!request(&mut server, TEST_NAME, &second));
    let mut server = TestServer::new(server_config);
    assert!(request(&mut server, TEST_NAME, &first));
}

/// A server that does not know a ticket (a restarted server, a new
/// configuration) refuses it and does a full handshake instead.
#[test]
fn a_forgotten_session_is_a_full_handshake() {
    let config = client_config().build();
    let mut server = TestServer::new(ServerSetup::new().versions(TLS13).config());
    assert!(!request(&mut server, TEST_NAME, &config));

    let mut server = TestServer::new(ServerSetup::new().versions(TLS13).config());
    let mut tls = connect(&mut server, TEST_NAME, &config);
    assert!(!tls.is_resumed());
    exchange(&mut tls);
    tls.close();
    drop(tls);
    assert!(server.error.is_none(), "server error: {:?}", server.error);
}

/// TLS 1.3 tickets are used once. If the client does not read the new
/// tickets that follow a resumed handshake, it has none left for the next
/// connection and does a full handshake.
#[test]
fn tickets_are_taken_once() {
    let server_config = ServerSetup::new().versions(TLS13).tls13_tickets(1).config();
    let config = client_config().build();

    // The first connection learns one ticket.
    let mut server = TestServer::new(server_config.clone());
    assert!(!request(&mut server, TEST_NAME, &config));

    // The second resumes with it, but reads nothing, so the new ticket the
    // server sends stays unread.
    let mut server = TestServer::new(server_config.clone());
    let mut tls = connect(&mut server, TEST_NAME, &config);
    assert!(tls.is_resumed());
    tls.close();
    drop(tls);
    assert!(server.error.is_none(), "server error: {:?}", server.error);

    // With the ticket taken and no new one stored, the third is a full
    // handshake; reading its reply learns the next ticket.
    let mut server = TestServer::new(server_config.clone());
    assert!(!request(&mut server, TEST_NAME, &config));
    let mut server = TestServer::new(server_config);
    assert!(request(&mut server, TEST_NAME, &config));
}

#[test]
fn a_zero_cache_disables_resumption() {
    let server_config = ServerSetup::new().versions(TLS13).config();
    let config = client_config().session_cache(0).build();

    let mut server = TestServer::new(server_config.clone());
    assert!(!request(&mut server, TEST_NAME, &config));
    let mut server = TestServer::new(server_config);
    assert!(!request(&mut server, TEST_NAME, &config));
}

#[test]
fn the_oldest_server_is_forgotten_when_full() {
    let other_name = "other.veda.local";
    let first_config = ServerSetup::new().versions(TLS13).config();
    let second_config = ServerSetup::new().chain(&["leaf-other-name"], TestKey::p256()).versions(TLS13).config();
    let config = client_config().session_cache(1).build();

    // The first server fills the cache; resuming reuses its entry rather
    // than taking another slot (which would forget it).
    let mut server = TestServer::new(first_config.clone());
    assert!(!request(&mut server, TEST_NAME, &config));
    let mut server = TestServer::new(first_config.clone());
    assert!(request(&mut server, TEST_NAME, &config));

    // The second server takes the only slot, forgetting the first.
    let mut server = TestServer::new(second_config.clone());
    assert!(!request(&mut server, other_name, &config));

    // The first does a full handshake again, forgetting the second.
    let mut server = TestServer::new(first_config);
    assert!(!request(&mut server, TEST_NAME, &config));
    let mut server = TestServer::new(second_config);
    assert!(!request(&mut server, other_name, &config));
}
