// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `bluetooth::controller`.

use std::sync::{Arc, Mutex};

use proto::bluetooth::bluetoothdev_ctl::Server;
use rustix::net::{RecvFlags, SendFlags, recv, send};

use super::*;

const HEADPHONES: Address = [0x00, 0x1B, 0x66, 0xAA, 0xBB, 0xCC];

/// What Linux keeps of a controller, on or off.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Kept {
    powered: bool,
    connectable: bool,
    discoverable: bool,
    bondable: bool,
}

/// Linux's end of the management interface, as far as these tests go
/// (`net/bluetooth/mgmt.c`).
struct Linux {
    socket: Arc<OwnedFd>,
    kept: Arc<Mutex<Kept>>,
}

impl Linux {
    /// A controller, switched on, and Linux behind it, which answers
    /// every command but Pair Device at once.
    fn with_controller() -> (Linux, Controller) {
        let (mgmt, socket) = Mgmt::pair();
        let info = ControllerInfo {
            driver: "test".into(),
            location: "virtual".into(),
            address: [0x02; 6],
            manufacturer: 0,
            version: 12,
            caps: controller_caps::BREDR,
        };
        let linux = Linux { socket: Arc::new(socket), kept: Arc::default() };
        let (socket, kept) = (linux.socket.clone(), linux.kept.clone());
        std::thread::spawn(move || {
            let mut buf = [0u8; 512];
            while let Ok((n @ 1.., _)) = recv(&*socket, &mut buf, RecvFlags::empty()) {
                let m = Message::parse(&buf[..n]).expect("a command");
                if m.code != op::PAIR_DEVICE {
                    let status = kept.lock().unwrap().command(&m);
                    answer(&socket, m.code, status, &[]);
                }
            }
        });
        let mut c = Controller::new(0, info, mgmt);
        c.set_powered(true).expect("switched on");
        (linux, c)
    }

    fn kept(&self) -> Kept {
        *self.kept.lock().unwrap()
    }

    /// The pairing asked for ends well, with a key; what `c` then has
    /// for the service.
    fn paired(&self, c: &mut Controller, peer: &Address) -> Vec<ControllerEvent> {
        let mut key = vec![self.kept().bondable as u8];
        key.extend_from_slice(&addr_info(peer));
        key.extend_from_slice(&[4; 1 + 16 + 1]);
        event(&self.socket, ev::NEW_LINK_KEY, &key);
        answer(&self.socket, op::PAIR_DEVICE, status::SUCCESS, &addr_info(peer));
        c.mgmt.events().expect("events").into_iter().for_each(|m| c.linux_event(m));
        c.out.drain(..).collect()
    }
}

fn event(socket: &OwnedFd, code: u16, params: &[u8]) {
    let m = Message { code, index: 0, params: params.to_vec() }.encode();
    send(socket, &m, SendFlags::NOSIGNAL).expect("an event sent");
}

fn answer(socket: &OwnedFd, code: u16, status: u8, rest: &[u8]) {
    event(socket, ev::CMD_COMPLETE, &[&code.to_le_bytes()[..], &[status], rest].concat());
}

impl Kept {
    /// Carries a command out; its status.
    fn command(&mut self, m: &Message) -> u8 {
        let on = m.params.first() == Some(&1);
        match m.code {
            op::SET_POWERED => self.powered = on,
            op::SET_BONDABLE => self.bondable = on,
            op::SET_CONNECTABLE => {
                self.connectable = on;
                self.discoverable &= on;
            }
            op::SET_DISCOVERABLE if !self.connectable => return status::REJECTED,
            op::SET_DISCOVERABLE => self.discoverable = on,
            _ => {}
        }
        status::SUCCESS
    }
}

const UNSEEN: Kept = Kept { powered: true, connectable: false, discoverable: false, bondable: false };
const VISIBLE: Kept = Kept { powered: true, connectable: true, discoverable: true, bondable: true };

/// Whether the service hears of a key of `peer`'s to keep, and then of
/// its pairing's good end.
fn bonded(events: &[ControllerEvent], peer: &Address) -> bool {
    matches!(events, [
        ControllerEvent::NewKey { key, store: true },
        ControllerEvent::Paired { peer: paired, status: LinkStatus::Success },
    ] if key.peer == *peer && paired == peer)
}

