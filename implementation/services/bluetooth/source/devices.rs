// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The devices the service knows besides the paired ones: those found
//! nearby, with what they said of themselves; and the ids by which the
//! service names every device to its clients while it runs (addresses are
//! for Settings and the Terminal alone).
//!
//! Anyone in range can answer an inquiry, as often and under as many
//! addresses as it likes: what is kept is bounded, the oldest heard going
//! first, and the ids not used for the longest; an id is never given to
//! another address.

use alloc::string::String;
use alloc::vec::Vec;

use bluetooth::class::Class;
use bluetooth::eir::Eir;
use bluetooth::uuid::service;
use proto::bluetooth::Address;

/// The most devices found nearby kept, and ids given.
pub const MAX_FOUND: usize = 128;
pub const MAX_IDS: usize = 1024;
/// How long a device found stays listed after it was last heard.
pub const FOUND_FOR_MS: u64 = 180_000;

/// A device found nearby.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    pub address: Address,
    pub id: u32,
    /// Its name, once it says it.
    pub name: Option<String>,
    pub class: Class,
    pub rssi: i8,
    /// When it was last heard.
    pub heard_ms: u64,
    /// It pairs the old way (a PIN).
    pub legacy: bool,
    /// It lists an audio sink among its services.
    pub sink: bool,
}

impl Found {
    /// Whether it seems to play audio.
    pub fn audio(&self) -> bool {
        self.sink || self.class.plays_audio()
    }
}

/// `name` for those who may not see addresses. A device that has not said
/// its name goes by its address.
pub fn without_address(name: String) -> String {
    let is_address =
        |s: &[u8]| s.iter().enumerate().all(|(i, c)| if i % 3 == 2 { *c == b':' } else { c.is_ascii_hexdigit() });
    if name.as_bytes().windows("00:00:00:00:00:00".len()).any(is_address) {
        return String::from("Unnamed device");
    }
    name
}

#[derive(Default)]
pub struct Devices {
    found: Vec<Found>,
    /// The ids given, those used last at the end.
    ids: Vec<(Address, u32)>,
    next_id: u32,
}

impl Devices {
    pub fn new() -> Devices {
        Devices::default()
    }

    /// The id of `address`, a new one the first time, or if it was not
    /// used for so long that others took its place. `None` once numbers run
    /// out (the service would have to start again to give more).
    pub fn id(&mut self, address: &Address) -> Option<u32> {
        let given = match self.ids.iter().position(|(a, _)| a == address) {
            Some(at) => self.ids.remove(at),
            None => {
                self.next_id = self.next_id.checked_add(1)?;
                if self.ids.len() >= MAX_IDS {
                    self.ids.remove(0);
                }
                (*address, self.next_id)
            }
        };
        self.ids.push(given);
        Some(given.1)
    }

    /// The id `address` was given, if it was.
    pub fn known_id(&self, address: &Address) -> Option<u32> {
        self.ids.iter().find(|(a, _)| a == address).map(|&(_, id)| id)
    }

    /// The address of the device of `id`.
    pub fn address(&self, id: u32) -> Option<Address> {
        self.ids.iter().find(|(_, i)| *i == id).map(|(a, _)| *a)
    }

    /// A device answered an inquiry: what it said, kept. Its id, and
    /// whether what shows of it changed (`None` if it is not kept).
    pub fn heard(&mut self, address: &Address, rssi: i8, eir: &Eir, legacy: bool, now: u64) -> Option<(u32, bool)> {
        let id = self.id(address)?;
        let rssi = if rssi == 127 { -100 } else { rssi };
        if let Some(f) = self.found.iter_mut().find(|f| f.address == *address) {
            let before = f.clone();
            if let Some(name) = &eir.name
                && (eir.name_complete || f.name.is_none())
            {
                f.name = Some(name.clone());
            }
            if let Some(class) = eir.class {
                f.class = class;
            }
            f.sink |= eir.lists(service::AUDIO_SINK);
            f.legacy = legacy;
            f.rssi = rssi;
            f.heard_ms = now;
            // The signal moves all the time: a change shows when it is
            // another bar's worth.
            let shown = |g: &Found| (g.name.clone(), g.class, g.sink, g.rssi / 8);
            let changed = shown(&before) != shown(f);
            return Some((id, changed));
        }
        if self.found.len() >= MAX_FOUND {
            let oldest = self.found.iter().enumerate().min_by_key(|(_, f)| f.heard_ms).map(|(i, _)| i)?;
            self.found.remove(oldest);
        }
        self.found.push(Found {
            address: *address,
            id,
            name: eir.name.clone(),
            class: eir.class.unwrap_or_default(),
            rssi,
            heard_ms: now,
            legacy,
            sink: eir.lists(service::AUDIO_SINK),
        });
        Some((id, true))
    }

    pub fn found(&self, address: &Address) -> Option<&Found> {
        self.found.iter().find(|f| f.address == *address)
    }

    pub fn all_found(&self) -> impl Iterator<Item = &Found> {
        self.found.iter()
    }

    /// What a device said of itself when its link came up: its name and
    /// class, kept if it is not otherwise known.
    pub fn connected(&mut self, address: &Address, eir: &Eir, now: u64) {
        if eir.name.is_none() && eir.class.is_none() {
            return;
        }
        if self.found(address).is_none() {
            let _ = self.heard(address, 127, eir, false, now);
        } else if let Some(f) = self.found.iter_mut().find(|f| f.address == *address) {
            if let Some(n) = &eir.name {
                f.name = Some(n.clone());
            }
            if let Some(c) = eir.class {
                f.class = c;
            }
        }
    }

