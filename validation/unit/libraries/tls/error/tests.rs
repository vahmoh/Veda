// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `tls::error`.

use core::time::Duration;

use super::*;

#[test]
fn messages() {
    let expired = rustls::Error::InvalidCertificate(CertificateError::ExpiredContext {
        time: UnixTime::since_unix_epoch(Duration::from_secs(1_790_000_000)),
        not_after: UnixTime::since_unix_epoch(Duration::from_secs(1_735_689_600)),
    });
    assert_eq!(
        TlsError::from(expired).to_string(),
        "the server's certificate is not trusted: it expired on 2025-01-01 (the system clock reads 2026-09-21)"
    );
    let name = rustls::Error::InvalidCertificate(CertificateError::NotValidForNameContext {
        expected: ServerName::try_from("example.com").unwrap(),
        presented: alloc::vec![String::from("DnsName(\"other.org\")")],
    });
    assert!(TlsError::from(name).to_string().contains("not valid for example.com"));
    assert_eq!(
        TlsError::from(rustls::Error::AlertReceived(AlertDescription::HandshakeFailure)),
        TlsError::Tls("the server refused the connection: no security parameters in common".into())
    );
    assert_eq!(TlsError::from(NetError::TimedOut), TlsError::TimedOut);
    assert_eq!(TlsError::from(NetError::ConnectionRefused).to_string(), "network error: connection refused");
}
