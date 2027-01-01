// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of the table that only announces delegated exceptions.

use acpi::table::processor::exception::DelegatedExceptions;
use acpi::table::system::header::{Identity, Table};

use crate::{assert_table, encode, seal};

#[test]
fn the_table_has_no_content() {
    assert_table(&DelegatedExceptions, &seal(*b"SDEI", 1, &[]));
    let table = Table::new(Identity::default(), DelegatedExceptions);
    assert_eq!(encode(&table).len(), 36);
}
