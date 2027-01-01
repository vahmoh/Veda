// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Device properties: sections of keyed values, and the subordinate packages that nest them.

use crate::foundation::error::Result;
use crate::foundation::identifier::UniversallyUniqueIdentifier;
use crate::foundation::text::Text;
use crate::machine::object::Object;
use crate::machine::query::{Device, interface};
use crate::machine::sequence::{Rows, Sequence};
use crate::machine::shape::{Named, package};

package! {
    pub struct PropertySection<'data> {
        identifier: UniversallyUniqueIdentifier,
        content: Object<'data>,
    }
}

package! {
    pub struct Property<'data> {
        key: Text<'data>,
        value: Object<'data>,
    }
}

package! {
    pub struct Subordinate<'data> {
        key: Text<'data>,
        target: Named<'data>,
    }
}

impl<'data> PropertySection<'data> {
    pub const PROPERTIES: UniversallyUniqueIdentifier =
        UniversallyUniqueIdentifier::new(0xDAFF_D814_6EBA_4D8C_8A91_BC9B_BF4A_A301);
    pub const SUBORDINATES: UniversallyUniqueIdentifier =
        UniversallyUniqueIdentifier::new(0xDBB8_E3E6_5886_4BA6_8795_1319_F52A_966B);
    pub const BUFFERS: UniversallyUniqueIdentifier =
        UniversallyUniqueIdentifier::new(0xEDB1_2DD0_363D_4085_A3D2_4952_2CA1_60C4);

    pub fn properties(&self) -> Result<Sequence<'data, Property<'data>>> {
        self.content.read()
    }

    pub fn subordinates(&self) -> Result<Sequence<'data, Subordinate<'data>>> {
        self.content.read()
    }
}

impl<'data> Rows<'data, PropertySection<'data>> {
    #[must_use]
    pub fn property(&self, key: &str) -> Option<Object<'data>> {
        self.iter()
            .flatten()
            .filter(|section| section.identifier == PropertySection::PROPERTIES)
            .filter_map(|section| section.properties().ok())
            .flat_map(Sequence::into_iter)
            .flatten()
            .find(|property| property.key == *key)
            .map(|property| property.value)
    }
}

interface! {
    Device {
        properties<'machine>() -> Rows<'machine, PropertySection<'machine>> = b"_DSD",
    }
}