    /// Forgets the devices found that were last heard more than
    /// [`FOUND_FOR_MS`] ago, but those `keep` says; their ids.
    pub fn expire(&mut self, now: u64, keep: impl Fn(&Address) -> bool) -> Vec<u32> {
        let mut gone = Vec::new();
        self.found.retain(|f| {
            let stays = now.saturating_sub(f.heard_ms) < FOUND_FOR_MS || keep(&f.address);
            if !stays {
                gone.push(f.id);
            }
            stays
        });
        gone
    }

    /// Forgets a device found (it paired: its record says the rest).
    pub fn forget(&mut self, address: &Address) {
        self.found.retain(|f| f.address != *address);
    }

    /// Whether `address` was heard since `since`.
    pub fn heard_since(&self, address: &Address, since: u64) -> bool {
        self.found(address).is_some_and(|f| f.heard_ms >= since)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    fn eir(name: Option<&str>, complete: bool) -> Eir {
        Eir {
            name: name.map(String::from),
            name_complete: complete,
            class: Some(Class(0x240404)),
            uuids: vec![bluetooth::uuid::Uuid::from_u16(service::AUDIO_SINK)],
            appearance: None,
            tx_power: None,
        }
    }

    #[test]
    fn ids_stay_with_their_addresses() {
        let mut d = Devices::new();
        let a = d.id(&[1; 6]).unwrap();
        let b = d.id(&[2; 6]).unwrap();
        assert_ne!(a, b);
        assert_eq!(d.id(&[1; 6]), Some(a));
        assert_eq!(d.address(b), Some([2; 6]));
        assert_eq!(d.address(999), None);
    }

    #[test]
    fn devices_found_say_more_as_they_answer() {
        let mut d = Devices::new();
        let (id, changed) = d.heard(&[1; 6], -50, &eir(None, false), false, 0).unwrap();
        assert!(changed);
        let f = d.found(&[1; 6]).unwrap();
        assert!(f.audio() && f.name.is_none());
        // Its name: a change; the same answer again with a signal a little
        // stronger: none.
        assert_eq!(d.heard(&[1; 6], -50, &eir(Some("WH-1000XM4"), true), false, 10), Some((id, true)));
        assert_eq!(d.heard(&[1; 6], -52, &eir(Some("WH-1000XM4"), true), false, 20), Some((id, false)));
        // A shortened name does not replace the complete one.
        d.heard(&[1; 6], -52, &eir(Some("WH"), false), false, 30);
        assert_eq!(d.found(&[1; 6]).unwrap().name.as_deref(), Some("WH-1000XM4"));
        // An unknown signal reads as very weak.
        d.heard(&[2; 6], 127, &eir(None, false), false, 0);
        assert_eq!(d.found(&[2; 6]).unwrap().rssi, -100);
    }

    #[test]
    fn what_is_kept_is_bounded_and_ages() {
        let mut d = Devices::new();
        for i in 0..MAX_FOUND + 10 {
            let a = [0, 0, 0, 0, (i >> 8) as u8, i as u8];
            d.heard(&a, -60, &eir(None, false), false, i as u64).unwrap();
        }
        assert_eq!(d.all_found().count(), MAX_FOUND);
        // The oldest went first.
        assert!(d.found(&[0, 0, 0, 0, 0, 0]).is_none());
        let last = MAX_FOUND as u64 + 9;
        // All are too old by then, but the one kept.
        let gone = d.expire(last + FOUND_FOR_MS, |a| a[5] == 100);
        assert_eq!(gone.len(), MAX_FOUND - 1);
        assert!(d.found(&[0, 0, 0, 0, 0, 100]).is_some());
    }

    #[test]
    fn a_flood_of_addresses_takes_no_one_s_id() {
        let mut d = Devices::new();
        // A paired device, listed now and then, and one met once.
        let (paired, once) = (d.id(&[1; 6]).unwrap(), d.id(&[2; 6]).unwrap());
        let mut last = once;
        for i in 0..5 * MAX_IDS {
            let id = d.id(&[3, 0, 0, 0, (i >> 8) as u8, i as u8]).expect("an id for each");
            // Never one that another had.
            assert!(id > last);
            last = id;
            if i % 100 == 0 {
                assert_eq!(d.id(&[1; 6]), Some(paired));
            }
        }
        assert_eq!(d.address(paired), Some([1; 6]));
        assert_eq!(d.address(once), None);
        assert!(d.ids.len() <= MAX_IDS);
        // Numbers do not come round.
        d.next_id = u32::MAX;
        assert_eq!(d.id(&[4; 6]), None);
        assert_eq!(d.id(&[1; 6]), Some(paired));
    }

    #[test]
    fn names_hide_addresses() {
        let hidden = |name: &str| without_address(String::from(name));
        assert_eq!(hidden("Device 00:1B:66:AA:BB:CC"), "Unnamed device");
        assert_eq!(hidden("00:1b:66:aa:bb:cc"), "Unnamed device");
        for name in ["WH-1000XM4", "", "Kitchen 10:30:00", "00:1B:66:AA:BB", "Oreillettes d\u{2019}\u{c9}lodie"] {
            assert_eq!(hidden(name), name);
        }
    }
}
