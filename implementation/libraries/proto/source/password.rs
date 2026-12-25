// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The password that a home is encrypted with, on its way from the program
//! it is typed in to the service that needs it: to the installer, which
//! makes the home, or to the file system service, which changes the
//! password.

use alloc::string::String;

use abi::map_flags::{READ, WRITE};
use ipc::{Decode, DecodeError, Decoder, Encode, Encoder};
use runtime::Vmo;
use runtime::vm::Mapping;
use zeroize::{Zeroize, Zeroizing};

/// A password, in memory that both sides map: a message leaves copies
/// behind, in both of them and in the kernel.
pub struct Password(Vmo);

impl Password {
    pub fn new(text: &str) -> Result<Password, abi::Error> {
        let page = Mapping::anonymous(abi::PAGE_SIZE)?;
        // SAFETY: new memory, which nothing else has.
        let bytes = unsafe { page.as_mut_slice() };
        bytes.get_mut(..text.len()).ok_or(abi::Error::InvalidArgs)?.copy_from_slice(text.as_bytes());
        page.vmo().0.duplicate(None).map(|handle| Password(Vmo::from_handle(handle)))
    }

    /// The password, wiped from the memory it came in; `None` if that holds
    /// no text. Only for a sender who is trusted: this waits for as long as
    /// their memory takes to be read, which may be for ever.
    pub fn take(self) -> Option<Zeroizing<String>> {
        let page = Mapping::new(self.0, abi::PAGE_SIZE, READ | WRITE).ok()?;
        // SAFETY: whoever sent it has written it, and keeps nothing of it.
        let bytes = unsafe { page.as_mut_slice() };
        // What is looked at is a copy, which nobody else can still change.
        let mut text = Zeroizing::new(bytes.to_vec());
        bytes.zeroize();
        let end = text.iter().position(|&byte| byte == 0).unwrap_or(text.len());
        text.truncate(end);
        core::str::from_utf8(&text).ok().map(|text| Zeroizing::new(String::from(text)))
    }
}

impl Encode for Password {
    fn encode(self, e: &mut Encoder) {
        self.0.encode(e);
    }
}

impl Decode for Password {
    fn decode(d: &mut Decoder) -> Result<Password, DecodeError> {
        Vmo::decode(d).map(Password)
    }
}
