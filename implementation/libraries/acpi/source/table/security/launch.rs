// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// The dynamic root of trust table (DRTM), which describes how to launch measured code.

use crate::foundation::bits::{bits, enumeration};
use crate::foundation::list::List;
use crate::foundation::record::record;
use crate::table::system::header::Description;

record! {
    pub struct MeasuredLaunch<'data> {
        entry_address: u64,
        entry_length: u64,
        protected_entry_point: u32,
        long_entry_point: u64,
        exit_address: u64,
        log_address: u64,
        log_length: u32,
        architecture_address: u64,
        flags: MeasuredLaunchFlags,
        let table_count: u32 = validated_tables,
        validated_tables: List<'data, u64>[table_count],
        let resource_count: u32 = resources,
        resources: List<'data, MeasuredResource>[resource_count],
        let platform_length: u32 = platform_identifier,
        platform_identifier: &'data [u8][platform_length],
    }
}

impl<'data> Description<'data> for MeasuredLaunch<'data> {
    const SIGNATURE: [u8; 4] = *b"DRTM";
    const REVISION: u8 = 1;
}

bits! {
    pub struct MeasuredLaunchFlags: u32 {
        allows_access_by_namespace: bool = 0,
        runs_gap_code_on_resume: bool = 1,
        runs_gap_code_on_exit: bool = 2,
        records_authorities_last: bool = 3,
    }
}

record! {
    pub struct MeasuredResource {
        extent: MeasuredResourceExtent,
        address: u64,
    }
}

bits! {
    pub struct MeasuredResourceExtent: u64 {
        length: u64 = 0..=55,
        kind: MeasuredResourceKind = 56..=57,
        forbids_reading: bool = 63,
    }
}

enumeration! {
    pub enum MeasuredResourceKind: u8 {
        Memory = 0,
        SensitiveMemory = 1,
        SensitivePort = 2,
        SensitiveConfiguration = 3,
    }
}
