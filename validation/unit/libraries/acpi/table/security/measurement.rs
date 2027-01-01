// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of the logs of confidential virtual machines.

use acpi::table::security::measurement::{ConfidentialLog, ConfidentialTechnology, TrustDomainLog};

use crate::{assert_table, codes, seal, wire};

#[test]
fn both_logs_are_located() {
    let expected = ConfidentialLog {
        technology: ConfidentialTechnology::TrustDomains,
        subtype: 0,
        minimum_length: 0x1_0000,
        address: 0x7FFF_0000,
    };
    let content = wire![[2_u8, 0, 0, 0], 0x1_0000_u64, 0x7FFF_0000_u64];
    assert_table(&expected, &seal(*b"CCEL", 1, &content));
    let expected = TrustDomainLog {
        minimum_length: 0x1_0000,
        address: 0x7FFF_0000,
    };
    let content = wire![0_u32, 0x1_0000_u64, 0x7FFF_0000_u64];
    assert_table(&expected, &seal(*b"TDEL", 1, &content));
}

#[test]
fn every_name_has_its_code() {
    codes! {
        ConfidentialTechnology: u8 {
            None = 0,
            EncryptedVirtualization = 1,
            TrustDomains = 2,
            TrustedExecution = 3,
            Realms = 4,
        }
    }
}
