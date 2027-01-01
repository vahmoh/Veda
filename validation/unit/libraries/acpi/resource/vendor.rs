// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of vendor-defined data that names its own format, alone and inside of a template.

use acpi::Error;
use acpi::foundation::identifier::UniversallyUniqueIdentifier;
use acpi::foundation::reader::Reader;
use acpi::resource::descriptor::Descriptor;
use acpi::resource::template::Template;
use acpi::resource::vendor::VendorData;

use crate::{assert_round_trip, encode};

const DATA: VendorData<'static> = VendorData {
    subtype: 7,
    identifier: UniversallyUniqueIdentifier::new(0x0011_2233_4455_6677_8899_AABB_CCDD_EEFF),
    data: &[1, 2, 3],
};

const BYTES: [u8; 20] = [
    7, 0x33, 0x22, 0x11, 0x00, 0x55, 0x44, 0x77, 0x66, 0x88, 0x99, 0xAA, 0xBB, 0xCC, 0xDD, 0xEE,
    0xFF, 1, 2, 3,
];

#[test]
fn vendor_data_names_its_format() {
    assert_eq!(assert_round_trip::<VendorData<'_>>(&BYTES), DATA);
    let empty = VendorData { data: &[], ..DATA };
    assert_eq!(assert_round_trip::<VendorData<'_>>(&BYTES[..17]), empty);
    assert_eq!(
        Reader::new(&BYTES[..16]).read::<VendorData<'_>>(),
        Err(Error::UnexpectedEnd { position: 1 })
    );
}

#[test]
fn templates_carry_vendor_data() {
    let content = encode(&DATA);
    let template = encode(&Template::new(&[Descriptor::Vendor(&content)]));
    assert_eq!(template, [&[0x84, 20, 0], &BYTES[..], &[0x79, 0]].concat());
    let descriptors = Template::parse(&template).unwrap().descriptors;
    let Some(Ok(Descriptor::Vendor(bytes))) = descriptors.iter().next() else {
        panic!("the template holds one vendor-defined descriptor");
    };
    assert_eq!(Reader::new(bytes).read(), Ok(DATA));
}
