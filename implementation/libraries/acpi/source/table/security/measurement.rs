// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// The tables that locate the measurements of a virtual machine: CCEL and TDEL.

use crate::foundation::bits::enumeration;
use crate::foundation::record::record;
use crate::table::system::header::Description;

record! {
    pub struct ConfidentialLog {
        technology: ConfidentialTechnology,
        subtype: u8,
        _: 2,
        minimum_length: u64,
        address: u64,
    }
}

impl Description<'_> for ConfidentialLog {
    const SIGNATURE: [u8; 4] = *b"CCEL";
    const REVISION: u8 = 1;
}

enumeration! {
    pub enum ConfidentialTechnology: u8 {
        None = 0,
        EncryptedVirtualization = 1,
        TrustDomains = 2,
        TrustedExecution = 3,
        Realms = 4,
    }
}

record! {
    pub struct TrustDomainLog {
        _: 4,
        minimum_length: u64,
        address: u64,
    }
}

impl Description<'_> for TrustDomainLog {
    const SIGNATURE: [u8; 4] = *b"TDEL";
    const REVISION: u8 = 1;
}
