// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// The recommended content of a vendor-defined descriptor: data that names its own format.

use crate::foundation::identifier::UniversallyUniqueIdentifier;
use crate::foundation::record::record;

record! {
    pub struct VendorData<'data> {
        subtype: u8,
        identifier: UniversallyUniqueIdentifier,
        data: &'data [u8],
    }
}
