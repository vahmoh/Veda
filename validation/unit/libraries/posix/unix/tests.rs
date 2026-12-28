// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `posix::unix`.

use super::*;

fn addr(family: u16, path: &[u8]) -> Vec<u8> {
    let mut v = family.to_ne_bytes().to_vec();
    v.extend_from_slice(path);
    v
}

fn read(bytes: &[u8]) -> Result<Addr, isize> {
    // SAFETY: the test's own bytes.
    unsafe { read_addr(bytes.as_ptr() as usize, bytes.len()) }
}

#[test]
fn names_are_paths_up_to_their_nul() {
    assert_eq!(read(&addr(AF_UNIX, b"/tmp/a.sock\0")), Ok(Addr::Path(b"/tmp/a.sock".to_vec())));
    // Without a NUL, and with garbage after one.
    assert_eq!(read(&addr(AF_UNIX, b"rel")), Ok(Addr::Path(b"rel".to_vec())));
    assert_eq!(read(&addr(AF_UNIX, b"x\0yz")), Ok(Addr::Path(b"x".to_vec())));
    // The whole of `sun_path`, and a byte more.
    assert_eq!(read(&addr(AF_UNIX, &[b'p'; 108])), Ok(Addr::Path(alloc::vec![b'p'; 108])));
    assert_eq!(read(&addr(AF_UNIX, &[b'p'; 109])), Err(EINVAL));
    assert_eq!(read(&addr(AF_UNSPEC, b"")), Ok(Addr::Unspec));
    // Abstract names: every byte the length covers, NULs too, and
    // the empty one; the family alone.
    assert_eq!(read(&addr(AF_UNIX, b"\0abstract")), Ok(Addr::Abstract(b"abstract".to_vec())));
    assert_eq!(read(&addr(AF_UNIX, b"\0a\0b\0")), Ok(Addr::Abstract(b"a\0b\0".to_vec())));
    assert_eq!(read(&addr(AF_UNIX, b"\0")), Ok(Addr::Abstract(Vec::new())));
    assert_eq!(read(&addr(AF_UNIX, b"")), Ok(Addr::Unnamed));
    // Other families, too short.
    assert_eq!(read(&addr(crate::linux::sock::AF_INET, b"/x")), Err(EINVAL));
    assert_eq!(read(&[1]), Err(EINVAL));
    // SAFETY: a null address, which is refused.
    assert_eq!(unsafe { read_addr(0, 10) }, Err(EFAULT));
}

#[test]
fn stored_names_say_their_length_with_the_nul() {
    let store = |name: &[u8], room: u32| {
        let mut buf = [0xaau8; 112];
        let mut len = room;
        // SAFETY: the test's buffer and length.
        unsafe { store_name(name, buf.as_mut_ptr() as usize, &mut len as *mut u32 as usize).unwrap() };
        (buf, len)
    };
    let (buf, len) = store(b"/tmp/s", 110);
    assert_eq!(len, 2 + 6 + 1);
    assert_eq!(&buf[..9], &[1, 0, b'/', b't', b'm', b'p', b'/', b's', 0]);
    assert_eq!(buf[9], 0xaa);
    // Unnamed: the family alone.
    let (buf, len) = store(b"", 110);
    assert_eq!((len, &buf[..3]), (2, &[1, 0, 0xaa][..]));
    // Abstract: its bytes, and nothing after them.
    let name = Addr::Abstract(b"x\0y".to_vec()).name();
    let (buf, len) = store(&name, 110);
    assert_eq!((len, &buf[..7]), (6, &[1, 0, 0, b'x', 0, b'y', 0xaa][..]));
    // Cut to the room there is, the whole length said.
    let (buf, len) = store(b"/tmp/s", 4);
    assert_eq!((len, &buf[..5]), (9, &[1, 0, b'/', b't', 0xaa][..]));
}

#[test]
fn kinds_are_socket_types() {
    for k in [Kind::Stream, Kind::Datagram, Kind::SeqPacket] {
        assert_eq!(Kind::of(k.sock_type()), Some(k));
    }
    assert_eq!(Kind::of(3), None);
    assert_eq!((Kind::Stream.vfs(), Kind::Datagram.vfs(), Kind::SeqPacket.vfs()), (1, 2, 5));
}

#[test]
fn sockets_travel_as_they_are() {
    let to = SocketAddress { path: "/tmp/b".into(), abstract_name: Bytes(Vec::new()) };
    let t = Travelling {
        kind: DGRAM,
        shape: shape::IDLE,
        local: Bytes(b"/tmp/a".to_vec()),
        bound: Some((7, Bytes(b"/tmp/a".to_vec()))),
        peer: (Bytes(b"\0x".to_vec()), 12),
        ended: true,
        dest: Some((to, Bytes(b"/tmp/b".to_vec()), 13)),
        options: Options { recv_timeout: Some(5), passcred: true, linger: Some(3), ..Options::default() },
        shut: (true, false),
    };
    let mut e = ipc::Encoder::new();
    ipc::Encode::encode(t.clone(), &mut e);
    assert!(e.handles.is_empty());
    assert_eq!(Travelling::decode(&mut ipc::Decoder::new(&e.bytes, Vec::new())).ok(), Some(t));
}
