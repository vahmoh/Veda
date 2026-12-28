// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `ipc`.

use super::*;
use alloc::string::String;
use alloc::vec;

protocol! {
    mod echo = "echo" {
        1 => fn echo(text: String) -> String;
    }
}

struct Echo;

impl echo::Server for Echo {
    fn echo(&mut self, text: String) -> String {
        text
    }
}

fn request(ordinal: u32, body: &[u8]) -> Message {
    let mut e = Encoder::with_header(ordinal, 7, FLAG_REQUEST);
    e.bytes.extend_from_slice(body);
    Message { bytes: e.bytes, handles: vec![] }
}

fn answer(msg: Message) -> (Header, Vec<u8>) {
    let reply = echo::dispatch(&mut Echo, msg).expect("a request is answered");
    (Header::parse(&reply.bytes).unwrap(), reply.bytes[HEADER_LEN..].to_vec())
}

#[test]
fn a_request_is_answered_with_its_response() {
    let mut body = Encoder::new();
    String::from("hi").encode(&mut body);
    let (h, rest) = answer(request(1, &body.bytes));
    assert_eq!((h.ordinal, h.txid, h.flags), (1, 7, FLAG_RESPONSE));
    let mut d = Decoder::new(&rest, vec![]);
    assert_eq!(String::decode(&mut d).unwrap(), "hi");
}

#[test]
fn a_request_can_be_served_again() {
    let mut body = Encoder::new();
    String::from("hi").encode(&mut body);
    let mut msg = request(1, &body.bytes);
    let first = echo::dispatch_from(&mut Echo, &mut msg).unwrap();
    let second = echo::dispatch_from(&mut Echo, &mut msg).unwrap();
    assert_eq!(first.bytes, second.bytes);
    assert_eq!(answer(msg).0.flags, FLAG_RESPONSE);
}

#[test]
fn a_request_that_cannot_be_served_is_refused() {
    // An unknown method, then a body that does not decode.
    for (ordinal, body, why) in [(9, &[][..], Refusal::UnknownMethod), (1, &[0xFF, 0xFF][..], Refusal::Malformed)] {
        let (h, rest) = answer(request(ordinal, body));
        assert_eq!((h.ordinal, h.txid, h.flags), (ordinal, 7, FLAG_RESPONSE | FLAG_ERROR));
        assert_eq!(Refusal::from_code(u32::from_le_bytes(rest[..4].try_into().unwrap())), why);
    }
}

fn wanted(handle: RawHandle, signals: u32, key: u64) -> Wanted {
    Wanted { handle, signals, key }
}

#[test]
fn a_set_kept_registers_only_what_changed_and_what_fired() {
    let mut r = Registry::default();
    let (a, b, c) = (wanted(10, 1, 100), wanted(11, 1, 101), wanted(12, 5, 102));
    let first = r.plan(&[a, b, c]);
    assert!(first.cancel.is_empty());
    assert_eq!(first.register.iter().map(|(w, _)| *w).collect::<Vec<_>>(), vec![a, b, c]);
    for (_, k) in &first.register {
        r.armed(*k);
    }
    // Nothing changed, nothing fired: nothing to do.
    assert_eq!(r.plan(&[a, b, c]), Plan::default());
    // `b` fired: registered again, under the same kernel key.
    let kb = first.register[1].1;
    assert_eq!(r.fired(kb), Some(101));
    let again = r.plan(&[a, b, c]);
    assert_eq!(again, Plan { cancel: vec![], register: vec![(b, kb)] });
    r.armed(kb);
    // `c` is wanted for other signals, `a` no longer, `d` is new.
    let (c2, d) = (wanted(12, 4, 102), wanted(13, 1, 103));
    let changed = r.plan(&[b, c2, d]);
    let (ka, kc) = (first.register[0].1, first.register[2].1);
    assert_eq!(changed.cancel, vec![(10, ka), (12, kc)]);
    let made: Vec<Wanted> = changed.register.iter().map(|(w, _)| *w).collect();
    assert_eq!(made, vec![c2, d]);
    // New registrations never reuse a kernel key: a packet of one undone
    // is stale.
    assert!(changed.register.iter().all(|(_, k)| *k > kc));
    assert_eq!(r.fired(ka), None);
}