#[test]
fn a_pairing_asked_for_here_makes_a_key_to_keep() {
    let (linux, mut c) = Linux::with_controller();
    for _ in 0..2 {
        assert_eq!(c.pair(HEADPHONES), Ok(()));
        assert_eq!(linux.kept(), Kept { bondable: true, ..UNSEEN });
        assert_eq!(c.pair([0x44; 6]), Err(ControllerError::Busy));
        assert!(bonded(&linux.paired(&mut c, &HEADPHONES), &HEADPHONES));
        // No device that asks to pair gets one then.
        assert_eq!(linux.kept(), UNSEEN);
    }
}

#[test]
fn pairing_and_visibility_do_not_end_each_other() {
    let (linux, mut c) = Linux::with_controller();
    // Visible, then paired with: visible still.
    assert_eq!(c.set_visibility(true, true, true), Ok(()));
    assert_eq!(c.pair(HEADPHONES), Ok(()));
    assert!(bonded(&linux.paired(&mut c, &HEADPHONES), &HEADPHONES));
    assert_eq!(linux.kept(), VISIBLE);
    // Not visible any more while it pairs: the key is one to keep.
    assert_eq!(c.pair(HEADPHONES), Ok(()));
    assert_eq!(c.set_visibility(false, false, false), Ok(()));
    assert!(bonded(&linux.paired(&mut c, &HEADPHONES), &HEADPHONES));
    assert_eq!(linux.kept(), UNSEEN);
    // Visible from then on, for as long as the service says.
    assert_eq!(c.pair(HEADPHONES), Ok(()));
    assert_eq!(c.set_visibility(true, true, true), Ok(()));
    assert!(bonded(&linux.paired(&mut c, &HEADPHONES), &HEADPHONES));
    assert_eq!(linux.kept(), VISIBLE);
}

#[test]
fn a_controller_comes_on_unseen() {
    let (linux, mut c) = Linux::with_controller();
    assert_eq!(linux.kept(), UNSEEN);
    assert_eq!(c.set_visibility(true, true, true), Ok(()));
    assert_eq!(linux.kept(), VISIBLE);
    assert_eq!(c.set_powered(false), Ok(()));
    assert_eq!(c.set_powered(true), Ok(()));
    assert_eq!(linux.kept(), UNSEEN);
    // Connectable alone, and back.
    assert_eq!(c.set_visibility(true, false, false), Ok(()));
    assert_eq!(linux.kept(), Kept { connectable: true, ..UNSEEN });
    assert_eq!(c.set_visibility(false, false, false), Ok(()));
    assert_eq!(linux.kept(), UNSEEN);
    // Off and on again without having been asked: the service hears of
    // both, and takes the controller for unseen from the first on.
    assert_eq!(c.set_visibility(true, true, true), Ok(()));
    for settings in [0, setting::POWERED] {
        event(&linux.socket, ev::NEW_SETTINGS, &settings.to_le_bytes());
    }
    c.mgmt.events().expect("events").into_iter().for_each(|m| c.linux_event(m));
    assert!(matches!(
        c.out.make_contiguous(),
        [ControllerEvent::Powered { on: false }, ControllerEvent::Powered { on: true },]
    ));
    assert_eq!(linux.kept(), UNSEEN);
}

#[test]
fn names_are_found_in_inquiry_responses() {
    assert!(has_complete_name(&[2, 0x01, 0x06, 5, 0x09, b'B', b'o', b's', b'e']));
    assert!(!has_complete_name(&[4, 0x08, b'B', b'o', b's']));
    assert!(!has_complete_name(&[9, 0x09, b'B']));
    assert!(!has_complete_name(&[]));
}

#[test]
fn uuids_are_given_as_mgmt_takes_them() {
    let u = bluetooth_uuid(0x110A);
    assert_eq!(&u[12..16], &[0x0A, 0x11, 0x00, 0x00]);
    assert_eq!(&u[..4], &[0xFB, 0x34, 0x9B, 0x5F]);
}