#[test]
fn a_handle_waited_on_for_two_keys_is_two_registrations() {
    let mut r = Registry::default();
    let plan = r.plan(&[wanted(10, 1, 1), wanted(10, 2, 2)]);
    assert_eq!(plan.register.len(), 2);
    assert_ne!(plan.register[0].1, plan.register[1].1);
}

#[test]
fn what_there_is_no_memory_for_is_tried_again_and_nothing_else() {
    let outcomes = |of: &[Result<u32, Error>], pauses: usize| {
        let (mut tried, mut paused) = (0, 0);
        let attempt = || {
            tried += 1;
            of[tried - 1]
        };
        let pause = || {
            paused += 1;
            paused <= pauses
        };
        (again(attempt, pause), tried)
    };
    let none = Err(Error::NoMemory);
    assert_eq!(outcomes(&[Ok(1)], 9), (Ok(1), 1));
    assert_eq!(outcomes(&[none, none, Ok(3)], 9), (Ok(3), 3));
    assert_eq!(outcomes(&[none, Err(Error::PeerClosed)], 9), (Err(Error::PeerClosed), 2));
    assert_eq!(outcomes(&[Err(Error::ShouldWait)], 9), (Err(Error::ShouldWait), 1));
    // Not for ever.
    assert_eq!(outcomes(&[none, none, none], 2), (none, 3));
}

#[test]
fn a_requester_is_told_why_it_has_no_answer() {
    let request = Header { ordinal: 1, txid: 7, flags: FLAG_REQUEST };
    for why in [Refusal::Malformed, Refusal::UnknownMethod, Refusal::TooLarge, Refusal::NoMemory] {
        let refused = refusal(request, why).bytes;
        let expected = Header { flags: FLAG_RESPONSE | FLAG_ERROR, ..request };
        assert_eq!(Header::parse(&refused), Ok(expected));
        assert_eq!(Refusal::from_code(u32::from_le_bytes(refused[HEADER_LEN..].try_into().unwrap())), why);
    }
}

#[test]
fn a_handle_that_cannot_be_waited_on_is_closed_and_keeps_no_other_from_it() {
    let mut r = Registry::default();
    let (a, b, c) = (wanted(10, 1, 100), wanted(11, 1, 101), wanted(12, 1, 102));
    let arm = |w: &Wanted, _| if w.handle == 11 { Err(Error::NotSupported) } else { Ok(()) };
    for made in [vec![a, b, c], vec![b]] {
        // The others are registered the first time, and it is reported
        // each time.
        let plan = r.plan(&[a, b, c]);
        assert_eq!(plan.register.iter().map(|(w, _)| *w).collect::<Vec<_>>(), made);
        assert_eq!(r.register(plan.register, arm), Ok(vec![(101, signals::PEER_CLOSED)]));
    }
    // It goes as any other does.
    assert_eq!(r.plan(&[a, c]).cancel.len(), 1);
    assert_eq!(r.plan(&[a, c]), Plan::default());
    // Without memory for the wait there is none.
    let plan = r.plan(&[a, b, c]);
    assert_eq!(r.register(plan.register, |_, _| Err(Error::NoMemory)), Err(Error::NoMemory));
}

#[test]
fn a_connection_has_a_turn_and_no_more() {
    let mut waiting = 5;
    let mut one = |then: Error| {
        waiting -= 1;
        if waiting < 0 { Err(then) } else { Ok(()) }
    };
    assert!(turn(|| one(Error::ShouldWait)));
    assert!(!turn(|| one(Error::PeerClosed)));
    // One that never runs out of requests gives way all the same.
    let mut answered = 0;
    assert!(turn(|| {
        answered += 1;
        Ok(())
    }));
    assert_eq!(answered, CLIENT_BUDGET);
}

#[test]
fn a_message_without_a_header_is_an_error() {
    let msg = Message { bytes: vec![1, 2, 3], handles: vec![] };
    assert!(echo::dispatch(&mut Echo, msg).is_err());
}

#[test]
fn what_is_not_a_request_is_not_answered() {
    for flags in [0, FLAG_EVENT, FLAG_RESPONSE, FLAG_RESPONSE | FLAG_ERROR] {
        // A method the service has, and one it has not.
        for ordinal in [1, 99] {
            let msg = Message { bytes: Encoder::with_header(ordinal, 7, flags).bytes, handles: vec![] };
            assert_eq!(echo::dispatch(&mut Echo, msg).err(), Some(IpcError::NotARequest));
        }
    }
}
